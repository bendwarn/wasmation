//! macOS desktop client. Never fall back to sending events from this process.
use anyhow::{Context, Result, bail, ensure};
use rustomation::{
    ipc::{self, MAX_REPLY, MAX_REQUEST, Reply, Request, Status},
    permissions::Access,
    run::{Anchor, Cancel, DesktopDriver, Frame, Mode, Preview, Progress, Window},
};
use std::{
    io::{self, Write},
    os::unix::net::UnixStream,
    process::Command,
    sync::mpsc,
    thread,
    time::Duration,
};

fn connect(start: bool) -> Result<UnixStream> {
    let dir = ipc::directory()?;
    let app = ipc::service_app()?;
    ensure!(
        app.is_dir(),
        "找不到 Rustomation Service，請先執行 rustomation service install"
    );
    ipc::check_directory(&dir)?;
    let socket = dir.join(ipc::SOCKET);
    let stream = match UnixStream::connect(&socket) {
        Ok(s) => s,
        Err(e)
            if start
                && matches!(
                    e.kind(),
                    io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused
                ) =>
        {
            ensure!(
                Command::new("/usr/bin/open")
                    .arg("-gj")
                    .arg(&app)
                    .status()?
                    .success(),
                "無法啟動 Rustomation Service"
            );
            let mut attempts = 0;
            loop {
                thread::sleep(Duration::from_millis(50));
                attempts += 1;
                match UnixStream::connect(&socket) {
                    Ok(s) => break s,
                    Err(e)
                        if attempts < 100
                            && matches!(
                                e.kind(),
                                io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused
                            ) =>
                    {
                        continue;
                    }
                    Err(e) => return Err(e).context("Rustomation Service 未就緒"),
                }
            }
        }
        Err(e) => return Err(e).context("服務未啟動"),
    };
    ensure!(
        ipc::peer_path(&stream)?
            == app
                .join("Contents/MacOS/rustomation-service")
                .canonicalize()?,
        "無法核對服務的執行檔"
    );
    stream.set_read_timeout(Some(Duration::from_secs(45)))?;
    stream.set_write_timeout(Some(Duration::from_secs(5)))?;
    Ok(stream)
}

fn read(stream: &mut UnixStream) -> Result<Reply> {
    let reply = ipc::receive::<Reply>(stream, MAX_REPLY)
        .context("服務連線中斷，請檢查 ~/.rustomation/clients 與服務狀態，勿直接重送操作")?;
    if let Reply::Error(message) = &reply
        && ["locate_image", "run_image"]
            .iter()
            .any(|op| message.starts_with(&format!("unknown variant `{op}`")))
    {
        bail!("背景服務尚不支援 anchor_image()，請更新 Rustomation Service");
    }
    reply.checked()
}

fn request(req: Request) -> Result<Reply> {
    let mut stream = connect(!matches!(
        req,
        Request::Stop | Request::Shutdown | Request::Status
    ))?;
    ipc::send(&mut stream, &req, MAX_REQUEST)?;
    read(&mut stream)
}

pub fn install_service(update: bool, json: bool) -> Result<()> {
    let cli = std::env::current_exe()?.canonicalize()?;
    let service = cli.with_file_name("rustomation-service");
    ensure!(
        service.is_file(),
        "找不到同目錄的 rustomation-service，請執行 `cargo install --path . --locked` 或 `cargo build --locked --bins`"
    );
    let mut installer = Command::new(service);
    installer.arg("--install").arg("--client").arg(cli);
    if update {
        installer.arg("--update");
    }
    if json {
        installer.arg("--json");
    }
    let status = installer.status().context("無法啟動背景服務安裝程式")?;
    ensure!(status.success(), "背景服務安裝未完成（{status}）");
    Ok(())
}

pub fn service(command: &str) -> Result<Status> {
    let req = match command {
        "status" => Request::Status,
        "start" => {
            let mut stream = connect(true)?;
            ipc::send(&mut stream, &Request::Status, MAX_REQUEST)?;
            let Reply::Status(status) = read(&mut stream)? else {
                bail!("無效的服務狀態")
            };
            return Ok(status);
        }
        "stop" => Request::Stop,
        "shutdown" => Request::Shutdown,
        _ => bail!("未知服務指令"),
    };
    match request(req)? {
        Reply::Status(status) => Ok(status),
        Reply::Done => Ok(Status {
            message: if command == "stop" {
                "已要求停止目前工作"
            } else {
                "已要求關閉服務"
            }
            .into(),
            ..Status::default()
        }),
        _ => bail!("無效的服務回覆"),
    }
}

pub fn access() -> Result<Access> {
    let Reply::Permissions(access) = request(Request::Permissions { request: false })? else {
        bail!("無效的權限回覆")
    };
    Ok(access)
}

pub fn windows() -> Result<Vec<Window>> {
    let Reply::Windows(windows) = request(Request::Windows)? else {
        bail!("無效的視窗清單")
    };
    Ok(windows)
}

pub struct Remote {
    pub window: Window,
    pub mode: Mode,
}

impl DesktopDriver for Remote {
    fn window(&self) -> Option<&Window> {
        Some(&self.window)
    }
    fn locate(&mut self, anchor: Anchor<'_>, cancel: &Cancel) -> Result<Frame> {
        cancel.check()?;
        let mut stream = connect(true)?;
        let control = stream.try_clone()?;
        cancel.check()?;
        let request = match anchor {
            Anchor::Text(label) => Request::Locate {
                window: self.window.clone(),
                label: label.into(),
                mode: self.mode,
                image: false,
            },
            Anchor::Image(reference) => Request::LocateImage {
                window: self.window.clone(),
                reference: reference.clone(),
                mode: self.mode,
                image: false,
            },
        };
        ipc::send(&mut stream, &request, MAX_REQUEST)?;
        let Reply::Frame(frame) = with_cancel_signal(control, cancel, || read(&mut stream))? else {
            bail!("無效的定位回覆")
        };
        cancel.check()?;
        Ok(frame)
    }
    fn check_target(&mut self) -> Result<()> {
        bail!("視窗核對由服務執行")
    }

    fn submit(
        &mut self,
        plan: &Preview,
        cancel: &Cancel,
        report: &mut dyn FnMut(Progress),
    ) -> Result<()> {
        ensure!(self.mode == Mode::Execute, "預覽模式不可派送操作");
        let mut stream = connect(true)?;
        let mut plan = plan.clone();
        plan.frame.image = None;
        // The service may wait indefinitely for the user to finish typing.
        stream.set_read_timeout(None)?;
        let control = stream.try_clone()?;
        cancel.check()?;
        let request = if plan.anchor_image.is_some() {
            Request::RunImage {
                plan: Box::new(plan),
                detach: false,
            }
        } else {
            Request::Run {
                plan: Box::new(plan),
                detach: false,
            }
        };
        ipc::send(&mut stream, &request, MAX_REQUEST)?;
        with_cancel_signal(control, cancel, || {
            loop {
                match read(&mut stream)? {
                    Reply::Clicked(n) | Reply::KeySent(n) | Reply::ActionSent(n) => {
                        report(Progress::Sent(n))
                    }
                    Reply::Message(msg) => report(Progress::Status(msg)),
                    Reply::Done => return Ok(()),
                    _ => bail!("無效的執行回覆"),
                }
            }
        })
    }
}

fn with_cancel_signal<T>(
    mut control: UnixStream,
    cancel: &Cancel,
    wait: impl FnOnce() -> Result<T>,
) -> Result<T> {
    thread::scope(|scope| {
        let (tx, rx) = mpsc::channel::<()>();
        scope.spawn(move || {
            while let Err(mpsc::RecvTimeoutError::Timeout) =
                rx.recv_timeout(Duration::from_millis(40))
            {
                if cancel.requested() {
                    let _ = control.write_all(&[1]);
                    break;
                }
            }
        });
        let _until_done = tx;
        wait()
    })
}
