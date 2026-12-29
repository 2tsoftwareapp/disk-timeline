<p align="center">
  <img src="assets/banner.svg" alt="Disk Timeline illustration: total size per scan and a treemap of folders" width="100%">
</p>

<p align="center">
  <img alt="Linux" src="https://img.shields.io/badge/platform-Linux-338ced">
  <img alt="Rust" src="https://img.shields.io/badge/Rust-2024-e76624">
  <img alt="License: MIT" src="https://img.shields.io/badge/license-MIT-0aac23">
</p>

Disk usage tools show what takes up space now. **Disk Timeline shows what grew.** It records folder sizes on a schedule and compares any two scans.

The interface is in Vietnamese. The picture above is an illustration with made-up data, not a screenshot.

## Features

| | |
|---|---|
| 📅 **Compare** | Pick two scanned days, or press a bar on the timeline |
| 📈 **Biggest growth** | Where the new bytes sit, across all levels, without counting them twice |
| 🟦 **Treemap** | Folders sized by what they hold now, marked ▲ or ▼ when they changed |
| 📂 **Several folders** | Home plus any folder you add |
| 🧹 **Cleanup** | Move a folder to the trash, list the trash, empty it |
| ♻️ **Hints** | Marks caches and build folders that can be made again |
| 🔔 **Alerts** | Desktop notification on 5 GB growth in about a day, or under 10% free |
| 🔮 **Forecast** | Estimated days until the disk is full, after 7 days of scans |

## How it works

```mermaid
flowchart LR
    T["systemd timer<br/>daily"] --> S["disk-timeline scan"]
    B["Scan now button"] --> S
    S --> D[("SQLite history")]
    D --> U["List · Treemap · Biggest growth"]
    S -.-> N["Desktop notification"]
```

## Install

You need a recent stable Rust toolchain. At run time the app calls `gio`, `xdg-open`, `zenity`, `notify-send`, `du` and `df`.

```bash
git clone https://github.com/2tsoftwareapp/disk-timeline.git
cd disk-timeline
cargo build --release
install -Dm755 target/release/disk-timeline ~/.local/bin/disk-timeline
```

Daily scan:

```bash
mkdir -p ~/.config/systemd/user
cp systemd/disk-timeline.{service,timer} ~/.config/systemd/user/
systemctl --user daemon-reload
systemctl --user enable --now disk-timeline.timer
```

## Use

```bash
disk-timeline            # open the window
disk-timeline scan       # scan every watched folder
disk-timeline scan DIR   # scan one folder
```

The first comparison needs two scans.

## Data

History is kept in `~/.local/share/disk-timeline/db.sqlite` (override with `DISK_TIMELINE_DB`). Nothing is sent over the network.

- Today: every scan.
- Last 30 days: the last scan of each day.
- Older: the last scan of each week, with folders under 1 MB folded into their parent.

## Careful

**Emptying the trash deletes files permanently**, on every disk. The app asks twice.

## Built with

[Rune](https://github.com/anomalyco/rune) (pre-release, pinned to one commit) and [rusqlite](https://github.com/rusqlite/rusqlite).

## License

[MIT](LICENSE)
