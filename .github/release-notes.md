Two fixes, and a page that shows which apps use memory.

**Fixed**
- Giving the app Full Disk Access after the first scan no longer shows the Trash and other protected folders as growth. A folder that only one of the two scans could read is left out of both.
- What is already in the trash can no longer be "deleted" again from the lists. The search for equal files no longer counts a file in the trash as a copy, which could leave you without the last real one once the trash was emptied.

**New**
- The Memory page lists the apps that use the most memory, and keeps readings over time so you can compare days.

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
