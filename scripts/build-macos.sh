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
  <key>CFBundleShortVersionString</key><string>0.1.1</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>NSHighResolutionCapable</key><true/>
  <key>LSUIElement</key><true/>
</dict>
</plist>
PLIST
version=$(sed -n 's/^version = "\([^"]*\)"/\1/p' Cargo.toml | head -n 1)
plutil -replace CFBundleShortVersionString -string "$version" "$bundle/Contents/Info.plist"
plutil -lint "$bundle/Contents/Info.plist"
codesign --force --sign - "$bundle"
arch=$(rustc -vV | sed -n 's/^host: \([^-]*\).*/\1/p')
ditto -c -k --keepParent "$bundle" "dist/tokn-macos-$arch.zip"
printf 'Ready. Run open %s\n' "$bundle"
