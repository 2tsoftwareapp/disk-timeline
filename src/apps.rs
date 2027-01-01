//! Which app a folder belongs to.

mod inventory;
mod mapping;

use crate::db::Stored;
pub(crate) use mapping::{MACOS, OTHER};
use mapping::{Owners, Platform};
use rusqlite::{Connection, params};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Installed {
    pub id: String,
    pub name: String,
    /// Empty when the installer did not record a location.
    pub path: PathBuf,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Usage {
    pub id: String,
    pub name: String,
    pub bytes: u64,
    /// Each folder's bytes exclude any separately listed descendants.
    pub folders: Vec<(PathBuf, u64)>,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Growth {
    pub id: String,
    pub name: String,
    pub old: u64,
    pub new: u64,
}

impl Growth {
    pub(crate) fn delta(&self) -> i64 {
        self.new as i64 - self.old as i64
    }
}

/// Lists apps registered on this system. A failed listing cannot establish removals.
pub(crate) fn installed(home: &Path) -> Result<Vec<Installed>, String> {
    let mut apps = inventory::native(home)?;
    apps.sort_by(|a, b| a.id.cmp(&b.id).then_with(|| a.path.cmp(&b.path)));
    apps.dedup_by(|a, b| a.id == b.id && a.path == b.path);
    Ok(apps)
}

/// A single lookup for fixtures. A scan builds the index just once for all folders.
#[cfg(test)]
pub(crate) fn owner(path: &Path, home: &Path, installed: &[Installed]) -> Option<String> {
    Owners::new(Platform::CURRENT, home, installed)
        .owner(path)
        .map(str::to_owned)
}

/// Splits one recorded scan by app. A bundle outside the scan root contributes no bytes.
/// Folded folders count where the scan kept their bytes. Other has no folder breakdown.
pub(crate) fn usage(
    db: &Connection,
    scan: i64,
    home: &Path,
    installed: &[Installed],
) -> Result<Vec<Usage>, String> {
    usage_on(db, scan, &Owners::new(Platform::CURRENT, home, installed))
}

fn usage_on(db: &Connection, scan: i64, owners: &Owners<'_>) -> Result<Vec<Usage>, String> {
    let read = |e| format!("Could not read app usage for scan {scan}: {e}");
    let mut query = db
        .prepare(
            "SELECT d.id, d.parent, d.name, s.own, scans.total
         FROM scans JOIN sizes s ON s.scan = scans.id JOIN dirs d ON d.id = s.dir
         WHERE scans.id = ?1 ORDER BY d.id",
        )
        .map_err(read)?;
    let mut rows = query.query([scan]).map_err(read)?;
    let mut dirs = HashMap::<i64, (PathBuf, Option<(&str, usize)>)>::new();
    let mut found = HashMap::<&str, Usage>::new();
    let mut other = 0;
    let mut total = None;

    while let Some(row) = rows.next().map_err(read)? {
        let (id, parent, name, own): (i64, i64, String, u64) = (
            row.get(0).map_err(read)?,
            row.get(1).map_err(read)?,
            row.get(2).map_err(read)?,
            row.get(3).map_err(read)?,
        );
        let (path, above) = if parent == 0 {
            total = Some(row.get::<_, u64>(4).map_err(read)?);
            (PathBuf::from(name), None)
        } else {
            let (path, above) = dirs
                .get(&parent)
                .ok_or_else(|| format!("Scan {scan} is missing a parent folder."))?;
            (path.join(name), *above)
        };

        // Parents precede children in the database. An exact installation path can start a new
        // folder inside an already attributed tree.
        let matched = if parent == 0 {
            owners.owner(&path)
        } else {
            owners
                .at_installation(&path)
                .or_else(|| above.map(|(app, _)| app))
                .or_else(|| owners.data(&path))
        };
        let folder = if let Some(app) = matched {
            let usage = found.entry(app).or_insert_with(|| Usage {
                id: app.into(),
                name: owners.name(app).into(),
                bytes: 0,
                folders: Vec::new(),
            });
            let index = match above {
                Some((id, index)) if id == app => index,
                _ => {
                    usage.folders.push((path.clone(), 0));
                    usage.folders.len() - 1
                }
            };
            usage.bytes += own;
            usage.folders[index].1 += own;
            Some((app, index))
        } else {
            other += own;
            None
        };
        dirs.insert(id, (path, folder));
    }

    let total = total.ok_or_else(|| format!("Scan {scan} has no recorded folders."))?;
    if found.values().map(|app| app.bytes).sum::<u64>() + other != total {
        return Err(format!(
            "Folder sizes do not add up to the total for scan {scan}."
        ));
    }

    let mut result: Vec<_> = found.into_values().collect();
    for app in &mut result {
        app.folders
            .sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    }
    result.sort_by(|a, b| b.bytes.cmp(&a.bytes).then_with(|| a.id.cmp(&b.id)));
    result.push(Usage {
        id: OTHER.into(),
        name: "Other".into(),
        bytes: other,
        folders: Vec::new(),
    });
    Ok(result)
}

/// Compares recorded usage by app id, treating an absent row as zero bytes.
pub(crate) fn growth(before: &[Usage], now: &[Usage]) -> Vec<Growth> {
    let mut changes = BTreeMap::new();
    for app in before {
        changes.insert(
            &app.id,
            Growth {
                id: app.id.clone(),
                name: app.name.clone(),
                old: app.bytes,
                new: 0,
            },
        );
    }
    for app in now {
        let change = changes.entry(&app.id).or_insert_with(|| Growth {
            id: app.id.clone(),
            name: String::new(),
            old: 0,
            new: 0,
        });
        change.name.clone_from(&app.name);
        change.new = app.bytes;
    }
    changes.into_values().collect()
}

impl From<&Usage> for Stored {
    fn from(app: &Usage) -> Self {
        Self {
            source: "app".into(),
            id: app.id.clone(),
            name: app.name.clone(),
            bytes: app.bytes,
        }
    }
}

/// Finds apps missing from a successful, nonempty inventory. Attribute the current scan with
/// both inventories so folders of an absent app still have an owner.
pub(crate) fn leftovers(
    before: &[Installed],
    now: Option<&[Installed]>,
    usage: &[Usage],
) -> Vec<Usage> {
    leftovers_on(Platform::CURRENT, before, now, usage, |path| path.is_dir())
}

fn leftovers_on(
    platform: Platform,
    before: &[Installed],
    now: Option<&[Installed]>,
    usage: &[Usage],
    mounted: impl Fn(&Path) -> bool,
) -> Vec<Usage> {
    let Some(now) = now.filter(|apps| !apps.is_empty()) else {
        return Vec::new();
    };
    let mut gone = HashSet::new();
    let mut keep = HashSet::new();
    let current_ids: HashSet<_> = now.iter().map(|app| app.id.as_str()).collect();
    for old in before {
        let still_installed = current_ids.contains(old.id.as_str())
            || (!old.path.as_os_str().is_empty()
                && now
                    .iter()
                    .any(|app| platform.same_path(&old.path, &app.path)));
        if still_installed
            || platform
                .volume(&old.path)
                .is_some_and(|root| !mounted(&root))
        {
            keep.insert(&old.id);
        } else {
            gone.insert(&old.id);
        }
    }
    usage
        .iter()
        .filter(|app| !app.folders.is_empty() && gone.contains(&app.id) && !keep.contains(&app.id))
        .cloned()
        .collect()
}

/// Replaces one scan's inventory as text. Each location for an id gets its own row.
pub(crate) fn save_installed(
    db: &mut Connection,
    scan: i64,
    apps: &[Installed],
) -> Result<(), String> {
    let save = |e| format!("Could not save installed apps for scan {scan}: {e}");
    let tx = db.transaction().map_err(save)?;
    tx.query_row("SELECT id FROM scans WHERE id = ?1", [scan], |_| Ok(()))
        .map_err(save)?;
    tx.execute(
        "DELETE FROM items WHERE scan = ?1 AND source = 'installed'",
        [scan],
    )
    .map_err(save)?;
    {
        let mut insert = tx
            .prepare(
                "INSERT OR REPLACE INTO items VALUES (?1, 'installed', json_array(?2, ?3), ?4, 0)",
            )
            .map_err(save)?;
        for app in apps {
            let path = app
                .path
                .to_str()
                .ok_or_else(|| format!("The path for {} cannot be saved as text.", app.name))?;
            insert
                .execute(params![scan, app.id, path, app.name])
                .map_err(save)?;
        }
    }
    tx.commit().map_err(save)
}

/// A folder can outlive its app by many scans. Keep each earlier location once.
pub(crate) fn previous(db: &Connection, scan: i64) -> Result<Vec<Installed>, String> {
    inventory_rows(db, scan,
        "SELECT json_extract(i.id, '$[0]'), i.name, json_extract(i.id, '$[1]') FROM items i
         JOIN scans s ON s.id = i.scan
         WHERE i.source = 'installed' AND i.scan < ?1 AND s.root = (SELECT root FROM scans WHERE id = ?1)
         GROUP BY i.id ORDER BY max(i.scan) DESC")
}

/// Reads the inventory recorded with a scan. A scan without an inventory returns an empty list.
pub(crate) fn load_installed(db: &Connection, scan: i64) -> Result<Vec<Installed>, String> {
    inventory_rows(db, scan,
        "SELECT json_extract(id, '$[0]'), name, json_extract(id, '$[1]') FROM items
         WHERE scan = ?1 AND source = 'installed' ORDER BY 1, 3")
}

fn inventory_rows(db: &Connection, scan: i64, sql: &str) -> Result<Vec<Installed>, String> {
    let read = |e| format!("Could not read installed apps for scan {scan}: {e}");
    db.prepare(sql)
    .map_err(read)?
    .query_map([scan], |row| {
        Ok(Installed {
            id: row.get(0)?,
            name: row.get(1)?,
            path: PathBuf::from(row.get::<_, String>(2)?),
        })
    })
    .map_err(read)?
    .collect::<rusqlite::Result<_>>()
    .map_err(read)
}

#[cfg(test)]
mod tests;
