#!/bin/bash
# Fetches OBS Studio for the tests, without installing it: scripts/get-obs.sh FOLDER
# Prints where its library is, for KEYCLOAK_OBS.
set -euo pipefail
folder=${1:?usage: $0 FOLDER}
version=33.0.3
from=https://github.com/obsproject/obs-studio/releases/download/$version
case "$(uname -s)-$(uname -m)" in
  Darwin-arm64) file=OBS-Studio-$version-macOS-Apple.dmg sum=92212873b6f84c54285203cac3f846590ac00dfad76b312cf266100ff5edf0c8 ;;
  Darwin-x86_64) file=OBS-Studio-$version-macOS-Intel.dmg sum=45269723d1265563524cb3d635fe090a0b0e1104e3a2eb02ee5355bd16742903 ;;
  MINGW*-x86_64 | MSYS*-x86_64) file=OBS-Studio-$version-Windows-x64.zip sum=18a68c325adbda6f6082d5281021a8d1e35a6432842800618e8690b71925c107 ;;
  *) echo "$0: not for this system" >&2; exit 1 ;;
esac
mkdir -p "$folder"
folder=$(cd "$folder" && pwd)
curl --fail --silent --show-error --location --retry 3 --output "$folder/$file" "$from/$file"
if command -v sha256sum > /dev/null; then sums=(sha256sum); else sums=(shasum -a 256); fi
echo "$sum  $folder/$file" | "${sums[@]}" --check - >&2
case "$file" in
  *.dmg)
    # The image asks to agree to the licence of OBS, the GPL. (In a pipe, "yes" would end with an error.)
    PAGER=cat hdiutil attach -nobrowse -readonly -mountpoint "$folder/image" "$folder/$file" < <(yes) > /dev/null
    cp -R "$folder/image/OBS.app" "$folder/"
    hdiutil detach -quiet "$folder/image"
    echo "$folder/OBS.app/Contents/Frameworks/libobs.framework/Versions/A/libobs"
    ;;
  *.zip)
    7z x -y -o"$(cygpath -w "$folder/obs")" "$(cygpath -w "$folder/$file")" > /dev/null
    cygpath -w "$folder/obs/bin/64bit/obs.dll"
    ;;
esac
