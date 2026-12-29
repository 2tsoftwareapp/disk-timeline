//! The little date arithmetic the range picker needs. Days are `YYYY-MM-DD` strings, which sort
//! in date order.

pub fn month_len(year: i32, month: u32) -> u32 {
    match month {
        2 if year % 4 == 0 && (year % 100 != 0 || year % 400 == 0) => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

/// Weekday of the 1st of the month, Monday = 0 (Sakamoto's method).
pub fn first_weekday(year: i32, month: u32) -> u32 {
    const SHIFT: [i32; 12] = [0, 3, 2, 5, 0, 3, 5, 1, 4, 6, 2, 4];
    let y = if month < 3 { year - 1 } else { year };
    let sunday_based = (y + y / 4 - y / 100 + y / 400 + SHIFT[month as usize - 1] + 1).rem_euclid(7);
    (sunday_based as u32 + 6) % 7
}

/// The month `by` months away.
pub fn shift(year: i32, month: u32, by: i32) -> (i32, u32) {
    let months = year * 12 + month as i32 - 1 + by;
    (months.div_euclid(12), months.rem_euclid(12) as u32 + 1)
}

pub fn day(year: i32, month: u32, date: u32) -> String {
    format!("{year:04}-{month:02}-{date:02}")
}

/// Days since 1 January 1970, or 0 for something that is not a day.
pub fn number(day: &str) -> i64 {
    let (Some((year, month)), Some(date)) = (month_of(day), day.get(8..10).and_then(|d| d.parse::<i64>().ok())) else { return 0 };
    let years = year as i64 - 1;
    let before = years * 365 + years / 4 - years / 100 + years / 400 - 719_162;
    before + (1..month).map(|m| month_len(year, m) as i64).sum::<i64>() + date - 1
}

/// Year and month of a `YYYY-MM-DD` day.
pub fn month_of(day: &str) -> Option<(i32, u32)> {
    Some((day.get(0..4)?.parse().ok()?, day.get(5..7)?.parse().ok()?))
}

/// Indices of the two scans a range of days compares: the last scan by the end of each day. A
/// range that starts before the first scan, or on a single day, starts from the first scan in it.
/// `days` is one entry per scan, oldest first.
pub fn scans_between(days: &[&str], a: &str, b: &str) -> Option<(usize, usize)> {
    let (a, b) = if a <= b { (a, b) } else { (b, a) };
    let by_end_of_a = days.iter().rposition(|d| *d <= a).filter(|_| a != b);
    let old = by_end_of_a.or_else(|| days.iter().position(|d| *d >= a))?;
    let new = days.iter().rposition(|d| *d <= b)?;
    (old < new).then_some((old, new))
}

pub const MONTHS: [&str; 12] = ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];

/// "2026-12-29" as "29 Dec".
pub fn short(day: &str) -> String {
    let month = month_of(day).and_then(|(_, month)| MONTHS.get((month as usize).checked_sub(1)?));
    match (month, day.get(8..10)) {
        (Some(month), Some(date)) => format!("{} {}", date.trim_start_matches('0'), &month[..3]),
        _ => day.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn days_are_numbered_from_1970() {
        assert_eq!([number("1970-01-01"), number("2000-03-01"), number("2026-12-29")], [0, 11_017, 20_816]);
    }

    #[test]
    fn short_days() {
        assert_eq!(short("2026-12-29"), "29 Dec");
        assert_eq!(short("2026-05-01"), "1 May");
        assert_eq!(short("odd"), "odd");
    }

    #[test]
    fn month_grid_and_range() {
        // 1 December 2026 is a Tuesday.
        assert_eq!(first_weekday(2026, 12), 1);
        assert_eq!((month_len(2028, 2), month_len(2026, 2)), (29, 28));
        let days = ["2026-12-28", "2026-12-29", "2026-12-29"];
        assert_eq!(scans_between(&days, "2026-12-29", "2026-12-28"), Some((0, 2)));
        assert_eq!(scans_between(&days, "2026-12-29", "2026-12-29"), Some((1, 2)));
        assert_eq!(scans_between(&days, "2026-12-28", "2026-12-28"), None);
        assert_eq!(scans_between(&days, "2026-12-01", "2026-12-29"), Some((0, 2)));
        assert_eq!(scans_between(&days, "2026-11-01", "2026-11-30"), None);
    }
}
