//! The window uses fixture releases and never starts an installer.

use super::*;
use crate::db::tests::Temp;
use crate::update::{self, Source};
use std::time::Duration;

fn newer(_: &Source) -> Result<String, String> {
    let prefix = "https://github.com/2tsoftwareapp/disk-timeline/releases/download/v9.1.0";
    let assets = ["Disk-Timeline-macOS.dmg", "Disk-Timeline-Setup.exe", "disk-timeline-linux-amd64.deb", "SHA256SUMS"]
        .map(|name| format!(r#"{{"name":"{name}","size":100,"browser_download_url":"{prefix}/{name}"}}"#)).join(",");
    Ok(format!(r###"{{"draft":false,"prerelease":false,"tag_name":"v9.1.0","assets":[{assets}],
        "body":"## **Faster** scans\n- [Details](https://example.org)\n{}"}}"###, "Long notes ".repeat(200)))
}

fn window(dir: &Temp) -> State {
    let mut s = State { db_path: dir.0.join("db.sqlite"), home: dir.0.clone(), root: dir.0.join("root"), ..State::default() };
    s.updates.engine.fetch = newer;
    s.updates.engine.open = |_| Err("Could not open the page.".into());
    s.updates.engine.download = |_, _| panic!("unexpected download");
    s.updates.engine.hand_off = |_| panic!("unexpected installer");
    #[cfg(target_os = "macos")]
    { s.updates.engine.verify = |_| Ok(true); }
    s.open_updates();
    s
}

fn draw(s: State) -> Runtime<State> {
    let mut rt = Runtime::new(s, view, (820.0, 600.0), Env { system_dark: true, scale: 1.0 });
    settle(&mut rt);
    rt
}

fn wait(s: &mut State, done: impl Fn(&State) -> bool) {
    for _ in 0..500 {
        s.poll_updates();
        s.poll_update_window(&mut Tx::default());
        if done(s) { return }
        std::thread::sleep(Duration::from_millis(5));
    }
    panic!("still waiting for the update");
}

fn ready(s: &mut State) {
    wait(s, |s| !s.updates.busy());
}

fn says(rt: &Runtime<State>, words: &str) -> bool {
    rt.elements().iter().any(|e| e.text.as_deref() == Some(words))
}

fn inside(rt: &Runtime<State>, keys: &[&str]) {
    for key in keys {
        let [x, y, w, h] = rt.presented(key).unwrap_or_else(|| panic!("no {key}")).0;
        assert!(x >= 0.0 && y >= 0.0 && x + w <= 820.0 && y + h <= 600.0 && h > 0.0, "{key}: {x} {y} {w} {h}");
    }
}

#[test]
fn offline_checks_wait_for_a_window_and_another_day() {
    let dir = Temp::new("update-offline");
    assert!(matches!(Edition::default().updates, Source::GitHub));
    let mut s = window(&dir);
    s.updates.engine.fetch = |_| Err("The service is offline.".into());
    let mut hidden = Tx { window_hidden: true, ..Tx::default() };
    for _ in 0..500 {
        if s.poll_updates() { break }
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(s.updates.loading.is_none());
    s.poll_update_window(&mut hidden);
    assert!(update::State::load(&s.db_path).unwrap().checked.is_none());
    ready(&mut s);
    assert!(update::State::load(&s.db_path).unwrap().checked.is_some());
    assert!(s.error.is_none() && s.updates.status.is_none());
    let mut s = window(&dir);
    ready(&mut s);
    assert!(draw(s).find("update-later").is_none());
}

#[test]
fn settings_can_check_with_daily_checks_off() {
    let dir = Temp::new("update-settings");
    let mut s = window(&dir);
    s.updates.engine.fetch = |_| Ok(concat!(r#"{"draft":false,"prerelease":false,"tag_name":"v"#, env!("CARGO_PKG_VERSION"), r#""}"#).into());
    ready(&mut s);
    s.ignored = vec![dir.0.join("x".repeat(190)); 8];
    let mut rt = draw(s);
    press(&mut rt, "settings");
    assert!(says(&rt, concat!("Version ", env!("CARGO_PKG_VERSION"))) && says(&rt, "Check for updates once a day"));
    inside(&rt, &["update-auto", "update-check", "settings-done", "ignored-scroll"]);
    press(&mut rt, "update-auto");
    press(&mut rt, "update-check");
    assert!(says(&rt, "Checking…"));
    ready(&mut rt.state);
    assert!(!update::State::load(&rt.state.db_path).unwrap().auto);
    let mut rt = draw(rt.state);
    assert!(says(&rt, "You have the newest version"));
    press(&mut rt, "settings-done");
    let mut s = window(&dir);
    ready(&mut s);
    s.updates.engine.fetch = |_| Err("The service is offline.".into());
    s.updates_from_menu();
    ready(&mut s);
    let rt = draw(s);
    assert!(says(&rt, "The service is offline."));
    inside(&rt, &["update-check", "settings-done"]);
}

#[test]
fn notes_expand_later_lasts_one_start_and_skip_lasts_across_starts() {
    let dir = Temp::new("update-notice");
    let mut s = window(&dir);
    ready(&mut s);
    s.root = dir.0.join("r".repeat(180));
    s.roots = vec![s.home.clone(), s.root.clone()];
    let mut rt = draw(s);
    assert!(says(&rt, "Disk Timeline 9.1.0 is available"));
    inside(&rt, &["update-notes", "update-page", "update-skip", "update-later", "scan"]);
    assert!(rt.find("update-scroll").is_none());
    press(&mut rt, "update-notes");
    inside(&rt, &["update-scroll", "update-later"]);
    assert!(rt.elements().iter().filter_map(|e| e.text.as_ref()).any(|t| t.contains("Faster scans") && t.contains("Details") && !t.contains("https")));
    press(&mut rt, "settings");
    assert!(rt.find("update-later").is_none());
    assert!(says(&rt, "Version 9.1.0 is available"));
    inside(&rt, &["update-check", "settings-done"]);
    press(&mut rt, "settings-done");
    press(&mut rt, "update-later");
    assert!(rt.find("update-page").is_none());
    let mut s = window(&dir);
    s.updates.engine.fetch = |_| panic!("not due");
    ready(&mut s);
    let mut rt = draw(s);
    press(&mut rt, "update-skip");
    ready(&mut rt.state);
    assert_eq!(update::State::load(&rt.state.db_path).unwrap().skipped.unwrap().to_string(), "9.1.0");
    let mut s = window(&dir);
    ready(&mut s);
    assert!(draw(s).find("update-later").is_none());
}

#[test]
fn a_page_has_no_installer() {
    let dir = Temp::new("update-pro");
    let mut s = window(&dir);
    s.updates.source = Source::Page { version_url: "https://example.org/version".into(), page_url: "https://example.org/pro".into() };
    s.updates.engine.fetch = |source| {
        assert!(matches!(source, Source::Page { .. }));
        Ok(r#"{"version":"9.1.0","notes":""}"#.into())
    };
    ready(&mut s);
    let mut rt = draw(s);
    assert!(says(&rt, "Get it") && !says(&rt, "Release page") && !says(&rt, "Update now"));
    press(&mut rt, "update-page");
    ready(&mut rt.state);
    assert!(says(&draw(rt.state), "Could not open the page."));
}

#[test]
fn progress_and_cancellation_stay_in_the_notice() {
    let dir = Temp::new("update-cancel");
    let mut s = window(&dir);
    ready(&mut s);
    if cfg!(all(target_os = "linux", not(target_arch = "x86_64"))) {
        assert!(says(&draw(s), "No installer is available for this system."));
        return;
    }
    s.updates.engine.download = |_, progress| {
        progress.record(50);
        for _ in 0..500 {
            progress.check()?;
            std::thread::sleep(Duration::from_millis(5));
        }
        panic!("not cancelled")
    };
    s.scanning = Some(std::sync::mpsc::channel().1);
    s.error = Some("The scan failed.".into());
    let mut rt = draw(s);
    assert!(rt.find("update-notice").is_none());
    rt.state.error = None;
    let mut rt = draw(rt.state);
    press(&mut rt, "update-now");
    wait(&mut rt.state, |s| matches!(s.updates.step, state::updates::Step::Downloading { bytes: 50, .. }));
    let mut rt = draw(rt.state);
    assert!(says(&rt, "Downloading 50 B of 100 B"));
    inside(&rt, &["update-progress", "update-cancel"]);
    press(&mut rt, "update-cancel");
    ready(&mut rt.state);
    assert!(says(&draw(rt.state), "Update now"));
}

#[cfg(target_os = "macos")]
#[test]
fn macos_must_accept_the_signature_before_opening() {
    let dir = Temp::new("update-signature");
    let mut s = window(&dir);
    ready(&mut s);
    s.updates.engine.download = |_, _| Ok(update::Installer::fixture());
    s.updates.engine.verify = |_| Ok(false);
    let mut rt = draw(s);
    press(&mut rt, "update-now");
    ready(&mut rt.state);
    let rt = draw(rt.state);
    assert!(says(&rt, "macOS could not verify the signature. The update was not opened."));
    assert!(says(&rt, "Release page") && !says(&rt, "Quit"));
}

#[cfg(not(all(target_os = "linux", not(target_arch = "x86_64"))))]
#[test]
fn after_a_verified_download() {
    let dir = Temp::new("update-finished");
    let mut s = window(&dir);
    ready(&mut s);
    s.updates.engine.download = |_, _| Ok(update::Installer::fixture());
    s.updates.engine.hand_off = |_| Ok(None);
    s.scanning = Some(std::sync::mpsc::channel().1);
    let mut rt = draw(s);
    press(&mut rt, "update-now");
    #[cfg(windows)]
    wait(&mut rt.state, |s| matches!(s.updates.step, state::updates::Step::Ready(_)));
    #[cfg(not(windows))]
    ready(&mut rt.state);
    let mut rt = draw(rt.state);
    assert!(rt.find("update-quit").is_none());
    rt.state.scanning = None;
    ready(&mut rt.state);
    assert!(matches!(rt.state.updates.step, state::updates::Step::Opened(None)));
    #[cfg(target_os = "macos")]
    {
        let mut rt = draw(rt.state);
        assert!(says(&rt, "The new version is open in Finder. Quit Disk Timeline, then drag it to Applications."));
        press(&mut rt, "update-quit");
        assert_eq!(rt.take_shell_request(), Some(rune::Shell::Quit));
    }
    #[cfg(target_os = "linux")]
    {
        assert!(says(&draw(rt.state), "The package is open. Follow the steps there to install the update."));
    }
}

#[test]
fn copy_keeps_the_whole_install_command() {
    let dir = Temp::new("update-command");
    let mut s = window(&dir);
    ready(&mut s);
    let command = format!("sudo apt install '/tmp/{}/disk-timeline.deb'", "long name".repeat(30));
    s.updates.step = state::updates::Step::Opened(Some(command.clone()));
    let mut rt = draw(s);
    inside(&rt, &["update-copy", "update-later"]);
    press(&mut rt, "update-copy");
    assert_eq!(rt.take_copy_request().unwrap().content().text(), command);
}

#[test]
fn a_release_without_an_installer_still_has_a_page() {
    let dir = Temp::new("update-page-only");
    let mut s = window(&dir);
    s.updates.engine.fetch = |_| Ok(r#"{"draft":false,"prerelease":false,"tag_name":"v9.1.0"}"#.into());
    ready(&mut s);
    let mut rt = Runtime::new(s, view, (960.0, 760.0), Env { system_dark: false, scale: 1.0 });
    settle(&mut rt);
    assert!(says(&rt, "No installer is available for this system."));
    assert!(says(&rt, "Release page") && !says(&rt, "Update now") && !says(&rt, "What's new"));
    press(&mut rt, "settings");
    assert!(says(&rt, "Only asks GitHub for the newest version number. Nothing about you or your files is sent."));
    press(&mut rt, "update-check");
    assert!(says(&rt, "Checking…"));
    ready(&mut rt.state);
}

#[test]
fn an_edition_compares_with_its_own_version() {
    let dir = Temp::new("updates-edition");
    for (own, words) in [("1.3.0", "Version 1.4.0 is available"), ("1.4.0", "You have the newest version")] {
        let mut s = window(&dir);
        s.updates.source = Source::Page { version_url: "https://example.org/version".into(), page_url: "https://example.org/pro".into() };
        s.updates.engine.fetch = |_| Ok(r#"{"version":"1.4.0","notes":""}"#.into());
        s.updates.version = crate::state::updates::Current(own);
        s.check_now();
        ready(&mut s);
        assert_eq!(s.updates.status.as_deref(), Some(words), "{own}");
        s.settings_open = true;
        assert!(says(&draw(s), &format!("Version {own}")));
    }
}
