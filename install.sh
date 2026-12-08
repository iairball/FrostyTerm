#!/usr/bin/env bash
set -euo pipefail

SCRIPT_DIR="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
cd "$SCRIPT_DIR"

cargo build --release
mkdir -p "$HOME/.local/bin"
tmp_bin="$(mktemp "$HOME/.local/bin/.frostyterm.XXXXXX")"
trap 'rm -f "$tmp_bin"' EXIT
install -m 0755 "$SCRIPT_DIR/target/release/frostyterm" "$tmp_bin"
mv -f "$tmp_bin" "$HOME/.local/bin/frostyterm"

echo "Installed FrostyTerm to $HOME/.local/bin/frostyterm"
