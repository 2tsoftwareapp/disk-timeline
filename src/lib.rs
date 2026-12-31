//! Disk Timeline: what grew between two scans.
//! `disk-timeline` opens the window; `disk-timeline scan [DIR]` records one scan and exits;
//! `disk-timeline export --format csv|json|html [DIR]` prints the latest comparison.

#![cfg_attr(not(windows), forbid(unsafe_code))]
// Lifted for windows_api.rs alone.
#![cfg_attr(windows, deny(unsafe_code))]

pub mod actions;
mod alerts;
mod apps;
mod archive;
mod calendar;
mod cleaning;
pub mod db;
mod duplicates;
mod export;
mod files;
#[cfg_attr(target_os = "macos", path = "desktop/macos.rs")]
#[cfg_attr(windows, path = "desktop/windows.rs")]
#[cfg_attr(not(any(target_os = "macos", windows)), path = "desktop/linux.rs")]
mod desktop;
mod disk;
pub mod icons;
mod insights;
pub mod kinds;
mod memory;
#[cfg(any(target_os = "macos", windows))]
mod menu_bar;
mod recording;
mod reviewing;
mod rules;
mod scan;
mod settings;
mod state;
pub mod theme;
#[cfg(not(any(target_os = "macos", windows)))]
mod tray;
mod tools;
mod treemap;
mod ui;
pub mod update;
pub mod widgets;
#[cfg(windows)]
mod windows_api;

pub use rune;
pub use crate::actions::{BIN, BIN_TITLE};
pub use crate::state::State;
#[doc(hidden)]
pub 
use rune::{AppSpec, Tx};
use std::sync::OnceLock;
use crate::state::files::Tab;
use crate::state::updates::Current;
use crate::state::{Page, View};
#[doc(hidden)]
pub use crate::ui::view;

/// What tells one build of the app from another.
pub struct Edition {
    pub title: &'static str,
    /// Its own version, since Pro is not numbered like this crate.
    pub version: &'static str,
    pub addon: Option<fn() -> Box<dyn Addon>>,
    pub updates: update::Source,
    /// Runs once a scan is saved, from the window as well as from the daily scan. Not on the main thread.
    pub after_scan: Option<fn(&rusqlite::Connection, i64, &std::path::Path)>,
}

impl Default for Edition {
    fn default() -> Self {
        Self { title: "Disk Timeline", version: env!("CARGO_PKG_VERSION"), addon: None, updates: update::Source::GitHub, after_scan: None }
    }
}

/// One more page, from a crate that builds on this one.
pub trait Addon: std::any::Any {
    fn tab(&self) -> &'static str;
    /// Its page was opened, or shows another folder or a new scan.
    fn open(&mut self, app: &State, waker: &rune::Waker);
    /// Whether there is something new to draw.
    fn poll(&mut self, app: &State) -> bool;
    fn view(&self, app: &State) -> rune::El;
}

// AppSpec takes a plain function for State::load.
static EDITION: OnceLock<Edition> = OnceLock::new();

pub fn run(edition: Edition) {
    // First, because a scan without a window needs it too.
    let edition = EDITION.get_or_init(|| edition);
    let args: Vec<String> = std::env::args().skip(1).collect();
    #[cfg(windows)]
    {
        if args.first().is_some_and(|a| a == "scan" || a == "export") {
            windows_api::attach_console();
        }
        if let Err(e) = desktop::identify() {
            eprintln!("disk-timeline: {e}");
        }
        rune::set_app_icon_resource(1);
    }
    if args.first().is_some_and(|a| a == "scan") {
        if args.get(1).is_some_and(|a| a == "--due") {
            std::process::exit(alerts::scan_due().into());
        }
        std::process::exit(alerts::scan(args.get(1)).into());
    }
    if args.first().is_some_and(|a| a == "export") {
        if let Err(e) = export::run(&args[1..]) {
            eprintln!("disk-timeline: {e}");
            std::process::exit(1);
        }
        return;
    }
    let tray = args.first().is_some_and(|a| a == "tray");
    #[cfg(target_os = "macos")]
    if args.first().is_some_and(|a| a == "login") {
        if let Err(e) = menu_bar::login() {
            eprintln!("disk-timeline: login: {e}");
            std::process::exit(1);
        }
        return;
    }
    #[cfg(not(any(target_os = "macos", windows)))]
    if tray {
        if let Err(e) = tray::run() {
            eprintln!("disk-timeline: tray: {e}");
            std::process::exit(1);
        }
        return;
    }
    // Matches disk-timeline.desktop, so the panel and dock show the logo for this window.
    rune::set_app_id("disk-timeline");
    let spec = AppSpec::<State> {
        // Narrower than this and the two notes crowd the number.
        min_size: Some((820.0, 600.0)),
        setup: Some(|s, wake| {
            let edition = EDITION.get().unwrap();
            s.updates.source = edition.updates.clone();
            s.updates.version = Current(edition.version);
            s.setup(wake);
        }),
        poll: Some(|s, _, tx: &mut Tx| s.poll(tx) | s.poll_update_window(tx)),
        // Headless snapshot of one level down.
        scenes: &[("memory", |s| s.set_page(Page::Memory)), ("memory-days", |s| { s.set_page(Page::Memory); s.show_days(true); }), ("apps", |s| s.set_page(Page::Apps)), ("docker", |s| { s.set_page(Page::Apps); s.storage.select(state::storage::Tab::Docker) }), ("models", |s| { s.set_page(Page::Apps); s.storage.select(state::storage::Tab::Models) }), ("review", |s| s.set_page(Page::Review)), ("archive", |s| { s.set_page(Page::Review); s.show_review(state::review::Tab::Archive) }), ("review-rules", |s| { s.set_page(Page::Review); s.review.show(state::review::Tab::Rules) }), ("addon", |s| if s.addon.is_some() { s.set_page(Page::Addon) }), ("drill", |s| s.open_dir(0)), ("week", |s| s.preset(7)), ("map", |s| s.view = View::Map), ("hot", |s| s.set_view(View::Hot)), ("confirm", |s| s.trash(0)), ("point", |s| s.pointed = s.scans.last().map(|x| x.id)), ("access", |s| s.open_access()), ("access-waiting", |s| s.access = state::access::Access::Waiting), ("guide", |s| { s.close_access(); s.daily = Some(false); }), ("menu", |s| s.menu = Some(ui::menu::Menu { on: ui::menu::On::Dir(s.items[0].change.dir), at: (300.0, 390.0), sure: true })), ("choose", State::choose_folder), ("range", State::open_picker), ("history", |s| s.set_view(View::History)), ("deep-history", |s| s.open_history(0)), ("loose", |s| { let i = s.index(None).unwrap(); s.open_dir(i); }), ("hot-files", |s| { s.hot_files = true; s.set_view(View::Hot); }), ("files", |s| s.set_page(Page::Files)), ("old-files", |s| { s.files.age = 2; s.set_page(Page::Files); }), ("types", |s| { s.set_page(Page::Files); s.set_tab(Tab::Types); }), ("copies", |s| { s.set_page(Page::Files); s.set_tab(Tab::Copies); }), ("copied", |s| { s.set_page(Page::Files); s.set_tab(Tab::Copies); s.find_copies(); }), ("overview", |s| s.set_page(Page::Overview)), ("deep", |s| { for name in ["Library", "Containers"] { if let Some(i) = s.items.iter().position(|x| x.change.name == name) { s.open_dir(i); } } s.open_dir(0); }), ("long", |s| s.error = Some(format!("{}: Operation not permitted (os error 1)", s.path(3).join("x".repeat(180)).display()))), ("left-out", |s| { let p = s.path(3); s.ignore(p); }), ("settings", |s| s.settings_open = true), ("export", |s| s.export_open = true), ("picking", |s| { s.open_picker(); s.pick("2026-11-19".into()); s.preview("2026-12-10"); })],
        ..AppSpec::new(edition.title, (960.0, 760.0), State::load, view)
    };
    #[cfg(any(target_os = "macos", windows))]
    menu_bar::run(spec, tray);
    #[cfg(not(any(target_os = "macos", windows)))]
    tray::window(spec);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::closest;
    use rune::{Env, Key, KeyEvent, Mods, Runtime};

    #[test]
    fn the_trash_button_needs_two_presses() {
        // A root that is gone before the presses, so nothing real is ever moved.
        let dir = std::env::temp_dir().join(format!("disk-timeline-{}-ui", std::process::id()));
        std::fs::create_dir_all(dir.join("root/victim")).unwrap();
        // tmpfs gives an empty directory no blocks, and a row of 0 B has no buttons.
        std::fs::write(dir.join("root/victim/file"), [1u8; 10]).unwrap();
        let (root, db_path) = (disk::canonical(&dir.join("root")).unwrap(), dir.join("data/db.sqlite"));
        db::record(&db_path, &root, &mut |_| {}).unwrap();
        db::record(&db_path, &root, &mut |_| {}).unwrap();
        let mut state = State { db_path, root, ..State::default() };
        state.reload();
        std::fs::remove_dir_all(&dir).unwrap();

        let env = Env { system_dark: true, scale: 1.0 };
        let mut rt = Runtime::new(state, view, (860.0, 560.0), env);
        rt.frame(1.0 / 60.0);
        // Raw pointer events, the pointer resting on the button between the presses.
        let (x, y) = rt.find("trash").unwrap();
        let press = |rt: &mut Runtime<State>| {
            rt.pointer_down(x, y);
            rt.frame(1.0 / 60.0);
            rt.pointer_up(x, y);
            for _ in 0..30 {
                rt.frame(1.0 / 30.0);
            }
        };
        press(&mut rt);
        let asked = rt.state.confirm;
        press(&mut rt);
        assert!(asked.is_some(), "the first press only asks");
        assert_eq!(rt.state.confirm, None, "the second press acts");
        assert!(rt.state.error.is_some(), "the trash tool reports the missing directory");
    }

    /// A window on two scans of a folder holding `victim`, which grew in between.
    fn compared(name: &str) -> (Runtime<State>, std::path::PathBuf) {
        let dir = std::env::temp_dir().join(format!("disk-timeline-{}-{name}", std::process::id()));
        std::fs::create_dir_all(dir.join("root/victim")).unwrap();
        std::fs::write(dir.join("root/victim/file"), [1u8; 10]).unwrap();
        let (root, db_path) = (disk::canonical(&dir.join("root")).unwrap(), dir.join("data/db.sqlite"));
        db::record(&db_path, &root, &mut |_| {}).unwrap();
        std::fs::write(dir.join("root/victim/more"), vec![1u8; 1 << 20]).unwrap();
        db::record(&db_path, &root, &mut |_| {}).unwrap();
        let mut state = State { db_path, root, ..State::default() };
        state.reload();
        let mut rt = Runtime::new(state, view, (960.0, 760.0), Env { system_dark: true, scale: 1.0 });
        rt.frame(1.0 / 60.0);
        (rt, dir)
    }

    #[test]
    fn pointing_at_a_bar_tells_about_its_scan() {
        let (mut rt, dir) = compared("hover");
        std::fs::remove_dir_all(&dir).unwrap();
        let ids: Vec<i64> = rt.state.scans.iter().map(|s| s.id).collect();
        for (i, id) in ids.iter().enumerate() {
            let (x, y) = rt.find(&format!("scan-{id}")).unwrap();
            rt.pointer_move(x, y);
            rt.frame(1.0 / 60.0);
            assert_eq!(rt.state.pointed, Some(*id), "bar {i}");
        }
        rt.pointer_move(5.0, 5.0);
        rt.frame(1.0 / 60.0);
        assert_eq!(rt.state.pointed, None);
        assert!(ui::hero::about(&rt.state, 0).ends_with("first scan"));
        assert!(ui::hero::about(&rt.state, 1).contains("+1.0 MB since "));
    }

    /// Presses and lets go of the element keyed `key`, then lets it settle.
    fn press(rt: &mut Runtime<State>, key: &str) {
        let (x, y) = rt.find(key).unwrap_or_else(|| panic!("no {key}"));
        rt.pointer_down(x, y);
        rt.frame(1.0 / 60.0);
        rt.pointer_up(x, y);
        settle(rt);
    }

    fn settle(rt: &mut Runtime<State>) {
        for _ in 0..30 {
            rt.frame(1.0 / 30.0);
        }
    }

    fn right_click(rt: &mut Runtime<State>, key: &str) {
        let (x, y) = rt.find(key).unwrap_or_else(|| panic!("no {key}"));
        rt.secondary_down(x, y);
        rt.secondary_up(x, y);
        settle(rt);
    }

    fn escape(rt: &mut Runtime<State>) {
        rt.key(KeyEvent { key: Key::Escape, mods: Mods::default() });
        settle(rt);
    }

    fn victim(s: &State) -> usize {
        s.items.iter().position(|i| i.change.name == "victim").unwrap()
    }

    #[test]
    fn a_right_click_opens_the_menu_of_that_folder() {
        for (name, tab) in [("list", "view-list"), ("map", "view-map")] {
            let (mut rt, dir) = compared(name);
            press(&mut rt, tab);
            let key = rt.state.items[victim(&rt.state)].key.clone();
            let key = if name == "map" { format!("tile-{key}") } else { format!("{key}/open") };
            right_click(&mut rt, &key);
            assert!(rt.popup_menu().is_none(), "drawn by the app, not the system");
            escape(&mut rt);
            assert!(rt.state.menu.is_none(), "{name}: Escape closes it");
            right_click(&mut rt, &key);
            press(&mut rt, "menu-inside");
            assert!(rt.state.menu.is_none(), "{name}");
            assert_eq!(rt.state.trail.last().unwrap().1, "victim", "{name}");
            std::fs::remove_dir_all(&dir).unwrap();
        }
    }

    #[test]
    fn the_menu_trashes_on_the_second_press_only() {
        let (mut rt, dir) = compared("menu-trash");
        // Gone before the presses, so nothing real is ever moved.
        std::fs::remove_dir_all(&dir).unwrap();
        let key = format!("{}/open", rt.state.items[victim(&rt.state)].key);
        right_click(&mut rt, &key);
        press(&mut rt, "menu-trash");
        assert!(rt.state.menu.is_some() && rt.state.error.is_none(), "the first press only asks");
        press(&mut rt, "menu-trash");
        assert!(rt.state.menu.is_none());
        assert!(rt.state.error.is_some(), "the trash tool reports the missing directory");
    }

    #[test]
    fn the_menu_works_from_the_keyboard() {
        let (mut rt, dir) = compared("keys");
        let key = format!("{}/open", rt.state.items[victim(&rt.state)].key);
        right_click(&mut rt, &key);
        for key in [Key::End, Key::Enter] {
            rt.key(KeyEvent { key, mods: Mods::default() });
            settle(&mut rt);
        }
        assert!(rt.state.menu.as_ref().is_some_and(|m| m.sure), "the last item is the trash, which asks first");
        for key in [Key::Down, Key::Enter] {
            rt.key(KeyEvent { key, mods: Mods::default() });
            settle(&mut rt);
        }
        assert_eq!(rt.state.trail.last().unwrap().1, "victim", "past the last item comes the first");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_menu_near_the_corner_stays_in_the_window() {
        let (mut rt, dir) = compared("corner");
        // On ext4 a folder takes 4 KB itself, which gives the loose files a sliver in the corner.
        std::fs::write(dir.join("root/loose"), [1u8; 4096]).unwrap();
        db::record(&rt.state.db_path, &rt.state.root, &mut |_| {}).unwrap();
        rt.state.reload();
        press(&mut rt, "view-map");
        // Just left of that sliver, on the one big tile.
        rt.secondary_down(920.0, 725.0);
        rt.secondary_up(920.0, 725.0);
        settle(&mut rt);
        let (x, y) = rt.find("menu-trash").unwrap();
        assert!(x < 850.0 && y < 740.0, "{x} {y}");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_folder_that_is_gone_has_no_menu() {
        let (mut rt, dir) = compared("gone");
        std::fs::remove_dir_all(&dir).unwrap();
        let id = rt.state.items[victim(&rt.state)].change.dir;
        assert!(!ui::menu::groups(&rt.state, &ui::menu::On::Dir(id)).is_empty());
        rt.state.trashed.extend(id);
        assert!(ui::menu::groups(&rt.state, &ui::menu::On::Dir(id)).is_empty());
    }

    #[test]
    fn the_chooser_lists_folders_and_goes_into_them() {
        let (mut rt, dir) = compared("choose");
        std::fs::create_dir_all(dir.join("root/.secret")).unwrap();
        std::fs::write(dir.join("root/a-file"), "").unwrap();
        rt.state.home = rt.state.root.clone();
        let read = |rt: &mut Runtime<State>| {
            let c = rt.state.chooser.as_mut().unwrap();
            c.folders = c.reading.take().unwrap().recv().unwrap();
            rt.pointer_move(5.0, 5.0);
        };
        press(&mut rt, "root-add");
        read(&mut rt);
        let shown = |s: &State| s.chooser.as_ref().unwrap().shown().into_iter().cloned().collect::<Vec<_>>();
        assert_eq!(shown(&rt.state), ["victim"], "no files, and no hidden folders at first");
        press(&mut rt, "choose-hidden");
        assert_eq!(shown(&rt.state), [".secret", "victim"]);
        press(&mut rt, "in-victim");
        assert!(rt.state.chooser.as_ref().unwrap().dir.ends_with("root/victim"));
        escape(&mut rt);
        assert!(rt.state.chooser.is_none());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A window on one scan per given day, each with its total in GB.
    fn history(name: &str, days: &[(&str, i64)]) -> (Runtime<State>, std::path::PathBuf) {
        let (rt, dir) = compared(name);
        let State { db_path, root, .. } = rt.state;
        let db = db::open(&db_path).unwrap();
        db.execute("DELETE FROM scans", []).unwrap();
        for (day, gb) in days {
            db.execute(
                "INSERT INTO scans(taken, root, total) VALUES (unixepoch(?1 || ' 12:00', 'utc'), ?2, ?3)",
                (day, root.to_str(), gb << 30),
            ).unwrap();
        }
        let mut state = State { db_path, root, ..State::default() };
        state.reload();
        // The smallest window there is.
        let mut rt = Runtime::new(state, view, (820.0, 600.0), Env { system_dark: true, scale: 1.0 });
        settle(&mut rt);
        (rt, dir)
    }

    #[test]
    fn the_second_day_pressed_applies_the_range() {
        let days = [("2026-10-30", 5), ("2026-11-03", 10), ("2026-11-20", 14), ("2026-12-01", 12), ("2026-12-29", 20)];
        let (mut rt, dir) = history("range", &days);
        press(&mut rt, "range");
        let edge = rt.find("days-all").unwrap();
        assert!(edge.0 < 820.0 - 92.0 - 16.0 && edge.1 < 584.0, "fits the smallest window: {edge:?}");
        press(&mut rt, "day-2026-12-01");
        assert!(rt.state.picker.is_some(), "the first press only starts a range");
        let (x, y) = rt.find("day-2026-11-03").unwrap();
        rt.pointer_move(x, y);
        settle(&mut rt);
        assert_eq!(rt.state.drafted(), Some((1, 3)), "follows the pointer, in either direction");
        press(&mut rt, "day-2026-11-03");
        assert!(rt.state.picker.is_none());
        assert_eq!((rt.state.old, rt.state.new), (1, 3));

        press(&mut rt, "range");
        press(&mut rt, "day-2026-11-20");
        press(&mut rt, "day-2026-11-20");
        assert!(rt.state.picker.is_some() && rt.state.drafted().is_none(), "one scan is nothing to compare");
        assert_eq!((rt.state.old, rt.state.new), (1, 3), "so what is on screen stays");
        press(&mut rt, "days-all");
        assert!(rt.state.picker.is_none());
        assert_eq!((rt.state.old, rt.state.new), (0, 4));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_calendar_offers_only_what_the_history_has() {
        let (mut rt, dir) = history("short", &[("2026-12-20", 5), ("2026-12-28", 7), ("2026-12-29", 6)]);
        press(&mut rt, "range");
        assert!(rt.find("days-7").is_some() && rt.find("days-30").is_none());
        assert!(rt.find("month-prev").is_none() && rt.find("month-next").is_none());
        press(&mut rt, "days-7");
        assert_eq!((rt.state.old, rt.state.new), (0, 2));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_notes_keep_to_the_number_at_any_width() {
        let around = |width: f32| {
            let (rt, dir) = compared(&format!("notes-{width}"));
            let mut rt = Runtime::new(rt.state, view, (width, 700.0), Env { system_dark: true, scale: 1.0 });
            settle(&mut rt);
            let (disk, note) = (rt.find("disk").unwrap(), rt.find("note").unwrap());
            std::fs::remove_dir_all(&dir).unwrap();
            ((width / 2.0 - disk.0).round(), (note.0 - width / 2.0).round())
        };
        let narrow = around(820.0);
        assert_eq!(narrow, around(1800.0));
        assert!(narrow.1 + 107.0 <= 410.0 - 16.0, "the note fits the smallest window: {narrow:?}");
    }

    #[test]
    fn the_header_clears_the_window_buttons() {
        let (mut rt, dir) = compared("lights");
        rt.set_titlebar_inset(78.0);
        settle(&mut rt);
        // The buttons are in line with the pages, which start to the right of them, and end above the rest.
        assert!(rt.presented("page-changes").unwrap().0[0] > 78.0 + 16.0);
        assert!(rt.presented("header").unwrap().0[1] > 32.0);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_guide_follows_what_is_done() {
        let done = |s: &State| ui::guide::steps(s).iter().map(|step| step.done).collect::<Vec<_>>();
        // Windows has no first step.
        let from = usize::from(cfg!(windows));
        let mut s = State { protected: vec![actions::Protected { name: actions::TRASH, readable: false }], ..State::default() };
        assert!(done(&s).is_empty(), "no guide where the app cannot switch the daily scan");
        s.daily = Some(false);
        assert_eq!(done(&s), [false, false, false][from..]);
        (s.protected[0].readable, s.daily) = (true, Some(true));
        assert_eq!(done(&s), [true, false, true][from..]);
    }

    mod pages;
    mod review;
    mod archive_page;
    mod storage;
    mod updates;

    #[test]
    fn preset_picks_the_scan_nearest_the_target() {
        let d = 86400;
        // Daily scans whose start time jitters by a few seconds.
        let taken = [0, d + 40, 2 * d + 5];
        assert_eq!(closest(&taken, 1), 1);
        assert_eq!(closest(&taken, 7), 0);
        assert_eq!(closest(&[0, 60], 1), 0);
    }
}
