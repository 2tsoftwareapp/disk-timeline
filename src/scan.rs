//! Walks a tree and records allocated bytes per directory, the large files and the kinds of file.

use std::collections::{HashMap, HashSet};
use std::fs::{self, Metadata};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

/// Files that take at least this much are recorded one by one.
pub const FILE_FLOOR: u64 = 1 << 20;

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

pub struct File {
    /// Index into the directories.
    pub dir: usize,
    pub name: String,
    pub bytes: u64,
    /// Unix seconds.
    pub mtime: i64,
}

#[derive(Default)]
pub struct Tree {
    /// Parents always come before their children; index 0 is the root.
    pub dirs: Vec<Dir>,
    /// The files of `FILE_FLOOR` or more. A hard-linked one is listed where it is counted.
    pub files: Vec<File>,
    /// Bytes and count of every file, large or not, by extension.
    pub types: HashMap<String, (u64, u64)>,
}

impl Tree {
    fn add_file(&mut self, dir: usize, name: &str, meta: &Metadata, bytes: u64) {
        if !meta.is_file() {
            return;
        }
        let kind = extension(name);
        let known = match self.types.get_mut(&kind) {
            Some(known) => known,
            None => self.types.entry(kind).or_default(),
        };
        *known = (known.0 + bytes, known.1 + 1);
        if bytes >= FILE_FLOOR {
            self.files.push(File { dir, name: name.to_string(), bytes, mtime: meta.mtime() });
        }
    }
}

/// The lowercase extension, or nothing where the end of the name does not say what the file is,
/// such as a version number or a hash.
pub fn extension(name: &str) -> String {
    let Some((stem, end)) = name.rsplit_once('.') else { return String::new() };
    let plain = !stem.is_empty() && (1..=10).contains(&end.len()) && end.bytes().all(|b| b.is_ascii_alphanumeric());
    if plain && !end.bytes().all(|b| b.is_ascii_digit()) { end.to_ascii_lowercase() } else { String::new() }
}

/// Symlinks are not followed, other filesystems are skipped and a hardlinked file counts once.
/// The folders in `exclude` are left out as if they did not exist.
/// `progress` is told now and then how many bytes have been counted so far.
pub fn scan(root: &Path, exclude: &HashSet<PathBuf>, progress: &mut dyn FnMut(u64)) -> std::io::Result<Tree> {
    let root_meta = fs::metadata(root)?;
    fs::read_dir(root)?;
    let dev = root_meta.dev();
    let top = Dir { parent: 0, name: root.to_string_lossy().into_owned(), own: root_meta.blocks() * 512, total: 0, partial: false };
    let mut tree = Tree { dirs: vec![top], ..Tree::default() };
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
            tree.dirs[at].partial = true;
            continue;
        };
        for entry in entries {
            // `DirEntry::metadata` does not follow symlinks.
            let Ok((entry, meta)) = entry.and_then(|e| e.metadata().map(|m| (e, m))) else {
                tree.dirs[at].partial = true;
                continue;
            };
            let bytes = meta.blocks() * 512;
            if meta.is_dir() {
                let child = entry.path();
                if meta.dev() != dev || exclude.contains(&child) {
                    continue;
                }
                // Names that differ only in invalid UTF-8 share one row.
                let name = entry.file_name().to_string_lossy().into_owned();
                let next = *index.entry((at, name.clone())).or_insert_with(|| {
                    tree.dirs.push(Dir { parent: at, name, own: 0, total: 0, partial: false });
                    tree.dirs.len() - 1
                });
                tree.dirs[next].own += bytes;
                walked += bytes;
                todo.push((next, child));
            } else if meta.nlink() < 2 || links.insert((meta.dev(), meta.ino())) {
                tree.dirs[at].own += bytes;
                walked += bytes;
                tree.add_file(at, &entry.file_name().to_string_lossy(), &meta, bytes);
            }
        }
    }
    let dirs = &mut tree.dirs;
    for i in (0..dirs.len()).rev() {
        dirs[i].total += dirs[i].own;
        if i > 0 {
            let (parent, total, partial) = (dirs[i].parent, dirs[i].total, dirs[i].partial);
            dirs[parent].total += total;
            dirs[parent].partial |= partial;
        }
    }
    Ok(tree)
}

#[cfg(test)]
mod tests {
    #[test]
    fn an_extension_says_what_a_file_is() {
        let of = super::extension;
        assert_eq!([of("a.MP4"), of("x.tar.gz"), of("b.mp3")], ["mp4", "gz", "mp3"]);
        for name in ["Makefile", ".bashrc", "lib.so.6", "notes.", "a.this is no type", "a.verylongextension"] {
            assert_eq!(of(name), "", "{name}");
        }
    }
}
