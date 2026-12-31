//! When to be told, and which folders to leave alone.

use rune::{Color, Cx, El, ScrollSpec, col, el, icon, row, text};
use rune::tok::{radius, type_};
use crate::icons;
use crate::settings::Settings;
use crate::state::State;
use crate::theme::{accent, entering, heading, theme};
use crate::widgets::{button, icon_button, quiet, squeezed, tilde};

const GROWTH: [u64; 10] = [1, 2, 3, 5, 10, 15, 20, 30, 50, 100];
const FREE: [u64; 7] = [2, 5, 10, 15, 20, 25, 30];
const DAYS: [u64; 6] = [3, 7, 14, 30, 60, 90];

/// The next choice up or down. A value written by hand need not be one of them.
fn step(choices: &[u64], value: u64, up: bool) -> Option<u64> {
    if up { choices.iter().copied().find(|c| *c > value) } else { choices.iter().rev().copied().find(|c| *c < value) }
}

/// One threshold with its two buttons. `of` picks the number the row is about.
fn threshold(s: &State, key: &str, words: &str, shown: String, choices: &'static [u64], of: fn(&mut Settings) -> &mut u64) -> El {
    let t = theme();
    let value = *of(&mut s.settings.clone());
    let turn = |up: bool| {
        let (name, glyph) = if up { ("More", &icons::PLUS) } else { ("Less", &icons::MINUS) };
        match step(choices, value, up) {
            Some(next) => icon_button(&format!("{key}-{}", if up { "up" } else { "down" }), name, glyph, move |s| s.change_settings(|x| *of(x) = next)),
            // Keeps its place, so the number does not move at either end.
            None => row().size(30.0, 26.0).center_y().justify_center().child(icon(glyph, 14.0).color(t.control_off)),
        }
    };
    row().w_full().h(38.0).gap(12.0).center_y()
        .child(text(words.to_string()).font(type_::BODY).color(t.text).grow(1.0).min_w(0.0))
        .child(row().h(30.0).px(2.0).center_y().radius(radius::MD).fill(t.control_track)
            .child(turn(false))
            .child(row().w(64.0).justify_center().child(text(shown).font(type_::TITLE).color(t.text)))
            .child(turn(true)))
}

fn ignored(s: &State) -> El {
    let t = theme();
    let mut list = col().w_full().gap(4.0);
    for (i, path) in s.ignored.iter().enumerate() {
        let folder = path.clone();
        list = list.child(row().key(format!("ignored-{i}")).w_full().h(36.0).pl(12.0).pr(5.0).gap(10.0).center_y().radius(radius::MD).fill(t.control_track)
            .child(icon(&icons::FOLDER, 14.0).color(t.text_secondary))
            .child(squeezed(tilde(path, &s.home), 28).font(type_::LABEL).color(t.text).grow(1.0).min_w(0.0).help(path.to_string_lossy().into_owned()))
            .child(quiet("unignore", "Scan again", move |s| s.unignore(&folder))));
    }
    list
}

/// None while the settings are closed.
pub(crate) fn settings(s: &State, cx: &Cx<State>) -> Option<El> {
    if !s.settings_open {
        return None;
    }
    let t = theme();
    let title = |words: &str| text(words.to_string()).font(type_::TITLE).color(t.text);
    let note = |words: &str| text(words.to_string()).font(type_::LABEL).color(t.text_secondary).wrap();
    let x = &s.settings;
    let days = format!("{} days", x.full_days);
    let (w, h) = cx.window_size();
    let hint = if s.ignored.is_empty() {
        "None. Right-click a folder and choose \"Leave out of scans\"."
    } else {
        "Scans skip these. Leaving one out does not count as freed space."
    };
    let panel = col().key("settings-panel").role("dialog").label("Settings").w(480.0).max_h(h - 80.0).padding(20.0).gap(16.0)
        .radius(14.0).fill(t.card).border(1.0, t.card_border).shadow(8.0, 30.0, t.shadow)
        .modal(true, |s: &mut State| s.settings_open = false)
        .child(text("Settings").font(heading(18.0)).color(t.text))
        .child(col().w_full().gap(2.0)
            .child(title("Send a notification when"))
            .child(threshold(s, "growth", "A folder grows in a day by", format!("{} GB", x.growth_gb), &GROWTH, |x| &mut x.growth_gb))
            .child(threshold(s, "free", "Free space is under", format!("{}%", x.free_percent), &FREE, |x| &mut x.free_percent))
            .child(threshold(s, "days", "The disk will be full within", days, &DAYS, |x| &mut x.full_days))
            .child(note("Checked at every daily scan. Each is sent at most once a day.")))
        .children(crate::ui::updates::update_settings(s))
        .child(el().w_full().h(1.0).fill(t.card_border))
        .child(col().w_full().gap(8.0).min_h(0.0)
            .child(col().w_full().gap(2.0).child(title("Folders left out of scans")).child(note(hint)))
            .child(col().key("ignored-scroll").w_full().max_h((h - 432.0).clamp(80.0, 188.0)).scroll(ScrollSpec::default()).child(ignored(s))))
        .child(row().w_full().justify_end().child(button("settings-done", "Done", accent(), accent(), |s| s.settings_open = false)));
    Some(row().key("settings-scrim").absolute(0.0, 0.0).size(w, h).center_y().justify_center().fill(Color::BLACK.alpha(0.5)).child(entering(panel)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steps_reach_the_ends_and_stop() {
        assert_eq!([step(&FREE, 10, true), step(&FREE, 10, false)], [Some(15), Some(5)]);
        assert_eq!([step(&FREE, 30, true), step(&FREE, 2, false)], [None, None]);
        assert_eq!(step(&FREE, 12, false), Some(10), "a value written by hand");
    }
}
