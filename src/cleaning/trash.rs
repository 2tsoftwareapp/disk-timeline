use std::path::{Path, PathBuf};

#[cfg(target_os = "macos")]
pub(super) fn move_folder(path: &Path) -> Result<Option<PathBuf>, String> {
    let out = std::process::Command::new("/usr/bin/trash").arg("-v").arg(path).output()
        .map_err(|e| format!("Cannot run trash. {e}"))?;
    if !out.status.success() {
        return Err(format!("Trash failed ({}). {}", out.status, String::from_utf8_lossy(&out.stderr).trim()));
    }
    Ok(moved(path, &out.stdout).or_else(|| moved(path, &out.stderr)))
}

#[cfg(any(test, target_os = "macos"))]
fn moved(path: &Path, output: &[u8]) -> Option<PathBuf> {
    let from = path.to_str()?;
    let separator = "\" to \"";
    std::str::from_utf8(output).ok()?.lines().rev().find_map(|line| {
        let names = line.strip_prefix("# Moved \"")?.strip_suffix('"')?;
        let (at, _) = names.rmatch_indices(separator).find(|(at, _)| &names[..*at] == from)?;
        let place = PathBuf::from(&names[at + separator.len()..]);
        (place.is_absolute() && place.exists()).then_some(place)
    })
}

#[cfg(windows)]
pub(super) fn move_folder(path: &Path) -> Result<Option<PathBuf>, String> {
    crate::actions::trash(path)?;
    Ok(None)
}

#[cfg(all(unix, not(target_os = "macos")))]
pub(super) fn move_folder(path: &Path) -> Result<Option<PathBuf>, String> {
    use std::os::unix::fs::MetadataExt;
    use crate::disk;

    let meta = path.symlink_metadata().map_err(|e| format!("Cannot locate the folder. {e}"))?;
    let mut bins = vec![(disk::data().join("Trash"), None)];
    // A volume's trashinfo can give a path relative to the mount point.
    if let Ok(home) = disk::home().metadata() {
        let uid = home.uid().to_string();
        let mut mount = path;
        while let Some(parent) = mount.parent() {
            if !parent.metadata().is_ok_and(|m| m.dev() == meta.dev()) { break; }
            mount = parent;
        }
        bins.push((mount.join(".Trash").join(&uid), Some(mount)));
        bins.push((mount.join(format!(".Trash-{uid}")), Some(mount)));
    }
    crate::actions::trash(path)?;
    Ok(bins.into_iter().filter_map(|(bin, mount)| newest(&bin, mount, path))
        .filter(|(_, place)| place.symlink_metadata().is_ok_and(|m| (m.dev(), m.ino()) == (meta.dev(), meta.ino())))
        .max_by_key(|(time, _)| *time).map(|(_, place)| place))
}

#[cfg(all(unix, any(test, not(target_os = "macos"))))]
fn newest(bin: &Path, mount: Option<&Path>, path: &Path) -> Option<(std::time::SystemTime, PathBuf)> {
    std::fs::read_dir(bin.join("info")).ok()?.filter_map(|entry| {
        let info = entry.ok()?.path();
        if info.extension()? != "trashinfo" || !info.symlink_metadata().ok()?.is_file() { return None; }
        let text = std::fs::read_to_string(&info).ok()?;
        let original = decode(text.lines().find_map(|line| line.strip_prefix("Path="))?)?;
        let original = if original.is_absolute() { original } else { mount?.join(original) };
        if original != path { return None; }
        let name = info.file_stem()?;
        if name == "." || name == ".." { return None; }
        let place = bin.join("files").join(name);
        if !place.is_dir() { return None; }
        Some((info.metadata().ok()?.modified().ok()?, place))
    }).max_by_key(|(time, _)| *time)
}

#[cfg(all(unix, any(test, not(target_os = "macos"))))]
fn decode(text: &str) -> Option<PathBuf> {
    use std::os::unix::ffi::OsStringExt;
    let mut bytes = text.bytes();
    let mut decoded = Vec::new();
    while let Some(b) = bytes.next() {
        decoded.push(if b == b'%' {
            let hex = [bytes.next()?, bytes.next()?];
            u8::from_str_radix(std::str::from_utf8(&hex).ok()?, 16).ok()?
        } else { b });
    }
    Some(std::ffi::OsString::from_vec(decoded).into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cleaning::tests::Test;

    #[test]
    fn quoted_names_and_spaces() {
        let t = Test::new("quoted");
        let from = Path::new(r#"a "quoted" to "b""#);
        let to = t.folder(if cfg!(windows) { "new folder" } else { r#"new "name" to "something"# });
        let out = format!("other output\n# Moved \"{}\" to \"{}\"\n", from.display(), to.display());
        assert_eq!(moved(from, out.as_bytes()), Some(to.clone()));
        std::fs::remove_dir_all(to).unwrap();
        assert_eq!(moved(from, out.as_bytes()), None);
    }

    #[cfg(unix)]
    #[test]
    fn newest_matching_trashinfo() {
        let t = Test::new("freedesktop");
        let bin = t.folder("trash");
        std::fs::create_dir(bin.join("info")).unwrap();
        for (i, path) in ["a%20b", "a%20b", "a+b"].iter().enumerate() {
            let info = bin.join(format!("info/test.{i}.trashinfo"));
            std::fs::write(&info, format!("[Trash Info]\nPath={path}\n")).unwrap();
            std::fs::File::options().write(true).open(info).unwrap()
                .set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(1600000000 + i as u64)).unwrap();
            std::fs::create_dir_all(bin.join(format!("files/test.{i}"))).unwrap();
        }
        assert_eq!(newest(&bin, Some(&bin), &bin.join("a b")).unwrap().1, bin.join("files/test.1"));
    }
}
