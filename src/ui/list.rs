//! The rows and what filters them.

use rune::{Color, El, Spring, el, icon, row, text};
use rune::tok::{radius, type_};
use crate::icons;
use crate::state::{Filter, State, View};
use crate::theme::{ROW_H, danger, delta_color, heading, heat, raised, signed, size, theme, tween};
use crate::ui::map::TILES;
use crate::ui::menu::with_menu;
use crate::widgets::{button, icon_button, segmented};

pub(crate) fn toolbar(s: &State) -> El {
    let t = theme();
    let mut left = row().gap(10.0).center_y();
    if s.view == View::List {
        left = left.child(segmented(
            "filter",
            64.0,
            Some(s.filter as usize),
            &[("f-all", "All"), ("f-changed", "Changed"), ("f-grew", "Grew"), ("f-shrank", "Shrank")],
            |s, i| {
                s.filter = [Filter::All, Filter::Changed, Filter::Grew, Filter::Shrank][i];
                s.refresh();
            },
        ));
    }
    let drawable = s.items.iter().filter(|i| i.change.new > 0).count();
    if s.view == View::Map && drawable > TILES {
        left = left.child(
            text(format!("Showing the {TILES} largest of {drawable} items.")).font(type_::LABEL).color(t.text_secondary),
        );
    }
    if s.view == View::Map {
        left = left.child(text("▲ grew  ▼ shrank").font(type_::LABEL).color(t.text_secondary));
    }
    row().w_full().justify_between().center_y().child(left).child(segmented(
        "view",
        112.0,
        Some(s.view as usize),
        &[("view-list", "List"), ("view-map", "Treemap"), ("view-hot", "Biggest growth")],
        |s, i| s.set_view([View::List, View::Map, View::Hot][i]),
    ))
}

pub(crate) fn crumbs(s: &State) -> El {
    let t = theme();
    let mut crumbs = row().key("crumbs").gap(2.0).center_y();
    for (depth, (_, name)) in s.trail.iter().enumerate() {
        let label = if depth == 0 && s.root == s.home { "~" } else { name };
        if depth > 0 {
            crumbs = crumbs.child(text("›").font(type_::BODY).color(t.text_secondary));
        }
        let fill = if depth + 1 == s.trail.len() { t.control_off } else { t.bg };
        crumbs = crumbs.child(button(&format!("crumb-{depth}"), label, fill, raised(), move |s| {
            s.trail.truncate(depth + 1);
            s.refresh();
        }));
    }
    crumbs
}

pub(crate) fn line(s: &State, i: usize) -> El {
    let t = theme();
    let c = &s.items[i].change;
    let dir = c.dir;
    let delta = c.delta();
    let share = delta.unsigned_abs() as f32 / s.largest.max(1) as f32;
    // Growers come first in the list, so a grower's row number is its rank.
    let color = if delta > 0 { heat(i) } else { delta_color(delta) };
    let gone = dir.is_some_and(|id| s.trashed.contains(&id));
    let mut name = c.name.clone();
    if c.partial {
        name.push_str("  ⚠ not fully readable");
    }
    if gone {
        name.push_str("  (moved to trash)");
    } else if s.items[i].rebuildable {
        name.push_str("  · can be rebuilt");
    }
    let name_color = if gone || dir.is_none() { t.text_secondary } else { t.text };
    let open = row().key("open").grow(1.0).min_w(0.0).h(ROW_H).gap(12.0).center_y()
        .focusable(dir.is_some())
        .on_press(move |s: &mut State| {
            if let Some(i) = s.index(dir) {
                s.open_dir(i);
            }
        })
        .child(row().w(20.0).justify_end().child(
            text(if delta > 0 { (i + 1).to_string() } else { String::new() }).font(heading(13.0)).color(color),
        ))
        .child(icon(if dir.is_some() { &icons::FOLDER } else { &icons::FILE }, 14.0)
            .color(if delta == 0 { t.text_secondary } else { color }))
        .child(text(name).font(type_::BODY).color(name_color).grow(1.0).min_w(0.0).truncate())
        .child(el().w(120.0).h(6.0).radius(3.0).fill(t.control_track).child(
            el().key("bar").w(120.0 * share).h(6.0).radius(3.0).fill(color).motion(Spring::new(0.35, 0.0)),
        ))
        .child(row().w(92.0).justify_end().child(text(signed(delta)).font(type_::TITLE).color(color)))
        .child(row().w(72.0).justify_end().child(text(size(c.new)).font(type_::LABEL).color(t.text_secondary)));
    // A fixed width keeps the columns aligned across rows with fewer buttons.
    let mut buttons = row().key("actions").w(96.0).gap(6.0).center_y().justify_end();
    // A directory only the older scan has is no longer there to act on.
    if s.present(i) {
        buttons = buttons.child(icon_button("show", "Open folder", &icons::OPEN, move |s| {
            if let Some(i) = s.index(dir) {
                s.show(i);
            }
        }));
        if dir.is_some() {
            let trash = move |s: &mut State| {
                if let Some(i) = s.index(dir) {
                    s.trash(i);
                }
            };
            buttons = buttons.child(if s.confirm == dir {
                button("trash", "Delete?", danger(), danger(), trash)
            } else {
                icon_button("trash", "Delete (move to trash)", &icons::TRASH, trash)
            });
        }
    }
    // Only when the window opens: a new pair of dates should not blink the whole list.
    let fade = if s.plays > 1 { 1.0 } else { ((s.progress() - 0.05 * i.min(10) as f32) / 0.5).clamp(0.0, 1.0) };
    let line = row().w_full().h(ROW_H).px(12.0).gap(8.0).center_y().radius(radius::MD).fill(t.card).opacity(fade)
        .hover_fill(Color::srgb(0x252528)).hover_motion(tween(0.1), tween(0.16))
        .child(open).child(buttons);
    with_menu(line, dir)
}

/// Column names, laid out with the same widths as `line`.
pub(crate) fn columns(first: &str) -> El {
    let t = theme();
    let name = |label: &str| text(label.to_string()).font(type_::SECTION).color(t.text_secondary);
    row().key("columns").w_full().px(12.0).gap(8.0).center_y()
        .child(row().grow(1.0).min_w(0.0).gap(12.0).center_y()
            .child(row().grow(1.0).min_w(0.0).child(name(first)))
            .child(el().w(120.0))
            .child(row().w(92.0).justify_end().child(name("Change")))
            .child(row().w(72.0).justify_end().child(name("Now"))))
        .child(el().w(96.0))
}
