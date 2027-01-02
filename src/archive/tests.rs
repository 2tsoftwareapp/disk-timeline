use super::*;
use std::sync::atomic::AtomicUsize;

struct Temp(PathBuf);

impl Temp {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let path = std::env::temp_dir().join(format!("timeline-archive-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
        fs::create_dir(&path).unwrap();
        let dir = Self(path.canonicalize().unwrap());
        for name in ["source", "drive", "home"] {
            fs::create_dir(dir.at(name)).unwrap();
        }
        fs::write(dir.at("source/a"), "abc").unwrap();
        dir
    }

    fn at(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }

    fn db(&self) -> Connection {
        let db = Connection::open(self.at("db")).unwrap();
        db.execute_batch(SCHEMA).unwrap();
        db
    }

    fn plan(&self, db: &Connection, keep: bool) -> i64 {
        self.choose(db, &["source"], keep, 1000000).unwrap()
    }

    fn choose(&self, db: &Connection, names: &[&str], keep: bool, free: u64) -> Result<i64, String> {
        let paths: Vec<_> = names.iter().map(|name| self.at(name)).collect();
        prepare_on(db, &paths, &self.at("drive"), keep, &self.at("home"), free, &Volume::default(), |_, _| Ok(false))
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

fn never(_: &Path) -> Result<(), String> {
    panic!("An original was sent to the trash.")
}

fn bin(path: &Path) -> Result<(), String> {
    fs::remove_file(path).map_err(|e| e.to_string())
}

const RUN: AtomicBool = AtomicBool::new(false);

#[test]
fn rejects_bad_selections_and_short_space_before_copying() {
    let tmp = Temp::new();
    let db = tmp.db();
    fs::create_dir(tmp.at("other")).unwrap();
    fs::write(tmp.at("other/a"), "also").unwrap();
    for names in [&["source", "source/a"][..], &["home"], &["drive"], &["source/a", "other/a"], &[]] {
        assert!(tmp.choose(&db, names, true, 100).is_err());
    }
    assert!(tmp.choose(&db, &["source"], true, 2).is_err());
    assert!(prepare_on(&db, &[tmp.at("source")], &tmp.at("drive"), true, &tmp.at("home"), 100, &Volume::default(), same_device).is_err());
    assert!(!tmp.at("drive").join(ROOT).exists());
    for kind in ["msdos", "vfat", "FAT32"] {
        assert!(fits(kind, 1 << 32).is_err());
        assert!(fits(kind, (1 << 32) - 1).is_ok());
    }
    assert!(fits("exfat", 1 << 32).is_ok());
}

#[test]
fn one_bad_file_stops_the_entire_move() {
    for flip_copy in [true, false] {
        let tmp = Temp::new();
        let db = tmp.db();
        fs::write(tmp.at("source/b"), "xyz").unwrap();
        let id = tmp.plan(&db, false);
        let result = run(&db, id, &RUN, &mut |_, _| {}, &mut never, &mut |step, path| {
            if step == "copied" && path.ends_with("b.partial") {
                if flip_copy {
                    fs::write(path, "xyZ").unwrap();
                } else {
                    fs::write(tmp.at("source/b"), "changed").unwrap();
                }
            }
        });
        assert!(result.is_err());
        assert_eq!(db.query_row("SELECT count(*) FROM archive_files WHERE state='failed'", [], |r| r.get::<_, i64>(0)).unwrap(), 1);
        assert!(tmp.at("source/a").exists() && tmp.at("source/b").exists());
    }
}

#[test]
fn recover_at_each_boundary_with_a_fresh_connection() {
    for step in ["created", "copied", "linked", "published", "verified", "manifest", "moving", "trashed", "moved"] {
        for undo in [false, true] {
            let tmp = Temp::new();
            let db = tmp.db();
            let id = tmp.plan(&db, false);
            let copy = job(&db, id).unwrap().folder.join("source/a");
            let mut trash = |p: &Path| fs::rename(p, tmp.at("bin")).map_err(|e| e.to_string());
            let stopped = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                run(&db, id, &RUN, &mut |_, _| {}, &mut trash, &mut |at, _| {
                    if at == step {
                        panic!("Power lost at {step}")
                    }
                })
            }));
            assert!(stopped.is_err(), "{step}");
            drop(db);
            let db = tmp.db();
            let moved = tmp.at("bin").exists();
            if undo {
                roll_back(&db, id, &mut bin).unwrap();
                roll_back(&db, id, &mut bin).unwrap();
                assert_eq!(copy.exists(), moved, "{step}");
                assert!(!copy.with_file_name("a.partial").exists());
            } else {
                resume(&db, id, &RUN, &mut |_, _| {}, &mut trash).unwrap();
                resume(&db, id, &RUN, &mut |_, _| {}, &mut never).unwrap();
                assert!(tmp.at("bin").exists());
            }
            let surviving = if tmp.at("source/a").exists() { tmp.at("source/a") } else { copy };
            assert_eq!(fs::read(surviving).unwrap(), b"abc", "{step}");
        }
    }
}

#[test]
fn existing_names_are_never_replaced() {
    let tmp = Temp::new();
    let db = tmp.db();
    let first = tmp.plan(&db, true);
    let second = tmp.plan(&db, true);
    assert_ne!(job(&db, first).unwrap().folder, job(&db, second).unwrap().folder);
    for (id, name) in [(first, "source/a"), (second, "source/a.partial")] {
        let other = job(&db, id).unwrap().folder.join(name);
        fs::create_dir_all(other.parent().unwrap()).unwrap();
        fs::write(&other, "mine").unwrap();
        assert!(resume(&db, id, &RUN, &mut |_, _| {}, &mut never).is_err());
        roll_back(&db, id, &mut bin).unwrap();
        assert_eq!(fs::read(other).unwrap(), b"mine");
    }
}

#[test]
fn manifest_and_offline_catalog_keep_literal_names() {
    let tmp = Temp::new();
    let db = tmp.db();
    let name = if cfg!(windows) { "100%_done" } else { "100%_done\"\n\\" };
    let original = tmp.at("source").join(name);
    fs::write(&original, "xyz").unwrap();
    let id = tmp.plan(&db, true);
    resume(&db, id, &RUN, &mut |_, _| {}, &mut never).unwrap();
    let folder = job(&db, id).unwrap().folder;
    assert_eq!(metadata(&folder.join("source")).unwrap().modified().unwrap(), metadata(&tmp.at("source")).unwrap().modified().unwrap());
    let json = fs::read_to_string(folder.join("manifest.json")).unwrap();
    let hash: String = db
        .query_row(
            "SELECT json_extract(value,'$.sha256') FROM json_each(?1,'$.files')
        WHERE json_extract(value,'$.original')=?2",
            params![json, original.to_str()],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(hash, format!("{:x}", Sha256::digest(b"xyz")));
    assert_eq!(fs::metadata(folder.join("source").join(name)).unwrap().modified().unwrap(), fs::metadata(&original).unwrap().modified().unwrap());
    let before = search(&db, "%_").unwrap();
    assert_eq!(before.len(), 1);
    assert!(before[0].connected);
    fs::rename(tmp.at("drive"), tmp.at("new label")).unwrap();
    let offline = search(&db, "%_").unwrap();
    assert!(!offline[0].connected);
    assert_eq!(offline[0].original, original);
    reconnect(&db, &tmp.at("new label")).unwrap();
    let after = search(&db, "%_").unwrap();
    assert!(after[0].connected);
    assert_eq!(before[0].drive_id, after[0].drive_id);
    assert_eq!(after[0].drive_label, "new label");
}

#[test]
fn cancel_mid_chunk_and_retry_without_moving_the_new_neighbor() {
    let tmp = Temp::new();
    let db = tmp.db();
    fs::write(tmp.at("source/a"), vec![42; 300_000]).unwrap();
    let id = tmp.plan(&db, false);
    let cancel = AtomicBool::new(false);
    let mut progress = |bytes: Option<u64>, path: &Path| {
        assert!(bytes.is_some_and(|n| n > 0 && n < 300_000));
        assert_eq!(path, tmp.at("source/a"));
        cancel.store(true, Ordering::Relaxed);
    };
    assert!(resume(&db, id, &cancel, &mut progress, &mut never).is_err());
    assert!(tmp.at("source/a").exists());
    fs::write(tmp.at("source/new"), b"new").unwrap();
    let mut steps = Vec::new();
    let report = resume(&db, id, &RUN, &mut |bytes, _| steps.push(bytes.is_some()), &mut |p| {
        assert_eq!(p, tmp.at("source/a"));
        fs::rename(p, tmp.at("bin")).map_err(|e| e.to_string())
    })
    .unwrap();
    steps.dedup();
    assert_eq!(steps, [true, false], "copying is reported first, then checking");
    assert_eq!(fs::read(report.folder.join("source/a")).unwrap(), vec![42; 300_000]);
    assert!(tmp.at("source/new").exists());
}

#[test]
fn changed_original_or_copy_blocks_the_whole_job_at_the_last_check() {
    for source in [true, false] {
        let tmp = Temp::new();
        let db = tmp.db();
        fs::write(tmp.at("b"), "two").unwrap();
        let id = tmp.choose(&db, &["source/a", "b"], false, 100).unwrap();
        let folder = job(&db, id).unwrap().folder;
        let result = run(&db, id, &RUN, &mut |_, _| {}, &mut never, &mut |at, _| {
            if at == "manifest" {
                if source {
                    fs::write(tmp.at("b"), "longer").unwrap();
                } else {
                    fs::remove_file(folder.join("b")).unwrap();
                }
            }
        });
        assert!(result.is_err());
        assert!(tmp.at("source/a").exists());
        if source {
            assert!(roll_back(&db, id, &mut bin).is_err());
            assert_eq!(fs::read(folder.join("b")).unwrap(), b"two");
        }
    }
}

#[test]
fn rollback_preserves_replacements_and_same_size_edits() {
    for change_original in [true, false] {
        let tmp = Temp::new();
        let db = tmp.db();
        let id = tmp.plan(&db, true);
        let folder = resume(&db, id, &RUN, &mut |_, _| {}, &mut never).unwrap().folder;
        let copy = folder.join("source/a");
        if change_original {
            let original = tmp.at("source/a");
            let time = metadata(&original).unwrap().modified().unwrap();
            fs::write(&original, "xyz").unwrap();
            File::options().write(true).open(&original).unwrap().set_modified(time).unwrap();
        } else {
            fs::rename(&copy, tmp.at("moved")).unwrap();
            fs::write(&copy, "abc").unwrap();
        }
        assert!(roll_back(&db, id, &mut bin).is_err());
        assert_eq!(fs::read(copy).unwrap(), b"abc");
    }
}

#[cfg(unix)]
#[test]
fn dangling_links_stay_links_and_pipes_prevent_a_folder_move() {
    use std::os::unix::fs::symlink;
    let tmp = Temp::new();
    let db = tmp.db();
    let link = tmp.at("source/link");
    symlink("../missing", &link).unwrap();
    let pipe = tmp.at("source/pipe");
    assert!(std::process::Command::new("mkfifo").arg(&pipe).status().unwrap().success());
    let id = tmp.plan(&db, false);
    let mut moved = Vec::new();
    let report = resume(&db, id, &RUN, &mut |_, _| {}, &mut |p| {
        moved.push(p.to_owned());
        Ok(())
    })
    .unwrap();
    assert_eq!(moved, vec![tmp.at("source/a"), link.clone()]);
    assert_eq!(report.skipped, vec![pipe]);
    let copy = report.folder.join("source/link");
    assert_eq!(fs::read_link(&copy).unwrap(), Path::new("../missing"));
    assert!(!report.folder.join("missing").exists());
    assert_eq!(metadata(&copy).unwrap().modified().unwrap(), metadata(&link).unwrap().modified().unwrap());
}

#[test]
fn another_drive_at_the_old_path_cannot_resume_or_undo() {
    let tmp = Temp::new();
    let db = tmp.db();
    let id = tmp.plan(&db, false);
    let j = job(&db, id).unwrap();
    let lock = lock(&j).unwrap();
    assert!(resume(&db, id, &RUN, &mut |_, _| {}, &mut never).is_err());
    assert!(roll_back(&db, id, &mut bin).is_err());
    drop(lock);
    fs::write(tmp.at("drive").join(ROOT).join(".drive-id"), "00000000000000000000000000000000").unwrap();
    assert!(resume(&db, id, &RUN, &mut |_, _| {}, &mut never).is_err());
    assert!(roll_back(&db, id, &mut bin).is_err());
    assert!(tmp.at("source/a").exists());
}

#[test]
fn trash_failure_can_be_retried_without_repeating_a_completed_move() {
    let tmp = Temp::new();
    let db = tmp.db();
    fs::write(tmp.at("source.txt"), "separate").unwrap();
    let id = tmp.choose(&db, &["source", "source.txt"], false, 100).unwrap();
    let mut calls = Vec::new();
    let result = resume(&db, id, &RUN, &mut |_, _| {}, &mut |path| {
        calls.push(path.to_owned());
        if path.ends_with("source.txt") {
            return Err("Trash is unavailable.".into());
        }
        fs::rename(path, tmp.at("bin")).map_err(|e| e.to_string())
    });
    assert!(result.is_err());
    assert_eq!(calls, vec![tmp.at("source"), tmp.at("source.txt")]);
    let moved = moved_originals(&db, id).unwrap();
    assert!(!moved.is_empty() && moved.iter().all(|p| p.starts_with(tmp.at("source")) && !p.exists()));
    resume(&db, id, &RUN, &mut |_, _| {}, &mut |p| {
        assert_eq!(p, tmp.at("source.txt"));
        fs::rename(p, tmp.at("bin2")).map_err(|e| e.to_string())
    })
    .unwrap();
    assert!(tmp.at("bin/a").exists() && tmp.at("bin2").exists());
}

#[test]
fn restored_timestamps_cannot_hide_a_change_before_trash() {
    for source in [true, false] {
        let tmp = Temp::new();
        let db = tmp.db();
        fs::write(tmp.at("z"), "xyz").unwrap();
        let id = tmp.choose(&db, &["source/a", "z"], false, 100).unwrap();
        let result = run(&db, id, &RUN, &mut |_, _| {}, &mut never, &mut |step, folder| {
            if step == "manifest" {
                let file = if source { tmp.at("z") } else { folder.join("z") };
                let time = metadata(&file).unwrap().modified().unwrap();
                fs::write(&file, "bad").unwrap();
                File::options().write(true).open(file).unwrap().set_modified(time).unwrap();
            }
        });
        assert!(result.is_err());
        assert!(tmp.at("source/a").exists() && tmp.at("z").exists());
    }
}

#[test]
fn a_late_copy_edit_blocks_the_group() {
    let tmp = Temp::new();
    let db = tmp.db();
    let id = tmp.plan(&db, false);
    let copy = job(&db, id).unwrap().folder.join("source/a");
    assert!(
        run(&db, id, &RUN, &mut |_, _| {}, &mut never, &mut |step, _| {
            if step == "moving" {
                fs::write(&copy, "bad").unwrap();
                File::options().write(true).open(&copy).unwrap().set_modified(UNIX_EPOCH).unwrap();
            }
        })
        .is_err()
    );
}

#[test]
fn a_previous_partial_is_never_deleted_by_inode() {
    for undo in [true, false] {
        let tmp = Temp::new();
        let db = tmp.db();
        let id = tmp.plan(&db, true);
        let cancel = AtomicBool::new(false);
        let mut staged = PathBuf::new();
        assert!(
            run(&db, id, &cancel, &mut |_, _| {}, &mut never, &mut |step, path| {
                if step == "created" {
                    staged = path.to_owned();
                    cancel.store(true, Ordering::Relaxed);
                }
            })
            .is_err()
        );
        fs::write(&staged, "mine").unwrap();
        let leftovers = if undo { roll_back(&db, id, &mut bin).unwrap() } else { resume(&db, id, &RUN, &mut |_, _| {}, &mut never).unwrap().leftovers };
        assert!(leftovers.contains(&staged));
        assert_eq!(fs::read(staged).unwrap(), b"mine");
    }
}

#[test]
fn reconnect_respects_the_local_job_lock() {
    let tmp = Temp::new();
    let db = tmp.db();
    let id = tmp.plan(&db, true);
    let j = job(&db, id).unwrap();
    let _guard = lock(&j).unwrap();
    fs::rename(tmp.at("drive"), tmp.at("new")).unwrap();
    assert!(reconnect(&tmp.db(), &tmp.at("new")).is_err());
    assert!(j.lock_path.is_file() && !tmp.at("new").join(ROOT).join(j.folder.file_name().unwrap()).join(".archive-lock").exists());
}

#[test]
fn incomplete_packages_and_their_subfolders_stay_together() {
    let tmp = Temp::new();
    let db = tmp.db();
    fs::create_dir_all(tmp.at("source/Mix.BAND/Media")).unwrap();
    fs::write(tmp.at("source/Mix.BAND/Media/take"), "song").unwrap();
    let id = tmp.plan(&db, false);
    fs::write(tmp.at("source/Mix.BAND/new"), "new").unwrap();
    resume(&db, id, &RUN, &mut |_, _| {}, &mut |path| {
        assert_eq!(path, tmp.at("source/a"));
        Ok(())
    })
    .unwrap();
    assert!(tmp.choose(&db, &["source/Mix.BAND/Media"], false, 100).is_err());
}

#[cfg(unix)]
#[test]
fn file_mode_survives_the_copy() {
    use std::os::unix::fs::PermissionsExt;
    let tmp = Temp::new();
    let db = tmp.db();
    fs::set_permissions(tmp.at("source/a"), fs::Permissions::from_mode(0o751)).unwrap();
    let report = resume(&db, tmp.plan(&db, true), &RUN, &mut |_, _| {}, &mut never).unwrap();
    assert_eq!(metadata(&report.folder.join("source/a")).unwrap().permissions().mode() & 0o777, 0o751);
}

#[test]
fn canonically_equivalent_names_clash() {
    let tmp = Temp::new();
    let db = tmp.db();
    fs::write(tmp.at("source/Café"), "one").unwrap();
    fs::write(tmp.at("CAFE\u{301}"), "two").unwrap();
    assert!(tmp.choose(&db, &["source/Café", "CAFE\u{301}"], true, 100).is_err());
}

#[test]
fn preview_reads_only_and_warns_for_the_destination() {
    let tmp = Temp::new();
    for format in ["msdos", "exfat", "smbfs"] {
        let volume = Volume { uuid: None, format: format.into() };
        let (_, mut files, summary) = plan_on(&[tmp.at("source")], &tmp.at("drive"), &tmp.at("home"), 2, &volume, |_, _| Ok(false)).unwrap();
        assert_eq!((summary.files, summary.bytes, summary.free), (1, 3, 2));
        assert!(summary.skipped.is_empty());
        assert!(summary.warnings.iter().any(|s| s == "tags and permissions are not kept"));
        #[cfg(target_os = "linux")]
        assert!(summary.warnings.iter().any(|s| s == "extended attributes are not kept"));
        files[1].bytes = 1 << 32;
        let unknown = preview(&files, &Volume::default(), u64::MAX).unwrap();
        assert!(unknown.warnings.iter().any(|s| s.contains("4 GiB")));
    }
    assert_eq!(fs::read_dir(tmp.at("drive")).unwrap().count(), 0);
}

#[test]
fn the_trash_is_not_a_destination() {
    let tmp = Temp::new();
    let trash = tmp.at(if cfg!(windows) { "drive/$Recycle.Bin" } else { "home/.Trash" });
    fs::create_dir_all(&trash).unwrap();
    let volume = Volume::default();
    let refused = plan_on(&[tmp.at("source")], &trash, &tmp.at("home"), 100, &volume, |_, _| Ok(false));
    assert!(refused.is_err_and(|e| e.contains("Trash")));
}

#[test]
fn plans_twenty_thousand_roots_in_under_two_seconds() {
    let mut roots: Vec<_> = (0..20_000).rev().map(|i| PathBuf::from(format!("source/file-{i}"))).collect();
    let files: Vec<_> = roots
        .iter()
        .map(|path| Entry {
            path: path.clone(),
            original: path.clone(),
            kind: "file".into(),
            bytes: 5,
            mtime: 0,
            source_id: 1,
            state: "waiting".into(),
            copy_id: None,
            copy_mtime: None,
            sha256: None,
        })
        .collect();
    let start = std::time::Instant::now();
    separate(&mut roots).unwrap();
    let summary = preview(&files, &Volume::default(), 100_000).unwrap();
    assert_eq!((summary.files, summary.bytes), (20_000, 100_000));
    assert!(start.elapsed() < std::time::Duration::from_secs(2), "{:?}", start.elapsed());
    roots.push(PathBuf::from("source"));
    assert!(separate(&mut roots).is_err());
}

fn formatted(tmp: &Temp, db: &Connection, format: &str) -> i64 {
    let volume = Volume { format: format.into(), uuid: None };
    prepare_on(db, &[tmp.at("source")], &tmp.at("drive"), false, &tmp.at("home"), 100, &volume, |_, _| Ok(false)).unwrap()
}

#[test]
fn failed_flushes_and_network_drives_leave_a_searchable_copy() {
    for format in ["apfs", "smbfs", "cifs", "webdav", "sshfs", "nfs"] {
        let tmp = Temp::new();
        let db = tmp.db();
        let id = formatted(&tmp, &db, format);
        let report =
            run_with(&db, id, &RUN, &mut |_, _| {}, &mut never, &mut |_, _| {}, Publish::Exclusive, |_| Err(ErrorKind::Other.into())).unwrap();
        assert!(report.originals_kept.is_some());
        assert_eq!(fs::read(report.folder.join("source/a")).unwrap(), b"abc");
        assert_eq!(search(&db, "source").unwrap().len(), 1);
        assert_eq!(resume(&db, id, &RUN, &mut |_, _| {}, &mut never).unwrap().originals_kept, report.originals_kept);
    }
}

#[test]
fn local_fat_needs_only_file_sync_and_no_saved_inodes() {
    for format in ["vfat", "exFAT"] {
        let tmp = Temp::new();
        let db = tmp.db();
        let id = formatted(&tmp, &db, format);
        let mut moved = false;
        let report = run_with(
            &db,
            id,
            &RUN,
            &mut |_, _| {},
            &mut |p| {
                assert_eq!(p, tmp.at("source"));
                moved = true;
                Ok(())
            },
            &mut |step, _| assert_ne!(step, "linked"),
            Publish::Link,
            |_| Err(ErrorKind::Unsupported.into()),
        )
        .unwrap();
        assert!(report.originals_kept.is_none() && moved);
        assert!(entries(&db, id).unwrap().iter().all(|f| f.copy_id.is_none()));
    }
}

#[test]
fn exclusive_publication_fails_closed_across_crashes() {
    for step in ["created", "copied", "reserving", "opened", "reserved", "filled", "attributes", "synced", "published", "cleaned", "verified"] {
        for undo in [true, false] {
            let tmp = Temp::new();
            let db = tmp.db();
            let id = formatted(&tmp, &db, "exfat");
            let copy = job(&db, id).unwrap().folder.join("source/a");
            let stopped = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                run_with(
                    &db,
                    id,
                    &RUN,
                    &mut |_, _| {},
                    &mut never,
                    &mut |at, _| {
                        if at == step {
                            panic!("Power lost at {step}");
                        }
                    },
                    Publish::Exclusive,
                    sync_dir,
                )
            }));
            assert!(stopped.is_err(), "{step}");
            drop(db);
            let db = tmp.db();
            if matches!(step, "opened" | "reserved") {
                // There is no safe way to claim an old empty file.
                assert!(resume(&db, id, &RUN, &mut |_, _| {}, &mut never).is_err());
                assert_eq!(roll_back(&db, id, &mut bin).is_err(), step == "reserved");
                assert_eq!(fs::read(&copy).unwrap(), b"");
            } else if undo {
                roll_back(&db, id, &mut bin).unwrap();
                assert!(!copy.exists(), "{step}");
            } else {
                let report = resume(&db, id, &RUN, &mut |_, _| {}, &mut |p| fs::rename(p, tmp.at("bin")).map_err(|e| e.to_string())).unwrap();
                assert_eq!(fs::read(&copy).unwrap(), b"abc");
                assert!(tmp.at("bin/a").exists());
                if step == "copied" {
                    assert!(!report.leftovers.is_empty());
                }
            }
            if undo || matches!(step, "opened" | "reserved") {
                assert!(tmp.at("source/a").exists());
            }
        }
    }
}

#[test]
fn exclusive_publish_never_overwrites_a_competing_writer() {
    for step in ["reserving", "reserved", "published"] {
        let tmp = Temp::new();
        let db = tmp.db();
        let id = formatted(&tmp, &db, "exfat");
        let copy = job(&db, id).unwrap().folder.join("source/a");
        assert!(
            run(&db, id, &RUN, &mut |_, _| {}, &mut never, &mut |at, path| {
                if at == step {
                    fs::write(path, "xyz").unwrap();
                }
            })
            .is_err()
        );
        let _ = roll_back(&db, id, &mut bin);
        assert_eq!(fs::read(copy).unwrap(), b"xyz");
    }
}

#[test]
fn a_package_is_listed_again_at_handover() {
    let tmp = Temp::new();
    let db = tmp.db();
    fs::rename(tmp.at("source"), tmp.at("Library.photoslibrary")).unwrap();
    let id = tmp.choose(&db, &["Library.photoslibrary"], false, 100).unwrap();
    assert!(
        run(&db, id, &RUN, &mut |_, _| {}, &mut never, &mut |step, path| {
            if step == "moving" {
                fs::write(path.join("new"), "unsaved").unwrap();
            }
        })
        .is_err()
    );
    assert!(tmp.at("Library.photoslibrary/a").is_file());
}

#[cfg(target_os = "macos")]
#[test]
fn a_mac_copy_keeps_tags_and_the_resource_fork() {
    let tmp = Temp::new();
    let db = tmp.db();
    let source = tmp.at("source/a");
    let tag = "com.example.archive";
    let xattr = |args: &[&str], path: &Path| {
        let output = std::process::Command::new("/usr/bin/xattr").args(args).arg(path).output().unwrap();
        assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
        output.stdout
    };
    xattr(&["-w", tag, "blue"], &source);
    fs::write(source.join("..namedfork/rsrc"), b"resource").unwrap();
    let copy = resume(&db, tmp.plan(&db, true), &RUN, &mut |_, _| {}, &mut never).unwrap().folder.join("source/a");
    assert_eq!(xattr(&["-p", tag], &copy), b"blue\n");
    assert_eq!(fs::read(copy.join("..namedfork/rsrc")).unwrap(), b"resource");
}

#[test]
fn a_matching_digest_alone_does_not_claim_an_unpublished_name() {
    let tmp = Temp::new();
    let db = tmp.db();
    let id = formatted(&tmp, &db, "exfat");
    let copy = job(&db, id).unwrap().folder.join("source/a");
    assert!(
        run(&db, id, &RUN, &mut |_, _| {}, &mut never, &mut |step, path| {
            if step == "reserving" {
                fs::write(path, "abc").unwrap();
            }
        })
        .is_err()
    );
    let _ = roll_back(&db, id, &mut bin);
    assert_eq!(fs::read(copy).unwrap(), b"abc");
}

#[test]
fn a_retry_cannot_replace_the_recorded_digest() {
    let tmp = Temp::new();
    let db = tmp.db();
    let id = tmp.plan(&db, false);
    let cancel = AtomicBool::new(false);
    assert!(
        run(&db, id, &cancel, &mut |_, _| {}, &mut never, &mut |step, _| {
            if step == "copied" {
                cancel.store(true, Ordering::Relaxed);
            }
        })
        .is_err()
    );
    let source = tmp.at("source/a");
    let time = metadata(&source).unwrap().modified().unwrap();
    fs::write(&source, "xyz").unwrap();
    File::options().write(true).open(source).unwrap().set_modified(time).unwrap();
    assert!(resume(&db, id, &RUN, &mut |_, _| {}, &mut never).is_err());
}

#[test]
fn a_late_edit_with_the_old_time_keeps_the_original() {
    for fat in [true, false] {
        let tmp = Temp::new();
        let db = tmp.db();
        let id = if fat { formatted(&tmp, &db, "exfat") } else { tmp.plan(&db, false) };
        let copy = job(&db, id).unwrap().folder.join("source/a");
        assert!(
            run(&db, id, &RUN, &mut |_, _| {}, &mut never, &mut |step, _| {
                if step == "moving" {
                    let time = metadata(&copy).unwrap().modified().unwrap();
                    fs::write(&copy, "bad").unwrap();
                    File::options().write(true).open(&copy).unwrap().set_modified(time).unwrap();
                }
            })
            .is_err()
        );
    }
}

#[test]
fn a_complete_package_moves_together_even_when_its_parent_cannot() {
    let tmp = Temp::new();
    let db = tmp.db();
    fs::create_dir_all(tmp.at("source/Project.logicx/Audio")).unwrap();
    fs::rename(tmp.at("source/a"), tmp.at("source/Project.logicx/Audio/take")).unwrap();
    let id = tmp.plan(&db, false);
    fs::write(tmp.at("source/new"), "new").unwrap();
    let mut moved = Vec::new();
    resume(&db, id, &RUN, &mut |_, _| {}, &mut |p| {
        moved.push(p.to_owned());
        Ok(())
    })
    .unwrap();
    assert_eq!(moved, vec![tmp.at("source/Project.logicx")]);
}

#[test]
fn undo_only_sends_copies_to_the_trash() {
    let tmp = Temp::new();
    let db = tmp.db();
    let id = tmp.plan(&db, true);
    let copy = resume(&db, id, &RUN, &mut |_, _| {}, &mut never).unwrap().folder.join("source/a");
    assert!(roll_back(&db, id, &mut |_| Err("The trash is not available.".into())).is_err());
    assert_eq!(fs::read(&copy).unwrap(), b"abc");
    let mut sent = Vec::new();
    roll_back(&db, id, &mut |p| {
        sent.push(p.to_owned());
        bin(p)
    })
    .unwrap();
    assert!(sent.contains(&copy) && !copy.exists());
}

#[cfg(target_os = "macos")]
#[test]
fn a_file_with_a_resource_fork_stays_when_the_drive_cannot_hold_it() {
    let tmp = Temp::new();
    let db = tmp.db();
    let source = tmp.at("source/a");
    fs::write(source.join("..namedfork/rsrc"), b"resource").unwrap();
    let id = formatted(&tmp, &db, "ExFAT");
    let mut moved = Vec::new();
    let report = resume(&db, id, &RUN, &mut |_, _| {}, &mut |p| {
        moved.push(p.to_owned());
        Ok(())
    })
    .unwrap();
    assert!(!report.folder.join("source/a").exists());
    assert!(!moved.iter().any(|p| source.starts_with(p)), "{moved:?}");
}
