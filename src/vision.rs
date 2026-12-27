//! Vision observations in image pixels, with the top left as origin.
use anyhow::{Context, Result, anyhow, ensure};
use objc2::{AnyThread, rc::autoreleasepool};
use objc2_foundation::{NSArray, NSData, NSDictionary, NSString};
use objc2_vision::{
    VNImageRequestHandler, VNRecognizeTextRequest, VNRequest, VNRequestTextRecognitionLevel,
};

use crate::planner::Point;

fn topmost(hits: impl IntoIterator<Item = (String, Point)>, label: &str) -> Result<Point> {
    hits.into_iter()
        .filter(|(text, _)| text.contains(label))
        .map(|(_, p)| p)
        .min_by(|a, b| a.y.total_cmp(&b.y))
        .with_context(|| format!("在畫面找不到「{label}」，請先切換到格子畫面"))
}

pub fn anchor(bytes: &[u8], label: &str, width: u32, height: u32) -> Result<Point> {
    autoreleasepool(|_| {
        let request = VNRecognizeTextRequest::new();
        request.setRecognitionLevel(VNRequestTextRecognitionLevel::Accurate);
        request.setUsesLanguageCorrection(false);
        // SAFETY: the request is initialized and not in use by a handler.
        let supported = unsafe { request.supportedRecognitionLanguagesAndReturnError() }
            .map_err(|e| anyhow!("無法查詢 Vision 語言 · {e}"))?;
        let languages: Vec<_> = ["zh-Hant", "en-US"]
            .into_iter()
            .filter(|s| supported.containsObject(&NSString::from_str(s)))
            .collect();
        ensure!(!languages.is_empty(), "Vision 不支援所需的辨識語言");
        let names = languages
            .iter()
            .map(|s| NSString::from_str(s))
            .collect::<Vec<_>>();
        request.setRecognitionLanguages(&NSArray::from_retained_slice(&names));
        let handler = VNImageRequestHandler::initWithData_options(
            VNImageRequestHandler::alloc(),
            &NSData::with_bytes(bytes),
            &NSDictionary::new(),
        );
        handler
            .performRequests_error(&NSArray::<VNRequest>::from_slice(&[&request]))
            .map_err(|e| anyhow!("Vision 無法處理圖片 · {e}"))?;
        let mut lines = Vec::new();
        if let Some(observations) = request.results() {
            for observation in observations.iter() {
                let Some(best) = observation.topCandidates(1).firstObject() else {
                    continue;
                };
                // SAFETY: VNRecognizedTextObservation is a detected object
                // with a normalized rectangle, accessed while retained.
                let rect = unsafe { observation.boundingBox() };
                let x = (rect.origin.x + rect.size.width / 2.) * f64::from(width);
                let y = (1. - rect.origin.y - rect.size.height / 2.) * f64::from(height);
                if x.is_finite() && y.is_finite() {
                    lines.push((best.string().to_string(), Point { x, y }));
                }
            }
        }
        topmost(lines, label)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn topmost_weapon_label_is_the_anchor_even_if_a_different_tab_is_selected() {
        let hits = [
            ("武器 2".into(), Point { x: 100., y: 240. }),
            ("武器".into(), Point { x: 240., y: 15. }),
            ("飾品".into(), Point { x: 50., y: 10. }),
        ];
        assert_eq!(topmost(hits.clone(), "武器").unwrap().x, 240.);
        assert!(topmost(hits, "缺少").is_err());
    }
}
