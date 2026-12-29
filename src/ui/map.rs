//! The treemap.

use rune::{Color, Cx, El, Spring, col, el, row, text};
use rune::tok::{radius, type_};
use crate::treemap;
use crate::state::State;
use crate::ui::menu::{On, with_menu};
use crate::theme::{HUES, delta_color, signed, size, theme, tween};

pub(crate) const TILES: usize = 40;

/// Tiles sized by what each directory holds now, one colour per directory, marked when it changed.
pub(crate) fn map(s: &State, cx: &mut Cx<State>) -> El {
    let t = theme();
    let mut area = el().key("map").w_full().h_full();
    // Unknown until the first layout. Drawing at a guess would make the tiles jump.
    let Some([w, h]) = cx.layout_size("map") else { return area };
    let mut shown: Vec<usize> = (0..s.items.len()).filter(|&i| s.items[i].change.new > 0).collect();
    shown.sort_by_key(|&i| std::cmp::Reverse(s.items[i].change.new));
    // Smaller ones would be slivers.
    shown.truncate(TILES);
    let weights: Vec<u64> = shown.iter().map(|&i| s.items[i].change.new).collect();
    for (&i, [x, y, w, h]) in shown.iter().zip(treemap::layout(&weights, [0.0, 0.0, w, h])) {
        let c = &s.items[i].change;
        let dir = c.dir;
        // By directory, not by rank, so a folder keeps its colour from scan to scan. The dark
        // background is mixed in to keep white text readable.
        let fill = dir.map_or(t.control_off, |id| Color::srgb(HUES[id.rem_euclid(HUES.len() as i64) as usize]).mix(t.bg, 0.55));
        let arrow = match c.delta().signum() {
            1 => "▲ ",
            -1 => "▼ ",
            _ => "",
        };
        let change = format!("{arrow}{}", signed(c.delta()));
        let about = format!("{} · {} · {}", c.name, size(c.new), signed(c.delta()));
        let mut tile = col().key(format!("tile-{}", s.items[i].key)).absolute(x + 1.5, y + 1.5)
            .size((w - 3.0).max(1.0), (h - 3.0).max(1.0)).padding(6.0).gap(2.0).radius(radius::SM).fill(fill)
            .help(about)
            .hover_brightness(1.2).hover_motion(tween(0.1), tween(0.16))
            .motion(Spring::new(0.35, 0.0))
            .press_scale(0.98)
            .on_press(move |s: &mut State| {
                if let Some(i) = s.index(dir) {
                    s.open_dir(i);
                }
            });
        // Room for the change on its own dark chip, where its colour reads on any tile.
        let chip = c.delta() != 0 && w > 110.0 && h > 70.0;
        if w > 70.0 && h > 40.0 {
            let detail = if c.delta() == 0 || chip { size(c.new) } else { format!("{} · {change}", size(c.new)) };
            tile = tile
                .child(text(c.name.clone()).font(type_::TITLE).color(t.text).truncate())
                .child(text(detail).font(type_::LABEL).color(t.text).truncate());
            if chip {
                tile = tile.child(row().child(row().px(6.0).h(18.0).center_y().radius(radius::SM).fill(t.bg)
                    .child(text(change).font(type_::LABEL).color(delta_color(c.delta())))));
            }
        } else if c.delta() != 0 && w > 18.0 && h > 18.0 {
            tile = tile.child(el().absolute(4.0, 4.0).size(8.0, 8.0).radius(4.0)
                .fill(delta_color(c.delta())).border(1.5, t.bg));
        }
        area = area.child(with_menu(tile, On::Dir(dir)));
    }
    area
}
