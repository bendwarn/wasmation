use super::Point;

pub fn anchor_text() -> String {
    "武器".to_owned()
}

pub fn plan(
    anchor: Point,
    width: u32,
    height: u32,
) -> Result<Vec<Point>, String> {
    let mut points = Vec::with_capacity(18);
    for row in 0..3 {
        for col in 0..6 {
            let x = anchor.x - 60.0 + f64::from(col) * 249.0;
            let y = anchor.y + 245.0 + f64::from(row) * 249.0;
            if !(0.0..f64::from(width)).contains(&x)
                || !(0.0..f64::from(height)).contains(&y)
            {
                return Err("超出視窗".into());
            }
            points.push(Point { x, y });
        }
    }
    Ok(points)
}
