#!/bin/bash
# Builds the plugin and its helper for macOS and packs them, into dist/:
#
#   packaging/macos/build-pkg.sh          for Apple silicon and Intel: a .zip and a .pkg
#   packaging/macos/build-pkg.sh --host   only for this computer's processor
#
# For rustup toolchains, install llvm-tools-preview so rust-objcopy can strip both slices.
# The .pkg installs into the home folder of whoever opens it, which needs no password.
#
# Apple silicon runs nothing without a signature. Without the variables below the programs get one that says nothing
# about who made them, and macOS asks before it opens a .pkg that was downloaded. With them, macOS does not ask:
#
#   APPLE_CODESIGN_IDENTITY   a "Developer ID Application" certificate in the keychain, for the programs
#   APPLE_INSTALLER_IDENTITY  a "Developer ID Installer" certificate, for the .pkg
#   APPLE_NOTARY_PROFILE      a profile of `xcrun notarytool store-credentials`, to have Apple check the .pkg
set -euo pipefail
cd "$(dirname "$0")/../.."

version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
host=$(rustc -vV | sed -n 's/^host: //p')
targets=(aarch64-apple-darwin x86_64-apple-darwin)
name=macos-universal
case "${1:-}" in
  "") ;;
  --host) targets=("$host") name="macos-${host%%-*}" ;;
  *) echo "usage: $0 [--host]" >&2; exit 2 ;;
esac
# OBS 30 runs from macOS 11 on.
export MACOSX_DEPLOYMENT_TARGET=11.0
# The names of folders on this computer do not belong into what it builds.
export CARGO_ENCODED_RUSTFLAGS="--remap-path-prefix=$HOME=~"$'\x1f'"--remap-path-prefix=$PWD=."

built=${CARGO_TARGET_DIR:-target}
plugins=() helpers=()
for target in "${targets[@]}"; do
  cargo build --release --locked --package keycloak-obs --package keycloak-sentinel --target "$target"
  plugins+=("$built/$target/release/libobs_keycloak.dylib")
  helpers+=("$built/$target/release/keycloak-sentinel")
done

out=dist/$name
rm -rf "$out"
bundle=$out/obs-keycloak.plugin
plugin=$bundle/Contents/MacOS/obs-keycloak
# The helper lies beside the plugin: that is where the plugin looks for it.
helper=$bundle/Contents/MacOS/keycloak-sentinel
mkdir -p "$bundle/Contents/MacOS" "$bundle/Contents/Resources/locale"
lipo -create "${plugins[@]}" -output "$plugin"
lipo -create "${helpers[@]}" -output "$helper"
# A library knows itself by the path where it was built, unless it is given a name.
install_name_tool -id obs-keycloak "$plugin" 2>/dev/null
for program in "$plugin" "$helper"; do
  ! grep -qaF "$HOME/" "$program" || { echo "$program names a folder of this computer" >&2; exit 1; }
done
cp data/locale/*.ini "$bundle/Contents/Resources/locale/"
cp LICENSE THIRD-PARTY-NOTICES.txt "$bundle/Contents/Resources/"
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

# The helper first: the signature of the bundle covers it.
identity=${APPLE_CODESIGN_IDENTITY:--}
sign=(codesign --force --sign "$identity")
if [ "$identity" != - ]; then
  # What Apple asks of programs that it is to check.
  sign+=(--timestamp --options runtime)
fi
"${sign[@]}" --identifier io.github.omakasekim.keycloak-sentinel "$helper"
"${sign[@]}" "$bundle"
codesign --verify --strict "$bundle" "$helper"

for target in "${targets[@]}"; do
  arch=${target%%-*}
  for program in "$plugin" "$helper"; do
    lipo "$program" -verify_arch "${arch/aarch64/arm64}" || { echo "$program is not for $arch" >&2; exit 1; }
  done
done
for symbol in obs_module_load obs_module_unload obs_module_ver obs_module_set_pointer; do
  nm -gU "$plugin" | grep -q " _$symbol$" || { echo "$symbol is missing" >&2; exit 1; }
done
"$helper" --version | grep -qx "keycloak-sentinel $version" || { echo "the helper does not run" >&2; exit 1; }

# The .zip: the plugin, and the script that puts it where OBS finds it.
cp LICENSE THIRD-PARTY-NOTICES.txt README.md README.ko.md install.sh "$out/"
mkdir -p "$out/docs/img"
cp docs/img/en-US.png docs/img/ko-KR.png "$out/docs/img/"
zip=obs-keycloak-$version-$name.zip
rm -f "dist/$zip"
(cd "$out" && zip -qry -X "../$zip" .)
echo "dist/$zip"

# The .pkg. It must put the plugin where it says, and not where macOS finds another copy of it on this computer.
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
mkdir -p "$work/root"
cp -R "$bundle" "$work/root/"
pkgbuild --analyze --root "$work/root" "$work/component.plist" > /dev/null 2>&1
# Not wherever macOS finds another copy of the plugin, and also over a copy that claims to be newer.
plutil -replace 0.BundleIsRelocatable -bool NO "$work/component.plist"
plutil -replace 0.BundleIsVersionChecked -bool NO "$work/component.plist"
pkgbuild --quiet --root "$work/root" --component-plist "$work/component.plist" \
  --identifier io.github.omakasekim.obs-keycloak --version "$version" \
  --install-location "/Library/Application Support/obs-studio/plugins" "$work/obs-keycloak.pkg"
cat > "$work/distribution.xml" <<XML
<?xml version="1.0" encoding="utf-8"?>
<installer-gui-script minSpecVersion="2">
  <title>KeyCloak for OBS Studio</title>
  <!-- Into the home folder of whoever installs it: no password, and nothing outside that folder. -->
  <domains enable_anywhere="false" enable_currentUserHome="true" enable_localSystem="false"/>
  <options customize="never" require-scripts="false" hostArchitectures="arm64,x86_64"/>
  <volume-check><allowed-os-versions><os-version min="$MACOSX_DEPLOYMENT_TARGET"/></allowed-os-versions></volume-check>
  <license file="LICENSE.txt"/>
  <choices-outline><line choice="default"><line choice="plugin"/></line></choices-outline>
  <choice id="default"/>
  <choice id="plugin" visible="false"><pkg-ref id="io.github.omakasekim.obs-keycloak"/></choice>
  <pkg-ref id="io.github.omakasekim.obs-keycloak" version="$version" onConclusion="none">obs-keycloak.pkg</pkg-ref>
</installer-gui-script>
XML
mkdir "$work/resources"
cp LICENSE "$work/resources/LICENSE.txt"
pkg=dist/obs-keycloak-$version-$name.pkg
rm -f "$pkg"
product=(productbuild --quiet --distribution "$work/distribution.xml" --package-path "$work" --resources "$work/resources")
if [ -n "${APPLE_INSTALLER_IDENTITY:-}" ]; then
  product+=(--sign "$APPLE_INSTALLER_IDENTITY" --timestamp)
fi
"${product[@]}" "$pkg"
# What is in it, as the installer will see it.
pkgutil --payload-files "$pkg" | grep -qx "./obs-keycloak.plugin/Contents/MacOS/keycloak-sentinel" ||
  { echo "$pkg does not hold the helper" >&2; exit 1; }
if [ -n "${APPLE_NOTARY_PROFILE:-}" ]; then
  xcrun notarytool submit "$pkg" --keychain-profile "$APPLE_NOTARY_PROFILE" --wait
  xcrun stapler staple "$pkg"
fi
echo "$pkg"
