use crate::config::{Config, TabBarMode};
use crate::terminal::{Pane, PaneId, Tab};
use crate::ui::{UiAction, UiPalette};
use egui::{Color32, CornerRadius, Margin, RichText, Sense, Stroke};
use std::collections::HashMap;

pub const TAB_BAR_HEIGHT_LOGICAL: f32 = 34.0;

pub fn is_tab_bar_visible(cfg: &Config, tab_count: usize) -> bool {
    tab_count > 1 || matches!(cfg.tab_bar_mode, TabBarMode::Always)
}

pub fn draw_top_bar(
    ctx: &egui::Context,
    cfg: &Config,
    tabs: &[Tab],
    active_tab_idx: usize,
    panes: &HashMap<PaneId, Pane>,
    is_pinned: bool,
    actions: &mut Vec<UiAction>,
) {
    let pal = UiPalette::from_config(cfg);
    let accent = pal.accent;

    if !is_tab_bar_visible(cfg, tabs.len()) {
        let strip_h = (cfg.inner_padding + cfg.inset_outline_offset + cfg.inset_outline_thickness)
            .clamp(10.0, 24.0);
        // Invisible top-edge drag strip so the borderless window can be dragged cleanly by its top edge.
        egui::Area::new(egui::Id::unique("top_drag_strip"))
            .fixed_pos(egui::pos2(0.0, 0.0))
            .order(egui::Order::Background)
            .show(ctx, |ui| {
                let width = ctx.viewport_rect().width();
                let (rect, resp) = ui.allocate_exact_size(
                    egui::vec2(width, strip_h),
                    Sense::click_and_drag(),
                );
                if resp.drag_started_by(egui::PointerButton::Primary) {
                    actions.push(UiAction::StartDragWindow);
                }
                let mut right_x = rect.right() - 18.0;
                if is_pinned {
                    right_x = paint_top_badge(ui, right_x, 8.0, "PIN", &pal) - 6.0;
                }
                if cfg.show_command_timer
                    && let Some(tab) = tabs.get(active_tab_idx)
                    && let Some(pane) = panes.get(&tab.active_pane)
                    && let Some(dur) = timer_label(pane)
                {
                    paint_top_badge(ui, right_x, 8.0, &dur, &pal);
                }
            });
        return;
    }

    let top_pad = (cfg.inset_outline_offset + cfg.inset_outline_thickness + 4.0).max(8.0);
    let side_pad = cfg.inner_padding.max(14.0);

    ctx.root_ui(|ui| {
        egui::Panel::top("frostyterm_tab_bar")
            .frame(
                egui::Frame::NONE
                    .fill(Color32::TRANSPARENT)
                    .inner_margin(Margin {
                        left: side_pad as i8,
                        right: side_pad as i8,
                        top: top_pad as i8,
                        bottom: 2,
                    }),
            )
            .show_separator_line(false)
            .show(ui, |ui| {
                let row_resp = ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;

                    for (idx, tab) in tabs.iter().enumerate() {
                        let is_active = idx == active_tab_idx;
                        let title = tab.display_title(panes);
                        let timer_str = if cfg.show_command_timer {
                            panes.get(&tab.active_pane).and_then(timer_label)
                        } else {
                            None
                        };
                        let label = if let Some(ts) = timer_str {
                            format!("{title} · {ts}")
                        } else {
                            title
                        };

                        let fill = if is_active {
                            pal.selection_bg
                        } else {
                            pal.toolbar_bg
                        };
                        let stroke = if is_active {
                            Stroke::new(1.1, pal.border)
                        } else {
                            Stroke::new(1.0, pal.subtle_border)
                        };

                        egui::Frame::NONE
                            .fill(fill)
                            .stroke(stroke)
                            .corner_radius(CornerRadius::same(9))
                            .inner_margin(Margin::symmetric(10, 4))
                            .show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = 4.0;
                                    let btn = ui.add(
                                        egui::Button::new(
                                            RichText::new(label)
                                                .size(12.0)
                                                .strong()
                                                .color(if is_active {
                                                    pal.text_primary
                                                } else {
                                                    pal.text_muted
                                                }),
                                        )
                                        .frame(false),
                                    );
                                    if btn.clicked() {
                                        actions.push(UiAction::SelectTab(idx));
                                    }
                                    if tabs.len() > 1 {
                                        let close_btn = ui.add(
                                            egui::Button::new(
                                                RichText::new("×")
                                                    .size(13.0)
                                                    .strong()
                                                    .color(if is_active {
                                                        pal.text_primary
                                                    } else {
                                                        pal.text_muted
                                                    }),
                                            )
                                            .frame(false),
                                        );
                                        if close_btn.on_hover_text("Close tab").clicked() {
                                            actions.push(UiAction::CloseTab(idx));
                                        }
                                    }
                                });
                            });
                    }

                    // New tab `+` pill
                    if ui
                        .add(
                            egui::Button::new(RichText::new("+").size(13.5).strong().color(accent))
                                .fill(pal.toolbar_bg)
                                .stroke(Stroke::new(1.0, pal.subtle_border))
                                .corner_radius(CornerRadius::same(9))
                                .min_size(egui::vec2(26.0, 24.0)),
                        )
                        .on_hover_text("New tab (/newtab)")
                        .clicked()
                    {
                        actions.push(UiAction::NewTab);
                    }

                    // Remaining space acts as invisible drag handle + optional status badge on the right
                    let avail = ui.available_size();
                    if avail.x > 8.0 {
                        let (drag_rect, drag_resp) =
                            ui.allocate_exact_size(egui::vec2(avail.x, 24.0), Sense::click_and_drag());
                        if drag_resp.drag_started_by(egui::PointerButton::Primary) {
                            actions.push(UiAction::StartDragWindow);
                        }
                        if is_pinned {
                            paint_top_badge(
                                ui,
                                drag_rect.right() - 2.0,
                                drag_rect.center().y - 9.0,
                                "PIN",
                                &pal,
                            );
                        }
                    }
                });

                if row_resp.response.drag_started_by(egui::PointerButton::Primary) {
                    actions.push(UiAction::StartDragWindow);
                }
            });
    });
}

fn paint_top_badge(ui: &egui::Ui, right_x: f32, top_y: f32, text: &str, pal: &UiPalette) -> f32 {
    let font = egui::FontId::monospace(10.5);
    let galley = ui
        .painter()
        .layout_no_wrap(text.to_string(), font, pal.accent);
    let pad_x = 7.0;
    let w = galley.size().x + pad_x * 2.0;
    let h = galley.size().y + 4.0;
    let rect = egui::Rect::from_min_size(egui::pos2(right_x - w, top_y), egui::vec2(w, h));
    ui.painter()
        .rect(rect, CornerRadius::same(7), pal.selection_bg, Stroke::new(1.0, pal.border), egui::StrokeKind::Inside);
    ui.painter()
        .galley(egui::pos2(rect.left() + pad_x, rect.top() + 2.0), galley, pal.accent);
    rect.left()
}

fn timer_label(pane: &Pane) -> Option<String> {
    if let Some(start) = pane.cmd_start {
        let secs = start.elapsed().as_secs_f32();
        if secs >= 0.5 {
            return Some(format!("{secs:.1}s"));
        }
    }
    pane.last_cmd_duration.map(|d| format!("{:.1}s", d.as_secs_f32()))
}
