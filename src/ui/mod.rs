pub mod config_modal;
pub mod overlays;
pub mod python_pad;
pub mod setup_wizard;
pub mod sftp_modal;
pub mod ssh_modal;
pub mod tab_bar;

use crate::commands::ParsedSlashCommand;
use crate::config::{Config, relative_luminance};
use crate::system::keyring::SshCatalog;
use crate::system::x11_wayland::DisplayServer;
use crate::terminal::{BookmarkStore, HistoryStore, Pane, PaneId, Tab, TabId};
use config_modal::ConfigModalState;
use egui::{Align2, Color32, CornerRadius, Margin, RichText, Shadow, Stroke, Visuals};
use overlays::{
    BookmarkModalState, CommandPaletteState, ExportModalState, HistoryModalState, ResizeModalState,
    SearchBarState,
};
use python_pad::PythonPadState;
use setup_wizard::SetupWizardState;
use sftp_modal::{SftpAction, SftpModalState};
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
    OpenSftpBrowser {
        host_id: Option<String>,
        remote_dir: Option<String>,
    },
    Sftp(SftpAction),
    SetSftpShowHidden(bool),
    SetDefaultTerminal,
    ApplyWaylandWindowSize {
        width: u32,
        height: u32,
    },
    StartDragWindow,
    CloseModal,
    RenameActiveTab(String),
    RenameTabAt { idx: usize, name: String },
    ReorderTab { from: usize, to: usize },
    ScrollActivePaneToBottom,
    SearchQueryChanged,
    ShowToast(String),
}

pub enum ActiveModal {
    None,
    SetupWizard(SetupWizardState),
    Config(ConfigModalState),
    Ssh(SshModalState),
    Sftp(SftpModalState),
    PythonPad(PythonPadState),
    History(HistoryModalState),
    Bookmark(BookmarkModalState),
    Export(ExportModalState),
    CommandPalette(CommandPaletteState),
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
    pub recessed_bg: Color32,
    pub toolbar_bg: Color32,
    pub input_bg: Color32,
    pub border: Color32,
    pub subtle_border: Color32,
    pub selection_bg: Color32,
    pub primary_fill: Color32,
    pub primary_text: Color32,
    pub warning: Color32,
    pub danger: Color32,
    pub scrim_bg: Color32,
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
            let surface_bg = Color32::from_rgba_unmultiplied(
                br.saturating_sub(14),
                bg.saturating_sub(14),
                bb.saturating_sub(16),
                215,
            );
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
                recessed_bg: Color32::from_rgba_unmultiplied(
                    br.saturating_sub(10),
                    bg.saturating_sub(10),
                    bb.saturating_sub(12),
                    236,
                ),
                toolbar_bg: surface_bg,
                input_bg: Color32::from_rgba_unmultiplied(
                    br.saturating_sub(4),
                    bg.saturating_sub(4),
                    bb.saturating_sub(6),
                    248,
                ),
                border: Color32::from_rgba_unmultiplied(accent.r(), accent.g(), accent.b(), 165),
                subtle_border: Color32::from_rgba_unmultiplied(0, 0, 0, 34),
                selection_bg: Color32::from_rgba_unmultiplied(
                    accent.r(),
                    accent.g(),
                    accent.b(),
                    44,
                ),
                primary_fill: Color32::from_rgba_unmultiplied(
                    accent.r(),
                    accent.g(),
                    accent.b(),
                    58,
                ),
                primary_text: text_primary,
                warning: Color32::from_rgb(181, 105, 0),
                danger: Color32::from_rgb(198, 56, 66),
                scrim_bg: Color32::from_rgba_unmultiplied(15, 23, 42, 42),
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
                recessed_bg: Color32::from_rgba_unmultiplied(
                    br.saturating_add(14),
                    bg.saturating_add(16),
                    bb.saturating_add(22),
                    216,
                ),
                toolbar_bg: Color32::from_rgba_unmultiplied(
                    br.saturating_add(18),
                    bg.saturating_add(20),
                    bb.saturating_add(26),
                    195,
                ),
                input_bg: Color32::from_rgba_unmultiplied(
                    br.saturating_add(6),
                    bg.saturating_add(8),
                    bb.saturating_add(12),
                    236,
                ),
                border: Color32::from_rgba_unmultiplied(ar, ag, ab, 150),
                subtle_border: Color32::from_rgba_unmultiplied(255, 255, 255, 28),
                selection_bg: Color32::from_rgba_unmultiplied(ar, ag, ab, 58),
                primary_fill: Color32::from_rgba_unmultiplied(
                    accent.r(),
                    accent.g(),
                    accent.b(),
                    78,
                ),
                primary_text: Color32::WHITE,
                warning: Color32::from_rgb(255, 185, 100),
                danger: Color32::from_rgb(245, 118, 130),
                scrim_bg: Color32::from_rgba_unmultiplied(4, 7, 14, 96),
            }
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum BadgeTone {
    Accent,
    Warning,
    Muted,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ActionTone {
    Neutral,
    AccentOutline,
    Primary,
    Danger,
}

/// Renders the soft rounded backdrop scrim behind open modals while preserving the window's
/// outer corner cutout.
pub fn draw_modal_scrim(ctx: &egui::Context, cfg: &Config, window_border_radius: f32) {
    let pal = UiPalette::from_config(cfg);
    let screen = ctx.viewport_rect();
    let cr = CornerRadius::same(window_border_radius.round().clamp(0.0, 255.0) as u8);
    egui::Area::new(egui::Id::unique("frosty_modal_scrim"))
        .fixed_pos(screen.min)
        .order(egui::Order::Background)
        .interactable(false)
        .show(ctx, |ui| {
            ui.set_min_size(screen.size());
            ui.painter().rect_filled(screen, cr, pal.scrim_bg);
        });
}

/// Centered frosted modal window shell shared across all FrostyTerm menus and overlays.
pub fn modal_shell(
    ctx: &egui::Context,
    frame: egui::Frame,
    title_id: &str,
    preferred_size: [f32; 2],
    add_contents: impl FnOnce(&mut egui::Ui),
) {
    let screen = ctx.viewport_rect();
    let max_w = (screen.width() - 24.0).max(320.0);
    let max_h = (screen.height() - 24.0).max(220.0);
    let clamped_w = preferred_size[0].min(max_w);
    let clamped_h = preferred_size[1].min(max_h);

    egui::Window::new(title_id)
        .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
        .fixed_size([clamped_w, clamped_h])
        .collapsible(false)
        .resizable(false)
        .title_bar(false)
        .frame(frame)
        .show(ctx, add_contents);
}

/// Small monospace pill badge used on modal header titles and toolbar highlights.
pub fn accent_tag(ui: &mut egui::Ui, pal: &UiPalette, tag: &str) {
    let galley = ui.painter().layout_no_wrap(
        tag.to_string(),
        egui::FontId::monospace(11.5),
        pal.accent,
    );
    let size = egui::vec2(galley.size().x + 16.0, (galley.size().y + 6.0).max(22.0));
    let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
    if ui.is_rect_visible(rect) {
        ui.painter().rect(
            rect,
            CornerRadius::same(7),
            pal.selection_bg,
            Stroke::new(1.0, pal.border),
            egui::StrokeKind::Inside,
        );
        let text_pos = egui::pos2(
            rect.center().x - galley.size().x * 0.5,
            rect.center().y - galley.size().y * 0.5,
        );
        ui.painter().galley(text_pos, galley, pal.accent);
    }
}

/// Status pill badge with semantic fill and stroke colors.
pub fn status_pill(ui: &mut egui::Ui, pal: &UiPalette, label: &str, tone: BadgeTone) {
    let (col, fill, stroke) = match tone {
        BadgeTone::Accent => (pal.accent, pal.selection_bg, Stroke::new(1.0, pal.border)),
        BadgeTone::Warning => (
            pal.warning,
            Color32::from_rgba_unmultiplied(
                pal.warning.r(),
                pal.warning.g(),
                pal.warning.b(),
                if pal.is_light { 34 } else { 42 },
            ),
            Stroke::new(
                1.0,
                Color32::from_rgba_unmultiplied(pal.warning.r(), pal.warning.g(), pal.warning.b(), 160),
            ),
        ),
        BadgeTone::Muted => (pal.text_muted, pal.pill_bg, Stroke::new(1.0, pal.subtle_border)),
    };
    let galley = egui::WidgetText::from(RichText::new(label).size(11.5).strong().color(col))
        .into_galley(
            ui,
            Some(egui::TextWrapMode::Extend),
            f32::INFINITY,
            egui::FontSelection::Default,
        );
    let size = egui::vec2(galley.size().x + 18.0, (galley.size().y + 6.0).max(22.0));
    let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
    if ui.is_rect_visible(rect) {
        ui.painter().rect(
            rect,
            CornerRadius::same(10),
            fill,
            stroke,
            egui::StrokeKind::Inside,
        );
        let text_pos = egui::pos2(
            rect.center().x - galley.size().x * 0.5,
            rect.center().y - galley.size().y * 0.5,
        );
        ui.painter().galley(text_pos, galley, col);
    }
}

/// Split modal header bar: left badge + title, optional custom right badges, and crisp `×` close
/// button. Returns `true` when the close button is clicked.
pub fn modal_header_with_right(
    ui: &mut egui::Ui,
    pal: &UiPalette,
    badge: &str,
    title: &str,
    add_right_badges: impl FnOnce(&mut egui::Ui),
) -> bool {
    let mut close_clicked = false;
    ui.allocate_ui_with_layout(
        egui::vec2(ui.available_width(), 28.0),
        egui::Layout::left_to_right(egui::Align::Center),
        |ui| {
            accent_tag(ui, pal, badge);
            ui.add_space(2.0);
            ui.label(
                RichText::new(title)
                    .size(16.5)
                    .strong()
                    .color(pal.text_primary),
            );

            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let (close_rect, close_resp) =
                    ui.allocate_exact_size(egui::vec2(28.0, 28.0), egui::Sense::click());
                if ui.is_rect_visible(close_rect) {
                    let hovered = close_resp.hovered();
                    let stroke = if hovered {
                        Stroke::new(1.0, pal.accent)
                    } else {
                        Stroke::new(1.0, pal.subtle_border)
                    };
                    let fill = if hovered { pal.selection_bg } else { pal.pill_bg };
                    ui.painter().rect(
                        close_rect,
                        CornerRadius::same(8),
                        fill,
                        stroke,
                        egui::StrokeKind::Inside,
                    );
                    let c = close_rect.center();
                    let d = 4.25;
                    let x_col = if hovered { pal.accent } else { pal.text_primary };
                    ui.painter().line_segment(
                        [egui::pos2(c.x - d, c.y - d), egui::pos2(c.x + d, c.y + d)],
                        Stroke::new(1.6, x_col),
                    );
                    ui.painter().line_segment(
                        [egui::pos2(c.x - d, c.y + d), egui::pos2(c.x + d, c.y - d)],
                        Stroke::new(1.6, x_col),
                    );
                }
                if close_resp
                    .on_hover_text("Close [Esc]")
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .clicked()
                {
                    close_clicked = true;
                }
                ui.add_space(4.0);
                add_right_badges(ui);
            });
        },
    );
    ui.add_space(8.0);
    close_clicked
}

/// Split modal header bar with optional single status pill before the close button.
pub fn modal_header(
    ui: &mut egui::Ui,
    pal: &UiPalette,
    badge: &str,
    title: &str,
    status: Option<(&str, BadgeTone)>,
) -> bool {
    modal_header_with_right(ui, pal, badge, title, |ui| {
        if let Some((label, tone)) = status {
            status_pill(ui, pal, label, tone);
        }
    })
}

/// Recessed frosted card container matching `/python`'s code well.
pub fn recessed_card(
    ui: &mut egui::Ui,
    pal: &UiPalette,
    focused: bool,
    add_contents: impl FnOnce(&mut egui::Ui),
) {
    let stroke = if focused {
        Stroke::new(1.3, pal.accent)
    } else {
        Stroke::new(1.0, pal.subtle_border)
    };
    egui::Frame::NONE
        .fill(pal.recessed_bg)
        .stroke(stroke)
        .corner_radius(CornerRadius::same(10))
        .inner_margin(Margin::same(10))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add_contents(ui);
        });
}

/// Recessed card with a bold section title and optional subtitle.
pub fn section_card(
    ui: &mut egui::Ui,
    pal: &UiPalette,
    title: &str,
    subtitle: Option<&str>,
    add_contents: impl FnOnce(&mut egui::Ui),
) {
    recessed_card(ui, pal, false, |ui| {
        ui.label(RichText::new(title).size(13.0).strong().color(pal.text_primary));
        if let Some(sub) = subtitle {
            ui.label(RichText::new(sub).size(11.5).color(pal.text_muted));
        }
        ui.add_space(6.0);
        add_contents(ui);
    });
}

/// Elevated toolbar container matching `/python`'s file path strip.
pub fn toolbar_card(
    ui: &mut egui::Ui,
    pal: &UiPalette,
    add_contents: impl FnOnce(&mut egui::Ui),
) {
    egui::Frame::NONE
        .fill(pal.toolbar_bg)
        .stroke(Stroke::new(1.0, pal.subtle_border))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(Margin::symmetric(10, 6))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add_contents(ui);
        });
}

/// Rounded single-line text input with a live accent focus ring.
#[allow(clippy::too_many_arguments)]
pub fn styled_text_input(
    ui: &mut egui::Ui,
    pal: &UiPalette,
    id: egui::Id,
    buf: &mut String,
    hint: &str,
    desired_width: f32,
    monospace: bool,
    password: bool,
) -> egui::Response {
    let focused = ui.ctx().memory(|m| m.has_focus(id));
    let stroke = if focused {
        Stroke::new(1.3, pal.accent)
    } else {
        Stroke::new(1.0, pal.subtle_border)
    };
    let inner_w = if desired_width.is_infinite() {
        (ui.available_width() - 18.0).max(80.0)
    } else {
        desired_width.min((ui.available_width() - 18.0).max(60.0))
    };
    let frame_resp = egui::Frame::NONE
        .fill(pal.input_bg)
        .stroke(stroke)
        .corner_radius(CornerRadius::same(8))
        .inner_margin(Margin::symmetric(8, 5))
        .show(ui, |ui| {
            let mut te = egui::TextEdit::singleline(buf)
                .id(id)
                .frame(egui::Frame::NONE)
                .hint_text(hint)
                .password(password)
                .desired_width(inner_w);
            if monospace {
                te = te.font(egui::FontId::monospace(12.5));
            }
            ui.add(te)
        });
    frame_resp.inner
}

fn layout_pill_tab_galley(
    ui: &egui::Ui,
    label: &str,
    strong: bool,
    color: Color32,
) -> std::sync::Arc<egui::Galley> {
    let mut rt = RichText::new(label).size(12.5).color(color);
    if strong {
        rt = rt.strong();
    }
    egui::WidgetText::from(rt).into_galley(
        ui,
        Some(egui::TextWrapMode::Extend),
        f32::INFINITY,
        egui::FontSelection::Default,
    )
}

/// Computes the invariant pill tab width using strong font metrics so hover and selection
/// transitions never shift sibling tabs horizontally.
pub fn measure_pill_tab_width(ui: &egui::Ui, label: &str) -> f32 {
    let g = layout_pill_tab_galley(ui, label, true, Color32::WHITE);
    (g.size().x + 20.0).ceil()
}

/// Pill-style tab selector with fixed slot sizing so hover/selection never shifts siblings.
pub fn pill_tab_sized(
    ui: &mut egui::Ui,
    pal: &UiPalette,
    selected: bool,
    label: &str,
    fixed_width: Option<f32>,
) -> egui::Response {
    let w = fixed_width.unwrap_or_else(|| measure_pill_tab_width(ui, label));
    let h = 28.0;
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(w, h), egui::Sense::click());
    if ui.is_rect_visible(rect) {
        let hovered = resp.hovered();
        let (fill, stroke, text_col) = if selected {
            (pal.selection_bg, Stroke::new(1.0, pal.border), pal.text_primary)
        } else if hovered {
            (pal.pill_bg, Stroke::new(1.0, pal.accent), pal.text_primary)
        } else {
            (
                Color32::TRANSPARENT,
                Stroke::new(1.0, Color32::TRANSPARENT),
                pal.text_muted,
            )
        };
        ui.painter().rect(
            rect,
            CornerRadius::same(8),
            fill,
            stroke,
            egui::StrokeKind::Inside,
        );
        let galley = layout_pill_tab_galley(ui, label, selected, text_col);
        let text_pos = egui::pos2(
            rect.center().x - galley.size().x * 0.5,
            rect.center().y - galley.size().y * 0.5,
        );
        ui.painter().galley(text_pos, galley, text_col);
    }
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Pill-style tab selector button used in `/config` and segmented selectors.
pub fn pill_tab(ui: &mut egui::Ui, pal: &UiPalette, selected: bool, label: &str) -> egui::Response {
    pill_tab_sized(ui, pal, selected, label, None)
}

/// Styled button supporting an optional monospace keycap prefix and semantic tone.
pub fn action_button(
    ui: &mut egui::Ui,
    keycap: Option<&str>,
    label: &str,
    tone: ActionTone,
    pal: &UiPalette,
) -> egui::Response {
    let accent = pal.accent;
    let (fill, stroke, key_col, text_col) = match tone {
        ActionTone::Neutral => (
            pal.pill_bg,
            Stroke::new(1.0, pal.subtle_border),
            pal.text_muted,
            pal.text_primary,
        ),
        ActionTone::AccentOutline => (
            pal.selection_bg,
            Stroke::new(1.0, pal.border),
            accent,
            pal.text_primary,
        ),
        ActionTone::Primary => (
            pal.primary_fill,
            Stroke::new(1.0, accent),
            pal.primary_text,
            pal.primary_text,
        ),
        ActionTone::Danger => (
            Color32::from_rgba_unmultiplied(
                pal.danger.r(),
                pal.danger.g(),
                pal.danger.b(),
                if pal.is_light { 24 } else { 32 },
            ),
            Stroke::new(
                1.0,
                Color32::from_rgba_unmultiplied(pal.danger.r(), pal.danger.g(), pal.danger.b(), 140),
            ),
            pal.danger,
            pal.danger,
        ),
    };

    let mut job = egui::text::LayoutJob::default();
    if let Some(kc) = keycap {
        job.append(
            kc,
            0.0,
            egui::TextFormat {
                font_id: egui::FontId::monospace(11.5),
                color: key_col,
                ..Default::default()
            },
        );
        job.append("  ", 0.0, egui::TextFormat::default());
    }
    job.append(
        label,
        0.0,
        egui::TextFormat {
            font_id: egui::FontId::proportional(12.5),
            color: text_col,
            ..Default::default()
        },
    );

    let galley = ui.painter().layout_job(job);
    let size = egui::vec2(galley.size().x + 22.0, (galley.size().y + 10.0).max(28.0));
    let (rect, resp) = ui.allocate_exact_size(size, egui::Sense::click());
    if ui.is_rect_visible(rect) {
        let hovered = resp.hovered();
        let draw_stroke = if hovered && tone == ActionTone::Neutral {
            Stroke::new(1.0, accent)
        } else {
            stroke
        };
        let draw_fill = if hovered {
            match tone {
                ActionTone::Neutral => pal.toolbar_bg,
                ActionTone::AccentOutline => Color32::from_rgba_unmultiplied(
                    accent.r(),
                    accent.g(),
                    accent.b(),
                    if pal.is_light { 62 } else { 82 },
                ),
                ActionTone::Primary => Color32::from_rgba_unmultiplied(
                    accent.r(),
                    accent.g(),
                    accent.b(),
                    if pal.is_light { 84 } else { 104 },
                ),
                ActionTone::Danger => Color32::from_rgba_unmultiplied(
                    pal.danger.r(),
                    pal.danger.g(),
                    pal.danger.b(),
                    if pal.is_light { 42 } else { 52 },
                ),
            }
        } else {
            fill
        };
        ui.painter().rect(
            rect,
            CornerRadius::same(8),
            draw_fill,
            draw_stroke,
            egui::StrokeKind::Inside,
        );
        let text_pos = egui::pos2(
            rect.center().x - galley.size().x * 0.5,
            rect.center().y - galley.size().y * 0.5,
        );
        ui.painter().galley(text_pos, galley, text_col);
    }
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Keycap shortcut action button for modal footers (e.g. `^O Save`, `Esc Close`).
pub fn keycap_button(
    ui: &mut egui::Ui,
    keycap: &str,
    label: &str,
    tone: ActionTone,
    pal: &UiPalette,
) -> egui::Response {
    action_button(ui, Some(keycap), label, tone, pal)
}

/// Standard pill action button without a keycap prefix.
pub fn pill_button(
    ui: &mut egui::Ui,
    label: &str,
    tone: ActionTone,
    pal: &UiPalette,
) -> egui::Response {
    action_button(ui, None, label, tone, pal)
}

/// Returns true only when running on Linux X11.
pub fn is_x11_exclusive_available(display_server: DisplayServer) -> bool {
    display_server == DisplayServer::X11
}

/// Returns true only when running on macOS.
pub fn is_macos_exclusive_available(display_server: DisplayServer) -> bool {
    display_server == DisplayServer::MacOs
}

/// Wraps a platform-restricted feature block in `add_enabled_ui(enabled, ...)`. When `enabled` is
/// false, dims text and widget visuals cleanly across both dark and light themes, passes the
/// muted availability badge string (e.g. `"(X11 only)"` / `"(macOS only)"`), and attaches a
/// disabled hover explanation.
pub fn platform_gated_ui(
    ui: &mut egui::Ui,
    pal: &UiPalette,
    enabled: bool,
    unavailable_badge: &str,
    disabled_tooltip: &str,
    add_contents: impl FnOnce(&mut egui::Ui, &UiPalette, Option<&str>),
) {
    let mut gated_pal = *pal;
    if !enabled {
        gated_pal.text_primary = pal.text_subtle;
        gated_pal.text_muted = pal.text_subtle;
        gated_pal.warning = pal.text_subtle;
        gated_pal.accent = pal.text_subtle;
    }
    let resp = ui.add_enabled_ui(enabled, |ui| {
        if !enabled {
            ui.multiply_opacity(0.62);
            ui.visuals_mut().override_text_color = Some(pal.text_subtle);
            ui.visuals_mut().widgets.inactive.fg_stroke.color = pal.text_subtle;
            ui.visuals_mut().widgets.inactive.bg_fill = pal.recessed_bg;
            ui.visuals_mut().widgets.noninteractive.fg_stroke.color = pal.text_subtle;
        }
        add_contents(ui, &gated_pal, (!enabled).then_some(unavailable_badge));
    });
    if !enabled {
        resp.response.on_disabled_hover_text(disabled_tooltip);
    }
}

/// Unified modal footer bar with divider, left-aligned contextual stats/status, and
/// right-aligned action buttons.
pub fn modal_footer(
    ui: &mut egui::Ui,
    pal: &UiPalette,
    left_info: Option<&str>,
    status_msg: Option<&str>,
    add_buttons: impl FnOnce(&mut egui::Ui),
) {
    ui.add_space(6.0);
    ui.separator();
    ui.add_space(6.0);
    let row_h = if left_info.is_some() && status_msg.is_some() {
        34.0
    } else {
        28.0
    };
    ui.allocate_ui_with_layout(
        egui::vec2(ui.available_width(), row_h),
        egui::Layout::left_to_right(egui::Align::Center),
        |ui| {
            ui.vertical(|ui| {
                if let Some(info) = left_info {
                    ui.label(
                        RichText::new(info)
                            .monospace()
                            .size(11.5)
                            .color(pal.text_muted),
                    );
                }
                if let Some(msg) = status_msg {
                    ui.label(RichText::new(msg).size(11.5).color(pal.accent));
                }
            });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), add_buttons);
        },
    );
}

pub struct UiState {
    pub modal: ActiveModal,
    pub toast: Option<ToastState>,
    pub default_term_feedback: Option<Vec<String>>,
    pub inline_tab_rename: Option<(usize, String, bool)>,
    pub dragging_tab: Option<usize>,
    pub search_bar_rect: Option<egui::Rect>,
    pub password_prompt_rect: Option<egui::Rect>,
    last_style_key: Option<([u8; 3], [u8; 3], [u8; 3])>,
}

impl Default for UiState {
    fn default() -> Self {
        Self {
            modal: ActiveModal::None,
            toast: None,
            default_term_feedback: None,
            inline_tab_rename: None,
            dragging_tab: None,
            search_bar_rect: None,
            password_prompt_rect: None,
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
            .stroke(Stroke::new(1.1, pal.border))
            .corner_radius(CornerRadius::same(16))
            .inner_margin(Margin::same(18))
            .shadow(Shadow::NONE)
    }

    pub fn pill_frame(cfg: &Config) -> egui::Frame {
        let pal = UiPalette::from_config(cfg);
        egui::Frame::NONE
            .fill(pal.pill_bg)
            .stroke(Stroke::new(1.0, pal.border))
            .corner_radius(CornerRadius::same(11))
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
        is_file_drag_hovering: bool,
        search: Option<&mut SearchBarState>,
        window_border_radius: f32,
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
        self.search_bar_rect = None;
        self.password_prompt_rect = None;

        // 1) Top invisible drag bar + optional tab strip
        tab_bar::draw_top_bar(
            ctx,
            cfg,
            tabs,
            active_tab_idx,
            panes,
            is_pinned,
            &mut self.inline_tab_rename,
            &mut self.dragging_tab,
            &mut actions,
        );

        // Backdrop scrim behind centered modals
        if self.modal.is_open() {
            draw_modal_scrim(ctx, cfg, window_border_radius);
        }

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
            ActiveModal::Sftp(state) => {
                sftp_modal::draw(ctx, cfg, state, ssh_catalog, &mut actions);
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
            ActiveModal::CommandPalette(state) => {
                overlays::draw_command_palette(ctx, cfg, state, ssh_catalog, bookmarks, &mut actions);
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

        // 3) Floating search bar, drop overlay, scroll pill, "/" autocomplete & keyring prompt
        if !self.modal.is_open() {
            if is_file_drag_hovering {
                overlays::draw_file_drop_overlay(ctx, cfg, window_border_radius);
            }
            if let Some(search_state) = search {
                self.search_bar_rect = overlays::draw_search_bar(
                    ctx,
                    cfg,
                    search_state,
                    tab_bar::is_tab_bar_visible(cfg, tabs.len()),
                    &mut actions,
                );
            }
            if let Some(pane) = panes.get(&active_pane_id) {
                if !pane.has_frosty_view() && pane.term.grid().display_offset() > 0 {
                    overlays::draw_scroll_to_bottom_pill(
                        ctx,
                        cfg,
                        pane.unread_output_while_scrolled,
                        self.toast.is_some(),
                        &mut actions,
                    );
                }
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
                    self.password_prompt_rect = overlays::draw_password_autofill_prompt(
                        ctx,
                        cfg,
                        &pw.message,
                        tab_bar::is_tab_bar_visible(cfg, tabs.len()),
                    );
                }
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
            Stroke::new(1.0, accent),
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
            Stroke::new(1.0, Color32::WHITE),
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
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0, Color32::TRANSPARENT);
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0, fg_col);
    visuals.widgets.noninteractive.corner_radius = CornerRadius::same(8);
    visuals.widgets.noninteractive.expansion = 0.0;

    visuals.widgets.inactive.bg_fill = widget_bg;
    visuals.widgets.inactive.weak_bg_fill = widget_bg;
    visuals.widgets.inactive.bg_stroke = Stroke::new(1.0, pal.subtle_border);
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.0, fg_col);
    visuals.widgets.inactive.corner_radius = CornerRadius::same(8);
    visuals.widgets.inactive.expansion = 0.0;

    visuals.widgets.hovered.bg_fill = hover_bg;
    visuals.widgets.hovered.weak_bg_fill = hover_bg;
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.0, accent);
    visuals.widgets.hovered.fg_stroke = Stroke::new(1.0, fg_col);
    visuals.widgets.hovered.corner_radius = CornerRadius::same(8);
    visuals.widgets.hovered.expansion = 0.0;

    visuals.widgets.open.bg_fill = hover_bg;
    visuals.widgets.open.weak_bg_fill = hover_bg;
    visuals.widgets.open.bg_stroke = Stroke::new(1.0, accent);
    visuals.widgets.open.fg_stroke = Stroke::new(1.0, fg_col);
    visuals.widgets.open.corner_radius = CornerRadius::same(8);
    visuals.widgets.open.expansion = 0.0;

    visuals.widgets.active.bg_fill = active_fill;
    visuals.widgets.active.weak_bg_fill = active_fill;
    visuals.widgets.active.bg_stroke = active_stroke;
    visuals.widgets.active.fg_stroke = Stroke::new(1.0, fg_col);
    visuals.widgets.active.corner_radius = CornerRadius::same(8);
    visuals.widgets.active.expansion = 0.0;

    style.visuals = visuals;
    style.spacing.item_spacing = egui::vec2(8.0, 6.0);
    style.spacing.button_padding = egui::vec2(10.0, 5.0);
    ctx.set_style_of(egui::Theme::Dark, style.clone());
    ctx.set_style_of(egui::Theme::Light, style);
    ctx.set_theme(target_theme);
    ctx.options_mut(|opts| {
        opts.tessellation_options.feathering = true;
        opts.tessellation_options.feathering_size_in_pixels = 1.0;
        opts.tessellation_options.prerasterized_discs = false;
        opts.tessellation_options.bezier_tolerance = 0.05;
        opts.tessellation_options.round_text_to_pixels = true;
    });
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

#[cfg(test)]
mod ui_tests {
    use super::*;

    #[test]
    fn pill_tab_width_is_invariant_to_selection_state() {
        let ctx = egui::Context::default();
        let cfg = Config::default();
        let pal = UiPalette::from_config(&cfg);
        let mut w_unselected = 0.0_f32;
        let mut w_selected = 0.0_f32;
        let mut w_hovered_slot = 0.0_f32;

        let mut out = ctx.run_pass(egui::RawInput::default(), |c| {
            c.root_ui(|ui| {
                let r1 = pill_tab(ui, &pal, false, "Geometry & Effects");
                w_unselected = r1.rect.width();
                let r2 = pill_tab(ui, &pal, true, "Geometry & Effects");
                w_selected = r2.rect.width();
                let r3 = pill_tab_sized(ui, &pal, false, "Geometry & Effects", Some(136.0));
                w_hovered_slot = r3.rect.width();
            });
        });
        out.textures_delta.clear();

        assert!(w_unselected > 40.0);
        assert!(
            (w_unselected - w_selected).abs() < f32::EPSILON,
            "unselected={w_unselected}, selected={w_selected}"
        );
        assert!((w_hovered_slot - 136.0).abs() < f32::EPSILON);
    }

    #[test]
    fn platform_gating_predicates_match_display_server() {
        assert!(is_x11_exclusive_available(DisplayServer::X11));
        assert!(!is_x11_exclusive_available(DisplayServer::Wayland));
        assert!(!is_x11_exclusive_available(DisplayServer::MacOs));
        assert!(!is_x11_exclusive_available(DisplayServer::Other));

        assert!(is_macos_exclusive_available(DisplayServer::MacOs));
        assert!(!is_macos_exclusive_available(DisplayServer::X11));
        assert!(!is_macos_exclusive_available(DisplayServer::Wayland));
        assert!(!is_macos_exclusive_available(DisplayServer::Other));
    }
}
