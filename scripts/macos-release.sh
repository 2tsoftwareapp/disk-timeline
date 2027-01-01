#!/bin/bash
# The release's disk image, signed and checked by Apple. GitHub's machines have no certificate, so
# the release waits as a draft until this one takes the place of theirs: the app refuses an update
# that macOS cannot verify.
set -euo pipefail

: "${CODESIGN_IDENTITY:?must name a Developer ID Application certificate}"
: "${NOTARY_PROFILE:?must name a notarytool keychain profile}"
cd "$(dirname "$0")/.."

version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
dmg="$PWD/target/Disk-Timeline-macOS.dmg"
work=$(mktemp -d "${TMPDIR:-/tmp}/disk-timeline.XXXXXXXX")
trap 'rm -rf "$work"' EXIT
mkdir "$work/legal" "$work/image"

# Without this the program names the home folder of whoever built it.
export CARGO_ENCODED_RUSTFLAGS="--remap-path-prefix=$HOME=/build"
for target in aarch64-apple-darwin x86_64-apple-darwin; do
    cargo build --release --locked --target "$target"
done
lipo -create -output "$work/disk-timeline" target/{aarch64,x86_64}-apple-darwin/release/disk-timeline

python3 scripts/notices.py aarch64-apple-darwin "$work/legal/THIRD-PARTY.txt"
cp LICENSE "$work/legal/LICENSE.txt"
BINARY="$work/disk-timeline" VERSION="$version" LEGAL="$work/legal" scripts/macos-app.sh "$work/image/Disk Timeline.app"
ln -s /Applications "$work/image/Applications"
size=$(($(du -sm "$work/image" | cut -f1) + 50))
hdiutil create -volname "Disk Timeline" -srcfolder "$work/image" -size "${size}m" -ov -format UDZO "$dmg"
codesign --sign "$CODESIGN_IDENTITY" --timestamp "$dmg"

# Stapling fails when Apple did not accept the image, so a refusal stops here.
xcrun notarytool submit "$dmg" --keychain-profile "$NOTARY_PROFILE" --wait
xcrun stapler staple "$dmg"
spctl --assess --type open --context context:primary-signature --verbose "$dmg"
echo "Built $dmg"
