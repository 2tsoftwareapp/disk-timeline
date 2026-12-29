//! Controls shared by every part of the page.

use rune::{Color, El, Icon, LineCap, Shape, Spring, canvas, col, el, icon, row, text};
use rune::tok::{radius, type_};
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
