#!/usr/bin/env bash
set -euo pipefail

SCRIPT_DIR="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
cd "$SCRIPT_DIR"

cargo build --release
mkdir -p "$HOME/.local/bin"
cp "$SCRIPT_DIR/target/release/frostyterm" "$HOME/.local/bin/frostyterm"
chmod +x "$HOME/.local/bin/frostyterm"

echo "Installed FrostyTerm to $HOME/.local/bin/frostyterm"
