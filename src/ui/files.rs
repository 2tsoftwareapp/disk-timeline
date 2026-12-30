//! Lists of single files, of kinds of file and of equal files.

use rune::{El, ScrollSpec, Spring, col, el, icon, row, text};
use rune::tok::{radius, type_};
use std::borrow::Cow;
use std::path::{Path, PathBuf};
use crate::actions::BIN;
use crate::export::{status, type_name};
use crate::icons;
use crate::state::files::{AGES, CopyLine, Tab};
use crate::state::{Page, State};
use crate::theme::{ROW_H, accent, danger, delta_color, raised, signed, size, theme, tween};
use crate::ui::hero::{moment, range_button};
use crate::ui::menu::{On, with_menu};
use crate::ui::waiting;
use crate::widgets::{button, icon_button, quiet, segmented, squeezed, tilde};

fn note(words: impl Into<String>) -> El {
    text(words.into()).font(type_::LABEL).color(theme().text_secondary)
}

/// A note above a list, in line with its rows.
fn lead(words: impl Into<String>) -> El {
    row().w_full().px(12.0).child(note(words))
}

/// A line of a list, the same as the rows of folders.
fn line() -> El {
    let t = theme();
    row().w_full().h(ROW_H).px(12.0).gap(12.0).center_y().radius(radius::MD).fill(t.card)
        .hover_fill(raised().alpha(0.55)).hover_motion(tween(0.1), tween(0.16))
}

/// A file's name with the folder it is in under it.
fn title(name: String, folder: Option<String>, path: &Path, gone: bool) -> El {
    let t = theme();
    let name = if gone { format!("{name}  (moved to {BIN})") } else { name };
    let mut lines = col().grow(1.0).min_w(0.0).gap(1.0).help(path.to_string_lossy().into_owned())
        .child(squeezed(name, 12).font(type_::BODY).color(if gone { t.text_secondary } else { t.text }));
    if let Some(folder) = folder {
        lines = lines.child(squeezed(folder, 28).font(type_::LABEL).color(t.text_secondary));
    }
    lines
}

fn number(width: f32, words: String) -> El {
    row().w(width).justify_end().child(text(words).font(type_::LABEL).color(theme().text_secondary))
}

/// The buttons of a file. `here` is false for one that is no longer on the disk.
fn actions(s: &State, path: PathBuf, here: bool, deletable: bool) -> El {
    let mut buttons = row().key("actions").w(96.0).gap(6.0).center_y().justify_end();
    if !here {
        return buttons;
    }
    let shown = path.clone();
    buttons = buttons.child(crate::widgets::reveal_icon("show", "Show in its folder", &icons::OPEN, shown));
    if !deletable || s.in_trash(&path) {
        return buttons;
    }
    let asked = s.files.confirm.as_ref() == Some(&path);
    let trash = move |s: &mut State| s.trash_file(&path);
    buttons.child(if asked {
        button("trash", "Delete?", danger(), danger(), trash)
    } else {
        icon_button("trash", &format!("Delete (move to {BIN})"), &icons::TRASH, trash)
    })
}

/// How long ago a file was modified, as of the latest scan.
fn date(s: &State, mtime: i64) -> String {
    let now = s.scans.last().map_or(0, |scan| scan.taken);
    match (now - mtime).max(0) / 86400 {
        0 => "today".into(),
        1 => "yesterday".into(),
        days @ 2..=59 => format!("{days} days ago"),
        days @ 60..=729 => format!("{} months ago", days / 30),
        days => format!("{} years ago", days / 365),
    }
}

fn file_line(s: &State, i: usize) -> El {
    let t = theme();
    let Some(file) = s.files.rows.get(i) else { return rest_line(s) };
    let path = s.full_path(file);
    let gone = s.files.trashed.contains(&path);
    let comparing = s.page == Page::Changes;
    // In a folder's own list every file is in the same place.
    let folder = (!comparing || s.hot_files && !s.loose).then(|| tilde(&s.root.join(&file.folder), &s.home));
    let delta = file.delta();
    let color = delta_color(delta);
    let mut line = line().key(format!("file-{}-{}", file.dir, file.name))
        .child(icon(&icons::FILE, 14.0).color(if comparing && delta != 0 { color } else { t.text_secondary }))
        .child(title(file.name.clone(), folder, &path, gone));
    if comparing {
        line = line.child(row().w(64.0).child(text(status(file)).font(type_::LABEL).color(t.text_secondary)))
            .child(row().w(92.0).justify_end().child(text(signed(delta)).font(type_::TITLE).color(color)));
    } else {
        line = line.child(number(120.0, date(s, file.mtime)));
    }
    let here = file.new > 0 && !gone;
    let line = line.child(number(72.0, size(file.new))).child(actions(s, path.clone(), here, true));
    if here { with_menu(line, On::File(path)) } else { line }
}

/// Everything too small to list, so that the rows add up to the folder.
fn rest_line(s: &State) -> El {
    let t = theme();
    let (old, new, folders) = s.files.rest.unwrap_or_default();
    let delta = new as i64 - old as i64;
    line().key("file-rest")
        .child(icon(&icons::FILE, 14.0).color(t.text_secondary))
        .child(text(if folders { "Smaller files and folders" } else { "Smaller files" }).font(type_::BODY).color(t.text_secondary).grow(1.0).min_w(0.0))
        .child(row().w(64.0))
        .child(row().w(92.0).justify_end().child(text(signed(delta)).font(type_::TITLE).color(delta_color(delta))))
        .child(number(72.0, size(new)))
        .child(el().w(96.0))
}

/// Column names, laid out with the same widths as the rows.
fn columns(names: &[(&str, f32)], actions: bool) -> El {
    let t = theme();
    let name = |label: &str| text(label.to_string()).font(type_::SECTION).color(t.text_secondary);
    let mut columns = row().key("columns").w_full().px(12.0).gap(12.0).center_y();
    for (i, &(label, width)) in names.iter().enumerate() {
        columns = columns.child(match i {
            0 => row().grow(1.0).min_w(0.0).child(name(label)),
            _ if label == "Status" => row().w(width).child(name(label)),
            _ => row().w(width).justify_end().child(name(label)),
        });
    }
    if actions { columns.child(el().w(96.0)) } else { columns }
}

fn scrolled(key: String, rows: El) -> El {
    col().key(key).w_full().grow(1.0).min_h(0.0).scroll(ScrollSpec::default()).child(rows)
}

/// The files of the folder on screen, or the ones that grew most anywhere.
pub(crate) fn compared(s: &State) -> El {
    let area = col().key("files").w_full().grow(1.0).min_h(0.0).gap(6.0);
    if s.files.missing {
        // Which of the two is the reason decides what helps.
        let first = s.scans.iter().find(|scan| scan.detailed).filter(|_| s.scans.last().is_some_and(|l| l.detailed));
        let hint = first.map_or("The next scan starts recording them.".into(), |f| format!("They start with the scan of {}. Compare from there on.", moment(f)));
        return area.child(waiting(s, "No file details for these dates", hint));
    }
    let count = s.files.rows.len() + usize::from(s.files.rest.is_some());
    if count == 0 {
        return area.child(note(if s.loose { "No file here matches this filter." } else { "No file of 1 MB or more grew." }));
    }
    let list = col().key("file-rows").w_full().gap(4.0).virtual_rows(count, ROW_H, |s: &State, i| match s.files.rows.get(i) {
        Some(f) => Cow::Owned(format!("file-{}-{}", f.dir, f.name)),
        None => Cow::Borrowed("rest"),
    }, file_line);
    let dir = s.trail.last().map_or(0, |d| d.0);
    area.child(columns(&[("File", 0.0), ("Status", 64.0), ("Change", 92.0), ("Now", 72.0)], true))
        .child(scrolled(format!("files-{}-{}-{dir}-{}", s.old, s.new, s.filter as usize), list))
}

fn toolbar(s: &State) -> El {
    let mut left = row().gap(10.0).center_y();
    match s.files.tab {
        Tab::Largest => {
            left = left.child(note("Modified")).child(segmented(
                "age",
                100.0,
                Some(s.files.age),
                &[("age-any", "Any time"), ("age-3", "3+ months ago"), ("age-6", "6+ months ago"), ("age-12", "1+ year ago")],
                |s, i| {
                    s.files.age = i;
                    s.refresh_files();
                },
            ));
        }
        Tab::Types if s.scans.len() > 1 => left = left.child(range_button(s)),
        Tab::Types => {}
        Tab::Copies if s.files.search.is_some() => left = left.child(quiet("copies-stop", "Stop", State::stop_search)),
        Tab::Copies if s.files.copies.is_some() => left = left.child(quiet("copies-find", "Search again", State::find_copies)),
        Tab::Copies => {}
    }
    row().w_full().h(34.0).justify_between().center_y().child(left).child(segmented(
        "files-tab",
        96.0,
        Some(s.files.tab as usize),
        &[("tab-largest", "Largest"), ("tab-types", "Types"), ("tab-copies", "Duplicates")],
        |s, i| s.set_tab([Tab::Largest, Tab::Types, Tab::Copies][i]),
    ))
}

/// The Files page below the header.
pub(crate) fn files_page(s: &State) -> Vec<El> {
    let body = match s.files.tab {
        _ if s.scans.is_empty() => waiting(s, "No scans yet", "Press \"Scan now\" to start.".into()),
        Tab::Copies if s.scans.last().is_some_and(|l| l.detailed) => copies(s),
        _ if s.files.missing || s.files.tab == Tab::Copies => waiting(s, "No file details yet", "The next scan starts recording them.".into()),
        Tab::Largest => largest(s),
        _ => types(s),
    };
    vec![toolbar(s), body]
}

fn largest(s: &State) -> El {
    let area = col().key("largest").w_full().grow(1.0).min_h(0.0).gap(6.0);
    let (count, bytes) = s.files.matching;
    if s.files.rows.is_empty() {
        return area.child(note("No file of 1 MB or more has been left alone that long."));
    }
    let files = if count == 1 { "1 file".to_string() } else { format!("{count} files") };
    let shown = if count as usize > s.files.rows.len() { format!(" The {} largest are listed.", s.files.rows.len()) } else { String::new() };
    let aged = if s.files.age > 0 { format!(" not modified in {} months", AGES[s.files.age]) } else { String::new() };
    let list = col().key("largest-rows").w_full().gap(4.0).virtual_rows(s.files.rows.len(), ROW_H, |s: &State, i| {
        s.files.rows.get(i).map_or(Cow::Borrowed(""), |f| Cow::Owned(format!("file-{}-{}", f.dir, f.name)))
    }, file_line);
    area.child(lead(format!("{files} of 1 MB or more{aged}, {} in all.{shown}", size(bytes))))
        .child(columns(&[("File", 0.0), ("Modified", 120.0), ("Size", 72.0)], true))
        .child(scrolled(format!("largest-{}", s.files.age), list))
}

fn type_line(s: &State, i: usize) -> El {
    let t = theme();
    let Some(kind) = s.files.types.get(i) else { return el() };
    let most = s.files.types.iter().map(|k| k.new).max().unwrap_or(0).max(1);
    let delta = kind.new as i64 - kind.old as i64;
    let named = kind.ext.as_deref().is_some_and(|e| !e.is_empty());
    let mut line = line()
        .child(squeezed(type_name(kind), 5).help(type_name(kind)).font(type_::BODY).color(if named { t.text } else { t.text_secondary }).w(120.0))
        .child(row().grow(1.0).min_w(0.0).child(el().w_full().h(6.0).radius(3.0).fill(t.control_track).child(
            el().key("share").w_frac(kind.new as f32 / most as f32).h(6.0).radius(3.0).fill(accent()).motion(Spring::new(0.35, 0.0)),
        )))
        .child(number(84.0, thousands(kind.count)));
    if s.types_compared() {
        line = line.child(row().w(92.0).justify_end().child(text(signed(delta)).font(type_::TITLE).color(delta_color(delta))));
    }
    line.child(number(72.0, size(kind.new)))
}

fn thousands(n: u64) -> String {
    let digits = n.to_string();
    let groups: Vec<&str> = digits.as_bytes().rchunks(3).rev().filter_map(|g| std::str::from_utf8(g).ok()).collect();
    groups.join(",")
}

fn types(s: &State) -> El {
    let area = col().key("types").w_full().grow(1.0).min_h(0.0).gap(6.0);
    let compared = s.types_compared();
    let words = match (compared, s.totals.2) {
        (false, _) if s.scans.len() > 1 => "The older scan did not record types, so there is no change to show.",
        (_, true) => "A folder that only one of these scans measured also shows up as change here.",
        _ => "Every file counts, small ones too.",
    };
    let mut names = vec![("Type", 0.0), ("Files", 84.0)];
    if compared {
        names.push(("Change", 92.0));
    }
    names.push(("Now", 72.0));
    let list = col().key("type-rows").w_full().gap(4.0).virtual_rows(s.files.types.len(), ROW_H, |s: &State, i| {
        Cow::Owned(s.files.types.get(i).map_or(String::new(), |k| format!("type-{}", k.ext.as_deref().unwrap_or("*"))))
    }, type_line);
    area.child(lead(words)).child(columns(&names, false)).child(scrolled("types-scroll".into(), list))
}

fn copy_line(s: &State, i: usize) -> El {
    let t = theme();
    let (Some(line_at), Some(groups)) = (s.files.lines.get(i), &s.files.copies) else { return el() };
    match *line_at {
        CopyLine::Group(g) => {
            let group = &groups[g];
            let left = s.left(group);
            let spare = group.bytes * (left as u64).saturating_sub(1);
            let words = if left > 1 { format!("{left} equal files of {}", size(group.bytes)) } else { "Only one left".into() };
            row().w_full().h(ROW_H).px(12.0).pb(6.0).items_end().justify_between()
                .child(text(words).font(type_::TITLE).color(t.text))
                .child(text(if spare > 0 { format!("{} to spare", size(spare)) } else { String::new() }).font(type_::LABEL).color(t.text_secondary))
        }
        CopyLine::File(g, f) => {
            let path = groups[g].paths[f].clone();
            let gone = s.files.trashed.contains(&path);
            let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
            let folder = path.parent().map(|p| tilde(p, &s.home));
            let line = line().child(icon(&icons::FILE, 14.0).color(t.text_secondary)).child(title(name, folder, &path, gone));
            // The last one of a group stays: this list is about spare copies.
            line.child(actions(s, path, !gone, s.left(&groups[g]) > 1))
        }
    }
}

fn copies(s: &State) -> El {
    let area = col().key("copies").w_full().grow(1.0).min_h(0.0).gap(6.0);
    if let Some(search) = &s.files.search {
        let (done, total) = (search.done.load(std::sync::atomic::Ordering::Relaxed), search.total.load(std::sync::atomic::Ordering::Relaxed));
        let share = done as f32 / total.max(1) as f32;
        let t = theme();
        return area.child(col().w_full().pt(48.0).gap(12.0).items_center()
            .child(text("Comparing file contents").font(type_::TITLE).color(t.text))
            .child(el().w(320.0).h(6.0).radius(3.0).fill(t.control_track).child(el().key("searched").w(320.0 * share).h(6.0).radius(3.0).fill(accent())))
            .child(note(if total == 0 { "Looking for files of the same size…".into() } else { format!("{} of {}", size(done), size(total)) })));
    }
    let Some(groups) = &s.files.copies else {
        let t = theme();
        return area.child(col().w_full().pt(48.0).gap(14.0).items_center()
            .child(text("Find files with the same content").font(crate::theme::heading(20.0)).color(t.text))
            .child(note("Reads every file of 1 MB or more that shares its size with another. It can take minutes."))
            .child(button("copies-find", "Find duplicates", accent(), accent(), State::find_copies)));
    };
    if groups.is_empty() {
        return area.child(waiting(s, "No duplicates", "Every file of 1 MB or more is one of a kind.".into()));
    }
    let spare: u64 = groups.iter().map(|g| g.bytes * (s.left(g) as u64).saturating_sub(1)).sum();
    let list = col().key("copy-rows").w_full().gap(4.0).virtual_rows(s.files.lines.len(), ROW_H, |s: &State, i| {
        Cow::Owned(match s.files.lines.get(i) {
            Some(CopyLine::Group(g)) => format!("copies-{g}"),
            Some(CopyLine::File(g, f)) => format!("copy-{g}-{f}"),
            None => String::new(),
        })
    }, copy_line);
    area.child(lead(format!("Up to {} to spare. Copies inside apps and code projects may be needed where they are.", size(spare))))
        .child(scrolled("copies-scroll".into(), list))
}
