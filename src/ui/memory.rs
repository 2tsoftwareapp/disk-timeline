//! Which apps hold the memory, largest first.

use rune::{Color, El, ScrollSpec, Spring, col, el, icon, row, text};
use rune::tok::{radius, type_};
use crate::calendar;
use crate::icons;
use crate::memory::history::{Compared, Day};
use crate::memory::{App, Totals};
use crate::state::State;
use crate::theme::{ROW_H, accent, danger, delta_color, entering, hand, heading, heat, raised, signed, size, theme, tween};
use crate::ui::waiting;
use crate::widgets::{card, centred, pressable, reveal_icon, segmented, squeezed};

const BAR: f32 = 120.0;
const CHANGE: f32 = 92.0;
const NOW: f32 = 72.0;
const BUTTONS: f32 = 30.0;
/// Changes smaller than this come and go all the time.
const NOISE: u64 = 10 << 20;
/// An app may have hundreds of processes.
const LISTED: usize = 12;

fn count(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

fn summary(totals: &Totals) -> El {
    let t = theme();
    let share = totals.used as f32 / totals.total.max(1) as f32;
    let color = if share >= 0.9 { danger() } else { accent() };
    let mut words = format!("{} available", size(totals.total.saturating_sub(totals.used)));
    if let Some(swapped) = totals.swapped.filter(|&s| s > 0) {
        words += &format!(" · {} moved to disk to make room", size(swapped));
    }
    let usage = format!("{} of {} of memory used", size(totals.used), size(totals.total));
    card().key("memory-used").padding(16.0).gap(8.0)
        .child(row().w_full().gap(8.0).center_y()
            .child(text(size(totals.used)).font(heading(30.0)).color(t.text).nowrap())
            .child(text(format!("of {} used", size(totals.total))).font(type_::BODY).color(t.text_secondary).nowrap())
            .child(el().grow(1.0))
            .child(text(words).font(type_::LABEL).color(t.text_secondary)))
        .child(row().w_full().h(8.0).radius(4.0).fill(t.control_track).label(usage)
            .child(el().key("memory-bar").flex_basis(0.0).grow(share).h(8.0).radius(4.0).fill(color))
            .child(el().flex_basis(0.0).grow(1.0 - share)))
}

/// The names above the rows. `help` says what the change is counted from.
fn columns(now: &str, help: String) -> El {
    let t = theme();
    let name = |label: &str| text(label.to_string()).font(type_::SECTION).color(t.text_secondary);
    row().key("columns").w_full().px(12.0).gap(12.0).center_y()
        .child(row().grow(1.0).min_w(0.0).child(name("App")))
        .child(el().w(BAR))
        .child(row().w(CHANGE).justify_end().child(name("Change")).help(help))
        .child(row().w(NOW).justify_end().child(name(now)))
        .child(el().w(BUTTONS))
}

fn change(delta: i64) -> El {
    let words = if delta.unsigned_abs() < NOISE { text("–").color(theme().text_secondary) } else { text(signed(delta)).color(delta_color(delta)) };
    row().w(CHANGE).justify_end().child(words.font(type_::LABEL).nowrap())
}

fn meter(share: f32, color: Color) -> El {
    el().w(BAR).h(6.0).radius(3.0).fill(theme().control_track).child(
        el().key("bar").w(BAR * share).h(6.0).radius(3.0).fill(color).motion(Spring::new(0.35, 0.0)),
    )
}

fn amount(bytes: u64) -> El {
    let words = if bytes == 0 { "–".to_string() } else { size(bytes) };
    row().w(NOW).justify_end().child(text(words).font(type_::TITLE).color(theme().text).nowrap())
}

fn line(s: &State, rank: usize, app: &App, largest: u64) -> El {
    let t = theme();
    let color = heat(rank);
    let share = app.bytes as f32 / largest.max(1) as f32;
    let mut about = count(app.processes.len(), "process", "processes");
    if !app.started_by.is_empty() {
        about += &format!(", started by {}", app.started_by.join(", "));
    }
    let open = s.memory.open.as_deref() == Some(app.id.as_str());
    let id = app.id.clone();
    let mut buttons = row().w(BUTTONS).justify_end();
    if let Some(path) = &app.path {
        buttons = buttons.child(reveal_icon("show", "Show in folder", &icons::OPEN, path.clone()));
    }
    let press = pressable(row().key("open").role("button").label(app.name.clone()))
        .press_scale(0.995)
        .grow(1.0).min_w(0.0).h(ROW_H).gap(12.0).center_y()
        .on_press(move |s: &mut State| s.toggle_app(&id))
        .child(icon(if open { &icons::CHEVRON } else { &icons::RIGHT }, 14.0).color(t.text_secondary))
        .child(col().grow(1.0).min_w(0.0)
            .child(squeezed(app.name.clone(), 10).font(type_::BODY).color(t.text))
            .child(text(about).font(type_::LABEL).color(t.text_secondary).truncate()))
        .child(meter(share, color))
        .child(change(s.memory.gained(app)))
        .child(amount(app.bytes));
    let top = row().w_full().px(12.0).gap(12.0).center_y().child(press).child(buttons);
    let mut line = col().key(format!("app-{}", app.id)).w_full().radius(radius::MD).fill(t.card)
        .hover_fill(Color::srgb(0x252528)).hover_motion(tween(0.1), tween(0.16))
        .child(top);
    if open {
        line = line.child(processes(app));
    }
    line
}

fn processes(app: &App) -> El {
    let t = theme();
    let small = |words: String| text(words).font(type_::LABEL).color(t.text_secondary);
    let mut list = col().key("processes").w_full().pl(38.0).pr(24.0 + BUTTONS).pb(10.0).gap(4.0);
    for process in app.processes.iter().take(LISTED) {
        let name = process.program.rsplit(std::path::is_separator).next().unwrap_or(&process.program).to_string();
        list = list.child(row().w_full().gap(12.0).center_y()
            .child(squeezed(name, 14).font(type_::LABEL).color(t.text).grow(1.0).min_w(0.0).help(process.program.clone()))
            .child(small(format!("PID {}", process.pid)).nowrap())
            .child(row().w(NOW).justify_end().child(small(size(process.bytes)).nowrap())));
    }
    if let Some(rest) = app.processes.get(LISTED..).filter(|rest| !rest.is_empty()) {
        let bytes = rest.iter().map(|p| p.bytes).sum();
        list = list.child(small(format!("and {}, {}", count(rest.len(), "smaller one", "smaller ones"), size(bytes))));
    }
    list
}

/// What the page is about, beside the choice between now and the days before.
fn note(s: &State, words: &str) -> El {
    row().w_full().gap(12.0).center_y()
        .child(text(words.to_string()).font(type_::LABEL).color(theme().text_secondary).truncate().grow(1.0).min_w(0.0))
        .child(segmented("memory-view", 64.0, Some(s.memory.by_day.into()), &[("memory-now", "Now"), ("memory-days", "Days")], |s, i| s.show_days(i == 1)))
}

fn rest(programs: usize, bytes: u64) -> El {
    row().key("small-apps").w_full().px(12.0).py(10.0)
        .child(text(format!("{} under 50 MB, {} together", count(programs, "more program", "more programs"), size(bytes)))
            .font(type_::LABEL).color(theme().text_secondary))
}

const DAY_H: f32 = 44.0;

fn about(day: &Day) -> String {
    format!("{} · {} of {} used on average, {} at most", calendar::short(&day.day), size(day.used), size(day.total), size(day.peak))
}

/// One bar per day, as high as the memory was full.
fn bars(s: &State, old: &str, new: &str) -> El {
    let t = theme();
    // As many as fit across the smallest window.
    let shown = &s.memory.days[s.memory.days.len().saturating_sub(28)..];
    let mut bars = row().gap(4.0);
    for day in shown {
        let h = (DAY_H * day.used as f32 / day.total.max(1) as f32).clamp(4.0, DAY_H);
        let fill = if day.day == new {
            accent()
        } else if day.day == old {
            t.text_secondary
        } else {
            raised()
        };
        let (pressed, hovered) = (day.day.clone(), day.day.clone());
        let slot = pressable(col().key(format!("day-{}", day.day)).role("button").label(about(day)))
            .w(22.0).gap(3.0).hover_brightness(1.5)
            .on_hover_change(move |s: &mut State, inside, _| {
                // Going from bar to bar, the new one may be entered before the old one is left.
                if inside {
                    s.memory.pointed = Some(hovered.clone());
                } else if s.memory.pointed.as_ref() == Some(&hovered) {
                    s.memory.pointed = None;
                }
            })
            .on_press(move |s: &mut State| s.pick_day(&pressed))
            .child(el().size(22.0, DAY_H).child(el().absolute(0.0, DAY_H - h).size(22.0, h).radius(4.0).fill(fill)))
            .child(centred(text(day.day[8..].trim_start_matches('0').to_string()).font(type_::LABEL).color(t.text_secondary)));
        bars = bars.child(slot);
    }
    let pointed = s.memory.pointed.as_ref().and_then(|p| shown.iter().find(|d| d.day == *p));
    let caption = match pointed {
        Some(day) => about(day),
        None if s.memory.picking => format!("{} · press another day to compare it with", calendar::short(new)),
        None if s.memory.days.len() < 2 => "One more day is needed to compare".into(),
        None if old == new => format!("{} · press a day, then another, to compare them", calendar::short(new)),
        None => format!("{} → {} · press two days to compare others", calendar::short(old), calendar::short(new)),
    };
    let color = if pointed.is_some() { t.text } else { t.text_secondary };
    card().key("memory-bars").padding(14.0).gap(6.0)
        .child(centred(bars))
        .child(centred(text(caption).font(hand(16.0)).color(color)))
}

fn compared(rank: usize, app: &Compared, largest: u64, old: &str, new: &str) -> El {
    let t = theme();
    let mut about = if app.new == 0 { format!("not seen on {}", calendar::short(new)) } else { format!("{} at most", size(app.peak)) };
    if old != new {
        let before = if app.old == 0 { "not seen".to_string() } else { size(app.old) };
        about += &format!(" · {before} on {}", calendar::short(old));
    }
    let delta = if old == new { 0 } else { app.new as i64 - app.old as i64 };
    row().key(format!("compared-{}", app.id)).w_full().h(ROW_H).px(12.0).gap(12.0).center_y().radius(radius::MD).fill(t.card)
        .child(col().grow(1.0).min_w(0.0)
            .child(squeezed(app.name.clone(), 10).font(type_::BODY).color(t.text))
            .child(text(about).font(type_::LABEL).color(t.text_secondary).truncate()))
        .child(meter(app.new as f32 / largest.max(1) as f32, heat(rank)))
        .child(change(delta))
        .child(amount(app.new))
        .child(el().w(BUTTONS))
}

fn days_page(s: &State) -> El {
    let icon = if cfg!(target_os = "macos") { "the menu bar icon" } else { "the tray icon" };
    let page = entering(col().key("memory-by-day").w_full().grow(1.0).min_h(0.0).gap(12.0))
        .child(note(s, &format!("Averages while each app ran. Saved every 10 minutes while {icon} is there.")));
    let Some((old, new)) = s.memory.pair() else {
        return page.child(waiting(s, "No readings yet", "The first one is saved within a minute.".into()));
    };
    let (large, small) = s.memory.split_compared();
    let largest = large.first().map_or(0, |a| a.new);
    let mut lines = col().w_full().gap(4.0);
    for (rank, app) in large.into_iter().enumerate() {
        lines = lines.child(compared(rank, app, largest, old, new));
    }
    if !small.is_empty() {
        lines = lines.child(rest(small.len(), small.iter().map(|a| a.new).sum()));
    }
    page.child(bars(s, old, new))
        .child(columns(&calendar::short(new), format!("Since {}", calendar::short(old))))
        .child(col().key("memory-compared").w_full().grow(1.0).min_h(0.0).scroll(ScrollSpec::default()).child(lines))
}

pub(crate) fn memory_page(s: &State) -> El {
    if s.memory.by_day {
        return days_page(s);
    }
    let Some(totals) = &s.memory.totals else {
        return waiting(s, if s.memory.reading.is_some() { "Looking at what is running…" } else { "Nothing to show" }, String::new());
    };
    let (large, small) = s.memory.split();
    let largest = large.first().map_or(0, |a| a.bytes);
    let mut lines = col().w_full().gap(4.0);
    for (rank, app) in large.iter().enumerate() {
        lines = lines.child(line(s, rank, app, largest));
    }
    if !small.is_empty() {
        lines = lines.child(rest(small.len(), small.iter().map(|a| a.bytes).sum()));
    }
    entering(col().key("memory").w_full().grow(1.0).min_h(0.0).gap(12.0))
        .child(summary(totals))
        .child(note(s, "Read again every 10 seconds. Counts what was compressed or moved to disk too, so apps can add up to more."))
        .child(columns("Now", "Since you first opened this page".into()))
        .child(col().key("memory-apps").w_full().grow(1.0).min_h(0.0).scroll(ScrollSpec::default()).child(lines))
}
