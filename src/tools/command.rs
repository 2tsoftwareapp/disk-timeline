use super::Removal;
use std::ffi::OsStr;
use std::fs::{self, File};
use std::io::{self, ErrorKind, Read};
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

const TIMEOUT: Duration = Duration::from_secs(10);
const OUTPUT_LIMIT: u64 = 32 * 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Action {
    program: PathBuf,
    args: Vec<String>,
}

impl Action {
    pub(crate) fn removal(program: &Path, verb: &[&str], target: &str) -> Option<Removal> {
        if target.is_empty() || target.starts_with('-') || target.contains('\0') {
            return None;
        }
        let args = verb.iter().copied().chain([target]).map(str::to_owned).collect();
        Some(Removal::Command(Self { program: program.to_path_buf(), args }))
    }

    pub(super) fn prune(program: &Path) -> Removal {
        Removal::Command(Self {
            program: program.to_path_buf(),
            args: ["builder", "prune", "-f"].map(str::to_owned).into(),
        })
    }

    /// What to know before running it. None of these removals goes through the Trash.
    pub(crate) fn warning(&self) -> &'static str {
        if self.args.first().is_some_and(|a| a == "container") {
            "This permanently removes the container and the changes stored inside it. You cannot undo this."
        } else {
            "This does not go to the Trash. To get it back, download or build it again."
        }
    }

    /// Quotes arguments for display. The command runs with the original argument boundaries.
    pub(crate) fn shown(&self) -> String {
        std::iter::once(self.program.to_string_lossy().into_owned())
            .chain(self.args.iter().cloned())
            .map(|arg| {
                if !arg.is_empty() && arg.bytes().all(|b| b.is_ascii_alphanumeric() || b"/._:-".contains(&b)) {
                    arg
                } else {
                    quoted(&arg)
                }
            })
            .collect::<Vec<_>>()
            .join(" ")
    }

    pub(crate) fn run(&self) -> Result<(), String> {
        let output = run(&self.program, &self.args)?;
        if output.status.success() { Ok(()) } else { Err(failed(&self.program, &output)) }
    }
}

#[cfg(unix)]
fn quoted(arg: &str) -> String {
    format!("'{}'", arg.replace('\'', "'\\''"))
}

#[cfg(windows)]
fn quoted(arg: &str) -> String {
    // A quote takes an odd number of backslashes. Before a closing quote, double trailing backslashes.
    let mut quoted = String::from("\"");
    let mut slashes = 0;
    for c in arg.chars() {
        if c == '\\' {
            slashes += 1;
            continue;
        }
        quoted.extend(std::iter::repeat_n('\\', if c == '"' { slashes * 2 + 1 } else { slashes }));
        quoted.push(c);
        slashes = 0;
    }
    quoted.extend(std::iter::repeat_n('\\', slashes * 2));
    quoted.push('"');
    quoted
}

pub(super) fn find(name: &str, home: &Path) -> Option<PathBuf> {
    let path = std::env::var_os("PATH");
    let mut fallback = vec![
        PathBuf::from("/opt/homebrew/bin"),
        PathBuf::from("/usr/local/bin"),
        PathBuf::from("/usr/bin"),
        home.join(".docker/bin"),
        PathBuf::from("/Applications/Docker.app/Contents/Resources/bin"),
    ];
    #[cfg(windows)]
    {
        for variable in ["ProgramW6432", "ProgramFiles", "ProgramFiles(x86)"] {
            if let Some(dir) = std::env::var_os(variable) {
                fallback.push(PathBuf::from(dir).join(r"Docker\Docker\resources\bin"));
            }
        }
        if name == "ollama" {
            if let Some(dir) = std::env::var_os("LOCALAPPDATA") {
                fallback.push(PathBuf::from(dir).join(r"Programs\Ollama"));
            }
        }
    }
    fallback.dedup();
    find_in(name, path.as_deref(), fallback)
}

fn find_in(name: &str, path: Option<&OsStr>, fallback: Vec<PathBuf>) -> Option<PathBuf> {
    let name = if cfg!(windows) { format!("{name}.exe") } else { name.to_owned() };
    path.into_iter().flat_map(std::env::split_paths).chain(fallback)
        .filter(|dir| !dir.as_os_str().is_empty())
        .map(|dir| dir.join(&name))
        .find_map(|file| {
            let meta = fs::metadata(&file).ok()?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                if meta.permissions().mode() & 0o111 == 0 {
                    return None;
                }
            }
            // An absolute path also keeps Command from making a second PATH lookup.
            meta.is_file().then(|| std::path::absolute(file).ok()).flatten()
        })
}

pub(super) fn failed(program: &Path, out: &Output) -> String {
    let error = String::from_utf8_lossy(&out.stderr);
    let error = error.trim();
    if error.is_empty() {
        format!("{} exited with {}.", program.display(), out.status)
    } else {
        format!("{}: {error}", program.display())
    }
}

pub(super) fn run(program: &Path, args: &[impl AsRef<OsStr>]) -> Result<Output, String> {
    run_for(program, args, TIMEOUT)
}

fn run_for(program: &Path, args: &[impl AsRef<OsStr>], timeout: Duration) -> Result<Output, String> {
    // Regular files cannot fill a pipe or keep a reader waiting for an inherited pipe to close.
    let capture = Capture::new().map_err(|e| format!("Could not capture command output: {e}"))?;
    let io_error = |e| format!("Could not run {}: {e}", program.display());
    let mut command = Command::new(program);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000);
    }
    // A scheduled reading has no window in which to answer a connection prompt.
    let mut child = command.args(args).stdin(Stdio::null()).env("SSH_ASKPASS_REQUIRE", "never")
        .stdout(capture.writer("stdout").map_err(io_error)?)
        .stderr(capture.writer("stderr").map_err(io_error)?)
        .spawn().map_err(io_error)?;
    let deadline = Instant::now() + timeout;
    let wait = (|| {
        loop {
            if let Some(status) = child.try_wait().map_err(io_error)? {
                return Ok(status);
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err(format!("{} timed out after {} seconds.", program.display(), timeout.as_secs_f64()));
            }
            for stream in ["stdout", "stderr"] {
                if fs::metadata(capture.0.join(stream)).map_err(io_error)?.len() > OUTPUT_LIMIT {
                    return Err(format!("{} wrote too much output.", program.display()));
                }
            }
            std::thread::sleep(left.min(Duration::from_millis(20)));
        }
    })();
    let status = match wait {
        Ok(status) => status,
        Err(reason) => {
            if let Err(e) = child.kill() && !matches!(child.try_wait(), Ok(Some(_))) {
                return Err(format!("{reason} Could not stop the command: {e}"));
            }
            child.wait().map_err(io_error)?;
            return Err(reason);
        }
    };
    let stdout = capture.read("stdout").map_err(io_error)?;
    let stderr = capture.read("stderr").map_err(io_error)?;
    Ok(Output { status, stdout, stderr })
}

struct Capture(PathBuf);

impl Capture {
    fn new() -> io::Result<Self> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        loop {
            let path = std::env::temp_dir().join(format!(
                "disk-timeline-command-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed),
            ));
            let dir = &mut fs::DirBuilder::new();
            #[cfg(unix)]
            {
                use std::os::unix::fs::DirBuilderExt;
                dir.mode(0o700);
            }
            match dir.create(&path) {
                Ok(()) => return Ok(Self(path)),
                Err(e) if e.kind() == ErrorKind::AlreadyExists => {}
                Err(e) => return Err(e),
            }
        }
    }

    fn writer(&self, stream: &str) -> io::Result<Stdio> {
        File::create_new(self.0.join(stream)).map(Stdio::from)
    }

    fn read(&self, stream: &str) -> io::Result<Vec<u8>> {
        let mut bytes = Vec::new();
        File::open(self.0.join(stream))?.take(OUTPUT_LIMIT + 1).read_to_end(&mut bytes)?;
        if bytes.len() as u64 > OUTPUT_LIMIT {
            return Err(io::Error::other("the command wrote too much output"));
        }
        Ok(bytes)
    }
}

impl Drop for Capture {
    fn drop(&mut self) {
        for stream in ["stdout", "stderr"] {
            let _ = fs::remove_file(self.0.join(stream));
        }
        let _ = fs::remove_dir(&self.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::tests::{Temp, file};

    #[test]
    fn lookup_prefers_path_then_fallback() {
        let temp = Temp::new("tools-lookup");
        let path = temp.0.join("path with spaces");
        let fallback = temp.0.join("fallback");
        let name = if cfg!(windows) { "fixture.exe" } else { "fixture" };
        let lookup = || find_in("fixture", Some(path.as_os_str()), vec![fallback.clone()]);
        assert_eq!(lookup(), None);
        for dir in [&fallback, &path] {
            let executable = dir.join(name);
            file(&executable, 1);
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                fs::set_permissions(&executable, fs::Permissions::from_mode(0o755)).unwrap();
            }
            assert_eq!(lookup(), Some(executable));
        }
    }

    #[test]
    fn command_keeps_odd_target_in_one_argument() {
        let target = "a b;$(echo nope)'\"";
        let program = Path::new("path with spaces/docker");
        let Some(Removal::Command(action)) = Action::removal(program, &["image", "rm"], target) else { panic!() };
        assert_eq!(action.program, program);
        assert_eq!(action.args, ["image", "rm", target]);
        #[cfg(unix)]
        assert_eq!(action.shown(), r#"'path with spaces/docker' image rm 'a b;$(echo nope)'\''"'"#);
        #[cfg(windows)]
        assert_eq!(action.shown(), format!("\"path with spaces/docker\" image rm {target:?}"));
        assert_eq!(Action::removal(program, &["rm"], "--force"), None);
    }

    #[cfg(unix)]
    #[test]
    fn command_drains_large_output_and_kills_at_timeout() {
        let temp = Temp::new("tools-command");
        let data = temp.0.join("large");
        file(&data, 1_000_000);
        let out = run(Path::new("/bin/cat"), &[data]).unwrap();
        assert_eq!(out.stdout.len(), 1_000_000);
        let error = run_for(Path::new("/bin/sleep"), &["5"], Duration::from_millis(50)).unwrap_err();
        assert!(error.contains("timed out"));
    }
}
