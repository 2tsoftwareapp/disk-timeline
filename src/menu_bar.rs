//! The icon in the macOS menu bar and the Windows notification area. It lives in the same process as the window, which can close while the icon stays:
//! Finder treats a second process of one app as the app itself, and would bring that forward instead of the window.

use crate::state::State;
use crate::{actions, alerts, db, disk, memory};
use rune::login_item::{self, LoginItemOptions};
use rune::{App, AppHandle, AppSpec, Tray, TrayEvent, TrayIcon, TrayItem, TraySpec};
use std::fs::File;
use std::sync::mpsc::{RecvTimeoutError, Sender, channel};
use std::time::Duration;

/// Agents inside the app bundle, written by scripts/macos-app.sh.
#[cfg(target_os = "macos")]
const DAILY_SCAN: &str = "com.2tsoftwareapp.disk-timeline.scan.plist";
#[cfg(target_os = "macos")]
const AT_LOGIN: &str = "com.2tsoftwareapp.disk-timeline.login.plist";
#[cfg(windows)]
const DAILY_SCAN: &str = "daily scan";
#[cfg(windows)]
const AT_LOGIN: &str = "start at login";

/// Opens the window, or with `hidden` only the icon.
pub fn run(spec: AppSpec<State>, hidden: bool) {
    if rune::is_headless() {
        return App::new(spec).run();
    }
    #[cfg(windows)]
    let app = match crate::windows_api::work_area() {
        Ok((area, scale)) => {
            let (size, position) = fit(spec.size, area, scale);
            let app = App::new(AppSpec { size, ..spec });
            app.handle().set_position(position);
            app
        }
        Err(e) => {
            eprintln!("disk-timeline: screen size: {e}");
            App::new(spec)
        }
    };
    #[cfg(not(windows))]
    let app = App::new(spec);
    let lock = match claim_icon() {
        Ok(Some(lock)) => lock,
        // The icon is already there, which is all a hidden start is for.
        Ok(None) if hidden => return,
        Ok(None) => return app.run(),
        Err(e) => {
            eprintln!("disk-timeline: menu bar: {e}");
            return app.run();
        }
    };
    let app = app.keep_running().on_close(|s, _| s.closed_updates()).on_reopen(|s, _, _| {
        s.catch_up();
        // Not handled, so the window opens as usual.
        false
    });
    let app = if hidden { app.windowless().accessory() } else { app };
    let handle = app.handle();
    std::thread::spawn(move || {
        if let Err(e) = follow(&handle) {
            eprintln!("disk-timeline: menu bar: {e}");
            // Without the icon there is no way to quit a hidden app.
            if hidden {
                handle.quit();
            }
        }
    });
    app.run();
    drop(lock);
}

/// A window of `size` points made to fit the free part of the screen, and where it is in the middle of it.
/// Windows itself opens windows ever further down, under the taskbar on a laptop.
#[cfg(windows)]
fn fit(size: (f32, f32), [left, top, width, height]: [i32; 4], scale: f32) -> ((f32, f32), (i32, i32)) {
    // The title bar and the borders, in points.
    const FRAME: (f32, f32) = (16.0, 40.0);
    let free = (width as f32 / scale - FRAME.0, height as f32 / scale - FRAME.1);
    let size = (size.0.min(free.0), size.1.min(free.1));
    let middle = |start: i32, free: f32, size: f32| start + ((free - size) / 2.0 * scale) as i32;
    (size, (middle(left, free.0, size.0), middle(top, free.1, size.1)))
}

/// Started by the login agent: hands over to a normal launch of the app, then ends.
/// macOS stops whatever an agent started when the agent is turned off, which would close the app.
#[cfg(target_os = "macos")]
pub fn login() -> Result<(), Box<dyn std::error::Error>> {
    // Turning the switch on runs the agent too, and then the icon is already there.
    if claim_icon()?.is_none() {
        return Ok(());
    }
    let exe = std::env::current_exe()?;
    let app = exe.ancestors().nth(3).filter(|p| p.extension().is_some_and(|e| e == "app")).ok_or("not inside an app bundle")?;
    let status = std::process::Command::new("/usr/bin/open").arg("-g").arg(app).args(["--args", "tray"]).status()?;
    if status.success() { Ok(()) } else { Err(format!("open: {status}").into()) }
}

/// Held for as long as this process shows the icon. None when another one does.
fn claim_icon() -> std::io::Result<Option<File>> {
    let path = db::default_path().with_file_name("menu-bar.lock");
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let file = File::create(path)?;
    match file.try_lock() {
        Ok(()) => Ok(Some(file)),
        Err(std::fs::TryLockError::WouldBlock) => Ok(None),
        Err(std::fs::TryLockError::Error(e)) => Err(e),
    }
}

#[cfg(target_os = "macos")]
fn agent(plist: &str) -> LoginItemOptions {
    LoginItemOptions::new().macos_agent_plist(plist)
}

/// The daily scan is a scheduled task here, so this is only asked about the icon.
#[cfg(windows)]
fn agent(_: &str) -> LoginItemOptions {
    LoginItemOptions::new().app_id(crate::desktop::APP_ID).arg("tray")
}

fn is_on(switch: &str) -> bool {
    #[cfg(windows)]
    if switch == DAILY_SCAN {
        return crate::desktop::daily_scan_on();
    }
    login_item::status_with(&agent(switch)).is_enabled()
}

fn set(switch: &str, on: bool) -> Result<(), String> {
    #[cfg(windows)]
    if switch == DAILY_SCAN {
        return crate::desktop::set_daily_scan(on);
    }
    match login_item::set_enabled_with(on, &agent(switch)) {
        Ok(status) if status.is_enabled() == on => Ok(()),
        // Turned off by hand in the system's settings, which only the person can undo.
        Ok(_) => login_item::open_settings().map_err(|e| format!("{e:?}")),
        Err(e) => Err(format!("{e:?}")),
    }
}

/// Mends the agents that are on but that macOS refuses to start.
/// It ties an agent to the signature the app had when it was turned on, so after an update signed another way
/// the switch still shows on and nothing runs. Turning it off and on keeps the old tie. Starting the refused
/// agent makes macOS drop that, and only then does turning it on again take the new signature.
#[cfg(target_os = "macos")]
fn mend_agents() -> Result<(), String> {
    let moment = || std::thread::sleep(Duration::from_secs(2));
    for name in [DAILY_SCAN, AT_LOGIN] {
        if !is_on(name) || !is_refused(&launchctl("print", name)?) {
            continue;
        }
        launchctl("kickstart", name)?;
        moment();
        set(name, false)?;
        if set(name, true).is_err() {
            // The system may still be letting go of the old one.
            moment();
            set(name, true)?;
        }
        moment();
        if is_refused(&launchctl("print", name)?) {
            return Err(format!("macOS does not start {name}"));
        }
    }
    Ok(())
}

/// What launchctl says about an agent. Empty when it does not know it.
#[cfg(target_os = "macos")]
fn launchctl(verb: &str, plist: &str) -> Result<String, String> {
    use std::os::unix::fs::MetadataExt;
    let user = disk::home().metadata().map_err(|e| e.to_string())?.uid();
    let target = format!("gui/{user}/{}", plist.trim_end_matches(".plist"));
    let out = std::process::Command::new("/bin/launchctl").args([verb, &target]).output().map_err(|e| e.to_string())?;
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// Whether the last start failed because the app's signature is not the one the agent is tied to.
#[cfg(target_os = "macos")]
fn is_refused(job: &str) -> bool {
    let has = |key: &str, value: &str| job.lines().any(|l| l.trim().strip_prefix(key).is_some_and(|rest| rest.contains(value)));
    has("job state = ", "spawn failed") && has("properties = ", "needs LWCR update")
}

/// Creates the icon and keeps it up to date until the app quits.
fn follow(app: &AppHandle<State>) -> Result<(), String> {
    let (wake, woken) = channel();
    let (send, made) = channel();
    let (events, started) = (app.clone(), wake.clone());
    app.update(move |s, _| {
        s.scan_started = Some(started);
        let spec = TraySpec::new("disk-timeline", "Disk Timeline", icon()).tooltip("Disk Timeline").menu_on_primary_click(cfg!(target_os = "macos"));
        // AppKit makes icons on the main thread only, which is where this runs.
        let _ = send.send(Tray::new(spec, move |event| {
            match event {
                TrayEvent::Menu(id) => pick(&events, &wake, &id),
                // A click on Windows, where the menu is on the other button.
                TrayEvent::Activate { .. } => pick(&events, &wake, "open"),
                _ => {}
            }
        }));
    });
    let tray = made.recv().map_err(|e| e.to_string())?.map_err(|e| format!("{e:?}"))?;
    let db_path = db::default_path();
    #[cfg(target_os = "macos")]
    let (mut looked, mut told) = (None::<std::time::Instant>, false);
    loop {
        // The daily scan asks every hour, so a refusal shows up at any time.
        #[cfg(target_os = "macos")]
        if looked.is_none_or(|at| at.elapsed() > Duration::from_secs(600)) {
            looked = Some(std::time::Instant::now());
            if let Err(e) = mend_agents() {
                eprintln!("disk-timeline: agents: {e}");
                if !told && let Err(e) = actions::notify("Check \"Scan every day\" in the menu bar", &e) {
                    eprintln!("disk-timeline: {e}");
                }
                told = true;
            }
        }
        if let Err(e) = memory::history::record(&db_path) {
            eprintln!("disk-timeline: memory: {e}");
        }
        let (lines, low) = alerts::status(&db_path);
        let free = actions::disk_space(&disk::home()).map_or(String::new(), |(free, _)| format!("{} GB", free >> 30));
        let agents = [DAILY_SCAN, AT_LOGIN].map(is_on);
        app.update(move |s, _| s.daily = Some(agents[0]));
        // Between two looks at the disk, follow a running scan.
        for _ in 0..30 {
            let (send, state) = channel();
            app.update(move |s, tx| {
                // A closed window does not poll, and the result of its scan would wait unseen.
                s.poll(tx);
                let _ = send.send(s.scanning.is_some().then(|| s.scan_label()));
            });
            let scanning = state.recv().map_err(|e| e.to_string())?;
            let title = match &scanning {
                Some(label) => label.trim_start_matches("Scanning").trim_start_matches('…').trim().to_string(),
                None if low => format!("⚠ {free}"),
                None => free.clone(),
            };
            // Windows has no room for words beside the icon.
            if cfg!(windows) { tray.set_tooltip(format!("Disk Timeline: {title}")) } else { tray.set_title(title) };
            tray.set_menu(menu(&lines, scanning.as_deref(), agents));
            let wait = Duration::from_secs(if scanning.is_some() { 2 } else { 60 });
            match woken.recv_timeout(wait) {
                Ok(()) | Err(RecvTimeoutError::Disconnected) => {}
                Err(RecvTimeoutError::Timeout) if scanning.is_some() => continue,
                Err(RecvTimeoutError::Timeout) => {}
            }
            break;
        }
    }
}

fn menu(lines: &[String], scanning: Option<&str>, [daily, login]: [bool; 2]) -> Vec<TrayItem> {
    let mut items: Vec<TrayItem> = lines.iter().map(|line| TrayItem::action("status", line).enabled(false)).collect();
    items.extend([
        TrayItem::Separator,
        TrayItem::action("open", "Open Disk Timeline"),
        TrayItem::action("updates", "Check for updates"),
        TrayItem::action("scan", scanning.unwrap_or("Scan now")).enabled(scanning.is_none()),
        TrayItem::Separator,
        TrayItem::check("daily", "Scan every day", daily),
        TrayItem::check("login", if cfg!(windows) { "Start with Windows" } else { "Show in menu bar at login" }, login),
        TrayItem::Separator,
        TrayItem::action("quit", "Quit Disk Timeline").enabled(scanning.is_none()),
    ]);
    items
}

fn pick(app: &AppHandle<State>, wake: &Sender<()>, id: &str) {
    match id {
        "open" => {
            app.update(|s, _| s.catch_up());
            app.open();
        }
        "updates" => {
            app.update(|s, _| s.updates_from_menu());
            app.open();
        }
        "scan" => app.update(|s, _| s.start_scan()),
        "daily" => switch(DAILY_SCAN, None, wake.clone()),
        "login" => switch(AT_LOGIN, None, wake.clone()),
        "quit" => app.update(|s, tx| { if s.scanning.is_none() { tx.quit() } }),
        _ => {}
    }
}

pub(crate) fn turn_on_daily(wake: Sender<()>) {
    switch(DAILY_SCAN, Some(true), wake);
}

/// Turns an agent on or off, or the other way round when `on` is None.
/// Off the main thread: the system may take a while to answer.
fn switch(name: &'static str, on: Option<bool>, wake: Sender<()>) {
    std::thread::spawn(move || {
        let on = on.unwrap_or_else(|| !is_on(name));
        if let Err(e) = set(name, on) {
            eprintln!("disk-timeline: {name}: {e}");
            if let Err(e) = actions::notify("Could not change the setting", &e) {
                eprintln!("disk-timeline: {e}");
            }
        }
        // Fails only when the app is quitting.
        let _ = wake.send(());
    });
}

#[cfg(windows)]
fn icon() -> TrayIcon {
    TrayIcon::rgba(64, 64, include_bytes!("../assets/icons/tray-64.rgba").to_vec())
}

/// Three growing bars. A template image, so macOS draws it to suit the menu bar.
#[cfg(target_os = "macos")]
fn icon() -> TrayIcon {
    const SIDE: usize = 36;
    let mut pixels = vec![0u8; SIDE * SIDE * 4];
    for (left, top) in [(4, 21), (14, 13), (24, 4)] {
        for y in top..32 {
            for x in left..left + 8 {
                pixels[(y * SIDE + x) * 4 + 3] = 255;
            }
        }
    }
    TrayIcon::rgba(SIDE as u32, SIDE as u32, pixels).point_size(18.0, 18.0).template(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_running_scan_cannot_be_started_again() {
        let find = |items: Vec<TrayItem>| {
            items.into_iter().find_map(|i| match i {
                TrayItem::Action { id, label, enabled } if id == "scan" => Some((label, enabled)),
                _ => None,
            })
        };
        assert_eq!(find(menu(&[], None, [false; 2])), Some(("Scan now".into(), true)));
        assert_eq!(find(menu(&[], Some("Scanning 42%"), [false; 2])), Some(("Scanning 42%".into(), false)));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn only_a_refused_agent_is_mended() {
        let job = |state: &str, properties: &str| format!("x = {{\n\tstate = not running\n\tjob state = {state}\n\tproperties = {properties}\n}}");
        assert!(is_refused(&job("spawn failed", "runatload | needs LWCR update | has LWCR")));
        assert!(!is_refused(&job("exited", "runatload | has LWCR")));
        // Failed for another reason, which turning it on again would not help.
        assert!(!is_refused(&job("spawn failed", "runatload | has LWCR")));
        assert!(!is_refused(""));
    }

    #[cfg(windows)]
    #[test]
    fn the_window_fits_above_the_taskbar() {
        // 1920 x 1080 with room to spare.
        assert_eq!(super::fit((960.0, 760.0), [0, 0, 1920, 1032], 1.0), ((960.0, 760.0), (472, 116)));
        // The same screen at 150%, as on many laptops.
        assert_eq!(super::fit((960.0, 760.0), [0, 0, 1920, 1008], 1.5), ((960.0, 632.0), (228, 0)));
        // A taskbar on the left.
        assert_eq!(super::fit((960.0, 760.0), [60, 0, 1306, 768], 1.0), ((960.0, 728.0), (225, 0)));
    }
}
