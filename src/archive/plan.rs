//! Freeze the selection before creating anything on the destination.

use super::*;

pub(super) fn fits(format: &str, bytes: u64) -> Result<(), String> {
    if bytes >= 1 << 32 && matches!(format.to_ascii_lowercase().as_str(), "msdos" | "vfat" | "fat" | "fat32") {
        return Err("A file of 4 GiB or more cannot be saved on a FAT32 drive.".into());
    }
    Ok(())
}

pub(super) fn kind(meta: &Metadata) -> &'static str {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if meta.file_attributes() & 0x400 != 0 {
            return "skipped";
        }
    }
    if meta.is_dir() {
        "dir"
    } else if meta.is_file() {
        "file"
    } else if cfg!(unix) && meta.is_symlink() {
        "link"
    } else {
        "skipped"
    }
}

pub(super) fn stamp(meta: &Metadata) -> Result<i64, String> {
    let nanos = match meta.modified().map_err(|e| format!("Cannot read the modification time: {e}"))?.duration_since(UNIX_EPOCH) {
        Ok(d) => d.as_nanos() as i128,
        Err(e) => -(e.duration().as_nanos() as i128),
    };
    nanos.try_into().map_err(|_| "The modification time falls outside the archive's date range.".into())
}

pub(super) fn partial(path: &Path) -> PathBuf {
    let mut name = path.as_os_str().to_os_string();
    name.push(".partial");
    name.into()
}

fn selected(path: &Path) -> Result<PathBuf, String> {
    // A trailing slash would make lstat follow the final link.
    let clean: PathBuf = path.components().collect();
    let path = clean.as_path();
    let meta = metadata(path)?;
    if kind(&meta) == "link" || kind(&meta) == "skipped" {
        let absolute = std::path::absolute(path).map_err(at(path))?;
        let parent = absolute.parent().ok_or("Choose a file or folder below the root.")?;
        return Ok(parent.canonicalize().map_err(at(parent))?.join(absolute.file_name().ok_or("Choose a named file.")?));
    }
    path.canonicalize().map_err(at(path))
}

fn collect(source: &Path, relative: &Path, files: &mut Vec<Entry>) -> Result<(), String> {
    name(source)?;
    let meta = metadata(source)?;
    let kind = kind(&meta);
    if kind == "dir" && !same_device(source, source.parent().unwrap())? {
        return Err(format!("{} is the root of a disk.", source.display()));
    }
    files.push(Entry {
        path: relative.into(),
        original: source.into(),
        kind: kind.into(),
        bytes: if matches!(kind, "file" | "link") { meta.len() } else { 0 },
        mtime: stamp(&meta)?,
        source_id: if kind == "skipped" { 0 } else { identity(source)? },
        state: if kind == "skipped" { "skipped" } else { "waiting" }.into(),
        copy_id: None,
        sha256: None,
        copy_mtime: None,
    });
    if kind == "dir" {
        for item in fs::read_dir(source).map_err(at(source))? {
            let item = item.map_err(at(source))?;
            collect(&item.path(), &relative.join(item.file_name()), files)?;
        }
    }
    Ok(())
}

pub(super) fn package(path: &Path) -> bool {
    let Some(ext) = path.extension().and_then(|s| s.to_str()) else { return false };
    matches!(
        ext.to_ascii_lowercase().as_str(),
        "app" | "photoslibrary" | "bundle" | "framework" | "fcpbundle" | "musiclibrary" | "aplibrary" | "logicx" | "band" | "sparsebundle"
    )
}

/// Sorting paths by component puts each folder directly before its descendants.
pub(super) fn separate(roots: &mut [PathBuf]) -> Result<(), String> {
    roots.sort_unstable();
    if roots.windows(2).any(|pair| pair[1].starts_with(&pair[0])) {
        return Err("Choose separate sources and keep the destination outside them.".into());
    }
    Ok(())
}

/// Lowercase Latin letters followed by their canonical decomposition (UnicodeData).
/// The preview must also work on a read-only volume, without probing it with test names.
fn folded(path: &str) -> String {
    use std::collections::HashMap;
    use std::sync::LazyLock;
    static LATIN: LazyLock<HashMap<char, &str>> = LazyLock::new(|| {
        "
        àà áá ââ ãã ää åå çç èè éé êê ëë ìì íí îî ïï ññ òò óó
        ôô õõ öö ùù úú ûû üü ýý ÿÿ āā ăă ąą ćć ĉĉ ċċ čč ďď ēē
        ĕĕ ėė ęę ěě ĝĝ ğğ ġġ ģģ ĥĥ ĩĩ īī ĭĭ įį ĵĵ ķķ ĺĺ ļļ ľľ
        ńń ņņ ňň ōō ŏŏ őő ŕŕ ŗŗ řř śś ŝŝ şş šš ţţ ťť ũũ ūū ŭŭ
        ůů űű ųų ŵŵ ŷŷ źź żż žž ơơ ưư ǎǎ ǐǐ ǒǒ ǔǔ ǖǖ ǘǘ ǚǚ ǜǜ
        ǟǟ ǡǡ ǣǣ ǧǧ ǩǩ ǫǫ ǭǭ ǯǯ ǰǰ ǵǵ ǹǹ ǻǻ ǽǽ ǿǿ ȁȁ ȃȃ ȅȅ ȇȇ
        ȉȉ ȋȋ ȍȍ ȏȏ ȑȑ ȓȓ ȕȕ ȗȗ șș țț ȟȟ ȧȧ ȩȩ ȫȫ ȭȭ ȯȯ ȱȱ ȳȳ
        ḁḁ ḃḃ ḅḅ ḇḇ ḉḉ ḋḋ ḍḍ ḏḏ ḑḑ ḓḓ ḕḕ ḗḗ ḙḙ ḛḛ ḝḝ ḟḟ ḡḡ ḣḣ
        ḥḥ ḧḧ ḩḩ ḫḫ ḭḭ ḯḯ ḱḱ ḳḳ ḵḵ ḷḷ ḹḹ ḻḻ ḽḽ ḿḿ ṁṁ ṃṃ ṅṅ ṇṇ
        ṉṉ ṋṋ ṍṍ ṏṏ ṑṑ ṓṓ ṕṕ ṗṗ ṙṙ ṛṛ ṝṝ ṟṟ ṡṡ ṣṣ ṥṥ ṧṧ ṩṩ ṫṫ
        ṭṭ ṯṯ ṱṱ ṳṳ ṵṵ ṷṷ ṹṹ ṻṻ ṽṽ ṿṿ ẁẁ ẃẃ ẅẅ ẇẇ ẉẉ ẋẋ ẍẍ ẏẏ
        ẑẑ ẓẓ ẕẕ ẖẖ ẗẗ ẘẘ ẙẙ ẛẛ ạạ ảả ấấ ầầ ẩẩ ẫẫ ậậ ắắ ằằ ẳẳ
        ẵẵ ặặ ẹẹ ẻẻ ẽẽ ếế ềề ểể ễễ ệệ ỉỉ ịị ọọ ỏỏ ốố ồồ ổổ ỗỗ
        ộộ ớớ ờờ ởở ỡỡ ợợ ụụ ủủ ứứ ừừ ửử ữữ ựự ỳỳ ỵỵ ỷỷ ỹỹ
        "
        .split_whitespace()
        .map(|pair| {
            let mut chars = pair.chars();
            (chars.next().unwrap(), chars.as_str())
        })
        .collect()
    });
    if path.is_ascii() {
        return path.to_ascii_lowercase();
    }
    let mut result = String::new();
    let mut marks = Vec::new();
    for c in path.chars().flat_map(char::to_lowercase) {
        let mut buf = [0; 4];
        let text = match c {
            '\u{340}' => "\u{300}",
            '\u{341}' => "\u{301}",
            '\u{344}' => "\u{308}\u{301}",
            _ => LATIN.get(&c).copied().unwrap_or_else(|| c.encode_utf8(&mut buf)),
        };
        for ch in text.chars() {
            if matches!(ch, '\u{300}'..='\u{36f}') {
                marks.push(ch);
            } else {
                marks.sort_by_key(combining_class);
                result.extend(marks.drain(..));
                result.push(ch);
            }
        }
    }
    marks.sort_by_key(combining_class);
    result.extend(marks);
    result
}

fn combining_class(c: &char) -> u8 {
    match *c as u32 {
        0x334..=0x338 => 1,
        0x321 | 0x322 | 0x327 | 0x328 => 202,
        0x31b => 216,
        0x316..=0x319
        | 0x31c..=0x320
        | 0x323..=0x326
        | 0x329..=0x333
        | 0x339..=0x33c
        | 0x347..=0x349
        | 0x34d
        | 0x34e
        | 0x353..=0x356
        | 0x359
        | 0x35a => 220,
        0x315 | 0x31a | 0x358 => 232,
        0x35c | 0x35f | 0x362 => 233,
        0x35d | 0x35e | 0x360 | 0x361 => 234,
        0x345 => 240,
        _ => 230,
    }
}

pub(super) fn preview(files: &[Entry], volume: &Volume, free: u64) -> Result<Preview, String> {
    let mut names = HashSet::from([MARKER.to_owned(), MANIFEST.to_owned(), format!("{MANIFEST}.partial")]);
    let mut preview = Preview { files: 0, bytes: 0, free, skipped: Vec::new(), warnings: Vec::new() };
    let format = volume.format.to_ascii_lowercase();
    if fat(&format) || matches!(format.as_str(), "smbfs" | "cifs" | "smb3") {
        preview.warnings.push("tags and permissions are not kept".into());
    }
    #[cfg(target_os = "linux")]
    preview.warnings.push("extended attributes are not kept".into());
    for file in files {
        let path = folded(name(&file.path)?);
        if !names.insert(path.clone()) || (file.kind != "dir" && !names.insert(format!("{path}.partial"))) {
            return Err(format!("Two archive names clash at {}.", file.path.display()));
        }
        if file.kind == "skipped" {
            preview.skipped.push(file.original.clone());
        } else if file.kind != "dir" {
            fits(&format, file.bytes)?;
            if format.is_empty() && file.bytes >= 1 << 32 {
                preview.warnings.push(format!("{} may exceed the drive's 4 GiB file limit.", file.original.display()));
            }
            preview.files += 1;
            preview.bytes = preview.bytes.checked_add(file.bytes).ok_or("The selected files are too large.")?;
        }
    }
    Ok(preview)
}

fn reserve(root: &Path, date: &str) -> Result<PathBuf, String> {
    for n in 1.. {
        let folder = root.join(format!("{date}-{n}"));
        match fs::create_dir(&folder) {
            Ok(()) => {
                return Ok(folder);
            }
            Err(e) if e.kind() == ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(at(&folder)(e)),
        }
    }
    unreachable!()
}

pub(super) fn plan_on(
    sources: &[PathBuf],
    destination: &Path,
    home: &Path,
    free: u64,
    volume: &Volume,
    same: fn(&Path, &Path) -> Result<bool, String>,
) -> Result<(PathBuf, Vec<Entry>, Preview), String> {
    if sources.is_empty() {
        return Err("Choose at least one file or folder.".into());
    }
    let destination = destination.canonicalize().map_err(at(destination))?;
    directory(&destination)?;
    if metadata(&destination)?.permissions().readonly() {
        return Err("The destination is read-only.".into());
    }
    let home = home.canonicalize().map_err(at(home))?;
    // Emptying the trash would take the archive with it.
    if crate::desktop::in_trash(&destination, &home) {
        return Err("Choose a destination outside the Trash.".into());
    }
    let mut roots: Vec<PathBuf> = Vec::new();
    for source in sources {
        let path = selected(source)?;
        let parent = path.parent().ok_or("A disk root cannot be archived.")?;
        if path == home || home.starts_with(&path) {
            return Err("Choose files or folders inside your home folder, or elsewhere on disk.".into());
        }
        if parent.ancestors().any(package) {
            return Err(format!("Choose the entire package containing {}.", path.display()));
        }
        if destination.starts_with(&path) {
            return Err("Choose separate sources and keep the destination outside them.".into());
        }
        let device_path = if matches!(kind(&metadata(&path)?), "link" | "skipped") { parent } else { &path };
        if same(device_path, &destination)? {
            return Err("Choose a destination on a different disk.".into());
        }
        roots.push(path);
    }
    separate(&mut roots)?;
    let mut files = Vec::new();
    for path in roots {
        collect(&path, Path::new(path.file_name().unwrap()), &mut files)?;
    }
    #[cfg(target_os = "macos")]
    if fat(&volume.format.to_ascii_lowercase()) {
        // These drives cannot hold a resource fork, and the file may be useless without it.
        for file in files.iter_mut().filter(|f| f.kind == "file") {
            if fs::metadata(file.original.join("..namedfork/rsrc")).is_ok_and(|fork| fork.len() > 0) {
                (file.kind, file.state) = ("skipped".into(), "skipped".into());
                (file.bytes, file.source_id) = (0, 0);
            }
        }
    }
    let summary = preview(&files, volume, free)?;
    Ok((destination, files, summary))
}

pub(super) fn prepare_on(
    db: &Connection,
    sources: &[PathBuf],
    destination: &Path,
    keep: bool,
    home: &Path,
    free: u64,
    volume: &Volume,
    same: fn(&Path, &Path) -> Result<bool, String>,
) -> Result<i64, String> {
    let (destination, mut files, summary) = plan_on(sources, destination, home, free, volume, same)?;
    if summary.bytes > free {
        return Err("There is not enough free space on the archive drive.".into());
    }
    let format = volume.format.to_ascii_lowercase();
    let root = destination.join(ROOT);
    if !present(&root)? {
        create_folder(&root)?;
    }
    directory(&root)?;
    if !same_device(&root, &destination)? {
        return Err("The archive folder is on another disk.".into());
    }
    let (date, token, fallback): (String, String, String) = db
        .query_row("SELECT date('now','localtime'),hex(randomblob(16)),hex(randomblob(16))", [], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .map_err(sql)?;
    let drive = drive_id(&root, volume, &fallback)?;
    let folder = reserve(&root, &date)?;
    write_id(&folder.join(MARKER), &token)?;
    for file in files.iter_mut().filter(|f| f.kind == "dir") {
        let path = folder.join(&file.path);
        create_folder(&path)?;
        if !fat(&format) {
            file.copy_id = Some(identity(&path)?);
        }
        file.state = "verified".into();
    }

    let tx = db.unchecked_transaction().map_err(sql)?;
    tx.execute(
        "INSERT INTO archive_jobs(drive_id,destination,folder,token,archived,keep,state,format)
        VALUES(?1,?2,?3,?4,?5,?6,'waiting',?7)",
        params![drive, name(&destination)?, name(folder.strip_prefix(&root).unwrap())?, token, date, keep, format],
    )
    .map_err(sql)?;
    let id = tx.last_insert_rowid();
    for f in files {
        tx.execute(
            "INSERT INTO archive_files(job,path,original,kind,bytes,mtime,source_id,state,copy_id)
            VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9)",
            params![id, name(&f.path)?, name(&f.original)?, f.kind, f.bytes, f.mtime, f.source_id, f.state, f.copy_id],
        )
        .map_err(sql)?;
    }
    tx.commit().map_err(sql)?;
    Ok(id)
}
