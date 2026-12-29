//! The pages for files, history, the overview and the settings, driven like a person would.

use super::*;
use crate::state::Page;
use std::path::PathBuf;

/// A comparison whose folder `victim` has gained "more" and an equal file, with its home beside it.
fn pages(name: &str) -> (Runtime<State>, PathBuf) {
    let (rt, dir) = compared(&format!("page-{name}"));
    let State { db_path, root, .. } = rt.state;
    std::fs::write(root.join("victim/again"), vec![1u8; 1 << 20]).unwrap();
    db::record(&db_path, &root, &mut |_| {}).unwrap();
    let mut state = State { db_path, home: dir.clone(), roots: vec![root.clone()], root, ..State::default() };
    state.reload();
    (small_window(state), dir)
}

fn small_window(state: State) -> Runtime<State> {
    let mut rt = Runtime::new(state, view, (820.0, 600.0), Env { system_dark: true, scale: 1.0 });
    settle(&mut rt);
    rt
}

/// Draws a state that was changed from outside. A runtime only looks at it again after input.
fn redraw(rt: &mut Runtime<State>) {
    *rt = small_window(std::mem::take(&mut rt.state));
}

/// Runs frames until what happens in the background is `done`.
fn wait(rt: &mut Runtime<State>, done: impl Fn(&State) -> bool) {
    for _ in 0..500 {
        rt.state.poll_overview();
        if done(&rt.state) {
            return redraw(rt);
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    panic!("still waiting: {:?}", rt.state.error);
}

fn row_of(s: &State, name: &str) -> String {
    let file = s.files.rows.iter().find(|f| f.name == name).unwrap();
    format!("file-{}-{name}", file.dir)
}

#[test]
fn a_file_is_trashed_on_the_second_press_only() {
    let (mut rt, dir) = pages("file-trash");
    press(&mut rt, "page-files");
    let row = row_of(&rt.state, "more");
    // Gone before the presses, so nothing real is ever moved.
    std::fs::remove_dir_all(dir.join("root")).unwrap();
    press(&mut rt, &format!("{row}/actions/trash"));
    assert!(rt.state.files.confirm.is_some() && rt.state.error.is_none(), "the first press only asks");
    press(&mut rt, &format!("{row}/actions/trash"));
    assert!(rt.state.error.is_some(), "the trash tool reports the missing file");
    assert!(rt.state.files.trashed.is_empty());
    right_click(&mut rt, &row);
    assert!(rt.find("menu-copy").is_some() && rt.find("menu-inside").is_none(), "a file has a menu of its own");
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn the_row_of_loose_files_opens_them() {
    let (mut rt, dir) = pages("loose");
    let victim = victim(&rt.state);
    rt.state.open_dir(victim);
    redraw(&mut rt);
    let key = rt.state.items[rt.state.index(None).unwrap()].key.clone();
    press(&mut rt, &format!("{key}/open"));
    let names: Vec<_> = rt.state.files.rows.iter().map(|f| f.name.as_str()).collect();
    assert_eq!(names, ["again", "more"], "what grew comes first");
    assert_eq!(rt.state.files.rest.map(|r| r.0 == r.1), Some(true), "the small file is in the rest");
    press(&mut rt, "crumb-0");
    assert!(!rt.state.loose && rt.state.trail.len() == 1);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn the_last_copy_cannot_be_trashed() {
    let (mut rt, dir) = pages("copies");
    press(&mut rt, "page-files");
    press(&mut rt, "tab-copies");
    press(&mut rt, "copies-find");
    wait(&mut rt, |s| s.files.copies.is_some());
    assert_eq!(rt.state.files.copies.as_ref().unwrap().len(), 1);
    assert!(rt.find("copy-0-0/actions/trash").is_some() && rt.find("copy-0-1/actions/trash").is_some());
    let first = rt.state.files.copies.as_ref().unwrap()[0].paths[0].clone();
    rt.state.files.trashed.insert(first);
    redraw(&mut rt);
    assert!(rt.find("copy-0-1/actions/show").is_some() && rt.find("copy-0-1/actions/trash").is_none());
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_card_of_the_overview_opens_its_folder() {
    let (mut rt, dir) = pages("overview");
    press(&mut rt, "page-overview");
    wait(&mut rt, |s| !s.watched.is_empty());
    press(&mut rt, "watched-0");
    assert!(rt.state.page == Page::Changes);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn settings_are_kept_at_once() {
    let (mut rt, dir) = pages("settings");
    press(&mut rt, "settings");
    press(&mut rt, "free-up");
    assert_eq!(crate::settings::Settings::load(&rt.state.db_path).unwrap().free_percent, 15);
    escape(&mut rt);
    assert!(!rt.state.settings_open);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_folder_left_out_can_be_taken_back() {
    let (mut rt, dir) = pages("leave-out");
    let key = format!("{}/open", rt.state.items[victim(&rt.state)].key);
    right_click(&mut rt, &key);
    press(&mut rt, "menu-leave");
    assert_eq!(crate::rules::ignored(&rt.state.db_path).unwrap(), [rt.state.root.join("victim")]);
    press(&mut rt, "notice-undo");
    assert!(crate::rules::ignored(&rt.state.db_path).unwrap().is_empty() && rt.state.notice.is_none());
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_comparison_is_saved_from_the_menu() {
    let (mut rt, dir) = pages("export");
    press(&mut rt, "export");
    press(&mut rt, "export-csv");
    wait(&mut rt, |s| s.notice.is_some());
    let saved = std::fs::read_dir(&dir).unwrap().flatten().find(|e| e.path().extension().is_some_and(|x| x == "csv")).unwrap();
    assert!(std::fs::read_to_string(saved.path()).unwrap().contains("victim"));
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_point_of_the_history_is_compared_with_the_latest() {
    let days = [("2026-11-03", 10), ("2026-11-20", 14), ("2026-12-29", 20)];
    let (mut rt, dir) = history("history", &days);
    press(&mut rt, "view-history");
    let first = rt.state.scans[0].id;
    press(&mut rt, &format!("point-{first}"));
    assert_eq!((rt.state.old, rt.state.new), (0, 2));
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn long_names_push_nothing_out_of_the_window() {
    let (rt, dir) = pages("long");
    let State { db_path, home, .. } = rt.state;
    let long = |c: &str| c.repeat(150);
    let root = dir.join(long("r")).join(long("s"));
    std::fs::create_dir_all(root.join(long("d")).join(long("e")).join(long("f"))).unwrap();
    std::fs::write(root.join(long("d")).join(long("n")), vec![1u8; 1 << 20]).unwrap();
    std::fs::write(root.join(long("d")).join(long("e")).join(long("f")).join("deep"), vec![1u8; 1 << 20]).unwrap();
    let root = crate::disk::canonical(&root).unwrap();
    for _ in 0..2 {
        db::record(&db_path, &root, &mut |_| {}).unwrap();
    }
    let mut state = State { db_path, home, roots: (0..6).map(|i| dir.join(format!("{}{i}", long("r")))).chain([root.clone()]).collect(), root, ..State::default() };
    state.reload();
    let mut rt = small_window(state);
    let inside = |rt: &Runtime<State>, key: &str| {
        let [x, y, w, h] = rt.presented(key).unwrap_or_else(|| panic!("no {key}")).0;
        assert!(x >= 0.0 && y >= 0.0 && x + w <= 820.0 && y + h <= 600.0, "{key}: {x} {y} {w} {h}");
    };
    for key in ["root-add", "root-remove", "scan", "settings"] {
        inside(&rt, key);
    }
    let key = rt.state.items[0].key.clone();
    inside(&rt, &format!("{key}/open"));
    for _ in 0..3 {
        let folder = rt.state.items.iter().position(|i| i.change.dir.is_some()).unwrap();
        rt.state.open_dir(folder);
        redraw(&mut rt);
    }
    assert_eq!(rt.state.trail.len(), 4);
    for key in ["crumb-0", "crumb-more", "crumb-2", "crumb-3"] {
        inside(&rt, key);
    }
    press(&mut rt, "crumb-more");
    assert_eq!(rt.state.trail.len(), 2, "goes to the nearest folder that is not shown");
    rt.state.ignore(dir.join(long("y")));
    rt.state.error = Some(long("z"));
    redraw(&mut rt);
    inside(&rt, "notice-undo");
    press(&mut rt, "page-files");
    let row = row_of(&rt.state, &long("n"));
    inside(&rt, &format!("{row}/actions/trash"));
    press(&mut rt, "page-overview");
    wait(&mut rt, |s| !s.watched.is_empty());
    inside(&rt, "watched-0");
    rt.state.choose_folder();
    redraw(&mut rt);
    for key in ["choose-cancel", "choose-watch"] {
        inside(&rt, key);
    }
    std::fs::remove_dir_all(&dir).unwrap();
}
