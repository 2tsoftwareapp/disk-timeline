//! The scheduled scan and the notifications it sends.

use crate::state::hot_item;
use crate::theme::size;
use crate::{actions, db};
use std::os::unix::fs::MetadataExt;
use std::path::PathBuf;

/// Growth in a day that is worth interrupting someone for.
const ALERT: i64 = 5 << 30;

/// Warns when the history says the disk holding `root` fills up within this many days.
const FULL_SOON: u64 = 7;

/// Notifies when `root` gained `ALERT` or more since about a day ago, naming where most of it went,
/// or when the disk is filling fast enough to run out within `FULL_SOON` days.
fn warn_if_grown(db_path: &std::path::Path, root: &std::path::Path) -> Result<(), Box<dyn std::error::Error>> {
    let db = db::open(db_path)?;
    let name = root.canonicalize()?.to_string_lossy().into_owned();
    let scans = db::scans(&db, &name)?;
    let Some(now) = scans.last() else { return Ok(()) };
    let meta = std::fs::metadata(root)?;
    let (free, _) = actions::disk_space(root)?;
    if let db::Forecast::Days(days) = db::forecast(&scans, free) {
        if days <= FULL_SOON {
            let body = format!("At the current pace the disk holding {name} is full in about {days} days.");
            actions::notify_daily(db_path, &format!("soon-{}", meta.dev()), "Disk filling up", &body)?;
        }
    }
    let Some(before) = db::day_before(&scans, now.taken) else { return Ok(()) };
    let grown = now.total as i64 - before.total as i64;
    if grown < ALERT {
        return Ok(());
    }
    let mut body = format!("{name} grew {} since {}.", size(grown as u64), before.when);
    if let Some(top) = db::growth(&db, before.id, now.id, grown)?.into_iter().next() {
        let at = hot_item(top).change;
        body.push_str(&format!(" Mostly in {} (+{}).", at.name, size(at.delta().max(0) as u64)));
    }
    actions::notify_daily(db_path, &format!("grown-{}-{}", meta.dev(), meta.ino()), "Disk usage is growing fast", &body)?;
    Ok(())
}

/// Records one scan of `dir`, or of every watched folder, and warns about what it finds.
/// True when a scan failed.
pub(crate) fn scan(dir: Option<&String>) -> bool {
    let db_path = db::default_path();
    let roots = match dir {
        Some(dir) => vec![PathBuf::from(dir)],
        None => match db::roots(&db_path, &db::home()) {
            Ok(roots) => roots,
            Err(e) => {
                eprintln!("disk-timeline: roots: {e}");
                return true;
            }
        },
    };
    // One folder failing, say an unmounted disk, must not cost the others their scan.
    let mut failed = false;
    for root in roots {
        if let Err(e) = db::record(&db_path, &root, &mut |_| {}) {
            eprintln!("disk-timeline: {}: {e}", root.display());
            failed = true;
            continue;
        }
        // The scan is stored either way, so a failed warning is only reported.
        if let Err(e) = warn_if_grown(&db_path, &root) {
            eprintln!("disk-timeline: {e}");
        }
        if let Err(e) = actions::warn_if_nearly_full(&db_path, &root) {
            eprintln!("disk-timeline: {e}");
        }
    }
    failed
}
