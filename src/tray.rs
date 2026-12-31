//! `disk-timeline tray`: a small resident icon that shows free space and opens the window.

use crate::{actions, alerts, db, memory};
use ksni::blocking::TrayMethods;
use ksni::menu::{MenuItem, StandardItem};
use ksni::Icon;
use std::path::PathBuf;
use std::io::{BufRead, Write};
use std::process::{Child, Command, Stdio};
use std::time::Duration;

/// The logo, 64×64 raw RGBA, built in so the icon shows without installing a theme.
const LOGO: &[u8] = include_bytes!("../assets/icons/tray-64.rgba");

struct DiskTray {
    exe: PathBuf,
    /// Menu rows about the disks and the last scan.
    status: Vec<String>,
    low: bool,
    window: Option<Child>,
}

impl DiskTray {
    fn open(&mut self, action: &str) {
        // One window from the tray at a time; a finished one is reaped here.
        if !self.window.as_mut().is_some_and(|w| matches!(w.try_wait(), Ok(None))) {
            match Command::new(&self.exe).arg("tray-window").stdin(Stdio::piped()).spawn() {
                Ok(child) => self.window = Some(child),
                Err(e) => return eprintln!("disk-timeline: {e}"),
            }
        }
        if let Some(input) = self.window.as_mut().and_then(|w| w.stdin.as_mut())
            && let Err(e) = writeln!(input, "{action}") {
            eprintln!("disk-timeline: Could not show the window. {e}");
        }
    }
}

/// A pipe lets a second menu choice reach the same window, even during a scan.
pub(crate) fn window(spec: rune::AppSpec<crate::State>) {
    let app = rune::App::new(spec);
    if std::env::args().nth(1).as_deref() == Some("tray-window") {
        let handle = app.handle();
        std::thread::spawn(move || {
            for line in std::io::stdin().lock().lines() {
                match line.as_deref() {
                    Ok("updates") => handle.update(|s, _| s.updates_from_menu()),
                    Ok("open") => {}
                    Ok(_) => continue,
                    Err(e) => return eprintln!("disk-timeline: Could not read the tray command. {e}"),
                }
                handle.open();
            }
        });
    }
    app.run();
}

/// Runs the scan through its service, so it keeps the low priority and never overlaps the timer's.
fn scan_now() {
    let started = Command::new("systemctl").args(["--user", "start", "--no-block", "disk-timeline.service"]).status();
    if !started.is_ok_and(|s| s.success()) {
        if let Err(e) = actions::notify("Could not start a scan", "Install disk-timeline.service as described in the README.") {
            eprintln!("disk-timeline: {e}");
        }
    }
}

impl ksni::Tray for DiskTray {
    fn id(&self) -> String {
        "disk-timeline".into()
    }

    fn title(&self) -> String {
        "Disk Timeline".into()
    }

    fn icon_name(&self) -> String {
        // A named icon wins over the pixmap, so the name is empty until there is a warning.
        if self.low { "dialog-warning-symbolic" } else { "" }.into()
    }

    fn icon_pixmap(&self) -> Vec<Icon> {
        // The protocol wants ARGB.
        let data = LOGO.chunks_exact(4).flat_map(|p| [p[3], p[0], p[1], p[2]]).collect();
        vec![Icon { width: 64, height: 64, data }]
    }

    fn menu(&self) -> Vec<MenuItem<Self>> {
        // A single underscore would be read as a keyboard mnemonic.
        let mut items: Vec<MenuItem<Self>> =
            self.status.iter().map(|line| StandardItem { label: line.replace('_', "__"), enabled: false, ..Default::default() }.into()).collect();
        items.push(MenuItem::Separator);
        items.push(StandardItem { label: "Open Disk Timeline".into(), activate: Box::new(|t: &mut Self, _| t.open("open")), ..Default::default() }.into());
        items.push(StandardItem { label: "Check for updates".into(), activate: Box::new(|t: &mut Self, _| t.open("updates")), ..Default::default() }.into());
        items.push(StandardItem { label: "Scan now".into(), activate: Box::new(|_, _| scan_now()), ..Default::default() }.into());
        items.push(StandardItem { label: "Quit".into(), activate: Box::new(|_, _| std::process::exit(0)), ..Default::default() }.into());
        items
    }
}

pub fn run() -> Result<(), Box<dyn std::error::Error>> {
    let db_path = db::default_path();
    // Read once: after a reinstall the running binary's own path no longer resolves.
    let exe = std::env::current_exe()?;
    let (status, low) = alerts::status(&db_path);
    let tray = DiskTray { exe, status, low, window: None };
    // At login the panel may not be up yet; wait for it instead of failing.
    let handle = tray.assume_sni_available(true).spawn()?;
    loop {
        if let Err(e) = memory::history::record(&db_path) {
            eprintln!("disk-timeline: memory: {e}");
        }
        std::thread::sleep(Duration::from_secs(60));
        let (status, low) = alerts::status(&db_path);
        let alive = handle.update(|t: &mut DiskTray| {
            if let Some(window) = &mut t.window {
                if !matches!(window.try_wait(), Ok(None)) {
                    t.window = None;
                }
            }
            t.status = status;
            t.low = low;
        });
        if alive.is_none() {
            return Err("the tray service stopped".into());
        }
    }
}
