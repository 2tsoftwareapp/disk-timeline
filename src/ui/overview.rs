//! Every watched folder at a glance, and what grew out of the ordinary.

use rune::{El, LineCap, ScrollSpec, Shape, canvas, col, el, row, text};
use rune::tok::{radius, type_};
use std::path::MAIN_SEPARATOR_STR;
use crate::calendar;
use crate::insights::{Insight, Insights};
use crate::state::State;
use crate::state::overview::Watched;
use crate::theme::{accent, delta_color, entering, heading, raised, signed, size, theme};
use crate::ui::header::forecast;
use crate::ui::waiting;
use crate::widgets::{pressable, squeezed, tilde};

fn name(s: &State, folder: &Watched) -> String {
    if folder.root == s.home { "Home".into() } else { folder.root.file_name().unwrap_or(folder.root.as_os_str()).to_string_lossy().into_owned() }
}

/// The size over the last scans, without numbers: the page of the folder has those.
fn sparkline(sizes: &[u64], w: f32, h: f32) -> El {
    let (low, high) = (sizes.iter().min().copied().unwrap_or(0), sizes.iter().max().copied().unwrap_or(0));
    let mut path = String::new();
    for (i, bytes) in sizes.iter().enumerate() {
        let x = 2.0 + (w - 4.0) * i as f32 / (sizes.len() - 1).max(1) as f32;
        let share = if high > low { (bytes - low) as f32 / (high - low) as f32 } else { 0.5 };
        path += &format!("{}{x:.1} {:.1} ", if i == 0 { "M" } else { "L" }, 2.0 + (h - 4.0) * (1.0 - share));
    }
    canvas(Shape::new().stroke_svg(&path, 2.0, LineCap::Round, accent())).size(w, h)
}

fn folder_card(s: &State, i: usize, folder: &Watched) -> El {
    let t = theme();
    let label = |words: String| text(words).font(type_::LABEL).color(t.text_secondary);
    let root = folder.root.clone();
    let mut numbers = col().grow(1.0).min_w(0.0).gap(2.0);
    if let Some(last) = &folder.last {
        numbers = numbers.child(text(size(last.total)).font(heading(30.0)).color(t.text).nowrap());
        numbers = numbers.child(match &folder.change {
            Some((delta, day)) => row().gap(5.0).center_y()
                .child(text(signed(*delta)).font(type_::TITLE).color(delta_color(*delta)).nowrap())
                .child(label(format!("since {}", calendar::short(day)))),
            None => label("1 scan so far".into()),
        });
    } else {
        numbers = numbers.child(text("Not scanned yet").font(heading(20.0)).color(t.text_secondary));
    }
    let mut middle = row().w_full().gap(12.0).center_y().child(numbers);
    if folder.sizes.len() > 1 {
        middle = middle.child(sparkline(&folder.sizes, 120.0, 44.0));
    }
    let disk = folder.free.map_or("Disk not connected".into(), |free| match folder.last {
        Some(_) => format!("{} free, {}", size(free), forecast(&folder.forecast)),
        None => format!("{} free", size(free)),
    });
    pressable(col().key(format!("watched-{i}")).role("button").label(name(s, folder)))
        .press_scale(0.985)
        .flex_basis(340.0).grow(1.0).min_w(300.0).padding(16.0).gap(10.0).radius(14.0).fill(t.card).hover_fill(raised().alpha(0.6)).border(1.0, t.card_border)
        .on_press(move |s: &mut State| s.open_watched(root.clone()))
        .child(col().w_full().gap(1.0)
            .child(squeezed(name(s, folder), 10).font(type_::TITLE).color(t.text))
            .child(squeezed(tilde(&folder.root, &s.home), 20).font(type_::LABEL).color(t.text_secondary).help(folder.root.to_string_lossy().into_owned())))
        .child(middle)
        .child(label(disk).truncate())
}

/// "usually −20.0 MB to +60.0 MB a day".
fn usual(insight: &Insight) -> String {
    match insight.usual {
        (low, high) if size(low.unsigned_abs()) == size(high.unsigned_abs()) && low.signum() == high.signum() => {
            if high == 0 { "usually does not change".into() } else { format!("usually {} a day", signed(high)) }
        }
        (low, high) => format!("usually {} to {} a day", signed(low), signed(high)),
    }
}

fn insight_line(s: &State, folder: &Watched, insight: &Insight) -> El {
    let t = theme();
    let names: Vec<&str> = insight.chain.iter().map(|c| c.1.as_str()).collect();
    let (last, above) = names.split_last().map_or(("", String::new()), |(last, above)| (*last, above.join(MAIN_SEPARATOR_STR)));
    let place = if above.is_empty() { name(s, folder) } else { format!("{}{MAIN_SEPARATOR_STR}{above}", name(s, folder)) };
    let (root, target) = (folder.root.clone(), insight.clone());
    pressable(row().key(format!("insight-{}-{}", insight.new, insight.chain.last().map_or(0, |c| c.0))).role("button").label(names.join(MAIN_SEPARATOR_STR)))
        .press_scale(0.99)
        .w_full().px(14.0).py(10.0).gap(16.0).center_y().radius(radius::MD).fill(t.card).hover_fill(raised().alpha(0.6))
        .on_press(move |s: &mut State| s.open_insight(root.clone(), &target))
        .child(col().grow(1.0).min_w(0.0).gap(1.0)
            .child(squeezed(last.to_string(), 12).font(type_::BODY).color(t.text))
            .child(squeezed(place, 28).font(type_::LABEL).color(t.text_secondary)))
        .child(col().gap(1.0).items_end()
            .child(text(format!("{} on {}", signed(insight.grew), calendar::short(&insight.day))).font(type_::TITLE).color(delta_color(insight.grew)).nowrap())
            .child(text(usual(insight)).font(type_::LABEL).color(t.text_secondary).nowrap()))
}

pub(crate) fn overview(s: &State) -> El {
    let t = theme();
    if s.watched.is_empty() {
        return waiting(s, if s.surveying.is_some() { "Reading the history…" } else { "Nothing to show" }, String::new());
    }
    let mut cards = row().key("watched").w_full().flex_wrap().gap(12.0);
    for (i, folder) in s.watched.iter().enumerate() {
        cards = cards.child(folder_card(s, i, folder));
    }
    let mut unusual: Vec<(&Watched, &Insight)> = Vec::new();
    let mut waiting_days: Option<usize> = None;
    for folder in &s.watched {
        match &folder.insights {
            Insights::Found(found) => unusual.extend(found.iter().map(|i| (folder, i))),
            Insights::Waiting(days) => waiting_days = Some(waiting_days.map_or(*days, |d| d.min(*days))),
        }
    }
    unusual.sort_by(|a, b| b.1.day.cmp(&a.1.day).then_with(|| b.1.grew.cmp(&a.1.grew)));
    let ready = s.watched.iter().any(|f| matches!(f.insights, Insights::Found(_)));
    let words = match waiting_days {
        Some(1) if !ready => "Needs 1 more day of scans to know what is usual.".to_string(),
        Some(days) if !ready => format!("Needs {days} more days of scans to know what is usual."),
        _ if unusual.is_empty() => "Nothing in the last 7 days.".to_string(),
        _ => "Folders that gained over 1 GB in a day, well beyond what they usually do. Last 7 days.".to_string(),
    };
    let mut lines = col().w_full().gap(4.0);
    for (folder, insight) in unusual {
        lines = lines.child(insight_line(s, folder, insight));
    }
    entering(col().key("overview").w_full().grow(1.0).min_h(0.0).scroll(ScrollSpec::default()))
        .child(col().w_full().gap(12.0)
            .child(cards)
            .child(el().h(6.0))
            .child(col().w_full().gap(2.0)
                .child(text("Unusual growth").font(heading(18.0)).color(t.text))
                .child(text(words).font(type_::LABEL).color(t.text_secondary)))
            .child(lines))
}
