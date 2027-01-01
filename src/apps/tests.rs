use super::mapping::MACOS;
use super::*;
use crate::scan::{Dir, Tree};

fn app(id: &str, name: &str, path: &str) -> Installed {
    Installed {
        id: id.into(),
        name: name.into(),
        path: path.into(),
    }
}

fn check(platform: Platform, installed: &[Installed], samples: &[(&str, Option<&str>)]) {
    let home = Path::new("/home/me");
    let owners = Owners::new(platform, home, installed);
    for (path, expected) in samples {
        assert_eq!(owners.owner(&home.join(path)), *expected, "{path}");
    }
}

#[test]
fn mac_uses_bundle_ids_and_the_allowed_exact_names() {
    let editor = "com.example.Editor";
    let helper = "com.example.Editor.helper";
    check(
        Platform::Mac,
        &[
            app(editor, "Text Editor", "/Applications/Editor.app"),
            app(helper, "Editor Helper", "/Applications/Helper.app"),
            app(
                "com.apple.Safari",
                "Safari",
                "/System/Applications/Safari.app",
            ),
            app("com.example.Other", "Shared", "/Applications/One.app"),
            app("com.example.Third", "Shared", "/Applications/Two.app"),
        ],
        &[
            ("Library/Caches/Text Editor/cache", Some(editor)),
            ("Library/Application Support/Text Editor", Some(editor)),
            ("Library/Application Support/Shared", None),
            ("Library/Logs/Text Editor", None),
            ("Library/Caches/Text Editor Beta", None),
            ("Library/Application Support/Text/Editor/Profile", Some(editor)),
            ("Library/Application Support/Text", None),
            ("Library/Application Support/Text/Editor Beta", None),
            ("Library/Logs/Text/Editor", None),
            ("Library/Containers/com.example.Editor", Some(editor)),
            (
                "Library/Containers/com.example.Editor.helper.extension/deep",
                Some(helper),
            ),
            ("Library/Containers/com.example.Editor2", None),
            (
                "Library/Group Containers/ABCDE12345.com.example.Editor/storage",
                Some(editor),
            ),
            (
                "Library/Group Containers/group.com.example.Editor",
                Some(editor),
            ),
            (
                "Library/Group Containers/abcde12345.com.example.Editor",
                None,
            ),
            ("Library/Preferences/com.example.Editor.plist", Some(editor)),
            (
                "Library/Saved Application State/com.example.Editor.savedState",
                Some(editor),
            ),
            (
                "Library/HTTPStorages/com.apple.Safari",
                Some("com.apple.Safari"),
            ),
            ("Library/WebKit/com.apple.internal", Some(MACOS)),
            ("Library/Logs/com.appleish.Foo", None),
            ("Library/Mail/com.example.Editor", None),
        ],
    );
}

#[test]
fn windows_matches_components_under_appdata() {
    check(
        Platform::Windows,
        &[app("reg/editor", "Editor", r"C:\Apps\Editor")],
        &[
            ("AppData/Local/Editor/Storage", Some("reg/editor")),
            ("AppData/Roaming/Vendor/EDITOR/cache", Some("reg/editor")),
            ("AppData/LocalLow/Editor", Some("reg/editor")),
            ("AppData/Local/Vendor/Unrelated/Editor", None),
            ("AppData/Local/EditorNext", None),
            ("AppData/Other/Editor", None),
            ("Documents/Editor", None),
        ],
    );
    let apps = [app("reg/editor", "Editor", r"C:\Apps\Editor")];
    let owners = Owners::new(Platform::Windows, Path::new(r"C:\Users\Me"), &apps);
    assert_eq!(
        owners.owner(Path::new(r"c:\apps\EDITOR\Files")),
        Some("reg/editor")
    );
}

#[test]
fn linux_matches_exact_desktop_ids_and_names() {
    let id = "org.example.Editor";
    check(
        Platform::Linux,
        &[
            app(
                id,
                "Editor",
                "/usr/share/applications/org.example.Editor.desktop",
            ),
            app(
                "code",
                "Code",
                "/var/lib/snapd/desktop/applications/code_code.desktop",
            ),
        ],
        &[
            (".config/org.example.Editor/cache", Some(id)),
            (".cache/Editor", Some(id)),
            (".local/share/Editor", Some(id)),
            (".var/app/org.example.Editor", Some(id)),
            ("snap/code/123", Some("code")),
            (".var/app/Editor", None),
            (".local/state/Editor", None),
            (".config/Editor-old", None),
            (".config/editor", None),
        ],
    );
}

fn tree(root: &str, dirs: &[(usize, &str, u64)]) -> Tree {
    let mut dirs: Vec<_> = std::iter::once((0, root, 5))
        .chain(dirs.iter().copied())
        .map(|(parent, name, own)| Dir {
            parent,
            name: name.into(),
            own,
            total: own,
            partial: false,
        })
        .collect();
    for i in (1..dirs.len()).rev() {
        let (parent, total) = (dirs[i].parent, dirs[i].total);
        dirs[parent].total += total;
    }
    Tree {
        dirs,
        ..Tree::default()
    }
}

#[test]
fn totals_include_only_the_scan_and_still_add_up_after_pruning() {
    let temp = crate::db::tests::Temp::new("app-usage");
    let mut db = crate::db::open(&temp.0.join("db.sqlite")).unwrap();
    let large = 2 << 20;
    let tree = tree(
        "/home/me",
        &[
            (0, "Library", 10),
            (1, "Caches", 20),
            (2, "com.example.app", large),
            (3, "Nested", 40),
            (2, "com.example.small", 50),
            (2, "com.apple.service", large),
        ],
    );
    let scan = crate::db::save(&mut db, &tree, 1, &[]).unwrap();
    let apps = [
        app("com.example.app", "Example", "/Applications/Example.app"),
        app("com.example.small", "Small", "/Applications/Small.app"),
    ];
    let home = Path::new("/home/me");
    let owners = Owners::new(Platform::Mac, home, &apps);
    let before = usage_on(&db, scan, &owners).unwrap();
    assert_eq!(
        before.iter().map(|row| row.bytes).sum::<u64>(),
        tree.dirs[0].total
    );
    assert_eq!(
        before[0].folders,
        [(home.join("Library/Caches/com.example.app"), large + 40)]
    );
    assert_eq!(before[1].id, MACOS);
    assert_eq!(before[2].bytes, 50);
    assert_eq!(before.last().unwrap().bytes, 35);

    crate::db::save(&mut db, &tree, 33 * 86400, &[]).unwrap();
    let folded = usage_on(&db, scan, &owners).unwrap();
    assert_eq!(
        folded.iter().map(|row| row.bytes).sum::<u64>(),
        tree.dirs[0].total
    );
    assert_eq!(folded[0].folders, before[0].folders);
    assert!(folded.iter().all(|row| row.id != "com.example.small"));
    assert_eq!(folded.last().unwrap().bytes, 85);
    assert!(usage_on(&db, -1, &owners).is_err());
}

#[test]
fn nested_installations_do_not_duplicate_bytes() {
    let temp = crate::db::tests::Temp::new("nested-apps");
    let mut db = crate::db::open(&temp.0.join("db.sqlite")).unwrap();
    let tree = tree(
        "/Applications",
        &[(0, "One.app", 10), (1, "Two.app", 20), (2, "Contents", 30)],
    );
    let scan = crate::db::save(&mut db, &tree, 1, &[]).unwrap();
    let apps = [
        app("one", "One", "/Applications/One.app"),
        app("two", "Two", "/Applications/One.app/Two.app"),
    ];
    let usage = usage_on(
        &db,
        scan,
        &Owners::new(Platform::Mac, Path::new("/home/me"), &apps),
    )
    .unwrap();
    assert_eq!(
        usage
            .iter()
            .map(|u| (u.id.as_str(), u.bytes))
            .collect::<Vec<_>>(),
        [("two", 50), ("one", 10), (OTHER, 5)]
    );
    assert_eq!(usage[0].folders.len(), 1);
}

fn used(id: &str, bytes: u64) -> Usage {
    Usage {
        id: id.into(),
        name: id.into(),
        bytes,
        folders: vec![(format!("/data/{id}").into(), bytes)],
    }
}

#[test]
fn reports_leftovers_only_with_folders_and_a_reliable_current_list() {
    let old = [
        app("gone", "Gone", "/Applications/Gone.app"),
        app(
            "missing-volume",
            "Missing volume",
            "/Volumes/Unplugged/Apps/Missing.app",
        ),
        app(
            "mounted-volume",
            "Mounted volume",
            "/Volumes/Present/Mounted.app",
        ),
        app("moved", "Moved", "/Applications/Moved.app"),
        app("same-path", "Same path", "/Applications/Same.app"),
        app("no-folders", "No folders", "/Applications/Empty.app"),
        app("stayed", "Stayed", "/Applications/Stayed.app"),
    ];
    let now = [
        app("moved", "Moved", "/home/me/Applications/Moved.app"),
        app("new-id", "Same path", "/Applications/Same.app"),
        app("stayed", "Stayed", "/Applications/Stayed.app"),
    ];
    let mut usage: Vec<_> = old.iter().map(|app| used(&app.id, 10)).collect();
    usage
        .iter_mut()
        .find(|app| app.id == "no-folders")
        .unwrap()
        .folders
        .clear();
    usage.push(used("unknown", 10));
    let find = |now| {
        leftovers_on(Platform::Mac, &old, now, &usage, |p| {
            p == Path::new("/Volumes/Present")
        })
    };
    let missing = find(Some(&now));
    assert_eq!(
        missing
            .iter()
            .map(|app| app.id.as_str())
            .collect::<Vec<_>>(),
        ["gone", "mounted-volume"]
    );
    assert!(find(None).is_empty());
    assert!(find(Some(&[])).is_empty());
}

#[test]
fn compares_by_id_and_round_trips_history() {
    let temp = crate::db::tests::Temp::new("app-history");
    let mut db = crate::db::open(&temp.0.join("db.sqlite")).unwrap();
    let scan = crate::db::save(&mut db, &tree("/home/me", &[]), 1, &[]).unwrap();
    let before = [used("gone", 10), used("same", 20)];
    let now = [
        Usage {
            name: "Renamed".into(),
            ..used("same", 50)
        },
        used("new", 40),
    ];
    let changes = growth(&before, &now);
    assert_eq!(
        changes
            .iter()
            .map(|app| (app.id.as_str(), app.delta()))
            .collect::<Vec<_>>(),
        [("gone", -10), ("new", 40), ("same", 30)]
    );
    assert_eq!(changes[2].name, "Renamed");
    let rows = now.iter().map(Stored::from).collect::<Vec<_>>();
    crate::db::save_items(&mut db, scan, &rows).unwrap();
    assert!(load_installed(&db, scan).unwrap().is_empty());

    let inventory = [
        app("id", "App with \t and \n", "/Applications/First.app"),
        app("id", "App's other copy", "/Applications/Second.app"),
        app("no-path", "Unknown location", ""),
    ];
    save_installed(&mut db, scan, &inventory).unwrap();
    assert_eq!(load_installed(&db, scan).unwrap(), inventory);
    let stored = crate::db::items(&db, scan).unwrap();
    assert_eq!(
        stored
            .iter()
            .filter(|row| row.source == "installed" && row.bytes == 0)
            .count(),
        inventory.len()
    );

    save_installed(&mut db, scan, &inventory[1..2]).unwrap();
    assert_eq!(load_installed(&db, scan).unwrap(), inventory[1..2]);
    save_installed(&mut db, scan, &[]).unwrap();
    assert!(load_installed(&db, scan).unwrap().is_empty());
    assert_eq!(crate::db::items(&db, scan).unwrap(), rows);
}
