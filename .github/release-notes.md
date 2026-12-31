A new first page that asks for Full Disk Access on a Mac.

**New**
- The first time you open the app on a Mac, it shows which folders macOS hides and why access helps, and opens the right page of System Settings. It then watches for the switch and moves on by itself. If macOS wants the app to start again first, there is a button for that.
- When you allow only some folders, the page names the ones still hidden, and you can scan the rest.

**Changed**
- The daily scan now runs when only some protected folders are hidden. It still waits when all of them are.

**Fixed**
- Text in the first steps no longer runs under its button.

**Known limit:** Files, Types still counts a folder that only one of the scans could read as change.

To update, install over the old version. Your scans are kept.

| System | File | To install |
|---|---|---|
| macOS 15 or later | `Disk-Timeline-macOS.dmg` | Open it and drag the app to Applications |
| Windows 10 1809 or later | `Disk-Timeline-Setup.exe` | Run it. No administrator rights needed |
| Ubuntu 22.04 or later, Debian 12 or later (amd64) | `disk-timeline-linux-amd64.deb` | `sudo apt install ./disk-timeline-linux-amd64.deb` |

**The installers are not signed.**
- macOS blocks the app the first time. Try to open it, then choose System Settings, Privacy & Security, Open Anyway. Full Disk Access may have to be given again after an update.
- Windows SmartScreen may warn. Choose More info, then Run anyway.

**Linux:** the package turns on a daily scan and the tray icon for every account, from the next login. To turn the scan off for yourself: `systemctl --user mask disk-timeline.timer`. GNOME needs the AppIndicator extension to show the icon.

**Not tried yet:** the Windows and macOS installers have been checked on GitHub's build machines, not by a person after downloading them.

`SHA256SUMS` holds the checksums of the three files.
