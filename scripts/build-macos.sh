#!/bin/sh
set -eu
cd "$(dirname "$0")/.."
cargo build --locked --release --bin tokn --target-dir target
bundle=dist/Tokn.app
mkdir -p "$bundle/Contents/MacOS"
install -m 755 target/release/tokn "$bundle/Contents/MacOS/Tokn"
cat > "$bundle/Contents/Info.plist" <<'PLIST'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key><string>Tokn</string>
  <key>CFBundleExecutable</key><string>Tokn</string>
  <key>CFBundleIdentifier</key><string>io.github.kappu12.tokn</string>
  <key>CFBundleVersion</key><string>1</string>
  <key>CFBundleShortVersionString</key><string>0.1.0</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>NSHighResolutionCapable</key><true/>
  <key>LSUIElement</key><true/>
</dict>
</plist>
PLIST
plutil -lint "$bundle/Contents/Info.plist"
codesign --force --sign - "$bundle"
printf 'Ready. Run open %s\n' "$bundle"
