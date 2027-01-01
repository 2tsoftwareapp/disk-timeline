//! What the rules find to clean up, the person's decisions, and undoing them.

mod check;
mod pattern;
mod trash;
#[cfg(test)]
mod tests;

use crate::disk;
use pattern::Pattern;
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

/// A successful move may still need a manual undo.
pub fn trash_with_place(path: &Path) -> Result<Option<PathBuf>, String> {
    trash::move_folder(path)
}

/// Run each time the database is opened.
pub const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS clean_rules(
    name TEXT PRIMARY KEY, preset INTEGER NOT NULL DEFAULT 1, enabled INTEGER NOT NULL DEFAULT 0,
    days INTEGER NOT NULL DEFAULT 30, bytes INTEGER NOT NULL DEFAULT 104857600
);
CREATE TABLE IF NOT EXISTS clean_queue(
    id INTEGER PRIMARY KEY AUTOINCREMENT, path TEXT NOT NULL UNIQUE, root TEXT NOT NULL,
    scan INTEGER NOT NULL, rule TEXT NOT NULL, kind TEXT, bytes INTEGER NOT NULL,
    state TEXT NOT NULL, reason TEXT
);
CREATE TABLE IF NOT EXISTS clean_runs(id INTEGER PRIMARY KEY, started INTEGER NOT NULL);
CREATE TABLE IF NOT EXISTS clean_history(
    id INTEGER PRIMARY KEY, run INTEGER NOT NULL, item INTEGER NOT NULL, path TEXT NOT NULL,
    root TEXT NOT NULL, bytes INTEGER NOT NULL, time INTEGER NOT NULL, state TEXT NOT NULL,
    reason TEXT, place TEXT, identity TEXT, restored INTEGER
);";

/// Adds the presets once. Any INSERT waits for a scan that is being saved, so opening the database must not run one each time.
pub fn seed(db: &Connection) -> rusqlite::Result<()> {
    if db.query_row("SELECT NOT EXISTS(SELECT 1 FROM clean_rules WHERE preset)", [], |r| r.get(0))? {
        db.execute_batch("INSERT OR IGNORE INTO clean_rules(name) VALUES
            ('Node packages'), ('Cargo target'), ('Gradle/Maven'), ('pip/uv'), ('Homebrew'),
            ('Xcode DerivedData'), ('Other build output')")?;
    }
    Ok(())
}

#[derive(Debug, Clone)]
pub struct Rule {
    /// A preset name or the person's folder pattern.
    pub name: String,
    pub preset: bool,
    pub enabled: bool,
    pub days: u32,
    pub bytes: u64,
}

#[derive(Debug)]
pub struct Item {
    pub id: i64,
    pub scan: i64,
    pub path: PathBuf,
    pub root: PathBuf,
    pub rule: String,
    pub kind: Option<String>,
    pub bytes: u64,
    pub state: String,
    pub reason: Option<String>,
}

#[derive(Debug)]
pub struct Entry {
    pub id: i64,
    pub run: i64,
    pub path: PathBuf,
    pub bytes: u64,
    pub time: i64,
    pub state: String,
    pub reason: Option<String>,
    pub place: Option<PathBuf>,
    pub restored: Option<i64>,
}

fn sql(error: rusqlite::Error) -> String {
    format!("Could not read or save the cleanup records. {error}")
}

fn now() -> Result<i64, String> {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs() as i64).map_err(|e| e.to_string())
}

pub fn rules(db: &Connection) -> Result<Vec<Rule>, String> {
    db.prepare("SELECT name, preset, enabled, days, bytes FROM clean_rules ORDER BY rowid").map_err(sql)?
        .query_map([], |r| Ok(Rule {
            name: r.get(0)?, preset: r.get(1)?, enabled: r.get(2)?, days: r.get(3)?, bytes: r.get(4)?,
        })).map_err(sql)?.collect::<rusqlite::Result<_>>().map_err(sql)
}

pub fn remove_pattern(db: &Connection, pattern: &str) -> Result<(), String> {
    db.execute("DELETE FROM clean_rules WHERE name = ?1 AND NOT preset", [pattern]).map_err(sql)?;
    Ok(())
}

fn item(row: &rusqlite::Row<'_>) -> rusqlite::Result<Item> {
    Ok(Item {
        id: row.get(0)?, path: PathBuf::from(row.get::<_, String>(1)?), root: PathBuf::from(row.get::<_, String>(2)?),
        rule: row.get(3)?, kind: row.get(4)?, bytes: row.get(5)?, state: row.get(6)?, reason: row.get(7)?, scan: row.get(8)?,
    })
}

const ITEMS: &str = "SELECT id, path, root, rule, kind, bytes, state, reason, scan FROM clean_queue";

pub fn queue(db: &Connection) -> Result<Vec<Item>, String> {
    db.prepare(&format!("{ITEMS} ORDER BY path")).map_err(sql)?.query_map([], item).map_err(sql)?
        .collect::<rusqlite::Result<_>>().map_err(sql)
}

fn decide(db: &Connection, id: i64, state: &str) -> Result<(), String> {
    let changed = db.execute("UPDATE clean_queue SET state = ?1 WHERE id = ?2 AND state = 'waiting'", params![state, id]).map_err(sql)?;
    if changed == 0 { return Err("This folder is no longer waiting for review.".into()); }
    Ok(())
}

pub fn dismiss(db: &Connection, id: i64) -> Result<(), String> {
    decide(db, id, "dismissed")
}

pub fn never(db: &Connection, id: i64) -> Result<(), String> {
    decide(db, id, "never")
}

pub fn waiting_total(db: &Connection) -> Result<u64, String> {
    db.query_row("SELECT coalesce(sum(bytes), 0) FROM clean_queue WHERE state = 'waiting'", [], |r| r.get(0)).map_err(sql)
}

pub fn should_notify(total: u64, threshold: u64) -> bool {
    total > 0 && total >= threshold
}

pub fn history(db: &Connection) -> Result<Vec<Entry>, String> {
    db.prepare("SELECT id, run, path, bytes, time, state, reason, place, restored FROM clean_history ORDER BY run DESC, id DESC")
        .map_err(sql)?.query_map([], |r| Ok(Entry {
            id: r.get(0)?, run: r.get(1)?, path: PathBuf::from(r.get::<_, String>(2)?), bytes: r.get(3)?,
            time: r.get(4)?, state: r.get(5)?, reason: r.get(6)?, place: r.get::<_, Option<String>>(7)?.map(PathBuf::from),
            restored: r.get(8)?,
        })).map_err(sql)?.collect::<rusqlite::Result<_>>().map_err(sql)
}

pub struct Cleaning<'a> {
    db: &'a Connection,
    home: PathBuf,
    data: PathBuf,
    /// Report before the recheck, which can take longer than the move itself.
    pub(crate) progress: Option<&'a dyn Fn(usize)>,
}

impl<'a> Cleaning<'a> {
    pub fn new(db: &'a Connection, home: &Path) -> Result<Self, String> {
        let file = db.path().ok_or("The database has no file location.")?;
        let data = disk::canonical(Path::new(file)).map_err(|e| format!("Cannot locate the database. {e}"))?;
        let home = disk::canonical(home).map_err(|e| format!("Cannot locate the home folder. {e}"))?;
        Ok(Self { db, home, data: data.parent().ok_or("Cannot locate the app's data folder.")?.to_owned(), progress: None })
    }

    pub fn save_rule(&self, rule: &Rule) -> Result<(), String> {
        let values = params![rule.name, rule.enabled, rule.days, rule.bytes];
        if rule.preset {
            let changed = self.db.execute("UPDATE clean_rules SET enabled = ?2, days = ?3, bytes = ?4 WHERE name = ?1 AND preset", values).map_err(sql)?;
            if changed == 0 { return Err("That cleanup preset does not exist.".into()); }
        } else {
            Pattern::new(&rule.name, &self.home)?;
            self.db.execute("INSERT INTO clean_rules(name, preset, enabled, days, bytes) VALUES (?1, 0, ?2, ?3, ?4)
                ON CONFLICT(name) DO UPDATE SET enabled = ?2, days = ?3, bytes = ?4 WHERE NOT preset", values).map_err(sql)?;
        }
        Ok(())
    }

    fn roots(&self) -> Result<Vec<PathBuf>, String> {
        let roots = crate::db::roots(&self.data.join("db.sqlite"), &self.home)
            .map_err(|e| format!("Cannot read the watched folders. {e}"))?;
        // A disconnected volume is no longer a safe target for review or undo.
        Ok(roots.iter().filter_map(|p| disk::canonical(p).ok()).collect())
    }

    fn transaction(&self) -> Result<Transaction<'_>, String> {
        Transaction::new_unchecked(self.db, TransactionBehavior::Immediate).map_err(sql)
    }

    /// Each move gets its own transaction so a later failure cannot lose an earlier undo.
    pub fn approve(&self, ids: &[i64], trash: &mut dyn FnMut(&Path) -> Result<Option<PathBuf>, String>) -> Result<i64, String> {
        self.db.execute("INSERT INTO clean_runs(started) VALUES (?1)", [now()?]).map_err(sql)?;
        let run = self.db.last_insert_rowid();
        for (i, id) in ids.iter().enumerate() {
            if let Some(progress) = self.progress { progress(i + 1); }
            let tx = self.transaction()?;
            let row = tx.query_row(&format!("{ITEMS} WHERE id = ?1 AND state = 'waiting'"), [id], item).optional().map_err(sql)?;
            let Some(row) = row else { continue };
            let time = now()?;
            let mut bytes = row.bytes;
            let outcome = self.recheck(&row).and_then(|size| {
                bytes = size;
                trash(&row.path)
            });
            let (state, place, reason) = match outcome {
                Ok(place) => ("moved", place, None),
                Err(reason) => ("failed", None, Some(reason)),
            };
            tx.execute("UPDATE clean_queue SET state = ?1, reason = ?2, bytes = ?3 WHERE id = ?4",
                params![state, reason, bytes, id]).map_err(sql)?;
            tx.execute("INSERT INTO clean_history(run, item, path, root, bytes, time, state, reason, place, identity)
                VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
                params![run, id, row.path.to_str(), row.root.to_str(), bytes, time, state, reason,
                    place.as_deref().and_then(Path::to_str), place.as_deref().and_then(identity)]).map_err(sql)?;
            tx.commit().map_err(sql)?;
        }
        Ok(run)
    }

    /// Undo a history entry. Check each parent before creating anything below it.
    pub fn restore(&self, id: i64) -> Result<(), String> {
        let tx = self.transaction()?;
        let (item, path, root, place, saved) = tx.query_row(
            "SELECT item, path, root, place, identity FROM clean_history WHERE id = ?1 AND state = 'moved'", [id],
            |r| Ok((r.get::<_, i64>(0)?, PathBuf::from(r.get::<_, String>(1)?),
                PathBuf::from(r.get::<_, String>(2)?), r.get::<_, Option<String>>(3)?, r.get::<_, Option<String>>(4)?))
        ).optional().map_err(sql)?.ok_or("This move is not available to undo.")?;
        let manual = "Put this folder back by hand from the Trash.";
        let place = place.map(PathBuf::from).ok_or(manual)?;
        check::directory(&place).map_err(|_| manual)?;
        if saved.is_none() || identity(&place) != saved { return Err(manual.into()); }
        self.allowed(&root, &path, &self.roots()?)?;
        check::directory(&root)?;
        let parent = path.parent().and_then(|p| p.strip_prefix(&root).ok()).ok_or("Cannot locate the original parent folder.")?;
        let mut dir = root;
        for component in parent.components() {
            if !matches!(component, std::path::Component::Normal(_)) {
                return Err("The original parent is outside the watched folder.".into());
            }
            dir.push(component);
            if fs::symlink_metadata(&dir).is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound) {
                fs::create_dir(&dir).map_err(|e| format!("Cannot recreate {}. {e}", dir.display()))?;
            }
            check::directory(&dir)?;
        }
        let time = now()?;
        restore_folder(&place, &path)?;
        tx.execute("UPDATE clean_history SET state = 'restored', restored = ?1 WHERE id = ?2", params![time, id]).map_err(sql)?;
        tx.execute("UPDATE clean_queue SET state = 'restored' WHERE id = ?1 AND state = 'moved'
            AND ?2 = (SELECT max(id) FROM clean_history WHERE item = ?1)", params![item, id]).map_err(sql)?;
        tx.commit().map_err(sql)
    }
}

/// Trash names can be reused after a folder has been put back by hand.
fn identity(path: &Path) -> Option<String> {
    let (device, file) = disk::place(path).ok()?.id;
    (file != 0).then(|| format!("{device}:{file}"))
}

fn restore_folder(place: &Path, path: &Path) -> Result<(), String> {
    let occupied = "Something already occupies the original location.";
    // Unix rename can replace an empty directory. Reserve the free name atomically first.
    #[cfg(unix)]
    fs::create_dir(path).map_err(|e| {
        if e.kind() == std::io::ErrorKind::AlreadyExists { occupied.to_owned() }
        else { format!("Cannot reserve the original location. {e}") }
    })?;
    #[cfg(unix)]
    let reserved = identity(path);
    #[cfg(windows)]
    match fs::symlink_metadata(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(format!("Cannot check the original location. {e}")),
        Ok(_) => return Err(occupied.into()),
    }
    if let Err(e) = fs::rename(place, path) {
        #[cfg(unix)]
        if reserved.is_some() && identity(path) == reserved {
            fs::remove_dir(path).map_err(|cleanup| format!("Cannot restore the folder. {e} Cannot release the empty folder. {cleanup}"))?;
        }
        return Err(format!("Cannot restore the folder. {e}"));
    }
    Ok(())
}
