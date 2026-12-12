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

if [ "$(uname -s)" = "Linux" ] && [ -f "$SCRIPT_DIR/assets/frostyterm-logo.png" ]; then
  install_icon() {
    local size="$1"
    local dst="$HOME/.local/share/icons/hicolor/${size}x${size}/apps/frostyterm.png"
    mkdir -p "$(dirname "$dst")"
    if command -v python3 >/dev/null 2>&1 && python3 -c "from PIL import Image" >/dev/null 2>&1; then
      python3 -c "from PIL import Image; Image.open('$SCRIPT_DIR/assets/frostyterm-logo.png').convert('RGBA').resize(($size, $size), Image.Resampling.LANCZOS).save('$dst')"
    elif command -v convert >/dev/null 2>&1; then
      convert "$SCRIPT_DIR/assets/frostyterm-logo.png" -resize "${size}x${size}" "$dst"
    else
      install -m 0644 "$SCRIPT_DIR/assets/frostyterm-logo.png" "$dst"
    fi
  }
  install_icon 256
  install_icon 512
  if [ -f "$HOME/.local/share/applications/frostyterm.desktop" ]; then
    sed -i 's/^Icon=utilities-terminal$/Icon=frostyterm/' "$HOME/.local/share/applications/frostyterm.desktop" || true
  fi
  if command -v gtk-update-icon-cache >/dev/null 2>&1; then
    gtk-update-icon-cache -f -t "$HOME/.local/share/icons/hicolor" >/dev/null 2>&1 || true
  fi
fi

echo "Installed FrostyTerm to $HOME/.local/bin/frostyterm"
