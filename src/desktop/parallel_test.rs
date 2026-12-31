//! Run only in a dedicated desktop with cargo dev parallel-test --isolated-session.
use super::*;
use std::{
    env, fs,
    path::{Path, PathBuf},
    process::{Child, Command},
    thread,
    time::Instant,
};

#[derive(Deserialize)]
struct State {
    text: String,
    clicks: usize,
    sent: usize,
    lost_focus: bool,
}

struct Fixture {
    child: Child,
    state: PathBuf,
}

impl Fixture {
    fn launch(binary: &Path, directory: &Path, role: &str) -> Result<Self> {
        let state = directory.join(format!("{role}.json"));
        let child = Command::new(binary).arg(role).arg(&state).spawn()?;
        Ok(Self { child, state })
    }

    fn wait_for(&mut self, ready: impl Fn(&State) -> bool) -> Result<State> {
        let start = Instant::now();
        loop {
            if let Ok(data) = fs::read(&self.state) {
                let state = serde_json::from_slice(&data)?;
                if ready(&state) {
                    return Ok(state);
                }
                ensure!(!state.lost_focus, "foreground fixture lost keyboard focus");
            }
            ensure!(self.child.try_wait()?.is_none(), "fixture exited");
            ensure!(
                start.elapsed() < Duration::from_secs(5),
                "fixture {} did not receive expected input",
                self.state.display()
            );
            thread::sleep(Duration::from_millis(20));
        }
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[test]
#[ignore = "Requires a dedicated logged-in desktop and input permission for the foreground fixture"]
fn background_routes_under_foreground_input() -> Result<()> {
    let fixture = env::var_os("RUSTOMATION_PARALLEL_FIXTURE")
        .context("run cargo dev parallel-test --isolated-session")?;
    let mut failures = Vec::new();
    for route in ["click", "press_key", "type_text"] {
        match probe(Path::new(&fixture), route) {
            Ok(()) => println!("{route}: reached only the background fixture"),
            Err(error) => failures.push(format!("{route}: {error:#}")),
        }
    }
    ensure!(failures.is_empty(), "{}", failures.join("\n"));
    Ok(())
}

fn probe(binary: &Path, route: &str) -> Result<()> {
    let state = tempfile::tempdir()?;
    let mut background = Fixture::launch(binary, state.path(), "background")?;
    background.wait_for(|_| true)?;
    let mut foreground = Fixture::launch(binary, state.path(), "foreground")?;
    foreground.wait_for(|state| state.text.len() >= 4)?;
    let mut desktop = Desktop::new()?;
    let target = desktop
        .windows(Some(background.child.id()))?
        .into_iter()
        .find(|window| {
            window.pid == background.child.id() && window.title == "Rustomation Parallel Background"
        })
        .context("Cua did not find the dedicated background fixture")?;
    let cancel = Cancel::default();
    let mut live = desktop.bind(&target, Mode::Execute);
    let action = match route {
        "click" => Action::Click(
            live.locate(Anchor::Text("Parallel button"), &cancel)?
                .anchor,
        ),
        "press_key" => Action::PressKey("x".into()),
        _ => Action::TypeText("automation".into()),
    };

    // Probe the actual Cua route independently of the production idle gate.
    let before = foreground.wait_for(|_| true)?;
    for _ in 0..3 {
        live.dispatch_action(&action, &cancel)?;
    }
    let during = foreground.wait_for(|_| true)?;
    let target = background.wait_for(|state| match route {
        "click" => state.clicks == 3,
        "press_key" => state.text == "xxx",
        _ => state.text == "automation".repeat(3),
    })?;
    ensure!(
        !during.lost_focus
            && during.sent > before.sent
            && during.text.len() > before.text.len()
            && during.text.bytes().all(|byte| byte == b'f')
            && during.clicks == 0,
        "foreground fixture did not keep receiving only its own input during dispatch"
    );
    ensure!(
        !target.text.contains('f'),
        "foreground input reached the background fixture"
    );
    Ok(())
}
