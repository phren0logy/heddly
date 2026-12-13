#!/bin/bash
# Build a local pilot bundle without installing it or changing login items.
set -euo pipefail
cd "$(dirname "$0")/../.."
cargo build --release --locked
app="$PWD/target/release/Heddly.app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Helpers"
mkdir -p "$app/Contents/Resources"
install -m 644 integrations/macos/{Heddly.icns,HeddlyTemplate.png} "$app/Contents/Resources/"
install -m 755 target/release/heddly "$app/Contents/Helpers/heddly"
version=$(target/release/heddly --version | cut -d ' ' -f2)
cat > "$app/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0"><dict>
<key>CFBundleExecutable</key><string>Heddly</string>
<key>CFBundleIdentifier</key><string>local.heddly.pilot</string>
<key>CFBundleName</key><string>Heddly</string>
<key>CFBundleIconFile</key><string>Heddly.icns</string>
<key>CFBundlePackageType</key><string>APPL</string>
<key>CFBundleVersion</key><string>$version</string>
<key>CFBundleShortVersionString</key><string>$version</string>
<key>LSUIElement</key><true/>
<key>LSMinimumSystemVersion</key><string>13.0</string>
<key>NSServices</key><array><dict>
<key>NSMenuItem</key><dict><key>default</key><string>Tag in Heddly</string></dict>
<key>NSMessage</key><string>tagFile</string>
<key>NSPortName</key><string>Heddly</string>
<key>NSSendTypes</key><array><string>public.file-url</string></array>
<key>NSRequiredContext</key><dict/>
</dict></array>
</dict></plist>
PLIST
export MACOSX_DEPLOYMENT_TARGET=13.0
xcrun swiftc -parse-as-library -swift-version 5 -O integrations/macos/{Worker,main}.swift -o "$app/Contents/MacOS/Heddly"
codesign --force --sign - "$app/Contents/Helpers/heddly"
codesign --force --sign - "$app"
codesign --verify --deep --strict "$app"
echo "$app"
