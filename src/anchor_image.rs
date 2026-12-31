//! Match PNG references in screenshot pixels.
use crate::{planner::Point, run::Cancel};
use anyhow::{Context, Result, bail, ensure};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use image::{DynamicImage, GrayImage, ImageFormat, ImageReader, Limits, imageops};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::io::Cursor;

const MAX_PNG_BYTES: usize = 64 * 1024;
const MAX_SIDE: u32 = 256;
const MAX_CANDIDATES: usize = 4096;
const MAX_COMPARISONS: u64 = 500_000_000;
const MAX_PIXEL_ERROR: u64 = 12;

#[derive(Clone, PartialEq, Eq)]
pub struct AnchorImage {
    png: Vec<u8>,
    gray: GrayImage,
}

impl AnchorImage {
    pub(crate) fn new(png: Vec<u8>) -> Result<Self> {
        ensure!(
            !png.is_empty() && png.len() <= MAX_PNG_BYTES,
            "anchor_image() 必須回傳不超過 64 KiB 的 PNG"
        );
        let mut reader = ImageReader::with_format(Cursor::new(&png), ImageFormat::Png);
        let mut limits = Limits::default();
        limits.max_image_width = Some(MAX_SIDE);
        limits.max_image_height = Some(MAX_SIDE);
        limits.max_alloc = Some(4 * 1024 * 1024);
        reader.limits(limits);
        let gray = reader
            .decode()
            .context("參考圖必須是寬高各不超過 256 像素的有效 PNG")?
            .into_luma8();
        ensure!(
            gray.as_raw().windows(2).any(|pair| pair[0] != pair[1]),
            "參考圖需要有明暗差異"
        );
        Ok(Self { png, gray })
    }

    pub fn locate(&self, screenshot: &DynamicImage, cancel: &Cancel) -> Result<Point> {
        cancel.check()?;
        let screenshot = screenshot.to_luma8();
        let (width, height) = screenshot.dimensions();
        let mut budget = MAX_COMPARISONS;
        if let Some(point) = self.search(&screenshot, cancel, &mut budget)? {
            return Ok(point);
        }
        if width / 2 >= self.gray.width() && height / 2 >= self.gray.height() {
            cancel.check()?;
            let half = imageops::resize(
                &screenshot,
                width / 2,
                height / 2,
                imageops::FilterType::Triangle,
            );
            if let Some(point) = self.search(&half, cancel, &mut budget)? {
                return Ok(Point {
                    x: point.x * f64::from(width) / f64::from(half.width()),
                    y: point.y * f64::from(height) / f64::from(half.height()),
                });
            }
        }
        bail!("在畫面找不到參考圖，請核對圖示外觀和截圖倍率")
    }

    fn search(
        &self,
        screenshot: &GrayImage,
        cancel: &Cancel,
        budget: &mut u64,
    ) -> Result<Option<Point>> {
        let (tw, th) = self.gray.dimensions();
        let (sw, sh) = screenshot.dimensions();
        if sw < tw || sh < th {
            return Ok(None);
        }
        let width = sw as usize;
        let stride = tw as usize;
        let pixels = self.gray.as_raw().len() as u64;
        let limit = pixels * MAX_PIXEL_ERROR.pow(2);
        let source = screenshot.as_raw();
        let mut columns = vec![Moments::default(); width];
        for row in source.chunks_exact(width).take(th as usize) {
            for (column, &pixel) in columns.iter_mut().zip(row) {
                column.add(Moments::pixel(pixel));
            }
        }
        let mut template = Moments::default();
        for &pixel in self.gray.as_raw() {
            template.add(Moments::pixel(pixel));
        }
        let count = pixels as f64;
        let template_norm = template.centered_norm(count);
        let mut candidates = Vec::new();
        for y in 0..=sh - th {
            cancel.check()?;
            let mut patch = Moments::default();
            for column in &columns[..stride] {
                patch.add(*column);
            }
            for x in 0..=sw - tw {
                if x > 0 {
                    patch.remove(columns[x as usize - 1]);
                    patch.add(columns[x as usize + stride - 1]);
                }
                // Different means or contrast already imply a minimum
                // squared error. Skip patches that cannot reach the cutoff.
                let mean_error = (patch.sum as f64 - template.sum as f64).powi(2) / count;
                if mean_error > limit as f64 + 1e-6
                    || mean_error + (patch.centered_norm(count) - template_norm).powi(2)
                        > limit as f64 + 1e-6
                {
                    continue;
                }
                let offset = y as usize * width + x as usize;
                let mut error = 0;
                for (row, reference) in self.gray.as_raw().chunks_exact(stride).enumerate() {
                    let start = offset + row * width;
                    let patch = &source[start..start + stride];
                    *budget = budget
                        .checked_sub(tw.into())
                        .context("圖像比對超過運算上限，請縮小參考圖")?;
                    error += row_error(patch, reference);
                    if error > limit {
                        break;
                    }
                }
                if error <= limit {
                    ensure!(
                        candidates.len() < MAX_CANDIDATES,
                        "畫面有太多相近的匹配位置"
                    );
                    candidates.push((error, x, y));
                }
            }
            if y < sh - th {
                let outgoing = &source[y as usize * width..][..width];
                let incoming = &source[(y + th) as usize * width..][..width];
                for ((column, &old), &new) in columns.iter_mut().zip(outgoing).zip(incoming) {
                    column.remove(Moments::pixel(old));
                    column.add(Moments::pixel(new));
                }
            }
        }
        let Some(&(error, x, y)) = candidates.iter().min() else {
            return Ok(None);
        };
        let rmse = |error| (error as f64 / pixels as f64).sqrt();
        let margin = rmse(error) + 4.;
        ensure!(
            !candidates.iter().any(|&(score, cx, cy)| {
                (cx.abs_diff(x) >= tw.div_ceil(2) || cy.abs_diff(y) >= th.div_ceil(2))
                    && rmse(score) <= margin
            }),
            "畫面有多個相近的參考圖匹配位置"
        );
        Ok(Some(Point {
            x: f64::from(x) + f64::from(tw) / 2.,
            y: f64::from(y) + f64::from(th) / 2.,
        }))
    }
}

#[derive(Clone, Copy, Default)]
struct Moments {
    sum: u64,
    squares: u64,
}

impl Moments {
    fn pixel(value: u8) -> Self {
        let sum = u64::from(value);
        Self {
            sum,
            squares: sum * sum,
        }
    }

    fn add(&mut self, other: Self) {
        self.sum += other.sum;
        self.squares += other.squares;
    }

    fn remove(&mut self, other: Self) {
        self.sum -= other.sum;
        self.squares -= other.squares;
    }

    fn centered_norm(self, count: f64) -> f64 {
        (self.squares as f64 - (self.sum as f64).powi(2) / count)
            .max(0.)
            .sqrt()
    }
}

fn row_error(patch: &[u8], reference: &[u8]) -> u64 {
    patch
        .iter()
        .zip(reference)
        .map(|(&a, &b)| {
            let diff = i32::from(a) - i32::from(b);
            (diff * diff) as u64
        })
        .sum()
}

// Keep PNG references compact inside the bounded JSON IPC messages.
impl Serialize for AnchorImage {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&STANDARD.encode(&self.png))
    }
}

impl<'de> Deserialize<'de> for AnchorImage {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let data = String::deserialize(deserializer)?;
        if data.len() > MAX_PNG_BYTES.div_ceil(3) * 4 {
            return Err(serde::de::Error::custom("參考 PNG 超過 64 KiB"));
        }
        let png = STANDARD.decode(data).map_err(serde::de::Error::custom)?;
        Self::new(png).map_err(|error| serde::de::Error::custom(format!("{error:#}")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Luma;

    #[test]
    fn a_unique_reference_produces_a_center_and_duplicates_stop() -> Result<()> {
        let sample = GrayImage::from_fn(8, 6, |x, y| Luma([((x * 31 + y * 59) % 256) as u8]));
        let mut png = Cursor::new(Vec::new());
        DynamicImage::ImageLuma8(sample.clone()).write_to(&mut png, ImageFormat::Png)?;
        let reference = AnchorImage::new(png.into_inner())?;
        let reference: AnchorImage = serde_json::from_slice(&serde_json::to_vec(&reference)?)?;

        let mut screenshot = GrayImage::new(40, 30);
        let cancel = Cancel::default();
        assert!(
            reference
                .locate(&screenshot.clone().into(), &cancel)
                .is_err()
        );
        imageops::replace(&mut screenshot, &sample, 6, 10);
        let point = reference.locate(&screenshot.clone().into(), &cancel)?;
        assert_eq!((point.x, point.y), (10., 13.));
        imageops::replace(&mut screenshot, &sample, 24, 13);
        let error = reference.locate(&screenshot.into(), &cancel).unwrap_err();
        assert!(error.to_string().contains("多個相近"));
        Ok(())
    }
}
