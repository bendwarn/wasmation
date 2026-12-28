//! A single desktop operation at a time, with an independent control path.
use crate::desktop::Desktop;
use anyhow::{Context, Result, bail, ensure};
use rustomation::{
    ipc::{self, MAX_REPLY, MAX_REQUEST, Reply, Request, Status},
    permissions::Access,
    run::{Cancel, DesktopDriver, Mode, Preview, Progress},
};
use std::{
    fs::{self, File},
    io::{self, Read},
    net::Shutdown,
    os::unix::{
        fs::{DirBuilderExt, FileTypeExt, PermissionsExt},
        net::{UnixListener, UnixStream},
    },
    path::Path,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::Duration,
};

#[derive(Default)]
struct JobState {
    status: Status,
    cancel: Cancel,
}

#[derive(Default)]
struct Service {
    desktop: Mutex<Option<Desktop>>,
    job: Mutex<JobState>,
    closing: AtomicBool,
}

fn listen(dir: &Path) -> Result<(UnixListener, File)> {
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)?;
    ipc::check_directory(dir)?;
    let lock = File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(dir.join("service.lock"))?;
    lock.try_lock().context("服務已啟動")?;
    let path = dir.join(ipc::SOCKET);
    if let Ok(meta) = fs::symlink_metadata(&path) {
        ensure!(meta.file_type().is_socket(), "拒絕覆寫非 socket 檔案");
        fs::remove_file(&path)?;
    }
    let listener = UnixListener::bind(&path)?;
    fs::set_permissions(path, fs::Permissions::from_mode(0o600))?;
    listener.set_nonblocking(true)?;
    Ok((listener, lock))
}

fn authorized(dir: &Path, peer: &Path) -> Result<()> {
    let clients = fs::read_to_string(dir.join("clients")).context("尚未設定信任的用戶端")?;
    ensure!(
        clients.lines().any(|entry| Path::new(entry) == peer),
        "此執行檔未列入 ~/.rustomation/clients"
    );
    Ok(())
}

pub fn serve() -> Result<()> {
    let dir = ipc::directory()?;
    let (listener, _lock) = listen(&dir)?;
    let service = Arc::new(Service::default());
    while !service.closing.load(Ordering::Acquire) {
        let (mut stream, _) = match listener.accept() {
            Ok(pair) => pair,
            Err(err) if err.kind() == io::ErrorKind::WouldBlock => {
                thread::sleep(Duration::from_millis(30));
                continue;
            }
            Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
            Err(err) => return Err(err.into()),
        };
        // Darwin inherits the listener's O_NONBLOCK. A partial frame or a
        // large screenshot must wait for the peer rather than return EAGAIN.
        if stream
            .set_nonblocking(false)
            .and_then(|()| stream.set_read_timeout(Some(Duration::from_secs(5))))
            .and_then(|()| stream.set_write_timeout(Some(Duration::from_secs(5))))
            .is_err()
        {
            continue;
        }
        if let Err(e) = ipc::peer_path(&stream).and_then(|p| authorized(&dir, &p)) {
            let _ = ipc::send(&mut stream, &Reply::error(&e), MAX_REPLY);
            continue;
        }
        if Arc::strong_count(&service) > 12 {
            continue;
        }
        let shared = service.clone();
        thread::spawn(move || {
            let reply = objc2::rc::autoreleasepool(|_| {
                ipc::receive(&mut stream, MAX_REQUEST)
                    .and_then(|req| shared.handle(&mut stream, req))
            })
            .unwrap_or_else(|e| Reply::error(&e));
            if let Err(err) = ipc::send(&mut stream, &reply, MAX_REPLY) {
                eprintln!("無法回傳服務結果 · {err}");
            }
        });
    }
    fs::remove_file(dir.join(ipc::SOCKET))?;
    Ok(())
}

impl Service {
    fn handle(&self, stream: &mut UnixStream, req: Request) -> Result<Reply> {
        match req {
            Request::Status => return Ok(Reply::Status(self.job.lock().unwrap().status.clone())),
            Request::Stop => {
                let job = self.job.lock().unwrap();
                ensure!(job.status.running, "目前沒有執行中的工作");
                job.cancel.request();
                return Ok(Reply::Done);
            }
            Request::Permissions { request: false } => {
                return Ok(Reply::Permissions(Access::current()));
            }
            _ => {}
        }
        let mut slot = self
            .desktop
            .try_lock()
            .map_err(|_| anyhow::anyhow!("服務忙碌中，請稍後再試"))?;
        ensure!(!self.closing.load(Ordering::Acquire), "服務正在結束");
        if matches!(req, Request::Shutdown) {
            self.closing.store(true, Ordering::Release);
            return Ok(Reply::Done);
        }
        if matches!(req, Request::Permissions { request: true }) {
            return Ok(Reply::Permissions(
                cua_driver_sdk::request_mac_os_permissions().into(),
            ));
        }
        if slot.is_none() {
            *slot = Some(Desktop::new()?);
        }
        let desktop = slot.as_ref().unwrap();
        match req {
            Request::Apps => Ok(Reply::Apps(desktop.apps()?)),
            Request::Windows => {
                Access::WINDOWS.check(Access::current())?;
                Ok(Reply::Windows(desktop.windows(None)?))
            }
            Request::Locate {
                window,
                label,
                mode,
                image,
            } => {
                ensure!(
                    label.is_empty() || (!label.trim().is_empty() && label.len() <= 256),
                    "定位文字無效"
                );
                let mut frame = desktop.bind(&window, mode).locate(&label)?;
                if !image {
                    frame.image = None;
                }
                Ok(Reply::Frame(frame))
            }
            Request::Run { plan, detach } => {
                let window = plan.window.as_ref().context("缺少目標視窗")?;
                Access::live(Mode::Execute).check(Access::current())?;
                let mut live = desktop.bind(window, Mode::Execute);
                self.run(stream, &plan, detach, &mut live)?;
                Ok(Reply::Done)
            }
            _ => bail!("不支援的服務請求"),
        }
    }

    fn run(
        &self,
        stream: &mut UnixStream,
        plan: &Preview,
        detach: bool,
        driver: &mut dyn DesktopDriver,
    ) -> Result<()> {
        let cancel = Cancel::default();
        let mut control = stream.try_clone()?;
        *self.job.lock().unwrap() = JobState {
            status: Status {
                running: true,
                total: plan.actions.len(),
                message: "正在核對目標".into(),
                completed: 0,
            },
            cancel: cancel.clone(),
        };
        // The GUI can detach by closing the socket. Only an explicit cancel byte
        // stops a detached run. CLI disconnects (including Ctrl+C) cancel it.
        let stop = cancel.clone();
        let watcher = thread::spawn(move || {
            let mut byte = [0];
            loop {
                match control.read(&mut byte) {
                    Err(e)
                        if matches!(
                            e.kind(),
                            io::ErrorKind::Interrupted
                                | io::ErrorKind::WouldBlock
                                | io::ErrorKind::TimedOut
                        ) =>
                    {
                        continue;
                    }
                    Ok(1) => stop.request(),
                    _ if !detach => stop.request(),
                    _ => {}
                }
                break;
            }
        });
        let result = cancel.execute_live(plan, driver, &mut |progress| {
            let reply = {
                let mut job = self.job.lock().unwrap();
                let s = &mut job.status;
                match progress {
                    Progress::Sent(n) => {
                        s.completed = n;
                        s.message = "背景執行中".into();
                        if plan.actions[n - 1].point().is_some() {
                            Reply::Clicked(n)
                        } else {
                            Reply::KeySent(n)
                        }
                    }
                    Progress::Status(text) => {
                        s.message = text.clone();
                        Reply::Message(text)
                    }
                    _ => return,
                }
            };
            if ipc::send(stream, &reply, MAX_REPLY).is_err() && !detach {
                cancel.request();
            }
        });
        let _ = stream.shutdown(Shutdown::Read);
        let _ = watcher.join();
        let mut job = self.job.lock().unwrap();
        job.status.running = false;
        job.status.message = match &result {
            Ok(()) => "執行完畢".into(),
            Err(e) => format!("{e:#}"),
        };
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustomation::{
        planner::{Action, Point},
        run::{Frame, Window},
    };
    use std::io::Write;

    struct Grid {
        plan: Preview,
        clicked: usize,
        pause_after_first: bool,
    }

    impl Grid {
        fn new() -> Self {
            let anchor = Point { x: 25., y: 25. };
            Self {
                clicked: 0,
                pause_after_first: false,
                plan: Preview {
                    label: "Target".into(),
                    window: Some(Window {
                        id: 7,
                        pid: 9,
                        app: "Test".into(),
                        title: "Grid".into(),
                        bundle_id: None,
                        bounds: [0., 0., 100., 100.],
                    }),
                    frame: Frame {
                        width: 100,
                        height: 100,
                        anchor,
                        image: None,
                    },
                    actions: vec![
                        Action::Click(anchor),
                        Action::Click(Point { x: 50., y: 50. }),
                    ],
                },
            }
        }
    }
    impl DesktopDriver for Grid {
        fn window(&self) -> Option<&Window> {
            self.plan.window.as_ref()
        }
        fn locate(&mut self, _: &str) -> Result<Frame> {
            Ok(self.plan.frame.clone())
        }
        fn check_target(&mut self) -> Result<()> {
            Ok(())
        }
        fn click(&mut self, _: Point) -> Result<()> {
            self.clicked += 1;
            Ok(())
        }
        fn user_input_active(&self) -> bool {
            self.pause_after_first && self.clicked == 1
        }
    }

    #[test]
    fn closed_gui_keeps_the_whole_batch_alive() {
        let service = Service::default();
        let (mut server, gui) = UnixStream::pair().unwrap();
        drop(gui);
        let mut grid = Grid::new();
        service
            .run(&mut server, &grid.plan.clone(), true, &mut grid)
            .unwrap();
        let job = service.job.lock().unwrap();
        assert_eq!(grid.clicked, 2);
        assert_eq!(job.status.completed, 2);
        assert!(!job.status.running);
    }

    #[test]
    fn cli_disconnect_gui_stop_and_independent_stop_cancel_while_waiting() {
        for scenario in ["cli", "gui", "stop"] {
            let (mut server, mut client) = UnixStream::pair().unwrap();
            client
                .set_read_timeout(Some(Duration::from_secs(3)))
                .unwrap();
            let service = Arc::new(Service::default());
            let service_thread = service.clone();
            let mut grid = Grid::new();
            grid.pause_after_first = true;
            let handle = thread::spawn(move || {
                let result = service_thread.run(
                    &mut server,
                    &grid.plan.clone(),
                    scenario != "cli",
                    &mut grid,
                );
                (result, grid.clicked)
            });
            assert!(matches!(
                ipc::receive::<Reply>(&mut client, MAX_REPLY).unwrap(),
                Reply::Clicked(1)
            ));
            assert!(matches!(
                ipc::receive::<Reply>(&mut client, MAX_REPLY).unwrap(),
                Reply::Message(_)
            ));
            let mut control = UnixStream::pair().unwrap().0;
            assert!(
                matches!(service.handle(&mut control,Request::Status).unwrap(),Reply::Status(s) if s.running && s.completed==1)
            );
            match scenario {
                "cli" => drop(client),
                "gui" => client.write_all(&[1]).unwrap(),
                _ => {
                    service.handle(&mut control, Request::Stop).unwrap();
                }
            }
            for _ in 0..150 {
                if handle.is_finished() {
                    break;
                }
                thread::sleep(Duration::from_millis(10));
            }
            let finished = handle.is_finished();
            service.job.lock().unwrap().cancel.request();
            let (result, count) = handle.join().unwrap();
            assert!(finished && result.is_err() && count == 1, "{scenario}");
        }
    }

    #[test]
    fn single_owner_private_socket_and_exact_path_allow_list() {
        let temp = tempfile::Builder::new().tempdir_in("/private/tmp").unwrap();
        let dir = temp.path();
        fs::set_permissions(dir, fs::Permissions::from_mode(0o700)).unwrap();
        let (listener, lock) = listen(dir).unwrap();
        assert!(listen(dir).is_err());
        assert_eq!(
            fs::metadata(dir.join(ipc::SOCKET))
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o600
        );
        let mut stream = UnixStream::connect(dir.join(ipc::SOCKET)).unwrap();
        let (mut peer, _) = listener.accept().unwrap();
        let path = ipc::peer_path(&peer).unwrap();
        assert_eq!(path, std::env::current_exe().unwrap());
        assert!(authorized(dir, &path).is_err());
        fs::write(dir.join("clients"), format!("{}\n", path.display())).unwrap();
        authorized(dir, &path).unwrap();
        assert!(authorized(dir, &path.with_extension("copy")).is_err());
        peer.set_nonblocking(false).unwrap();
        let reader = thread::spawn(move || ipc::receive::<Reply>(&mut stream, MAX_REPLY).unwrap());
        ipc::send(&mut peer, &Reply::Message("x".repeat(2_000_000)), MAX_REPLY).unwrap();
        assert!(matches!(reader.join().unwrap(),Reply::Message(msg) if msg.len()==2_000_000));
        drop(listener);
        drop(lock);
        let _replacement = listen(dir).unwrap();
    }
}
