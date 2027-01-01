use super::*;
use std::time::{Duration, UNIX_EPOCH};

pub(super) struct Test {
    base: PathBuf,
    home: PathBuf,
    db: Connection,
    _temp: crate::db::tests::Temp,
}

impl Test {
    pub(super) fn new(name: &str) -> Self {
        let temp = crate::db::tests::Temp::new(&format!("cleaning-{name}"));
        let base = temp.0.clone();
        let home = base.join("root");
        let db = crate::db::open(&base.join("app/db.sqlite")).unwrap();
        Test { base, home, db, _temp: temp }
    }

    fn cleaner(&self) -> Cleaning<'_> {
        Cleaning::new(&self.db, &self.home).unwrap()
    }

    pub(super) fn folder(&self, name: &str) -> PathBuf {
        let path = self.home.join(name);
        fs::create_dir_all(&path).unwrap();
        fs::write(path.join("file"), vec![1; 8192]).unwrap();
        path
    }

    fn scan(&mut self) {
        let tree = crate::scan::scan(&self.home, &Default::default(), &mut |_| {}).unwrap();
        crate::db::save(&mut self.db, &tree, now().unwrap(), &[]).unwrap();
        self.cleaner().evaluate().unwrap();
    }

    fn pattern(&self, pattern: &str) {
        self.cleaner().save_rule(&Rule {
            name: pattern.into(), preset: false, enabled: true, days: 0, bytes: 0,
        }).unwrap();
    }

    fn waiting(&self) -> Vec<Item> {
        queue(&self.db).unwrap().into_iter().filter(|i| i.state == "waiting").collect()
    }
}

#[test]
fn patterns_cannot_select_a_whole_home_child() {
    let t = Test::new("pattern");
    for bad in ["", "relative/a", "~", "~/*", "~/Downloads", "~/a/../b", "~/**/x", "~/*/**", "~/a/**/.."] {
        assert!(Pattern::new(bad, &t.home).is_err(), "{bad}");
    }
    for bad in [t.home.clone(), t.base.join("r?ot/*"), t.base.join("**/foo"), t.home.ancestors().last().unwrap().into()] {
        assert!(Pattern::new(bad.to_str().unwrap(), &t.home).is_err());
    }
    let pat = Pattern::new("~/work/**/b?il*", &t.home).unwrap();
    assert!(pat.matches(&t.home.join("work/build")));
    assert!(pat.matches(&t.home.join("work/a/b/béil")));
    assert!(!pat.matches(&t.home.join("work/b/uild")));
}

#[test]
fn presets_are_opt_in_and_age_the_project() {
    // kinds::of resolves cache locations from the process home. Give it a private one.
    let Ok(parent) = std::env::var("CLEANING_TEST_PARENT") else {
        let t = Test::new("presets");
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "cleaning::tests::presets_are_opt_in_and_age_the_project"])
            .env("CLEANING_TEST_PARENT", std::process::id().to_string()).env("HOME", &t.home).env("USERPROFILE", &t.home)
            .status().unwrap();
        assert!(status.success());
        return;
    };
    let mut t = Test::new("project");
    let pid = parent.parse::<u32>().unwrap();
    t.home = disk::canonical(&std::env::temp_dir()).unwrap().join(format!("disk-timeline-{pid}-cleaning-presets")).join("root");
    assert_eq!(t.home, disk::home());
    let mut all = rules(&t.db).unwrap();
    assert_eq!(all.len(), 7);
    assert!(all.iter().all(|r| r.preset && !r.enabled && r.days == 30 && r.bytes == 100 << 20));
    for (name, manifest) in [
        ("node/node_modules", "package.json"), ("cargo/target", "Cargo.toml"),
        ("java/target", "pom.xml"), ("gradle/build", "build.gradle"), ("swift/.build", "Package.swift"),
    ] {
        let folder = t.folder(name);
        let file = fs::File::create(folder.parent().unwrap().join(manifest)).unwrap();
        file.set_modified(UNIX_EPOCH + Duration::from_secs(1_600_000_000)).unwrap();
    }
    #[cfg(target_os = "macos")]
    let caches = ["Library/Caches/pip", "Library/Caches/uv", "Library/Caches/Homebrew", "Library/Developer/Xcode/DerivedData"];
    #[cfg(windows)]
    let caches = ["AppData/Local/pip/Cache", "AppData/Local/uv/cache"];
    #[cfg(all(unix, not(target_os = "macos")))]
    let caches = [".cache/pip", ".cache/uv", ".cache/Homebrew"];
    for cache in caches {
        t.folder(cache);
    }
    t.scan();
    assert!(t.waiting().is_empty());
    for rule in &mut all {
        rule.enabled = true;
        rule.bytes = 0;
        t.cleaner().save_rule(rule).unwrap();
    }
    t.cleaner().evaluate().unwrap();
    assert_eq!(t.waiting().len(), 5);
    for rule in &mut all {
        rule.days = 0;
        t.cleaner().save_rule(rule).unwrap();
    }
    t.cleaner().evaluate().unwrap();
    assert_eq!(t.waiting().len(), 5 + caches.len());
    for rule in &all {
        if rule.name == "Xcode DerivedData" && !cfg!(target_os = "macos") { continue; }
        if rule.name == "Homebrew" && cfg!(windows) { continue; }
        assert!(t.waiting().iter().any(|i| i.rule == rule.name), "{}", rule.name);
    }
    let id = t.waiting().iter().find(|i| i.path.ends_with("cargo/target")).unwrap().id;
    fs::remove_file(t.home.join("cargo/Cargo.toml")).unwrap();
    t.cleaner().approve(&[id], &mut |_| panic!()).unwrap();
    assert_eq!(history(&t.db).unwrap()[0].state, "failed");
}

#[test]
fn only_scanned_outer_folders_wait_and_stale_rows_go_away() {
    let mut t = Test::new("nested");
    t.pattern("~/work/**/out");
    let dir = t.folder("work/out");
    t.folder("work/out/inner/out");
    t.scan();
    t.folder("work/new/out");
    t.cleaner().evaluate().unwrap();
    assert_eq!(t.waiting().len(), 1);
    assert_eq!(t.waiting()[0].path, dir);
    let bytes = waiting_total(&t.db).unwrap();
    assert!(should_notify(bytes, bytes));
    assert!(!should_notify(bytes, bytes + 1));
    assert!(!should_notify(0, 0));
    fs::remove_dir_all(dir).unwrap();
    t.cleaner().evaluate().unwrap();
    assert_eq!(waiting_total(&t.db).unwrap(), 0);
}

#[test]
fn dismiss_keeps_its_baseline_and_never_survives_growth() {
    let mut t = Test::new("dismiss");
    t.pattern("~/work/*");
    let a = t.folder("work/a");
    let b = t.folder("work/b");
    t.scan();
    let rows = t.waiting();
    let before = rows[0].bytes;
    dismiss(&t.db, rows[0].id).unwrap();
    never(&t.db, rows[1].id).unwrap();
    t.scan();
    assert!(t.waiting().is_empty());
    // Exercise the exact rounding boundary independently of the filesystem's allocation unit.
    let half = before.div_ceil(2);
    for (growth, count) in [(half - 1, 0), (half, 1)] {
        t.db.execute("UPDATE sizes SET total = ?1 WHERE scan = (SELECT max(id) FROM scans)
            AND dir IN (SELECT id FROM dirs WHERE name = 'a')", [before + growth]).unwrap();
        t.cleaner().evaluate().unwrap();
        assert_eq!(t.waiting().len(), count);
    }
    for path in [&a, &b] {
        fs::write(path.join("more"), vec![2; 131072]).unwrap();
    }
    t.scan();
    assert_eq!(t.waiting().len(), 1);
    assert_eq!(t.waiting()[0].path, rows[0].path);
    assert!(t.waiting()[0].bytes > before + half);
}

#[test]
fn protected_folders_are_never_candidates() {
    let t = Test::new("protected");
    let c = t.cleaner();
    let roots = vec![t.base.clone(), t.home.clone()];
    for path in [&t.base, &t.home, &c.data] {
        assert!(c.allowed(&t.base, path, &roots).is_err());
    }
    assert!(c.allowed(&t.home, &t.base.join("outside"), &roots).is_err());
    assert!(c.allowed(&t.home, &t.home.join("project/out"), &roots).is_ok());
}

#[cfg(unix)]
#[test]
fn a_link_swapped_in_after_review_is_never_moved() {
    let mut t = Test::new("link");
    t.pattern("~/work/*");
    let dir = t.folder("work/a");
    t.scan();
    fs::rename(&dir, t.base.join("away")).unwrap();
    std::os::unix::fs::symlink(t.base.join("away"), &dir).unwrap();
    t.cleaner().approve(&[t.waiting()[0].id], &mut |_| panic!()).unwrap();
    assert_eq!(queue(&t.db).unwrap()[0].state, "failed");
}

#[test]
fn a_run_can_partly_fail_and_undo_never_replaces_a_folder() {
    let mut t = Test::new("undo");
    t.pattern("~/work/*");
    let a = t.folder("work/a");
    let b = t.folder("work/b");
    t.scan();
    let ids: Vec<_> = t.waiting().iter().map(|i| i.id).collect();
    let place = t.base.join("bin");
    let c = t.cleaner();
    c.approve(&ids, &mut |path| {
        if path == a { return Err("Busy.".into()); }
        fs::rename(path, &place).unwrap();
        Ok(Some(place.clone()))
    }).unwrap();
    let log = history(&t.db).unwrap();
    assert_eq!(log.len(), 2);
    assert_eq!(log[0].run, log[1].run);
    assert!(log.iter().all(|e| e.bytes > 0 && e.time > 0));
    assert!(log.iter().any(|e| e.reason.as_deref() == Some("Busy.")));
    let id = log.iter().find(|e| e.state == "moved").unwrap().id;
    fs::create_dir(&b).unwrap();
    assert!(c.restore(id).is_err());
    assert!(place.is_dir());
    fs::remove_dir(&b).unwrap();
    fs::rename(t.home.join("work"), t.home.join("old")).unwrap();
    c.restore(id).unwrap();
    assert!(b.join("file").is_file());
    assert!(history(&t.db).unwrap().iter().any(|e| e.state == "restored"));
    assert!(c.restore(id).is_err());
    // Someone who wanted it back is not asked again at the next scan.
    t.scan();
    assert!(t.waiting().iter().all(|i| i.path != b));
}

#[test]
fn undo_needs_the_same_folder_in_the_trash() {
    let mut t = Test::new("missing");
    t.pattern("~/work/*");
    let a = t.folder("work/a");
    t.folder("work/b");
    t.scan();
    let ids: Vec<_> = t.waiting().iter().map(|i| i.id).collect();
    let place = t.base.join("known");
    let c = t.cleaner();
    c.approve(&ids, &mut |path| {
        if path == a {
            fs::rename(path, &place).unwrap();
            Ok(Some(place.clone()))
        } else {
            fs::rename(path, t.base.join("unknown")).unwrap();
            Ok(None)
        }
    }).unwrap();
    fs::rename(&place, t.base.join("elsewhere")).unwrap();
    let log = history(&t.db).unwrap();
    for entry in &log {
        assert!(c.restore(entry.id).unwrap_err().contains("by hand from the Trash"));
    }
    fs::create_dir(&place).unwrap();
    let id = log.iter().find(|e| e.path == a).unwrap().id;
    assert!(c.restore(id).unwrap_err().contains("by hand from the Trash"));
    assert!(!a.exists());
}

#[cfg(unix)]
#[test]
fn undo_does_not_recreate_folders_through_a_link() {
    let mut t = Test::new("escape");
    t.pattern("~/work/**/out");
    t.folder("work/project/out");
    t.scan();
    let c = t.cleaner();
    let place = t.base.join("bin");
    c.approve(&[t.waiting()[0].id], &mut |path| {
        fs::rename(path, &place).unwrap();
        Ok(Some(place.clone()))
    }).unwrap();
    fs::rename(t.home.join("work"), t.base.join("old")).unwrap();
    let away = t.base.join("away");
    fs::create_dir(&away).unwrap();
    std::os::unix::fs::symlink(&away, t.home.join("work")).unwrap();
    assert!(c.restore(history(&t.db).unwrap()[0].id).is_err());
    assert!(!away.join("project").exists());
    assert!(place.is_dir());
}

#[test]
fn approval_rechecks_the_current_rule_and_project_age() {
    let mut t = Test::new("recheck");
    let target = t.folder("work/rust/target");
    let file = fs::File::create(target.parent().unwrap().join("Cargo.toml")).unwrap();
    file.set_modified(UNIX_EPOCH + Duration::from_secs(1_600_000_000)).unwrap();
    let mut cargo = rules(&t.db).unwrap().into_iter().find(|r| r.name == "Cargo target").unwrap();
    cargo.enabled = true;
    cargo.bytes = 0;
    t.cleaner().save_rule(&cargo).unwrap();
    t.pattern("~/work/scratch");
    t.folder("work/scratch");
    t.scan();
    let ids: Vec<_> = t.waiting().iter().map(|i| i.id).collect();
    assert_eq!(ids.len(), 2);
    fs::write(t.home.join("work/rust/lib.rs"), "fn main() {}").unwrap();
    remove_pattern(&t.db, "~/work/scratch").unwrap();
    t.cleaner().approve(&ids, &mut |_| panic!()).unwrap();
    assert_eq!(history(&t.db).unwrap().iter().filter(|e| e.state == "failed").count(), 2);
}
