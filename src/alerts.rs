//! The scheduled scan and the notifications it sends.

use crate::state::hot_item;
use crate::theme::size;
use crate::settings::Settings;
use crate::{actions, db, disk};
use rusqlite::Connection;
use std::path::{Path, PathBuf};

/// The settings, or the defaults when the file is broken, which must not cost anyone their warnings.
fn settings(db_path: &Path) -> Settings {
    Settings::load(db_path).unwrap_or_else(|e| {
        eprintln!("disk-timeline: {e}");
        Settings::default()
    })
}

/// Notifies when `root` gained as much as the settings say since about a day ago, naming where most
/// of it went, or when the disk is filling fast enough to run out within the days they give.
fn warn_if_grown(db_path: &Path, root: &Path, settings: &Settings) -> Result<(), Box<dyn std::error::Error>> {
    let db = db::open(db_path)?;
    let name = disk::canonical(root)?.to_string_lossy().into_owned();
    let scans = db::scans(&db, &name)?;
    let Some(now) = scans.last() else { return Ok(()) };
    let (device, folder) = disk::place(root)?.id;
    let (free, _) = actions::disk_space(root)?;
    if let db::Forecast::Days(days) = db::forecast(&scans, free)
        && days <= settings.full_days
    {
        let body = format!("At the current pace the disk holding {name} is full in about {days} days.");
        actions::notify_daily(db_path, &format!("soon-{device}"), "Disk filling up", &body)?;
    }
    let Some(before) = db::day_before(&scans, now.taken) else { return Ok(()) };
    let Some(body) = growth_warning(&db, &name, before, now, settings)? else { return Ok(()) };
    actions::notify_daily(db_path, &format!("grown-{device}-{folder}"), "Disk usage is growing fast", &body)?;
    Ok(())
}

/// What to say about the growth between two scans, if it is worth interrupting someone for.
fn growth_warning(db: &Connection, name: &str, before: &db::Scan, now: &db::Scan, settings: &Settings) -> rusqlite::Result<Option<String>> {
    let (old, new, _) = db::totals(db, before.id, now.id)?;
    let grown = new as i64 - old as i64;
    if grown <= 0 || (grown as u64) < settings.growth_gb << 30 {
        return Ok(None);
    }
    let mut body = format!("{name} grew {} since {}.", size(grown as u64), before.when);
    if let Some(top) = db::growth(db, before.id, now.id, grown)?.into_iter().next() {
        let at = hot_item(top).change;
        body.push_str(&format!(" Mostly in {} (+{}).", at.name, size(at.delta().max(0) as u64)));
    }
    Ok(Some(body))
}

/// One line per filesystem holding a watched folder, then the last scan of home.
/// Also sends the low space warning, which a daily scan alone would raise too late.
pub(crate) fn status(db_path: &Path) -> (Vec<String>, bool) {
    let home = disk::home();
    let roots = db::roots(db_path, &home).unwrap_or_else(|_| vec![home.clone()]);
    let settings = settings(db_path);
    let (mut lines, mut seen, mut low) = (Vec::new(), Vec::new(), false);
    for root in &roots {
        let Ok((device, _)) = disk::place(root).map(|p| p.id) else { continue };
        if seen.contains(&device) {
            continue;
        }
        seen.push(device);
        let Ok((free, total)) = actions::disk_space(root) else { continue };
        low |= settings.nearly_full(free, total);
        lines.push(format!("{}: {} free of {}", root.display(), size(free), size(total)));
        if let Err(e) = actions::warn_if_nearly_full(db_path, root, &settings) {
            eprintln!("disk-timeline: {e}");
        }
    }
    let last = db::open(db_path).ok().and_then(|db| {
        let name = disk::canonical(&home).ok()?.to_string_lossy().into_owned();
        let scan = db::scans(&db, &name).ok()?.pop()?;
        Some(format!("Last scan {}: {}", scan.when, size(scan.total)))
    });
    lines.push(last.unwrap_or_else(|| "Not scanned yet".into()));
    (lines, low)
}

/// A scheduled scan runs once the last one is this old. A little under a day, so it does not drift later.
const DUE: i64 = 23 * 3600;

/// True when `root` has no scan from the last `DUE` seconds. A history that cannot be read is left to the scan to report.
fn due(db_path: &Path, root: &Path, now: i64) -> bool {
    let last = db::open(db_path).ok().and_then(|db| {
        let name = disk::canonical(root).ok()?.to_string_lossy().into_owned();
        Some(db::scans(&db, &name).ok()?.pop()?.taken)
    });
    last.is_none_or(|taken| now - taken >= DUE)
}

/// Scans the watched folders that have not been scanned for about a day. For schedulers that ask more often than that.
/// True when a scan failed.
pub(crate) fn scan_due() -> bool {
    let (db_path, home) = (db::default_path(), disk::home());
    let roots = match db::roots(&db_path, &home) {
        Ok(roots) => roots,
        Err(e) => {
            eprintln!("disk-timeline: roots: {e}");
            return true;
        }
    };
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64);
    let roots: Vec<PathBuf> = roots.into_iter().filter(|r| due(&db_path, r, now)).collect();
    if roots.is_empty() {
        return false;
    }
    // Scanning only what is visible would record the hidden folders as deleted.
    if actions::all_hidden(&actions::protected(&home)) {
        let body = "The daily scan was skipped. Open Disk Timeline to allow Full Disk Access.";
        eprintln!("disk-timeline: no disk access, scan skipped");
        if let Err(e) = actions::notify_daily(&db_path, "access", "Disk Timeline can't see your disk", body) {
            eprintln!("disk-timeline: {e}");
        }
        return true;
    }
    scan_roots(&db_path, roots)
}

/// Records one scan of `dir`, or of every watched folder, and warns about what it finds.
/// True when a scan failed.
pub(crate) fn scan(dir: Option<&String>) -> bool {
    let db_path = db::default_path();
    let roots = match dir {
        Some(dir) => vec![PathBuf::from(dir)],
        None => match db::roots(&db_path, &disk::home()) {
            Ok(roots) => roots,
            Err(e) => {
                eprintln!("disk-timeline: roots: {e}");
                return true;
            }
        },
    };
    scan_roots(&db_path, roots)
}

fn scan_roots(db_path: &Path, roots: Vec<PathBuf>) -> bool {
    // One folder failing, say an unmounted disk, must not cost the others their scan.
    let mut failed = false;
    let settings = settings(db_path);
    for root in roots {
        if let Err(e) = db::record(db_path, &root, &mut |_| {}) {
            eprintln!("disk-timeline: {}: {e}", root.display());
            failed = true;
            continue;
        }
        // The scan is stored either way, so a failed warning is only reported.
        if let Err(e) = warn_if_grown(db_path, &root, &settings) {
            eprintln!("disk-timeline: {e}");
        }
        if let Err(e) = actions::warn_if_nearly_full(db_path, &root, &settings) {
            eprintln!("disk-timeline: {e}");
        }
    }
    if let Err(e) = crate::reviewing::after_daily_scan(db_path) {
        eprintln!("disk-timeline: {e}");
    }
    failed
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scan::{Dir, Tree};

    #[test]
    fn a_lower_threshold_warns_once() {
        let t = db::tests::Temp::new("threshold");
        let db_path = t.0.join("data/db.sqlite");
        let mut db = db::open(&db_path).unwrap();
        for (day, gb) in [(20_000, 10), (20_001, 13)] {
            let top = Dir { parent: 0, name: "/r".into(), own: gb << 30, total: gb << 30, partial: false };
            db::save(&mut db, &Tree { dirs: vec![top], ..Tree::default() }, day * 86400, &[]).unwrap();
        }
        let scans = db::scans(&db, "/r").unwrap();
        let warn = |s: &Settings| growth_warning(&db, "/r", &scans[0], &scans[1], s).unwrap();
        assert_eq!(warn(&Settings::default()), None, "3 GB is under the default");
        let body = warn(&Settings { growth_gb: 2, ..Settings::default() }).unwrap();
        assert!(body.contains("grew 3.0 GB"), "{body}");
        let mut sent = 0;
        for _ in 0..2 {
            actions::once_a_day(&db_path, "grown", || {
                sent += 1;
                Ok(())
            }).unwrap();
        }
        assert_eq!(sent, 1);
    }

    #[test]
    fn a_scan_is_due_after_about_a_day() {
        let dir = std::env::temp_dir().join(format!("disk-timeline-{}-due", std::process::id()));
        std::fs::create_dir_all(dir.join("root")).unwrap();
        let (root, db_path) = (dir.join("root"), dir.join("data/db.sqlite"));
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() as i64;
        let never = due(&db_path, &root, now);
        db::record(&db_path, &root, &mut |_| {}).unwrap();
        let (fresh, old) = (due(&db_path, &root, now + 3600), due(&db_path, &root, now + DUE + 60));
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(never);
        assert!(!fresh);
        assert!(old);
    }
}
