pub mod frosty_fetch;
pub mod keyring;
pub mod macos_glass;
pub mod sysinfo_snap;
pub mod x11_wayland;

#[cfg(target_os = "linux")]
use std::fs;
use std::path::Path;
#[cfg(target_os = "linux")]
use std::path::PathBuf;
use std::process::{Command, Stdio};

pub fn open_url(url: &str) {
    let opener = if cfg!(target_os = "macos") { "open" } else { "xdg-open" };
    let _ = Command::new(opener)
        .arg(url)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
}

pub fn open_file_in_editor(path: &Path, editor_override: &str) {
    let trimmed = editor_override.trim();
    if !trimmed.is_empty() {
        let mut parts = trimmed.split_whitespace();
        if let Some(cmd) = parts.next() {
            let mut command = Command::new(cmd);
            for arg in parts {
                command.arg(arg);
            }
            command
                .arg(path)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null());
            if command.spawn().is_ok() {
                return;
            }
        }
    }

    // Prefer VISUAL if it points to a graphical editor, otherwise xdg-open handles GUI default editor cleanly.
    if let Ok(visual) = std::env::var("VISUAL")
        && !visual.trim().is_empty()
        && Command::new(visual.trim())
            .arg(path)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .is_ok()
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
         Icon=utilities-terminal\n\
         Categories=System;TerminalEmulator;\n\
         StartupNotify=true\n\
         Keywords=shell;prompt;command;terminal;\n\
         X-TerminalArgExec=-e\n\
         X-TerminalArgDir=--working-directory=\n"
    );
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
