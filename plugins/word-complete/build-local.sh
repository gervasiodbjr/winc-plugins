#!/bin/sh
# Builds the plugin for this machine and gathers an installable folder in target/.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/../.." && pwd)
out="$root/target/local-plugins/word-complete"
cargo build --release --manifest-path "$root/Cargo.toml" -p winc-word-complete
mkdir -p "$out/.winc-bin" "$out/locales"
cp "$here/plugin.json" "$here/README.md" "$here/LICENSE" "$out/"
cp "$here"/locales/*.json "$out/locales/"
# A new file, because macOS refuses a signed program that was changed in place.
rm -f "$out/.winc-bin/winc-word-complete"
cp "$root/target/release/winc-word-complete" "$out/.winc-bin/"
echo "$out"
