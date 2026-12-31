//! A single desktop operation at a time, with an independent control path.
use crate::desktop::{self, Desktop};
use anyhow::{Context, Result, bail, ensure};
use rustomation::{
    ipc::{self, MAX_REPLY, MAX_REQUEST, Reply, Request, Status},
    permissions::Access,
    planner::Action,
    run::{Anchor, Cancel, DesktopDriver, Mode, Preview, Progress, Window},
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
        Arc, Mutex, TryLockError,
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

struct ServiceLock(File);

impl Drop for ServiceLock {
    fn drop(&mut self) {
        // A child in the middle of spawning can briefly hold the same file
        // description. Release the lock when the service owner finishes.
        let _ = self.0.unlock();
    }
}

fn listen(dir: &Path) -> Result<(UnixListener, ServiceLock)> {
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)?;
    let lock = lock_service(dir)?;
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

fn lock_service(dir: &Path) -> Result<ServiceLock> {
    ipc::check_directory(dir)?;
    let lock = File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(dir.join("service.lock"))?;
    lock.try_lock()
        .context("請先用 rustomation service shutdown 結束閒置服務")?;
    Ok(ServiceLock(lock))
}

pub(crate) fn install_bundle(dir: &Path, bundle: &Path, app: &Path, update: bool) -> Result<bool> {
    let _lock = lock_service(dir)?;
    let staging = bundle.parent().context("缺少服務暫存目錄")?;
    ensure!(
        staging.parent() == app.parent()
            && bundle.file_name() == app.file_name()
            && bundle.is_dir()
            && !bundle.is_symlink()
            && !staging.is_symlink()
            && !app.is_symlink(),
        "服務套件的暫存位置無效"
    );
    let backup = staging.join("previous-service-backup");
    ensure!(
        !backup.exists() && !backup.is_symlink(),
        "服務備份位置已存在"
    );
    let had_app = app.is_dir();
    if had_app && !update {
        return Ok(false);
    }
    if had_app {
        fs::rename(app, &backup).context("無法備份已安裝的服務")?;
    }
    if let Err(error) = fs::rename(bundle, app) {
        if had_app {
            fs::rename(&backup, app).with_context(|| {
                format!("安裝失敗（{error}），無法還原服務備份 {}", backup.display())
            })?;
        }
        return Err(error).context("無法安裝服務套件");
    }
    Ok(true)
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
            _ => {}
        }
        let mut slot = match self.desktop.try_lock() {
            Ok(slot) => slot,
            Err(TryLockError::WouldBlock)
                if matches!(req, Request::Permissions { request: false }) =>
            {
                // A permission check must not wait for an active desktop job.
                return Ok(Reply::Permissions(desktop::permissions(false)?));
            }
            Err(_) => bail!("服務忙碌中，請稍後再試"),
        };
        ensure!(!self.closing.load(Ordering::Acquire), "服務正在結束");
        if matches!(req, Request::Shutdown) {
            self.closing.store(true, Ordering::Release);
            return Ok(Reply::Done);
        }
        if matches!(req, Request::Permissions { request: true }) {
            return Ok(Reply::Permissions(desktop::permissions(true)?));
        }
        if slot.is_none() {
            *slot = Some(Desktop::new()?);
        }
        let desktop = slot.as_mut().unwrap();
        match req {
            Request::Permissions { request: false } => {
                Ok(Reply::Permissions(desktop.prepare_access()?))
            }
            Request::Apps => Ok(Reply::Apps(desktop.apps()?)),
            Request::Windows => {
                Access::WINDOWS.check(desktop.prepare_access()?)?;
                Ok(Reply::Windows(desktop.windows(None)?))
            }
            Request::Locate {
                window,
                label,
                mode,
                image,
            } => locate(
                desktop,
                stream,
                &window,
                Anchor::new(&label, None)?,
                mode,
                image,
            ),
            Request::LocateImage {
                window,
                reference,
                mode,
                image,
            } => locate(
                desktop,
                stream,
                &window,
                Anchor::Image(&reference),
                mode,
                image,
            ),
            Request::Run { plan, detach } | Request::RunImage { plan, detach } => {
                let window = plan.window.as_ref().context("缺少目標視窗")?;
                Access::live(Mode::Execute).check(desktop.prepare_access()?)?;
                let mut live = desktop.bind(window, Mode::Execute);
                if !detach {
                    live.hide_cli_cursor()?;
                }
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
        *self.job.lock().unwrap() = JobState {
            status: Status {
                running: true,
                total: plan.actions.len(),
                message: "正在核對目標".into(),
                completed: 0,
            },
            cancel: cancel.clone(),
        };
        let result = with_cancel_listener(stream, &cancel, detach, |stream| {
            cancel.execute_live(plan, driver, &mut |progress| {
                let reply = {
                    let mut job = self.job.lock().unwrap();
                    let s = &mut job.status;
                    match progress {
                        Progress::Sent(n) => {
                            s.completed = n;
                            s.message = "背景執行中".into();
                            match plan.actions[n - 1] {
                                Action::Click(_) | Action::DoubleClick(_) => Reply::Clicked(n),
                                Action::PressKey(_) | Action::TypeText(_) => Reply::KeySent(n),
                                Action::Scroll(_) | Action::Drag(_) | Action::SetValue(_) => {
                                    Reply::ActionSent(n)
                                }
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
            })
        });
        let mut job = self.job.lock().unwrap();
        job.status.running = false;
        job.status.message = match &result {
            Ok(()) => "執行完畢".into(),
            Err(e) => format!("{e:#}"),
        };
        result
    }
}

fn locate(
    desktop: &mut Desktop,
    stream: &mut UnixStream,
    window: &Window,
    anchor: Anchor<'_>,
    mode: Mode,
    image: bool,
) -> Result<Reply> {
    let cancel = Cancel::default();
    let mut frame = with_cancel_listener(stream, &cancel, true, |_| {
        Access::live(mode).check(desktop.prepare_access()?)?;
        desktop.bind(window, mode).locate(anchor, &cancel)
    })?;
    if !image {
        frame.image = None;
    }
    Ok(Reply::Frame(frame))
}

fn with_cancel_listener<T>(
    stream: &mut UnixStream,
    cancel: &Cancel,
    detach: bool,
    work: impl FnOnce(&mut UnixStream) -> Result<T>,
) -> Result<T> {
    let mut control = stream.try_clone()?;
    // Detached v1 clients can close the socket without stopping the run.
    // For attached clients, both an explicit cancel byte and EOF cancel it.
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
    let result = work(stream);
    let _ = stream.shutdown(Shutdown::Read);
    let _ = watcher.join();
    result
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
                    anchor_image: None,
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
        fn locate(&mut self, _: Anchor<'_>, _: &Cancel) -> Result<Frame> {
            Ok(self.plan.frame.clone())
        }
        fn check_target(&mut self) -> Result<()> {
            Ok(())
        }
        fn dispatch_action(&mut self, _: &Action, cancel: &Cancel) -> Result<()> {
            cancel.check()?;
            self.clicked += 1;
            Ok(())
        }
        fn user_input_active(&self) -> bool {
            self.pause_after_first && self.clicked == 1
        }
    }

    #[test]
    fn detached_job_survives_client_disconnect() {
        let service = Service::default();
        let (mut server, client) = UnixStream::pair().unwrap();
        drop(client);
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
    fn disconnect_cancel_byte_and_independent_stop_cancel_while_waiting() {
        for scenario in ["disconnect", "cancel-byte", "stop"] {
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
                    scenario != "disconnect",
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
                "disconnect" => drop(client),
                "cancel-byte" => client.write_all(&[1]).unwrap(),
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

    #[test]
    fn installation_respects_live_lock_and_accepts_stale_socket() -> Result<()> {
        let temp = tempfile::Builder::new().tempdir_in("/private/tmp")?;
        let dir = temp.path().join("state");
        let app = temp.path().join("Rustomation Service.app");
        let staging = temp.path().join("staging");
        let bundle = staging.join(app.file_name().unwrap());
        fs::create_dir(&app)?;
        fs::create_dir_all(&bundle)?;
        fs::write(app.join("version"), "old")?;
        fs::write(bundle.join("version"), "new")?;

        let (listener, lock) = listen(&dir)?;
        assert!(install_bundle(&dir, &bundle, &app, true).is_err());
        assert_eq!(fs::read_to_string(app.join("version"))?, "old");
        drop(listener);
        drop(lock);
        assert!(dir.join(ipc::SOCKET).exists());

        assert!(!install_bundle(&dir, &bundle, &app, false)?);
        assert_eq!(fs::read_to_string(app.join("version"))?, "old");
        assert!(install_bundle(&dir, &bundle, &app, true)?);
        assert_eq!(fs::read_to_string(app.join("version"))?, "new");
        assert_eq!(
            fs::read_to_string(staging.join("previous-service-backup/version"))?,
            "old"
        );
        let _service = listen(&dir)?;
        Ok(())
    }

    #[test]
    fn explicit_stop_reaches_the_locator() -> Result<()> {
        let (mut client, mut service) = UnixStream::pair()?;
        let locator = thread::spawn(move || {
            let cancel = Cancel::default();
            with_cancel_listener(&mut service, &cancel, true, |_| {
                let started = std::time::Instant::now();
                while !cancel.requested() && started.elapsed() < Duration::from_secs(1) {
                    thread::sleep(Duration::from_millis(5));
                }
                Ok(cancel.requested())
            })
        });
        client.write_all(&[1])?;
        assert!(locator.join().unwrap()?);
        Ok(())
    }
}
