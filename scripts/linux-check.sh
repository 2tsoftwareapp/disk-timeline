#!/bin/bash
# Installs the package on a clean system, tries it and removes it. Run as root in a throwaway container:
#   scripts/linux-check.sh PACKAGE PICTURE
set -euo pipefail
deb=$(realpath "$1")
picture=$(realpath -m "$2")
export DEBIAN_FRONTEND=noninteractive

apt-get update -qq
apt-get install -y -qq --no-install-recommends systemd dbus xvfb xauth x11-utils imagemagick > /dev/null
apt-get install -y -qq "$deb" > /dev/null
test -L /etc/systemd/user/timers.target.wants/disk-timeline.timer
grep -q '^Exec=/usr/bin/disk-timeline$' /usr/share/applications/disk-timeline.desktop
grep -q '^ExecStart=/usr/bin/disk-timeline scan$' /usr/lib/systemd/user/disk-timeline.service

export HOME=$(mktemp -d)
mkdir -p "$HOME/Videos"
head -c 30M /dev/urandom > "$HOME/Videos/one"
disk-timeline scan
head -c 50M /dev/urandom > "$HOME/Videos/two"
disk-timeline scan
disk-timeline export --format csv | grep -q Videos
# The window lists the trash when it opens, which needs gvfs and a session bus.
dbus-run-session -- gio trash --list

mkdir -p "$(dirname "$picture")"
dbus-run-session -- xvfb-run -a -s "-screen 0 960x760x24" bash -c '
    disk-timeline > /tmp/window.log 2>&1 & window=$!
    sleep 20
    import -window root "$0"
    kill $window || { cat /tmp/window.log; exit 1; }
' "$picture"

apt-get remove -y -qq disk-timeline > /dev/null
test ! -e /usr/bin/disk-timeline
test ! -e /etc/systemd/user/timers.target.wants/disk-timeline.timer
echo "ok: installed, scanned twice, exported, opened and removed"
