//! The rules apply to every watched folder. Only the folder on screen can be selected.

use crate::cleaning::{self, Cleaning, Entry, Item, Rule};
use crate::db;
use crate::state::{Page, State};
use rune::TextEdit;
use rusqlite::Connection;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::{Duration, Instant};

#[path = "archive.rs"]
pub(crate) mod archive;

const CONFIRM: Duration = Duration::from_secs(5);
type Trash = fn(&Path) -> Result<Option<PathBuf>, String>;

#[derive(Default, Clone, Copy, PartialEq)]
pub(crate) enum Tab {
    #[default]
    Queue,
    Rules,
    History,
    Archive,
}

pub(crate) enum Action {
    Load,
    Save(Rule),
    Add(String),
    Remove(String),
    Dismiss(i64),
    Never(i64),
    Move(Vec<i64>),
    Restore(i64),
}

pub(crate) enum History {
    Run(i64, String, u64),
    Folder(Entry),
}

#[derive(Default)]
pub(crate) struct Results {
    pub(crate) rules: Vec<Rule>,
    pub(crate) missing: bool,
    pub(crate) waiting: Vec<Item>,
    pub(crate) total: u64,
    pub(crate) failed: Vec<Item>,
    pub(crate) history: Vec<History>,
    pub(crate) refusal: Option<String>,
    pub(crate) undo_error: Option<(i64, String)>,
}

struct Pending {
    root: PathBuf,
    scan: Option<i64>,
    answer: Receiver<Result<Results, String>>,
    progress: Receiver<usize>,
    added: Option<String>,
}

#[derive(Default)]
pub(crate) struct Review {
    pub(crate) tab: Tab,
    pub(crate) archive: archive::Archive,
    pub(crate) results: Results,
    pub(crate) pattern: TextEdit,
    pub(crate) selected: HashSet<i64>,
    pub(crate) selected_bytes: u64,
    pub(crate) confirm: Option<Instant>,
    pub(crate) moving: Option<(usize, usize)>,
    pub(crate) error: Option<String>,
    pub(crate) trash: Option<Trash>,
    pending: Option<Pending>,
    reload: bool,
}

impl Review {
    pub(crate) fn busy(&self) -> bool {
        self.pending.is_some()
    }

    pub(crate) fn show(&mut self, tab: Tab) {
        self.confirm = None;
        self.tab = tab;
    }

    pub(crate) fn select(&mut self, id: i64, bytes: u64) {
        self.confirm = None;
        if self.selected.remove(&id) {
            self.selected_bytes -= bytes;
        } else {
            self.selected.insert(id);
            self.selected_bytes += bytes;
        }
    }

    fn clear_selection(&mut self) {
        self.confirm = None;
        self.selected.clear();
        self.selected_bytes = 0;
    }

    pub(crate) fn select_all(&mut self) {
        self.confirm = None;
        if self.selected.len() == self.results.waiting.len() {
            self.clear_selection();
        } else {
            self.selected.extend(self.results.waiting.iter().map(|i| i.id));
            self.selected_bytes = self.results.total;
        }
    }
}

/// Keep the original run total even after some folders have been put back.
fn history(db: &Connection) -> Result<Vec<History>, String> {
    let entries = cleaning::history(db)?;
    let mut rows = Vec::new();
    let mut runs = entries.into_iter().peekable();
    while let Some(first) = runs.peek() {
        let run = first.run;
        let date = db.query_row("SELECT strftime('%Y-%m-%d %H:%M', ?1, 'unixepoch', 'localtime')", [first.time], |row| row.get(0))
            .map_err(|e| format!("Cannot read the date of this move. {e}"))?;
        let at = rows.len();
        let mut total = 0;
        while let Some(entry) = runs.next_if(|e| e.run == run) {
            if entry.state != "failed" { total += entry.bytes; }
            rows.push(History::Folder(entry));
        }
        rows.insert(at, History::Run(run, date, total));
    }
    Ok(rows)
}

fn run(
    db: &Connection, home: &Path, root: &Path, scan: Option<i64>, action: Action, mut trash: Trash, progress: &dyn Fn(usize),
) -> Result<Results, String> {
    let mut results = Results { missing: !root.is_dir(), ..Results::default() };
    let evaluate = matches!(action, Action::Load | Action::Save(_) | Action::Add(_) | Action::Remove(_));
    if !matches!(action, Action::Load) || !results.missing || home.is_dir() {
        let mut cleaner = Cleaning::new(db, home)?;
        match action {
            Action::Load => {}
            Action::Save(rule) => cleaner.save_rule(&rule)?,
            Action::Add(name) => {
                let rule = Rule { name, preset: false, enabled: true, days: 30, bytes: 100 << 20 };
                results.refusal = if cleaning::rules(db)?.iter().any(|r| r.name == rule.name) {
                    Some("This rule is already listed.".into())
                } else {
                    cleaner.save_rule(&rule).err()
                };
            }
            Action::Remove(name) => cleaning::remove_pattern(db, &name)?,
            Action::Dismiss(id) => cleaning::dismiss(db, id)?,
            Action::Never(id) => cleaning::never(db, id)?,
            Action::Move(ids) => {
                cleaner.progress = Some(progress);
                cleaner.approve(&ids, &mut trash)?;
            }
            Action::Restore(id) => {
                if let Err(e) = cleaner.restore(id) { results.undo_error = Some((id, e)); }
            }
        }
        if evaluate && results.refusal.is_none() { cleaner.evaluate()?; }
    }
    results.rules = cleaning::rules(db)?;
    results.history = history(db)?;
    if !results.missing {
        for item in cleaning::queue(db)? {
            if item.root != root || Some(item.scan) != scan { continue; }
            match item.state.as_str() {
                "waiting" => {
                    results.total += item.bytes;
                    results.waiting.push(item);
                }
                "failed" => results.failed.push(item),
                _ => {}
            }
        }
    }
    Ok(results)
}

impl State {
    pub(crate) fn show_review(&mut self, tab: Tab) {
        self.review.show(tab);
        if tab == Tab::Archive {
            self.open_archive();
        } else {
            self.review.archive.leave();
        }
    }

    /// An evaluation writes the queue. Let it finish before starting its replacement.
    pub(crate) fn open_review(&mut self) {
        if self.review.tab == Tab::Archive { self.open_archive(); }
        self.review.results = Results::default();
        self.review.clear_selection();
        self.review.moving = None;
        self.review.reload = self.review.busy();
        if !self.review.reload { self.review_action(Action::Load); }
    }

    pub(crate) fn add_pattern(&mut self) {
        self.review_action(Action::Add(self.review.pattern.text.clone()));
    }

    pub(crate) fn move_folders(&mut self) {
        if self.review.busy() || self.review.selected.is_empty() { return; }
        match self.review.confirm {
            None => {
                self.review.confirm = Some(Instant::now());
                // Wake an idle window when the button should go back to its first label.
                self.background(|| std::thread::sleep(CONFIRM));
                return;
            }
            Some(at) if at.elapsed() < Duration::from_secs(1) => return,
            Some(at) if at.elapsed() >= CONFIRM => return self.review.confirm = None,
            Some(_) => {}
        }
        let ids = self.review.results.waiting.iter().filter(|i| self.review.selected.contains(&i.id)).map(|i| i.id).collect();
        self.review_action(Action::Move(ids));
    }

    pub(crate) fn review_action(&mut self, action: Action) {
        if self.review.busy() { return; }
        self.review.error = None;
        self.review.confirm = None;
        if let Action::Move(ids) = &action {
            self.review.moving = Some((0, ids.len()));
            self.review.clear_selection();
        }
        let added = match &action { Action::Add(name) => Some(name.clone()), _ => None };
        let (db_path, home, root) = (self.db_path.clone(), self.home.clone(), self.root.clone());
        let scan = self.scans.last().map(|s| s.id);
        let trash = self.review.trash.unwrap_or(cleaning::trash_with_place);
        let (send, progress) = channel();
        let waker = self.waker.clone();
        let answer = self.background(move || {
            let db = db::open(&db_path).map_err(|e| format!("Cannot open the scan history. {e}"))?;
            run(&db, &home, &root, scan, action, trash, &|i| {
                let _ = send.send(i);
                if let Some(wake) = &waker { wake(); }
            })
        });
        self.review.pending = Some(Pending { root: self.root.clone(), scan, answer, progress, added });
    }

    pub(crate) fn poll_review(&mut self) -> bool {
        let mut changed = self.poll_archive();
        let r = &mut self.review;
        if r.confirm.is_some_and(|at| at.elapsed() >= CONFIRM || self.page != Page::Review || self.show_trash) {
            r.confirm = None;
            changed = true;
        }
        let Some(job) = &r.pending else { return changed };
        if let (Some((current, _)), Some(i)) = (&mut r.moving, job.progress.try_iter().last()) {
            *current = i;
            changed = true;
        }
        let answer = match job.answer.try_recv() {
            Err(TryRecvError::Empty) => return changed,
            Err(TryRecvError::Disconnected) => Err("The review stopped before it finished.".into()),
            Ok(answer) => answer,
        };
        let job = r.pending.take().unwrap();
        r.moving = None;
        if self.page != Page::Review { return changed; }
        if r.reload || job.root != self.root || job.scan != self.scans.last().map(|s| s.id) {
            self.open_review();
            return true;
        }
        match answer {
            Ok(results) => {
                if results.refusal.is_none() && job.added.as_ref() == Some(&r.pattern.text) {
                    r.pattern = TextEdit::default();
                }
                if !r.selected.is_empty() {
                    let selected = std::mem::take(&mut r.selected);
                    r.selected_bytes = 0;
                    for item in &results.waiting {
                        if selected.contains(&item.id) { r.select(item.id, item.bytes); }
                    }
                }
                r.results = results;
            }
            Err(e) => r.error = Some(e),
        }
        true
    }
}
