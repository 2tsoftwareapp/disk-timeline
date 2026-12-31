//! Everything the overview, the history chart, the settings and the export need to know.

use crate::actions;
use crate::db::{self, Forecast, Scan};
use crate::export::{self, Format};
use crate::insights::{self, Insight, Insights};
use crate::rules;
use crate::settings::Settings;
use crate::widgets::shorten;
use crate::state::{Page, State, View};
use std::path::{Path, PathBuf};
use std::sync::mpsc::Receiver;

/// One watched folder.
pub(crate) struct Watched {
    pub(crate) root: PathBuf,
    /// The latest scan. None before the first one.
    pub(crate) last: Option<Scan>,
    /// Growth since the scan before it, and that scan's day.
    pub(crate) change: Option<(i64, String)>,
    /// The size over the last scans, oldest first.
    pub(crate) sizes: Vec<u64>,
    pub(crate) free: Option<u64>,
    pub(crate) forecast: Forecast,
    pub(crate) insights: Insights,
}

/// How the history chart groups scans.
#[derive(Default, Clone, Copy, PartialEq)]
pub(crate) enum Group {
    #[default]
    Day,
    Week,
    Month,
}

/// A point of the history chart.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Point {
    /// Index into the scans.
    pub(crate) scan: usize,
    /// None where the size is not known.
    pub(crate) bytes: Option<u64>,
}

/// Something that was done, with what can be done about it.
pub(crate) struct Notice {
    pub(crate) text: String,
    pub(crate) then: Then,
}

pub(crate) enum Then {
    Reveal(PathBuf),
    /// Scan this folder again.
    Unignore(PathBuf),
}

/// The last scan of each group, oldest first.
pub(crate) fn grouped(scans: &[Scan], group: Group) -> Vec<usize> {
    let of = |scan: &Scan| match group {
        Group::Day => scan.day.clone(),
        // 1 January 1970 was a Thursday, so this counts weeks from Monday.
        Group::Week => ((crate::calendar::number(&scan.day) + 3).div_euclid(7)).to_string(),
        Group::Month => scan.day.get(..7).unwrap_or("").to_string(),
    };
    (0..scans.len()).filter(|&i| i + 1 == scans.len() || of(&scans[i]) != of(&scans[i + 1])).collect()
}

fn watched(db_path: &Path, root: PathBuf) -> rusqlite::Result<Watched> {
    let name = root.to_string_lossy().into_owned();
    let db = db::open(db_path).map_err(|e| rusqlite::Error::ToSqlConversionFailure(e.to_string().into()))?;
    let mut scans = db::scans(&db, &name)?;
    let change = match scans.as_slice() {
        [.., before, last] => {
            let (old, new, _) = db::totals(&db, before.id, last.id)?;
            Some((new as i64 - old as i64, before.day.clone()))
        }
        _ => None,
    };
    let recent = &scans[scans.len().saturating_sub(40)..];
    let sizes = match db::root_dir(&db, &name)? {
        Some(top) => rules::history(&db, top, recent)?.into_iter().flatten().collect(),
        None => Vec::new(),
    };
    let free = actions::disk_space(&root).ok().map(|s| s.0);
    let forecast = db::forecast(&scans, free.unwrap_or(0));
    let insights = insights::insights(&db, &name)?;
    Ok(Watched { root, last: scans.pop(), change, sizes, free, forecast, insights })
}

pub(crate) type Overview = Result<Vec<Watched>, String>;

impl State {
    pub(crate) fn set_page(&mut self, page: Page) {
        self.page = page;
        self.show_trash = false;
        self.picker = None;
        self.export_open = false;
        self.refresh();
        self.open_addon();
        if page == Page::Memory {
            self.read_memory();
        }
        self.open_pages();
    }

    pub(crate) fn open_pages(&mut self) {
        match self.page {
            Page::Apps => self.open_storage(),
            Page::Review => self.open_review(),
            _ => {}
        }
    }

    /// Reads every watched folder's history, too slow for the frame that opens the page.
    pub(crate) fn read_overview(&mut self) {
        let (db_path, roots) = (self.db_path.clone(), self.roots.clone());
        self.surveying = Some(self.background(move || {
            roots.into_iter().map(|root| watched(&db_path, root).map_err(|e| e.to_string())).collect()
        }));
    }

    pub(crate) fn poll_overview(&mut self) -> bool {
        let mut changed = self.poll_search();
        if let Some(Ok(read)) = self.surveying.as_ref().map(Receiver::try_recv) {
            self.surveying = None;
            changed = true;
            match read {
                Ok(watched) => self.watched = watched,
                Err(e) => self.error = Some(e),
            }
        }
        if let Some(Ok(written)) = self.exporting.as_ref().map(Receiver::try_recv) {
            self.exporting = None;
            changed = true;
            match written {
                Ok(path) => {
                    let name = path.file_name().unwrap_or_default().to_string_lossy();
                    let folder = path.parent().and_then(Path::file_name).unwrap_or_default().to_string_lossy();
                    self.notice = Some(Notice { text: format!("Saved {} in {}", shorten(&name, 48), shorten(&folder, 32)), then: Then::Reveal(path) });
                }
                Err(e) => self.error = Some(e),
            }
        }
        changed
    }

    pub(crate) fn open_watched(&mut self, root: PathBuf) {
        self.page = Page::Changes;
        self.switch_root(root);
    }

    /// Shows the day and folder an insight is about.
    pub(crate) fn open_insight(&mut self, root: PathBuf, insight: &Insight) {
        self.view = View::List;
        self.open_watched(root);
        let at = |id: i64| self.scans.iter().position(|s| s.id == id);
        let (Some(old), Some(new)) = (at(insight.old), at(insight.new)) else { return };
        self.trail.truncate(1);
        self.trail.extend(insight.chain.iter().cloned());
        self.compare(old, new);
    }

    /// The history of the folder on screen.
    pub(crate) fn read_history(&mut self) {
        self.history.clear();
        let Some(&(dir, _)) = self.trail.last() else { return };
        let sizes = db::open(&self.db_path).and_then(|db| Ok(rules::history(&db, dir, &self.scans)?));
        match sizes {
            Ok(sizes) => {
                self.history = grouped(&self.scans, self.group).into_iter().map(|scan| Point { scan, bytes: sizes[scan] }).collect();
            }
            Err(e) => self.error = Some(e.to_string()),
        }
    }

    pub(crate) fn change_settings(&mut self, change: impl Fn(&mut Settings)) {
        change(&mut self.settings);
        self.error = self.settings.save(&self.db_path).err();
    }

    fn save_ignored(&mut self, ignored: Vec<PathBuf>) -> bool {
        match rules::save_ignored(&self.db_path, &ignored) {
            Ok(()) => self.ignored = ignored,
            Err(e) => self.error = Some(format!("ignore: {e}")),
        }
        self.error.is_none()
    }

    pub(crate) fn ignore(&mut self, path: PathBuf) {
        self.error = None;
        let mut ignored = self.ignored.clone();
        if !ignored.contains(&path) {
            ignored.push(path.clone());
        }
        if self.save_ignored(ignored) {
            let name = path.file_name().unwrap_or(path.as_os_str()).to_string_lossy();
            let name = shorten(&name, 48);
            self.notice = Some(Notice { text: format!("{name} is left out from the next scan on"), then: Then::Unignore(path) });
        }
    }

    pub(crate) fn unignore(&mut self, path: &Path) {
        self.error = None;
        let ignored = self.ignored.iter().filter(|p| *p != path).cloned().collect();
        self.save_ignored(ignored);
    }

    /// Writes the two scans on screen into the downloads folder.
    pub(crate) fn export(&mut self, format: Format) {
        self.export_open = false;
        let (Some(old), Some(new)) = (self.scans.get(self.old), self.scans.get(self.new)) else { return };
        let (pair, db_path, root) = ((old.id, new.id), self.db_path.clone(), self.root.clone());
        let downloads = self.home.join("Downloads");
        let folder = if downloads.is_dir() { downloads } else { self.home.clone() };
        self.error = None;
        self.exporting = Some(self.background(move || export::write(&db_path, &root, pair, format, &folder)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_group_keeps_its_last_scan() {
        let scan = |day: &str| Scan { id: 0, taken: 0, when: String::new(), day: day.into(), total: 0, level: 0, avail: None, detailed: false };
        // Friday, Sunday, Monday, Monday, then the next month.
        let scans = ["2026-11-27", "2026-11-29", "2026-11-30", "2026-11-30", "2026-12-01"].map(scan);
        assert_eq!(grouped(&scans, Group::Day), [0, 1, 3, 4]);
        assert_eq!(grouped(&scans, Group::Week), [1, 4]);
        assert_eq!(grouped(&scans, Group::Month), [3, 4]);
    }
}
