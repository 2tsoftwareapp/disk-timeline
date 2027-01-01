//! Only a verified file gets the name the system knows how to open.

use super::{UNEXPECTED, http};
use rusqlite::Connection;
use sha2::{Digest, Sha256};
use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};

const PREFIX: &str = "https://github.com/2tsoftwareapp/disk-timeline/releases/download/";
const SUMS: &str = "SHA256SUMS";
const SUMS_LIMIT: u64 = 64 << 10;
const DEB: &str = "disk-timeline-linux-amd64.deb";
const DMG: &str = "Disk-Timeline-macOS.dmg";
const SETUP: &str = "Disk-Timeline-Setup.exe";

#[cfg(test)]
mod tests;

fn installer(os: &str, arch: &str) -> Option<&'static str> {
    match (os, arch) {
        ("macos", _) => Some(DMG),
        ("windows", _) => Some(SETUP),
        ("linux", "x86_64") => Some(DEB),
        _ => None,
    }
}

#[derive(Clone)]
pub struct Download {
    name: &'static str,
    size: u64,
    url: String,
    sums: String,
}

pub(super) fn assets(db: &Connection, json: &str) -> Result<Option<Download>, String> {
    let Some(name) = installer(std::env::consts::OS, std::env::consts::ARCH) else { return Ok(None) };
    select(db, json, name).map_err(|_| UNEXPECTED.into())
}

fn select(db: &Connection, json: &str, name: &'static str) -> rusqlite::Result<Option<Download>> {
    let mut query = db.prepare(
        "SELECT json_extract(value, '$.name'), json_extract(value, '$.browser_download_url'), json_extract(value, '$.size')
         FROM json_each(?1, '$.assets') WHERE json_extract(value, '$.name') IN (?2, 'SHA256SUMS')"
    )?;
    let mut rows = query.query((json, name))?;
    let (mut file, mut sums) = (None, None);
    while let Some(row) = rows.next()? {
        let url: String = row.get(1)?;
        let Some(rest) = url.strip_prefix(PREFIX) else { return Ok(None) };
        if rest.split('/').any(|part| matches!(part, "" | "." | ".."))
            || !rest.bytes().all(|c| c.is_ascii_alphanumeric() || b"/.-_".contains(&c)) {
            return Ok(None);
        }
        if row.get::<_, String>(0)? == SUMS {
            if sums.is_some() { return Ok(None) }
            sums = Some(url);
        } else {
            let size: u64 = row.get(2)?;
            if file.is_some() || size == 0 { return Ok(None) }
            file = Some((url, size));
        }
    }
    Ok(file.zip(sums).map(|((url, size), sums)| Download { name, size, url, sums }))
}

/// Share one per attempt with the window. Completion still waits for the checksum.
#[derive(Default)]
pub struct Progress {
    bytes: AtomicU64,
    cancelled: AtomicBool,
}

impl Progress {
    pub fn bytes(&self) -> u64 {
        self.bytes.load(Relaxed)
    }

    pub fn cancel(&self) {
        self.cancelled.store(true, Relaxed);
    }

    pub(crate) fn record(&self, bytes: u64) {
        self.bytes.store(bytes, Relaxed);
    }

    pub(crate) fn check(&self) -> Result<(), String> {
        if self.cancelled.load(Relaxed) { Err("Download cancelled.".into()) } else { Ok(()) }
    }
}

fn cache() -> Result<PathBuf, String> {
    #[cfg(target_os = "linux")]
    let path = std::env::var_os("XDG_CACHE_HOME").map(PathBuf::from).filter(|p| p.is_absolute())
        .unwrap_or_else(|| crate::disk::home().join(".cache"));
    #[cfg(target_os = "macos")]
    let path = crate::disk::home().join("Library/Caches");
    #[cfg(windows)]
    let path = crate::disk::data();
    if !path.is_absolute() {
        return Err("Could not find the cache folder.".into());
    }
    Ok(path.join("disk-timeline"))
}

fn private_folder(cache: &Path) -> io::Result<PathBuf> {
    fs::create_dir_all(cache)?;
    let mut builder = fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    // Creation is exclusive, even after a crash or when two downloads start at once.
    for number in 0.. {
        let path = cache.join(format!("update-{}-{number}", std::process::id()));
        match builder.create(&path) {
            Ok(()) => return Ok(path),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
    unreachable!()
}

impl Download {
    pub fn size(&self) -> u64 {
        self.size
    }

    pub fn download(&self, progress: &Progress) -> Result<Installer, String> {
        self.download_in(&cache()?, progress, http::fetch)
    }

    fn download_in(&self, cache: &Path, progress: &Progress,
                   fetch: impl Fn(&str, &Path, u64, &Progress, bool) -> Result<(), String>) -> Result<Installer, String> {
        let dir = private_folder(cache).map_err(|e| format!("Could not make a folder for the update. {e}"))?;
        let part = dir.join(format!("{}.part", self.name));
        let sums = dir.join("SHA256SUMS.part");
        let path = dir.join(self.name);
        let result = (|| {
            fetch(&self.url, &part, self.size, progress, true)?;
            progress.check()?;
            if fs::metadata(&part).map_err(read_error)?.len() != self.size {
                return Err("The download was incomplete.".into());
            }
            fetch(&self.sums, &sums, SUMS_LIMIT, progress, false)?;
            let text = fs::read_to_string(&sums).map_err(read_error)?;
            fs::remove_file(&sums).map_err(|e| format!("Could not remove the checksum list. {e}"))?;
            verify(&part, self.name, &text, progress)?;
            progress.check()?;
            fs::rename(&part, &path).map_err(|e| format!("Could not rename the update. {e}"))?;
            Ok(Installer(path))
        })();
        result.map_err(|message: String| match cleanup(&dir, &part, &sums) {
            Ok(()) => format!("{message} The temporary download was removed."),
            Err(e) => format!("{message} Could not remove the temporary download in {}. {e}", dir.display()),
        })
    }
}

fn cleanup(dir: &Path, part: &Path, sums: &Path) -> io::Result<()> {
    for file in [part, sums] {
        if let Err(e) = fs::remove_file(file) && e.kind() != io::ErrorKind::NotFound {
            return Err(e);
        }
    }
    fs::remove_dir(dir)
}

fn read_error(e: io::Error) -> String {
    format!("Could not read the download. {e}")
}

fn verify(path: &Path, name: &str, sums: &str, progress: &Progress) -> Result<(), String> {
    let mut entries = sums.lines().filter_map(|line| {
        let (hash, file) = line.split_once("  ").or_else(|| line.split_once(" *"))?;
        (file == name).then_some(hash)
    });
    let expected = entries.next().ok_or("There is no checksum for this file.")?;
    if entries.next().is_some() {
        return Err("There is more than one checksum for this file.".into());
    }
    let mut file = fs::File::open(path).map_err(read_error)?;
    let mut hash = Sha256::new();
    let mut buffer = [0; 64 << 10];
    loop {
        progress.check()?;
        let count = file.read(&mut buffer).map_err(read_error)?;
        if count == 0 { break }
        hash.update(&buffer[..count]);
    }
    if !expected.eq_ignore_ascii_case(&format!("{:x}", hash.finalize())) {
        return Err("The checksum did not match.".into());
    }
    Ok(())
}

#[derive(Debug)]
pub struct Installer(PathBuf);

impl Installer {
    #[cfg(test)]
    pub(crate) fn fixture() -> Self {
        Self(PathBuf::from("fixture"))
    }

    pub fn path(&self) -> &Path {
        &self.0
    }

    fn command(&self) -> Command {
        #[cfg(windows)]
        return Command::new(self.path());
        #[cfg(not(windows))]
        super::open(self.path())
    }

    /// Windows needs the caller to quit after Setup starts.
    pub fn hand_off(&self) -> Result<Option<String>, String> {
        #[cfg(target_os = "macos")]
        {
            let status = self.command().status().map_err(|e| format!("Could not open the disk image. {e}"))?;
            if status.success() { Ok(None) } else { Err("Could not open the disk image.".into()) }
        }
        #[cfg(windows)]
        {
            self.command().spawn().map(|_| None).map_err(|e| format!("Could not start Setup. {e}"))
        }
        #[cfg(target_os = "linux")]
        {
            let opened = self.command().status().is_ok_and(|s| s.success());
            Ok(install_hint(self.path(), opened))
        }
    }
}

#[cfg(any(target_os = "linux", test))]
fn install_hint(path: &Path, opened: bool) -> Option<String> {
    if opened { return None }
    let path = path.to_string_lossy();
    let quoted = if path.bytes().all(|c| c.is_ascii_alphanumeric() || b"/.-_".contains(&c)) {
        path.into_owned()
    } else {
        format!("'{}'", path.replace('\'', "'\\''"))
    };
    Some(format!("sudo apt install {quoted}"))
}
