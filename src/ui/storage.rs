//! Which folders belong to an app, and what the local tools can account for.

use crate::apps::{MACOS, OTHER};
use crate::icons;
use crate::state::State;
use crate::state::storage::{Group, Storage, Tab};
use crate::theme::{ROW_H, accent, danger, delta_color, entering, heading, raised, signed, size, theme};
use crate::tools::{Item, Removal};
use crate::ui::hero::range_button;
use crate::ui::waiting;
use crate::widgets::{button, card, icon_button, pressable, quiet, segmented, squeezed, tilde};
use rune::tok::{radius, type_};
use rune::{El, ScrollSpec, Tx, col, el, icon, row, text};
use std::borrow::Cow;

fn note(words: impl Into<String>) -> El {
    text(words.into()).font(type_::LABEL).color(theme().text_secondary)
}

fn scroll(key: String, list: El) -> El {
    col().key(key).w_full().grow(1.0).min_h(0.0).scroll(ScrollSpec::default()).child(list)
}

fn toolbar(s: &State) -> El {
    let storage = &s.storage;
    let mut top = row().w_full().gap(10.0).center_y();
    if !storage.groups.is_empty() {
        let mut tabs = vec![("storage-apps", "Apps")];
        for tab in storage.groups.keys() {
            tabs.push(match tab {
                Tab::Docker => ("storage-docker", "Docker"),
                Tab::Models => ("storage-models", "AI models"),
                Tab::Wsl => ("storage-wsl", "WSL"),
                Tab::Apps => continue,
            });
        }
        let chosen = storage.groups.keys().position(|tab| *tab == storage.tab).map_or(0, |i| i + 1);
        top = top.child(segmented("storage-tabs", 84.0, Some(chosen), &tabs, |s, i| {
            let mut tabs = std::iter::once(Tab::Apps).chain(s.storage.groups.keys().copied());
            if let Some(tab) = tabs.nth(i) {
                s.storage.select(tab);
            }
        }));
    } else if storage.busy() && !storage.loading() {
        top = top.child(note("Reading tools…"));
    }
    if s.scans.len() > 1 {
        top = top.child(el().grow(1.0)).child(range_button(s));
    }
    top
}

fn numbers(bytes: Option<u64>, change: Option<i64>) -> El {
    let delta = match change {
        Some(n) => text(signed(n)).font(type_::LABEL).color(delta_color(n)),
        None => note("–"),
    };
    let amount = match bytes {
        Some(n) => text(size(n)).font(type_::TITLE).color(theme().text),
        None => note("Unknown"),
    };
    row().gap(12.0).center_y()
        .child(row().w(96.0).justify_end().child(delta.nowrap()))
        .child(row().w(86.0).justify_end().child(amount.nowrap()))
}

fn index(storage: &Storage, i: usize) -> usize {
    if storage.leftovers { storage.gone[i] } else { i }
}

fn app_line(s: &State, i: usize) -> El {
    let t = theme();
    let index = index(&s.storage, i);
    let history = &s.storage.history;
    let app = &history.apps[index];
    let usage = &app.usage;
    let mut name = col().grow(1.0).min_w(0.0)
        .child(squeezed(usage.name.clone(), 12).font(type_::BODY).color(t.text));
    if app.gone {
        name = name.child(note("Not installed any more"));
    }
    let share = (usage.bytes as f32 / history.largest.max(1) as f32).min(1.0);
    let line = row().key(format!("app-{}", usage.id)).w_full().h(ROW_H).px(12.0).gap(12.0).center_y()
        .radius(radius::MD).fill(t.card);
    let line = if usage.id == OTHER {
        line.child(el().w(14.0))
    } else {
        pressable(line.role("button").label(usage.name.clone())).press_scale(0.995).hover_fill(raised())
            .on_press(move |s: &mut State| s.storage.open = Some(index))
            .child(icon(&icons::RIGHT, 14.0).color(t.text_secondary))
    };
    line.child(name)
        .child(el().w(140.0).h(6.0).radius(3.0).fill(t.control_track)
            .child(el().key("bar").w(140.0 * share).h(6.0).radius(3.0).fill(accent())))
        .child(numbers(Some(usage.bytes), app.change))
}

fn folders(s: &State, index: usize) -> El {
    let t = theme();
    let app = &s.storage.history.apps[index].usage;
    let show = if cfg!(target_os = "macos") { "Show in Finder" } else if cfg!(windows) { "Show in Explorer" } else { "Show in Files" };
    let area = entering(col().key("app-folders").w_full().grow(1.0).min_h(0.0).gap(10.0))
        .child(row().w_full().gap(12.0).center_y()
            .child(quiet("all-apps", "Back", |s| s.storage.open = None))
            .child(squeezed(app.name.clone(), 12).font(heading(18.0)).color(t.text).grow(1.0).min_w(0.0))
            .child(text(size(app.bytes)).font(type_::TITLE).color(t.text)));
    if app.folders.is_empty() {
        return area.child(note("Folder details are not available for this scan."));
    }
    let rows = col().key("folder-rows").w_full().gap(4.0).virtual_rows(app.folders.len(), ROW_H,
        move |s: &State, i| s.storage.history.apps[index].usage.folders[i].0.to_string_lossy(),
        move |s: &State, i| {
            let (path, bytes) = &s.storage.history.apps[index].usage.folders[i];
            let folder = path.clone();
            row().key(format!("folder-{i}")).w_full().h(ROW_H).px(12.0).gap(12.0).center_y().radius(radius::MD).fill(t.card)
                .child(icon(&icons::FOLDER, 14.0).color(t.text_secondary))
                .child(squeezed(tilde(path, &s.home), 24).font(type_::BODY).color(t.text).grow(1.0).min_w(0.0))
                .child(note(size(*bytes)).nowrap())
                .child(quiet("show-folder", show, |_| {}).on_press(move |s: &mut State, tx: &mut Tx| {
                    s.error = tx.reveal_path(&folder).err().map(|e| e.to_string());
                }))
        });
    area.child(scroll(format!("folders-{}", app.id), rows))
}

fn apps(s: &State) -> El {
    let storage = &s.storage;
    if let Some(e) = &storage.history.error {
        return card().key("storage-error").padding(16.0).child(note(e.clone()).wrap_anywhere());
    }
    if storage.loading() {
        return waiting(s, "Reading apps…", String::new());
    }
    if s.scans.is_empty() {
        return waiting(s, "No scans yet", "Scan Home to see how much space apps use.".into());
    }
    if let Some(index) = storage.open {
        return folders(s, index);
    }
    let apps = &storage.history.apps;
    let count = if storage.leftovers { storage.gone.len() } else { apps.len() };
    let mut controls = row().w_full().gap(10.0).center_y()
        .child(note("Sort by"))
        .child(segmented("app-sort", 68.0, Some(storage.growth.into()), &[("by-size", "Size"), ("by-growth", "Growth")],
            |s, i| s.storage.sort(i == 1)));
    if !storage.gone.is_empty() {
        controls = controls.child(quiet("leftovers", if storage.leftovers { "Show all apps" } else { "Only apps no longer installed" },
            |s| s.storage.leftovers = !s.storage.leftovers));
    }
    controls = controls.child(el().grow(1.0)).child(note("Change")).child(row().w(86.0).justify_end().child(note("Size"))).pr(12.0);
    let rows = col().key("app-rows").w_full().gap(4.0).virtual_rows(count, ROW_H,
        |s: &State, i| Cow::Owned(format!("app-{}", s.storage.history.apps[index(&s.storage, i)].usage.id)), app_line);
    let mut area = col().key("app-list").w_full().grow(1.0).min_h(0.0).gap(8.0).child(controls);
    if apps.iter().all(|a| a.usage.id == OTHER) {
        area = area.child(note("No app folders were found in this scan."));
    }
    if s.old == s.new {
        area = area.child(note("One more scan is needed to compare sizes."));
    }
    area = area.child(scroll(format!("apps-{}-{}", storage.growth, storage.leftovers), rows));
    if !storage.leftovers {
        let words = if apps.iter().any(|a| a.usage.id == MACOS) {
            "Other includes files we could not match to an app. macOS includes system files."
        } else {
            "Other includes files we could not match to an app."
        };
        area = area.child(note(words));
    }
    area
}

fn tool_line(s: &State, item: &Item) -> El {
    let t = theme();
    let stored = &item.stored;
    let mut name = col().grow(1.0).min_w(0.0)
        .child(squeezed(stored.name.clone(), 12).font(type_::BODY).color(t.text));
    if let Some(last) = &item.last_used {
        name = name.child(note(format!("Last used {last}")).truncate());
    } else if let Some(created) = &item.created {
        // Docker adds the time and its zone twice. The day is enough here.
        let day = created.split_once(' ').map_or(created.as_str(), |(day, _)| if day.len() == 10 { day } else { created });
        name = name.child(note(format!("Created {day}")).truncate());
    }
    let mut line = row().key(format!("{}-{}", stored.source, stored.id)).w_full().h(ROW_H).px(12.0).gap(12.0)
        .center_y().radius(radius::MD).fill(t.card).child(name);
    if item.unused == Some(true) {
        // A stopped container still holds what was written inside it.
        line = line.child(note(if stored.source == "docker container" { "Stopped" } else { "Unused" }));
    }
    let mut action = row().w(30.0);
    if !s.storage.busy() && s.storage.confirm.is_none() && let Some(removal) = &item.removal {
        let choice = (stored.name.clone(), removal.clone());
        action = action.child(icon_button("ask-remove", "Remove", &icons::TRASH, move |s| s.storage.confirm = Some(choice.clone())));
    }
    line.child(numbers(item.size_known.then_some(stored.bytes), s.storage.history.change(item))).child(action)
}

fn group(tab: Tab, g: usize, group: &Group) -> El {
    let mut list = col().key(group.title).w_full().gap(4.0)
        .child(text(group.title).font(type_::TITLE).color(theme().text));
    if let Some(words) = &group.note {
        list = list.child(note(words.clone()).wrap_anywhere());
    }
    if group.items.is_empty() {
        return if group.note.is_none() { list.child(note("No items found.")) } else { list };
    }
    list.child(col().key("items").w_full().gap(4.0).virtual_rows(group.items.len(), ROW_H,
        move |s: &State, i| Cow::Borrowed(&s.storage.groups[&tab][g].items[i].stored.id),
        move |s: &State, i| tool_line(s, &s.storage.groups[&tab][g].items[i])))
}

fn confirmation(name: &str, action: &Removal) -> El {
    let t = theme();
    let details = match action {
        Removal::Command(command) => col().w_full().gap(4.0)
            .child(note(command.shown()).wrap_anywhere())
            .child(note(command.warning()).wrap_anywhere()),
        Removal::Trash(path) => col().w_full().gap(4.0)
            .child(note(path.display().to_string()).wrap_anywhere())
            .child(note("Moves to the Trash.")),
    };
    entering(card().key("confirm-storage").padding(12.0).gap(8.0))
        .child(row().w_full().gap(10.0).center_y()
            .child(squeezed(name.to_string(), 14).font(type_::TITLE).color(t.text).grow(1.0).min_w(0.0))
            .child(quiet("cancel-remove", "Cancel", |s| s.storage.confirm = None))
            .child(button("remove", "Remove", danger(), danger(), State::remove_storage_item)))
        .child(col().key("command").w_full().max_h(80.0).scroll(ScrollSpec::default()).child(details))
}

fn tools(s: &State) -> El {
    let storage = &s.storage;
    let Some(groups) = storage.groups.get(&storage.tab) else {
        return waiting(s, "Reading tools…", String::new());
    };
    let mut area = col().key("tools").w_full().grow(1.0).min_h(0.0).gap(10.0);
    if let Some((name, action)) = &storage.confirm {
        area = area.child(confirmation(name, action));
    } else if storage.removing() {
        area = area.child(note("Removing…"));
    } else if storage.busy() {
        area = area.child(note("Updating sizes…"));
    }
    let when = if s.live_tools() { "Now" } else { "At the selected scan" };
    let mut list = col().w_full().gap(12.0)
        .child(row().w_full().pr(54.0).gap(12.0).center_y()
            .child(note(when).grow(1.0)).child(note("Change")).child(row().w(86.0).justify_end().child(note("Size"))));
    for (i, section) in groups.iter().enumerate() {
        list = list.child(group(storage.tab, i, section));
    }
    area.child(scroll(format!("tools-{}", storage.tab as usize), list))
}

pub(crate) fn storage_page(s: &State) -> El {
    if !s.storage_matches() {
        return waiting(s, "Reading apps…", String::new());
    }
    let mut page = entering(col().key("storage").w_full().grow(1.0).min_h(0.0).gap(10.0)).child(toolbar(s));
    if let Some(message) = &s.storage.message {
        page = page.child(col().key("storage-message").w_full().max_h(60.0).scroll(ScrollSpec::default())
            .child(note(message.clone()).wrap_anywhere()));
    }
    page.child(if s.storage.tab == Tab::Apps { apps(s) } else { tools(s) })
}
