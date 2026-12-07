use crate::config::{CaretShape, Config, relative_luminance};
use crate::system::keyring;
use crate::system::x11_wayland::DisplayServer;
use crate::ui::{UiAction, UiPalette, UiState};
use egui::{Align2, Color32, RichText};
use zeroize::Zeroize;

#[derive(Debug, Clone, Default)]
pub struct SetupWizardState {
    pub step: usize,
    pub sudo_password_input: String,
    pub keyring_status_msg: Option<String>,
}

const ACCENT_SWATCHES: &[(&str, [u8; 3])] = &[
    ("Ice Blue", [108, 198, 255]),
    ("Cyber Cyan", [0, 232, 255]),
    ("Violet", [189, 147, 249]),
    ("Rose", [255, 122, 168]),
    ("Emerald", [62, 238, 152]),
    ("Amber", [250, 189, 47]),
    ("Coral", [255, 132, 104]),
];

pub fn draw(
    ctx: &egui::Context,
    cfg: &mut Config,
    state: &mut SetupWizardState,
    display_server: DisplayServer,
    available_fonts: &[String],
    default_term_feedback: &Option<Vec<String>>,
    actions: &mut Vec<UiAction>,
) {
    let pal = UiPalette::from_config(cfg);
    let accent = pal.accent;

    egui::Window::new("First-Time Setup")
        .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
        .fixed_size([560.0, 460.0])
        .collapsible(false)
        .resizable(false)
        .title_bar(false)
        .frame(UiState::frosted_frame(cfg))
        .show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new("Welcome to FrostyTerm")
                        .size(19.0)
                        .strong()
                        .color(accent),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button("Skip").clicked() {
                        cfg.setup_completed = true;
                        actions.push(UiAction::SaveConfig);
                        actions.push(UiAction::CloseModal);
                    }
                    ui.label(
                        RichText::new(format!("Step {} of 3", state.step + 1))
                            .size(12.0)
                            .color(pal.text_muted),
                    );
                });
            });
            ui.label(
                RichText::new("Changes preview live on the frosted glass window behind this card.")
                    .size(11.5)
                    .color(pal.text_muted),
            );
            ui.add_space(10.0);
            ui.separator();
            ui.add_space(8.0);

            let heading_col = pal.text_primary;
            let subtext_col = pal.text_muted;

            match state.step {
                0 => {
                    ui.label(
                        RichText::new("1. Look & Feel")
                            .size(15.5)
                            .strong()
                            .color(heading_col),
                    );
                    ui.add_space(6.0);

                    ui.label(RichText::new("Accent Color").color(subtext_col));
                    ui.horizontal_wrapped(|ui| {
                        for (name, rgb) in ACCENT_SWATCHES {
                            let c = Color32::from_rgb(rgb[0], rgb[1], rgb[2]);
                            let selected = cfg.accent_color == *rgb;
                            let btn = egui::Button::new(
                                RichText::new(if selected { "*" } else { " " })
                                    .color(if relative_luminance(*rgb) > 0.42 {
                                        Color32::BLACK
                                    } else {
                                        Color32::WHITE
                                    })
                                    .strong(),
                            )
                            .fill(c)
                            .min_size(egui::vec2(26.0, 24.0));
                            if ui.add(btn).on_hover_text(*name).clicked() {
                                cfg.accent_color = *rgb;
                                cfg.gradient_color = *rgb;
                            }
                        }
                        ui.color_edit_button_srgb(&mut cfg.accent_color);
                    });

                    ui.add_space(6.0);
                    let mut op_pct = (cfg.opacity * 100.0).round();
                    if ui
                        .add(egui::Slider::new(&mut op_pct, 20.0..=100.0).text("Frosted Opacity %"))
                        .changed()
                    {
                        cfg.opacity = op_pct / 100.0;
                    }
                    ui.checkbox(&mut cfg.glass_grain, "Enable frosted glass micro-grain shader");

                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("Font:").color(subtext_col));
                        egui::ComboBox::from_id_salt("wizard_font_pick")
                            .selected_text(&cfg.font_family)
                            .width(240.0)
                            .show_ui(ui, |ui| {
                                for f in available_fonts.iter().take(40) {
                                    if ui.selectable_value(&mut cfg.font_family, f.clone(), f).changed() {
                                        actions.push(UiAction::ConfigChangedNeedAtlasReset);
                                    }
                                }
                            });
                    });

                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("Caret Shape:").color(subtext_col));
                        for shape in [CaretShape::Bar, CaretShape::Block, CaretShape::Underline] {
                            ui.selectable_value(&mut cfg.caret_shape, shape, shape.label());
                        }
                    });
                }
                1 => {
                    ui.label(
                        RichText::new("2. System Integration")
                            .size(15.5)
                            .strong()
                            .color(heading_col),
                    );
                    ui.add_space(6.0);
                    if cfg!(target_os = "linux") {
                        ui.label(
                            RichText::new(
                                "Make FrostyTerm your default Linux terminal emulator and bind Ctrl+Alt+T to launch it instantly.",
                            )
                            .color(heading_col),
                        );
                        ui.add_space(6.0);
                        ui.label(
                            RichText::new(format!(
                                "Detected display server: {}{}",
                                display_server.label(),
                                if display_server.is_wayland() {
                                    " (Tip: GNOME 'Blur my Shell' extension enables compositor blur behind translucent windows)"
                                } else {
                                    " (Full global window positioning & compositor blur hints active)"
                                }
                            ))
                            .size(11.5)
                            .color(subtext_col),
                        );
                        ui.add_space(12.0);
                        if ui
                            .button(
                                RichText::new("Set as Default Terminal & Bind Ctrl+Alt+T")
                                    .color(accent)
                                    .strong(),
                            )
                            .clicked()
                        {
                            actions.push(UiAction::SetDefaultTerminal);
                        }
                        if let Some(lines) = default_term_feedback {
                            ui.add_space(8.0);
                            for line in lines {
                                ui.label(RichText::new(line).size(11.5).color(subtext_col));
                            }
                        }
                    } else {
                        ui.label(
                            RichText::new(
                                "FrostyTerm is configured for macOS Metal transparent compositing.",
                            )
                            .color(heading_col),
                        );
                        ui.add_space(6.0);
                        ui.label(
                            RichText::new(
                                "Shortcuts active: Cmd+C (Copy), Cmd+V (Paste), Cmd+T (New Tab), Cmd+W (Close), Cmd+Click (Open Link/File).",
                            )
                            .size(11.5)
                            .color(subtext_col),
                        );
                        ui.add_space(6.0);
                        ui.label(
                            RichText::new(
                                "Tip: Keep FrostyTerm.app in /Applications and pin it to your Dock for quick launch.",
                            )
                            .size(11.5)
                            .color(subtext_col),
                        );
                    }
                }
                _ => {
                    ui.label(
                        RichText::new("3. Credential Autofill (Optional)")
                            .size(15.5)
                            .strong()
                            .color(heading_col),
                    );
                    ui.add_space(6.0);
                    ui.checkbox(
                        &mut cfg.sudo_autofill_prompt,
                        "Show interactive prompt when sudo asks for a password",
                    );
                    ui.label(
                        RichText::new(
                            "Passwords are NEVER stored in plain text — they live exclusively inside your OS Keyring (GNOME Keyring / macOS Keychain).",
                        )
                        .size(11.5)
                        .color(subtext_col),
                    );
                    ui.add_space(10.0);

                    if !keyring::keyring_available() {
                        ui.label(
                            RichText::new("Warning: System keyring daemon was not detected.")
                                .color(pal.warning),
                        );
                    }

                    ui.horizontal(|ui| {
                        ui.label(RichText::new("sudo password:").color(heading_col));
                        ui.add(
                            egui::TextEdit::singleline(&mut state.sudo_password_input)
                                .password(true)
                                .hint_text("Optional")
                                .desired_width(210.0),
                        );
                        if ui.button("Save to Keyring").clicked() {
                            if state.sudo_password_input.is_empty() {
                                state.keyring_status_msg =
                                    Some("Enter a sudo password first.".to_string());
                            } else {
                                match keyring::set_sudo_password(&state.sudo_password_input) {
                                    Ok(()) => {
                                        state.sudo_password_input.zeroize();
                                        state.keyring_status_msg =
                                            Some("Saved securely to OS Keyring.".to_string());
                                        actions.push(UiAction::ShowToast(
                                            "sudo password saved to OS Keyring.".to_string(),
                                        ));
                                    }
                                    Err(e) => {
                                        state.keyring_status_msg =
                                            Some(format!("Keyring error: {e}"));
                                    }
                                }
                            }
                        }
                    });
                    if let Some(msg) = &state.keyring_status_msg {
                        ui.add_space(6.0);
                        ui.label(RichText::new(msg).size(12.0).color(accent));
                    }
                }
            }

            ui.with_layout(egui::Layout::bottom_up(egui::Align::LEFT), |ui| {
                ui.horizontal(|ui| {
                    if state.step > 0 && ui.button("< Back").clicked() {
                        state.step -= 1;
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if state.step < 2 {
                            if ui
                                .button(RichText::new("Next >").color(accent).strong())
                                .clicked()
                            {
                                state.step += 1;
                            }
                        } else if ui
                            .button(RichText::new("Finish Setup").color(accent).strong())
                            .clicked()
                        {
                            cfg.setup_completed = true;
                            actions.push(UiAction::SaveConfig);
                            actions.push(UiAction::CloseModal);
                            actions.push(UiAction::ShowToast(
                                "Setup complete! Type /help anytime.".to_string(),
                            ));
                        }
                    });
                });
            });
        });
}
