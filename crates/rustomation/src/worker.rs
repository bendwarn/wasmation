//! One worker serializes Cargo, Wasmtime and service requests. Cancellation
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
    #[cfg(target_os = "macos")]
    Permissions {
        request: bool,
    },
    Windows,
    Run {
        job: Job,
        target: Target,
    },
}

pub enum Event {
    #[cfg(target_os = "macos")]
    Permissions(Result<crate::permissions::Access>),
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
                #[cfg(target_os = "macos")]
                Command::Permissions { request } => {
                    Event::Permissions(crate::client::access(request))
                }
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
}

impl Worker {
    #[cfg(target_os = "macos")]
    fn windows(&mut self) -> Result<Vec<Window>> {
        crate::client::windows()
    }

    #[cfg(not(target_os = "macos"))]
    fn windows(&mut self) -> Result<Vec<Window>> {
        anyhow::bail!("目前只有 macOS 支援操作真實視窗")
    }

    fn run(&mut self, job: Job, target: Target, events: &UnboundedSender<Event>) -> Result<()> {
        let cache = cache_dir()?;
        if self.runtime.is_none() {
            self.runtime = Some(Runtime::with_cache(&cache)?);
        }
        let rt = self.runtime.as_ref().unwrap();
        let report = |progress| {
            let starting = matches!(progress, Progress::Dispatching);
            if events.send(Event::Update(progress)).is_err() {
                job.cancel.client_closed();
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
        #[cfg(target_os = "macos")]
        {
            let window = match target {
                Target::Window(window) => window,
                Target::Script => {
                    let rule = prepared.target.as_ref().ok_or_else(|| {
                        anyhow::anyhow!("腳本未宣告 target()，請選擇視窗或加入視窗條件")
                    })?;
                    rule.resolve(&self.windows()?)?.clone()
                }
            };
            let mut live = crate::client::Remote {
                window,
                mode: job.mode,
                gui: true,
            };
            job.run_prepared(prepared, &mut live, report)
        }
        #[cfg(not(target_os = "macos"))]
        anyhow::bail!("目前只有 macOS 支援操作真實視窗")
    }
}
