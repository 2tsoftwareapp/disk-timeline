//! What a file takes on disk and which file it is, as Windows tells it.

use super::{Entry, Kind, Place};
use crate::windows_api;
pub use crate::windows_api::disks;
use std::ffi::OsString;
use std::fs::{File, OpenOptions};
use std::io::Result;
use std::os::windows::ffi::OsStringExt;
use std::os::windows::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

const FILE_LIST_DIRECTORY: u32 = 0x1;
const FILE_READ_ATTRIBUTES: u32 = 0x80;
/// Needed to open a folder.
const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;

const DIRECTORY: u32 = 0x10;
const REPARSE_POINT: u32 = 0x400;
/// Set in the tag of a reparse point that stands for another place: symlinks, junctions and mounted disks.
/// Files kept in the cloud are reparse points too, but without it.
const NAME_SURROGATE: u32 = 0x2000_0000;

fn open(path: &Path, access: u32) -> Result<File> {
    OpenOptions::new().access_mode(access).custom_flags(FILE_FLAG_BACKUP_SEMANTICS).open(path)
}

/// Follows symlinks.
pub fn place(path: &Path) -> Result<Place> {
    let file = open(path, FILE_READ_ATTRIBUTES)?;
    Ok(Place { bytes: windows_api::allocated(&file)?, id: windows_api::file_id(&file)? })
}

/// What is in `dir`, which is on `device`. Reads whole lists, sizes and ids included,
/// so no file has to be opened.
pub fn entries(dir: &Path, device: u64) -> Result<impl Iterator<Item = Result<Entry>>> {
    let dir = open(dir, FILE_LIST_DIRECTORY)?;
    let mut found = Vec::new();
    windows_api::list(&dir, &mut |records| parse(records, device, &mut found))?;
    Ok(found.into_iter().map(Ok))
}

/// Reads the FILE_ID_BOTH_DIR_INFO records in `bytes`.
fn parse(mut bytes: &[u8], device: u64, found: &mut Vec<Entry>) {
    loop {
        let u32_at = |at: usize| u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap());
        let u64_at = |at: usize| u64::from_le_bytes(bytes[at..at + 8].try_into().unwrap());
        let (next, attributes, tag) = (u32_at(0) as usize, u32_at(56), u32_at(64));
        let name: Vec<u16> = bytes[104..104 + u32_at(60) as usize].as_chunks::<2>().0.iter().map(|&c| u16::from_le_bytes(c)).collect();
        let name = OsString::from_wide(&name);
        if name != "." && name != ".." {
            let kind = if attributes & REPARSE_POINT != 0 && tag & NAME_SURROGATE != 0 {
                Kind::Other
            } else if attributes & DIRECTORY != 0 {
                Kind::Dir
            } else {
                Kind::File
            };
            let id = u64_at(96);
            let bytes = u64_at(48);
            found.push(Entry {
                name,
                kind,
                bytes,
                mtime: super::unix_seconds(u64_at(24)),
                id: (device, id),
                // The list does not say how many names a file has. Some disks give no ids at all,
                // and a file that takes nothing cannot be counted twice.
                linked: id != 0 && bytes > 0,
            });
        }
        if next == 0 {
            return;
        }
        bytes = &bytes[next..];
    }
}

/// Without the `\\?\` that Windows puts in front, which nobody types or wants to read.
pub fn canonical(path: &Path) -> Result<PathBuf> {
    let full = path.canonicalize()?;
    let Some(text) = full.to_str() else { return Ok(full) };
    Ok(match (text.strip_prefix(r"\\?\UNC\"), text.strip_prefix(r"\\?\")) {
        (Some(share), _) => format!(r"\\{share}").into(),
        (None, Some(plain)) if plain.as_bytes().get(1) == Some(&b':') => plain.into(),
        _ => full,
    })
}

pub fn home() -> PathBuf {
    std::env::var_os("USERPROFILE").expect("USERPROFILE is not set").into()
}

/// Where apps keep their data.
pub fn data() -> PathBuf {
    std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(|| home().join(r"AppData\Local"))
}
