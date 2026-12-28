#!/bin/sh
# Cross-compile the desktop app with LLVM-MinGW on a Mac.
set -eu
cd "$(dirname "$0")/.."
arch=${1:-x86_64}
case "$arch" in
    x86_64) upper=X86_64 ;;
    aarch64) upper=AARCH64 ;;
    *) echo "Usage: $0 [x86_64|aarch64]" >&2; exit 2 ;;
esac
target="$arch-pc-windows-gnullvm"
cc="$arch-w64-mingw32-clang"
export WINDRES="$arch-w64-mingw32-windres"

# LLVM-MinGW ships both a DLL import library and a static archive. Resolve
# Rust's unwind dependency from the archive so the EXE can run on its own.
native="target/$target/static"
mkdir -p "$native" dist
cp "$("$cc" -print-file-name=libunwind.a)" "$native/"
env "CC_${arch}_pc_windows_gnullvm=$cc" \
    "AR_${arch}_pc_windows_gnullvm=llvm-ar" \
    "CARGO_TARGET_${upper}_PC_WINDOWS_GNULLVM_LINKER=$cc" \
    "RUSTFLAGS=${RUSTFLAGS:-} -Lnative=$native" \
    cargo build --locked --release --bin tokn --target-dir target --target "$target"

binary="target/$target/release/tokn.exe"
headers=$(llvm-objdump -p "$binary")
if echo "$headers" | grep -Ei 'DLL Name: (libunwind|libgcc|libwinpthread)'; then
    echo "Unexpected dependency on a MinGW runtime DLL" >&2
    exit 1
fi
install -m 755 "$binary" "dist/tokn-windows-$arch.exe"
printf 'Ready. Built dist/tokn-windows-%s.exe\n' "$arch"
