//! The number to read first and the timeline under it.

use rune::{El, col, el, icon, row, text};
use rune::tok::type_;
use crate::calendar;
use crate::db;
use crate::ui::header::gauge;
use crate::ui::range::{length, span};
use crate::icons;
use crate::state::{Item, State, View};
use crate::theme::{ARROW, UNDERLINE, accent, delta_color, hand, heading, heat, raised, shrank, signed, size, theme};
use crate::widgets::{centred, pressable, sketch, squeezed};

/// Shows the range being compared; pressing it opens the calendar.
pub(crate) fn range_button(s: &State) -> El {
    let t = theme();
    let (old, new) = (&s.scans[s.old], &s.scans[s.new]);
    let open = s.picker.is_some();
    let mut button = pressable(row().key("range").role("button").label("Choose a time range"))
        .expanded(open)
        .h(34.0).px(14.0).gap(10.0).center_y().radius(17.0).fill(if open { raised() } else { t.control_off })
        .hover_fill(raised())
        .on_press(State::open_picker)
        .child(icon(&icons::CALENDAR, 15.0).color(t.text_secondary))
        .child(text(span(old, new)).font(type_::TITLE).color(t.text));
    if let Some(length) = length(old, new) {
        button = button.child(text(length).font(type_::LABEL).color(t.text_secondary));
    }
    button.child(icon(&icons::CHEVRON, 13.0).color(t.text_secondary))
}

/// The strokes start once the number is well under way.
fn pen(s: &State) -> f32 {
    ((s.progress() - 0.4) / 0.6).clamp(0.0, 1.0)
}

/// A note beside the number, naming the row on screen that moved most in the same direction.
fn margin_note(s: &State, total: i64) -> El {
    let t = theme();
    // Below the root the rows are only part of the folder the number is about.
    let whole = s.view == View::Hot || s.trail.len() == 1;
    let same_way = |i: &&Item| i.change.dir.is_some() && i.change.delta().signum() == total.signum();
    let top = s.items.iter().filter(same_way).max_by_key(|i| i.change.delta().abs());
    let Some(top) = top.filter(|_| whole && total != 0) else { return el() };
    let (words, color) = if total > 0 { ("mostly in", heat(0)) } else { ("mostly from", shrank()) };
    row().key("note").gap(4.0).center_y()
        .child(sketch(&ARROW, 50.0, 32.0, t.text_secondary, pen(s)))
        .child(col().w(160.0).help(top.change.name.clone())
            .child(text(words).font(hand(17.0)).color(t.text_secondary))
            .child(squeezed(top.change.name.clone(), 6).font(hand(20.0)).color(color)))
}

/// The one thing to read first: how much the folder grew, between which scans.
pub(crate) fn summary(s: &State) -> El {
    let t = theme();
    let (old, new, left_out) = s.totals;
    let total = new as i64 - old as i64;
    let verb = match total.signum() {
        1 => "Grew",
        -1 => "Shrank",
        _ => "Unchanged",
    };
    // Both ends often round to the same figure, which then only needs saying once.
    let totals = if size(old) == size(new) { size(new) } else { format!("{} → {}", size(old), size(new)) };
    let number = |bytes: i64| text(signed(bytes)).font(heading(52.0)).color(delta_color(total)).nowrap();
    // The final figure holds the width while the one on screen counts up, or the notes would shake.
    let counter = row().key("number")
        .child(number(total).opacity(0.0))
        .child(row().absolute(0.0, 0.0).w_full().justify_center().child(number((total as f64 * s.progress() as f64) as i64)));
    let mut hero = col().key("summary").w_full().gap(4.0)
        .child(col().w_full().gap(2.0)
            .child(centred(text(format!("{verb} · total {totals}")).font(type_::LABEL).color(t.text_secondary)))
            // Only the number stands between the two sides, so what they hold sits right against it
            // however long the number or wide the window is. Both take the same room, which keeps
            // the number in the middle.
            .child(row().w_full().gap(16.0).center_y()
                .child(row().grow(1.0).min_w(0.0).justify_end().child(gauge(s)))
                .child(counter)
                .child(row().grow(1.0).min_w(0.0).child(margin_note(s, total))))
            .child(centred(sketch(&UNDERLINE, 220.0, 16.0, delta_color(total), pen(s)))))
        .child(centred(range_button(s)));
    if let Some(days) = s.short {
        let note = format!("Less than {days} days of data, comparing from the oldest scan.");
        hero = hero.child(centred(text(note).font(type_::LABEL).color(t.text_secondary)));
    }
    if left_out {
        let note = "A folder that only one of these scans measured is left out of both.";
        hero = hero.child(centred(text(note).font(type_::LABEL).color(t.text_secondary)));
    }
    hero.child(timeline(s))
}

/// "29 Dec, 20:07".
pub(crate) fn moment(scan: &db::Scan) -> String {
    format!("{}, {}", calendar::short(&scan.day), scan.time())
}

/// One scan in words: when, how much, and what changed since the one before.
pub(crate) fn about(s: &State, i: usize) -> String {
    let scan = &s.scans[i];
    let change = match i.checked_sub(1).map(|before| &s.scans[before]) {
        Some(before) => format!("{} since {}", signed(scan.level as i64 - before.level as i64), moment(before)),
        None => "first scan".into(),
    };
    format!("{} · {} · {change}", moment(scan), size(scan.total))
}

const BAR_H: f32 = 36.0;

/// One bar per scan. Pressing one compares it with the latest.
fn timeline(s: &State) -> El {
    let t = theme();
    // As many as fit across the smallest window, with a date at each end.
    let first = s.scans.len().saturating_sub(50);
    let shown = &s.scans[first..];
    let low = shown.iter().map(|x| x.level).min().unwrap_or(0);
    let high = shown.iter().map(|x| x.level).max().unwrap_or(0);
    let mut bars = row().gap(4.0);
    // Wide while there are few scans, so a new history does not look like a speck.
    let w = (600.0 / shown.len().max(1) as f32 - 4.0).clamp(8.0, 32.0);
    for (i, scan) in shown.iter().enumerate().map(|(i, scan)| (i + first, scan)) {
        // Measured from the lowest, or a few GB on top of a hundred would not show.
        let share = if high > low { (scan.level - low) as f32 / (high - low) as f32 } else { 0.5 };
        let h = 8.0 + (BAR_H - 8.0) * share;
        // The older end is pale and the newer one blue, so the two ends can be told apart.
        let fill = if i == s.new {
            accent()
        } else if i == s.old {
            t.text_secondary
        } else if i > s.old && i < s.new {
            accent().alpha(0.4)
        } else {
            raised()
        };
        let (id, label) = (scan.id, about(s, i));
        let mut slot = el().key(format!("scan-{}", scan.id)).size(w, BAR_H)
            .on_hover_change(move |s: &mut State, inside, _| {
                // Going from bar to bar, the new one may be entered before the old one is left.
                if inside {
                    s.pointed = Some(id);
                } else if s.pointed == Some(id) {
                    s.pointed = None;
                }
            })
            .child(el().absolute(0.0, BAR_H - h).size(w, h).radius(4.0).fill(fill));
        if i + 1 < s.scans.len() {
            slot = pressable(slot.role("button").label(label))
                .hover_brightness(1.5)
                .on_press(move |s: &mut State| {
                    s.compare(i, s.scans.len() - 1);
                });
        }
        bars = bars.child(slot);
    }
    let date = |scan: Option<&db::Scan>| {
        text(scan.map_or_else(String::new, moment)).font(hand(15.0)).color(t.text_secondary)
    };
    let pointed = s.pointed.and_then(|id| s.scans.iter().position(|scan| scan.id == id));
    let caption = pointed.map_or_else(
        || format!("{} – {} · click a bar to compare with the latest", size(low), size(high)),
        |i| about(s, i),
    );
    let color = if pointed.is_some() { t.text } else { t.text_secondary };
    col().w_full().gap(2.0)
        .child(row().w_full().justify_center().center_y().gap(8.0).child(date(shown.first())).child(bars).child(date(shown.last())))
        .child(centred(text(caption).font(hand(15.0)).color(color)))
}
