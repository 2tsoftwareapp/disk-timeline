use super::{Item, Reading, ToolState, if_present};
#[cfg(windows)]
use super::at;
use std::fs;
use std::path::Path;
#[cfg(any(windows, test))]
use std::path::PathBuf;

/// Desktop's backing disk can be measured even while the daemon is stopped.
pub(crate) fn docker_disk(_home: &Path) -> Reading {
    #[cfg(windows)]
    {
        let Some(local) = std::env::var_os("LOCALAPPDATA") else { return Reading::state(ToolState::NotInstalled) };
        let root = PathBuf::from(local).join(r"Docker\wsl");
        disk_reading(wsl_disks(&root))
    }
    #[cfg(not(windows))]
    {
        let raw = _home.join("Library/Containers/com.docker.docker/Data/vms/0/data/Docker.raw");
        disk_reading(disk_item(&raw, "docker disk", "Docker.raw", "Docker.raw").map(|item| item.into_iter().collect()))
    }
}

fn disk_reading(items: Result<Vec<Item>, String>) -> Reading {
    if items.as_ref().is_ok_and(Vec::is_empty) {
        Reading::state(ToolState::NotInstalled)
    } else {
        Reading::from_items(items)
    }
}

#[cfg(any(windows, test))]
fn wsl_disks(root: &Path) -> Result<Vec<Item>, String> {
    let mut disks = Vec::new();
    super::visit_files(root, |path, meta| {
        if path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("vhdx")) {
            let relative = path.strip_prefix(root).expect("the disk is under Docker/wsl");
            disks.push(Item::new("docker disk", relative.to_string_lossy(), relative.to_string_lossy(), Some(allocated(path, meta)?)));
        }
        Ok(())
    })?;
    Ok(disks)
}

/// The ext4 backing disks of distributions registered for this Windows account.
#[cfg(windows)]
pub(crate) fn wsl() -> Reading {
    use super::command;
    let program = std::env::var_os("SystemRoot")
        .map_or_else(|| PathBuf::from("reg.exe"), |root| PathBuf::from(root).join(r"System32\reg.exe"));
    let args = ["query", r"HKCU\Software\Microsoft\Windows\CurrentVersion\Lxss", "/s"];
    let out = match command::run(&program, &args) {
        Ok(out) => out,
        Err(e) => return Reading::state(ToolState::Failed(e)),
    };
    if !out.status.success() {
        if registry_text(&out.stderr).is_ok_and(|error| error.to_ascii_lowercase().contains("unable to find the specified registry key or value")) {
            return Reading::state(ToolState::NotInstalled);
        }
        return Reading::state(ToolState::Failed(command::failed(&program, &out)));
    }
    Reading::from_items(registry_text(&out.stdout).and_then(|text| wsl_items(&text, |name| std::env::var_os(name))))
}

#[cfg(not(windows))]
pub(crate) fn wsl() -> Reading {
    Reading::state(ToolState::NotInstalled)
}

#[cfg(any(windows, test))]
#[derive(Debug, PartialEq, Eq)]
struct Distro {
    id: String,
    name: String,
    base: String,
    expand: bool,
}

#[cfg(any(windows, test))]
fn parse_registry(text: &str) -> Vec<Distro> {
    let mut distros = Vec::new();
    let mut id = None;
    let mut name = None;
    let mut base = None;
    for line in text.trim_start_matches('\u{feff}').lines().map(str::trim).chain(["HKEY_"]) {
        if line.starts_with("HKEY_") {
            if let (Some(id), Some(name), Some(base)) = (id.take(), name.take(), base.take()) {
                let (base, expand) = base;
                distros.push(Distro { id, name, base, expand });
            }
            id = line.rsplit('\\').next().filter(|key| key.starts_with('{') && key.ends_with('}')).map(str::to_owned);
        } else if let Some((key, value)) = line.split_once(char::is_whitespace) {
            let value = value.trim_start();
            if let Some((kind, data)) = value.split_once(char::is_whitespace)
                && matches!(kind, "REG_SZ" | "REG_EXPAND_SZ")
            {
                match key {
                    "DistributionName" => name = Some(data.trim_start().to_owned()),
                    "BasePath" => base = Some((data.trim_start().to_owned(), kind == "REG_EXPAND_SZ")),
                    _ => {}
                }
            }
        }
    }
    distros
}

#[cfg(any(windows, test))]
fn registry_text(bytes: &[u8]) -> Result<String, String> {
    let invalid = || "Could not decode the Windows registry output.".to_owned();
    if bytes.starts_with(&[0xff, 0xfe]) || bytes.get(1) == Some(&0) {
        let (pairs, remainder) = bytes.as_chunks::<2>();
        if !remainder.is_empty() {
            return Err(invalid());
        }
        let units: Vec<_> = pairs.iter().copied().map(u16::from_le_bytes).collect();
        String::from_utf16(units.strip_prefix(&[0xfeff]).unwrap_or(&units)).map_err(|_| invalid())
    } else {
        std::str::from_utf8(bytes).map(str::to_owned).map_err(|_| invalid())
    }
}

#[cfg(any(windows, test))]
fn wsl_items(text: &str, get: impl Fn(&str) -> Option<std::ffi::OsString>) -> Result<Vec<Item>, String> {
    let mut items = Vec::new();
    for distro in parse_registry(text) {
        let base = if distro.expand { expand_base(&distro.base, &get)? } else { PathBuf::from(&distro.base) };
        let path = base.join("ext4.vhdx");
        if let Some(item) = disk_item(&path, "wsl", &distro.id, &distro.name)? {
            items.push(item);
        }
    }
    Ok(items)
}

#[cfg(any(windows, test))]
fn expand_base(base: &str, get: impl Fn(&str) -> Option<std::ffi::OsString>) -> Result<PathBuf, String> {
    let mut expanded = std::ffi::OsString::new();
    let mut rest = base;
    while let Some((literal, suffix)) = rest.split_once('%') {
        let Some((key, tail)) = suffix.split_once('%') else { break };
        expanded.push(literal);
        expanded.push(get(key).ok_or_else(|| format!("WSL's BasePath refers to the unset variable {key}."))?);
        rest = tail;
    }
    expanded.push(rest);
    Ok(expanded.into())
}

fn disk_item(path: &Path, source: &str, id: &str, name: &str) -> Result<Option<Item>, String> {
    let Some(meta) = if_present(fs::metadata(path), path)? else { return Ok(None) };
    if !meta.is_file() {
        return Err(format!("{} is not a disk image file.", path.display()));
    }
    Ok(Some(Item::new(source, id, name, Some(allocated(path, &meta)?))))
}

#[cfg(unix)]
fn allocated(_path: &Path, meta: &fs::Metadata) -> Result<u64, String> {
    use std::os::unix::fs::MetadataExt;
    Ok(meta.blocks() * 512)
}

#[cfg(windows)]
fn allocated(path: &Path, _meta: &fs::Metadata) -> Result<u64, String> {
    crate::disk::place(path).map(|place| place.bytes).map_err(|e| at(path, e))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::tests::{Temp, file};

    #[test]
    fn registry_keeps_distros_together_and_preserves_paths_with_spaces() {
        let text = r#"
HKEY_CURRENT_USER\Software\Microsoft\Windows\CurrentVersion\Lxss
    DefaultDistribution    REG_SZ    {aaa}
HKEY_CURRENT_USER\Software\Microsoft\Windows\CurrentVersion\Lxss\{aaa}
    BasePath    REG_EXPAND_SZ    %LOCALAPPDATA%\Distro With Spaces
    DistributionName    REG_SZ    Ubuntu tiếng Việt
HKEY_CURRENT_USER\Software\Microsoft\Windows\CurrentVersion\Lxss\{broken}
    BasePath    REG_SZ    C:\Not a distro
HKEY_CURRENT_USER\Software\Microsoft\Windows\CurrentVersion\Lxss\{bbb}
    DistributionName    REG_SZ    Another distro
    BasePath    REG_SZ    \\?\D:\WSL Data\another
"#;
        let wide: Vec<_> = [0xff, 0xfe].into_iter().chain(text.encode_utf16().flat_map(u16::to_le_bytes)).collect();
        let distros = parse_registry(&registry_text(&wide).unwrap());
        assert_eq!(distros.len(), 2);
        assert_eq!(distros[0], Distro {
            id: "{aaa}".into(), name: "Ubuntu tiếng Việt".into(),
            base: r"%LOCALAPPDATA%\Distro With Spaces".into(), expand: true,
        });
        assert_eq!(distros[1].base, r"\\?\D:\WSL Data\another");
        assert!(!distros[1].expand);
        let expanded = expand_base(&distros[0].base, |key| (key == "LOCALAPPDATA").then(|| r"C:\Local Data".into())).unwrap();
        assert_eq!(expanded, Path::new(r"C:\Local Data\Distro With Spaces"));
    }

    #[test]
    fn wsl_measures_only_distros_with_an_ext4_disk() {
        let temp = Temp::new("tools-wsl");
        let path = temp.0.join("subdir with spaces/ext4.vhdx");
        file(&path, 9000);
        let registry = r#"
HKEY_CURRENT_USER\Lxss\{disk}
    DistributionName    REG_SZ    Works
    BasePath    REG_EXPAND_SZ    %FIXTURE%
HKEY_CURRENT_USER\Lxss\{without-disk}
    DistributionName    REG_SZ    No Disk
    BasePath    REG_EXPAND_SZ    %FIXTURE%/missing
"#;
        let items = wsl_items(registry, |_| Some(path.parent().unwrap().as_os_str().to_owned())).unwrap();
        let [item] = items.as_slice() else { panic!() };
        assert_eq!(item.stored.id, "{disk}");
        assert_eq!(item.stored.name, "Works");
        assert_eq!(item.stored.bytes, allocated(&path, &fs::metadata(&path).unwrap()).unwrap());
    }

    #[test]
    fn desktop_finds_vhdx_files_at_any_depth() {
        let temp = Temp::new("tools-vhdx");
        let path = temp.0.join("one/two/Disk with spaces.VHDX");
        file(&path, 200);
        file(&temp.0.join("one/ignored.txt"), 10);
        let disks = wsl_disks(&temp.0).unwrap();
        assert_eq!(disks.len(), 1);
        assert_eq!(disks[0].stored.id, Path::new("one/two/Disk with spaces.VHDX").components().collect::<PathBuf>().to_string_lossy());
        assert!(disks[0].stored.bytes >= 200);
        assert_eq!(disks[0].removal, None);
    }

    #[cfg(unix)]
    #[test]
    fn desktop_raw_uses_allocated_blocks() {
        let temp = Temp::new("tools-sparse-raw");
        assert_eq!(docker_disk(&temp.0).state, ToolState::NotInstalled);
        let raw = temp.0.join("Library/Containers/com.docker.docker/Data/vms/0/data/Docker.raw");
        file(&raw, 512);
        let len = 128 * 1024 * 1024;
        fs::OpenOptions::new().write(true).open(&raw).unwrap().set_len(len).unwrap();
        let reading = docker_disk(&temp.0);
        let [disk] = reading.items.as_slice() else { panic!() };
        let meta = fs::metadata(&raw).unwrap();
        use std::os::unix::fs::MetadataExt;
        assert_eq!(disk.stored.bytes, meta.blocks() * 512);
        assert!(disk.stored.bytes < len);
    }
}
