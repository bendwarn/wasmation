//! Render sample text offscreen and check its recognition in the selected languages.
use anyhow::{Context, Result, ensure};
use objc2::{AnyThread, rc::autoreleasepool, runtime::AnyObject};
use objc2_app_kit::{
    NSBitmapImageFileType, NSBitmapImageRep, NSColor, NSDeviceRGBColorSpace, NSFont,
    NSFontAttributeName, NSForegroundColorAttributeName, NSGraphicsContext, NSRectFill,
    NSStringDrawing,
};
use objc2_foundation::{NSDictionary, NSLocale, NSPoint, NSRect, NSSize, NSString};

const MARGIN: f64 = 32.;
const ROW_HEIGHT: f64 = 100.;

pub(super) fn verify(languages: &[String]) -> Result<Vec<String>> {
    autoreleasepool(|_| {
        let profile = super::recognition_request(languages)?;
        ensure!(
            (1..=profile.supported.len()).contains(&languages.len())
                && profile.configured.len() == languages.len(),
            "所選 OCR 語言已不在 Vision 支援清單內"
        );
        let samples: Vec<_> = languages
            .iter()
            .map(|language| sample_text(language))
            .collect::<Result<_>>()?;
        let (png, height) = render(&samples)?;
        let hits = super::read_text(&png, &profile)?;
        Ok(languages
            .iter()
            .zip(samples)
            .enumerate()
            .filter(|(row, (_, sample))| {
                let top = MARGIN + *row as f64 * ROW_HEIGHT;
                let lines = hits
                    .iter()
                    .filter(|(_, point)| (top..top + ROW_HEIGHT).contains(&(point.y * height)));
                let expected = normalized(&sample.to_string());
                let mut observed: Vec<_> = lines.collect();
                observed.sort_by(|(_, a), (_, b)| a.x.total_cmp(&b.x));
                observed
                    .iter()
                    .map(|(text, _)| normalized(text))
                    .collect::<String>()
                    .contains(&expected)
            })
            .map(|(_, (language, _))| language.clone())
            .collect())
    })
}

fn normalized(text: &str) -> String {
    text.chars()
        .flat_map(char::to_lowercase)
        .filter(|c| c.is_alphanumeric())
        .collect()
}

fn sample_text(language: &str) -> Result<objc2::rc::Retained<NSString>> {
    let text = match language {
        "zh-Hant" => "繁體中文測試",
        "zh-Hans" => "简体中文测试",
        "yue-Hant" => "廣東話文字",
        "yue-Hans" => "广东话文字",
        "ja-JP" => "日本語の文字",
        "ko-KR" => "한국어 문자 인식",
        "en-US" => "English text recognition",
        _ => {
            let locale = NSLocale::localeWithLocaleIdentifier(&NSString::from_str(language));
            let code = language.split('-').next().unwrap_or(language);
            return locale
                .localizedStringForLanguageCode(&NSString::from_str(code))
                .with_context(|| format!("無法建立「{language}」的 OCR 測試樣本"));
        }
    };
    Ok(NSString::from_str(text))
}

fn render(rows: &[objc2::rc::Retained<NSString>]) -> Result<(Vec<u8>, f64)> {
    let font = NSFont::systemFontOfSize(44.);
    let foreground = NSColor::blackColor();
    // SAFETY: AppKit's attribute keys and their value types match.
    let attributes = unsafe {
        NSDictionary::<NSString, AnyObject>::from_slices(
            &[NSFontAttributeName, NSForegroundColorAttributeName],
            &[&font, &foreground],
        )
    };
    let width = rows
        .iter()
        // SAFETY: the supplied attributes have their expected AppKit types.
        .map(|text| unsafe { text.sizeWithAttributes(Some(&attributes)).width })
        .fold(360., f64::max)
        .ceil()
        + 2. * MARGIN;
    let height = rows.len() as f64 * ROW_HEIGHT + 2. * MARGIN;
    // SAFETY: with null planes AppKit allocates storage for this bounded RGB bitmap.
    let bitmap = unsafe {
        NSBitmapImageRep::initWithBitmapDataPlanes_pixelsWide_pixelsHigh_bitsPerSample_samplesPerPixel_hasAlpha_isPlanar_colorSpaceName_bytesPerRow_bitsPerPixel(
            NSBitmapImageRep::alloc(),
            std::ptr::null_mut(),
            width as isize,
            height as isize,
            8,
            4,
            true,
            false,
            NSDeviceRGBColorSpace,
            0,
            0,
        )
    }
    .context("無法建立 OCR 測試圖")?;
    let context = NSGraphicsContext::graphicsContextWithBitmapImageRep(&bitmap)
        .context("無法建立 OCR 測試圖的繪圖環境")?;

    NSGraphicsContext::saveGraphicsState_class();
    NSGraphicsContext::setCurrentContext(Some(&context));
    NSColor::whiteColor().setFill();
    NSRectFill(NSRect::new(
        NSPoint::new(0., 0.),
        NSSize::new(width, height),
    ));
    for (row, text) in rows.iter().enumerate() {
        let top = MARGIN + row as f64 * ROW_HEIGHT;
        // SAFETY: the current context is our bitmap, and the attributes match their keys.
        unsafe {
            text.drawAtPoint_withAttributes(
                NSPoint::new(MARGIN, height - top - 75.),
                Some(&attributes),
            );
        }
    }
    NSGraphicsContext::restoreGraphicsState_class();

    // SAFETY: PNG takes an empty properties dictionary and the bitmap is still retained.
    let png = unsafe {
        bitmap.representationUsingType_properties(NSBitmapImageFileType::PNG, &NSDictionary::new())
    }
    .context("無法輸出 OCR 測試圖")?;
    Ok((png.to_vec(), height))
}
