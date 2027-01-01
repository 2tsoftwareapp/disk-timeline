use super::command::{self, Action};
use super::{Item, Reading, ToolState};
use rusqlite::Connection;
use std::collections::{BTreeMap, HashMap};
use std::path::Path;
use std::process::Output;

const DETAIL: &[&str] = &["system", "df", "-v", "--format", "json"];
const SUMMARY: &[&str] = &["system", "df", "--format", "{{json .}}"];

/// Docker's logical usage, which overlaps the Desktop disk image.
pub(crate) fn docker(home: &Path) -> Reading {
    let program = command::find("docker", home);
    read(program.as_deref(), |program, args| command::run(program, args))
}

fn read(program: Option<&Path>, run: impl Fn(&Path, &[&str]) -> Result<Output, String>) -> Reading {
    let Some(program) = program else { return Reading::state(ToolState::NotInstalled) };
    let result = (|| {
        let out = run(program, DETAIL).map_err(ToolState::Failed)?;
        let mut text = response(program, &out)?;
        // Older releases interpret the word "json" as literal template text.
        let fallback;
        if text.trim() == "json" {
            fallback = run(program, &["system", "df", "-v", "--format", "{{json .}}"]).map_err(ToolState::Failed)?;
            text = response(program, &fallback)?;
        }

        let db = Connection::open_in_memory().map_err(json_error)?;
        let mut report = parse(&db, program, text).map_err(ToolState::Failed)?;
        if report.layers.is_none() && report.image_shared.iter().any(|size| *size != Some(0)) {
            // Per-image shared sizes overlap. Only a deduplicated total can account for all of them.
            if let Ok(out) = run(program, SUMMARY) && let Ok(text) = response(program, &out) {
                report.layers = image_total(&db, text, report.image_shared.len()).ok().flatten();
            }
        }
        report.add_shared();
        Ok(report.items)
    })();
    match result {
        Ok(items) => Reading::from_items(Ok(items)),
        Err(state) => Reading::state(state),
    }
}

fn response<'a>(program: &Path, out: &'a Output) -> Result<&'a str, ToolState> {
    if out.status.success() {
        return std::str::from_utf8(&out.stdout)
            .map_err(|_| ToolState::Failed("Docker's usage report was not UTF-8.".into()));
    }
    let reason = command::failed(program, out);
    let message = String::from_utf8_lossy(&out.stderr).to_ascii_lowercase();
    let denied = ["permission denied", "access is denied", "access denied"].iter().any(|s| message.contains(s));
    let unavailable = ["cannot connect to the docker daemon", "is the docker daemon running",
        "docker desktop is not running", "docker daemon is not running"]
        .iter().any(|s| message.contains(s))
        || (message.contains("connect") && ["connection refused", "no such file or directory", "cannot find the file specified"]
            .iter().any(|s| message.contains(s)));
    Err(if unavailable && !denied { ToolState::NotRunning } else { ToolState::Failed(reason) })
}

#[derive(Default)]
struct Report {
    items: Vec<Item>,
    layers: Option<u64>,
    image_shared: Vec<Option<u64>>,
}

impl Report {
    fn add_shared(&mut self) {
        if self.image_shared.iter().all(|size| *size == Some(0)) {
            return;
        }
        let unique = self.items.iter().filter(|i| i.stored.source == "docker image")
            .try_fold(0u64, |sum, i| i.size_known.then_some(i.stored.bytes).and_then(|size| sum.checked_add(size)));
        let shared = self.layers.zip(unique).and_then(|(total, unique)| total.checked_sub(unique))
            .or_else(|| {
                // With exactly two images, every shared layer belongs to both of them.
                match self.image_shared.as_slice() {
                    [Some(a), Some(b)] if a == b => Some(*a),
                    _ => None,
                }
            });
        if let Some(shared) = shared.filter(|&bytes| bytes > 0) {
            self.items.push(Item::new("docker image", "shared-layers", "Shared layers", Some(shared)));
        }
    }
}

type Fields = BTreeMap<String, String>;

fn json_error(e: rusqlite::Error) -> ToolState {
    ToolState::Failed(format!("Could not read Docker JSON: {e}"))
}

fn json_fields(db: &Connection, json: &str, kind: &str) -> Result<Vec<(String, String)>, String> {
    let rows = (|| {
        let mut query = db.prepare(
            "SELECT CAST(key AS TEXT), CAST(value AS TEXT)
             FROM json_each(?1) WHERE type != 'null' AND json_type(?1) = ?2",
        )?;
        query.query_map([json, kind], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<_>>()
    })();
    rows.map_err(|e| format!("Could not read Docker JSON: {e}"))
}

fn objects(db: &Connection, text: &str) -> Result<Vec<Fields>, String> {
    let text = text.trim();
    let valid = |json: &str| -> rusqlite::Result<bool> {
        db.query_row("SELECT json_valid(?1)", [json], |r| r.get(0))
    };
    let whole = valid(text).map_err(|e| e.to_string())?;
    let mut objects = Vec::new();
    for part in if whole { vec![text] } else { text.lines().map(str::trim).filter(|l| !l.is_empty()).collect() } {
        if part.starts_with('[') {
            for (_, row) in json_fields(db, part, "array")? {
                if !row.starts_with('{') {
                    return Err("Docker returned a non-object row.".into());
                }
                objects.push(json_fields(db, &row, "object")?.into_iter().collect());
            }
        } else if part.starts_with('{') {
            objects.push(json_fields(db, part, "object")?.into_iter().collect());
        } else {
            return Err("Docker did not return a JSON usage report.".into());
        }
    }
    Ok(objects)
}

#[derive(Clone, Copy)]
enum Kind {
    Image,
    Container,
    Volume,
    Cache,
}

impl Kind {
    fn from_type(kind: &str) -> Option<Self> {
        match kind.to_ascii_lowercase().as_str() {
            "image" | "images" => Some(Self::Image),
            "container" | "containers" => Some(Self::Container),
            "volume" | "volumes" | "local volumes" => Some(Self::Volume),
            "cache" | "build cache" | "buildcache" => Some(Self::Cache),
            _ => None,
        }
    }

    fn infer(fields: &Fields) -> Option<Self> {
        ["Repository", "UniqueSize", "SharedSize", "Containers"].iter().any(|k| fields.contains_key(*k)).then_some(Self::Image)
            .or_else(|| ["Names", "LocalVolumes", "Image", "Status"].iter().any(|k| fields.contains_key(*k)).then_some(Self::Container))
            .or_else(|| fields.contains_key("Name").then_some(Self::Volume))
            .or_else(|| ["CacheType", "LastUsedAt", "LastUsedSince", "UsageCount"].iter().any(|k| fields.contains_key(*k)).then_some(Self::Cache))
    }
}

fn field<'a>(row: &'a Fields, keys: &[&str]) -> Option<&'a str> {
    keys.iter().find_map(|key| row.get(*key).map(String::as_str).filter(|s| !matches!(*s, "" | "N/A" | "-")))
}

fn number(row: &Fields, keys: &[&str]) -> Option<u64> {
    field(row, keys).and_then(size)
}

fn boolean(row: &Fields, keys: &[&str]) -> Option<bool> {
    match field(row, keys)? {
        "1" | "true" => Some(true),
        "0" | "false" => Some(false),
        _ => None,
    }
}

fn size(text: &str) -> Option<u64> {
    let text = text.trim();
    let end = text.find(|c: char| !c.is_ascii_digit() && c != '.').unwrap_or(text.len());
    let (digits, unit) = text.split_at(end);
    let power = match unit.trim().to_ascii_lowercase().as_str() {
        "" | "b" => 0,
        "kb" => 1,
        "mb" => 2,
        "gb" => 3,
        "tb" => 4,
        "pb" => 5,
        "eb" => 6,
        _ => return None,
    };
    let (whole, fraction) = digits.split_once('.').unwrap_or((digits, ""));
    let scale = 1000u128.pow(power);
    let whole = whole.parse::<u128>().ok()?.checked_mul(scale)?;
    let fraction = if fraction.is_empty() {
        0
    } else {
        fraction.parse::<u128>().ok()?.checked_mul(scale)? / 10u128.checked_pow(fraction.len().try_into().ok()?)?
    };
    whole.checked_add(fraction)?.try_into().ok()
}

fn parse(db: &Connection, program: &Path, text: &str) -> Result<Report, String> {
    let mut report = Report::default();
    let mut seen = HashMap::<_, usize>::new();
    let mut add = |report: &mut Report, kind, fields: &Fields| {
        if let Some(item) = item(program, kind, fields) {
            let key = (item.stored.source.clone(), item.stored.id.clone());
            if let Some(&index) = seen.get(&key) {
                let previous = &mut report.items[index];
                if !previous.size_known && item.size_known {
                    previous.stored.bytes = item.stored.bytes;
                    previous.size_known = true;
                }
                return;
            }
            seen.insert(key, report.items.len());
            if matches!(kind, Kind::Image) {
                report.image_shared.push(number(fields, &["SharedSize"]));
            }
            report.items.push(item);
        }
    };
    for fields in objects(db, text)? {
        report.layers = number(&fields, &["LayersSize", "ImagesSize"]).or(report.layers);
        let mut grouped = fields.is_empty() || fields.contains_key("LayersSize") || fields.contains_key("ImagesSize");
        for (key, kind) in [("Images", Kind::Image), ("Containers", Kind::Container), ("Volumes", Kind::Volume), ("BuildCache", Kind::Cache)] {
            if let Some(rows) = fields.get(key).filter(|rows| rows.starts_with('[')) {
                grouped = true;
                for row in objects(db, rows)? {
                    add(&mut report, kind, &row);
                }
            }
        }
        if grouped {
            continue;
        }
        let kind = field(&fields, &["Type"]).and_then(Kind::from_type).or_else(|| Kind::infer(&fields));
        if fields.contains_key("TotalCount") {
            if matches!(kind, Some(Kind::Image)) {
                report.layers = number(&fields, &["Size"]).or(report.layers);
            }
        } else if let Some(kind) = kind {
            add(&mut report, kind, &fields);
        } else {
            return Err("Docker returned an unrecognized usage row.".into());
        }
    }
    Ok(report)
}

fn image_total(db: &Connection, text: &str, image_count: usize) -> Result<Option<u64>, String> {
    Ok(objects(db, text)?.iter()
        .find(|row| field(row, &["Type"]).is_some_and(|kind| kind.eq_ignore_ascii_case("images")))
        .filter(|row| number(row, &["TotalCount"]).is_none_or(|count| count == image_count as u64))
        .and_then(|row| number(row, &["Size"])))
}

fn item(program: &Path, kind: Kind, row: &Fields) -> Option<Item> {
    let id = field(row, &["ID", "Id"]);
    let bytes = number(row, &["Size"]);
    let mut item = match kind {
        Kind::Image => {
            let shared = number(row, &["SharedSize"]);
            let unique = number(row, &["UniqueSize"]).or_else(|| bytes.zip(shared).and_then(|(total, shared)| total.checked_sub(shared)));
            let repository = field(row, &["Repository"]);
            let tag = field(row, &["Tag"]);
            let name = match (repository, tag) {
                (Some(repo), Some(tag)) if repo != "<none>" && tag != "<none>" => Some(format!("{repo}:{tag}")),
                (Some(repo), _) if repo != "<none>" => Some(repo.into()),
                _ => None,
            };
            let key = id.or(name.as_deref())?;
            let mut image = Item::new("docker image", key, name.as_deref().unwrap_or(key), unique);
            image.dangling = boolean(row, &["Dangling"]).or_else(|| {
                repository.zip(tag).map(|(repo, tag)| repo == "<none>" && tag == "<none>")
            });
            image.unused = number(row, &["Containers"]).map(|count| count == 0);
            image.removal = id.and_then(|id| Action::removal(program, &["image", "rm"], id));
            image
        }
        Kind::Container => {
            let name = field(row, &["Names", "Name"]).map(|name| name.trim_start_matches('/'));
            let key = id.or(name)?;
            let mut container = Item::new("docker container", key, name.unwrap_or(key), bytes);
            container.unused = field(row, &["State", "Status"]).and_then(|status| {
                match status.split_whitespace().next()?.to_ascii_lowercase().as_str() {
                    "exited" | "created" | "dead" => Some(true),
                    "running" | "up" | "paused" | "restarting" | "removing" => Some(false),
                    _ => None,
                }
            });
            container.removal = id.and_then(|id| Action::removal(program, &["container", "rm"], id));
            container
        }
        Kind::Volume => {
            let name = field(row, &["Name"]).or(id)?;
            let mut volume = Item::new("docker volume", name, name, bytes);
            volume.unused = number(row, &["Links", "RefCount"]).map(|count| count == 0);
            volume
        }
        Kind::Cache => {
            let id = id?;
            let mut cache = Item::new("docker build cache", id, field(row, &["Description", "CacheType"]).unwrap_or(id), bytes);
            cache.unused = boolean(row, &["InUse"]).map(|used| !used).or_else(|| boolean(row, &["Reclaimable"]));
            cache.removal = Some(Action::prune(program));
            cache
        }
    };
    item.created = field(row, &["CreatedAt", "CreatedSince", "Created", "RunningFor"]).map(str::to_owned);
    item.last_used = field(row, &["LastUsedAt", "LastUsedSince", "LastUsed"]).map(str::to_owned);
    item.unused = boolean(row, &["Unused"]).or(item.unused);
    Some(item)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tools::Removal;
    use std::process::ExitStatus;

    const REPORT: &str = r#"{
        "Images": [
            {"ID":"sha256:first","Repository":"example/odd","Tag":"tip","Size":"2.313GB","UniqueSize":"1.313GB","SharedSize":"1GB","Containers":"1","CreatedAt":"yesterday"},
            {"ID":"sha256:first","Repository":"example/odd","Tag":"stable","Size":"2.313GB","UniqueSize":"1.313GB","SharedSize":"1GB"},
            {"ID":"sha256:second","Repository":"<none>","Tag":"<none>","Size":"1.2GB","SharedSize":"1GB","Containers":0},
            {"ID":"sha256:third","Size":"1.1GB","UniqueSize":"100MB","SharedSize":"1GB"}
        ],
        "Containers":[{"ID":"abc 123;?","Names":"odd \"name\"","Size":"598kB","Status":"Exited (0) yesterday","RunningFor":"2 days ago"}],
        "Volumes":[{"Name":"data","Size":"0B","Links":"0"},{"Name":"unknown"}],
        "BuildCache":[{"ID":"abc","CacheType":"regular","Size":"2B","InUse":false,"LastUsedSince":"yesterday"}]
    }"#;

    fn output(code: i32, stdout: &str, stderr: &str) -> Output {
        #[cfg(unix)]
        let status: ExitStatus = std::os::unix::process::ExitStatusExt::from_raw(code << 8);
        #[cfg(windows)]
        let status: ExitStatus = std::os::windows::process::ExitStatusExt::from_raw(code as u32);
        Output { status, stdout: stdout.into(), stderr: stderr.into() }
    }

    #[test]
    fn verbose_rows_take_unique_image_bytes_and_one_deduplicated_total() {
        let reading = read(Some(Path::new("docker")), |_, args| match args {
            DETAIL => Ok(output(0, REPORT, "")),
            SUMMARY => Ok(output(0, "{\"Type\":\"Images\",\"Size\":\"2.613GB\"}\n{\"Type\":\"Containers\",\"Size\":\"598kB\"}", "")),
            _ => panic!("unexpected arguments {args:?}"),
        });
        assert_eq!(reading.state, ToolState::Ready);
        let [first, second, third, container, volume, unknown, cache, shared] = reading.items.as_slice() else {
            panic!("unexpected items {:?}", reading.items);
        };
        assert_eq!(first.stored.name, "example/odd:tip");
        assert_eq!(first.created.as_deref(), Some("yesterday"));
        assert_eq!(first.stored.bytes, 1_313_000_000);
        assert_eq!(first.unused, Some(false));
        let Some(Removal::Command(remove_first)) = &first.removal else { panic!() };
        assert_eq!(remove_first.shown(), "docker image rm sha256:first");
        assert_eq!(second.stored.bytes, 200_000_000);
        assert_eq!(second.dangling, Some(true));
        assert_eq!(second.unused, Some(true));
        assert_eq!(third.stored.bytes, 100_000_000);
        assert_eq!(container.stored.name, "odd \"name\"");
        assert_eq!(container.stored.bytes, 598_000);
        assert_eq!(container.created.as_deref(), Some("2 days ago"));
        assert_eq!(container.unused, Some(true));
        assert!(matches!(container.removal, Some(Removal::Command(_))));
        assert_eq!(volume.stored.bytes, 0);
        assert_eq!(volume.unused, Some(true));
        assert_eq!(volume.removal, None);
        assert!(!unknown.size_known);
        assert_eq!(cache.last_used.as_deref(), Some("yesterday"));
        assert_eq!(cache.unused, Some(true));
        let Some(Removal::Command(prune)) = &cache.removal else { panic!() };
        assert_eq!(prune.shown(), "docker builder prune -f");
        assert_eq!(shared.stored.name, "Shared layers");
        assert_eq!(shared.stored.bytes, 1_000_000_000);
        assert_eq!(reading.history().unwrap().len(), 7);
    }

    #[test]
    fn reads_lines_with_missing_fields_and_refuses_option_like_ids() {
        let lines = r#"
{"Type":"Image","ID":"--force","Size":"9GB"}
{"Type":"Container","ID":"2","Status":"Up 3 hours"}
{"Name":"vol","Size":"0B","Links":"0"}
{"Type":"Build Cache","ID":"3","Size":"N/A"}
"#;
        let db = Connection::open_in_memory().unwrap();
        let report = parse(&db, Path::new("docker"), lines).unwrap();
        assert_eq!(report.items.len(), 4);
        assert!(!report.items[0].size_known);
        assert_eq!(report.items[0].removal, None);
        assert_eq!(report.items[1].unused, Some(false));
        assert!(report.items[2].size_known);
        assert!(!report.items[3].size_known);
        assert!(parse(&db, Path::new("docker"), "not JSON").is_err());
    }

    #[test]
    fn retries_literal_json_with_explicit_template() {
        let reading = read(Some(Path::new("docker")), |_, args| match args {
            DETAIL => Ok(output(0, "json", "")),
            ["system", "df", "-v", "--format", "{{json .}}"] => Ok(output(0, r#"{"Images":[]}"#, "")),
            _ => panic!("unexpected arguments {args:?}"),
        });
        assert_eq!(reading.history(), Some(Vec::new()));
    }

    #[test]
    fn missing_and_stopped_do_not_create_a_history_sample() {
        let missing = read(None, |_, _| panic!("no command should run"));
        assert_eq!(missing.state, ToolState::NotInstalled);
        assert_eq!(missing.history(), None);
        for error in [
            "Cannot connect to the Docker daemon at unix:///var/run/docker.sock. Is the docker daemon running?",
            "error during connect: open //./pipe/dockerDesktopLinuxEngine: The system cannot find the file specified.",
        ] {
            let stopped = read(Some(Path::new("docker")), |_, _| Ok(output(1, "", error)));
            assert_eq!(stopped.state, ToolState::NotRunning);
            assert_eq!(stopped.history(), None);
        }
        let denied = read(Some(Path::new("docker")), |_, _| {
            Ok(output(1, "", "permission denied while trying to connect to the Docker daemon"))
        });
        assert!(matches!(denied.state, ToolState::Failed(_)));
        assert_eq!(denied.history(), None);
    }

    #[test]
    fn docker_sizes_are_decimal_and_unknown_values_stay_unknown() {
        for (text, bytes) in [("2.313GB", 2_313_000_000), ("598kB", 598_000), ("0B", 0), ("1.5 TB", 1_500_000_000_000), ("123", 123)] {
            assert_eq!(size(text), Some(bytes));
        }
        for text in ["N/A", "-1", "not a size", "1..7GB", "18446744073709551616"] {
            assert_eq!(size(text), None);
        }
    }
}
