use super::*;

#[test]
fn parses_plutil_output() {
    assert_eq!(
        bundle_id("com.example.Editor\n"),
        Some("com.example.Editor")
    );
    assert_eq!(bundle_id("com.apple.Image_Capture"), Some("com.apple.Image_Capture"));
    for text in [
        "",
        "invalid id",
        "com..editor",
        "com.editor\ncom.other",
        "<plist/>",
    ] {
        assert_eq!(bundle_id(text), None, "{text:?}");
    }
}

#[test]
fn reads_uninstall_entries_with_or_without_a_location() {
    let text = r#"
HKEY_LOCAL_MACHINE\Software\Microsoft\Windows\CurrentVersion\Uninstall
HKEY_LOCAL_MACHINE\Software\Microsoft\Windows\CurrentVersion\Uninstall\{ABC}
    DisplayName       REG_SZ    Acme Text Editor
    InstallLocation  REG_SZ    "C:\Program Files\Acme"
HKEY_LOCAL_MACHINE\Software\Microsoft\Windows\CurrentVersion\Uninstall\{ABC}\Child
    DisplayName       REG_SZ    Not an uninstall entry
HKEY_LOCAL_MACHINE\Software\Microsoft\Windows\CurrentVersion\Uninstall\Acme2
    DisplayName       REG_SZ    No location
HKEY_LOCAL_MACHINE\Software\Microsoft\Windows\CurrentVersion\Uninstall\Patch
    InstallLocation  REG_SZ    C:\Patch
"#;
    let apps = registry_apps(text);
    assert_eq!(apps.len(), 2);
    assert!(apps[0].id.ends_with(r"\{abc}"));
    assert_eq!(apps[0].name, "Acme Text Editor");
    assert_eq!(apps[0].path, Path::new(r"C:\Program Files\Acme"));
    assert_eq!(apps[1].name, "No location");
    assert!(apps[1].path.as_os_str().is_empty());
    let utf16: Vec<_> = text.encode_utf16().flat_map(u16::to_le_bytes).collect();
    assert_eq!(registry_text(text.as_bytes()).as_deref(), Some(text));
    assert_eq!(registry_text(&utf16).as_deref(), Some(text));
}

#[test]
fn reads_desktop_entries_without_using_actions_as_names() {
    let text = "\u{feff}[Desktop Entry]\r\nType=Application\r\nName=Text\\sEditor\r\nName[fr]=Ignored\r\n[Desktop Action New]\r\nName=New File";
    let entry = Path::new("org.example.Editor.desktop");
    let app = desktop_app(entry, text, false).unwrap();
    assert_eq!(
        (app.id.as_str(), app.name.as_str(), app.path.as_path()),
        ("org.example.Editor", "Text Editor", entry)
    );
    let snap = Path::new("code_work_code.desktop");
    assert_eq!(desktop_app(snap, text, true).unwrap().id, "code_work");
    let instance = "[Desktop Entry]\nType=Application\nName=Code\nX-SnapInstanceName=code_work";
    assert_eq!(desktop_app(snap, instance, true).unwrap().id, "code_work");
    assert!(
        desktop_app(
            entry,
            "[Desktop Entry]\nType=Application\nName=Editor\nHidden=true",
            false
        )
        .is_none()
    );
    assert!(desktop_app(entry, "[Desktop Entry]\nType=Link\nName=Editor", false).is_none());
}

#[cfg(not(windows))]
#[test]
fn lists_two_levels_and_rereads_a_changed_plist() {
    use std::fs::{self, File, FileTimes};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::{Duration, UNIX_EPOCH};

    let temp = crate::db::tests::Temp::new("app-inventory");
    let root = temp.0.join("root");
    for path in [
        "First.app",
        "Tools/Second.app",
        "Tools/Deeper/Third.app",
        "First.app/Contents/Helper.app",
    ] {
        let contents = root.join(path).join("Contents");
        fs::create_dir_all(&contents).unwrap();
        fs::write(contents.join("Info.plist"), "com.example.app").unwrap();
    }
    let reads = AtomicUsize::new(0);
    let list = || {
        mac_apps(std::slice::from_ref(&root), |plist| {
            reads.fetch_add(1, Ordering::Relaxed);
            fs::read_to_string(plist).map_err(|e| e.to_string())
        })
        .unwrap()
    };

    let mut names: Vec<_> = list().into_iter().map(|app| app.name).collect();
    names.sort();
    assert_eq!(names, ["First", "Second"]);
    assert_eq!(list().len(), 2);
    assert_eq!(reads.load(Ordering::Relaxed), 2);

    let changed = root.join("First.app/Contents/Info.plist");
    fs::write(&changed, "com.example.updated").unwrap();
    File::open(&changed)
        .unwrap()
        .set_times(FileTimes::new().set_modified(UNIX_EPOCH + Duration::from_secs(50_000)))
        .unwrap();
    assert!(list().iter().any(|app| app.id == "com.example.updated"));
    assert_eq!(reads.load(Ordering::Relaxed), 3);
}

#[test]
#[cfg(not(windows))]
fn one_odd_app_does_not_hide_the_others() {
    use std::fs;
    let temp = crate::db::tests::Temp::new("apps-odd");
    let root = temp.0.join("Applications");
    for (name, id) in [("Good", "com.example.good"), ("Odd", "not an id")] {
        let plist = root.join(format!("{name}.app/Contents/Info.plist"));
        fs::create_dir_all(plist.parent().unwrap()).unwrap();
        fs::write(plist, id).unwrap();
    }
    let mut ids: Vec<_> = mac_apps(std::slice::from_ref(&root), |plist| fs::read_to_string(plist).map_err(|e| e.to_string()))
        .unwrap().into_iter().map(|app| app.id).collect();
    ids.sort();
    assert_eq!(ids, [root.join("Odd.app").to_string_lossy().into_owned(), "com.example.good".into()]);
}
