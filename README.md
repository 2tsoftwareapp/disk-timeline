<p align="center">
  <img src="assets/banner.svg" alt="Disk Timeline illustration: total size per scan and a treemap of folders" width="100%">
</p>

<p align="center">
  <img src="assets/icons/disk-timeline.png" alt="Disk Timeline logo" width="96">
</p>

<p align="center">
  <img alt="macOS, Windows and Linux" src="https://img.shields.io/badge/platform-macOS%20%7C%20Windows%20%7C%20Linux-338ced">
  <a href="https://github.com/2tsoftwareapp/disk-timeline/actions/workflows/ci.yml"><img alt="Tests" src="https://github.com/2tsoftwareapp/disk-timeline/actions/workflows/ci.yml/badge.svg"></a>
  <img alt="Rust" src="https://img.shields.io/badge/Rust-2024-e76624">
  <img alt="License: MIT" src="https://img.shields.io/badge/license-MIT-0aac23">
</p>

Disk usage tools show what takes up space now. **Disk Timeline shows what grew.** It records the size of every folder on a schedule and compares any two scans. It runs on macOS, Windows and Linux, and nothing about you or your files leaves your machine. [Website](https://disk-timeline.2tsoftware.app/)

![A 14 second demo: the disk grew 22.7 GB in a week, and opening Library and Containers shows that Docker took 10.9 GB of it](assets/demo.webp)

| List | Treemap |
|---|---|
| ![The list of folders ranked by growth](assets/screenshots/list.png) | ![The treemap of folder sizes](assets/screenshots/treemap.png) |

| History of one folder | Files not modified for months |
|---|---|
| ![A line chart of the size of Library from 30 November to 30 December](assets/screenshots/history.png) | ![Large files not modified in 6 months](assets/screenshots/files.png) |

| Overview | Picking two days |
|---|---|
| ![Watched folders and the ones that grew unusually](assets/screenshots/overview.png) | ![A calendar that marks the days the disk grew or shrank](assets/screenshots/calendar.png) |

| Space by app | Memory by app, day to day |
|---|---|
| ![Apps ranked by size, with Docker first at 35.9 GB](assets/screenshots/apps.png) | ![The memory each app used on 30 December and the change since the day before](assets/screenshots/memory.png) |

The banner is an illustration. The demo and the screenshots show the app on a made-up home folder.

## Features

| | |
|---|---|
| 📅 **Compare** | Pick two days on a calendar that marks when the disk grew or shrank, or press a bar on the timeline; point at a bar to see its date, total and change |
| 🔢 **At a glance** | How much the folder grew or shrank, the folder that moved most, and how full the disk is |
| 📈 **Biggest growth** | Where the new bytes sit, across all levels, without counting them twice |
| 📄 **Single files** | Which files are new, gone, larger or smaller between two scans, for files of 1 MB or more; the rest is one row, so everything adds up |
| 📉 **History** | The size of any folder over time, by day, week or month |
| 🗄️ **Files** | The largest files, those not modified for 3, 6 or 12 months, the space each file type takes, and files with the same content |
| 🧭 **Overview** | Every watched folder on one page, and folders that grew far more than they usually do, after 14 days of scans |
| 🧠 **Memory** | Which apps use the most RAM, each with its helpers, how much they gained since you opened the page, and how any two days compare |
| 📦 **Apps** | How much space each app takes with its data and caches, and what Docker and local AI models hold |
| 🧽 **Free up** | Rules, all off until you turn them on, that suggest build folders and caches to clean. Nothing moves until you approve it, and moves can be undone |
| 🚚 **Archive** | Copy files to another disk, check every copy, and find them again by name while that disk is unplugged. An interrupted copy can continue |
| ⬆️ **Updates** | Says when a new version is out and can download it. You can turn this off |
| 💾 **Export** | Save a comparison as an HTML report, CSV or JSON |
| 🟦 **Treemap** | Folders sized by what they hold now, marked ▲ or ▼ when they changed |
| 📂 **Several folders** | Home plus any folder you add |
| 🧹 **Cleanup** | Move a folder to the trash, list the trash, empty it |
| 🖱️ **Right-click menu** | On any folder in the list or treemap: look inside, show its history, open, show in its folder, copy the path, leave out of scans, move to the trash. Files have one too |
| ♻️ **Hints** | Marks caches and build folders that can be made again |
| 🔔 **Alerts** | Desktop notification on 5 GB growth in about a day, under 10% free, or full within 7 days; each at most once a day. The three limits can be changed in the settings |
| 📌 **Tray or menu bar icon** | Free space, last scan, open the window, scan now |
| 🔮 **Forecast** | Estimated days until the disk is full, after 7 days of scans |

## How it works

```mermaid
flowchart LR
    T["Daily timer<br/>launchd, Task Scheduler or systemd"] --> S["disk-timeline scan"]
    B["Scan now button"] --> S
    S --> D[("SQLite history")]
    D --> U["Changes · Files · Overview"]
    R["Running apps"] --> M["Memory"]
    S -.-> N["Desktop notification"]
```

## Download

| System | File |
|---|---|
| macOS 15 or later | [Disk-Timeline-macOS.dmg](https://github.com/2tsoftwareapp/disk-timeline/releases/latest/download/Disk-Timeline-macOS.dmg): drag the app to Applications |
| Windows 10 1809 or later | [Disk-Timeline-Setup.exe](https://github.com/2tsoftwareapp/disk-timeline/releases/latest/download/Disk-Timeline-Setup.exe): run it |
| Ubuntu 22.04+, Debian 12+ (amd64) | [disk-timeline-linux-amd64.deb](https://github.com/2tsoftwareapp/disk-timeline/releases/latest/download/disk-timeline-linux-amd64.deb): `sudo apt install ./disk-timeline-linux-amd64.deb` |

The Mac app is signed and checked by Apple. The Windows setup is not signed: if Windows warns, choose More info › Run anyway. The Linux package turns on the daily scan and the tray icon from the next login.

Checksums and notes are on the [releases page](https://github.com/2tsoftwareapp/disk-timeline/releases).

## Build from source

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

### Windows

Needs Windows 10 version 1809 or later, and to build it the Visual Studio C++ build tools and [Inno Setup 6](https://jrsoftware.org/isinfo.php).

```powershell
git clone https://github.com/2tsoftwareapp/disk-timeline.git
cd disk-timeline
cargo build --release --locked
& "${env:ProgramFiles(x86)}\Inno Setup 6\ISCC.exe" scripts\windows-setup.iss
```

Then run `target\Disk-Timeline-Setup.exe`. It installs for your account only and needs no administrator rights. The setup is not signed, so Windows may warn about it.

The icon in the notification area appears with the app and stays when you close the window. Click it to open the window; the other mouse button opens its menu, which has two switches, both off at first:

- **Scan every day** adds a task to the Task Scheduler that scans about once a day, with low priority. If the computer was asleep or off, it catches up.
- **Start with Windows** starts the icon without opening a window.

Uninstalling removes both and keeps your history.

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

## Update

If you installed a download, the app tells you when a new version is out; press **Update now** there. It checks the file before opening it.

If you built it yourself, pull, then build again the same way. On macOS and Windows, quit the app first, from its icon too. History from older versions keeps working. Scans made before files were recorded can still be compared by folder; the app says so where it has no file details.

## Source

| Path | What is in it |
|---|---|
| `src/state.rs`, `src/state/` | What the window knows and how input changes it |
| `src/ui/` | The pages: changes, files, overview, memory, settings, trash |
| `src/theme.rs`, `src/widgets.rs` | Colours, fonts, pen strokes and shared controls |
| `src/scan.rs`, `src/disk/`, `src/db.rs` | Walking the disk, what each system says about a file, and keeping history |
| `src/files.rs`, `src/insights.rs`, `src/duplicates.rs` | Comparing files and types, unusual growth, equal files |
| `src/memory/` | What each system says about running programs, and which app they belong to |
| `src/apps/`, `src/tools/` | Which files belong to which app, and what Docker, virtual disks and AI models hold |
| `src/cleaning/` | Cleanup rules, their queue, the checks before a move, and undo |
| `src/archive/` | Copying to another disk, the journal of each transfer, and search |
| `src/update/` | Asking for the newest version, and downloading and checking it |
| `src/rules.rs`, `src/settings.rs`, `src/export.rs` | Ignored folders, alert limits, saved reports |
| `src/actions.rs`, `src/desktop/` | The desktop tools the app calls, per platform |
| `src/alerts.rs`, `src/tray.rs`, `src/menu_bar.rs` | Scheduled scan, notifications, and the icon in the panel, the menu bar or the notification area |
| `src/windows_api.rs` | The calls into Windows, and the only unsafe code |

## Use

```bash
disk-timeline            # open the window
disk-timeline scan       # scan every watched folder
disk-timeline scan DIR   # scan one folder
disk-timeline tray       # stay in the panel
disk-timeline export --format csv [DIR]   # latest two scans as csv, json or html
```

`export` prints to the terminal, so send it to a file: `disk-timeline export --format html > report.html`. On macOS the command is `~/Applications/"Disk Timeline.app"/Contents/MacOS/disk-timeline`. On Windows it is `& "$env:LOCALAPPDATA\Programs\Disk Timeline\disk-timeline.exe"`; add `| Out-Host` to make PowerShell wait until it is done.

In the window:

- **Changes** compares two scans. Pick the days at the top, press a folder to go into it, and switch between List, Treemap, Biggest growth and History. The button at the end of that row saves the comparison in your Downloads folder.
- **Files** lists the largest files, the space per file type, and duplicates. The search for duplicates reads file contents, so it runs only when you press it. The last copy of a file cannot be deleted from there.
- **Overview** shows every watched folder, and the ones that gained over 1 GB in a day when they usually do not.
- **Memory** shows which apps use the most RAM right now, largest first. Press one to see its processes. It reads again every 10 seconds while the page is open. **Days** compares two days: press one, then another. Readings are saved every 10 minutes while the icon is in the menu bar or tray, or the page is open.
- **Apps** ranks apps by the space they and their data take. Docker and AI models have their own lists, and removing something there asks first. Docker and Ollama items are removed by those tools and cannot be put back; other model files go to the Trash.
- **Free up** has four parts. **Rules** picks what to look for, and **To review** lists what the rules found after a scan. **History** shows what was moved and can put it back. **Archive** copies files to another disk; the originals stay unless you choose to move them to the Trash.
- **Settings**, top right, holds the alert limits, the update check and the folders left out of scans.

The first comparison needs two scans, the forecast 7 days of scans, and unusual growth 14.

## Data

History is kept in `~/.local/share/disk-timeline/db.sqlite` (on Windows `%LOCALAPPDATA%\disk-timeline\db.sqlite`; override with `DISK_TIMELINE_DB`). The app uses the network only to ask GitHub for the newest version number, once a day, and to download an update when you press the button. Nothing about you or your files is sent, and the check can be turned off in the settings. The app keeps three small text files beside it, which you can also edit:

| File | What it holds |
|---|---|
| `roots` | Folders watched besides your home folder, one path per line |
| `ignore` | Folders left out of scans, one full path per line. Leaving one out does not count as freed space |
| `settings` | Alert limits: `growth_gb = 5`, `free_percent = 10`, `full_days = 7` |

Old scans are thinned out:

- Today: every scan.
- Last 30 days: the last scan of each day.
- Older: the last scan of each week, with folders under 1 MB folded into their parent.

Memory is kept for a year, as one average and one peak a day for each app over 10 MB.

A scan of 32,000 folders, with 7,700 files of 1 MB or more, added 1.2 MB to the history.

## Careful

**Emptying the trash deletes files permanently**, on every disk. The app asks twice.

On Windows, something too big for the Recycle Bin, or on a disk without one, can only be deleted for good. Windows asks before it does that.

## Development

```bash
cargo test --locked
cargo clippy --locked --all-targets
```

Both run on GitHub for Linux, macOS and Windows on every push to `main` and every pull request. The tests drive the real window without showing it, and use folders of their own. [PLAN.md](PLAN.md) says what was built, what was measured and what is still open. On Windows, GitHub also builds the setup, installs it, takes two scans, opens the window and uninstalls it (`scripts/windows-check.ps1`).

## Built with

[Rune](https://github.com/anomalyco/rune) (pre-release, pinned to one commit), [rusqlite](https://github.com/rusqlite/rusqlite) and [ksni](https://github.com/iovxw/ksni). Fonts: [Geist](assets/fonts/OFL-Geist.txt) and [Patrick Hand](assets/fonts/OFL-PatrickHand.txt), both under the SIL Open Font License.

## License

[MIT](LICENSE)
