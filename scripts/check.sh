#!/bin/bash
# What the compiler does not look at: nothing unfinished in the sources, the same settings and texts everywhere.
set -euo pipefail
cd "$(dirname "$0")/.."
fail=0
say() { echo "check.sh: $*" >&2; fail=1; }

if git grep -nE 'TODO|FIXME|XXX|HACK|unimplemented!|todo!|\.\.\. ?existing code' -- . ':!scripts/check.sh'; then
  say "something is unfinished"
fi

# Every text the plugin asks for exists in every language, and nothing else does.
lib=crates/keycloak-obs/src/lib.rs
asked=$(grep -oE 'c"[A-Z][A-Za-z]*(\.[A-Z][a-z]*)?"' "$lib" | grep -vE 'c"MIT"' | tr -d '"' | sed 's/^c//' | sort -u)
for ini in crates/keycloak-obs/data/locale/*.ini; do
  there=$(sed -n 's/^\([A-Za-z.]*\)=".*"$/\1/p' "$ini" | sort -u)
  [ "$(wc -l < "$ini")" -eq "$(grep -cE '^[A-Za-z.]+="[^"]+"$' "$ini")" ] || say "$ini: a line OBS cannot read"
  diff <(echo "$asked") <(echo "$there") || say "$ini: other texts than the plugin asks for"
done

version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
grep -q "^## $version " CHANGELOG.md || say "CHANGELOG.md does not know version $version"
python3 scripts/third-party.py --check || fail=1
exit $fail
