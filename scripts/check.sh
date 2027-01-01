#!/bin/bash
# What the compiler does not look at: nothing unfinished in the sources, the licence named as it has to be, the same
# texts in every language, and scripts that their shells can read.
set -euo pipefail
cd "$(dirname "$0")/.."
fail=0
say() { echo "check.sh: $*" >&2; fail=1; }

# In every file that is in the repository or is about to be.
files() { git ls-files --cached --others --exclude-standard -- "$@"; }

if git grep -nE --untracked 'TODO|FIXME|XXX|HACK|unimplemented!|todo!|\.\.\. ?existing code' -- . ':!scripts/check.sh'; then
  say "something is unfinished"
fi

# The licence is MITNC-1.0, which has no short name that Cargo knows: every package names the file, which stays
# byte for byte what it is.
if git grep -nE --untracked '^license[[:space:]]*=' -- '*Cargo.toml'; then
  say "a Cargo.toml names a licence instead of the file LICENSE"
fi
for manifest in $(files '*Cargo.toml'); do
  grep -qE '^license-file(\.workspace)? *=' "$manifest" || say "$manifest does not name the file LICENSE"
done
if command -v sha256sum > /dev/null; then sum=$(sha256sum LICENSE); else sum=$(shasum -a 256 LICENSE); fi
[ "${sum%% *}" = 5e4fb3693ed85889cf5f393db8a5a4366048aa997badcadebad927eb73c53dd0 ] || say "LICENSE was changed"

# Every text the plugin asks for exists in every language, and nothing else does.
lib=crates/keycloak-obs/src/lib.rs
asked=$(grep -oE 'c"[A-Z][A-Za-z]*(\.[A-Z][a-z]*)?"' "$lib" | tr -d '"' | sed 's/^c//' | sort -u)
for ini in data/locale/*.ini; do
  [ "$(od -An -tx1 -N3 "$ini" | tr -d ' \n')" != efbbbf ] || say "$ini begins with a byte order mark"
  python3 -c 'import sys; open(sys.argv[1], encoding="utf-8").read()' "$ini" 2> /dev/null || say "$ini is not UTF-8"
  there=$(sed -n 's/^\([A-Za-z.]*\)=".*"$/\1/p' "$ini" | sort -u)
  [ "$(wc -l < "$ini")" -eq "$(grep -cE '^[A-Za-z.]+="[^"]+"$' "$ini")" ] || say "$ini: a line OBS cannot read"
  diff <(echo "$asked") <(echo "$there") || say "$ini: other texts than the plugin asks for"
done

# Windows PowerShell and Inno Setup read a file as UTF-8 only if it begins with the mark that says so, and the
# command prompt reads none that way.
for file in $(files 'packaging/windows/*'); do
  LC_ALL=C grep -q '[^[:print:][:space:]]' "$file" || continue
  case "$file" in
    *.cmd) say "$file: only ASCII works in a .cmd" ;;
    *) [ "$(od -An -tx1 -N3 "$file" | tr -d ' \n')" = efbbbf ] || say "$file has other than ASCII in it and no byte order mark" ;;
  esac
done

for script in $(files '*.sh'); do
  bash -n "$script" || say "$script: bash cannot read it"
  [ -x "$script" ] || say "$script cannot be run: chmod +x"
done
files '*.py' | python3 -c '
import ast, sys
for name in sys.stdin.read().splitlines():
    with open(name, encoding="utf-8") as file:
        ast.parse(file.read(), name)
' || say "a Python script cannot be read"

version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
grep -q "^## $version " CHANGELOG.md || say "CHANGELOG.md does not know version $version"
python3 scripts/third-party.py --check || fail=1
[ "$fail" -ne 0 ] || echo "check.sh: all is as it should be"
exit $fail
