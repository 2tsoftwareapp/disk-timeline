//! Folders that grew far more in a day than they usually do.

use crate::db::{self, Scan};
use crate::rules;
use rusqlite::{Connection, Result};

/// Days of scans before the usual change of a folder means anything.
const DAYS: usize = 14;
/// How far back to look for something unusual.
const RECENT: usize = 7;
const FLOOR: f64 = (1u64 << 30) as f64;
const DAY: f64 = 86400.0;

#[derive(Clone, Debug, PartialEq)]
pub struct Insight {
    /// From just below the scanned folder down.
    pub chain: Vec<(i64, String)>,
    /// Growth over the day, in bytes.
    pub grew: i64,
    /// What the folder does on other days.
    pub usual: (i64, i64),
    /// The two scans it happened between.
    pub old: i64,
    pub new: i64,
    /// Local date of the newer one.
    pub day: String,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Insights {
    /// This many more days of scans are needed.
    Waiting(usize),
    /// Latest first.
    Found(Vec<Insight>),
}

/// The last scan of each of the last 30 days.
fn daily(scans: Vec<Scan>) -> Vec<Scan> {
    let since = scans.last().map_or(0, |s| s.taken - 30 * 86400);
    let mut days: Vec<Scan> = Vec::new();
    for scan in scans.into_iter().filter(|s| s.taken >= since) {
        if days.last().is_some_and(|d| d.day == scan.day) {
            days.pop();
        }
        days.push(scan);
    }
    days
}

fn median(values: &mut [f64]) -> f64 {
    values.sort_by(f64::total_cmp);
    let mid = values.len() / 2;
    if values.len() % 2 == 1 { values[mid] } else { (values[mid - 1] + values[mid]) / 2.0 }
}

/// The median, less and plus three times the median distance from it.
fn usual(mut changes: Vec<f64>) -> (f64, f64) {
    let middle = median(&mut changes);
    let mut away: Vec<f64> = changes.iter().map(|c| (c - middle).abs()).collect();
    let spread = 3.0 * median(&mut away);
    (middle - spread, middle + spread)
}

pub fn insights(db: &Connection, root: &str) -> Result<Insights> {
    let scans = daily(db::scans(db, root)?);
    if scans.len() < DAYS {
        return Ok(Insights::Waiting(DAYS - scans.len()));
    }
    let mut found: Vec<Insight> = Vec::new();
    for i in (scans.len().saturating_sub(RECENT)..scans.len()).rev() {
        let (old, new) = (&scans[i - 1], &scans[i]);
        // Days without a scan are spread evenly, so a week's growth does not pass for one day's.
        let per_day = |i: usize, bytes: f64| bytes / ((scans[i].taken - scans[i - 1].taken) as f64 / DAY).max(1.0);
        let (before, after, _) = db::totals(db, old.id, new.id)?;
        for hot in db::growth(db, old.id, new.id, after as i64 - before as i64)? {
            let Some(&(dir, _)) = hot.chain.last() else { continue };
            // Said once, for the latest day it happened.
            if per_day(i, hot.grew as f64) < FLOOR || found.iter().any(|f| f.chain.last().is_some_and(|c| c.0 == dir)) {
                continue;
            }
            let sizes = rules::history(db, dir, &scans)?;
            let change = |i: usize| Some(per_day(i, sizes[i]? as f64 - sizes[i - 1]? as f64));
            let others: Vec<f64> = (1..scans.len()).filter(|&j| j != i).filter_map(change).collect();
            let (Some(grew), false) = (change(i), others.is_empty()) else { continue };
            let usual = usual(others);
            if grew > usual.1 {
                let usual = (usual.0 as i64, usual.1 as i64);
                found.push(Insight { chain: hot.chain, grew: grew as i64, usual, old: old.id, new: new.id, day: new.day.clone() });
            }
        }
    }
    Ok(Insights::Found(found))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::tests::Temp;
    use crate::scan::{Dir, Tree};

    #[test]
    fn only_growth_out_of_the_ordinary_is_named() {
        let t = Temp::new("insights");
        let mut db = db::open(&t.0.join("data/db.sqlite")).unwrap();
        let gb = |n: u64| n << 30;
        let (mut busy, mut quiet) = (gb(1), gb(1));
        for day in 0..20u64 {
            // One folder gains 2 GB every day, the other nothing until day 17.
            busy += gb(2);
            quiet += if day == 17 { gb(3) } else { 0 };
            let dir = |parent, name: &str, own, total| Dir { parent, name: name.into(), own, total, partial: false };
            let dirs = vec![dir(0, "/r", 0, busy + quiet), dir(0, "busy", busy, busy), dir(0, "quiet", quiet, quiet)];
            db::save(&mut db, &Tree { dirs, ..Tree::default() }, (20_000 + day as i64) * 86400 + 43200, &[]).unwrap();
            if day == 9 {
                assert_eq!(insights(&db, "/r").unwrap(), Insights::Waiting(4));
            }
        }
        let Insights::Found(found) = insights(&db, "/r").unwrap() else { panic!("enough days") };
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!(found[0].chain[0].1, "quiet");
        assert_eq!((found[0].grew, found[0].usual), (3 << 30, (0, 0)));
    }
}
