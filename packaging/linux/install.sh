#!/bin/bash
# For those who have the sources: builds KeyCloak on this computer and installs it for the user who runs this.
#
#   packaging/linux/install.sh               builds, and installs into your home folder
#   packaging/linux/install.sh --service     also lets systemd start the helper when you log in
#   packaging/linux/install.sh --uninstall   removes it again
#
# Whoever only wants to use KeyCloak needs neither the sources nor this: install.sh in the folder above fetches a
# finished package. What is installed, and where, is the same.
set -euo pipefail
cd "$(dirname "$0")/../.."

for option in "$@"; do
  case "$option" in
    --service) ;;
    --uninstall) exec ./install.sh --uninstall ;;
    *) sed -n '2,9p' "$0" | sed 's/^# \{0,1\}//' >&2; exit 2 ;;
  esac
done
[ "$(uname -s)" = Linux ] || { echo "$0: this is for Linux. For macOS: packaging/macos/build-pkg.sh" >&2; exit 1; }
missing=""
for program in cargo cc objdump nm; do
  command -v "$program" > /dev/null 2>&1 || missing="$missing $program"
done
[ -z "$missing" ] || {
  echo "$0: to build, these are needed and not there:$missing" >&2
  echo "  Rust: https://rustup.rs    a C linker and the rest: sudo apt install build-essential (Debian, Ubuntu)" >&2
  exit 1
}
packaging/linux/build-tar.sh
exec ./install.sh --from "dist/linux-$(uname -m)" "$@"
