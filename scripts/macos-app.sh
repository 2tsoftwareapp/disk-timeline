#!/bin/bash
# Builds Disk Timeline.app. macOS gives disk access to apps; a bare binary borrows that of whatever started it.
set -euo pipefail
cd "$(dirname "$0")/.."

app="${1:-$HOME/Applications/Disk Timeline.app}"
case "$app" in
    *.app) ;;
    *) echo "APP must end in .app: $app" >&2; exit 1 ;;
esac
case "$app" in
    /*) ;;
    *) app="$PWD/$app" ;;
esac

binary="${BINARY:-}"
version="${VERSION:-}"
if [[ -n "$binary" ]]; then
    if [[ "$binary" != /* || ! -f "$binary" ]]; then
        echo "BINARY must be the absolute path to an existing program: $binary" >&2
        exit 1
    fi
    if [[ -z "$version" ]]; then
        echo "VERSION is required when BINARY is set." >&2
        exit 1
    fi
else
    version="${version:-$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)}"
    cargo build --release --locked
    binary=target/release/disk-timeline
fi

parent="${app%/*}"
mkdir -p "${parent:-/}"
work=$(mktemp -d "$parent/.disk-timeline.XXXXXXXX")
bundle="$work/${app##*/}"
backup="$work/previous"
cleanup() {
    if [[ -e "$backup" || -L "$backup" ]] && [[ ! -e "$app" && ! -L "$app" ]]; then
        if ! mv -h "$backup" "$app"; then
            echo "Could not restore $app. The previous bundle is at $backup." >&2
            return 1
        fi
    fi
    rm -rf "$work"
}
trap cleanup EXIT
trap 'exit 129' HUP
trap 'exit 130' INT
trap 'exit 143' TERM
icons="$work/icon.iconset"
mkdir "$icons"
for size in 16 32 128 256; do
    sips -z $size $size assets/icons/disk-timeline.png --out "$icons/icon_${size}x${size}.png" >/dev/null
done

mkdir -p "$bundle/Contents/MacOS" "$bundle/Contents/Resources"
if [[ -n "${LEGAL:-}" ]]; then
    cp -R "$LEGAL/." "$bundle/Contents/Resources/"
fi
iconutil -c icns "$icons" -o "$bundle/Contents/Resources/icon.icns"
install -m755 "$binary" "$bundle/Contents/MacOS/disk-timeline"
info="$bundle/Contents/Info.plist"
cat > "$info" <<'PLIST'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleIdentifier</key><string>com.2tsoftwareapp.disk-timeline</string>
    <key>CFBundleName</key><string>Disk Timeline</string>
    <key>CFBundleExecutable</key><string>disk-timeline</string>
    <key>CFBundleIconFile</key><string>icon</string>
    <key>CFBundlePackageType</key><string>APPL</string>
    <key>LSMinimumSystemVersion</key><string>15.0</string>
    <key>NSHighResolutionCapable</key><true/>
    <key>NSAppleEventsUsageDescription</key><string>Disk Timeline asks Finder to empty the Trash when you choose to.</string>
    <key>NSDesktopFolderUsageDescription</key><string>Disk Timeline measures how much space this folder takes.</string>
    <key>NSDocumentsFolderUsageDescription</key><string>Disk Timeline measures how much space this folder takes.</string>
    <key>NSDownloadsFolderUsageDescription</key><string>Disk Timeline measures how much space this folder takes.</string>
</dict>
</plist>
PLIST
plutil -insert CFBundleShortVersionString -string "$version" "$info"
plutil -insert CFBundleVersion -string "$version" "$info"
if [[ "${TITLE+x}" ]]; then
    plutil -insert CFBundleDisplayName -string "$TITLE" "$info"
fi

# The switches in the menu bar icon's menu turn these on. Nothing runs until then.
agents="$bundle/Contents/Library/LaunchAgents"
mkdir -p "$agents"
agent() { # name, argument lines, extra keys
    cat > "$agents/com.2tsoftwareapp.disk-timeline.$1.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>Label</key><string>com.2tsoftwareapp.disk-timeline.$1</string>
    <key>BundleProgram</key><string>Contents/MacOS/disk-timeline</string>
    <key>ProgramArguments</key>
    <array><string>disk-timeline</string>$2</array>
    <key>AssociatedBundleIdentifiers</key><string>com.2tsoftwareapp.disk-timeline</string>
    <key>RunAtLoad</key><true/>
    $3
</dict>
</plist>
PLIST
}
# Asks every hour and scans once a day, so a Mac that was asleep or off catches up.
agent scan "<string>scan</string><string>--due</string>" \
    "<key>StartInterval</key><integer>3600</integer>
    <key>ProcessType</key><string>Background</string>
    <key>LowPriorityIO</key><true/>
    <key>Nice</key><integer>19</integer>"
agent login "<string>login</string>" "<key>LimitLoadToSessionType</key><string>Aqua</string>"

plutil -lint -s "$info" "$agents"/*.plist
identity="${CODESIGN_IDENTITY:--}"
if [[ "$identity" == - ]]; then
    codesign --force --sign - "$bundle"
else
    codesign --force --sign "$identity" --options runtime --timestamp \
        --entitlements scripts/macos.entitlements "$bundle"
fi
codesign --verify --strict "$bundle"

if [[ -e "$app" || -L "$app" ]]; then
    mv -h "$app" "$backup"
fi
mv -h "$bundle" "$app"
echo "Built $app"
