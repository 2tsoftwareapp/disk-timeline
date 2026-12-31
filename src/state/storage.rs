//! The selected scans own the app rows. Only a fresh tool reading can offer removal.

use crate::apps::{self, Installed, Usage};
use crate::db::{self, Stored};
use crate::recording::{Readings, Sources, TIMEOUT, Tool};
use crate::state::{Page, State};
use crate::tools::{Item, Reading, Removal, ToolState};
use rusqlite::Connection;
use std::cmp::Reverse;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, TryRecvError};

#[derive(Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Tab {
    #[default]
    Apps,
    Docker,
    Models,
    Wsl,
}

pub(crate) struct App {
    pub usage: Usage,
    pub change: Option<i64>,
    pub gone: bool,
}

pub(crate) struct Group {
    pub title: &'static str,
    pub note: Option<String>,
    pub items: Vec<Item>,
}

type Groups = BTreeMap<Tab, Vec<Group>>;
type Pair = (i64, i64);

#[derive(Default)]
pub(crate) struct History {
    pub apps: Vec<App>,
    pub largest: u64,
    pub error: Option<String>,
    before: HashMap<String, HashMap<String, u64>>,
    saved: Groups,
}

impl History {
    pub(crate) fn change(&self, item: &Item) -> Option<i64> {
        let row = &item.stored;
        let old = self.before.get(&row.source)?.get(&row.id)?;
        item.size_known.then(|| row.bytes as i64 - *old as i64)
    }
}

type Job<T> = Option<Receiver<Result<T, String>>>;

pub(crate) struct Storage {
    pub sources: Sources,
    pub remove: fn(Removal) -> Result<(), String>,
    root: PathBuf,
    scans: Option<Pair>,
    pub tab: Tab,
    pub growth: bool,
    pub leftovers: bool,
    pub gone: Vec<usize>,
    pub open: Option<usize>,
    pub history: History,
    pub groups: Groups,
    pub message: Option<String>,
    pub confirm: Option<(String, Removal)>,
    loading: Job<History>,
    reading: Job<Groups>,
    removing: Job<()>,
    discard_removal: bool,
}

fn remove(action: Removal) -> Result<(), String> {
    if cfg!(test) {
        return Err("Removal is off in tests.".into());
    }
    match action {
        Removal::Command(command) => command.run(),
        Removal::Trash(path) => crate::actions::trash(&path),
    }
}

impl Default for Storage {
    fn default() -> Self {
        Self {
            sources: Sources::default(), remove, root: PathBuf::new(), scans: None, tab: Tab::Apps,
            growth: false, leftovers: false, gone: Vec::new(), open: None, history: History::default(), groups: Groups::new(),
            message: None, confirm: None, loading: None, reading: None, removing: None, discard_removal: false,
        }
    }
}

fn saved_apps(rows: &[Stored]) -> Vec<Usage> {
    rows.iter().filter(|r| r.source == "app").map(|r| Usage {
        id: r.id.clone(), name: r.name.clone(), bytes: r.bytes, folders: Vec::new(),
    }).collect()
}

/// Old scans may predate app rows. Use the same owners on both sides in that case.
fn app_rows(db: &Connection, home: &Path, (old, new): Pair, sources: Sources, rows: &[Stored], then: &[Stored]) -> Result<Vec<App>, String> {
    let current = apps::load_installed(db, new)?;
    let previous = apps::previous(db, new)?;
    let saved = saved_apps(rows);
    let mut owners: Vec<Installed> = if current.is_empty() && saved.is_empty() {
        (sources.installed)(home)?
    } else {
        current.clone()
    };
    owners.extend_from_slice(&previous);
    let mut usage = apps::usage(db, new, home, &owners)?;
    if !saved.is_empty() {
        // A later pruning may have folded a small folder into its parent. Keep the original sizes.
        let mut folders: HashMap<_, _> = usage.into_iter().map(|u| (u.id, u.folders)).collect();
        usage = saved.into_iter().map(|mut app| {
            app.folders = folders.remove(&app.id).unwrap_or_default();
            app
        }).collect();
    }
    let gone: HashSet<_> = apps::leftovers(&previous, Some(&current), &usage).into_iter().map(|u| u.id).collect();
    let mut before = saved_apps(then);
    if old != new && before.is_empty() {
        before = apps::usage(db, old, home, &owners)?;
    }
    let known: HashSet<_> = before.iter().map(|u| &u.id).collect();
    let changes: HashMap<_, _> = apps::growth(&before, &usage).into_iter()
        .filter(|g| known.contains(&g.id)).map(|g| (g.id.clone(), g.delta())).collect();
    Ok(usage.into_iter().map(|usage| App {
        change: changes.get(&usage.id).copied(), gone: gone.contains(&usage.id), usage,
    }).collect())
}

fn history(path: &Path, home: &Path, pair: Pair, live: bool, sources: Sources) -> Result<History, String> {
    let db = db::open(path).map_err(|e| format!("Could not open the history: {e}"))?;
    let items = |id| db::items(&db, id).map_err(|e| format!("Could not read this scan: {e}"));
    let rows = items(pair.1)?;
    let then = if pair.0 == pair.1 { vec![] } else { items(pair.0)? };
    // An unreadable inventory does not invalidate measurements from other tools.
    let mut history = History::default();
    match app_rows(&db, home, pair, sources, &rows, &then) {
        Ok(apps) => {
            // “Other” is most of a disk. Against it every app's bar would look empty.
            history.largest = apps.iter().filter(|a| !matches!(a.usage.id.as_str(), apps::OTHER | apps::MACOS))
                .map(|a| a.usage.bytes).max().unwrap_or(0);
            history.apps = apps;
        }
        Err(e) => history.error = Some(e),
    }
    for row in then.into_iter().filter(|r| r.source != "app" && r.source != "installed") {
        history.before.entry(row.source).or_default().insert(row.id, row.bytes);
    }
    if !live {
        let mut reports = Readings::new();
        for stored in rows {
            let tool = match stored.source.as_str() {
                "docker disk" => Tool::Disk,
                "docker image" | "docker container" | "docker volume" | "docker build cache" => Tool::Docker,
                "ollama" => Tool::Ollama,
                "hugging face" => Tool::HuggingFace,
                "lm studio" => Tool::LmStudio,
                "wsl" => Tool::Wsl,
                _ => continue,
            };
            let report = reports.entry(tool).or_insert_with(|| Reading { state: ToolState::Ready, items: vec![] });
            report.items.push(Item { stored, size_known: true, created: None, last_used: None, dangling: None, unused: None, removal: None });
        }
        history.saved = groups(reports);
    }
    Ok(history)
}

fn groups(reports: Readings) -> Groups {
    let mut groups = Groups::new();
    for (tool, report) in reports {
        let (tab, title) = match tool {
            Tool::Docker => (Tab::Docker, "Docker"),
            Tool::Disk => (Tab::Docker, "Disk image"),
            Tool::Ollama => (Tab::Models, "Ollama"),
            Tool::HuggingFace => (Tab::Models, "Hugging Face"),
            Tool::LmStudio => (Tab::Models, "LM Studio"),
            Tool::Wsl => (Tab::Wsl, "WSL"),
        };
        if report.state == ToolState::NotInstalled {
            continue;
        }
        let list = groups.entry(tab).or_default();
        let note = match report.state {
            ToolState::NotRunning => Some(format!("{title} is not running. Start it to see what it holds.")),
            ToolState::Failed(e) => Some(e),
            _ if tool == Tool::Docker => {
                let mut by_source = HashMap::<String, Vec<Item>>::new();
                for mut item in report.items {
                    if !matches!(item.stored.source.as_str(), "docker image" | "docker container") {
                        item.removal = None;
                    }
                    by_source.entry(item.stored.source.clone()).or_default().push(item);
                }
                for (source, title) in [("docker image", "Images"), ("docker container", "Containers"),
                    ("docker volume", "Volumes"), ("docker build cache", "Build cache")] {
                    let items = by_source.remove(source).unwrap_or_default();
                    let note = (source == "docker volume").then(|| "Volumes hold your data. Remove them in Docker.".into());
                    list.push(Group { title, note, items });
                }
                continue;
            }
            _ if tool == Tool::Disk => Some("This disk does not shrink by itself.".into()),
            _ => None,
        };
        list.push(Group { title, note, items: report.items });
    }
    groups
}

impl Storage {
    pub(crate) fn busy(&self) -> bool {
        self.loading.is_some() || self.reading.is_some() || self.removing.is_some()
    }

    pub(crate) fn removing(&self) -> bool {
        self.removing.is_some()
    }

    pub(crate) fn loading(&self) -> bool {
        self.loading.is_some()
    }

    pub(crate) fn sort(&mut self, growth: bool) {
        self.growth = growth;
        self.open = None;
        self.history.apps.sort_by_key(|a| {
            let last = matches!(a.usage.id.as_str(), apps::OTHER | apps::MACOS);
            (last, Reverse(if growth { a.change } else { None }), Reverse(a.usage.bytes))
        });
        self.gone = self.history.apps.iter().enumerate().filter_map(|(i, a)| a.gone.then_some(i)).collect();
    }

    pub(crate) fn select(&mut self, tab: Tab) {
        self.tab = tab;
        self.open = None;
        self.confirm = None;
    }
}

fn take<T>(job: &mut Job<T>) -> Option<Result<T, String>> {
    let result = match job.as_ref()?.try_recv() {
        Err(TryRecvError::Empty) => return None,
        Err(TryRecvError::Disconnected) => Err("The background task stopped unexpectedly.".into()),
        Ok(result) => result,
    };
    *job = None;
    Some(result)
}

impl State {
    fn storage_pair(&self) -> Option<Pair> {
        Some((self.scans.get(self.old)?.id, self.scans.get(self.new)?.id))
    }

    pub(crate) fn live_tools(&self) -> bool {
        self.scans.is_empty() || self.new + 1 == self.scans.len()
    }

    pub(crate) fn storage_matches(&self) -> bool {
        self.storage.root == self.root && self.storage.scans == self.storage_pair()
    }

    pub(crate) fn open_storage(&mut self) {
        let pair = self.storage_pair();
        let live = self.live_tools();
        let sources = self.storage.sources;
        let same = self.storage.root == self.root;
        self.storage = Storage {
            root: self.root.clone(), scans: pair, sources, remove: self.storage.remove,
            // Keep the lock until an in-flight removal finishes, even across a change of range.
            discard_removal: self.storage.removing.is_some() && (!self.storage_matches() || self.storage.discard_removal),
            removing: self.storage.removing.take(), growth: self.storage.growth,
            tab: if same { self.storage.tab } else { Tab::Apps },
            ..Storage::default()
        };
        if !self.home.starts_with(&self.root) {
            self.storage.history.error = Some("Choose Home to see apps and tools.".into());
            return;
        }
        if let Some(pair) = pair {
            let (path, home) = (self.db_path.clone(), self.home.clone());
            self.storage.loading = Some(self.background(move || history(&path, &home, pair, live, sources)));
        }
        if live && self.storage.removing.is_none() {
            self.read_tools();
        }
    }

    fn read_tools(&mut self) {
        let (home, sources) = (self.home.clone(), self.storage.sources);
        self.storage.reading = Some(self.background(move || Ok(groups(sources.readings(&home, TIMEOUT)))));
    }

    pub(crate) fn remove_storage_item(&mut self) {
        if self.storage.busy() || !self.storage_matches() || !self.live_tools() {
            return;
        }
        let Some((_, action)) = self.storage.confirm.take() else { return };
        let run = self.storage.remove;
        self.storage.message = None;
        self.storage.discard_removal = false;
        self.storage.removing = Some(self.background(move || run(action)));
    }

    pub(crate) fn poll_storage(&mut self) -> bool {
        let active = self.page == Page::Apps && !self.show_trash;
        if active && !self.storage_matches() {
            self.open_storage();
            return true;
        }
        let mut changed = false;
        if let Some(result) = take(&mut self.storage.removing) {
            if active && self.live_tools() && self.home.starts_with(&self.root) {
                if !self.storage.discard_removal {
                    self.storage.message = result.err();
                }
                self.read_tools();
            }
            changed = true;
        }
        if !active {
            return changed;
        }
        if let Some(result) = take(&mut self.storage.loading) {
            match result {
                Ok(mut history) => {
                    self.storage.groups.append(&mut history.saved);
                    self.storage.history = history;
                    self.storage.sort(self.storage.growth);
                }
                Err(e) => self.storage.history.error = Some(e),
            }
            changed = true;
        }
        if let Some(result) = take(&mut self.storage.reading) {
            match result {
                Ok(groups) => self.storage.groups = groups,
                Err(e) => self.storage.message = Some(e),
            }
            changed = true;
        }
        if !self.storage.busy() && !self.storage.groups.contains_key(&self.storage.tab) {
            self.storage.tab = Tab::Apps;
        }
        changed
    }
}
