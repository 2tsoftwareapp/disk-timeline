//! The folder chooser, drawn by the app so it is the same on every system.

use rune::{Color, Cx, El, ScrollSpec, col, el, icon, row, text};
use rune::tok::{radius, type_};
use std::borrow::Cow;
use std::path::PathBuf;
use std::sync::mpsc::Receiver;
use crate::{disk, icons};
use crate::state::State;
use crate::theme::{accent, entering, heading, raised, theme};
use crate::widgets::{button, quiet, shorten, squeezed, tilde};

const ROW: f32 = 32.0;

/// The open chooser.
pub(crate) struct Chooser {
    /// The folder on screen, which "Watch" adds.
    pub(crate) dir: PathBuf,
    /// Names of the folders in it, or why they cannot be read.
    pub(crate) folders: Result<Vec<String>, String>,
    pub(crate) hidden: bool,
    /// The folder being read off the UI thread: a network disk or a permission prompt may hold it up.
    pub(crate) reading: Option<Receiver<Result<Vec<String>, String>>>,
}

impl Chooser {
    /// The names to list.
    pub(crate) fn shown(&self) -> Vec<&String> {
        self.folders.iter().flatten().filter(|name| self.hidden || !name.starts_with('.')).collect()
    }
}

fn line(s: &State, i: usize) -> El {
    let t = theme();
    let Some(name) = s.chooser.as_ref().and_then(|c| c.shown().get(i).map(|name| (*name).clone())) else { return el() };
    let next = name.clone();
    row().role("button").label(name.clone()).w_full().h(ROW).px(10.0).gap(10.0).center_y().radius(radius::SM)
        .fill(t.card).hover_fill(raised()).focusable(true)
        .on_press(move |s: &mut State| {
            if let Some(dir) = s.chooser.as_ref().map(|c| c.dir.join(&next)) {
                s.browse(dir);
            }
        })
        .child(icon(&icons::FOLDER, 14.0).color(t.text_secondary))
        .child(squeezed(name, 12).font(type_::BODY).color(t.text).grow(1.0).min_w(0.0))
        .child(text("›").font(type_::BODY).color(t.text_secondary))
}

/// None while the chooser is closed.
pub(crate) fn chooser(s: &State, cx: &Cx<State>) -> Option<El> {
    let c = s.chooser.as_ref()?;
    let t = theme();
    let shown = c.shown().len();
    let mut places = row().w_full().gap(6.0).center_y();
    if let Some(up) = c.dir.parent().map(PathBuf::from) {
        places = places.child(quiet("choose-up", "‹ Up", move |s| s.browse(up.clone())));
    }
    let hidden = if c.hidden { "Hide hidden folders" } else { "Show hidden folders" };
    places = places
        .child(quiet("choose-home", "Home", |s| s.browse(s.home.clone())))
        .children(disk::disks().into_iter().map(|disk| {
            let label = if cfg!(windows) { disk.display().to_string() } else { "Whole disk".into() };
            quiet(&format!("choose-disk-{}", disk.display()), &label, move |s| s.browse(disk.clone()))
        }))
        .child(row().grow(1.0))
        .child(button("choose-hidden", hidden, t.card, raised(), |s| {
            if let Some(c) = &mut s.chooser {
                c.hidden = !c.hidden;
            }
        }));
    let note = |words: String| row().w_full().grow(1.0).justify_center().center_y()
        .child(text(words).font(type_::LABEL).color(t.text_secondary));
    let list = if c.reading.is_some() {
        note("Reading…".into())
    } else if let Err(e) = &c.folders {
        note(e.clone())
    } else if shown == 0 {
        note("No folders in here.".into())
    } else {
        // Keyed by folder so every level opens at the top.
        col().key(format!("choose-{}", c.dir.display())).w_full().grow(1.0).min_h(0.0).scroll(ScrollSpec::default()).child(
            col().key("choose-rows").w_full().virtual_rows(
                shown,
                ROW,
                |s: &State, i| Cow::Owned(s.chooser.as_ref().and_then(|c| c.shown().get(i).map(|n| format!("in-{n}"))).unwrap_or_default()),
                line,
            ),
        )
    };
    let name = c.dir.file_name().map_or("whole disk".into(), |n| n.to_string_lossy());
    // A long name would push Cancel out of the panel.
    let name = shorten(&name, 28);
    let (w, h) = cx.window_size();
    let panel = col().key("chooser").role("dialog").label("Choose a folder to watch").w(520.0).h((h - 80.0).min(520.0)).padding(18.0).gap(12.0)
        .radius(14.0).fill(t.card).border(1.0, t.card_border).shadow(8.0, 30.0, t.shadow)
        .modal(true, |s: &mut State| s.chooser = None)
        .child(text("Choose a folder to watch").font(heading(18.0)).color(t.text))
        .child(squeezed(tilde(&c.dir, &s.home), 36).font(type_::LABEL).color(t.text_secondary).help(c.dir.to_string_lossy().into_owned()))
        .child(places)
        .child(list)
        .child(row().w_full().gap(8.0).justify_end()
            .child(quiet("choose-cancel", "Cancel", |s| s.chooser = None))
            .child(button("choose-watch", &format!("Watch {name}"), accent(), accent(), State::watch_chosen)));
    Some(row().key("chooser-scrim").absolute(0.0, 0.0).size(w, h).center_y().justify_center().fill(Color::BLACK.alpha(0.5))
        .child(entering(panel)))
}
