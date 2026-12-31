//! Review suggestions, change the rules or undo an earlier move.

use crate::cleaning::{Entry, Item, Rule};
use crate::icons;
use crate::state::State;
use crate::state::review::{Action, History, Results, Tab};
use crate::theme::{accent, danger, entering, heading, size, theme};
use crate::widgets::{button, card, icon_button, pressable, quiet, segmented, squeezed, tilde};
use rune::tok::{radius, type_};
use rune::{El, ScrollSpec, col, el, icon, row, text, text_input};
use std::borrow::Cow;
use std::path::Path;

#[path = "archive.rs"]
mod archive;

const TABS: &[(Tab, &str, &str)] = &[
    (Tab::Queue, "review-queue", "To review"),
    (Tab::Rules, "review-rules", "Rules"),
    (Tab::History, "review-history", "History"),
    (Tab::Archive, "review-archive", "Archive"),
];

fn note(words: impl Into<String>) -> El {
    text(words.into()).font(type_::LABEL).color(theme().text_secondary)
}

fn panel(key: &'static str) -> El {
    entering(col().key(key).w_full().grow(1.0).min_h(0.0).gap(10.0))
}

fn scroll(key: &'static str, rows: El) -> El {
    col().key(key).w_full().grow(1.0).min_h(0.0).scroll(ScrollSpec::default()).child(rows)
}

fn message(words: &str) -> El {
    card().key("review-message").padding(20.0).gap(10.0)
        .child(text(words.to_owned()).font(heading(18.0)).color(theme().text).wrap_anywhere())
}

pub(crate) fn review_page(s: &State) -> El {
    let r = &s.review;
    let labels: Vec<_> = TABS.iter().map(|&(_, key, label)| (key, label)).collect();
    let chosen = TABS.iter().position(|t| t.0 == r.tab);
    let tabs = segmented("review-tabs", 104.0, chosen, &labels, |s, i| s.show_review(TABS[i].0));
    let mut top = row().w_full().center_y().gap(16.0).child(tabs);
    if let Some((current, total)) = r.moving {
        top = top.child(note(format!("Moving folders to the Trash… {current} of {total}")));
    } else if r.busy() {
        top = top.child(note("Checking folders…"));
    }
    let page = panel("review").child(top);
    if r.tab != Tab::Archive && let Some(e) = &r.error {
        return page.child(scroll("review-error", message(e)
            .child(row().child(quiet("review-retry", "Try again", State::open_review)))));
    }
    if r.tab != Tab::Archive && r.results.rules.is_empty() && r.busy() { return page; }
    page.child(match r.tab {
        Tab::Queue => queue(s),
        Tab::Rules => rules(s),
        Tab::History => history(s),
        Tab::Archive => archive::page(s),
    })
}

fn brings_back(name: &str) -> &'static str {
    match name {
        "Node packages" => "Install the project’s packages again.",
        "Cargo target" => "Cargo rebuilds these files on the next build.",
        "Gradle/Maven" => "The next build downloads and builds them again.",
        "pip/uv" => "Installing packages downloads them again.",
        "Homebrew" => "Homebrew downloads these files as needed.",
        "Xcode DerivedData" => "Xcode rebuilds these files when you build again.",
        "Other build output" => "Build or run the project again.",
        _ => "Only add folders you know how to replace.",
    }
}

fn days(n: u32) -> String {
    format!("{n} {}", if n == 1 { "day" } else { "days" })
}

fn stepper(i: usize, rule: &Rule, age: bool, busy: bool) -> El {
    const DAYS: &[u64] = &[0, 1, 3, 7, 14, 30, 45, 60, 90, 180, 365];
    const SIZES: &[u64] = &[0, 1 << 20, 10 << 20, 50 << 20, 100 << 20, 250 << 20, 500 << 20, 1 << 30, 2 << 30, 5 << 30, 10 << 30];
    let t = theme();
    let (key, value, shown, choices) = if age {
        ("days", u64::from(rule.days), days(rule.days), DAYS)
    } else {
        ("size", rule.bytes, size(rule.bytes), SIZES)
    };
    let turn = |up: bool| {
        let (suffix, label, glyph, next) = if up {
            ("up", "More", &icons::PLUS, choices.iter().find(|&&v| v > value))
        } else {
            ("down", "Less", &icons::MINUS, choices.iter().rev().find(|&&v| v < value))
        };
        let Some(&next) = next else {
            return row().size(30.0, 26.0).center_y().justify_center().child(icon(glyph, 14.0).color(t.control_off));
        };
        let mut changed = rule.clone();
        if age { changed.days = next as u32; } else { changed.bytes = next; }
        icon_button(&format!("{key}-{i}-{suffix}"), label, glyph, move |s| s.review_action(Action::Save(changed.clone()))).disabled(busy)
    };
    row().h(30.0).px(2.0).center_y().radius(radius::MD).fill(t.control_track)
        .child(turn(false))
        .child(row().w(74.0).justify_center().child(note(shown).color(t.text).truncate()))
        .child(turn(true))
}

fn rule_line(i: usize, rule: &Rule, busy: bool) -> El {
    let t = theme();
    let on = rule.enabled;
    let mut changed = rule.clone();
    changed.enabled = !on;
    let switch = pressable(row().key(format!("rule-{i}")).role("switch").label(rule.name.clone()).checked(on))
        .size(34.0, 20.0).radius(10.0).fill(if on { accent() } else { t.control_off })
        .on_press(move |s: &mut State| s.review_action(Action::Save(changed.clone()))).disabled(busy)
        .child(el().key("knob").absolute(if on { 16.0 } else { 2.0 }, 2.0).size(16.0, 16.0).radius(8.0).fill(t.text));
    let mut about = col().grow(1.0).min_w(0.0).gap(2.0)
        .child(squeezed(rule.name.clone(), 18).key("rule-name").font(type_::BODY).color(t.text).help(rule.name.clone()));
    if rule.preset {
        about = about.child(note(brings_back(&rule.name)).truncate());
    }
    let mut line = row().key(format!("review-rule-{}", rule.name)).w_full().h(56.0).px(12.0).gap(12.0)
        .center_y().radius(radius::MD).fill(t.card).child(switch).child(about);
    if !rule.preset {
        let name = rule.name.clone();
        line = line.child(quiet(&format!("remove-pattern-{i}"), "Remove", move |s| s.review_action(Action::Remove(name.clone()))).disabled(busy));
    }
    line.child(stepper(i, rule, true, busy)).child(stepper(i, rule, false, busy))
}

fn patterns(s: &State) -> El {
    let t = theme();
    let r = &s.review;
    let field = text_input(&r.pattern, type_::BODY).key("folder-pattern").single_line().grow(1.0).min_w(0.0)
        .padding(8.0).radius(radius::SM).fill(t.control_track).color(t.text)
        .placeholder("~/Projects/*/build", t.text_secondary).label("Folder pattern")
        .on_edit(|s: &mut State| &mut s.review.pattern)
        .on_submit(|s: &mut State, _| s.add_pattern());
    let mut block = card().key("own-patterns").padding(12.0).gap(6.0)
        .child(text("Your folder patterns").font(type_::TITLE).color(t.text))
        .child(note("Start with ~ or a full path. Use * for one folder and ** for any number of folders.").wrap())
        .child(row().w_full().gap(10.0).center_y().child(field)
            .child(quiet("add-pattern", "Add pattern", State::add_pattern).disabled(r.busy())));
    if let Some(error) = &r.results.refusal {
        block = block.child(note(error.clone()).color(danger()).wrap_anywhere());
    }
    block
}

fn rules(s: &State) -> El {
    let r = &s.review;
    let mut list = col().w_full().gap(5.0);
    for (i, rule) in r.results.rules.iter().enumerate().filter(|(_, rule)| rule.preset) {
        list = list.child(rule_line(i, rule, r.busy()));
    }
    list = list.child(patterns(s));
    for (i, rule) in r.results.rules.iter().enumerate().filter(|(_, rule)| !rule.preset) {
        list = list.child(rule_line(i, rule, r.busy()));
    }
    let label = |words| row().w(138.0).justify_center().child(note(words));
    panel("rules-panel")
        .child(row().w_full().px(12.0).gap(12.0).center_y()
            .child(note("Rules suggest folders. You decide what to move.").grow(1.0))
            .child(label("Minimum age")).child(label("Minimum size")))
        .child(scroll("rules-scroll", list))
}

fn folder(path: &Path, s: &State, about: String) -> El {
    col().grow(1.0).min_w(0.0).gap(3.0)
        .child(squeezed(tilde(path, &s.home), 24).key("review-path").font(type_::BODY).color(theme().text).help(path.display().to_string()))
        .child(note(about.clone()).key("review-reason").truncate().help(about))
}

fn folders(n: usize) -> String {
    format!("{n} {}", if n == 1 { "folder" } else { "folders" })
}

fn reason(results: &Results, item: &Item) -> String {
    let kind = item.kind.as_deref().unwrap_or("Your folder pattern");
    let Some(rule) = results.rules.iter().find(|r| r.name == item.rule) else { return kind.into() };
    let why = if rule.days != 0 {
        format!("Not touched for at least {}", days(rule.days))
    } else if rule.bytes != 0 {
        format!("At least {}", size(rule.bytes))
    } else {
        "Matches your rule".into()
    };
    format!("{kind} · {why}")
}

fn queue_item(results: &Results, i: usize) -> &Item {
    results.failed.get(i).unwrap_or_else(|| &results.waiting[i - results.failed.len()])
}

fn queue_line(s: &State, i: usize) -> El {
    let r = &s.review;
    let item = queue_item(&r.results, i);
    let id = item.id;
    let t = theme();
    let line = row().w_full().h(60.0).px(12.0).gap(10.0).center_y().radius(radius::MD).fill(t.card);
    if item.state == "failed" {
        let why = item.reason.as_deref().unwrap_or("The folder could not be moved.");
        return line.child(folder(&item.path, s, why.into())).child(note("Move failed").color(danger()));
    }
    let selected = r.selected.contains(&id);
    let bytes = item.bytes;
    let check = pressable(row().key(format!("select-{id}")).role("checkbox").checked(selected).label(tilde(&item.path, &s.home)))
        .size(22.0, 22.0).center_y().justify_center().radius(radius::SM)
        .border(1.0, t.text_secondary).fill(if selected { accent() } else { t.control_track })
        .on_press(move |s: &mut State| s.review.select(id, bytes)).disabled(r.busy())
        .child(text(if selected { "✓" } else { "" }).font(type_::TITLE).color(t.text));
    line.child(check)
        .child(folder(&item.path, s, reason(&r.results, item)))
        .child(text(size(item.bytes)).font(type_::TITLE).color(t.text).nowrap())
        .child(quiet(&format!("dismiss-{id}"), "Not now", move |s| s.review_action(Action::Dismiss(id))).disabled(r.busy()))
        .child(quiet(&format!("never-{id}"), "Never suggest", move |s| s.review_action(Action::Never(id))).disabled(r.busy()))
}

fn queue(s: &State) -> El {
    let r = &s.review;
    let results = &r.results;
    let count = results.waiting.len();
    let rows = count + results.failed.len();
    if results.missing { return message("This watched folder is not available. Connect it and try again.")
        .child(row().child(quiet("review-reconnect", "Try again", State::open_review))); }
    if !results.rules.iter().any(|r| r.enabled) {
        return message("Nothing is suggested until you turn on a rule.")
            .child(row().child(quiet("turn-on-rules", "Rules", |s| s.review.show(Tab::Rules))));
    }
    if s.scans.is_empty() { return message("No scans yet. Choose Scan now to check this folder."); }
    if rows == 0 { return message("No folders match your rules in the latest scan."); }

    let total = format!("{} in {}", size(results.total), folders(count));
    let mut summary = row().w_full().center_y().gap(12.0)
        .child(text(total).font(heading(20.0)).color(theme().text).grow(1.0));
    let selected = r.selected.len();
    if count != 0 {
        let label = if selected == count { "Clear selection" } else { "Select all" };
        summary = summary.child(quiet("select-all", label, |s| s.review.select_all()).disabled(r.busy()));
    }
    if selected != 0 {
        let label = format!("Move {} to the Trash ({})", folders(selected), size(r.selected_bytes));
        let move_button = if r.confirm.is_some() {
            button("move-folders", "Press again to move", danger(), danger(), State::move_folders)
        } else {
            button("move-folders", &label, accent(), accent(), State::move_folders)
        };
        summary = summary.child(move_button.disabled(r.busy()));
    }
    let list = col().key("review-rows").w_full().gap(4.0).virtual_rows(rows, 60.0, |s: &State, i| {
        Cow::Owned(format!("suggestion-{}", queue_item(&s.review.results, i).id))
    }, queue_line);
    panel("queue-panel").child(summary)
        .child(note("Space comes back only when you empty the Trash."))
        .child(scroll("queue-scroll", list))
}

fn history_line(s: &State, i: usize) -> El {
    let r = &s.review;
    let entry = match &r.results.history[i] {
        History::Run(_, date, total) => return row().w_full().h(58.0).px(12.0).center_y().justify_between()
            .child(text(date.clone()).font(type_::TITLE).color(theme().text))
            .child(note(format!("{} moved", size(*total)))),
        History::Folder(entry) => entry,
    };
    let id = entry.id;
    let mut line = row().w_full().h(58.0).px(12.0).gap(12.0).center_y().radius(radius::MD).fill(theme().card)
        .child(folder(&entry.path, s, outcome(entry, &r.results)))
        .child(note(size(entry.bytes)));
    if entry.state == "moved" && entry.place.is_some() {
        line = line.child(quiet(&format!("put-back-{id}"), "Put back", move |s| s.review_action(Action::Restore(id))).disabled(r.busy()));
    }
    line
}

fn outcome(entry: &Entry, results: &Results) -> String {
    if let Some((id, error)) = &results.undo_error && *id == entry.id { return error.clone(); }
    if entry.restored.is_some() { return "Put back in its original folder.".into(); }
    if entry.state == "failed" {
        return format!("Move failed. {}", entry.reason.as_deref().unwrap_or("The folder could not be moved."));
    }
    if entry.place.is_some() { return "In the Trash".into(); }
    "In the Trash. Open the Trash and move this folder back by hand.".into()
}

fn history(s: &State) -> El {
    let rows = &s.review.results.history;
    if rows.is_empty() { return message("No folders moved yet."); }
    let list = col().key("history-rows").w_full().gap(4.0).virtual_rows(rows.len(), 58.0, |s: &State, i| {
        Cow::Owned(match &s.review.results.history[i] {
            History::Run(id, ..) => format!("run-{id}"),
            History::Folder(e) => format!("entry-{}", e.id),
        })
    }, history_line);
    panel("history-panel").child(scroll("review-history-scroll", list))
}
