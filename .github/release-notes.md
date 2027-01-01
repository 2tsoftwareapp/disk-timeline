See which apps take the space, clean up by your own rules, and move old files to another drive.

**New**
- **Apps:** how much space each app takes and how much it grew, including what an app left behind after you removed it. Docker, WSL and local AI models have their own lists.
- **Free up, Rules:** choose rules such as old downloads or build folders. All rules start off. After each scan, what matches waits for your review. Nothing moves until you press twice, and you can put it back.
- **Free up, Archive:** copy old folders to another drive. The originals go to the Trash only after every copy is checked. You can search the archive while the drive is unplugged, and carry on if it was pulled out halfway.
- **Updates:** the app looks for a new version once a day and can download and check it for you. It only asks GitHub for the version number. You can turn this off in Settings.
- **Mac:** the app is now signed and checked by Apple, so it opens without a detour through System Settings.

**Known limits**
- An app counts as removed only if an earlier scan saw it installed.
- Archiving has been tried on Mac disk images. It has not been tried on a physical exFAT drive or a network share. Keep the originals the first time.
- Files, Types still counts a folder that only one of the scans could read as change.

To update, install over the old version. Your scans are kept.

| System | File | To install |
|---|---|---|
| macOS 15 or later | `Disk-Timeline-macOS.dmg` | Open it and drag the app to Applications |
| Windows 10 1809 or later | `Disk-Timeline-Setup.exe` | Run it. No administrator rights needed |
| Ubuntu 22.04 or later, Debian 12 or later (amd64) | `disk-timeline-linux-amd64.deb` | `sudo apt install ./disk-timeline-linux-amd64.deb` |

**Mac:** if you come from 1.0.2 or older, you may have to allow Full Disk Access once more, because the app now has a signature.

**Windows:** the setup is not signed, so SmartScreen may warn. Choose More info, then Run anyway.

**Linux:** the package turns on a daily scan and the tray icon for every account, from the next login. To turn the scan off for yourself: `systemctl --user mask disk-timeline.timer`. GNOME needs the AppIndicator extension to show the icon.

**Not tried yet:** the Windows and Linux packages have been checked on GitHub's build machines, not by a person after downloading them.

`SHA256SUMS` holds the checksums of the three files.
