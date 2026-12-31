//! What is stored with a scan besides folders and files.

use crate::apps::{self, Installed};
use crate::tools::{self, Reading, ToolState};
use crate::{db, disk};
use rusqlite::Connection;
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::mpsc;
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Tool {
    Docker, Disk, Ollama, HuggingFace, LmStudio, Wsl,
}

const TOOLS: [Tool; 6] = [Tool::Docker, Tool::Disk, Tool::Ollama, Tool::HuggingFace, Tool::LmStudio, Tool::Wsl];

fn read(tool: Tool, home: &Path) -> Reading {
    match tool {
        Tool::Docker => tools::docker(home),
        Tool::Disk => tools::docker_disk(home),
        Tool::Ollama => tools::ollama(home),
        Tool::HuggingFace => tools::hugging_face(home),
        Tool::LmStudio => tools::lm_studio(home),
        Tool::Wsl => tools::wsl(),
    }
}

#[derive(Clone, Copy)]
pub(crate) struct Sources {
    pub(crate) installed: fn(&Path) -> Result<Vec<Installed>, String>,
    pub(crate) read: fn(Tool, &Path) -> Reading,
}

impl Default for Sources {
    fn default() -> Self {
        if cfg!(test) {
            Self { installed: |_| Ok(Vec::new()), read: |_, _| Reading { state: ToolState::NotInstalled, items: vec![] } }
        } else {
            Self { installed: apps::installed, read }
        }
    }
}

pub(crate) type Readings = BTreeMap<Tool, Reading>;

impl Sources {
    /// Even a stalled network folder or several Docker commands share one deadline.
    pub(crate) fn readings(self, home: &Path, timeout: Duration) -> Readings {
        let deadline = Instant::now() + timeout;
        let (send, receive) = mpsc::channel();
        for tool in TOOLS {
            let (send, home) = (send.clone(), home.to_owned());
            std::thread::spawn(move || {
                let _ = send.send((tool, (self.read)(tool, &home)));
            });
        }
        drop(send);
        let mut reports = Readings::new();
        while let Ok((tool, report)) = receive.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
            reports.insert(tool, report);
        }
        for tool in TOOLS {
            reports.entry(tool).or_insert_with(|| Reading {
                state: ToolState::Failed("The reading did not finish in time.".into()), items: vec![],
            });
        }
        reports
    }
}

pub(crate) const TIMEOUT: Duration = Duration::from_secs(20);

/// After a scan of `root` was saved. A scan is not lost over anything that fails here.
pub(crate) fn after_save(db: &mut Connection, scan: i64, root: &Path) {
    if cfg!(test) {
        return;
    }
    match disk::canonical(&disk::home()) {
        Ok(home) => record(db, scan, root, &home, Sources::default()),
        Err(e) => eprintln!("Could not locate the home folder: {e}"),
    }
    if let Some(after) = crate::EDITION.get().and_then(|edition| edition.after_scan) {
        after(db, scan, root);
    }
}

pub(crate) fn record(db: &mut Connection, scan: i64, root: &Path, home: &Path, sources: Sources) {
    if !home.starts_with(root) {
        return;
    }
    let (send, receive) = mpsc::channel();
    let folder = home.to_owned();
    let deadline = Instant::now() + TIMEOUT;
    std::thread::spawn(move || {
        let _ = send.send((sources.installed)(&folder));
    });
    let reports = sources.readings(home, TIMEOUT);
    let mut rows: Vec<_> = reports.values().filter_map(Reading::history).flatten().collect();
    let inventory = receive.recv_timeout(deadline.saturating_duration_since(Instant::now()))
        .map_err(|_| "The installed apps could not be read in time.".to_string()).and_then(|result| result);
    let usage = inventory.and_then(|mut installed| {
        apps::save_installed(db, scan, &installed)?;
        installed.extend(apps::previous(db, scan)?);
        apps::usage(db, scan, home, &installed)
    });
    match usage {
        Ok(apps) => rows.extend(apps.iter().map(db::Stored::from)),
        Err(e) => eprintln!("Could not record apps: {e}"),
    }
    if let Err(e) = db::save_items(db, scan, &rows) {
        eprintln!("Could not save storage readings: {e}");
    }
}
