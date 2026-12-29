//! The size of one folder over time.

use rune::{Cx, El, LineCap, Shape, canvas, col, el, row, text};
use rune::tok::type_;
use crate::state::State;
use crate::state::overview::Point;
use crate::theme::{accent, hand, signed, size, theme};
use crate::ui::hero::moment;

const LEFT: f32 = 76.0;
const BOTTOM: f32 = 26.0;
const TOP: f32 = 14.0;
const RIGHT: f32 = 24.0;

/// Round sizes to draw lines at, from under `low` to over `high`.
fn ticks(low: u64, high: u64) -> Vec<u64> {
    // Room around a folder that never changed, so its line is not on the edge.
    let range = (high - low).max(high / 20).max(4096);
    let mut unit = 1u64;
    while range / 3 >= unit * 1024 {
        unit *= 1024;
    }
    let step = [1, 2, 5, 10, 20, 50, 100, 200, 500, 1000].into_iter().map(|n| n * unit).find(|step| step * 3 >= range).unwrap_or(unit * 1024);
    let first = low / step;
    let last = high.div_ceil(step).max(first + 1);
    (first..=last).map(|n| n * step).collect()
}

/// The strokes of the line, broken where the size is not known.
fn strokes(points: &[Point], at: impl Fn(usize, u64) -> (f32, f32)) -> Vec<String> {
    points
        .iter()
        .enumerate()
        .map(|(i, p)| p.bytes.map(|b| at(i, b)))
        .collect::<Vec<_>>()
        .split(Option::is_none)
        .filter(|run| run.len() > 1)
        .map(|run| run.iter().flatten().enumerate().map(|(i, (x, y))| format!("{}{x:.1} {y:.1}", if i == 0 { "M" } else { " L" })).collect())
        .collect()
}

/// What the point under the pointer stands for.
fn about(s: &State, i: usize) -> String {
    let scan = &s.scans[s.history[i].scan];
    let Some(bytes) = s.history[i].bytes else { return format!("{} · not known, may be under 1 MB", moment(scan)) };
    let before = s.history[..i].iter().rev().find_map(|p| p.bytes.map(|b| (b, &s.scans[p.scan])));
    let change = before.map_or(String::new(), |(b, scan)| format!(" · {} since {}", signed(bytes as i64 - b as i64), moment(scan)));
    format!("{} · {}{change}", moment(scan), size(bytes))
}

pub(crate) fn history(s: &State, cx: &mut Cx<State>) -> El {
    let t = theme();
    let area = col().w_full().grow(1.0).min_h(0.0).gap(6.0);
    let known: Vec<u64> = s.history.iter().filter_map(|p| p.bytes).collect();
    let (Some(&low), Some(&high)) = (known.iter().min(), known.iter().max()) else {
        return area.child(text("No scan has the size of this folder.").font(type_::LABEL).color(t.text_secondary));
    };
    let pointed = s.pointed.and_then(|id| s.history.iter().position(|p| s.scans[p.scan].id == id));
    let caption = pointed.map_or_else(|| "Press a point to compare it with the latest scan".into(), |i| about(s, i));
    let area = area.child(row().w_full().h(20.0).justify_center().child(
        text(caption).font(hand(16.0)).color(if pointed.is_some() { t.text } else { t.text_secondary }),
    ));
    let mut plot = el().key("chart").w_full().grow(1.0).min_h(0.0);
    // Unknown until the first layout.
    let Some([w, h]) = cx.layout_size("chart") else { return area.child(plot) };
    let ticks = ticks(low, high);
    let (floor, top) = (ticks[0], ticks[ticks.len() - 1]);
    let (first, last) = (s.scans[s.history[0].scan].taken, s.scans[s.history[s.history.len() - 1].scan].taken);
    let x = |i: usize| {
        let share = if last > first { (s.scans[s.history[i].scan].taken - first) as f32 / (last - first) as f32 } else { 0.5 };
        LEFT + (w - LEFT - RIGHT) * share
    };
    let y = |bytes: u64| TOP + (h - TOP - BOTTOM) * (1.0 - (bytes - floor) as f32 / (top - floor) as f32);
    for &tick in &ticks {
        plot = plot
            .child(el().absolute(LEFT, y(tick)).size((w - LEFT - RIGHT).max(1.0), 1.0).fill(t.card_border))
            .child(row().absolute(0.0, y(tick) - 9.0).size(LEFT - 12.0, 18.0).justify_end().center_y()
                .child(text(size(tick)).font(type_::LABEL).color(t.text_secondary)));
    }
    let line = strokes(&s.history, |i, b| (x(i), y(b))).iter().fold(Shape::new(), |shape, d| shape.stroke_svg(d, 2.5, LineCap::Round, accent()));
    plot = plot.child(canvas(line.drawn(s.progress())).absolute(0.0, 0.0).size(w, h));
    // A dot on every point would be a string of beads once there are many.
    let dotted = s.history.len() <= 40;
    let mut dated = f32::MIN;
    for (i, point) in s.history.iter().enumerate() {
        let scan = &s.scans[point.scan];
        // Dates from left to right, as many as have room.
        if x(i) - dated > 84.0 && (x(s.history.len() - 1) - x(i) > 84.0 || i + 1 == s.history.len()) {
            dated = x(i);
            plot = plot.child(row().absolute(x(i) - 40.0, h - 20.0).size(80.0, 20.0).justify_center()
                .child(text(crate::calendar::short(&scan.day)).font(hand(15.0)).color(t.text_secondary)));
        }
        let end = point.scan == s.new || point.scan == s.old;
        if let Some(bytes) = point.bytes.filter(|_| dotted || end || pointed == Some(i)) {
            let r = if pointed == Some(i) { 6.0 } else if end { 5.0 } else { 3.5 };
            // The same two colours the ends have on the strip of bars.
            let fill = if point.scan == s.old && point.scan != s.new { t.text_secondary } else { accent() };
            plot = plot.child(el().absolute(x(i) - r, y(bytes) - r).size(2.0 * r, 2.0 * r).radius(r).fill(fill));
        }
    }
    if let Some(i) = pointed {
        plot = plot.child(el().absolute(x(i), TOP).size(1.0, (h - TOP - BOTTOM).max(1.0)).fill(t.text_secondary.alpha(0.5)));
    }
    // Each point answers to everything nearer to it than to the next one.
    for (i, point) in s.history.iter().enumerate() {
        let from = if i == 0 { x(0) - 20.0 } else { (x(i - 1) + x(i)) / 2.0 };
        let to = if i + 1 == s.history.len() { x(i) + 20.0 } else { (x(i) + x(i + 1)) / 2.0 };
        let (id, scan) = (s.scans[point.scan].id, point.scan);
        let mut slot = el().key(format!("point-{id}")).absolute(from, 0.0).size((to - from).max(1.0), h).on_hover_change(move |s: &mut State, inside, _| {
            if inside {
                s.pointed = Some(id);
            } else if s.pointed == Some(id) {
                s.pointed = None;
            }
        });
        if scan + 1 < s.scans.len() {
            slot = slot.role("button").label(about(s, i)).focusable(true).on_press(move |s: &mut State| s.compare(scan, s.scans.len() - 1));
        }
        plot = plot.child(slot);
    }
    area.child(plot)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ticks_are_round_and_hold_every_size() {
        const GB: u64 = 1 << 30;
        assert_eq!(ticks(52 * GB, 57 * GB), [52 * GB, 54 * GB, 56 * GB, 58 * GB]);
        for (low, high) in [(0, 0), (5, 5), (0, 3 * GB), (100 * GB, 100 * GB), (1, 900 << 40), (1023 << 20, GB + 1)] {
            let ticks = ticks(low, high);
            assert!(ticks[0] <= low && *ticks.last().unwrap() >= high && (2..=5).contains(&ticks.len()), "{low} {high}: {ticks:?}");
        }
    }

    #[test]
    fn the_line_breaks_where_nothing_is_known() {
        let point = |bytes| Point { scan: 0, bytes };
        let points = [Some(1), Some(2), None, Some(3), Some(4), Some(5)].map(point);
        assert_eq!(strokes(&points, |i, b| (i as f32, b as f32)), ["M0.0 1.0 L1.0 2.0", "M3.0 3.0 L4.0 4.0 L5.0 5.0"]);
    }
}
