//! The desktop tools the app hands work to.

use crate::disk;
use crate::settings::Settings;
use std::path::{Path, PathBuf};
use std::time::Duration;

pub use crate::desktop::{ask_disk_access, disk_access_blocked, disk_space, empty_trash, notify, open, trash, trash_items};

/// Names of the folders in `dir`, in alphabetical order. Links are left out, as scans do not follow them.
pub fn subfolders(dir: &Path) -> Result<Vec<String>, String> {
    let entries = std::fs::read_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let mut names: Vec<String> = entries
        .filter_map(Result::ok)
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
        // A name that is not text could not be saved in the list of watched folders.
        .filter_map(|entry| entry.file_name().into_string().ok())
        .collect();
    names.sort_by_cached_key(|name| name.to_lowercase());
    Ok(names)
}

/// Sends a notification unless one with the same `key` went out in the last 20 hours, the window
/// `db::day_before` compares over. The stamp sits next to the database, so the tray and the scheduled scan share it.
pub fn notify_daily(db_path: &Path, key: &str, title: &str, body: &str) -> Result<(), String> {
    once_a_day(db_path, key, || notify(title, body))
}

pub fn once_a_day(db_path: &Path, key: &str, send: impl FnOnce() -> Result<(), String>) -> Result<(), String> {
    let stamp = db_path.with_file_name(format!("alert-{key}"));
    let age = std::fs::metadata(&stamp).and_then(|m| m.modified()).ok().and_then(|at| at.elapsed().ok());
    if age.is_some_and(|age| age < Duration::from_secs(20 * 3600)) {
        return Ok(());
    }
    send()?;
    std::fs::write(&stamp, "").map_err(|e| format!("{}: {e}", stamp.display()))
}

/// Sends a desktop notification when the filesystem holding `path` has less free than the settings ask for.
pub fn warn_if_nearly_full(db_path: &Path, path: &Path, settings: &Settings) -> Result<(), String> {
    let (free, size) = disk_space(path)?;
    if settings.nearly_full(free, size) {
        let (device, _) = disk::place(path).map_err(|e| format!("{}: {e}", path.display()))?.id;
        let body = format!("{}: {} GB free. Open Disk Timeline to see which folders are growing.", path.display(), free >> 30);
        notify_daily(db_path, &format!("full-{device}"), "Disk almost full", &body)?;
    }
    Ok(())
}

/// What the system calls the place deleted things go to, inside a sentence and at its start.
pub const BIN: &str = if cfg!(windows) { "Recycle Bin" } else { "trash" };
pub const BIN_TITLE: &str = if cfg!(windows) { "Recycle Bin" } else { "Trash" };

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
