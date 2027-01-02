//! The selection belongs to the current scan. A transfer belongs to the journal.

use super::Tab;
use crate::archive::{self, Found, Preview, Report, Unfinished};
use crate::state::{Page, State};
use crate::ui::chooser::Chooser;
use crate::{actions, db, disk};
use rune::TextEdit;
use rusqlite::Connection;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::{Duration, Instant};

type Trash = fn(&Path) -> Result<(), String>;
type Resume = fn(&Connection, i64, &AtomicBool, &mut dyn FnMut(Option<u64>, &Path), &mut dyn FnMut(&Path) -> Result<(), String>) -> Result<Report, String>;
type Undo = fn(&Connection, i64, &mut dyn FnMut(&Path) -> Result<(), String>) -> Result<Vec<PathBuf>, String>;

#[derive(Clone, Copy)]
pub(crate) struct Engine {
    pub(crate) check: fn(&[PathBuf], &Path) -> Result<Preview, String>,
    pub(crate) prepare: fn(&Connection, &[PathBuf], &Path, bool) -> Result<i64, String>,
    pub(crate) resume: Resume,
    pub(crate) undo: Undo,
    pub(crate) search: fn(&Connection, &str) -> Result<Vec<Found>, String>,
    pub(crate) reconnect: fn(&Connection, &Path) -> Result<(), String>,
    pub(crate) unfinished: fn(&Connection) -> Result<Vec<Unfinished>, String>,
    pub(crate) trash: Trash,
    pub(crate) disks: fn() -> Vec<PathBuf>,
}

fn disks() -> Vec<PathBuf> {
    disk::disks().into_iter().chain(archive::drives()).collect()
}

impl Default for Engine {
    fn default() -> Self {
        Self {
            check: archive::check, prepare: archive::prepare, resume: archive::resume, undo: archive::roll_back,
            search: archive::search, reconnect: archive::reconnect, unfinished: archive::unfinished,
            trash: actions::trash, disks,
        }
    }
}

#[derive(Default, Clone, Copy, PartialEq)]
pub(crate) enum Section {
    #[default]
    New,
    Jobs,
    Search,
}

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Pick {
    Source,
    Destination,
    Reconnect,
}

pub(crate) struct Picker {
    pub(crate) purpose: Pick,
    pub(crate) folder: Chooser,
    pub(crate) files: Vec<String>,
    pub(crate) disks: Vec<PathBuf>,
}

/// The watch chooser only lists folders. Also list files when choosing a source.
fn browse(dir: PathBuf, purpose: Pick, hidden: bool, disks: Vec<PathBuf>) -> Picker {
    let mut files = Vec::new();
    let folders = if purpose == Pick::Source {
        read_sources(&dir, hidden, &mut files)
    } else {
        actions::subfolders(&dir)
    };
    let mut folder = Chooser { dir, hidden, folders, reading: None };
    // Filter once here, since virtual rows need direct access by index.
    if folder.folders.is_ok() {
        folder.folders = Ok(folder.shown().into_iter().cloned().collect());
    }
    Picker { purpose, folder, files, disks }
}

fn read_sources(dir: &Path, hidden: bool, files: &mut Vec<String>) -> Result<Vec<String>, String> {
    let mut folders = Vec::new();
    let error = |e| format!("Cannot read {}. {e}", dir.display());
    for entry in std::fs::read_dir(dir).map_err(error)? {
        let entry = entry.map_err(error)?;
        let name = entry.file_name().into_string().map_err(|_| "A file name cannot be shown as text.")?;
        if !hidden && name.starts_with('.') { continue; }
        if entry.file_type().map_err(error)?.is_dir() { folders.push(name); } else { files.push(name); }
    }
    folders.sort_by_cached_key(|s| s.to_lowercase());
    files.sort_by_cached_key(|s| s.to_lowercase());
    Ok(folders)
}

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Work {
    Load,
    Browse,
    Check,
    Search,
    Reconnect,
    Copy,
    Undo,
}

enum Answer {
    Jobs(Vec<Unfinished>),
    Picker(Picker),
    Checked(Preview),
    Found(Vec<Found>),
    Connected,
    Finished(Finished),
}

pub(crate) enum Finished {
    Copied(Report, bool),
    /// Copies left on the drive, and originals that had already moved.
    Undone(Vec<PathBuf>, Vec<PathBuf>),
}

#[derive(Default)]
pub(crate) struct Archive {
    pub(crate) engine: Engine,
    pub(crate) section: Section,
    pub(crate) picker: Option<Picker>,
    pub(crate) sources: Vec<PathBuf>,
    pub(crate) destination: Option<PathBuf>,
    pub(crate) trash_originals: bool,
    pub(crate) preview: Option<Preview>,
    pub(crate) jobs: Vec<Unfinished>,
    pub(crate) confirm: Option<i64>,
    pub(crate) query: TextEdit,
    pub(crate) found: Vec<Found>,
    pub(crate) error: Option<String>,
    pub(crate) finished: Option<Finished>,
    pub(crate) current: Option<(Option<u64>, PathBuf)>,
    pub(crate) cancel: Arc<AtomicBool>,
    progress: Option<Receiver<(Option<u64>, PathBuf)>>,
    pending: Option<(Work, Receiver<Result<Answer, String>>)>,
    context: Option<(PathBuf, Option<i64>)>,
}

impl Drop for Archive {
    fn drop(&mut self) {
        // A worker can outlive the window. Stop at the next journal checkpoint.
        self.stop();
    }
}

impl Archive {
    pub(crate) fn busy(&self) -> bool {
        self.pending.is_some()
    }

    pub(crate) fn work(&self) -> Option<Work> {
        self.pending.as_ref().map(|p| p.0)
    }

    fn writing(&self) -> bool {
        matches!(self.work(), Some(Work::Copy | Work::Undo | Work::Reconnect))
    }

    /// Drop stale reads without losing the only handle to a running transfer.
    pub(super) fn leave(&mut self) {
        self.confirm = None;
        self.picker = None;
        self.context = None;
        self.preview = None;
        if !self.writing() { self.pending = None; }
    }

    pub(crate) fn stop(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

fn open(path: &Path) -> Result<Connection, String> {
    db::open(path).map_err(|e| format!("Cannot open the archive history. {e}"))
}

impl State {
    pub(super) fn open_archive(&mut self) {
        let a = &mut self.review.archive;
        let context = (self.root.clone(), self.scans.last().map(|s| s.id));
        if a.context.as_ref().is_some_and(|old| old != &context) {
            a.sources.clear();
            a.destination = None;
            a.trash_originals = false;
        }
        a.context = Some(context);
        if a.writing() { return; }
        a.picker = None;
        a.confirm = None;
        a.error = None;
        a.preview = None;
        if a.section == Section::Search {
            self.search_archive();
        } else {
            self.load_archives();
        }
    }

    fn archive_work(&mut self, work: Work, run: impl FnOnce() -> Result<Answer, String> + Send + 'static) {
        let answer = self.background(run);
        self.review.archive.pending = Some((work, answer));
        self.review.archive.confirm = None;
    }

    fn load_archives(&mut self) {
        self.review.archive.jobs.clear();
        let path = self.db_path.clone();
        let list = self.review.archive.engine.unfinished;
        self.archive_work(Work::Load, move || list(&open(&path)?).map(Answer::Jobs));
    }

    pub(crate) fn archive_section(&mut self, section: Section) {
        let a = &mut self.review.archive;
        if a.writing() { return; }
        a.section = section;
        a.picker = None;
        a.error = None;
        a.finished = None;
        a.confirm = None;
        a.pending = None;
        match section {
            Section::New => self.check_archive(),
            Section::Jobs => self.load_archives(),
            Section::Search => self.search_archive(),
        }
    }

    pub(crate) fn browse_archive(&mut self, dir: PathBuf, purpose: Pick, hidden: bool) {
        let a = &mut self.review.archive;
        if a.writing() { return; }
        a.picker = None;
        a.error = None;
        let disks = a.engine.disks;
        self.archive_work(Work::Browse, move || Ok(Answer::Picker(browse(dir, purpose, hidden, disks()))));
    }

    pub(crate) fn choose_archive(&mut self, path: PathBuf, purpose: Pick) {
        let a = &mut self.review.archive;
        if a.writing() { return; }
        a.picker = None;
        match purpose {
            Pick::Source => if !a.sources.contains(&path) { a.sources.push(path); },
            Pick::Destination => a.destination = Some(path),
            Pick::Reconnect => {
                let db = self.db_path.clone();
                let reconnect = a.engine.reconnect;
                return self.archive_work(Work::Reconnect, move || reconnect(&open(&db)?, &path).map(|_| Answer::Connected));
            }
        }
        self.check_archive();
    }

    pub(crate) fn check_archive(&mut self) {
        let a = &mut self.review.archive;
        if a.writing() { return; }
        a.error = None;
        a.preview = None;
        a.pending = None;
        let Some(destination) = a.destination.clone().filter(|_| !a.sources.is_empty()) else { return };
        let sources = a.sources.clone();
        let check = a.engine.check;
        self.archive_work(Work::Check, move || check(&sources, &destination).map(Answer::Checked));
    }

    pub(crate) fn search_archive(&mut self) {
        let a = &mut self.review.archive;
        if a.writing() { return; }
        a.error = None;
        a.found.clear();
        let path = self.db_path.clone();
        let query = a.query.text.clone();
        let search = a.engine.search;
        self.archive_work(Work::Search, move || search(&open(&path)?, &query).map(Answer::Found));
    }

    /// A retry must use the saved sources and the original choice about the Trash.
    pub(crate) fn run_archive(&mut self, job: Option<i64>) {
        let a = &mut self.review.archive;
        if a.busy() { return; }
        let keep = if let Some(id) = job {
            let Some(saved) = a.jobs.iter().find(|j| j.id == id && j.state != "rolling back") else { return };
            saved.keep
        } else {
            if a.preview.as_ref().is_none_or(|p| p.bytes > p.free) { return; }
            !a.trash_originals
        };
        let mut engine = a.engine;
        let sources = a.sources.clone();
        let destination = a.destination.clone();
        a.cancel = Arc::default();
        let cancel = a.cancel.clone();
        let (send, progress) = channel();
        a.progress = Some(progress);
        a.current = None;
        a.error = None;
        let path = self.db_path.clone();
        let wake = self.waker.clone();
        self.archive_work(Work::Copy, move || {
            let db = open(&path)?;
            let id = match job {
                Some(id) => id,
                None => (engine.prepare)(&db, &sources, destination.as_deref().ok_or("Choose an archive drive.")?, keep)?,
            };
            let mut last = None;
            let mut progress = |bytes: Option<u64>, file: &Path| {
                // The change from copying to checking must show even when it comes right after a copied block.
                let recent = |(t, copying): (Instant, bool)| copying == bytes.is_some() && t.elapsed() < Duration::from_millis(50);
                if last.is_some_and(recent) { return; }
                last = Some((Instant::now(), bytes.is_some()));
                let _ = send.send((bytes, file.to_owned()));
                if let Some(wake) = &wake { wake(); }
            };
            let report = (engine.resume)(&db, id, &cancel, &mut progress, &mut engine.trash)?;
            Ok(Answer::Finished(Finished::Copied(report, keep)))
        });
    }

    pub(crate) fn undo_archive(&mut self, id: i64) {
        let a = &mut self.review.archive;
        if a.busy() || !a.jobs.iter().any(|j| j.id == id) { return; }
        if a.confirm != Some(id) { return a.confirm = Some(id); }
        a.error = None;
        let path = self.db_path.clone();
        let mut engine = a.engine;
        self.archive_work(Work::Undo, move || {
            let db = open(&path)?;
            let left = (engine.undo)(&db, id, &mut engine.trash)?;
            Ok(Answer::Finished(Finished::Undone(left, archive::moved_originals(&db, id)?)))
        });
    }

    pub(super) fn poll_archive(&mut self) -> bool {
        let a = &mut self.review.archive;
        let shown = self.page == Page::Review && self.review.tab == Tab::Archive && !self.show_trash;
        if !shown && a.context.is_some() { a.leave(); }
        if shown && a.context.as_ref().is_none_or(|(root, scan)| *root != self.root || *scan != self.scans.last().map(|s| s.id)) {
            self.open_archive();
            return true;
        }
        let Some((work, answer)) = &a.pending else { return false };
        let progress = a.progress.as_ref().and_then(|p| p.try_iter().last());
        let changed = progress.is_some();
        if changed { a.current = progress; }
        let result = match answer.try_recv() {
            Err(TryRecvError::Empty) => return changed,
            Err(TryRecvError::Disconnected) => Err("The archive stopped before it finished.".into()),
            Ok(result) => result,
        };
        let work = *work;
        a.pending = None;
        a.progress = None;
        if work == Work::Copy {
            a.preview = None;
            a.trash_originals = false;
        }
        match result {
            Ok(Answer::Jobs(jobs)) => {
                a.jobs = jobs;
                if !a.jobs.is_empty() && a.finished.is_none() { a.section = Section::Jobs; }
                if a.section == Section::New && a.finished.is_none() && a.error.is_none() { self.check_archive(); }
            }
            Ok(Answer::Picker(picker)) => a.picker = Some(picker),
            Ok(Answer::Checked(preview)) => a.preview = Some(preview),
            Ok(Answer::Found(found)) => a.found = found,
            Ok(Answer::Connected) => {
                let section = a.section;
                if shown { self.archive_section(section); }
            }
            Ok(Answer::Finished(done)) => {
                if matches!(done, Finished::Copied(..)) {
                    a.sources.clear();
                    a.destination = None;
                }
                a.finished = Some(done);
            }
            Err(e) => {
                a.error = Some(e);
                if work == Work::Load { a.section = Section::Jobs; }
                if matches!(work, Work::Copy | Work::Undo) && shown { self.load_archives(); }
            }
        }
        true
    }
}
