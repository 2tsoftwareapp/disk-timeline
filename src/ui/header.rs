//! Watched folders, the scan and trash buttons, and the state of the disk.

use rune::{Color, Cycle, El, col, el, row, text};
use rune::tok::type_;
use crate::db;
use crate::actions::{BIN, BIN_TITLE};
use crate::state::State;
use crate::theme::{accent, danger, hand, raised, size, theme};
use crate::widgets::{button, card, quiet, shorten};

pub(crate) fn header(s: &State) -> El {
    let t = theme();
    let scanning = s.scanning.is_some();
    let mut actions = row().gap(10.0).center_y();
    if scanning {
        // There is no total to measure against, so only show that it is working.
        let mut dots = row().key("busy").gap(4.0).center_y();
        for phase in [0.0, 0.15, 0.3] {
            dots = dots.child(el().size(6.0, 6.0).radius(3.0).fill(accent()).cycle(Cycle {
                period: 1.0,
                phase,
                stops: &[(0.0, 0.25), (0.3, 1.0), (0.6, 0.25), (1.0, 0.25)],
                still: 1.0,
                fps: 30.0,
            }));
        }
        actions = actions.child(dots);
    }
    if s.show_trash {
        actions = actions.child(quiet("trash-list", &format!("Close {BIN}"), State::toggle_trash));
    } else if !s.trash.is_empty() {
        let bytes = s.trash.iter().filter_map(|i| i.bytes).sum();
        actions = actions.child(quiet("trash-list", &format!("{BIN_TITLE} · {}", size(bytes)), State::toggle_trash));
    }
    let label = if scanning { s.scan_label() } else { "Scan now".to_string() };
    let fill = if scanning { t.control_off } else { accent() };
    let hover = if scanning { t.control_off } else { Color::srgb(0x5286fd) };
    card().key("header").px(10.0).py(8.0).child(row().w_full().gap(12.0).center_y()
        .child(folders(s))
        .child(actions.child(button("scan", &label, fill, hover, State::start_scan))))
}

/// The watched folders; the one on screen is filled.
fn folders(s: &State) -> El {
    let t = theme();
    // Gives way when there are many, so the buttons on the right stay in the window.
    let mut chips = row().key("roots").shrink().min_w(0.0).gap(4.0).center_y().scroll_x().scroll_edge_fade(20.0);
    for (i, root) in s.roots.iter().enumerate() {
        let path = root.to_string_lossy().into_owned();
        // The last name tells them apart, the whole path is in the tooltip.
        let label = if *root == s.home { "~".into() } else { shorten(&root.file_name().unwrap_or(root.as_os_str()).to_string_lossy(), 22) };
        let fill = if *root == s.root { accent().alpha(0.3) } else { t.card };
        let root = root.clone();
        chips = chips.child(button(&format!("root-{i}"), &label, fill, raised(), move |s| s.switch_root(root.clone())).help(path));
    }
    let mut folders = row().grow(1.0).min_w(0.0).gap(4.0).center_y().child(chips).child(quiet("root-add", "+ Add folder", State::choose_folder));
    if s.root != s.home {
        folders = folders.child(button("root-remove", "Stop watching", t.bg, raised(), State::remove_root));
    }
    folders
}

/// How full the disk is, one square for each tenth, with a note in the margin's handwriting.
pub(crate) fn gauge(s: &State) -> El {
    let t = theme();
    let Some((free, total)) = s.space else { return el() };
    let used = total.saturating_sub(free);
    let share = used as f32 / total.max(1) as f32;
    let low = s.settings.nearly_full(free, total);
    let color = if low { danger() } else { accent() };
    let filled = (share * 10.0).round() as usize;
    let mut squares = row().gap(4.0);
    for i in 0..10 {
        let square = el().size(11.0, 11.0).radius(3.0).border(1.5, color);
        squares = squares.child(if i < filled { square.fill(color) } else { square });
    }
    let usage = format!("{} of {} used", size(used), size(total));
    col().key("disk").gap(2.0)
        .child(squares.help(usage.clone()).label(usage))
        .child(text(format!("{} free", size(free))).font(hand(20.0)).color(if low { danger() } else { t.text }))
        .child(text(outlook(s, free)).font(type_::LABEL).color(t.text_secondary))
}

/// When the disk on screen fills up, going by the scans of this folder.
fn outlook(s: &State, free: u64) -> String {
    forecast(&db::forecast(&s.scans, free))
}

pub(crate) fn forecast(forecast: &db::Forecast) -> String {
    match *forecast {
        db::Forecast::Waiting(have) => match db::FORECAST_DAYS.saturating_sub(have) {
            1 => "forecast in 1 day".into(),
            days => format!("forecast in {days} days"),
        },
        db::Forecast::NotFilling => "not filling up".into(),
        db::Forecast::Days(days) if days > 365 => "full in over a year".into(),
        db::Forecast::Days(days) => format!("full in about {days} days"),
    }
}
