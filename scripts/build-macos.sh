#!/bin/sh
set -eu
cd "$(dirname "$0")/.."
arch=${1:-$(rustc -vV | sed -n 's/^host: \([^-]*\).*/\1/p')}
case "$arch" in
    aarch64) mach_arch=arm64 ;;
    x86_64) mach_arch=x86_64 ;;
    *) echo "Usage: $0 [aarch64|x86_64]" >&2; exit 2 ;;
esac
target="$arch-apple-darwin"
cargo build --locked --release --bin tokn --target-dir target --target "$target"
version=$(sed -n 's/^version = "\([^"]*\)"/\1/p' Cargo.toml | head -n 1)
test -n "$version"
bundle=dist/Tokn.app
if [ "$#" -gt 0 ]; then
    bundle="dist/$arch/Tokn.app"
fi
mkdir -p "$bundle/Contents/MacOS"
install -m 755 "target/$target/release/tokn" "$bundle/Contents/MacOS/Tokn"
test "$(lipo -archs "$bundle/Contents/MacOS/Tokn")" = "$mach_arch"
cat > "$bundle/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key><string>Tokn</string>
  <key>CFBundleExecutable</key><string>Tokn</string>
  <key>CFBundleIdentifier</key><string>io.github.kappu12.tokn</string>
  <key>CFBundleVersion</key><string>$version</string>
  <key>CFBundleShortVersionString</key><string>$version</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>NSHighResolutionCapable</key><true/>
  <key>LSUIElement</key><true/>
</dict>
</plist>
PLIST
plutil -lint "$bundle/Contents/Info.plist"
codesign --force --sign - "$bundle"
codesign --verify --deep --strict "$bundle"
ditto -c -k --keepParent "$bundle" "dist/tokn-macos-$arch.zip"
printf 'Ready. Run open %s\n' "$bundle"
