#![forbid(unsafe_code)]
// Without this a terminal opens along with the window.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

fn main() {
    disk_timeline::run(disk_timeline::Edition::default())
}
