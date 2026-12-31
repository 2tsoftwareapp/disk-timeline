//! The row above everything: which page is open, and the settings. Also what the app has to say.

use rune::{El, col, row, text};
use rune::tok::{radius, type_};
use crate::icons;
use crate::state::overview::Then;
use crate::state::{Page, State};
use crate::theme::{entering, theme};
use crate::widgets::{icon_button, quiet, revealing, segmented};

pub(crate) fn tabs(s: &State) -> El {
    let mut pages = vec![("page-changes", "Changes"), ("page-files", "Files"), ("page-overview", "Overview"), ("page-memory", "Memory"),
        ("page-apps", "Apps"), ("page-review", "Free up")];
    if let Some(addon) = &s.addon {
        pages.push(("page-addon", addon.tab()));
    }
    // The same room on both sides keeps the pages in the middle of the window.
    let side = || row().grow(1.0).min_w(0.0);
    row().key("top").w_full().center_y()
        .child(side())
        .child(segmented(
            "page",
            88.0,
            (!s.show_trash).then_some(s.page as usize),
            &pages,
            |s, i| s.set_page([Page::Changes, Page::Files, Page::Overview, Page::Memory, Page::Apps, Page::Review, Page::Addon][i]),
        ))
        .child(side().justify_end().child(icon_button("settings", "Settings", &icons::SLIDERS, |s| s.settings_open = true)))
}

/// What was just done, until it is closed.
pub(crate) fn notice(s: &State) -> Option<El> {
    let t = theme();
    let notice = s.notice.as_ref()?;
    let then = match &notice.then {
        Then::Reveal(path) => revealing("notice-show", path.clone()),
        Then::Unignore(path) => {
            let path = path.clone();
            quiet("notice-undo", "Undo", move |s| {
                s.unignore(&path);
                s.notice = None;
            })
        }
    };
    Some(entering(
        row().key("notice").w_full().px(12.0).py(6.0).gap(8.0).center_y().radius(radius::MD).fill(t.card)
            .child(col().grow(1.0).min_w(0.0).child(text(notice.text.clone()).font(type_::BODY).color(t.text).wrap_anywhere()))
            .child(then)
            .child(icon_button("notice-close", "Close", &icons::CLOSE, |s| s.notice = None)),
    ))
}
