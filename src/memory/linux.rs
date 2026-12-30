//! Memory on Linux, from /proc.

use std::fs;
use super::{Process, Totals};

pub fn processes() -> Result<Vec<Process>, String> {
    let listed = fs::read_dir("/proc").map_err(|e| format!("/proc: {e}"))?;
    Ok(listed.flatten()
        .filter_map(|entry| {
            let pid = entry.file_name().to_str()?.parse().ok()?;
            // A process may end between the listing and here.
            let status = fs::read_to_string(entry.path().join("status")).ok()?;
            // Only told about the person's own processes. The others go by name.
            let file = fs::read_link(entry.path().join("exe")).ok().map(|p| p.to_string_lossy().trim_end_matches(" (deleted)").to_string());
            process(pid, &status, file)
        })
        .collect())
}

pub fn totals() -> Result<Totals, String> {
    let info = fs::read_to_string("/proc/meminfo").map_err(|e| format!("/proc/meminfo: {e}"))?;
    parse_totals(&info).ok_or_else(|| "/proc/meminfo: an answer the app does not know".into())
}

fn field<'a>(text: &'a str, name: &str) -> Option<&'a str> {
    text.lines().find_map(|line| line.strip_prefix(name)?.strip_prefix(':')).map(str::trim)
}

fn kilobytes(text: &str, name: &str) -> Option<u64> {
    field(text, name)?.split_whitespace().next()?.parse::<u64>().ok().map(|kb| kb << 10)
}

/// None for the kernel's own threads, which have no memory of their own.
fn process(pid: u32, status: &str, file: Option<String>) -> Option<Process> {
    let bytes = kilobytes(status, "RssAnon")? + kilobytes(status, "VmSwap").unwrap_or(0);
    let program = match file {
        Some(file) => file,
        None => field(status, "Name")?.to_string(),
    };
    Some(Process { pid, parent: field(status, "PPid")?.parse().ok()?, bytes, program })
}

fn parse_totals(info: &str) -> Option<Totals> {
    let total = kilobytes(info, "MemTotal")?;
    let swapped = kilobytes(info, "SwapTotal")?.saturating_sub(kilobytes(info, "SwapFree")?);
    Some(Totals { used: total.saturating_sub(kilobytes(info, "MemAvailable")?), total, swapped: Some(swapped) })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn swapped_memory_counts_and_kernel_threads_do_not() {
        let status = "Name:\tfirefox\nPPid:\t7\nRssAnon:\t    300 kB\nRssFile:\t 900 kB\nVmSwap:\t     20 kB\n";
        assert_eq!(process(9, status, None), Some(Process { pid: 9, parent: 7, bytes: 320 << 10, program: "firefox".into() }));
        assert_eq!(process(2, "Name:\tkthreadd\nPPid:\t0\n", None), None);
    }

    #[test]
    fn spare_memory_is_not_used() {
        let info = "MemTotal: 1000 kB\nMemFree: 10 kB\nMemAvailable: 400 kB\nSwapTotal: 50 kB\nSwapFree: 20 kB\n";
        assert_eq!(parse_totals(info), Some(Totals { used: 600 << 10, total: 1000 << 10, swapped: Some(30 << 10) }));
    }
}
