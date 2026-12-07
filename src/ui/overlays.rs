use crate::commands::{SLASH_COMMANDS, matching_autocomplete, parse_slash_command};
use crate::config::Config;
use crate::system::x11_wayland::DisplayServer;
use crate::terminal::{Bookmark, BookmarkStore, HistoryStore};
use crate::ui::{UiAction, UiPalette, UiState};
use egui::{Align2, Color32, CornerRadius, Key, RichText};
use std::path::PathBuf;

#[derive(Debug, Clone)]
pub struct HistoryModalState {
    pub query: String,
    pub selected: usize,
    pub needs_focus: bool,
}

impl Default for HistoryModalState {
    fn default() -> Self {
        Self {
            query: String::new(),
            selected: 0,
            needs_focus: true,
        }
    }
}

#[derive(Debug, Clone)]
pub struct BookmarkModalState {
    pub new_label: String,
    pub new_path: String,
    pub needs_focus: bool,
}

impl BookmarkModalState {
    pub fn with_cwd(cwd: Option<&str>) -> Self {
        let p = cwd.unwrap_or("").to_string();
        let label = std::path::Path::new(&p)
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "Folder".to_string());
        Self {
            new_label: label,
            new_path: p,
            needs_focus: true,
        }
    }
}

#[derive(Debug, Clone)]
pub struct ExportModalState {
    pub path: String,
    pub as_markdown: bool,
    pub needs_focus: bool,
}

impl ExportModalState {
    pub fn new(initial_name: Option<&str>) -> Self {
        let home = std::env::var("HOME").unwrap_or_else(|_| ".".to_string());
        let ts = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let (path, as_markdown) = if let Some(name) = initial_name {
            let md = name.to_lowercase().ends_with(".md");
            let p = if name.starts_with('/') || name.starts_with("~/") {
                name.to_string()
            } else {
                format!("{home}/Downloads/{name}")
            };
            (p, md)
        } else {
            (format!("{home}/Downloads/frostyterm-export-{ts}.txt"), false)
        };
        Self {
            path,
            as_markdown,
            needs_focus: true,
        }
    }
}

#[derive(Debug, Clone)]
pub struct ResizeModalState {
    pub width: u32,
    pub height: u32,
}

impl ResizeModalState {
    pub fn new(cur_w: u32, cur_h: u32) -> Self {
        Self {
            width: cur_w.max(480),
            height: cur_h.max(320),
        }
    }
}

pub fn draw_slash_autocomplete(
    ctx: &egui::Context,
    cfg: &Config,
    slash_buf: &str,
    selected_idx: usize,
    cursor_pos_logical: (f32, f32),
    actions: &mut Vec<UiAction>,
) {
    let items = matching_autocomplete(slash_buf);
    if items.is_empty() {
        return;
    }

    let screen = ctx.viewport_rect();
    let popup_w = 320.0_f32.min(screen.width() - 24.0);
    let max_visible = items.len().min(6);
    let est_h = (max_visible as f32 * 24.0) + 14.0;

    let x = cursor_pos_logical
        .0
        .clamp(14.0, (screen.width() - popup_w - 14.0).max(14.0));
    let y = if cursor_pos_logical.1 + est_h + 12.0 > screen.height() {
        (cursor_pos_logical.1 - est_h - 22.0).max(14.0)
    } else {
        (cursor_pos_logical.1 + 4.0).max(14.0)
    };

    let pal = UiPalette::from_config(cfg);
    let accent = pal.accent;

    let frame = egui::Frame::NONE
        .fill(pal.card_bg)
        .stroke(egui::Stroke::new(1.0, pal.border))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(egui::Margin::same(6));

    egui::Area::new(egui::Id::unique("slash_autocomplete"))
        .fixed_pos(egui::pos2(x, y))
        .order(egui::Order::Foreground)
        .show(ctx, |ui| {
            frame.show(ui, |ui| {
                ui.set_width(popup_w);
                ui.spacing_mut().item_spacing.y = 2.0;

                let sel = selected_idx.min(items.len() - 1);
                let start_idx = sel.saturating_sub(4);
                let end_idx = (start_idx + 6).min(items.len());

                for (i, item) in items[start_idx..end_idx].iter().enumerate() {
                    let abs_idx = start_idx + i;
                    let is_sel = abs_idx == sel;
                    let row_fill = if is_sel {
                        pal.selection_bg
                    } else {
                        Color32::TRANSPARENT
                    };
                    let resp = egui::Frame::NONE
                        .fill(row_fill)
                        .corner_radius(CornerRadius::same(6))
                        .inner_margin(egui::Margin::symmetric(8, 3))
                        .show(ui, |ui| {
                            ui.set_width(popup_w - 16.0);
                            ui.horizontal(|ui| {
                                ui.label(
                                    RichText::new(&item.display_label)
                                        .monospace()
                                        .size(12.0)
                                        .color(if is_sel {
                                            pal.text_primary
                                        } else {
                                            accent
                                        }),
                                );
                                if is_sel {
                                    ui.add_space(6.0);
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(&item.description)
                                                .size(10.5)
                                                .color(pal.text_muted),
                                        )
                                        .truncate(),
                                    );
                                }
                            });
                        })
                        .response;

                    if resp.interact(egui::Sense::click()).clicked() {
                        actions.push(UiAction::ExecuteSlashItem(item.insert_text.clone()));
                    }
                }
            });
        });
}

pub fn draw_password_autofill_prompt(
    ctx: &egui::Context,
    cfg: &Config,
    message: &str,
    cursor_pos_logical: (f32, f32),
    actions: &mut Vec<UiAction>,
) {
    let screen = ctx.viewport_rect();
    let x = cursor_pos_logical
        .0
        .clamp(16.0, (screen.width() - 410.0).max(16.0));
    let y = (cursor_pos_logical.1 + 6.0).clamp(16.0, (screen.height() - 60.0).max(16.0));
    let pal = UiPalette::from_config(cfg);
    let accent = pal.accent;

    egui::Area::new(egui::Id::unique("pw_autofill_prompt"))
        .fixed_pos(egui::pos2(x, y))
        .order(egui::Order::Foreground)
        .show(ctx, |ui| {
            UiState::pill_frame(cfg).show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new("[Keyring]").size(11.5).color(accent).strong());
                    ui.label(RichText::new(message).size(12.5).color(pal.text_primary));
                    if ui
                        .button(RichText::new("Yes").color(accent).strong())
                        .clicked()
                    {
                        actions.push(UiAction::AcceptPasswordPrompt);
                    }
                    if ui.button("Manual").clicked() {
                        actions.push(UiAction::DismissPasswordPrompt);
                    }
                });
            });
        });
}

pub fn draw_history_modal(
    ctx: &egui::Context,
    cfg: &Config,
    state: &mut HistoryModalState,
    history: &HistoryStore,
    actions: &mut Vec<UiAction>,
) {
    let q = state.query.to_lowercase();
    let matches: Vec<&String> = history
        .entries
        .iter()
        .filter(|e| q.is_empty() || e.to_lowercase().contains(&q))
        .take(200)
        .collect();

    if !matches.is_empty() {
        state.selected = state.selected.min(matches.len() - 1);
    } else {
        state.selected = 0;
    }

    let key_down = ctx.input(|i| i.key_pressed(Key::ArrowDown));
    let key_up = ctx.input(|i| i.key_pressed(Key::ArrowUp));
    let key_enter = ctx.input(|i| i.key_pressed(Key::Enter));
    let key_tab = ctx.input(|i| i.key_pressed(Key::Tab));
    let key_esc = ctx.input(|i| i.key_pressed(Key::Escape));

    if key_esc {
        actions.push(UiAction::CloseModal);
        return;
    }
    if key_down && !matches.is_empty() {
        state.selected = (state.selected + 1) % matches.len();
    }
    if key_up && !matches.is_empty() {
        state.selected = if state.selected == 0 {
            matches.len() - 1
        } else {
            state.selected - 1
        };
    }
    if (key_enter || key_tab)
        && let Some(cmd) = matches.get(state.selected)
    {
        let mut bytes = cmd.as_bytes().to_vec();
        if key_enter {
            bytes.push(b'\n');
        }
        actions.push(UiAction::SendBytesToActivePane(bytes));
        actions.push(UiAction::CloseModal);
        return;
    }

    let pal = UiPalette::from_config(cfg);
    let accent = pal.accent;

    egui::Window::new("Command History")
        .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
        .fixed_size([620.0, 420.0])
        .collapsible(false)
        .resizable(false)
        .title_bar(false)
        .frame(UiState::frosted_frame(cfg))
        .show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new("Command History").size(16.0).strong().color(accent));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button("Close [Esc]").clicked() {
                        actions.push(UiAction::CloseModal);
                    }
                });
            });
            ui.add_space(6.0);
            let te = ui.add(
                egui::TextEdit::singleline(&mut state.query)
                    .hint_text("Search history... (Enter: Run · Tab: Paste · ↑↓: Select)")
                    .desired_width(f32::INFINITY),
            );
            if state.needs_focus {
                te.request_focus();
                state.needs_focus = false;
            }
            ui.add_space(8.0);

            egui::ScrollArea::vertical().max_height(320.0).show(ui, |ui| {
                if matches.is_empty() {
                    ui.label(
                        RichText::new("No matching commands.")
                            .color(pal.text_muted),
                    );
                }
                for (idx, item) in matches.iter().enumerate() {
                    let is_sel = idx == state.selected;
                    let fill = if is_sel {
                        pal.selection_bg
                    } else {
                        Color32::TRANSPARENT
                    };
                    let resp = egui::Frame::NONE
                        .fill(fill)
                        .corner_radius(CornerRadius::same(8))
                        .inner_margin(egui::Margin::symmetric(8, 5))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.label(RichText::new(*item).monospace().size(13.0));
                        })
                        .response;
                    if is_sel {
                        resp.scroll_to_me(Some(egui::Align::Center));
                    }
                    if resp.interact(egui::Sense::click()).clicked() {
                        let mut bytes = item.as_bytes().to_vec();
                        bytes.push(b'\n');
                        actions.push(UiAction::SendBytesToActivePane(bytes));
                        actions.push(UiAction::CloseModal);
                    }
                }
            });
        });
}

pub fn draw_bookmark_modal(
    ctx: &egui::Context,
    cfg: &Config,
    state: &mut BookmarkModalState,
    bookmarks: &mut BookmarkStore,
    current_cwd: Option<&str>,
    actions: &mut Vec<UiAction>,
) {
    if ctx.input(|i| i.key_pressed(Key::Escape)) {
        actions.push(UiAction::CloseModal);
        return;
    }

    let pal = UiPalette::from_config(cfg);
    let accent = pal.accent;

    egui::Window::new("Directory Bookmarks")
        .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
        .fixed_size([560.0, 410.0])
        .collapsible(false)
        .resizable(false)
        .title_bar(false)
        .frame(UiState::frosted_frame(cfg))
        .show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new("Directory Bookmarks")
                        .size(16.0)
                        .strong()
                        .color(accent),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button("Close [Esc]").clicked() {
                        actions.push(UiAction::CloseModal);
                    }
                });
            });
            ui.add_space(6.0);

            // Add new bookmark
            ui.group(|ui| {
                ui.label(RichText::new("Add Bookmark").size(12.5).strong());
                ui.horizontal(|ui| {
                    let lbl_edit = ui.add(
                        egui::TextEdit::singleline(&mut state.new_label)
                            .hint_text("Label")
                            .desired_width(130.0),
                    );
                    if state.needs_focus {
                        lbl_edit.request_focus();
                        state.needs_focus = false;
                    }
                    ui.add(
                        egui::TextEdit::singleline(&mut state.new_path)
                            .hint_text("/path/to/directory")
                            .desired_width(270.0),
                    );
                    if ui.button("Save").clicked() && !state.new_path.trim().is_empty() {
                        let lbl = if state.new_label.trim().is_empty() {
                            state.new_path.clone()
                        } else {
                            state.new_label.trim().to_string()
                        };
                        bookmarks.bookmarks.push(Bookmark {
                            label: lbl,
                            path: state.new_path.trim().to_string(),
                        });
                        bookmarks.save();
                        actions.push(UiAction::ShowToast("Bookmark saved.".to_string()));
                    }
                });
                if let Some(cwd) = current_cwd {
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new(format!("Active CWD: {cwd}"))
                                .size(11.0)
                                .color(pal.text_muted),
                        );
                        if ui.small_button("Use CWD").clicked() {
                            state.new_path = cwd.to_string();
                            if let Some(name) = std::path::Path::new(cwd).file_name() {
                                state.new_label = name.to_string_lossy().into_owned();
                            }
                        }
                    });
                }
            });

            ui.add_space(8.0);
            let mut remove_idx: Option<usize> = None;

            egui::ScrollArea::vertical().max_height(230.0).show(ui, |ui| {
                for (idx, bm) in bookmarks.bookmarks.iter().enumerate() {
                    ui.horizontal(|ui| {
                        let jump = ui.button(
                            RichText::new(format!("{}  —  {}", bm.label, bm.path))
                                .monospace()
                                .size(12.5),
                        );
                        if jump.clicked() {
                            let escaped = bm.path.replace('\'', "'\\''");
                            let cmd = format!("cd '{escaped}'\n");
                            actions.push(UiAction::SendBytesToActivePane(cmd.into_bytes()));
                            actions.push(UiAction::CloseModal);
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.small_button("Delete").clicked() {
                                remove_idx = Some(idx);
                            }
                        });
                    });
                }
            });

            if let Some(idx) = remove_idx {
                bookmarks.bookmarks.remove(idx);
                bookmarks.save();
            }
        });
}

pub fn draw_export_modal(
    ctx: &egui::Context,
    cfg: &Config,
    state: &mut ExportModalState,
    actions: &mut Vec<UiAction>,
) {
    if ctx.input(|i| i.key_pressed(Key::Escape)) {
        actions.push(UiAction::CloseModal);
        return;
    }

    let pal = UiPalette::from_config(cfg);
    let accent = pal.accent;

    egui::Window::new("Export Terminal Output")
        .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
        .fixed_size([500.0, 210.0])
        .collapsible(false)
        .resizable(false)
        .title_bar(false)
        .frame(UiState::frosted_frame(cfg))
        .show(ctx, |ui| {
            ui.label(
                RichText::new("Export Scrollback & Output")
                    .size(16.0)
                    .strong()
                    .color(accent),
            );
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                ui.label("Format:");
                if ui
                    .selectable_label(!state.as_markdown, "Plain Text (.txt)")
                    .clicked()
                {
                    state.as_markdown = false;
                    if state.path.ends_with(".md") {
                        state.path = format!("{}.txt", state.path.trim_end_matches(".md"));
                    }
                }
                if ui
                    .selectable_label(state.as_markdown, "Markdown (.md)")
                    .clicked()
                {
                    state.as_markdown = true;
                    if state.path.ends_with(".txt") {
                        state.path = format!("{}.md", state.path.trim_end_matches(".txt"));
                    }
                }
            });
            ui.add_space(6.0);
            let te = ui.add(
                egui::TextEdit::singleline(&mut state.path).desired_width(f32::INFINITY),
            );
            if state.needs_focus {
                te.request_focus();
                state.needs_focus = false;
            }
            ui.add_space(12.0);
            let enter = ctx.input(|i| i.key_pressed(Key::Enter));
            ui.horizontal(|ui| {
                if ui.button("Save File").clicked() || enter {
                    let expanded = expand_tilde(&state.path);
                    actions.push(UiAction::ExportScrollback {
                        path: PathBuf::from(expanded),
                        as_markdown: state.as_markdown,
                    });
                    actions.push(UiAction::CloseModal);
                }
                if ui.button("Cancel [Esc]").clicked() {
                    actions.push(UiAction::CloseModal);
                }
            });
        });
}

pub fn draw_rename_modal(
    ctx: &egui::Context,
    cfg: &Config,
    buf: &mut String,
    actions: &mut Vec<UiAction>,
) {
    if ctx.input(|i| i.key_pressed(Key::Escape)) {
        actions.push(UiAction::CloseModal);
        return;
    }
    let pal = UiPalette::from_config(cfg);
    let accent = pal.accent;

    egui::Window::new("Rename Tab")
        .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
        .fixed_size([360.0, 140.0])
        .collapsible(false)
        .resizable(false)
        .title_bar(false)
        .frame(UiState::frosted_frame(cfg))
        .show(ctx, |ui| {
            ui.label(RichText::new("Rename Active Tab").size(15.0).strong().color(accent));
            ui.add_space(8.0);
            let resp = ui.add(egui::TextEdit::singleline(buf).desired_width(f32::INFINITY));
            resp.request_focus();
            ui.add_space(10.0);
            let enter = ctx.input(|i| i.key_pressed(Key::Enter));
            ui.horizontal(|ui| {
                if ui.button("Apply").clicked() || enter {
                    let name = buf.trim().to_string();
                    actions.push(UiAction::RunSlashCommand(parse_slash_command(&format!(
                        "/rename {name}"
                    ))));
                    actions.push(UiAction::CloseModal);
                }
                if ui.button("Cancel").clicked() {
                    actions.push(UiAction::CloseModal);
                }
            });
        });
}

pub fn draw_help_modal(ctx: &egui::Context, cfg: &Config, actions: &mut Vec<UiAction>) {
    if ctx.input(|i| i.key_pressed(Key::Escape)) {
        actions.push(UiAction::CloseModal);
        return;
    }
    let pal = UiPalette::from_config(cfg);
    let accent = pal.accent;

    egui::Window::new("FrostyTerm Help")
        .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
        .fixed_size([700.0, 480.0])
        .collapsible(false)
        .resizable(false)
        .title_bar(false)
        .frame(UiState::frosted_frame(cfg))
        .show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new("FrostyTerm Commands & Shortcuts")
                        .size(17.0)
                        .strong()
                        .color(accent),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button("Close [Esc]").clicked() {
                        actions.push(UiAction::CloseModal);
                    }
                });
            });
            ui.add_space(4.0);
            let hint_line = if cfg!(target_os = "macos") {
                "Drag window: top edge or Option + Left-Click · Open links/files: Cmd + Click · Cmd+C/V/T/W · Switch panes: Option + Arrows"
            } else {
                "Drag window: top edge or Alt + Left-Click · Open links/files: Ctrl + Click · Smart Ctrl+C · Switch panes: Alt + Arrows"
            };
            ui.label(
                RichText::new(hint_line)
                    .size(11.5)
                    .color(pal.text_muted),
            );
            ui.add_space(8.0);

            egui::ScrollArea::vertical().max_height(390.0).show(ui, |ui| {
                for cmd in SLASH_COMMANDS {
                    ui.horizontal(|ui| {
                        let btn = ui.button(
                            RichText::new(format!("{:<22}", cmd.usage))
                                .monospace()
                                .size(12.5)
                                .color(accent),
                        );
                        if btn.clicked() {
                            actions.push(UiAction::CloseModal);
                            let cmd_item = if cmd.usage.contains(' ') {
                                format!("{} ", cmd.name)
                            } else {
                                cmd.name.to_string()
                            };
                            actions.push(UiAction::ExecuteSlashItem(cmd_item));
                        }
                        ui.label(
                            RichText::new(format!("[{}] {}", cmd.category.label(), cmd.description))
                                .size(12.0),
                        );
                    });
                }
            });
        });
}

pub fn draw_wayland_resize_modal(
    ctx: &egui::Context,
    cfg: &Config,
    state: &mut ResizeModalState,
    display_server: DisplayServer,
    actions: &mut Vec<UiAction>,
) {
    if ctx.input(|i| i.key_pressed(Key::Escape)) {
        actions.push(UiAction::CloseModal);
        return;
    }
    let pal = UiPalette::from_config(cfg);
    let accent = pal.accent;

    egui::Window::new("Resize Window")
        .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
        .fixed_size([470.0, 310.0])
        .collapsible(false)
        .resizable(false)
        .title_bar(false)
        .frame(UiState::frosted_frame(cfg))
        .show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(format!("Window Resize ({} Fallback)", display_server.label()))
                        .size(16.0)
                        .strong()
                        .color(accent),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button("Close [Esc]").clicked() {
                        actions.push(UiAction::CloseModal);
                    }
                });
            });
            ui.add_space(6.0);
            ui.label(
                RichText::new(
                    "Wayland compositors restrict clients from setting global X/Y screen coordinates. Pick a preset or custom pixel size below (drag window with Alt+Click).",
                )
                .size(11.5)
                .color(pal.text_muted),
            );
            ui.add_space(10.0);

            ui.label(RichText::new("Presets").strong());
            ui.horizontal_wrapped(|ui| {
                for (label, w, h) in [
                    ("Compact (820×520)", 820, 520),
                    ("Standard (1080×680)", 1080, 680),
                    ("Ultrawide Half (1240×1020)", 1240, 1020),
                    ("Wide Focus (1680×920)", 1680, 920),
                ] {
                    if ui.button(label).clicked() {
                        state.width = w;
                        state.height = h;
                        actions.push(UiAction::ApplyWaylandWindowSize {
                            width: w,
                            height: h,
                        });
                    }
                }
            });

            ui.add_space(10.0);
            ui.add(egui::Slider::new(&mut state.width, 420..=3840).text("Width (px)"));
            ui.add(egui::Slider::new(&mut state.height, 280..=2160).text("Height (px)"));
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                if ui.button("Apply Custom Size").clicked() {
                    actions.push(UiAction::ApplyWaylandWindowSize {
                        width: state.width,
                        height: state.height,
                    });
                    actions.push(UiAction::CloseModal);
                }
                if ui.button("Interactive Window Drag").clicked() {
                    actions.push(UiAction::CloseModal);
                    actions.push(UiAction::StartDragWindow);
                }
            });
        });
}

pub fn draw_toast(ctx: &egui::Context, cfg: &Config, message: &str) {
    let pal = UiPalette::from_config(cfg);
    egui::Area::new(egui::Id::unique("frostyterm_toast"))
        .anchor(Align2::RIGHT_BOTTOM, [-20.0, -20.0])
        .order(egui::Order::Tooltip)
        .show(ctx, |ui| {
            UiState::pill_frame(cfg).show(ui, |ui| {
                ui.label(RichText::new(message).size(12.5).color(pal.text_primary));
            });
        });
}

pub fn expand_tilde(path: &str) -> String {
    let trimmed = path.trim();
    if let Some(rest) = trimmed.strip_prefix("~/")
        && let Ok(home) = std::env::var("HOME")
    {
        return format!("{home}/{rest}");
    }
    trimmed.to_string()
}
