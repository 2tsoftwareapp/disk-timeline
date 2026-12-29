//! The trash list.

use rune::{El, ScrollSpec, col, row, text};
use rune::tok::{radius, type_};
use std::borrow::Cow;
use crate::state::State;
use crate::theme::{danger, size, ROW_H, entering, theme};
use crate::widgets::{button, quiet};
use crate::ui::waiting;

fn trash_line(s: &State, i: usize) -> El {
    let t = theme();
    let item = &s.trash[i];
    let name = item.from.file_name().unwrap_or(item.from.as_os_str()).to_string_lossy().into_owned();
    let parent = item.from.parent().map_or_else(String::new, |p| p.to_string_lossy().into_owned());
    row().w_full().h(ROW_H).px(12.0).gap(12.0).center_y().radius(radius::MD).fill(t.card)
        .help(item.from.to_string_lossy().into_owned())
        .child(text(name).font(type_::BODY).color(t.text).w(300.0).truncate())
        .child(text(parent).font(type_::LABEL).color(t.text_secondary).grow(1.0).min_w(0.0).truncate())
        .child(row().w(72.0).justify_end()
            .child(text(item.bytes.map_or("?".into(), size)).font(type_::LABEL).color(t.text_secondary)))
}

/// What emptying the trash would delete.
pub(crate) fn trash_panel(s: &State) -> El {
    if s.trash.is_empty() {
        let title = if s.blocked { "The Trash can't be read yet" } else if s.measuring.is_some() { "Reading trash…" } else { "Trash is empty" };
        return waiting(s, title, String::new());
    }
    let t = theme();
    let list = col().key("trash-rows").w_full().gap(4.0).virtual_rows(
        s.trash.len(),
        ROW_H,
        |s: &State, i| Cow::Borrowed(s.trash[i].uri.as_str()),
        trash_line,
    );
    entering(col().key("trash-panel").w_full().grow(1.0).min_h(0.0).gap(6.0))
        .child(row().w_full().h(26.0).justify_between().center_y()
            .child(text(format!("{} items, largest first.", s.trash.len())).font(type_::LABEL).color(t.text_secondary))
            .child(empty_button(s)))
        .child(col().key("trash-scroll").w_full().grow(1.0).min_h(0.0).scroll(ScrollSpec::default()).child(list))
}

/// Asks once on the button itself before anything is deleted.
fn empty_button(s: &State) -> El {
    if s.emptying.is_some() {
        text("Emptying trash…").font(type_::LABEL).color(theme().text_secondary)
    } else if s.confirm_empty.is_some() {
        button("empty", "Permanently delete all trash?", danger(), danger(), State::empty_trash)
    } else {
        quiet("empty", "Empty trash", State::empty_trash)
    }
}
