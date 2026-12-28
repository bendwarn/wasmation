use super::*;

impl Job {
    fn run(
        &self,
        rt: &Runtime,
        cache: &Path,
        driver: &mut dyn DesktopDriver,
        mut report: impl FnMut(Progress),
    ) -> Result<()> {
        let script = self.prepare(rt, cache, &mut report)?;
        self.run_prepared(script, driver, report)
    }
}

#[derive(Default)]
struct Recorder {
    window: Option<Window>,
    sent: Vec<Point>,
    invalid_after: Option<usize>,
    uncertain: bool,
    busy_samples: std::cell::Cell<usize>,
    moved: bool,
    locations: usize,
}

impl DesktopDriver for Recorder {
    fn window(&self) -> Option<&Window> {
        self.window.as_ref()
    }

    fn locate(&mut self, label: &str) -> Result<Frame> {
        ensure!(label == "武器", "unexpected label");
        self.locations += 1;
        let mut frame = test_frame();
        if self.moved {
            frame.anchor.x += 5.;
        }
        Ok(frame)
    }

    fn user_input_active(&self) -> bool {
        let samples = self.busy_samples.get();
        self.busy_samples.set(samples.saturating_sub(1));
        samples != 0
    }

    fn check_target(&mut self) -> Result<()> {
        ensure!(self.invalid_after != Some(self.sent.len()), "target lost");
        Ok(())
    }

    fn click(&mut self, p: Point) -> Result<()> {
        self.sent.push(p);
        ensure!(!self.uncertain, "unconfirmed");
        Ok(())
    }
}

fn sample_job() -> Job {
    Job {
        source: Source::Rust(compiler::EXAMPLE.into()),
        mode: Mode::Execute,
        cancel: Cancel::default(),
        prior: None,
    }
}

fn two_points() -> Arc<Preview> {
    Arc::new(Preview {
        window: None,
        label: "武器".into(),
        frame: test_frame(),
        points: vec![Point { x: 0., y: 0. }, Point { x: 10., y: 10. }],
    })
}

#[test]
fn validates_entire_plan_before_dispatch() {
    let p = Point { x: 1., y: 2. };
    assert!(validate(&[p], 10, 10).is_ok());
    assert!(validate(&[], 10, 10).is_err());
    assert!(validate(&[p; 257], 10, 10).is_err());
    for x in [f64::NAN, f64::INFINITY, -0.01, 10., 1.5] {
        assert!(validate(&[p, Point { x, y: p.y }], 10, 10).is_err());
    }
}

#[test]
fn preview_and_stale_target_never_click() {
    let mut job = sample_job();
    let mut driver = Recorder::default();
    job.mode = Mode::Preview;
    job.dispatch(two_points(), &mut driver, &mut |event| {
        assert!(!matches!(event, Progress::Dispatching))
    })
    .unwrap();
    job.prior = Some(two_points());
    job.mode = Mode::Execute;
    let mut moved = two_points();
    Arc::make_mut(&mut moved).frame.anchor.x += 2.;
    let mut refreshed = false;
    assert!(
        job.dispatch(moved, &mut driver, &mut |event| {
            assert!(!matches!(event, Progress::Dispatching));
            if let Progress::Plan(_) = event {
                refreshed = true;
            }
        })
        .is_err()
    );
    assert!(refreshed && driver.sent.is_empty());
}

#[test]
fn stop_blocks_remaining_clicks() {
    let job = sample_job();
    let mut driver = Recorder::default();
    let result = job.dispatch(two_points(), &mut driver, &mut |e| {
        if matches!(e, Progress::Clicked(1)) {
            job.cancel.request();
        }
    });
    assert!(result.is_err());
    assert_eq!(driver.sent.len(), 1);
    assert!(
        job.dispatch(two_points(), &mut driver, &mut |_| {})
            .is_err()
    );
    assert_eq!(driver.sent.len(), 1);
}

#[test]
fn lost_window_or_uncertain_delivery_ends_the_run_without_retry() {
    for uncertain in [false, true] {
        let mut driver = Recorder {
            uncertain,
            invalid_after: Some(1),
            ..Default::default()
        };
        let mut confirmed = 0;
        let result = sample_job().dispatch(two_points(), &mut driver, &mut |event| {
            if let Progress::Clicked(n) = event {
                confirmed = n;
            }
        });
        assert!(result.is_err());
        assert_eq!(driver.sent.len(), 1);
        assert_eq!(confirmed, usize::from(!uncertain));
    }
}

#[test]
fn rejects_wrong_component_and_unknown_label() {
    assert!(Runtime::new().unwrap().load(b"not wasm").is_err());
    assert!(Recorder::default().locate("找不到").is_err());
}

#[test]
fn rust_wasm_roundtrip_cache_diagnostics_and_fuel() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let cache = dir.path();
    let runtime = Runtime::new()?;
    let mut job = sample_job();
    let target = Window {
        pid: 37,
        id: 123,
        app: "Brave Browser".into(),
        title: "神姬計劃X - Johren".into(),
        bundle_id: Some("com.brave.Browser".into()),
        bounds: [0., 0., 1440., 900.],
    };
    let mut driver = Recorder {
        window: Some(target.clone()),
        ..Default::default()
    };

    job.mode = Mode::Preview;
    let mut prior = None;
    job.run(&runtime, cache, &mut driver, |event| {
        if let Progress::Plan(p) = event {
            prior = Some(p);
        }
    })?;
    assert!(driver.sent.is_empty());
    assert_eq!(prior.as_ref().unwrap().window.as_ref(), Some(&target));
    assert_eq!(prior.as_ref().unwrap().points.len(), 18);
    let artifact = compiler::build(cache, compiler::EXAMPLE, &job.cancel)?;
    assert!(artifact.cached);
    let rule = runtime
        .load(&artifact.bytes)?
        .target
        .context("missing Brave target")?;
    assert_eq!(rule.bundle_id.as_deref(), Some("com.brave.Browser"));
    assert_eq!(rule.title_contains.as_deref(), Some("神姬計劃X"));

    job.mode = Mode::Execute;
    job.prior = prior;
    job.source = Source::Component(artifact.bytes);
    job.run(&runtime, cache, &mut driver, |_| {})?;
    assert_eq!(driver.sent.len(), 18);
    for (i, p) in driver.sent.drain(..).enumerate() {
        assert_eq!(
            (p.x, p.y),
            (240. + (i % 6) as f64 * 249., 445. + (i / 6) as f64 * 249.)
        );
    }

    job.source = Source::Rust(compiler::EXAMPLE.replace("249.0", "225.0"));
    let err = job.run(&runtime, cache, &mut driver, |_| {}).unwrap_err();
    assert!(err.to_string().contains("已變更"));

    // A manual window choice must still satisfy the compiled selector even
    // when there is no previous preview to compare against.
    job.prior = None;
    driver.window.as_mut().unwrap().title = "Other tab".into();
    job.source = Source::Rust(compiler::EXAMPLE.into());
    let err = job.run(&runtime, cache, &mut driver, |_| {}).unwrap_err();
    assert!(err.to_string().contains("target()"));
    assert!(driver.sent.is_empty());
    driver.window = None;
    let err = job.run(&runtime, cache, &mut driver, |_| {}).unwrap_err();
    assert!(err.to_string().contains("實際視窗"));
    assert!(driver.sent.is_empty());
    driver.window = Some(target);

    job.source = Source::Rust("pub fn broken() { missing_fn() }".into());
    let err = job.run(&runtime, cache, &mut driver, |_| {}).unwrap_err();
    assert!(err.to_string().contains("第 1 行"));
    job.source =
        Source::Rust(compiler::EXAMPLE.replace("let mut points =", "loop {} let mut points ="));
    let err = job.run(&runtime, cache, &mut driver, |_| {}).unwrap_err();
    assert!(format!("{err:#}").contains("fuel"), "{err:#}");
    assert!(driver.sent.is_empty());
    Ok(())
}

#[test]
fn preview_cannot_move_to_another_window_with_identical_pixels() {
    let mut before = two_points();
    Arc::make_mut(&mut before).window = Some(Window {
        id: 1,
        pid: 2,
        app: "Test".into(),
        title: "Same".into(),
        bundle_id: None,
        bounds: [0., 0., 800., 600.],
    });
    let mut after = before.clone();
    Arc::make_mut(&mut after).window.as_mut().unwrap().id = 3;
    let mut job = sample_job();
    job.prior = Some(before);
    let mut driver = Recorder::default();
    assert!(job.dispatch(after, &mut driver, &mut |_| {}).is_err());
    assert!(driver.sent.is_empty());
}

#[test]
fn input_pauses_the_next_point_and_rechecks_the_anchor_before_resuming() {
    for moved in [false, true] {
        let mut driver = Recorder {
            busy_samples: 1.into(),
            moved,
            ..Default::default()
        };
        let mut events = vec![];
        let outcome = sample_job().dispatch(two_points(), &mut driver, &mut |event| {
            events.push(match event {
                Progress::Plan(_) => "plan",
                Progress::Dispatching => "start",
                Progress::Status(_) => "status",
                Progress::Clicked(_) => "click",
            });
        });
        assert_eq!(driver.locations, 1);
        if moved {
            assert!(outcome.is_err());
            assert!(driver.sent.is_empty());
            assert_eq!(events, ["plan", "start", "status"]);
        } else {
            outcome.unwrap();
            assert_eq!(driver.sent.len(), 2);
            assert_eq!(
                events,
                ["plan", "start", "status", "status", "click", "click"]
            );
        }
    }
}

#[test]
fn cancellation_during_manual_input_prevents_relocating_or_clicking() {
    let job = sample_job();
    let mut driver = Recorder {
        busy_samples: 2.into(),
        ..Default::default()
    };
    let result = job.dispatch(two_points(), &mut driver, &mut |event| {
        if matches!(event, Progress::Status(_)) {
            job.cancel.request();
        }
    });
    assert!(result.is_err());
    assert_eq!(driver.locations, 0);
    assert!(driver.sent.is_empty());
}

#[test]
fn closing_editor_cancels_build_but_explicit_stop_always_wins() {
    let pending = Cancel::default();
    pending.client_closed();
    assert!(pending.hand_off().is_err());
    let submitted = Cancel::default();
    submitted.hand_off().unwrap();
    submitted.client_closed();
    assert!(!submitted.requested());
    submitted.request();
    assert!(submitted.requested());
}

#[test]
fn service_rechecks_received_plan_before_clicking() {
    let window = Window {
        pid: 1,
        id: 2,
        title: "title".into(),
        app: "app".into(),
        bundle_id: None,
        bounds: [0., 0., 100., 100.],
    };
    let mut plan = (*two_points()).clone();
    plan.window = Some(window.clone());
    let mut driver = Recorder {
        window: Some(window),
        moved: true,
        ..Default::default()
    };
    let cancel = Cancel::default();
    assert!(
        cancel
            .execute_live(&plan, &mut driver, &mut |_| {})
            .is_err()
    );
    driver.moved = false;
    plan.points[1].x = 9999.;
    assert!(
        cancel
            .execute_live(&plan, &mut driver, &mut |_| {})
            .is_err()
    );
    assert!(driver.sent.is_empty());
    plan.points[1].x = 10.;
    cancel
        .execute_live(&plan, &mut driver, &mut |_| {})
        .unwrap();
    assert_eq!(driver.sent.len(), 2);
}
