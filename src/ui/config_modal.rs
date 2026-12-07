use crate::config::{CaretShape, Config, TabBarMode, ThemePreset};
use crate::system::keyring;
use crate::system::x11_wayland::DisplayServer;
use crate::ui::overlays::expand_tilde;
use crate::ui::setup_wizard::SetupWizardState;
use crate::ui::{ActiveModal, UiAction, UiPalette, UiState};
use egui::{Align2, Color32, Key, RichText};
use std::path::PathBuf;
use std::process::Command;
use zeroize::Zeroize;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConfigTab {
    Appearance,
    Geometry,
    FontAndCaret,
    QualityOfLife,
    ImportExport,
}

#[derive(Debug, Clone)]
pub struct ConfigModalState {
    pub active_tab: ConfigTab,
    pub toml_path: String,
    pub sudo_pw_draft: String,
    pub status_msg: Option<String>,
}

impl Default for ConfigModalState {
    fn default() -> Self {
        let home = std::env::var("HOME").unwrap_or_else(|_| ".".to_string());
        Self {
            active_tab: ConfigTab::Appearance,
            toml_path: format!("{home}/Downloads/frostyterm-config.toml"),
            sudo_pw_draft: String::new(),
            status_msg: None,
        }
    }
}

pub fn draw(
    ctx: &egui::Context,
    cfg: &mut Config,
    state: &mut ConfigModalState,
    display_server: DisplayServer,
    available_fonts: &[String],
    default_term_feedback: &Option<Vec<String>>,
    actions: &mut Vec<UiAction>,
) {
    if ctx.input(|i| i.key_pressed(Key::Escape)) {
        actions.push(UiAction::SaveConfig);
        actions.push(UiAction::CloseModal);
        return;
    }

    let pal = UiPalette::from_config(cfg);
    let accent = pal.accent;

    egui::Window::new("FrostyTerm Settings")
        .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
        .fixed_size([690.0, 520.0])
        .collapsible(false)
        .resizable(false)
        .title_bar(false)
        .frame(UiState::frosted_frame(cfg))
        .show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new("FrostyTerm Configuration")
                        .size(17.5)
                        .strong()
                        .color(accent),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui
                        .button(RichText::new("Save & Close [Esc]").color(accent).strong())
                        .clicked()
                    {
                        actions.push(UiAction::SaveConfig);
                        actions.push(UiAction::CloseModal);
                    }
                });
            });
            ui.add_space(6.0);

            ui.horizontal(|ui| {
                for (tab, label) in [
                    (ConfigTab::Appearance, "Themes & Glass"),
                    (ConfigTab::Geometry, "Geometry & Shader"),
                    (ConfigTab::FontAndCaret, "Fonts & Caret"),
                    (ConfigTab::QualityOfLife, "QOL & Keyring"),
                    (ConfigTab::ImportExport, "TOML & System"),
                ] {
                    ui.selectable_value(&mut state.active_tab, tab, label);
                }
            });
            ui.separator();
            ui.add_space(6.0);

            let mut changed = false;
            let mut need_atlas_reset = false;
            let mut need_x11_blur_refresh = false;
            let mut open_wizard = false;

            egui::ScrollArea::vertical().max_height(395.0).show(ui, |ui| {
                match state.active_tab {
                    ConfigTab::Appearance => {
                        ui.label(RichText::new("Color Themes").strong());
                        ui.horizontal_wrapped(|ui| {
                            for preset in ThemePreset::all() {
                                let selected = cfg.theme_name == preset.name;
                                let c = Color32::from_rgb(
                                    preset.accent[0],
                                    preset.accent[1],
                                    preset.accent[2],
                                );
                                let text = RichText::new(preset.name).color(if selected {
                                    if pal.is_light { pal.accent } else { c }
                                } else {
                                    pal.text_primary
                                });
                                if ui.selectable_label(selected, text).clicked() {
                                    cfg.apply_theme(&preset);
                                    changed = true;
                                }
                            }
                        });

                        ui.add_space(10.0);
                        ui.label(RichText::new("Custom Colors").strong());
                        ui.horizontal(|ui| {
                            ui.label("Accent Color:");
                            if ui.color_edit_button_srgb(&mut cfg.accent_color).changed() {
                                changed = true;
                            }
                            ui.add_space(12.0);
                            ui.label("Gradient Color:");
                            if ui.color_edit_button_srgb(&mut cfg.gradient_color).changed() {
                                changed = true;
                            }
                            ui.add_space(12.0);
                            ui.label("Glass Base:");
                            if ui.color_edit_button_srgb(&mut cfg.bg_color).changed() {
                                changed = true;
                            }
                            ui.add_space(12.0);
                            ui.label("Text:");
                            if ui.color_edit_button_srgb(&mut cfg.fg_color).changed() {
                                changed = true;
                            }
                        });

                        ui.add_space(10.0);
                        ui.label(RichText::new("Frosted Glass & Grain").strong());
                        let mut op_pct = (cfg.opacity * 100.0).round();
                        if ui
                            .add(
                                egui::Slider::new(&mut op_pct, 15.0..=100.0)
                                    .text("Window Opacity (%)"),
                            )
                            .changed()
                        {
                            cfg.opacity = op_pct / 100.0;
                            changed = true;
                        }
                        if ui
                            .checkbox(&mut cfg.glass_grain, "Enable frosted glass noise/grain shader")
                            .changed()
                        {
                            changed = true;
                        }
                        if cfg.glass_grain
                            && ui
                                .add(
                                    egui::Slider::new(&mut cfg.grain_intensity, 0.0..=0.25)
                                        .text("Glass Grain Intensity"),
                                )
                                .changed()
                        {
                            changed = true;
                        }
                        if cfg!(target_os = "linux") {
                            if ui
                                .checkbox(
                                    &mut cfg.x11_compositor_blur,
                                    "Request X11 behind-window compositor blur",
                                )
                                .changed()
                            {
                                changed = true;
                                need_x11_blur_refresh = true;
                            }
                            if display_server.is_wayland() {
                                ui.label(
                                    RichText::new(
                                        "Wayland note: GNOME 'Blur my Shell' controls behind-window blur on Wayland.",
                                    )
                                    .size(11.0)
                                    .color(pal.text_muted),
                                );
                            }
                        } else {
                            ui.label(
                                RichText::new(
                                    "macOS uses native Metal transparent compositing behind borderless windows.",
                                )
                                .size(11.0)
                                .color(pal.text_muted),
                            );
                        }
                        ui.add_space(10.0);
                        if ui.button("Reset Themes & Glass to Default").clicked() {
                            let d = Config::default();
                            cfg.theme_name = d.theme_name;
                            cfg.accent_color = d.accent_color;
                            cfg.bg_color = d.bg_color;
                            cfg.gradient_color = d.gradient_color;
                            cfg.fg_color = d.fg_color;
                            cfg.palette = d.palette;
                            cfg.opacity = d.opacity;
                            cfg.glass_grain = d.glass_grain;
                            cfg.grain_intensity = d.grain_intensity;
                            cfg.x11_compositor_blur = d.x11_compositor_blur;
                            changed = true;
                            need_x11_blur_refresh = true;
                            state.status_msg =
                                Some("Themes & Glass reset to defaults.".to_string());
                        }
                    }

                    ConfigTab::Geometry => {
                        ui.label(RichText::new("Window Geometry").strong());
                        if ui
                            .add(
                                egui::Slider::new(&mut cfg.border_radius, 0.0..=48.0)
                                    .text("Border Radius (px)"),
                            )
                            .changed()
                        {
                            changed = true;
                        }
                        if ui
                            .add(
                                egui::Slider::new(&mut cfg.inner_padding, 4.0..=48.0)
                                    .text("Inner Text Padding (px)"),
                            )
                            .changed()
                        {
                            changed = true;
                        }

                        ui.add_space(10.0);
                        ui.label(RichText::new("Inset Accent Outline").strong());
                        if ui
                            .add(
                                egui::Slider::new(&mut cfg.inset_outline_thickness, 0.0..=6.0)
                                    .text("Inset Outline Thickness (px)"),
                            )
                            .changed()
                        {
                            changed = true;
                        }
                        if ui
                            .add(
                                egui::Slider::new(&mut cfg.inset_outline_offset, 0.0..=12.0)
                                    .text("Inset Outline Offset (px)"),
                            )
                            .changed()
                        {
                            changed = true;
                        }
                        if ui
                            .add(
                                egui::Slider::new(&mut cfg.inset_outline_alpha, 0.0..=1.0)
                                    .text("Inset Outline Opacity"),
                            )
                            .changed()
                        {
                            changed = true;
                        }

                        ui.add_space(10.0);
                        ui.label(RichText::new("Frosted Accent Gradient").strong());
                        if ui
                            .add(
                                egui::Slider::new(&mut cfg.gradient_angle, 0.0..=360.0)
                                    .text("Gradient Angle (°)"),
                            )
                            .changed()
                        {
                            changed = true;
                        }
                        let mut grad_pct = (cfg.gradient_intensity * 100.0).round();
                        if ui
                            .add(
                                egui::Slider::new(&mut grad_pct, 0.0..=100.0)
                                    .text("Gradient Intensity (%)"),
                            )
                            .changed()
                        {
                            cfg.gradient_intensity = grad_pct / 100.0;
                            changed = true;
                        }

                        ui.add_space(10.0);
                        ui.label(RichText::new("When Snapped / Tiled / Maximized").strong());
                        if ui
                            .checkbox(
                                &mut cfg.sharp_corners_when_snapped,
                                "Remove border radius (sharp 90° corners)",
                            )
                            .changed()
                        {
                            changed = true;
                        }
                        if ui
                            .checkbox(
                                &mut cfg.opaque_when_snapped,
                                "Make window completely opaque",
                            )
                            .changed()
                        {
                            changed = true;
                            need_x11_blur_refresh = true;
                        }

                        ui.add_space(10.0);
                        if ui.button("Reset Geometry & Shader to Default").clicked() {
                            let d = Config::default();
                            cfg.border_radius = d.border_radius;
                            cfg.sharp_corners_when_snapped = d.sharp_corners_when_snapped;
                            cfg.opaque_when_snapped = d.opaque_when_snapped;
                            cfg.inner_padding = d.inner_padding;
                            cfg.inset_outline_thickness = d.inset_outline_thickness;
                            cfg.inset_outline_offset = d.inset_outline_offset;
                            cfg.inset_outline_alpha = d.inset_outline_alpha;
                            cfg.gradient_angle = d.gradient_angle;
                            cfg.gradient_intensity = d.gradient_intensity;
                            changed = true;
                            need_x11_blur_refresh = true;
                            state.status_msg =
                                Some("Geometry & Shader reset to defaults.".to_string());
                        }
                    }

                    ConfigTab::FontAndCaret => {
                        ui.label(RichText::new("Typography").strong());
                        ui.horizontal(|ui| {
                            ui.label("Font Family:");
                            egui::ComboBox::from_id_salt("cfg_font_combo")
                                .selected_text(&cfg.font_family)
                                .width(270.0)
                                .show_ui(ui, |ui| {
                                    for f in available_fonts {
                                        if ui
                                            .selectable_value(&mut cfg.font_family, f.clone(), f)
                                            .changed()
                                        {
                                            changed = true;
                                            need_atlas_reset = true;
                                        }
                                    }
                                });
                        });
                        if ui
                            .add(egui::Slider::new(&mut cfg.font_size, 9.0..=28.0).text("Font Size (pt)"))
                            .changed()
                        {
                            changed = true;
                            need_atlas_reset = true;
                        }
                        if ui
                            .add(
                                egui::Slider::new(&mut cfg.line_height, 1.0..=1.8)
                                    .text("Line Height Multiplier"),
                            )
                            .changed()
                        {
                            changed = true;
                            need_atlas_reset = true;
                        }
                        if ui
                            .checkbox(&mut cfg.ligatures, "Enable OpenType programming ligatures (->, =>, ===)")
                            .changed()
                        {
                            changed = true;
                        }
                        if ui
                            .checkbox(&mut cfg.nerd_font_fallback, "Enable Nerd Font & icon fallback")
                            .changed()
                        {
                            changed = true;
                            need_atlas_reset = true;
                        }

                        ui.add_space(10.0);
                        ui.label(RichText::new("Caret").strong());
                        ui.horizontal(|ui| {
                            ui.label("Shape:");
                            for shape in [CaretShape::Bar, CaretShape::Block, CaretShape::Underline] {
                                if ui
                                    .selectable_value(&mut cfg.caret_shape, shape, shape.label())
                                    .changed()
                                {
                                    changed = true;
                                }
                            }
                        });
                        if ui
                            .checkbox(&mut cfg.smooth_caret, "Smooth animated caret interpolation")
                            .changed()
                        {
                            changed = true;
                        }
                        if cfg.smooth_caret
                            && ui
                                .add(
                                    egui::Slider::new(&mut cfg.caret_speed, 6.0..=45.0)
                                        .text("Caret Glide Speed"),
                                )
                                .changed()
                        {
                            changed = true;
                        }
                        if ui.checkbox(&mut cfg.caret_blink, "Caret blink").changed() {
                            changed = true;
                        }
                        ui.add_space(10.0);
                        if ui.button("Reset Fonts & Caret to Default").clicked() {
                            let d = Config::default();
                            cfg.font_family = d.font_family;
                            cfg.font_size = d.font_size;
                            cfg.line_height = d.line_height;
                            cfg.ligatures = d.ligatures;
                            cfg.nerd_font_fallback = d.nerd_font_fallback;
                            cfg.caret_shape = d.caret_shape;
                            cfg.smooth_caret = d.smooth_caret;
                            cfg.caret_speed = d.caret_speed;
                            cfg.caret_blink = d.caret_blink;
                            changed = true;
                            need_atlas_reset = true;
                            state.status_msg =
                                Some("Fonts & Caret reset to defaults.".to_string());
                        }
                    }

                    ConfigTab::QualityOfLife => {
                        ui.label(RichText::new("Clipboard & Shortcuts").strong());
                        if ui
                            .checkbox(&mut cfg.auto_copy_on_select, "Auto-copy text on highlight")
                            .changed()
                        {
                            changed = true;
                        }
                        if ui
                            .checkbox(
                                &mut cfg.smart_ctrl_c,
                                "Smart Ctrl+C (copy if selected, SIGINT otherwise)",
                            )
                            .changed()
                        {
                            changed = true;
                        }

                        ui.add_space(8.0);
                        ui.label(RichText::new("Notifications, Timer & Session").strong());
                        if ui
                            .checkbox(
                                &mut cfg.notify_background_commands,
                                "Desktop notification when background command takes > 5s",
                            )
                            .changed()
                        {
                            changed = true;
                        }
                        if ui
                            .checkbox(
                                &mut cfg.show_command_timer,
                                "Show command execution duration timer in top bar (off by default)",
                            )
                            .changed()
                        {
                            changed = true;
                        }
                        if ui
                            .checkbox(
                                &mut cfg.restore_session,
                                "Restore open tabs, splits & working directories on startup",
                            )
                            .changed()
                        {
                            changed = true;
                        }

                        ui.horizontal(|ui| {
                            ui.label("Tab Bar:");
                            for mode in [TabBarMode::Auto, TabBarMode::Always] {
                                if ui
                                    .selectable_value(&mut cfg.tab_bar_mode, mode, mode.label())
                                    .changed()
                                {
                                    changed = true;
                                }
                            }
                        });

                        ui.horizontal(|ui| {
                            ui.label("Ctrl+Click Editor:");
                            if ui
                                .add(
                                    egui::TextEdit::singleline(&mut cfg.editor_command)
                                        .hint_text("System default (xdg-open / $VISUAL)")
                                        .desired_width(260.0),
                                )
                                .changed()
                            {
                                changed = true;
                            }
                        });

                        ui.add_space(10.0);
                        ui.label(RichText::new("Interactive Keyring Autofill").strong());
                        if ui
                            .checkbox(
                                &mut cfg.sudo_autofill_prompt,
                                "Prompt near cursor on sudo password request",
                            )
                            .changed()
                        {
                            changed = true;
                        }
                        if ui
                            .checkbox(
                                &mut cfg.ssh_autofill_prompt,
                                "Prompt near cursor on saved SSH password request",
                            )
                            .changed()
                        {
                            changed = true;
                        }
                        ui.horizontal(|ui| {
                            ui.label("sudo keyring password:");
                            ui.add(
                                egui::TextEdit::singleline(&mut state.sudo_pw_draft)
                                    .password(true)
                                    .hint_text("Enter new sudo password")
                                    .desired_width(180.0),
                            );
                            if ui.button("Save").clicked() {
                                if state.sudo_pw_draft.is_empty() {
                                    state.status_msg =
                                        Some("Enter a sudo password first.".to_string());
                                } else {
                                    match keyring::set_sudo_password(&state.sudo_pw_draft) {
                                        Ok(()) => {
                                            state.sudo_pw_draft.zeroize();
                                            state.status_msg =
                                                Some("sudo password saved to OS Keyring.".to_string());
                                        }
                                        Err(e) => {
                                            state.status_msg = Some(format!("Keyring error: {e}"));
                                        }
                                    }
                                }
                            }
                            if ui.button("Clear Saved").clicked() {
                                match keyring::delete_sudo_password() {
                                    Ok(()) => {
                                        state.status_msg =
                                            Some("Cleared sudo password from keyring.".to_string());
                                    }
                                    Err(e) => {
                                        state.status_msg = Some(format!("Keyring error: {e}"));
                                    }
                                }
                            }
                        });
                        ui.add_space(10.0);
                        if ui.button("Reset QOL & Keyring Toggles to Default").clicked() {
                            let d = Config::default();
                            cfg.auto_copy_on_select = d.auto_copy_on_select;
                            cfg.smart_ctrl_c = d.smart_ctrl_c;
                            cfg.notify_background_commands = d.notify_background_commands;
                            cfg.notify_threshold_secs = d.notify_threshold_secs;
                            cfg.show_command_timer = d.show_command_timer;
                            cfg.restore_session = d.restore_session;
                            cfg.tab_bar_mode = d.tab_bar_mode;
                            cfg.editor_command = d.editor_command;
                            cfg.sudo_autofill_prompt = d.sudo_autofill_prompt;
                            cfg.ssh_autofill_prompt = d.ssh_autofill_prompt;
                            changed = true;
                            state.status_msg =
                                Some("QOL & Keyring toggles reset to defaults.".to_string());
                        }
                    }

                    ConfigTab::ImportExport => {
                        ui.label(RichText::new("One-Click .toml Config Import / Export").strong());
                        ui.label(
                            RichText::new(format!(
                                "Active config file: {}",
                                Config::default_config_path().display()
                            ))
                            .size(11.5)
                            .color(pal.text_muted),
                        );
                        ui.add_space(6.0);
                        ui.horizontal(|ui| {
                            ui.add(
                                egui::TextEdit::singleline(&mut state.toml_path)
                                    .desired_width(420.0),
                            );
                            if ui.button("Browse...").clicked() {
                                if let Some(picked) = try_native_file_dialog(&state.toml_path) {
                                    state.toml_path = picked;
                                } else {
                                    state.status_msg = Some(
                                        "File dialog unavailable; type or paste the .toml path directly."
                                            .to_string(),
                                    );
                                }
                            }
                        });
                        ui.add_space(6.0);
                        ui.horizontal(|ui| {
                            if ui.button("Export .toml").clicked() {
                                let p = PathBuf::from(expand_tilde(&state.toml_path));
                                actions.push(UiAction::ExportToml(p));
                            }
                            if ui.button("Import .toml").clicked() {
                                let p = PathBuf::from(expand_tilde(&state.toml_path));
                                actions.push(UiAction::ImportToml(p));
                            }
                            if ui.button("Reset All to Defaults").clicked() {
                                *cfg = Config::default();
                                cfg.setup_completed = true;
                                changed = true;
                                need_atlas_reset = true;
                                need_x11_blur_refresh = true;
                                state.status_msg =
                                    Some("All settings reset to defaults.".to_string());
                            }
                        });

                        ui.add_space(14.0);
                        if cfg!(target_os = "linux") {
                            ui.label(RichText::new("Linux Desktop Integration").strong());
                            ui.horizontal(|ui| {
                                if ui
                                    .button(
                                        RichText::new("Set as Default Terminal (update-alternatives + gsettings + Ctrl+Alt+T)")
                                            .color(accent)
                                            .strong(),
                                    )
                                    .clicked()
                                {
                                    actions.push(UiAction::SetDefaultTerminal);
                                }
                            });
                            if let Some(lines) = default_term_feedback {
                                ui.add_space(6.0);
                                for l in lines {
                                    ui.label(RichText::new(l).size(11.5));
                                }
                            }
                        } else {
                            ui.label(RichText::new("macOS System Integration").strong());
                            ui.label(
                                RichText::new(
                                    "Launch FrostyTerm.app from /Applications or Spotlight, and pin it to your Dock.",
                                )
                                .size(11.5)
                                .color(pal.text_muted),
                            );
                        }

                        ui.add_space(12.0);
                        if ui.button("Re-open First-Time Setup Wizard").clicked() {
                            open_wizard = true;
                        }

                        ui.add_space(12.0);
                        ui.separator();
                        ui.add_space(4.0);
                        ui.label(
                            RichText::new(format!(
                                "Version {} (by Ayaan Rana)",
                                crate::config::display_version()
                            ))
                            .size(11.5)
                            .color(pal.text_muted),
                        );
                    }
                }
            });

            if let Some(msg) = &state.status_msg {
                ui.add_space(4.0);
                ui.label(RichText::new(msg).size(12.0).color(accent));
            }

            if changed {
                actions.push(UiAction::SaveConfig);
            }
            if need_atlas_reset {
                actions.push(UiAction::ConfigChangedNeedAtlasReset);
            }
            if need_x11_blur_refresh {
                actions.push(UiAction::ApplyX11BlurSetting);
            }
            if open_wizard {
                actions.push(UiAction::CloseModal);
                actions.push(UiAction::RunSlashCommand(
                    crate::commands::ParsedSlashCommand::Setup,
                ));
            }
        });
    let _ = ActiveModal::SetupWizard(SetupWizardState::default());
}

fn try_native_file_dialog(default_path: &str) -> Option<String> {
    #[cfg(target_os = "macos")]
    {
        let _ = default_path;
        let out = Command::new("osascript")
            .args([
                "-e",
                r#"POSIX path of (choose file of type {"toml"} with prompt "Select FrostyTerm TOML Config")"#,
            ])
            .output()
            .ok()?;
        if out.status.success() {
            let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
            if !s.is_empty() {
                return Some(s);
            }
        }
        return None;
    }

    #[cfg(not(target_os = "macos"))]
    {
        let out = Command::new("zenity")
            .args([
                "--file-selection",
                "--title=Select FrostyTerm TOML Config",
                &format!("--filename={default_path}"),
                "--file-filter=TOML files (*.toml)|*.toml",
            ])
            .output()
            .ok()?;
        if out.status.success() {
            let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
            if !s.is_empty() {
                return Some(s);
            }
        }
        None
    }
}
