# FrostTerm

A lightweight, GPU-accelerated frosted glass Linux terminal emulator written completely in Rust.

## Features
- **GPU-Accelerated Rendering (`wgpu` + WGSL):** Custom rounded-rectangle SDF frosted glass shader with accent gradient, toggleable frosted micro-grain noise, inset accent border, zero window titlebar/drop shadow, and smooth animated/interpolated caret (`Block`, `Bar`, `Underline`).
- **X11 & Wayland Native (`winit`):** Full global screen-area drag-resize (`/resize`) and X11 compositor blur hints (`_KDE_NET_WM_BLUR_BEHIND_REGION`) on X11, plus interactive preset/custom resize fallback and GNOME "Blur my Shell" notes on Wayland.
- **Full VT100/ANSI & Inline Graphics:** `alacritty_terminal` + `portable-pty` interactive shell (`$SHELL -i`), HarfBuzz (`cosmic-text`) font shaping with OpenType ligatures and Nerd Font fallback, plus inline **Kitty Graphics Protocol** and **Sixel Graphics Protocol** (`icy_sixel`) rendering.
- **First-Time Setup Wizard:** Live-previewed 3-step onboarding for look & feel, default terminal integration, and optional `sudo` keyring setup.
- **Interactive Keyring Autofill:** Secure GNOME Keyring (`keyring`) storage for `sudo` and `/ssh` hosts with a cursor-anchored `[Enter] Yes · [Esc] Manual` prompt.
- **23 `/` Slash Commands:** Context-aware autocomplete triggered only when `/` is typed on an empty prompt (automatically dismissed and forwarded when typing Linux paths like `/usr/bin` or `/etc`), including `/ssh`, `/split [h|v]`, `/python` (`nano`-style scratchpad), `/resize`, `/config`, `/sys`, `/bookmark`, `/history`, `/export`, and more.

## Build & Run
```bash
cargo build --release
./target/release/frostterm
```
Or run directly in dev mode:
```bash
cargo run --release
```
