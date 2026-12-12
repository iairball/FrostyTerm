use crate::config::{CaretShape, Config, TabBarMode, ThemePreset};
use crate::system::keyring;
use crate::system::x11_wayland::DisplayServer;
use crate::ui::overlays::expand_tilde;
use crate::ui::setup_wizard::SetupWizardState;
use crate::ui::{
    ActionTone, ActiveModal, BadgeTone, UiAction, UiPalette, UiState,
    is_macos_exclusive_available, is_x11_exclusive_available, keycap_button,
    measure_pill_tab_width, modal_footer, modal_header, modal_shell, pill_button, pill_tab,
    pill_tab_sized, platform_gated_ui, section_card, styled_text_input, toolbar_card,
};
use egui::{Color32, CornerRadius, Key, RichText, Stroke};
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

impl Drop for ConfigModalState {
    fn drop(&mut self) {
        zeroize::Zeroize::zeroize(&mut self.sudo_pw_draft);
    }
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

    let pal = &UiPalette::from_config(cfg);
    modal_shell(
        ctx,
        UiState::frosted_frame(cfg),
        "FrostyTerm Settings",
        [740.0, 560.0],
        |ui| {
            if modal_header(
                ui,
                pal,
                "CFG",
                "FrostyTerm Configuration",
                Some((&cfg.theme_name, BadgeTone::Accent)),
            ) {
                actions.push(UiAction::SaveConfig);
                actions.push(UiAction::CloseModal);
            }

            toolbar_card(ui, pal, |ui| {
                let tabs = [
                    (ConfigTab::Appearance, "Themes & Glass"),
                    (ConfigTab::Geometry, "Geometry & Effects"),
                    (ConfigTab::FontAndCaret, "Fonts & Caret"),
                    (ConfigTab::QualityOfLife, "QOL & Keyring"),
                    (ConfigTab::ImportExport, "TOML & System"),
                ];
                let gap = 6.0_f32;
                let avail = ui.available_width();
                let equal_slot_w = ((avail - gap * (tabs.len() as f32 - 1.0)) / tabs.len() as f32).max(40.0);
                let max_nat = tabs
                    .iter()
                    .map(|(_, l)| measure_pill_tab_width(ui, l))
                    .fold(0.0_f32, f32::max);
                if equal_slot_w >= max_nat {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = gap;
                        for (tab, label) in tabs {
                            if pill_tab_sized(ui, pal, state.active_tab == tab, label, Some(equal_slot_w)).clicked() {
                                state.active_tab = tab;
                            }
                        }
                    });
                } else {
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing.x = gap;
                        for (tab, label) in tabs {
                            if pill_tab(ui, pal, state.active_tab == tab, label).clicked() {
                                state.active_tab = tab;
                            }
                        }
                    });
                }
            });
            ui.add_space(8.0);

            let mut changed = false;
            let mut need_atlas_reset = false;
            let mut need_x11_blur_refresh = false;
            let mut open_wizard = false;

            let scroll_h = (ui.available_height() - 56.0).max(120.0);
            egui::ScrollArea::vertical().max_height(scroll_h).show(ui, |ui| {
                match state.active_tab {
                    ConfigTab::Appearance => draw_appearance_tab(
                        ui,
                        cfg,
                        pal,
                        state,
                        display_server,
                        &mut changed,
                        &mut need_x11_blur_refresh,
                    ),
                    ConfigTab::Geometry => draw_geometry_tab(
                        ui,
                        cfg,
                        pal,
                        state,
                        &mut changed,
                        &mut need_x11_blur_refresh,
                    ),
                    ConfigTab::FontAndCaret => draw_font_caret_tab(
                        ui,
                        cfg,
                        pal,
                        state,
                        available_fonts,
                        &mut changed,
                        &mut need_atlas_reset,
                    ),
                    ConfigTab::QualityOfLife => {
                        draw_qol_tab(ui, cfg, pal, state, &mut changed);
                    }
                    ConfigTab::ImportExport => draw_import_export_tab(
                        ui,
                        cfg,
                        pal,
                        state,
                        default_term_feedback,
                        actions,
                        &mut changed,
                        &mut need_atlas_reset,
                        &mut need_x11_blur_refresh,
                        &mut open_wizard,
                    ),
                }
            });

            let footer_hint = format!(
                "Version {} · Changes preview live",
                crate::config::display_version()
            );
            modal_footer(
                ui,
                pal,
                Some(&footer_hint),
                state.status_msg.as_deref(),
                |ui| {
                    if keycap_button(ui, "Esc", "Save & Close", ActionTone::Primary, pal).clicked()
                    {
                        actions.push(UiAction::SaveConfig);
                        actions.push(UiAction::CloseModal);
                    }
                },
            );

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
        },
    );
    let _ = ActiveModal::SetupWizard(SetupWizardState::default());
}

fn draw_appearance_tab(
    ui: &mut egui::Ui,
    cfg: &mut Config,
    pal: &UiPalette,
    state: &mut ConfigModalState,
    display_server: DisplayServer,
    changed: &mut bool,
    need_blur_refresh: &mut bool,
) {
    section_card(ui, pal, "Color Themes", None, |ui| {
        ui.horizontal_wrapped(|ui| {
            for preset in ThemePreset::all() {
                let selected = cfg.theme_name == preset.name;
                let dot = Color32::from_rgb(preset.accent[0], preset.accent[1], preset.accent[2]);
                if theme_preset_pill(ui, pal, preset.name, dot, selected).clicked() {
                    cfg.apply_theme(&preset);
                    *changed = true;
                }
            }
        });
    });

    ui.add_space(8.0);
    section_card(ui, pal, "Custom Colors", None, |ui| {
        ui.horizontal_wrapped(|ui| {
            ui.label("Accent");
            if ui.color_edit_button_srgb(&mut cfg.accent_color).changed() {
                *changed = true;
            }
            ui.add_space(10.0);
            ui.label("Gradient");
            if ui.color_edit_button_srgb(&mut cfg.gradient_color).changed() {
                *changed = true;
            }
            ui.add_space(10.0);
            ui.label("Glass Base");
            if ui.color_edit_button_srgb(&mut cfg.bg_color).changed() {
                *changed = true;
            }
            ui.add_space(10.0);
            ui.label("Text");
            if ui.color_edit_button_srgb(&mut cfg.fg_color).changed() {
                *changed = true;
            }
        });
    });

    ui.add_space(8.0);
    section_card(ui, pal, "Frosted Glass & Blur", None, |ui| {
        let mut op_pct = (cfg.opacity * 100.0).round();
        if ui
            .add(egui::Slider::new(&mut op_pct, 15.0..=100.0).text("Window Opacity (%)"))
            .changed()
        {
            cfg.opacity = op_pct / 100.0;
            *changed = true;
        }
        if ui
            .checkbox(&mut cfg.glass_grain, "Enable frosted glass grain")
            .changed()
        {
            *changed = true;
        }
        if cfg.glass_grain
            && ui
                .add(
                    egui::Slider::new(&mut cfg.grain_intensity, 0.0..=0.25)
                        .text("Glass Grain Intensity"),
                )
                .changed()
        {
            *changed = true;
        }

        ui.add_space(4.0);
        let is_x11 = is_x11_exclusive_available(display_server);
        platform_gated_ui(
            ui,
            pal,
            is_x11,
            "(X11 only)",
            "Requires Linux X11 — unavailable on Wayland/macOS",
            |ui, gpal, badge| {
                ui.horizontal_wrapped(|ui| {
                    if ui
                        .checkbox(&mut cfg.bg_blur_refraction, "Background Blur & Refraction")
                        .changed()
                    {
                        if !cfg.bg_blur_refraction {
                            cfg.x11_compositor_blur = false;
                        }
                        *changed = true;
                        *need_blur_refresh = true;
                    }
                    if let Some(tag) = badge {
                        ui.label(RichText::new(tag).size(11.0).color(gpal.text_subtle));
                    }
                    ui.label(
                        RichText::new(
                            "⚠ Experimental — don't use this yet; it WILL lag and only works with your desktop background.",
                        )
                        .size(11.0)
                        .color(gpal.warning),
                    );
                });
                if cfg.bg_blur_refraction {
                    ui.indent("blur_refraction_sliders", |ui| {
                        let mut blur_pct = (cfg.blur_strength * 100.0).round();
                        if ui
                            .add(
                                egui::Slider::new(&mut blur_pct, 0.0..=100.0)
                                    .text("Blur Strength (%)"),
                            )
                            .changed()
                        {
                            cfg.blur_strength = blur_pct / 100.0;
                            *changed = true;
                        }
                        let mut refract_pct = (cfg.refraction_strength * 100.0).round();
                        if ui
                            .add(
                                egui::Slider::new(&mut refract_pct, 0.0..=100.0)
                                    .text("Glass Refraction (%)"),
                            )
                            .changed()
                        {
                            cfg.refraction_strength = refract_pct / 100.0;
                            *changed = true;
                        }
                        if ui
                            .add(
                                egui::Slider::new(&mut cfg.blur_refresh_hz, 5..=120)
                                    .suffix(" Hz")
                                    .text("Backdrop Refresh Rate"),
                            )
                            .changed()
                        {
                            *changed = true;
                        }
                        ui.label(
                            RichText::new("Higher values track smoother while moving the window; lower values save resources.")
                                .size(11.0)
                                .color(gpal.text_muted),
                        );
                    });
                }
                ui.label(
                    RichText::new("Blurs and refracts the background behind the window.")
                        .size(11.0)
                        .color(gpal.text_muted),
                );
            },
        );

        ui.add_space(6.0);
        let is_macos = is_macos_exclusive_available(display_server);
        platform_gated_ui(
            ui,
            pal,
            is_macos,
            "(macOS only)",
            "Requires macOS (macOS 26+ for Liquid Glass)",
            |ui, gpal, badge| {
                ui.horizontal(|ui| {
                    if ui
                        .checkbox(
                            &mut cfg.macos_liquid_glass,
                            "Native macOS Liquid Glass (macOS 26+)",
                        )
                        .changed()
                    {
                        *changed = true;
                        *need_blur_refresh = true;
                    }
                    if let Some(tag) = badge {
                        ui.label(RichText::new(tag).size(11.0).color(gpal.text_subtle));
                    }
                });
                ui.label(
                    RichText::new(
                        "Uses macOS's native Liquid Glass background effect (falls back to standard frosted glass on older macOS versions).",
                    )
                    .size(11.0)
                    .color(gpal.text_muted),
                );
            },
        );
    });

    ui.add_space(8.0);
    section_card(ui, pal, "Find Bar Pill Glass", None, |ui| {
        let mut fb_op_pct = (cfg.find_bar_opacity * 100.0).round();
        if ui
            .add(egui::Slider::new(&mut fb_op_pct, 15.0..=100.0).text("Find Bar Opacity (%)"))
            .changed()
        {
            cfg.find_bar_opacity = fb_op_pct / 100.0;
            *changed = true;
        }
        if ui
            .add(
                egui::Slider::new(&mut cfg.find_bar_border_radius, 0.0..=32.0)
                    .text("Corner Radius (px)"),
            )
            .changed()
        {
            *changed = true;
        }
        let mut fb_blur_pct = (cfg.find_bar_blur * 100.0).round();
        if ui
            .add(egui::Slider::new(&mut fb_blur_pct, 0.0..=100.0).text("Glass Blur (%)"))
            .changed()
        {
            cfg.find_bar_blur = fb_blur_pct / 100.0;
            *changed = true;
        }
        let mut fb_ref_pct = (cfg.find_bar_refraction * 100.0).round();
        if ui
            .add(egui::Slider::new(&mut fb_ref_pct, 0.0..=100.0).text("Glass Refraction (%)"))
            .changed()
        {
            cfg.find_bar_refraction = fb_ref_pct / 100.0;
            *changed = true;
        }
        ui.label(
            RichText::new("Customize the centered /find pill transparency, roundness, blur, and refraction over the terminal below.")
                .size(11.0)
                .color(pal.text_muted),
        );
    });

    ui.add_space(8.0);
    if pill_button(
        ui,
        "Reset Themes & Glass to Default",
        ActionTone::Neutral,
        pal,
    )
    .clicked()
    {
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
        cfg.bg_blur_refraction = d.bg_blur_refraction;
        cfg.blur_strength = d.blur_strength;
        cfg.refraction_strength = d.refraction_strength;
        cfg.blur_refresh_hz = d.blur_refresh_hz;
        cfg.find_bar_opacity = d.find_bar_opacity;
        cfg.find_bar_border_radius = d.find_bar_border_radius;
        cfg.find_bar_blur = d.find_bar_blur;
        cfg.find_bar_refraction = d.find_bar_refraction;
        cfg.x11_compositor_blur = d.x11_compositor_blur;
        cfg.macos_liquid_glass = d.macos_liquid_glass;
        *changed = true;
        *need_blur_refresh = true;
        state.status_msg = Some("Themes & Glass reset to defaults.".to_string());
    }
}

fn draw_geometry_tab(
    ui: &mut egui::Ui,
    cfg: &mut Config,
    pal: &UiPalette,
    state: &mut ConfigModalState,
    changed: &mut bool,
    need_blur_refresh: &mut bool,
) {
    section_card(ui, pal, "Window Geometry", None, |ui| {
        if ui
            .add(egui::Slider::new(&mut cfg.border_radius, 0.0..=48.0).text("Border Radius (px)"))
            .changed()
        {
            *changed = true;
        }
        if ui
            .add(
                egui::Slider::new(&mut cfg.inner_padding, 4.0..=48.0)
                    .text("Inner Text Padding (px)"),
            )
            .changed()
        {
            *changed = true;
        }
    });

    ui.add_space(8.0);
    section_card(ui, pal, "Inset Accent Outline", None, |ui| {
        if ui
            .add(
                egui::Slider::new(&mut cfg.inset_outline_thickness, 0.0..=6.0)
                    .text("Inset Outline Thickness (px)"),
            )
            .changed()
        {
            *changed = true;
        }
        if ui
            .add(
                egui::Slider::new(&mut cfg.inset_outline_offset, 0.0..=12.0)
                    .text("Inset Outline Offset (px)"),
            )
            .changed()
        {
            *changed = true;
        }
        if ui
            .add(
                egui::Slider::new(&mut cfg.inset_outline_alpha, 0.0..=1.0)
                    .text("Inset Outline Opacity"),
            )
            .changed()
        {
            *changed = true;
        }
    });

    ui.add_space(8.0);
    section_card(ui, pal, "Frosted Accent Gradient", None, |ui| {
        if ui
            .add(egui::Slider::new(&mut cfg.gradient_angle, 0.0..=360.0).text("Gradient Angle (°)"))
            .changed()
        {
            *changed = true;
        }
        let mut grad_pct = (cfg.gradient_intensity * 100.0).round();
        if ui
            .add(egui::Slider::new(&mut grad_pct, 0.0..=100.0).text("Gradient Intensity (%)"))
            .changed()
        {
            cfg.gradient_intensity = grad_pct / 100.0;
            *changed = true;
        }
    });

    ui.add_space(8.0);
    section_card(ui, pal, "When Snapped / Tiled / Maximized", None, |ui| {
        if ui
            .checkbox(
                &mut cfg.sharp_corners_when_snapped,
                "Remove border radius (sharp 90° corners)",
            )
            .changed()
        {
            *changed = true;
        }
        if ui
            .checkbox(
                &mut cfg.opaque_when_snapped,
                "Make window completely opaque",
            )
            .changed()
        {
            *changed = true;
            *need_blur_refresh = true;
        }
    });

    ui.add_space(8.0);
    if pill_button(
        ui,
        "Reset Geometry & Effects to Default",
        ActionTone::Neutral,
        pal,
    )
    .clicked()
    {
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
        *changed = true;
        *need_blur_refresh = true;
        state.status_msg = Some("Geometry & Effects reset to defaults.".to_string());
    }
}

fn draw_font_caret_tab(
    ui: &mut egui::Ui,
    cfg: &mut Config,
    pal: &UiPalette,
    state: &mut ConfigModalState,
    available_fonts: &[String],
    changed: &mut bool,
    need_atlas_reset: &mut bool,
) {
    section_card(ui, pal, "Typography", None, |ui| {
        ui.horizontal(|ui| {
            ui.label("Font Family:");
            egui::ComboBox::from_id_salt("cfg_font_combo")
                .selected_text(&cfg.font_family)
                .width(270.0)
                .show_ui(ui, |ui| {
                    for f in available_fonts {
                        if ui.selectable_value(&mut cfg.font_family, f.clone(), f).changed() {
                            *changed = true;
                            *need_atlas_reset = true;
                        }
                    }
                });
        });
        if ui
            .add(egui::Slider::new(&mut cfg.font_size, 9.0..=28.0).text("Font Size (pt)"))
            .changed()
        {
            *changed = true;
            *need_atlas_reset = true;
        }
        if ui
            .add(
                egui::Slider::new(&mut cfg.line_height, 1.0..=1.8).text("Line Height Multiplier"),
            )
            .changed()
        {
            *changed = true;
            *need_atlas_reset = true;
        }
        if ui
            .checkbox(
                &mut cfg.ligatures,
                "Enable OpenType programming ligatures (->, =>, ===)",
            )
            .changed()
        {
            *changed = true;
        }
        if ui
            .checkbox(
                &mut cfg.nerd_font_fallback,
                "Enable Nerd Font & icon fallback",
            )
            .changed()
        {
            *changed = true;
            *need_atlas_reset = true;
        }
    });

    ui.add_space(8.0);
    section_card(ui, pal, "Caret", None, |ui| {
        ui.horizontal(|ui| {
            ui.label("Shape:");
            for shape in [CaretShape::Bar, CaretShape::Block, CaretShape::Underline] {
                if pill_tab(ui, pal, cfg.caret_shape == shape, shape.label()).clicked() {
                    cfg.caret_shape = shape;
                    *changed = true;
                }
            }
        });
        if ui
            .checkbox(&mut cfg.smooth_caret, "Smooth animated caret interpolation")
            .changed()
        {
            *changed = true;
        }
        if cfg.smooth_caret
            && ui
                .add(egui::Slider::new(&mut cfg.caret_speed, 6.0..=45.0).text("Caret Glide Speed"))
                .changed()
        {
            *changed = true;
        }
        if ui.checkbox(&mut cfg.caret_blink, "Caret blink").changed() {
            *changed = true;
        }
    });

    ui.add_space(8.0);
    if pill_button(
        ui,
        "Reset Fonts & Caret to Default",
        ActionTone::Neutral,
        pal,
    )
    .clicked()
    {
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
        *changed = true;
        *need_atlas_reset = true;
        state.status_msg = Some("Fonts & Caret reset to defaults.".to_string());
    }
}

fn draw_qol_tab(
    ui: &mut egui::Ui,
    cfg: &mut Config,
    pal: &UiPalette,
    state: &mut ConfigModalState,
    changed: &mut bool,
) {
    section_card(
        ui,
        pal,
        "Clipboard, Notifications & Session",
        None,
        |ui| {
            if ui
                .checkbox(&mut cfg.auto_copy_on_select, "Auto-copy text on highlight")
                .changed()
            {
                *changed = true;
            }
            if ui
                .checkbox(
                    &mut cfg.smart_ctrl_c,
                    "Smart Ctrl+C (copy if selected, SIGINT otherwise)",
                )
                .changed()
            {
                *changed = true;
            }
            if ui
                .checkbox(
                    &mut cfg.notify_background_commands,
                    "Desktop notification when background command takes > 5s",
                )
                .changed()
            {
                *changed = true;
            }
            if ui
                .checkbox(
                    &mut cfg.show_command_timer,
                    "Show command execution duration timer in top bar (off by default)",
                )
                .changed()
            {
                *changed = true;
            }
            if ui
                .checkbox(
                    &mut cfg.restore_session,
                    "Restore open tabs, splits & working directories on startup",
                )
                .changed()
            {
                *changed = true;
            }

            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.label("Tab Bar:");
                for mode in [TabBarMode::Auto, TabBarMode::Always] {
                    if pill_tab(ui, pal, cfg.tab_bar_mode == mode, mode.label()).clicked() {
                        cfg.tab_bar_mode = mode;
                        *changed = true;
                    }
                }
            });

            ui.add_space(4.0);
            ui.horizontal(|ui| {
                let (editor_label, editor_hint) = if cfg!(target_os = "macos") {
                    ("Cmd+Click Editor:", "System default (open / $VISUAL)")
                } else {
                    ("Ctrl+Click Editor:", "System default (xdg-open / $VISUAL)")
                };
                ui.label(editor_label);
                if styled_text_input(
                    ui,
                    pal,
                    egui::Id::unique("cfg_editor_cmd"),
                    &mut cfg.editor_command,
                    editor_hint,
                    f32::INFINITY,
                    true,
                    false,
                )
                .changed()
                {
                    *changed = true;
                }
            });
        },
    );

    ui.add_space(8.0);
    section_card(ui, pal, "Interactive Keyring Autofill", None, |ui| {
        if ui
            .checkbox(
                &mut cfg.sudo_autofill_prompt,
                "Prompt near cursor on sudo password request",
            )
            .changed()
        {
            *changed = true;
        }
        if ui
            .checkbox(
                &mut cfg.ssh_autofill_prompt,
                "Prompt near cursor on saved SSH password request",
            )
            .changed()
        {
            *changed = true;
        }
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.label("sudo keyring pw:");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if pill_button(ui, "Clear Saved", ActionTone::Danger, pal).clicked() {
                    match keyring::delete_sudo_password() {
                        Ok(()) => {
                            state.status_msg = Some("Cleared sudo password from keyring.".to_string());
                        }
                        Err(e) => {
                            state.status_msg = Some(format!("Keyring error: {e}"));
                        }
                    }
                }
                if pill_button(ui, "Save", ActionTone::AccentOutline, pal).clicked() {
                    if state.sudo_pw_draft.is_empty() {
                        state.status_msg = Some("Enter a sudo password first.".to_string());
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
                styled_text_input(
                    ui,
                    pal,
                    egui::Id::unique("cfg_sudo_pw_draft"),
                    &mut state.sudo_pw_draft,
                    "Enter new sudo password",
                    f32::INFINITY,
                    false,
                    true,
                );
            });
        });
    });

    ui.add_space(8.0);
    section_card(
        ui,
        pal,
        "SFTP Browser",
        Some("Default starting folders when opening the two-pane SFTP browser"),
        |ui| {
            ui.horizontal(|ui| {
                ui.label("Default Local Start Path:");
                if styled_text_input(
                    ui,
                    pal,
                    egui::Id::unique("cfg_sftp_local_start"),
                    &mut cfg.sftp_local_start_dir,
                    "~ or /home/user",
                    f32::INFINITY,
                    true,
                    false,
                )
                .changed()
                {
                    *changed = true;
                }
            });
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.label("Default Remote Start Path:");
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if pill_button(ui, "Reset SFTP Paths", ActionTone::Neutral, pal).clicked() {
                        cfg.sftp_local_start_dir = crate::config::default_sftp_local_start_dir();
                        cfg.sftp_remote_start_dir = crate::config::default_sftp_remote_start_dir();
                        *changed = true;
                        state.status_msg = Some("SFTP starting paths reset to $HOME and /.".to_string());
                    }
                    if styled_text_input(
                        ui,
                        pal,
                        egui::Id::unique("cfg_sftp_remote_start"),
                        &mut cfg.sftp_remote_start_dir,
                        "/",
                        f32::INFINITY,
                        true,
                        false,
                    )
                    .changed()
                    {
                        *changed = true;
                    }
                });
            });
        },
    );

    ui.add_space(8.0);
    if pill_button(
        ui,
        "Reset QOL & Keyring Toggles to Default",
        ActionTone::Neutral,
        pal,
    )
    .clicked()
    {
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
        cfg.sftp_local_start_dir = d.sftp_local_start_dir;
        cfg.sftp_remote_start_dir = d.sftp_remote_start_dir;
        cfg.sftp_show_hidden = d.sftp_show_hidden;
        *changed = true;
        state.status_msg = Some("QOL & Keyring toggles reset to defaults.".to_string());
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_import_export_tab(
    ui: &mut egui::Ui,
    cfg: &mut Config,
    pal: &UiPalette,
    state: &mut ConfigModalState,
    default_term_feedback: &Option<Vec<String>>,
    actions: &mut Vec<UiAction>,
    changed: &mut bool,
    need_atlas_reset: &mut bool,
    need_blur_refresh: &mut bool,
    open_wizard: &mut bool,
) {
    let active_cfg = format!(
        "Active config: {}",
        Config::default_config_path().display()
    );
    section_card(
        ui,
        pal,
        "One-Click .toml Config Import / Export",
        Some(&active_cfg),
        |ui| {
            ui.horizontal(|ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if pill_button(ui, "Browse...", ActionTone::Neutral, pal).clicked() {
                        if let Some(picked) = try_native_file_dialog(&state.toml_path) {
                            state.toml_path = picked;
                        } else {
                            state.status_msg = Some(
                                "File dialog unavailable; type or paste the .toml path directly."
                                    .to_string(),
                            );
                        }
                    }
                    styled_text_input(
                        ui,
                        pal,
                        egui::Id::unique("cfg_toml_path"),
                        &mut state.toml_path,
                        "~/Downloads/frostyterm-config.toml",
                        f32::INFINITY,
                        true,
                        false,
                    );
                });
            });
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if pill_button(ui, "Export .toml", ActionTone::AccentOutline, pal).clicked() {
                    let p = PathBuf::from(expand_tilde(&state.toml_path));
                    actions.push(UiAction::ExportToml(p));
                }
                if pill_button(ui, "Import .toml", ActionTone::AccentOutline, pal).clicked() {
                    let p = PathBuf::from(expand_tilde(&state.toml_path));
                    actions.push(UiAction::ImportToml(p));
                }
                if pill_button(ui, "Reset All to Defaults", ActionTone::Danger, pal).clicked() {
                    *cfg = Config::default();
                    cfg.setup_completed = true;
                    *changed = true;
                    *need_atlas_reset = true;
                    *need_blur_refresh = true;
                    state.status_msg = Some("All settings reset to defaults.".to_string());
                }
            });
        },
    );

    ui.add_space(8.0);
    if cfg!(target_os = "linux") {
        section_card(ui, pal, "Linux Desktop Integration", None, |ui| {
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
                ui.add_space(6.0);
                for l in lines {
                    ui.label(RichText::new(l).size(11.5).color(pal.text_muted));
                }
            }
        });
    } else {
        section_card(
            ui,
            pal,
            "macOS System Integration",
            Some("Launch FrostyTerm.app from /Applications or Spotlight, and pin it to your Dock."),
            |_| {},
        );
    }

    ui.add_space(8.0);
    if pill_button(
        ui,
        "Re-open First-Time Setup Wizard",
        ActionTone::Neutral,
        pal,
    )
    .clicked()
    {
        *open_wizard = true;
    }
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

fn theme_preset_pill(
    ui: &mut egui::Ui,
    pal: &UiPalette,
    name: &str,
    dot_color: Color32,
    selected: bool,
) -> egui::Response {
    let fill = if selected { pal.selection_bg } else { pal.pill_bg };
    let base_stroke = if selected {
        Stroke::new(1.1, pal.border)
    } else {
        Stroke::new(1.0, pal.subtle_border)
    };
    let text_col = if selected {
        pal.text_primary
    } else {
        pal.text_muted
    };

    let font_id = egui::FontId::proportional(12.5);
    let galley = ui
        .painter()
        .layout_no_wrap(name.to_string(), font_id, text_col);
    let pad_x = 10.0;
    let dot_d = 9.0;
    let gap = 7.0;
    let h = 26.0;
    let w = pad_x + dot_d + gap + galley.size().x + pad_x;

    let (rect, resp) = ui.allocate_exact_size(egui::vec2(w, h), egui::Sense::click());
    if ui.is_rect_visible(rect) {
        let stroke = if resp.hovered() && !selected {
            Stroke::new(1.0, pal.accent)
        } else {
            base_stroke
        };
        ui.painter().rect(
            rect,
            CornerRadius::same(8),
            fill,
            stroke,
            egui::StrokeKind::Inside,
        );

        let cy = rect.center().y;
        let dot_center = egui::pos2(rect.left() + pad_x + dot_d * 0.5, cy);
        ui.painter().circle_filled(dot_center, dot_d * 0.5, dot_color);

        let text_pos = egui::pos2(
            rect.left() + pad_x + dot_d + gap,
            cy - galley.size().y * 0.5,
        );
        ui.painter().galley(text_pos, galley, text_col);
    }
    resp
}
