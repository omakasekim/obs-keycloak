#!/bin/bash
# For the tests on Linux: runs COMMAND... on a desktop that nobody sees, with a screen and the bus of a session, as a
# person who is logged in has them. Needs xvfb, xauth and dbus.
#
#   scripts/desk.sh cargo test --workspace
set -euo pipefail
[ $# -gt 0 ] || { echo "usage: $0 COMMAND..." >&2; exit 2; }
# The folder that the system gives everybody who is logged in. Where nobody is, one is made up.
if [ ! -d "${XDG_RUNTIME_DIR:-}" ]; then
  XDG_RUNTIME_DIR=$(mktemp -d)
  export XDG_RUNTIME_DIR
fi
exec dbus-run-session -- xvfb-run --auto-servernum --server-args="-screen 0 1280x800x24" "$@"
