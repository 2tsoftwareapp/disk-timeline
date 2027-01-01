use super::*;
use std::collections::{HashMap, HashSet};

/// The second value says whether to look at the surrounding project for recent work.
fn group(kind: &str) -> Option<(&'static str, bool)> {
    Some(match kind {
        "Node packages" => ("Node packages", true),
        "npm cache" | "pnpm cache" | "pnpm package store" | "Yarn cache" | "Bun cache" => ("Node packages", false),
        "Rust build output" => ("Cargo target", true),
        "Gradle build output" | "Gradle project cache" | "Maven build output" => ("Gradle/Maven", true),
        "Gradle cache" => ("Gradle/Maven", false),
        "pip cache" | "uv cache" => ("pip/uv", false),
        "Homebrew cache" => ("Homebrew", false),
        "Xcode build output" => ("Xcode DerivedData", false),
        "Next.js build output" | "Nuxt build output" | "Turborepo cache" | "Parcel cache" |
        "Swift build output" | "Dart tool files" | ".NET intermediate files" | "Python bytecode" |
        "CMake build files" => ("Other build output", true),
        "Go build cache" => ("Other build output", false),
        _ => return None,
    })
}

struct Active {
    rule: Rule,
    pattern: Option<Pattern>,
}

impl Active {
    fn matches(&self, path: &Path, kind: Option<&str>) -> bool {
        match &self.pattern {
            Some(pattern) => pattern.matches(path),
            None => kind.and_then(group).is_some_and(|(name, _)| name == self.rule.name),
        }
    }

    fn old_enough(&self, path: &Path, kind: Option<&str>, time: i64) -> Result<bool, String> {
        if self.rule.days == 0 { return Ok(true); }
        let project = self.rule.preset && kind.and_then(group).is_some_and(|(_, project)| project);
        let folder = if project { path.parent().unwrap() } else { path };
        let cutoff = time - i64::from(self.rule.days) * 86400;
        old_enough(folder, project.then_some(path), cutoff).map_err(|e| format!("Cannot check the age of {}. {e}", folder.display()))
    }
}

/// Scans list only large files. Even a one-line edit to a source file should protect a project.
fn old_enough(folder: &Path, skip: Option<&Path>, cutoff: i64) -> std::io::Result<bool> {
    let device = disk::place(folder)?.id.0;
    let mut todo = vec![folder.to_owned()];
    let mut found = false;
    while let Some(dir) = todo.pop() {
        for entry in disk::entries(&dir, device)? {
            let entry = entry?;
            match entry.kind {
                disk::Kind::Dir if entry.id.0 == device => {
                    let child = dir.join(entry.name);
                    if Some(child.as_path()) != skip { todo.push(child); }
                }
                disk::Kind::File => {
                    found = true;
                    if entry.mtime > cutoff { return Ok(false); }
                }
                _ => {}
            }
        }
    }
    if found { return Ok(true); }
    let modified = fs::metadata(folder)?.modified()?;
    Ok(modified.duration_since(UNIX_EPOCH).map_or(true, |age| age.as_secs() as i64 <= cutoff))
}

pub(super) fn directory(path: &Path) -> Result<(), String> {
    let meta = fs::symlink_metadata(path).map_err(|e| format!("Cannot check {}. {e}", path.display()))?;
    if !meta.is_dir() || meta.is_symlink() {
        return Err("The folder is missing or has become a link.".into());
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;
        if meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return Err("The folder is a link or a reparse point.".into());
        }
    }
    let actual = disk::canonical(path).map_err(|e| format!("Cannot locate {}. {e}", path.display()))?;
    if actual != path { return Err("The folder now points somewhere else.".into()); }
    Ok(())
}

impl Cleaning<'_> {
    fn active(&self) -> Result<Vec<Active>, String> {
        rules(self.db)?.into_iter().filter(|r| r.enabled).map(|rule| {
            let pattern = if rule.preset { None } else { Some(Pattern::new(&rule.name, &self.home)?) };
            Ok(Active { rule, pattern })
        }).collect()
    }

    pub(super) fn allowed(&self, root: &Path, path: &Path, roots: &[PathBuf]) -> Result<(), String> {
        if !roots.iter().any(|r| r == root) || path == root || !path.starts_with(root)
            || roots.iter().any(|r| r.starts_with(path)) || self.data.starts_with(path)
            || self.home.starts_with(path) || crate::desktop::in_trash(path, &self.home) {
            return Err("This folder is protected or outside the watched folder.".into());
        }
        Ok(())
    }

    /// Rebuild only the waiting part of the queue from the latest scan of each watched root.
    pub fn evaluate(&self) -> Result<(), String> {
        let time = now()?;
        let roots = self.roots()?;
        let active = self.active()?;
        let presets = active.iter().any(|r| r.rule.preset);
        let mut found = Vec::new();
        if let Some(min) = active.iter().map(|r| r.rule.bytes).min() {
            for root in &roots {
                self.candidates(root, min, &mut found)?;
            }
        }
        found.sort_by_key(|(_, path, _, _)| path.components().count());
        let mut previous: HashMap<_, _> = queue(self.db)?.into_iter().map(|i| (i.path.clone(), i)).collect();
        let (mut accepted, mut add) = (HashSet::new(), Vec::new());
        for (scan, path, root, bytes) in found {
            if !presets && !active.iter().any(|r| r.matches(&path, None)) { continue; }
            if path.ancestors().any(|p| accepted.contains(p)) || self.allowed(&root, &path, &roots).is_err() {
                continue;
            }
            if let Some(old) = previous.get(&path) {
                if old.state == "never" || (matches!(old.state.as_str(), "dismissed" | "restored") && (bytes <= old.bytes || bytes - old.bytes < old.bytes.div_ceil(2))) {
                    continue;
                }
            }
            if directory(&path).is_err() { continue; }
            let kind = crate::kinds::of(&path).map(|k| k.name);
            for rule in &active {
                if bytes < rule.rule.bytes || !rule.matches(&path, kind) { continue; }
                // A project with a folder that cannot be read is left alone, and does not stop the others.
                if !rule.old_enough(&path, kind, time).unwrap_or(false) { continue; }
                add.push((path.clone(), root, scan, rule.rule.name.clone(), kind, bytes));
                previous.remove(&path);
                accepted.insert(path);
                break;
            }
        }
        // The walks above take a while, so the database is only locked now.
        let tx = self.transaction()?;
        for (path, root, scan, rule, kind, bytes) in add {
            tx.execute("INSERT INTO clean_queue(path, root, scan, rule, kind, bytes, state)
                VALUES (?1, ?2, ?3, ?4, ?5, ?6, 'waiting')
                ON CONFLICT(path) DO UPDATE SET root = ?2, scan = ?3, rule = ?4, kind = ?5,
                bytes = ?6, state = 'waiting', reason = NULL
                WHERE state != 'never' AND (state IN ('waiting','dismissed') OR scan != ?3)",
                params![path.to_str(), root.to_str(), scan, rule, kind, bytes]).map_err(sql)?;
        }
        for old in previous.values().filter(|i| i.state == "waiting") {
            tx.execute("DELETE FROM clean_queue WHERE id = ?1", [old.id]).map_err(sql)?;
        }
        tx.commit().map_err(sql)
    }

    /// Descendants can never be larger than their parent. Prune small branches in SQLite.
    fn candidates(&self, root: &Path, min: u64, out: &mut Vec<(i64, PathBuf, PathBuf, u64)>) -> Result<(), String> {
        let scan: Option<i64> = self.db.query_row("SELECT max(id) FROM scans WHERE root = ?1", [root.to_str()], |r| r.get(0)).map_err(sql)?;
        let Some(scan) = scan else { return Ok(()) };
        let mut stmt = self.db.prepare(
            "WITH RECURSIVE tree(id, path, bytes, partial) AS (
                SELECT id, name, 0, 1 FROM dirs WHERE parent = 0 AND name = ?1
                UNION ALL
                SELECT d.id, tree.path || '/' || d.name, s.total, s.partial FROM tree
                CROSS JOIN dirs d ON d.parent = tree.id CROSS JOIN sizes s ON s.dir = d.id AND s.scan = ?2
                WHERE s.total >= ?3
            ) SELECT path, bytes FROM tree WHERE NOT partial").map_err(sql)?;
        let rows = stmt.query_map(params![root.to_str(), scan, min], |r| {
            // The query joins with "/". Windows shows and stores "\\".
            let path = PathBuf::from(r.get::<_, String>(0)?).components().collect();
            Ok((scan, path, root.to_owned(), r.get(1)?))
        }).map_err(sql)?;
        for row in rows { out.push(row.map_err(sql)?); }
        Ok(())
    }

    pub(super) fn recheck(&self, item: &Item) -> Result<u64, String> {
        let path = &item.path;
        self.allowed(&item.root, path, &self.roots()?)?;
        directory(path)?;
        let rule = self.active()?.into_iter().find(|r| r.rule.name == item.rule).ok_or("This rule is no longer enabled.")?;
        if !rule.matches(path, item.kind.as_deref()) { return Err("The folder no longer matches its rule.".into()); }
        let tree = crate::scan::scan(path, &HashSet::new(), &mut |_| {}).map_err(|e| format!("Cannot check the folder size. {e}"))?;
        let size = &tree.dirs[0];
        if size.partial || size.total < rule.rule.bytes || !rule.old_enough(path, item.kind.as_deref(), now()?)? {
            return Err("The folder can no longer be verified against its size and age limits.".into());
        }
        directory(path)?;
        if item.kind.as_deref() != crate::kinds::of(path).map(|k| k.name) {
            return Err("The folder is no longer the same kind.".into());
        }
        Ok(size.total)
    }
}
