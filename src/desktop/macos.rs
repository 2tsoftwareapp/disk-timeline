//! macOS: the tools that ship with the system.

use crate::actions::{Protected, TRASH, TrashItem};
use crate::scan;
use std::collections::HashSet;
use std::io::ErrorKind;
use std::os::unix::fs::MetadataExt;
use std::path::Path;
use std::process::Command;

fn run(command: &mut Command) -> Result<Vec<u8>, String> {
    let name = command.get_program().to_string_lossy().into_owned();
    let out = command.output().map_err(|e| format!("{name}: {e}"))?;
    if out.status.success() {
        return Ok(out.stdout);
    }
    let message = String::from_utf8_lossy(&out.stderr).trim().to_string();
    Err(if message.is_empty() { format!("{name}: {}", out.status) } else { message })
}

pub fn open(path: &Path) -> Result<(), String> {
    run(Command::new("/usr/bin/open").arg(path)).map(drop)
}

/// Recoverable: the directory moves to the Trash, nothing is deleted. The tool ships with macOS 15 and later.
pub fn trash(path: &Path) -> Result<(), String> {
    run(Command::new("/usr/bin/trash").arg(path)).map(drop)
}

/// Free and total bytes of the filesystem holding `path`.
pub fn disk_space(path: &Path) -> Result<(u64, u64), String> {
    let out = run(Command::new("/bin/df").args(["-kP", "--"]).arg(path))?;
    parse_df(&String::from_utf8_lossy(&out)).ok_or_else(|| "df: unexpected output".into())
}

fn parse_df(text: &str) -> Option<(u64, u64)> {
    // The header and the device name hold no bare numbers, so these are size, used and available.
    let mut numbers = text.split_whitespace().filter_map(|w| w.parse::<u64>().ok());
    let (size, _used, free) = (numbers.next()?, numbers.next()?, numbers.next()?);
    Some((free * 1024, size * 1024))
}

pub fn notify(title: &str, body: &str) -> Result<(), String> {
    // The text goes in as arguments, so a folder name is never run as script.
    let script = ["-e", "on run argv", "-e", "display notification (item 2 of argv) with title (item 1 of argv)", "-e", "end run"];
    run(Command::new("/usr/bin/osascript").args(script).args([title, body])).map(drop)
}

/// Folders that only Full Disk Access opens. Trying one never makes macOS ask, as it would for Documents or Photos.
const PROTECTED: [(&str, &str); 4] =
    [(TRASH, ".Trash"), ("Mail", "Library/Mail"), ("Messages", "Library/Messages"), ("Safari", "Library/Safari")];

/// Those of `home`. One that is not there is left out.
pub fn protected(home: &Path) -> Vec<Protected> {
    PROTECTED.iter()
        .filter_map(|&(name, path)| match std::fs::read_dir(home.join(path)) {
            Ok(_) => Some(Protected { name, readable: true }),
            Err(e) if e.kind() == ErrorKind::PermissionDenied => Some(Protected { name, readable: false }),
            Err(_) => None,
        })
        .collect()
}

/// Opens the Full Disk Access list. macOS has no prompt for it: only the person can turn it on there.
pub fn ask_disk_access() -> Result<(), String> {
    run(Command::new("/usr/bin/open").arg("x-apple.systempreferences:com.apple.preference.security?Privacy_AllFiles")).map(drop)
}

/// True for the trash itself and what is in it, on any disk.
pub fn in_trash(path: &Path, home: &Path) -> bool {
    path.starts_with(home.join(".Trash")) || path.components().any(|c| c.as_os_str() == ".Trashes")
}

/// Everything `empty_trash` would delete, biggest first.
pub fn trash_items(home: &Path) -> Result<Vec<TrashItem>, String> {
    let uid = std::fs::metadata(home).map_err(|e| format!("{}: {e}", home.display()))?.uid();
    let volumes = std::fs::read_dir("/Volumes").map_err(|e| format!("/Volumes: {e}"))?;
    let mut items = items_in(&home.join(".Trash"))?;
    for volume in volumes {
        let volume = volume.map_err(|e| format!("/Volumes: {e}"))?.path();
        // The startup disk is a link here, and its trash is the one in home.
        if !volume.is_symlink() {
            items.extend(items_in(&volume.join(".Trashes").join(uid.to_string()))?);
        }
    }
    items.sort_by_key(|i| std::cmp::Reverse(i.bytes));
    Ok(items)
}

/// macOS keeps the original place of an item in Finder's private data, so `from` is where it is now.
fn items_in(trash: &Path) -> Result<Vec<TrashItem>, String> {
    let entries = match std::fs::read_dir(trash) {
        Ok(entries) => entries,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(format!("{}: {e}", trash.display())),
    };
    let mut items = Vec::new();
    for entry in entries {
        let path = entry.map_err(|e| format!("{}: {e}", trash.display()))?.path();
        if path.file_name().is_some_and(|n| n == ".DS_Store") {
            continue;
        }
        items.push(TrashItem { uri: path.to_string_lossy().into_owned(), bytes: bytes(&path), from: path });
    }
    Ok(items)
}

/// Bytes `path` takes on disk. None when it cannot be read.
fn bytes(path: &Path) -> Option<u64> {
    let meta = std::fs::symlink_metadata(path).ok()?;
    if !meta.is_dir() {
        return Some(meta.blocks() * 512);
    }
    scan::scan(path, &HashSet::new(), &mut |_| {}).ok().map(|tree| tree.dirs[0].total)
}

/// Permanent, and it empties the trash of every mounted disk. Finder may ask once more.
pub fn empty_trash() -> Result<(), String> {
    // A big trash takes longer than the two minutes a script waits by default.
    let script = ["-e", "with timeout of 86400 seconds", "-e", "tell application \"Finder\" to empty trash", "-e", "end timeout"];
    run(Command::new("/usr/bin/osascript").args(script)).map(drop)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_free_and_total_from_df() {
        let text = "Filesystem   1024-blocks Used Available Capacity Mounted on\n/dev/disk3s1 100 60 40 60% /System/Volumes/Data\n";
        assert_eq!(parse_df(text), Some((40 * 1024, 100 * 1024)));
        assert_eq!(parse_df(""), None);
    }

    #[test]
    fn tells_which_folders_it_may_read() {
        use crate::actions::all_hidden;
        use std::os::unix::fs::PermissionsExt;
        let home = std::env::temp_dir().join(format!("disk-timeline-{}-protected", std::process::id()));
        let allow = |path: &str, mode| std::fs::set_permissions(home.join(path), std::fs::Permissions::from_mode(mode)).unwrap();
        let seen = || protected(&home).iter().map(|f| (f.name, f.readable)).collect::<Vec<_>>();
        std::fs::create_dir_all(home.join(".Trash")).unwrap();
        std::fs::create_dir_all(home.join("Library/Mail")).unwrap();
        let open = (seen(), all_hidden(&protected(&home)));
        allow(".Trash", 0o000);
        let some = (seen(), all_hidden(&protected(&home)));
        allow("Library/Mail", 0o000);
        let none = (seen(), all_hidden(&protected(&home)));
        allow(".Trash", 0o700);
        allow("Library/Mail", 0o700);
        std::fs::remove_dir_all(&home).unwrap();
        assert_eq!(open, (vec![("Trash", true), ("Mail", true)], false));
        assert_eq!(some, (vec![("Trash", false), ("Mail", true)], false), "one hidden folder does not stop the scans");
        assert_eq!(none, (vec![("Trash", false), ("Mail", false)], true));
        assert!(!all_hidden(&protected(&home)), "folders that are not there are not hidden ones");
    }

    #[test]
    fn lists_trashed_items_with_their_size() {
        let dir = std::env::temp_dir().join(format!("disk-timeline-{}-trash", std::process::id()));
        std::fs::create_dir_all(dir.join("folder")).unwrap();
        std::fs::write(dir.join("folder/file"), [1u8; 10_000]).unwrap();
        std::fs::write(dir.join(".DS_Store"), "x").unwrap();
        let items = items_in(&dir);
        let none = items_in(&dir.join("missing"));
        std::fs::remove_dir_all(&dir).unwrap();
        let items = items.unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].from, dir.join("folder"));
        assert!(items[0].bytes.unwrap() >= 10_000);
        assert!(none.unwrap().is_empty());
    }
}
