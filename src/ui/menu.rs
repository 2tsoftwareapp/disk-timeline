//! The right-click menu of a folder, drawn by the app so it is the same on every system.

use rune::{Cx, El, Transition, Tx, col, el, row, text};
use rune::tok::{radius, type_};
use std::path::PathBuf;
use crate::actions::BIN;
use crate::state::State;
use crate::theme::{accent, danger, size, theme, tween};

const WIDTH: f32 = 220.0;
const ITEM_H: f32 = 28.0;
const LINE_H: f32 = 9.0;
const PAD: f32 = 5.0;

/// What a menu is for.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum On {
    /// A row of the list. None is the row of files directly in the folder on screen.
    Dir(Option<i64>),
    File(PathBuf),
}

/// The open menu.
pub(crate) struct Menu {
    pub(crate) on: On,
    /// Where the pointer was, in window points.
    pub(crate) at: (f32, f32),
    /// "Move to Trash" was pressed once.
    pub(crate) sure: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Item {
    Inside,
    History,
    Open,
    Reveal,
    Copy,
    LeaveOut,
    Trash,
}

/// Adds the menu to a row or tile.
pub(crate) fn with_menu(target: El, on: On) -> El {
    target.on_secondary_press(move |s: &mut State, at, _| {
        s.menu = (!groups(s, &on).is_empty()).then(|| Menu { on: on.clone(), at: (at.x, at.y), sure: false });
    })
}

/// Where the thing is on disk and how it is called. None once it is gone from there or from the page.
fn target(s: &State, on: &On) -> Option<(PathBuf, String, u64)> {
    match on {
        On::Dir(dir) => {
            let i = s.index(*dir).filter(|&i| s.present(i))?;
            let change = &s.items[i].change;
            Some((s.path(i), change.name.clone(), change.new))
        }
        On::File(path) => {
            let file = s.files.rows.iter().find(|f| s.full_path(f) == *path).filter(|_| !s.files.trashed.contains(path))?;
            Some((path.clone(), file.name.clone(), file.new))
        }
    }
}

/// The groups of the menu, with a line between them. Empty for something that is no longer there.
pub(crate) fn groups(s: &State, on: &On) -> Vec<Vec<Item>> {
    let Some((path, ..)) = target(s, on) else { return Vec::new() };
    let about = vec![Item::Open, Item::Reveal, Item::Copy];
    let mut groups = match on {
        On::Dir(Some(_)) => vec![vec![Item::Inside, Item::History], about, vec![Item::LeaveOut, Item::Trash]],
        On::Dir(None) => vec![vec![Item::Inside], about],
        On::File(_) => vec![about, vec![Item::Trash]],
    };
    if s.in_trash(&path) {
        groups.iter_mut().for_each(|g| g.retain(|item| *item != Item::Trash));
        groups.retain(|g| !g.is_empty());
    }
    groups
}

pub(crate) fn pick(s: &mut State, item: Item, tx: &mut Tx) {
    let Some(menu) = &mut s.menu else { return };
    if item == Item::Trash && !menu.sure {
        menu.sure = true;
        return;
    }
    let on = menu.on.clone();
    s.menu = None;
    // The rows may have changed while the menu was open.
    let Some((path, ..)) = target(s, &on) else { return };
    let row = match on {
        On::Dir(dir) => s.index(dir),
        On::File(_) => None,
    };
    match (item, row) {
        (Item::Inside, Some(i)) => s.open_dir(i),
        (Item::History, Some(i)) => s.open_history(i),
        (Item::Inside | Item::History, None) => {}
        (Item::Open, _) => s.error = crate::actions::open(&path).err(),
        (Item::Reveal, _) => s.error = tx.reveal_path(path).err().map(|e| e.to_string()),
        (Item::Copy, _) => tx.copy(path.to_string_lossy()),
        (Item::LeaveOut, _) => s.ignore(path),
        (Item::Trash, Some(i)) => {
            s.confirm = s.items[i].change.dir;
            s.trash(i);
        }
        (Item::Trash, None) => {
            s.files.confirm = Some(path.clone());
            s.trash_file(&path);
        }
    }
}

/// None while no menu is open.
pub(crate) fn folder_menu(s: &State, cx: &Cx<State>) -> Option<El> {
    let menu = s.menu.as_ref()?;
    let groups = groups(s, &menu.on);
    let (_, name, bytes) = target(s, &menu.on)?;
    let t = theme();
    let items: usize = groups.iter().map(Vec::len).sum();
    let h = items as f32 * ITEM_H + groups.len().checked_sub(1)? as f32 * LINE_H + 2.0 * PAD;
    let (w_window, h_window) = cx.window_size();
    // Stays inside the window next to its right and bottom edges.
    let x = menu.at.0.min(w_window - WIDTH - 8.0).max(8.0);
    let y = menu.at.1.min(h_window - h - 8.0).max(8.0);
    let mut list = col().key("folder-menu").role("menu").label(name).absolute(x, y).w(WIDTH).h(h).padding(PAD)
        .radius(radius::MD).fill(t.control_off).border(1.0, t.card_border).shadow(8.0, 30.0, t.shadow)
        .focus_group()
        .modal(true, |s: &mut State| s.menu = None)
        .transition(Transition::asymmetric(Transition::opacity(), Transition::none())).transition_motion(tween(0.1), tween(0.1));
    for (g, group) in groups.into_iter().enumerate() {
        if g > 0 {
            list = list.child(row().w_full().h(LINE_H).px(8.0).center_y().child(el().w_full().h(1.0).fill(t.card_border)));
        }
        for item in group {
            let (key, label) = match item {
                Item::Inside => ("menu-inside", "Look inside".to_string()),
                Item::History => ("menu-history", "Show its history".into()),
                Item::LeaveOut => ("menu-leave", "Leave out of scans".into()),
                Item::Open => ("menu-open", "Open".into()),
                Item::Reveal => ("menu-reveal", "Show in folder".into()),
                Item::Copy => ("menu-copy", "Copy path".into()),
                Item::Trash if menu.sure => ("menu-trash", format!("Move {} to {BIN}?", size(bytes))),
                Item::Trash => ("menu-trash", format!("Move to {BIN}")),
            };
            let lit = if item == Item::Trash { danger() } else { accent() };
            let asking = item == Item::Trash && menu.sure;
            list = list.child(
                row().key(key).role("menuitem").label(label.clone()).w_full().h(ITEM_H).px(10.0).center_y().radius(radius::SM)
                    .fill(if asking { danger() } else { t.control_off })
                    .hover_fill(lit).focus_fill(lit).focus_ring(0.0, 0.0, lit)
                    .focusable(true)
                    .on_press(move |s: &mut State, tx: &mut Tx| pick(s, item, tx))
                    .child(text(label).font(type_::BODY).color(t.text)),
            );
        }
    }
    Some(list)
}
