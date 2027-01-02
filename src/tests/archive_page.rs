//! Drive the archive page with two folders on the same temporary disk.

use super::*;
use crate::archive::{self, Preview};
use crate::db::tests::Temp;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

fn check(sources: &[PathBuf], destination: &Path) -> Result<Preview, String> {
    if !destination.ends_with("drive") { return Err("Choose a destination on a different disk.".into()); }
    Ok(Preview {
        files: sources.len(), bytes: 1024, free: 4096,
        skipped: vec![sources[0].with_file_name("skipped"), sources[0].with_file_name("also skipped")],
        warnings: vec!["Tags are not kept.".into()],
    })
}

fn trash(path: &Path) -> Result<(), String> {
    assert!(path.ancestors().any(|p| p.ends_with("Disk Timeline Archive")));
    fs::rename(path, path.with_extension("trashed")).map_err(|e| e.to_string())
}

fn draw(s: State) -> Runtime<State> {
    let mut rt = Runtime::new(s, view, (820.0, 600.0), Env { system_dark: true, scale: 1.0 });
    settle(&mut rt);
    rt
}

fn wait(rt: &mut Runtime<State>) {
    // Copying and checking can take several seconds on a slow build machine.
    for _ in 0..6000 {
        rt.state.poll_review();
        if !rt.state.review.archive.busy() && !rt.state.review.busy() {
            *rt = draw(std::mem::take(&mut rt.state));
            return;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    panic!("Still waiting for Archive");
}

fn open(dir: &Temp) -> Runtime<State> {
    let home = dir.0.join("root");
    let mut s = State { root: home.clone(), home, db_path: dir.0.join("data/db.sqlite"), ..State::default() };
    let engine = &mut s.review.archive.engine;
    engine.check = check;
    engine.prepare = archive::prepare_fixture;
    engine.trash = trash;
    engine.disks = Vec::new;
    let mut rt = draw(s);
    press(&mut rt, "page-review");
    press(&mut rt, "review-archive");
    assert!(rt.state.review.archive.busy());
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

fn choose(rt: &mut Runtime<State>, key: &str, folder: &str) {
    press(rt, key);
    wait(rt);
    press(rt, &format!("archive-open-{folder}"));
    wait(rt);
    press(rt, "archive-choose");
    wait(rt);
}

#[test]
fn check_the_selection_then_find_the_copy_after_a_rename() {
    let dir = Temp::new("archive-page");
    let home = dir.0.join("root");
    let name = format!("photo-{}.jpg", "n".repeat(150));
    fs::write(home.join(&name), [1; 1024]).unwrap();
    fs::create_dir(home.join("drive")).unwrap();
    let mut rt = open(&dir);
    assert!(says(&rt, "Keep the originals"));
    press(&mut rt, "archive-add");
    wait(&mut rt);
    let add = format!("archive-add-{name}");
    inside(&rt, &[&add, "archive-close"]);
    press(&mut rt, &add);
    press(&mut rt, "archive-destination");
    wait(&mut rt);
    press(&mut rt, "archive-choose");
    wait(&mut rt);
    assert!(says(&rt, "different disk") && rt.find("archive-start").is_none());
    choose(&mut rt, "archive-destination", "drive");
    for words in ["1 file", "1.0 KB", "4.0 KB", "3.0 KB", "Tags are not kept", "also skipped", "skipped"] {
        assert!(says(&rt, words), "{words}");
    }
    press(&mut rt, "archive-trash");
    assert!(says(&rt, "Each copy is checked, then the original goes to the Trash. Space comes back when you empty the Trash."));
    inside(&rt, &["archive-start", "archive-keep", "archive-remove-0"]);
    press(&mut rt, "archive-keep");
    press(&mut rt, "archive-start");
    assert!(rt.state.review.archive.busy());
    wait(&mut rt);
    assert!(says(&rt, "Archive complete") && says(&rt, "originals were kept"));
    assert!(home.join(&name).exists());
    fs::rename(home.join("drive"), home.join("renamed")).unwrap();
    press(&mut rt, "archive-search");
    wait(&mut rt);
    press(&mut rt, "archive-query");
    rt.ime(rune::Ime::Commit("photo".into()));
    settle(&mut rt);
    press(&mut rt, "archive-find");
    wait(&mut rt);
    assert!(says(&rt, "Connect drive") && rt.find("archive-reveal-0").is_none());
    choose(&mut rt, "archive-reconnect", "renamed");
    assert!(says(&rt, "Connected") && says(&rt, "renamed"));
    inside(&rt, &["archive-reveal-0", "archive-find"]);
    let mut large = Runtime::new(rt.state, view, (960.0, 760.0), Env { system_dark: false, scale: 1.0 });
    settle(&mut large);
    assert!(says(&large, "Connected"));
}

/// Pause during the real copy so the window can cancel before publication.
fn pause(
    db: &rusqlite::Connection, id: i64, cancel: &std::sync::atomic::AtomicBool, progress: &mut dyn FnMut(Option<u64>, &Path),
    trash: &mut dyn FnMut(&Path) -> Result<(), String>,
) -> Result<archive::Report, String> {
    archive::resume(db, id, cancel, &mut |bytes, file| {
        progress(bytes, file);
        for _ in 0..1000 {
            if cancel.load(std::sync::atomic::Ordering::Relaxed) { return; }
            std::thread::sleep(Duration::from_millis(5));
        }
        panic!("Cancel did not reach the copy");
    }, trash)
}

fn copying(dir: &Temp) -> Runtime<State> {
    let home = dir.0.join("root");
    fs::create_dir(home.join("drive")).unwrap();
    fs::create_dir(home.join("photos")).unwrap();
    fs::write(home.join("photos/picture"), [1; 1024]).unwrap();
    let mut rt = open(dir);
    rt.state.review.archive.engine.resume = pause;
    choose(&mut rt, "archive-add", "photos");
    choose(&mut rt, "archive-destination", "drive");
    press(&mut rt, "archive-start");
    for _ in 0..500 {
        rt.state.poll_review();
        if rt.state.review.archive.current.is_some() { break; }
        std::thread::sleep(Duration::from_millis(5));
    }
    rt = draw(rt.state);
    assert!(says(&rt, "1.0 KB copied") && says(&rt, "picture"));
    rt
}

#[test]
fn closing_the_window_stops_at_a_recoverable_point() {
    let dir = Temp::new("archive-close");
    let rt = copying(&dir);
    let db = db::open(&rt.state.db_path).unwrap();
    drop(rt);
    for _ in 0..500 {
        if archive::unfinished(&db).unwrap().iter().any(|j| j.state == "paused") { break; }
        std::thread::sleep(Duration::from_millis(5));
    }
    let rt = open(&dir);
    assert!(says(&rt, "Cancelled"));
    inside(&rt, &["archive-continue-1", "archive-undo-1"]);
}

#[test]
fn cancel_then_continue_on_the_next_start() {
    let dir = Temp::new("archive-continue");
    let home = dir.0.join("root");
    let mut rt = copying(&dir);
    press(&mut rt, "review-rules");
    press(&mut rt, "review-archive");
    rt.state.run_archive(None);
    press(&mut rt, "archive-cancel");
    wait(&mut rt);
    assert!(says(&rt, "Cancelled"));
    assert_eq!(rt.state.review.archive.jobs.len(), 1);
    drop(rt);
    let mut rt = open(&dir);
    inside(&rt, &["archive-continue-1", "archive-undo-1"]);
    press(&mut rt, "archive-continue-1");
    wait(&mut rt);
    assert!(says(&rt, "Archive complete") && says(&rt, "Left on the drive"));
    inside(&rt, &["archive-left-0", "archive-show", "archive-done"]);
    assert!(home.join("photos/picture").exists());
    press(&mut rt, "archive-jobs");
    wait(&mut rt);
    assert!(says(&rt, "No unfinished archives."));
}

#[test]
fn interrupted_and_failed_jobs_allow_only_confirmed_undo() {
    let dir = Temp::new("archive-undo");
    let home = dir.0.join("root");
    let drive = home.join("drive");
    fs::create_dir(&drive).unwrap();
    let source = home.join("picture");
    fs::write(&source, "original").unwrap();
    let db = db::open(&dir.0.join("data/db.sqlite")).unwrap();
    let id = archive::prepare_fixture(&db, std::slice::from_ref(&source), &drive, true).unwrap();
    let mut rt = open(&dir);
    assert!(says(&rt, "Interrupted"));
    fs::rename(&source, home.join("away")).unwrap();
    press(&mut rt, "archive-continue-1");
    wait(&mut rt);
    assert!(says(&rt, "Failed") && rt.find("archive-error").is_some());
    fs::rename(home.join("away"), &source).unwrap();
    // Simulate a quit after publication and before the final state was saved.
    let report = archive::resume(&db, id, &Default::default(), &mut |_, _| {}, &mut trash).unwrap();
    db.execute("UPDATE archive_jobs SET state='copying' WHERE id=?1", [id]).unwrap();
    let copy = report.folder.join("picture");
    press(&mut rt, "archive-jobs");
    wait(&mut rt);
    press(&mut rt, "archive-undo-1");
    assert!(copy.exists() && says(&rt, "drive’s Trash"));
    press(&mut rt, "archive-no");
    press(&mut rt, "archive-undo-1");
    assert!(copy.exists());
    press(&mut rt, "archive-undo-1");
    wait(&mut rt);
    assert!(says(&rt, "Undo complete"));
    assert!(copy.with_extension("trashed").exists());
    assert_eq!(fs::read(&source).unwrap(), b"original");
}

#[test]
fn changing_the_folder_discards_the_pending_check() {
    let dir = Temp::new("archive-stale");
    let mut rt = open(&dir);
    let a = &mut rt.state.review.archive;
    a.sources.push(dir.0.join("picture"));
    a.destination = Some(dir.0.join("drive"));
    rt.state.check_archive();
    rt.state.root = dir.0.join("other");
    wait(&mut rt);
    assert!(rt.state.review.archive.sources.is_empty());
    assert!(rt.state.review.archive.preview.is_none() && rt.find("archive-start").is_none());
}
