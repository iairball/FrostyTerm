pub mod keyring;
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

    // 1) Write ~/.local/share/applications/frostyterm.desktop
    let home = std::env::var("HOME").unwrap_or_else(|_| ".".to_string());
    let apps_dir = PathBuf::from(&home).join(".local/share/applications");
    let desktop_path = apps_dir.join("frostyterm.desktop");
    let desktop_contents = format!(
        "[Desktop Entry]\n\
         Name=FrostyTerm\n\
         Comment=Lightweight GPU-accelerated frosted terminal\n\
         Exec=\"{exe_str}\"\n\
         Terminal=false\n\
         Type=Application\n\
         Icon=utilities-terminal\n\
         Categories=System;TerminalEmulator;\n\
         StartupNotify=true\n\
         Keywords=shell;prompt;command;terminal;\n"
    );
    match fs::create_dir_all(&apps_dir).and_then(|_| fs::write(&desktop_path, desktop_contents)) {
        Ok(()) => details.push(format!("Installed desktop entry: {}", desktop_path.display())),
        Err(e) => {
            ok = false;
            details.push(format!("Desktop entry error: {e}"));
        }
    }

    // 2) GNOME gsettings default terminal + Ctrl+Alt+T keybinding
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

    // Configure Ctrl+Alt+T custom keybinding in GNOME media-keys
    if bind_gnome_ctrl_alt_t(&exe_str) {
        details.push("Bound Ctrl+Alt+T in GNOME shortcut settings.".to_string());
    } else {
        details.push("Note: Could not set GNOME Ctrl+Alt+T custom keybinding automatically.".to_string());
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
fn bind_gnome_ctrl_alt_t(exe_str: &str) -> bool {
    let schema = "org.gnome.settings-daemon.plugins.media-keys";
    let custom_path = "/org/gnome/settings-daemon/plugins/media-keys/custom-keybindings/frostyterm/";
    let custom_schema =
        format!("org.gnome.settings-daemon.plugins.media-keys.custom-keybinding:{custom_path}");

    let Ok(out) = Command::new("gsettings")
        .args(["get", schema, "custom-keybindings"])
        .output()
    else {
        return false;
    };
    if !out.status.success() {
        return false;
    }

    let existing = String::from_utf8_lossy(&out.stdout).trim().to_string();
    let new_list = if existing == "@as []" || existing == "[]" || existing.is_empty() {
        format!("['{custom_path}']")
    } else if existing.contains(custom_path) {
        existing
    } else if existing.ends_with(']') {
        let prefix = existing.trim_end_matches(']').trim();
        format!("{prefix}, '{custom_path}']")
    } else {
        format!("['{custom_path}']")
    };

    // Clear built-in terminal binding if set to <Control><Alt>t so custom shortcut wins cleanly.
    if let Ok(term_out) = Command::new("gsettings")
        .args(["get", schema, "terminal"])
        .output()
        && term_out.status.success()
    {
        let cur = String::from_utf8_lossy(&term_out.stdout);
        if cur.to_lowercase().contains("<control><alt>t")
            || cur.to_lowercase().contains("<primary><alt>t")
        {
            let _ = Command::new("gsettings")
                .args(["set", schema, "terminal", "[]"])
                .status();
        }
    }

    let ok_list = Command::new("gsettings")
        .args(["set", schema, "custom-keybindings", &new_list])
        .status()
        .is_ok_and(|s| s.success());
    let ok_name = Command::new("gsettings")
        .args(["set", &custom_schema, "name", "FrostyTerm"])
        .status()
        .is_ok_and(|s| s.success());
    let ok_cmd = Command::new("gsettings")
        .args(["set", &custom_schema, "command", exe_str])
        .status()
        .is_ok_and(|s| s.success());
    let ok_bind = Command::new("gsettings")
        .args(["set", &custom_schema, "binding", "<Control><Alt>t"])
        .status()
        .is_ok_and(|s| s.success());

    ok_list && ok_name && ok_cmd && ok_bind
}
