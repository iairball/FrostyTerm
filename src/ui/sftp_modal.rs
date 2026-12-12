use std::collections::BTreeSet;
use std::path::PathBuf;

use egui::{CornerRadius, Key, RichText, Stroke};

use crate::config::Config;
use crate::system::keyring::{SshCatalog, SshHost};
use crate::system::sftp_client::{
    SftpBatchItem, SftpEntry, SftpSessionHandle, format_bytes, is_entry_visible, list_local,
    local_parent_path, remote_join_path, remote_parent_path,
};
use crate::ui::{
    ActionTone, BadgeTone, UiAction, UiPalette, UiState, keycap_button, modal_header_with_right,
    modal_shell, pill_button, status_pill, styled_text_input,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SftpFocusPane {
    Local,
    Remote,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PaneSelection {
    pub selected: BTreeSet<String>,
    pub anchor_idx: Option<usize>,
}

impl PaneSelection {
    pub fn clear(&mut self) {
        self.selected.clear();
        self.anchor_idx = None;
    }

    pub fn is_selected(&self, name: &str) -> bool {
        self.selected.contains(name)
    }

    pub fn len(&self) -> usize {
        self.selected.len()
    }

    pub fn handle_click(
        &mut self,
        visible_names: &[&str],
        idx: usize,
        shift: bool,
        toggle_mod: bool,
    ) {
        if idx >= visible_names.len() {
            return;
        }
        if shift {
            let anchor = self
                .anchor_idx
                .unwrap_or(0)
                .min(visible_names.len().saturating_sub(1));
            let (lo, hi) = if anchor <= idx {
                (anchor, idx)
            } else {
                (idx, anchor)
            };
            self.selected.clear();
            for &name in &visible_names[lo..=hi] {
                self.selected.insert(name.to_string());
            }
            if self.anchor_idx.is_none() {
                self.anchor_idx = Some(anchor);
            }
        } else if toggle_mod {
            let name = visible_names[idx];
            if !self.selected.remove(name) {
                self.selected.insert(name.to_string());
            }
            self.anchor_idx = Some(idx);
        } else {
            self.selected.clear();
            self.selected.insert(visible_names[idx].to_string());
            self.anchor_idx = Some(idx);
        }
    }

    pub fn select_all(&mut self, visible_names: &[&str]) {
        self.selected.clear();
        for &name in visible_names {
            self.selected.insert(name.to_string());
        }
        self.anchor_idx = (!visible_names.is_empty()).then_some(0);
    }

    pub fn prune(&mut self, visible_names: &[&str]) {
        self.selected
            .retain(|name| visible_names.contains(&name.as_str()));
        if self.selected.is_empty() {
            self.anchor_idx = None;
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SftpDragPayload {
    pub source: SftpFocusPane,
    pub items: Vec<SftpBatchItem>,
}

pub fn resolve_drag_items<F>(
    selection: &mut PaneSelection,
    visible_entries: &[&SftpEntry],
    dragged_idx: usize,
    make_item: F,
) -> Vec<SftpBatchItem>
where
    F: Fn(&SftpEntry) -> SftpBatchItem,
{
    let Some(dragged) = visible_entries.get(dragged_idx) else {
        return Vec::new();
    };
    if selection.is_selected(&dragged.name) {
        visible_entries
            .iter()
            .filter(|e| selection.is_selected(&e.name))
            .map(|e| make_item(e))
            .collect()
    } else {
        selection.selected.clear();
        selection.selected.insert(dragged.name.clone());
        selection.anchor_idx = Some(dragged_idx);
        vec![make_item(dragged)]
    }
}

#[derive(Debug, Clone)]
pub enum SftpAction {
    SelectHost {
        host_id: String,
    },
    RefreshRemote {
        dir: String,
    },
    UploadBatch {
        items: Vec<SftpBatchItem>,
        remote_dir: String,
    },
    DownloadBatch {
        items: Vec<SftpBatchItem>,
        local_dir: PathBuf,
    },
    MkdirRemote {
        parent_dir: String,
        folder_name: String,
    },
    DeleteBatch {
        items: Vec<SftpBatchItem>,
        parent_dir: String,
    },
    PickLocalFolder {
        current_dir: PathBuf,
    },
}

pub struct SftpModalState {
    pub host_id: Option<String>,
    pub session: Option<SftpSessionHandle>,
    pub local_dir: PathBuf,
    pub local_path_input: String,
    pub local_entries: Vec<SftpEntry>,
    pub local_selection: PaneSelection,
    pub remote_dir: String,
    pub remote_path_input: String,
    pub remote_entries: Vec<SftpEntry>,
    pub remote_selection: PaneSelection,
    pub new_folder_name: String,
    pub show_hidden: bool,
    pub active_pane: SftpFocusPane,
    pub drag_payload: Option<SftpDragPayload>,
    pub busy: bool,
    pub connected: bool,
    pub status_msg: Option<String>,
    pub status_is_error: bool,
}

impl SftpModalState {
    pub fn new(cfg: &Config, host: Option<&SshHost>, remote_override: Option<&str>) -> Self {
        let preferred_local = cfg.resolved_sftp_local_dir();
        let (local_dir, local_entries, local_err) = match list_local(&preferred_local) {
            Ok((resolved, entries)) => (resolved, entries, None),
            Err(err) => {
                let fallback = PathBuf::from("/");
                match list_local(&fallback) {
                    Ok((resolved, entries)) => (
                        resolved,
                        entries,
                        Some(format!("{err} (opened / instead)")),
                    ),
                    Err(_) => (preferred_local, Vec::new(), Some(err)),
                }
            }
        };
        let local_path_input = local_dir.to_string_lossy().to_string();

        let remote_dir = remote_override
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string)
            .or_else(|| {
                host.map(|h| h.sftp_remote_dir.trim())
                    .filter(|s| !s.is_empty())
                    .map(ToString::to_string)
            })
            .unwrap_or_else(|| cfg.resolved_sftp_remote_dir());

        let (busy, status_msg, status_is_error) = if let Some(err) = local_err {
            (host.is_some(), Some(err), true)
        } else if let Some(h) = host {
            (
                true,
                Some(format!("Connecting to {}...", h.display_target())),
                false,
            )
        } else {
            (
                false,
                Some("Select a saved SSH host on the right to browse remote files.".to_string()),
                false,
            )
        };

        Self {
            host_id: host.map(|h| h.id.clone()),
            session: None,
            local_dir,
            local_path_input,
            local_entries,
            local_selection: PaneSelection::default(),
            remote_path_input: remote_dir.clone(),
            remote_dir,
            remote_entries: Vec::new(),
            remote_selection: PaneSelection::default(),
            new_folder_name: String::new(),
            show_hidden: cfg.sftp_show_hidden,
            active_pane: SftpFocusPane::Local,
            drag_payload: None,
            busy,
            connected: false,
            status_msg,
            status_is_error,
        }
    }

    pub fn refresh_local(&mut self, dir: PathBuf) {
        match list_local(&dir) {
            Ok((resolved, entries)) => {
                self.local_dir = resolved;
                self.local_path_input = self.local_dir.to_string_lossy().to_string();
                self.local_entries = entries;
                self.local_selection.clear();
                self.status_is_error = false;
            }
            Err(err) => {
                self.status_msg = Some(err);
                self.status_is_error = true;
            }
        }
    }

    pub fn visible_local_entries(&self) -> Vec<&SftpEntry> {
        self.local_entries
            .iter()
            .filter(|e| is_entry_visible(e, self.show_hidden))
            .collect()
    }

    pub fn visible_remote_entries(&self) -> Vec<&SftpEntry> {
        self.remote_entries
            .iter()
            .filter(|e| is_entry_visible(e, self.show_hidden))
            .collect()
    }

    pub fn selected_local_items(&self) -> Vec<SftpBatchItem> {
        self.visible_local_entries()
            .into_iter()
            .filter(|e| self.local_selection.is_selected(&e.name))
            .map(|e| SftpBatchItem {
                name: e.name.clone(),
                is_dir: e.is_dir,
                local_path: self.local_dir.join(&e.name),
                remote_path: String::new(),
            })
            .collect()
    }

    pub fn selected_remote_items(&self) -> Vec<SftpBatchItem> {
        self.visible_remote_entries()
            .into_iter()
            .filter(|e| self.remote_selection.is_selected(&e.name))
            .map(|e| SftpBatchItem {
                name: e.name.clone(),
                is_dir: e.is_dir,
                local_path: PathBuf::new(),
                remote_path: remote_join_path(&self.remote_dir, &e.name),
            })
            .collect()
    }
}

pub fn draw(
    ctx: &egui::Context,
    cfg: &Config,
    state: &mut SftpModalState,
    ssh_catalog: &SshCatalog,
    actions: &mut Vec<UiAction>,
) {
    if ctx.input(|i| i.key_pressed(Key::Escape)) {
        if state.drag_payload.is_some() {
            state.drag_payload = None;
        } else {
            actions.push(UiAction::CloseModal);
        }
        return;
    }

    let selected_host = state
        .host_id
        .as_deref()
        .and_then(|id| ssh_catalog.hosts.iter().find(|h| h.id == id))
        .cloned();

    // Ctrl+A / Cmd+A selects all visible entries in the active pane when no input is focused.
    if !ctx.egui_wants_keyboard_input() {
        let select_all = ctx.input(|i| i.modifiers.command && i.key_pressed(Key::A));
        if select_all {
            match state.active_pane {
                SftpFocusPane::Local => {
                    let names: Vec<String> = state
                        .visible_local_entries()
                        .into_iter()
                        .map(|e| e.name.clone())
                        .collect();
                    let refs: Vec<&str> = names.iter().map(String::as_str).collect();
                    state.local_selection.select_all(&refs);
                }
                SftpFocusPane::Remote => {
                    let names: Vec<String> = state
                        .visible_remote_entries()
                        .into_iter()
                        .map(|e| e.name.clone())
                        .collect();
                    let refs: Vec<&str> = names.iter().map(String::as_str).collect();
                    state.remote_selection.select_all(&refs);
                }
            }
        }
    }

    // Enter triggers batch upload/download when no text input is currently focused.
    if !ctx.egui_wants_keyboard_input() && !state.busy && selected_host.is_some() {
        let enter_pressed = ctx.input(|i| i.key_pressed(Key::Enter));
        if enter_pressed {
            match state.active_pane {
                SftpFocusPane::Local => {
                    let items = state.selected_local_items();
                    if !items.is_empty() {
                        actions.push(UiAction::Sftp(SftpAction::UploadBatch {
                            items,
                            remote_dir: state.remote_dir.clone(),
                        }));
                    }
                }
                SftpFocusPane::Remote => {
                    let items = state.selected_remote_items();
                    if !items.is_empty() {
                        actions.push(UiAction::Sftp(SftpAction::DownloadBatch {
                            items,
                            local_dir: state.local_dir.clone(),
                        }));
                    }
                }
            }
        }
    }

    let pal = &UiPalette::from_config(cfg);
    let mut local_card_rect: Option<egui::Rect> = None;
    let mut remote_card_rect: Option<egui::Rect> = None;
    let mut hovered_local_dir: Option<PathBuf> = None;
    let mut hovered_remote_dir: Option<String> = None;

    modal_shell(
        ctx,
        UiState::frosted_frame(cfg),
        "SFTP File Browser",
        [980.0, 650.0],
        |ui| {
            let right_badge_text = if state.busy {
                "Transferring / Syncing...".to_string()
            } else if let Some(ref host) = selected_host {
                if state.connected {
                    format!("Connected: {}", host.display_target())
                } else {
                    format!("Host: {}", host.display_target())
                }
            } else {
                "No Host Selected".to_string()
            };
            let right_badge_tone = if state.connected && !state.busy {
                BadgeTone::Accent
            } else {
                BadgeTone::Muted
            };

            if modal_header_with_right(
                ui,
                pal,
                "SFTP",
                "Two-Pane SFTP Browser",
                |ui| {
                    status_pill(ui, pal, &right_badge_text, right_badge_tone);
                    if draw_fixed_hidden_toggle(ui, pal, state.show_hidden).clicked() {
                        state.show_hidden = !state.show_hidden;
                        let lnames: Vec<String> = state
                            .visible_local_entries()
                            .into_iter()
                            .map(|e| e.name.clone())
                            .collect();
                        let lrefs: Vec<&str> = lnames.iter().map(String::as_str).collect();
                        state.local_selection.prune(&lrefs);

                        let rnames: Vec<String> = state
                            .visible_remote_entries()
                            .into_iter()
                            .map(|e| e.name.clone())
                            .collect();
                        let rrefs: Vec<&str> = rnames.iter().map(String::as_str).collect();
                        state.remote_selection.prune(&rrefs);

                        actions.push(UiAction::SetSftpShowHidden(state.show_hidden));
                    }
                },
            ) {
                actions.push(UiAction::CloseModal);
            }

            ui.add_space(2.0);
            let content_h = (ui.available_height() - 94.0).max(200.0);
            let col_gap = 12.0;
            let col_w = ((ui.available_width() - col_gap) * 0.5).floor().max(180.0);
            ui.allocate_ui_with_layout(
                egui::vec2(ui.available_width(), content_h),
                egui::Layout::left_to_right(egui::Align::TOP),
                |ui| {
                    ui.spacing_mut().item_spacing.x = 0.0;
                    ui.allocate_ui_with_layout(
                        egui::vec2(col_w, content_h),
                        egui::Layout::top_down(egui::Align::LEFT),
                        |ui| {
                            let (l_rect, l_hover) =
                                draw_local_pane(ui, pal, state, content_h, actions);
                            local_card_rect = Some(l_rect);
                            hovered_local_dir = l_hover;
                        },
                    );
                    ui.add_space(col_gap);
                    ui.allocate_ui_with_layout(
                        egui::vec2(col_w, content_h),
                        egui::Layout::top_down(egui::Align::LEFT),
                        |ui| {
                            let (r_rect, r_hover) = draw_remote_pane(
                                ui,
                                pal,
                                state,
                                ssh_catalog,
                                selected_host.as_ref(),
                                content_h,
                                actions,
                            );
                            remote_card_rect = Some(r_rect);
                            hovered_remote_dir = r_hover;
                        },
                    );
                },
            );

            ui.add_space(10.0);
            ui.allocate_ui_with_layout(
                egui::vec2(ui.available_width(), 30.0),
                egui::Layout::left_to_right(egui::Align::Center),
                |ui| {
                    let local_count = state.local_selection.len();
                    let remote_count = state.remote_selection.len();
                    let can_upload =
                        !state.busy && selected_host.is_some() && local_count > 0;
                    let can_download =
                        !state.busy && selected_host.is_some() && remote_count > 0;

                    let upload_label = if local_count > 1 {
                        format!("Upload ({local_count}) ->")
                    } else {
                        "Upload ->".to_string()
                    };
                    let download_label = if remote_count > 1 {
                        format!("<- Download ({remote_count})")
                    } else {
                        "<- Download".to_string()
                    };

                    ui.add_enabled_ui(can_upload, |ui| {
                        if pill_button(ui, &upload_label, ActionTone::Primary, pal).clicked() {
                            let items = state.selected_local_items();
                            if !items.is_empty() {
                                actions.push(UiAction::Sftp(SftpAction::UploadBatch {
                                    items,
                                    remote_dir: state.remote_dir.clone(),
                                }));
                            }
                        }
                    });

                    ui.add_enabled_ui(can_download, |ui| {
                        if pill_button(ui, &download_label, ActionTone::AccentOutline, pal)
                            .clicked()
                        {
                            let items = state.selected_remote_items();
                            if !items.is_empty() {
                                actions.push(UiAction::Sftp(SftpAction::DownloadBatch {
                                    items,
                                    local_dir: state.local_dir.clone(),
                                }));
                            }
                        }
                    });

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if let Some(msg) = state.status_msg.as_deref() {
                            let color = if state.status_is_error {
                                pal.danger
                            } else if state.busy {
                                pal.accent
                            } else {
                                pal.text_muted
                            };
                            ui.add(
                                egui::Label::new(RichText::new(msg).size(11.5).color(color))
                                    .truncate(),
                            );
                        }
                    });
                },
            );

            ui.add_space(8.0);
            ui.separator();
            ui.add_space(8.0);
            let footer_hint = if cfg!(target_os = "macos") {
                "Double-click open · Shift/Cmd+Click select · Drag or Enter transfer"
            } else {
                "Double-click open · Shift/Ctrl+Click select · Drag or Enter transfer"
            };
            ui.allocate_ui_with_layout(
                egui::vec2(ui.available_width(), 28.0),
                egui::Layout::left_to_right(egui::Align::Center),
                |ui| {
                    ui.label(
                        RichText::new(footer_hint)
                            .monospace()
                            .size(11.5)
                            .color(pal.text_muted),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if keycap_button(ui, "Esc", "Close", ActionTone::Neutral, pal).clicked() {
                            actions.push(UiAction::CloseModal);
                        }
                    });
                },
            );
        },
    );

    // Drag overlay & drop handling
    if let Some(ref payload) = state.drag_payload {
        let pointer_pos = ctx.input(|i| i.pointer.interact_pos());
        let target_pane = pointer_pos.and_then(|pos| match payload.source {
            SftpFocusPane::Local
                if remote_card_rect.is_some_and(|r| r.contains(pos)) =>
            {
                Some(SftpFocusPane::Remote)
            }
            SftpFocusPane::Remote
                if local_card_rect.is_some_and(|r| r.contains(pos)) =>
            {
                Some(SftpFocusPane::Local)
            }
            _ => None,
        });

        if let Some(pos) = pointer_pos {
            let count = payload.items.len();
            let dir_label = match payload.source {
                SftpFocusPane::Local => "-> Remote",
                SftpFocusPane::Remote => "-> Local",
            };
            let pill_text = if count == 1 {
                format!("{} {dir_label}", payload.items[0].name)
            } else {
                format!("{count} items {dir_label}")
            };

            egui::Area::new(egui::Id::unique("sftp_drag_ghost"))
                .fixed_pos(pos + egui::vec2(14.0, 14.0))
                .order(egui::Order::Tooltip)
                .interactable(false)
                .show(ctx, |ui| {
                    egui::Frame::NONE
                        .fill(pal.card_bg)
                        .stroke(Stroke::new(1.2, pal.accent))
                        .corner_radius(CornerRadius::same(14))
                        .inner_margin(egui::Margin::symmetric(10, 5))
                        .show(ui, |ui| {
                            ui.label(
                                RichText::new(pill_text)
                                    .size(12.0)
                                    .strong()
                                    .color(pal.text_primary),
                            );
                        });
                });
        }

        if ctx.input(|i| i.pointer.any_released()) {
            let payload = state.drag_payload.take();
            if let (Some(payload), Some(dest)) = (payload, target_pane)
                && !state.busy
                && selected_host.is_some()
            {
                match (payload.source, dest) {
                    (SftpFocusPane::Local, SftpFocusPane::Remote) => {
                        let remote_dir =
                            hovered_remote_dir.unwrap_or_else(|| state.remote_dir.clone());
                        actions.push(UiAction::Sftp(SftpAction::UploadBatch {
                            items: payload.items,
                            remote_dir,
                        }));
                    }
                    (SftpFocusPane::Remote, SftpFocusPane::Local) => {
                        let local_dir =
                            hovered_local_dir.unwrap_or_else(|| state.local_dir.clone());
                        actions.push(UiAction::Sftp(SftpAction::DownloadBatch {
                            items: payload.items,
                            local_dir,
                        }));
                    }
                    _ => {}
                }
            }
        }
    }
}

fn draw_fixed_hidden_toggle(
    ui: &mut egui::Ui,
    pal: &UiPalette,
    show_hidden: bool,
) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(78.0, 22.0), egui::Sense::click());
    if ui.is_rect_visible(rect) {
        let hovered = resp.hovered();
        let (fill, stroke, text_col) = if show_hidden {
            (
                pal.selection_bg,
                Stroke::new(1.0, pal.accent),
                pal.accent,
            )
        } else if hovered {
            (
                pal.pill_bg,
                Stroke::new(1.0, pal.border),
                pal.text_primary,
            )
        } else {
            (
                pal.pill_bg,
                Stroke::new(1.0, pal.subtle_border),
                pal.text_muted,
            )
        };
        ui.painter()
            .rect(rect, CornerRadius::same(10), fill, stroke, egui::StrokeKind::Inside);
        let galley = ui.painter().layout_no_wrap(
            ".* Hidden".to_string(),
            egui::FontId::proportional(11.5),
            text_col,
        );
        let pos = egui::pos2(
            rect.center().x - galley.size().x * 0.5,
            rect.center().y - galley.size().y * 0.5,
        );
        ui.painter().galley(pos, galley, text_col);
    }
    resp.on_hover_text("Toggle hidden dotfiles (.*)")
}

fn draw_local_pane(
    ui: &mut egui::Ui,
    pal: &UiPalette,
    state: &mut SftpModalState,
    pane_h: f32,
    actions: &mut Vec<UiAction>,
) -> (egui::Rect, Option<PathBuf>) {
    let is_drop_target = state
        .drag_payload
        .as_ref()
        .is_some_and(|p| p.source == SftpFocusPane::Remote);
    let pointer_pos = ui.input(|i| i.pointer.interact_pos());

    let mut card_rect = ui.available_rect_before_wrap();
    let mut hovered_folder: Option<PathBuf> = None;

    let frame_resp = egui::Frame::NONE
        .fill(pal.recessed_bg)
        .stroke(Stroke::new(
            if state.active_pane == SftpFocusPane::Local || is_drop_target {
                1.3
            } else {
                1.0
            },
            if (is_drop_target && pointer_pos.is_some_and(|p| card_rect.contains(p)))
                || state.active_pane == SftpFocusPane::Local
            {
                pal.accent
            } else {
                pal.subtle_border
            },
        ))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(egui::Margin::same(12))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.set_min_height((pane_h - 24.0).max(160.0));

            ui.horizontal(|ui| {
                ui.label(
                    RichText::new("Local PC")
                        .size(13.0)
                        .strong()
                        .color(pal.text_primary),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if pill_button(ui, "Browse...", ActionTone::Neutral, pal).clicked() {
                        actions.push(UiAction::Sftp(SftpAction::PickLocalFolder {
                            current_dir: state.local_dir.clone(),
                        }));
                    }
                    if pill_button(ui, "Refresh", ActionTone::Neutral, pal).clicked() {
                        let dir = state.local_dir.clone();
                        state.refresh_local(dir);
                    }
                });
            });

            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if pill_button(ui, "Up", ActionTone::Neutral, pal).clicked() {
                    let parent = local_parent_path(&state.local_dir);
                    state.refresh_local(parent);
                    state.active_pane = SftpFocusPane::Local;
                }
                let resp = styled_text_input(
                    ui,
                    pal,
                    egui::Id::unique("sftp_local_path"),
                    &mut state.local_path_input,
                    "/home/user",
                    f32::INFINITY,
                    true,
                    false,
                );
                if resp.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                    let entered = crate::ui::overlays::expand_tilde(&state.local_path_input);
                    state.refresh_local(PathBuf::from(entered));
                    state.active_pane = SftpFocusPane::Local;
                }
            });

            ui.add_space(8.0);
            let list_h = (ui.available_height() - 4.0).max(100.0);
            let visible: Vec<SftpEntry> = state
                .visible_local_entries()
                .into_iter()
                .cloned()
                .collect();
            let visible_refs: Vec<&SftpEntry> = visible.iter().collect();
            let visible_names: Vec<&str> = visible.iter().map(|e| e.name.as_str()).collect();
            let mut navigate_into: Option<PathBuf> = None;

            let (shift_held, cmd_held) =
                ui.input(|i| (i.modifiers.shift, i.modifiers.command));
            let drag_moved_enough = ui.input(|i| {
                i.pointer
                    .press_origin()
                    .zip(i.pointer.interact_pos())
                    .is_some_and(|(o, p)| o.distance(p) >= 5.0)
            });

            egui::ScrollArea::vertical()
                .id_salt("sftp_local_entries")
                .min_scrolled_height(list_h)
                .max_height(list_h)
                .show(ui, |ui| {
                    egui::Frame::NONE
                        .inner_margin(egui::Margin::symmetric(6, 4))
                        .show(ui, |ui| {
                            if visible.is_empty() {
                                ui.label(
                                    RichText::new("(Empty folder)")
                                        .size(12.0)
                                        .color(pal.text_subtle),
                                );
                                return;
                            }
                            for (idx, entry) in visible.iter().enumerate() {
                                let selected = state.local_selection.is_selected(&entry.name);
                                let drop_hover_dir = is_drop_target
                                    && entry.is_dir
                                    && pointer_pos.is_some();
                                let (resp, row_rect) =
                                    draw_entry_row(ui, pal, entry, selected, false);
                                if drop_hover_dir
                                    && pointer_pos.is_some_and(|p| row_rect.contains(p))
                                {
                                    ui.painter().rect_stroke(
                                        row_rect,
                                        CornerRadius::same(6),
                                        Stroke::new(1.5, pal.accent),
                                        egui::StrokeKind::Inside,
                                    );
                                    hovered_folder = Some(state.local_dir.join(&entry.name));
                                }
                                if resp.clicked() {
                                    state.local_selection.handle_click(
                                        &visible_names,
                                        idx,
                                        shift_held,
                                        cmd_held,
                                    );
                                    state.active_pane = SftpFocusPane::Local;
                                }
                                if state.drag_payload.is_none()
                                    && resp.dragged()
                                    && drag_moved_enough
                                {
                                    let items = resolve_drag_items(
                                        &mut state.local_selection,
                                        &visible_refs,
                                        idx,
                                        |e| SftpBatchItem {
                                            name: e.name.clone(),
                                            is_dir: e.is_dir,
                                            local_path: state.local_dir.join(&e.name),
                                            remote_path: String::new(),
                                        },
                                    );
                                    if !items.is_empty() {
                                        state.active_pane = SftpFocusPane::Local;
                                        state.drag_payload = Some(SftpDragPayload {
                                            source: SftpFocusPane::Local,
                                            items,
                                        });
                                    }
                                }
                                if resp.double_clicked() && entry.is_dir {
                                    navigate_into = Some(state.local_dir.join(&entry.name));
                                }
                            }
                        });
                });
            if let Some(dir) = navigate_into {
                state.refresh_local(dir);
                state.active_pane = SftpFocusPane::Local;
            }
        });

    card_rect = frame_resp.response.rect;
    if is_drop_target && pointer_pos.is_some_and(|p| card_rect.contains(p)) {
        ui.painter().rect_stroke(
            card_rect,
            CornerRadius::same(10),
            Stroke::new(1.6, pal.accent),
            egui::StrokeKind::Inside,
        );
    }
    (card_rect, hovered_folder)
}

fn draw_remote_pane(
    ui: &mut egui::Ui,
    pal: &UiPalette,
    state: &mut SftpModalState,
    ssh_catalog: &SshCatalog,
    selected_host: Option<&SshHost>,
    pane_h: f32,
    actions: &mut Vec<UiAction>,
) -> (egui::Rect, Option<String>) {
    let is_drop_target = state
        .drag_payload
        .as_ref()
        .is_some_and(|p| p.source == SftpFocusPane::Local);
    let pointer_pos = ui.input(|i| i.pointer.interact_pos());
    let mut hovered_folder: Option<String> = None;

    let frame_resp = egui::Frame::NONE
        .fill(pal.recessed_bg)
        .stroke(Stroke::new(
            if state.active_pane == SftpFocusPane::Remote {
                1.3
            } else {
                1.0
            },
            if state.active_pane == SftpFocusPane::Remote {
                pal.accent
            } else {
                pal.subtle_border
            },
        ))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(egui::Margin::same(12))
        .show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.set_min_height((pane_h - 24.0).max(160.0));
        ui.horizontal(|ui| {
            ui.label(
                RichText::new("SSH Remote")
                    .size(13.0)
                    .strong()
                    .color(pal.text_primary),
            );
            if ssh_catalog.hosts.is_empty() {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if pill_button(ui, "Open /ssh", ActionTone::AccentOutline, pal).clicked() {
                        actions.push(UiAction::RunSlashCommand(
                            crate::commands::ParsedSlashCommand::Ssh,
                        ));
                    }
                });
            } else {
                let current_label = selected_host
                    .map(|h| {
                        if h.label.trim().is_empty() {
                            h.display_target()
                        } else {
                            format!("{} ({})", h.label.trim(), h.display_target())
                        }
                    })
                    .unwrap_or_else(|| "Choose SSH Host...".to_string());
                let mut picked_host_id: Option<String> = None;
                egui::ComboBox::from_id_salt("sftp_remote_host_picker")
                    .width((ui.available_width() - 84.0).max(120.0))
                    .selected_text(current_label)
                    .show_ui(ui, |ui| {
                        for host in &ssh_catalog.hosts {
                            let label = if host.label.trim().is_empty() {
                                host.display_target()
                            } else {
                                format!("{} ({})", host.label.trim(), host.display_target())
                            };
                            let is_cur = state.host_id.as_deref() == Some(host.id.as_str());
                            if ui.selectable_label(is_cur, label).clicked() && !is_cur {
                                picked_host_id = Some(host.id.clone());
                            }
                        }
                    });
                if let Some(host_id) = picked_host_id {
                    actions.push(UiAction::Sftp(SftpAction::SelectHost { host_id }));
                }
            }
        });

        ui.add_space(8.0);
        let has_host = selected_host.is_some();
        ui.add_enabled_ui(has_host && !state.busy, |ui| {
            ui.horizontal(|ui| {
                if pill_button(ui, "Up", ActionTone::Neutral, pal).clicked() {
                    let parent = remote_parent_path(&state.remote_dir);
                    state.active_pane = SftpFocusPane::Remote;
                    actions.push(UiAction::Sftp(SftpAction::RefreshRemote { dir: parent }));
                }
                if pill_button(ui, "Refresh", ActionTone::Neutral, pal).clicked() {
                    state.active_pane = SftpFocusPane::Remote;
                    actions.push(UiAction::Sftp(SftpAction::RefreshRemote {
                        dir: state.remote_dir.clone(),
                    }));
                }
                let resp = styled_text_input(
                    ui,
                    pal,
                    egui::Id::unique("sftp_remote_path"),
                    &mut state.remote_path_input,
                    "/",
                    f32::INFINITY,
                    true,
                    false,
                );
                if resp.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                    let target = state.remote_path_input.trim().to_string();
                    state.active_pane = SftpFocusPane::Remote;
                    actions.push(UiAction::Sftp(SftpAction::RefreshRemote {
                        dir: if target.is_empty() {
                            "/".to_string()
                        } else {
                            target
                        },
                    }));
                }
            });

            ui.add_space(8.0);
            ui.horizontal(|ui| {
                let del_count = state.remote_selection.len();
                let del_label = if del_count > 1 {
                    format!("Delete ({del_count})")
                } else {
                    "Delete".to_string()
                };
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.add_enabled_ui(del_count > 0, |ui| {
                        if pill_button(ui, &del_label, ActionTone::Danger, pal).clicked() {
                            let items = state.selected_remote_items();
                            if !items.is_empty() {
                                actions.push(UiAction::Sftp(SftpAction::DeleteBatch {
                                    items,
                                    parent_dir: state.remote_dir.clone(),
                                }));
                            }
                        }
                    });
                    if pill_button(ui, "+ Folder", ActionTone::AccentOutline, pal).clicked() {
                        actions.push(UiAction::Sftp(SftpAction::MkdirRemote {
                            parent_dir: state.remote_dir.clone(),
                            folder_name: state.new_folder_name.clone(),
                        }));
                    }
                    let mkdir_resp = styled_text_input(
                        ui,
                        pal,
                        egui::Id::unique("sftp_mkdir_name"),
                        &mut state.new_folder_name,
                        "New remote folder...",
                        f32::INFINITY,
                        true,
                        false,
                    );
                    if mkdir_resp.lost_focus()
                        && ui.input(|i| i.key_pressed(Key::Enter))
                        && !state.new_folder_name.trim().is_empty()
                    {
                        actions.push(UiAction::Sftp(SftpAction::MkdirRemote {
                            parent_dir: state.remote_dir.clone(),
                            folder_name: state.new_folder_name.clone(),
                        }));
                    }
                });
            });
        });

        ui.add_space(8.0);
        let list_h = (ui.available_height() - 4.0).max(100.0);
        let visible: Vec<SftpEntry> = state
            .visible_remote_entries()
            .into_iter()
            .cloned()
            .collect();
        let visible_refs: Vec<&SftpEntry> = visible.iter().collect();
        let visible_names: Vec<&str> = visible.iter().map(|e| e.name.as_str()).collect();
        let mut navigate_remote: Option<String> = None;

        let (shift_held, cmd_held) = ui.input(|i| (i.modifiers.shift, i.modifiers.command));
        let drag_moved_enough = ui.input(|i| {
            i.pointer
                .press_origin()
                .zip(i.pointer.interact_pos())
                .is_some_and(|(o, p)| o.distance(p) >= 5.0)
        });

        egui::ScrollArea::vertical()
            .id_salt("sftp_remote_entries")
            .min_scrolled_height(list_h)
            .max_height(list_h)
            .show(ui, |ui| {
                egui::Frame::NONE
                    .inner_margin(egui::Margin::symmetric(6, 4))
                    .show(ui, |ui| {
                        if selected_host.is_none() {
                            ui.label(
                                RichText::new("No SSH host selected.")
                                    .size(12.0)
                                    .color(pal.text_subtle),
                            );
                            return;
                        }
                        if state.busy && state.remote_entries.is_empty() {
                            ui.label(
                                RichText::new("Loading remote directory...")
                                    .size(12.0)
                                    .color(pal.text_muted),
                            );
                            return;
                        }
                        if visible.is_empty() {
                            ui.label(
                                RichText::new("(Empty folder)")
                                    .size(12.0)
                                    .color(pal.text_subtle),
                            );
                            return;
                        }
                        for (idx, entry) in visible.iter().enumerate() {
                            let selected = state.remote_selection.is_selected(&entry.name);
                            let (resp, row_rect) = draw_entry_row(ui, pal, entry, selected, false);
                            if is_drop_target
                                && entry.is_dir
                                && pointer_pos.is_some_and(|p| row_rect.contains(p))
                            {
                                ui.painter().rect_stroke(
                                    row_rect,
                                    CornerRadius::same(6),
                                    Stroke::new(1.5, pal.accent),
                                    egui::StrokeKind::Inside,
                                );
                                hovered_folder =
                                    Some(remote_join_path(&state.remote_dir, &entry.name));
                            }
                            if resp.clicked() {
                                state.remote_selection.handle_click(
                                    &visible_names,
                                    idx,
                                    shift_held,
                                    cmd_held,
                                );
                                state.active_pane = SftpFocusPane::Remote;
                            }
                            if state.drag_payload.is_none()
                                && resp.dragged()
                                && drag_moved_enough
                            {
                                let items = resolve_drag_items(
                                    &mut state.remote_selection,
                                    &visible_refs,
                                    idx,
                                    |e| SftpBatchItem {
                                        name: e.name.clone(),
                                        is_dir: e.is_dir,
                                        local_path: PathBuf::new(),
                                        remote_path: remote_join_path(&state.remote_dir, &e.name),
                                    },
                                );
                                if !items.is_empty() {
                                    state.active_pane = SftpFocusPane::Remote;
                                    state.drag_payload = Some(SftpDragPayload {
                                        source: SftpFocusPane::Remote,
                                        items,
                                    });
                                }
                            }
                            if resp.double_clicked()
                                && (entry.is_dir || entry.is_symlink)
                                && !state.busy
                            {
                                navigate_remote =
                                    Some(remote_join_path(&state.remote_dir, &entry.name));
                            }
                        }
                    });
            });

        if let Some(dir) = navigate_remote {
            state.active_pane = SftpFocusPane::Remote;
            actions.push(UiAction::Sftp(SftpAction::RefreshRemote { dir }));
        }
    });

    let card_rect = frame_resp.response.rect;
    if is_drop_target && pointer_pos.is_some_and(|p| card_rect.contains(p)) {
        ui.painter().rect_stroke(
            card_rect,
            CornerRadius::same(10),
            Stroke::new(1.6, pal.accent),
            egui::StrokeKind::Inside,
        );
    }
    (card_rect, hovered_folder)
}

fn draw_entry_row(
    ui: &mut egui::Ui,
    pal: &UiPalette,
    entry: &SftpEntry,
    selected: bool,
    _drop_highlight: bool,
) -> (egui::Response, egui::Rect) {
    let row_w = ui.available_width().max(120.0);
    let (rect, resp) =
        ui.allocate_exact_size(egui::vec2(row_w, 24.0), egui::Sense::click_and_drag());
    let hovered = resp.hovered();
    let fill = if selected {
        pal.selection_bg
    } else if hovered {
        pal.pill_bg
    } else {
        egui::Color32::TRANSPARENT
    };
    let stroke = if selected {
        Stroke::new(1.0, pal.border)
    } else {
        Stroke::NONE
    };
    ui.painter()
        .rect(rect, CornerRadius::same(6), fill, stroke, egui::StrokeKind::Inside);

    let (kind_tag, tag_color) = if entry.is_dir {
        ("DIR", pal.accent)
    } else if entry.is_symlink {
        ("LNK", pal.warning)
    } else {
        ("FILE", pal.text_subtle)
    };
    let size_text = if entry.is_dir {
        "--".to_string()
    } else {
        format_bytes(entry.size)
    };

    let tag_galley = ui.painter().layout_no_wrap(
        kind_tag.to_string(),
        egui::FontId::monospace(10.5),
        tag_color,
    );
    let size_galley = ui.painter().layout_no_wrap(
        size_text,
        egui::FontId::monospace(10.5),
        pal.text_muted,
    );

    let name_x = rect.left() + 8.0 + 34.0;
    let size_x = (rect.right() - 8.0 - size_galley.size().x).max(name_x + 24.0);
    let max_name_w = (size_x - name_x - 8.0).max(20.0);
    let name_galley = ui.painter().layout(
        entry.name.clone(),
        egui::FontId::proportional(12.0),
        if entry.is_dir {
            pal.text_primary
        } else {
            pal.text_muted
        },
        max_name_w,
    );

    let center_y = rect.center().y;
    ui.painter().galley(
        egui::pos2(rect.left() + 8.0, center_y - tag_galley.size().y * 0.5),
        tag_galley,
        tag_color,
    );
    ui.painter().galley(
        egui::pos2(size_x, center_y - size_galley.size().y * 0.5),
        size_galley,
        pal.text_muted,
    );
    let name_clip = egui::Rect::from_min_max(
        egui::pos2(name_x, rect.top()),
        egui::pos2(size_x - 6.0, rect.bottom()),
    );
    ui.painter().with_clip_rect(name_clip).galley(
        egui::pos2(
            name_x,
            center_y - name_galley.size().y.min(rect.height()) * 0.5,
        ),
        name_galley,
        pal.text_primary,
    );

    (resp, rect)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_entry(name: &str, is_dir: bool) -> SftpEntry {
        SftpEntry {
            name: name.into(),
            is_dir,
            is_symlink: false,
            size: if is_dir { 0 } else { 100 },
            permissions: if is_dir { "dir".into() } else { "file".into() },
        }
    }

    #[test]
    fn sftp_modal_state_initializes_from_config_and_host_dir() {
        let cfg = Config {
            sftp_local_start_dir: "/tmp".to_string(),
            sftp_remote_start_dir: "/var".to_string(),
            sftp_show_hidden: false,
            ..Default::default()
        };

        let host = SshHost {
            id: "prod".into(),
            label: "Prod".into(),
            host: "10.0.0.5".into(),
            port: 22,
            user: "deploy".into(),
            identity_file: String::new(),
            extra_args: String::new(),
            has_saved_password: false,
            sftp_remote_dir: "/srv/app".into(),
        };

        let st = SftpModalState::new(&cfg, Some(&host), None);
        assert_eq!(st.host_id.as_deref(), Some("prod"));
        assert_eq!(st.remote_dir, "/srv/app");
        assert!(!st.show_hidden);
        assert!(st.busy);

        let st_override = SftpModalState::new(&cfg, Some(&host), Some("/etc/nginx"));
        assert_eq!(st_override.remote_dir, "/etc/nginx");

        let st_default = SftpModalState::new(&cfg, None, None);
        assert_eq!(st_default.remote_dir, "/var");
        assert!(!st_default.busy);
    }

    #[test]
    fn pane_selection_supports_single_shift_range_ctrl_toggle_and_reset() {
        let names = ["a.txt", "b.txt", "c.txt", "d.txt", "e.txt"];
        let mut sel = PaneSelection::default();

        // Plain click selects single item and sets anchor.
        sel.handle_click(&names, 1, false, false);
        assert_eq!(sel.selected.iter().cloned().collect::<Vec<_>>(), vec!["b.txt"]);
        assert_eq!(sel.anchor_idx, Some(1));

        // Shift + Click downward selects [1..=3].
        sel.handle_click(&names, 3, true, false);
        assert_eq!(
            sel.selected.iter().cloned().collect::<Vec<_>>(),
            vec!["b.txt", "c.txt", "d.txt"]
        );

        // Shift + Click upward from anchor 1 to 0 selects [0..=1].
        sel.handle_click(&names, 0, true, false);
        assert_eq!(
            sel.selected.iter().cloned().collect::<Vec<_>>(),
            vec!["a.txt", "b.txt"]
        );

        // Ctrl/Cmd + Click toggles individual item in and out.
        sel.handle_click(&names, 4, false, true);
        assert!(sel.is_selected("a.txt"));
        assert!(sel.is_selected("b.txt"));
        assert!(sel.is_selected("e.txt"));
        sel.handle_click(&names, 1, false, true);
        assert!(!sel.is_selected("b.txt"));

        // Clear resets selection & anchor cleanly on directory change.
        sel.clear();
        assert_eq!(sel.len(), 0);
        assert_eq!(sel.anchor_idx, None);
    }

    #[test]
    fn drag_payload_resolution_uses_multiselection_or_single_unselected_item() {
        let e0 = make_entry("alpha", true);
        let e1 = make_entry("beta.txt", false);
        let e2 = make_entry("gamma.txt", false);
        let visible = vec![&e0, &e1, &e2];

        let mut sel = PaneSelection::default();
        sel.selected.insert("alpha".to_string());
        sel.selected.insert("gamma.txt".to_string());
        sel.anchor_idx = Some(0);

        // Dragging an already-selected item drags the entire multi-selection set.
        let multi = resolve_drag_items(&mut sel, &visible, 2, |e| SftpBatchItem {
            name: e.name.clone(),
            is_dir: e.is_dir,
            local_path: PathBuf::from(&e.name),
            remote_path: String::new(),
        });
        assert_eq!(
            multi.iter().map(|i| i.name.as_str()).collect::<Vec<_>>(),
            vec!["alpha", "gamma.txt"]
        );

        // Dragging an unselected item replaces selection with that item and drags only it.
        let single = resolve_drag_items(&mut sel, &visible, 1, |e| SftpBatchItem {
            name: e.name.clone(),
            is_dir: e.is_dir,
            local_path: PathBuf::from(&e.name),
            remote_path: String::new(),
        });
        assert_eq!(
            single.iter().map(|i| i.name.as_str()).collect::<Vec<_>>(),
            vec!["beta.txt"]
        );
        assert_eq!(sel.len(), 1);
        assert!(sel.is_selected("beta.txt"));
    }
}
