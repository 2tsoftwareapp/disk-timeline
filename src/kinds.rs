//! What a folder is, told by its name and what lies beside it, for folders that a tool can make again.

use std::path::Path;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Kind {
    /// What a person would call it, such as "Rust build output".
    pub name: &'static str,
    /// What brings it back, to follow "comes back": "when you build".
    pub back: &'static str,
}

/// The kind of the folder at `path`. None for anything not known to be safe to make again.
pub fn of(path: &Path) -> Option<Kind> {
    let beside = |name: &str, manifest: &str| {
        path.file_name().is_some_and(|n| n == name) && path.with_file_name(manifest).is_file()
    };
    if beside("node_modules", "package.json") {
        Some(Kind { name: "Node packages", back: "when you install" })
    } else if beside("target", "Cargo.toml") {
        Some(Kind { name: "Rust build output", back: "when you build" })
    } else if path.join("CACHEDIR.TAG").is_file() {
        Some(Kind { name: "Cache", back: "when it is needed" })
    } else {
        None
    }
}
