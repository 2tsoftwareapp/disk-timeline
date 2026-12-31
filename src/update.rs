//! Whether there is a newer version, and fetching it.

mod download;
mod http;
mod state;
#[cfg(test)]
mod tests;

pub(crate) use download::{Download, Installer, Progress};
pub(crate) use state::{State, should_tell};

use rusqlite::Connection;
use std::fmt;
use std::process::Command;

const LATEST: &str = "https://api.github.com/repos/2tsoftwareapp/disk-timeline/releases/latest";
const RELEASES: &str = "https://github.com/2tsoftwareapp/disk-timeline/releases";
const UNEXPECTED: &str = "The update service gave an unexpected answer.";

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub(crate) struct Version(u64, u64, u64);

impl Version {
    pub fn parse(text: &str) -> Option<Self> {
        let mut parts = text.strip_prefix('v').unwrap_or(text).split('.');
        let mut number = || {
            let part = parts.next()?;
            if part.bytes().all(|b| b.is_ascii_digit()) { part.parse().ok() } else { None }
        };
        let version = Self(number()?, number()?, number()?);
        parts.next().is_none().then_some(version)
    }
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}.{}", self.0, self.1, self.2)
    }
}

/// Pro announces a version on its own page and never supplies an installer.
#[derive(Clone, Default)]
pub enum Source {
    #[default]
    GitHub,
    Page { version_url: String, page_url: String },
}

/// The two editions have the same app name. Only a GitHub answer can carry an installer.
pub(crate) enum Update {
    GitHub { release: Release, download: Option<Download> },
    Page(Release),
}

#[derive(Clone)]
pub(crate) struct Release {
    pub version: Version,
    pub notes: String,
    pub page_url: String,
}

impl Source {
    pub(crate) fn fetch(&self) -> Result<String, String> {
        let url = match self {
            Self::GitHub => LATEST,
            Self::Page { version_url, .. } => version_url,
        };
        http::get(url)
    }

    pub(crate) fn answer(&self, current: Version, json: &str) -> Result<Option<Update>, String> {
        let db = Connection::open_in_memory().map_err(|e| format!("Could not read the update information. {e}"))?;
        let (tag, notes, page_url) = match self {
            Self::Page { page_url, .. } => {
                let (tag, notes) = db.query_row(
                    "SELECT json_extract(?1, '$.version'), json_extract(?1, '$.notes')", [json],
                    |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)),
                ).map_err(|_| UNEXPECTED)?;
                (tag, notes, page_url.clone())
            }
            Self::GitHub => {
                let (draft, prerelease, tag, notes) = db.query_row(
                    "SELECT json_type(?1, '$.draft'), json_type(?1, '$.prerelease'),
                            json_extract(?1, '$.tag_name'), json_extract(?1, '$.body')", [json],
                    |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?,
                              row.get::<_, String>(2)?, row.get::<_, Option<String>>(3)?)),
                ).map_err(|_| UNEXPECTED)?;
                if draft == "true" || prerelease == "true" {
                    return Ok(None);
                }
                if draft != "false" || prerelease != "false" {
                    return Err(UNEXPECTED.into());
                }
                let page = format!("{RELEASES}/tag/{tag}");
                (tag, notes.unwrap_or_default(), page)
            }
        };
        if tag.split_once('-').is_some_and(|(base, _)| Version::parse(base).is_some()) {
            return Ok(None);
        }
        let version = Version::parse(&tag).ok_or(UNEXPECTED)?;
        if version <= current {
            return Ok(None);
        }
        let release = Release { version, notes, page_url };
        Ok(Some(match self {
            Self::Page { .. } => Update::Page(release),
            Self::GitHub => Update::GitHub { release, download: download::assets(&db, json)? },
        }))
    }
}

impl Release {
    /// The page comes from the app, never from the release notes.
    pub fn open_page(&self) -> Result<(), String> {
        if !self.page_url.starts_with("https://") {
            return Err("The update page needs an HTTPS address.".into());
        }
        let mut child = open(&self.page_url).spawn()
            .map_err(|e| format!("Could not open the update page. {e}"))?;
        std::thread::spawn(move || child.wait());
        Ok(())
    }
}

fn open(target: impl AsRef<std::ffi::OsStr>) -> Command {
    #[cfg(target_os = "macos")]
    let program = "/usr/bin/open";
    #[cfg(windows)]
    let program = "explorer.exe";
    #[cfg(target_os = "linux")]
    let program = "xdg-open";
    let mut command = Command::new(program);
    command.arg(target);
    command
}

#[cfg(target_os = "macos")]
fn signature_check(path: &std::path::Path) -> Command {
    let mut command = Command::new("/usr/sbin/spctl");
    command.args(["-a", "-t", "open", "--context", "context:primary-signature"]).arg(path);
    command
}

#[cfg(target_os = "macos")]
pub(crate) fn verify_signature(path: &std::path::Path) -> Result<bool, String> {
    signature_check(path).status().map(|status| status.success()).map_err(|e| format!("Could not check the signature. {e}"))
}
