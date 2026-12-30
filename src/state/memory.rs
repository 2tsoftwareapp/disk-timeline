//! The page that shows which apps hold the memory.

use std::collections::HashMap;
use std::path::Path;
use std::sync::mpsc::Receiver;
use std::time::Duration;
use crate::db;
use crate::memory::history::{self, Compared, Day};
use crate::memory::{self, App, Reading, Totals};
use crate::state::{Page, State};

/// One reading keeps a processor busy for half a second on macOS, so they are not taken back to back.
const PAUSE: Duration = Duration::from_secs(10);
/// Smaller apps share one row.
const SMALL: u64 = 50 << 20;

#[derive(Default)]
pub(crate) struct Memory {
    pub(crate) totals: Option<Totals>,
    /// Largest first.
    pub(crate) apps: Vec<App>,
    /// What each app held when the page was first opened.
    first: Option<HashMap<String, u64>>,
    /// The app whose processes are listed.
    pub(crate) open: Option<String>,
    pub(crate) reading: Option<Receiver<Look>>,
    /// Compares two days instead of showing what runs now.
    pub(crate) by_day: bool,
    /// Every day with readings, oldest first.
    pub(crate) days: Vec<Day>,
    /// The days pressed, in date order; the same one twice after the first press. None compares the last two.
    picked: Option<(String, String)>,
    /// The next press completes the pair.
    pub(crate) picking: bool,
    /// The day under the pointer.
    pub(crate) pointed: Option<String>,
    /// What the apps held on the two days, the largest on the newer one first.
    pub(crate) compared: Vec<Compared>,
}

/// A reading, and whether it could be added to the history.
type Look = (Result<Reading, String>, Result<(), String>);

fn look(db_path: &Path) -> Look {
    let reading = memory::read();
    let saved = match &reading {
        Ok(reading) => history::save(db_path, reading).map_err(|e| e.to_string()),
        Err(_) => Ok(()),
    };
    (reading, saved)
}

impl Memory {
    pub(crate) fn take(&mut self, reading: Reading) {
        self.first.get_or_insert_with(|| reading.apps.iter().map(|a| (a.id.clone(), a.bytes)).collect());
        self.totals = Some(reading.totals);
        self.apps = reading.apps;
    }

    /// How much an app gained since the page was first opened. All of it, if it was not running then.
    pub(crate) fn gained(&self, app: &App) -> i64 {
        let before = self.first.as_ref().and_then(|f| f.get(&app.id)).copied().unwrap_or(0);
        app.bytes as i64 - before as i64
    }

    /// The apps with a row of their own, and those that share one.
    pub(crate) fn split(&self) -> (&[App], &[App]) {
        self.apps.split_at(self.apps.partition_point(|a| a.bytes >= SMALL))
    }

    /// The two days on screen, in date order. The same one twice where there is no other.
    pub(crate) fn pair(&self) -> Option<(&str, &str)> {
        if let Some((old, new)) = &self.picked {
            return Some((old, new));
        }
        let new = self.days.last()?;
        let old = self.days.iter().rev().nth(1).unwrap_or(new);
        Some((&old.day, &new.day))
    }

    /// The compared apps with a row of their own, and those that share one.
    pub(crate) fn split_compared(&self) -> (Vec<&Compared>, Vec<&Compared>) {
        self.compared.iter().partition(|c| c.old.max(c.new) >= SMALL)
    }
}

impl State {
    /// Reads now, in place of a reading that still waits for its turn.
    pub(crate) fn read_memory(&mut self) {
        self.memory.reading = Some(self.look_after(Duration::ZERO));
    }

    fn look_after(&self, pause: Duration) -> Receiver<Look> {
        let db_path = self.db_path.clone();
        self.background(move || {
            std::thread::sleep(pause);
            look(&db_path)
        })
    }

    pub(crate) fn show_days(&mut self, by_day: bool) {
        self.memory.by_day = by_day;
        self.memory.pointed = None;
        if by_day { self.read_days() } else { self.read_memory() }
    }

    fn read_days(&mut self) {
        let read = |memory: &mut Memory, db_path: &Path| -> Result<(), Box<dyn std::error::Error>> {
            let db = db::open(db_path)?;
            memory.days = history::days(&db)?;
            memory.compared = match memory.pair() {
                Some((old, new)) => history::compare(&db, old, new)?,
                None => Vec::new(),
            };
            Ok(())
        };
        if let Err(e) = read(&mut self.memory, &self.db_path) {
            self.error = Some(e.to_string());
        }
    }

    /// The first press shows one day, the second compares the two.
    pub(crate) fn pick_day(&mut self, day: &str) {
        let day = day.to_string();
        let memory = &mut self.memory;
        memory.picked = Some(match memory.picked.take() {
            Some((first, _)) if memory.picking => if first <= day { (first, day) } else { (day, first) },
            _ => (day.clone(), day),
        });
        memory.picking = !memory.picking;
        self.read_days();
    }

    pub(crate) fn poll_memory(&mut self) -> bool {
        let Some(Ok((read, saved))) = self.memory.reading.as_ref().map(Receiver::try_recv) else { return false };
        self.memory.reading = None;
        if let Err(e) = saved {
            self.error = Some(format!("Memory history: {e}"));
        }
        match read {
            Ok(reading) => {
                self.memory.take(reading);
                // Only while someone looks at it.
                if self.page == Page::Memory && self.memory.by_day {
                    self.read_days();
                } else if self.page == Page::Memory {
                    self.memory.reading = Some(self.look_after(PAUSE));
                }
            }
            // Opening the page again tries again.
            Err(e) => self.error = Some(e),
        }
        true
    }

    pub(crate) fn toggle_app(&mut self, id: &str) {
        self.memory.open = if self.memory.open.as_deref() == Some(id) { None } else { Some(id.into()) };
    }
}
