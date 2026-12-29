//! When to send a notification. Kept as `name = number` lines beside the database.

use std::path::Path;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Settings {
    /// Growth in about a day, in GB.
    pub growth_gb: u64,
    /// Free space, as a share of the disk.
    pub free_percent: u64,
    /// Days until the disk is full, by the forecast.
    pub full_days: u64,
}

impl Default for Settings {
    fn default() -> Self {
        Settings { growth_gb: 5, free_percent: 10, full_days: 7 }
    }
}

impl Settings {
    pub fn load(db_path: &Path) -> Result<Settings, String> {
        let text = match std::fs::read_to_string(db_path.with_file_name("settings")) {
            Ok(text) => text,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Settings::default()),
            Err(e) => return Err(format!("settings: {e}")),
        };
        let mut s = Settings::default();
        for line in text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')) {
            let wrong = || format!("settings: \"{line}\" is not a setting");
            let (name, value) = line.split_once('=').ok_or_else(wrong)?;
            let value: u64 = value.trim().parse().map_err(|_| wrong())?;
            match name.trim() {
                "growth_gb" => s.growth_gb = value,
                "free_percent" => s.free_percent = value,
                "full_days" => s.full_days = value,
                _ => return Err(wrong()),
            }
        }
        Ok(s)
    }

    pub fn save(&self, db_path: &Path) -> Result<(), String> {
        let text = format!("growth_gb = {}\nfree_percent = {}\nfull_days = {}\n", self.growth_gb, self.free_percent, self.full_days);
        std::fs::write(db_path.with_file_name("settings"), text).map_err(|e| format!("settings: {e}"))
    }

    pub fn nearly_full(&self, free: u64, size: u64) -> bool {
        free as u128 * 100 < size as u128 * self.free_percent as u128
    }
}

#[cfg(test)]
mod tests {
    use super::Settings;

    #[test]
    fn warns_under_the_share_of_free_space() {
        let s = Settings::default();
        assert!(s.nearly_full(9, 100) && !s.nearly_full(10, 100));
        assert!(!Settings { free_percent: 5, ..s }.nearly_full(9, 100));
    }

    #[test]
    fn a_saved_file_reads_back_and_a_broken_one_says_so() {
        let dir = std::env::temp_dir().join(format!("disk-timeline-{}-settings", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let db = dir.join("db.sqlite");
        let none = Settings::load(&db);
        let s = Settings { growth_gb: 2, free_percent: 15, full_days: 3 };
        s.save(&db).unwrap();
        let back = Settings::load(&db);
        std::fs::write(dir.join("settings"), "growth_gb = lots").unwrap();
        let broken = Settings::load(&db);
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!((none, back), (Ok(Settings::default()), Ok(s)));
        assert!(broken.unwrap_err().contains("lots"));
    }
}
