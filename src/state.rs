//! What the window knows and how input changes it.

pub(crate) mod access;
pub(crate) mod files;
pub(crate) mod memory;
pub(crate) mod review;
pub(crate) mod storage;
pub(crate) mod updates;
pub(crate) mod overview;

use rune::{Waker, Tx};
use std::collections::HashSet;
use std::path::{MAIN_SEPARATOR_STR, Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicU64;
use std::sync::atomic::Ordering;
use std::sync::mpsc::{Receiver, Sender};
use std::sync::mpsc::channel;
use std::time::Duration;
use std::time::Instant;
use crate::{Addon, EDITION};
use crate::actions;
use crate::calendar;
use crate::db;
use crate::disk;
use crate::kinds::{self, Kind};
use crate::rules;
use crate::settings::Settings;
use crate::state::access::{Access, Watch, first_time};
use crate::state::files::Files;
use crate::state::memory::Memory;
use crate::state::overview::{Group, Notice, Overview, Point, Watched};
use crate::theme::{GEIST, HAND, size};
use crate::ui::chooser::Chooser;
use crate::ui::menu::Menu;

#[derive(Clone)]
pub(crate) struct Item {
    pub(crate) key: String,
    pub(crate) change: db::Change,
    /// Only in the hot list: the way down from the root to this directory.
    pub(crate) chain: Vec<(i64, String)>,
    pub(crate) kind: Option<Kind>,
}

#[derive(Default, Clone, Copy, PartialEq)]
pub(crate) enum Page {
    /// What changed between two scans.
    #[default]
    Changes,
    /// Single files and kinds of file.
    Files,
    /// Every watched folder at once.
    Overview,
    /// Which apps hold the memory.
    Memory,
    /// What apps, Docker and AI models take.
    Apps,
    /// What can be cleaned up or archived.
    Review,
    Addon,
}

#[derive(Default, Clone, Copy, PartialEq)]
pub(crate) enum View {
    #[default]
    List,
    Map,
    /// Where the growth sits, across all levels.
    Hot,
    /// The size of the folder on screen over time.
    History,
}

#[derive(Default, Clone, Copy, PartialEq)]
pub(crate) enum Filter {
    #[default]
    All,
    Changed,
    Grew,
    Shrank,
}

impl Filter {
    pub(crate) fn keeps(self, delta: i64) -> bool {
        match self {
            Filter::All => true,
            Filter::Changed => delta != 0,
            Filter::Grew => delta > 0,
            Filter::Shrank => delta < 0,
        }
    }
}

/// The open date range dropdown. The second day pressed, or a quick range, commits it.
pub(crate) struct Picker {
    /// The left one of the two months on screen.
    pub(crate) year: i32,
    pub(crate) month: u32,
    pub(crate) from: String,
    /// None between the first and the second press of a new range.
    pub(crate) to: Option<String>,
    /// The day under the pointer, to preview the range before the second press.
    pub(crate) hover: Option<String>,
    /// False until a day is pressed.
    pub(crate) touched: bool,
}

impl Picker {
    /// The range to paint, in date order.
    pub(crate) fn shown(&self) -> (&str, &str) {
        let from = self.from.as_str();
        let to = self.to.as_deref().or(self.hover.as_deref()).unwrap_or(from);
        if from <= to { (from, to) } else { (to, from) }
    }
}

#[derive(Default)]
pub struct State {
    pub(crate) addon: Option<Box<dyn Addon>>,
    pub(crate) db_path: PathBuf,
    pub(crate) root: PathBuf,
    pub(crate) home: PathBuf,
    /// Every watched folder, home first.
    pub(crate) roots: Vec<PathBuf>,
    /// The folder chooser, while it is open.
    pub(crate) chooser: Option<Chooser>,
    /// The right-click menu, while it is open.
    pub(crate) menu: Option<Menu>,
    pub(crate) scans: Vec<db::Scan>,
    /// Indices into `scans`.
    pub(crate) old: usize,
    pub(crate) new: usize,
    /// The totals of the two scans, counting only what both measured, and whether that left something out.
    pub(crate) totals: (u64, u64, bool),
    pub(crate) page: Page,
    pub(crate) view: View,
    /// The list shows the files directly in the folder instead of what is in it.
    pub(crate) loose: bool,
    /// "Biggest growth" lists files instead of folders.
    pub(crate) hot_files: bool,
    pub(crate) files: Files,
    pub(crate) memory: Memory,
    pub(crate) updates: updates::Updates,
    pub(crate) storage: storage::Storage,
    pub(crate) review: review::Review,
    pub(crate) group: Group,
    pub(crate) history: Vec<Point>,
    pub(crate) watched: Vec<Watched>,
    pub(crate) surveying: Option<Receiver<Overview>>,
    pub(crate) settings: Settings,
    pub(crate) settings_open: bool,
    /// Folders that scans leave out.
    pub(crate) ignored: Vec<PathBuf>,
    pub(crate) export_open: bool,
    pub(crate) exporting: Option<Receiver<Result<PathBuf, String>>>,
    pub(crate) notice: Option<Notice>,
    /// The directory whose trash button was pressed once.
    pub(crate) confirm: Option<i64>,
    /// Moved to the trash since the scans on screen were taken.
    pub(crate) trashed: HashSet<i64>,
    /// The preset the two scans on screen came from.
    pub(crate) preset: Option<i64>,
    /// The preset that asked for more history than there is.
    pub(crate) short: Option<i64>,
    /// The date range picker, while it is open.
    pub(crate) picker: Option<Picker>,
    /// From the root down to the directory on screen.
    pub(crate) trail: Vec<(i64, String)>,
    pub(crate) items: Vec<Item>,
    pub(crate) largest: u64,
    pub(crate) error: Option<String>,
    /// The folders the system hides from the app until the person allows it. Empty where it hides none.
    pub(crate) protected: Vec<actions::Protected>,
    pub(crate) access: Access,
    pub(crate) watch: Option<Watch>,
    pub(crate) scanning: Option<Receiver<Result<(), String>>>,
    /// Bytes the running scan has counted, and what the last one of that folder found.
    pub(crate) progress: Arc<AtomicU64>,
    pub(crate) walked: u64,
    pub(crate) expected: Option<u64>,
    /// Free and total bytes of the disk the folder on screen is on.
    pub(crate) space: Option<(u64, u64)>,
    pub(crate) trash: Vec<actions::TrashItem>,
    pub(crate) measuring: Option<Receiver<Result<Vec<actions::TrashItem>, String>>>,
    /// The trash list takes the place of the page.
    pub(crate) show_trash: bool,
    /// The last "Biggest growth" answer and the scan pair it is for.
    pub(crate) hot: Option<((i64, i64), Vec<Item>)>,
    /// The one being computed off the UI thread.
    pub(crate) growing: Option<((i64, i64), Receiver<Result<Vec<Item>, String>>)>,
    /// When the empty trash button was first pressed.
    pub(crate) confirm_empty: Option<Instant>,
    pub(crate) emptying: Option<Receiver<Result<(), String>>>,
    /// Which rows the list keeps.
    pub(crate) filter: Filter,
    pub(crate) waker: Option<Waker>,
    /// The scan whose bar is under the pointer.
    pub(crate) pointed: Option<i64>,
    /// Whether the daily scan is on. None where the app cannot switch it.
    pub(crate) daily: Option<bool>,
    /// Told when a scan starts, so the menu bar can follow it.
    pub(crate) scan_started: Option<Sender<()>>,
    /// The heading font has been handed to the text system.
    pub(crate) fonted: bool,
    /// When the running entrance animation began.
    pub(crate) intro: Option<Instant>,
    /// How many entrances have run; only the first one fades the rows in.
    pub(crate) plays: u32,
    /// The pair of scans the last entrance animation was for.
    pub(crate) played: Option<(i64, i64)>,
}

const INTRO: f32 = 0.7;

impl State {
    pub fn db_path(&self) -> &Path {
        &self.db_path
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Nothing there can be moved to the trash again.
    pub(crate) fn in_trash(&self, path: &Path) -> bool {
        crate::desktop::in_trash(path, &self.home)
    }

    pub fn home(&self) -> &Path {
        &self.home
    }

    pub fn scans(&self) -> &[db::Scan] {
        &self.scans
    }

    /// An addon on its own page over a database that exists, for the tests of another edition.
    #[doc(hidden)]
    pub fn for_test(db_path: PathBuf, root: PathBuf, addon: Box<dyn Addon>) -> State {
        let mut s = State { addon: Some(addon), db_path, home: root.clone(), root, ..State::default() };
        s.waker = Some(Arc::new(|| {}));
        s.reload();
        s.set_page(Page::Addon);
        s
    }

    pub fn set_error(&mut self, error: Option<String>) {
        self.error = error;
    }

    pub fn addon<T: Addon>(&mut self, f: impl FnOnce(&mut T, &mut State)) {
        self.with_addon(|addon, app| {
            if let Some(addon) = (addon as &mut dyn std::any::Any).downcast_mut::<T>() {
                f(addon, app);
            }
        });
    }

    fn with_addon(&mut self, f: impl FnOnce(&mut dyn Addon, &mut State)) {
        if let Some(mut addon) = self.addon.take() {
            f(addon.as_mut(), self);
            self.addon = Some(addon);
        }
    }

    fn open_addon(&mut self) {
        if self.page == Page::Addon {
            self.with_addon(|addon, app| {
                if let Some(waker) = &app.waker {
                    addon.open(app, waker);
                }
            });
        }
    }

    pub(crate) fn load() -> Self {
        let root = std::env::var_os("DISK_TIMELINE_ROOT").map(PathBuf::from).unwrap_or_else(disk::home);
        let root = disk::canonical(&root).unwrap_or(root);
        let db_path = db::default_path();
        let addon = EDITION.get().and_then(|edition| edition.addon).map(|make| make());
        let mut s = State { addon, db_path, home: root.clone(), root, ..State::default() };
        let roots = db::roots(&s.db_path, &s.home);
        s.reload();
        match roots {
            Ok(roots) => s.roots = roots,
            Err(e) => s.error = Some(format!("roots: {e}")),
        }
        match first_time(&s.db_path) {
            Ok(true) => s.open_access(),
            Ok(false) => {}
            Err(e) => s.error = Some(e),
        }
        match rules::ignored(&s.db_path) {
            Ok(ignored) => s.ignored = ignored,
            Err(e) => s.error = Some(format!("ignore: {e}")),
        }
        match Settings::load(&s.db_path) {
            Ok(settings) => s.settings = settings,
            Err(e) => s.error = Some(e),
        }
        s
    }

    /// Runs `work` off the UI thread and wakes the window when its answer is ready.
    fn background<T: Send + 'static>(&self, work: impl FnOnce() -> T + Send + 'static) -> Receiver<T> {
        let (send, receive) = channel();
        let waker = self.waker.clone();
        std::thread::spawn(move || {
            // The window may already be closed, or a newer request may have replaced this one.
            let _ = send.send(work());
            if let Some(wake) = waker {
                wake();
            }
        });
        receive
    }

    pub(crate) fn setup(&mut self, waker: Waker) {
        self.waker = Some(waker);
        // Measured again now that its result can wake the window.
        self.measure_trash();
        self.play();
        self.played = self.scans.get(self.old).zip(self.scans.get(self.new)).map(|(a, b)| (a.id, b.id));
        self.open_updates();
        // A page chosen before the window was ready could not start its work.
        self.open_addon();
        self.open_pages();
        if self.page == Page::Memory {
            self.read_memory();
        }
    }

    /// Takes in whatever background work finished. True when the page has to be drawn again.
    pub(crate) fn poll(&mut self, tx: &mut Tx) -> bool {
        let mut changed = self.poll_overview() | self.poll_memory() | self.poll_access() | self.poll_updates() | self.poll_storage() | self.poll_review();
        self.with_addon(|addon, app| changed |= addon.poll(app));
        if !self.fonted {
            self.fonted = true;
            tx.add_font(GEIST);
            tx.add_font(HAND);
            changed = true;
        }
        if let Some(Ok(listed)) = self.measuring.as_ref().map(Receiver::try_recv) {
            self.measuring = None;
            match listed {
                Ok(items) => self.trash = items,
                Err(e) => self.error = Some(e),
            }
            changed = true;
        }
        if let Some(Ok(emptied)) = self.emptying.as_ref().map(Receiver::try_recv) {
            self.emptying = None;
            changed = true;
            self.error = emptied.err();
            self.space = actions::disk_space(&self.root).ok();
            self.measure_trash();
        }
        if let Some((pair, Ok(found))) = self.growing.as_ref().map(|g| (g.0, g.1.try_recv())) {
            self.growing = None;
            changed = true;
            match found {
                Ok(items) => {
                    self.hot = Some((pair, items));
                    if self.view == View::Hot {
                        tx.animated();
                        self.refresh();
                    }
                }
                Err(e) => self.error = Some(e),
            }
        }
        if let Some(at) = self.intro {
            if at.elapsed().as_secs_f32() >= INTRO {
                self.intro = None;
            }
            changed = true;
        }
        let walked = self.progress.load(Ordering::Relaxed);
        if self.scanning.is_some() && walked != self.walked {
            self.walked = walked;
            changed = true;
        }
        if let Some(chooser) = &mut self.chooser
            && let Some(Ok(folders)) = chooser.reading.as_ref().map(Receiver::try_recv)
        {
            (chooser.reading, chooser.folders) = (None, folders);
            changed = true;
        }
        let Some(receive) = &self.scanning else { return changed };
        let Ok(result) = receive.try_recv() else { return changed };
        self.scanning = None;
        // No input caused this commit, so ask for its bars and tiles to move.
        tx.animated();
        match result {
            Ok(()) => {
                self.reload();
                // A folder added while this scan ran has not had its own yet.
                if self.scans.is_empty() && self.error.is_none() {
                    self.start_scan();
                }
            }
            Err(e) => self.error = Some(e),
        }
        true
    }

    /// Replays the entrance: the number counts up, the pen strokes draw, the rows fade in.
    fn play(&mut self) {
        let Some(wake) = self.waker.clone() else { return };
        self.intro = Some(Instant::now());
        self.plays += 1;
        std::thread::spawn(move || {
            // A little past the end, so the last frame is the finished one.
            for _ in 0..=(INTRO * 60.0) as u32 + 2 {
                std::thread::sleep(Duration::from_millis(17));
                wake();
            }
        });
    }

    /// How far the entrance has got, from 0 to 1, fast first.
    pub(crate) fn progress(&self) -> f32 {
        let t = self.intro.map_or(1.0, |at| (at.elapsed().as_secs_f32() / INTRO).min(1.0));
        1.0 - (1.0 - t).powi(3)
    }

    pub(crate) fn switch_root(&mut self, root: PathBuf) {
        self.root = root;
        self.show_trash = false;
        self.loose = false;
        // What a search found belongs to the folder it ran in.
        self.files = Files { tab: self.files.tab, age: self.files.age, ..Files::default() };
        self.trail.clear();
        self.picker = None;
        self.error = None;
        self.reload();
    }

    pub(crate) fn choose_folder(&mut self) {
        self.browse(self.home.clone());
    }

    /// Opens `dir` in the folder chooser.
    pub(crate) fn browse(&mut self, dir: PathBuf) {
        let at = dir.clone();
        let reading = Some(self.background(move || actions::subfolders(&at)));
        let hidden = self.chooser.as_ref().is_some_and(|c| c.hidden);
        self.chooser = Some(Chooser { dir, folders: Ok(Vec::new()), hidden, reading });
    }

    pub(crate) fn watch_chosen(&mut self) {
        if let Some(chooser) = self.chooser.take() {
            self.add_root(chooser.dir);
        }
    }

    /// Starts watching `folder`, shows it, and scans it if it has no history.
    fn add_root(&mut self, folder: PathBuf) {
        let folder = match disk::canonical(&folder) {
            Ok(folder) => folder,
            Err(e) => return self.error = Some(format!("{}: {e}", folder.display())),
        };
        let mut roots = self.roots.clone();
        if !roots.contains(&folder) {
            roots.push(folder.clone());
            if let Err(e) = db::save_roots(&self.db_path, &roots) {
                return self.error = Some(format!("roots: {e}"));
            }
            self.roots = roots;
        }
        self.switch_root(folder);
        if self.scans.is_empty() {
            self.start_scan();
        }
    }

    /// Stops the daily scan of the folder on screen. Its history stays in the database.
    pub(crate) fn remove_root(&mut self) {
        let mut roots = self.roots.clone();
        roots.retain(|r| *r != self.root || *r == self.home);
        match db::save_roots(&self.db_path, &roots) {
            Ok(()) => {
                self.roots = roots;
                self.switch_root(self.home.clone());
            }
            Err(e) => self.error = Some(format!("roots: {e}")),
        }
    }

    pub(crate) fn set_view(&mut self, view: View) {
        self.view = view;
        self.loose = false;
        self.refresh();
    }

    pub(crate) fn measure_trash(&mut self) {
        self.protected = actions::protected(&self.home);
        if self.trash_hidden() {
            self.trash.clear();
            return;
        }
        let home = self.home.clone();
        self.measuring = Some(self.background(move || actions::trash_items(&home)));
    }

    pub(crate) fn turn_on_daily(&mut self) {
        #[cfg(any(target_os = "macos", windows))]
        if let Some(wake) = &self.scan_started {
            crate::menu_bar::turn_on_daily(wake.clone());
        }
    }

    pub(crate) fn toggle_trash(&mut self) {
        self.show_trash = !self.show_trash;
        self.confirm_empty = None;
        self.picker = None;
        if self.show_trash {
            // Other programs trash things too.
            self.measure_trash();
        }
    }

    /// The first press asks, the second deletes for good.
    pub(crate) fn empty_trash(&mut self) {
        if self.emptying.is_some() {
            return;
        }
        match self.confirm_empty {
            None => return self.confirm_empty = Some(Instant::now()),
            // The second button is under the same pointer, so a double click must not answer it.
            Some(asked) if asked.elapsed() < Duration::from_secs(1) => return,
            Some(_) => self.confirm_empty = None,
        }
        self.emptying = Some(self.background(actions::empty_trash));
    }

    /// Shows scans another process recorded since the last look, such as the scheduled one.
    #[cfg(any(target_os = "macos", windows))]
    pub(crate) fn catch_up(&mut self) {
        let latest = db::open(&self.db_path).and_then(|db| Ok(db::scans(&db, &self.root.to_string_lossy())?.pop()));
        let known = self.scans.last().map(|s| s.id);
        if self.scanning.is_none() && latest.is_ok_and(|l| l.is_some_and(|l| Some(l.id) != known)) {
            self.reload();
        }
    }

    /// Re-reads the scan list and jumps to the latest two.
    pub(crate) fn reload(&mut self) {
        // A disk that cannot be measured only loses its bar.
        self.space = actions::disk_space(&self.root).ok();
        let root = self.root.to_string_lossy().into_owned();
        let found = db::open(&self.db_path).and_then(|db| Ok((db::levelled(&db, &root)?, db::root_dir(&db, &root)?)));
        match found {
            Ok((scans, top)) => {
                self.scans = scans;
                self.new = self.scans.len().saturating_sub(1);
                self.old = self.new.saturating_sub(1);
                self.short = None;
                self.preset = None;
                if self.trail.is_empty() {
                    self.trail.extend(top.map(|id| (id, root)));
                }
                self.refresh();
                self.open_addon();
                self.open_pages();
            }
            Err(e) => self.error = Some(e.to_string()),
        }
    }

    /// Recomputes the rows for the current directory and pair of scans.
    pub(crate) fn refresh(&mut self) {
        self.items.clear();
        self.confirm = None;
        self.confirm_empty = None;
        self.largest = 0;
        self.refresh_files();
        if self.page == Page::Overview {
            self.read_overview();
        }
        let (Some(&(dir, _)), true) = (self.trail.last(), self.scans.len() > 1) else { return };
        let (old, new) = (self.scans[self.old].id, self.scans[self.new].id);
        if self.played != Some((old, new)) && self.waker.is_some() {
            self.played = Some((old, new));
            self.play();
        }
        let root = self.root.to_string_lossy().into_owned();
        let hot = self.view == View::Hot;
        let cached = self.hot.as_ref().filter(|h| hot && h.0 == (old, new)).map(|h| h.1.clone());
        let missing = hot && cached.is_none();
        let found = db::open(&self.db_path).and_then(|db| {
            // The timer may have pruned a selected scan while the window was open.
            let kept = db::scans(&db, &root)?;
            if [old, new].iter().any(|id| kept.iter().all(|s| s.id != *id)) {
                return Ok(None);
            }
            let totals = db::totals(&db, old, new)?;
            if hot {
                return Ok(Some((totals, cached.unwrap_or_default())));
            }
            let row = |change: db::Change| Item {
                key: change.dir.map_or("files".into(), |d| d.to_string()),
                change,
                chain: Vec::new(),
                kind: None,
            };
            Ok(Some((totals, db::changes(&db, dir, old, new)?.into_iter().map(row).collect::<Vec<_>>())))
        });
        match found {
            Ok(None) => self.reload(),
            Ok(Some((totals, items))) => {
                self.items = items;
                self.totals = totals;
                if self.view == View::History {
                    self.read_history();
                }
                // The treemap reads the same rows and shows sizes, so only the list is filtered.
                if self.view == View::List {
                    let filter = self.filter;
                    self.items.retain(|i| filter.keeps(i.change.delta()));
                    if filter == Filter::Shrank {
                        self.items.sort_by_key(|i| i.change.delta());
                    }
                }
                for i in 0..self.items.len() {
                    if self.items[i].change.dir.is_some() && self.items[i].change.new > 0 {
                        self.items[i].kind = kinds::of(&self.path(i));
                    }
                }
                self.largest = self.items.iter().map(|i| i.change.delta().unsigned_abs()).max().unwrap_or(0);
                if missing {
                    self.compute_hot((old, new), totals.1 as i64 - totals.0 as i64);
                }
            }
            Err(e) => self.error = Some(e.to_string()),
        }
    }

    /// Reads every directory of a scan, too slow for the frame that switches the tab.
    fn compute_hot(&mut self, pair: (i64, i64), grew: i64) {
        if self.growing.as_ref().is_some_and(|g| g.0 == pair) {
            return;
        }
        let db_path = self.db_path.clone();
        let found = self.background(move || {
            db::open(&db_path)
                .and_then(|db| Ok(db::growth(&db, pair.0, pair.1, grew)?.into_iter().map(hot_item).collect()))
                .map_err(|e| e.to_string())
        });
        self.growing = Some((pair, found));
    }

    /// How far the running scan is.
    pub(crate) fn scan_label(&self) -> String {
        match self.expected {
            // Against the last total, so it is an estimate and never claims to be done.
            Some(total) if total > 0 => format!("Scanning {}%", (self.walked * 100 / total).min(99)),
            _ => format!("Scanning… {}", size(self.walked)),
        }
    }

    pub(crate) fn start_scan(&mut self) {
        if self.scanning.is_some() {
            return;
        }
        let (db_path, root, waker) = (self.db_path.clone(), self.root.clone(), self.waker.clone());
        let progress = self.progress.clone();
        progress.store(0, Ordering::Relaxed);
        self.walked = 0;
        self.expected = self.scans.last().map(|s| s.total);
        self.error = None;
        self.protected = actions::protected(&self.home);
        self.close_access();
        self.scanning = Some(self.background(move || {
            db::record(&db_path, &root, &mut |bytes| {
                progress.store(bytes, Ordering::Relaxed);
                if let Some(wake) = &waker {
                    wake();
                }
            })
            .map_err(|e| e.to_string())
        }));
        if let Some(started) = &self.scan_started {
            // Nobody listens when the menu bar icon could not be made.
            let _ = started.send(());
        }
    }

    /// Compares the latest scan with the one taken closest to `days` before it.
    pub(crate) fn preset(&mut self, days: i64) {
        if self.scans.len() < 2 {
            return;
        }
        let taken: Vec<i64> = self.scans.iter().map(|s| s.taken).collect();
        self.preset = Some(days);
        (self.old, self.new) = (closest(&taken, days), taken.len() - 1);
        self.short = (taken[0] > taken[self.new] - days * 86400 + 43200).then_some(days);
        self.refresh();
    }

    /// Handlers hold a directory, not a row number, so a press never lands on whatever
    /// took its row since it was drawn.
    pub(crate) fn index(&self, dir: Option<i64>) -> Option<usize> {
        self.items.iter().position(|item| item.change.dir == dir)
    }

    /// Where row `i` is on disk.
    pub(crate) fn path(&self, i: usize) -> PathBuf {
        let mut path = self.root.clone();
        if self.view == View::Hot {
            path.extend(self.items[i].chain.iter().map(|(_, name)| name));
            return path;
        }
        path.extend(self.trail.iter().skip(1).map(|(_, name)| name));
        if self.items[i].change.dir.is_some() {
            path.push(&self.items[i].change.name);
        }
        path
    }

    /// False for a directory that only the older scan has, or that went to the trash since.
    pub(crate) fn present(&self, i: usize) -> bool {
        let change = &self.items[i].change;
        change.dir.is_none_or(|id| change.new > 0 && !self.trashed.contains(&id))
    }

    pub(crate) fn show(&mut self, i: usize) {
        self.error = actions::open(&self.path(i)).err();
    }

    /// The first press asks, the second moves the directory to the trash.
    pub(crate) fn trash(&mut self, i: usize) {
        let Some(id) = self.items.get(i).and_then(|item| item.change.dir) else { return };
        if self.in_trash(&self.path(i)) {
            return;
        }
        if self.confirm != Some(id) {
            self.confirm = Some(id);
            return;
        }
        self.confirm = None;
        match actions::trash(&self.path(i)) {
            Ok(()) => {
                self.trashed.insert(id);
                self.error = None;
                self.measure_trash();
            }
            Err(e) => self.error = Some(e),
        }
    }

    pub(crate) fn open_dir(&mut self, i: usize) {
        let Some(item) = self.items.get(i) else { return };
        let Some(id) = item.change.dir else {
            // From the map too: the files are a list.
            (self.loose, self.view) = (true, View::List);
            return self.refresh();
        };
        if self.view == View::Hot {
            self.trail.truncate(1);
            self.trail.extend(item.chain.iter().cloned());
            self.view = View::List;
        } else {
            self.trail.push((id, item.change.name.clone()));
        }
        self.refresh();
    }

    /// Shows how a folder's size went over time.
    pub(crate) fn open_history(&mut self, i: usize) {
        self.open_dir(i);
        self.set_view(View::History);
    }

    /// Goes up to the folder at `depth` of the trail.
    pub(crate) fn go_up(&mut self, depth: usize) {
        self.trail.truncate(depth + 1);
        self.loose = false;
        self.refresh();
    }

    pub(crate) fn open_picker(&mut self) {
        let (Some(old), Some(new)) = (self.scans.get(self.old), self.scans.get(self.new)) else { return };
        // The newer end goes in the right-hand month.
        let Some((year, month)) = calendar::month_of(&new.day) else { return };
        let (year, month) = calendar::shift(year, month, -1);
        self.picker = Some(Picker { year, month, from: old.day.clone(), to: Some(new.day.clone()), hover: None, touched: false });
    }

    pub(crate) fn turn_month(&mut self, by: i32) {
        if let Some(picker) = &mut self.picker {
            (picker.year, picker.month) = calendar::shift(picker.year, picker.month, by);
        }
    }

    /// A press completes a range in progress, and otherwise starts a new one.
    pub(crate) fn pick(&mut self, day: String) {
        let Some(picker) = &mut self.picker else { return };
        picker.touched = true;
        if picker.to.is_some() {
            (picker.from, picker.to, picker.hover) = (day, None, None);
            return;
        }
        picker.to = Some(day);
        // Days that come to a single scan leave the calendar open, which says so.
        if let Some((old, new)) = self.drafted() {
            self.picker = None;
            self.compare(old, new);
        }
    }

    pub(crate) fn preview(&mut self, day: &str) {
        if let Some(picker) = &mut self.picker {
            picker.hover = Some(day.to_string());
        }
    }

    /// The two scans the draft would compare, if it has two to compare.
    /// The scans the picked days come to, counting the day under the pointer as the second one.
    pub(crate) fn drafted(&self) -> Option<(usize, usize)> {
        let (from, to) = self.picker.as_ref()?.shown();
        // As opened, the calendar stands for what is on screen, which may be two scans of one day.
        if self.picker.as_ref().is_some_and(|p| !p.touched) {
            return Some((self.old, self.new));
        }
        let days: Vec<&str> = self.scans.iter().map(|s| s.day.as_str()).collect();
        calendar::scans_between(&days, from, to)
    }

    /// The scans `preset` would compare. None where the history does not go back that far.
    pub(crate) fn preset_range(&self, days: i64) -> Option<(usize, usize)> {
        let taken: Vec<i64> = self.scans.iter().map(|s| s.taken).collect();
        let new = taken.len().checked_sub(1).filter(|&new| new > 0)?;
        (taken[0] <= taken[new] - days * 86400 + 43200).then(|| (closest(&taken, days), new))
    }

    pub(crate) fn compare(&mut self, old: usize, new: usize) {
        (self.old, self.new) = (old, new);
        (self.preset, self.short) = (None, None);
        self.refresh();
    }
}

pub(crate) fn hot_item(hot: db::Hot) -> Item {
    let dir = hot.chain.last().map(|c| c.0);
    let names: Vec<&str> = hot.chain.iter().map(|c| c.1.as_str()).collect();
    // The middle is what can be spared: the last names say what the folder is.
    let name = match names.as_slice() {
        [] => "Spread over many small folders".to_string(),
        [first, _, .., parent, last] if names.join(MAIN_SEPARATOR_STR).chars().count() > 56 => [first, "…", parent, last].join(MAIN_SEPARATOR_STR),
        _ => names.join(MAIN_SEPARATOR_STR),
    };
    Item {
        key: format!("hot-{}", dir.unwrap_or(0)),
        change: db::Change { dir, name, old: hot.size.saturating_sub(hot.grew), new: hot.size, partial: hot.partial },
        chain: hot.chain,
        kind: None,
    }
}

/// Index of the scan, other than the last, taken closest to `days` before the last one.
/// `taken` is oldest first and holds at least two.
pub(crate) fn closest(taken: &[i64], days: i64) -> usize {
    let last = taken.len() - 1;
    let target = taken[last] - days * 86400;
    (0..last).min_by_key(|&i| (taken[i] - target).abs()).unwrap_or(0)
}
