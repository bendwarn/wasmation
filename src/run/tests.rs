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
    operations: Vec<String>,
    invalid_after: Option<usize>,
    uncertain: bool,
    busy_samples: std::cell::Cell<usize>,
    input_during_check_at: Option<usize>,
    moved: bool,
    locations: usize,
    image_locations: usize,
    frames: std::collections::VecDeque<Frame>,
}

impl DesktopDriver for Recorder {
    fn window(&self) -> Option<&Window> {
        self.window.as_ref()
    }

    fn locate(&mut self, anchor: Anchor<'_>, _: &Cancel) -> Result<Frame> {
        match anchor {
            Anchor::Text(label) => ensure!(label == "搜尋" || label.is_empty(), "unexpected label"),
            Anchor::Image(_) => self.image_locations += 1,
        }
        self.locations += 1;
        if let Some(frame) = self.frames.pop_front() {
            return Ok(frame);
        }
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
        if self.input_during_check_at == Some(self.operations.len()) {
            self.input_during_check_at = None;
            self.busy_samples.set(1);
            anyhow::bail!("target unavailable during focus switch");
        }
        ensure!(
            self.invalid_after != Some(self.operations.len()),
            "target lost"
        );
        Ok(())
    }

    fn dispatch_action(&mut self, action: &Action, cancel: &Cancel) -> Result<()> {
        cancel.check()?;
        match action {
            Action::PressKey(key) => self.operations.push(format!("press:{key}")),
            Action::TypeText(text) => self.operations.push(format!("text:{text}")),
            Action::Click(point) => {
                self.operations.push("click".into());
                self.sent.push(*point);
                ensure!(!self.uncertain, "unconfirmed");
            }
            Action::DoubleClick(_) => self.operations.push("double_click".into()),
            Action::Scroll(_) => self.operations.push("scroll".into()),
            Action::Drag(_) => self.operations.push("drag".into()),
            Action::SetValue(_) => self.operations.push("set_value".into()),
        }
        Ok(())
    }
}

fn sample_job() -> Job {
    Job {
        source: Source::Rust(CLICK_SCRIPT.into()),
        mode: Mode::Execute,
        cancel: Cancel::default(),
        prior: None,
    }
}

const CLICK_SCRIPT: &str = r#"
    use super::Point;

    pub fn target() -> WindowSelector {
        WindowSelector::new().bundle_id("dev.example.form").title_contains("Preview")
    }

    pub fn anchor_text() -> String { "搜尋".into() }

    pub fn plan(p: Point, _: u32, _: u32) -> Result<Vec<Point>, String> {
        Ok(vec![p, Point { x: p.x + 10.0, y: p.y }])
    }
"#;

fn two_points() -> Arc<Preview> {
    Arc::new(Preview {
        window: None,
        label: "搜尋".into(),
        anchor_image: None,
        frame: test_frame(),
        actions: vec![
            Action::Click(Point { x: 0., y: 0. }),
            Action::Click(Point { x: 10., y: 10. }),
        ],
    })
}

#[test]
fn validates_entire_plan_before_dispatch() {
    let p = Point { x: 1., y: 2. };
    assert!(validate(&[Action::Click(p)], 10, 10, true).is_ok());
    assert!(validate(&[], 10, 10, true).is_err());
    assert!(validate(&vec![Action::Click(p); 257], 10, 10, true).is_err());
    for x in [f64::NAN, f64::INFINITY, -0.01, 10., 1.5] {
        assert!(
            validate(
                &[Action::Click(p), Action::Click(Point { x, y: p.y })],
                10,
                10,
                true
            )
            .is_err()
        );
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
        if matches!(e, Progress::Sent(1)) {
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
            if let Progress::Sent(n) = event {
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
    assert!(
        Recorder::default()
            .locate(Anchor::Text("找不到"), &Cancel::default())
            .is_err()
    );
}

#[test]
fn image_callback_survives_the_component_and_plan_round_trip() -> Result<()> {
    let sample = image::GrayImage::from_fn(4, 4, |x, y| image::Luma([((x + y) * 30) as u8]));
    let mut png = std::io::Cursor::new(Vec::new());
    sample.write_to(&mut png, ImageFormat::Png)?;
    let source = format!(
        "pub fn anchor_image() -> Vec<u8> {{ vec!{:?} }}\n\
         use super::Point;\n\
         pub fn plan(p: Point, _: u32, _: u32) -> Result<Vec<Point>, String> {{ Ok(vec![p]) }}",
        png.into_inner(),
    );
    let window = Window {
        pid: 41,
        id: 42,
        title: "Demo".into(),
        app: "Test".into(),
        bundle_id: None,
        bounds: [0., 0., 2880., 1800.],
    };
    let mut driver = Recorder {
        window: Some(window),
        ..Recorder::default()
    };
    let job = Job {
        source: Source::Rust(source),
        mode: Mode::Preview,
        ..sample_job()
    };
    let cache = tempfile::tempdir()?;
    let mut plan = None;
    job.run(&Runtime::new()?, cache.path(), &mut driver, |event| {
        if let Progress::Plan(value) = event {
            plan = Some(value);
        }
    })?;
    let plan = plan.context("missing plan")?;
    let decoded: Preview = serde_json::from_slice(&serde_json::to_vec(&*plan)?)?;
    assert!(plan.matches(&decoded));
    assert!(decoded.label.is_empty());
    job.cancel
        .execute_live(&decoded, &mut driver, &mut |_| {})?;
    assert_eq!(driver.image_locations, 2);
    assert_eq!(driver.sent.len(), 1);
    Ok(())
}

#[test]
fn rust_wasm_roundtrip_cache_diagnostics_and_fuel() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let cache = dir.path();
    let runtime = Runtime::with_cache(cache)?;
    let mut job = sample_job();
    let target = Window {
        pid: 37,
        id: 123,
        app: "Test Form".into(),
        title: "Preview - Test Form".into(),
        bundle_id: Some("dev.example.form".into()),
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
    assert_eq!(prior.as_ref().unwrap().actions.len(), 2);
    let artifact = compiler::build(cache, CLICK_SCRIPT, &job.cancel)?;
    assert!(artifact.cached);
    let rule = runtime
        .load(&artifact.bytes)?
        .target
        .context("missing test form target")?;
    assert_eq!(rule.bundle_id.as_deref(), Some("dev.example.form"));
    assert_eq!(rule.title_contains.as_deref(), Some("Preview"));

    job.mode = Mode::Execute;
    job.prior = prior;
    job.source = Source::Component(artifact.bytes);
    job.run(&runtime, cache, &mut driver, |_| {})?;
    assert_eq!(
        driver
            .sent
            .drain(..)
            .map(|p| (p.x, p.y))
            .collect::<Vec<_>>(),
        [(300., 200.), (310., 200.)]
    );

    job.source = Source::Rust(CLICK_SCRIPT.replace("10.0", "20.0"));
    let err = job.run(&runtime, cache, &mut driver, |_| {}).unwrap_err();
    assert!(err.to_string().contains("已變更"));

    // A manual window choice must still satisfy the compiled selector even
    // when there is no previous preview to compare against.
    job.prior = None;
    driver.window.as_mut().unwrap().title = "Other tab".into();
    job.source = Source::Rust(CLICK_SCRIPT.into());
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
    job.source = Source::Rust(CLICK_SCRIPT.replace("Ok(vec![p,", "loop {} Ok(vec![p,"));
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
                Progress::Sent(_) => "click",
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
fn input_during_target_check_is_revalidated_before_dispatch() {
    let mut driver = Recorder {
        input_during_check_at: Some(1),
        ..Default::default()
    };
    sample_job()
        .dispatch(two_points(), &mut driver, &mut |_| {})
        .unwrap();
    assert_eq!(driver.locations, 1);
    assert_eq!(driver.sent.len(), 2);
}

#[test]
fn resume_distinguishes_locator_jitter_from_changed_pixels_or_dimensions() {
    use base64::{Engine, engine::general_purpose::STANDARD};
    use image::{ImageFormat, Rgb, RgbImage};
    use std::io::Cursor;

    let snapshot = |image: &RgbImage, anchor| {
        let mut png = Cursor::new(Vec::new());
        image.write_to(&mut png, ImageFormat::Png).unwrap();
        Frame {
            width: image.width(),
            height: image.height(),
            anchor,
            image: Some(format!(
                "data:image/png;base64,{}",
                STANDARD.encode(png.into_inner())
            )),
        }
    };
    let window = Window {
        pid: 1,
        id: 2,
        title: "測試視窗".into(),
        app: "Example".into(),
        bundle_id: None,
        bounds: [0., 0., 200., 160.],
    };
    let anchor = Point { x: 100., y: 80. };
    let mut image = RgbImage::from_pixel(200, 160, Rgb([255, 255, 255]));
    for x in 90..110 {
        image.put_pixel(x, 80, Rgb([0, 0, 0]));
    }
    let initial = snapshot(&image, anchor);
    image.put_pixel(15, 15, Rgb([200, 200, 200]));
    let shifted = Point { x: 102.5, y: 80. };
    let after_switch = snapshot(&image, shifted);
    for x in 90..93 {
        image.put_pixel(x, 80, Rgb([255, 255, 255]));
        image.put_pixel(x + 20, 80, Rgb([0, 0, 0]));
    }
    let moved = snapshot(&image, shifted);
    let resized = snapshot(&RgbImage::new(201, 160), shifted);
    let mut plan = (*two_points()).clone();
    plan.window = Some(window.clone());
    plan.frame = Frame {
        image: None,
        ..initial.clone()
    };
    for (observed, reason) in [
        (after_switch, None),
        (
            moved,
            Some("無法確認定位「搜尋」仍在原處（水平 +2.5、垂直 +0.0 px）"),
        ),
        (resized, Some("截圖尺寸已變更（200 × 160 → 201 × 160 px）")),
    ] {
        let mut driver = Recorder {
            window: Some(window.clone()),
            input_during_check_at: Some(1),
            frames: [initial.clone(), observed].into(),
            ..Default::default()
        };
        let result = Cancel::default().execute_live(&plan, &mut driver, &mut |_| {});
        assert_eq!(driver.locations, 2);
        if let Some(reason) = reason {
            assert!(result.unwrap_err().to_string().contains(reason));
            assert_eq!(driver.sent.len(), 1);
        } else {
            result.unwrap();
            let points: Vec<_> = driver.sent.iter().map(|p| (p.x, p.y)).collect();
            assert_eq!(points, [(0., 0.), (10., 10.)]);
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
    plan.actions[1] = Action::Click(Point { x: 9999., y: 10. });
    assert!(
        cancel
            .execute_live(&plan, &mut driver, &mut |_| {})
            .is_err()
    );
    assert!(driver.sent.is_empty());
    plan.actions[1] = Action::Click(Point { x: 10., y: 10. });
    cancel
        .execute_live(&plan, &mut driver, &mut |_| {})
        .unwrap();
    assert_eq!(driver.sent.len(), 2);
}

#[test]
fn keyboard_wasm_and_mixed_plans_preserve_order() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let rt = Runtime::new()?;
    let mut job = sample_job();
    let mut driver = Recorder {
        window: Some(Window {
            pid: 1,
            id: 2,
            app: "Test".into(),
            title: "Form".into(),
            bundle_id: None,
            bounds: [0., 0., 800., 600.],
        }),
        ..Default::default()
    };
    job.source = Source::Rust(include_str!("../../docs/examples/keyboard.rs").into());
    job.mode = Mode::Preview;
    let mut prior = None;
    job.run(&rt, dir.path(), &mut driver, |event| {
        if let Progress::Plan(p) = event {
            prior = Some(p)
        }
    })?;
    assert!(driver.operations.is_empty());
    assert!(prior.as_ref().unwrap().label.is_empty());
    job.mode = Mode::Execute;
    job.prior = prior;
    job.run(&rt, dir.path(), &mut driver, |_| {})?;
    assert_eq!(
        driver.operations,
        ["text:Rust", "press:shift+left", "press:right", "text: 測試"]
    );
    driver.operations.clear();
    let script = r#"
        use super::{Point, Action};
        use std::sync::atomic::{AtomicUsize, Ordering};
        static CALLS: AtomicUsize = AtomicUsize::new(0);
        pub fn anchor_text() -> String { "搜尋".into() }
        pub fn plan(p:Point,_:u32,_:u32) -> Result<Vec<Action>,String> {
            let text = if CALLS.fetch_add(1, Ordering::Relaxed) == 0 {
                "文字"
            } else {
                "狀態未重設"
            };
            Ok(vec![Action::Click(p),Action::press_key("cmd+a"),Action::type_text(text)])
        }
    "#;
    job.source = Source::Rust(script.into());
    assert!(job.run(&rt, dir.path(), &mut driver, |_| {}).is_err());
    assert!(driver.operations.is_empty());
    job.prior = None;
    job.run(&rt, dir.path(), &mut driver, |_| {})?;
    assert_eq!(driver.operations, ["click", "press:cmd+a", "text:文字"]);
    Ok(())
}

#[test]
fn documented_form_script_exports_its_target_anchor_and_actions() -> Result<()> {
    let cache = tempfile::tempdir()?;
    let artifact = compiler::build(
        cache.path(),
        include_str!("../../docs/examples/form.rs"),
        &Cancel::default(),
    )?;
    let mut script = Runtime::new()?.load(&artifact.bytes)?;
    let target = script.target.as_ref().context("表單範例缺少選窗條件")?;
    assert_eq!(target.bundle_id.as_deref(), Some("com.brave.Browser"));
    assert_eq!(target.title_contains.as_deref(), Some("測試表單"));
    assert_eq!(script.anchor()?, "搜尋");

    let anchor = Point { x: 100., y: 40. };
    let actions = script.plan(anchor, 800, 600)?;
    assert!(matches!(
        actions.as_slice(),
        [Action::Click(point), Action::TypeText(text), Action::PressKey(key)]
            if point.x == 220. && point.y == 40. && text == "Rust" && key == "tab"
    ));
    assert_eq!(
        script.plan(anchor, 200, 600).unwrap_err().to_string(),
        "輸入框超出視窗"
    );
    Ok(())
}

#[test]
fn cancellation_or_target_loss_after_text_blocks_the_next_shortcut() {
    let mut plan = (*two_points()).clone();
    plan.actions = vec![
        Action::TypeText("hello".into()),
        Action::PressKey("enter".into()),
    ];
    plan.label.clear();
    for lose_target in [false, true] {
        let mut driver = Recorder {
            invalid_after: lose_target.then_some(1),
            ..Default::default()
        };
        let cancel = Cancel::default();
        let result = cancel.dispatch_actions(&plan, &plan.frame, &mut driver, &mut |progress| {
            if !lose_target && matches!(progress, Progress::Sent(1)) {
                cancel.request();
            }
        });
        assert!(result.is_err());
        assert_eq!(driver.operations, ["text:hello"]);
    }
}

#[test]
fn malformed_late_key_and_changed_text_prevent_dispatch() {
    let mut plan = (*two_points()).clone();
    let mut driver = Recorder::default();
    plan.window = Some(Window {
        pid: 1,
        id: 2,
        app: "Test".into(),
        title: "Field".into(),
        bundle_id: None,
        bounds: [0., 0., 800., 600.],
    });
    driver.window = plan.window.clone();
    plan.actions.push(Action::PressKey("unknown+a".into()));
    assert!(
        Cancel::default()
            .execute_live(&plan, &mut driver, &mut |_| {})
            .is_err()
    );
    assert!(driver.operations.is_empty());
    plan.actions = vec![Action::TypeText("ab".into())];
    let mut job = sample_job();
    job.prior = Some(Arc::new(plan.clone()));
    plan.actions = vec![Action::TypeText("cd".into())];
    assert!(
        job.dispatch(Arc::new(plan), &mut driver, &mut |_| {})
            .is_err()
    );
    assert!(driver.operations.is_empty());
}

#[test]
fn socket_accepts_old_click_clients_and_new_ordered_actions() {
    let mut json = serde_json::to_value(two_points().as_ref()).unwrap();
    json.as_object_mut().unwrap().remove("actions");
    json["points"] = serde_json::json!([{"x":1.0,"y":2.0}]);
    let mut plan: Preview = serde_json::from_value(json).unwrap();
    assert_eq!(plan.actions[0].point().unwrap().x, 1.);
    plan.actions.push(Action::PressKey("tab".into()));
    let decoded: Preview = serde_json::from_slice(&serde_json::to_vec(&plan).unwrap()).unwrap();
    assert!(decoded.matches(&plan));
}

#[test]
fn window_gestures_and_value_edits_run_in_script_order() -> Result<()> {
    let cache = tempfile::tempdir()?;
    let runtime = Runtime::new()?;
    let mut job = sample_job();
    job.source = Source::Rust(
        r#"
        use super::{Action, Point, ScrollDirection};
        pub fn anchor_text() -> String { "搜尋".into() }
        pub fn plan(p: Point, _: u32, _: u32) -> Result<Vec<Action>, String> {
            let end = Point { x: p.x + 20.0, y: p.y };
            Ok(vec![Action::DoubleClick(p), Action::scroll(p, ScrollDirection::Down, 3),
                    Action::drag(p, end), Action::set_value("field-id", "新值")])
        }
        "#
        .into(),
    );
    let mut driver = Recorder {
        window: Some(Window {
            pid: 1,
            id: 2,
            app: "Test".into(),
            title: "Form".into(),
            bundle_id: None,
            bounds: [0., 0., 800., 600.],
        }),
        ..Default::default()
    };
    job.mode = Mode::Preview;
    let mut preview = None;
    job.run(&runtime, cache.path(), &mut driver, |event| {
        if let Progress::Plan(plan) = event {
            preview = Some(plan);
        }
    })?;
    let preview = preview.unwrap();
    assert!(driver.operations.is_empty());
    let plan: Preview = serde_json::from_slice(&serde_json::to_vec(preview.as_ref())?)?;
    assert!(plan.matches(&preview));

    let mut invalid = plan.clone();
    let Action::Drag(drag) = &mut invalid.actions[2] else {
        panic!("expected drag")
    };
    drag.end.x = f64::from(invalid.frame.width);
    let cancel = Cancel::default();
    assert!(
        cancel
            .execute_live(&invalid, &mut driver, &mut |_| {})
            .is_err()
    );
    assert!(driver.operations.is_empty());

    cancel.execute_live(&plan, &mut driver, &mut |_| {})?;
    assert_eq!(
        driver.operations,
        ["double_click", "scroll", "drag", "set_value"]
    );
    Ok(())
}
