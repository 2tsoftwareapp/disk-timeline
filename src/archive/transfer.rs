//! The journal may be one step behind the filesystem after a crash.

use super::*;

struct Copying<'a> {
    db: &'a Connection,
    job: &'a Job,
    cancel: &'a AtomicBool,
    progress: &'a mut dyn FnMut(Option<u64>, &Path),
    checkpoint: &'a mut dyn FnMut(&str, &Path),
    bytes: u64,
    publish: Publish,
}

fn active(cancel: &AtomicBool) -> Result<(), String> {
    if cancel.load(Ordering::Relaxed) { Err("Archiving was cancelled.".into()) } else { Ok(()) }
}

fn original(f: &Entry) -> Result<Metadata, String> {
    directory(f.original.parent().unwrap())?;
    let meta = metadata(&f.original)?;
    if kind(&meta) != f.kind || identity(&f.original)? != f.source_id || (f.kind != "dir" && (meta.len() != f.bytes || stamp(&meta)? != f.mtime)) {
        return Err(format!("{} changed. Its original was kept.", f.original.display()));
    }
    Ok(meta)
}

/// A digest saved before exclusive creation says nothing about who owns the final name.
fn published(f: &Entry) -> bool {
    f.sha256.is_some() && (f.copy_id.is_some() || f.copy_mtime.is_some() || f.state == "publishing")
}

fn owned(f: &Entry, path: &Path) -> Result<(), String> {
    directory(path.parent().unwrap())?;
    let expected = if f.kind == "manifest" { "file" } else { &f.kind };
    if kind(&metadata(path)?) != expected || (f.copy_id.is_some() && Some(identity(path)?) != f.copy_id) {
        return Err(format!("{} does not belong to this archive job.", path.display()));
    }
    Ok(())
}

/// Hash links as text without following them.
fn stream(path: &Path, link: bool, cancel: &AtomicBool, mut write: impl FnMut(&[u8]) -> Result<(), String>) -> Result<String, String> {
    active(cancel)?;
    let mut hash = Sha256::new();
    if link {
        let target = fs::read_link(path).map_err(at(path))?;
        let bytes = target.as_os_str().as_encoded_bytes();
        hash.update(bytes);
        write(bytes)?;
    } else {
        let mut input = File::open(path).map_err(at(path))?;
        let mut buffer = vec![0; 256 * 1024];
        loop {
            active(cancel)?;
            let n = input.read(&mut buffer).map_err(at(path))?;
            if n == 0 {
                break;
            }
            hash.update(&buffer[..n]);
            write(&buffer[..n])?;
        }
    }
    Ok(format!("{:x}", hash.finalize()))
}

fn verify(f: &Entry, path: &Path, cancel: &AtomicBool) -> Result<(), String> {
    owned(f, path)?;
    verify_digest(f, path, cancel)
}

fn verify_digest(f: &Entry, path: &Path, cancel: &AtomicBool) -> Result<(), String> {
    if metadata(path)?.len() != f.bytes || Some(stream(path, f.kind == "link", cancel, |_| Ok(()))?) != f.sha256 {
        return Err(format!("The copy of {} failed verification.", f.path.display()));
    }
    Ok(())
}

#[cfg(unix)]
fn copy_link(source: &Path, path: &Path) -> Result<(), String> {
    use std::os::unix::fs::symlink;
    symlink(fs::read_link(source).map_err(at(source))?, path).map_err(at(path))
}

#[cfg(unix)]
fn link_time(db: &Connection, nanos: i64, path: &Path) -> Result<(), String> {
    // On macOS even touch -h follows a reference passed with -r.
    let date: String =
        db.query_row("SELECT strftime('%Y-%m-%dT%H:%M:%S',?1,'unixepoch')", [nanos.div_euclid(1_000_000_000)], |r| r.get(0)).map_err(sql)?;
    let time = format!("{date}.{:09}Z", nanos.rem_euclid(1_000_000_000));
    let result = std::process::Command::new("/usr/bin/touch").args(["-h", "-d", &time]).arg(path).output().map_err(at(path))?;
    if !result.status.success() {
        return Err(format!("Cannot preserve the link time for {}: {}", path.display(), String::from_utf8_lossy(&result.stderr)));
    }
    Ok(())
}

#[derive(Clone, Copy)]
pub(super) enum Publish {
    Link,
    Exclusive,
}

impl Copying<'_> {
    /// An exclusive handle avoids the race between checking an empty reservation and renaming over it.
    fn publish(&mut self, f: &mut Entry, temp: &Path, path: &Path) -> Result<(), String> {
        if matches!(self.publish, Publish::Link) {
            match fs::hard_link(temp, path) {
                Ok(()) => {
                    (self.checkpoint)("linked", path);
                    return Ok(());
                }
                Err(e) if matches!(e.kind(), ErrorKind::Unsupported | ErrorKind::PermissionDenied) => (),
                Err(e) => return Err(at(path)(e)),
            }
        }
        if f.kind == "link" {
            return Err("This drive cannot publish a symbolic link safely.".into());
        }
        (self.checkpoint)("reserving", path);
        let mut out = File::options().create_new(true).append(true).open(path).map_err(at(path))?;
        (self.checkpoint)("opened", path);
        f.copy_id = if fat(&self.job.format) { None } else { Some(identity(path)?) };
        save(self.db, self.job.id, f, "publishing", None)?;
        (self.checkpoint)("reserved", path);
        let mut input = File::open(temp).map_err(at(temp))?;
        if out.metadata().map_err(at(path))?.len() != 0 {
            return Err(format!("{} is no longer empty.", path.display()));
        }
        std::io::copy(&mut input, &mut out).map_err(at(path))?;
        (self.checkpoint)("filled", path);
        self.finish_exclusive(f, path, out)?;
        (self.checkpoint)("synced", path);
        Ok(())
    }

    fn finish_exclusive(&mut self, f: &Entry, path: &Path, out: File) -> Result<(), String> {
        if f.kind == "file" {
            let meta = original(f)?;
            out.set_modified(meta.modified().map_err(at(&f.original))?).map_err(at(path))?;
            if !fat(&self.job.format) {
                out.set_permissions(meta.permissions()).map_err(at(path))?;
            }
        }
        (self.checkpoint)("attributes", path);
        out.sync_all().map_err(at(path))
    }

    fn write(&mut self, f: &mut Entry, temp: &Path) -> Result<(), String> {
        let digest;
        if f.kind == "manifest" {
            let mut out = File::create_new(temp).map_err(at(temp))?;
            (self.checkpoint)("created", temp);
            digest = write_manifest(self.db, self.job.id, &mut out, temp, self.cancel)?;
            f.bytes = out.metadata().map_err(at(temp))?.len();
            out.sync_all().map_err(at(temp))?;
        } else {
            let meta = original(f)?;
            #[cfg(unix)]
            if f.kind == "link" {
                copy_link(&f.original, temp)?;
                link_time(self.db, f.mtime, temp)?;
            }
            if f.kind == "file" {
                // On macOS fs::copy uses fcopyfile, including tags and resource forks.
                let out = File::create_new(temp).map_err(at(temp))?;
                fs::copy(&f.original, temp).map_err(at(temp))?;
                out.set_modified(meta.modified().map_err(at(&f.original))?).map_err(at(temp))?;
                out.sync_all().map_err(at(temp))?;
            }
            (self.checkpoint)("created", temp);
            digest = stream(&f.original, f.kind == "link", self.cancel, |bytes| {
                self.bytes += bytes.len() as u64;
                (self.progress)(Some(self.bytes), &f.original);
                active(self.cancel)
            })?;
            original(f)?;
        }
        if f.sha256.as_ref().is_some_and(|hash| hash != &digest) {
            return Err(format!("{} changed since the last attempt.", f.path.display()));
        }
        f.sha256 = Some(digest);
        if !fat(&self.job.format) {
            f.copy_id = Some(identity(temp)?);
        }
        save(self.db, self.job.id, f, "copied", None)?;
        (self.checkpoint)("copied", temp);
        verify(f, temp, self.cancel)
    }

    fn ensure(&mut self, f: &mut Entry) -> Result<(), String> {
        active(self.cancel)?;
        let path = self.job.folder.join(&f.path);
        if matches!(f.state.as_str(), "moving" | "original moved") {
            return verify(f, &path, self.cancel);
        }
        let result = self.copy(f, &path);
        if let Err(e) = &result {
            if !self.cancel.load(Ordering::Relaxed) && f.state != "publishing" {
                save(self.db, self.job.id, f, "failed", Some(e))?;
            }
        }
        result
    }

    fn copy(&mut self, f: &mut Entry, path: &Path) -> Result<(), String> {
        directory(path.parent().unwrap())?;
        if present(path)? {
            if !published(f) {
                return Err(format!("{} already exists.", path.display()));
            }
            verify(f, path, self.cancel)?;
            if f.state == "verified" {
                return Ok(());
            }
            if f.state == "publishing" {
                let out = File::options().write(true).open(path).map_err(at(path))?;
                self.finish_exclusive(f, path, out)?;
            }
        } else {
            let legacy = partial(path);
            if present(&legacy)? {
                return Err(format!("An unexpected file was left at {}.", legacy.display()));
            }
            let suffix: String = self.db.query_row("SELECT hex(randomblob(16))", [], |r| r.get(0)).map_err(sql)?;
            let stage = self.job.folder.join(format!("{STAGE}{suffix}"));
            create_folder(&stage)?;
            let temp = stage.join(legacy.file_name().unwrap());
            f.copy_id = None;
            f.copy_mtime = None;
            self.write(f, &temp)?;
            active(self.cancel)?;
            let staged_id = f.copy_id;
            self.publish(f, &temp, path)?;
            (self.checkpoint)("published", path);
            verify(f, path, self.cancel)?;
            // Only the name created by this attempt is eligible for cleanup.
            if staged_id.is_some() && staged_id != Some(identity(&temp)?) {
                return Err(format!("The staging file at {} was replaced.", temp.display()));
            }
            if staged_id.is_none() || staged_id != f.copy_id {
                verify_digest(f, &temp, self.cancel)?;
            }
            fs::remove_file(&temp).map_err(at(&temp))?;
            fs::remove_dir(&stage).map_err(at(&stage))?;
            (self.checkpoint)("cleaned", path);
        }
        f.copy_mtime = Some(stamp(&metadata(path)?)?);
        save(self.db, self.job.id, f, "verified", None)?;
        (self.checkpoint)("verified", path);
        Ok(())
    }

    fn manifest(&mut self, files: &mut Vec<Entry>) -> Result<(), String> {
        let id = self.job.id;
        self.db
            .execute(
                "INSERT OR IGNORE INTO archive_files(job,path,original,kind,bytes,mtime,source_id,state)
             VALUES(?1,?2,'','manifest',0,0,0,'waiting')",
                params![id, MANIFEST],
            )
            .map_err(sql)?;
        let mut file = if let Some(i) = files.iter().position(|f| f.kind == "manifest") {
            files.remove(i)
        } else {
            Entry {
                path: MANIFEST.into(),
                original: PathBuf::new(),
                kind: "manifest".into(),
                bytes: 0,
                mtime: 0,
                source_id: 0,
                state: "waiting".into(),
                copy_id: None,
                sha256: None,
                copy_mtime: None,
            }
        };
        self.ensure(&mut file)?;
        (self.checkpoint)("manifest", &self.job.folder);
        Ok(())
    }
}

/// Keep just one encoded row in memory, even for a very large selection.
fn write_manifest(db: &Connection, id: i64, out: &mut File, path: &Path, cancel: &AtomicBool) -> Result<String, String> {
    let mut hash = Sha256::new();
    let mut out = std::io::BufWriter::new(out);
    let mut write = |text: &str| {
        hash.update(text.as_bytes());
        out.write_all(text.as_bytes()).map_err(at(path))
    };
    let date: String = db.query_row("SELECT json_quote(archived) FROM archive_jobs WHERE id=?1", [id], |r| r.get(0)).map_err(sql)?;
    write(&format!(r#"{{"version":1,"date":{date},"files":["#))?;
    let mut query = db
        .prepare(
            "SELECT json_object('path',path,'original',original,'size',bytes,'mtime',mtime,'sha256',sha256,'kind',kind)
         FROM archive_files WHERE job=?1 AND kind IN ('file','link') ORDER BY path",
        )
        .map_err(sql)?;
    let mut rows = query.query([id]).map_err(sql)?;
    let mut comma = "";
    while let Some(row) = rows.next().map_err(sql)? {
        active(cancel)?;
        write(comma)?;
        write(&row.get::<_, String>(0).map_err(sql)?)?;
        comma = ",";
    }
    write("]}")?;
    out.flush().map_err(at(path))?;
    Ok(format!("{:x}", hash.finalize()))
}

/// Creating the last child changes its parent’s time, so restore folders last.
fn folder_time(f: &Entry, path: &Path, _fat_format: bool) -> Result<(), String> {
    owned(f, path)?;
    let elapsed = std::time::Duration::from_nanos(f.mtime.unsigned_abs());
    let time = if f.mtime < 0 { UNIX_EPOCH - elapsed } else { UNIX_EPOCH + elapsed };
    #[cfg(unix)]
    let dir = File::open(path).map_err(at(path))?;
    #[cfg(windows)]
    let dir = {
        use std::os::windows::fs::OpenOptionsExt;
        // FILE_WRITE_ATTRIBUTES and FILE_FLAG_BACKUP_SEMANTICS for a folder handle.
        File::options().access_mode(0x100).custom_flags(0x02000000).open(path).map_err(at(path))?
    };
    dir.set_modified(time).map_err(at(path))?;
    #[cfg(unix)]
    if !_fat_format && f.state != "original moved" && present(&f.original)? {
        dir.set_permissions(original(f)?.permissions()).map_err(at(path))?;
    }
    Ok(())
}

fn ready(j: &Job, f: &Entry) -> Result<(), String> {
    original(f)?;
    let copy = j.folder.join(&f.path);
    owned(f, &copy)?;
    let meta = metadata(&copy)?;
    if f.kind != "dir" && (meta.len() != f.bytes || Some(stamp(&meta)?) != f.copy_mtime) {
        return Err(format!("The copy at {} changed.", copy.display()));
    }
    Ok(())
}

/// Compare every directory, including empty ones. New names must stay out of the trash.
fn whole(group: &[Entry]) -> Result<bool, String> {
    if group.iter().any(|f| f.kind == "skipped" || f.state == "original moved") {
        return Ok(false);
    }
    let names: HashSet<_> = group.iter().map(|f| &f.original).collect();
    let mut seen = 1;
    for dir in group.iter().filter(|f| f.kind == "dir") {
        original(dir)?;
        for entry in fs::read_dir(&dir.original).map_err(at(&dir.original))? {
            seen += 1;
            if !names.contains(&entry.map_err(at(&dir.original))?.path()) {
                return Ok(false);
            }
        }
    }
    Ok(seen == group.len())
}

impl Copying<'_> {
    fn mark(&self, group: &mut [Entry], state: &str) -> Result<(), String> {
        let tx = self.db.unchecked_transaction().map_err(sql)?;
        for file in group {
            save(&tx, self.job.id, file, state, None)?;
        }
        tx.commit().map_err(sql)
    }

    fn verify_pair(&mut self, f: &Entry) -> Result<(), String> {
        ready(self.job, f)?;
        if f.kind != "dir" {
            (self.progress)(None, &f.original);
            verify_digest(f, &self.job.folder.join(&f.path), self.cancel)?;
            if Some(stream(&f.original, f.kind == "link", self.cancel, |_| Ok(()))?) != f.sha256 {
                return Err(format!("{} changed. Its original was kept.", f.original.display()));
            }
        }
        Ok(())
    }

    fn hand_over(&mut self, group: &mut [Entry], trash: &mut dyn FnMut(&Path) -> Result<(), String>) -> Result<(), String> {
        self.mark(group, "moving")?;
        let path = &group[0].original;
        (self.checkpoint)("moving", path);
        active(self.cancel)?;
        for f in group.iter() {
            // The other files of the job may have taken hours since the full pass. Times and sizes can hide a change.
            self.verify_pair(f)?;
        }
        if !whole(group)? {
            return Err(format!("The contents of {} changed. Try again.", path.display()));
        }
        active(self.cancel)?;
        trash(path)?;
        (self.checkpoint)("trashed", path);
        self.mark(group, "original moved")?;
        (self.checkpoint)("moved", &group[0].original);
        Ok(())
    }

    fn move_originals(
        &mut self,
        files: &mut [Entry],
        skipped: &mut Vec<PathBuf>,
        trash: &mut dyn FnMut(&Path) -> Result<(), String>,
    ) -> Result<(), String> {
        // Do the full pass before the first call. A late failure must protect the earlier files too.
        for f in files.iter_mut() {
            active(self.cancel)?;
            if f.kind == "skipped" || f.state == "original moved" {
                continue;
            }
            if f.state == "moving" && !present(&f.original)? {
                save(self.db, self.job.id, f, "original moved", None)?;
                continue;
            }
            if let Err(e) = self.verify_pair(f) {
                if f.state == "verified" && f.kind != "dir" {
                    save(self.db, self.job.id, f, "failed", Some(&e))?;
                }
                return Err(e);
            }
        }
        // SQL text order can put "a.txt" between "a" and "a/file".
        files.sort_by(|a, b| a.path.cmp(&b.path));
        for group in files.chunk_by_mut(|a, b| a.path.components().next() == b.path.components().next()) {
            if whole(group)? {
                self.hand_over(group, trash)?;
            } else {
                let mut rest = &mut group[..];
                while let Some(first) = rest.first() {
                    if first.kind == "dir" && package(&first.path) {
                        let count = rest.iter().take_while(|f| f.path.starts_with(&first.path)).count();
                        let (bundle, tail) = rest.split_at_mut(count);
                        if whole(bundle)? {
                            self.hand_over(bundle, trash)?;
                        } else if bundle[0].state != "original moved" {
                            save(self.db, self.job.id, &mut bundle[0], "kept", None)?;
                            skipped.push(bundle[0].original.clone());
                        }
                        rest = tail;
                    } else {
                        let (f, tail) = rest.split_first_mut().unwrap();
                        if matches!(f.kind.as_str(), "file" | "link") && f.state != "original moved" {
                            self.hand_over(std::slice::from_mut(f), trash)?;
                        }
                        rest = tail;
                    }
                }
            }
        }
        Ok(())
    }
}

/// Old staging folders can contain someone else's work, even if the inode looks familiar.
fn leftovers(folder: &Path) -> Result<Vec<PathBuf>, String> {
    let mut found = Vec::new();
    for item in fs::read_dir(folder).map_err(at(folder))? {
        let item = item.map_err(at(folder))?;
        let name = item.file_name();
        let Some(suffix) = name.to_str().and_then(|s| s.strip_prefix(STAGE)) else { continue };
        if suffix.len() == 32 && suffix.bytes().all(|b| b.is_ascii_hexdigit()) {
            let stage = item.path();
            directory(&stage)?;
            for child in fs::read_dir(&stage).map_err(at(&stage))? {
                found.push(child.map_err(at(&stage))?.path());
            }
        }
    }
    Ok(found)
}

fn durability(j: &Job, files: &[Entry], sync: fn(&Path) -> std::io::Result<()>) -> Option<String> {
    if network(&j.format) {
        return Some("The network drive cannot confirm that the copies reached disk. The originals were kept.".into());
    }
    // Flush children before their parents, including the new archive root.
    let dirs = files.iter().rev().filter(|f| f.kind == "dir").map(|f| j.folder.join(&f.path));
    for dir in dirs.chain(j.folder.ancestors().take(3).map(Path::to_owned)) {
        if let Err(e) = sync(&dir) {
            if fat(&j.format) && matches!(e.kind(), ErrorKind::Unsupported | ErrorKind::InvalidInput) {
                continue;
            }
            return Some(format!("Could not sync {}. The originals were kept. {e}", dir.display()));
        }
    }
    None
}

pub(super) fn run(
    db: &Connection,
    id: i64,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(Option<u64>, &Path),
    trash: &mut dyn FnMut(&Path) -> Result<(), String>,
    checkpoint: &mut dyn FnMut(&str, &Path),
) -> Result<Report, String> {
    run_with(db, id, cancel, progress, trash, checkpoint, Publish::Link, sync_dir)
}

pub(super) fn run_with(
    db: &Connection,
    id: i64,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(Option<u64>, &Path),
    trash: &mut dyn FnMut(&Path) -> Result<(), String>,
    checkpoint: &mut dyn FnMut(&str, &Path),
    publish: Publish,
    sync: fn(&Path) -> std::io::Result<()>,
) -> Result<Report, String> {
    let _lock = lock(&job(db, id)?)?;
    let j = job(db, id)?;
    if matches!(j.state.as_str(), "rolling back" | "rolled back") {
        return Err("This archive job was rolled back.".into());
    }
    if !connected(&j) {
        return Err("Reconnect the original archive drive before continuing.".into());
    }
    let mut files = entries(db, id)?;
    let mut report = Report {
        folder: j.folder.clone(),
        originals_kept: j.originals_kept.clone(),
        leftovers: leftovers(&j.folder)?,
        skipped: files.iter().filter(|f| f.kind == "skipped").map(|f| f.original.clone()).collect(),
    };
    if j.state == "done" {
        report.skipped.extend(files.iter().filter(|f| f.state == "kept").map(|f| f.original.clone()));
        return Ok(report);
    }
    active(cancel)?;
    job_state(db, id, "copying")?;
    let publish = if fat(&j.format) { Publish::Exclusive } else { publish };
    let mut copying = Copying { db, job: &j, cancel, progress, checkpoint, bytes: 0, publish };
    let result = (|| {
        for f in &mut files {
            match f.kind.as_str() {
                "skipped" | "manifest" => (),
                "dir" => owned(f, &j.folder.join(&f.path))?,
                _ => copying.ensure(f)?,
            }
        }
        for f in files.iter().rev().filter(|f| f.kind == "dir") {
            active(cancel)?;
            folder_time(f, &j.folder.join(&f.path), fat(&j.format))?;
        }
        copying.manifest(&mut files)?;
        active(cancel)?;
        if !j.keep {
            if !connected(&j) {
                return Err("The archive drive was disconnected.".into());
            }
            report.originals_kept = durability(&j, &files, sync);
            if report.originals_kept.is_none() {
                job_state(db, id, "moving")?;
                copying.move_originals(&mut files, &mut report.skipped, trash)?;
            }
            db.execute("UPDATE archive_jobs SET originals_kept=?2 WHERE id=?1", params![id, report.originals_kept]).map_err(sql)?;
        }
        Ok(report)
    })();
    job_state(
        db,
        id,
        if result.is_ok() {
            "done"
        } else if cancel.load(Ordering::Relaxed) {
            "paused"
        } else {
            "failed"
        },
    )?;
    result
}

/// Another program may replace the copy or change the original after these checks, so the copy must stay recoverable.
fn remove_copy(
    j: &Job,
    f: &Entry,
    remaining: &mut Vec<PathBuf>,
    trash: &mut dyn FnMut(&Path) -> Result<(), String>,
) -> Result<(), String> {
    let path = j.folder.join(&f.path);
    if !present(&path)? {
        return Ok(());
    }
    if !published(f) {
        remaining.push(path);
        return Ok(());
    }
    let cancel = AtomicBool::new(false);
    if f.kind != "manifest" {
        original(f)?;
        if Some(stream(&f.original, f.kind == "link", &cancel, |_| Ok(()))?) != f.sha256 {
            return Err(format!("{} has changed.", f.original.display()));
        }
        original(f)?;
    }
    verify(f, &path, &cancel)?;
    trash(&path)
}

pub(super) fn undo(db: &Connection, id: i64, trash: &mut dyn FnMut(&Path) -> Result<(), String>) -> Result<Vec<PathBuf>, String> {
    let _lock = lock(&job(db, id)?)?;
    let j = job(db, id)?;
    if !connected(&j) {
        return Err("Reconnect the original archive drive before continuing.".into());
    }
    let mut remaining = leftovers(&j.folder)?;
    if j.state == "rolled back" {
        return Ok(remaining);
    }
    job_state(db, id, "rolling back")?;
    let mut files = entries(db, id)?;
    let mut problem = None;
    let mut retained = false;
    for f in files.iter_mut().rev() {
        if f.state == "original moved" || (f.state == "moving" && !present(&f.original)?) {
            retained = true;
            continue;
        }
        if !matches!(f.kind.as_str(), "file" | "link") || f.state == "rolled back" {
            continue;
        }
        match remove_copy(&j, f, &mut remaining, trash) {
            Ok(()) => save(db, id, f, "rolled back", None)?,
            Err(e) => problem = Some(e),
        }
    }
    if let Some(e) = problem {
        return Err(e);
    }
    if !retained {
        if let Some(f) = files.iter().find(|f| f.kind == "manifest") {
            remove_copy(&j, f, &mut remaining, trash)?;
        }
        for f in files.iter().rev().filter(|f| f.kind == "dir") {
            let dir = j.folder.join(&f.path);
            if !present(&dir)? {
                continue;
            }
            owned(f, &dir)?;
            original(f)?;
            match fs::remove_dir(&dir) {
                Ok(()) => (),
                Err(e) if e.kind() == ErrorKind::DirectoryNotEmpty => (),
                Err(e) => return Err(at(&dir)(e)),
            }
        }
    }
    job_state(db, id, "rolled back")?;
    Ok(remaining)
}
