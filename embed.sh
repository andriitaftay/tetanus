#!/bin/sh
# Copies helpers/*.rs into helpers.blood, since the tool is one file. `embed.sh --check` only compares.
set -eu
cd "$(dirname "$0")"
make() {
    printf 'namespace tetanus_cli\n\n// Made by embed.sh from helpers/. Edit the files there.\n\n'
    printf '/// A ready-made `rust/NAME.rs` for a crate whose own API is mostly traits, or "".\npub fn helper(name: str) -> str {\n'
    for f in helpers/*.rs; do n=$(basename "$f" .rs); printf '    if name == "%s" { return helper_%s() }\n' "$n" "$n"; done
    printf '    ""\n}\n'
    for f in helpers/*.rs; do printf '\npriv fn helper_%s() -> str {\n    r###"' "$(basename "$f" .rs)"; cat "$f"; printf '"###\n}\n'; done
}
if [ "${1:-}" = --check ]; then
    [ "$(make)" = "$(cat helpers.blood)" ] || { echo "helpers.blood is stale: run ./embed.sh" >&2; exit 1; }
else make > helpers.blood; fi
