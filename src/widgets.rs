//! Controls shared by every part of the page.

use rune::{Color, El, Icon, LineCap, Shape, Spring, Tx, canvas, col, el, icon, row, text};
use rune::tok::{radius, type_};
use std::path::{MAIN_SEPARATOR_STR, Path, PathBuf};
use crate::state::State;
use crate::theme::{raised, theme, tween};

/// Pen strokes given as SVG paths, in points from the element's top left.
pub(crate) fn sketch(paths: &[&str], w: f32, h: f32, color: Color, drawn: f32) -> El {
    let shape = paths.iter().fold(Shape::new(), |shape, d| shape.stroke_svg(d, 2.0, LineCap::Round, color));
    canvas(shape.drawn(drawn)).size(w, h)
}

pub(crate) fn pressable(el: El) -> El {
    el.focusable(true).press_scale(0.96).press_motion(tween(0.1), tween(0.14)).hover_motion(tween(0.12), tween(0.16))
}

pub(crate) fn button(key: &str, label: &str, fill: Color, hover: Color, action: impl Fn(&mut State) + 'static) -> El {
    let t = theme();
    pressable(row().key(key.to_string()).role("button").label(label.to_string()))
        .h(26.0).px(10.0).center_y().justify_center().radius(radius::SM).fill(fill).hover_fill(hover)
        .on_press(move |s: &mut State| action(s))
        .child(text(label.to_string()).font(type_::LABEL).color(t.text))
}

pub(crate) fn quiet(key: &str, label: &str, action: impl Fn(&mut State) + 'static) -> El {
    button(key, label, theme().control_off, raised(), action)
}

/// A square button that shows an icon; `name` is its tooltip and accessible label.
pub(crate) fn icon_button(key: &str, name: &str, glyph: &'static Icon, action: impl Fn(&mut State) + 'static) -> El {
    let t = theme();
    pressable(row().key(key.to_string()).role("button").label(name.to_string()))
        .help(name.to_string()).size(30.0, 26.0).center_y().justify_center().radius(radius::SM)
        .hover_fill(raised())
        .on_press(move |s: &mut State| action(s))
        .child(icon(glyph, 14.0).color(t.text_secondary))
}

/// A file name may hold line breaks, which would push the rest of a row apart.
fn one_line(name: &str) -> String {
    name.replace(char::is_control, " ")
}

/// `name` for a button, which is as wide as its words. Keeps both ends: names that start the same
/// often differ at the end.
pub(crate) fn shorten(name: &str, most: usize) -> String {
    let name = one_line(name);
    let count = name.chars().count();
    if count <= most {
        return name;
    }
    let tail = most / 3;
    let start: String = name.chars().take(most - tail - 1).collect();
    let end: String = name.chars().skip(count - tail).collect();
    format!("{}…{}", start.trim_end(), end.trim_start())
}

/// `path` as it is written in a list, from "~" where it is in the home folder.
pub(crate) fn tilde(path: &Path, home: &Path) -> String {
    match path.strip_prefix(home) {
        Ok(rest) if rest.as_os_str().is_empty() => "~".into(),
        Ok(rest) => format!("~{MAIN_SEPARATOR_STR}{}", rest.display()),
        Err(_) => path.display().to_string(),
    }
}

/// A name or path that gives way in the middle: its end is the extension or the folder itself.
pub(crate) fn squeezed(words: String, tail: usize) -> El {
    text(one_line(&words)).truncate_middle_with(rune::MiddleTruncate::tail(tail))
}

/// Shows `path` in the file manager.
fn reveal(s: &mut State, path: &Path, tx: &mut Tx) {
    s.error = tx.reveal_path(path).err().map(|e| e.to_string());
}

pub(crate) fn reveal_icon(key: &str, name: &str, glyph: &'static Icon, path: PathBuf) -> El {
    icon_button(key, name, glyph, |_| {}).on_press(move |s: &mut State, tx: &mut Tx| reveal(s, &path, tx))
}

pub(crate) fn revealing(key: &str, path: PathBuf) -> El {
    quiet(key, "Show in folder", |_| {}).on_press(move |s: &mut State, tx: &mut Tx| reveal(s, &path, tx))
}

/// A segmented control. The highlight slides to the chosen segment.
pub(crate) fn segmented(
    key: &str,
    width: f32,
    chosen: Option<usize>,
    options: &[(&str, &str)],
    action: impl Fn(&mut State, usize) + Copy + 'static,
) -> El {
    let t = theme();
    let mut track = el().key(key.to_string()).size(width * options.len() as f32 + 4.0, 30.0)
        .radius(radius::MD).fill(t.control_track);
    if let Some(i) = chosen {
        track = track.child(
            el().key("thumb").absolute(2.0 + width * i as f32, 2.0).size(width, 26.0).radius(radius::SM)
                .fill(t.indicator).motion(Spring::new(0.3, 0.0)),
        );
    }
    let mut segments = row().absolute(2.0, 2.0);
    for (i, &(id, label)) in options.iter().enumerate() {
        let color = if chosen == Some(i) { t.text } else { t.text_secondary };
        segments = segments.child(
            pressable(row().key(id.to_string()).role("button").label(label.to_string()))
                .size(width, 26.0).center_y().justify_center().radius(radius::SM)
                .on_press(move |s: &mut State| action(s, i))
                .child(text(label.to_string()).font(type_::LABEL).color(color)),
        );
    }
    track.child(segments)
}

pub(crate) fn card() -> El {
    let t = theme();
    col().w_full().radius(14.0).fill(t.card).border(1.0, t.card_border).shadow(2.0, 10.0, t.shadow_soft)
}

/// Centres one element on its own line.
pub(crate) fn centred(el: El) -> El {
    row().w_full().justify_center().child(el)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_names_keep_both_ends() {
        assert_eq!(shorten("Downloads", 22), "Downloads");
        assert_eq!(shorten("Báo cáo tài chính tổng hợp quý bốn 2", 22), "Báo cáo tài ch…ý bốn 2");
        assert!((0..60).all(|n| shorten(&"é".repeat(n), 22).chars().count() <= 22));
        assert_eq!(shorten("two\nlines", 22), "two lines");
    }

    #[test]
    fn paths_start_at_home() {
        let home = Path::new("/Users/me");
        assert_eq!(["/Users/me", "/Users/me/a/b", "/Users/mean"].map(|p| tilde(Path::new(p), home)), ["~", if cfg!(windows) { r"~\a/b" } else { "~/a/b" }, "/Users/mean"]);
    }
}
