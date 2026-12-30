#!/usr/bin/env bash
# Builds the macOS release assets into dist/:
#   Ratz-<version>-macos-universal.dmg       the app (Apple Silicon + Intel, CLI inside)
#   ratz-<version>-macos-universal.tar.gz    the `ratz` command line tool and MCP server
#   SHA256SUMS
#
# Everything is ad-hoc signed and NOT notarized, so the first start needs
# System Settings → Privacy & Security → "Open Anyway".
# Publishes nothing; upload with `gh release create`. macOS only; there is no release for
# any other platform.
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$root" # rustup reads rust-toolchain.toml from the working directory
dist="$root/dist"
version="$(sed -n '/^\[workspace.package\]/,/^\[/s/^version = "\(.*\)"/\1/p' "$root/Cargo.toml")"
[[ -n "$version" ]] || { echo "no version in Cargo.toml" >&2; exit 1; }

dmg="$dist/Ratz-$version-macos-universal.dmg"
tarball="$dist/ratz-$version-macos-universal.tar.gz"
sums="$dist/SHA256SUMS"

# A universal build needs both targets. Missing ones only show up as a cargo error deep in the
# build, so say it here instead.
installed="$(rustup target list --installed)"
missing=()
for triple in aarch64-apple-darwin x86_64-apple-darwin; do
    grep -qx "$triple" <<<"$installed" || missing+=("$triple")
done
if ((${#missing[@]})); then
    echo "error: the universal build needs these Rust targets: ${missing[*]}" >&2
    echo "    rustup target add ${missing[*]}" >&2
    exit 1
fi

mkdir -p "$dist"
rm -f "$dmg" "$tarball" "$sums"
UNIVERSAL=1 "$root/scripts/bundle-macos.sh"

echo "packing the disk image"
staging="$(mktemp -d "$dist/.dmg.XXXXXX")"
trap 'rm -rf "$staging"' EXIT
# ditto, not cp: it keeps the bundle's resource forks and the ad-hoc signature intact.
ditto "$dist/Ratz.app" "$staging/Ratz.app"
ln -s /Applications "$staging/Applications"
# hdiutil's own estimate for -srcfolder can come out too small; size it explicitly with headroom.
size_mb=$(($(du -sm "$staging" | cut -f1) + 40))
hdiutil create -quiet -volname "Ratz $version" -srcfolder "$staging" -size "${size_mb}m" -ov \
    -format UDZO "$dmg"

echo "packing the command line tool"
cli="$staging/ratz-$version-macos-universal"
mkdir -p "$cli"
cp "$dist/Ratz.app/Contents/MacOS/ratz" "$cli/ratz"
cp "$root/LICENSE" "$root/README.md" "$cli/"
tar -czf "$tarball" -C "$staging" "$(basename "$cli")"

(cd "$dist" && shasum -a 256 "$(basename "$dmg")" "$(basename "$tarball")" > "$(basename "$sums")")
lipo -info "$dist/Ratz.app/Contents/MacOS/ratz-app" "$dist/Ratz.app/Contents/MacOS/ratz"
ls -lh "$dmg" "$tarball" "$sums"
