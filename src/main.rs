//! Disk Timeline: what grew between two scans.
//! `disk-timeline` opens the window; `disk-timeline scan [DIR]` records one scan and exits.

#![forbid(unsafe_code)]

mod actions;
mod alerts;
mod calendar;
mod db;
#[cfg_attr(target_os = "macos", path = "desktop/macos.rs")]
#[cfg_attr(not(target_os = "macos"), path = "desktop/linux.rs")]
mod desktop;
mod icons;
#[cfg(target_os = "macos")]
mod menu_bar;
mod scan;
mod state;
mod theme;
#[cfg(not(target_os = "macos"))]
mod tray;
mod treemap;
mod ui;
mod widgets;

use rune::{AppSpec, Tx};
use crate::state::{State, View};
use crate::ui::view;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().is_some_and(|a| a == "scan") {
        if args.get(1).is_some_and(|a| a == "--due") {
            std::process::exit(alerts::scan_due().into());
        }
        std::process::exit(alerts::scan(args.get(1)).into());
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
    #[cfg(not(target_os = "macos"))]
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
        setup: Some(State::setup),
        poll: Some(|s, _, tx: &mut Tx| s.poll(tx)),
        // Headless snapshot of one level down.
        scenes: &[("drill", |s| s.open_dir(0)), ("week", |s| s.preset(7)), ("map", |s| s.view = View::Map), ("hot", |s| s.set_view(View::Hot)), ("confirm", |s| s.trash(0)), ("point", |s| s.pointed = s.scans.last().map(|x| x.id)), ("guide", |s| s.daily = Some(false))],
        ..AppSpec::new("Disk Timeline", (960.0, 760.0), State::load, view)
    };
    #[cfg(target_os = "macos")]
    menu_bar::run(spec, tray);
    #[cfg(not(target_os = "macos"))]
    rune::run(spec);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::closest;
    use rune::{Env, Runtime};

    #[test]
    fn the_trash_button_needs_two_presses() {
        // A root that is gone before the presses, so nothing real is ever moved.
        let dir = std::env::temp_dir().join(format!("disk-timeline-{}-ui", std::process::id()));
        std::fs::create_dir_all(dir.join("root/victim")).unwrap();
        // tmpfs gives an empty directory no blocks, and a row of 0 B has no buttons.
        std::fs::write(dir.join("root/victim/file"), [1u8; 10]).unwrap();
        let (root, db_path) = (dir.join("root").canonicalize().unwrap(), dir.join("data/db.sqlite"));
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
        let (root, db_path) = (dir.join("root").canonicalize().unwrap(), dir.join("data/db.sqlite"));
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

    #[cfg(target_os = "macos")]
    #[test]
    fn a_right_click_opens_the_menu_of_that_folder() {
        for (name, see) in [("list", View::List), ("map", View::Map)] {
            let (mut rt, dir) = compared(name);
            let (x, y) = rt.find(if see == View::Map { "view-map" } else { "view-list" }).unwrap();
            rt.pointer_down(x, y);
            rt.pointer_up(x, y);
            for _ in 0..60 {
                rt.frame(1.0 / 30.0);
            }
            let i = rt.state.items.iter().position(|i| i.change.name == "victim").unwrap();
            let key = &rt.state.items[i].key;
            let key = if see == View::Map { format!("tile-{key}") } else { format!("{key}/open") };
            let (x, y) = rt.find(&key).unwrap_or_else(|| panic!("no {key} in the {name}"));
            rt.secondary_down(x, y);
            rt.secondary_up(x, y);
            rt.frame(1.0 / 60.0);
            assert_eq!(rt.popup_menu(), ui::menu::folder_menu(&rt.state, i).as_ref(), "{name}");
            assert!(rt.popup_menu().is_some(), "{name}");
            rt.resolve_popup(Some("inside")).unwrap();
            rt.frame(1.0 / 60.0);
            assert_eq!(rt.state.trail.last().unwrap().1, "victim", "{name}");
            std::fs::remove_dir_all(&dir).unwrap();
        }
    }

    #[test]
    fn a_folder_that_is_gone_has_no_menu() {
        let (mut rt, dir) = compared("gone");
        std::fs::remove_dir_all(&dir).unwrap();
        let i = rt.state.items.iter().position(|i| i.change.name == "victim").unwrap();
        assert!(ui::menu::folder_menu(&rt.state, i).is_some());
        let id = rt.state.items[i].change.dir.unwrap();
        rt.state.trashed.insert(id);
        assert!(ui::menu::folder_menu(&rt.state, i).is_none());
    }

    #[test]
    fn the_guide_follows_what_is_done() {
        let done = |s: &State| ui::guide::steps(s).iter().map(|step| step.done).collect::<Vec<_>>();
        let mut s = State { blocked: true, ..State::default() };
        assert!(done(&s).is_empty(), "no guide where the app cannot switch the daily scan");
        s.daily = Some(false);
        assert_eq!(done(&s), [false, false, false]);
        (s.blocked, s.daily) = (false, Some(true));
        assert_eq!(done(&s), [true, false, true]);
    }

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
