//! The window owns its source, its last check and at most one download.

use crate::state::State;
use crate::update::{self, Download, Installer, Progress, Release, Source, Update, Version};
use rune::Tx;
use std::path::Path;
use std::sync::{Arc, mpsc::Receiver};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// Tests can replace every call that leaves the app, for just their window.
#[derive(Clone, Copy)]
pub(crate) struct Engine {
    pub(crate) fetch: fn(&Source) -> Result<String, String>,
    pub(crate) open: fn(&Release) -> Result<(), String>,
    pub(crate) download: fn(&Download, &Progress) -> Result<Installer, String>,
    #[cfg(target_os = "macos")]
    pub(crate) verify: fn(&Path) -> Result<bool, String>,
    pub(crate) hand_off: fn(&Installer) -> Result<Option<String>, String>,
}

impl Default for Engine {
    fn default() -> Self {
        Self {
            fetch: Source::fetch, open: Release::open_page, download: Download::download,
            #[cfg(target_os = "macos")]
            verify: update::verify_signature,
            hand_off: Installer::hand_off,
        }
    }
}

type Job<T> = Receiver<Result<T, String>>;

#[derive(Default)]
pub(crate) enum Step {
    #[default]
    Offer,
    Page(Job<()>),
    Downloading { progress: Arc<Progress>, bytes: u64, total: u64, result: Job<Installer> },
    Ready(Installer),
    Opening(Job<Option<String>>),
    Opened(Option<String>),
    Failed(String),
}

/// The version of the edition that runs.
#[derive(Clone, Copy)]
pub(crate) struct Current(pub(crate) &'static str);

impl Default for Current {
    fn default() -> Self {
        Self(env!("CARGO_PKG_VERSION"))
    }
}

#[derive(Default)]
pub(crate) struct Updates {
    pub(crate) version: Current,
    pub(crate) source: Source,
    pub(crate) engine: Engine,
    pub(crate) settings: update::State,
    pub(crate) loading: Option<Job<update::State>>,
    saving: Option<Job<()>>,
    dirty: bool,
    pub(crate) settings_error: Option<String>,
    on_open: bool,
    checking: Option<Job<Option<Update>>>,
    manual: bool,
    pub(crate) status: Option<String>,
    pub(crate) available: Option<Update>,
    pub(crate) expanded: bool,
    pub(crate) later: bool,
    pub(crate) step: Step,
}

impl Update {
    pub(crate) fn release(&self) -> &Release {
        match self {
            Self::Page(release) | Self::GitHub { release, .. } => release,
        }
    }
}

impl Updates {
    pub(crate) fn checking(&self) -> bool {
        self.manual || self.checking.is_some()
    }

    #[cfg(test)]
    pub(crate) fn busy(&self) -> bool {
        self.on_open || self.loading.is_some() || self.saving.is_some() || self.checking()
            || matches!(self.step, Step::Page(_) | Step::Downloading { .. } | Step::Ready(_) | Step::Opening(_))
    }

    fn checked(&mut self, result: Result<Option<Update>, String>) {
        let manual = std::mem::take(&mut self.manual);
        self.checking = None;
        match result {
            Err(e) if manual => self.status = Some(e),
            Err(_) => {}
            Ok(answer) => {
                self.status = Some(match &answer {
                    Some(update) => format!("Version {} is available", update.release().version),
                    None => "You have the newest version".into(),
                });
                // A second check must not replace the file whose download is in progress.
                if matches!(self.step, Step::Offer | Step::Failed(_)) {
                    self.available = answer.filter(|u| update::should_tell(&self.settings, u.release().version));
                    self.expanded = false;
                    self.step = Step::Offer;
                }
            }
        }
    }
}

/// Keep the answer for the next start after “Later”, without a second request that day.
/// Read it through the same version and installer checks as a fresh answer.
fn check(source: Source, current: Current, engine: Engine, db: &Path, cached: bool) -> Result<Option<Update>, String> {
    let path = db.with_file_name(match source {
        Source::GitHub => "update-github.json",
        Source::Page { .. } => "update-page.json",
    });
    let json = if cached {
        std::fs::read_to_string(&path).map_err(|e| e.to_string())?
    } else {
        (engine.fetch)(&source)?
    };
    let version = Version::parse(current.0).ok_or("Could not read this app’s version.")?;
    let mut answer = source.answer(version, &json)?;
    if !cached && let Err(e) = std::fs::write(path, json) {
        eprintln!("disk-timeline: Could not save the release notes. {e}");
    }
    if let Some(Update::Page(release) | Update::GitHub { release, .. }) = &mut answer {
        release.notes = plain_notes(&release.notes);
    }
    Ok(answer)
}

/// Only the label of a Markdown link is useful here. No part of a note is an action.
fn plain_notes(notes: &str) -> String {
    let mut lines = Vec::new();
    for line in notes.lines() {
        let line = line.trim_start_matches([' ', '#', '>', '-', '+', '*']);
        let mut words = String::new();
        let mut chars = line.chars().peekable();
        while let Some(c) = chars.next() {
            match c {
                ']' if chars.peek() == Some(&'(') => {
                    let mut depth = 0;
                    for c in chars.by_ref() {
                        if c == '(' { depth += 1 }
                        if c == ')' {
                            depth -= 1;
                            if depth == 0 { break }
                        }
                    }
                }
                '!' if chars.peek() == Some(&'[') => {}
                '*' | '`' | '_' | '~' | '[' | ']' => {}
                _ => words.push(c),
            }
        }
        if !words.trim().is_empty() { lines.push(words) }
    }
    lines.join("\n")
}

impl State {
    /// Setup also runs for a login without a window. Only read local settings here.
    pub(crate) fn open_updates(&mut self) {
        let db = self.db_path.clone();
        self.updates.loading = Some(self.background(move || update::State::load(&db)));
        self.updates.on_open = true;
    }

    #[cfg(any(target_os = "macos", windows))]
    pub(crate) fn closed_updates(&mut self) {
        self.updates.on_open = true;
    }

    pub(crate) fn updates_from_menu(&mut self) {
        self.close_access();
        self.menu = None;
        self.picker = None;
        self.export_open = false;
        self.chooser = None;
        self.settings_open = true;
        self.check_now();
    }

    pub(crate) fn check_now(&mut self) {
        self.updates.manual = true;
        self.updates.status = None;
    }

    pub(crate) fn toggle_updates(&mut self) {
        self.updates.settings.auto = !self.updates.settings.auto;
        self.save_updates();
    }

    pub(crate) fn skip_update(&mut self) {
        if let Some(update) = self.updates.available.take() {
            self.updates.settings.skipped = Some(update.release().version);
            self.save_updates();
        }
    }

    /// Serialize writes so a slow stamp cannot undo a switch or a skip.
    fn save_updates(&mut self) {
        if self.updates.saving.is_some() {
            self.updates.dirty = true;
            return;
        }
        let db = self.db_path.clone();
        let settings = self.updates.settings.clone();
        self.updates.saving = Some(self.background(move || settings.save(&db)));
    }

    pub(crate) fn open_release(&mut self) {
        let Some(update) = &self.updates.available else { return };
        let release = update.release().clone();
        let open = self.updates.engine.open;
        self.updates.step = Step::Page(self.background(move || open(&release)));
    }

    pub(crate) fn download_update(&mut self) {
        let Some(Update::GitHub { download: Some(file), .. }) = &self.updates.available else { return };
        let file = file.clone();
        let total = file.size();
        let engine = self.updates.engine;
        let progress = Arc::new(Progress::default());
        let worker = progress.clone();
        let result = self.background(move || {
            let installer = (engine.download)(&file, &worker)?;
            worker.check()?;
            #[cfg(target_os = "macos")]
            if !(engine.verify)(installer.path())? {
                return Err("macOS could not verify the signature. The update was not opened.".into());
            }
            Ok(installer)
        });
        self.updates.step = Step::Downloading { progress, bytes: 0, total, result };
    }

    /// The tray also calls State::poll while closed. Only the window can start a check.
    pub(crate) fn poll_update_window(&mut self, tx: &mut Tx) -> bool {
        let u = &mut self.updates;
        if matches!(u.step, Step::Downloading { .. }) {
            tx.wake_after(Duration::from_millis(100));
        }
        #[cfg(windows)]
        if matches!(u.step, Step::Opened(_)) && self.scanning.is_none() {
            tx.quit();
        }
        if !tx.window_visible() { return false }
        // Setup may replace the running program. Start it only when we can quit.
        if matches!(u.step, Step::Ready(_)) && !(cfg!(windows) && self.scanning.is_some())
            && let Step::Ready(file) = std::mem::take(&mut u.step)
        {
            let hand_off = u.engine.hand_off;
            self.updates.step = Step::Opening(self.background(move || hand_off(&file)));
            return true;
        }
        if u.loading.is_some() || u.checking.is_some() || !(u.on_open || u.manual) {
            return false;
        }
        u.on_open = false;
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs() as i64;
        let cached = !u.manual && !u.settings.due(now);
        if cached && (!u.settings.auto || u.available.is_some()) {
            return false;
        }
        let (source, engine, db) = (u.source.clone(), u.engine, self.db_path.clone());
        if !cached {
            u.settings.checked = Some(now);
            self.save_updates();
        }
        let current = self.updates.version;
        self.updates.checking = Some(self.background(move || check(source, current, engine, &db, cached)));
        true
    }

    pub(crate) fn poll_updates(&mut self) -> bool {
        let mut changed = false;
        if let Some(Ok(result)) = self.updates.loading.as_ref().map(Receiver::try_recv) {
            self.updates.loading = None;
            match result {
                Ok(settings) => self.updates.settings = settings,
                Err(e) => {
                    self.updates.settings.auto = false;
                    self.updates.settings_error = Some(e);
                }
            }
            changed = true;
        }
        if let Some(Ok(result)) = self.updates.saving.as_ref().map(Receiver::try_recv) {
            self.updates.saving = None;
            self.updates.settings_error = result.err();
            if std::mem::take(&mut self.updates.dirty) { self.save_updates() }
            changed = true;
        }
        if let Some(Ok(result)) = self.updates.checking.as_ref().map(Receiver::try_recv) {
            self.updates.checked(result);
            changed = true;
        }
        let step = match &mut self.updates.step {
            Step::Page(job) => job.try_recv().ok().map(|r| r.map(|_| Step::Offer)),
            Step::Downloading { result, progress, bytes, .. } => {
                let count = progress.bytes();
                changed |= count != *bytes;
                *bytes = count;
                result.try_recv().ok().map(|r| {
                    if progress.check().is_err() { Ok(Step::Offer) } else { r.map(Step::Ready) }
                })
            }
            Step::Opening(job) => job.try_recv().ok().map(|r| r.map(Step::Opened)),
            _ => None,
        };
        if let Some(result) = step {
            self.updates.step = result.unwrap_or_else(Step::Failed);
            changed = true;
        }
        changed
    }
}
