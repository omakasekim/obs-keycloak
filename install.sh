#!/bin/bash
# KeyCloak for OBS Studio: installs, updates or removes the plugin on macOS and Linux, for the user who runs it.
#
#   curl -fsSL https://raw.githubusercontent.com/omakasekim/obs-keycloak/main/install.sh | bash
#
# Run from an unpacked release, where this file lies beside the plugin, it installs those files and downloads
# nothing: ./install.sh
#
# Nothing is installed outside your home folder, and no password is asked for. See `usage` below for the options.
set -euo pipefail

REPO=omakasekim/obs-keycloak
FLATPAK=com.obsproject.Studio

korean() {
  case "${LC_ALL:-${LC_MESSAGES:-${LANG:-}}}" in ko*) return 0 ;; *) return 1 ;; esac
}

# say ENGLISH KOREAN
say() {
  if korean; then printf '%s\n' "$2"; else printf '%s\n' "$1"; fi
}

fail() {
  say "install.sh: $1" "install.sh: $2" >&2
  exit 1
}

usage() {
  cat <<'USAGE'
KeyCloak for OBS Studio: installs, updates or removes the plugin, for the user who runs this.

  install.sh                 installs the newest version, or updates to it
  install.sh --uninstall     removes everything this script has installed
  install.sh --version X     installs version X instead of the newest one
  install.sh --from FOLDER   installs the files of an unpacked release in FOLDER, and downloads nothing
  install.sh --service       Linux: also lets systemd start the helper when you log in. OBS starts the helper by
                             itself, so this is only for those who want it to run all the time.

Straight from the internet, with an option:
  curl -fsSL https://raw.githubusercontent.com/omakasekim/obs-keycloak/main/install.sh | bash -s -- --uninstall
USAGE
}

have() {
  command -v "$1" > /dev/null 2>&1
}

# fetch URL FILE
fetch() {
  if have curl; then
    curl --fail --silent --show-error --location --retry 3 --output "$2" "$1"
  elif have wget; then
    wget --quiet --tries=3 --output-document="$2" "$1"
  else
    fail "curl or wget is needed to download" "내려받으려면 curl 또는 wget이 필요합니다"
  fi
}

# The newest version: the page of the newest release has it in its address.
newest() {
  local url
  if have curl; then
    url=$(curl --fail --silent --show-error --location --output /dev/null --write-out '%{url_effective}' \
      "https://github.com/$REPO/releases/latest")
  else
    url=$(wget --quiet --max-redirect=5 --server-response --spider "https://github.com/$REPO/releases/latest" 2>&1 |
      sed -n 's/^ *[Ll]ocation: *//p' | tail -1 | tr -d '\r')
  fi
  case "$url" in
    */releases/tag/v*) printf '%s\n' "${url##*/v}" ;;
    *) fail "no release was found at github.com/$REPO" "github.com/$REPO 에서 릴리스를 찾지 못했습니다" ;;
  esac
}

sha256() {
  if have sha256sum; then sha256sum "$1" | cut -d' ' -f1; else shasum -a 256 "$1" | cut -d' ' -f1; fi
}

# download NAME: fetches the package of that name into $work and checks it against the list of the release.
download() {
  local name=$1 base want is
  [ -n "$version" ] || version=$(newest)
  base=https://github.com/$REPO/releases/download/v$version
  say "Downloading KeyCloak $version ..." "KeyCloak $version 내려받는 중..."
  fetch "$base/obs-keycloak-$version-$name" "$work/package"
  fetch "$base/SHA256SUMS.txt" "$work/sums"
  want=$(sed -n "s/^\([0-9a-f]\{64\}\)  obs-keycloak-$version-$name\$/\1/p" "$work/sums")
  is=$(sha256 "$work/package")
  if [ -z "$want" ] || [ "$want" != "$is" ]; then
    fail "the download is not what the release lists: nothing was installed" \
      "내려받은 파일이 릴리스 목록과 다릅니다. 아무것도 설치하지 않았습니다"
  fi
}

# Ends a helper that runs, so that its file can be replaced. The keyboard helper of versions before 1.0 is no longer
# used.
stop_helpers() {
  local helper
  for helper in "$@"; do
    if [ -x "$helper" ]; then "$helper" --stop > /dev/null 2>&1 || true; fi
  done
  if have pkill; then pkill -x keycloak-hook > /dev/null 2>&1 || true; fi
}

next_steps() {
  say "
Done. Now:
  1. Restart OBS Studio if it is open.
  2. In the Audio Mixer, click the three dots of your microphone and choose Filters.
  3. Click + and choose \"KeyCloak (hide keystrokes)\".
That is all: the preset \"Balanced\" protects you from then on." "
설치가 끝났습니다. 이제:
  1. OBS Studio가 열려 있으면 다시 시작하세요.
  2. 오디오 믹서에서 마이크의 점 세 개(⋮)를 누르고 '필터'를 고르세요.
  3. + 를 누르고 'KeyCloak (키보드 소리 숨기기)'를 고르세요.
이게 전부입니다. 기본 프리셋 '균형'이 그때부터 보호합니다."
}

macos() {
  local place bundle helper from major
  place="$HOME/Library/Application Support/obs-studio/plugins"
  bundle=$place/obs-keycloak.plugin
  helper=$bundle/Contents/MacOS/keycloak-sentinel
  if [ -n "$uninstall" ]; then
    stop_helpers "$helper"
    rm -rf "$bundle"
    say "KeyCloak is removed. Restart OBS Studio if it is open." \
      "KeyCloak을 제거했습니다. OBS Studio가 열려 있으면 다시 시작하세요."
    return
  fi
  major=$(sw_vers -productVersion | cut -d. -f1)
  [ "$major" -ge 11 ] || fail "macOS 11 or newer is needed" "macOS 11 이상이 필요합니다"
  from=$local
  if [ -z "$from" ]; then
    download macos-universal.zip
    mkdir "$work/unpacked"
    # ditto keeps what a signature needs.
    ditto -x -k "$work/package" "$work/unpacked"
    from=$work/unpacked
  fi
  [ -f "$from/obs-keycloak.plugin/Contents/MacOS/obs-keycloak" ] ||
    fail "no plugin for macOS in $from" "$from 에 macOS용 플러그인이 없습니다"
  stop_helpers "$helper"
  mkdir -p "$place"
  rm -rf "$bundle"
  cp -R "$from/obs-keycloak.plugin" "$place/"
  # A file from the internet is held back by macOS until somebody says that it is wanted. This is saying so.
  xattr -dr com.apple.quarantine "$bundle" 2> /dev/null || true
  codesign --verify --strict "$bundle" 2> /dev/null ||
    fail "the plugin was damaged on its way: its signature does not fit" "플러그인이 손상되었습니다. 서명이 맞지 않습니다"
  "$helper" --version > /dev/null ||
    fail "the helper does not run on this Mac" "이 Mac에서 도우미가 실행되지 않습니다"
  next_steps
}

# Whether OBS from Flatpak is installed, for this user or for all.
flatpak_obs() {
  have flatpak && flatpak info "$FLATPAK" > /dev/null 2>&1
}

linux_service() {
  local unit=${XDG_CONFIG_HOME:-$HOME/.config}/systemd/user/keycloak-sentinel.service
  if [ "$1" = remove ]; then
    [ -f "$unit" ] || return 0
    if have systemctl; then systemctl --user disable --now keycloak-sentinel.service > /dev/null 2>&1 || true; fi
    rm -f "$unit" "$HOME/.local/bin/keycloak-sentinel"
    if have systemctl; then systemctl --user daemon-reload > /dev/null 2>&1 || true; fi
    return 0
  fi
  have systemctl || fail "--service needs systemd" "--service 옵션은 systemd가 필요합니다"
  mkdir -p "$(dirname "$unit")" "$HOME/.local/bin"
  cp "$1/bin/64bit/keycloak-sentinel" "$HOME/.local/bin/keycloak-sentinel"
  chmod 755 "$HOME/.local/bin/keycloak-sentinel"
  cp "$2" "$unit"
  systemctl --user daemon-reload
  systemctl --user enable --now keycloak-sentinel.service
}

linux() {
  local config native boxed marker arch from unit place places=""
  config=${XDG_CONFIG_HOME:-$HOME/.config}
  native=$config/obs-studio/plugins/obs-keycloak
  boxed=$HOME/.var/app/$FLATPAK/config/obs-studio/plugins/obs-keycloak
  # Written when this script lets OBS from Flatpak see the shared memory of the system, to take that back later.
  marker=$boxed/.shared-memory-allowed
  if [ -n "$uninstall" ]; then
    stop_helpers "$native/bin/64bit/keycloak-sentinel" "$boxed/bin/64bit/keycloak-sentinel" \
      "$HOME/.local/bin/keycloak-sentinel"
    linux_service remove
    if [ -f "$marker" ] && have flatpak; then
      flatpak override --user --nodevice=shm "$FLATPAK" > /dev/null 2>&1 || true
    fi
    rm -rf "$native" "$boxed"
    say "KeyCloak is removed. Restart OBS Studio if it is open." \
      "KeyCloak을 제거했습니다. OBS Studio가 열려 있으면 다시 시작하세요."
    return
  fi
  case "$(uname -m)" in
    x86_64 | amd64) arch=x86_64 ;;
    aarch64 | arm64) arch=aarch64 ;;
    *) fail "there is no package for $(uname -m) processors" "$(uname -m) 프로세서용 패키지가 없습니다" ;;
  esac
  from=$local
  if [ -z "$from" ]; then
    download "linux-$arch.tar.gz"
    mkdir "$work/unpacked"
    tar -xzf "$work/package" -C "$work/unpacked"
    from=$work/unpacked
  fi
  [ -f "$from/obs-keycloak/bin/64bit/obs-keycloak.so" ] ||
    fail "no plugin for Linux in $from" "$from 에 Linux용 플러그인이 없습니다"
  "$from/obs-keycloak/bin/64bit/keycloak-sentinel" --version > /dev/null ||
    fail "the helper does not run on this system (it needs glibc 2.35 or newer)" \
      "이 시스템에서 도우미가 실행되지 않습니다 (glibc 2.35 이상 필요)"

  # OBS of the system, OBS from Flatpak, or both. Where neither is found, OBS of the system will find the plugin
  # once it is there.
  if flatpak_obs || [ -d "$HOME/.var/app/$FLATPAK" ]; then places=$boxed; fi
  if have obs || [ -d "$config/obs-studio" ] || [ -z "$places" ]; then places="$native $places"; fi
  stop_helpers "$native/bin/64bit/keycloak-sentinel" "$boxed/bin/64bit/keycloak-sentinel"
  for place in $places; do
    mkdir -p "$place"
    rm -rf "${place:?}/bin" "${place:?}/data"
    cp -R "$from/obs-keycloak/bin" "$from/obs-keycloak/data" "$place/"
    chmod 755 "$place/bin/64bit/keycloak-sentinel"
    say "Installed in $place" "설치 위치: $place"
  done
  if [ -d "$boxed/bin" ] && flatpak_obs; then
    # OBS from Flatpak lives in a box of its own, and sees the memory that the helper shares with it only if told.
    if ! flatpak override --user --show "$FLATPAK" 2> /dev/null | grep -q '^devices=.*shm'; then
      flatpak override --user --device=shm "$FLATPAK"
      : > "$marker"
    fi
  fi
  if [ -n "$service" ]; then
    unit=$from/keycloak-sentinel.service
    [ -f "$unit" ] || unit=$from/packaging/linux/keycloak-sentinel.service
    linux_service "$from/obs-keycloak" "$unit"
  fi
  if have ldconfig && ! ldconfig -p 2> /dev/null | grep -q 'libatspi\.so\.0'; then
    say "
Note: password fields are noticed once the accessibility library of the desktop is installed:
  sudo apt install at-spi2-core   (Debian, Ubuntu)      sudo dnf install at-spi2-core   (Fedora)" "
참고: 데스크톱 접근성 라이브러리를 설치하면 비밀번호 입력창을 알아챕니다:
  sudo apt install at-spi2-core   (Debian, Ubuntu)      sudo dnf install at-spi2-core   (Fedora)"
  fi
  next_steps
}

main() {
  uninstall="" version="" local="" service=""
  while [ $# -gt 0 ]; do
    case "$1" in
      --uninstall) uninstall=1 ;;
      --service) service=1 ;;
      --version) shift; version=${1:?--version needs a version, like 1.0.0}; version=${version#v} ;;
      --from) shift; local=$(cd "${1:?--from needs a folder}" && pwd) ;;
      -h | --help) usage; exit 0 ;;
      *) usage >&2; exit 2 ;;
    esac
    shift
  done
  [ "$(id -u)" -ne 0 ] || fail "run this without sudo: it installs into your own home folder" \
    "sudo 없이 실행하세요. 자신의 홈 폴더에 설치합니다"
  # An unpacked release: this file lies beside the plugin.
  if [ -z "$local" ] && [ -z "$version" ] && [ -f "${BASH_SOURCE[0]:-}" ]; then
    here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
    if [ -d "$here/obs-keycloak.plugin" ] || [ -d "$here/obs-keycloak/bin" ]; then local=$here; fi
  fi
  work=$(mktemp -d)
  trap 'rm -rf "$work"' EXIT
  case "$(uname -s)" in
    Darwin) macos ;;
    Linux) linux ;;
    *) fail "this script is for macOS and Linux. For Windows, see the README." \
      "이 스크립트는 macOS와 Linux용입니다. Windows는 README를 참고하세요." ;;
  esac
}

main "$@"
