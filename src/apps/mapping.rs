use super::Installed;
use std::borrow::Cow;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

pub(crate) const OTHER: &str = "/other";
pub(crate) const MACOS: &str = "/macos";

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Platform {
    Mac,
    Windows,
    Linux,
}

impl Platform {
    pub(super) const CURRENT: Self = if cfg!(target_os = "macos") {
        Self::Mac
    } else if cfg!(windows) {
        Self::Windows
    } else {
        Self::Linux
    };

    fn key<'a>(self, text: &'a str) -> Cow<'a, str> {
        if self == Self::Windows {
            text.to_ascii_lowercase().into()
        } else {
            text.into()
        }
    }

    fn path(self, path: &Path) -> Cow<'_, Path> {
        if self == Self::Windows {
            PathBuf::from(
                path.to_string_lossy()
                    .replace('\\', "/")
                    .to_ascii_lowercase(),
            )
            .into()
        } else {
            path.into()
        }
    }

    pub(super) fn same_path(self, a: &Path, b: &Path) -> bool {
        self.path(a) == self.path(b)
    }

    pub(super) fn volume(self, path: &Path) -> Option<PathBuf> {
        match self {
            Self::Mac => {
                let volume = path.strip_prefix("/Volumes").ok()?.components().next()?;
                Some(Path::new("/Volumes").join(volume.as_os_str()))
            }
            Self::Windows => {
                let root = path
                    .ancestors()
                    .find(|p| p.has_root() && p.parent().is_none())?;
                Some(root.to_path_buf())
            }
            Self::Linux => None,
        }
    }
}

pub(super) struct Owners<'a> {
    platform: Platform,
    home: Cow<'a, Path>,
    ids: HashMap<Cow<'a, str>, &'a str>,
    names: HashMap<Cow<'a, str>, Option<&'a str>>,
    titles: HashMap<&'a str, &'a str>,
    paths: HashMap<Cow<'a, Path>, Option<&'a str>>,
}

fn add_owner<K: std::hash::Hash + Eq, V: Copy + Eq>(
    map: &mut HashMap<K, Option<V>>,
    key: K,
    owner: V,
) {
    map.entry(key)
        .and_modify(|known| {
            if *known != Some(owner) {
                *known = None;
            }
        })
        .or_insert(Some(owner));
}

impl<'a> Owners<'a> {
    pub(super) fn new(platform: Platform, home: &'a Path, installed: &'a [Installed]) -> Self {
        let mut owners = Self {
            platform,
            home: platform.path(home),
            ids: HashMap::new(),
            names: HashMap::new(),
            titles: HashMap::new(),
            paths: HashMap::new(),
        };
        for app in installed {
            let id = app.id.as_str();
            owners.ids.entry(platform.key(id)).or_insert(id);
            owners.titles.entry(id).or_insert(&app.name);
            add_owner(&mut owners.names, platform.key(&app.name), id);
            if !app.path.as_os_str().is_empty() {
                add_owner(&mut owners.paths, platform.path(&app.path), id);
            }
        }
        owners
    }

    pub(super) fn name(&self, id: &str) -> &str {
        if id == MACOS {
            "macOS"
        } else {
            self.titles[id]
        }
    }

    pub(super) fn at_installation(&self, path: &Path) -> Option<&'a str> {
        self.paths
            .get(self.platform.path(path).as_ref())
            .copied()
            .flatten()
    }

    pub(super) fn owner(&self, path: &Path) -> Option<&'a str> {
        self.platform
            .path(path)
            .ancestors()
            .find_map(|part| self.paths.get(part).copied().flatten())
            .or_else(|| self.data(path))
    }

    pub(super) fn data(&self, path: &Path) -> Option<&'a str> {
        let path = self.platform.path(path);
        let mut parts = path
            .strip_prefix(&self.home)
            .ok()?
            .iter()
            .map(|part| part.to_str());
        let scope = parts.next()??;
        match self.platform {
            Platform::Mac if scope == "Library" => {
                let (scope, name) = (parts.next()??, parts.next()??);
                self.mac(scope, name).or_else(|| {
                    // Chrome keeps its data in "Google/Chrome". Together the two folders spell the app's name.
                    let product = parts.next()??;
                    self.mac_named(scope, &format!("{name} {product}"))
                })
            }
            Platform::Windows if scope == "appdata" => {
                if !matches!(parts.next()??, "local" | "roaming" | "locallow") {
                    return None;
                }
                self.named(parts.next()??)
                    .or_else(|| self.named(parts.next()??))
            }
            Platform::Linux => {
                let name = match scope {
                    ".local" if parts.next()?? == "share" => parts.next()??,
                    ".var" if parts.next()?? == "app" => {
                        return self.ids.get(parts.next()??).copied();
                    }
                    ".config" | ".cache" | "snap" => parts.next()??,
                    _ => return None,
                };
                self.named(name)
            }
            _ => None,
        }
    }

    fn named(&self, name: &str) -> Option<&'a str> {
        self.ids
            .get(name)
            .copied()
            .or_else(|| self.names.get(name).copied().flatten())
    }

    fn mac(&self, scope: &str, name: &str) -> Option<&'a str> {
        let id = match scope {
            "Preferences" => name.strip_suffix(".plist").unwrap_or(name),
            "Saved Application State" => name.strip_suffix(".savedState").unwrap_or(name),
            "Caches"
            | "Application Support"
            | "Containers"
            | "Group Containers"
            | "Logs"
            | "HTTPStorages"
            | "WebKit" => name,
            _ => return None,
        };
        if let Some(app) = self.ids.get(id) {
            return Some(app);
        }
        let id = if scope == "Group Containers" {
            group_id(id)
        } else {
            id
        };
        let mut prefix = id;
        loop {
            if let Some(app) = self.ids.get(prefix) {
                return Some(app);
            }
            let Some((parent, suffix)) = prefix.rsplit_once('.') else {
                break;
            };
            if suffix.is_empty() {
                break;
            }
            prefix = parent;
        }
        if let Some(app) = self.mac_named(scope, name) {
            return Some(app);
        }
        id.strip_prefix("com.apple.")
            .filter(|suffix| !suffix.is_empty())
            .map(|_| MACOS)
    }

    fn mac_named(&self, scope: &str, name: &str) -> Option<&'a str> {
        matches!(scope, "Application Support" | "Caches")
            .then(|| self.names.get(name).copied().flatten())
            .flatten()
    }
}

fn group_id(name: &str) -> &str {
    match name.split_once('.') {
        Some(("group", id)) => id,
        Some((team, id))
            if team.len() == 10
                && team
                    .bytes()
                    .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit()) =>
        {
            id
        }
        _ => name,
    }
}
