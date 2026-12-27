//! One worker serializes Cargo, Wasmtime and native window access. Cancellation
//! bypasses its queue so a long build cannot block the Stop button.
use crate::{
    cache_dir,
    planner::Runtime,
    run::{Job, Progress, Target, Window},
};
use anyhow::Result;
use std::sync::mpsc;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};

pub enum Command {
    Windows,
    Run { job: Job, target: Target },
}

pub enum Event {
    Windows(Result<Vec<Window>>),
    Update(Progress),
    Finished(Result<()>),
}

pub fn start() -> (mpsc::Sender<Command>, UnboundedReceiver<Event>) {
    let (commands, rx) = mpsc::channel();
    let (events, updates) = unbounded_channel();
    std::thread::spawn(move || {
        let mut worker = Worker::default();
        for command in rx {
            let event = match command {
                Command::Windows => Event::Windows(worker.windows()),
                Command::Run { job, target } => Event::Finished(worker.run(job, target, &events)),
            };
            if events.send(event).is_err() {
                break;
            }
        }
    });
    (commands, updates)
}

#[derive(Default)]
struct Worker {
    runtime: Option<Runtime>,
    #[cfg(target_os = "macos")]
    desktop: Option<crate::desktop::Desktop>,
}

impl Worker {
    #[cfg(target_os = "macos")]
    fn windows(&mut self) -> Result<Vec<Window>> {
        use crate::permissions::Access;
        Access::WINDOWS.check(Access::current())?;
        if self.desktop.is_none() {
            self.desktop = Some(crate::desktop::Desktop::new()?);
        }
        self.desktop.as_ref().unwrap().windows(None)
    }

    #[cfg(not(target_os = "macos"))]
    fn windows(&mut self) -> Result<Vec<Window>> {
        anyhow::bail!("目前只有 macOS 支援操作真實視窗")
    }

    fn run(&mut self, job: Job, target: Target, events: &UnboundedSender<Event>) -> Result<()> {
        if self.runtime.is_none() {
            self.runtime = Some(Runtime::new()?);
        }
        let rt = self.runtime.as_ref().unwrap();
        let cache = cache_dir()?;
        let report = |progress| {
            let starting = matches!(progress, Progress::Dispatching);
            if events.send(Event::Update(progress)).is_err() {
                job.cancel.request();
            } else if starting {
                // Leave time for the Dock animation and key-window transition
                // before the first input check. Never block the UI thread.
                for _ in 0..9 {
                    if job.cancel.requested() {
                        break;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(50));
                }
            }
        };
        let prepared = job.prepare(rt, &cache, report)?;
        match target {
            #[cfg(target_os = "macos")]
            Target::Script => {
                let rule = prepared.target.as_ref().ok_or_else(|| {
                    anyhow::anyhow!("腳本未宣告 target()，請選擇視窗或加入視窗條件")
                })?;
                use crate::permissions::Access;
                Access::live(job.mode).check(Access::current())?;
                let windows = self.windows()?;
                let window = rule.resolve(&windows)?;
                job.run_prepared(prepared, &mut self.live(window, job.mode)?, report)
            }
            #[cfg(target_os = "macos")]
            Target::Window(w) => job.run_prepared(prepared, &mut self.live(&w, job.mode)?, report),
            #[cfg(not(target_os = "macos"))]
            _ => anyhow::bail!("目前只有 macOS 支援操作真實視窗"),
        }
    }

    #[cfg(target_os = "macos")]
    fn live<'a>(
        &'a self,
        w: &'a Window,
        mode: crate::run::Mode,
    ) -> Result<crate::desktop::LiveWindow<'a>> {
        self.desktop
            .as_ref()
            .map(|d| d.bind(w, mode))
            .ok_or_else(|| anyhow::anyhow!("請先重新整理視窗"))
    }
}
