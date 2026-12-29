//! The calendar that picks two days to compare. Each day is marked with what changed on it.

use rune::{Align, El, Icon, Side, Transition, col, el, icon, row, text};
use rune::tok::{radius, type_};
use std::collections::HashMap;
use crate::calendar;
use crate::db::Scan;
use crate::icons;
use crate::state::{Picker, State};
use crate::theme::{accent, delta_color, heading, raised, signed, size, theme, tween};
use crate::widgets::pressable;

const CELL_W: f32 = 36.0;
const CELL_H: f32 = 36.0;
/// The part of a cell that is filled. The rest keeps the weeks apart.
const FACE: f32 = 32.0;

/// The disk at the end of a day, and the change since the scan before that day.
struct Day {
    total: u64,
    delta: Option<i64>,
}

fn days(scans: &[Scan]) -> HashMap<&str, Day> {
    let mut days: HashMap<&str, Day> = HashMap::new();
    // The last scan of the latest day that is over.
    let mut before: Option<u64> = None;
    for (i, scan) in scans.iter().enumerate() {
        if i > 0 && scans[i - 1].day != scan.day {
            before = Some(scans[i - 1].level);
        }
        days.insert(&scan.day, Day { total: scan.total, delta: before.map(|b| scan.level as i64 - b as i64) });
    }
    days
}

/// Two scans in words, as short as they can be: times only within one day, years only across two.
pub(crate) fn span(old: &Scan, new: &Scan) -> String {
    if old.day == new.day {
        return format!("{}, {} → {}", calendar::short(&new.day), old.time(), new.time());
    }
    let year = |scan: &Scan| if old.day.get(..4) == new.day.get(..4) { String::new() } else { format!(" {}", scan.day.get(..4).unwrap_or("")) };
    format!("{}{} → {}{}", calendar::short(&old.day), year(old), calendar::short(&new.day), year(new))
}

/// "7 days", or None within a single day.
pub(crate) fn length(old: &Scan, new: &Scan) -> Option<String> {
    match (new.taken - old.taken + 43200) / 86400 {
        _ if old.day == new.day => None,
        0 | 1 => Some("1 day".into()),
        days => Some(format!("{days} days")),
    }
}

fn turn(key: &str, name: &str, glyph: &'static Icon, by: i32) -> El {
    pressable(row().key(key.to_string()).role("button").label(name.to_string()))
        .size(28.0, 28.0).center_y().justify_center().radius(radius::SM).hover_fill(raised())
        .on_press(move |s: &mut State| s.turn_month(by))
        .child(icon(glyph, 14.0).color(theme().text_secondary))
}

/// One month. `back` and `on` say whether there are scans to turn to on that side.
fn month_grid(picker: &Picker, days: &HashMap<&str, Day>, most: i64, (year, month): (i32, u32), back: bool, on: bool) -> El {
    let t = theme();
    let slot = |arrow: Option<El>| arrow.unwrap_or_else(|| el().size(28.0, 28.0));
    let title = row().w_full().h(28.0).justify_between().center_y()
        .child(slot(back.then(|| turn("month-prev", "Previous month", &icons::LEFT, -1))))
        .child(text(format!("{} {year}", calendar::MONTHS[month as usize - 1])).font(type_::TITLE).color(t.text))
        .child(slot(on.then(|| turn("month-next", "Next month", &icons::RIGHT, 1))));
    let mut names = row().h(22.0).center_y();
    for name in ["M", "T", "W", "T", "F", "S", "S"] {
        names = names.child(row().w(CELL_W).justify_center().child(text(name).font(type_::LABEL).color(t.text_secondary)));
    }
    let mut grid = col().gap(2.0).child(title).child(names);
    let (from, to) = picker.shown();
    let lead = calendar::first_weekday(year, month);
    let length = calendar::month_len(year, month);
    for week in 0..(lead + length).div_ceil(7) {
        let mut cells = row().h(CELL_H);
        for weekday in 0..7 {
            let slot = week * 7 + weekday;
            let mut cell = el().size(CELL_W, CELL_H);
            if slot >= lead && slot - lead < length {
                let date = slot - lead + 1;
                let day = calendar::day(year, month, date);
                let (first, last) = (day == from, day == to);
                if from < to && from <= day.as_str() && day.as_str() <= to {
                    // The band starts and ends under the middle of the two picked days, and is
                    // rounded where a week or the month breaks it.
                    let left = if first { CELL_W / 2.0 } else { 0.0 };
                    let right = if last { CELL_W / 2.0 } else { CELL_W };
                    let l = if weekday == 0 || date == 1 { radius::MD } else { 0.0 };
                    let r = if weekday == 6 || date == length { radius::MD } else { 0.0 };
                    cell = cell.child(el().absolute(left, 2.0).size(right - left, FACE).fill(accent().alpha(0.2)).corners([l, r, r, l]));
                }
                cell = cell.child(face(&day, date, days.get(day.as_str()), most, first || last));
            }
            cells = cells.child(cell);
        }
        grid = grid.child(cells);
    }
    grid
}

/// The number of a day over the mark of its change. Only days with a scan can be pressed.
fn face(day: &str, date: u32, found: Option<&Day>, most: i64, picked: bool) -> El {
    let t = theme();
    let face = col().absolute((CELL_W - FACE) / 2.0, 2.0).size(FACE, FACE).radius(radius::MD).padding(5.0).gap(2.0);
    let number = |color| row().w_full().h(16.0).justify_center().center_y().child(text(date.to_string()).font(type_::LABEL).color(color));
    let Some(found) = found else {
        return face.child(number(t.text_secondary.alpha(0.4)));
    };
    let delta = found.delta.unwrap_or(0);
    // By the root, or one big day would leave every other a dot.
    let share = (delta.unsigned_abs() as f32 / most.max(1) as f32).sqrt();
    let mark = if delta == 0 { el().h(3.0) } else {
        el().size(3.0 + 17.0 * share, 3.0).radius(1.5).fill(if picked { t.text } else { delta_color(delta) })
    };
    let change = found.delta.map_or("first scan".into(), signed);
    let about = format!("{} · {} · {change}", calendar::short(day), size(found.total));
    let (pressed, hovered) = (day.to_string(), day.to_string());
    pressable(face.key(format!("day-{day}")).role("button").label(about.clone())).help(about)
        .fill(if picked { accent() } else { accent().alpha(0.0) })
        .hover_fill(if picked { accent() } else { raised() })
        .on_hover(move |s: &mut State| s.preview(&hovered))
        .on_press(move |s: &mut State| s.pick(pressed.clone()))
        .child(number(t.text))
        .child(row().w_full().justify_center().child(mark))
}

/// What the picked days come to, which follows the pointer until the second one is pressed.
fn readout(s: &State, picker: &Picker) -> El {
    let t = theme();
    let note = |words: &str| text(words.to_string()).font(type_::LABEL).color(t.text_secondary);
    let box_ = col().key("readout").w_full().h(92.0).gap(4.0);
    let picking = picker.to.is_none();
    match s.drafted() {
        Some((old, new)) => {
            let (old, new) = (&s.scans[old], &s.scans[new]);
            let delta = new.level as i64 - old.level as i64;
            box_.child(text(span(old, new)).font(type_::TITLE).color(t.text))
                .child(text(signed(delta)).font(heading(28.0)).color(delta_color(delta)))
                .child(note(&if picking { "Press the last day".into() } else { format!("{} → {}", size(old.level), size(new.level)) }))
        }
        None if picking => box_.child(text(format!("From {}", calendar::short(&picker.from))).font(type_::TITLE).color(t.text))
            .child(note("Now press the last day.")),
        None => box_.child(text("Only one scan here").font(type_::TITLE).color(t.text)).child(note("Press two days with scans.")),
    }
}

/// A range that takes one press, with what it comes to.
fn quick(s: &State, key: &str, label: &str, (old, new): (usize, usize), action: impl Fn(&mut State) + 'static) -> El {
    let t = theme();
    let delta = s.scans[new].level as i64 - s.scans[old].level as i64;
    let on = (s.old, s.new) == (old, new);
    pressable(row().key(key.to_string()).role("button").label(label.to_string()))
        .w_full().h(30.0).px(10.0).justify_between().center_y().radius(radius::SM)
        .fill(if on { t.indicator } else { t.control_track }).hover_fill(raised())
        .on_press(move |s: &mut State| {
            action(s);
            s.picker = None;
        })
        .child(text(label.to_string()).font(type_::LABEL).color(t.text))
        .child(text(signed(delta)).font(type_::LABEL).color(delta_color(delta)))
}

/// The dropdown under the range button: the calendar, and beside it what the choice comes to.
pub(crate) fn range_dropdown(s: &State, picker: &Picker) -> El {
    let t = theme();
    let days = days(&s.scans);
    let most = days.values().filter_map(|d| d.delta).map(i64::abs).max().unwrap_or(0);
    let ends = s.scans.first().zip(s.scans.last()).and_then(|(a, b)| calendar::month_of(&a.day).zip(calendar::month_of(&b.day)));
    let left = (picker.year, picker.month);
    let right = calendar::shift(picker.year, picker.month, 1);
    let (first, last) = ends.unwrap_or((right, right));
    let mut months = row().gap(20.0);
    // A history within one month needs no empty month beside it.
    let single = first == last;
    if !single {
        months = months.child(month_grid(picker, &days, most, left, left > first, false));
    }
    months = months.child(month_grid(picker, &days, most, right, false, !single && right < last));

    let mut quicks = col().w_full().gap(4.0);
    for (count, label) in [(1, "Last day"), (7, "Last 7 days"), (30, "Last 30 days")] {
        // Left out where the history does not reach that far.
        if let Some(pair) = s.preset_range(count) {
            quicks = quicks.child(quick(s, &format!("days-{count}"), label, pair, move |s| s.preset(count)));
        }
    }
    let all = (0, s.scans.len().saturating_sub(1));
    quicks = quicks.child(quick(s, "days-all", "Everything", all, move |s| s.compare(all.0, all.1)));
    let side = col().w(184.0).justify_between().child(readout(s, picker)).child(quicks);

    let key = |color, words: &str| row().gap(6.0).center_y().child(el().size(12.0, 3.0).radius(1.5).fill(color))
        .child(text(words.to_string()).font(type_::LABEL).color(t.text_secondary));
    let legend = row().gap(16.0).child(key(delta_color(1), "Grew")).child(key(delta_color(-1), "Shrank"));

    let enter = Transition::offset(0.0, -6.0).combined(Transition::opacity());
    row().key("calendar").anchored("range", Side::Bottom, Align::Center, 8.0)
        .padding(16.0).gap(20.0).radius(16.0).fill(t.card).border(1.0, t.card_border).shadow(8.0, 30.0, t.shadow)
        .on_escape(|s: &mut State, _| s.picker = None)
        // Takes the presses between the controls, which would otherwise reach the backdrop and close it.
        .on_press(|_: &mut State| {})
        .transition(Transition::asymmetric(enter, Transition::opacity())).transition_motion(tween(0.16), tween(0.1))
        .child(col().gap(10.0).child(months).child(legend))
        .child(el().w(1.0).h_full().fill(t.card_border))
        .child(side)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scan(day: &str, time: &str, total: u64) -> Scan {
        let taken = day.get(8..10).unwrap().parse::<i64>().unwrap() * 86400;
        Scan { id: 0, taken, when: format!("{} {time}", day), day: day.into(), total, level: total, avail: None, detailed: false }
    }

    #[test]
    fn a_day_is_measured_from_the_scan_before_it() {
        let scans = [scan("2026-12-01", "08:00", 10), scan("2026-12-01", "20:00", 12), scan("2026-12-04", "08:00", 9), scan("2026-12-04", "20:00", 15)];
        let days = days(&scans);
        assert_eq!((days["2026-12-01"].total, days["2026-12-01"].delta), (12, None));
        assert_eq!((days["2026-12-04"].total, days["2026-12-04"].delta), (15, Some(3)));
    }

    #[test]
    fn a_span_says_no_more_than_needed() {
        let (a, b, c) = (scan("2026-12-01", "08:00", 0), scan("2026-12-01", "20:00", 0), scan("2027-01-04", "08:00", 0));
        assert_eq!(span(&a, &b), "1 Dec, 08:00 → 20:00");
        assert_eq!(span(&a, &scan("2026-12-04", "08:00", 0)), "1 Dec → 4 Dec");
        assert_eq!(span(&a, &c), "1 Dec 2026 → 4 Jan 2027");
        assert_eq!((length(&a, &b), length(&a, &scan("2026-12-04", "08:00", 0))), (None, Some("3 days".into())));
    }
}
