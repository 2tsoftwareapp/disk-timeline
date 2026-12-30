//! What apps held, day by day. Only sums and peaks are kept, so a day stays the same small size however often it is read.

use rusqlite::{Connection, TransactionBehavior, params};
use std::collections::HashMap;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};
use crate::db;
use crate::memory::{self, Reading};

/// Seconds between two saved readings.
const EVERY: i64 = 600;
/// The many tiny programs of the system say nothing and would fill the history.
const FLOOR: u64 = 10 << 20;

type Outcome<T> = Result<T, Box<dyn std::error::Error>>;

#[derive(Clone, Debug, PartialEq)]
pub struct Day {
    /// `YYYY-MM-DD`, local time.
    pub day: String,
    /// The average over the day's readings, and the highest of them.
    pub used: u64,
    pub peak: u64,
    pub total: u64,
}

/// What an app held on two days, on average while it ran. 0 for a day it was not seen.
#[derive(Clone, Debug, PartialEq)]
pub struct Compared {
    pub id: String,
    pub name: String,
    pub old: u64,
    pub new: u64,
    /// The most it held on the newer day.
    pub peak: u64,
}

fn now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

fn due(db: &Connection, now: i64) -> rusqlite::Result<bool> {
    let last: Option<i64> = db.query_row("SELECT max(last) FROM memory_days", [], |r| r.get(0))?;
    // A clock that was set back would otherwise stop the history until it has caught up.
    Ok(last.is_none_or(|last| now < last || now - last >= EVERY))
}

/// Reads the memory and saves it, if the last saved reading is old enough.
pub fn record(db_path: &Path) -> Outcome<()> {
    if due(&db::open(db_path)?, now())? {
        save(db_path, &memory::read()?)?;
    }
    Ok(())
}

/// Saves a reading, unless the last one is too recent.
pub fn save(db_path: &Path, reading: &Reading) -> Outcome<()> {
    Ok(save_at(&mut db::open(db_path)?, reading, now())?)
}

fn save_at(db: &mut Connection, reading: &Reading, now: i64) -> rusqlite::Result<()> {
    // Taken before looking, as the window and the icon may both be about to save.
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    if !due(&tx, now)? {
        return Ok(());
    }
    let day: String = tx.query_row("SELECT date(?1, 'unixepoch', 'localtime')", [now], |r| r.get(0))?;
    let totals = &reading.totals;
    tx.execute(
        "INSERT INTO memory_days(day, readings, used, peak, total, last) VALUES(?1, 1, ?2, ?2, ?3, ?4)
         ON CONFLICT(day) DO UPDATE SET readings = readings + 1, used = used + excluded.used, peak = max(peak, excluded.peak),
             total = excluded.total, last = excluded.last",
        params![day, totals.used as i64, totals.total as i64, now],
    )?;
    {
        let mut add = tx.prepare(
            "INSERT INTO memory_apps(day, app, name, readings, bytes, peak) VALUES(?1, ?2, ?3, 1, ?4, ?4)
             ON CONFLICT(day, app) DO UPDATE SET readings = readings + 1, bytes = bytes + excluded.bytes, peak = max(peak, excluded.peak)",
        )?;
        for app in reading.apps.iter().filter(|a| a.bytes >= FLOOR) {
            add.execute(params![day, app.id, app.name, app.bytes as i64])?;
        }
    }
    for table in ["memory_days", "memory_apps"] {
        tx.execute(&format!("DELETE FROM {table} WHERE day < date(?1, '-1 year')"), [&day])?;
    }
    tx.commit()
}

/// Oldest first.
pub fn days(db: &Connection) -> rusqlite::Result<Vec<Day>> {
    db.prepare("SELECT day, used / readings, peak, total FROM memory_days ORDER BY day")?
        .query_map([], |r| {
            Ok(Day { day: r.get(0)?, used: r.get::<_, i64>(1)? as u64, peak: r.get::<_, i64>(2)? as u64, total: r.get::<_, i64>(3)? as u64 })
        })?
        .collect()
}

/// Every app of the two days, the largest on the newer one first.
pub fn compare(db: &Connection, old: &str, new: &str) -> rusqlite::Result<Vec<Compared>> {
    let mut apps: HashMap<String, Compared> = HashMap::new();
    let mut read = db.prepare("SELECT app, name, bytes / readings, peak FROM memory_apps WHERE day = ?1")?;
    for (day, newer) in [(old, false), (new, true)] {
        let mut rows = read.query([day])?;
        while let Some(row) = rows.next()? {
            let (id, bytes): (String, i64) = (row.get(0)?, row.get(2)?);
            let app = apps.entry(id.clone()).or_insert(Compared { id, name: row.get(1)?, old: 0, new: 0, peak: 0 });
            if newer {
                app.new = bytes as u64;
                app.peak = row.get::<_, i64>(3)? as u64;
            } else {
                app.old = bytes as u64;
            }
        }
    }
    let mut apps: Vec<Compared> = apps.into_values().collect();
    apps.sort_by(|a, b| (b.new, b.old).cmp(&(a.new, a.old)).then_with(|| a.id.cmp(&b.id)));
    Ok(apps)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::memory::{App, Totals};
    use rusqlite::OptionalExtension;

    /// Saves one reading at noon, local time, `ago` days before a fixed day.
    pub(crate) fn fill(db_path: &Path, ago: i64, minutes: i64, used: u64, apps: &[(&str, u64)]) {
        let mut db = db::open(db_path).unwrap();
        let noon: i64 = db.query_row("SELECT CAST(strftime('%s', '2026-12-29 12:00', 'utc') AS INTEGER)", [], |r| r.get(0)).unwrap();
        let apps = apps.iter()
            .map(|&(name, bytes)| App { id: format!("/{name}.app"), name: name.into(), path: None, bytes, processes: Vec::new(), started_by: Vec::new() })
            .collect();
        let reading = Reading { totals: Totals { used, total: 16 << 30, swapped: None }, apps };
        save_at(&mut db, &reading, noon - ago * 86400 + minutes * 60).unwrap();
    }

    #[test]
    fn a_day_keeps_averages_and_peaks() {
        let dir = db::tests::Temp::new("memory-days");
        let path = dir.0.join("db.sqlite");
        fill(&path, 1, 0, 4 << 30, &[("Web", 1 << 30), ("Gone", 200 << 20)]);
        fill(&path, 0, 0, 6 << 30, &[("Web", 2 << 30), ("Tiny", 1 << 20)]);
        // Too soon after the last one.
        fill(&path, 0, 5, 16 << 30, &[("Web", 16 << 30)]);
        fill(&path, 0, 10, 8 << 30, &[("Web", 4 << 30), ("New", 50 << 20)]);
        let db = db::open(&path).unwrap();
        let day = |day: &str, used: u64, peak: u64| Day { day: day.into(), used: used << 30, peak: peak << 30, total: 16 << 30 };
        assert_eq!(days(&db).unwrap(), [day("2026-12-28", 4, 4), day("2026-12-29", 7, 8)]);

        let found = compare(&db, "2026-12-28", "2026-12-29").unwrap();
        let rows: Vec<_> = found.iter().map(|c| (c.name.as_str(), c.old >> 20, c.new >> 20, c.peak >> 20)).collect();
        // An app that ran for part of the day is averaged over that part.
        assert_eq!(rows, [("Web", 1024, 3072, 4096), ("New", 0, 50, 50), ("Gone", 200, 0, 0)]);
    }

    #[test]
    fn a_year_is_kept_and_a_clock_set_back_does_not_stop_it() {
        let dir = db::tests::Temp::new("memory-year");
        let path = dir.0.join("db.sqlite");
        fill(&path, 400, 0, 1, &[("Old", 1 << 30)]);
        fill(&path, 0, 0, 1, &[]);
        fill(&path, 2, 0, 1, &[]);
        let db = db::open(&path).unwrap();
        assert_eq!(days(&db).unwrap().iter().map(|d| d.day.as_str()).collect::<Vec<_>>(), ["2026-12-27", "2026-12-29"]);
        let left: Option<i64> = db.query_row("SELECT 1 FROM memory_apps", [], |r| r.get(0)).optional().unwrap();
        assert_eq!(left, None);
    }

    #[test]
    fn recording_saves_this_computer_once() {
        let dir = db::tests::Temp::new("memory-record");
        let path = dir.0.join("db.sqlite");
        record(&path).unwrap();
        record(&path).unwrap();
        let readings: i64 = db::open(&path).unwrap().query_row("SELECT sum(readings) FROM memory_days", [], |r| r.get(0)).unwrap();
        assert_eq!(readings, 1);
    }
}
