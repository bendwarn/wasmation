use super::Point;

pub fn target() -> WindowSelector {
    WindowSelector::new()
        .bundle_id("com.brave.Browser")
        .title_contains("神姬計劃X")
}

// Offsets are in screenshot pixels at the calibrated game zoom.
pub const ROWS: u32 = 3;
pub const COLUMNS: u32 = 6;
const PITCH: f64 = 249.0;

pub fn anchor_text() -> String {
    "武器".to_owned()
}

pub fn plan(
    anchor: Point,
    width: u32,
    height: u32,
) -> Result<Vec<Point>, String> {
    let mut points =
        Vec::with_capacity((ROWS * COLUMNS) as usize);
    for row in 0..ROWS {
        for col in 0..COLUMNS {
            let x = anchor.x - 60.0 + f64::from(col) * PITCH;
            let y = anchor.y + 245.0 + f64::from(row) * PITCH;
            if !(0.0..f64::from(width)).contains(&x)
                || !(0.0..f64::from(height)).contains(&y)
            {
                return Err(
                    "武器格超出視窗，請檢查遊戲縮放比例".into()
                );
            }
            points.push(Point { x, y });
        }
    }
    Ok(points)
}
