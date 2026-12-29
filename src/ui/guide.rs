//! The first steps, shown until there is something to compare.
//! Each step is read from the system, so the guide picks up where it was left.

use rune::{El, col, el, row, text};
use rune::tok::{radius, type_};
use crate::state::State;
use crate::theme::{accent, entering, hand, heading, raised, size, theme};
use crate::widgets::{button, card, centred};

/// Key, label and what the button does.
type Action = (&'static str, &'static str, fn(&mut State));

pub(crate) struct Step {
    pub(crate) done: bool,
    title: &'static str,
    detail: String,
    /// None while there is nothing to press.
    action: Option<Action>,
}

/// What is left to set up. Empty where the system needs no more than a scan.
pub(crate) fn steps(s: &State) -> Vec<Step> {
    let Some(daily) = s.daily else { return Vec::new() };
    let scanned = s.scans.last().map(|scan| format!("Done {}, {}.", scan.when, size(scan.total)));
    let mut steps = vec![
        Step {
            done: !s.blocked,
            title: "Allow Full Disk Access",
            detail: if s.blocked {
                "macOS hides some folders until you allow it. Turn on Disk Timeline in Settings, then quit and reopen the app.".into()
            } else {
                "Every folder can be measured.".into()
            },
            action: Some(("guide-access", "Open Settings", State::ask_disk_access)),
        },
        Step {
            done: !s.scans.is_empty(),
            title: "Take the first scan",
            detail: scanned.unwrap_or_else(|| {
                if s.scanning.is_some() { format!("{}. You can close the window.", s.scan_label()) } else { "This is what later scans are compared with.".into() }
            }),
            action: s.scanning.is_none().then_some(("guide-scan", "Scan now", State::start_scan)),
        },
        Step {
            done: daily,
            title: "Scan every day",
            detail: if daily { "On. The next scan shows what changed." } else { "Runs quietly in the background, so there is always a day to compare with." }.into(),
            action: Some(("guide-daily", "Turn on", State::turn_on_daily)),
        },
    ];
    // Windows hides no folders from apps.
    if cfg!(windows) {
        steps.remove(0);
    }
    steps
}

pub(crate) fn guide(steps: Vec<Step>) -> El {
    let t = theme();
    let current = steps.iter().position(|step| !step.done);
    let mut list = col().w_full().gap(8.0);
    for (i, step) in steps.into_iter().enumerate() {
        let now = current == Some(i);
        let mut mark = row().size(26.0, 26.0).radius(13.0).center_y().justify_center();
        mark = if step.done { mark.fill(accent()) } else { mark.border(1.5, if now { accent() } else { t.text_secondary }) };
        let mut line = row().key(format!("step-{i}")).w_full().padding(14.0).gap(14.0).center_y().radius(radius::MD)
            .fill(if now { t.control_off } else { t.card })
            .child(mark.child(text(if step.done { "✓".into() } else { (i + 1).to_string() }).font(type_::LABEL).color(t.text)))
            .child(col().grow(1.0).min_w(0.0).gap(2.0)
                .child(text(step.title).font(type_::TITLE).color(if step.done { t.text_secondary } else { t.text }))
                .child(text(step.detail).font(type_::LABEL).color(t.text_secondary)));
        if let Some((key, label, action)) = step.action.filter(|_| !step.done) {
            line = line.child(button(key, label, if now { accent() } else { raised() }, raised(), action));
        }
        list = list.child(line);
    }
    centred(entering(card().key("guide").padding(28.0).gap(6.0)).w(640.0)
        .child(centred(text("Find out what fills your disk").font(heading(22.0)).color(t.text)))
        .child(centred(text(if cfg!(windows) { "Two steps, then it runs on its own." } else { "Three steps, then it runs on its own." }).font(hand(18.0)).color(t.text_secondary)))
        .child(el().h(10.0))
        .child(list))
}
