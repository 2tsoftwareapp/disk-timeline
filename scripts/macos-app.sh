#!/bin/bash
# Builds Disk Timeline.app. macOS gives disk access to apps; a bare binary borrows that of whatever started it.
set -euo pipefail
cd "$(dirname "$0")/.."

app="${1:-$HOME/Applications/Disk Timeline.app}"
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
cargo build --release --locked

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
icons="$work/icon.iconset"
mkdir "$icons"
for size in 16 32 128 256; do
    sips -z $size $size assets/icons/disk-timeline.png --out "$icons/icon_${size}x${size}.png" >/dev/null
done

mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
iconutil -c icns "$icons" -o "$app/Contents/Resources/icon.icns"
install -m755 target/release/disk-timeline "$app/Contents/MacOS/disk-timeline"
cat > "$app/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleIdentifier</key><string>com.2tsoftwareapp.disk-timeline</string>
    <key>CFBundleName</key><string>Disk Timeline</string>
    <key>CFBundleExecutable</key><string>disk-timeline</string>
    <key>CFBundleIconFile</key><string>icon</string>
    <key>CFBundlePackageType</key><string>APPL</string>
    <key>CFBundleShortVersionString</key><string>$version</string>
    <key>CFBundleVersion</key><string>$version</string>
    <key>LSMinimumSystemVersion</key><string>15.0</string>
    <key>NSHighResolutionCapable</key><true/>
    <key>NSAppleEventsUsageDescription</key><string>Disk Timeline asks Finder to empty the Trash when you choose to.</string>
    <key>NSDesktopFolderUsageDescription</key><string>Disk Timeline measures how much space this folder takes.</string>
    <key>NSDocumentsFolderUsageDescription</key><string>Disk Timeline measures how much space this folder takes.</string>
    <key>NSDownloadsFolderUsageDescription</key><string>Disk Timeline measures how much space this folder takes.</string>
</dict>
</plist>
PLIST

# The switches in the menu bar icon's menu turn these on. Nothing runs until then.
agents="$app/Contents/Library/LaunchAgents"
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

plutil -lint -s "$app/Contents/Info.plist" "$agents"/*.plist
codesign --force --sign "${CODESIGN_IDENTITY:--}" "$app"
echo "Built $app"
