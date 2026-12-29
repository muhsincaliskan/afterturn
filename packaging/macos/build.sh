#!/bin/sh
# Build Afterturn.app and a disk image for Apple silicon and Intel Macs, on Linux.
#
# Needs Rust with both Apple targets, Node, Python 3, xorriso, and:
#   pip install ziglang cargo-zigbuild      cross-compiler and linker
#   cargo install apple-codesign            signs the app (rcodesign)
# The signature is ad hoc: it proves the app is intact, not who made it, so
# macOS asks for confirmation the first time the app is opened.
set -eu
cd "$(dirname "$0")/../.."
here=packaging/macos
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -n 1)
out=target/macos
rm -rf "$out"
app="$out/image/Afterturn.app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"

npm --prefix web ci
npm --prefix web run build

# sdk/ names the few CoreFoundation functions that chrono calls, for the linker.
# The library itself is part of macOS.
MACOSX_DEPLOYMENT_TARGET=11.0 \
  RUSTFLAGS="-Lframework=$PWD/$here/sdk/System/Library/Frameworks" \
  cargo zigbuild --locked --release --target universal2-apple-darwin

cp target/universal2-apple-darwin/release/afterturn "$app/Contents/MacOS/afterturn"
sed "s/@VERSION@/$version/" "$here/Info.plist" > "$app/Contents/Info.plist"
cp "$here/AppIcon.icns" LICENSE "$app/Contents/Resources/"
python3 packaging/third-party-notices.py aarch64-apple-darwin x86_64-apple-darwin \
  > "$app/Contents/Resources/THIRD-PARTY-NOTICES.txt"
rcodesign sign "$app"

ln -s /Applications "$out/image/Applications"
cp LICENSE "$app/Contents/Resources/THIRD-PARTY-NOTICES.txt" "$out/image/"
xorriso -as mkisofs -quiet -V Afterturn -R -hfsplus \
  -o "$out/Afterturn-$version.dmg" "$out/image"
(cd "$out" && sha256sum "Afterturn-$version.dmg" > "Afterturn-$version.dmg.sha256")
ls -l "$out"
