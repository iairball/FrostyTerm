#!/usr/bin/env bash
set -euo pipefail

SCRIPT_DIR="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
cd "$SCRIPT_DIR"

cargo build --release
mkdir -p "$HOME/.local/bin"
cp "$SCRIPT_DIR/target/release/frostterm" "$HOME/.local/bin/frostterm"
chmod +x "$HOME/.local/bin/frostterm"

echo "Installed FrostTerm to $HOME/.local/bin/frostterm"
