//! Moving old files to another drive, and what is on each drive.

use crate::{actions, disk};
use rusqlite::{Connection, params};
use sha2::{Digest, Sha256};
use std::collections::HashSet;
use std::fs::{self, File, Metadata};
use std::io::{ErrorKind, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::UNIX_EPOCH;

mod drive;
mod plan;
#[cfg(test)]
mod tests;
mod transfer;

pub(crate) use drive::drives;
use drive::*;
use plan::*;
use transfer::*;

const ROOT: &str = "Disk Timeline Archive";
const MARKER: &str = ".archive-id";
const STAGE: &str = ".archive-stage-";
const MANIFEST: &str = "manifest.json";

/// Run each time the database is opened. Times on files are Unix nanoseconds.
pub const SCHEMA: &str = "
    CREATE TABLE IF NOT EXISTS archive_jobs(
        id INTEGER PRIMARY KEY, drive_id TEXT NOT NULL, destination TEXT NOT NULL,
        folder TEXT NOT NULL, token TEXT NOT NULL, archived TEXT NOT NULL,
        keep INTEGER NOT NULL, state TEXT NOT NULL, format TEXT NOT NULL, originals_kept TEXT);
    CREATE TABLE IF NOT EXISTS archive_files(
        job INTEGER NOT NULL, path TEXT NOT NULL, original TEXT NOT NULL, kind TEXT NOT NULL,
        bytes INTEGER NOT NULL, mtime INTEGER NOT NULL, source_id INTEGER NOT NULL,
        state TEXT NOT NULL, copy_id INTEGER, sha256 TEXT, copy_mtime INTEGER, reason TEXT,
        PRIMARY KEY(job,path)) WITHOUT ROWID;";

pub struct Found {
    pub drive_label: String,
    pub drive_id: String,
    pub path: PathBuf,
    pub original: PathBuf,
    pub bytes: u64,
    pub archived: String,
    pub connected: bool,
}

pub struct Preview {
    pub files: usize,
    pub bytes: u64,
    pub free: u64,
    pub skipped: Vec<PathBuf>,
    pub warnings: Vec<String>,
}

pub struct Report {
    pub originals_kept: Option<String>,
    pub leftovers: Vec<PathBuf>,
    pub folder: PathBuf,
    pub skipped: Vec<PathBuf>,
}

pub(crate) struct Unfinished {
    pub id: i64,
    pub folder: PathBuf,
    pub state: String,
    pub keep: bool,
}

/// A crash can leave a job in any intermediate state, even before its first copy.
pub(crate) fn unfinished(db: &Connection) -> Result<Vec<Unfinished>, String> {
    let mut query = db.prepare(
        "SELECT id,destination,folder,state,keep FROM archive_jobs WHERE state NOT IN ('done','rolled back') ORDER BY id DESC",
    ).map_err(sql)?;
    query.query_map([], |row| {
        Ok(Unfinished {
            id: row.get(0)?,
            folder: PathBuf::from(row.get::<_, String>(1)?).join(ROOT).join(row.get::<_, String>(2)?),
            state: row.get(3)?,
            keep: row.get(4)?,
        })
    }).map_err(sql)?.collect::<Result<_, _>>().map_err(sql)
}

struct Job {
    id: i64,
    drive_id: String,
    folder: PathBuf,
    token: String,
    lock_path: PathBuf,
    format: String,
    originals_kept: Option<String>,
    keep: bool,
    state: String,
}

struct Entry {
    path: PathBuf,
    original: PathBuf,
    kind: String,
    bytes: u64,
    mtime: i64,
    source_id: i64,
    state: String,
    copy_id: Option<i64>,
    sha256: Option<String>,
    copy_mtime: Option<i64>,
}

fn sql(e: rusqlite::Error) -> String {
    format!("Could not read or save the archive journal: {e}")
}

fn at(path: &Path) -> impl FnOnce(std::io::Error) -> String + '_ {
    |e| format!("{}: {e}", path.display())
}

fn name(path: &Path) -> Result<&str, String> {
    path.to_str().ok_or_else(|| format!("The name {} cannot be saved as text.", path.display()))
}

fn metadata(path: &Path) -> Result<Metadata, String> {
    fs::symlink_metadata(path).map_err(at(path))
}

fn present(path: &Path) -> Result<bool, String> {
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(false),
        Err(e) => Err(at(path)(e)),
    }
}

fn job(db: &Connection, id: i64) -> Result<Job, String> {
    let database = db.path().filter(|s| !s.is_empty()).ok_or("The archive journal needs a database file.")?;
    db.query_row("SELECT drive_id,destination,folder,token,keep,state,format,originals_kept FROM archive_jobs WHERE id=?1", [id], |r| {
        let destination: String = r.get(1)?;
        let folder: String = r.get(2)?;
        Ok(Job {
            id,
            drive_id: r.get(0)?,
            folder: Path::new(&destination).join(ROOT).join(folder),
            lock_path: Path::new(database).with_file_name(format!("archive-{}.lock", r.get::<_, String>(3)?)),
            token: r.get(3)?,
            format: r.get(6)?,
            originals_kept: r.get(7)?,
            keep: r.get(4)?,
            state: r.get(5)?,
        })
    })
    .map_err(sql)
}

/// Originals that are no longer where they were, which Undo cannot bring back.
pub(crate) fn moved_originals(db: &Connection, id: i64) -> Result<Vec<PathBuf>, String> {
    let mut moved = Vec::new();
    for f in entries(db, id)? {
        let file = matches!(f.kind.as_str(), "file" | "link");
        if file && (f.state == "original moved" || (f.state == "moving" && !present(&f.original)?)) {
            moved.push(f.original);
        }
    }
    Ok(moved)
}

fn entries(db: &Connection, id: i64) -> Result<Vec<Entry>, String> {
    let mut query = db
        .prepare(
            "SELECT path,original,kind,bytes,mtime,source_id,state,copy_id,sha256,copy_mtime
        FROM archive_files WHERE job=?1 ORDER BY path",
        )
        .map_err(sql)?;
    query
        .query_map([id], |r| {
            Ok(Entry {
                path: PathBuf::from(r.get::<_, String>(0)?),
                original: PathBuf::from(r.get::<_, String>(1)?),
                kind: r.get(2)?,
                bytes: r.get(3)?,
                mtime: r.get(4)?,
                source_id: r.get(5)?,
                state: r.get(6)?,
                copy_id: r.get(7)?,
                sha256: r.get(8)?,
                copy_mtime: r.get(9)?,
            })
        })
        .map_err(sql)?
        .collect::<Result<_, _>>()
        .map_err(sql)
}

fn job_state(db: &Connection, id: i64, state: &str) -> Result<(), String> {
    db.execute("UPDATE archive_jobs SET state=?2 WHERE id=?1", params![id, state]).map_err(sql)?;
    Ok(())
}

fn save(db: &Connection, id: i64, file: &mut Entry, state: &str, reason: Option<&str>) -> Result<(), String> {
    db.execute(
        "UPDATE archive_files SET state=?3,copy_id=?4,sha256=?5,reason=?6,copy_mtime=?7,bytes=?8 WHERE job=?1 AND path=?2",
        params![id, name(&file.path)?, state, file.copy_id, file.sha256, reason, file.copy_mtime, file.bytes],
    )
    .map_err(sql)?;
    file.state = state.into();
    Ok(())
}

/// Count what would be copied without reserving space or creating the archive.
pub fn check(sources: &[PathBuf], destination: &Path) -> Result<Preview, String> {
    let (free, _) = actions::disk_space(destination)?;
    let (_, _, preview) = plan_on(sources, destination, &disk::home(), free, &volume(destination), same_device)?;
    Ok(preview)
}

/// Reserve the job first so even an interrupted first copy has an id to resume.
pub fn prepare(db: &Connection, sources: &[PathBuf], destination: &Path, keep: bool) -> Result<i64, String> {
    let (free, _) = actions::disk_space(destination)?;
    prepare_on(db, sources, destination, keep, &disk::home(), free, &volume(destination), same_device)
}

#[cfg(test)]
pub(crate) fn prepare_fixture(db: &Connection, sources: &[PathBuf], destination: &Path, keep: bool) -> Result<i64, String> {
    prepare_on(db, sources, destination, keep, destination.parent().unwrap(), 1 << 30, &Volume::default(), |_, _| Ok(false))
}

/// A retry uses the saved list. Progress is cumulative bytes copied in this call, or None while the pairs are
/// compared before the originals move, and the original path.
pub fn resume(
    db: &Connection,
    id: i64,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(Option<u64>, &Path),
    trash: &mut dyn FnMut(&Path) -> Result<(), String>,
) -> Result<Report, String> {
    run(db, id, cancel, progress, trash, &mut |_, _| {})
}

/// Send matching copies to the trash and return any staging files left for the person to inspect.
pub fn roll_back(db: &Connection, id: i64, trash: &mut dyn FnMut(&Path) -> Result<(), String>) -> Result<Vec<PathBuf>, String> {
    undo(db, id, trash)
}

/// Update the saved location only for jobs found on this drive, even if its label changed.
pub fn reconnect(db: &Connection, destination: &Path) -> Result<(), String> {
    let destination = destination.canonicalize().map_err(at(destination))?;
    let mut query = db.prepare("SELECT id FROM archive_jobs WHERE state!='rolled back'").map_err(sql)?;
    let ids = query.query_map([], |r| r.get(0)).map_err(sql)?.collect::<Result<Vec<i64>, _>>().map_err(sql)?;
    let mut found = false;
    for id in ids {
        let mut j = job(db, id)?;
        j.folder = destination.join(ROOT).join(j.folder.file_name().unwrap());
        if !connected(&j) {
            continue;
        }
        let _lock = lock(&j)?;
        if job(db, id)?.state != "rolled back" && connected(&j) {
            db.execute("UPDATE archive_jobs SET destination=?2 WHERE id=?1", params![id, name(&destination)?]).map_err(sql)?;
            found = true;
        }
    }
    if !found {
        return Err("No matching archive was found on this drive.".into());
    }
    Ok(())
}

/// The journal stays searchable when the drive is away. Only the connection check reads the drive.
pub fn search(db: &Connection, text: &str) -> Result<Vec<Found>, String> {
    let pattern = format!("%{}%", text.replace('!', "!!").replace('%', "!%").replace('_', "!_"));
    let mut query = db
        .prepare(
            "SELECT job,path,original,bytes,archived FROM archive_files JOIN archive_jobs ON id=job
        WHERE kind IN ('file','link') AND archive_files.state IN ('verified','moving','original moved')
        AND (path LIKE ?1 ESCAPE '!' OR original LIKE ?1 ESCAPE '!') ORDER BY job DESC,path",
        )
        .map_err(sql)?;
    let mut rows = query.query([pattern]).map_err(sql)?;
    let mut results = Vec::new();
    let mut last = None;
    while let Some(row) = rows.next().map_err(sql)? {
        let id: i64 = row.get(0).map_err(sql)?;
        if last.as_ref().is_none_or(|(j, _): &(Job, bool)| j.id != id) {
            let j = job(db, id)?;
            let online = connected(&j);
            last = Some((j, online));
        }
        let (j, online) = last.as_ref().unwrap();
        let destination = j.folder.parent().unwrap().parent().unwrap();
        results.push(Found {
            drive_label: destination.file_name().unwrap_or(destination.as_os_str()).to_string_lossy().into_owned(),
            drive_id: j.drive_id.clone(),
            path: j.folder.join(row.get::<_, String>(1).map_err(sql)?),
            original: PathBuf::from(row.get::<_, String>(2).map_err(sql)?),
            bytes: row.get(3).map_err(sql)?,
            archived: row.get(4).map_err(sql)?,
            connected: *online,
        });
    }
    Ok(results)
}
