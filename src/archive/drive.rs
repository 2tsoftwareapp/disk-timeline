//! Device numbers are useful during a scan but can change when a drive is plugged in again.

use super::*;
#[cfg(unix)]
use std::os::unix::fs::MetadataExt;
use std::process::Command;

#[derive(Default)]
pub(super) struct Volume {
    pub uuid: Option<String>,
    pub format: String,
}

pub(super) fn same_device(a: &Path, b: &Path) -> Result<bool, String> {
    Ok(disk::place(a).map_err(at(a))?.id.0 == disk::place(b).map_err(at(b))?.id.0)
}

pub(super) fn identity(path: &Path) -> Result<i64, String> {
    #[cfg(unix)]
    return Ok(metadata(path)?.ino() as i64);
    #[cfg(windows)]
    return Ok(disk::place(path).map_err(at(path))?.id.1 as i64);
}

#[cfg(any(target_os = "macos", test))]
fn plist(text: &str) -> Volume {
    fn value<'a>(text: &'a str, key: &str) -> Option<&'a str> {
        let (_, rest) = text.split_once(&format!("<key>{key}</key>"))?;
        let (s, _) = rest.trim_start().strip_prefix("<string>")?.split_once("</string>")?;
        (!s.is_empty()).then_some(s)
    }
    Volume { uuid: value(text, "VolumeUUID").map(String::from), format: value(text, "FilesystemType").unwrap_or_default().into() }
}

#[cfg(target_os = "macos")]
pub(super) fn volume(path: &Path) -> Volume {
    let Ok(mut mount) = path.canonicalize() else { return Volume::default() };
    while let Some(parent) = mount.parent() {
        if !matches!(same_device(parent, &mount), Ok(true)) {
            break;
        }
        mount.pop();
    }
    let out = Command::new("/usr/sbin/diskutil").args(["info", "-plist"]).arg(&mount).output();
    if let Ok(out) = out {
        let info = plist(&String::from_utf8_lossy(&out.stdout));
        if out.status.success() && !info.format.is_empty() {
            return info;
        }
    }
    // diskutil does not describe network mounts.
    let format = Command::new("/sbin/mount")
        .output()
        .ok()
        .filter(|o| o.status.success())
        .and_then(|o| mount_format(&String::from_utf8_lossy(&o.stdout), &mount))
        .unwrap_or_default();
    Volume { uuid: None, format }
}

#[cfg(target_os = "linux")]
pub(super) fn volume(path: &Path) -> Volume {
    let uuid = fs::metadata(path).ok().and_then(|meta| {
        fs::read_dir("/dev/disk/by-uuid")
            .ok()?
            .flatten()
            .find_map(|entry| (fs::metadata(entry.path()).ok()?.rdev() == meta.dev()).then(|| entry.file_name().into_string().ok())?)
    });
    let format = Command::new("findmnt")
        .args(["-n", "-o", "FSTYPE", "--target"])
        .arg(path)
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned())
        .unwrap_or_default();
    Volume { uuid, format }
}

#[cfg(windows)]
pub(super) fn volume(path: &Path) -> Volume {
    // disk::place gets the volume serial directly from GetFileInformationByHandle.
    let uuid = disk::place(path).ok().filter(|p| p.id.0 != 0).map(|p| format!("{:08x}", p.id.0));
    use std::os::windows::process::CommandExt;
    use std::path::{Component, Prefix};
    let format = match path.components().next() {
        Some(Component::Prefix(p)) => match p.kind() {
            Prefix::Disk(d) | Prefix::VerbatimDisk(d) => Command::new("fsutil")
                .args(["fsinfo", "volumeinfo"])
                .arg(format!("{}:", char::from(d)))
                .creation_flags(0x08000000)
                .output()
                .ok()
                .filter(|o| o.status.success())
                .and_then(|o| windows_format(&String::from_utf8_lossy(&o.stdout)))
                .unwrap_or_default(),
            Prefix::UNC(..) | Prefix::VerbatimUNC(..) => "smbfs".into(),
            _ => String::new(),
        },
        _ => String::new(),
    };
    Volume { uuid, format }
}

#[cfg(any(windows, test))]
fn windows_format(text: &str) -> Option<String> {
    text.lines()
        .filter_map(|line| line.split_once(':'))
        .map(|(_, value)| value.trim().to_ascii_lowercase())
        .find(|s| matches!(s.as_str(), "fat" | "fat32" | "exfat" | "ntfs" | "refs"))
}

/// Drives plugged into this computer or reached over the network, so nobody has to know where the system keeps them.
#[cfg(unix)]
pub(crate) fn drives() -> Vec<PathBuf> {
    let program = if cfg!(target_os = "macos") { "/sbin/mount" } else { "mount" };
    let out = Command::new(program).env("LC_ALL", "C").output();
    out.map(|o| mounted(&String::from_utf8_lossy(&o.stdout))).unwrap_or_default()
}

/// Every drive has a letter here, and `disk::disks` lists those.
#[cfg(windows)]
pub(crate) fn drives() -> Vec<PathBuf> {
    Vec::new()
}

#[cfg(any(unix, test))]
fn mounted(text: &str) -> Vec<PathBuf> {
    let mut found: Vec<PathBuf> = text
        .lines()
        .filter_map(|line| {
            let (place, options) = line.split_once(" on ")?.1.rsplit_once(" (")?;
            // Linux puts "type ext4" between the place and the options.
            let place = place.rsplit_once(" type ").map_or(place, |(place, _)| place);
            let outside = ["/Volumes/", "/media/", "/run/media/", "/mnt/"].iter().any(|dir| place.starts_with(dir));
            let writable = !options.trim_end_matches(')').split([',', ' ']).any(|o| matches!(o, "read-only" | "ro"));
            (outside && writable).then(|| place.into())
        })
        .collect();
    found.sort();
    found
}

#[cfg(any(target_os = "macos", test))]
fn mount_format(text: &str, mount: &Path) -> Option<String> {
    let key = format!(" on {} (", mount.display());
    text.lines().find_map(|line| Some(line.split_once(&key)?.1.split([',', ')']).next()?.to_owned()))
}

pub(super) fn fat(format: &str) -> bool {
    matches!(format, "msdos" | "vfat" | "fat" | "fat32" | "exfat")
}

pub(super) fn network(format: &str) -> bool {
    matches!(format, "smbfs" | "smb3" | "nfs" | "nfs4" | "cifs" | "webdav" | "sshfs" | "fuse.sshfs")
}

pub(super) fn sync_dir(path: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    return File::open(path)?.sync_all();
    #[cfg(windows)]
    {
        let _ = path;
        // Local Windows volumes have no directory flush. Network volumes are checked separately.
        Ok(())
    }
}

pub(super) fn create_folder(path: &Path) -> Result<(), String> {
    fs::create_dir(path).map_err(at(path))
}

pub(super) fn write_id(path: &Path, id: &str) -> Result<(), String> {
    let mut file = File::create_new(path).map_err(at(path))?;
    file.write_all(id.as_bytes()).and_then(|_| file.sync_all()).map_err(at(path))
}

fn read_id(path: &Path) -> Result<String, String> {
    let meta = metadata(path)?;
    if !meta.is_file() || meta.len() != 32 {
        return Err(format!("The archive identifier at {} is invalid.", path.display()));
    }
    let id = fs::read_to_string(path).map_err(at(path))?;
    if !id.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(format!("The archive identifier at {} is damaged.", path.display()));
    }
    Ok(id)
}

pub(super) fn drive_id(root: &Path, volume: &Volume, new_id: &str) -> Result<String, String> {
    let path = root.join(".drive-id");
    if !present(&path)? {
        if let Some(uuid) = &volume.uuid {
            return Ok(format!("volume-{uuid}"));
        }
        write_id(&path, new_id)?;
    }
    Ok(format!("file-{}", read_id(&path)?))
}

/// Reject redirected folders before touching any archived file.
pub(super) fn directory(path: &Path) -> Result<(), String> {
    if !metadata(path)?.is_dir() || path.canonicalize().map_err(at(path))? != path {
        return Err(format!("{} is no longer the same folder.", path.display()));
    }
    Ok(())
}

pub(super) fn connected(j: &Job) -> bool {
    let root = j.folder.parent().unwrap();
    if directory(&j.folder).is_err() || read_id(&j.folder.join(MARKER)).as_ref() != Ok(&j.token) {
        return false;
    }
    if let Some(id) = j.drive_id.strip_prefix("file-") {
        read_id(&root.join(".drive-id")).is_ok_and(|value| value == id)
    } else {
        volume(root).uuid.is_some_and(|uuid| j.drive_id == format!("volume-{uuid}"))
    }
}

/// A process lock is released even if the app crashes halfway through a move.
pub(super) fn lock(j: &Job) -> Result<File, String> {
    let path = &j.lock_path;
    let file = File::options().read(true).write(true).create(true).truncate(false).open(path).map_err(at(path))?;
    // A program started elsewhere in the app holds a copy of a released lock until it is running.
    for _ in 0..50 {
        match file.try_lock() {
            Ok(()) => return Ok(file),
            Err(std::fs::TryLockError::WouldBlock) => std::thread::sleep(std::time::Duration::from_millis(20)),
            Err(e) => return Err(format!("Cannot lock this archive job: {e}")),
        }
    }
    Err("This archive job is already running.".into())
}

#[test]
fn reads_volume_identity_separately_from_the_label() {
    let info = plist(
        "<key>VolumeName</key><string>Travel</string><key>VolumeUUID</key>\n<string>ABC-123</string><key>FilesystemType</key><string>msdos</string>",
    );
    assert_eq!(info.uuid.as_deref(), Some("ABC-123"));
    assert_eq!(info.format, "msdos");
    assert_eq!(plist("").uuid, None);
}

#[test]
fn parses_windows_and_network_volume_fixtures() {
    assert_eq!(windows_format("Volume Name : Backup\r\nFile System Name : FAT32\r\n").as_deref(), Some("fat32"));
    assert_eq!(windows_format("Unknown"), None);
    assert_eq!(mount_format("//user/server on /Volumes/My Files (smbfs, nodev)", Path::new("/Volumes/My Files")).as_deref(), Some("smbfs"));
}

#[test]
fn lists_drives_that_can_take_an_archive() {
    let mac = "/dev/disk3s1s1 on / (apfs, sealed, local, read-only, journaled)
/dev/disk3s5 on /System/Volumes/Data (apfs, local, journaled)
/dev/disk9s1 on /Volumes/Travel on tour (apfs, local, nodev, journaled)
/dev/disk5s1 on /Volumes/Installer (hfs, local, nodev, read-only, noowners)
//user@nas/share on /Volumes/My Files (smbfs, nodev, nosuid)";
    assert_eq!(mounted(mac), [Path::new("/Volumes/My Files"), Path::new("/Volumes/Travel on tour")]);
    let linux = "/dev/sda2 on / type ext4 (rw,relatime)
/dev/sdb1 on /run/media/me/USB type exfat (rw,nosuid)
/dev/sr0 on /media/me/DISC type iso9660 (ro,nosuid)";
    assert_eq!(mounted(linux), [Path::new("/run/media/me/USB")]);
}
