The first release, with installers. Nothing has to be built.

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
