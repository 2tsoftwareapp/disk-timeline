//! A comparison of two scans as CSV, JSON or a page to read in the browser.

use crate::db::{self, Hot, Scan};
use crate::disk;
use crate::files::{self, FileRow, Folders, Status, TypeRow};
use crate::rules::LeftOut;
use crate::theme::{signed, size};
use rusqlite::{Connection, Result, params};
use std::fmt::Write;
use std::path::{MAIN_SEPARATOR_STR, Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Format {
    Csv,
    Json,
    Html,
}

impl Format {
    pub const ALL: [Format; 3] = [Format::Csv, Format::Json, Format::Html];

    pub fn name(self) -> &'static str {
        match self {
            Format::Csv => "csv",
            Format::Json => "json",
            Format::Html => "html",
        }
    }
}

struct Row {
    kind: &'static str,
    path: PathBuf,
    old: u64,
    new: u64,
}

impl Row {
    fn delta(&self) -> i64 {
        self.new as i64 - self.old as i64
    }
}

/// Every folder and listed file whose size differs, biggest change first.
fn changed(db: &Connection, root: &Path, old: i64, new: i64) -> Result<Vec<Row>> {
    let left = LeftOut::between(db, old, new)?;
    let folded = db::folded(db, old)?;
    let mut folders = Folders::default();
    let mut rows = Vec::new();
    for (kind, table, size, key) in [("folder", "sizes", "total", ""), ("file", "files", "bytes", " AND a.name = b.name")] {
        let name = if kind == "file" { "name" } else { "NULL" };
        let (a, b) = (format!("a.{size}"), format!("b.{size}"));
        let qualified = |side: &str| if kind == "file" { format!("{side}.name") } else { name.to_string() };
        let sql = format!(
            "SELECT b.dir, {}, IFNULL({a}, 0), {b} FROM {table} b LEFT JOIN {table} a ON a.scan = ?1 AND a.dir = b.dir{key} WHERE b.scan = ?2
             UNION ALL SELECT a.dir, {}, {a}, 0 FROM {table} a WHERE a.scan = ?1
                 AND NOT EXISTS(SELECT 1 FROM {table} b WHERE b.scan = ?2 AND b.dir = a.dir{key})",
            qualified("b"), qualified("a"),
        );
        let mut query = db.prepare(&sql)?;
        let mut found = query.query(params![old, new])?;
        while let Some(r) = found.next()? {
            let (dir, name): (i64, Option<String>) = (r.get(0)?, r.get(1)?);
            let (mut a, mut b): (i64, i64) = (r.get(2)?, r.get(3)?);
            if kind == "folder" {
                (a, b) = left.trim(dir, a, b);
            }
            // A month-old scan does not list small folders, so one missing there may not be new.
            let unsure = kind == "folder" && folded && a == 0 && b < db::SMALL;
            if a == b || unsure || left.covers(db, dir)? {
                continue;
            }
            let mut path = root.join(folders.path(db, dir)?);
            path.extend(name);
            rows.push(Row { kind, path, old: a as u64, new: b as u64 });
        }
    }
    rows.sort_by(|a, b| b.delta().abs().cmp(&a.delta().abs()).then_with(|| a.path.cmp(&b.path)));
    Ok(rows)
}

pub fn render(db: &Connection, root: &Path, old: &Scan, new: &Scan, format: Format) -> Result<String> {
    match format {
        Format::Csv => Ok(csv(&changed(db, root, old.id, new.id)?)),
        Format::Json => {
            let (before, after, _) = db::totals(db, old.id, new.id)?;
            Ok(json(root, (old, before), (new, after), &changed(db, root, old.id, new.id)?))
        }
        Format::Html => html(db, root, old, new),
    }
}

fn csv(rows: &[Row]) -> String {
    let mut out = String::from("kind,path,before_bytes,after_bytes,change_bytes\r\n");
    for r in rows {
        let path = r.path.to_string_lossy();
        let path = if path.contains(['"', ',', '\n', '\r']) { format!("\"{}\"", path.replace('"', "\"\"")) } else { path.into_owned() };
        let _ = write!(out, "{},{path},{},{},{}\r\n", r.kind, r.old, r.new, r.delta());
    }
    out
}

fn quoted(text: &str) -> String {
    let mut out = String::from("\"");
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            c if (c as u32) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out + "\""
}

fn json(root: &Path, old: (&Scan, u64), new: (&Scan, u64), rows: &[Row]) -> String {
    let side = |(scan, total): (&Scan, u64)| format!("{{\"taken\": {}, \"total_bytes\": {total}}}", scan.taken);
    let changes: Vec<String> = rows
        .iter()
        .map(|r| {
            let path = quoted(&r.path.to_string_lossy());
            format!("    {{\"kind\": \"{}\", \"path\": {path}, \"before_bytes\": {}, \"after_bytes\": {}, \"change_bytes\": {}}}", r.kind, r.old, r.new, r.delta())
        })
        .collect();
    let list = if changes.is_empty() { String::new() } else { format!("\n{}\n  ", changes.join(",\n")) };
    format!(
        "{{\n  \"root\": {},\n  \"before\": {},\n  \"after\": {},\n  \"changes\": [{list}]\n}}\n",
        quoted(&root.to_string_lossy()), side(old), side(new)
    )
}

fn escaped(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

const STYLE: &str = "
:root { color-scheme: light dark; --ink: #1d1d1f; --soft: #6b6b70; --line: #dedee3; --page: #fff; --grew: #b4470b; --shrank: #0b7a5c; }
@media (prefers-color-scheme: dark) { :root { --ink: #f5f5f7; --soft: #a1a1a6; --line: #313136; --page: #141416; --grew: #ff9a5c; --shrank: #4fd0a7; } }
body { font: 15px/1.5 system-ui, sans-serif; color: var(--ink); background: var(--page); max-width: 860px; margin: 48px auto; padding: 0 20px; }
h1 { font-size: 44px; line-height: 1.1; margin: 0 0 8px; letter-spacing: -.02em; } h2 { font-size: 18px; margin: 40px 0 8px; }
p { color: var(--soft); margin: 0; overflow-wrap: anywhere; }
table { width: 100%; border-collapse: collapse; } td, th { padding: 7px 0 7px 16px; border-bottom: 1px solid var(--line); text-align: right; white-space: nowrap; }
td:first-child, th:first-child { text-align: left; padding-left: 0; white-space: normal; overflow-wrap: anywhere; } th { font-weight: 500; color: var(--soft); }
td { font-variant-numeric: tabular-nums; } .grew { color: var(--grew); } .shrank { color: var(--shrank); }
@media print { body { margin: 0; } tr { break-inside: avoid; } }";

const REPORT_ROWS: usize = 25;

/// One table of names with their change and their size now.
fn table(title: &str, first: &str, rows: impl Iterator<Item = (String, i64, u64)>) -> String {
    let body: String = rows
        .take(REPORT_ROWS)
        .map(|(name, delta, now)| {
            let class = ["shrank", "", "grew"][(delta.signum() + 1) as usize];
            format!("<tr><td>{}</td><td class=\"{class}\">{}</td><td>{}</td></tr>\n", escaped(&name), signed(delta), size(now))
        })
        .collect();
    if body.is_empty() {
        return String::new();
    }
    format!("<h2>{title}</h2>\n<table>\n<tr><th>{first}</th><th>Change</th><th>Now</th></tr>\n{body}</table>\n")
}

pub fn type_name(row: &TypeRow) -> String {
    match row.ext.as_deref() {
        None => "All other types".into(),
        Some("") => "No extension".into(),
        Some(ext) => format!(".{ext}"),
    }
}

fn html(db: &Connection, root: &Path, old: &Scan, new: &Scan) -> Result<String> {
    let (before, after, left_out) = db::totals(db, old.id, new.id)?;
    let delta = after as i64 - before as i64;
    let mut parts = String::new();
    if let Some(top) = db::root_dir(db, &root.to_string_lossy())? {
        let mut rows = db::changes(db, top, old.id, new.id)?;
        rows.retain(|r| r.delta() != 0);
        rows.sort_by_key(|r| std::cmp::Reverse(r.delta().abs()));
        parts += &table("Top level", "Folder", rows.into_iter().map(|r| (r.name.clone(), r.delta(), r.new)));
    }
    let hot = |h: Hot| (h.chain.iter().map(|c| c.1.as_str()).collect::<Vec<_>>().join(MAIN_SEPARATOR_STR), h.grew as i64, h.size);
    let named = |(name, grew, now): (String, i64, u64)| (if name.is_empty() { "Many small folders".into() } else { name }, grew, now);
    parts += &table("Biggest growth, without counting anything twice", "Folder", db::growth(db, old.id, new.id, delta)?.into_iter().map(hot).map(named));
    if old.detailed && new.detailed {
        let grown = files::grown(db, old.id, new.id)?;
        parts += &table("Files that grew", "File", grown.iter().map(|f| (f.path().to_string_lossy().into_owned(), f.delta(), f.new)));
        let mut types = files::types(db, old.id, new.id)?;
        types.retain(|t| t.new > 0);
        parts += &table("Types of file", "Type", types.iter().map(|t| (type_name(t), t.new as i64 - t.old as i64, t.new)));
    }
    let note = if left_out { "<p>Folders that only one of the two scans measured are left out.</p>" } else { "" };
    let title = format!("{} {}", escaped(&root.to_string_lossy()), signed(delta));
    Ok(format!(
        "<!doctype html>\n<html lang=\"en\">\n<meta charset=\"utf-8\">\n<meta name=\"viewport\" content=\"width=device-width\">\n<title>{title}</title>\n<style>{STYLE}</style>\n\
         <h1>{}</h1>\n<p>{}, from {} to {}: {} to {}.</p>\n{note}\n{parts}</html>\n",
        signed(delta), escaped(&root.to_string_lossy()), old.when, new.when, size(before), size(after),
    ))
}

/// The status in a word or two, for the list of files.
pub fn status(file: &FileRow) -> &'static str {
    match file.status {
        Status::New => "New",
        Status::Gone => "Gone",
        Status::Changed if file.delta() > 0 => "Grew",
        Status::Changed => "Shrank",
        Status::Modified => "Modified",
        Status::Same => "",
    }
}

const USAGE: &str = "usage: disk-timeline export --format csv|json|html [DIR]";

/// Prints the comparison of the latest two scans. `args` come after `export`.
pub fn run(args: &[String]) -> std::result::Result<(), String> {
    let (mut format, mut dir) = (None, None);
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        if arg == "--format" {
            let name = args.next().ok_or(USAGE)?;
            format = Some(Format::ALL.into_iter().find(|f| f.name() == name).ok_or(USAGE)?);
        } else if arg.starts_with("--") || dir.replace(PathBuf::from(arg)).is_some() {
            return Err(USAGE.into());
        }
    }
    let format = format.ok_or(USAGE)?;
    let root = dir.unwrap_or_else(disk::home);
    let root = disk::canonical(&root).map_err(|e| format!("{}: {e}", root.display()))?;
    let db = db::open(&db::default_path()).map_err(|e| e.to_string())?;
    let scans = db::scans(&db, &root.to_string_lossy()).map_err(|e| e.to_string())?;
    let [.., old, new] = scans.as_slice() else { return Err(format!("{} needs two scans to compare", root.display())) };
    let text = render(&db, &root, old, new, format).map_err(|e| e.to_string())?;
    match std::io::Write::write_all(&mut std::io::stdout(), text.as_bytes()) {
        // The reader, such as `head`, had enough.
        Err(e) if e.kind() == std::io::ErrorKind::BrokenPipe => Ok(()),
        other => other.map_err(|e| e.to_string()),
    }
}

/// Writes the comparison into `folder` without replacing an earlier one, and says where.
pub fn write(db_path: &Path, root: &Path, pair: (i64, i64), format: Format, folder: &Path) -> std::result::Result<PathBuf, String> {
    let db = db::open(db_path).map_err(|e| e.to_string())?;
    let scans = db::scans(&db, &root.to_string_lossy()).map_err(|e| e.to_string())?;
    let find = |id| scans.iter().find(|s| s.id == id).ok_or("this scan is no longer kept");
    let (old, new) = (find(pair.0)?, find(pair.1)?);
    let text = render(&db, root, old, new, format).map_err(|e| e.to_string())?;
    let name = format!("disk-timeline-{}-to-{}", old.day, new.day);
    for n in 1.. {
        let number = if n == 1 { String::new() } else { format!("-{n}") };
        let path = folder.join(format!("{name}{number}.{}", format.name()));
        match std::fs::OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(mut file) => {
                return std::io::Write::write_all(&mut file, text.as_bytes()).map(|()| path.clone()).map_err(|e| format!("{}: {e}", path.display()));
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(format!("{}: {e}", path.display())),
        }
    }
    unreachable!("a free name is found")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::record;
    use crate::db::tests::{Temp, file};

    /// The records of a CSV file, quotes undone.
    fn read_csv(text: &str) -> Vec<Vec<String>> {
        let (mut rows, mut row, mut field, mut quoted) = (Vec::new(), Vec::new(), String::new(), false);
        let mut chars = text.chars().peekable();
        while let Some(c) = chars.next() {
            match c {
                '"' if quoted && chars.peek() == Some(&'"') => field.extend(chars.next()),
                '"' => quoted = !quoted,
                ',' if !quoted => row.push(std::mem::take(&mut field)),
                '\r' if !quoted => {}
                '\n' if !quoted => {
                    row.push(std::mem::take(&mut field));
                    rows.push(std::mem::take(&mut row));
                }
                c => field.push(c),
            }
        }
        rows
    }

    #[test]
    fn odd_names_survive_every_format() {
        let t = Temp::new("export");
        let (root, db_path) = (t.0.join("root"), t.0.join("data/db.sqlite"));
        // Windows allows none of the harder ones, but a comma and an ampersand, and its paths hold backslashes.
        let (odd, json, html) = if cfg!(windows) {
            ("a, 'b' & d", r"a, 'b' & d\\big", "&amp;")
        } else {
            ("a, \"b\"\n<c> & \\d", r#"a, \"b\"\u000a<c> & \\d/big"#, "&lt;c&gt; &amp;")
        };
        file(&root.join("still/x"), 4096);
        record(&db_path, &root, &mut |_| {}).unwrap();
        file(&root.join(odd).join("big"), 2 << 20);
        record(&db_path, &root, &mut |_| {}).unwrap();
        let db = db::open(&db_path).unwrap();
        let scans = db::scans(&db, root.to_str().unwrap()).unwrap();
        let text = |format| render(&db, &root, &scans[0], &scans[1], format).unwrap();

        let rows = read_csv(&text(Format::Csv));
        let path = root.join(odd).to_string_lossy().into_owned();
        let folder = rows.iter().find(|r| r[0] == "folder" && r[1] == path).expect("the folder reads back");
        assert!(folder[4].parse::<i64>().unwrap() >= 2 << 20);
        assert!(rows.iter().any(|r| r[0] == "file" && r[1] == format!("{path}{MAIN_SEPARATOR_STR}big")));
        assert!(rows.iter().all(|r| r.len() == 5 && !r[1].ends_with("still")), "only what changed");
        assert!(text(Format::Json).contains(json));
        let page = text(Format::Html);
        assert!(page.contains(html) && !page.contains("<c>"));

        let pair = (scans[0].id, scans[1].id);
        let first = write(&db_path, &root, pair, Format::Json, &t.0).unwrap();
        let second = write(&db_path, &root, pair, Format::Json, &t.0).unwrap();
        assert_ne!(first, second, "an earlier file is kept");
    }
}
