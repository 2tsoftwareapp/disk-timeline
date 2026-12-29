//! Disk Timeline: what grew between two scans.
//! `disk-timeline` opens the window; `disk-timeline scan [DIR]` records one scan and exits.

#![forbid(unsafe_code)]

mod actions;
mod calendar;
mod db;
mod icons;
mod scan;
mod tray;
mod treemap;

use rune::tok::{self, radius, type_};
use rune::{Family, Icon, LineCap, Shape, canvas, icon};
use rune::{
    Align, AppSpec, Color, Curve, Cx, Cycle, Easing, El, ScrollSpec, Side, Spring, TextStyle, Transition, Tx, Waker, col, el, oklch, row,
    text,
};
use std::borrow::Cow;
use std::collections::HashSet;
use std::os::unix::fs::MetadataExt;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

const ROW_H: f32 = 44.0;

#[derive(Clone)]
struct Item {
    key: String,
    change: db::Change,
    /// Only in the hot list: the way down from the root to this directory.
    chain: Vec<(i64, String)>,
    rebuildable: bool,
}

#[derive(Default, Clone, Copy, PartialEq)]
enum View {
    #[default]
    List,
    Map,
    /// Where the growth sits, across all levels.
    Hot,
}

/// The open date range dropdown. It edits a draft that only "Apply" or a preset commits.
struct Picker {
    /// The left one of the two months on screen.
    year: i32,
    month: u32,
    from: String,
    /// None between the first and the second press of a new range.
    to: Option<String>,
    /// The day under the pointer, to preview the range before the second press.
    hover: Option<String>,
}

impl Picker {
    /// The range to paint, in date order.
    fn shown(&self) -> (&str, &str) {
        let from = self.from.as_str();
        let to = self.to.as_deref().or(self.hover.as_deref()).unwrap_or(from);
        if from <= to { (from, to) } else { (to, from) }
    }
}

#[derive(Default)]
struct State {
    db_path: PathBuf,
    root: PathBuf,
    home: PathBuf,
    /// Every watched folder, home first.
    roots: Vec<PathBuf>,
    /// The folder chooser, while it is open.
    choosing: Option<Receiver<Result<Option<PathBuf>, String>>>,
    scans: Vec<db::Scan>,
    /// Indices into `scans`.
    old: usize,
    new: usize,
    view: View,
    /// The directory whose trash button was pressed once.
    confirm: Option<i64>,
    /// Moved to the trash since the scans on screen were taken.
    trashed: HashSet<i64>,
    /// The preset the two scans on screen came from.
    preset: Option<i64>,
    /// The preset that asked for more history than there is.
    short: Option<i64>,
    /// The date range picker, while it is open.
    picker: Option<Picker>,
    /// From the root down to the directory on screen.
    trail: Vec<(i64, String)>,
    items: Vec<Item>,
    largest: u64,
    error: Option<String>,
    scanning: Option<Receiver<Result<(), String>>>,
    /// Bytes the running scan has counted, and what the last one of that folder found.
    progress: Arc<AtomicU64>,
    walked: u64,
    expected: Option<u64>,
    /// Free and total bytes of the disk the folder on screen is on.
    space: Option<(u64, u64)>,
    trash: Vec<actions::TrashItem>,
    measuring: Option<Receiver<Result<Vec<actions::TrashItem>, String>>>,
    /// The trash list takes the place of the page.
    show_trash: bool,
    /// The last "Biggest growth" answer and the scan pair it is for.
    hot: Option<((i64, i64), Vec<Item>)>,
    /// The one being computed off the UI thread.
    growing: Option<((i64, i64), Receiver<Result<Vec<Item>, String>>)>,
    /// When the empty trash button was first pressed.
    confirm_empty: Option<Instant>,
    emptying: Option<Receiver<Result<(), String>>>,
    /// Which rows the list keeps, an index into `FILTERS`.
    filter: usize,
    waker: Option<Waker>,
    /// The heading font has been handed to the text system.
    fonted: bool,
    /// When the running entrance animation began.
    intro: Option<Instant>,
    /// The pair of scans the last entrance animation was for.
    played: Option<(i64, i64)>,
}

const INTRO: f32 = 0.7;

impl State {
    fn load() -> Self {
        let root = std::env::var_os("DISK_TIMELINE_ROOT").map(PathBuf::from).unwrap_or_else(db::home);
        let root = root.canonicalize().unwrap_or(root);
        let db_path = db::default_path();
        let mut s = State { db_path, home: root.clone(), root, ..State::default() };
        let roots = db::roots(&s.db_path, &s.home);
        s.reload();
        match roots {
            Ok(roots) => s.roots = roots,
            Err(e) => s.error = Some(format!("roots: {e}")),
        }
        s
    }

    /// Replays the entrance: the number counts up, the pen strokes draw, the rows fade in.
    fn play(&mut self) {
        let Some(wake) = self.waker.clone() else { return };
        self.intro = Some(Instant::now());
        std::thread::spawn(move || {
            // A little past the end, so the last frame is the finished one.
            for _ in 0..=(INTRO * 60.0) as u32 + 2 {
                std::thread::sleep(Duration::from_millis(17));
                wake();
            }
        });
    }

    /// How far the entrance has got, from 0 to 1, fast first.
    fn progress(&self) -> f32 {
        let t = self.intro.map_or(1.0, |at| (at.elapsed().as_secs_f32() / INTRO).min(1.0));
        1.0 - (1.0 - t).powi(3)
    }

    fn switch_root(&mut self, root: PathBuf) {
        self.root = root;
        self.show_trash = false;
        self.trail.clear();
        self.picker = None;
        self.error = None;
        self.reload();
    }

    fn choose_folder(&mut self) {
        if self.choosing.is_some() {
            return;
        }
        let (send, receive) = channel();
        let waker = self.waker.clone();
        std::thread::spawn(move || {
            // The window may already be closed.
            let _ = send.send(actions::pick_folder());
            if let Some(wake) = waker {
                wake();
            }
        });
        self.choosing = Some(receive);
    }

    /// Starts watching `folder`, shows it, and scans it if it has no history.
    fn add_root(&mut self, folder: PathBuf) {
        let folder = match folder.canonicalize() {
            Ok(folder) => folder,
            Err(e) => return self.error = Some(format!("{}: {e}", folder.display())),
        };
        let mut roots = self.roots.clone();
        if !roots.contains(&folder) {
            roots.push(folder.clone());
            if let Err(e) = db::save_roots(&self.db_path, &roots) {
                return self.error = Some(format!("roots: {e}"));
            }
            self.roots = roots;
        }
        self.switch_root(folder);
        if self.scans.is_empty() {
            self.start_scan();
        }
    }

    /// Stops the daily scan of the folder on screen. Its history stays in the database.
    fn remove_root(&mut self) {
        let mut roots = self.roots.clone();
        roots.retain(|r| *r != self.root || *r == self.home);
        match db::save_roots(&self.db_path, &roots) {
            Ok(()) => {
                self.roots = roots;
                self.switch_root(self.home.clone());
            }
            Err(e) => self.error = Some(format!("roots: {e}")),
        }
    }

    fn set_view(&mut self, view: View) {
        self.view = view;
        self.refresh();
    }

    fn measure_trash(&mut self) {
        let (send, receive) = channel();
        let (home, waker) = (self.home.clone(), self.waker.clone());
        std::thread::spawn(move || {
            let _ = send.send(actions::trash_items(&home));
            if let Some(wake) = waker {
                wake();
            }
        });
        self.measuring = Some(receive);
    }

    fn toggle_trash(&mut self) {
        self.show_trash = !self.show_trash;
        self.confirm_empty = None;
        self.picker = None;
        if self.show_trash {
            // Other programs trash things too.
            self.measure_trash();
        }
    }

    /// The first press asks, the second deletes for good.
    fn empty_trash(&mut self) {
        if self.emptying.is_some() {
            return;
        }
        match self.confirm_empty {
            None => return self.confirm_empty = Some(Instant::now()),
            // The second button is under the same pointer, so a double click must not answer it.
            Some(asked) if asked.elapsed() < Duration::from_secs(1) => return,
            Some(_) => self.confirm_empty = None,
        }
        let (send, receive) = channel();
        let waker = self.waker.clone();
        std::thread::spawn(move || {
            let _ = send.send(actions::empty_trash());
            if let Some(wake) = waker {
                wake();
            }
        });
        self.emptying = Some(receive);
    }

    /// Re-reads the scan list and jumps to the latest two.
    fn reload(&mut self) {
        // A disk that cannot be measured only loses its bar.
        self.space = actions::disk_space(&self.root).ok();
        let root = self.root.to_string_lossy().into_owned();
        let found = db::open(&self.db_path).and_then(|db| Ok((db::scans(&db, &root)?, db::root_dir(&db, &root)?)));
        match found {
            Ok((scans, top)) => {
                self.scans = scans;
                self.new = self.scans.len().saturating_sub(1);
                self.old = self.new.saturating_sub(1);
                self.short = None;
                self.preset = None;
                if self.trail.is_empty() {
                    self.trail.extend(top.map(|id| (id, root)));
                }
                self.refresh();
            }
            Err(e) => self.error = Some(e.to_string()),
        }
    }

    /// Recomputes the rows for the current directory and pair of scans.
    fn refresh(&mut self) {
        self.items.clear();
        self.confirm = None;
        self.confirm_empty = None;
        self.largest = 0;
        let (Some(&(dir, _)), true) = (self.trail.last(), self.scans.len() > 1) else { return };
        let (old, new) = (self.scans[self.old].id, self.scans[self.new].id);
        if self.played != Some((old, new)) && self.waker.is_some() {
            self.played = Some((old, new));
            self.play();
        }
        let root = self.root.to_string_lossy().into_owned();
        let hot = self.view == View::Hot;
        let grew = self.scans[self.new].total as i64 - self.scans[self.old].total as i64;
        let cached = self.hot.as_ref().filter(|h| hot && h.0 == (old, new)).map(|h| h.1.clone());
        let missing = hot && cached.is_none();
        let found = db::open(&self.db_path).and_then(|db| {
            // The timer may have pruned a selected scan while the window was open.
            let kept = db::scans(&db, &root)?;
            if [old, new].iter().any(|id| kept.iter().all(|s| s.id != *id)) {
                return Ok(None);
            }
            if hot {
                return Ok(Some(cached.unwrap_or_default()));
            }
            let row = |change: db::Change| Item {
                key: change.dir.map_or("files".into(), |d| d.to_string()),
                change,
                chain: Vec::new(),
                rebuildable: false,
            };
            Ok(Some(db::changes(&db, dir, old, new)?.into_iter().map(row).collect::<Vec<_>>()))
        });
        match found {
            Ok(None) => self.reload(),
            Ok(Some(items)) => {
                self.items = items;
                // The treemap reads the same rows and shows sizes, so only the list is filtered.
                if self.view == View::List {
                    let filter = self.filter;
                    self.items.retain(|i| match filter {
                        1 => i.change.delta() != 0,
                        2 => i.change.delta() > 0,
                        3 => i.change.delta() < 0,
                        _ => true,
                    });
                    if filter == 3 {
                        self.items.sort_by_key(|i| i.change.delta());
                    }
                }
                for i in 0..self.items.len() {
                    if self.items[i].change.dir.is_some() && self.items[i].change.new > 0 {
                        self.items[i].rebuildable = actions::rebuildable(&self.path(i));
                    }
                }
                self.largest = self.items.iter().map(|i| i.change.delta().unsigned_abs()).max().unwrap_or(0);
                if missing {
                    self.compute_hot((old, new), grew);
                }
            }
            Err(e) => self.error = Some(e.to_string()),
        }
    }

    /// Reads every directory of a scan, too slow for the frame that switches the tab.
    fn compute_hot(&mut self, pair: (i64, i64), grew: i64) {
        if self.growing.as_ref().is_some_and(|g| g.0 == pair) {
            return;
        }
        let (send, receive) = channel();
        let (db_path, waker) = (self.db_path.clone(), self.waker.clone());
        std::thread::spawn(move || {
            let found = db::open(&db_path)
                .and_then(|db| Ok(db::growth(&db, pair.0, pair.1, grew)?.into_iter().map(hot_item).collect()))
                .map_err(|e| e.to_string());
            // A newer pair may have replaced this one, or the window closed.
            let _ = send.send(found);
            if let Some(wake) = waker {
                wake();
            }
        });
        self.growing = Some((pair, receive));
    }

    fn start_scan(&mut self) {
        if self.scanning.is_some() {
            return;
        }
        let (send, receive) = channel();
        let (db_path, root, waker) = (self.db_path.clone(), self.root.clone(), self.waker.clone());
        let progress = self.progress.clone();
        progress.store(0, Ordering::Relaxed);
        self.walked = 0;
        self.expected = self.scans.last().map(|s| s.total);
        std::thread::spawn(move || {
            let result = db::record(&db_path, &root, &mut |bytes| {
                progress.store(bytes, Ordering::Relaxed);
                if let Some(wake) = &waker {
                    wake();
                }
            })
            .map_err(|e| e.to_string());
            // The window may already be closed.
            let _ = send.send(result);
            if let Some(wake) = waker {
                wake();
            }
        });
        self.error = None;
        self.scanning = Some(receive);
    }

    /// Compares the latest scan with the one taken closest to `days` before it.
    fn preset(&mut self, days: i64) {
        if self.scans.len() < 2 {
            return;
        }
        let taken: Vec<i64> = self.scans.iter().map(|s| s.taken).collect();
        self.preset = Some(days);
        (self.old, self.new) = (closest(&taken, days), taken.len() - 1);
        self.short = (taken[0] > taken[self.new] - days * 86400 + 43200).then_some(days);
        self.refresh();
    }

    /// Handlers hold a directory, not a row number, so a press never lands on whatever
    /// took its row since it was drawn.
    fn index(&self, dir: Option<i64>) -> Option<usize> {
        self.items.iter().position(|item| item.change.dir == dir)
    }

    /// Where row `i` is on disk.
    fn path(&self, i: usize) -> PathBuf {
        let mut path = self.root.clone();
        if self.view == View::Hot {
            path.extend(self.items[i].chain.iter().map(|(_, name)| name));
            return path;
        }
        path.extend(self.trail.iter().skip(1).map(|(_, name)| name));
        if self.items[i].change.dir.is_some() {
            path.push(&self.items[i].change.name);
        }
        path
    }

    fn show(&mut self, i: usize) {
        self.error = actions::open(&self.path(i)).err();
    }

    /// The first press asks, the second moves the directory to the trash.
    fn trash(&mut self, i: usize) {
        let Some(id) = self.items.get(i).and_then(|item| item.change.dir) else { return };
        if self.confirm != Some(id) {
            self.confirm = Some(id);
            return;
        }
        self.confirm = None;
        match actions::trash(&self.path(i)) {
            Ok(()) => {
                self.trashed.insert(id);
                self.error = None;
                self.measure_trash();
            }
            Err(e) => self.error = Some(e),
        }
    }

    fn open_dir(&mut self, i: usize) {
        let Some(item) = self.items.get(i) else { return };
        let Some(id) = item.change.dir else { return };
        if self.view == View::Hot {
            self.trail.truncate(1);
            self.trail.extend(item.chain.iter().cloned());
            self.view = View::List;
        } else {
            self.trail.push((id, item.change.name.clone()));
        }
        self.refresh();
    }

    fn open_picker(&mut self) {
        let (Some(old), Some(new)) = (self.scans.get(self.old), self.scans.get(self.new)) else { return };
        // The newer end goes in the right-hand month.
        let Some((year, month)) = calendar::month_of(&new.day) else { return };
        let (year, month) = calendar::shift(year, month, -1);
        self.picker = Some(Picker { year, month, from: old.day.clone(), to: Some(new.day.clone()), hover: None });
    }

    fn turn_month(&mut self, by: i32) {
        if let Some(picker) = &mut self.picker {
            (picker.year, picker.month) = calendar::shift(picker.year, picker.month, by);
        }
    }

    /// A press completes a range in progress, and otherwise starts a new one.
    fn pick(&mut self, day: String) {
        let Some(picker) = &mut self.picker else { return };
        if picker.to.is_none() {
            picker.to = Some(day);
        } else {
            (picker.from, picker.to, picker.hover) = (day, None, None);
        }
    }

    fn preview(&mut self, day: &str) {
        if let Some(picker) = &mut self.picker {
            picker.hover = Some(day.to_string());
        }
    }

    /// The two scans the draft would compare, if it has two to compare.
    fn drafted(&self) -> Option<(usize, usize)> {
        let picker = self.picker.as_ref()?;
        let days: Vec<&str> = self.scans.iter().map(|s| s.day.as_str()).collect();
        calendar::scans_between(&days, &picker.from, picker.to.as_deref().unwrap_or(&picker.from))
    }

    fn apply(&mut self) {
        let Some((old, new)) = self.drafted() else { return };
        (self.old, self.new) = (old, new);
        self.picker = None;
        self.short = None;
        self.preset = None;
        self.refresh();
    }
}

fn hot_item(hot: db::Hot) -> Item {
    let dir = hot.chain.last().map(|c| c.0);
    let names: Vec<&str> = hot.chain.iter().map(|c| c.1.as_str()).collect();
    // The middle is what can be spared: the last names say what the folder is.
    let name = match names.as_slice() {
        [] => "Spread over many small folders".to_string(),
        [first, _, .., parent, last] if names.join("/").chars().count() > 56 => format!("{first}/…/{parent}/{last}"),
        _ => names.join("/"),
    };
    Item {
        key: format!("hot-{}", dir.unwrap_or(0)),
        change: db::Change { dir, name, old: hot.size.saturating_sub(hot.grew), new: hot.size, partial: hot.partial },
        chain: hot.chain,
        rebuildable: false,
    }
}

/// Index of the scan, other than the last, taken closest to `days` before the last one.
/// `taken` is oldest first and holds at least two.
fn closest(taken: &[i64], days: i64) -> usize {
    let last = taken.len() - 1;
    let target = taken[last] - days * 86400;
    (0..last).min_by_key(|&i| (taken[i] - target).abs()).unwrap_or(0)
}

fn size(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let (mut value, mut unit) = (bytes as f64, 0);
    while value >= 1024.0 && unit < 4 {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 { format!("{bytes} B") } else { format!("{value:.1} {}", UNITS[unit]) }
}

fn signed(delta: i64) -> String {
    let sign = match delta.signum() {
        1 => "+",
        -1 => "−",
        _ => "",
    };
    format!("{sign}{}", size(delta.unsigned_abs()))
}

fn tween(seconds: f32) -> Curve {
    Curve::tween(seconds, Easing::EASE_OUT)
}

/// Fade and rise into place. Leaving is immediate, so nothing stale can be pressed.
fn entering(el: El) -> El {
    let enter = Transition::offset(0.0, 8.0).combined(Transition::opacity());
    el.transition(Transition::asymmetric(enter, Transition::none())).transition_motion(tween(0.18), tween(0.1))
}

fn accent() -> Color {
    Color::srgb(0x336cfa)
}

fn grew() -> Color {
    tok::accent(3, true)
}

fn shrank() -> Color {
    tok::accent(4, true)
}

fn danger() -> Color {
    oklch(0.58, 0.2, 25.0)
}

/// Near-black surfaces, off-white text. The rest stays the library's dark theme.
fn theme() -> tok::Theme {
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

/// The theme's own hover tint is too faint to see on a dark card.
fn raised() -> Color {
    Color::srgb(0x36363b)
}

const GEIST: &[u8] = include_bytes!("../assets/fonts/Geist.ttf");

const HAND: &[u8] = include_bytes!("../assets/fonts/PatrickHand.ttf");

/// Margin notes only: numbers and buttons stay in the plain fonts.
fn hand(size: f32) -> TextStyle {
    TextStyle::new(size, 400.0).family(Family::Named("Patrick Hand"))
}

/// Pen strokes given as SVG paths, in points from the element's top left.
fn sketch(paths: &[&str], w: f32, h: f32, color: Color, drawn: f32) -> El {
    let shape = paths.iter().fold(Shape::new(), |shape, d| shape.stroke_svg(d, 2.0, LineCap::Round, color));
    canvas(shape.drawn(drawn)).size(w, h)
}

const UNDERLINE: [&str; 2] = ["M6 8 C 60 2 130 11 214 4", "M40 13 C 90 9 140 13 186 10"];
const ARROW: [&str; 2] = ["M46 20 C 34 30 18 26 6 10", "M4 20 L6 9 L17 12"];
const EMPTY: [&str; 7] = [
    "M12 24 C 12 18 15 16 20 16 L44 15 L54 26 L101 25 C 108 25 111 29 110 35 L107 77 C 107 82 104 84 99 83 L21 85 C 15 85 12 82 12 76 Z",
    "M44 51 L44 56",
    "M76 50 L76 55",
    "M49 66 Q 60 74 71 65",
    "M112 12 L120 4",
    "M116 22 L126 20",
    "M102 8 L103 0",
];

/// Headings and big numbers. Inter, the built-in font, sets everything else.
fn heading(size: f32) -> TextStyle {
    TextStyle { tracking: -size * 0.02, ..TextStyle::new(size, 600.0).family(Family::Named("Geist")) }
}

/// Hottest first. Rows are sorted by growth, so the colour says where a row ranks.
const HEAT: [u32; 5] = [0xff5c5c, 0xff8a3d, 0xffb627, 0xe9d44c, 0xb9a98a];

fn heat(rank: usize) -> Color {
    Color::srgb(HEAT[rank.min(HEAT.len() - 1)])
}

fn delta_color(delta: i64) -> Color {
    match delta.signum() {
        1 => grew(),
        -1 => shrank(),
        _ => theme().text_secondary,
    }
}

fn pressable(el: El) -> El {
    el.focusable(true).press_scale(0.96).press_motion(tween(0.1), tween(0.14)).hover_motion(tween(0.12), tween(0.16))
}

fn button(key: &str, label: &str, fill: Color, hover: Color, action: impl Fn(&mut State) + 'static) -> El {
    let t = theme();
    pressable(row().key(key.to_string()).role("button").label(label.to_string()))
        .h(26.0).px(10.0).center_y().justify_center().radius(radius::SM).fill(fill).hover_fill(hover)
        .on_press(move |s: &mut State| action(s))
        .child(text(label.to_string()).font(type_::LABEL).color(t.text))
}

fn quiet(key: &str, label: &str, action: impl Fn(&mut State) + 'static) -> El {
    button(key, label, theme().control_off, raised(), action)
}

/// A square button that shows an icon; `name` is its tooltip and accessible label.
fn icon_button(key: &str, name: &str, glyph: &'static Icon, action: impl Fn(&mut State) + 'static) -> El {
    let t = theme();
    pressable(row().key(key.to_string()).role("button").label(name.to_string()))
        .help(name.to_string()).size(30.0, 26.0).center_y().justify_center().radius(radius::SM)
        .fill(t.control_off).hover_fill(raised())
        .on_press(move |s: &mut State| action(s))
        .child(icon(glyph, 14.0).color(t.text))
}

/// A segmented control. The highlight slides to the chosen segment.
fn segmented(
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

fn card() -> El {
    let t = theme();
    col().w_full().radius(14.0).fill(t.card).border(1.0, t.card_border).shadow(2.0, 10.0, t.shadow_soft)
}

/// Shows the range being compared; pressing it opens the calendar.
fn range_button(s: &State) -> El {
    let t = theme();
    let (old, new) = (&s.scans[s.old], &s.scans[s.new]);
    pressable(row().key("range").role("button").label("Choose a time range"))
        .expanded(s.picker.is_some())
        .h(32.0).px(12.0).gap(8.0).center_y().radius(radius::MD).fill(t.control_track).border(1.0, t.card_border)
        .hover_fill(raised())
        .on_press(State::open_picker)
        .child(icon(&icons::CALENDAR, 16.0).color(t.text_secondary))
        .child(text(format!("{}  →  {}", old.when, new.when)).font(type_::TITLE).color(t.text))
        .child(icon(&icons::CHEVRON, 14.0).color(t.text_secondary))
}

/// Centres one element on its own line.
fn centred(el: El) -> El {
    row().w_full().justify_center().child(el)
}

/// The strokes start once the number is well under way.
fn pen(s: &State) -> f32 {
    ((s.progress() - 0.4) / 0.6).clamp(0.0, 1.0)
}

/// A note beside the number, naming the row on screen that moved most in the same direction.
fn margin_note(s: &State, total: i64) -> El {
    let t = theme();
    // Below the root the rows are only part of the folder the number is about.
    let whole = s.view == View::Hot || s.trail.len() == 1;
    let same_way = |i: &&Item| i.change.dir.is_some() && i.change.delta().signum() == total.signum();
    let top = s.items.iter().filter(same_way).max_by_key(|i| i.change.delta().abs());
    let Some(top) = top.filter(|_| whole && total != 0) else { return el() };
    let (words, color) = if total > 0 { ("mostly in", heat(0)) } else { ("mostly from", shrank()) };
    row().gap(4.0).center_y()
        .child(sketch(&ARROW, 50.0, 32.0, t.text_secondary, pen(s)))
        .child(col().w(160.0)
            .child(text(words).font(hand(17.0)).color(t.text_secondary))
            .child(text(top.change.name.clone()).font(hand(20.0)).color(color).truncate()))
}

/// The one thing to read first: how much the folder grew, between which scans.
fn summary(s: &State) -> El {
    let t = theme();
    let (old, new) = (s.scans[s.old].total, s.scans[s.new].total);
    let total = new as i64 - old as i64;
    let verb = match total.signum() {
        1 => "Grew",
        -1 => "Shrank",
        _ => "Unchanged",
    };
    let mut hero = col().key("summary").w_full().gap(4.0)
        .child(centred(text(format!("{verb} · total {} → {}", size(old), size(new))).font(type_::LABEL).color(t.text_secondary)))
        .child(row().w_full().justify_center().center_y()
            // As wide as the note, so the number stays in the middle.
            .child(el().w(220.0))
            .child(col().w(300.0)
                .child(centred(text(signed((total as f64 * s.progress() as f64) as i64)).font(heading(48.0)).color(delta_color(total))))
                .child(centred(sketch(&UNDERLINE, 220.0, 16.0, delta_color(total), pen(s)))))
            .child(row().w(220.0).child(margin_note(s, total))))
        .child(centred(range_button(s)));
    if let Some(days) = s.short {
        let note = format!("Less than {days} days of data, comparing from the oldest scan.");
        hero = hero.child(centred(text(note).font(type_::LABEL).color(t.text_secondary)));
    }
    hero.child(timeline(s))
}

const BAR_H: f32 = 48.0;
const TILES: usize = 40;

/// One bar per scan. Pressing one compares it with the latest.
fn timeline(s: &State) -> El {
    let t = theme();
    // As many as fit across the card.
    let first = s.scans.len().saturating_sub(60);
    let shown = &s.scans[first..];
    let low = shown.iter().map(|x| x.total).min().unwrap_or(0);
    let high = shown.iter().map(|x| x.total).max().unwrap_or(0);
    let mut bars = row().gap(4.0);
    // Wide while there are few scans, so a new history does not look like a speck.
    let w = (600.0 / shown.len().max(1) as f32 - 4.0).clamp(8.0, 32.0);
    for (i, scan) in shown.iter().enumerate().map(|(i, scan)| (i + first, scan)) {
        // Measured from the lowest, or a few GB on top of a hundred would not show.
        let share = if high > low { (scan.total - low) as f32 / (high - low) as f32 } else { 0.5 };
        let h = 8.0 + (BAR_H - 8.0) * share;
        let fill = if i == s.old || i == s.new {
            accent()
        } else if i > s.old && i < s.new {
            accent().alpha(0.4)
        } else {
            raised()
        };
        let label = format!("{} · {}", scan.when, size(scan.total));
        let mut slot = el().key(format!("scan-{}", scan.id)).size(w, BAR_H).help(label.clone())
            .child(el().absolute(0.0, BAR_H - h).size(w, h).radius(4.0).fill(fill));
        if i + 1 < s.scans.len() {
            slot = pressable(slot.role("button").label(label))
                .hover_brightness(1.5)
                .on_press(move |s: &mut State| {
                    (s.old, s.new) = (i, s.scans.len() - 1);
                    (s.preset, s.short) = (None, None);
                    s.refresh();
                });
        }
        bars = bars.child(slot);
    }
    let caption = format!("{} – {} · click a bar to compare with the latest", size(low), size(high));
    col().w_full().gap(4.0).padding(4.0)
        .child(centred(bars))
        .child(centred(text(caption).font(hand(15.0)).color(t.text_secondary)))
}

const CELL: f32 = 30.0;

/// "2026-12-29" as "29/12".
const MONTHS: [&str; 12] = ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];

fn short_day(day: &str) -> String {
    format!("{}/{}", day.get(8..10).unwrap_or(""), day.get(5..7).unwrap_or(""))
}

fn month_grid(s: &State, picker: &Picker, year: i32, month: u32, turn: i32) -> El {
    let t = theme();
    let arrow = |key: &str, glyph: &str, by: i32| {
        let slot = row().w(CELL).justify_center();
        if turn == by { slot.child(quiet(key, glyph, move |s| s.turn_month(by))) } else { slot }
    };
    let title = row().w_full().justify_between().center_y()
        .child(arrow("month-prev", "‹", -1))
        .child(text(format!("{} {year}", MONTHS[month as usize - 1])).font(type_::TITLE).color(t.text))
        .child(arrow("month-next", "›", 1));
    let mut names = row();
    for name in ["Mo", "Tu", "We", "Th", "Fr", "Sa", "Su"] {
        names = names.child(row().w(CELL).justify_center().child(text(name).font(type_::SECTION).color(t.text_secondary)));
    }
    let mut grid = col().gap(2.0).child(title).child(names);
    let (from, to) = picker.shown();
    let lead = calendar::first_weekday(year, month);
    let length = calendar::month_len(year, month);
    for week in 0..6 {
        let mut cells = row().h(CELL - 2.0);
        for weekday in 0..7 {
            let slot = week * 7 + weekday;
            let mut cell = row().size(CELL, CELL - 2.0).center_y().justify_center();
            if slot >= lead && slot - lead < length {
                let date = slot - lead + 1;
                let day = calendar::day(year, month, date);
                let scanned = s.scans.iter().any(|scan| scan.day == day);
                let (first, last) = (day == from, day == to);
                let color = if scanned || first || last { t.text } else { t.text_secondary.alpha(0.35) };
                // One band from end to end: only its outer corners are round.
                if first || last {
                    let left = if first { radius::SM } else { 0.0 };
                    let right = if last { radius::SM } else { 0.0 };
                    cell = cell.fill(accent()).corners([left, right, right, left]);
                } else if from < day.as_str() && day.as_str() < to {
                    cell = cell.fill(accent().alpha(0.22));
                } else if scanned {
                    // Marks the days that can be picked.
                    cell = cell.fill(t.control_off).radius(radius::SM);
                } else {
                    cell = cell.radius(radius::SM);
                }
                if scanned {
                    let (pressed, hovered) = (day.clone(), day.clone());
                    cell = pressable(cell.key(format!("day-{day}")).role("button").label(day))
                        .hover_fill(if first || last { accent() } else { raised() })
                        .on_hover(move |s: &mut State| s.preview(&hovered))
                        .on_press(move |s: &mut State| s.pick(pressed.clone()));
                }
                cell = cell.child(text(date.to_string()).font(type_::LABEL).color(color));
            }
            cells = cells.child(cell);
        }
        grid = grid.child(cells);
    }
    grid
}

/// The dropdown under the range button: presets on the left, two months, then the draft.
fn range_dropdown(s: &State, picker: &Picker) -> El {
    let t = theme();
    let mut presets = col().w(96.0).gap(4.0);
    for (days, label) in [(1, "Yesterday"), (7, "7 days"), (30, "30 days")] {
        let fill = if s.preset == Some(days) { t.indicator } else { t.card };
        presets = presets.child(button(&format!("days-{days}"), label, fill, raised(), move |s| {
            s.preset(days);
            s.picker = None;
        }));
    }
    let (next_year, next_month) = calendar::shift(picker.year, picker.month, 1);
    let months = row().gap(16.0)
        .child(month_grid(s, picker, picker.year, picker.month, -1))
        .child(month_grid(s, picker, next_year, next_month, 1));
    let drafted = s.drafted();
    let ready = drafted.is_some();
    // Names the scans that will really be compared, which may be narrower than the days picked.
    let status = match drafted {
        _ if picker.to.is_none() => format!("From {}: pick the last day", short_day(&picker.from)),
        Some((old, new)) => format!("Compare {} → {}", s.scans[old].when, s.scans[new].when),
        None => "This range has fewer than 2 scans".to_string(),
    };
    let footer = row().w_full().justify_between().center_y()
        .child(text(status).font(type_::LABEL).color(t.text_secondary))
        .child(row().gap(8.0)
            .child(quiet("calendar-cancel", "Cancel", |s| s.picker = None))
            .child(button("calendar-apply", "Apply", accent(), accent(), State::apply).opacity(if ready { 1.0 } else { 0.4 })));
    let enter = Transition::offset(0.0, -6.0).combined(Transition::opacity());
    row().key("calendar").anchored("range", Side::Bottom, Align::End, 6.0)
        .padding(12.0).gap(12.0).radius(14.0).fill(t.card).border(1.0, t.card_border).shadow(8.0, 30.0, t.shadow)
        .on_escape(|s: &mut State, _| s.picker = None)
        // Takes the presses between the controls, which would otherwise reach the backdrop and close it.
        .on_press(|_: &mut State| {})
        .transition(Transition::asymmetric(enter, Transition::opacity())).transition_motion(tween(0.16), tween(0.1))
        .child(presets)
        .child(col().gap(8.0).child(months).child(footer))
}

fn toolbar(s: &State) -> El {
    let t = theme();
    let mut left = row().gap(10.0).center_y();
    if s.view == View::List {
        left = left.child(segmented(
            "filter",
            64.0,
            Some(s.filter),
            &[("f-all", "All"), ("f-changed", "Changed"), ("f-grew", "Grew"), ("f-shrank", "Shrank")],
            |s, i| {
                s.filter = i;
                s.refresh();
            },
        ));
    }
    let drawable = s.items.iter().filter(|i| i.change.new > 0).count();
    if s.view == View::Map && drawable > TILES {
        left = left.child(
            text(format!("Showing the {TILES} largest of {drawable} items.")).font(type_::LABEL).color(t.text_secondary),
        );
    }
    if s.view == View::Map {
        left = left.child(text("▲ grew  ▼ shrank").font(type_::LABEL).color(t.text_secondary));
    }
    row().w_full().justify_between().center_y().child(left).child(segmented(
        "view",
        112.0,
        Some(s.view as usize),
        &[("view-list", "List"), ("view-map", "Treemap"), ("view-hot", "Biggest growth")],
        |s, i| s.set_view([View::List, View::Map, View::Hot][i]),
    ))
}

fn crumbs(s: &State) -> El {
    let t = theme();
    let mut crumbs = row().key("crumbs").gap(2.0).center_y();
    for (depth, (_, name)) in s.trail.iter().enumerate() {
        let label = if depth == 0 && s.root == s.home { "~" } else { name };
        if depth > 0 {
            crumbs = crumbs.child(text("›").font(type_::BODY).color(t.text_secondary));
        }
        let fill = if depth + 1 == s.trail.len() { t.control_off } else { t.bg };
        crumbs = crumbs.child(button(&format!("crumb-{depth}"), label, fill, raised(), move |s| {
            s.trail.truncate(depth + 1);
            s.refresh();
        }));
    }
    crumbs
}

fn line(s: &State, i: usize) -> El {
    let t = theme();
    let c = &s.items[i].change;
    let dir = c.dir;
    let delta = c.delta();
    let share = delta.unsigned_abs() as f32 / s.largest.max(1) as f32;
    // Growers come first in the list, so a grower's row number is its rank.
    let color = if delta > 0 { heat(i) } else { delta_color(delta) };
    let gone = dir.is_some_and(|id| s.trashed.contains(&id));
    let mut name = c.name.clone();
    if c.partial {
        name.push_str("  ⚠ not fully readable");
    }
    if gone {
        name.push_str("  (moved to trash)");
    } else if s.items[i].rebuildable {
        name.push_str("  · can be rebuilt");
    }
    let name_color = if gone || dir.is_none() { t.text_secondary } else { t.text };
    let open = row().key("open").grow(1.0).min_w(0.0).h(ROW_H).gap(12.0).center_y()
        .focusable(dir.is_some())
        .on_press(move |s: &mut State| {
            if let Some(i) = s.index(dir) {
                s.open_dir(i);
            }
        })
        .child(row().w(20.0).justify_end().child(
            text(if delta > 0 { (i + 1).to_string() } else { String::new() }).font(heading(13.0)).color(color),
        ))
        .child(icon(if dir.is_some() { &icons::FOLDER } else { &icons::FILE }, 14.0)
            .color(if delta == 0 { t.text_secondary } else { color }))
        .child(text(name).font(type_::BODY).color(name_color).grow(1.0).min_w(0.0).truncate())
        .child(el().w(120.0).h(6.0).radius(3.0).fill(t.control_track).child(
            el().key("bar").w(120.0 * share).h(6.0).radius(3.0).fill(color).motion(Spring::new(0.35, 0.0)),
        ))
        .child(row().w(92.0).justify_end().child(text(signed(delta)).font(type_::TITLE).color(color)))
        .child(row().w(72.0).justify_end().child(text(size(c.new)).font(type_::LABEL).color(t.text_secondary)));
    // A fixed width keeps the columns aligned across rows with fewer buttons.
    let mut buttons = row().key("actions").w(96.0).gap(6.0).center_y().justify_end();
    // A directory only the older scan has is no longer there to act on.
    if !gone && (dir.is_none() || c.new > 0) {
        buttons = buttons.child(icon_button("show", "Open folder", &icons::OPEN, move |s| {
            if let Some(i) = s.index(dir) {
                s.show(i);
            }
        }));
        if dir.is_some() {
            let trash = move |s: &mut State| {
                if let Some(i) = s.index(dir) {
                    s.trash(i);
                }
            };
            buttons = buttons.child(if s.confirm == dir {
                button("trash", "Delete?", danger(), danger(), trash)
            } else {
                icon_button("trash", "Delete (move to trash)", &icons::TRASH, trash)
            });
        }
    }
    let fade = ((s.progress() - 0.05 * i.min(10) as f32) / 0.5).clamp(0.0, 1.0);
    row().w_full().h(ROW_H).px(12.0).gap(8.0).center_y().radius(radius::MD).fill(t.card).opacity(fade)
        .hover_fill(Color::srgb(0x252528)).hover_motion(tween(0.1), tween(0.16))
        .child(open).child(buttons)
}

/// Column names, laid out with the same widths as `line`.
fn columns(first: &str) -> El {
    let t = theme();
    let name = |label: &str| text(label.to_string()).font(type_::SECTION).color(t.text_secondary);
    row().key("columns").w_full().px(12.0).gap(8.0).center_y()
        .child(row().grow(1.0).min_w(0.0).gap(12.0).center_y()
            .child(row().grow(1.0).min_w(0.0).child(name(first)))
            .child(row().w(120.0).child(name("SCALE")))
            .child(row().w(92.0).justify_end().child(name("CHANGE")))
            .child(row().w(72.0).justify_end().child(name("NOW"))))
        .child(row().w(96.0).justify_end().child(name("ACTIONS")))
}

/// Eight hues stepped for a dark surface. They only tell tiles apart: the name is on the tile.
const HUES: [u32; 8] = [0x338ced, 0xe76624, 0x00a888, 0xd28e05, 0xe24d8b, 0x0aac23, 0x9887ef, 0xeb6263];

/// Tiles sized by what each directory holds now, one colour per directory, marked when it changed.
fn map(s: &State, cx: &mut Cx<State>) -> El {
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
        area = area.child(tile);
    }
    area
}

fn header(s: &State) -> El {
    let t = theme();
    let scanning = s.scanning.is_some();
    let mut actions = row().gap(10.0).center_y();
    if scanning {
        // There is no total to measure against, so only show that it is working.
        let mut dots = row().key("busy").gap(4.0).center_y();
        for phase in [0.0, 0.15, 0.3] {
            dots = dots.child(el().size(6.0, 6.0).radius(3.0).fill(accent()).cycle(Cycle {
                period: 1.0,
                phase,
                stops: &[(0.0, 0.25), (0.3, 1.0), (0.6, 0.25), (1.0, 0.25)],
                still: 1.0,
                fps: 30.0,
            }));
        }
        actions = actions.child(dots);
    }
    let label = match s.expected {
        _ if !scanning => "Scan now".to_string(),
        // Against the last total, so it is an estimate and never claims to be done.
        Some(total) if total > 0 => format!("Scanning {}%", (s.walked * 100 / total).min(99)),
        _ => format!("Scanning… {}", size(s.walked)),
    };
    let fill = if scanning { t.control_off } else { accent() };
    let hover = if scanning { t.control_off } else { Color::srgb(0x5286fd) };
    card().key("header").px(10.0).py(8.0).child(row().w_full().justify_between().center_y()
        .child(folders(s))
        .child(actions.child(button("scan", &label, fill, hover, State::start_scan))))
}

/// How full the disk is, and the way to empty the trash.
fn disk(s: &State) -> El {
    let t = theme();
    let mut left = row().grow(1.0).min_w(0.0).gap(10.0).center_y();
    if let Some((free, total)) = s.space {
        let used = total.saturating_sub(free);
        let share = used as f32 / total.max(1) as f32;
        let fill = if share >= 0.9 { danger() } else { accent() };
        left = left
            .child(el().w(120.0).h(6.0).radius(3.0).fill(t.control_track)
                .child(el().key("used").w(120.0 * share.min(1.0)).h(6.0).radius(3.0).fill(fill)))
            .child({
                let usage = format!("Disk: {} of {} used, {} free", size(used), size(total), size(free));
                text(usage.clone()).font(type_::LABEL).color(t.text_secondary).min_w(0.0).truncate().help(usage)
            })
            .child(text(format!("· {}", outlook(s, free))).font(type_::LABEL).color(t.text_secondary));
    }
    let mut line = row().key("disk").w_full().h(26.0).gap(8.0).justify_between().center_y().child(left);
    if s.show_trash || !s.trash.is_empty() {
        let label = if s.show_trash { "Close trash" } else { "View trash" };
        line = line.child(quiet("trash-list", label, State::toggle_trash));
    }
    if s.emptying.is_some() {
        line = line.child(text("Emptying trash…").font(type_::LABEL).color(t.text_secondary));
    } else if !s.trash.is_empty() {
        line = line.child(if s.confirm_empty.is_some() {
            button("empty", "Permanently delete all trash?", danger(), danger(), State::empty_trash)
        } else {
            let bytes = s.trash.iter().filter_map(|i| i.bytes).sum();
            quiet("empty", &format!("Empty trash ({})", size(bytes)), State::empty_trash)
        });
    }
    line
}

/// When the disk on screen fills up, going by the scans of this folder.
fn outlook(s: &State, free: u64) -> String {
    match db::forecast(&s.scans, free) {
        db::Forecast::Waiting(have) => format!("forecast: {have}/{} days of data", db::FORECAST_DAYS),
        db::Forecast::NotFilling => "not filling up".into(),
        db::Forecast::Days(days) if days > 365 => "full in over a year".into(),
        db::Forecast::Days(days) => format!("full in about {days} days"),
    }
}

fn trash_line(s: &State, i: usize) -> El {
    let t = theme();
    let item = &s.trash[i];
    let name = item.from.file_name().unwrap_or(item.from.as_os_str()).to_string_lossy().into_owned();
    let parent = item.from.parent().map_or_else(String::new, |p| p.to_string_lossy().into_owned());
    row().w_full().h(ROW_H).px(12.0).gap(12.0).center_y().radius(radius::MD).fill(t.card)
        .help(item.from.to_string_lossy().into_owned())
        .child(text(name).font(type_::BODY).color(t.text).w(300.0).truncate())
        .child(text(parent).font(type_::LABEL).color(t.text_secondary).grow(1.0).min_w(0.0).truncate())
        .child(row().w(72.0).justify_end()
            .child(text(item.bytes.map_or("?".into(), size)).font(type_::LABEL).color(t.text_secondary)))
}

/// What emptying the trash would delete.
fn trash_panel(s: &State) -> El {
    if s.trash.is_empty() {
        let title = if s.measuring.is_some() { "Reading trash…" } else { "Trash is empty" };
        return waiting(s, title, String::new());
    }
    let t = theme();
    let list = col().key("trash-rows").w_full().gap(4.0).virtual_rows(
        s.trash.len(),
        ROW_H,
        |s: &State, i| Cow::Borrowed(s.trash[i].uri.as_str()),
        trash_line,
    );
    entering(col().key("trash-panel").w_full().grow(1.0).min_h(0.0).gap(6.0))
        .child(text(format!("{} items, largest first.", s.trash.len())).font(type_::LABEL).color(t.text_secondary))
        .child(col().key("trash-scroll").w_full().grow(1.0).min_h(0.0).scroll(ScrollSpec::default()).child(list))
}

/// The watched folders; the one on screen is filled.
fn folders(s: &State) -> El {
    let t = theme();
    let mut chips = row().gap(4.0).center_y();
    for (i, root) in s.roots.iter().enumerate() {
        let label = if *root == s.home { "~".to_string() } else { root.to_string_lossy().into_owned() };
        let fill = if *root == s.root { accent().alpha(0.3) } else { t.card };
        let root = root.clone();
        chips = chips.child(button(&format!("root-{i}"), &label, fill, raised(), move |s| s.switch_root(root.clone())));
    }
    chips = chips.child(quiet("root-add", "+ Add folder", State::choose_folder));
    if s.root != s.home {
        chips = chips.child(button("root-remove", "Stop watching", t.bg, raised(), State::remove_root));
    }
    chips
}

/// What to show until there are two scans to compare.
fn waiting(s: &State, title: &str, hint: String) -> El {
    let t = theme();
    entering(card().key("waiting").padding(32.0).gap(8.0))
        .child(centred(sketch(&EMPTY, 130.0, 90.0, t.text_secondary, s.progress())))
        .child(row().w_full().justify_center().child(text(title.to_string()).font(heading(20.0)).color(t.text)))
        .child(row().w_full().justify_center().child(text(hint).font(hand(18.0)).color(t.text_secondary)))
}

fn view(s: &State, cx: &mut Cx<State>) -> El {
    let t = theme();
    let mut page = col().w_full().h_full().padding(16.0).gap(12.0).fill(t.bg).child(header(s)).child(disk(s));
    if let Some(error) = &s.error {
        page = page.child(entering(
            row().key("error").w_full().padding(10.0).radius(radius::MD).fill(danger().alpha(0.18))
                .child(text(format!("Error: {error}")).font(type_::BODY).color(t.text)),
        ));
    }
    if s.show_trash {
        return page.child(trash_panel(s));
    }
    match s.scans.len() {
        0 => return page.child(waiting(s, "No scans yet", "Press \"Scan now\" to start.".into())),
        1 => {
            let first = &s.scans[0];
            let hint = format!("{}, {}. One more scan is needed to compare.", first.when, size(first.total));
            return page.child(waiting(s, "Only 1 scan so far", hint));
        }
        _ => {}
    }
    page = page.child(summary(s)).child(toolbar(s));
    page = page.child(if s.view == View::Hot {
        let note = if s.items.is_empty() && s.growing.is_some() {
            "Calculating…"
        } else if s.items.is_empty() {
            "No folder grew by 10 MB or more."
        } else {
            "Where the growth actually is, across all levels. The \"Change\" column counts nothing twice."
        };
        row().key("hot-note").h(26.0).center_y().child(text(note).font(type_::LABEL).color(t.text_secondary))
    } else if s.trail.len() > 1 {
        crumbs(s)
    } else {
        // The folder is already marked at the top.
        el().key("no-crumbs")
    });
    let list = col().key("rows").w_full().gap(4.0).virtual_rows(
        s.items.len(),
        ROW_H,
        |s: &State, i| Cow::Borrowed(s.items[i].key.as_str()),
        line,
    );
    // Keyed by directory so every level opens at the top.
    let dir = s.trail.last().map_or(0, |d| d.0);
    page = page.child(if s.view == View::Map {
        entering(col().key(format!("tree-{dir}")).w_full().grow(1.0).min_h(0.0)).child(map(s, cx))
    } else {
        let (key, first) = if s.view == View::Hot { ("hot".to_string(), "GREW IN") } else { (format!("list-{dir}"), "FOLDER") };
        entering(col().key(key).w_full().grow(1.0).min_h(0.0).gap(6.0))
            .child(columns(first))
            .child(if s.view == View::List && s.items.is_empty() {
                text("Nothing matches this filter.").font(type_::LABEL).color(t.text_secondary)
            } else {
                text("")
            })
            .child(col().key("scroll").w_full().grow(1.0).min_h(0.0).scroll(ScrollSpec::default()).child(list))
    });
    // Always wrapped, so the page is the same element whether the calendar is open or not.
    let screen = col().w_full().h_full().child(page);
    match &s.picker {
        Some(picker) => screen
            // Catches the press outside that closes the dropdown, without dimming the page.
            .child(el().key("range-backdrop").anchored_backdrop("range").w_full().h_full()
                .on_press(|s: &mut State| s.picker = None))
            .child(range_dropdown(s, picker)),
        None => screen,
    }
}

/// Growth in a day that is worth interrupting someone for.
const ALERT: i64 = 5 << 30;

/// Warns when the history says the disk holding `root` fills up within this many days.
const FULL_SOON: u64 = 7;

/// Notifies when `root` gained `ALERT` or more since about a day ago, naming where most of it went,
/// or when the disk is filling fast enough to run out within `FULL_SOON` days.
fn warn_if_grown(db_path: &std::path::Path, root: &std::path::Path) -> Result<(), Box<dyn std::error::Error>> {
    let db = db::open(db_path)?;
    let name = root.canonicalize()?.to_string_lossy().into_owned();
    let scans = db::scans(&db, &name)?;
    let Some(now) = scans.last() else { return Ok(()) };
    let meta = std::fs::metadata(root)?;
    let (free, _) = actions::disk_space(root)?;
    if let db::Forecast::Days(days) = db::forecast(&scans, free) {
        if days <= FULL_SOON {
            let body = format!("At the current pace the disk holding {name} is full in about {days} days.");
            actions::notify_daily(db_path, &format!("soon-{}", meta.dev()), "Disk filling up", &body)?;
        }
    }
    let Some(before) = db::day_before(&scans, now.taken) else { return Ok(()) };
    let grown = now.total as i64 - before.total as i64;
    if grown < ALERT {
        return Ok(());
    }
    let mut body = format!("{name} grew {} since {}.", size(grown as u64), before.when);
    if let Some(top) = db::growth(&db, before.id, now.id, grown)?.into_iter().next() {
        let at = hot_item(top).change;
        body.push_str(&format!(" Mostly in {} (+{}).", at.name, size(at.delta().max(0) as u64)));
    }
    actions::notify_daily(db_path, &format!("grown-{}-{}", meta.dev(), meta.ino()), "Disk usage is growing fast", &body)?;
    Ok(())
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().is_some_and(|a| a == "scan") {
        let db_path = db::default_path();
        let roots = match args.get(1) {
            Some(dir) => vec![PathBuf::from(dir)],
            None => db::roots(&db_path, &db::home()).unwrap_or_else(|e| {
                eprintln!("disk-timeline: roots: {e}");
                std::process::exit(1);
            }),
        };
        // One folder failing, say an unmounted disk, must not cost the others their scan.
        let mut failed = false;
        for root in roots {
            if let Err(e) = db::record(&db_path, &root, &mut |_| {}) {
                eprintln!("disk-timeline: {}: {e}", root.display());
                failed = true;
                continue;
            }
            // The scan is stored either way, so a failed warning is only reported.
            if let Err(e) = warn_if_grown(&db_path, &root) {
                eprintln!("disk-timeline: {e}");
            }
            if let Err(e) = actions::warn_if_nearly_full(&db_path, &root) {
                eprintln!("disk-timeline: {e}");
            }
        }
        std::process::exit(failed.into());
    }
    if args.first().is_some_and(|a| a == "tray") {
        if let Err(e) = tray::run() {
            eprintln!("disk-timeline: tray: {e}");
            std::process::exit(1);
        }
        return;
    }
    // Matches disk-timeline.desktop, so the panel and dock show the logo for this window.
    rune::set_app_id("disk-timeline");
    rune::run(AppSpec::<State> {
        setup: Some(|s, waker| {
            s.waker = Some(waker);
            // Measured again now that its result can wake the window.
            s.measure_trash();
            s.play();
            s.played = s.scans.get(s.old).zip(s.scans.get(s.new)).map(|(a, b)| (a.id, b.id));
        }),
        poll: Some(|s, _, tx: &mut Tx| {
            let mut changed = false;
            if !s.fonted {
                s.fonted = true;
                tx.add_font(GEIST);
                tx.add_font(HAND);
                changed = true;
            }
            if let Some(Ok(listed)) = s.measuring.as_ref().map(Receiver::try_recv) {
                s.measuring = None;
                match listed {
                    Ok(items) => s.trash = items,
                    Err(e) => s.error = Some(e),
                }
                changed = true;
            }
            if let Some(Ok(emptied)) = s.emptying.as_ref().map(Receiver::try_recv) {
                s.emptying = None;
                changed = true;
                s.error = emptied.err();
                s.space = actions::disk_space(&s.root).ok();
                s.measure_trash();
            }
            if let Some((pair, Ok(found))) = s.growing.as_ref().map(|g| (g.0, g.1.try_recv())) {
                s.growing = None;
                changed = true;
                match found {
                    Ok(items) => {
                        s.hot = Some((pair, items));
                        if s.view == View::Hot {
                            tx.animated();
                            s.refresh();
                        }
                    }
                    Err(e) => s.error = Some(e),
                }
            }
            if let Some(at) = s.intro {
                if at.elapsed().as_secs_f32() >= INTRO {
                    s.intro = None;
                }
                changed = true;
            }
            let walked = s.progress.load(Ordering::Relaxed);
            if s.scanning.is_some() && walked != s.walked {
                s.walked = walked;
                changed = true;
            }
            if let Some(Ok(chosen)) = s.choosing.as_ref().map(Receiver::try_recv) {
                s.choosing = None;
                changed = true;
                tx.animated();
                match chosen {
                    Ok(Some(folder)) => s.add_root(folder),
                    Ok(None) => {}
                    Err(e) => s.error = Some(e),
                }
            }
            let Some(receive) = &s.scanning else { return changed };
            let Ok(result) = receive.try_recv() else { return changed };
            s.scanning = None;
            // No input caused this commit, so ask for its bars and tiles to move.
            tx.animated();
            match result {
                Ok(()) => {
                    s.reload();
                    // A folder added while this scan ran has not had its own yet.
                    if s.scans.is_empty() && s.error.is_none() {
                        s.start_scan();
                    }
                }
                Err(e) => s.error = Some(e),
            }
            true
        }),
        // Headless snapshot of one level down.
        scenes: &[("drill", |s| s.open_dir(0)), ("week", |s| s.preset(7)), ("map", |s| s.view = View::Map), ("hot", |s| s.set_view(View::Hot)), ("confirm", |s| s.trash(0))],
        ..AppSpec::new("Disk Timeline", (960.0, 760.0), State::load, view)
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use rune::{Env, Runtime};

    #[test]
    fn the_trash_button_needs_two_presses() {
        // A root that is gone before the presses, so nothing real is ever moved.
        let dir = std::env::temp_dir().join(format!("disk-timeline-{}-ui", std::process::id()));
        std::fs::create_dir_all(dir.join("root/victim")).unwrap();
        // tmpfs gives an empty directory no blocks, and a row of 0 B has no buttons.
        std::fs::write(dir.join("root/victim/file"), [1u8; 10]).unwrap();        let (root, db_path) = (dir.join("root").canonicalize().unwrap(), dir.join("data/db.sqlite"));
        db::record(&db_path, &root, &mut |_| {}).unwrap();
        db::record(&db_path, &root, &mut |_| {}).unwrap();
        let mut state = State { db_path, root, ..State::default() };
        state.reload();
        std::fs::remove_dir_all(&dir).unwrap();

        let env = Env { system_dark: true, scale: 1.0 };
        let mut rt = Runtime::new(state, view, (860.0, 560.0), env);
        rt.frame(1.0 / 60.0);
        // Raw pointer events, the pointer resting on the button between the presses.
        let (x, y) = rt.find("trash").unwrap();
        let press = |rt: &mut Runtime<State>| {
            rt.pointer_down(x, y);
            rt.frame(1.0 / 60.0);
            rt.pointer_up(x, y);
            for _ in 0..30 {
                rt.frame(1.0 / 30.0);
            }
        };
        press(&mut rt);
        let asked = rt.state.confirm;
        press(&mut rt);
        assert!(asked.is_some(), "the first press only asks");
        assert_eq!(rt.state.confirm, None, "the second press acts");
        assert!(rt.state.error.is_some(), "gio reports the missing directory");
    }


    #[test]
    fn preset_picks_the_scan_nearest_the_target() {
        let d = 86400;
        // Daily scans whose start time jitters by a few seconds.
        let taken = [0, d + 40, 2 * d + 5];
        assert_eq!(closest(&taken, 1), 1);
        assert_eq!(closest(&taken, 7), 0);
        assert_eq!(closest(&[0, 60], 1), 0);
    }
}
