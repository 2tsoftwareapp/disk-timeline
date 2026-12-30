//! Folders that scans leave out or could not read, and what that means for comparing two scans.

use crate::db::SMALL;
use rusqlite::{Connection, OptionalExtension, Result, params};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

/// The ignored folders, kept one per line beside the database.
pub fn ignored(db_path: &Path) -> std::io::Result<Vec<PathBuf>> {
    match std::fs::read_to_string(db_path.with_file_name("ignore")) {
        Ok(list) => Ok(list.lines().filter(|l| !l.is_empty()).map(PathBuf::from).collect()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(e) => Err(e),
    }
}

pub fn save_ignored(db_path: &Path, folders: &[PathBuf]) -> std::io::Result<()> {
    if let Some(dir) = db_path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let list: String = folders.iter().map(|f| format!("{}\n", f.display())).collect();
    std::fs::write(db_path.with_file_name("ignore"), list)
}

/// The rules a scan of `root` goes by: only the ones inside it, sorted.
pub fn inside(root: &Path, ignored: &[PathBuf]) -> Vec<PathBuf> {
    let mut rules: Vec<PathBuf> = ignored.iter().filter(|p| p.starts_with(root) && *p != root).cloned().collect();
    rules.sort();
    rules.dedup();
    rules
}

/// The rules of a scan, as `save` stored them.
fn used(db: &Connection, scan: i64) -> Result<(String, Vec<PathBuf>)> {
    db.query_row("SELECT root, IFNULL(ignored, '') FROM scans WHERE id = ?1", [scan], |r| {
        Ok((r.get(0)?, r.get::<_, String>(1)?.lines().map(PathBuf::from).collect()))
    })
}

/// The folders a scan could not look into, such as protected ones before it was given access.
/// They stand in the database with next to nothing, which is not their size. One that could be
/// listed, and only failed on a file that vanished meanwhile, is worth comparing.
fn unread(db: &Connection, scan: i64) -> Result<HashSet<i64>> {
    db.prepare_cached("SELECT dir FROM sizes WHERE scan = ?1 AND partial AND own = total AND total < ?2")?
        .query_map([scan, SMALL], |r| r.get(0))?
        .collect()
}

/// The directories from the root down to `dir`.
fn way(db: &Connection, dir: i64) -> Result<Vec<i64>> {
    let mut above = db.prepare_cached("SELECT parent FROM dirs WHERE id = ?1")?;
    let (mut ids, mut at) = (Vec::new(), dir);
    while at != 0 {
        ids.push(at);
        at = above.query_row([at], |r| r.get(0))?;
    }
    ids.reverse();
    Ok(ids)
}

/// Without the directories that sit inside another one of them.
fn outermost(ways: &[Vec<i64>]) -> Vec<&Vec<i64>> {
    let ends: HashSet<i64> = ways.iter().filter_map(|w| w.last().copied()).collect();
    ways.iter().filter(|w| w.split_last().is_some_and(|(_, above)| !above.iter().any(|id| ends.contains(id)))).collect()
}

/// What a scan has no size for: the folders its rules left out and the ones it could not read.
fn missing(db: &Connection, scan: i64) -> Result<(HashSet<i64>, HashSet<i64>)> {
    let (root, rules) = used(db, scan)?;
    let mut ruled = HashSet::new();
    for path in rules {
        ruled.extend(dirs_to(db, &root, &path)?.and_then(|ids| ids.last().copied()));
    }
    Ok((ruled, unread(db, scan)?))
}

/// The directories from the root down to `path`. None if no kept scan has seen it.
fn dirs_to(db: &Connection, root: &str, path: &Path) -> Result<Option<Vec<i64>>> {
    let Ok(below) = path.strip_prefix(root) else { return Ok(None) };
    let names = std::iter::once(root.to_string()).chain(below.iter().map(|n| n.to_string_lossy().into_owned()));
    let mut find = db.prepare("SELECT id FROM dirs WHERE parent = ?1 AND name = ?2")?;
    let mut ids = Vec::new();
    for name in names {
        let parent = ids.last().copied().unwrap_or(0);
        match find.query_row(params![parent, name], |r| r.get(0)).optional()? {
            Some(id) => ids.push(id),
            None => return Ok(None),
        }
    }
    Ok(Some(ids))
}

pub fn total(db: &Connection, scan: i64, dir: i64) -> Result<Option<i64>> {
    db.query_row("SELECT total FROM sizes WHERE scan = ?1 AND dir = ?2", [scan, dir], |r| r.get(0)).optional()
}

/// What only one of two scans measured, because the rules or the access changed in between. Taken out
/// of both sides, so that ignoring a folder does not look like freeing it, nor opening one like filling it.
#[derive(Default)]
pub struct LeftOut {
    pub dirs: HashSet<i64>,
    /// Bytes to take off the older and the newer side of every directory above.
    pub off: HashMap<i64, (i64, i64)>,
}

impl LeftOut {
    pub fn between(db: &Connection, old: i64, new: i64) -> Result<LeftOut> {
        let sides = [(old, missing(db, old)?), (new, missing(db, new)?)];
        let mut ways = Vec::new();
        for ((_, (ruled, unread)), (other, theirs)) in [(&sides[0], &sides[1]), (&sides[1], &sides[0])] {
            for &dir in ruled.union(unread) {
                // A folder that came or went in between is a change like any other, even if it could not be read.
                let compared = ruled.contains(&dir) || total(db, *other, dir)?.is_some();
                if compared && !theirs.0.contains(&dir) && !theirs.1.contains(&dir) {
                    ways.push(way(db, dir)?);
                }
            }
        }
        let mut left = LeftOut::default();
        for ids in outermost(&ways) {
            let Some((&dir, above)) = ids.split_last() else { continue };
            let gone = (total(db, old, dir)?.unwrap_or(0), total(db, new, dir)?.unwrap_or(0));
            left.dirs.insert(dir);
            for id in above {
                let off = left.off.entry(*id).or_default();
                *off = (off.0 + gone.0, off.1 + gone.1);
            }
        }
        Ok(left)
    }

    pub fn is_empty(&self) -> bool {
        self.dirs.is_empty()
    }

    /// The two sizes of `dir` without what is left out.
    pub fn trim(&self, dir: i64, old: i64, new: i64) -> (i64, i64) {
        let off = self.off.get(&dir).copied().unwrap_or_default();
        ((old - off.0).max(0), (new - off.1).max(0))
    }

    /// True for a left out directory and everything below it.
    pub fn covers(&self, db: &Connection, dir: i64) -> Result<bool> {
        if self.is_empty() {
            return Ok(false);
        }
        let mut above = db.prepare_cached("SELECT parent FROM dirs WHERE id = ?1")?;
        let mut at = dir;
        while at != 0 {
            if self.dirs.contains(&at) {
                return Ok(true);
            }
            at = above.query_row([at], |r| r.get(0))?;
        }
        Ok(false)
    }
}

/// The size of `dir` in each of `scans` (oldest first), counting only folders that all of them measured.
/// None where the size is not known: the scan left the folder out or could not read it, or is too old
/// to still list small ones.
pub fn history(db: &Connection, dir: i64, scans: &[crate::db::Scan]) -> Result<Vec<Option<u64>>> {
    let mut gaps: Vec<HashSet<i64>> = Vec::with_capacity(scans.len());
    for scan in scans {
        let (ruled, unread) = missing(db, scan.id)?;
        gaps.push(&ruled | &unread);
    }
    let all: HashSet<i64> = gaps.iter().flatten().copied().collect();
    let mut below = all.into_iter().map(|id| way(db, id)).collect::<Result<Vec<_>>>()?;
    below.retain(|ids| ids.contains(&dir) && ids.last() != Some(&dir));
    let inside: Vec<i64> = outermost(&below).into_iter().filter_map(|ids| ids.last().copied()).collect();
    let around = way(db, dir)?;
    let latest = scans.last().map_or(0, |s| s.taken);
    let mut sizes = Vec::with_capacity(scans.len());
    for (scan, gaps) in scans.iter().zip(&gaps) {
        if around.iter().any(|id| gaps.contains(id)) {
            sizes.push(None);
            continue;
        }
        let Some(mut bytes) = total(db, scan.id, dir)? else {
            sizes.push((scan.taken >= latest - 30 * 86400).then_some(0));
            continue;
        };
        for id in &inside {
            bytes -= total(db, scan.id, *id)?.unwrap_or(0);
        }
        sizes.push(Some(bytes.max(0) as u64));
    }
    Ok(sizes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::tests::{Temp, file};
    use crate::db::{self, record};
    use crate::files;

    #[test]
    fn ignoring_a_folder_is_neither_growth_nor_loss() {
        let t = Temp::new("ignore");
        let (root, db_path) = (t.0.join("root"), t.0.join("data/db.sqlite"));
        let scan = |rules: &[&str]| {
            save_ignored(&db_path, &rules.iter().map(|r| root.join(r)).collect::<Vec<_>>()).unwrap();
            record(&db_path, &root, &mut |_| {}).unwrap();
        };
        file(&root.join("work/cache/big"), 30 << 20);
        file(&root.join("work/keep"), 2 << 20);
        file(&root.join("other/keep"), 2 << 20);
        scan(&[]);
        file(&root.join("work/more"), 12 << 20);
        scan(&["work/cache"]);
        scan(&["work/cache"]);
        scan(&[]);

        let db = db::open(&db_path).unwrap();
        let name = root.to_str().unwrap();
        let scans = db::scans(&db, name).unwrap();
        let ids: Vec<i64> = scans.iter().map(|s| s.id).collect();
        assert!(scans[1].total < scans[0].total, "the folder was not scanned");
        let top = db::root_dir(&db, name).unwrap().unwrap();
        // Adding the rule, then removing it.
        for (old, new, grew, apart) in [(0, 1, 12, true), (1, 2, 0, false), (2, 3, 0, true), (0, 3, 12, false)] {
            let (old, new) = (ids[old], ids[new]);
            let (a, b, left) = db::totals(&db, old, new).unwrap();
            assert_eq!(((b as i64 - a as i64) >> 20, left), (grew, apart));
            let rows = db::changes(&db, top, old, new).unwrap();
            let delta = |name: &str| rows.iter().find(|r| r.name == name).unwrap().delta() >> 20;
            assert_eq!((delta("work"), delta("other")), (grew, 0));
            let hot = db::growth(&db, old, new, grew << 20).unwrap();
            assert_eq!(hot.iter().map(|h| h.chain.last().unwrap().1.as_str()).collect::<Vec<_>>(), if grew > 0 { vec!["work"] } else { vec![] });
            assert_eq!(files::grown(&db, old, new).unwrap().len(), usize::from(grew > 0));
        }
        let work = db::changes(&db, top, ids[0], ids[3]).unwrap().into_iter().find(|r| r.name == "work").unwrap().dir.unwrap();
        let cache = db::changes(&db, work, ids[0], ids[3]).unwrap().into_iter().find(|r| r.name == "cache").unwrap().dir.unwrap();
        let mb = |dir| history(&db, dir, &scans).unwrap().iter().map(|b| b.map(|b| b >> 20)).collect::<Vec<_>>();
        assert_eq!(mb(work), [Some(2), Some(14), Some(14), Some(14)]);
        assert_eq!(mb(cache), [Some(30), None, None, Some(30)]);
    }

    /// Someone scans first and gives the app access to protected folders afterwards.
    #[cfg(unix)]
    #[test]
    fn a_folder_that_could_not_be_read_is_neither_growth_nor_loss() {
        use std::os::unix::fs::PermissionsExt;
        let t = Temp::new("unread");
        let (root, db_path) = (t.0.join("root"), t.0.join("data/db.sqlite"));
        let locked = root.join("locked");
        let scan = |mode: u32| {
            std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(mode)).unwrap();
            record(&db_path, &root, &mut |_| {}).unwrap();
        };
        file(&locked.join("deep/big"), 30 << 20);
        file(&root.join("work/keep"), 2 << 20);
        scan(0o000);
        file(&root.join("work/more"), 12 << 20);
        scan(0o755);
        scan(0o000);
        scan(0o755);
        file(&locked.join("deep/later"), 20 << 20);
        scan(0o755);

        let db = db::open(&db_path).unwrap();
        let name = root.to_str().unwrap();
        let scans = db::levelled(&db, name).unwrap();
        let top = db::root_dir(&db, name).unwrap().unwrap();
        // Opened, closed, closed at both ends, and readable at both ends.
        for (old, new, grew, apart, hot_in) in
            [(0, 1, 12, true, vec!["work"]), (1, 2, 0, true, vec![]), (0, 2, 12, false, vec!["work"]), (3, 4, 20, false, vec!["deep"])]
        {
            let (old, new) = (scans[old].id, scans[new].id);
            let (a, b, left) = db::totals(&db, old, new).unwrap();
            assert_eq!(((b as i64 - a as i64) >> 20, left), (grew, apart));
            let rows = db::changes(&db, top, old, new).unwrap();
            assert_eq!(rows.iter().any(|r| r.name == "locked"), !apart);
            assert_eq!(rows.iter().map(|r| r.delta()).sum::<i64>() >> 20, grew, "the rows add up to the headline");
            let hot = db::growth(&db, old, new, grew << 20).unwrap();
            assert_eq!(hot.iter().map(|h| h.chain.last().unwrap().1.as_str()).collect::<Vec<_>>(), hot_in);
            assert_eq!(files::grown(&db, old, new).unwrap().len(), usize::from(grew > 0));
        }
        let dir = db::changes(&db, top, scans[3].id, scans[4].id).unwrap().into_iter().find(|r| r.name == "locked").unwrap().dir.unwrap();
        let deep = db::changes(&db, dir, scans[3].id, scans[4].id).unwrap().into_iter().find(|r| r.name == "deep").unwrap().dir.unwrap();
        let mb = |dir| history(&db, dir, &scans).unwrap().iter().map(|b| b.map(|b| b >> 20)).collect::<Vec<_>>();
        assert_eq!(mb(dir), [None, Some(30), None, Some(30), Some(50)]);
        assert_eq!(mb(deep), [None, Some(30), None, Some(30), Some(50)]);
        assert_eq!(scans.iter().map(|s| s.level >> 20).collect::<Vec<_>>(), [2, 14, 14, 14, 14]);
    }

    /// Weekly scans drop their small folders, and one that could not be read is always small.
    #[test]
    fn an_old_scan_remembers_what_it_could_not_read() {
        use crate::scan::{Dir, Tree};
        let t = Temp::new("unread-old");
        let mut db = db::open(&t.0.join("data/db.sqlite")).unwrap();
        let mut save = |day: i64, locked: u64, partial: bool| {
            let dir = |parent, name: &str, own, total, partial| Dir { parent, name: name.into(), own, total, partial };
            let dirs = vec![dir(0, "/r", 5 << 20, (5 << 20) + locked + 1000, partial), dir(0, "locked", locked, locked, partial), dir(0, "small", 1000, 1000, false)];
            db::save(&mut db, &Tree { dirs, ..Tree::default() }, day * 86400, &[]).unwrap()
        };
        let old = save(20_000, 0, true);
        let new = save(20_040, 30 << 20, false);
        let (a, b, left) = db::totals(&db, old, new).unwrap();
        assert_eq!((a, b, left), ((5 << 20) + 1000, (5 << 20) + 1000, true));
        assert_eq!(total(&db, old, db::root_dir(&db, "/r").unwrap().unwrap()).unwrap(), Some((5 << 20) + 1000));
    }
}
