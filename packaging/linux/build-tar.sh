#!/bin/bash
# Builds the plugin and its helper for Linux, for the processor of this computer, and packs them into dist/:
#
#   packaging/linux/build-tar.sh
#
# What comes out runs wherever the C library is at least as new as the one it was built with. The packages of a
# release are built with Ubuntu 22.04, so they need glibc 2.35 or newer.
set -euo pipefail
cd "$(dirname "$0")/../.."

version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
arch=$(uname -m)
name=linux-$arch
# The names of folders on this computer do not belong into what it builds.
export CARGO_ENCODED_RUSTFLAGS="--remap-path-prefix=$HOME=~"$'\x1f'"--remap-path-prefix=$PWD=."
cargo build --release --locked --package keycloak-obs --package keycloak-sentinel
built=${CARGO_TARGET_DIR:-target}/release

out=dist/$name
rm -rf "$out"
plugin=$out/obs-keycloak
# "64bit" is what OBS calls this folder on every kind of processor. The helper lies beside the plugin: that is where
# the plugin looks for it. OBS itself only looks at files that end in ".so".
mkdir -p "$plugin/bin/64bit" "$plugin/data/locale"
install -m 644 "$built/libobs_keycloak.so" "$plugin/bin/64bit/obs-keycloak.so"
install -m 755 "$built/keycloak-sentinel" "$plugin/bin/64bit/keycloak-sentinel"
install -m 644 data/locale/*.ini "$plugin/data/locale/"
install -m 644 LICENSE THIRD-PARTY-NOTICES.txt "$plugin/data/"
install -m 644 LICENSE THIRD-PARTY-NOTICES.txt README.md README.ko.md packaging/linux/keycloak-sentinel.service "$out/"
mkdir -p "$out/docs/img"
cp docs/img/en-US.png docs/img/ko-KR.png "$out/docs/img/"
install -m 755 install.sh "$out/"

for program in "$plugin/bin/64bit/obs-keycloak.so" "$plugin/bin/64bit/keycloak-sentinel"; do
  ! grep -qaF "$HOME/" "$program" || { echo "$program names a folder of this computer" >&2; exit 1; }
  # Nothing but the C library has to be there for them to start: what else they use, they look for when they run.
  needed=$(objdump -p "$program" | awk '$1 == "NEEDED" { print $2 }' | grep -vE '^(libc|libm|libgcc_s|libdl|libpthread|librt|ld-linux.*)\.so' || true)
  [ -z "$needed" ] || { echo "$program needs $needed" >&2; exit 1; }
done
for symbol in obs_module_load obs_module_unload obs_module_ver obs_module_set_pointer; do
  nm -D --defined-only "$plugin/bin/64bit/obs-keycloak.so" | grep -q " T $symbol$" || { echo "$symbol is missing" >&2; exit 1; }
done
"$plugin/bin/64bit/keycloak-sentinel" --version | grep -qx "keycloak-sentinel $version" ||
  { echo "the helper does not run" >&2; exit 1; }
newest=$(objdump -T "$plugin/bin/64bit/obs-keycloak.so" "$plugin/bin/64bit/keycloak-sentinel" |
  grep -o 'GLIBC_[0-9.]*' | sort -uV | tail -1)
echo "needs ${newest/_/ } or newer"

tar=dist/obs-keycloak-$version-$name.tar.gz
rm -f "$tar"
# The same files give the same package, whoever packs them and when.
tar --sort=name --owner=0 --group=0 --numeric-owner --mtime="@${SOURCE_DATE_EPOCH:-0}" -C "$out" -cf - . | gzip -n9 > "$tar"
echo "$tar"
