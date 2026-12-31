//! A daily scan can suggest folders, but only the window can approve a move.

use crate::cleaning::{self, Cleaning};
use crate::{actions, db, disk, theme};
use std::path::Path;

pub(crate) fn after_daily_scan(db_path: &Path) -> Result<(), String> {
    daily(db_path, &disk::home(), actions::notify_daily)
}

pub(crate) fn daily(
    db_path: &Path, home: &Path, notify: impl FnOnce(&Path, &str, &str, &str) -> Result<(), String>,
) -> Result<(), String> {
    let db = db::open(db_path).map_err(|e| format!("Cannot open the scan history. {e}"))?;
    if !cleaning::rules(&db)?.iter().any(|r| r.enabled) {
        return Ok(());
    }
    Cleaning::new(&db, home)?.evaluate()?;
    let total = cleaning::waiting_total(&db)?;
    if cleaning::should_notify(total, 5 << 30) {
        let title = format!("{} to review", theme::size(total));
        notify(db_path, "review", &title, "Open Disk Timeline to decide. Nothing was moved.")?;
    }
    Ok(())
}
