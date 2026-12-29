pub fn rgba() -> Vec<u8> {
    let mut p = Vec::with_capacity(64 * 64 * 4);
    for y in 0..64 {
        for x in 0..64 {
            let (dx, dy) = (x as f32 - 31.5, y as f32 - 31.5);
            let d = (dx * dx + dy * dy).sqrt();
            let side = dx.abs() - (dy + 14.0) * 0.58;
            let mark = (side.abs() < 2.4 && (-16. ..=11.).contains(&dy))
                || ((8. ..=12.).contains(&dy) && dx.abs() <= 15.);
            let px = if d > 31.5 {
                [0, 0, 0, 0]
            } else if mark {
                [238, 242, 255, 255]
            } else if (d - 26.).abs() < 2.3 && (dx.abs() > 4. || dy > 0.) {
                if dx < 0. {
                    [146, 124, 255, 255]
                } else {
                    [62, 225, 182, 255]
                }
            } else {
                [17, 20, 34, 255]
            };
            p.extend_from_slice(&px);
        }
    }
    p
}
