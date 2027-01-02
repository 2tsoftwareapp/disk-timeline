//! Single files: the lists they show in, the finder of equal ones, and moving them to the trash.

use crate::actions;
use crate::db;
use crate::duplicates::{self, Copies};
use crate::files::{self, FileRow, TypeRow};
use crate::state::{Page, State, View};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::Receiver;

/// What the Files page shows.
#[derive(Default, Clone, Copy, PartialEq)]
pub(crate) enum Tab {
    #[default]
    Largest,
    Types,
    Copies,
}

/// Months a file has to be left alone to stay in the list of large ones.
pub(crate) const AGES: [i64; 4] = [0, 3, 6, 12];

/// One line of the list of equal files.
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum CopyLine {
    Group(usize),
    File(usize, usize),
}

/// The search for equal files, while it runs.
pub(crate) struct Search {
    pub(crate) stop: Arc<AtomicBool>,
    pub(crate) done: Arc<AtomicU64>,
    pub(crate) total: Arc<AtomicU64>,
    answer: Receiver<Result<Option<Vec<Copies>>, String>>,
}

impl Drop for Search {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

#[derive(Default)]
pub(crate) struct Files {
    pub(crate) tab: Tab,
    /// Index into `AGES`.
    pub(crate) age: usize,
    pub(crate) rows: Vec<FileRow>,
    /// What the files too small to list add up to, in both scans, and whether small folders are among them.
    pub(crate) rest: Option<(u64, u64, bool)>,
    /// How many files match and what they take, of which `rows` may be only the largest.
    pub(crate) matching: (u64, u64),
    /// Why there are no rows: a scan on screen was made before files were recorded.
    pub(crate) missing: bool,
    pub(crate) types: Vec<TypeRow>,
    pub(crate) search: Option<Search>,
    /// None until a search has finished.
    pub(crate) copies: Option<Vec<Copies>>,
    pub(crate) lines: Vec<CopyLine>,
    /// The file whose trash button was pressed once.
    pub(crate) confirm: Option<PathBuf>,
    pub(crate) trashed: HashSet<PathBuf>,
}

impl State {
    /// True when the page shows a list of single files that comes from the scans.
    pub(crate) fn listing_files(&self) -> bool {
        match self.page {
            Page::Changes => self.view == View::List && self.loose || self.view == View::Hot && self.hot_files,
            Page::Files => self.files.tab == Tab::Largest,
            Page::Overview | Page::Memory | Page::Apps | Page::Review | Page::Addon => false,
        }
    }

    /// Reads the files or types the page needs.
    pub(crate) fn refresh_files(&mut self) {
        self.files.confirm = None;
        self.files.rows.clear();
        self.files.rest = None;
        self.files.missing = false;
        let read = match self.page {
            Page::Changes if self.listing_files() => self.compared_files(),
            Page::Files if self.files.tab == Tab::Largest => self.largest_files(),
            Page::Files if self.files.tab == Tab::Types => self.file_types(),
            _ => Ok(()),
        };
        if let Err(e) = read {
            self.error = Some(e.to_string());
        }
    }

    fn compared_files(&mut self) -> Result<(), Box<dyn std::error::Error>> {
        let (Some(old), Some(new)) = (self.scans.get(self.old), self.scans.get(self.new)) else { return Ok(()) };
        if !(old.detailed && new.detailed) {
            self.files.missing = true;
            return Ok(());
        }
        let (old, new) = (old.id, new.id);
        let db = db::open(&self.db_path)?;
        if self.view == View::Hot {
            self.files.rows = files::grown(&db, old, new)?;
        } else if let Some(&(dir, _)) = self.trail.last() {
            let list = files::listing(&db, dir, old, new)?;
            let filter = self.filter;
            self.files.rows = list.rows;
            self.files.rows.retain(|f| filter.keeps(f.delta()));
            if filter == crate::state::Filter::Shrank {
                self.files.rows.reverse();
            }
            // The row for the rest only adds up with everything listed.
            if filter == crate::state::Filter::All && list.rest != (0, 0) {
                self.files.rest = Some((list.rest.0, list.rest.1, list.folders_in_rest));
            }
        }
        Ok(())
    }

    fn largest_files(&mut self) -> Result<(), Box<dyn std::error::Error>> {
        let Some(scan) = self.scans.last() else { return Ok(()) };
        if !scan.detailed {
            self.files.missing = true;
            return Ok(());
        }
        let before = (self.files.age > 0).then(|| scan.taken - AGES[self.files.age] * 30 * 86400);
        let db = db::open(&self.db_path)?;
        self.files.rows = files::largest(&db, scan.id, before, files::TOP_FILES)?;
        self.files.matching = files::matching(&db, scan.id, before)?;
        Ok(())
    }

    fn file_types(&mut self) -> Result<(), Box<dyn std::error::Error>> {
        self.files.types.clear();
        let Some(new) = self.scans.get(self.new).filter(|s| s.detailed) else {
            self.files.missing = !self.scans.is_empty();
            return Ok(());
        };
        // With nothing to compare against, the scan stands for both sides.
        let old = self.scans.get(self.old).filter(|s| s.detailed).unwrap_or(new);
        self.files.types = files::types(&db::open(&self.db_path)?, old.id, new.id)?;
        Ok(())
    }

    /// Whether the kinds of file on screen are compared with an older scan.
    pub(crate) fn types_compared(&self) -> bool {
        self.old != self.new && self.scans.get(self.old).is_some_and(|s| s.detailed)
    }

    pub(crate) fn set_tab(&mut self, tab: Tab) {
        self.files.tab = tab;
        self.refresh_files();
    }

    pub(crate) fn full_path(&self, file: &FileRow) -> PathBuf {
        self.root.join(file.path())
    }

    /// The first press asks, the second moves the file to the trash.
    pub(crate) fn trash_file(&mut self, path: &Path) {
        if self.in_trash(path) {
            return;
        }
        if self.files.confirm.as_deref() != Some(path) {
            self.files.confirm = Some(path.to_path_buf());
            return;
        }
        self.files.confirm = None;
        if self.page == Page::Files && self.files.tab == Tab::Copies && !self.spare_copy(path) {
            self.error = Some("This file or its other copies changed since the search. Find duplicates again.".into());
            return;
        }
        match actions::trash(path) {
            Ok(()) => {
                self.files.trashed.insert(path.to_path_buf());
                self.error = None;
                self.measure_trash();
            }
            Err(e) => self.error = Some(e),
        }
    }

    fn spare_copy(&self, path: &Path) -> bool {
        let gone = |p: &Path| self.files.trashed.contains(p) || self.in_trash(p);
        self.files.copies.iter().flatten().any(|group| group.can_drop(path, gone))
    }

    /// Looks for equal files among the large ones of the latest scan.
    pub(crate) fn find_copies(&mut self) {
        let Some(scan) = self.scans.last().filter(|s| s.detailed).map(|s| s.id) else { return };
        let (db_path, root, home, waker) = (self.db_path.clone(), self.root.clone(), self.home.clone(), self.waker.clone());
        let (stop, done, total) = (Arc::new(AtomicBool::new(false)), Arc::new(AtomicU64::new(0)), Arc::new(AtomicU64::new(0)));
        let (halt, so_far, all) = (stop.clone(), done.clone(), total.clone());
        let answer = self.background(move || {
            let files = db::open(&db_path)
                .and_then(|db| Ok(files::largest(&db, scan, None, usize::MAX >> 1)?))
                .map_err(|e| e.to_string())?;
            // One in the trash is no copy to keep, so it must not make the last real one look spare.
            let paths = files.iter().map(|f| root.join(f.path())).filter(|p| !crate::desktop::in_trash(p, &home)).collect();
            Ok(duplicates::find(paths, &halt, &mut |settled, of| {
                so_far.store(settled, Ordering::Relaxed);
                all.store(of, Ordering::Relaxed);
                if let Some(wake) = &waker {
                    wake();
                }
            }))
        });
        self.files.copies = None;
        self.files.lines.clear();
        self.files.search = Some(Search { stop, done, total, answer });
    }

    pub(crate) fn stop_search(&mut self) {
        self.files.search = None;
    }

    /// True when the page has to be drawn again.
    pub(crate) fn poll_search(&mut self) -> bool {
        let Some(search) = &self.files.search else { return false };
        if let Ok(found) = search.answer.try_recv() {
            self.files.search = None;
            match found {
                Ok(Some(copies)) => self.show_copies(copies),
                Ok(None) => {}
                Err(e) => self.error = Some(e),
            }
        }
        true
    }

    pub(crate) fn show_copies(&mut self, copies: Vec<Copies>) {
        self.files.lines = copies
            .iter()
            .enumerate()
            .flat_map(|(g, c)| std::iter::once(CopyLine::Group(g)).chain((0..c.paths.len()).map(move |i| CopyLine::File(g, i))))
            .collect();
        self.files.copies = Some(copies);
    }

    /// How many of a group are still there.
    pub(crate) fn left(&self, group: &Copies) -> usize {
        group.paths.iter().filter(|p| !self.files.trashed.contains(*p)).count()
    }
}
