#!/bin/sh
# Installs the latest TriCaster Control release into /Applications (or ~/Applications).
#
#   curl -fsSL https://github.com/__REPO__/releases/latest/download/install-macos.sh | sh
#
# Files that curl downloads are not quarantined, so macOS opens the app without the
# "could not verify" warning that a browser download of an unnotarized app gets.
set -eu
repo=${REPO:-__REPO__}
url="https://github.com/$repo/releases/latest/download/TriCaster-Control-macOS.zip"

dest=/Applications
[ -w "$dest" ] || { dest="$HOME/Applications"; mkdir -p "$dest"; }
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT

echo "Downloading $url"
curl -fL --progress-bar -o "$tmp/app.zip" "$url"
ditto -x -k "$tmp/app.zip" "$tmp"
osascript -e 'quit app "TriCaster Control"' 2>/dev/null || true
rm -rf "$dest/TriCaster Control.app"
ditto "$tmp/TriCaster Control.app" "$dest/TriCaster Control.app"
echo "Installed $dest/TriCaster Control.app"
open "$dest/TriCaster Control.app"
