//! Colours, fonts, pen strokes and how numbers are written.

use rune::{Color, Curve, Easing, El, Family, HelpLook, TextStyle, Transition, oklch};
use rune::tok;

pub(crate) const ROW_H: f32 = 44.0;

pub(crate) fn size(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let (mut value, mut unit) = (bytes as f64, 0);
    while value >= 1024.0 && unit < 4 {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 { format!("{bytes} B") } else { format!("{value:.1} {}", UNITS[unit]) }
}

pub(crate) fn signed(delta: i64) -> String {
    let sign = match delta.signum() {
        1 => "+",
        -1 => "−",
        _ => "",
    };
    format!("{sign}{}", size(delta.unsigned_abs()))
}

pub(crate) fn tween(seconds: f32) -> Curve {
    Curve::tween(seconds, Easing::EASE_OUT)
}

/// Fade and rise into place. Leaving is immediate, so nothing stale can be pressed.
pub(crate) fn entering(el: El) -> El {
    let enter = Transition::offset(0.0, 8.0).combined(Transition::opacity());
    el.transition(Transition::asymmetric(enter, Transition::none())).transition_motion(tween(0.18), tween(0.1))
}

pub(crate) fn accent() -> Color {
    Color::srgb(0x336cfa)
}

pub(crate) fn grew() -> Color {
    tok::accent(3, true)
}

pub(crate) fn shrank() -> Color {
    tok::accent(4, true)
}

pub(crate) fn danger() -> Color {
    oklch(0.58, 0.2, 25.0)
}

/// Near-black surfaces, off-white text. The rest stays the library's dark theme.
pub(crate) fn theme() -> tok::Theme {
    tok::Theme {
        bg: Color::srgb(0x141416),
        card: Color::srgb(0x1d1d1f),
        card_border: Color::WHITE.alpha(0.08),
        text: Color::srgb(0xf5f5f7),
        text_secondary: Color::srgb(0xa1a1a6),
        control_track: Color::srgb(0x222225),
        control_off: Color::srgb(0x2c2c30),
        indicator: Color::srgb(0x3d3d43),
        ..tok::theme(true)
    }
}

/// Tooltips drawn by the app, in its own colours.
pub(crate) fn tooltip() -> HelpLook {
    let t = theme();
    HelpLook { fill: t.control_off, ink: t.text, ring: Some((1.0, t.card_border)), radius: tok::radius::SM, ..HelpLook::system(true) }
}

/// The theme's own hover tint is too faint to see on a dark card.
pub(crate) fn raised() -> Color {
    Color::srgb(0x36363b)
}

pub(crate) const GEIST: &[u8] = include_bytes!("../assets/fonts/Geist.ttf");

pub(crate) const HAND: &[u8] = include_bytes!("../assets/fonts/PatrickHand.ttf");

/// Margin notes only: numbers and buttons stay in the plain fonts.
pub(crate) fn hand(size: f32) -> TextStyle {
    TextStyle::new(size, 400.0).family(Family::Named("Patrick Hand"))
}

pub(crate) const UNDERLINE: [&str; 2] = ["M6 8 C 60 2 130 11 214 4", "M40 13 C 90 9 140 13 186 10"];

pub(crate) const ARROW: [&str; 2] = ["M47 26 C 38 14 22 10 5 13", "M14 5 L4 13 L15 20"];

pub(crate) const EMPTY: [&str; 7] = [
    "M12 24 C 12 18 15 16 20 16 L44 15 L54 26 L101 25 C 108 25 111 29 110 35 L107 77 C 107 82 104 84 99 83 L21 85 C 15 85 12 82 12 76 Z",
    "M44 51 L44 56",
    "M76 50 L76 55",
    "M49 66 Q 60 74 71 65",
    "M112 12 L120 4",
    "M116 22 L126 20",
    "M102 8 L103 0",
];

/// Headings and big numbers. Inter, the built-in font, sets everything else.
pub(crate) fn heading(size: f32) -> TextStyle {
    TextStyle { tracking: -size * 0.02, ..TextStyle::new(size, 600.0).family(Family::Named("Geist")) }
}

/// Hottest first. Rows are sorted by growth, so the colour says where a row ranks.
const HEAT: [u32; 5] = [0xff5c5c, 0xff8a3d, 0xffb627, 0xe9d44c, 0xb9a98a];

pub(crate) fn heat(rank: usize) -> Color {
    Color::srgb(HEAT[rank.min(HEAT.len() - 1)])
}

pub(crate) fn delta_color(delta: i64) -> Color {
    match delta.signum() {
        1 => grew(),
        -1 => shrank(),
        _ => theme().text_secondary,
    }
}

/// Eight hues stepped for a dark surface. They only tell tiles apart: the name is on the tile.
pub(crate) const HUES: [u32; 8] = [0x338ced, 0xe76624, 0x00a888, 0xd28e05, 0xe24d8b, 0x0aac23, 0x9887ef, 0xeb6263];
