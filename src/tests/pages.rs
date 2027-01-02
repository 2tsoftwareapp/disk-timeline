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

fn tabs(rt: &Runtime<State>) -> Vec<String> {
    rt.elements().into_iter()
        .filter(|e| e.key.as_deref().is_some_and(|key| key.starts_with("page-")))
        .filter_map(|e| e.label)
        .collect()
}

#[test]
fn the_free_edition_has_six_pages() {
    let edition = Edition::default();
    assert_eq!(edition.title, "Disk Timeline");
    assert!(edition.addon.is_none());
    assert_eq!(tabs(&small_window(State::default())), ["Changes", "Files", "Overview", "Memory", "Apps", "Free up"]);
}

#[derive(Default)]
struct Extra {
    opened: Vec<(PathBuf, usize)>,
    pressed: bool,
}

impl Addon for Extra {
    fn tab(&self) -> &'static str {
        "Extra"
    }

    fn open(&mut self, app: &State, _: &rune::Waker) {
        self.opened.push((app.root().to_owned(), app.scans().len()));
    }

    fn poll(&mut self, _: &State) -> bool {
        std::mem::take(&mut self.pressed)
    }

    fn view(&self, _: &State) -> rune::El {
        widgets::quiet("extra-button", "Press", |s| s.addon::<Self>(|extra, app| {
            extra.pressed = true;
            app.set_error(Some(format!("Opens: {}", extra.opened.len())));
        }))
    }
}

#[test]
fn the_addon_gets_its_page_and_its_presses() {
    let dir = db::tests::Temp::new("addon");
    let mut rt = small_window(State {
        db_path: dir.0.join("data/db.sqlite"),
        root: dir.0.clone(),
        addon: Some(Box::new(Extra::default())),
        waker: Some(std::sync::Arc::new(|| {})),
        fonted: true,
        ..State::default()
    });
    assert_eq!(tabs(&rt), ["Changes", "Files", "Overview", "Memory", "Apps", "Free up", "Extra"]);
    assert!(rt.find("extra-button").is_none());
    press(&mut rt, "page-addon");
    press(&mut rt, "extra-button");
    assert_eq!(rt.state.error.as_deref(), Some("Opens: 1"));
    assert!(rt.state.poll(&mut Tx::default()));
    assert!(!rt.state.poll(&mut Tx::default()));

    let root = dir.0.join("root");
    rt.state.switch_root(root.clone());
    db::record(rt.state.db_path(), &root, &mut |_| {}).unwrap();
    rt.state.reload();
    rt.state.set_page(Page::Changes);
    rt.state.switch_root(dir.0.clone());
    let mut opened = Vec::new();
    rt.state.addon::<Extra>(|extra, _| opened = std::mem::take(&mut extra.opened));
    assert_eq!(opened, [(dir.0.clone(), 0), (root.clone(), 0), (root, 1)]);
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
fn a_copy_removed_elsewhere_keeps_the_last_one() {
    let (mut rt, dir) = pages("copy-gone");
    press(&mut rt, "page-files");
    press(&mut rt, "tab-copies");
    press(&mut rt, "copies-find");
    wait(&mut rt, |s| s.files.copies.is_some());
    let paths = rt.state.files.copies.as_ref().unwrap()[0].paths.clone();
    std::fs::remove_file(&paths[1]).unwrap();
    rt.state.trash_file(&paths[0]);
    rt.state.trash_file(&paths[0]);
    assert!(paths[0].exists() && rt.state.files.trashed.is_empty() && rt.state.error.is_some());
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

#[test]
fn memory_lists_the_largest_apps_and_what_they_gained() {
    use crate::memory::{App, Process, Reading, Totals};
    let app = |name: &str, bytes: u64| App {
        id: name.into(),
        name: name.into(),
        path: None,
        bytes,
        processes: vec![Process { pid: 7, parent: 1, bytes, program: format!("{name} Helper") }],
        started_by: Vec::new(),
    };
    let reading = |browser: u64| Reading {
        totals: Totals { used: 6 << 30, total: 8 << 30, swapped: Some(1 << 30) },
        apps: vec![app("Browser", browser), app("Editor", 60 << 20), app("Clock", 1 << 20)],
    };
    let mut state = State { page: Page::Memory, fonted: true, ..State::default() };
    state.memory.take(reading(1 << 30));
    state.memory.take(reading(3 << 30));
    assert_eq!(state.memory.gained(&state.memory.apps[0]), 2 << 30);
    assert_eq!(state.memory.gained(&state.memory.apps[1]), 0);
    assert_eq!(state.memory.gained(&app("New", 5)), 5);

    let mut rt = small_window(state);
    assert!(rt.find("app-Browser").is_some() && rt.find("app-Editor").is_some());
    assert!(rt.find("app-Clock").is_none() && rt.find("small-apps").is_some());
    // The folders and the scan button belong to the disk.
    assert!(rt.find("scan").is_none());

    assert!(rt.find("processes").is_none());
    rt.state.toggle_app("Browser");
    redraw(&mut rt);
    assert!(rt.find("processes").is_some());
    press(&mut rt, "page-files");
    assert!(rt.find("memory").is_none() && rt.find("scan").is_some());
}

#[test]
fn opening_memory_reads_it_and_leaving_stops() {
    let mut rt = small_window(State { fonted: true, ..State::default() });
    press(&mut rt, "page-memory");
    let wait = |s: &mut State| for _ in 0..1000 {
        if s.poll_memory() {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    };
    wait(&mut rt.state);
    assert_eq!(rt.state.error, None);
    assert!(!rt.state.memory.apps.is_empty());
    assert!(rt.state.memory.reading.is_some());

    rt.state.read_memory();
    rt.state.set_page(Page::Changes);
    wait(&mut rt.state);
    assert!(rt.state.memory.reading.is_none());
}

#[test]
fn two_days_of_memory_are_compared() {
    use crate::memory::history::tests::fill;
    let dir = db::tests::Temp::new("memory-page");
    let db_path = dir.0.join("db.sqlite");
    fill(&db_path, 2, 0, 4 << 30, &[("Web", 1 << 30), ("Gone", 1 << 30)]);
    fill(&db_path, 1, 0, 5 << 30, &[("Web", 2 << 30)]);
    fill(&db_path, 0, 0, 6 << 30, &[("Web", 5 << 30), ("Small", 20 << 20)]);
    let mut state = State { db_path, page: Page::Memory, fonted: true, ..State::default() };
    state.memory.by_day = true;
    let mut rt = small_window(state);
    press(&mut rt, "memory-days");
    let web = |s: &State| s.memory.compared.iter().find(|c| c.name == "Web").map(|c| (c.old >> 30, c.new >> 30));
    // The last two days, until others are pressed.
    assert_eq!(rt.state.memory.pair(), Some(("2026-12-28", "2026-12-29")));
    assert_eq!(web(&rt.state), Some((2, 5)));
    assert!(rt.find("compared-/Web.app").is_some() && rt.find("compared-/Small.app").is_none());

    // Pressed the wrong way round.
    press(&mut rt, "day-2026-12-29");
    assert_eq!(rt.state.memory.pair(), Some(("2026-12-29", "2026-12-29")));
    press(&mut rt, "day-2026-12-27");
    assert_eq!(rt.state.memory.pair(), Some(("2026-12-27", "2026-12-29")));
    assert_eq!(web(&rt.state), Some((1, 5)));
    // An app that no longer runs is still worth a row.
    assert!(rt.find("compared-/Gone.app").is_some());
    assert_eq!(rt.state.error, None);

    press(&mut rt, "memory-now");
    assert!(rt.find("memory-by-day").is_none() && rt.state.memory.reading.is_some());
}

/// What is in the trash cannot be moved to the trash, wherever it is listed.
#[cfg(target_os = "macos")]
#[test]
fn nothing_in_the_trash_can_be_trashed() {
    let (mut rt, dir) = pages("in-trash");
    let State { db_path, root, .. } = std::mem::take(&mut rt.state);
    std::fs::create_dir_all(root.join(".Trash/old")).unwrap();
    std::fs::write(root.join(".Trash/old/thrown"), vec![1u8; 1 << 20]).unwrap();
    db::record(&db_path, &root, &mut |_| {}).unwrap();
    let mut state = State { db_path, home: root.clone(), roots: vec![root.clone()], root: root.clone(), ..State::default() };
    state.reload();
    let mut rt = small_window(state);

    let trash = rt.state.items.iter().position(|i| i.change.name == ".Trash").unwrap();
    let victim = victim(&rt.state);
    let buttons = |rt: &Runtime<State>, i: usize| {
        let key = &rt.state.items[i].key;
        ["show", "trash"].map(|b| rt.find(&format!("{key}/actions/{b}")).is_some())
    };
    assert_eq!((buttons(&rt, trash), buttons(&rt, victim)), ([true, false], [true, true]));
    let key = rt.state.items[trash].key.clone();
    right_click(&mut rt, &key);
    assert!(rt.find("menu-copy").is_some() && rt.find("menu-trash").is_none());
    rt.state.menu = None;
    rt.state.trash(trash);
    assert_eq!(rt.state.confirm, None, "it does not even ask");
    redraw(&mut rt);

    press(&mut rt, "page-files");
    let row = row_of(&rt.state, "thrown");
    assert!(rt.find(&format!("{row}/actions/show")).is_some() && rt.find(&format!("{row}/actions/trash")).is_none());

    // "more", "again" and "thrown" are equal, but only the first two are there to keep.
    press(&mut rt, "tab-copies");
    press(&mut rt, "copies-find");
    wait(&mut rt, |s| s.files.copies.is_some());
    let copies = rt.state.files.copies.as_ref().unwrap();
    assert!(copies.iter().all(|c| c.paths.len() == 2 && c.paths.iter().all(|p| !p.starts_with(root.join(".Trash")))));
    std::fs::remove_dir_all(&dir).unwrap();
}

#[cfg(target_os = "macos")]
#[test]
fn asking_for_access_follows_what_macos_allows() {
    use crate::state::access::{AccessPage, first_time};
    use std::os::unix::fs::PermissionsExt;
    let dir = std::env::temp_dir().join(format!("disk-timeline-{}-access", std::process::id()));
    let folders = [".Trash", "Library/Mail"];
    let allow = |path: &str, mode| std::fs::set_permissions(dir.join(path), std::fs::Permissions::from_mode(mode)).unwrap();
    for path in folders {
        std::fs::create_dir_all(dir.join(path)).unwrap();
        allow(path, 0o000);
    }
    let db_path = dir.join("db.sqlite");
    assert!(first_time(&db_path).unwrap());
    let mut s = State { db_path: db_path.clone(), home: dir.clone(), root: dir.clone(), ..State::default() };
    s.measure_trash();
    assert_eq!(s.access_page(), None, "only the first time, or when asked for");
    s.open_access();
    let mut rt = small_window(s);
    assert_eq!(rt.state.access_page(), Some(AccessPage::Explain));
    assert!(rt.presented("access-allow").is_some() && rt.presented("header").is_none());

    // What pressing the button does, without opening System Settings.
    rt.state.wait_for_access();
    redraw(&mut rt);
    assert!(rt.presented("access-again").is_some());
    let mut wait = |page| {
        let started = std::time::Instant::now();
        while rt.state.access_page() != Some(page) {
            assert!(started.elapsed().as_secs() < 10, "still {:?}", rt.state.access_page());
            rt.state.poll_access();
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    };
    allow(".Trash", 0o700);
    wait(AccessPage::Partly);
    allow("Library/Mail", 0o700);
    wait(AccessPage::Ready);
    // Access can be taken back while the page is open.
    allow("Library/Mail", 0o000);
    wait(AccessPage::Partly);
    allow("Library/Mail", 0o700);

    redraw(&mut rt);
    press(&mut rt, "access-later");
    assert!(rt.state.access_page().is_none() && rt.state.watch.is_none());
    assert!(rt.presented("header").is_some());
    db::record(&db_path, &dir.join("Library"), &mut |_| {}).unwrap();
    assert!(!first_time(&db_path).unwrap());
    std::fs::remove_dir_all(&dir).unwrap();
}
