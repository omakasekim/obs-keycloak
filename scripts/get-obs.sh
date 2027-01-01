#!/bin/bash
# Fetches OBS Studio for the tests, without installing it: scripts/get-obs.sh FOLDER
# Prints where its library is, for KEYCLOAK_OBS. It is made for the same processor as the programs of this Rust, since
# the tests load it into themselves.
set -euo pipefail
folder=${1:?usage: $0 FOLDER}
version=33.0.3
from=https://github.com/obsproject/obs-studio/releases/download/$version
host=$(rustc -vV | sed -n 's/^host: //p')
case "$host" in
  aarch64-apple-darwin) file=OBS-Studio-$version-macOS-Apple.dmg sum=92212873b6f84c54285203cac3f846590ac00dfad76b312cf266100ff5edf0c8 ;;
  x86_64-apple-darwin) file=OBS-Studio-$version-macOS-Intel.dmg sum=45269723d1265563524cb3d635fe090a0b0e1104e3a2eb02ee5355bd16742903 ;;
  x86_64-pc-windows-*) file=OBS-Studio-$version-Windows-x64.zip sum=18a68c325adbda6f6082d5281021a8d1e35a6432842800618e8690b71925c107 ;;
  aarch64-pc-windows-*) file=OBS-Studio-$version-Windows-arm64.zip sum=be4796536a182f2c04c719b6edd7aa704ea4c083d5e511913d380ccfea00facf ;;
  *) echo "$0: not for $host" >&2; exit 1 ;;
esac
mkdir -p "$folder"
folder=$(cd "$folder" && pwd)
curl --fail --silent --show-error --location --retry 3 --output "$folder/$file" "$from/$file"
if command -v sha256sum > /dev/null; then sums=(sha256sum); else sums=(shasum -a 256); fi
echo "$sum  $folder/$file" | "${sums[@]}" --check - >&2
case "$file" in
  *.dmg)
    # The image asks to agree to the licence of OBS, the GPL. (In a pipe, "yes" would end with an error.)
    PAGER="cat" hdiutil attach -nobrowse -readonly -mountpoint "$folder/image" "$folder/$file" < <(yes) > /dev/null
    cp -R "$folder/image/OBS.app" "$folder/"
    hdiutil detach -quiet "$folder/image"
    echo "$folder/OBS.app/Contents/Frameworks/libobs.framework/Versions/A/libobs"
    ;;
  *.zip)
    7z x -y -o"$(cygpath -w "$folder/obs")" "$(cygpath -w "$folder/$file")" > /dev/null
    cygpath -w "$folder/obs/bin/64bit/obs.dll"
    ;;
esac
