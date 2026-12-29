//! The right-click menu of a folder, the same in the list and the treemap.

use rune::{El, PopupItem, PopupMenu, Tx};
use crate::state::State;
use crate::theme::size;

/// Adds the menu to a row or tile. Linux has no system menu to open, and keeps the buttons in the row.
pub(crate) fn with_menu(target: El, dir: Option<i64>) -> El {
    if !rune::popup_menu_supported() {
        return target;
    }
    target.on_secondary_press(move |s: &mut State, at, tx: &mut Tx| {
        if let Some(menu) = s.index(dir).and_then(|i| folder_menu(s, i)) {
            tx.popup_menu(menu, at, move |s: &mut State, picked, tx| {
                // The rows may have changed while the menu was open.
                if let (Some(picked), Some(i)) = (picked, s.index(dir)) {
                    pick(s, i, picked, tx);
                }
            });
        }
    })
}

/// None for a folder that is no longer there to act on.
pub(crate) fn folder_menu(s: &State, i: usize) -> Option<PopupMenu> {
    let change = &s.items[i].change;
    if !s.present(i) {
        return None;
    }
    let mut menu = PopupMenu::new();
    if change.dir.is_some() {
        menu = menu.item(PopupItem::new("inside", "Look Inside")).separator();
    }
    menu = menu
        .item(PopupItem::new("open", "Open"))
        .item(PopupItem::new("reveal", "Show in Finder"))
        .item(PopupItem::new("look", "Quick Look"))
        .item(PopupItem::new("copy", "Copy Path"));
    if change.dir.is_some() {
        // A menu of its own, so that moving a folder still takes two deliberate steps.
        let sure = PopupItem::new("trash", format!("Move “{}” ({})", change.name, size(change.new))).destructive(true);
        menu = menu.separator().submenu("Move to Trash", PopupMenu::new().item(sure));
    }
    Some(menu)
}

pub(crate) fn pick(s: &mut State, i: usize, picked: &str, tx: &mut Tx) {
    match picked {
        "inside" => s.open_dir(i),
        "open" => s.show(i),
        "reveal" => s.error = tx.reveal_path(s.path(i)).err().map(|e| e.to_string()),
        "look" => s.error = tx.quick_look_path(s.path(i)).err().map(|e| e.to_string()),
        "copy" => tx.copy(s.path(i).to_string_lossy()),
        "trash" => {
            s.confirm = s.items[i].change.dir;
            s.trash(i);
        }
        _ => {}
    }
}
