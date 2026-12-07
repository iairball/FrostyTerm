# FrostTerm

A lightweight, GPU-accelerated frosted glass terminal emulator for Linux and macOS written completely in Rust.

## Features
- **GPU-Accelerated Rendering (`wgpu` + WGSL):** Custom rounded-rectangle SDF frosted glass shader with accent gradient, toggleable frosted micro-grain noise, inset accent border, zero window titlebar/drop shadow, and smooth animated/interpolated caret (`Block`, `Bar`, `Underline`).
- **Cross-Platform Windowing (`winit`):**
  - **Linux (X11 & Wayland):** Full global screen-area drag-resize (`/resize`) and X11 compositor blur hints (`_KDE_NET_WM_BLUR_BEHIND_REGION`) on X11, plus interactive preset/custom resize fallback and GNOME "Blur my Shell" notes on Wayland.
  - **macOS (Apple Silicon & Intel):** Native Metal GPU rendering and borderless frosted window support.
- **Full VT100/ANSI & Inline Graphics:** `alacritty_terminal` + `portable-pty` interactive shell (`$SHELL -i`), HarfBuzz (`cosmic-text`) font shaping with OpenType ligatures and Nerd Font fallback, plus inline **Kitty Graphics Protocol** and **Sixel Graphics Protocol** (`icy_sixel`) rendering.
- **First-Time Setup Wizard:** Live-previewed 3-step onboarding for look & feel, default terminal integration (Linux), and optional `sudo` keyring setup.
- **Interactive Keyring Autofill:** Secure OS keyring (`keyring`) storage for `sudo` and `/ssh` hosts with a cursor-anchored `[Enter] Yes · [Esc] Manual` prompt.
- **23 `/` Slash Commands:** Context-aware autocomplete triggered only when `/` is typed on an empty prompt (automatically dismissed and forwarded when typing filesystem paths like `/usr/bin` or `/etc`), including `/ssh`, `/split [h|v]`, `/python` (`nano`-style scratchpad), `/resize`, `/config`, `/sys`, `/bookmark`, `/history`, `/export`, and more.

---

## Linux

### Download Prebuilt Binary
Download `frostterm-linux-x86_64.tar.gz` from the [Releases](https://github.com/iairball/FrostyTerm/releases) page, then extract and run it:
```bash
tar -xzf frostterm-linux-x86_64.tar.gz
chmod +x frostterm
./frostterm
```

### Build from Source
Install [Rust](https://rustup.rs/) and the required system libraries (Debian / Ubuntu / Zorin OS):
```bash
sudo apt update
sudo apt install -y build-essential pkg-config libdbus-1-dev libfontconfig1-dev libfreetype6-dev libx11-dev libwayland-dev libxkbcommon-dev libxrandr-dev
git clone [https://github.com/iairball/FrostyTerm.git](https://github.com/iairball/FrostyTerm.git)
cd FrostyTerm
cargo build --release
./target/release/frostterm
```

### Install Locally (`~/.local/bin`)
```bash
./install.sh
```

---

## macOS

### Install from `.dmg` (Recommended — Apple Silicon)
1. Download `FrostTerm-macos-arm64.dmg` from the [Releases](https://github.com/iairball/FrostyTerm/releases) page.
2. Open the `.dmg` and drag **FrostTerm.app** into your **Applications** folder.
3. Because the app is not Apple-notarized, clear Gatekeeper quarantine once in Terminal before opening:
   ```bash
   xattr -cr /Applications/FrostTerm.app
   ```
4. Launch **FrostTerm** from Applications or Spotlight.

### Build from Source
1. Install Xcode Command Line Tools and [Rust](https://rustup.rs/):
   ```bash
   xcode-select --install
   curl --proto '=https' --tlsv1.2 -sSf [https://sh.rustup.rs](https://sh.rustup.rs) | sh
   ```
2. Clone, build, and run:
   ```bash
   git clone [https://github.com/iairball/FrostyTerm.git](https://github.com/iairball/FrostyTerm.git)
   cd FrostyTerm
   cargo build --release
   ./target/release/frostterm
   ```

---

## License
MIT License — see [LICENSE](LICENSE) for details.
