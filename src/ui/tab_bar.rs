use crate::config::{Config, TabBarMode};
use crate::terminal::{Pane, PaneId, PaneNode, Tab};
use crate::ui::{UiAction, UiPalette};
use egui::{Color32, CornerRadius, Key, Margin, RichText, Sense, Stroke};
use std::collections::HashMap;

pub const TAB_BAR_HEIGHT_LOGICAL: f32 = 34.0;

pub fn is_tab_bar_visible(cfg: &Config, tab_count: usize) -> bool {
    tab_count > 1 || matches!(cfg.tab_bar_mode, TabBarMode::Always)
}

#[allow(clippy::too_many_arguments)]
pub fn draw_top_bar(
    ctx: &egui::Context,
    cfg: &Config,
    tabs: &[Tab],
    active_tab_idx: usize,
    panes: &HashMap<PaneId, Pane>,
    is_pinned: bool,
    inline_rename: &mut Option<(usize, String, bool)>,
    dragging_tab: &mut Option<usize>,
    actions: &mut Vec<UiAction>,
) {
    let pal = UiPalette::from_config(cfg);
    let accent = pal.accent;
    let active_tab = tabs.get(active_tab_idx);
    let is_zoomed = active_tab.is_some_and(|t| {
        t.zoomed_pane.is_some() && matches!(t.root, PaneNode::Split { .. })
    });
    let is_synced = active_tab.is_some_and(|t| {
        t.sync_input && matches!(t.root, PaneNode::Split { .. })
    });

    if !is_tab_bar_visible(cfg, tabs.len()) {
        *dragging_tab = None;
        *inline_rename = None;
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
                let center_y = rect.center().y;
                let mut right_x = rect.right() - 18.0;
                right_x = paint_status_badges(ui, right_x, center_y, is_pinned, is_zoomed, is_synced, &pal);
                if cfg.show_command_timer
                    && let Some(tab) = active_tab
                    && let Some(pane) = panes.get(&tab.active_pane)
                    && let Some(dur) = timer_label(pane)
                {
                    paint_top_badge(ui, right_x, center_y, &dur, &pal);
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
                let mut tab_rects: Vec<egui::Rect> = Vec::with_capacity(tabs.len());
                let row_resp = ui.allocate_ui_with_layout(
                    egui::vec2(ui.available_width(), 26.0),
                    egui::Layout::left_to_right(egui::Align::Center),
                    |ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;

                        for (idx, tab) in tabs.iter().enumerate() {
                            let is_active = idx == active_tab_idx;
                            let is_dragging = *dragging_tab == Some(idx);
                            let title = tab.display_title(panes);
                            let timer_str = if cfg.show_command_timer {
                                panes.get(&tab.active_pane).and_then(timer_label)
                            } else {
                                None
                            };
                            let label = if let Some(ts) = timer_str {
                                format!("{title} · {ts}")
                            } else {
                                title.clone()
                            };

                            let fill = if is_active || is_dragging {
                                pal.selection_bg
                            } else {
                                pal.toolbar_bg
                            };
                            let stroke = if is_active || is_dragging {
                                Stroke::new(1.0, pal.border)
                            } else {
                                Stroke::new(1.0, pal.subtle_border)
                            };

                            let frame_resp = egui::Frame::NONE
                                .fill(fill)
                                .stroke(stroke)
                                .corner_radius(CornerRadius::same(9))
                                .inner_margin(Margin::symmetric(10, 4))
                                .show(ui, |ui| {
                                    ui.with_layout(
                                        egui::Layout::left_to_right(egui::Align::Center),
                                        |ui| {
                                            ui.spacing_mut().item_spacing.x = 6.0;
                                            let editing_this = inline_rename
                                                .as_ref()
                                                .is_some_and(|(r_idx, _, _)| *r_idx == idx);
                                            if editing_this {
                                                if let Some((_, buf, needs_focus)) = inline_rename.as_mut() {
                                                    let te = ui.add(
                                                        egui::TextEdit::singleline(buf)
                                                            .desired_width(116.0)
                                                            .frame(egui::Frame::NONE)
                                                            .font(egui::FontId::proportional(12.0))
                                                            .text_color(pal.text_primary),
                                                    );
                                                    if *needs_focus {
                                                        te.request_focus();
                                                        *needs_focus = false;
                                                    }
                                                    if ctx.input(|i| i.key_pressed(Key::Escape)) {
                                                        *inline_rename = None;
                                                    } else if (te.has_focus()
                                                        && ctx.input(|i| i.key_pressed(Key::Enter)))
                                                        || te.lost_focus()
                                                    {
                                                        let name = buf.trim().to_string();
                                                        actions.push(UiAction::RenameTabAt { idx, name });
                                                        *inline_rename = None;
                                                    }
                                                }
                                            } else {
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
                                                    .frame(false)
                                                    .sense(Sense::click_and_drag()),
                                                );
                                                if btn.double_clicked() {
                                                    *dragging_tab = None;
                                                    *inline_rename = Some((idx, title, true));
                                                } else if btn.middle_clicked() {
                                                    actions.push(UiAction::CloseTab(idx));
                                                } else if btn.clicked() {
                                                    actions.push(UiAction::SelectTab(idx));
                                                }
                                                if btn.drag_started_by(egui::PointerButton::Primary) {
                                                    *dragging_tab = Some(idx);
                                                }
                                            }
                                            if tabs.len() > 1 {
                                                let (cr, close_resp) = ui.allocate_exact_size(
                                                    egui::vec2(14.0, 14.0),
                                                    Sense::click(),
                                                );
                                                if ui.is_rect_visible(cr) {
                                                    let x_col = if close_resp.hovered() {
                                                        pal.accent
                                                    } else if is_active {
                                                        pal.text_primary
                                                    } else {
                                                        pal.text_muted
                                                    };
                                                    let c = cr.center();
                                                    let d = 3.2;
                                                    ui.painter().line_segment(
                                                        [egui::pos2(c.x - d, c.y - d), egui::pos2(c.x + d, c.y + d)],
                                                        Stroke::new(1.4, x_col),
                                                    );
                                                    ui.painter().line_segment(
                                                        [egui::pos2(c.x - d, c.y + d), egui::pos2(c.x + d, c.y - d)],
                                                        Stroke::new(1.4, x_col),
                                                    );
                                                }
                                                if close_resp
                                                    .on_hover_text("Close tab")
                                                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                                                    .clicked()
                                                {
                                                    actions.push(UiAction::CloseTab(idx));
                                                }
                                            }
                                        },
                                    );
                                });
                            tab_rects.push(frame_resp.response.rect);
                        }

                        // New tab `+` pill with centered cross
                        let (plus_rect, plus_resp) =
                            ui.allocate_exact_size(egui::vec2(26.0, 26.0), Sense::click());
                        if ui.is_rect_visible(plus_rect) {
                            let hovered = plus_resp.hovered();
                            ui.painter().rect(
                                plus_rect,
                                CornerRadius::same(9),
                                if hovered { pal.selection_bg } else { pal.toolbar_bg },
                                Stroke::new(1.0, if hovered { pal.accent } else { pal.subtle_border }),
                                egui::StrokeKind::Inside,
                            );
                            let c = plus_rect.center();
                            let d = 4.5;
                            ui.painter().line_segment(
                                [egui::pos2(c.x - d, c.y), egui::pos2(c.x + d, c.y)],
                                Stroke::new(1.6, accent),
                            );
                            ui.painter().line_segment(
                                [egui::pos2(c.x, c.y - d), egui::pos2(c.x, c.y + d)],
                                Stroke::new(1.6, accent),
                            );
                        }
                        if plus_resp
                            .on_hover_text("New tab (/newtab)")
                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                            .clicked()
                        {
                            actions.push(UiAction::NewTab);
                        }

                        // Remaining space acts as invisible drag handle + status badges on the right
                        let avail = ui.available_size();
                        if avail.x > 8.0 {
                            let (drag_rect, drag_resp) = ui.allocate_exact_size(
                                egui::vec2(avail.x, 26.0),
                                Sense::click_and_drag(),
                            );
                            if dragging_tab.is_none()
                                && drag_resp.drag_started_by(egui::PointerButton::Primary)
                            {
                                actions.push(UiAction::StartDragWindow);
                            }
                            paint_status_badges(
                                ui,
                                drag_rect.right() - 2.0,
                                drag_rect.center().y,
                                is_pinned,
                                is_zoomed,
                                is_synced,
                                &pal,
                            );
                        }
                    },
                );

                // Drag-to-reorder across neighboring tab centers
                if let Some(drag_idx) = *dragging_tab {
                    let still_down = ctx.input(|i| i.pointer.primary_down());
                    if !still_down || drag_idx >= tab_rects.len() {
                        *dragging_tab = None;
                    } else if let Some(pos) = ctx.pointer_interact_pos() {
                        if drag_idx > 0 && pos.x < tab_rects[drag_idx - 1].center().x {
                            actions.push(UiAction::ReorderTab {
                                from: drag_idx,
                                to: drag_idx - 1,
                            });
                            *dragging_tab = Some(drag_idx - 1);
                        } else if drag_idx + 1 < tab_rects.len()
                            && pos.x > tab_rects[drag_idx + 1].center().x
                        {
                            actions.push(UiAction::ReorderTab {
                                from: drag_idx,
                                to: drag_idx + 1,
                            });
                            *dragging_tab = Some(drag_idx + 1);
                        }
                    }
                } else if row_resp.response.drag_started_by(egui::PointerButton::Primary) {
                    actions.push(UiAction::StartDragWindow);
                }
            });
    });
}

fn paint_status_badges(
    ui: &egui::Ui,
    mut right_x: f32,
    center_y: f32,
    is_pinned: bool,
    is_zoomed: bool,
    is_synced: bool,
    pal: &UiPalette,
) -> f32 {
    if is_pinned {
        right_x = paint_top_badge(ui, right_x, center_y, "PIN", pal) - 6.0;
    }
    if is_zoomed {
        right_x = paint_top_badge(ui, right_x, center_y, "ZOOM", pal) - 6.0;
    }
    if is_synced {
        right_x = paint_top_badge(ui, right_x, center_y, "SYNC", pal) - 6.0;
    }
    right_x
}

fn paint_top_badge(
    ui: &egui::Ui,
    right_x: f32,
    center_y: f32,
    text: &str,
    pal: &UiPalette,
) -> f32 {
    let font = egui::FontId::monospace(10.5);
    let galley = ui
        .painter()
        .layout_no_wrap(text.to_string(), font, pal.accent);
    let pad_x = 7.0;
    let w = galley.size().x + pad_x * 2.0;
    let h = (galley.size().y + 4.0).max(18.0);
    let y = (center_y - h * 0.5).max(3.0).round();
    let rect = egui::Rect::from_min_size(egui::pos2(right_x - w, y), egui::vec2(w, h));
    ui.painter().rect(
        rect,
        CornerRadius::same(7),
        pal.selection_bg,
        Stroke::new(1.0, pal.border),
        egui::StrokeKind::Inside,
    );
    let text_pos = egui::pos2(rect.left() + pad_x, rect.center().y - galley.size().y * 0.5);
    ui.painter().galley(text_pos, galley, pal.accent);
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
