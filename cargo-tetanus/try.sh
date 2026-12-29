#!/bin/sh
# Packs the crate as crates.io would get it, installs from that, and runs a Blood program that uses a Rust crate.
# Everything goes to a temporary folder.
set -eu
cd "$(dirname "$0")"
tmp=$(mktemp -d)
cargo package --quiet --allow-dirty --target-dir "$tmp/target"
tar -xzf "$tmp"/target/package/cargo-tetanus-*.crate -C "$tmp"
cargo install --quiet --locked --path "$(ls -d "$tmp"/cargo-tetanus-*)" --root "$tmp/cargo"
export TETANUS_HOME="$tmp/tetanus" PATH="$tmp/cargo/bin:$PATH"
cargo tetanus
cargo tetanus doctor
export PATH="$TETANUS_HOME/bin:$PATH"
cd "$tmp"
blood new shop >/dev/null
cat > shop/main.blood <<'B'
namespace shop

pub fn main() needs { std.sys.Stdio } fails { std.sys.IoError } {
    provide { tetanus.whatlang } {
        if whatlang.detect_lang("Où est la gare, mon ami ?") is .Some(lang) {
            std.sys.Stdio.write_out("${lang.eng_name()}\n")?
        }
    }
}
B
out=$(cd shop && blood run)
[ "$out" = French ] || { echo "expected French, got: $out" >&2; exit 1; }
echo "the packed crate installs and works"
