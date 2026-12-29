//! The right-click menu of a folder, drawn by the app so it is the same on every system.

use rune::{Cx, El, Transition, Tx, col, el, row, text};
use rune::tok::{radius, type_};
use crate::state::State;
use crate::theme::{accent, danger, size, theme, tween};

const WIDTH: f32 = 220.0;
const ITEM_H: f32 = 28.0;
const LINE_H: f32 = 9.0;
const PAD: f32 = 5.0;

/// The open menu.
pub(crate) struct Menu {
    /// None is the row of files directly in the folder on screen.
    pub(crate) dir: Option<i64>,
    /// Where the pointer was, in window points.
    pub(crate) at: (f32, f32),
    /// "Move to Trash" was pressed once.
    pub(crate) sure: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Item {
    Inside,
    Open,
    Reveal,
    Copy,
    Trash,
}

/// Adds the menu to a row or tile.
pub(crate) fn with_menu(target: El, dir: Option<i64>) -> El {
    target.on_secondary_press(move |s: &mut State, at, _| {
        s.menu = s.index(dir).filter(|&i| s.present(i)).map(|_| Menu { dir, at: (at.x, at.y), sure: false });
    })
}

/// The groups of the menu, with a line between them. Empty for a folder that is no longer there.
pub(crate) fn groups(s: &State, dir: Option<i64>) -> Vec<Vec<Item>> {
    let Some(i) = s.index(dir).filter(|&i| s.present(i)) else { return Vec::new() };
    let about = vec![Item::Open, Item::Reveal, Item::Copy];
    if s.items[i].change.dir.is_some() { vec![vec![Item::Inside], about, vec![Item::Trash]] } else { vec![about] }
}

pub(crate) fn pick(s: &mut State, item: Item, tx: &mut Tx) {
    let Some(menu) = &mut s.menu else { return };
    if item == Item::Trash && !menu.sure {
        menu.sure = true;
        return;
    }
    let dir = menu.dir;
    s.menu = None;
    // The rows may have changed while the menu was open.
    let Some(i) = s.index(dir) else { return };
    match item {
        Item::Inside => s.open_dir(i),
        Item::Open => s.show(i),
        Item::Reveal => s.error = tx.reveal_path(s.path(i)).err().map(|e| e.to_string()),
        Item::Copy => tx.copy(s.path(i).to_string_lossy()),
        Item::Trash => {
            s.confirm = dir;
            s.trash(i);
        }
    }
}

/// None while no menu is open.
pub(crate) fn folder_menu(s: &State, cx: &Cx<State>) -> Option<El> {
    let menu = s.menu.as_ref()?;
    let groups = groups(s, menu.dir);
    let change = &s.items[s.index(menu.dir)?].change;
    let t = theme();
    let items: usize = groups.iter().map(Vec::len).sum();
    let h = items as f32 * ITEM_H + groups.len().checked_sub(1)? as f32 * LINE_H + 2.0 * PAD;
    let (w_window, h_window) = cx.window_size();
    // Stays inside the window next to its right and bottom edges.
    let x = menu.at.0.min(w_window - WIDTH - 8.0).max(8.0);
    let y = menu.at.1.min(h_window - h - 8.0).max(8.0);
    let mut list = col().key("folder-menu").role("menu").label(change.name.clone()).absolute(x, y).w(WIDTH).h(h).padding(PAD)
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
                Item::Open => ("menu-open", "Open".into()),
                Item::Reveal => ("menu-reveal", "Show in folder".into()),
                Item::Copy => ("menu-copy", "Copy path".into()),
                Item::Trash if menu.sure => ("menu-trash", format!("Move {} to trash?", size(change.new))),
                Item::Trash => ("menu-trash", "Move to trash".into()),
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
