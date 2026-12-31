//! The pages that ask for Full Disk Access, in place of the app until they are answered.
//! The picture beside the words is a disk whose hidden folders light up as macOS lets the app read them.

use rune::{Color, Cx, El, LineCap, Shape, Spring, Tx, canvas, col, el, row, text};
use rune::tok::{radius, type_};
use crate::actions;
use crate::state::State;
use crate::state::access::AccessPage;
use crate::theme::{ARROW, HUES, UNDERLINE, accent, entering, hand, heading, raised, shrank, theme};
use crate::treemap;
use crate::widgets::{pressable, sketch};

const CHECK: [&str; 1] = ["M2 8 L6 12 L14 3"];
const LOCK: [&str; 2] = ["M4 7 L4 5 C 4 1 10 1 10 5 L10 7", "M2 7 L12 7 L12 14 L2 14 Z"];

/// The tiles that are never hidden, and how much of the picture each takes.
const SHOWN: [(&str, u64); 3] = [("Your folders", 30), ("App data", 20), ("Caches", 11)];
/// The same for the hidden ones, in the order they are found.
const HIDDEN: [u64; 4] = [15, 12, 8, 6];

pub(crate) fn access(s: &State, page: AccessPage, cx: &mut Cx<State>) -> El {
    let t = theme();
    let picture = if page == AccessPage::Waiting { switch_picture(s) } else { disk_picture(s, page, cx) };
    row().w_full().h_full().fill(t.bg).padding(16.0).gap(16.0)
        .child(col().w_full().grow(1.0).min_w(0.0).h_full().justify_center().px(32.0)
            // A new key for each page, so its words come in anew.
            .child(entering(col().key(format!("access-{page:?}"))).w_full().max_w(400.0).gap(18.0).children(words(s, page))))
        .child(col().w(cx.window_size().0 * 0.48).h_full().radius(18.0).fill(t.card).border(1.0, t.card_border)
            .shadow(8.0, 32.0, t.shadow_soft).padding(20.0).child(picture))
}

fn words(s: &State, page: AccessPage) -> Vec<El> {
    let t = theme();
    let kicker = |words: &str, color: Color| text(words.to_string()).font(hand(21.0)).color(color);
    let title = |words: &str| text(words.to_string()).font(heading(34.0)).color(t.text).wrap();
    let body = |words: String| text(words).font(type_::BODY).color(t.text_secondary).wrap();
    let hidden: Vec<&str> = s.protected.iter().filter(|f| !f.readable).map(|f| f.name).collect();
    let mut all = match page {
        AccessPage::Explain => vec![
            kicker("Welcome to Disk Timeline", accent().mix(t.text, 0.25)),
            col().gap(2.0).child(title("See everything that fills your disk"))
                .child(sketch(&UNDERLINE, 220.0, 16.0, accent(), s.progress())),
            body(format!("macOS hides private folders from apps, such as {}. Until you allow Full Disk Access, what grows there is missing from your timeline.", listed(&hidden))),
            col().gap(8.0)
                .child(promise("Nothing leaves your Mac"))
                .child(promise("Turn it off any time in System Settings")),
            row().gap(12.0).center_y()
                .child(main_button("access-allow", "Allow access", |s, _| s.ask_disk_access()))
                .child(side_button("access-later", "Not now", |s, _| s.close_access())),
        ],
        AccessPage::Waiting => {
            let mut all = vec![
                kicker("One switch to go", accent().mix(t.text, 0.25)),
                title("Turn on Disk Timeline"),
                body("System Settings is open at Full Disk Access. Find Disk Timeline in the list and switch it on. This page moves on by itself.".into()),
                row().gap(12.0).center_y()
                    .child(side_button("access-again", "Open Settings again", |s, _| s.ask_disk_access()))
                    .child(side_button("access-later", "Not now", |s, _| s.close_access())),
            ];
            if actions::bundle().is_some() {
                all.push(el().w_full().h(1.0).fill(t.card_border));
                all.push(body("Already on, and nothing happened? macOS may be waiting for the app to start again.".into()));
                all.push(row().child(side_button("access-reopen", "Quit and reopen", |s, tx| match actions::reopen() {
                    Ok(()) => tx.quit(),
                    Err(e) => s.error = Some(e),
                })));
            }
            all
        }
        AccessPage::Ready => vec![
            kicker("Access is on", shrank()),
            title("Every folder is in view"),
            body("Take a scan now. Each later one is compared with it, so you see what grew, and where.".into()),
            row().gap(12.0).center_y()
                .child(main_button("access-scan", "Scan now", |s, _| s.start_scan()))
                .child(side_button("access-later", "Later", |s, _| s.close_access())),
        ],
        AccessPage::Partly => vec![
            kicker("Some folders are in view", accent().mix(t.text, 0.25)),
            title("Good to go, with a few gaps"),
            body(format!("Still hidden: {}. Scans leave hidden folders out, so they never look like something that grew or went away.", listed(&hidden))),
            row().gap(12.0).center_y()
                .child(main_button("access-scan", "Scan now", |s, _| s.start_scan()))
                .child(side_button("access-allow", "Change access", |s, _| s.ask_disk_access()))
                .child(side_button("access-later", "Later", |s, _| s.close_access())),
        ],
    };
    if let Some(error) = &s.error {
        all.push(text(format!("Error: {error}")).font(type_::LABEL).color(t.text).wrap_anywhere());
    }
    all
}

/// "Trash", "Trash and Mail", "Trash, Mail and Safari".
fn listed(names: &[&str]) -> String {
    match names {
        [] => String::new(),
        [actions::TRASH] => "the Trash".into(),
        [one] => one.to_string(),
        [most @ .., last] => format!("{} and {last}", most.join(", ")),
    }
}

fn promise(words: &str) -> El {
    let t = theme();
    row().gap(10.0).center_y()
        .child(sketch(&CHECK, 16.0, 16.0, shrank(), 1.0))
        .child(text(words.to_string()).font(type_::BODY).color(t.text))
}

fn large(key: &str, label: &str, action: impl Fn(&mut State, &mut Tx) + 'static) -> El {
    pressable(row().key(key.to_string()).role("button").label(label.to_string()))
        .h(38.0).center_y().justify_center().radius(radius::MD)
        .on_press(move |s: &mut State, tx: &mut Tx| action(s, tx))
        .child(text(label.to_string()).font(type_::TITLE).color(theme().text))
}

fn main_button(key: &str, label: &str, action: impl Fn(&mut State, &mut Tx) + 'static) -> El {
    large(key, label, action).px(20.0).fill(accent()).hover_fill(accent().mix(Color::WHITE, 0.12)).shadow(4.0, 18.0, accent().alpha(0.35))
}

fn side_button(key: &str, label: &str, action: impl Fn(&mut State, &mut Tx) + 'static) -> El {
    large(key, label, action).px(14.0).fill(theme().control_off).hover_fill(raised())
}

fn disk_picture(s: &State, page: AccessPage, cx: &mut Cx<State>) -> El {
    let t = theme();
    let mut area = el().key("access-disk").w_full().grow(1.0).min_h(0.0);
    let hidden = s.protected.iter().filter(|f| !f.readable).count();
    // Unknown until the first layout, as on the treemap.
    if let Some([w, h]) = cx.layout_size("access-disk") {
        let shown = SHOWN.iter().map(|&(name, weight)| (name, weight, None));
        let asked = s.protected.iter().zip(HIDDEN).map(|(folder, weight)| (folder.name, weight, Some(folder.readable)));
        let mut tiles: Vec<_> = shown.chain(asked).collect();
        tiles.sort_by_key(|tile| std::cmp::Reverse(tile.1));
        let weights: Vec<u64> = tiles.iter().map(|tile| tile.1).collect();
        for (i, (&(name, _, readable), [x, y, w, h])) in tiles.iter().zip(treemap::layout(&weights, [0.0, 0.0, w, h])).enumerate() {
            area = area.child(tile(name, readable, HUES[i % HUES.len()], [x + 2.5, y + 2.5, (w - 5.0).max(1.0), (h - 5.0).max(1.0)]));
        }
    }
    let (note, color) = match page {
        AccessPage::Ready => ("nothing hides from you now".to_string(), shrank()),
        _ => (format!("{hidden} hidden from the app"), t.text_secondary),
    };
    col().w_full().h_full().gap(14.0)
        .child(row().w_full().center_y()
            .child(text("Your disk").font(type_::TITLE).color(t.text))
            .child(el().grow(1.0))
            .child(text(note).font(hand(18.0)).color(color)))
        .child(area)
        .child(text("An example. Real sizes come with your first scan.").font(type_::LABEL).color(t.text_secondary))
}

/// `readable` is None for a tile that was never hidden.
fn tile(name: &str, readable: Option<bool>, hue: u32, [x, y, w, h]: [f32; 4]) -> El {
    let t = theme();
    let open = readable != Some(false);
    let mut tile = entering(el().key(format!("disk-{name}-{open}"))).absolute(x, y).size(w, h).radius(10.0).motion(Spring::new(0.35, 0.0));
    tile = if open {
        tile.fill(Color::srgb(hue).mix(t.bg, 0.45))
    } else {
        tile.fill(t.bg).border(1.0, t.card_border).child(hatching(w, h))
    };
    let mut label = col().absolute(12.0, 10.0).w((w - 24.0).max(1.0)).gap(3.0)
        .child(text(name.to_string()).font(type_::TITLE).color(if open { t.text } else { t.text_secondary }).truncate());
    if readable == Some(true) && h > 56.0 {
        // A narrow tile has room for the words alone.
        let mark = (w > 100.0).then(|| sketch(&CHECK, 16.0, 16.0, t.text, 1.0));
        label = label.child(row().gap(6.0).center_y().children(mark).child(text("In view").font(type_::LABEL).color(t.text)));
    }
    tile = tile.child(label);
    if !open && w > 40.0 && h > 60.0 {
        tile = tile.child(el().absolute(w - 28.0, h - 28.0).size(16.0, 16.0).child(sketch(&LOCK, 16.0, 16.0, t.text_secondary, 1.0)));
    }
    tile
}

/// Slanting lines from edge to edge.
fn hatching(w: f32, h: f32) -> El {
    let (step, inset) = (12.0, 3.0);
    let (w, h) = ((w - 2.0 * inset).max(1.0), (h - 2.0 * inset).max(1.0));
    let mut path = String::new();
    let mut at = step;
    while at < w + h {
        path += &format!("M{:.1} {:.1} L{:.1} {:.1} ", (at - h).max(0.0), at.min(h), at.min(w), (at - w).max(0.0));
        at += step;
    }
    canvas(Shape::new().stroke_svg(&path, 1.0, LineCap::Round, Color::WHITE.alpha(0.05))).absolute(inset, inset).size(w, h)
}

/// The list in System Settings, with the switch to look for.
fn switch_picture(s: &State) -> El {
    let t = theme();
    let other = |wide: f32| {
        row().w_full().h(46.0).px(14.0).gap(12.0).center_y()
            .child(el().size(24.0, 24.0).radius(7.0).fill(t.indicator))
            .child(el().size(wide, 8.0).radius(4.0).fill(t.indicator))
            .child(el().grow(1.0))
            .child(switch(false))
    };
    let ours = row().w_full().h(56.0).px(14.0).gap(12.0).center_y().radius(12.0).fill(accent().alpha(0.16)).border(1.5, accent())
        .child(logo(28.0))
        .child(text("Disk Timeline").font(type_::TITLE).color(t.text))
        .child(el().grow(1.0))
        .child(switch(true));
    col().w_full().h_full().justify_center().gap(14.0)
        .child(text("Full Disk Access").font(heading(20.0)).color(t.text))
        .child(col().w_full().padding(6.0).gap(4.0).radius(16.0).fill(t.bg).border(1.0, t.card_border)
            .child(other(96.0)).child(ours).child(other(124.0)).child(other(74.0)))
        .child(row().w_full().justify_end().gap(8.0).center_y().px(8.0)
            .child(text("this one, switched on").font(hand(20.0)).color(t.text))
            .child(sketch(&ARROW, 52.0, 30.0, accent(), s.progress()).rotate(std::f32::consts::FRAC_PI_2)))
}

fn switch(on: bool) -> El {
    let knob = if on { 18.0 } else { 2.0 };
    el().size(38.0, 22.0).radius(11.0).fill(if on { shrank() } else { theme().control_off })
        .child(el().absolute(knob, 2.0).size(18.0, 18.0).radius(9.0).fill(Color::WHITE))
}

/// Stacked tiles, as on the app's icon.
fn logo(side: f32) -> El {
    let (gap, half) = (2.0, side / 2.0);
    let part = |x: f32, y: f32, w: f32, h: f32, hue: usize| el().absolute(x, y).size(w, h).radius(3.0).fill(Color::srgb(HUES[hue]));
    el().size(side, side)
        .child(part(0.0, 0.0, half - gap / 2.0, side, 0))
        .child(part(half + gap / 2.0, 0.0, half - gap / 2.0, half - gap / 2.0, 1))
        .child(part(half + gap / 2.0, half + gap / 2.0, half - gap / 2.0, half - gap / 2.0, 2))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folders_are_named_in_a_sentence() {
        assert_eq!(listed(&["Trash"]), "the Trash");
        assert_eq!(listed(&["Mail"]), "Mail");
        assert_eq!(listed(&["Trash", "Mail"]), "Trash and Mail");
        assert_eq!(listed(&["Trash", "Mail", "Safari"]), "Trash, Mail and Safari");
    }
}
