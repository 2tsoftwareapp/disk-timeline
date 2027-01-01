use std::path::{Path, PathBuf};

pub(super) struct Pattern {
    root: PathBuf,
    parts: Vec<String>,
}

impl Pattern {
    pub(super) fn new(text: &str, home: &Path) -> Result<Self, String> {
        let raw = Path::new(text);
        let path = match raw.strip_prefix("~") {
            Ok(rest) => home.join(rest),
            Err(_) => raw.to_path_buf(),
        };
        if !path.is_absolute() || text.contains("..") || text.contains('\0') {
            return Err("Use an absolute folder pattern or start with ~, without '..'.".into());
        }
        let root = path.ancestors().last().unwrap().to_owned();
        let parts = path.strip_prefix(&root).unwrap().iter().map(|s| s.to_string_lossy().into_owned()).collect();
        let pattern = Self { root, parts };
        if pattern.matches(&pattern.root) || pattern.check(home, false) || pattern.check(home, true) {
            return Err("The pattern could select a root, home or a whole folder directly under home.".into());
        }
        Ok(pattern)
    }

    pub(super) fn matches(&self, path: &Path) -> bool {
        self.check(path, false)
    }

    fn check(&self, path: &Path, child: bool) -> bool {
        let Ok(rest) = path.strip_prefix(&self.root) else { return false };
        let mut names: Vec<_> = rest.iter().map(|s| s.to_str()).collect();
        // Any single component can match some child, including a name that doesn't exist yet.
        if child { names.push(None); }
        glob(&self.parts, &names, |s| s == "**", |part, name| {
            name.is_none_or(|name| {
                let chars: Vec<_> = part.chars().collect();
                let value: Vec<_> = name.chars().collect();
                glob(&chars, &value, |c| *c == '*', |p, c| *p == '?' || p == c)
            })
        })
    }
}

/// Only the most recent star needs to be retried, one more character or folder at a time.
fn glob<P, V>(pattern: &[P], value: &[V], star: impl Fn(&P) -> bool, fits: impl Fn(&P, &V) -> bool) -> bool {
    let (mut p, mut v) = (0, 0);
    let mut retry = None;
    while v < value.len() {
        if p < pattern.len() && star(&pattern[p]) {
            p += 1;
            retry = Some((p, v));
        } else if p < pattern.len() && fits(&pattern[p], &value[v]) {
            p += 1;
            v += 1;
        } else if let Some((after, start)) = retry {
            p = after;
            v = start + 1;
            retry = Some((p, v));
        } else {
            return false;
        }
    }
    pattern[p..].iter().all(star)
}
