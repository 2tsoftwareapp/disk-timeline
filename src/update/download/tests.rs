use super::*;
use crate::db::tests::Temp;

const ABC: &str = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";

#[test]
fn only_offer_a_matching_installer_and_trusted_checksum_list() {
    assert_eq!(installer("macos", "aarch64"), Some(DMG));
    assert_eq!(installer("windows", "x86_64"), Some(SETUP));
    assert_eq!(installer("linux", "x86_64"), Some(DEB));
    assert_eq!(installer("linux", "aarch64"), None);
    assert_eq!(installer("android", "x86_64"), None);
    let db = Connection::open_in_memory().unwrap();
    let json = format!(r#"{{"assets":[
        {{"name":"{DMG}","size":3,"browser_download_url":"{PREFIX}v1/{DMG}"}},
        {{"name":"{DEB}","size":4,"browser_download_url":"{PREFIX}v1/{DEB}"}},
        {{"name":"{SUMS}","browser_download_url":"{PREFIX}v1/{SUMS}"}}
    ]}}"#);
    assert_eq!(select(&db, &json, DEB).unwrap().unwrap().size(), 4);
    assert!(select(&db, &json, SETUP).unwrap().is_none());
    for bad in [
        json.replace(SUMS, "SHA256SUMS.txt"),
        json.replacen(PREFIX, "https://evil.example/", 1),
        json.replace("github.com/", "github.com.evil.example/"),
        json.replace(&format!("{PREFIX}v1/{SUMS}"), "https://evil.example/SHA256SUMS"),
        json.replace("download/v1", "download/../.."),
    ] {
        assert!(select(&db, &bad, DMG).unwrap().is_none());
    }
}

fn fixture(dir: &Path, list: &str, cancel: bool) -> Result<Installer, String> {
    let download = Download { name: DEB, url: "file".into(), sums: "list".into(), size: 3 };
    let progress = Progress::default();
    let result = download.download_in(dir, &progress, |url, path, limit, progress, report| {
        assert_eq!(path.extension().unwrap(), "part");
        assert!(!path.with_file_name(DEB).exists());
        if url == "file" {
            assert!(report);
            assert_eq!(limit, 3);
            fs::write(path, b"abc").unwrap();
            progress.record(3);
            if cancel { progress.cancel() }
        } else {
            assert!(!report);
            assert_eq!(url, "list");
            fs::write(path, list).unwrap();
        }
        Ok(())
    });
    assert_eq!(progress.bytes(), download.size());
    result
}

#[test]
fn verified_downloads_are_private_and_never_overwrite_each_other() {
    let dir = Temp::new("update-good");
    let list = format!("other  {DEB}.sig\n{ABC}  {DEB}\r\n");
    let first = fixture(&dir.0, &list, false).unwrap();
    let second = fixture(&dir.0, &format!("{ABC} *{DEB}"), false).unwrap();
    assert_ne!(first.path(), second.path());
    assert_eq!(first.path().file_name().unwrap(), DEB);
    assert_eq!(fs::read(first.path()).unwrap(), b"abc");
    let folder = first.path().parent().unwrap();
    assert_eq!(fs::read_dir(folder).unwrap().count(), 1);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(fs::metadata(folder).unwrap().permissions().mode() & 0o777, 0o700);
    }
}

#[test]
fn failed_or_cancelled_downloads_leave_no_file() {
    let dir = Temp::new("update-bad");
    let cache = dir.0.join("cache");
    for (list, cancel, reason) in [
        (format!("{}  {DEB}", "0".repeat(64)), false, "did not match"),
        (format!("{ABC}  {DEB}.old"), false, "no checksum"),
        (format!("{ABC}  other-{DEB}"), false, "no checksum"),
        (format!("{ABC}  {DEB}"), true, "cancelled"),
    ] {
        let error = fixture(&cache, &list, cancel).unwrap_err();
        assert!(error.contains(reason) && error.contains("removed"), "{error}");
        assert_eq!(fs::read_dir(&cache).unwrap().count(), 0);
    }
}

#[test]
fn linux_only_suggests_a_command_when_opening_fails() {
    let path = Path::new("/tmp/file.deb");
    assert_eq!(install_hint(path, true), None);
    assert_eq!(install_hint(path, false).unwrap(), "sudo apt install /tmp/file.deb");
    assert_eq!(install_hint(Path::new("/tmp/a b.deb"), false).unwrap(), "sudo apt install '/tmp/a b.deb'");
}

#[test]
fn hand_off_keeps_the_path_in_one_argument() {
    let path = Path::new("folder with spaces").join(installer(std::env::consts::OS, std::env::consts::ARCH).unwrap_or(DEB));
    let command = Installer(path.clone()).command();
    #[cfg(target_os = "macos")]
    assert_eq!(command.get_program(), "/usr/bin/open");
    #[cfg(target_os = "linux")]
    assert_eq!(command.get_program(), "xdg-open");
    #[cfg(not(windows))]
    assert_eq!(command.get_args().collect::<Vec<_>>(), [path.as_os_str()]);
    #[cfg(windows)]
    assert_eq!(command.get_program(), path.as_os_str());
}
