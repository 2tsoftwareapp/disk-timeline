//! The rows and what filters them.

use rune::{Align, Color, El, Side, Spring, col, el, icon, row, text};
use rune::tok::{radius, type_};
use crate::actions::BIN;
use crate::icons;
use crate::state::{Filter, State, View};
use crate::theme::{ROW_H, accent, danger, delta_color, heading, heat, raised, signed, size, theme, tween};
use crate::ui::map::TILES;
use crate::state::overview::Group;
use crate::export::Format;
use crate::ui::menu::{On, with_menu};
use crate::widgets::{button, icon_button, segmented, shorten, squeezed};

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
    if s.view == View::Hot {
        left = left.child(segmented("hot-kind", 72.0, Some(usize::from(s.hot_files)), &[("hot-folders", "Folders"), ("hot-files", "Files")], |s, i| {
            s.hot_files = i == 1;
            s.refresh();
        }));
    }
    if s.view == View::History {
        left = left.child(segmented("group", 64.0, Some(s.group as usize), &[("by-day", "Days"), ("by-week", "Weeks"), ("by-month", "Months")], |s, i| {
            s.group = [Group::Day, Group::Week, Group::Month][i];
            s.read_history();
        }));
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
    row().w_full().justify_between().center_y().child(left).child(row().gap(8.0).center_y()
        .child(segmented(
            "view",
            98.0,
            Some(s.view as usize),
            &[("view-list", "List"), ("view-map", "Treemap"), ("view-hot", "Biggest growth"), ("view-history", "History")],
            |s, i| s.set_view([View::List, View::Map, View::Hot, View::History][i]),
        ))
        .child(icon_button("export", "Save this comparison", &icons::SAVE, |s| s.export_open = true)))
}

/// The kinds of file a comparison can be saved as. None while it is closed.
pub(crate) fn export_menu(s: &State) -> Option<El> {
    if !s.export_open {
        return None;
    }
    let t = theme();
    let mut list = col().key("export-menu").role("menu").label("Save this comparison").anchored("export", Side::Bottom, Align::End, 6.0)
        .w(230.0).padding(5.0).radius(radius::MD).fill(t.control_off).border(1.0, t.card_border).shadow(8.0, 30.0, t.shadow)
        .focus_group()
        .modal(true, |s: &mut State| s.export_open = false);
    let kinds = [(Format::Html, "Report", "to read or print"), (Format::Csv, "CSV", "for a spreadsheet"), (Format::Json, "JSON", "for a program")];
    for (format, name, about) in kinds {
        list = list.child(row().key(format!("export-{}", format.name())).role("menuitem").label(format!("{name}, {about}")).w_full().h(30.0).px(10.0).gap(8.0)
            .center_y().radius(radius::SM).hover_fill(accent()).focus_fill(accent()).focus_ring(0.0, 0.0, accent()).focusable(true)
            .on_press(move |s: &mut State| s.export(format))
            .child(text(name).font(type_::BODY).color(t.text))
            .child(text(about).font(type_::LABEL).color(t.text_secondary)));
    }
    Some(list)
}

fn root_name(s: &State) -> String {
    if s.root == s.home { "~".into() } else { s.root.file_name().unwrap_or(s.root.as_os_str()).to_string_lossy().into_owned() }
}

pub(crate) fn crumbs(s: &State) -> El {
    let t = theme();
    let mut crumbs = row().key("crumbs").gap(2.0).center_y();
    for (depth, (_, name)) in s.trail.iter().enumerate() {
        // A deep trail keeps its start and the last two, so it always fits.
        if depth > 0 && depth + 2 < s.trail.len() {
            if depth == 1 {
                let above = s.trail.len() - 3;
                crumbs = crumbs.child(text("›").font(type_::BODY).color(t.text_secondary))
                    .child(button("crumb-more", "…", t.bg, raised(), move |s| s.go_up(above)).label("Go up"));
            }
            continue;
        }
        let whole = if depth == 0 { root_name(s) } else { name.clone() };
        let label = shorten(&whole, 22);
        if depth > 0 {
            crumbs = crumbs.child(text("›").font(type_::BODY).color(t.text_secondary));
        }
        let fill = if depth + 1 == s.trail.len() && !(s.loose && s.view == View::List) { t.control_off } else { t.bg };
        crumbs = crumbs.child(button(&format!("crumb-{depth}"), &label, fill, raised(), move |s| {
            s.go_up(depth);
        }).help(whole));
    }
    if s.loose && s.view == View::List {
        crumbs = crumbs.child(text("›").font(type_::BODY).color(t.text_secondary)).child(row().h(26.0).px(10.0).center_y().radius(radius::SM).fill(t.control_off)
            .child(text("Files in this folder").font(type_::LABEL).color(t.text)));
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
        name.push_str(&format!("  (moved to {BIN})"));
    } else if let Some(kind) = s.items[i].kind {
        name.push_str(&format!("  · {}, made again {}", kind.name, kind.back));
    }
    let name_color = if gone || dir.is_none() { t.text_secondary } else { t.text };
    let open = row().key("open").grow(1.0).min_w(0.0).h(ROW_H).gap(12.0).center_y()
        .focusable(true)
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
        .child(squeezed(name, 14).font(type_::BODY).color(name_color).grow(1.0).min_w(0.0).help(s.path(i).to_string_lossy().into_owned()))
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
        if dir.is_some() && !s.in_trash(&s.path(i)) {
            let trash = move |s: &mut State| {
                if let Some(i) = s.index(dir) {
                    s.trash(i);
                }
            };
            buttons = buttons.child(if s.confirm == dir {
                button("trash", "Delete?", danger(), danger(), trash)
            } else {
                icon_button("trash", &format!("Delete (move to {BIN})"), &icons::TRASH, trash)
            });
        }
    }
    // Only when the window opens: a new pair of dates should not blink the whole list.
    let fade = if s.plays > 1 { 1.0 } else { ((s.progress() - 0.05 * i.min(10) as f32) / 0.5).clamp(0.0, 1.0) };
    let line = row().w_full().h(ROW_H).px(12.0).gap(8.0).center_y().radius(radius::MD).fill(t.card).opacity(fade)
        .hover_fill(Color::srgb(0x252528)).hover_motion(tween(0.1), tween(0.16))
        .child(open).child(buttons);
    with_menu(line, On::Dir(dir))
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
