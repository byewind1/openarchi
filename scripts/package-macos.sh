#!/bin/sh
set -eu
cd "$(dirname "$0")/.."
# Reproducible public build paths: never embed the host username in artifacts.
ROOT=$(pwd)
unset RUSTFLAGS || true
export CARGO_ENCODED_RUSTFLAGS="--remap-path-prefix=$HOME=/build/host$(printf '\037')--remap-path-prefix=$ROOT=/build/openarchi"
./scripts/cargo.sh build --release --locked
OPENARCHI_BUNDLE="dist/OpenArchi.app"
OPENARCHI_CONTENTS="$OPENARCHI_BUNDLE/Contents"
OPENARCHI_ICONSET="$(mktemp -d)/OpenArchi.iconset"
trap 'rm -rf "$(dirname "$OPENARCHI_ICONSET")"' EXIT HUP INT TERM
mkdir -p "$OPENARCHI_CONTENTS/MacOS" "$OPENARCHI_CONTENTS/Resources" "$OPENARCHI_ICONSET"
rm -f "$OPENARCHI_BUNDLE/Contents/MacOS/atelier-bim"
# Never truncate a vnode mapped by a preserved running user instance.
OPENARCHI_STAGED_EXECUTABLE="$(mktemp "$OPENARCHI_CONTENTS/MacOS/.openarchi.XXXXXX")"
cp target/release/openarchi "$OPENARCHI_STAGED_EXECUTABLE"
# Remove debug/local symbol metadata (including build-host paths) before signing.
/usr/bin/strip -S -x "$OPENARCHI_STAGED_EXECUTABLE"
chmod 755 "$OPENARCHI_STAGED_EXECUTABLE"
mv -f "$OPENARCHI_STAGED_EXECUTABLE" "$OPENARCHI_CONTENTS/MacOS/openarchi"
cp packaging/Info.plist "$OPENARCHI_CONTENTS/Info.plist"
cp assets/fonts/OFL.txt "$OPENARCHI_CONTENTS/Resources/FONT-NOTO-SANS-SC-OFL.txt"
mkdir -p "$OPENARCHI_CONTENTS/Resources/Licenses/GsmGeometry"
cp packaging/licenses/gsm-geometry/* "$OPENARCHI_CONTENTS/Resources/Licenses/GsmGeometry/"
mkdir -p "$OPENARCHI_CONTENTS/Resources/Licenses/Publication"
cp -R packaging/licenses/publication/. "$OPENARCHI_CONTENTS/Resources/Licenses/Publication/"
mkdir -p "$OPENARCHI_CONTENTS/Resources/PluginExamples"
cp assets/plugins/*.json assets/plugins/README.md "$OPENARCHI_CONTENTS/Resources/PluginExamples/"
for size in 16 32 128 256 512; do
    sips -s format png -z "$size" "$size" icon.png --out "$OPENARCHI_ICONSET/icon_${size}x${size}.png" >/dev/null
    double_size=$((size * 2))
    sips -s format png -z "$double_size" "$double_size" icon.png --out "$OPENARCHI_ICONSET/icon_${size}x${size}@2x.png" >/dev/null
done
sips -s format png -z 1024 1024 icon.png --out "$OPENARCHI_ICONSET/icon_512x512@2x.png" >/dev/null
python3 scripts/png-to-icns.py "$OPENARCHI_ICONSET" "$OPENARCHI_CONTENTS/Resources/OpenArchi.icns"
python3 scripts/package-mcp-adapter.py "$OPENARCHI_CONTENTS/Resources"
# After the adapter step: it rebuilds Resources/OpenArchiMCP from scratch.
mkdir -p "$OPENARCHI_CONTENTS/Resources/OpenArchiMCP/skills"
cp -R skills/openarchi-automation "$OPENARCHI_CONTENTS/Resources/OpenArchiMCP/skills/"
# Local ad-hoc signing. This is not Apple notarization or a distribution identity.
codesign --force --sign - "$OPENARCHI_BUNDLE"
# Refresh the bundle timestamp so Launch Services and Dock notice replaced icon resources.
touch "$OPENARCHI_BUNDLE"
VERSION=$(sed -n 's/^version-display = "\(.*\)"/\1/p' Cargo.toml)
OPENARCHI_ARCHIVE="dist/OpenArchi-$VERSION-macOS-arm64.zip"
rm -f "$OPENARCHI_ARCHIVE"
ditto -c -k --sequesterRsrc --keepParent "$OPENARCHI_BUNDLE" "$OPENARCHI_ARCHIVE"
printf '%s\n' "Built $OPENARCHI_BUNDLE"
printf '%s\n' "Packaged $OPENARCHI_ARCHIVE"
