//! The desktop tools the app hands work to.

use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

pub use crate::desktop::{ask_disk_access, disk_access_blocked, disk_space, empty_trash, notify, open, pick_folder, trash, trash_items};

pub fn nearly_full(free: u64, size: u64) -> bool {
    free.saturating_mul(10) < size
}

/// Sends a notification unless one with the same `key` went out in the last 20 hours, the window
/// `db::day_before` compares over. The stamp sits next to the database, so the tray and the scheduled scan share it.
pub fn notify_daily(db_path: &Path, key: &str, title: &str, body: &str) -> Result<(), String> {
    let stamp = db_path.with_file_name(format!("alert-{key}"));
    let age = std::fs::metadata(&stamp).and_then(|m| m.modified()).ok().and_then(|at| at.elapsed().ok());
    if age.is_some_and(|age| age < Duration::from_secs(20 * 3600)) {
        return Ok(());
    }
    notify(title, body)?;
    std::fs::write(&stamp, "").map_err(|e| format!("{}: {e}", stamp.display()))
}

/// Sends a desktop notification when the filesystem holding `path` has under 10% free.
pub fn warn_if_nearly_full(db_path: &Path, path: &Path) -> Result<(), String> {
    let (free, size) = disk_space(path)?;
    if nearly_full(free, size) {
        let device = std::fs::metadata(path).map_err(|e| format!("{}: {e}", path.display()))?.dev();
        let body = format!("{}: {} GB free. Open Disk Timeline to see which folders are growing.", path.display(), free >> 30);
        notify_daily(db_path, &format!("full-{device}"), "Disk almost full", &body)?;
    }
    Ok(())
}

pub struct TrashItem {
    pub uri: String,
    /// Where it was before it was trashed.
    pub from: PathBuf,
    /// None when the trashed copy could not be measured.
    pub bytes: Option<u64>,
}

/// A folder that a tool can make again: a tagged cache, or a build directory beside its manifest.
pub fn rebuildable(path: &Path) -> bool {
    let beside = |name: &str, manifest: &str| {
        path.file_name().is_some_and(|n| n == name) && path.with_file_name(manifest).is_file()
    };
    path.join("CACHEDIR.TAG").is_file() || beside("node_modules", "package.json") || beside("target", "Cargo.toml")
}

#[cfg(test)]
mod tests {
    #[test]
    fn warns_under_a_tenth_free() {
        assert!(super::nearly_full(9, 100));
        assert!(!super::nearly_full(10, 100));
    }
}
