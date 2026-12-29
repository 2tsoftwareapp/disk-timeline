//! The questions about files that every system answers in its own way.

use std::ffi::OsString;

#[cfg(unix)]
mod unix;
#[cfg(unix)]
pub use unix::*;
#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub use windows::*;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Dir,
    File,
    /// Links to other places, devices and the like.
    Other,
}

pub struct Entry {
    pub name: OsString,
    pub kind: Kind,
    /// What it takes on disk.
    pub bytes: u64,
    /// Unix seconds.
    pub mtime: i64,
    pub id: (u64, u64),
    /// The same file may show up under another name.
    pub linked: bool,
}

pub struct Place {
    /// What it takes on disk.
    pub bytes: u64,
    /// The disk, then the file on it.
    pub id: (u64, u64),
}

/// Unix seconds of a Windows time, which counts 100 ns steps since 1601.
#[cfg(windows)]
pub fn unix_seconds(filetime: u64) -> i64 {
    (filetime / 10_000_000) as i64 - 11_644_473_600
}
