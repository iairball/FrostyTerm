pub mod config_modal;
pub mod overlays;
pub mod python_pad;
pub mod setup_wizard;
pub mod ssh_modal;
pub mod tab_bar;

use crate::commands::ParsedSlashCommand;
use crate::config::{Config, relative_luminance};
use crate::system::keyring::SshCatalog;
use crate::system::x11_wayland::DisplayServer;
use crate::terminal::{BookmarkStore, HistoryStore, Pane, PaneId, Tab, TabId};
use config_modal::ConfigModalState;
use egui::{Color32, CornerRadius, Margin, Shadow, Stroke, Visuals};
use overlays::{BookmarkModalState, ExportModalState, HistoryModalState, ResizeModalState};
use python_pad::PythonPadState;
use setup_wizard::SetupWizardState;
use ssh_modal::SshModalState;
use std::collections::HashMap;
use std::time::Instant;

#[derive(Debug, Clone)]
pub enum UiAction {
    SaveConfig,
    ConfigChangedNeedAtlasReset,
    ApplyX11BlurSetting,
    SelectTab(usize),
    NewTab,
    CloseTab(usize),
    RunSlashCommand(ParsedSlashCommand),
    SendBytesToActivePane(Vec<u8>),
    AcceptPasswordPrompt,
    DismissPasswordPrompt,
    ExecuteSlashItem(String),
    ImportToml(std::path::PathBuf),
    ExportToml(std::path::PathBuf),
    ExportScrollback {
        path: std::path::PathBuf,
        as_markdown: bool,
    },
    SaveAndReloadSshCatalog,
    ConnectSsh {
        command: String,
        new_tab: bool,
        target_hint: String,
    },
    SetDefaultTerminal,
    ApplyWaylandWindowSize {
        width: u32,
        height: u32,
    },
    StartDragWindow,
    CloseModal,
    ShowToast(String),
}

pub enum ActiveModal {
    None,
    SetupWizard(SetupWizardState),
    Config(ConfigModalState),
    Ssh(SshModalState),
    PythonPad(PythonPadState),
    History(HistoryModalState),
    Bookmark(BookmarkModalState),
    Export(ExportModalState),
    Help,
    RenameTab(String),
    WaylandResize(ResizeModalState),
}

impl ActiveModal {
    pub fn is_open(&self) -> bool {
        !matches!(self, ActiveModal::None)
    }
}

pub struct ToastState {
    pub message: String,
    pub expires_at: Instant,
}

#[derive(Debug, Clone, Copy)]
pub struct UiPalette {
    pub is_light: bool,
    pub accent: Color32,
    pub text_primary: Color32,
    pub text_muted: Color32,
    pub text_subtle: Color32,
    pub card_bg: Color32,
    pub pill_bg: Color32,
    pub surface_bg: Color32,
    pub border: Color32,
    pub subtle_border: Color32,
    pub selection_bg: Color32,
    pub warning: Color32,
}

impl UiPalette {
    pub fn from_config(cfg: &Config) -> Self {
        let is_light = cfg.is_light_theme();
        let [br, bg, bb] = cfg.bg_color;
        let [ar, ag, ab] = cfg.accent_color;
        let [fr, fg, fb] = cfg.fg_color;

        let accent = if is_light && relative_luminance(cfg.accent_color) > 0.42 {
            Color32::from_rgb(
                (ar as f32 * 0.62) as u8,
                (ag as f32 * 0.62) as u8,
                (ab as f32 * 0.62) as u8,
            )
        } else {
            Color32::from_rgb(ar, ag, ab)
        };

        if is_light {
            let text_primary = if relative_luminance(cfg.fg_color) < 0.22 {
                Color32::from_rgb(fr, fg, fb)
            } else {
                Color32::from_rgb(28, 40, 48)
            };
            Self {
                is_light: true,
                accent,
                text_primary,
                text_muted: Color32::from_rgb(88, 106, 114),
                text_subtle: Color32::from_rgb(112, 128, 136),
                card_bg: Color32::from_rgba_unmultiplied(
                    br.saturating_sub(4),
                    bg.saturating_sub(4),
                    bb.saturating_sub(6),
                    244,
                ),
                pill_bg: Color32::from_rgba_unmultiplied(
                    br.saturating_sub(6),
                    bg.saturating_sub(6),
                    bb.saturating_sub(8),
                    238,
                ),
                surface_bg: Color32::from_rgba_unmultiplied(
                    br.saturating_sub(14),
                    bg.saturating_sub(14),
                    bb.saturating_sub(16),
                    215,
                ),
                border: Color32::from_rgba_unmultiplied(accent.r(), accent.g(), accent.b(), 165),
                subtle_border: Color32::from_rgba_unmultiplied(0, 0, 0, 34),
                selection_bg: Color32::from_rgba_unmultiplied(
                    accent.r(),
                    accent.g(),
                    accent.b(),
                    44,
                ),
                warning: Color32::from_rgb(181, 105, 0),
            }
        } else {
            Self {
                is_light: false,
                accent,
                text_primary: Color32::from_rgb(242, 246, 255),
                text_muted: Color32::from_rgb(175, 190, 210),
                text_subtle: Color32::from_rgb(135, 148, 168),
                card_bg: Color32::from_rgba_unmultiplied(
                    br.saturating_add(8),
                    bg.saturating_add(10),
                    bb.saturating_add(14),
                    238,
                ),
                pill_bg: Color32::from_rgba_unmultiplied(
                    br.saturating_add(10),
                    bg.saturating_add(12),
                    bb.saturating_add(16),
                    232,
                ),
                surface_bg: Color32::from_rgba_unmultiplied(
                    br.saturating_add(14),
                    bg.saturating_add(16),
                    bb.saturating_add(22),
                    130,
                ),
                border: Color32::from_rgba_unmultiplied(ar, ag, ab, 150),
                subtle_border: Color32::from_rgba_unmultiplied(255, 255, 255, 28),
                selection_bg: Color32::from_rgba_unmultiplied(ar, ag, ab, 58),
                warning: Color32::from_rgb(255, 185, 100),
            }
        }
    }
}

pub struct UiState {
    pub modal: ActiveModal,
    pub toast: Option<ToastState>,
    pub default_term_feedback: Option<Vec<String>>,
    last_style_key: Option<([u8; 3], [u8; 3], [u8; 3])>,
}

impl Default for UiState {
    fn default() -> Self {
        Self {
            modal: ActiveModal::None,
            toast: None,
            default_term_feedback: None,
            last_style_key: None,
        }
    }
}

impl UiState {
    pub fn show_toast(&mut self, msg: impl Into<String>) {
        self.toast = Some(ToastState {
            message: msg.into(),
            expires_at: Instant::now() + std::time::Duration::from_secs(4),
        });
    }

    pub fn frosted_frame(cfg: &Config) -> egui::Frame {
        let pal = UiPalette::from_config(cfg);
        egui::Frame::NONE
            .fill(pal.card_bg)
            .stroke(Stroke::new(1.2, pal.border))
            .corner_radius(CornerRadius::same(16))
            .inner_margin(Margin::same(18))
            .shadow(Shadow::NONE)
    }

    pub fn pill_frame(cfg: &Config) -> egui::Frame {
        let pal = UiPalette::from_config(cfg);
        egui::Frame::NONE
            .fill(pal.pill_bg)
            .stroke(Stroke::new(1.0, pal.border))
            .corner_radius(CornerRadius::same(12))
            .inner_margin(Margin::symmetric(12, 8))
            .shadow(Shadow::NONE)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn draw(
        &mut self,
        ctx: &egui::Context,
        cfg: &mut Config,
        display_server: DisplayServer,
        tabs: &[Tab],
        active_tab_idx: usize,
        panes: &HashMap<PaneId, Pane>,
        active_pane_id: PaneId,
        is_pinned: bool,
        cursor_pos_logical: (f32, f32),
        ssh_catalog: &mut SshCatalog,
        bookmarks: &mut BookmarkStore,
        history: &HistoryStore,
        available_fonts: &[String],
    ) -> Vec<UiAction> {
        if let Some(t) = &self.toast
            && Instant::now() >= t.expires_at
        {
            self.toast = None;
        }

        let style_key = (cfg.bg_color, cfg.fg_color, cfg.accent_color);
        if self.last_style_key != Some(style_key) {
            apply_frosted_egui_style(ctx, cfg);
            self.last_style_key = Some(style_key);
        }

        let mut actions = Vec::new();

        // 1) Top invisible drag bar + optional tab strip
        tab_bar::draw_top_bar(
            ctx,
            cfg,
            tabs,
            active_tab_idx,
            panes,
            is_pinned,
            &mut actions,
        );

        // 2) Active modal window
        match &mut self.modal {
            ActiveModal::None => {}
            ActiveModal::SetupWizard(state) => {
                setup_wizard::draw(
                    ctx,
                    cfg,
                    state,
                    display_server,
                    available_fonts,
                    &self.default_term_feedback,
                    &mut actions,
                );
            }
            ActiveModal::Config(state) => {
                config_modal::draw(
                    ctx,
                    cfg,
                    state,
                    display_server,
                    available_fonts,
                    &self.default_term_feedback,
                    &mut actions,
                );
            }
            ActiveModal::Ssh(state) => {
                ssh_modal::draw(ctx, cfg, state, ssh_catalog, &mut actions);
            }
            ActiveModal::PythonPad(state) => {
                python_pad::draw(ctx, cfg, state, &mut actions);
            }
            ActiveModal::History(state) => {
                overlays::draw_history_modal(ctx, cfg, state, history, &mut actions);
            }
            ActiveModal::Bookmark(state) => {
                let cwd = panes
                    .get(&active_pane_id)
                    .and_then(|p| p.current_cwd())
                    .map(|p| p.to_string_lossy().into_owned());
                overlays::draw_bookmark_modal(ctx, cfg, state, bookmarks, cwd.as_deref(), &mut actions);
            }
            ActiveModal::Export(state) => {
                overlays::draw_export_modal(ctx, cfg, state, &mut actions);
            }
            ActiveModal::Help => {
                overlays::draw_help_modal(ctx, cfg, &mut actions);
            }
            ActiveModal::RenameTab(buf) => {
                overlays::draw_rename_modal(ctx, cfg, buf, &mut actions);
            }
            ActiveModal::WaylandResize(state) => {
                overlays::draw_wayland_resize_modal(ctx, cfg, state, display_server, &mut actions);
            }
        }

        // 3) Floating "/" autocomplete & keyring password prompt (only when no modal covers screen)
        if !self.modal.is_open()
            && let Some(pane) = panes.get(&active_pane_id)
        {
            if let Some(slash_buf) = &pane.slash_buf {
                overlays::draw_slash_autocomplete(
                    ctx,
                    cfg,
                    slash_buf,
                    pane.slash_selected_idx,
                    cursor_pos_logical,
                    &mut actions,
                );
            }
            if let Some(pw) = &pane.password_prompt {
                overlays::draw_password_autofill_prompt(
                    ctx,
                    cfg,
                    &pw.message,
                    cursor_pos_logical,
                    &mut actions,
                );
            }
        }

        // 4) Toast pill
        if let Some(toast) = &self.toast {
            overlays::draw_toast(ctx, cfg, &toast.message);
        }

        // 5) Keep close modal action unified
        if actions.iter().any(|a| matches!(a, UiAction::CloseModal)) {
            self.modal = ActiveModal::None;
        }

        let new_style_key = (cfg.bg_color, cfg.fg_color, cfg.accent_color);
        if self.last_style_key != Some(new_style_key) {
            apply_frosted_egui_style(ctx, cfg);
            self.last_style_key = Some(new_style_key);
        }

        let _ = active_pane_id;
        let _ = TabId::default();
        actions
    }
}

pub fn apply_frosted_egui_style(ctx: &egui::Context, cfg: &Config) {
    let pal = UiPalette::from_config(cfg);
    let target_theme = if pal.is_light {
        egui::Theme::Light
    } else {
        egui::Theme::Dark
    };
    let mut style = (*ctx.style_of(target_theme)).clone();
    let mut visuals = if pal.is_light {
        Visuals::light()
    } else {
        Visuals::dark()
    };

    let [br, bg, bb] = cfg.bg_color;
    let [ar, ag, ab] = cfg.accent_color;
    let accent = pal.accent;
    let fg_col = pal.text_primary;
    let panel_bg = pal.card_bg;

    let (widget_bg, hover_bg, extreme_bg, active_fill, active_stroke) = if pal.is_light {
        (
            Color32::from_rgba_unmultiplied(
                br.saturating_sub(18),
                bg.saturating_sub(18),
                bb.saturating_sub(20),
                225,
            ),
            Color32::from_rgba_unmultiplied(
                ((br as f32 * 0.84) + (ar as f32 * 0.16)) as u8,
                ((bg as f32 * 0.84) + (ag as f32 * 0.16)) as u8,
                ((bb as f32 * 0.84) + (ab as f32 * 0.16)) as u8,
                235,
            ),
            Color32::from_rgba_unmultiplied(
                br.saturating_sub(10),
                bg.saturating_sub(10),
                bb.saturating_sub(12),
                242,
            ),
            Color32::from_rgba_unmultiplied(ar, ag, ab, 72),
            Stroke::new(1.2, accent),
        )
    } else {
        (
            Color32::from_rgba_unmultiplied(
                br.saturating_add(16),
                bg.saturating_add(20),
                bb.saturating_add(28),
                210,
            ),
            Color32::from_rgba_unmultiplied(
                (br as u16 + ar as u16 / 4).min(255) as u8,
                (bg as u16 + ag as u16 / 4).min(255) as u8,
                (bb as u16 + ab as u16 / 4).min(255) as u8,
                225,
            ),
            Color32::from_rgba_unmultiplied(
                br.saturating_sub(4),
                bg.saturating_sub(4),
                bb.saturating_sub(4),
                235,
            ),
            Color32::from_rgba_unmultiplied(ar, ag, ab, 190),
            Stroke::new(1.2, Color32::WHITE),
        )
    };

    visuals.window_fill = panel_bg;
    visuals.panel_fill = Color32::TRANSPARENT;
    visuals.extreme_bg_color = extreme_bg;
    visuals.selection.bg_fill = Color32::from_rgba_unmultiplied(
        ar,
        ag,
        ab,
        if pal.is_light { 72 } else { 95 },
    );
    visuals.selection.stroke = Stroke::new(1.0, accent);
    visuals.window_stroke = Stroke::new(1.0, pal.border);
    visuals.window_corner_radius = CornerRadius::same(16);
    visuals.window_shadow = Shadow::NONE;
    visuals.popup_shadow = Shadow::NONE;
    visuals.override_text_color = Some(fg_col);

    visuals.widgets.noninteractive.bg_fill = panel_bg;
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0, fg_col);
    visuals.widgets.noninteractive.corner_radius = CornerRadius::same(8);

    visuals.widgets.inactive.bg_fill = widget_bg;
    visuals.widgets.inactive.weak_bg_fill = widget_bg;
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.0, fg_col);
    visuals.widgets.inactive.corner_radius = CornerRadius::same(8);

    visuals.widgets.hovered.bg_fill = hover_bg;
    visuals.widgets.hovered.weak_bg_fill = hover_bg;
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.0, accent);
    visuals.widgets.hovered.fg_stroke = Stroke::new(1.2, fg_col);
    visuals.widgets.hovered.corner_radius = CornerRadius::same(8);

    visuals.widgets.active.bg_fill = active_fill;
    visuals.widgets.active.weak_bg_fill = active_fill;
    visuals.widgets.active.bg_stroke = active_stroke;
    visuals.widgets.active.fg_stroke = Stroke::new(1.4, fg_col);
    visuals.widgets.active.corner_radius = CornerRadius::same(8);

    style.visuals = visuals;
    style.spacing.item_spacing = egui::vec2(8.0, 6.0);
    style.spacing.button_padding = egui::vec2(10.0, 5.0);
    ctx.set_style_of(egui::Theme::Dark, style.clone());
    ctx.set_style_of(egui::Theme::Light, style);
    ctx.set_theme(target_theme);
}

pub fn install_ui_fonts(ctx: &egui::Context) {
    let candidates = [
        "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
        "/usr/share/fonts/truetype/noto/NotoSans-Regular.ttf",
        "/usr/share/fonts/truetype/liberation/LiberationSans-Regular.ttf",
        "/System/Library/Fonts/Supplemental/Arial.ttf",
        "/System/Library/Fonts/Supplemental/DejaVuSans.ttf",
        "/System/Library/Fonts/SFNS.ttf",
    ];
    let Some(bytes) = candidates.iter().find_map(|p| std::fs::read(p).ok()) else {
        return;
    };
    let mut fonts = egui::FontDefinitions::default();
    fonts.font_data.insert(
        "system_ui_fallback".to_owned(),
        std::sync::Arc::new(egui::FontData::from_owned(bytes)),
    );
    if let Some(prop) = fonts.families.get_mut(&egui::FontFamily::Proportional) {
        prop.push("system_ui_fallback".to_owned());
    }
    if let Some(mono) = fonts.families.get_mut(&egui::FontFamily::Monospace) {
        mono.push("system_ui_fallback".to_owned());
    }
    ctx.set_fonts(fonts);
}
