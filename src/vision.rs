//! Vision observations in image pixels, with the top left as origin.
mod sample;
pub mod settings;

use anyhow::{Context, Result, anyhow, ensure};
use objc2::{
    AnyThread,
    rc::{Retained, autoreleasepool},
};
use objc2_foundation::{NSArray, NSData, NSDictionary, NSString};
use objc2_vision::{
    VNImageRequestHandler, VNRecognizeTextRequest, VNRequest, VNRequestTextRecognitionLevel,
};
use serde::{Deserialize, Serialize, de::DeserializeOwned};

use crate::{planner::Point, run::Cancel};
use std::{
    env,
    io::{self, BufRead, Read, Seek, Write},
    process::{Child, Command, ExitStatus},
    thread,
    time::{Duration, Instant},
};

const WORKER: &str = "--rustomation-vision-worker";
const RECOGNITION_TIMEOUT: Duration = Duration::from_secs(12);
const SETUP_TIMEOUT: Duration = Duration::from_secs(120);

fn topmost(hits: impl IntoIterator<Item = (String, Point)>, label: &str) -> Result<Point> {
    hits.into_iter()
        .filter(|(text, _)| text.contains(label))
        .map(|(_, p)| p)
        .min_by(|a, b| a.y.total_cmp(&b.y))
        .with_context(|| format!("在畫面找不到「{label}」，請先切換到格子畫面"))
}

pub fn anchor(
    bytes: &[u8],
    label: &str,
    width: u32,
    height: u32,
    cancel: &Cancel,
) -> Result<Point> {
    run_worker(
        &WorkerRequest::Anchor {
            label: label.into(),
            width,
            height,
        },
        bytes,
        cancel,
        RECOGNITION_TIMEOUT,
    )
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "operation", rename_all = "snake_case")]
enum WorkerRequest {
    Anchor {
        label: String,
        width: u32,
        height: u32,
    },
    Verify {
        languages: Vec<String>,
    },
}

fn verify(languages: &[String]) -> Result<Vec<String>> {
    run_worker(
        &WorkerRequest::Verify {
            languages: languages.to_vec(),
        },
        &[],
        &Cancel::default(),
        SETUP_TIMEOUT,
    )
}

fn run_worker<T: DeserializeOwned>(
    request: &WorkerRequest,
    bytes: &[u8],
    cancel: &Cancel,
    budget: Duration,
) -> Result<T> {
    cancel.check()?;
    let mut input = tempfile::tempfile()?;
    serde_json::to_writer(&mut input, request)?;
    input.write_all(b"\n")?;
    input.write_all(bytes)?;
    input.rewind()?;
    let mut output = tempfile::tempfile()?;
    let mut errors = tempfile::tempfile()?;
    cancel.check()?;
    let mut child = Command::new(env::current_exe()?)
        .arg(WORKER)
        .stdin(input)
        .stdout(output.try_clone()?)
        .stderr(errors.try_clone()?)
        .spawn()
        .context("無法啟動 Vision 辨識程序")?;
    let status = wait_for_worker(&mut child, cancel, budget)?;
    if !status.success() {
        errors.rewind()?;
        let mut message = String::new();
        errors.read_to_string(&mut message)?;
        anyhow::bail!("Vision 辨識失敗 · {}", message.trim());
    }
    output.rewind()?;
    cancel.check()?;
    serde_json::from_reader(output).context("Vision 辨識程序回覆無效")
}

fn wait_for_worker(child: &mut Child, cancel: &Cancel, budget: Duration) -> Result<ExitStatus> {
    let start = Instant::now();
    let result = loop {
        if let Err(error) = cancel.check() {
            break Err(error);
        }
        match child.try_wait() {
            Ok(Some(status)) => return Ok(status),
            Ok(None) => {}
            Err(error) => break Err(error.into()),
        }
        let remaining = budget.saturating_sub(start.elapsed());
        if remaining.is_zero() {
            break Err(anyhow!("Vision 辨識逾時"));
        }
        thread::sleep(remaining.min(Duration::from_millis(25)));
    };
    let _ = child.kill();
    child.wait().context("無法回收 Vision 辨識程序")?;
    result
}

pub fn worker_entrypoint() -> Option<Result<()>> {
    (env::args_os().nth(1).as_deref() == Some(WORKER.as_ref())).then(|| {
        let mut input = io::stdin().lock();
        let mut metadata = String::new();
        input.read_line(&mut metadata)?;
        let mut output = io::stdout().lock();
        match serde_json::from_str(&metadata)? {
            WorkerRequest::Anchor {
                label,
                width,
                height,
            } => {
                let mut bytes = Vec::new();
                input.read_to_end(&mut bytes)?;
                let point = recognize(&bytes, &label, width, height)?;
                serde_json::to_writer(&mut output, &point)?;
            }
            WorkerRequest::Verify { languages } => {
                let verified = sample::verify(&languages)?;
                serde_json::to_writer(&mut output, &verified)?;
            }
        }
        Ok(())
    })
}

struct RecognitionRequest {
    request: Retained<VNRecognizeTextRequest>,
    configured: Retained<NSArray<NSString>>,
    supported: Retained<NSArray<NSString>>,
}

fn base_request() -> Retained<VNRecognizeTextRequest> {
    let request = VNRecognizeTextRequest::new();
    request.setRecognitionLevel(VNRequestTextRecognitionLevel::Accurate);
    request.setUsesLanguageCorrection(false);
    request
}

fn supported_languages(request: &VNRecognizeTextRequest) -> Result<Retained<NSArray<NSString>>> {
    // SAFETY: the request is initialized and not in use by a handler.
    unsafe { request.supportedRecognitionLanguagesAndReturnError() }
        .map_err(|e| anyhow!("無法查詢 Vision 語言 · {e}"))
}

fn recognition_request(languages: &[String]) -> Result<RecognitionRequest> {
    let request = base_request();
    let supported = supported_languages(&request)?;
    let names: Vec<_> = languages
        .iter()
        .map(|language| NSString::from_str(language))
        .filter(|language| supported.containsObject(language))
        .collect();
    let configured = NSArray::from_retained_slice(&names);
    request.setRecognitionLanguages(&configured);
    Ok(RecognitionRequest {
        request,
        configured,
        supported,
    })
}

fn recognize(bytes: &[u8], label: &str, width: u32, height: u32) -> Result<Point> {
    autoreleasepool(|_| {
        let profile = recognition_request(&settings::configured_languages()?)?;
        topmost(
            read_text(bytes, &profile)?
                .into_iter()
                .map(|(text, point)| {
                    let x = point.x * f64::from(width);
                    let y = point.y * f64::from(height);
                    (text, Point { x, y })
                }),
            label,
        )
    })
}

/// Text observations in normalized coordinates (origin at the top left).
fn read_text(bytes: &[u8], profile: &RecognitionRequest) -> Result<Vec<(String, Point)>> {
    ensure!(
        !profile.configured.is_empty(),
        "Vision 不支援所需的辨識語言"
    );
    let request = &*profile.request;
    let handler = VNImageRequestHandler::initWithData_options(
        VNImageRequestHandler::alloc(),
        &NSData::with_bytes(bytes),
        &NSDictionary::new(),
    );
    handler
        .performRequests_error(&NSArray::<VNRequest>::from_slice(&[request]))
        .map_err(|e| anyhow!("Vision 無法處理圖片 · {e}"))?;
    let mut lines = Vec::new();
    if let Some(observations) = request.results() {
        for observation in observations.iter() {
            let Some(best) = observation.topCandidates(1).firstObject() else {
                continue;
            };
            // SAFETY: the normalized rectangle is read while the observation is retained.
            let rect = unsafe { observation.boundingBox() };
            let x = rect.origin.x + rect.size.width / 2.;
            let y = 1. - rect.origin.y - rect.size.height / 2.;
            if x.is_finite() && y.is_finite() {
                lines.push((best.string().to_string(), Point { x, y }));
            }
        }
    }
    Ok(lines)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uses_the_topmost_matching_label() {
        let hits = [
            ("搜尋 2".into(), Point { x: 100., y: 240. }),
            ("搜尋".into(), Point { x: 240., y: 15. }),
            ("設定".into(), Point { x: 50., y: 10. }),
        ];
        assert_eq!(topmost(hits.clone(), "搜尋").unwrap().x, 240.);
        assert!(topmost(hits, "缺少").is_err());
    }

    #[test]
    fn stalled_worker_is_reaped_after_timeout_or_cancel() -> Result<()> {
        for cancelled in [false, true] {
            let mut child = Command::new("/bin/sleep").arg("60").spawn()?;
            let cancel = Cancel::default();
            if cancelled {
                cancel.request();
            }
            let error =
                wait_for_worker(&mut child, &cancel, Duration::from_millis(20)).unwrap_err();
            let expected = if cancelled {
                "任務已停止"
            } else {
                "Vision 辨識逾時"
            };
            assert!(error.to_string().contains(expected), "{error}");
            assert!(child.try_wait()?.is_some());
        }
        Ok(())
    }
}
