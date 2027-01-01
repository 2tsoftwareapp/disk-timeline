//! The page, put together from its parts.

pub(crate) mod chooser;
pub(crate) mod files;
pub(crate) mod access;
pub(crate) mod guide;
pub(crate) mod header;
pub(crate) mod hero;
pub(crate) mod history;
pub(crate) mod list;
pub(crate) mod map;
pub(crate) mod memory;
pub(crate) mod menu;
pub(crate) mod overview;
pub(crate) mod range;
pub(crate) mod review;
pub(crate) mod settings;
pub(crate) mod storage;
pub(crate) mod top;
pub(crate) mod trash;
pub(crate) mod updates;

use rune::{Cx, El, ScrollSpec, col, el, row, text};
use rune::tok::{radius, type_};
use std::borrow::Cow;
use crate::state::{Page, State, View};
use crate::theme::{EMPTY, accent, ROW_H, danger, entering, hand, heading, size, theme, tooltip};
use crate::ui::chooser::chooser;
use crate::ui::access::access;
use crate::ui::guide::{guide, steps};
use crate::ui::header::{gauge, header};
use crate::ui::hero::summary;
use crate::ui::list::line;
use crate::ui::files::{compared, files_page};
use crate::ui::history::history;
use crate::ui::list::{columns, crumbs, export_menu, toolbar};
use crate::ui::overview::overview;
use crate::ui::settings::settings;
use crate::ui::top::{notice, tabs};
use crate::ui::map::map;
use crate::ui::memory::memory_page;
use crate::ui::menu::folder_menu;
use crate::ui::range::range_dropdown;
use crate::ui::trash::trash_panel;
use crate::widgets::{card, centred, quiet, sketch};

/// What to show until there are two scans to compare.
pub(crate) fn waiting(s: &State, title: &str, hint: String) -> El {
    let t = theme();
    entering(card().key("waiting").padding(32.0).gap(8.0))
        .child(centred(sketch(&EMPTY, 130.0, 90.0, t.text_secondary, s.progress())))
        .child(row().w_full().justify_center().child(text(title.to_string()).font(heading(20.0)).color(t.text)))
        .child(row().w_full().justify_center().child(text(hint).font(hand(18.0)).color(t.text_secondary)))
}

pub fn view(s: &State, cx: &mut Cx<State>) -> El {
    // The defaults differ by system: macOS draws its own tooltips and picks the focus colour.
    cx.help_look(tooltip());
    cx.focus_ring(2.0, 1.0, accent());
    if let Some(page) = s.access_page() {
        return access(s, page, cx);
    }
    let page = page(s, cx);
    // Always wrapped, so the page is the same element whether something is open over it or not.
    let mut screen = col().w_full().h_full().child(page);
    if let Some(picker) = &s.picker {
        screen = screen
            // Catches the press outside that closes the dropdown, without dimming the page.
            .child(el().key("range-backdrop").anchored_backdrop("range").w_full().h_full()
                .on_press(|s: &mut State| s.picker = None))
            .child(range_dropdown(s, picker));
    }
    if s.export_open {
        screen = screen.child(el().key("export-backdrop").anchored_backdrop("export").w_full().h_full().on_press(|s: &mut State| s.export_open = false));
    }
    for over in [export_menu(s), folder_menu(s, cx), chooser(s, cx), settings(s, cx)].into_iter().flatten() {
        screen = screen.child(over);
    }
    screen
}

fn page(s: &State, cx: &mut Cx<State>) -> El {
    let t = theme();
    // macOS draws the window's buttons over the page, in line with the row of pages. The inset is 0
    // in full screen and on other systems, where that row keeps the same distance as everything else.
    let top = if cx.titlebar_inset() > 0.0 { 6.0 } else { 16.0 };
    let mut page = col().w_full().h_full().px(16.0).pt(top).pb(16.0).gap(12.0).fill(t.bg).child(tabs(s));
    // Folders and scans have nothing to do with memory.
    if s.page != Page::Memory || s.show_trash {
        page = page.child(header(s));
    }
    if let Some(error) = &s.error {
        page = page.child(entering(
            row().key("error").w_full().padding(10.0).radius(radius::MD).fill(danger().alpha(0.18))
                .child(col().grow(1.0).min_w(0.0).child(text(format!("Error: {error}")).font(type_::BODY).color(t.text).wrap_anywhere())),
        ));
    }
    page = page.children(notice(s)).children(updates::update_notice(s));
    // Until there is a comparison to show, what is left to set up comes first.
    let steps = if s.scans.len() < 2 && !s.show_trash && s.page == Page::Changes { steps(s) } else { Vec::new() };
    let guiding = steps.iter().any(|step| !step.done);
    if s.blocked() && !guiding && s.page != Page::Memory {
        page = page.child(entering(
            row().key("blocked").w_full().padding(10.0).gap(12.0).center_y().radius(radius::MD).fill(t.card)
                .child(col().grow(1.0).min_w(0.0).gap(2.0)
                    .child(text("Disk Timeline needs Full Disk Access").font(type_::BODY).color(t.text))
                    .child(text("Without it, scans miss protected folders and the Trash.")
                        .font(type_::LABEL).color(t.text_secondary)))
                .child(quiet("allow", "Allow access", State::open_access)),
        ));
    }
    if s.show_trash {
        return page.child(centred(gauge(s))).child(trash_panel(s));
    }
    match s.page {
        Page::Files => return page.children(files_page(s)),
        Page::Overview => return page.child(overview(s)),
        Page::Memory => return page.child(memory_page(s)),
        Page::Apps => return page.child(storage::storage_page(s)),
        Page::Review => return page.child(review::review_page(s)),
        Page::Addon => return page.child(s.addon.as_ref().expect("addon page without an addon").view(s)),
        Page::Changes => {}
    }
    if s.scans.len() < 2 {
        // With a comparison to show, the gauge sits beside the number instead.
        page = page.child(centred(gauge(s)));
    }
    if guiding {
        return page.child(guide(steps));
    }
    match s.scans.len() {
        0 => return page.child(waiting(s, "No scans yet", "Press \"Scan now\" to start.".into())),
        1 => {
            let first = &s.scans[0];
            let hint = format!("{}, {}. One more scan is needed to compare.", first.when, size(first.total));
            return page.child(waiting(s, "Only 1 scan so far", hint));
        }
        _ => {}
    }
    page = page.child(summary(s)).child(toolbar(s));
    page = page.child(if s.view == View::Hot && s.hot_files {
        row().key("hot-note").h(26.0).center_y().child(text("The files that grew most, wherever they are. New ones may have been there under 1 MB.").font(type_::LABEL).color(t.text_secondary))
    } else if s.view == View::Hot {
        let note = if s.items.is_empty() && s.growing.is_some() {
            "Calculating…"
        } else if s.items.is_empty() {
            "No folder grew by 10 MB or more."
        } else {
            "Where the growth actually is, across all levels. The \"Change\" column counts nothing twice."
        };
        row().key("hot-note").h(26.0).center_y().child(text(note).font(type_::LABEL).color(t.text_secondary))
    } else if s.trail.len() > 1 || s.loose && s.view == View::List {
        crumbs(s)
    } else {
        // The folder is already marked at the top.
        el().key("no-crumbs")
    });
    let list = col().key("rows").w_full().gap(4.0).virtual_rows(
        s.items.len(),
        ROW_H,
        |s: &State, i| Cow::Borrowed(s.items[i].key.as_str()),
        line,
    );
    // Keyed by directory so every level opens at the top.
    let dir = s.trail.last().map_or(0, |d| d.0);
    if s.listing_files() {
        return page.child(compared(s));
    }
    page.child(if s.view == View::History {
        entering(col().key(format!("history-{dir}")).w_full().grow(1.0).min_h(0.0)).child(history(s, cx))
    } else if s.view == View::Map {
        entering(col().key(format!("tree-{dir}")).w_full().grow(1.0).min_h(0.0)).child(map(s, cx))
    } else {
        let (key, first) = if s.view == View::Hot { ("hot".to_string(), "Grew in") } else { (format!("list-{dir}"), "Folder") };
        entering(col().key(key).w_full().grow(1.0).min_h(0.0).gap(6.0))
            .child(columns(first))
            .child(if s.view == View::List && s.items.is_empty() {
                text("Nothing matches this filter.").font(type_::LABEL).color(t.text_secondary)
            } else {
                col().key(format!("scroll-{}-{}-{}", s.old, s.new, s.filter as usize)).w_full().grow(1.0).min_h(0.0).scroll(ScrollSpec::default()).child(list)
            })
    })
}
