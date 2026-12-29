//! The desktop tools the app hands work to.

use std::collections::HashMap;
use std::ffi::OsString;
use std::io::Write;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

pub fn open(path: &Path) -> Result<(), String> {
    let mut child = Command::new("xdg-open").arg(path).spawn().map_err(|e| format!("xdg-open: {e}"))?;
    // Reap it, without blocking the window while the file manager starts.
    std::thread::spawn(move || child.wait());
    Ok(())
}

/// Recoverable: the directory moves to the desktop's trash, nothing is deleted.
pub fn trash(path: &Path) -> Result<(), String> {
    let out = Command::new("gio").arg("trash").arg("--").arg(path).output().map_err(|e| format!("gio: {e}"))?;
    if out.status.success() { Ok(()) } else { Err(String::from_utf8_lossy(&out.stderr).trim().to_string()) }
}

/// Asks for a folder with the desktop's chooser. None when the person closes it.
pub fn pick_folder() -> Result<Option<PathBuf>, String> {
    let out = Command::new("zenity")
        .args(["--file-selection", "--directory", "--title=Choose a folder to watch"])
        .output()
        .map_err(|e| format!("zenity: {e}"))?;
    match out.status.code() {
        Some(0) => Ok(Some(PathBuf::from(String::from_utf8_lossy(&out.stdout).trim_end_matches('\n')))),
        Some(1) => Ok(None),
        _ => Err(String::from_utf8_lossy(&out.stderr).trim().to_string()),
    }
}

pub fn nearly_full(free: u64, size: u64) -> bool {
    free.saturating_mul(10) < size
}

/// Free and total bytes of the filesystem holding `path`.
pub fn disk_space(path: &Path) -> Result<(u64, u64), String> {
    let out = Command::new("df").args(["-B1", "--output=avail,size", "--"]).arg(path).output().map_err(|e| format!("df: {e}"))?;
    let text = String::from_utf8_lossy(&out.stdout);
    let mut numbers = text.split_whitespace().filter_map(|w| w.parse::<u64>().ok());
    let (Some(free), Some(size)) = (numbers.next(), numbers.next()) else { return Err("df: unexpected output".into()) };
    Ok((free, size))
}

pub fn notify(title: &str, body: &str) -> Result<(), String> {
    let status = Command::new("notify-send").args(["-u", "critical", "-i", "disk-timeline", "--", title, body]).status();
    match status {
        Ok(status) if status.success() => Ok(()),
        Ok(status) => Err(format!("notify-send: {status}")),
        Err(e) => Err(format!("notify-send: {e}")),
    }
}

/// Sends a notification unless one with the same `key` went out in the last 20 hours, the window
/// `db::day_before` compares over. The stamp sits next to the database, so the tray and the scheduled scan share it.
pub fn notify_daily(db_path: &Path, key: &str, title: &str, body: &str) -> Result<(), String> {
    let stamp = db_path.with_file_name(format!("alert-{key}"));
    let age = std::fs::metadata(&stamp).and_then(|m| m.modified()).ok().and_then(|at| at.elapsed().ok());
    if age.is_some_and(|age| age < Duration::from_secs(20 * 3600)) {
        return Ok(());
    }
    notify(title, body)?;
    std::fs::write(&stamp, "").map_err(|e| format!("{}: {e}", stamp.display()))
}

/// Sends a desktop notification when the filesystem holding `path` has under 10% free.
pub fn warn_if_nearly_full(db_path: &Path, path: &Path) -> Result<(), String> {
    let (free, size) = disk_space(path)?;
    if nearly_full(free, size) {
        let device = std::fs::metadata(path).map_err(|e| format!("{}: {e}", path.display()))?.dev();
        let body = format!("{}: {} GB free. Open Disk Timeline to see which folders are growing.", path.display(), free >> 30);
        notify_daily(db_path, &format!("full-{device}"), "Disk almost full", &body)?;
    }
    Ok(())
}

pub struct TrashItem {
    pub uri: String,
    /// Where it was before it was trashed.
    pub from: PathBuf,
    /// None when the trashed copy could not be measured.
    pub bytes: Option<u64>,
}

fn decode(text: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(text.len());
    let mut rest = text.as_bytes();
    while let Some((&first, tail)) = rest.split_first() {
        let hex = tail.get(..2).filter(|_| first == b'%').and_then(|h| u8::from_str_radix(std::str::from_utf8(h).ok()?, 16).ok());
        match hex {
            Some(byte) => (out.push(byte), rest = &tail[2..]),
            None => (out.push(first), rest = tail),
        };
    }
    out
}

/// Where the trashed copy behind a `trash:///` address sits. gvfs writes the path of one on another
/// disk into the name, with backslashes for slashes.
fn stored(uri: &str, data: &Path) -> Option<PathBuf> {
    let mut name = decode(uri.strip_prefix("trash:///")?);
    if name.first() != Some(&b'\\') {
        return Some(data.join("Trash/files").join(OsString::from_vec(name)));
    }
    name.iter_mut().filter(|b| **b == b'\\').for_each(|b| *b = b'/');
    Some(PathBuf::from(OsString::from_vec(name)))
}

/// Everything `empty_trash` would delete, biggest first.
pub fn trash_items(home: &Path) -> Result<Vec<TrashItem>, String> {
    let out = Command::new("gio").args(["trash", "--list"]).output().map_err(|e| format!("gio: {e}"))?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).trim().to_string());
    }
    let data = std::env::var_os("XDG_DATA_HOME").map(PathBuf::from).unwrap_or_else(|| home.join(".local/share"));
    let found: Vec<(&str, &[u8])> = out
        .stdout
        .split(|&b| b == b'\n')
        .filter_map(|line| {
            let tab = line.iter().position(|&b| b == b'\t')?;
            Some((std::str::from_utf8(&line[..tab]).ok()?, &line[tab + 1..]))
        })
        .collect();
    let paths: Vec<Option<PathBuf>> = found.iter().map(|(uri, _)| stored(uri, &data)).collect();
    let sizes = sizes(paths.iter().flatten())?;
    let mut items: Vec<TrashItem> = found
        .into_iter()
        .zip(paths)
        .map(|((uri, from), path)| TrashItem {
            uri: uri.to_string(),
            from: PathBuf::from(OsString::from_vec(from.to_vec())),
            bytes: path.and_then(|p| sizes.get(&p).copied()),
        })
        .collect();
    items.sort_by_key(|i| std::cmp::Reverse(i.bytes));
    Ok(items)
}

/// Bytes each path takes on disk. A path that cannot be read is left out.
fn sizes<'a>(paths: impl Iterator<Item = &'a PathBuf>) -> Result<HashMap<PathBuf, u64>, String> {
    let list: Vec<u8> = paths.flat_map(|p| p.as_os_str().as_bytes().iter().copied().chain([0])).collect();
    if list.is_empty() {
        return Ok(HashMap::new());
    }
    let mut du = Command::new("du")
        .args(["-s", "-B1", "-0", "--files0-from=-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("du: {e}"))?;
    let mut input = du.stdin.take().expect("stdin is piped");
    // du answers while it reads, so writing from this thread could fill both pipes.
    let writer = std::thread::spawn(move || input.write_all(&list));
    let out = du.wait_with_output().map_err(|e| format!("du: {e}"))?;
    writer.join().expect("writer panicked").map_err(|e| format!("du: {e}"))?;
    Ok(out
        .stdout
        .split(|&b| b == 0)
        .filter_map(|line| {
            let tab = line.iter().position(|&b| b == b'\t')?;
            let bytes = std::str::from_utf8(&line[..tab]).ok()?.parse().ok()?;
            Some((PathBuf::from(OsString::from_vec(line[tab + 1..].to_vec())), bytes))
        })
        .collect())
}

/// Permanent, and it empties every trash folder of this user.
pub fn empty_trash() -> Result<(), String> {
    let out = Command::new("gio").args(["trash", "--empty"]).output().map_err(|e| format!("gio: {e}"))?;
    if out.status.success() { Ok(()) } else { Err(String::from_utf8_lossy(&out.stderr).trim().to_string()) }
}

/// A folder that a tool can make again: a tagged cache, or a build directory beside its manifest.
pub fn rebuildable(path: &Path) -> bool {
    let beside = |name: &str, manifest: &str| {
        path.file_name().is_some_and(|n| n == name) && path.with_file_name(manifest).is_file()
    };
    path.join("CACHEDIR.TAG").is_file() || beside("node_modules", "package.json") || beside("target", "Cargo.toml")
}

#[cfg(test)]
mod tests {
    #[test]
    fn warns_under_a_tenth_free() {
        assert!(super::nearly_full(9, 100));
        assert!(!super::nearly_full(10, 100));
    }
}
