//! Comparing two scans file by file and by kind of file, and what takes up space now.

use crate::db::{folded, own, small_folders};
use crate::rules::LeftOut;
use rusqlite::{Connection, Result, params};
use std::collections::HashMap;
use std::path::PathBuf;

/// How many files the lists across all folders hold.
pub const TOP_FILES: usize = 500;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Status {
    /// New, or grown past the size from which files are listed.
    New,
    /// Deleted, or shrunk below that size.
    Gone,
    Changed,
    /// Written to without a change in size.
    Modified,
    Same,
}

#[derive(Clone, Debug)]
pub struct FileRow {
    pub dir: i64,
    pub name: String,
    /// The folder it is in, from the scanned one down.
    pub folder: PathBuf,
    pub old: u64,
    pub new: u64,
    pub mtime: i64,
    pub status: Status,
}

impl FileRow {
    pub fn delta(&self) -> i64 {
        self.new as i64 - self.old as i64
    }

    pub fn path(&self) -> PathBuf {
        self.folder.join(&self.name)
    }
}

/// Folder paths, each looked up once.
#[derive(Default)]
pub struct Folders(HashMap<i64, PathBuf>);

impl Folders {
    pub fn path(&mut self, db: &Connection, dir: i64) -> Result<PathBuf> {
        if let Some(path) = self.0.get(&dir) {
            return Ok(path.clone());
        }
        let (parent, name): (i64, String) = db
            .prepare_cached("SELECT parent, name FROM dirs WHERE id = ?1")?
            .query_row([dir], |r| Ok((r.get(0)?, r.get(1)?)))?;
        let path = if parent == 0 { PathBuf::new() } else { self.path(db, parent)?.join(name) };
        self.0.insert(dir, path.clone());
        Ok(path)
    }
}

fn row(r: &rusqlite::Row) -> Result<FileRow> {
    let (old, new): (Option<i64>, Option<i64>) = (r.get(2)?, r.get(3)?);
    let (before, after): (Option<i64>, Option<i64>) = (r.get(4)?, r.get(5)?);
    let status = match (old, new) {
        (None, _) => Status::New,
        (_, None) => Status::Gone,
        (a, b) if a != b => Status::Changed,
        _ if after > before => Status::Modified,
        _ => Status::Same,
    };
    Ok(FileRow {
        dir: r.get(0)?,
        name: r.get(1)?,
        folder: PathBuf::new(),
        old: old.unwrap_or(0) as u64,
        new: new.unwrap_or(0) as u64,
        mtime: after.or(before).unwrap_or(0),
        status,
    })
}

/// The files directly in `dir`, biggest growth first, and what the ones too small to list add up to
/// in each scan. The rows and that rest come to the folder's own bytes.
pub struct Listing {
    pub rows: Vec<FileRow>,
    pub rest: (u64, u64),
    /// The rest also holds small folders, as the older scan no longer tells them apart.
    pub folders_in_rest: bool,
}

pub fn listing(db: &Connection, dir: i64, old: i64, new: i64) -> Result<Listing> {
    let mut rows: Vec<FileRow> = db
        .prepare(
            "SELECT ?1, name, max(a), max(b), max(am), max(bm) FROM (
                 SELECT name, bytes a, NULL b, mtime am, NULL bm FROM files WHERE scan = ?2 AND dir = ?1
                 UNION ALL SELECT name, NULL, bytes, NULL, mtime FROM files WHERE scan = ?3 AND dir = ?1)
             GROUP BY name",
        )?
        .query_map(params![dir, old, new], row)?
        .collect::<Result<_>>()?;
    let folder = Folders::default().path(db, dir)?;
    rows.iter_mut().for_each(|r| r.folder = folder.clone());
    rows.sort_by(|a, b| b.delta().cmp(&a.delta()).then_with(|| b.new.cmp(&a.new)).then_with(|| a.name.cmp(&b.name)));
    let listed = rows.iter().fold((0, 0), |sum, r| (sum.0 + r.old, sum.1 + r.new));
    let folders_in_rest = folded(db, old)?;
    let mut all = (own(db, old, dir)?, own(db, new, dir)?);
    if folders_in_rest {
        all.1 += small_folders(db, dir, old, new)?;
    }
    Ok(Listing { rows, rest: (all.0.saturating_sub(listed.0), all.1.saturating_sub(listed.1)), folders_in_rest })
}

/// The files that grew most between two scans, wherever they are.
pub fn grown(db: &Connection, old: i64, new: i64) -> Result<Vec<FileRow>> {
    let left = LeftOut::between(db, old, new)?;
    let mut query = db.prepare(
        "SELECT b.dir, b.name, a.bytes, b.bytes, a.mtime, b.mtime
         FROM files b LEFT JOIN files a ON a.scan = ?1 AND a.dir = b.dir AND a.name = b.name
         WHERE b.scan = ?2 AND b.bytes > IFNULL(a.bytes, 0) ORDER BY b.bytes - IFNULL(a.bytes, 0) DESC, b.dir, b.name",
    )?;
    let mut found = Vec::new();
    for file in query.query_map([old, new], row)? {
        let file = file?;
        if !left.covers(db, file.dir)? {
            found.push(file);
        }
        if found.len() == TOP_FILES {
            break;
        }
    }
    placed(db, found)
}

/// The largest files of a scan, only those last modified before `before` if given.
pub fn largest(db: &Connection, scan: i64, before: Option<i64>, limit: usize) -> Result<Vec<FileRow>> {
    let found = db
        .prepare(
            "SELECT dir, name, bytes, bytes, mtime, mtime FROM files WHERE scan = ?1 AND mtime < ?2
             ORDER BY bytes DESC, dir, name LIMIT ?3",
        )?
        .query_map(params![scan, before.unwrap_or(i64::MAX), limit as i64], row)?
        .collect::<Result<_>>()?;
    placed(db, found)
}

/// How many files `largest` would list without a limit, and what they take.
pub fn matching(db: &Connection, scan: i64, before: Option<i64>) -> Result<(u64, u64)> {
    db.query_row(
        "SELECT count(*), IFNULL(sum(bytes), 0) FROM files WHERE scan = ?1 AND mtime < ?2",
        params![scan, before.unwrap_or(i64::MAX)],
        |r| Ok((r.get::<_, i64>(0)? as u64, r.get::<_, i64>(1)? as u64)),
    )
}

fn placed(db: &Connection, mut rows: Vec<FileRow>) -> Result<Vec<FileRow>> {
    let mut folders = Folders::default();
    for row in &mut rows {
        row.folder = folders.path(db, row.dir)?;
    }
    Ok(rows)
}

/// How many extensions a scan keeps one by one.
const TOP_TYPES: usize = 50;

/// The row for everything outside the top. Never a real extension.
const OTHER: &str = "*";

/// The largest extensions as `(extension, bytes, count)`, then one row for the others.
pub fn top_types(types: &HashMap<String, (u64, u64)>) -> Vec<(String, u64, u64)> {
    let mut all: Vec<(String, u64, u64)> = types.iter().map(|(ext, &(bytes, count))| (ext.clone(), bytes, count)).collect();
    all.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    let rest = all.split_off(all.len().min(TOP_TYPES));
    if !rest.is_empty() {
        all.push((OTHER.into(), rest.iter().map(|r| r.1).sum(), rest.iter().map(|r| r.2).sum()));
    }
    all
}

#[derive(Clone, Debug, PartialEq)]
pub struct TypeRow {
    /// Empty for files whose name does not say. None for all the kinds not listed.
    pub ext: Option<String>,
    pub old: u64,
    pub new: u64,
    pub count: u64,
}

/// The kinds of file, by what they hold now. A kind that one of the scans did not keep stays with the
/// others on both sides: its size there is not known, so it is no change to report.
pub fn types(db: &Connection, old: i64, new: i64) -> Result<Vec<TypeRow>> {
    let read = |scan: i64| -> Result<HashMap<String, (i64, i64)>> {
        db.prepare("SELECT ext, bytes, count FROM types WHERE scan = ?1")?
            .query_map([scan], |r| Ok((r.get(0)?, (r.get(1)?, r.get(2)?))))?
            .collect()
    };
    let (before, after) = (read(old)?, read(new)?);
    let mut rows = Vec::new();
    let mut other = TypeRow { ext: None, old: 0, new: 0, count: 0 };
    let mut names: Vec<&String> = before.keys().chain(after.keys().filter(|k| !before.contains_key(*k))).collect();
    names.sort();
    for ext in names {
        let (a, b) = (before.get(ext), after.get(ext));
        let unknown = ext == OTHER || a.is_none() && before.contains_key(OTHER) || b.is_none() && after.contains_key(OTHER);
        let (a, (b, count)) = (a.map_or(0, |a| a.0) as u64, b.copied().unwrap_or_default());
        if unknown {
            other = TypeRow { ext: None, old: other.old + a, new: other.new + b as u64, count: other.count + count as u64 };
        } else {
            rows.push(TypeRow { ext: Some(ext.clone()), old: a, new: b as u64, count: count as u64 });
        }
    }
    rows.sort_by(|a, b| b.new.cmp(&a.new).then_with(|| b.old.cmp(&a.old)));
    if other.old + other.new > 0 {
        rows.push(other);
    }
    Ok(rows)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::tests::{Temp, file};
    use crate::db::{self, record};
    use crate::scan::{Dir, File, Tree};

    const MB: usize = 1 << 20;

    #[test]
    fn lists_what_happened_to_each_file() {
        let t = Temp::new("files");
        let (root, db_path) = (t.0.join("root"), t.0.join("data/db.sqlite"));
        let at = |path: &str| root.join(path);
        for (path, len) in [("a/grown", MB), ("a/gone", 2 * MB), ("a/touched", MB), ("a/same", MB), ("a/small", 9000)] {
            file(&at(path), len);
        }
        record(&db_path, &root, &mut |_| {}).unwrap();
        file(&at("a/grown"), 4 * MB);
        file(&at("a/new"), 3 * MB);
        file(&at("b/deep/new"), 5 * MB);
        std::fs::remove_file(at("a/gone")).unwrap();
        let later = std::time::SystemTime::now() + std::time::Duration::from_secs(60);
        std::fs::File::options().write(true).open(at("a/touched")).unwrap().set_modified(later).unwrap();
        record(&db_path, &root, &mut |_| {}).unwrap();

        let db = db::open(&db_path).unwrap();
        let name = root.to_str().unwrap();
        let scans = db::scans(&db, name).unwrap();
        let (old, new) = (scans[0].id, scans[1].id);
        let top = db::root_dir(&db, name).unwrap().unwrap();
        let a = db::changes(&db, top, old, new).unwrap().into_iter().find(|c| c.name == "a").unwrap();
        let list = listing(&db, a.dir.unwrap(), old, new).unwrap();
        let of = |name: &str| list.rows.iter().find(|r| r.name == name).map(|r| (r.status, r.delta() / MB as i64));
        assert_eq!(of("grown"), Some((Status::Changed, 3)));
        assert_eq!(of("new"), Some((Status::New, 3)));
        assert_eq!(of("gone"), Some((Status::Gone, -2)));
        assert_eq!(of("touched"), Some((Status::Modified, 0)));
        assert_eq!(of("same"), Some((Status::Same, 0)));
        assert_eq!(of("small"), None);
        assert!(list.rest.1 >= 9000 && !list.folders_in_rest);
        let sum = |side: fn(&FileRow) -> u64| list.rows.iter().map(side).sum::<u64>();
        // Everything in `a` is a file directly in it.
        assert_eq!((sum(|r| r.old) + list.rest.0, sum(|r| r.new) + list.rest.1), (a.old, a.new));

        let top: Vec<_> = grown(&db, old, new).unwrap().iter().map(FileRow::path).collect();
        assert_eq!(top[0], PathBuf::from("b/deep/new"));
        assert_eq!(top.len(), 3);
        let big = largest(&db, new, None, 2).unwrap();
        assert_eq!(big.iter().map(FileRow::path).collect::<Vec<_>>(), [PathBuf::from("b/deep/new"), "a/grown".into()]);
        assert!(largest(&db, new, Some(1000), 9).unwrap().is_empty(), "nothing is that old");
    }

    #[test]
    fn a_folded_scan_keeps_small_folders_in_the_rest() {
        let t = Temp::new("files-folded");
        let mut db = db::open(&t.0.join("data/db.sqlite")).unwrap();
        let mb = MB as u64;
        let tree = |extra: u64| Tree {
            dirs: vec![
                Dir { parent: 0, name: "/r".into(), own: 5 * mb, total: 5 * mb + 1000 + extra, partial: false },
                Dir { parent: 0, name: "small".into(), own: 1000 + extra, total: 1000 + extra, partial: false },
            ],
            files: vec![File { dir: 0, name: "big".into(), bytes: 4 * mb, mtime: 0 }],
            ..Tree::default()
        };
        let old = db::save(&mut db, &tree(0), 20_000 * 86400, &[]).unwrap();
        let new = db::save(&mut db, &tree(24), 20_040 * 86400, &[]).unwrap();
        let top = db::root_dir(&db, "/r").unwrap().unwrap();
        let list = listing(&db, top, old, new).unwrap();
        assert!(list.folders_in_rest);
        assert_eq!(list.rest, (mb + 1000, mb + 1024));
    }

    #[test]
    fn a_type_outside_the_top_is_no_change() {
        let t = Temp::new("types");
        let mut db = db::open(&t.0.join("data/db.sqlite")).unwrap();
        let mut save = |day: i64, extra: &[(&str, u64)]| {
            let mut types: HashMap<String, (u64, u64)> = (0..49).map(|i| (format!("t{i}"), (1000, 1))).collect();
            types.extend(extra.iter().map(|(ext, bytes)| (ext.to_string(), (*bytes, 2))));
            let top = Dir { parent: 0, name: "/r".into(), own: 1, total: 1, partial: false };
            db::save(&mut db, &Tree { dirs: vec![top], types, ..Tree::default() }, day * 86400, &[]).unwrap()
        };
        // `rar` drops out of the top while `zip` comes in; `mp4` is there throughout.
        let old = save(20_000, &[("rar", 900), ("zip", 800)]);
        let new = save(20_001, &[("rar", 900), ("zip", 950)]);
        let rows = types(&db, old, new).unwrap();
        assert!(rows.iter().all(|r| !matches!(r.ext.as_deref(), Some("rar" | "zip"))));
        let last = rows.last().unwrap();
        assert_eq!(*last, TypeRow { ext: None, old: 1700, new: 1850, count: 4 });
        assert_eq!(rows.iter().map(|r| r.new).sum::<u64>(), 49_000 + 1850);
    }
}
