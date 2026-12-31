//! The folders the system hides from the app until the person allows it, and the pages that ask for them.

use super::State;
use crate::actions::{self, Protected};
use std::path::Path;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, channel};
use std::time::Duration;

/// How often the folders are tried again while the person is in System Settings.
const TRY_EVERY: Duration = Duration::from_millis(700);

/// Whether the pages that ask for access take the place of the app.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) enum Access {
    #[default]
    Closed,
    Open,
    /// System Settings was opened from here.
    Waiting,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum AccessPage {
    Explain,
    Waiting,
    /// Every folder can be read.
    Ready,
    /// The person chose some of the folders, as macOS 27.3 and later let them.
    Partly,
}

/// Tries the folders until the answer changes. Dropping it ends the thread.
pub(crate) struct Watch {
    found: Receiver<Vec<Protected>>,
    _alive: Arc<()>,
}

impl State {
    /// True while no protected folder can be read. Some may be hidden while others are not.
    pub(crate) fn blocked(&self) -> bool {
        actions::all_hidden(&self.protected)
    }

    pub(crate) fn trash_hidden(&self) -> bool {
        self.protected.iter().any(|folder| folder.name == actions::TRASH && !folder.readable)
    }

    pub(crate) fn access_page(&self) -> Option<AccessPage> {
        // Nothing is hidden on other systems.
        if self.access == Access::Closed || self.protected.is_empty() {
            return None;
        }
        Some(if !self.protected.iter().any(|folder| !folder.readable) {
            AccessPage::Ready
        } else if !self.blocked() {
            AccessPage::Partly
        } else if self.access == Access::Waiting {
            AccessPage::Waiting
        } else {
            AccessPage::Explain
        })
    }

    pub(crate) fn open_access(&mut self) {
        self.access = Access::Open;
    }

    pub(crate) fn close_access(&mut self) {
        self.access = Access::Closed;
        self.watch = None;
    }

    pub(crate) fn ask_disk_access(&mut self) {
        self.error = actions::ask_disk_access().err();
        self.wait_for_access();
    }

    pub(crate) fn wait_for_access(&mut self) {
        self.access = Access::Waiting;
        self.watch_access();
    }

    fn watch_access(&mut self) {
        let (send, found) = channel();
        let alive = Arc::new(());
        let (watched, before, home, waker) = (Arc::downgrade(&alive), self.protected.clone(), self.home.clone(), self.waker.clone());
        std::thread::spawn(move || {
            while watched.strong_count() > 0 {
                let now = actions::protected(&home);
                if now != before {
                    // Nobody listens once the pages are closed.
                    let _ = send.send(now);
                    if let Some(wake) = waker {
                        wake();
                    }
                    return;
                }
                std::thread::sleep(TRY_EVERY);
            }
        });
        self.watch = Some(Watch { found, _alive: alive });
    }

    pub(crate) fn poll_access(&mut self) -> bool {
        let Some(Ok(found)) = self.watch.as_ref().map(|watch| watch.found.try_recv()) else { return false };
        self.protected = found;
        // More folders may follow, or access may be taken back.
        self.watch_access();
        self.measure_trash();
        self.play();
        true
    }
}

/// Whether nothing was ever scanned, which makes this the first time the app is used.
pub(crate) fn first_time(db: &Path) -> Result<bool, String> {
    let read = || crate::db::open(db)?.query_row("SELECT NOT EXISTS (SELECT 1 FROM scans)", [], |row| row.get(0)).map_err(Into::into);
    read().map_err(|e: Box<dyn std::error::Error>| e.to_string())
}
