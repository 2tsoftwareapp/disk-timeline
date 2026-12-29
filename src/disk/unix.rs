//! What a file takes on disk and which file it is, as Unix tells it.

use super::{Entry, Kind, Place};
use std::io::Result;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

/// Follows symlinks.
pub fn place(path: &Path) -> Result<Place> {
    let meta = std::fs::metadata(path)?;
    Ok(Place { bytes: meta.blocks() * 512, id: (meta.dev(), meta.ino()) })
}

/// What is in `dir`. Only Windows needs to be told the `_device` it is on.
pub fn entries(dir: &Path, _device: u64) -> Result<impl Iterator<Item = Result<Entry>>> {
    let entries = std::fs::read_dir(dir)?;
    Ok(entries.map(|entry| {
        let entry = entry?;
        // Does not follow symlinks.
        let meta = entry.metadata()?;
        let kind = if meta.is_dir() { Kind::Dir } else if meta.is_file() { Kind::File } else { Kind::Other };
        Ok(Entry {
            name: entry.file_name(),
            kind,
            bytes: meta.blocks() * 512,
            mtime: meta.mtime(),
            id: (meta.dev(), meta.ino()),
            linked: meta.nlink() > 1,
        })
    }))
}

pub fn canonical(path: &Path) -> Result<PathBuf> {
    path.canonicalize()
}

/// The one tree that holds every disk.
pub fn disks() -> Vec<PathBuf> {
    vec!["/".into()]
}

pub fn home() -> PathBuf {
    std::env::var_os("HOME").expect("HOME is not set").into()
}

/// Where apps keep their data.
pub fn data() -> PathBuf {
    std::env::var_os("XDG_DATA_HOME").map(PathBuf::from).unwrap_or_else(|| home().join(".local/share"))
}
