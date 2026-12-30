//! Memory on Windows.

use super::{Process, Totals};
use crate::windows_api;

pub fn processes() -> Result<Vec<Process>, String> {
    let listed = windows_api::processes().map_err(|e| format!("Processes: {e}"))?;
    Ok(listed.into_iter()
        .filter_map(|(pid, parent, name)| {
            // Refused for a few of the system's own, and a process may have ended since.
            let (bytes, file) = windows_api::process_memory(pid).ok()?;
            Some(Process { pid, parent, bytes, program: file.unwrap_or(name) })
        })
        .collect())
}

pub fn totals() -> Result<Totals, String> {
    let (free, total) = windows_api::memory().map_err(|e| format!("Memory: {e}"))?;
    Ok(Totals { used: total.saturating_sub(free), total, swapped: None })
}
