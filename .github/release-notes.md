Fixes that protect your files.

**Fixed**
- **Duplicates:** if the other copy was changed or removed after the search, the app no longer deletes the one you have left. It asks you to search again.
- **Docker and Ollama:** a stopped container is now shown as Stopped, not Unused. Before removing one, the app says that it does not go to the Trash.
- **Archive:** you can no longer pick a folder in the Trash as the destination.
- **Archive, Undo:** when some originals had already moved to the Trash, the app now lists them instead of saying they were left alone.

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
