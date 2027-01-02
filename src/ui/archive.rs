//! Review the copy before anything is written to the other disk.

use super::{message, note, panel, scroll};
use crate::actions::BIN;
use crate::icons;
use crate::state::State;
use crate::state::review::archive::{Archive, Finished, Pick, Picker, Section, Work};
use crate::theme::{accent, danger, heading, size, theme};
use crate::widgets::{button, card, icon_button, quiet, reveal_icon, segmented, squeezed, tilde};
use rune::tok::{radius, type_};
use rune::{El, col, el, icon, row, text, text_input};
use std::borrow::Cow;
use std::path::Path;
use std::sync::atomic::Ordering;

const SHOW: &str = if cfg!(target_os = "macos") { "Show in Finder" } else if cfg!(windows) { "Show in Explorer" } else { "Show in Files" };

fn title(words: impl Into<String>) -> El {
    text(words.into()).font(heading(18.0)).color(theme().text)
}

fn line(words: String) -> El {
    squeezed(words.clone(), 22).font(type_::LABEL).color(theme().text).help(words).grow(1.0).min_w(0.0)
}

fn path_line(path: &Path) -> El {
    line(path.display().to_string())
}

fn primary(key: &str, label: &str, action: impl Fn(&mut State) + 'static) -> El {
    button(key, label, accent(), accent(), action)
}

fn pick(key: &str, label: &str, purpose: Pick) -> El {
    quiet(key, label, move |s| s.browse_archive(s.home.clone(), purpose, false))
}

pub(super) fn page(s: &State) -> El {
    let a = &s.review.archive;
    match a.work() {
        Some(Work::Copy) => return copying(a),
        Some(Work::Undo) => return message("Moving archive copies to the drive’s Trash…"),
        Some(Work::Reconnect) => return message("Looking for the archive on this drive…"),
        Some(Work::Browse) => return panel("archive-reading").child(note("Reading the folder…"))
            .child(row().child(quiet("archive-close", "Cancel", |s| s.archive_section(s.review.archive.section)))),
        _ => {}
    }
    if let Some(p) = &a.picker { return chooser(s, p); }
    let tabs = [("archive-new", "New archive"), ("archive-jobs", "Unfinished"), ("archive-search", "Search")];
    let mut area = panel("archive").child(segmented("archive-tabs", 112.0, Some(a.section as usize), &tabs, |s, i| {
        s.archive_section([Section::New, Section::Jobs, Section::Search][i]);
    }));
    if let Some(error) = &a.error {
        area = area.child(row().key("archive-error").w_full().gap(10.0).center_y()
            .child(line(error.clone()).color(danger()))
            .child(quiet("archive-retry", "Try again", |s| s.archive_section(s.review.archive.section))));
    }
    if let Some(done) = &a.finished { return area.child(finished(done)); }
    if a.work() == Some(Work::Load) { return area.child(note("Reading unfinished archives…")); }
    area.child(match a.section {
        Section::New => selection(a),
        Section::Jobs => jobs(a),
        Section::Search => search(a),
    })
}

fn chooser(s: &State, p: &Picker) -> El {
    let c = &p.folder;
    let dir = c.dir.clone();
    let purpose = p.purpose;
    let hidden = c.hidden;
    let (heading, choose) = match purpose {
        Pick::Source => ("Choose a file or folder", "Add this folder"),
        Pick::Destination => ("Choose a folder on another disk", "Use this folder"),
        Pick::Reconnect => ("Choose the folder that contains Disk Timeline Archive", "Connect"),
    };
    let mut places = row().w_full().gap(8.0).center_y();
    if let Some(up) = dir.parent().map(Path::to_owned) {
        places = places.child(quiet("archive-up", "‹ Up", move |s| s.browse_archive(up.clone(), purpose, hidden)));
    }
    places = places.child(quiet("archive-home", "Home", move |s| s.browse_archive(s.home.clone(), purpose, hidden)));
    let here = dir.clone();
    places = places.child(el().grow(1.0)).child(quiet("archive-hidden", if hidden { "Hide hidden items" } else { "Show hidden items" },
        move |s| s.browse_archive(here.clone(), purpose, !hidden)));
    let list = match &c.folders {
        Err(e) => scroll("archive-unavailable", message(e)),
        Ok(folders) => {
            let count = p.disks.len() + folders.len() + p.files.len();
            let rows = col().key("archive-choices").w_full().virtual_rows(count, 36.0,
                |_: &State, i| Cow::Owned(format!("choice-{i}")), choice);
            let mut list = scroll("archive-folders", rows);
            if folders.is_empty() && p.files.is_empty() { list = list.child(note("No items to choose here.")); }
            list
        }
    };
    panel("archive-chooser").child(title(heading))
        .child(row().w_full().child(line(tilde(&dir, &s.home))))
        .child(places).child(list)
        .child(row().w_full().gap(8.0).justify_end()
            .child(quiet("archive-close", "Cancel", |s| s.archive_section(s.review.archive.section)))
            .child(primary("archive-choose", choose, move |s| s.choose_archive(dir.clone(), purpose)).disabled(c.folders.is_err())))
}

fn choice(s: &State, index: usize) -> El {
    let Some(p) = &s.review.archive.picker else { return el() };
    let c = &p.folder;
    let Ok(folders) = &c.folders else { return el() };
    let (name, path, folder) = if let Some(disk) = p.disks.get(index) {
        let name = match disk.file_name() {
            Some(name) => name.to_string_lossy().into_owned(),
            None if cfg!(windows) => disk.display().to_string(),
            None => "Whole disk".into(),
        };
        (name, disk.clone(), true)
    } else {
        let i = index - p.disks.len();
        let name = folders.get(i).unwrap_or_else(|| &p.files[i - folders.len()]);
        (name.clone(), c.dir.join(name), i < folders.len())
    };
    let purpose = p.purpose;
    let hidden = c.hidden;
    let glyph = if folder { &icons::FOLDER } else { &icons::FILE };
    let mut item = row().w_full().h(36.0).px(10.0).gap(8.0).center_y()
        .child(icon(glyph, 14.0).color(theme().text_secondary)).child(line(name.clone()));
    if folder {
        let next = path.clone();
        item = item.child(quiet(&format!("archive-open-{name}"), "Open", move |s| s.browse_archive(next.clone(), purpose, hidden)));
    }
    if purpose == Pick::Source && index >= p.disks.len() {
        item = item.child(quiet(&format!("archive-add-{name}"), "Add", move |s| s.choose_archive(path.clone(), purpose)));
    }
    item
}

fn selection(a: &Archive) -> El {
    let mut header = card().key("archive-selection").padding(14.0).gap(10.0)
        .child(row().w_full().gap(10.0).center_y().justify_between()
            .child(title("Copy files to another disk"))
            .child(pick("archive-add", "Add files or folders…", Pick::Source)));
    let destination = a.destination.as_deref().map_or_else(|| note("Choose a drive or folder on another disk."), path_line);
    header = header.child(row().w_full().gap(10.0).center_y().justify_between()
        .child(destination).child(pick("archive-destination", "Choose destination…", Pick::Destination)));
    let mut area = panel("archive-selection-panel").child(header);
    let mut count = a.sources.len();
    if let Some(p) = &a.preview {
        let noun = if p.files == 1 { "file" } else { "files" };
        let free = format!("Free on the drive before {} · after {}", size(p.free), size(p.free.saturating_sub(p.bytes)));
        area = area.child(row().key("archive-summary").w_full().center_y().justify_between()
            .child(title(format!("{} {noun} · {}", p.files, size(p.bytes)))).child(note(free)));
        if p.bytes > p.free { area = area.child(note("There is not enough free space on the archive drive.").color(danger())); }
        count += p.warnings.len() + p.skipped.len();
    } else if a.busy() {
        area = area.child(note("Checking files and free space…"));
    }
    if count == 0 {
        area = area.child(col().grow(1.0).child(note("No files or folders selected.")));
    } else {
        area = area.child(scroll("archive-selection-scroll", col().key("archive-items").w_full().virtual_rows(count, 34.0,
            |_: &State, i| Cow::Owned(format!("archive-item-{i}")), selected)));
    }
    let mut footer = row().key("archive-footer").w_full().center_y().justify_between()
        .child(segmented("archive-originals", 154.0, Some(usize::from(a.trash_originals)),
            &[("archive-keep", "Keep the originals"), ("archive-trash", "Move to Trash")],
            |s, i| s.review.archive.trash_originals = i == 1));
    if a.preview.as_ref().is_some_and(|p| p.bytes <= p.free) {
        footer = footer.child(primary("archive-start", "Start archive", |s| s.run_archive(None)));
    }
    area = area.child(footer);
    if a.trash_originals {
        area = area.child(note("Each copy is checked, then the original goes to the Trash. Space comes back when you empty the Trash.").wrap());
    }
    area
}

fn selected(s: &State, i: usize) -> El {
    let a = &s.review.archive;
    let item = row().w_full().h(34.0).gap(8.0).center_y();
    if let Some(path) = a.sources.get(i) {
        return item.child(path_line(path)).child(icon_button(&format!("archive-remove-{i}"), "Remove from selection", &icons::CLOSE, move |s| {
            s.review.archive.sources.remove(i);
            s.check_archive();
        }));
    }
    let Some(p) = &a.preview else { return el() };
    let i = i - a.sources.len();
    if let Some(warning) = p.warnings.get(i) { return item.child(line(warning.clone()).color(theme().text_secondary)); }
    item.child(note("Skipped")).child(path_line(&p.skipped[i - p.warnings.len()]))
}

fn copying(a: &Archive) -> El {
    let stopping = a.cancel.load(Ordering::Relaxed);
    let mut card = card().key("archive-progress").padding(16.0).gap(12.0);
    if let Some((bytes, path)) = &a.current {
        let doing = bytes.map_or_else(|| "Checking the copies before moving the originals…".into(), |n| format!("{} copied", size(n)));
        card = card.child(title(doing)).child(row().w_full().child(path_line(path)));
    } else {
        card = card.child(title("Preparing the archive…"));
    }
    card.child(row().child(if stopping { note("Cancelling…") } else { quiet("archive-cancel", "Cancel", |s| s.review.archive.stop()) }))
}

fn jobs(a: &Archive) -> El {
    let mut area = panel("archive-pending").child(row().w_full().justify_between().center_y()
        .child(title("Unfinished archives")).child(pick("archive-reconnect", "Find drive…", Pick::Reconnect)));
    if a.jobs.is_empty() {
        return area.child(note(if a.error.is_some() { "Archive history is unavailable." } else { "No unfinished archives." }));
    }
    if a.confirm.is_some() {
        area = area.child(note("Undo sends checked copies to the drive’s Trash. It does not bring back originals already moved to the Trash.").wrap());
    }
    area.child(scroll("archive-job-scroll", col().key("archive-job-list").w_full().gap(4.0).virtual_rows(a.jobs.len(), 64.0,
        |s: &State, i| Cow::Owned(format!("archive-job-{}", s.review.archive.jobs[i].id)), job)))
}

fn job(s: &State, i: usize) -> El {
    let a = &s.review.archive;
    let j = &a.jobs[i];
    let id = j.id;
    let status = match j.state.as_str() {
        "paused" => "Cancelled",
        "failed" => "Failed",
        "rolling back" => "Undo interrupted",
        _ => "Interrupted",
    };
    let choice = if j.keep { "Keep the originals" } else { "Move checked originals to the Trash" };
    let mut item = row().w_full().h(64.0).px(12.0).gap(10.0).center_y().radius(radius::MD).fill(theme().card)
        .child(col().grow(1.0).min_w(0.0).gap(4.0)
            .child(row().w_full().child(path_line(&j.folder))).child(note(format!("{status} · {choice}"))));
    if a.confirm == Some(id) {
        return item.child(quiet("archive-no", "Cancel", |s| s.review.archive.confirm = None))
            .child(button(&format!("archive-undo-{id}"), "Undo archive", danger(), danger(), move |s| s.undo_archive(id)));
    }
    if j.state != "rolling back" {
        item = item.child(quiet(&format!("archive-continue-{id}"), "Continue", move |s| s.run_archive(Some(id))));
    }
    item.child(quiet(&format!("archive-undo-{id}"), "Undo", move |s| s.undo_archive(id)))
}

fn finished(done: &Finished) -> El {
    let mut area = panel("archive-result");
    let count = match done {
        Finished::Copied(r, keep) => {
            area = area.child(title("Archive complete"))
                .child(row().w_full().center_y().gap(8.0).child(path_line(&r.folder))
                    .child(reveal_icon("archive-show", SHOW, &icons::OPEN, r.folder.clone())));
            if *keep {
                area = area.child(note("The originals were kept as requested."));
            } else if let Some(reason) = &r.originals_kept {
                area = area.child(note(reason.clone()).wrap_anywhere());
            } else {
                area = area.child(note("Checked originals went to the Trash. Skipped items stayed in place."));
            }
            r.skipped.len() + r.leftovers.len()
        }
        Finished::Undone(left, moved) => {
            let words = if moved.is_empty() {
                "Originals were left alone. Copies needed to keep your files safe stayed on the drive.".into()
            } else {
                format!("Some originals had already moved: {}. Undo did not bring them back. Restore them from the {BIN}; their archive copies stayed on the drive.", moved.len())
            };
            area = area.child(title("Undo complete")).child(note(words).wrap());
            moved.len() + left.len()
        }
    };
    area.child(scroll("archive-result-scroll", col().key("archive-results").w_full().virtual_rows(count, 36.0,
        |_: &State, i| Cow::Owned(format!("archive-detail-{i}")), detail)))
        .child(row().child(quiet("archive-done", "Done", |s| s.archive_section(Section::New))))
}

fn detail(s: &State, i: usize) -> El {
    let item = row().w_full().h(36.0).gap(8.0).center_y();
    let path = match &s.review.archive.finished {
        Some(Finished::Copied(r, _)) => {
            if let Some(path) = r.skipped.get(i) { return item.child(note("Skipped")).child(path_line(path)); }
            &r.leftovers[i - r.skipped.len()]
        }
        Some(Finished::Undone(left, moved)) => {
            if let Some(path) = moved.get(i) { return item.child(note("Already moved")).child(path_line(path)); }
            &left[i - moved.len()]
        }
        None => return el(),
    };
    item.child(note("Left on the drive")).child(path_line(path))
        .child(reveal_icon(&format!("archive-left-{i}"), SHOW, &icons::OPEN, path.clone()))
}

fn search(a: &Archive) -> El {
    let t = theme();
    let field = text_input(&a.query, type_::BODY).key("archive-query").single_line().grow(1.0).min_w(0.0)
        .padding(8.0).radius(radius::SM).fill(t.control_track).color(t.text)
        .placeholder("File name or original folder", t.text_secondary).label("Search archives")
        .on_edit(|s: &mut State| &mut s.review.archive.query)
        .on_submit(|s: &mut State, _| s.search_archive());
    let area = panel("archive-search-panel").child(row().w_full().gap(8.0).center_y().child(field)
        .child(quiet("archive-find", "Search", State::search_archive))
        .child(pick("archive-reconnect", "Find drive…", Pick::Reconnect)));
    if a.busy() { return area.child(note("Searching archives…")); }
    if a.found.is_empty() && a.error.is_some() { return area; }
    if a.found.is_empty() {
        return area.child(note(if a.query.text.is_empty() { "No files archived yet." } else { "No archived files match this search." }));
    }
    area.child(scroll("archive-search-scroll", col().key("archive-matches").w_full().gap(4.0).virtual_rows(a.found.len(), 66.0,
        |s: &State, i| {
            let f = &s.review.archive.found[i];
            Cow::Owned(format!("{}-{}", f.drive_id, f.path.display()))
        }, found)))
}

fn found(s: &State, i: usize) -> El {
    let f = &s.review.archive.found[i];
    let name = f.original.file_name().unwrap_or(f.original.as_os_str()).to_string_lossy();
    let mut item = row().w_full().h(66.0).px(12.0).gap(12.0).center_y().radius(radius::MD).fill(theme().card)
        .child(col().grow(1.0).min_w(0.0).gap(4.0)
            .child(row().w_full().child(line(name.into_owned()).font(type_::BODY)))
            .child(row().w_full().child(path_line(&f.original).color(theme().text_secondary))))
        .child(col().w(92.0).gap(4.0).child(note(f.archived.clone())).child(note(size(f.bytes))));
    let status = if f.connected { f.drive_label.clone() } else { format!("Connect {}", f.drive_label) };
    let mut drive = col().w(148.0).gap(4.0).child(row().w_full().child(line(status)));
    if f.connected {
        drive = drive.child(note("Connected"));
        item = item.child(drive).child(reveal_icon(&format!("archive-reveal-{i}"), SHOW, &icons::OPEN, f.path.clone()));
    } else {
        item = item.child(drive).child(el().w(30.0));
    }
    item
}
