//! Rectangles with areas proportional to weights.

pub type Rect = [f32; 4];

/// Lays `weights` (largest first, all non-zero) into `rect` as `[x, y, w, h]`, one rectangle each.
/// The list is halved by weight and the longer side is cut, which keeps tiles close to square.
pub fn layout(weights: &[u64], rect: Rect) -> Vec<Rect> {
    let mut out = Vec::with_capacity(weights.len());
    split(weights, rect, &mut out);
    out
}

fn split(weights: &[u64], [x, y, w, h]: Rect, out: &mut Vec<Rect>) {
    match weights.len() {
        0 => {}
        1 => out.push([x, y, w, h]),
        n => {
            let total: u64 = weights.iter().sum();
            let (mut cut, mut head) = (1, weights[0]);
            while cut < n - 1 && head * 2 < total {
                head += weights[cut];
                cut += 1;
            }
            let share = head as f32 / total as f32;
            let (a, b) = if w >= h {
                ([x, y, w * share, h], [x + w * share, y, w * (1.0 - share), h])
            } else {
                ([x, y, w, h * share], [x, y + h * share, w, h * (1.0 - share)])
            };
            split(&weights[..cut], a, out);
            split(&weights[cut..], b, out);
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn areas_follow_weights_and_fill_the_rect() {
        let weights = [50, 30, 10, 5, 5];
        let rects = super::layout(&weights, [0.0, 0.0, 200.0, 100.0]);
        assert_eq!(rects.len(), weights.len());
        for (r, w) in rects.iter().zip(weights) {
            assert!((r[2] * r[3] - w as f32 * 200.0).abs() < 1.0, "{r:?} for {w}");
            assert!(r[0] >= 0.0 && r[1] >= 0.0 && r[0] + r[2] <= 200.01 && r[1] + r[3] <= 100.01);
        }
    }
}
