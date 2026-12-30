#!/usr/bin/env bash
# Packs the built binaries into Walkabout.app and a disk image.
# usage: bundle.sh ZED_FOLDER VERSION OUTPUT_FOLDER
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
zed=$1 version=$2 out=$3
bin=${CARGO_TARGET_DIR:-$zed/target}/release-fast
app="$out/image/Walkabout.app"

rm -rf "$out/image"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp "$bin/zed" "$bin/cli" "$app/Contents/MacOS/"
cp "$here/icon/Walkabout.icns" "$app/Contents/Resources/"
cp "$zed/crates/zed/resources/Document.icns" "$app/Contents/Resources/"
cp "$here/LICENSE" "$app/Contents/Resources/LICENSE"

{
    cat <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
<key>CFBundleDevelopmentRegion</key><string>English</string>
<key>CFBundleDisplayName</key><string>Walkabout</string>
<key>CFBundleExecutable</key><string>zed</string>
<key>CFBundleIconFile</key><string>Walkabout.icns</string>
<key>CFBundleIdentifier</key><string>io.github.pedrossdemelo.walkabout</string>
<key>CFBundleInfoDictionaryVersion</key><string>6.0</string>
<key>CFBundleName</key><string>Walkabout</string>
<key>CFBundlePackageType</key><string>APPL</string>
<key>CFBundleShortVersionString</key><string>${version%%-*}</string>
<key>CFBundleVersion</key><string>${version}</string>
<key>LSApplicationCategoryType</key><string>public.app-category.developer-tools</string>
<key>LSMinimumSystemVersion</key><string>12.0</string>
<key>NSHighResolutionCapable</key><true/>
PLIST
    # Which files it can open, as a second choice, and why macOS may ask for a permission.
    cat "$zed"/crates/zed/resources/info/*.plist | sed -e 's/in Zed/in Walkabout/' -e 's/Zed Text Document/Text Document/'
    echo '</dict></plist>'
} > "$app/Contents/Info.plist"
plutil -lint -s "$app/Contents/Info.plist"

entitlements=$(mktemp)
sed '/com.apple.developer.associated-domains/,+1d' "$zed/crates/zed/resources/zed.entitlements" > "$entitlements"
codesign --force --deep --entitlements "$entitlements" --sign - "$app"
codesign --verify --deep --strict "$app"

# The updater inside the app expects a volume called "Zed" with the app in it.
ln -s /Applications "$out/image/Applications"
rm -f "$out/Walkabout-aarch64.dmg"
hdiutil create -quiet -volname Zed -srcfolder "$out/image" -ov -format UDZO "$out/Walkabout-aarch64.dmg"
rm "$out/image/Applications"
echo "$app"
