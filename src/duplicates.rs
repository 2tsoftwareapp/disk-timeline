//! Finds files with the same content. Reads file contents, so it only runs when asked for.

use crate::disk;
use crate::scan::FILE_FLOOR;
use std::collections::{BTreeMap, HashSet};
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Instant, SystemTime};

const HEAD: usize = 64 << 10;
const CHUNK: usize = 1 << 20;

#[derive(Clone, Debug)]
pub struct Copies {
    /// What one of them takes on disk.
    pub bytes: u64,
    pub paths: Vec<PathBuf>,
    /// Length and modification time of each path when it was read.
    stamps: Vec<Stamp>,
}

type Stamp = (u64, Option<SystemTime>);

fn stamp(path: &Path) -> Option<Stamp> {
    let meta = std::fs::symlink_metadata(path).ok().filter(|m| m.is_file())?;
    Some((meta.len(), meta.modified().ok()))
}

impl Copies {
    /// What deleting all but one gives back.
    pub fn spare(&self) -> u64 {
        self.bytes * (self.paths.len() as u64).saturating_sub(1)
    }

    /// Whether `victim` can go: it and at least one other path not `gone` are still as they were read.
    /// Looks at metadata only, so it is quick enough to ask on a button press.
    pub fn can_drop(&self, victim: &Path, gone: impl Fn(&Path) -> bool) -> bool {
        let unchanged = |i: usize| stamp(&self.paths[i]) == Some(self.stamps[i]);
        let Some(at) = self.paths.iter().position(|p| p == victim) else { return false };
        unchanged(at) && (0..self.paths.len()).any(|i| i != at && !gone(&self.paths[i]) && unchanged(i))
    }
}

struct Candidate {
    path: PathBuf,
    len: u64,
    bytes: u64,
    modified: Option<SystemTime>,
}

/// Reads up to `CHUNK` bytes, then rests as long as that took, so the disk stays free for others.
fn read(file: &mut File, buffer: &mut Vec<u8>, limit: usize) -> std::io::Result<()> {
    let started = Instant::now();
    buffer.clear();
    file.take(limit as u64).read_to_end(buffer)?;
    std::thread::sleep(started.elapsed());
    Ok(())
}

fn head(path: &Path) -> std::io::Result<Vec<u8>> {
    let mut start = Vec::with_capacity(HEAD);
    read(&mut File::open(path)?, &mut start, HEAD)?;
    Ok(start)
}

/// Compares byte by byte. None when stopped.
fn same(a: &Path, b: &Path, stop: &AtomicBool) -> std::io::Result<Option<bool>> {
    let (mut a, mut b) = (File::open(a)?, File::open(b)?);
    let (mut x, mut y) = (Vec::with_capacity(CHUNK), Vec::with_capacity(CHUNK));
    loop {
        if stop.load(Ordering::Relaxed) {
            return Ok(None);
        }
        read(&mut a, &mut x, CHUNK)?;
        read(&mut b, &mut y, CHUNK)?;
        if x != y {
            return Ok(Some(false));
        }
        if x.is_empty() {
            return Ok(Some(true));
        }
    }
}

/// Groups of equal files among `paths`, the ones that give back most first. None when stopped.
/// Files that cannot be read are left out. `progress` is told how many bytes are settled, of how many.
pub fn find(paths: Vec<PathBuf>, stop: &AtomicBool, progress: &mut dyn FnMut(u64, u64)) -> Option<Vec<Copies>> {
    let mut seen = HashSet::new();
    let mut by_size: BTreeMap<u64, Vec<Candidate>> = BTreeMap::new();
    for path in paths {
        let Ok(meta) = std::fs::symlink_metadata(&path) else { continue };
        if !meta.is_file() {
            continue;
        }
        let Ok(place) = disk::place(&path) else { continue };
        let bytes = place.bytes;
        // A file that lives in the cloud has no blocks here, and reading it would download it.
        if bytes >= FILE_FLOOR && seen.insert(place.id) {
            by_size.entry(meta.len()).or_default().push(Candidate { path, len: meta.len(), bytes, modified: meta.modified().ok() });
        }
    }
    by_size.retain(|_, files| files.len() > 1);
    let total: u64 = by_size.values().flatten().map(|c| c.len).sum();
    let mut done = 0;
    let mut found = Vec::new();
    for files in by_size.into_values() {
        // Files whose first bytes differ need no further reading.
        let mut by_head: BTreeMap<Vec<u8>, Vec<Candidate>> = BTreeMap::new();
        for file in files {
            if stop.load(Ordering::Relaxed) {
                return None;
            }
            match head(&file.path) {
                Ok(start) => by_head.entry(start).or_default().push(file),
                Err(_) => done += file.len,
            }
        }
        for files in by_head.into_values() {
            let mut groups: Vec<Vec<Candidate>> = Vec::new();
            'file: for file in files {
                done += file.len;
                for group in &mut groups {
                    match same(&group[0].path, &file.path, stop) {
                        Ok(None) => return None,
                        Ok(Some(true)) => {
                            group.push(file);
                            progress(done, total);
                            continue 'file;
                        }
                        Ok(Some(false)) => {}
                        Err(_) => continue 'file,
                    }
                }
                groups.push(vec![file]);
                progress(done, total);
            }
            found.extend(groups.into_iter().filter(|g| g.len() > 1).map(|g| Copies {
                bytes: g.iter().map(|c| c.bytes).min().unwrap_or(0),
                stamps: g.iter().map(|c| (c.len, c.modified)).collect(),
                paths: g.into_iter().map(|c| c.path).collect(),
            }));
        }
    }
    found.sort_by_key(|c| std::cmp::Reverse(c.spare()));
    Some(found)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_copy_goes_only_while_another_is_unchanged() {
        let dir = std::env::temp_dir().join(format!("disk-timeline-{}-spare", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let paths = [dir.join("a"), dir.join("b")];
        for path in &paths {
            std::fs::write(path, vec![7u8; 1 << 20]).unwrap();
        }
        let stop = AtomicBool::new(false);
        let found = find(paths.to_vec(), &stop, &mut |_, _| {}).unwrap();
        assert!(found[0].can_drop(&paths[0], |_| false));
        assert!(!found[0].can_drop(&paths[0], |p| p == paths[1]), "the other one is in the trash");
        std::fs::write(&paths[1], b"changed").unwrap();
        assert!(!found[0].can_drop(&paths[0], |_| false));
        std::fs::remove_file(&paths[1]).unwrap();
        assert!(!found[0].can_drop(&paths[0], |_| false));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn only_equal_contents_are_grouped() {
        let dir = std::env::temp_dir().join(format!("disk-timeline-{}-copies", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let write = |name: &str, change: Option<usize>| {
            let mut data = vec![7u8; 3 << 20];
            if let Some(at) = change {
                data[at] = 8;
            }
            std::fs::write(dir.join(name), data).unwrap();
            dir.join(name)
        };
        // One differs in its first bytes, one only in its last.
        let mut paths = vec![write("a", None), write("b", None), write("start", Some(0)), write("end", Some((3 << 20) - 1))];
        std::fs::hard_link(dir.join("a"), dir.join("a-link")).unwrap();
        paths.extend([dir.join("a-link"), dir.join("missing")]);
        let mut last = (0, 0);
        let found = find(paths.clone(), &AtomicBool::new(false), &mut |done, total| last = (done, total)).unwrap();
        let stopped = find(paths, &AtomicBool::new(true), &mut |_, _| {});
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].paths, [dir.join("a"), dir.join("b")]);
        assert_eq!(found[0].spare(), found[0].bytes);
        assert_eq!(last.0, last.1, "ends at all of it");
        assert!(stopped.is_none());
    }
}
