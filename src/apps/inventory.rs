use super::Installed;
use std::path::{Path, PathBuf};

#[cfg(not(windows))]
fn entries(dir: &Path) -> Result<Vec<PathBuf>, String> {
    let read = |e| format!("Could not list {}: {e}", dir.display());
    match std::fs::read_dir(dir) {
        Ok(entries) => entries
            .map(|entry| entry.map(|e| e.path()).map_err(read))
            .collect(),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(e) => Err(read(e)),
    }
}

#[cfg(target_os = "macos")]
pub(super) fn native(home: &Path) -> Result<Vec<Installed>, String> {
    mac_apps(
        &[
            "/Applications".into(),
            home.join("Applications"),
            "/System/Applications".into(),
        ],
        plutil,
    )
}

#[cfg(target_os = "macos")]
fn plutil(plist: &Path) -> Result<String, String> {
    let out = std::process::Command::new("/usr/bin/plutil")
        .args(["-extract", "CFBundleIdentifier", "raw", "-o", "-"])
        .arg(plist)
        .output()
        .map_err(|e| format!("Could not run plutil for {}: {e}", plist.display()))?;
    if !out.status.success() {
        return Err(format!(
            "Could not read the bundle identifier in {}.",
            plist.display()
        ));
    }
    String::from_utf8(out.stdout)
        .map_err(|_| format!("The bundle identifier in {} is not text.", plist.display()))
}

#[cfg(any(target_os = "macos", test))]
fn bundle_id(text: &str) -> Option<&str> {
    let id = text.trim();
    (!id.is_empty()
        && id.split('.').all(|part| {
            !part.is_empty() && part.bytes().all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
        }))
    .then_some(id)
}

#[cfg(any(target_os = "macos", all(test, not(windows))))]
fn mac_apps(
    roots: &[PathBuf],
    read_id: impl Fn(&Path) -> Result<String, String> + Sync,
) -> Result<Vec<Installed>, String> {
    use std::collections::HashMap;
    use std::sync::{LazyLock, Mutex};
    use std::time::SystemTime;

    const WORKERS: usize = 4;
    type Cache = HashMap<PathBuf, (SystemTime, String)>;
    // Keeping this lock through the read also bounds plutil across simultaneous listings.
    static CACHE: LazyLock<Mutex<Cache>> = LazyLock::new(|| Mutex::new(HashMap::new()));

    let mut cache = CACHE
        .lock()
        .map_err(|_| "Could not open the bundle identifier cache.".to_string())?;
    let mut apps = Vec::new();
    let mut missing = Vec::new();
    for root in roots {
        let mut pending = entries(root)?
            .into_iter()
            .map(|path| (path, true))
            .collect::<Vec<_>>();
        while let Some((path, first_level)) = pending.pop() {
            let metadata = match std::fs::symlink_metadata(&path) {
                Ok(meta) => meta,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
                Err(e) => return Err(format!("Could not inspect {}: {e}", path.display())),
            };
            if path.extension().is_none_or(|ext| ext != "app") {
                if first_level && metadata.is_dir() {
                    pending.extend(entries(&path)?.into_iter().map(|path| (path, false)));
                }
                continue;
            }
            if !metadata.is_dir() && !metadata.is_symlink() {
                continue;
            }
            let plist = path.join("Contents/Info.plist");
            let modified = match std::fs::metadata(&plist).and_then(|meta| meta.modified()) {
                Ok(at) => at,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
                Err(e) => return Err(format!("Could not inspect {}: {e}", plist.display())),
            };
            let name = path
                .file_stem()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned();
            match cache.get(&plist) {
                Some((at, id)) if *at == modified => apps.push(Installed {
                    id: id.clone(),
                    name,
                    path,
                }),
                _ => missing.push((plist, modified, name, path)),
            }
        }
    }

    let fresh = std::thread::scope(|scope| {
        let read_id = &read_id;
        let mut workers = Vec::new();
        for batch in missing.chunks(missing.len().div_ceil(WORKERS).max(1)) {
            workers.push(scope.spawn(move || {
                batch
                    .iter()
                    .map(|(plist, at, name, path)| {
                        // One odd app must not hide the others. Its path stands in, so it still counts as installed.
                        let id = read_id(plist)
                            .ok()
                            .and_then(|text| bundle_id(&text).map(str::to_owned))
                            .unwrap_or_else(|| path.to_string_lossy().into_owned());
                        (
                            plist.clone(),
                            *at,
                            Installed {
                                id,
                                name: name.clone(),
                                path: path.clone(),
                            },
                        )
                    })
                    .collect::<Vec<_>>()
            }));
        }
        let mut fresh = Vec::new();
        for worker in workers {
            fresh.extend(
                worker
                    .join()
                    .map_err(|_| "Could not finish reading bundle identifiers.".to_string())?,
            );
        }
        Ok::<_, String>(fresh)
    })?;
    for (plist, at, app) in fresh {
        cache.insert(plist, (at, app.id.clone()));
        apps.push(app);
    }
    Ok(apps)
}

#[cfg(windows)]
pub(super) fn native(_home: &Path) -> Result<Vec<Installed>, String> {
    const KEYS: [&str; 3] = [
        r"HKEY_LOCAL_MACHINE\Software\Microsoft\Windows\CurrentVersion\Uninstall",
        r"HKEY_LOCAL_MACHINE\Software\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall",
        r"HKEY_CURRENT_USER\Software\Microsoft\Windows\CurrentVersion\Uninstall",
    ];
    let mut apps = Vec::new();
    for key in KEYS {
        apps.extend(registry_apps(&query_registry(key)?));
    }
    Ok(apps)
}

#[cfg(windows)]
fn query_registry(key: &str) -> Result<String, String> {
    use std::os::windows::process::CommandExt;
    use std::process::Command;

    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let query = |path: &str, recursive: bool| {
        let mut cmd = Command::new("reg.exe");
        cmd.creation_flags(CREATE_NO_WINDOW).args(["query", path]);
        if recursive {
            cmd.arg("/s");
        }
        cmd.output()
            .map_err(|e| format!("Could not query installed apps in the registry: {e}"))
    };
    let text = |bytes: Vec<u8>| {
        registry_text(&bytes).ok_or_else(|| format!("Could not read registry text for {key}."))
    };

    let out = query(key, true)?;
    if out.status.success() {
        return text(out.stdout);
    }

    // A missing key and a failed read have the same exit status. Ask the nearest readable
    // parent whether its child exists, so a failed read cannot look like an uninstalled app.
    let mut child = key;
    while let Some((parent, _)) = child.rsplit_once('\\') {
        let out = query(parent, false)?;
        if out.status.success() {
            if !text(out.stdout)?
                .lines()
                .any(|line| line.trim().eq_ignore_ascii_case(child))
            {
                return Ok(String::new());
            }
            break;
        }
        child = parent;
    }
    Err(format!("Could not read installed apps in {key}."))
}

#[cfg(any(windows, test))]
fn registry_text(bytes: &[u8]) -> Option<String> {
    let utf16 = bytes
        .strip_prefix(&[0xff, 0xfe])
        .or_else(|| (bytes.get(1) == Some(&0)).then_some(bytes));
    if let Some(bytes) = utf16 {
        let (pairs, tail) = bytes.as_chunks::<2>();
        if !tail.is_empty() {
            return None;
        }
        let units: Vec<_> = pairs.iter().copied().map(u16::from_le_bytes).collect();
        String::from_utf16(&units).ok()
    } else {
        std::str::from_utf8(bytes)
            .ok()
            .map(|text| text.trim_start_matches('\u{feff}').to_owned())
    }
}

#[cfg(any(windows, test))]
fn registry_apps(text: &str) -> Vec<Installed> {
    let mut apps = Vec::new();
    let (mut key, mut name, mut location) = ("", "", "");
    for line in text.lines().chain(["HKEY_"]) {
        let line = line.trim_end();
        if line.starts_with("HKEY_") {
            if !name.is_empty()
                && key
                    .to_ascii_lowercase()
                    .rsplit_once("\\uninstall\\")
                    .is_some_and(|(_, subkey)| !subkey.is_empty() && !subkey.contains('\\'))
            {
                apps.push(Installed {
                    id: key.to_ascii_lowercase(),
                    name: name.into(),
                    path: PathBuf::from(location.trim_matches('"')),
                });
            }
            (key, name, location) = (line, "", "");
        } else if let Some((field, tail)) = line.trim_start().split_once(char::is_whitespace)
            && let Some((kind, value)) = tail.trim_start().split_once(char::is_whitespace)
            && matches!(kind, "REG_SZ" | "REG_EXPAND_SZ")
        {
            if field.eq_ignore_ascii_case("DisplayName") {
                name = value.trim();
            } else if field.eq_ignore_ascii_case("InstallLocation") {
                location = value.trim();
            }
        }
    }
    apps
}

#[cfg(not(any(target_os = "macos", windows)))]
pub(super) fn native(home: &Path) -> Result<Vec<Installed>, String> {
    let dirs = [
        (home.join(".local/share/applications"), false),
        ("/usr/local/share/applications".into(), false),
        ("/usr/share/applications".into(), false),
        (
            home.join(".local/share/flatpak/exports/share/applications"),
            false,
        ),
        ("/var/lib/flatpak/exports/share/applications".into(), false),
        ("/var/lib/snapd/desktop/applications".into(), true),
    ];
    let mut apps = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for (dir, snap) in dirs {
        for path in entries(&dir)? {
            if path.extension().is_none_or(|ext| ext != "desktop") {
                continue;
            }
            let Some(stem) = path.file_stem().and_then(|name| name.to_str()) else {
                continue;
            };
            if seen.contains(stem) {
                continue;
            }
            let text = match std::fs::read_to_string(&path) {
                Ok(text) => text,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
                Err(e) => return Err(format!("Could not read {}: {e}", path.display())),
            };
            seen.insert(stem.to_owned());
            apps.extend(desktop_app(&path, &text, snap));
        }
    }
    Ok(apps)
}

#[cfg(any(test, not(any(target_os = "macos", windows))))]
fn desktop_app(path: &Path, text: &str, snap: bool) -> Option<Installed> {
    let stem = path.file_stem()?.to_str()?;
    let mut in_entry = false;
    let mut name = "";
    let mut kind = "";
    let mut instance = "";
    let mut hidden = false;
    for line in text.trim_start_matches('\u{feff}').lines().map(str::trim) {
        if line.starts_with('[') {
            if in_entry {
                break;
            }
            in_entry = line == "[Desktop Entry]";
        } else if in_entry && let Some((key, value)) = line.split_once('=') {
            match key {
                "Name" => name = value,
                "Type" => kind = value,
                "Hidden" => hidden = value == "true",
                "X-SnapInstanceName" => instance = value,
                _ => {}
            }
        }
    }
    if kind != "Application" || hidden || name.is_empty() {
        return None;
    }
    let id = if snap && !instance.is_empty() {
        instance
    } else if snap {
        stem.rsplit_once('_').map_or(stem, |(package, _)| package)
    } else {
        stem
    };
    Some(Installed {
        id: id.into(),
        name: desktop_name(name),
        path: path.to_path_buf(),
    })
}

#[cfg(any(test, not(any(target_os = "macos", windows))))]
fn desktop_name(text: &str) -> String {
    let mut name = String::new();
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            let escaped = match chars.next() {
                Some('s') => ' ',
                Some('n') => '\n',
                Some('r') => '\r',
                Some('t') => '\t',
                Some('\\') | None => '\\',
                Some(other) => {
                    name.push('\\');
                    other
                }
            };
            name.push(escaped);
        } else {
            name.push(c);
        }
    }
    name
}

#[cfg(test)]
#[path = "inventory_tests.rs"]
mod tests;
