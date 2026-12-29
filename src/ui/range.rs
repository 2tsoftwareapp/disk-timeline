//! The calendar that picks two days to compare.

use rune::{Align, El, Side, Transition, col, row, text};
use rune::tok::{radius, type_};
use crate::calendar;
use crate::state::{Picker, State};
use crate::theme::{accent, raised, theme, tween};
use crate::widgets::{button, pressable, quiet};

const CELL: f32 = 30.0;

const MONTHS: [&str; 12] = ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];

/// "2026-12-29" as "29/12".
fn short_day(day: &str) -> String {
    format!("{}/{}", day.get(8..10).unwrap_or(""), day.get(5..7).unwrap_or(""))
}

fn month_grid(s: &State, picker: &Picker, year: i32, month: u32, turn: i32) -> El {
    let t = theme();
    let arrow = |key: &str, glyph: &str, by: i32| {
        let slot = row().w(CELL).justify_center();
        if turn == by { slot.child(quiet(key, glyph, move |s| s.turn_month(by))) } else { slot }
    };
    let title = row().w_full().justify_between().center_y()
        .child(arrow("month-prev", "‹", -1))
        .child(text(format!("{} {year}", MONTHS[month as usize - 1])).font(type_::TITLE).color(t.text))
        .child(arrow("month-next", "›", 1));
    let mut names = row();
    for name in ["Mo", "Tu", "We", "Th", "Fr", "Sa", "Su"] {
        names = names.child(row().w(CELL).justify_center().child(text(name).font(type_::SECTION).color(t.text_secondary)));
    }
    let mut grid = col().gap(2.0).child(title).child(names);
    let (from, to) = picker.shown();
    let lead = calendar::first_weekday(year, month);
    let length = calendar::month_len(year, month);
    for week in 0..6 {
        let mut cells = row().h(CELL - 2.0);
        for weekday in 0..7 {
            let slot = week * 7 + weekday;
            let mut cell = row().size(CELL, CELL - 2.0).center_y().justify_center();
            if slot >= lead && slot - lead < length {
                let date = slot - lead + 1;
                let day = calendar::day(year, month, date);
                let scanned = s.scans.iter().any(|scan| scan.day == day);
                let (first, last) = (day == from, day == to);
                let color = if scanned || first || last { t.text } else { t.text_secondary.alpha(0.35) };
                // One band from end to end: only its outer corners are round.
                if first || last {
                    let left = if first { radius::SM } else { 0.0 };
                    let right = if last { radius::SM } else { 0.0 };
                    cell = cell.fill(accent()).corners([left, right, right, left]);
                } else if from < day.as_str() && day.as_str() < to {
                    cell = cell.fill(accent().alpha(0.22));
                } else if scanned {
                    // Marks the days that can be picked.
                    cell = cell.fill(t.control_off).radius(radius::SM);
                } else {
                    cell = cell.radius(radius::SM);
                }
                if scanned {
                    let (pressed, hovered) = (day.clone(), day.clone());
                    cell = pressable(cell.key(format!("day-{day}")).role("button").label(day))
                        .hover_fill(if first || last { accent() } else { raised() })
                        .on_hover(move |s: &mut State| s.preview(&hovered))
                        .on_press(move |s: &mut State| s.pick(pressed.clone()));
                }
                cell = cell.child(text(date.to_string()).font(type_::LABEL).color(color));
            }
            cells = cells.child(cell);
        }
        grid = grid.child(cells);
    }
    grid
}

/// The dropdown under the range button: presets on the left, two months, then the draft.
pub(crate) fn range_dropdown(s: &State, picker: &Picker) -> El {
    let t = theme();
    let mut presets = col().w(96.0).gap(4.0);
    for (days, label) in [(1, "Yesterday"), (7, "7 days"), (30, "30 days")] {
        let fill = if s.preset == Some(days) { t.indicator } else { t.card };
        presets = presets.child(button(&format!("days-{days}"), label, fill, raised(), move |s| {
            s.preset(days);
            s.picker = None;
        }));
    }
    let (next_year, next_month) = calendar::shift(picker.year, picker.month, 1);
    let months = row().gap(16.0)
        .child(month_grid(s, picker, picker.year, picker.month, -1))
        .child(month_grid(s, picker, next_year, next_month, 1));
    let drafted = s.drafted();
    let ready = drafted.is_some();
    // Names the scans that will really be compared, which may be narrower than the days picked.
    let status = match drafted {
        _ if picker.to.is_none() => format!("From {}: pick the last day", short_day(&picker.from)),
        Some((old, new)) => format!("Compare {} → {}", s.scans[old].when, s.scans[new].when),
        None => "This range has fewer than 2 scans".to_string(),
    };
    let footer = row().w_full().justify_between().center_y()
        .child(text(status).font(type_::LABEL).color(t.text_secondary))
        .child(row().gap(8.0)
            .child(quiet("calendar-cancel", "Cancel", |s| s.picker = None))
            .child(button("calendar-apply", "Apply", accent(), accent(), State::apply).opacity(if ready { 1.0 } else { 0.4 })));
    let enter = Transition::offset(0.0, -6.0).combined(Transition::opacity());
    row().key("calendar").anchored("range", Side::Bottom, Align::End, 6.0)
        .padding(12.0).gap(12.0).radius(14.0).fill(t.card).border(1.0, t.card_border).shadow(8.0, 30.0, t.shadow)
        .on_escape(|s: &mut State, _| s.picker = None)
        // Takes the presses between the controls, which would otherwise reach the backdrop and close it.
        .on_press(|_: &mut State| {})
        .transition(Transition::asymmetric(enter, Transition::opacity())).transition_motion(tween(0.16), tween(0.1))
        .child(presets)
        .child(col().gap(8.0).child(months).child(footer))
}
