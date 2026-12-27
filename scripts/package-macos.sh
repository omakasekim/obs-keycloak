#!/bin/bash
# Builds the plugin and the keyboard helper for macOS and packs them:
#
#   scripts/package-macos.sh           for Apple silicon and Intel, into dist/
#   scripts/package-macos.sh --host    only for this computer's processor
#   scripts/package-macos.sh --install the same as --host, and puts the plugin where OBS finds it
set -euo pipefail
cd "$(dirname "$0")/.."

version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
host=$(rustc -vV | sed -n 's/^host: //p')
targets=(aarch64-apple-darwin x86_64-apple-darwin)
name=macos-universal
install=
case "${1:-}" in
  "") ;;
  --host) targets=("$host") name="macos-${host%%-*}" ;;
  --install) targets=("$host") name="macos-${host%%-*}" install=1 ;;
  *) echo "usage: $0 [--host | --install]" >&2; exit 2 ;;
esac
# OBS 30 runs from macOS 11 on.
export MACOSX_DEPLOYMENT_TARGET=11.0
# The names of folders on this computer do not belong into what it builds.
export CARGO_ENCODED_RUSTFLAGS="--remap-path-prefix=$HOME=~"$'\x1f'"--remap-path-prefix=$PWD=."

plugins=() hooks=()
for target in "${targets[@]}"; do
  cargo build --release --locked --package keycloak-obs --package keycloak-hook --target "$target"
  plugins+=("target/$target/release/libobs_keycloak.dylib")
  hooks+=("target/$target/release/keycloak-hook")
done

out=dist/$name
rm -rf "$out"
bundle=$out/obs-keycloak.plugin
mkdir -p "$bundle/Contents/MacOS" "$bundle/Contents/Resources/locale"
lipo -create "${plugins[@]}" -output "$bundle/Contents/MacOS/obs-keycloak"
lipo -create "${hooks[@]}" -output "$out/keycloak-hook"
# A library knows itself by the path where it was built, unless it is given a name.
install_name_tool -id obs-keycloak "$bundle/Contents/MacOS/obs-keycloak" 2>/dev/null
for program in "$bundle/Contents/MacOS/obs-keycloak" "$out/keycloak-hook"; do
  ! grep -qaF "$HOME/" "$program" || { echo "$program names a folder of this computer" >&2; exit 1; }
done
cp crates/keycloak-obs/data/locale/*.ini "$bundle/Contents/Resources/locale/"
cp LICENSE THIRD-PARTY-NOTICES.txt "$bundle/Contents/Resources/"
cp LICENSE THIRD-PARTY-NOTICES.txt README.md "$out/"
cat > "$bundle/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleDevelopmentRegion</key><string>en</string>
  <key>CFBundleExecutable</key><string>obs-keycloak</string>
  <key>CFBundleIdentifier</key><string>io.github.omakasekim.obs-keycloak</string>
  <key>CFBundleInfoDictionaryVersion</key><string>6.0</string>
  <key>CFBundleName</key><string>obs-keycloak</string>
  <key>CFBundlePackageType</key><string>BNDL</string>
  <key>CFBundleShortVersionString</key><string>$version</string>
  <key>CFBundleSupportedPlatforms</key><array><string>MacOSX</string></array>
  <key>CFBundleVersion</key><string>$version</string>
  <key>LSMinimumSystemVersion</key><string>$MACOSX_DEPLOYMENT_TARGET</string>
</dict>
</plist>
PLIST
plutil -lint -s "$bundle/Contents/Info.plist"
# Apple silicon runs nothing without a signature. This one says nothing about who made it.
codesign --force --sign - --identifier io.github.omakasekim.keycloak-hook "$out/keycloak-hook"
codesign --force --sign - "$bundle"
codesign --verify --strict "$bundle" "$out/keycloak-hook"

for target in "${targets[@]}"; do
  arch=${target%%-*}
  lipo "$bundle/Contents/MacOS/obs-keycloak" "$out/keycloak-hook" -verify_arch "${arch/aarch64/arm64}" 2>/dev/null ||
    { lipo "$bundle/Contents/MacOS/obs-keycloak" -verify_arch "${arch/aarch64/arm64}"; lipo "$out/keycloak-hook" -verify_arch "${arch/aarch64/arm64}"; }
done
for symbol in obs_module_load obs_module_ver obs_module_set_pointer obs_module_unload; do
  nm -gU "$bundle/Contents/MacOS/obs-keycloak" | grep -q " _$symbol$" || { echo "$symbol is missing" >&2; exit 1; }
done

zip=obs-keycloak-$version-$name.zip
rm -f "dist/$zip"
(cd "$out" && zip -qry -X "../$zip" .)
echo "dist/$zip"

if [ -n "$install" ]; then
  place="$HOME/Library/Application Support/obs-studio/plugins"
  mkdir -p "$place"
  rm -rf "$place/obs-keycloak.plugin"
  cp -R "$bundle" "$place/"
  echo "installed in $place. Restart OBS, and start $out/keycloak-hook."
fi
