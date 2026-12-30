#!/usr/bin/env bash
# Builds a release Ratz.app into dist/ (bundle id com.neuhaus.ratz, generated icon,
# ad-hoc signed). The app carries the `ratz` CLI / MCP server next to it:
#   dist/Ratz.app/Contents/MacOS/ratz nights
# Installs nothing. UNIVERSAL=1 builds Apple Silicon + Intel in one bundle.
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
target_dir="${CARGO_TARGET_DIR:-$root/target}"
dist="$root/dist"
app="$dist/Ratz.app"
version="$(sed -n '/^\[workspace.package\]/,/^\[/s/^version = "\(.*\)"/\1/p' "$root/Cargo.toml")"

rm -rf "$app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
if [[ -n "${UNIVERSAL:-}" ]]; then
    for triple in aarch64-apple-darwin x86_64-apple-darwin; do
        echo "building ratz $version (release, $triple)"
        CARGO_TARGET_DIR="$target_dir" cargo build --release -p ratz-app -p ratz-cli \
            --target "$triple" --manifest-path "$root/Cargo.toml"
    done
    for bin in ratz-app ratz; do
        lipo -create -output "$app/Contents/MacOS/$bin" \
            "$target_dir/aarch64-apple-darwin/release/$bin" "$target_dir/x86_64-apple-darwin/release/$bin"
    done
else
    echo "building ratz $version (release)"
    CARGO_TARGET_DIR="$target_dir" cargo build --release -p ratz-app -p ratz-cli \
        --manifest-path "$root/Cargo.toml"
    cp "$target_dir/release/ratz-app" "$app/Contents/MacOS/ratz-app"
    cp "$target_dir/release/ratz" "$app/Contents/MacOS/ratz"
fi

echo "drawing the icon"
work="$(mktemp -d "$dist/.icon.XXXXXX")"
trap 'rm -rf "$work"' EXIT
swift "$root/scripts/make-icon.swift" "$work/Ratz.iconset"
iconutil -c icns "$work/Ratz.iconset" -o "$app/Contents/Resources/Ratz.icns"

cat > "$app/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleName</key>
    <string>Ratz</string>
    <key>CFBundleDisplayName</key>
    <string>Ratz</string>
    <key>CFBundleIdentifier</key>
    <string>com.neuhaus.ratz</string>
    <key>CFBundleExecutable</key>
    <string>ratz-app</string>
    <key>CFBundleIconFile</key>
    <string>Ratz</string>
    <key>CFBundlePackageType</key>
    <string>APPL</string>
    <key>CFBundleShortVersionString</key>
    <string>$version</string>
    <key>CFBundleVersion</key>
    <string>$version</string>
    <key>CFBundleInfoDictionaryVersion</key>
    <string>6.0</string>
    <key>LSApplicationCategoryType</key>
    <string>public.app-category.healthcare-fitness</string>
    <key>LSMinimumSystemVersion</key>
    <string>11.0</string>
    <key>NSHighResolutionCapable</key>
    <true/>
    <key>NSHumanReadableCopyright</key>
    <string>GNU General Public License, version 3 only</string>
</dict>
</plist>
PLIST

printf 'APPL????' > "$app/Contents/PkgInfo"
codesign --force --sign - "$app/Contents/MacOS/ratz" >/dev/null
codesign --force --sign - "$app" >/dev/null
echo "bundled $app"
