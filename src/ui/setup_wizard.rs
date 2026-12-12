use crate::config::{CaretShape, Config, relative_luminance};
use crate::system::keyring;
use crate::system::x11_wayland::DisplayServer;
use crate::ui::{
    ActionTone, BadgeTone, UiAction, UiPalette, UiState, modal_footer, modal_header_with_right,
    modal_shell, pill_button, pill_tab, section_card, status_pill, styled_text_input,
    toolbar_card,
};
use egui::{Color32, CornerRadius, Margin, RichText, Stroke};
use zeroize::Zeroize;

#[derive(Debug, Clone, Default)]
pub struct SetupWizardState {
    pub step: usize,
    pub sudo_password_input: String,
    pub keyring_status_msg: Option<String>,
}

impl Drop for SetupWizardState {
    fn drop(&mut self) {
        self.sudo_password_input.zeroize();
    }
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
    let pal = &UiPalette::from_config(cfg);
    modal_shell(
        ctx,
        UiState::frosted_frame(cfg),
        "First-Time Setup",
        [610.0, 504.0],
        |ui| {
        let closed = modal_header_with_right(ui, pal, "SETUP", "Welcome to FrostyTerm", |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                for idx in 0..3 {
                    let active = state.step == idx;
                    let fill = if active {
                        pal.selection_bg
                    } else {
                        pal.pill_bg
                    };
                    let stroke = if active {
                        Stroke::new(1.0, pal.border)
                    } else {
                        Stroke::new(1.0, pal.subtle_border)
                    };
                    let col = if active { pal.accent } else { pal.text_muted };
                    let resp = egui::Frame::NONE
                        .fill(fill)
                        .stroke(stroke)
                        .corner_radius(CornerRadius::same(8))
                        .inner_margin(Margin::symmetric(8, 3))
                        .show(ui, |ui| {
                            ui.label(
                                RichText::new(format!("{} / 3", idx + 1))
                                    .monospace()
                                    .size(11.0)
                                    .strong()
                                    .color(col),
                            );
                        })
                        .response;
                    if resp.interact(egui::Sense::click()).clicked() {
                        state.step = idx;
                    }
                }
            });
        });
        if closed {
            cfg.setup_completed = true;
            actions.push(UiAction::SaveConfig);
            actions.push(UiAction::CloseModal);
        }

        toolbar_card(ui, pal, |ui| {
            ui.label(
                RichText::new("Changes preview live on the frosted glass window behind this dialog.")
                    .size(11.5)
                    .color(pal.text_muted),
            );
        });
        ui.add_space(8.0);

        match state.step {
            0 => draw_step_appearance(ui, cfg, pal, available_fonts, actions),
            1 => draw_step_system(ui, pal, display_server, default_term_feedback, actions),
            _ => draw_step_keyring(ui, cfg, pal, state, actions),
        }

        ui.with_layout(egui::Layout::bottom_up(egui::Align::LEFT), |ui| {
            modal_footer(
                ui,
                pal,
                Some("Run /setup anytime to revisit"),
                state.keyring_status_msg.as_deref(),
                |ui| {
                    if state.step < 2 {
                        if pill_button(ui, "Next >", ActionTone::Primary, pal).clicked() {
                            state.step += 1;
                        }
                    } else if pill_button(ui, "Finish Setup", ActionTone::Primary, pal).clicked() {
                        cfg.setup_completed = true;
                        actions.push(UiAction::SaveConfig);
                        actions.push(UiAction::CloseModal);
                        actions.push(UiAction::ShowToast(
                            "Setup complete! Type /help anytime.".to_string(),
                        ));
                    }
                    if pill_button(ui, "Skip", ActionTone::Neutral, pal).clicked() {
                        cfg.setup_completed = true;
                        actions.push(UiAction::SaveConfig);
                        actions.push(UiAction::CloseModal);
                    }
                    if state.step > 0
                        && pill_button(ui, "< Back", ActionTone::AccentOutline, pal).clicked()
                    {
                        state.step -= 1;
                    }
                },
            );
        });
    });
}

fn draw_step_appearance(
    ui: &mut egui::Ui,
    cfg: &mut Config,
    pal: &UiPalette,
    available_fonts: &[String],
    actions: &mut Vec<UiAction>,
) {
    section_card(
        ui,
        pal,
        "1. Look & Feel",
        Some("Pick an accent palette, frosted density, monospace font, and caret shape."),
        |ui| {
            ui.label(RichText::new("Accent Color").size(12.0).color(pal.text_muted));
            ui.horizontal_wrapped(|ui| {
                for (name, rgb) in ACCENT_SWATCHES {
                    let c = Color32::from_rgb(rgb[0], rgb[1], rgb[2]);
                    let selected = cfg.accent_color == *rgb;
                    let btn = egui::Button::new(
                        RichText::new(if selected { "✓" } else { " " })
                            .color(if relative_luminance(*rgb) > 0.42 {
                                Color32::BLACK
                            } else {
                                Color32::WHITE
                            })
                            .strong(),
                    )
                    .fill(c)
                    .stroke(if selected {
                        Stroke::new(1.5, pal.text_primary)
                    } else {
                        Stroke::new(1.0, pal.subtle_border)
                    })
                    .corner_radius(CornerRadius::same(7))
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
            ui.checkbox(&mut cfg.glass_grain, "Enable frosted glass grain");

            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.label(RichText::new("Font").size(12.0).color(pal.text_muted));
                egui::ComboBox::from_id_salt("wizard_font_pick")
                    .selected_text(&cfg.font_family)
                    .width(260.0)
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
                ui.label(RichText::new("Caret Shape").size(12.0).color(pal.text_muted));
                for shape in [CaretShape::Bar, CaretShape::Block, CaretShape::Underline] {
                    if pill_tab(ui, pal, cfg.caret_shape == shape, shape.label()).clicked() {
                        cfg.caret_shape = shape;
                    }
                }
            });
        },
    );
}

fn draw_step_system(
    ui: &mut egui::Ui,
    pal: &UiPalette,
    display_server: DisplayServer,
    default_term_feedback: &Option<Vec<String>>,
    actions: &mut Vec<UiAction>,
) {
    section_card(
        ui,
        pal,
        "2. System Integration",
        Some(if cfg!(target_os = "linux") {
            "Register FrostyTerm as your default Linux terminal and bind Ctrl+Alt+T."
        } else {
            "Configure macOS transparency and standard Apple keyboard shortcuts."
        }),
        |ui| {
            if cfg!(target_os = "linux") {
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new("Display Server:")
                            .size(12.0)
                            .color(pal.text_muted),
                    );
                    status_pill(ui, pal, display_server.label(), BadgeTone::Accent);
                });
                ui.add_space(4.0);
                ui.label(
                    RichText::new(if display_server.is_wayland() {
                        "Wayland limits where apps can place windows. For background blur on GNOME, use the 'Blur my Shell' extension."
                    } else {
                        "X11 supports full window positioning and background blur."
                    })
                    .size(11.5)
                    .color(pal.text_muted),
                );
                ui.add_space(10.0);
                if pill_button(
                    ui,
                    "Set as Default Terminal & Bind Ctrl+Alt+T",
                    ActionTone::AccentOutline,
                    pal,
                )
                .clicked()
                {
                    actions.push(UiAction::SetDefaultTerminal);
                }
                if let Some(lines) = default_term_feedback {
                    ui.add_space(8.0);
                    for line in lines {
                        ui.label(RichText::new(line).size(11.5).color(pal.text_muted));
                    }
                }
            } else {
                ui.label(
                    RichText::new("FrostyTerm is ready for macOS translucent glass.")
                        .color(pal.text_primary),
                );
                ui.add_space(6.0);
                ui.label(
                    RichText::new(
                        "Active shortcuts: Cmd+C (Copy), Cmd+V (Paste), Cmd+T (New Tab), Cmd+W (Close), Cmd+Click (Open Link/File).",
                    )
                    .size(11.5)
                    .color(pal.text_muted),
                );
                ui.add_space(6.0);
                ui.label(
                    RichText::new(
                        "Tip: Enable Native macOS Liquid Glass (macOS 26+) anytime inside /config -> Themes & Glass.",
                    )
                    .size(11.5)
                    .color(pal.text_muted),
                );
            }
        },
    );
}

fn draw_step_keyring(
    ui: &mut egui::Ui,
    cfg: &mut Config,
    pal: &UiPalette,
    state: &mut SetupWizardState,
    actions: &mut Vec<UiAction>,
) {
    section_card(
        ui,
        pal,
        "3. Credential Autofill (Optional)",
        Some(
            "Passwords are never stored in plain text — they live exclusively inside your OS Keyring (GNOME Keyring / macOS Keychain).",
        ),
        |ui| {
            ui.checkbox(
                &mut cfg.sudo_autofill_prompt,
                "Show interactive prompt when sudo asks for a password",
            );
            ui.add_space(8.0);

            if !keyring::keyring_available() {
                status_pill(
                    ui,
                    pal,
                    "System keyring daemon not detected",
                    BadgeTone::Warning,
                );
                ui.add_space(8.0);
            }

            ui.horizontal(|ui| {
                ui.label(RichText::new("sudo password").size(12.0).color(pal.text_muted));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if pill_button(ui, "Save to Keyring", ActionTone::AccentOutline, pal).clicked()
                    {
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
                                    state.keyring_status_msg = Some(format!("Keyring error: {e}"));
                                }
                            }
                        }
                    }
                    styled_text_input(
                        ui,
                        pal,
                        egui::Id::unique("wizard_sudo_pw"),
                        &mut state.sudo_password_input,
                        "Optional",
                        f32::INFINITY,
                        false,
                        true,
                    );
                });
            });
        },
    );
}
