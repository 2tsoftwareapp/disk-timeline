//! A newer version stays in one place from announcement to installation.

use crate::state::{State, updates::Step};
use crate::theme::{accent, entering, size, theme};
use crate::update::{Source, Update};
use crate::widgets::{button, card, pressable, quiet, squeezed};
use rune::tok::{radius, type_};
use rune::{El, ScrollSpec, col, el, row, text};

fn later() -> El {
    quiet("update-later", "Later", |s| s.updates.later = true)
}

fn page(update: &Update) -> El {
    match update {
        Update::Page(_) => button("update-page", "Get it", accent(), accent(), State::open_release),
        Update::GitHub { .. } => quiet("update-page", "Release page", State::open_release),
    }
}

fn message(words: &str) -> El {
    text(words.to_owned()).font(type_::BODY).color(theme().text).grow(1.0).min_w(0.0).wrap_anywhere()
}

fn offer(s: &State, update: &Update) -> El {
    let t = theme();
    let release = update.release();
    let title = format!("Disk Timeline {} is available", release.version);
    let mut line = row().w_full().gap(8.0).center_y()
        .child(squeezed(title.clone(), 12).font(type_::BODY).color(t.text).grow(1.0).min_w(0.0).help(title));
    if !release.notes.is_empty() {
        line = line.child(quiet("update-notes", if s.updates.expanded { "Hide notes" } else { "What's new" },
            |s| s.updates.expanded = !s.updates.expanded));
    }
    if matches!(update, Update::GitHub { download: Some(_), .. }) {
        line = line.child(button("update-now", "Update now", accent(), accent(), State::download_update));
    }
    line = line.child(page(update)).child(quiet("update-skip", "Skip this version", State::skip_update)).child(later());
    let mut notice = col().key("update-offer").w_full().gap(6.0).child(line);
    if matches!(update, Update::GitHub { download: None, .. }) {
        notice = notice.child(text("No installer is available for this system.").font(type_::LABEL).color(t.text_secondary));
    }
    if s.updates.expanded {
        notice = notice.child(col().key("update-scroll").w_full().max_h(90.0).scroll(ScrollSpec::default())
            .child(text(release.notes.clone()).w_full().font(type_::LABEL).color(t.text_secondary).wrap_anywhere()));
    }
    notice
}

fn opened(s: &State, command: &Option<String>) -> El {
    let line = row().w_full().gap(8.0).center_y();
    if let Some(command) = command {
        let copy = command.clone();
        return line.child(col().grow(1.0).min_w(0.0).gap(2.0)
            .child(text("To install the update, run this in Terminal:").font(type_::BODY).color(theme().text))
            .child(squeezed(command.clone(), 26).font(type_::LABEL).color(theme().text_secondary).help(command.clone())))
            .child(quiet("update-copy", "Copy", |_| {}).on_press(move |_: &mut State, tx: &mut rune::Tx| tx.copy(copy.clone())))
            .child(later());
    }
    if s.scanning.is_some() && !cfg!(target_os = "linux") {
        return line.child(message("Wait for the scan to finish before quitting Disk Timeline."));
    }
    #[cfg(target_os = "macos")]
    return line.child(message("The new version is open in Finder. Quit Disk Timeline, then drag it to Applications."))
        .child(button("update-quit", "Quit", accent(), accent(), |_| {}).on_press(|s: &mut State, tx: &mut rune::Tx| {
            if s.scanning.is_none() { tx.quit() }
        }));
    #[cfg(windows)]
    return line.child(message("Setup is open. Disk Timeline will quit."));
    #[cfg(target_os = "linux")]
    line.child(message("The package is open. Follow the steps there to install the update.")).child(later())
}

pub(crate) fn update_notice(s: &State) -> Option<El> {
    let u = &s.updates;
    if u.later || s.error.is_some() || s.settings_open || s.chooser.is_some() || s.menu.is_some() || s.picker.is_some() || s.export_open {
        return None;
    }
    let update = u.available.as_ref()?;
    let t = theme();
    let line = row().key("update-action").w_full().gap(8.0).center_y();
    let body = match &u.step {
        Step::Offer => offer(s, update),
        Step::Failed(e) => line.child(message(e)).child(page(update)).child(later()),
        Step::Page(_) => line.child(message("Opening the release page…")),
        Step::Downloading { progress, bytes, total, .. } => {
            let progress = progress.clone();
            if progress.check().is_err() {
                line.child(message("Cancelling the download…"))
            } else {
                let label = if bytes >= total { "Checking the download…".into() }
                    else { format!("Downloading {} of {}", size(*bytes), size(*total)) };
                let share = *bytes as f32 / *total as f32;
                line.child(message(&label))
                    .child(row().key("update-track").w(180.0).h(6.0).radius(3.0).fill(t.control_track)
                        .child(el().key("update-progress").w(180.0 * share.min(1.0)).h(6.0).radius(3.0).fill(accent())))
                    .child(quiet("update-cancel", "Cancel", move |_| progress.cancel()))
            }
        }
        Step::Ready(_) => line.child(message("Setup will start and Disk Timeline will quit when the scan finishes.")),
        Step::Opening(_) => line.child(message("Opening the update…")),
        Step::Opened(command) => opened(s, command),
    };
    Some(entering(col().key("update-notice").w_full().px(12.0).py(6.0).radius(radius::MD).fill(t.card).child(body)))
}

pub(crate) fn update_settings(s: &State) -> Option<El> {
    let t = theme();
    let u = &s.updates;
    let label = "Check for updates once a day";
    let on = u.settings.auto;
    // The folder list can fill the height of the dialog. At minimum width there
    // are still 170 points beside the 480-point panel.
    let beside = s.ignored.len() > 1;
    let switch = if beside { col().w_full() } else { row().h(26.0).center_y() };
    let switch = pressable(switch.key("update-auto").role("switch").label(label).checked(on))
        .gap(8.0).on_press(State::toggle_updates)
        .child(el().size(34.0, 20.0).radius(10.0).fill(if on { accent() } else { t.control_off })
            .child(el().key("update-thumb").absolute(if on { 16.0 } else { 2.0 }, 2.0).size(16.0, 16.0).radius(8.0).fill(t.text)))
        .child(text(label).font(type_::BODY).color(t.text).wrap());
    let switch = if u.loading.is_some() { text("Reading update settings…").font(type_::BODY).color(t.text).wrap() } else { switch };
    let note = match u.source {
        Source::GitHub => "Only asks GitHub for the newest version number. Nothing about you or your files is sent.",
        Source::Page { .. } => "Only asks for the newest version number. Nothing about you or your files is sent.",
    };
    let note = text(note).font(type_::LABEL).color(t.text_secondary).wrap();
    let title = text("Updates").font(type_::TITLE).color(t.text);
    let version = text(format!("Version {}", s.updates.version.0)).font(type_::LABEL).color(t.text_secondary);
    let status = u.settings_error.as_ref().or(u.status.as_ref()).cloned().unwrap_or_default();
    let check = if u.checking() {
        text("Checking…").font(type_::LABEL).color(t.text_secondary)
    } else {
        quiet("update-check", "Check now", State::check_now)
    };
    if beside {
        return Some(card().key("updates").absolute(488.0, 0.0).w(148.0).padding(12.0).gap(10.0)
            .child(title).child(version).child(switch).child(note).child(check)
            .child(col().key("update-status").w_full().max_h(110.0).scroll(ScrollSpec::default())
                .child(text(status).font(type_::LABEL).color(t.text).wrap_anywhere())));
    }
    Some(col().key("updates").w_full().gap(2.0)
        .child(row().w_full().gap(8.0).center_y().child(title).child(version)
            .child(el().grow(1.0)).child(check))
        // An error is a sentence, so it gets a line of its own instead of the gap beside the button.
        .children((!status.is_empty()).then(|| text(status).font(type_::LABEL).color(t.text).wrap_anywhere()))
        .child(switch).child(note))
}
