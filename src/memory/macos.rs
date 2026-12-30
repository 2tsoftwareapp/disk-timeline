//! Memory on macOS, from the tools that come with it. `top` may look at every process, which an app may not.

use std::collections::HashMap;
use std::process::Command;
use super::{Process, Totals};

fn run(program: &str, args: &[&str]) -> Result<String, String> {
    let out = Command::new(program).args(args).env("LC_ALL", "C").output().map_err(|e| format!("{program}: {e}"))?;
    if !out.status.success() {
        return Err(format!("{program}: {} {}", out.status, String::from_utf8_lossy(&out.stderr).trim()));
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

pub fn processes() -> Result<Vec<Process>, String> {
    let top = run("/usr/bin/top", &["-l", "1", "-stats", "pid,mem"])?;
    let ps = run("/bin/ps", &["-axo", "pid=,ppid=,comm="])?;
    let found = join(&top, &ps);
    if found.is_empty() { Err("top: no processes in its answer".into()) } else { Ok(found) }
}

pub fn totals() -> Result<Totals, String> {
    let sizes = run("/usr/sbin/sysctl", &["-n", "hw.memsize", "vm.swapusage"])?;
    let pages = run("/usr/bin/vm_stat", &[])?;
    parse_totals(&sizes, &pages).ok_or_else(|| "vm_stat: an answer the app does not know".into())
}

/// "305M" or "8289K". A sign after it says that it changed.
fn bytes(word: &str) -> Option<u64> {
    let word = word.trim_end_matches(['+', '-']);
    let unit = word.chars().last()?;
    let shift = match unit {
        'B' => 0,
        'K' => 10,
        'M' => 20,
        'G' => 30,
        'T' => 40,
        _ => return None,
    };
    let number: f64 = word[..word.len() - 1].parse().ok()?;
    Some((number * (1u64 << shift) as f64) as u64)
}

/// What `top` measured, with the full paths only `ps` has.
fn join(top: &str, ps: &str) -> Vec<Process> {
    let sizes: HashMap<u32, u64> = top.lines()
        .skip_while(|line| !line.trim_start().starts_with("PID"))
        .skip(1)
        .filter_map(|line| {
            let mut words = line.split_whitespace();
            let pid = words.next()?.trim_end_matches(|c: char| !c.is_ascii_digit()).parse().ok()?;
            Some((pid, bytes(words.next()?)?))
        })
        .collect();
    ps.lines()
        .filter_map(|line| {
            let (pid, rest) = line.trim_start().split_once(' ')?;
            let (parent, program) = rest.trim_start().split_once(' ')?;
            let pid = pid.parse().ok()?;
            Some(Process { pid, parent: parent.parse().ok()?, bytes: *sizes.get(&pid)?, program: program.trim().into() })
        })
        .collect()
}

/// Used is what cannot be dropped at once: what apps hold, what the system holds, and what is
/// compressed. Copies of files kept in spare memory are left out.
fn parse_totals(sizes: &str, pages: &str) -> Option<Totals> {
    let (total, swap) = sizes.trim().split_once('\n')?;
    let swapped = swap.split_once("used = ")?.1.split_whitespace().next()?;
    let page: u64 = pages.split_once("page size of ")?.1.split_whitespace().next()?.parse().ok()?;
    let count = |name: &str| -> Option<u64> {
        pages.lines().find_map(|line| line.strip_prefix(name))?.trim().trim_end_matches('.').parse().ok()
    };
    let held = count("Anonymous pages:")?.saturating_sub(count("Pages purgeable:")?);
    let total = total.trim().parse().ok()?;
    let used = (held + count("Pages wired down:")? + count("Pages occupied by compressor:")?) * page;
    Some(Totals { used: used.min(total), total, swapped: Some(bytes(swapped)?) })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn top_and_ps_are_joined() {
        let top = "Processes: 2 total\nPhysMem: 15G used\n\nPID    MEM   \n12     305M+ \n7*     8289K \n9      1M\n";
        let ps = "    7     1 /Applications/My App.app/Contents/MacOS/My App\n   12     7 node\n   40     1 gone\n";
        assert_eq!(join(top, ps), [
            Process { pid: 7, parent: 1, bytes: 8289 << 10, program: "/Applications/My App.app/Contents/MacOS/My App".into() },
            Process { pid: 12, parent: 7, bytes: 305 << 20, program: "node".into() },
        ]);
    }

    #[test]
    fn spare_memory_is_not_used() {
        let sizes = "17179869184\ntotal = 3072.00M  used = 2048.50M  free = 1023.50M  (encrypted)\n";
        let pages = "Mach Virtual Memory Statistics: (page size of 16384 bytes)\nPages free: 7594.\nPages wired down:    100.\n\
            Pages purgeable:   20.\nFile-backed pages:   900.\nAnonymous pages:   320.\nPages occupied by compressor:   50.\n";
        assert_eq!(parse_totals(sizes, pages), Some(Totals { used: 450 * 16384, total: 16 << 30, swapped: Some((2048 << 20) + (512 << 10)) }));
        assert_eq!(parse_totals(sizes, "something else"), None);
    }
}
