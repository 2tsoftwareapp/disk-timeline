//! `disk-timeline tray`: a small resident icon that shows free space and opens the window.

use crate::theme::size;
use crate::{actions, db};
use ksni::blocking::TrayMethods;
use ksni::menu::{MenuItem, StandardItem};
use ksni::Icon;
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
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
    fn open(&mut self) {
        // One window from the tray at a time; a finished one is reaped here.
        if self.window.as_mut().is_some_and(|w| matches!(w.try_wait(), Ok(None))) {
            return;
        }
        match Command::new(&self.exe).spawn() {
            Ok(child) => self.window = Some(child),
            Err(e) => eprintln!("disk-timeline: {e}"),
        }
    }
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
        items.push(StandardItem { label: "Open Disk Timeline".into(), activate: Box::new(|t: &mut Self, _| t.open()), ..Default::default() }.into());
        items.push(StandardItem { label: "Scan now".into(), activate: Box::new(|_, _| scan_now()), ..Default::default() }.into());
        items.push(StandardItem { label: "Quit".into(), activate: Box::new(|_, _| std::process::exit(0)), ..Default::default() }.into());
        items
    }
}

/// One line per filesystem holding a watched folder, then the last scan of home.
/// Also sends the low space warning, which a daily scan alone would raise too late.
fn check(db_path: &Path) -> (Vec<String>, bool) {
    use std::os::unix::fs::MetadataExt;
    let home = db::home();
    let roots = db::roots(db_path, &home).unwrap_or_else(|_| vec![home.clone()]);
    let (mut lines, mut seen, mut low) = (Vec::new(), Vec::new(), false);
    for root in &roots {
        let Ok(device) = std::fs::metadata(root).map(|m| m.dev()) else { continue };
        if seen.contains(&device) {
            continue;
        }
        seen.push(device);
        let Ok((free, total)) = actions::disk_space(root) else { continue };
        low |= actions::nearly_full(free, total);
        lines.push(format!("{}: {} free of {}", root.display(), size(free), size(total)));
        if let Err(e) = actions::warn_if_nearly_full(db_path, root) {
            eprintln!("disk-timeline: {e}");
        }
    }
    let last = db::open(db_path).ok().and_then(|db| {
        let name = home.canonicalize().ok()?.to_string_lossy().into_owned();
        let scan = db::scans(&db, &name).ok()?.pop()?;
        Some(format!("Last scan {}: {}", scan.when, size(scan.total)))
    });
    lines.push(last.unwrap_or_else(|| "Not scanned yet".into()));
    (lines, low)
}

pub fn run() -> Result<(), Box<dyn std::error::Error>> {
    let db_path = db::default_path();
    // Read once: after a reinstall the running binary's own path no longer resolves.
    let exe = std::env::current_exe()?;
    let (status, low) = check(&db_path);
    let tray = DiskTray { exe, status, low, window: None };
    // At login the panel may not be up yet; wait for it instead of failing.
    let handle = tray.assume_sni_available(true).spawn()?;
    loop {
        std::thread::sleep(Duration::from_secs(60));
        let (status, low) = check(&db_path);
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
