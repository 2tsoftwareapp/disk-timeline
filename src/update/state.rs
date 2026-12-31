//! Older versions reject unfamiliar settings, so keep this beside them.

use super::Version;
use std::fs;
use std::io::{self, Write};
use std::path::Path;

#[derive(Clone, Debug, PartialEq)]
pub struct State {
    pub auto: bool,
    pub checked: Option<i64>,
    pub skipped: Option<Version>,
}

impl Default for State {
    fn default() -> Self {
        Self { auto: true, checked: None, skipped: None }
    }
}

impl State {
    /// Start a new day of checks if the clock moved back past the last one.
    pub fn due(&self, now: i64) -> bool {
        self.auto && self.checked.is_none_or(|last| now < last || now.saturating_sub(last) >= 86400)
    }

    pub fn load(db_path: &Path) -> Result<Self, String> {
        match fs::read_to_string(db_path.with_file_name("update")) {
            Ok(text) => Ok(Self::parse(&text).unwrap_or_default()),
            Err(e) if matches!(e.kind(), io::ErrorKind::NotFound | io::ErrorKind::InvalidData) => Ok(Self::default()),
            Err(e) => Err(format!("Could not read the update settings. {e}")),
        }
    }

    fn parse(text: &str) -> Option<Self> {
        let mut state = Self::default();
        for line in text.lines() {
            let Some((name, value)) = line.split_once('=') else { continue };
            let value = value.trim();
            match name.trim() {
                "auto" => state.auto = match value { "0" => false, "1" => true, _ => return None },
                "checked" => state.checked = Some(value.parse().ok().filter(|n| *n >= 0)?),
                "skipped" => state.skipped = Some(Version::parse(value)?),
                _ => {}
            }
        }
        Some(state)
    }

    pub fn save(&self, db_path: &Path) -> Result<(), String> {
        let mut text = format!("auto = {}\n", u8::from(self.auto));
        if let Some(time) = self.checked {
            text.push_str(&format!("checked = {time}\n"));
        }
        if let Some(version) = self.skipped {
            text.push_str(&format!("skipped = {version}\n"));
        }
        write(db_path, &text).map_err(|e| format!("Could not save the update settings. {e}"))
    }
}

fn write(db_path: &Path, text: &str) -> io::Result<()> {
    let path = db_path.with_file_name("update");
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let tmp = path.with_file_name(format!("update.{}.tmp", std::process::id()));
    let mut file = fs::File::create_new(&tmp)?;
    let result = file.write_all(text.as_bytes()).and_then(|_| fs::rename(&tmp, path));
    if result.is_err() {
        let _ = fs::remove_file(tmp);
    }
    result
}

pub fn should_tell(state: &State, version: Version) -> bool {
    state.skipped.is_none_or(|skipped| version > skipped)
}
