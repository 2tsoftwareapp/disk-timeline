//! Which apps hold the computer's memory.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

pub mod history;
#[cfg_attr(target_os = "macos", path = "macos.rs")]
#[cfg_attr(windows, path = "windows.rs")]
#[cfg_attr(not(any(target_os = "macos", windows)), path = "linux.rs")]
mod system;

/// Memory counts what a process asked for itself, also where the system has compressed it or moved
/// it to disk. Pages shared between processes would otherwise count once for each of them.
#[derive(Clone, Debug, PartialEq)]
pub struct Process {
    pub pid: u32,
    pub parent: u32,
    pub bytes: u64,
    /// The program's file, or only its name where the system does not tell more.
    pub program: String,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Totals {
    pub used: u64,
    pub total: u64,
    /// Moved to disk to make room. None where the system does not tell.
    pub swapped: Option<u64>,
}

/// One app with all its helpers.
#[derive(Clone, Debug, PartialEq)]
pub struct App {
    /// What tells it apart from the others: its folder or file, or its name.
    pub id: String,
    pub name: String,
    pub path: Option<PathBuf>,
    pub bytes: u64,
    /// Largest first.
    pub processes: Vec<Process>,
    /// The apps that started it, where it is not an app itself.
    pub started_by: Vec<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Reading {
    pub totals: Totals,
    /// Largest first.
    pub apps: Vec<App>,
}

pub fn read() -> Result<Reading, String> {
    Ok(Reading { totals: system::totals()?, apps: group(system::processes()?) })
}

/// The app a program is part of: the outermost bundle, so that a browser's helpers count as the browser.
fn bundle(program: &str) -> Option<&str> {
    program.find(".app/").map(|at| &program[..at + 4])
}

/// The id, name and place of what `program` belongs to.
fn identity(program: &str) -> (String, String, Option<PathBuf>) {
    let base = |path: &str| path.rsplit(std::path::is_separator).next().unwrap_or(path).to_string();
    if let Some(app) = bundle(program) {
        return (app.into(), base(app).trim_end_matches(".app").into(), Some(app.into()));
    }
    // Every app that shows web pages runs this one, and macOS does not say which app a page belongs to.
    if program.ends_with("/com.apple.WebKit.WebContent") {
        return (program.into(), "Web pages in Safari and other apps".into(), None);
    }
    let name = base(program);
    let name = match name.len().checked_sub(4) {
        Some(at) if name.is_char_boundary(at) && name[at..].eq_ignore_ascii_case(".exe") => name[..at].to_string(),
        _ => name,
    };
    // A shell that was logged in to is called "-zsh".
    let name = name.trim_start_matches('-').to_string();
    // By name, as the same tool is often started both by its name and by its path.
    (name.clone(), name, Path::new(program).is_absolute().then(|| program.into()))
}

fn group(processes: Vec<Process>) -> Vec<App> {
    let programs: HashMap<u32, (u32, String)> = processes.iter().map(|p| (p.pid, (p.parent, p.program.clone()))).collect();
    let mut apps: HashMap<String, App> = HashMap::new();
    for process in processes {
        let (id, name, path) = identity(&process.program);
        let app = apps.entry(id.clone()).or_insert_with(|| App { id, name, path: None, bytes: 0, processes: Vec::new(), started_by: Vec::new() });
        app.bytes += process.bytes;
        if app.path.is_none() {
            app.path = path;
        }
        if bundle(&process.program).is_none()
            && let Some(starter) = starter(&programs, process.parent)
            && !app.started_by.contains(&starter)
        {
            app.started_by.push(starter);
        }
        app.processes.push(process);
    }
    let mut apps: Vec<App> = apps.into_values().collect();
    for app in &mut apps {
        app.processes.sort_by(|a, b| b.bytes.cmp(&a.bytes).then(a.pid.cmp(&b.pid)));
        app.started_by.sort();
    }
    apps.sort_by(|a, b| b.bytes.cmp(&a.bytes).then_with(|| a.id.cmp(&b.id)));
    apps
}

/// The nearest app above a process.
fn starter(programs: &HashMap<u32, (u32, String)>, mut pid: u32) -> Option<String> {
    // Numbers are used again, so a chain read while processes come and go could turn in a circle.
    for _ in 0..32 {
        let (parent, program) = programs.get(&pid)?;
        if bundle(program).is_some() {
            return Some(identity(program).1);
        }
        pid = *parent;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn process(pid: u32, parent: u32, bytes: u64, program: &str) -> Process {
        Process { pid, parent, bytes, program: program.into() }
    }

    #[test]
    fn helpers_count_as_their_app() {
        let apps = group(vec![
            process(1, 0, 5, "/sbin/launchd"),
            process(10, 1, 100, "/Applications/Web.app/Contents/MacOS/Web"),
            process(11, 10, 300, "/Applications/Web.app/Contents/Frameworks/Web Helper.app/Contents/MacOS/Web Helper"),
        ]);
        assert_eq!(apps.iter().map(|a| (a.name.as_str(), a.bytes)).collect::<Vec<_>>(), [("Web", 400), ("launchd", 5)]);
        assert_eq!(apps[0].path.as_deref(), Some(Path::new("/Applications/Web.app")));
        assert_eq!(apps[0].processes.iter().map(|p| p.pid).collect::<Vec<_>>(), [11, 10]);
        assert!(apps[0].started_by.is_empty());
    }

    #[test]
    fn a_tool_tells_which_app_started_it() {
        // A path without a drive is not a whole one on Windows.
        let node = if cfg!(windows) { r"C:\bin\node.exe" } else { "/opt/bin/node" };
        let apps = group(vec![
            process(10, 1, 1, "/Applications/Term.app/Contents/MacOS/Term"),
            process(11, 10, 1, "-zsh"),
            process(12, 11, 50, "node"),
            process(13, 1, 50, node),
        ]);
        assert_eq!((apps[0].name.as_str(), apps[0].bytes, apps[0].processes.len()), ("node", 100, 2));
        assert_eq!(apps[0].started_by, ["Term"]);
        assert_eq!(apps[0].path.as_deref(), Some(Path::new(node)));
        assert!(apps.iter().any(|a| a.name == "zsh"));
    }

    #[test]
    fn parents_in_a_circle_end() {
        assert_eq!(group(vec![process(1, 2, 1, "a"), process(2, 1, 1, "b")]).len(), 2);
    }

    #[test]
    fn windows_programs_lose_their_extension() {
        assert_eq!(identity("chrome.EXE").1, "chrome");
        assert_eq!(identity("é.x").1, "é.x");
    }

    #[test]
    fn this_computer_can_be_read() {
        let reading = read().unwrap();
        assert!(reading.totals.used > 0 && reading.totals.used <= reading.totals.total, "{:?}", reading.totals);
        let me = reading.apps.iter().flat_map(|a| &a.processes).find(|p| p.pid == std::process::id()).unwrap();
        assert!(me.bytes > 0, "{me:?}");
    }
}
