#!/usr/bin/env bash
# Packs the built binaries into Zed.app and a disk image.
# usage: bundle.sh ZED_FOLDER VERSION OUTPUT_FOLDER
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
zed=$1 version=$2 out=$3
short=${version%%-*}
bin=${CARGO_TARGET_DIR:-$zed/target}/release-fast
app="$out/image/Zed.app"

rm -rf "$out/image"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp "$bin/zed" "$bin/cli" "$app/Contents/MacOS/"
icons=$(mktemp -d)/Zed.iconset
mkdir "$icons"
for size in 16 32 128 256 512; do
    sips -z $size $size "$zed/crates/zed/resources/app-icon@2x.png" --out "$icons/icon_${size}x${size}.png" > /dev/null
    sips -z $((size * 2)) $((size * 2)) "$zed/crates/zed/resources/app-icon@2x.png" --out "$icons/icon_${size}x${size}@2x.png" > /dev/null
done
iconutil -c icns -o "$app/Contents/Resources/Zed.icns" "$icons"
cp "$zed/crates/zed/resources/Document.icns" "$app/Contents/Resources/"
cp "$here/LICENSE" "$app/Contents/Resources/LICENSE"
# Tells this build from the official one, for people and for scripts.
echo "Zed, modified by adding pull request walkthroughs. Not an official build. Source: https://github.com/pedrossdemelo/zed" \
    > "$app/Contents/Resources/pr-walkthrough.txt"

{
    cat <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
<key>CFBundleDevelopmentRegion</key><string>English</string>
<key>CFBundleDisplayName</key><string>Zed</string>
<key>CFBundleExecutable</key><string>zed</string>
<key>CFBundleIconFile</key><string>Zed.icns</string>
<key>CFBundleIdentifier</key><string>dev.zed.Zed</string>
<key>CFBundleInfoDictionaryVersion</key><string>6.0</string>
<key>CFBundleName</key><string>Zed</string>
<key>CFBundlePackageType</key><string>APPL</string>
<key>CFBundleShortVersionString</key><string>${short#v}</string>
<key>CFBundleURLTypes</key><array><dict>
<key>CFBundleTypeRole</key><string>Viewer</string>
<key>CFBundleURLName</key><string>Zed</string>
<key>CFBundleURLSchemes</key><array><string>zed</string></array>
</dict></array>
<key>CFBundleVersion</key><string>${version}</string>
<key>LSApplicationCategoryType</key><string>public.app-category.developer-tools</string>
<key>LSMinimumSystemVersion</key><string>12.0</string>
<key>NSHighResolutionCapable</key><true/>
PLIST
    # Which files it can open, and why macOS may ask for a permission.
    cat "$zed"/crates/zed/resources/info/*.plist
    echo '</dict></plist>'
} > "$app/Contents/Info.plist"
plutil -lint -s "$app/Contents/Info.plist"

entitlements=$(mktemp)
sed '/com.apple.developer.associated-domains/,+1d' "$zed/crates/zed/resources/zed.entitlements" > "$entitlements"
codesign --force --deep --entitlements "$entitlements" --sign - "$app"
codesign --verify --deep --strict "$app"

# The updater inside the app expects a volume called "Zed" with the app in it.
ln -s /Applications "$out/image/Applications"
rm -f "$out/Zed-aarch64.dmg"
hdiutil create -quiet -volname Zed -srcfolder "$out/image" -ov -format UDZO "$out/Zed-aarch64.dmg"
rm "$out/image/Applications"
echo "$app"
