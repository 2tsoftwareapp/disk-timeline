//! Walks a tree and records allocated bytes per directory.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

pub struct Dir {
    /// Index into the result; the root points at itself.
    pub parent: usize,
    pub name: String,
    /// Bytes of the directory entry and the files directly in it.
    pub own: u64,
    /// `own` plus every descendant.
    pub total: u64,
    /// Something below could not be read, so `total` is a lower bound.
    pub partial: bool,
}

/// Parents always come before their children; index 0 is `root`.
/// Symlinks are not followed, other filesystems are skipped and a hardlinked file counts once.
/// `progress` is told now and then how many bytes have been counted so far.
pub fn scan(root: &Path, exclude: &Path, progress: &mut dyn FnMut(u64)) -> std::io::Result<Vec<Dir>> {
    let root_meta = fs::metadata(root)?;
    fs::read_dir(root)?;
    let dev = root_meta.dev();
    let mut dirs = vec![Dir { parent: 0, name: root.to_string_lossy().into_owned(), own: root_meta.blocks() * 512, total: 0, partial: false }];
    let mut index: HashMap<(usize, String), usize> = HashMap::new();
    let mut links = HashSet::new();
    let mut todo: Vec<(usize, PathBuf)> = vec![(0, root.to_path_buf())];
    let (mut walked, mut visited) = (0u64, 0u32);
    while let Some((at, path)) = todo.pop() {
        visited += 1;
        if visited % 1000 == 0 {
            progress(walked);
        }
        let Ok(entries) = fs::read_dir(&path) else {
            dirs[at].partial = true;
            continue;
        };
        for entry in entries {
            // `DirEntry::metadata` does not follow symlinks.
            let Ok((entry, meta)) = entry.and_then(|e| e.metadata().map(|m| (e, m))) else {
                dirs[at].partial = true;
                continue;
            };
            let bytes = meta.blocks() * 512;
            if meta.is_dir() {
                let child = entry.path();
                if meta.dev() != dev || child == exclude {
                    continue;
                }
                // Names that differ only in invalid UTF-8 share one row.
                let name = entry.file_name().to_string_lossy().into_owned();
                let next = *index.entry((at, name.clone())).or_insert_with(|| {
                    dirs.push(Dir { parent: at, name, own: 0, total: 0, partial: false });
                    dirs.len() - 1
                });
                dirs[next].own += bytes;
                walked += bytes;
                todo.push((next, child));
            } else if meta.nlink() < 2 || links.insert((meta.dev(), meta.ino())) {
                dirs[at].own += bytes;
                walked += bytes;
            }
        }
    }
    for i in (0..dirs.len()).rev() {
        dirs[i].total += dirs[i].own;
        if i > 0 {
            let (parent, total, partial) = (dirs[i].parent, dirs[i].total, dirs[i].partial);
            dirs[parent].total += total;
            dirs[parent].partial |= partial;
        }
    }
    Ok(dirs)
}
