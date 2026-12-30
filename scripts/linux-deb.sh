#!/bin/bash
# Builds the Debian package from a release build: scripts/linux-deb.sh [PROGRAM] [OUTPUT]
set -euo pipefail
cd "$(dirname "$0")/.."

binary="${1:-target/release/disk-timeline}"
output="${2:-target/disk-timeline-linux-amd64.deb}"
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
chmod 755 "$work"
umask 022

install -Dm755 "$binary" "$work/usr/bin/disk-timeline"
install -Dm644 assets/icons/disk-timeline.png "$work/usr/share/icons/hicolor/256x256/apps/disk-timeline.png"
install -Dm644 LICENSE "$work/usr/share/doc/disk-timeline/copyright"
python3 scripts/notices.py x86_64-unknown-linux-gnu "$work/usr/share/doc/disk-timeline/THIRD-PARTY.txt"

# The files in the repository point into a home folder, for people who build it themselves.
place() { # source, destination
    install -d "$(dirname "$2")"
    sed -e 's|@HOME@/.local/bin|/usr/bin|g' -e 's|%h/.local/bin|/usr/bin|g' "$1" > "$2"
}
place assets/disk-timeline.desktop "$work/usr/share/applications/disk-timeline.desktop"
place assets/disk-timeline-tray.desktop "$work/etc/xdg/autostart/disk-timeline-tray.desktop"
place systemd/disk-timeline.service "$work/usr/lib/systemd/user/disk-timeline.service"
place systemd/disk-timeline.timer "$work/usr/lib/systemd/user/disk-timeline.timer"

mkdir "$work/DEBIAN"
cat > "$work/DEBIAN/control" <<CONTROL
Package: disk-timeline
Version: $version
Architecture: amd64
Maintainer: 2T Software <87919564+2tsoftwareapp@users.noreply.github.com>
Installed-Size: $(du -sk "$work/usr" | cut -f1)
Depends: libc6 (>= 2.35), libglib2.0-bin, gvfs, xdg-utils, libnotify-bin, libvulkan1, mesa-vulkan-drivers | vulkan-icd, libxkbcommon0, libxkbcommon-x11-0, libwayland-client0, libx11-6, libxcb1, libfontconfig1
Recommends: systemd
Section: utils
Priority: optional
Homepage: https://2tsoftwareapp.github.io/disk-timeline/
Description: see what grew on your disk
 Records the size of every folder on a schedule and compares any two scans.
CONTROL
echo /etc/xdg/autostart/disk-timeline-tray.desktop > "$work/DEBIAN/conffiles"

# Every account gets the daily scan, from its next login.
cat > "$work/DEBIAN/postinst" <<'SCRIPT'
#!/bin/sh
set -e
if [ "$1" = configure ] && command -v systemctl >/dev/null; then
    systemctl --global enable disk-timeline.timer || true
fi
SCRIPT
cat > "$work/DEBIAN/prerm" <<'SCRIPT'
#!/bin/sh
set -e
if [ "$1" = remove ] && command -v systemctl >/dev/null; then
    systemctl --global disable disk-timeline.timer || true
fi
SCRIPT
chmod 755 "$work/DEBIAN/postinst" "$work/DEBIAN/prerm"

mkdir -p "$(dirname "$output")"
dpkg-deb --root-owner-group --build "$work" "$output"
