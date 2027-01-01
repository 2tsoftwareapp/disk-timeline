//! Recorded folders and tool reports, with no access to the real home or tools.

use super::*;
use crate::apps::{self, Installed};
use crate::db::tests::Temp;
use crate::recording::{self, Sources, Tool};
use crate::scan::{Dir, Tree};
use crate::tools::{Action, Item, Reading, Removal, ToolState};
use std::path::Path;
use std::time::Duration;

fn installed(home: &Path) -> Result<Vec<Installed>, String> {
    Ok(vec![Installed { id: "writer".into(), name: "Writer".into(), path: home.join("writer") }])
}

fn item(source: &str, name: &str, bytes: u64) -> Item {
    Item {
        stored: db::Stored { source: source.into(), id: name.into(), name: name.into(), bytes },
        size_known: true, created: None, last_used: None, unused: None, dangling: None, removal: None,
    }
}

fn tools(tool: Tool, home: &Path) -> Reading {
    let items = match tool {
        Tool::Docker => {
            let mut image = item("docker image", "image", 400);
            image.stored.name = "long name ".repeat(100);
            image.unused = Some(true);
            image.created = Some("yesterday".into());
            image.removal = Action::removal(Path::new("docker"), &["image", "rm"], "image");
            let mut cache = item("docker build cache", "cache", 10);
            cache.removal = Action::removal(Path::new("docker"), &["builder"], "prune");
            vec![image, item("docker volume", "data", 50), cache]
        }
        Tool::Disk => vec![item("docker disk", "Docker.raw", 1024)],
        Tool::Wsl => vec![item("wsl", "Ubuntu", 200)],
        Tool::Ollama => vec![],
        Tool::HuggingFace => {
            let mut model = item("hugging face", "model", 80);
            model.removal = Some(Removal::Trash(home.join("model")));
            vec![model]
        }
        Tool::LmStudio => return Reading { state: ToolState::Failed("Could not read models.".into()), items: vec![] },
    };
    Reading { state: ToolState::Ready, items }
}

fn fixture(dir: &Temp) -> (State, rusqlite::Connection) {
    let home = dir.0.join("root");
    let db_path = dir.0.join("db.sqlite");
    let db = db::open(&db_path).unwrap();
    (State { home: home.clone(), root: home, db_path, ..State::default() }, db)
}

fn scan(s: &State, db: &mut rusqlite::Connection, day: i64, bytes: u64) -> i64 {
    let dir = |name: String, own, total| Dir { name, own, total, parent: 0, partial: false };
    let tree = Tree {
        dirs: vec![dir(s.root.display().to_string(), 1, bytes + 101), dir("writer".into(), bytes, bytes), dir("old".into(), 100, 100)],
        ..Tree::default()
    };
    db::save(db, &tree, 1_800_000_000 + day * 86400, &[]).unwrap()
}

#[test]
fn records_only_home_and_successful_measurements() {
    let dir = Temp::new("storage-record");
    let (s, mut db) = fixture(&dir);
    let id = scan(&s, &mut db, 0, 30);
    recording::after_save(&mut db, id, &s.root);
    let sources = Sources { installed, read: |tool, home| {
        let mut report = tools(tool, home);
        if tool == Tool::Ollama {
            report.items.push(item("ollama", "small", 42));
        }
        if tool == Tool::LmStudio {
            report.items.push(item("lm studio", "incomplete", 180));
        }
        report
    }};
    recording::record(&mut db, id, &s.home.join("child"), &s.home, sources);
    assert!(db::items(&db, id).unwrap().is_empty());
    recording::record(&mut db, id, &dir.0, &s.home, sources);
    let inventory = apps::load_installed(&db, id).unwrap();
    assert_eq!(inventory, installed(&s.home).unwrap());
    assert_eq!(apps::owner(&s.home.join("writer"), &s.home, &inventory).as_deref(), Some("writer"));
    let rows = db::items(&db, id).unwrap();
    for (source, bytes) in [("app", 30), ("docker disk", 1024), ("docker image", 400), ("wsl", 200), ("hugging face", 80), ("ollama", 42)] {
        assert!(rows.iter().any(|r| r.source == source && r.bytes == bytes));
    }
    assert!(!rows.iter().any(|r| r.source == "lm studio"));
}

fn draw(s: State) -> Runtime<State> {
    let mut rt = Runtime::new(s, view, (820.0, 600.0), Env { system_dark: true, scale: 1.0 });
    settle(&mut rt);
    rt
}

fn wait(rt: &mut Runtime<State>) {
    for _ in 0..500 {
        rt.state.poll_storage();
        if !rt.state.storage.busy() {
            *rt = draw(std::mem::take(&mut rt.state));
            return;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    panic!("still reading storage");
}

fn says(rt: &Runtime<State>, words: &str) -> bool {
    rt.elements().iter().any(|e| e.text.as_deref() == Some(words))
}

fn inside(rt: &Runtime<State>, key: &str) {
    let [x, y, w, h] = rt.presented(key).unwrap_or_else(|| panic!("no {key}")).0;
    assert!(x >= 0.0 && y >= 0.0 && x + w <= 820.0 && y + h <= 600.0 && h > 0.0, "{key}: {x} {y} {w} {h}");
}

fn open(mut s: State, db: &rusqlite::Connection) -> Runtime<State> {
    s.scans = db::scans(db, &s.root.to_string_lossy()).unwrap();
    s.new = s.scans.len() - 1;
    s.old = s.new.saturating_sub(1);
    let mut rt = draw(s);
    press(&mut rt, "page-apps");
    assert!(says(&rt, "Reading apps…"));
    wait(&mut rt);
    rt
}

#[test]
fn compares_the_shown_scans_and_keeps_leftovers() {
    let dir = Temp::new("storage-history");
    let (s, mut db) = fixture(&dir);
    let first = scan(&s, &mut db, 0, 10);
    let mut before = installed(&s.home).unwrap();
    before.push(Installed { id: "old".into(), name: "Old ".repeat(150), path: s.home.join("old") });
    apps::save_installed(&mut db, first, &before).unwrap();
    for (day, bytes) in [(1, 20), (2, 50)] {
        let id = scan(&s, &mut db, day, bytes);
        recording::record(&mut db, id, &s.root, &s.home, Sources { installed, ..Sources::default() });
    }
    let mut rt = open(s, &db);
    assert!(rt.find("storage-tabs").is_none());
    assert!(says(&rt, "+30 B") && says(&rt, "Not installed any more"));
    press(&mut rt, "range");
    press(&mut rt, "days-all");
    wait(&mut rt);
    assert!(says(&rt, "+40 B") && !says(&rt, "+50 B"));
    let y = |rt: &Runtime<State>, key| rt.presented(key).unwrap().0[1];
    assert!(y(&rt, "app-old") < y(&rt, "app-writer"));
    press(&mut rt, "by-growth");
    assert!(y(&rt, "app-old") > y(&rt, "app-writer"));
    press(&mut rt, "leftovers");
    assert!(rt.find("app-writer").is_none());
    press(&mut rt, "app-old");
    inside(&rt, "show-folder");
    assert!(rt.find("remove").is_none());
    let small = rt.presented("show-folder").unwrap().0[0];
    let mut large = Runtime::new(rt.state, view, (960.0, 760.0), Env { system_dark: false, scale: 1.0 });
    settle(&mut large);
    let [x, y, w, h] = large.presented("show-folder").unwrap().0;
    assert!(x > small && x + w <= 960.0 && y + h <= 760.0);
}

#[test]
fn tool_tabs_and_single_item_confirmation() {
    let dir = Temp::new("storage-tools");
    let (mut s, mut db) = fixture(&dir);
    let old = scan(&s, &mut db, 0, 10);
    db::save_items(&mut db, old, &[item("docker image", "image", 100).stored]).unwrap();
    scan(&s, &mut db, 1, 20);
    s.storage.sources = Sources { installed, read: tools };
    s.storage.remove = |r| {
        assert!(matches!(r, Removal::Command(_)));
        Err("The image is in use.".into())
    };
    let mut rt = open(s, &db);
    for key in ["storage-apps", "storage-docker", "storage-models", "storage-wsl", "range"] {
        inside(&rt, key);
    }
    press(&mut rt, "storage-docker");
    assert!(says(&rt, "Unused") && says(&rt, "Created yesterday") && says(&rt, "+300 B"));
    assert!(says(&rt, "Volumes hold your data. Remove them in Docker."));
    assert!(!says(&rt, "+50 B"));
    assert_eq!(rt.elements().iter().filter(|e| e.key.as_deref() == Some("ask-remove")).count(), 1);
    press(&mut rt, "ask-remove");
    assert!(says(&rt, "docker image rm image"));
    inside(&rt, "remove");
    press(&mut rt, "remove");
    wait(&mut rt);
    assert!(says(&rt, "The image is in use."));
    press(&mut rt, "storage-models");
    assert!(says(&rt, "Could not read models.") && says(&rt, "Ollama"));
    press(&mut rt, "ask-remove");
    assert!(says(&rt, "Moves to the Trash."));
    press(&mut rt, "cancel-remove");
    press(&mut rt, "storage-wsl");
    assert!(says(&rt, "Ubuntu") && rt.find("ask-remove").is_none());
}

#[test]
fn stopped_docker_still_has_a_disk() {
    let dir = Temp::new("storage-stopped");
    let (mut s, mut db) = fixture(&dir);
    scan(&s, &mut db, 0, 20);
    s.storage.sources = Sources { installed, read: |tool, home| match tool {
        Tool::Docker => Reading { state: ToolState::NotRunning, items: vec![] },
        Tool::Disk => tools(tool, home),
        _ => Reading { state: ToolState::NotInstalled, items: vec![] },
    }};
    let mut rt = open(s, &db);
    assert!(rt.find("storage-wsl").is_none() && rt.find("storage-models").is_none());
    press(&mut rt, "storage-docker");
    assert!(says(&rt, "Docker is not running. Start it to see what it holds."));
    assert!(says(&rt, "1.0 KB") && says(&rt, "This disk does not shrink by itself."));
}

#[test]
fn a_changed_range_or_folder_discards_the_previous_reading() {
    let dir = Temp::new("storage-stale");
    let (mut s, mut db) = fixture(&dir);
    let first = scan(&s, &mut db, 0, 10);
    let second = scan(&s, &mut db, 1, 20);
    scan(&s, &mut db, 2, 30);
    for (id, bytes) in [(first, 50), (second, 70)] {
        db::save_items(&mut db, id, &[item("docker image", "saved image", bytes).stored]).unwrap();
    }
    s.storage.sources = Sources { installed, read: tools };
    s.scans = db::scans(&db, &s.root.to_string_lossy()).unwrap();
    s.new = 2;
    let mut rt = draw(s);
    press(&mut rt, "page-apps");
    rt.state.compare(0, 1);
    wait(&mut rt);
    assert!(says(&rt, "+10 B"));
    press(&mut rt, "storage-docker");
    assert!(says(&rt, "saved image") && says(&rt, "+20 B"));
    assert!(rt.find("ask-remove").is_none());
    rt.state.compare(0, 2);
    rt.state.poll_storage();
    rt.state.root = dir.0.join("elsewhere");
    wait(&mut rt);
    assert!(says(&rt, "Choose Home to see apps and tools."));
    assert!(rt.find("storage-docker").is_none() && rt.find("app-writer").is_none());
}

#[test]
fn removal_rereads_the_tool_without_touching_the_model() {
    let dir = Temp::new("storage-reread");
    let (mut s, mut db) = fixture(&dir);
    scan(&s, &mut db, 0, 1);
    s.storage.sources = Sources { installed, read: |tool, home| {
        if tool != Tool::HuggingFace {
            Reading { state: ToolState::NotInstalled, items: vec![] }
        } else if home.join("confirmed").exists() {
            Reading { state: ToolState::Ready, items: vec![] }
        } else {
            tools(tool, home)
        }
    }};
    s.storage.remove = |removal| {
        let Removal::Trash(path) = removal else { panic!("expected the Trash") };
        std::fs::write(path.with_file_name("confirmed"), []).map_err(|e| e.to_string())
    };
    let mut rt = open(s, &db);
    press(&mut rt, "storage-models");
    press(&mut rt, "ask-remove");
    assert!(says(&rt, "Moves to the Trash.") && rt.find("ask-remove").is_none());
    assert!(!rt.state.home.join("confirmed").exists());
    press(&mut rt, "remove");
    assert!(rt.find("ask-remove").is_none() && rt.find("remove").is_none());
    wait(&mut rt);
    assert!(says(&rt, "No items found.") && !says(&rt, "model"));
}

#[test]
fn all_tools_start_together_and_a_timeout_does_not_lose_other_readings() {
    use std::sync::{Barrier, LazyLock};
    static START: LazyLock<Barrier> = LazyLock::new(|| Barrier::new(6));
    let sources = Sources { installed, read: |tool, home| {
        START.wait();
        if tool == Tool::Docker {
            std::thread::sleep(Duration::from_millis(500));
        }
        tools(tool, home)
    }};
    let dir = Temp::new("storage-timeout");
    let reports = sources.readings(&dir.0, Duration::from_millis(250));
    assert!(reports[&Tool::Docker].history().is_none());
    assert_eq!(reports[&Tool::Disk].history().unwrap()[0].bytes, 1024);
    assert_eq!(reports[&Tool::Wsl].history().unwrap()[0].bytes, 200);
}
