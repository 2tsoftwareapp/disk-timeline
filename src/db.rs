//! Scan history in SQLite, and the per-level comparison of two scans.

use crate::disk;
use crate::rules::{self, LeftOut};
use crate::scan::{self, Tree};
use rusqlite::{Connection, OptionalExtension, Result, params};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::Duration;

pub struct Scan {
    pub id: i64,
    /// Unix seconds.
    pub taken: i64,
    /// Local time, ready to show.
    pub when: String,
    /// Local date as `YYYY-MM-DD`.
    pub day: String,
    pub total: u64,
    /// The total without the folders that not every scan of the list measured, to compare scans by.
    pub level: u64,
    /// Free bytes on the disk at scan time. None for scans made before it was recorded.
    pub avail: Option<u64>,
    /// The scan recorded large files and file types. Older ones did not.
    pub detailed: bool,
}

impl Scan {
    /// The local time of day, as `HH:MM`.
    pub(crate) fn time(&self) -> &str {
        self.when.split_once(' ').map_or("", |(_, time)| time)
    }
}

#[derive(Clone)]
pub(crate) struct Change {
    /// None for the files directly in the directory.
    pub dir: Option<i64>,
    pub name: String,
    pub old: u64,
    pub new: u64,
    pub partial: bool,
}

impl Change {
    pub fn delta(&self) -> i64 {
        self.new as i64 - self.old as i64
    }
}

pub(crate) fn default_path() -> PathBuf {
    if let Some(path) = std::env::var_os("DISK_TIMELINE_DB") {
        return path.into();
    }
    disk::data().join("disk-timeline").join("db.sqlite")
}

/// The folders to watch: home, then the ones added by hand, kept one per line beside the database.
pub(crate) fn roots(db_path: &Path, home: &Path) -> std::io::Result<Vec<PathBuf>> {
    let mut roots = vec![home.to_path_buf()];
    match std::fs::read_to_string(db_path.with_file_name("roots")) {
        Ok(list) => roots.extend(list.lines().filter(|l| !l.is_empty()).map(PathBuf::from).filter(|r| r != home)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(e),
    }
    Ok(roots)
}

/// `roots` as returned by `roots`: home comes first and is not written.
pub(crate) fn save_roots(db_path: &Path, roots: &[PathBuf]) -> std::io::Result<()> {
    if let Some(dir) = db_path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let list: String = roots.iter().skip(1).map(|r| format!("{}\n", r.display())).collect();
    std::fs::write(db_path.with_file_name("roots"), list)
}

pub fn open(path: &Path) -> std::result::Result<Connection, Box<dyn std::error::Error>> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let db = Connection::open(path)?;
    db.busy_timeout(Duration::from_secs(60))?;
    db.execute_batch(
        "PRAGMA journal_mode = WAL;
         CREATE TABLE IF NOT EXISTS scans(id INTEGER PRIMARY KEY, taken INTEGER NOT NULL, root TEXT NOT NULL, total INTEGER NOT NULL);
         CREATE TABLE IF NOT EXISTS dirs(id INTEGER PRIMARY KEY, parent INTEGER NOT NULL, name TEXT NOT NULL, UNIQUE(parent, name));
         CREATE TABLE IF NOT EXISTS sizes(scan INTEGER NOT NULL, dir INTEGER NOT NULL, own INTEGER NOT NULL, total INTEGER NOT NULL,
             partial INTEGER NOT NULL, PRIMARY KEY(scan, dir)) WITHOUT ROWID;
         CREATE TABLE IF NOT EXISTS files(scan INTEGER NOT NULL, dir INTEGER NOT NULL, name TEXT NOT NULL, bytes INTEGER NOT NULL,
             mtime INTEGER NOT NULL, PRIMARY KEY(scan, dir, name)) WITHOUT ROWID;
         CREATE TABLE IF NOT EXISTS types(scan INTEGER NOT NULL, ext TEXT NOT NULL, bytes INTEGER NOT NULL, count INTEGER NOT NULL,
             PRIMARY KEY(scan, ext)) WITHOUT ROWID;
         CREATE TABLE IF NOT EXISTS memory_days(day TEXT PRIMARY KEY, readings INTEGER NOT NULL, used INTEGER NOT NULL, peak INTEGER NOT NULL,
             total INTEGER NOT NULL, last INTEGER NOT NULL) WITHOUT ROWID;
         CREATE TABLE IF NOT EXISTS memory_apps(day TEXT NOT NULL, app TEXT NOT NULL, name TEXT NOT NULL, readings INTEGER NOT NULL,
             bytes INTEGER NOT NULL, peak INTEGER NOT NULL, PRIMARY KEY(day, app)) WITHOUT ROWID;
         CREATE TABLE IF NOT EXISTS items(scan INTEGER NOT NULL, source TEXT NOT NULL, id TEXT NOT NULL, name TEXT NOT NULL,
             bytes INTEGER NOT NULL, PRIMARY KEY(scan, source, id)) WITHOUT ROWID;
         CREATE INDEX IF NOT EXISTS sizes_partial ON sizes(scan, dir) WHERE partial;",
    )?;
    db.execute_batch(crate::archive::SCHEMA)?;
    db.execute_batch(crate::cleaning::SCHEMA)?;
    crate::cleaning::seed(&db)?;
    // Databases made before these were recorded lack the columns, and their scans keep NULL there:
    // free space at scan time, the size from which files are listed, and the folders left out.
    for (name, kind) in [("avail", "INTEGER"), ("file_floor", "INTEGER"), ("ignored", "TEXT")] {
        if db.prepare(&format!("SELECT {name} FROM scans LIMIT 0")).is_err() {
            db.execute_batch(&format!("ALTER TABLE scans ADD COLUMN {name} {kind}"))?;
        }
    }
    Ok(db)
}

/// Scans `root` and stores the result. The ignored folders and the database's own directory are left out.
pub(crate) fn record(
    db_path: &Path,
    root: &Path,
    progress: &mut dyn FnMut(u64),
) -> std::result::Result<(), Box<dyn std::error::Error>> {
    let root = disk::canonical(root)?;
    let mut db = open(db_path)?;
    let data_dir = disk::canonical(db_path)?.parent().map(Path::to_path_buf).unwrap_or_default();
    let ignored = rules::inside(&root, &rules::ignored(db_path).map_err(|e| format!("ignore: {e}"))?);
    let exclude: HashSet<PathBuf> = ignored.iter().cloned().chain([data_dir]).collect();
    let tree = scan::scan(&root, &exclude, progress)?;
    let taken = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?.as_secs() as i64;
    let scan = save(&mut db, &tree, taken, &ignored)?;
    crate::recording::after_save(&mut db, scan, &root);
    // Only the forecast needs it, so a scan is not lost over it.
    if let Ok((free, _)) = crate::actions::disk_space(&root) {
        db.execute("UPDATE scans SET avail = ?1 WHERE id = ?2", params![free as i64, scan])?;
    }
    Ok(())
}

/// One transaction: an interrupted scan leaves nothing to compare against.
pub(crate) fn save(db: &mut Connection, tree: &Tree, taken: i64, ignored: &[PathBuf]) -> Result<i64> {
    let dirs = &tree.dirs;
    let rules: Vec<_> = ignored.iter().map(|p| p.to_string_lossy()).collect();
    let tx = db.transaction()?;
    tx.execute(
        "INSERT INTO scans(taken, root, total, file_floor, ignored) VALUES (?3, ?1, ?2, ?4, ?5)",
        params![dirs[0].name, dirs[0].total as i64, taken, scan::FILE_FLOOR as i64, rules.join("\n")],
    )?;
    let scan = tx.last_insert_rowid();
    {
        let mut add = tx.prepare("INSERT OR IGNORE INTO dirs(parent, name) VALUES (?1, ?2)")?;
        let mut find = tx.prepare("SELECT id FROM dirs WHERE parent = ?1 AND name = ?2")?;
        let mut size = tx.prepare("INSERT INTO sizes VALUES (?1, ?2, ?3, ?4, ?5)")?;
        let mut ids: Vec<i64> = Vec::with_capacity(dirs.len());
        for (i, d) in dirs.iter().enumerate() {
            let parent = if i == 0 { 0 } else { ids[d.parent] };
            add.execute(params![parent, d.name])?;
            let id: i64 = find.query_row(params![parent, d.name], |r| r.get(0))?;
            ids.push(id);
            size.execute(params![scan, id, d.own as i64, d.total as i64, d.partial])?;
        }
        // Names that differ only in invalid UTF-8 share one row.
        let mut file = tx.prepare(
            "INSERT INTO files VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT DO UPDATE SET bytes = bytes + excluded.bytes, mtime = max(mtime, excluded.mtime)",
        )?;
        for f in &tree.files {
            file.execute(params![scan, ids[f.dir], f.name, f.bytes as i64, f.mtime])?;
        }
        let mut kind = tx.prepare("INSERT INTO types VALUES (?1, ?2, ?3, ?4)")?;
        for (ext, bytes, count) in crate::files::top_types(&tree.types) {
            kind.execute(params![scan, ext, bytes as i64, count as i64])?;
        }
    }
    prune(&tx, &dirs[0].name, taken)?;
    tx.commit()?;
    Ok(scan)
}

/// Something a scan of folders cannot tell apart, such as a Docker image, a model or an app.
#[allow(dead_code)]
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Stored {
    /// What lists it: "docker image", "ollama", "app".
    pub(crate) source: String,
    /// The same from scan to scan.
    pub(crate) id: String,
    pub(crate) name: String,
    pub(crate) bytes: u64,
}

#[allow(dead_code)]
pub(crate) fn save_items(db: &mut Connection, scan: i64, items: &[Stored]) -> Result<()> {
    let tx = db.transaction()?;
    for i in items {
        tx.execute("INSERT OR REPLACE INTO items VALUES (?1, ?2, ?3, ?4, ?5)", params![scan, i.source, i.id, i.name, i.bytes as i64])?;
    }
    tx.commit()
}

#[allow(dead_code)]
pub(crate) fn items(db: &Connection, scan: i64) -> Result<Vec<Stored>> {
    db.prepare("SELECT source, id, name, bytes FROM items WHERE scan = ?1 ORDER BY bytes DESC, id")?
        .query_map([scan], |r| Ok(Stored { source: r.get(0)?, id: r.get(1)?, name: r.get(2)?, bytes: r.get::<_, i64>(3)? as u64 }))?
        .collect()
}

/// Below this a directory is folded into its parent once its scan is a month old.
pub(crate) const SMALL: i64 = 1 << 20;

/// Keeps every scan of the current day, the last one of each day for 30 days, then the last one of each week.
fn prune(db: &Connection, root: &str, now: i64) -> Result<()> {
    let removed = db.execute(
        "DELETE FROM scans WHERE root = ?1 AND id NOT IN (
             SELECT max(id) FROM scans WHERE root = ?1 GROUP BY CASE
                 WHEN date(taken, 'unixepoch', 'localtime') >= date(?2, 'unixepoch', 'localtime') THEN 'scan ' || id
                 WHEN taken >= ?2 - 30 * 86400 THEN 'day ' || date(taken, 'unixepoch', 'localtime')
                 ELSE 'week ' || CAST(julianday(date(taken, 'unixepoch', 'localtime')) / 7 AS INTEGER)
             END)",
        params![root, now],
    )?;
    // Weekly scans are kept forever, so they lose their small directories. The bytes move into the
    // parent's own files, which keeps every total and every level adding up.
    // CROSS JOIN makes SQLite start from one directory's children, not from every row of the scan.
    // The ones that could not be read stay, or a later scan that can read them would show them as growth.
    // Only the ones not folded yet, or each run would rewrite every weekly scan.
    let top = "SELECT id FROM dirs WHERE parent = 0";
    let old = format!(
        "SELECT id FROM scans WHERE root = ?1 AND taken < ?2 - 30 * 86400
             AND EXISTS(SELECT 1 FROM sizes WHERE scan = scans.id AND total < {SMALL} AND NOT partial AND dir NOT IN ({top}))"
    );
    db.execute(
        &format!(
            "UPDATE sizes SET own = own + IFNULL((SELECT sum(c.total) FROM dirs d CROSS JOIN sizes c ON c.scan = sizes.scan AND c.dir = d.id
                 WHERE d.parent = sizes.dir AND c.total < {SMALL} AND NOT c.partial), 0)
             WHERE scan IN ({old}) AND (total >= {SMALL} OR partial OR dir IN ({top}))"
        ),
        params![root, now],
    )?;
    let stripped = db.execute(
        &format!("DELETE FROM sizes WHERE total < {SMALL} AND NOT partial AND scan IN ({old}) AND dir NOT IN ({top})"),
        params![root, now],
    )?;
    if removed + stripped > 0 {
        // SQLite reuses the freed pages, so the file stops growing without a VACUUM.
        for table in ["sizes", "files", "types", "items"] {
            db.execute(&format!("DELETE FROM {table} WHERE scan NOT IN (SELECT id FROM scans)"), [])?;
        }
        db.execute("DELETE FROM dirs WHERE id NOT IN (SELECT dir FROM sizes)", [])?;
    }
    Ok(())
}

/// Oldest first, only the scans of `root`.
pub(crate) fn scans(db: &Connection, root: &str) -> Result<Vec<Scan>> {
    db.prepare("SELECT id, strftime('%d/%m %H:%M', taken, 'unixepoch', 'localtime'), total, taken, strftime('%Y-%m-%d', taken, 'unixepoch', 'localtime'), avail, file_floor IS NOT NULL FROM scans WHERE root = ?1 ORDER BY id")?
        .query_map([root], |r| Ok(Scan { id: r.get(0)?, when: r.get(1)?, total: r.get::<_, i64>(2)? as u64, level: r.get::<_, i64>(2)? as u64, taken: r.get(3)?, day: r.get(4)?, avail: r.get::<_, Option<i64>>(5)?.map(|a| a as u64), detailed: r.get(6)? }))?
        .collect()
}

/// The scans of `root` with their levels worked out.
pub(crate) fn levelled(db: &Connection, root: &str) -> Result<Vec<Scan>> {
    let mut scans = scans(db, root)?;
    let gaps: bool = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM scans WHERE root = ?1 AND (ignored != '' OR EXISTS(SELECT 1 FROM sizes WHERE scan = scans.id AND partial)))",
        [root],
        |r| r.get(0),
    )?;
    if let (true, Some(top)) = (gaps, root_dir(db, root)?) {
        let levels = rules::history(db, top, &scans)?;
        for (scan, level) in scans.iter_mut().zip(levels) {
            scan.level = level.unwrap_or(scan.total);
        }
    }
    Ok(scans)
}

pub(crate) fn root_dir(db: &Connection, root: &str) -> Result<Option<i64>> {
    db.query_row("SELECT id FROM dirs WHERE parent = 0 AND name = ?1", [root], |r| r.get(0)).optional()
}

/// The totals of two scans, counting only what both of them measured, and whether that left something out.
pub(crate) fn totals(db: &Connection, old: i64, new: i64) -> Result<(u64, u64, bool)> {
    let of = |id: i64| db.query_row("SELECT total, IFNULL((SELECT id FROM dirs WHERE parent = 0 AND name = root), 0) FROM scans WHERE id = ?1", [id], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?)));
    let ((a, top), (b, _)) = (of(old)?, of(new)?);
    let left = LeftOut::between(db, old, new)?;
    let (a, b) = left.trim(top, a, b);
    Ok((a as u64, b as u64, !left.is_empty()))
}

/// True when the scan is a month older than the latest one of its folder, so its small folders are
/// kept inside their parent's own files (see `prune`).
pub(crate) fn folded(db: &Connection, scan: i64) -> Result<bool> {
    db.query_row("SELECT taken < (SELECT max(taken) FROM scans WHERE root = o.root) - 30 * 86400 FROM scans o WHERE id = ?1", [scan], |r| r.get(0))
}

pub(crate) fn own(db: &Connection, scan: i64, dir: i64) -> Result<u64> {
    let own: Option<i64> =
        db.query_row("SELECT own FROM sizes WHERE scan = ?1 AND dir = ?2", [scan, dir], |r| r.get(0)).optional()?;
    Ok(own.unwrap_or(0) as u64)
}

/// Bytes of the folders right below `dir` that a folded scan would not list.
pub(crate) fn small_folders(db: &Connection, dir: i64, old: i64, new: i64) -> Result<u64> {
    db.query_row(
        "SELECT IFNULL(sum(b.total), 0) FROM dirs d CROSS JOIN sizes b ON b.scan = ?3 AND b.dir = d.id
         WHERE d.parent = ?1 AND b.total < ?4 AND NOT EXISTS(SELECT 1 FROM sizes a WHERE a.scan = ?2 AND a.dir = d.id)",
        params![dir, old, new, SMALL],
        |r| r.get::<_, i64>(0),
    )
    .map(|bytes| bytes as u64)
}

/// The direct children of `dir` plus its own files, biggest growth first.
pub(crate) fn changes(db: &Connection, dir: i64, old: i64, new: i64) -> Result<Vec<Change>> {
    let mut rows: Vec<Change> = db
        .prepare(
            "SELECT d.id, d.name, IFNULL(a.total, 0), IFNULL(b.total, 0), IFNULL(a.partial, 0) OR IFNULL(b.partial, 0)
             FROM dirs d
             LEFT JOIN sizes a ON a.scan = ?2 AND a.dir = d.id
             LEFT JOIN sizes b ON b.scan = ?3 AND b.dir = d.id
             WHERE d.parent = ?1 AND (a.dir IS NOT NULL OR b.dir IS NOT NULL)",
        )?
        .query_map(params![dir, old, new], |r| {
            Ok(Change {
                dir: Some(r.get(0)?),
                name: r.get(1)?,
                old: r.get::<_, i64>(2)? as u64,
                new: r.get::<_, i64>(3)? as u64,
                partial: r.get(4)?,
            })
        })?
        .collect::<Result<_>>()?;
    let left = LeftOut::between(db, old, new)?;
    rows.retain(|r| r.dir.is_none_or(|d| !left.dirs.contains(&d)));
    for row in &mut rows {
        let (a, b) = left.trim(row.dir.unwrap_or(0), row.old as i64, row.new as i64);
        (row.old, row.new) = (a as u64, b as u64);
    }
    let mut files = Change { dir: None, name: "Files directly in this folder".into(), old: own(db, old, dir)?, new: own(db, new, dir)?, partial: false };
    // The newer side is folded the same way, or each small folder would look new.
    if folded(db, old)? {
        files.name = "Loose files and small folders".into();
        rows.retain(|r| {
            let small = r.old == 0 && r.new < SMALL as u64;
            if small {
                files.new += r.new;
            }
            !small
        });
    }
    rows.push(files);
    rows.sort_by(|a, b| b.delta().cmp(&a.delta()).then_with(|| a.name.cmp(&b.name)));
    Ok(rows)
}

/// A directory where growth sits, wherever it is in the tree.
pub(crate) struct Hot {
    /// From just below the root down to the directory; empty for the root itself.
    pub chain: Vec<(i64, String)>,
    /// Growth not already counted by a listed directory further down.
    pub grew: u64,
    pub size: u64,
    pub partial: bool,
}

const HOT_FLOOR: i64 = 10 << 20;
const HOT_ROWS: usize = 50;

/// The places that grew between two scans, biggest first. No byte is counted twice: a directory
/// is listed only for what its listed descendants do not explain. `total` is the root's growth.
pub(crate) fn growth(db: &Connection, old: i64, new: i64, total: i64) -> Result<Vec<Hot>> {
    let floor = HOT_FLOOR.max(total / HOT_ROWS as i64);
    // A child is always inserted after its parent, so descending ids visit children first.
    let left = LeftOut::between(db, old, new)?;
    // Taking bytes off one side can turn a loss into growth, so these are looked at whatever they grew.
    let trimmed: Vec<String> = left.off.keys().map(i64::to_string).collect();
    let mut query = db.prepare(&format!(
        "SELECT d.id, d.parent, b.total, IFNULL(a.total, 0), b.partial
         FROM sizes b LEFT JOIN sizes a ON a.scan = ?1 AND a.dir = b.dir CROSS JOIN dirs d ON d.id = b.dir
         WHERE b.scan = ?2 AND (b.total - IFNULL(a.total, 0) >= ?3 OR b.dir IN ({})) ORDER BY b.dir DESC",
        trimmed.join(",")
    ))?;
    let mut above = db.prepare("SELECT parent FROM dirs WHERE id = ?1")?;
    // Only a directory that itself grew this much can be listed, so the rest are never read.
    let mut rows = query.query([old, new, floor])?;
    let mut listed: HashMap<i64, i64> = HashMap::new();
    let mut found = Vec::new();
    while let Some(r) = rows.next()? {
        let (id, parent): (i64, i64) = (r.get(0)?, r.get(1)?);
        let (before, size) = left.trim(id, r.get(3)?, r.get(2)?);
        let rest = size - before - listed.get(&id).copied().unwrap_or(0);
        if rest >= floor && !left.covers(db, id)? {
            found.push((id, rest as u64, size as u64, r.get::<_, bool>(4)?));
            // Every ancestor, including ones the query skips, has these bytes explained.
            let mut at = parent;
            while at != 0 {
                *listed.entry(at).or_default() += rest;
                at = above.query_row([at], |r| r.get(0))?;
            }
        }
    }
    found.sort_by_key(|f| std::cmp::Reverse(f.1));
    found.truncate(HOT_ROWS);
    let mut up = db.prepare("SELECT parent, name FROM dirs WHERE id = ?1")?;
    found
        .into_iter()
        .map(|(id, grew, size, partial)| {
            let (mut chain, mut at) = (Vec::new(), id);
            loop {
                let (parent, name): (i64, String) = up.query_row([at], |r| Ok((r.get(0)?, r.get(1)?)))?;
                if parent == 0 {
                    break;
                }
                chain.push((at, name));
                at = parent;
            }
            chain.reverse();
            Ok(Hot { chain, grew, size, partial })
        })
        .collect()
}

#[derive(Debug, PartialEq)]
pub(crate) enum Forecast {
    /// Only this many days have a free-space reading.
    Waiting(usize),
    NotFilling,
    /// Days until `free` runs out at the recent rate.
    Days(u64),
}

pub(crate) const FORECAST_DAYS: usize = 7;

/// A straight line through the free space of the last scan of each day, over the last 30 days.
pub(crate) fn forecast(scans: &[Scan], free: u64) -> Forecast {
    let since = scans.last().map_or(0, |s| s.taken - 30 * 86400);
    let mut days: Vec<(&str, f64, f64)> = Vec::new();
    for scan in scans.iter().filter(|s| s.taken >= since) {
        let Some(avail) = scan.avail else { continue };
        let point = (scan.day.as_str(), scan.taken as f64 / 86400.0, avail as f64);
        match days.last_mut() {
            // Several scans in one day must not outweigh the other days.
            Some(last) if last.0 == point.0 => *last = point,
            _ => days.push(point),
        }
    }
    if days.len() < FORECAST_DAYS {
        return Forecast::Waiting(days.len());
    }
    let n = days.len() as f64;
    let x = days.iter().map(|d| d.1).sum::<f64>() / n;
    let y = days.iter().map(|d| d.2).sum::<f64>() / n;
    let slope = days.iter().map(|d| (d.1 - x) * (d.2 - y)).sum::<f64>() / days.iter().map(|d| (d.1 - x).powi(2)).sum::<f64>();
    if slope < 0.0 { Forecast::Days((free as f64 / -slope) as u64) } else { Forecast::NotFilling }
}

/// The newest scan old enough to stand for "a day ago", for a scan taken at `now`.
pub(crate) fn day_before(scans: &[Scan], now: i64) -> Option<&Scan> {
    scans.iter().rev().find(|s| s.taken <= now - 20 * 3600)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::fs;
    #[cfg(unix)]
    use std::os::unix::fs::{PermissionsExt, symlink};

    pub(crate) struct Temp(pub(crate) PathBuf);

    impl Temp {
        pub(crate) fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("disk-timeline-{}-{name}", std::process::id()));
            fs::create_dir_all(dir.join("root")).unwrap();
            Temp(disk::canonical(&dir).unwrap())
        }
    }

    impl Drop for Temp {
        fn drop(&mut self) {
            #[cfg(unix)]
            let _ = fs::set_permissions(self.0.join("root/locked"), fs::Permissions::from_mode(0o755));
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    pub(crate) fn file(path: &Path, len: usize) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, vec![1u8; len]).unwrap();
    }

    #[test]
    fn compares_two_scans_level_by_level() {
        let t = Temp::new("diff");
        let (root, db_path) = (t.0.join("root"), t.0.join("data/db.sqlite"));
        file(&root.join("grown/a"), 4096);
        file(&root.join("gone/a"), 8192);
        record(&db_path, &root, &mut |_| {}).unwrap();

        file(&root.join("grown/deep/b"), 1 << 20);
        fs::remove_dir_all(root.join("gone")).unwrap();
        file(&root.join("new/c"), 65536);
        record(&db_path, &root, &mut |_| {}).unwrap();

        let db = open(&db_path).unwrap();
        let root_name = root.to_str().unwrap();
        let all = scans(&db, root_name).unwrap();
        let top = root_dir(&db, root_name).unwrap().unwrap();
        let rows = changes(&db, top, all[0].id, all[1].id).unwrap();
        let get = |name: &str| rows.iter().find(|r| r.name == name).unwrap();
        assert!(get("grown").delta() >= 1 << 20);
        assert_eq!(get("new").old, 0);
        assert_eq!(get("gone").new, 0);
        assert_eq!(rows[0].name, "grown");
        let sum: i64 = rows.iter().map(Change::delta).sum();
        assert_eq!(sum, all[1].total as i64 - all[0].total as i64);

        let inner = changes(&db, get("grown").dir.unwrap(), all[0].id, all[1].id).unwrap();
        assert!(inner.iter().any(|r| r.name == "deep" && r.old == 0 && r.new >= 1 << 20));
    }

    #[test]
    fn prunes_to_one_scan_per_day_then_per_week() {
        let t = Temp::new("prune");
        let mut db = open(&t.0.join("data/db.sqlite")).unwrap();
        let dir = |parent, name: &str| scan::Dir { parent, name: name.into(), own: 1, total: 1, partial: false };
        let tree = |dirs| Tree { dirs, files: vec![scan::File { dir: 0, name: "f".into(), bytes: 1 << 20, mtime: 0 }], ..Tree::default() };
        // Noon UTC, so two scans an hour apart share a local day.
        let day = |n: i64| 20_000 * 86400 + 43200 + n * 86400;
        // A directory seen only by a scan that gets pruned.
        save(&mut db, &tree(vec![dir(0, "/r"), dir(0, "short-lived")]), day(0), &[]).unwrap();
        for n in 0..100 {
            save(&mut db, &tree(vec![dir(0, "/r")]), day(n) + 3600, &[]).unwrap();
        }
        save(&mut db, &tree(vec![dir(0, "/r")]), day(99) + 7200, &[]).unwrap();

        let kept = scans(&db, "/r").unwrap();
        let ages: Vec<i64> = kept.iter().map(|s| (day(99) + 7200 - s.taken) / 86400).collect();
        // Both of today's scans, then days 1..=29 (day 30 is just over the limit), then weekly.
        assert_eq!(ages.iter().filter(|&&a| a == 0).count(), 2);
        assert!((1..30).all(|d| ages.contains(&d)));
        let old = ages.iter().filter(|&&a| a >= 30).count();
        assert!((10..=12).contains(&old), "about one a week over 70 days, got {old}");
        let count = |sql: &str| db.query_row(sql, [], |r| r.get::<_, i64>(0)).unwrap();
        assert_eq!(count("SELECT count(*) FROM sizes"), kept.len() as i64);
        assert_eq!(count("SELECT count(*) FROM files"), kept.len() as i64);
        assert_eq!(count("SELECT count(*) FROM dirs"), 1);
    }

    #[cfg(unix)]
    #[test]
    fn skips_symlinks_counts_hardlinks_once_and_flags_unreadable() {
        let t = Temp::new("edge");
        let root = t.0.join("root");
        file(&t.0.join("outside/big"), 1 << 20);
        file(&root.join("a/one"), 1 << 20);
        fs::hard_link(root.join("a/one"), root.join("a/two")).unwrap();
        symlink(t.0.join("outside"), root.join("link")).unwrap();
        file(&root.join("locked/x"), 10);
        fs::set_permissions(root.join("locked"), fs::Permissions::from_mode(0o000)).unwrap();

        let tree = scan::scan(&root, &HashSet::new(), &mut |_| {}).unwrap();
        assert_eq!(tree.files.len(), 1, "a hard-linked file is listed once");
        let dirs = tree.dirs;
        assert!(dirs.iter().all(|d| d.name != "link"));
        assert!(dirs[0].total < 2 << 20, "hardlink or symlink counted twice: {}", dirs[0].total);
        assert!(dirs.iter().any(|d| d.name == "locked" && d.partial));
        assert!(dirs[0].partial);
    }

    /// A junction, as making a symlink needs a permission that few accounts have.
    #[cfg(windows)]
    #[test]
    fn skips_junctions_and_counts_hardlinks_once() {
        let t = Temp::new("edge");
        let root = t.0.join("root");
        file(&t.0.join("outside/big"), 1 << 20);
        file(&root.join("a/one"), 1 << 20);
        fs::hard_link(root.join("a/one"), root.join("a/two")).unwrap();
        let made = std::process::Command::new("cmd").args(["/C", "mklink", "/J"]).args([root.join("link"), t.0.join("outside")]).output().unwrap();
        assert!(made.status.success(), "{}", String::from_utf8_lossy(&made.stderr));

        let tree = scan::scan(&root, &HashSet::new(), &mut |_| {}).unwrap();
        assert_eq!(tree.files.len(), 1, "a hard-linked file is listed once");
        assert!(tree.dirs.iter().all(|d| d.name != "link"));
        let total = tree.dirs[0].total;
        assert!((1 << 20..2 << 20).contains(&total), "hardlink or junction counted twice: {total}");
    }
}
