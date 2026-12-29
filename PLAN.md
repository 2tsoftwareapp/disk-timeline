# Disk Timeline: implementation plan

Written 2026-12-29 against commit 45c8b77. All phases are implemented since; the text below is the plan as it was, and this section says where the result differs.

## What came out

| Phase | State |
|---|---|
| 0. CI | Done. Tests and clippy run on GitHub for Linux, macOS and Windows |
| 1. File-level diff | Done |
| 2. Growth history per folder | Done. The view is called "History" |
| 3. Large and old files, export, ignored folders, alert settings | Done |
| 4. File types, insights, overview | Done |
| 5. Duplicates, HTML report | Done |
| Windows version | Done, after this plan. Tested on GitHub's Windows machine only |

**Where it differs**
- The duplicate search does not run at idle priority. It rests after each read for as long as the read took.
- Tile actions in the treemap are in the right-click menu, not on the tile.
- The ignored folders and the thresholds are changed in the app's settings. The files `ignore` and `settings` can still be edited by hand.

**Measured** on a Mac, a folder with 32,247 folders and 7,737 files of 1 MiB or more, against the version before this plan:
- Time per scan: 3 to 8 s in four scans, against 5 to 7 s in three. The difference is within the noise.
- Memory: 30 MB, against 29 MB.
- Database: 1.2 MB per scan, against 0.6 MB. Files take half of it. That folder holds many build outputs, so it is on the high side.

**Still open**
- The insight thresholds are a first guess. They need 14 days of real scans to be tuned.
- The new version has not scanned a whole home folder yet.
- The Windows version has not been used on a person's own computer yet: the warning for things too big for the Recycle Bin, OneDrive folders and the icon after signing in are untried.

## Where the app stood

| Asked for | Then |
|---|---|
| Disk scanning, scheduled scan | Done. `scan` command and a daily systemd timer at idle priority |
| Compare any two scans | Done. Calendar, presets and the timeline bars |
| Growth ranking | Done for folders ("Biggest growth"). Not for files |
| Disk prediction | Done. Needs 7 days of scans |
| Disk alerts | Done, with fixed thresholds |
| Confirm before deleting | Done. Two presses; folders go to the trash |
| Multi-drive | Partly. Several folders can be watched, there is no overview |
| File-level diff, per-folder history, insights, file types, ignore rules, duplicates, large and old files, export | Missing |

## Rules for every phase

- **Scans stay light.** One walk of the disk, idle CPU and disk priority, `MemoryMax=1G` in the unit.
- **Old history keeps working.** Schema changes only add tables or columns. A scan without the new data says so instead of showing zeros.
- **Totals add up.** Whatever is not listed one by one appears as a single "rest" row.
- **Nothing is deleted without two presses**, and nothing leaves the machine.

## Phase 0: tests that run somewhere else

The tests in the repository are compiled but are not being run, so later phases would change the database with no safety net.

1. Add `.github/workflows/ci.yml`: `cargo test` and `cargo clippy` on `ubuntu-latest`, on push and pull request.
2. Install the system libraries Rune needs on the runner. Which ones is not known yet; the first run will show.

**Done when** a push shows the existing tests passing on GitHub.

## Phase 1: file-level diff

Measured on one developer machine: 3.7 million files, of which about 15,800 are 1 MiB or larger. Those hold about 70% of the bytes, and about 80% of the bytes in files modified in the last 24 hours. That last figure is by modification time, so it estimates growth and does not measure it.

**Scan** (`src/scan.rs`)
- Return a second list: `File { dir, name, bytes, mtime }` for files with at least 1 MiB allocated. The metadata is already read, so the walk does not change.
- A hard-linked file is listed once, where it is counted.

**Storage** (`src/db.rs`)
```sql
CREATE TABLE IF NOT EXISTS files(scan INTEGER NOT NULL, dir INTEGER NOT NULL, name TEXT NOT NULL,
    bytes INTEGER NOT NULL, mtime INTEGER NOT NULL, PRIMARY KEY(scan, dir, name)) WITHOUT ROWID;
ALTER TABLE scans ADD COLUMN file_floor INTEGER;  -- NULL: scan made before files were recorded
```
- Names that differ only in invalid UTF-8 are summed into one row.
- `prune` deletes the file rows of removed scans. Folding folders under 1 MiB loses no file row, since such a folder cannot hold a 1 MiB file.
- Estimated size: around 1 MB per scan. Measure after the first real scan.

**Comparison**
- `file_changes(dir, old, new)`: added, removed, grew, shrank, modified (same size, newer `mtime`).
- Plus one row "Smaller files" = the folder's `own` bytes minus the listed files.
- A file that crosses 1 MiB reads as "new or grown past 1 MB". A rename reads as removed plus added.
- Against a scan that has already been folded (older than 30 days), the old `own` includes small folders. Fold the newer side the same way `changes()` does and label the row "Smaller files and folders".
- "Biggest growth" also lists the files that grew most, across all folders, each with its path.

**UI**
- The "Files directly in this folder" row and tile open the file list.
- Each row: name, status, change, size now, "Open folder". Moving single files to the trash is included, with the same two presses.
- If either scan has no file data: "File details start with scans made after <date>".

**Tests**: added, removed, grown and touched files; rows plus "Smaller files" equal `own`; comparing with a scan that has no file data; comparing with a folded scan; the top growing files across folders are in the right order; pruning removes file rows.

**Done when** a file of known size written between two scans shows as added with that size, and the database growth per scan has been measured.

## Phase 2: growth history per folder

No scanner change: `sizes` already holds every folder of every kept scan.

- `history(dir)`: `(taken, total)` for each scan of the current root.
- A new **Timeline** view with a large chart for the folder on screen, and Day / Week / Month grouping (the last scan of each bucket). Daily points exist for the last 30 days only, older history is weekly.
- In scans from the last 30 days a missing folder did not exist, so it is drawn as zero and a new folder shows as growth. In older, folded scans a missing folder is "unknown, under 1 MiB" and is drawn as a gap.
- The bar strip under the headline number stays as it is.
- Treemap: a tile gets "Open folder" and "Move to trash" without switching to the list.

**Done when** the chart of a test folder matches the numbers in the list for the same dates.

## Phase 3: small additions on the same data

| Feature | How | Done when |
|---|---|---|
| Large files | A view of the latest scan's `files`, largest first, with its path | The 50 largest match `find -size` on a test tree |
| Old files | Same view, filtered by `mtime` older than 3, 6 or 12 months. Says "not modified since", because access time is not reliable | Filter keeps only the aged test files |
| Export | `disk-timeline export --format csv\|json [DIR]` and a button. The command compares the latest two scans; the button writes the pair on screen. No new dependency | Names with commas, quotes and newlines read back correctly |
| Ignore folders | An `ignore` file next to `roots`, one path per line, skipped by the scan. Each scan stores the rules it used. A folder that either side of a comparison did not scan is left out of both, so it looks neither freed nor grown | Adding and removing a rule changes no reported growth of other folders |
| Alert settings | A `settings` file for the growth, free-space and days-to-full thresholds. Defaults are today's 5 GB, 10% and 7 days | A lowered threshold sends the notification once |

## Phase 4: analysis

**File types**
- During the walk, add up bytes and count per extension for every file, not only the large ones.
- Table `types(scan, ext, bytes, count)`, top 50 extensions per scan and "other".
- An extension outside the top 50 in either scan stays inside "other" and is not reported as a change.
- A view with the share now and the change between the two scans.

**Smart insights**
- Needs at least 14 days of daily scans; before that the section says how many days are missing.
- A folder is unusual when its growth in a day is over 1 GB and far above its own usual daily change (median plus three median absolute deviations, over 30 days).
- Each insight names the folder, the amount and the normal range. No model, no network.
- The thresholds are a first guess and have to be tuned on real history.

**Folders overview**
- One card per watched folder: size, change since the last scan, free space on its disk, forecast.

## Phase 5: optional

**Duplicate finder.** Reads file contents, so it is heavier than anything above. Runs only when pressed, never in the daily scan.
- Candidates are files of at least 1 MiB with equal size; compare the first 64 KiB, then byte by byte.
- Idle priority, cancellable, shows groups and reclaimable space. Never deletes on its own.

**HTML report.** The export of phase 3 as one self-contained page. PDF is left to the browser's print dialog.

## Order and dependencies

```mermaid
flowchart LR
    P0[0: CI] --> P1[1: file diff]
    P0 --> P2[2: folder history]
    P1 --> P3[3: large, old, export, ignore, alerts]
    P1 --> P4[4: types, insights, overview]
    P2 --> P4
    P3 --> P5[5: duplicates, HTML report]
```

Phase 1 comes early because scans made before it never gain file data. Each phase is one pull request and can ship alone.
