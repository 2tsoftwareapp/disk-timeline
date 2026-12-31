//! Windows: the tools and folders that come with the system.

use crate::actions::{Protected, TrashItem};
use crate::{disk, windows_api};
use rune_notify::{Identity, Notification};
use std::ffi::OsString;
use std::io::ErrorKind;
use std::os::windows::ffi::OsStringExt;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;

pub use crate::windows_api::empty_recycle_bins as empty_trash;

pub const APP_ID: &str = "disk-timeline";
const DAILY_SCAN: &str = "Disk Timeline daily scan";

/// Runs a console tool without its window flashing up.
fn run(command: &mut Command) -> Result<Vec<u8>, String> {
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let name = command.get_program().to_string_lossy().into_owned();
    let out = command.creation_flags(CREATE_NO_WINDOW).output().map_err(|e| format!("{name}: {e}"))?;
    if out.status.success() {
        return Ok(out.stdout);
    }
    let message = String::from_utf8_lossy(&out.stderr).trim().to_string();
    Err(if message.is_empty() { format!("{name}: {}", out.status) } else { message })
}

pub fn open(path: &Path) -> Result<(), String> {
    // In quotes, as Explorer splits its arguments at commas. Its exit code says nothing.
    Command::new("explorer").raw_arg(format!("\"{}\"", path.display())).spawn().map(drop).map_err(|e| format!("explorer: {e}"))
}

/// Recoverable: the folder moves to the Recycle Bin, nothing is deleted.
pub fn trash(path: &Path) -> Result<(), String> {
    std::fs::symlink_metadata(path).map_err(|e| format!("{}: {e}", path.display()))?;
    windows_api::recycle(path)
}

/// Free and total bytes of the disk holding `path`.
pub fn disk_space(path: &Path) -> Result<(u64, u64), String> {
    windows_api::disk_space(path).map_err(|e| format!("{}: {e}", path.display()))
}

/// Tells Windows who sends the notifications and which app the windows belong to.
pub fn identify() -> Result<(), String> {
    let mut identity = Identity::new(APP_ID, "Disk Timeline");
    // The setup puts it there.
    let icon = std::env::current_exe().map(|exe| exe.with_file_name("disk-timeline.png"));
    if let Some(icon) = icon.ok().filter(|icon| icon.is_file()) {
        identity = identity.icon(icon);
    }
    rune_notify::register(&identity)
}

pub fn notify(title: &str, body: &str) -> Result<(), String> {
    let sent = rune_notify::post(&Notification::new(title, title).body(body));
    if sent { Ok(()) } else { Err("Windows did not take the notification".into()) }
}

/// File permissions are the only limit here, and a scan marks the folders they hide.
pub fn protected(_home: &Path) -> Vec<Protected> {
    Vec::new()
}

pub fn ask_disk_access() -> Result<(), String> {
    Err("this system has no disk access setting".into())
}

/// True for the Recycle Bin itself and what is in it, on any disk.
pub fn in_trash(path: &Path, _home: &Path) -> bool {
    path.components().any(|c| c.as_os_str().eq_ignore_ascii_case("$Recycle.Bin"))
}

/// Everything `empty_trash` would delete, biggest first.
pub fn trash_items(_home: &Path) -> Result<Vec<TrashItem>, String> {
    // Every disk has a bin with a folder per account, named by the account's id.
    let account = run(Command::new("whoami").args(["/user", "/fo", "csv", "/nh"]))?;
    let account = String::from_utf8_lossy(&account);
    let id = account.trim().rsplit(',').next().map(|id| id.trim_matches('"')).filter(|id| id.starts_with("S-"));
    let id = id.ok_or("whoami: unexpected output")?;
    let mut items = Vec::new();
    for disk in windows_api::disks() {
        items.extend(items_in(&disk.join("$Recycle.Bin").join(id))?);
    }
    items.sort_by_key(|i| std::cmp::Reverse(i.bytes));
    Ok(items)
}

fn items_in(bin: &Path) -> Result<Vec<TrashItem>, String> {
    let entries = match std::fs::read_dir(bin) {
        Ok(entries) => entries,
        // Nothing was deleted on this disk yet, or its drive is empty.
        Err(e) if matches!(e.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) || e.raw_os_error() == Some(21) => return Ok(Vec::new()),
        Err(e) => return Err(format!("{}: {e}", bin.display())),
    };
    let mut items = Vec::new();
    for entry in entries {
        let note = entry.map_err(|e| format!("{}: {e}", bin.display()))?;
        // "$Iabc.txt" says where "$Rabc.txt" came from.
        let name = note.file_name().to_string_lossy().into_owned();
        let Some(rest) = name.strip_prefix("$I") else { continue };
        let kept = bin.join(format!("$R{rest}"));
        if !kept.exists() {
            continue;
        }
        let Some((bytes, from)) = std::fs::read(note.path()).ok().and_then(|note| deleted(&note)) else { continue };
        items.push(TrashItem { uri: kept.to_string_lossy().into_owned(), from, bytes: Some(bytes) });
    }
    Ok(items)
}

/// The size and the old place of what the Recycle Bin wrote `note` about.
fn deleted(note: &[u8]) -> Option<(u64, PathBuf)> {
    let number = |at: usize| Some(u64::from_le_bytes(note.get(at..at + 8)?.try_into().ok()?));
    // The version, the size, when it was deleted, since Windows 10 the length of the path, and the path.
    let path = note.get(if number(0)? == 1 { 24 } else { 28 }..)?;
    let path: Vec<u16> = path.as_chunks::<2>().0.iter().map(|&c| u16::from_le_bytes(c)).take_while(|&c| c != 0).collect();
    Some((number(8)?, OsString::from_wide(&path).into()))
}

fn schtasks() -> Command {
    Command::new("schtasks")
}

pub fn daily_scan_on() -> bool {
    run(schtasks().args(["/Query", "/TN", DAILY_SCAN])).is_ok()
}

/// Asks every hour and scans once a day, so a computer that was asleep or off catches up.
pub fn set_daily_scan(on: bool) -> Result<(), String> {
    if !on {
        return run(schtasks().args(["/Delete", "/F", "/TN", DAILY_SCAN])).map(drop);
    }
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let plan = disk::data().join(APP_ID).join("daily-scan.xml");
    let failed = |e: std::io::Error| format!("{}: {e}", plan.display());
    if let Some(dir) = plan.parent() {
        std::fs::create_dir_all(dir).map_err(failed)?;
    }
    // The tool reads UTF-16, which starts with a byte order mark.
    let text: Vec<u8> = format!("\u{feff}{}", task(&exe)).encode_utf16().flat_map(u16::to_le_bytes).collect();
    std::fs::write(&plan, text).map_err(failed)?;
    let made = run(schtasks().args(["/Create", "/F", "/TN", DAILY_SCAN, "/XML"]).arg(&plan));
    std::fs::remove_file(&plan).map_err(failed)?;
    made?;
    run(schtasks().args(["/Run", "/TN", DAILY_SCAN])).map(drop)
}

/// The settings that `schtasks` has no switches for: on battery too, late rather than never, and
/// with a low priority for the processor and the disk.
fn task(exe: &Path) -> String {
    let exe = exe.display().to_string().replace('&', "&amp;").replace('<', "&lt;");
    format!(
        r#"<?xml version="1.0" encoding="UTF-16"?>
<Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
  <RegistrationInfo><Description>Records once a day what takes space on this computer.</Description></RegistrationInfo>
  <Triggers><TimeTrigger><Repetition><Interval>PT1H</Interval></Repetition><StartBoundary>2026-01-01T00:00:00</StartBoundary></TimeTrigger></Triggers>
  <Principals><Principal id="Author"><LogonType>InteractiveToken</LogonType><RunLevel>LeastPrivilege</RunLevel></Principal></Principals>
  <Settings>
    <MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>
    <DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>
    <StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>
    <StartWhenAvailable>true</StartWhenAvailable>
    <ExecutionTimeLimit>PT12H</ExecutionTimeLimit>
    <Priority>8</Priority>
  </Settings>
  <Actions Context="Author"><Exec><Command>{exe}</Command><Arguments>scan --due</Arguments></Exec></Actions>
</Task>
"#
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_recycled_folder_is_listed_with_its_old_place() {
        let t = crate::db::tests::Temp::new("recycled");
        let gone = t.0.join("root").join("Deleted, by a test");
        crate::db::tests::file(&gone.join("file"), 100_000);
        trash(&gone).unwrap();
        assert!(!gone.exists());
        let items = trash_items(&t.0).unwrap();
        let item = items.iter().find(|i| i.from == gone).expect("the folder is in the bin");
        assert_eq!(item.bytes, Some(100_000));
        // Takes away only what this test put there.
        let kept = PathBuf::from(&item.uri);
        std::fs::remove_dir_all(&kept).unwrap();
        let note = kept.file_name().unwrap().to_string_lossy().replacen("$R", "$I", 1);
        std::fs::remove_file(kept.with_file_name(note)).unwrap();
    }

    #[test]
    fn the_disk_holding_a_folder_has_a_size() {
        let (free, size) = disk_space(&std::env::temp_dir()).unwrap();
        assert!(0 < free && free < size);
    }

    /// These change the account they run in, so only the build server runs them.
    #[test]
    #[ignore]
    fn the_daily_scan_can_be_turned_on_and_off() {
        set_daily_scan(true).unwrap();
        assert!(daily_scan_on());
        // Turning it on again must not fail.
        set_daily_scan(true).unwrap();
        set_daily_scan(false).unwrap();
        assert!(!daily_scan_on());
    }

    #[test]
    #[ignore]
    fn emptying_the_bin_twice_is_no_error() {
        let t = crate::db::tests::Temp::new("emptied");
        let gone = t.0.join("root/gone");
        crate::db::tests::file(&gone, 10);
        trash(&gone).unwrap();
        empty_trash().unwrap();
        assert!(trash_items(&t.0).unwrap().is_empty());
        empty_trash().unwrap();
    }

    #[test]
    #[ignore]
    fn windows_takes_a_notification() {
        identify().unwrap();
        notify("Disk almost full", "A test").unwrap();
    }
}
