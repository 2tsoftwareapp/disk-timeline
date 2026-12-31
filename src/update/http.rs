//! Keep curl's response code separate from the answer, including on a failed request.

use super::{Progress, UNEXPECTED};
use std::fs;
use std::io::{self, Read};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::Duration;

const LIMIT: u64 = 2 << 20;
const OFFLINE: &str = "Could not reach the update service. Check your internet connection.";
const RATE: &str = "The update service is limiting requests. Try again later.";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn curl_ignores_user_config_and_limits_every_request() {
        let command = curl(super::super::LATEST, LIMIT).unwrap();
        #[cfg(target_os = "macos")]
        assert_eq!(command.get_program(), "/usr/bin/curl");
        #[cfg(target_os = "linux")]
        assert_eq!(command.get_program(), "curl");
        #[cfg(windows)]
        assert!(Path::new(command.get_program()).ends_with(r"System32\curl.exe"));
        let args: Vec<_> = command.get_args().map(|arg| arg.to_str().unwrap()).collect();
        assert_eq!(args[0], "--disable");
        for pair in [["--proto", "=https"], ["--proto-redir", "=https"], ["--max-time", "20"],
                     ["--user-agent", "disk-timeline"], ["--max-filesize", "2097152"], ["--url", super::super::LATEST]] {
            assert!(args.windows(2).any(|args| args == pair));
        }
        assert!(args.contains(&"--globoff") && args.contains(&"--location"));
        assert!(curl("http://example.org", LIMIT).is_err());
    }

    #[test]
    fn cancel_stops_the_worker() {
        // Run this test as a sleeping child in place of curl.
        if std::env::var_os("DISK_TIMELINE_TEST_SLEEP").is_some() {
            std::thread::sleep(Duration::from_secs(10));
            return;
        }
        let dir = crate::db::tests::Temp::new("update-poll");
        let path = dir.0.join("data.part");
        fs::write(&path, b"abc").unwrap();
        let mut child = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "update::http::tests::cancel_stops_the_worker"])
            .env("DISK_TIMELINE_TEST_SLEEP", "1").stdout(Stdio::null()).spawn().unwrap();
        let progress = Progress::default();
        let result = std::thread::scope(|scope| {
            scope.spawn(|| {
                for _ in 0..100 {
                    if progress.bytes() == 3 { break }
                    std::thread::sleep(Duration::from_millis(10));
                }
                progress.cancel();
            });
            wait(&mut child, &path, 4, &progress, true)
        });
        assert_eq!(progress.bytes(), 3);
        assert!(result.unwrap_err().contains("cancelled"));
        assert!(!child.try_wait().unwrap().unwrap().success());
    }

    #[test]
    fn network_failures_are_distinct() {
        assert_eq!(response(Some(0), b"{}\n200").unwrap(), b"{}");
        for status in [b"\n403", b"\n429"] {
            assert_eq!(response(Some(22), status).unwrap_err(), RATE);
        }
        assert_eq!(response(Some(6), b"\n000").unwrap_err(), OFFLINE);
        assert_eq!(response(Some(28), b"\n200").unwrap_err(), OFFLINE);
        assert_eq!(response(Some(0), b"\n500").unwrap_err(), UNEXPECTED);
        assert_eq!(response(Some(63), b"\n200").unwrap_err(), UNEXPECTED);
        assert!(start_error(io::ErrorKind::NotFound.into()).contains("find curl"));
    }
}

fn curl(url: &str, limit: u64) -> Result<Command, String> {
    if !url.starts_with("https://") {
        return Err("An update needs an HTTPS address.".into());
    }
    #[cfg(target_os = "macos")]
    let mut command = Command::new("/usr/bin/curl");
    #[cfg(target_os = "linux")]
    let mut command = Command::new("curl");
    #[cfg(windows)]
    let mut command = {
        use std::os::windows::process::CommandExt;
        let root = std::env::var_os("SystemRoot").ok_or("Could not find the Windows system folder.")?;
        let mut command = Command::new(Path::new(&root).join(r"System32\curl.exe"));
        command.creation_flags(0x0800_0000);
        command
    };
    // --disable must come first so a .curlrc cannot add other requests.
    command.args(["--disable", "--silent", "--globoff", "--location", "--proto", "=https",
                  "--proto-redir", "=https", "--user-agent", "disk-timeline", "--max-time", "20",
                  "--max-filesize", &limit.to_string(), "--write-out", "\n%{http_code}", "--url", url])
        .stdin(Stdio::null()).stdout(Stdio::piped());
    Ok(command)
}

fn start_error(e: io::Error) -> String {
    if e.kind() == io::ErrorKind::NotFound {
        "Could not find curl on this computer.".into()
    } else {
        format!("Could not start curl. {e}")
    }
}

fn response(code: Option<i32>, bytes: &[u8]) -> Result<&[u8], String> {
    let (body, status) = bytes.split_at(bytes.len().saturating_sub(4));
    match (code, status) {
        (_, b"\n403" | b"\n429") => Err(RATE.into()),
        (Some(0), b"\n200") => Ok(body),
        (Some(5 | 6 | 7 | 18 | 28 | 52 | 55 | 56), _) => Err(OFFLINE.into()),
        _ => Err(UNEXPECTED.into()),
    }
}

pub(super) fn get(url: &str) -> Result<String, String> {
    let mut child = curl(url, LIMIT)?.spawn().map_err(start_error)?;
    // Older curl cannot enforce the size limit without a Content-Length.
    let mut bytes = Vec::new();
    let read = child.stdout.take().unwrap().take(LIMIT + 5).read_to_end(&mut bytes);
    if read.is_err() || bytes.len() as u64 > LIMIT + 4 {
        stop(&mut child);
        return Err(UNEXPECTED.into());
    }
    let status = child.wait().map_err(|e| format!("Could not wait for curl. {e}"))?;
    let body = response(status.code(), &bytes)?;
    String::from_utf8(body.to_vec()).map_err(|_| UNEXPECTED.into())
}

fn stop(child: &mut Child) {
    let _ = child.kill();
    let _ = child.wait();
}

pub(super) fn fetch(url: &str, path: &Path, limit: u64, progress: &Progress, report: bool) -> Result<(), String> {
    progress.check()?;
    let mut child = curl(url, limit)?.arg("--output").arg(path).spawn().map_err(start_error)?;
    wait(&mut child, path, limit, progress, report)?;
    let out = child.wait_with_output().map_err(|e| format!("Could not read curl's answer. {e}"))?;
    response(out.status.code(), &out.stdout)?;
    Ok(())
}

fn wait(child: &mut Child, path: &Path, limit: u64, progress: &Progress, report: bool) -> Result<(), String> {
    poll(child, path, limit, progress, report).inspect_err(|_| stop(child))
}

fn poll(child: &mut Child, path: &Path, limit: u64, progress: &Progress, report: bool) -> Result<(), String> {
    loop {
        progress.check()?;
        let done = child.try_wait().map_err(|e| format!("Could not wait for curl. {e}"))?.is_some();
        match fs::metadata(path) {
            Ok(info) => {
                if info.len() > limit {
                    return Err(UNEXPECTED.into());
                }
                if report {
                    progress.record(info.len());
                }
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(format!("Could not measure the download. {e}")),
        }
        if done {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}
