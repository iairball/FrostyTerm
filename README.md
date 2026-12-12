# FrostyTerm

<p align="center">
  <strong>A lightweight, GPU-accelerated frosted glass terminal emulator for Linux and macOS written in Rust.</strong>
</p>

<p align="center">
  <a href="https://github.com/iairball/FrostyTerm/releases"><img src="https://img.shields.io/github/v/release/iairball/FrostyTerm?style=flat-square&color=6CC6FF" alt="Release"></a>
  <a href="https://github.com/iairball/FrostyTerm/actions"><img src="https://img.shields.io/github/actions/workflow/status/iairball/FrostyTerm/release.yml?style=flat-square&label=build" alt="Build Status"></a>
  <img src="https://img.shields.io/badge/rust-2024%20edition-orange?style=flat-square" alt="Rust 2024">
  <img src="https://img.shields.io/badge/platform-Linux%20%7C%20macOS-lightgrey?style=flat-square" alt="Platforms">
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-blue?style=flat-square" alt="License"></a>
</p>

---

<!-- Optional: Replace or add screenshots/GIFs from your repo (e.g., docs/preview.png) -->
<!--
<p align="center">
  <img src="docs/preview.png" alt="FrostyTerm Frosted Glass Preview" width="820">
</p>
-->

## Why FrostyTerm?

FrostyTerm combines a native `wgpu` + WGSL frosted-glass renderer with a fast VT100/ANSI terminal core (`alacritty_terminal` + `portable-pty`) and an integrated `/` command palette—so you get customizable glass aesthetics, split panes, inline images, SSH profile management, and OS keyring autofill in a single zero-bloat binary.

---

## Feature Showcase

### Frosted Glass & Native Compositing
- **Custom WGSL Frosted Glass Shader:** Rounded-corner SDF window framing, customizable accent gradients, toggleable micro-grain texture, and an inset accent border with zero titlebar clutter.
- **Native macOS Liquid Glass (macOS 26+):** Opt-in native behind-window glass effect (with automatic fallback on older macOS versions, cleanly gated on Linux).
- **Opt-In Background Blur & Refraction (X11):** Live desktop backdrop blur with adjustable blur strength, edge refraction, and a `5 Hz – 120 Hz` refresh rate slider (cleanly gated on Wayland/macOS).
- **Liquid-Glass Floating Pills:** Translucent, buttonless capsule overlays for the in-terminal **Find Bar** and **Keyring Autofill Prompt**, with customizable Find bar opacity, corner radius, blur, and refraction in `/config`.
- **Smart Snap / Tile Behavior:** Automatically switches to sharp 90° corners and full opacity when snapped, tiled, or maximized (independently configurable).
- **14 Built-In Themes + Custom Picker:** Includes *Frost Glass*, *Cyber Cyan*, *Catppuccin Mocha*, *Tokyo Night*, *Nordic Ice*, *Midnight Rose*, *Dracula Violet*, *Emerald Matrix*, *Gruvbox Amber*, *Sunset Coral*, *Solarized Mist*, *Solarized Dark*, *Solarized Light*, and *Monochrome Obsidian*.

### Modern Terminal Core & Inline Graphics
- **Hardware-Accelerated Typography (`cosmic-text`):** HarfBuzz shaping, OpenType programming ligatures (`->`, `=>`, `===`), automatic Nerd Font symbol fallback, and crisp procedural block/box-drawing alignment.
- **Inline Image Protocols:** Native rendering for both the **Kitty Graphics Protocol** (chunked, zlib-compressed, PNG/RGB/RGBA) and **Sixel Graphics** (`icy_sixel`).
- **Smooth Animated Caret:** Interpolated cursor movement with configurable glide speed, blink toggle, and `Bar`, `Block`, or `Underline` shapes.
- **Clickable Hyperlinks & File Paths:** `Ctrl+Click` (Linux) or `Cmd+Click` (macOS) opens URLs, OSC-8 hyperlinks, and local `file:line:col` paths directly in your editor.

### Built-In Workflow & Productivity Tools
- **Two-Pane SFTP File Browser (`/sftp`):** Persistent PTY-backed SFTP client reusing saved `/ssh` profiles and OS Keyring credentials—featuring local & remote navigation, customizable default start paths, a `.* Hidden` dotfiles toggle, `Shift`/`Ctrl`/`Cmd+Click` multi-selection, in-modal cross-pane drag-and-drop, and external OS file drop-to-upload.
- **Liquid-Glass In-Terminal Find Bar (`/find`):** Buttonless capsule search bar with inline flags (`-c` case-sensitive, `-r` regex, `-w` whole-word, `:q` close), keyboard navigation, and GPU match highlights.
- **Quick Command Palette (`Ctrl+Shift+P` / `Cmd+Shift+P`):** Fuzzy-searchable launcher across all `/` commands, themes, saved SSH hosts, SFTP sessions, and directory bookmarks.
- **Path-Safe `/` Command Palette:** Typing `/` on an empty prompt opens a live-filtered command palette with `Tab` completion—while typing filesystem paths like `/usr/bin` or `/etc/hosts` automatically dismisses the popup and passes straight to your shell.
- **`/frosty` Live System & Session Card:** Full-pane fetch view with FrostyTerm's official transparent logo and live 3-second updates (`OS`, `CPU`, `Memory`, `GPU`, `Display`, `Theme`, `Font`, `Shell`, and session uptime).
- **`/python` Scratchpad:** `nano`-inspired Python 3 editor with line numbers, `Tab` indentation, and one-key **Save**, **Run**, and **Run & Save** actions.
- **OS Keyring Credential Autofill:** Stores `sudo` and `/ssh` passwords securely inside **GNOME Keyring** or **macOS Keychain** (never in plain text) and offers a liquid-glass autofill prompt when requested.
- **Tabs, Splits, Zoom, Sync & Persistent Geometry:** Horizontal/vertical splits with `/split balance`, `/zoom` pane zoom, `/sync` input broadcasting, instant font zoom, drag-and-drop shell-quoted file paths, persistent window size/position restoration, and optional session restore.

---

## Prerequisites

### Runtime Requirements
- **GPU:** Any GPU supporting **Vulkan**, **Metal**, or **OpenGL** (for `wgpu` hardware acceleration).
- **Linux Display Server:** X11 or Wayland with a running compositor (GNOME Mutter, KDE KWin, Picom, Hyprland, Sway, etc.) for window transparency.
- **macOS:** macOS 12+ recommended (macOS 26+ required for native `NSGlassEffectView` Liquid Glass).
- **Fonts (Recommended):** [JetBrains Mono](https://www.jetbrains.com/lp/mono/) (default font) and a [Nerd Font](https://www.nerdfonts.com/) (e.g. *Symbols Nerd Font*) for powerline/icon glyphs.

### Optional Integrations
- **OS Secret Service / Keyring:** GNOME Keyring (`gnome-keyring`) or KWallet on Linux, or Keychain on macOS, for `sudo` and `/ssh` password autofill.
- **Python 3 (`python3`):** Required if using the **Run** or **Run & Save** actions inside `/python`.
- **GNOME Wayland Blur (Optional):** The [Blur my Shell](https://extensions.gnome.org/extension/3193/blur-my-shell/) extension if you want compositor-level background blur on Wayland.

### Building from Source
- **Rust Toolchain:** Rust **1.85+** (`edition = "2024"`) via [rustup](https://rustup.rs/).
- **Linux Development Libraries:** C compiler (`gcc`/`clang`), `pkg-config`, and headers for D-Bus, Fontconfig, FreeType, X11, XCB, Wayland, and `xkbcommon`.
- **macOS Build Tools:** Xcode Command Line Tools (`xcode-select --install`).

---

## Installation

### Linux

#### Option 1: Download Prebuilt Binary (`x86_64`)
1. Download `frostyterm-linux-x86_64.tar.gz` from the [Releases](https://github.com/iairball/FrostyTerm/releases) page.
2. Extract and install it to `~/.local/bin`:
   ```bash
   tar -xzf frostyterm-linux-x86_64.tar.gz
   chmod +x frostyterm
   mkdir -p ~/.local/bin
   mv frostyterm ~/.local/bin/frostyterm
   ```
3. Run `frostyterm` (make sure `~/.local/bin` is in your `PATH`).

#### Option 2: Build from Source
1. Install [Rust](https://rustup.rs/) and system build dependencies:
   - **Debian / Ubuntu / Zorin OS:**
     ```bash
     sudo apt update
     sudo apt install -y build-essential pkg-config libdbus-1-dev libfontconfig1-dev libfreetype6-dev libx11-dev libwayland-dev libxkbcommon-dev libxrandr-dev libxcb1-dev libxcb-render0-dev libxcb-shape0-dev libxcb-xfixes0-dev
     ```
   - **Fedora:**
     ```bash
     sudo dnf install -y gcc pkg-config dbus-devel fontconfig-devel freetype-devel libX11-devel wayland-devel libxkbcommon-devel libXrandr-devel libxcb-devel
     ```
   - **Arch Linux:**
     ```bash
     sudo pacman -S --needed base-devel pkgconf dbus fontconfig freetype2 libx11 wayland libxkbcommon libxrandr libxcb
     ```
2. Clone and run `./install.sh` (builds `--release` and installs to `~/.local/bin/frostyterm`):
   ```bash
   git clone https://github.com/iairball/FrostyTerm.git
   cd FrostyTerm
   ./install.sh
   ```

> **Linux Desktop Integration:** Open `/config` → **TOML & System** (or run `/setup`) and click **Set as Default Terminal & Bind Ctrl+Alt+T** to install the `.desktop` entry, register `xdg-terminals.list`, and bind `Ctrl+Alt+T`.

---

### macOS

#### Option 1: Install from `.dmg` (Apple Silicon)
1. Download `FrostyTerm-macos-arm64.dmg` from the [Releases](https://github.com/iairball/FrostyTerm/releases) page.
2. Open the `.dmg` and drag **FrostyTerm.app** into your **Applications** folder.
3. Because the release binary is ad-hoc signed rather than Apple-notarized, clear Gatekeeper quarantine once in Terminal before opening:
   ```bash
   xattr -cr /Applications/FrostyTerm.app
   ```
4. Launch **FrostyTerm** from **Applications** or **Spotlight**.

#### Option 2: Build from Source (Apple Silicon & Intel)
1. Install Xcode Command Line Tools and [Rust](https://rustup.rs/):
   ```bash
   xcode-select --install
   curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
   ```
2. Clone and build the release binary (`cargo build --release` produces `./target/release/frostyterm` directly if you don't need a `.app` bundle):
   ```bash
   git clone https://github.com/iairball/FrostyTerm.git
   cd FrostyTerm
   cargo build --release
   ./target/release/frostyterm
   ```
3. *(Optional)* Copy the compiled binary onto your `PATH` so you can launch `frostyterm` from anywhere:
   ```bash
   mkdir -p ~/.local/bin
   cp target/release/frostyterm ~/.local/bin/frostyterm
   ```

---

## Slash Commands (`/`)

Type `/` on an empty shell prompt to open the interactive command palette:

| Command | Category | Description |
| :--- | :--- | :--- |
| `/config` | Customization | Open full theme, glass, geometry, font, caret, QOL & TOML settings |
| `/setup` | Customization | Re-open the 3-step First-Time Setup Wizard |
| `/theme <name>` | Customization | Switch color theme & accent preset instantly |
| `/opacity <0-100>` | Customization | Adjust frosted window opacity percentage |
| `/newtab` | Tabs & Panes | Open a new terminal tab |
| `/newwin` | Tabs & Panes | Open a new terminal window |
| `/split [h\|v\|balance]` | Tabs & Panes | Split active pane (`h`/`v`) or equalize split ratios (`balance`) |
| `/zoom` | Tabs & Panes | Toggle zoom on the active split pane |
| `/sync` | Tabs & Panes | Broadcast keyboard & paste input to all panes in the active tab |
| `/rename <name>` | Tabs & Panes | Rename the active tab (leave blank in modal to reset) |
| `/ssh` | Tools & Workflow | Manage saved SSH profiles, keyring passwords, and connect |
| `/sftp [host]` | Tools & Workflow | Open the two-pane SFTP file browser for a saved SSH host |
| `/find [query]` | Tools & Workflow | Find in terminal (`-c` case, `-r` regex, `-w` word, `:q` close) |
| `/python` | Tools & Workflow | Open the Python 3 scratchpad (Save / Run / Run & Save) |
| `/history` | Tools & Workflow | Searchable command history popup |
| `/bookmark` | Tools & Workflow | Save and jump to bookmarked directories |
| `/export [file]` | Tools & Workflow | Export terminal output & scrollback to `.txt` or `.md` |
| `/sys` | Tools & Workflow | Print a compact CPU, RAM, and GPU snapshot |
| `/frosty` | Tools & Workflow | Open the animated FrostyTerm & system info card |
| `/reload` | Tools & Workflow | Reload `config.toml` and source `~/.bashrc` or `~/.zshrc` |
| `/clear` | Tools & Workflow | Clear the screen and scrollback buffer |
| `/help` | Tools & Workflow | View all `/` commands and keyboard shortcuts |
| `/min` | Window | Minimize the terminal window |
| `/max` | Window | Maximize or restore the window |
| `/fullscreen` | Window | Toggle borderless fullscreen mode |
| `/pin` | Window | Toggle Always-on-Top floating mode |
| `/resize` | Window | Drag-select a screen area (X11) or pick preset/custom dimensions |
| `/exit` | Window | Close the active pane, tab, or window |

---

## Keyboard Shortcuts

| Action | Linux | macOS |
| :--- | :--- | :--- |
| Copy selection / Smart interrupt | `Ctrl+Shift+C` or `Ctrl+C` (when selected) | `Cmd+C` or `Ctrl+C` (when selected) |
| Paste clipboard | `Ctrl+Shift+V` or Middle-Click | `Cmd+V` or Middle-Click |
| Quick Command Palette | `Ctrl+Shift+P` | `Cmd+Shift+P` |
| Find bar toggle | `Ctrl+Shift+F` | `Cmd+F` |
| New tab / Close pane or tab | `Ctrl+Shift+T` / `Ctrl+Shift+W` | `Cmd+T` / `Cmd+W` |
| Cycle tabs | `Ctrl+Tab` / `Ctrl+Shift+Tab` | `Ctrl+Tab` / `Ctrl+Shift+Tab` |
| Switch split panes | `Alt + Arrow Keys` | `Option + Arrow Keys` |
| Pane Zoom toggle | `Ctrl+Shift+Z` | `Cmd+Shift+Z` |
| Font size zoom / reset | `Ctrl` + `=` / `-` / `0` or `Ctrl+Scroll` | `Cmd` + `=` / `-` / `0` or `Cmd+Scroll` |
| Jump between prompts | `Ctrl+Shift+↑` / `↓` | `Cmd+↑` / `↓` |
| Drag borderless window | Top edge or `Alt + Left-Click` | Top edge or `Option + Left-Click` |
| Open URL or file path | `Ctrl + Click` | `Cmd + Click` |
| Scrollback page up / down | `Shift+PageUp` / `Shift+PageDown` | `Shift+PageUp` / `Shift+PageDown` |

---

## CLI Options & Configuration

### Command-Line Flags
```text
USAGE:
  frostyterm [OPTIONS]

OPTIONS:
  -c, --config <PATH>            Use a custom config.toml file
      --working-directory <DIR>  Start shell in directory (also --cwd)
  -e, --command <CMD...>         Run command in initial shell
  -h, --help                     Show help
```

### Configuration & Data Paths
FrostyTerm follows the XDG Base Directory specification on both Linux and macOS:
- **Config file:** `~/.config/frostyterm/config.toml` (supports live preview and one-click `.toml` import/export inside `/config`)
- **Saved SSH profiles, bookmarks, history & session state:** `~/.local/share/frostyterm/`

---

## Contributing

Contributions, bug reports, and feature ideas are welcome!
1. Fork the repository and create a feature branch.
2. Ensure formatting, linting, and tests pass before opening a pull request:
   ```bash
   cargo fmt --check
   cargo clippy --all-targets -- -D warnings
   cargo test
   ```

---

## License

Distributed under the MIT License. See [LICENSE](LICENSE) for more information.
