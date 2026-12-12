pub mod frosty_fetch;
pub mod keyring;
pub mod macos_glass;
pub mod sftp_client;
pub mod sysinfo_snap;
pub mod x11_wayland;

#[cfg(target_os = "linux")]
use std::fs;
use std::path::Path;
#[cfg(target_os = "linux")]
use std::path::PathBuf;
use std::process::{Command, Stdio};

pub const FROSTYTERM_LOGO_PNG: &[u8] = include_bytes!("../../assets/frostyterm-logo.png");

/// Decodes the embedded `assets/frostyterm-logo.png` into straight RGBA8 pixels.
pub fn decode_embedded_logo_rgba() -> Option<(u32, u32, Vec<u8>)> {
    let img = image::load_from_memory_with_format(FROSTYTERM_LOGO_PNG, image::ImageFormat::Png)
        .ok()?
        .to_rgba8();
    let (w, h) = img.dimensions();
    if w == 0 || h == 0 {
        return None;
    }
    Some((w, h, img.into_raw()))
}

/// Resamples straight-alpha RGBA8 pixels to `(dst_w, dst_h)` using Lanczos3 in premultiplied
/// `f32` space so semi-transparent boundaries never accumulate dark halos from transparent black.
pub fn resample_rgba_premultiplied(
    src_w: u32,
    src_h: u32,
    src_rgba: &[u8],
    dst_w: u32,
    dst_h: u32,
    output_premultiplied: bool,
) -> Vec<u8> {
    let dw = dst_w.max(1);
    let dh = dst_h.max(1);
    let expected = (src_w as usize)
        .saturating_mul(src_h as usize)
        .saturating_mul(4);
    if src_w == 0 || src_h == 0 || src_rgba.len() < expected {
        return vec![0u8; (dw as usize).saturating_mul(dh as usize).saturating_mul(4)];
    }

    let mut premul_f32 = Vec::with_capacity(expected);
    for px in src_rgba[..expected].chunks_exact(4) {
        let a = px[3] as f32 / 255.0;
        premul_f32.push((px[0] as f32 / 255.0) * a);
        premul_f32.push((px[1] as f32 / 255.0) * a);
        premul_f32.push((px[2] as f32 / 255.0) * a);
        premul_f32.push(a);
    }

    let resampled = if src_w == dw && src_h == dh {
        premul_f32
    } else if let Some(buf) = image::Rgba32FImage::from_raw(src_w, src_h, premul_f32) {
        image::imageops::resize(&buf, dw, dh, image::imageops::FilterType::Lanczos3).into_raw()
    } else {
        return vec![0u8; (dw as usize) * (dh as usize) * 4];
    };

    let mut out = Vec::with_capacity((dw as usize) * (dh as usize) * 4);
    for px in resampled.chunks_exact(4) {
        let a = px[3].clamp(0.0, 1.0);
        // Clamp negative/overshoot Lanczos3 ringing strictly within [0, a] to maintain valid premul.
        let pr = px[0].clamp(0.0, a);
        let pg = px[1].clamp(0.0, a);
        let pb = px[2].clamp(0.0, a);
        if output_premultiplied {
            out.push((pr * 255.0).round() as u8);
            out.push((pg * 255.0).round() as u8);
            out.push((pb * 255.0).round() as u8);
            out.push((a * 255.0).round() as u8);
        } else if a > 1e-4 {
            out.push(((pr / a) * 255.0).round().clamp(0.0, 255.0) as u8);
            out.push(((pg / a) * 255.0).round().clamp(0.0, 255.0) as u8);
            out.push(((pb / a) * 255.0).round().clamp(0.0, 255.0) as u8);
            out.push((a * 255.0).round() as u8);
        } else {
            out.extend_from_slice(&[0, 0, 0, 0]);
        }
    }
    out
}

pub fn shell_quote(arg: &str) -> String {
    if !arg.is_empty()
        && arg
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"@%_+=:,./-".contains(&b))
    {
        return arg.to_string();
    }
    format!("'{}'", arg.replace('\'', "'\\''"))
}

pub fn open_url(url: &str) {
    let opener = if cfg!(target_os = "macos") { "open" } else { "xdg-open" };
    let _ = Command::new(opener)
        .arg(url)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
}

fn try_spawn_editor_cmd(spec: &str, path: &Path) -> bool {
    let mut parts = spec.split_whitespace();
    let Some(cmd) = parts.next() else {
        return false;
    };
    let mut command = Command::new(cmd);
    for arg in parts {
        command.arg(arg);
    }
    command
        .arg(path)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .is_ok()
}

pub fn open_file_in_editor(path: &Path, editor_override: &str) {
    if try_spawn_editor_cmd(editor_override, path) {
        return;
    }

    // Prefer VISUAL if it points to a graphical editor (supports args like `code --wait`).
    if let Ok(visual) = std::env::var("VISUAL")
        && try_spawn_editor_cmd(&visual, path)
    {
        return;
    }

    let opener = if cfg!(target_os = "macos") { "open" } else { "xdg-open" };
    let _ = Command::new(opener)
        .arg(path)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
}

pub fn send_background_notification(title: &str, body: &str) {
    let title = title.to_string();
    let body = body.to_string();
    std::thread::spawn(move || {
        let mut notif = notify_rust::Notification::new();
        notif.summary(&title).body(&body);
        #[cfg(not(target_os = "macos"))]
        notif
            .appname("FrostyTerm")
            .timeout(notify_rust::Timeout::Milliseconds(5000));
        let res = notif.show();
        #[cfg(target_os = "linux")]
        if res.is_err() {
            let _ = Command::new("notify-send")
                .args(["-a", "FrostyTerm", &title, &body])
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn();
        }
        #[cfg(not(target_os = "linux"))]
        let _ = res;
    });
}

#[derive(Debug, Clone)]
pub struct DefaultTerminalResult {
    pub success: bool,
    pub details: Vec<String>,
}

#[cfg(not(target_os = "linux"))]
pub fn set_as_default_terminal() -> DefaultTerminalResult {
    DefaultTerminalResult {
        success: false,
        details: vec![
            "Automatic default-terminal registration is Linux-only (GNOME/update-alternatives)."
                .to_string(),
            "On macOS, launch FrostyTerm directly or pin it to your Dock.".to_string(),
        ],
    }
}

/// Installs desktop entry, updates GNOME gsettings + Ctrl+Alt+T shortcut, and configures update-alternatives.
#[cfg(target_os = "linux")]
pub fn set_as_default_terminal() -> DefaultTerminalResult {
    let mut details = Vec::new();
    let mut ok = true;

    let exe_path = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("frostyterm"));
    let exe_str = exe_path.to_string_lossy().to_string();

    // 1) Write ~/.local/share/applications/frostyterm.desktop & remove legacy frostterm.desktop
    let home = std::env::var("HOME").unwrap_or_else(|_| ".".to_string());
    let apps_dir = PathBuf::from(&home).join(".local/share/applications");
    let desktop_path = apps_dir.join("frostyterm.desktop");
    let legacy_desktop = apps_dir.join("frostterm.desktop");
    if legacy_desktop.exists() {
        let _ = fs::remove_file(&legacy_desktop);
    }
    let exec_field = if exe_str.contains(' ') {
        format!("\"{exe_str}\"")
    } else {
        exe_str.clone()
    };
    let desktop_contents = format!(
        "[Desktop Entry]\n\
         Name=FrostyTerm\n\
         Comment=Lightweight GPU-accelerated frosted terminal\n\
         Exec={exec_field}\n\
         Terminal=false\n\
         Type=Application\n\
         Icon=frostyterm\n\
         Categories=System;TerminalEmulator;\n\
         StartupNotify=true\n\
         Keywords=shell;prompt;command;terminal;\n\
         X-TerminalArgExec=-e\n\
         X-TerminalArgDir=--working-directory=\n"
    );
    install_linux_icons(&home, &mut details);
    match fs::create_dir_all(&apps_dir).and_then(|_| fs::write(&desktop_path, desktop_contents)) {
        Ok(()) => {
            let _ = Command::new("update-desktop-database")
                .arg(&apps_dir)
                .status();
            details.push(format!("Installed desktop entry: {}", desktop_path.display()));
        }
        Err(e) => {
            ok = false;
            details.push(format!("Desktop entry error: {e}"));
        }
    }

    update_xdg_terminal_lists(&home);

    // 2) GNOME gsettings default terminal + Launch Terminal Ctrl+Alt+T keybinding
    let g1 = Command::new("gsettings")
        .args([
            "set",
            "org.gnome.desktop.default-applications.terminal",
            "exec",
            &exe_str,
        ])
        .status();
    let g2 = Command::new("gsettings")
        .args([
            "set",
            "org.gnome.desktop.default-applications.terminal",
            "exec-arg",
            "-e",
        ])
        .status();
    if matches!(g1, Ok(s) if s.success()) && matches!(g2, Ok(s) if s.success()) {
        details.push("Updated GNOME default terminal via gsettings.".to_string());
    } else {
        details.push("Note: gsettings default terminal schema not updated (non-GNOME or unavailable).".to_string());
    }

    if bind_gnome_launch_terminal_shortcut() {
        details.push("Bound Launch Terminal (Ctrl+Alt+T) in GNOME shortcut settings.".to_string());
    } else {
        details.push("Note: Could not set GNOME Launch Terminal Ctrl+Alt+T shortcut automatically.".to_string());
    }

    // 3) update-alternatives (requires root for /usr/bin/x-terminal-emulator -> use pkexec)
    let alt_cmd = format!(
        "update-alternatives --install /usr/bin/x-terminal-emulator x-terminal-emulator '{}' 60 && update-alternatives --set x-terminal-emulator '{}'",
        exe_str.replace('\'', "'\\''"),
        exe_str.replace('\'', "'\\''"),
    );
    match Command::new("pkexec").args(["sh", "-c", &alt_cmd]).status() {
        Ok(s) if s.success() => {
            details.push("Registered & selected in update-alternatives (x-terminal-emulator).".to_string());
        }
        Ok(_) => {
            details.push(format!(
                "update-alternatives skipped or cancelled. Run manually with sudo:\n  sudo update-alternatives --install /usr/bin/x-terminal-emulator x-terminal-emulator \"{exe_str}\" 60 && sudo update-alternatives --set x-terminal-emulator \"{exe_str}\""
            ));
        }
        Err(e) => {
            details.push(format!("pkexec unavailable ({e}); update-alternatives requires sudo."));
        }
    }

    DefaultTerminalResult {
        success: ok,
        details,
    }
}

#[cfg(target_os = "linux")]
fn update_xdg_terminal_lists(home: &str) {
    let config_dir = PathBuf::from(home).join(".config");
    let _ = fs::create_dir_all(&config_dir);
    let mut targets = vec![config_dir.join("xdg-terminals.list")];
    if let Ok(entries) = fs::read_dir(&config_dir) {
        for entry in entries.flatten() {
            let p = entry.path();
            if p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.ends_with("-xdg-terminals.list"))
            {
                targets.push(p);
            }
        }
    }
    for path in targets {
        let existing = fs::read_to_string(&path).unwrap_or_default();
        let mut lines: Vec<String> = vec!["frostyterm.desktop".to_string()];
        for l in existing.lines() {
            let t = l.trim();
            if !t.is_empty() && t != "frostyterm.desktop" && t != "frostterm.desktop" {
                lines.push(t.to_string());
            }
        }
        let mut out = lines.join("\n");
        out.push('\n');
        let _ = fs::write(path, out);
    }
}

#[cfg(target_os = "linux")]
fn bind_gnome_launch_terminal_shortcut() -> bool {
    let schema = "org.gnome.settings-daemon.plugins.media-keys";

    // Ensure built-in "Launch terminal" shortcut is bound to Ctrl+Alt+T (uses default-applications.terminal).
    let ok_term = Command::new("gsettings")
        .args(["set", schema, "terminal", "['<Control><Alt>t']"])
        .status()
        .is_ok_and(|s| s.success());

    // Remove any conflicting custom Ctrl+Alt+T keybinding created for legacy frostterm/frostyterm.
    if let Ok(out) = Command::new("gsettings")
        .args(["get", schema, "custom-keybindings"])
        .output()
        && out.status.success()
    {
        let existing = String::from_utf8_lossy(&out.stdout).trim().to_string();
        let legacy_paths = [
            "/org/gnome/settings-daemon/plugins/media-keys/custom-keybindings/frostterm/",
            "/org/gnome/settings-daemon/plugins/media-keys/custom-keybindings/frostyterm/",
        ];
        if legacy_paths.iter().any(|p| existing.contains(p)) {
            let inner = existing
                .trim_start_matches("@as")
                .trim()
                .trim_start_matches('[')
                .trim_end_matches(']');
            let kept: Vec<&str> = inner
                .split(',')
                .map(|s| s.trim())
                .filter(|s| {
                    !s.is_empty() && !legacy_paths.iter().any(|p| s.trim_matches('\'') == *p)
                })
                .collect();
            let updated = if kept.is_empty() {
                "[]".to_string()
            } else {
                format!("[{}]", kept.join(", "))
            };
            let _ = Command::new("gsettings")
                .args(["set", schema, "custom-keybindings", &updated])
                .status();
        }
    }

    ok_term
}

#[cfg(target_os = "linux")]
fn install_linux_icons(home: &str, details: &mut Vec<String>) {
    let Some((src_w, src_h, src_rgba)) = decode_embedded_logo_rgba() else {
        return;
    };
    let hicolor_dir = PathBuf::from(home).join(".local/share/icons/hicolor");
    let mut installed_any = false;
    for sz in [256u32, 512u32] {
        let dir = hicolor_dir.join(format!("{sz}x{sz}/apps"));
        let dst = dir.join("frostyterm.png");
        let rgba = resample_rgba_premultiplied(src_w, src_h, &src_rgba, sz, sz, false);
        if fs::create_dir_all(&dir).is_ok()
            && let Some(img) = image::RgbaImage::from_raw(sz, sz, rgba)
            && img.save(&dst).is_ok()
        {
            installed_any = true;
            details.push(format!("Installed icon: {}", dst.display()));
        }
    }
    if installed_any {
        let _ = Command::new("gtk-update-icon-cache")
            .args(["-f", "-t"])
            .arg(&hicolor_dir)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_logo_decodes_with_valid_alpha_channel() {
        let (w, h, rgba) = decode_embedded_logo_rgba().expect("embedded PNG should decode");
        assert!(w > 0 && h > 0);
        assert_eq!(rgba.len(), (w as usize) * (h as usize) * 4);
        assert!(rgba.chunks_exact(4).any(|px| px[3] == 0));
        assert!(rgba.chunks_exact(4).any(|px| px[3] > 200));
    }

    #[test]
    fn premultiplied_resampling_preserves_clean_edges_without_dark_halos() {
        // 4x4 synthetic sprite: right half solid bright ice-blue, left half transparent black
        let mut src = vec![0u8; 4 * 4 * 4];
        for y in 0..4 {
            for x in 2..4 {
                let idx = (y * 4 + x) * 4;
                src[idx] = 200;
                src[idx + 1] = 230;
                src[idx + 2] = 255;
                src[idx + 3] = 255;
            }
        }
        let premul = resample_rgba_premultiplied(4, 4, &src, 2, 2, true);
        for px in premul.chunks_exact(4) {
            assert!(px[0] <= px[3] && px[1] <= px[3] && px[2] <= px[3]);
        }

        // In straight alpha output at boundary, semi-transparent pixel retains bright chromaticity
        let straight = resample_rgba_premultiplied(4, 4, &src, 2, 2, false);
        let semi = straight
            .chunks_exact(4)
            .find(|px| px[3] > 20 && px[3] < 245);
        if let Some(px) = semi {
            assert!(px[2] >= 240, "expected bright un-darkened blue channel, got {px:?}");
            assert!(px[0] >= 180, "expected un-darkened red channel, got {px:?}");
        }
    }
}
