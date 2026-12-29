<p align="center">
  <img src="assets/banner.svg" alt="Disk Timeline illustration: total size per scan and a treemap of folders" width="100%">
</p>

<p align="center">
  <img src="assets/icons/disk-timeline.png" alt="Disk Timeline logo" width="96">
</p>

<p align="center">
  <img alt="Linux" src="https://img.shields.io/badge/platform-Linux-338ced">
  <img alt="Rust" src="https://img.shields.io/badge/Rust-2024-e76624">
  <img alt="License: MIT" src="https://img.shields.io/badge/license-MIT-0aac23">
</p>

Disk usage tools show what takes up space now. **Disk Timeline shows what grew.** It records folder sizes on a schedule and compares any two scans.

| List | Treemap |
|---|---|
| ![The list of folders ranked by growth](assets/screenshots/list.png) | ![The treemap of folder sizes](assets/screenshots/treemap.png) |

The banner is an illustration. The screenshots show the app on a made-up home folder.

## Features

| | |
|---|---|
| 📅 **Compare** | Pick two days on a calendar that marks when the disk grew or shrank, or press a bar on the timeline; point at a bar to see its date, total and change |
| 🔢 **At a glance** | How much the folder grew or shrank, the folder that moved most, and how full the disk is |
| 📈 **Biggest growth** | Where the new bytes sit, across all levels, without counting them twice |
| 🟦 **Treemap** | Folders sized by what they hold now, marked ▲ or ▼ when they changed |
| 📂 **Several folders** | Home plus any folder you add |
| 🧹 **Cleanup** | Move a folder to the trash, list the trash, empty it |
| 🖱️ **Right-click menu** | On any folder in the list or treemap: look inside, open, show in its folder, copy the path, move to the trash |
| ♻️ **Hints** | Marks caches and build folders that can be made again |
| 🔔 **Alerts** | Desktop notification on 5 GB growth in about a day, under 10% free, or full within 7 days; each at most once a day |
| 📌 **Tray or menu bar icon** | Free space, last scan, open the window, scan now |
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

You need a recent stable Rust toolchain.

### macOS

Needs macOS 15 or later and the Xcode command line tools. Everything the app calls ships with the system.

```bash
git clone https://github.com/2tsoftwareapp/disk-timeline.git
cd disk-timeline
```

Build `Disk Timeline.app` into `~/Applications`:

```bash
scripts/macos-app.sh
```

macOS hides protected folders and the Trash until you turn on Disk Timeline under System Settings › Privacy & Security › Full Disk Access. The first time you open the app, it walks you through this, the first scan and the daily scan. Without a signing certificate the permission has to be given again after each rebuild; set `CODESIGN_IDENTITY` to keep it.

The menu bar icon appears with the app and stays when you close the window. Its menu has two switches, both off at first:

- **Scan every day** scans in the background about once a day, with low priority. If the Mac was asleep or off, it catches up.
- **Show in menu bar at login** starts the icon without opening a window.

Both are also listed under System Settings › General › Login Items.

### Linux

At run time the app calls `gio`, `xdg-open`, `notify-send`, `du` and `df`.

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

App launcher and icon:

```bash
install -Dm644 assets/icons/disk-timeline.png ~/.local/share/icons/hicolor/256x256/apps/disk-timeline.png
# An old icon cache would hide the new icon.
gtk-update-icon-cache -f -t ~/.local/share/icons/hicolor
mkdir -p ~/.local/share/applications
sed "s|@HOME@|$HOME|" assets/disk-timeline.desktop > ~/.local/share/applications/disk-timeline.desktop
```

Tray icon at login (GNOME needs the AppIndicator extension):

```bash
mkdir -p ~/.config/autostart
sed "s|@HOME@|$HOME|" assets/disk-timeline-tray.desktop > ~/.config/autostart/disk-timeline-tray.desktop
```

The daily scan runs at idle CPU and disk priority.

## Source

| Path | What is in it |
|---|---|
| `src/state.rs` | What the window knows and how input changes it |
| `src/ui/` | The page: header, headline number, calendar, list, treemap, trash |
| `src/theme.rs`, `src/widgets.rs` | Colours, fonts, pen strokes and shared controls |
| `src/scan.rs`, `src/db.rs` | Walking the disk and keeping history |
| `src/actions.rs`, `src/desktop/` | The desktop tools the app calls, per platform |
| `src/alerts.rs`, `src/tray.rs`, `src/menu_bar.rs` | Scheduled scan, notifications, and the panel icon on Linux and macOS |

## Use

```bash
disk-timeline            # open the window
disk-timeline scan       # scan every watched folder
disk-timeline scan DIR   # scan one folder
disk-timeline tray       # stay in the panel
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

[Rune](https://github.com/anomalyco/rune) (pre-release, pinned to one commit), [rusqlite](https://github.com/rusqlite/rusqlite) and [ksni](https://github.com/iovxw/ksni). Fonts: [Geist](assets/fonts/OFL-Geist.txt) and [Patrick Hand](assets/fonts/OFL-PatrickHand.txt), both under the SIL Open Font License.

## License

[MIT](LICENSE)
