//! What Docker, WSL and local AI models take.

mod command;
mod docker;
mod models;
mod virtual_disks;

use crate::db::Stored;
use std::fs::{self, DirEntry, Metadata};
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};

pub(crate) use command::Action;
pub(crate) use docker::docker;
pub(crate) use models::{hugging_face, lm_studio, ollama};
pub(crate) use virtual_disks::{docker_disk, wsl};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ToolState {
    NotInstalled,
    NotRunning,
    Ready,
    Failed(String),
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Removal {
    Command(Action),
    Trash(PathBuf),
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Item {
    pub stored: Stored,
    /// A missing measurement uses zero in Stored and is left out of history.
    pub size_known: bool,
    pub created: Option<String>,
    pub last_used: Option<String>,
    pub unused: Option<bool>,
    pub dangling: Option<bool>,
    pub removal: Option<Removal>,
}

impl Item {
    fn new(source: &str, id: impl Into<String>, name: impl Into<String>, bytes: Option<u64>) -> Self {
        Self {
            stored: Stored { source: source.into(), id: id.into(), name: name.into(), bytes: bytes.unwrap_or(0) },
            size_known: bytes.is_some(),
            created: None,
            last_used: None,
            unused: None,
            dangling: None,
            removal: None,
        }
    }
}

#[derive(Debug, PartialEq)]
pub(crate) struct Reading {
    pub state: ToolState,
    pub items: Vec<Item>,
}

impl Reading {
    fn state(state: ToolState) -> Self {
        Self { state, items: Vec::new() }
    }

    fn from_items(items: Result<Vec<Item>, String>) -> Self {
        match items {
            Ok(items) => Self { state: ToolState::Ready, items },
            Err(reason) => Self::state(ToolState::Failed(reason)),
        }
    }

    /// A missed reading has no history sample.
    pub(crate) fn history(&self) -> Option<Vec<Stored>> {
        (self.state == ToolState::Ready).then(|| {
            self.items.iter().filter(|i| i.size_known).map(|i| i.stored.clone()).collect()
        })
    }
}

fn at(path: &Path, error: io::Error) -> String {
    format!("Could not read {}: {error}", path.display())
}

fn if_present<T>(result: io::Result<T>, path: &Path) -> Result<Option<T>, String> {
    match result {
        Ok(value) => Ok(Some(value)),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(e) => Err(at(path, e)),
    }
}

fn entries(path: &Path) -> Result<Option<Vec<DirEntry>>, String> {
    let Some(dir) = if_present(fs::read_dir(path), path)? else { return Ok(None) };
    let mut entries = dir.collect::<io::Result<Vec<_>>>().map_err(|e| at(path, e))?;
    entries.sort_by_key(DirEntry::file_name);
    Ok(Some(entries))
}

fn visit_files(root: &Path, mut visit: impl FnMut(&Path, &Metadata) -> Result<(), String>) -> Result<(), String> {
    let mut pending = vec![root.to_path_buf()];
    while let Some(dir) = pending.pop() {
        for entry in entries(&dir)?.unwrap_or_default() {
            // DirEntry::metadata leaves symlinks alone.
            let path = entry.path();
            let meta = entry.metadata().map_err(|e| at(&path, e))?;
            if meta.is_dir() {
                pending.push(path);
            } else if meta.is_file() {
                visit(&path, &meta)?;
            }
        }
    }
    Ok(())
}
