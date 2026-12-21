#!/usr/bin/env bash
# Build and sign the Thoth Live Words input method (src-tauri/input-method/) into
# <output>/ThothLive.app. Usage: build-input-method.sh <output-dir> <identity|-> <server-identifier>
# The version is the app's: tauri.conf.json's, the literal bump-version.sh keeps.
set -euo pipefail
fail() { printf 'input-method: %s\n' "$1" >&2; exit 1; }
(($# == 3)) || fail 'Usage: build-input-method.sh <output-dir> <identity|-> <server-identifier>'
output=$1 identity=$2 server_identifier=$3

root="$(cd "$(dirname "$0")/.." && pwd)"
source_dir="$root/src-tauri/input-method"
version=$(jq -er '.version' "$root/src-tauri/tauri.conf.json") || fail 'Missing version in tauri.conf.json.'

# The nix dev shell's SDK is too old for Xcode's Swift; use Xcode's own, as the
# flake's darwinSwiftLinkHook does.
developer_dir=$(env -u SDKROOT -u DEVELOPER_DIR /usr/bin/xcode-select -p)
swiftc() { env -u SDKROOT DEVELOPER_DIR="$developer_dir" /usr/bin/xcrun swiftc "$@"; }

app="$output/ThothLive.app"
rm -rf "$app"
mkdir -p "$app/Contents/MacOS"
sed -e "s/@VERSION@/$version/g" -e "s/@SERVER_IDENTIFIER@/$server_identifier/g" \
    "$source_dir/Info.plist" > "$app/Contents/Info.plist"
swiftc -O -target "$(uname -m)-apple-macos14.0" -o "$app/Contents/MacOS/ThothLive" \
    "$source_dir/ThothLive.swift" \
    -framework Cocoa -framework InputMethodKit -framework Security
codesign --force --sign "$identity" --options runtime \
    --identifier com.poodle64.inputmethod.ThothLive "$app"
codesign --verify --strict "$app"
