//! Drive Free up with a private watched folder and a stand-in for the Trash.

use super::*;
use crate::cleaning::{self, Cleaning, Rule};
use crate::db::tests::Temp;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

fn window(dir: &Temp) -> State {
    let root = dir.0.join("root");
    State {
        db_path: dir.0.join("data/db.sqlite"), roots: vec![root.clone()], home: root.clone(), root,
        ..State::default()
    }
}

fn folders(s: &mut State, names: &[&str]) {
    for name in names {
        let path = s.root.join("work").join(name);
        fs::create_dir_all(&path).unwrap();
        fs::write(path.join("file"), vec![1; 8192]).unwrap();
    }
    let tree = crate::scan::scan(&s.root, &Default::default(), &mut |_| {}).unwrap();
    let mut db = db::open(&s.db_path).unwrap();
    db::save(&mut db, &tree, 1_800_000_000, &[]).unwrap();
    s.scans = db::scans(&db, s.root.to_str().unwrap()).unwrap();
    Cleaning::new(&db, &s.home).unwrap().save_rule(&Rule {
        name: "~/work/*".into(), preset: false, enabled: true, days: 0, bytes: 0,
    }).unwrap();
    s.review.trash = Some(fake_trash);
}

fn fake_trash(path: &Path) -> Result<Option<PathBuf>, String> {
    if path.ends_with("busy") { return Err("The folder is busy.".into()); }
    let place = path.with_extension("moved");
    fs::rename(path, &place).unwrap();
    Ok((!path.ends_with("manual")).then_some(place))
}

fn draw(s: State) -> Runtime<State> {
    let mut rt = Runtime::new(s, view, (820.0, 600.0), Env { system_dark: true, scale: 1.0 });
    settle(&mut rt);
    rt
}

fn wait(rt: &mut Runtime<State>) {
    for _ in 0..500 {
        rt.state.poll_review();
        if !rt.state.review.busy() {
            *rt = draw(std::mem::take(&mut rt.state));
            return;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    panic!("Still waiting for Free up");
}

fn open(s: State) -> Runtime<State> {
    let mut rt = draw(s);
    press(&mut rt, "page-review");
    assert!(rt.state.review.busy());
    wait(&mut rt);
    rt
}

fn says(rt: &Runtime<State>, words: &str) -> bool {
    rt.elements().iter().any(|e| e.text.as_deref().is_some_and(|t| t.contains(words)))
}

fn inside(rt: &Runtime<State>, keys: &[&str]) {
    for key in keys {
        let [x, y, w, h] = rt.presented(key).unwrap_or_else(|| panic!("no {key}")).0;
        assert!(x >= 0.0 && y >= 0.0 && x + w <= 820.0 && y + h <= 600.0 && h > 0.0, "{key}: {x} {y} {w} {h}");
    }
}

#[test]
fn presets_start_off_and_changes_are_saved() {
    let dir = Temp::new("review-presets");
    let mut rt = open(window(&dir));
    assert!(says(&rt, "Nothing is suggested until you turn on a rule."));
    press(&mut rt, "turn-on-rules");
    inside(&rt, &["rule-0", "days-0-up", "size-0-down"]);
    assert!(says(&rt, "Node packages"));
    let db = db::open(&rt.state.db_path).unwrap();
    let rules = cleaning::rules(&db).unwrap();
    assert_eq!(rules.len(), 7);
    assert!(rules.iter().all(|r| !r.enabled));
    for key in ["rule-0", "days-0-up", "size-0-down"] {
        press(&mut rt, key);
        wait(&mut rt);
    }
    let rule = &cleaning::rules(&db).unwrap()[0];
    assert!(rule.enabled && rule.days > 30 && rule.bytes < 100 << 20);
    press(&mut rt, "review-queue");
    assert!(says(&rt, "No scans yet"));
    press(&mut rt, "review-history");
    assert!(says(&rt, "No folders moved yet"));
}

fn scroll_to_patterns(rt: &mut Runtime<State>) {
    rt.wheel(400.0, 380.0, -800.0);
    settle(rt);
    inside(rt, &["folder-pattern", "add-pattern"]);
}

#[test]
fn patterns_explain_a_refusal_then_evaluate_and_remove() {
    let dir = Temp::new("review-patterns");
    let mut s = window(&dir);
    folders(&mut s, &["cache"]);
    let db = db::open(&s.db_path).unwrap();
    cleaning::remove_pattern(&db, "~/work/*").unwrap();
    db.execute("UPDATE sizes SET total = ?1", [200 << 20]).unwrap();
    fs::File::options().write(true).open(s.root.join("work/cache/file")).unwrap()
        .set_modified(std::time::UNIX_EPOCH + Duration::from_secs(1_600_000_000)).unwrap();
    let mut rt = open(s);
    press(&mut rt, "review-rules");
    scroll_to_patterns(&mut rt);
    press(&mut rt, "folder-pattern");
    rt.ime(rune::Ime::Commit("~/work".into()));
    settle(&mut rt);
    press(&mut rt, "add-pattern");
    wait(&mut rt);
    scroll_to_patterns(&mut rt);
    assert!(says(&rt, "The pattern could select a root"));
    assert_eq!(rt.state.review.pattern.text, "~/work");
    press(&mut rt, "folder-pattern");
    rt.ime(rune::Ime::Commit("/*".into()));
    settle(&mut rt);
    press(&mut rt, "add-pattern");
    wait(&mut rt);
    assert!(rt.state.review.pattern.text.is_empty());
    press(&mut rt, "review-queue");
    assert!(says(&rt, "200.0 MB in 1 folder") && says(&rt, "Not touched for at least 30 days"));
    press(&mut rt, "review-rules");
    scroll_to_patterns(&mut rt);
    press(&mut rt, "remove-pattern-7");
    wait(&mut rt);
    assert_eq!(cleaning::rules(&db).unwrap().len(), 7);
    assert!(cleaning::queue(&db).unwrap().is_empty());
}

#[test]
fn long_names_selection_and_decisions() {
    let dir = Temp::new("review-long");
    let mut s = window(&dir);
    folders(&mut s, &[&"a".repeat(140), "other"]);
    let mut rt = open(s);
    assert!(says(&rt, "in 2 folders") && rt.find("move-folders").is_none());
    inside(&rt, &["select-all", "select-1", "dismiss-1", "never-1"]);
    press(&mut rt, "select-all");
    assert!(says(&rt, "Move 2 folders"));
    inside(&rt, &["move-folders"]);
    press(&mut rt, "move-folders");
    assert!(says(&rt, "Press again to move"));
    press(&mut rt, "move-folders");
    assert!(!rt.state.review.busy(), "a double click cannot confirm");
    press(&mut rt, "select-1");
    assert!(rt.state.review.confirm.is_none() && says(&rt, "Move 1 folder"));
    press(&mut rt, "move-folders");
    rt.state.review.confirm = Some(Instant::now() - Duration::from_secs(10));
    assert!(rt.state.poll_review() && rt.state.review.confirm.is_none());
    press(&mut rt, "dismiss-1");
    wait(&mut rt);
    press(&mut rt, "never-2");
    wait(&mut rt);
    assert!(says(&rt, "No folders match"));
    let queue = cleaning::queue(&db::open(&rt.state.db_path).unwrap()).unwrap();
    assert!(queue.iter().any(|i| i.id == 1 && i.state == "dismissed"));
    assert!(queue.iter().any(|i| i.id == 2 && i.state == "never"));
}

#[test]
fn one_run_shows_failures_manual_undo_and_safe_put_back() {
    let dir = Temp::new("review-move");
    let mut s = window(&dir);
    folders(&mut s, &["busy", "manual", "undo"]);
    let original = s.root.join("work/undo");
    let mut rt = open(s);
    press(&mut rt, "select-all");
    press(&mut rt, "move-folders");
    assert!(original.is_dir());
    rt.state.review.confirm = Some(Instant::now() - Duration::from_secs(2));
    press(&mut rt, "move-folders");
    assert!(rt.state.review.busy() && says(&rt, "Moving"));
    wait(&mut rt);
    assert!(!original.exists() && says(&rt, "The folder is busy."));
    press(&mut rt, "review-history");
    assert!(says(&rt, "In the Trash") && says(&rt, "by hand"));
    let log = cleaning::history(&db::open(&rt.state.db_path).unwrap()).unwrap();
    assert_eq!(log.len(), 3);
    assert!(log.iter().all(|e| e.run == log[0].run));
    let moved = log.iter().filter(|e| e.state == "moved").map(|e| e.bytes).sum();
    assert!(says(&rt, &format!("{} moved", theme::size(moved))));
    let key = format!("put-back-{}", log.iter().find(|e| e.path == original).unwrap().id);
    inside(&rt, &[&key]);
    fs::create_dir(&original).unwrap();
    press(&mut rt, &key);
    wait(&mut rt);
    assert!(says(&rt, "already occupies"));
    fs::remove_dir(&original).unwrap();
    press(&mut rt, &key);
    wait(&mut rt);
    assert!(original.join("file").is_file() && says(&rt, "Put back in its original folder"));
    let small = rt.presented("review-history-scroll").unwrap().0;
    let mut large = Runtime::new(rt.state, view, (960.0, 760.0), Env { system_dark: false, scale: 1.0 });
    settle(&mut large);
    let [x, y, w, h] = large.presented("review-history-scroll").unwrap().0;
    assert!(w > small[2] && h > small[3] && x + w <= 960.0 && y + h <= 760.0);
    assert!(says(&large, "Put back in its original folder"));
}

#[test]
fn a_previous_folder_cannot_replace_the_missing_folder() {
    let dir = Temp::new("review-switch");
    let mut s = window(&dir);
    folders(&mut s, &["cache"]);
    let mut rt = draw(s);
    press(&mut rt, "page-review");
    rt.state.root = dir.0.join("disconnected");
    rt.state.scans.clear();
    rt.state.open_review();
    wait(&mut rt);
    assert!(says(&rt, "watched folder is not available") && rt.find("select-all").is_none());
}

#[test]
fn daily_scan_only_suggests_and_notifies_once_at_five_gb() {
    let dir = Temp::new("review-daily");
    let mut s = window(&dir);
    folders(&mut s, &["cache"]);
    let db = db::open(&s.db_path).unwrap();
    let mut messages = Vec::new();
    let mut daily = || reviewing::daily(&s.db_path, &s.home, |path, key, title, body| {
        actions::once_a_day(path, key, || {
            messages.push((title.to_owned(), body.to_owned()));
            Ok(())
        })
    }).unwrap();
    daily();
    assert_eq!(cleaning::queue(&db).unwrap().len(), 1);
    db.execute("UPDATE sizes SET total = ?1", [5_i64 << 30]).unwrap();
    daily();
    daily();
    assert_eq!(messages, [("5.0 GB to review".into(), "Open Disk Timeline to decide. Nothing was moved.".into())]);
    assert!(s.root.join("work/cache/file").is_file());
    assert_eq!(cleaning::queue(&db).unwrap()[0].state, "waiting");
    assert!(cleaning::history(&db).unwrap().is_empty());
}
