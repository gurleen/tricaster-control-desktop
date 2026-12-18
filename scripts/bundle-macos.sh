#!/bin/sh
# Builds "target/TriCaster Control.app".
#
# With no settings it builds a release for this Mac and signs it ad hoc. CI sets:
#   BIN            a binary that is already built (e.g. a universal one from lipo)
#   BUILD_NUMBER   CFBundleVersion, so macOS can tell builds of one version apart
#   SIGN_IDENTITY  a Developer ID Application identity in the keychain; "-" signs ad hoc
set -eu
cd "$(dirname "$0")/.."

version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
build=${BUILD_NUMBER:-$version}
identity=${SIGN_IDENTITY:--}
if [ -z "${BIN:-}" ]; then
	cargo build --release
	BIN=target/release/tricaster-control
fi

app="target/TriCaster Control.app"
rm -rf "$app"
mkdir -p "$app/Contents/MacOS"
cp "$BIN" "$app/Contents/MacOS/tricaster-control"
# macOS blocks apps from the local network unless they say why they need it.
cat > "$app/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
	<key>CFBundleName</key><string>TriCaster Control</string>
	<key>CFBundleDisplayName</key><string>TriCaster Control</string>
	<key>CFBundleIdentifier</key><string>local.tricaster-control</string>
	<key>CFBundleExecutable</key><string>tricaster-control</string>
	<key>CFBundlePackageType</key><string>APPL</string>
	<key>CFBundleShortVersionString</key><string>$version</string>
	<key>CFBundleVersion</key><string>$build</string>
	<key>LSApplicationCategoryType</key><string>public.app-category.video</string>
	<key>LSMinimumSystemVersion</key><string>13.0</string>
	<key>NSHighResolutionCapable</key><true/>
	<key>NSLocalNetworkUsageDescription</key><string>TriCaster Control talks to the TriCaster on your network.</string>
</dict>
</plist>
PLIST

if [ "$identity" = "-" ]; then
	codesign --force --sign - "$app"
else
	# Notarization requires the hardened runtime and a secure timestamp.
	codesign --force --options runtime --timestamp --sign "$identity" "$app"
fi
codesign --verify --strict "$app"
echo "Built $app"
