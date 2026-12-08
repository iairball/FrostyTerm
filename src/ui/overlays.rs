use crate::commands::{SLASH_COMMANDS, matching_autocomplete};
use crate::config::Config;
use crate::system::x11_wayland::DisplayServer;
use crate::terminal::{Bookmark, BookmarkStore, HistoryStore};
use crate::ui::{
    ActionTone, BadgeTone, UiAction, UiPalette, UiState, accent_tag, keycap_button, modal_footer,
    modal_header, modal_shell, pill_button, pill_tab, recessed_card, section_card, status_pill,
    styled_text_input, toolbar_card,
};
use egui::{Align2, Color32, CornerRadius, Key, RichText, Stroke};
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
    let popup_w = 340.0_f32.min(screen.width() - 24.0);
    let max_visible = items.len().min(6);
    let est_h = (max_visible as f32 * 26.0) + 18.0;

    let x = cursor_pos_logical
        .0
        .clamp(14.0, (screen.width() - popup_w - 14.0).max(14.0));
    let y = if cursor_pos_logical.1 + est_h + 12.0 > screen.height() {
        (cursor_pos_logical.1 - est_h - 22.0).max(14.0)
    } else {
        (cursor_pos_logical.1 + 4.0).max(14.0)
    };

    let pal = UiPalette::from_config(cfg);

    let frame = egui::Frame::NONE
        .fill(pal.card_bg)
        .stroke(Stroke::new(1.1, pal.border))
        .corner_radius(CornerRadius::same(12))
        .inner_margin(egui::Margin::same(8));

    egui::Area::new(egui::Id::unique("slash_autocomplete"))
        .fixed_pos(egui::pos2(x, y))
        .order(egui::Order::Foreground)
        .show(ctx, |ui| {
            frame.show(ui, |ui| {
                ui.set_width(popup_w);
                ui.spacing_mut().item_spacing.y = 3.0;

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
                    let row_stroke = if is_sel {
                        Stroke::new(1.0, pal.border)
                    } else {
                        Stroke::new(1.0, Color32::TRANSPARENT)
                    };
                    let resp = egui::Frame::NONE
                        .fill(row_fill)
                        .stroke(row_stroke)
                        .corner_radius(CornerRadius::same(7))
                        .inner_margin(egui::Margin::symmetric(8, 4))
                        .show(ui, |ui| {
                            ui.set_width(popup_w - 18.0);
                            ui.horizontal(|ui| {
                                ui.label(
                                    RichText::new(&item.display_label)
                                        .monospace()
                                        .size(12.0)
                                        .strong()
                                        .color(if is_sel {
                                            pal.text_primary
                                        } else {
                                            pal.accent
                                        }),
                                );
                                ui.add_space(6.0);
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(&item.description)
                                            .size(11.0)
                                            .color(if is_sel {
                                                pal.text_muted
                                            } else {
                                                pal.text_subtle
                                            }),
                                    )
                                    .truncate(),
                                );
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
        .clamp(16.0, (screen.width() - 420.0).max(16.0));
    let y = (cursor_pos_logical.1 + 6.0).clamp(16.0, (screen.height() - 60.0).max(16.0));
    let pal = UiPalette::from_config(cfg);

    egui::Area::new(egui::Id::unique("pw_autofill_prompt"))
        .fixed_pos(egui::pos2(x, y))
        .order(egui::Order::Foreground)
        .show(ctx, |ui| {
            UiState::pill_frame(cfg).show(ui, |ui| {
                ui.horizontal(|ui| {
                    accent_tag(ui, &pal, "KEYRING");
                    ui.label(RichText::new(message).size(12.5).color(pal.text_primary));
                    if pill_button(ui, "Autofill", ActionTone::Primary, &pal).clicked() {
                        actions.push(UiAction::AcceptPasswordPrompt);
                    }
                    if pill_button(ui, "Manual", ActionTone::Neutral, &pal).clicked() {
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

    let pal = &UiPalette::from_config(cfg);
    modal_shell(
        ctx,
        UiState::frosted_frame(cfg),
        "Command History",
        [650.0, 456.0],
        |ui| {
            let count_pill = format!("{} matches", matches.len());
            if modal_header(
                ui,
                pal,
                "HIST",
                "Command History",
                Some((&count_pill, BadgeTone::Accent)),
            ) {
                actions.push(UiAction::CloseModal);
            }

            toolbar_card(ui, pal, |ui| {
                let te = styled_text_input(
                    ui,
                    pal,
                    egui::Id::unique("history_search_input"),
                &mut state.query,
                "Search command history...",
                f32::INFINITY,
                true,
                false,
            );
            if state.needs_focus {
                te.request_focus();
                state.needs_focus = false;
            }
        });
        ui.add_space(8.0);

        recessed_card(ui, pal, false, |ui| {
            let scroll_h = (ui.available_height() - 68.0).max(120.0);
            egui::ScrollArea::vertical().max_height(scroll_h).show(ui, |ui| {
                if matches.is_empty() {
                    ui.label(RichText::new("No matching commands.").color(pal.text_muted));
                }
                for (idx, item) in matches.iter().enumerate() {
                    let is_sel = idx == state.selected;
                    let fill = if is_sel {
                        pal.selection_bg
                    } else {
                        Color32::TRANSPARENT
                    };
                    let stroke = if is_sel {
                        Stroke::new(1.0, pal.border)
                    } else {
                        Stroke::new(1.0, Color32::TRANSPARENT)
                    };
                    let resp = egui::Frame::NONE
                        .fill(fill)
                        .stroke(stroke)
                        .corner_radius(CornerRadius::same(7))
                        .inner_margin(egui::Margin::symmetric(9, 5))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.label(
                                RichText::new(*item)
                                    .monospace()
                                    .size(12.5)
                                    .color(if is_sel {
                                        pal.text_primary
                                    } else {
                                        pal.text_muted
                                    }),
                            );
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

        ui.with_layout(egui::Layout::bottom_up(egui::Align::LEFT), |ui| {
            modal_footer(
                ui,
                pal,
                Some("Enter Run · Tab Paste · ↑↓ Navigate"),
                None,
                |ui| {
                    if keycap_button(ui, "Esc", "Close", ActionTone::Neutral, pal).clicked() {
                        actions.push(UiAction::CloseModal);
                    }
                },
            );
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

    let pal = &UiPalette::from_config(cfg);
    modal_shell(
        ctx,
        UiState::frosted_frame(cfg),
        "Directory Bookmarks",
        [610.0, 456.0],
        |ui| {
            let count_pill = format!("{} saved", bookmarks.bookmarks.len());
            if modal_header(
                ui,
                pal,
                "DIR",
                "Directory Bookmarks",
                Some((&count_pill, BadgeTone::Accent)),
            ) {
                actions.push(UiAction::CloseModal);
            }

            section_card(
                ui,
                pal,
                "Add Bookmark",
                Some("Save folders to cd into cleanly from any session."),
                |ui| {
                    ui.horizontal(|ui| {
                        let lbl_edit = styled_text_input(
                            ui,
                            pal,
                            egui::Id::unique("bookmark_label_input"),
                            &mut state.new_label,
                            "Label",
                            130.0,
                            false,
                            false,
                        );
                        if state.needs_focus {
                            lbl_edit.request_focus();
                            state.needs_focus = false;
                        }
                        styled_text_input(
                            ui,
                            pal,
                            egui::Id::unique("bookmark_path_input"),
                        &mut state.new_path,
                        "/path/to/directory",
                        280.0,
                        true,
                        false,
                    );
                    if pill_button(ui, "Save", ActionTone::Primary, pal).clicked()
                        && !state.new_path.trim().is_empty()
                    {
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
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        ui.add(
                            egui::Label::new(
                                RichText::new(format!("Active CWD: {cwd}"))
                                    .monospace()
                                    .size(11.0)
                                    .color(pal.text_muted),
                            )
                            .truncate(),
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if pill_button(ui, "Use CWD", ActionTone::AccentOutline, pal).clicked() {
                                state.new_path = cwd.to_string();
                                if let Some(name) = std::path::Path::new(cwd).file_name() {
                                    state.new_label = name.to_string_lossy().into_owned();
                                }
                            }
                        });
                    });
                }
            },
        );
        ui.add_space(8.0);

        let mut remove_idx: Option<usize> = None;
        recessed_card(ui, pal, false, |ui| {
            let scroll_h = (ui.available_height() - 68.0).max(120.0);
            egui::ScrollArea::vertical().max_height(scroll_h).show(ui, |ui| {
                if bookmarks.bookmarks.is_empty() {
                    ui.label(
                        RichText::new("No bookmarks saved yet.")
                            .size(12.0)
                            .color(pal.text_muted),
                    );
                }
                for (idx, bm) in bookmarks.bookmarks.iter().enumerate() {
                    egui::Frame::NONE
                        .fill(pal.toolbar_bg)
                        .stroke(Stroke::new(1.0, pal.subtle_border))
                        .corner_radius(CornerRadius::same(8))
                        .inner_margin(egui::Margin::symmetric(10, 6))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                if ui
                                    .add(
                                        egui::Button::new(
                                            RichText::new(format!("{}  —  {}", bm.label, bm.path))
                                                .monospace()
                                                .size(12.0)
                                                .color(pal.text_primary),
                                        )
                                        .frame(false),
                                    )
                                    .clicked()
                                {
                                    let escaped = bm.path.replace('\'', "'\\''");
                                    let cmd = format!("cd '{escaped}'\n");
                                    actions.push(UiAction::SendBytesToActivePane(cmd.into_bytes()));
                                    actions.push(UiAction::CloseModal);
                                }
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        if pill_button(ui, "Del", ActionTone::Danger, pal).clicked()
                                        {
                                            remove_idx = Some(idx);
                                        }
                                    },
                                );
                            });
                        });
                    ui.add_space(4.0);
                }
            });
        });

        if let Some(idx) = remove_idx {
            bookmarks.bookmarks.remove(idx);
            bookmarks.save();
        }

        ui.with_layout(egui::Layout::bottom_up(egui::Align::LEFT), |ui| {
            modal_footer(
                ui,
                pal,
                Some("Click any bookmark to cd into that directory"),
                None,
                |ui| {
                    if keycap_button(ui, "Esc", "Close", ActionTone::Neutral, pal).clicked() {
                        actions.push(UiAction::CloseModal);
                    }
                },
            );
        });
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

    let enter = ctx.input(|i| i.key_pressed(Key::Enter));

    let pal = &UiPalette::from_config(cfg);
    modal_shell(
        ctx,
        UiState::frosted_frame(cfg),
        "Export Terminal Output",
        [540.0, 260.0],
        |ui| {
            let ext_pill = if state.as_markdown { ".md" } else { ".txt" };
            if modal_header(
                ui,
                pal,
                "EXP",
                "Export Scrollback & Output",
                Some((ext_pill, BadgeTone::Accent)),
            ) {
                actions.push(UiAction::CloseModal);
            }

            recessed_card(ui, pal, false, |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Format").size(12.0).color(pal.text_muted));
                    if pill_tab(ui, pal, !state.as_markdown, "Plain Text (.txt)").clicked() {
                        state.as_markdown = false;
                        if state.path.ends_with(".md") {
                            state.path = format!("{}.txt", state.path.trim_end_matches(".md"));
                        }
                    }
                    if pill_tab(ui, pal, state.as_markdown, "Markdown (.md)").clicked() {
                        state.as_markdown = true;
                        if state.path.ends_with(".txt") {
                            state.path = format!("{}.md", state.path.trim_end_matches(".txt"));
                        }
                    }
                });
                ui.add_space(8.0);
                ui.label(
                    RichText::new("Output File Path")
                        .size(11.5)
                        .color(pal.text_muted),
                );
                ui.add_space(4.0);
                let te = styled_text_input(
                    ui,
                    pal,
                    egui::Id::unique("export_path_input"),
                    &mut state.path,
                    "~/Downloads/frostyterm-export.txt",
                    f32::INFINITY,
                    true,
                    false,
                );
                if state.needs_focus {
                    te.request_focus();
                    state.needs_focus = false;
                }
            });

            let mut do_save = enter;
            ui.with_layout(egui::Layout::bottom_up(egui::Align::LEFT), |ui| {
                modal_footer(
                    ui,
                    pal,
                    Some("Saves active scrollback buffer"),
                    None,
                    |ui| {
                        if keycap_button(ui, "Esc", "Cancel", ActionTone::Neutral, pal).clicked() {
                            actions.push(UiAction::CloseModal);
                        }
                        if keycap_button(ui, "Enter", "Save File", ActionTone::Primary, pal)
                            .clicked()
                        {
                            do_save = true;
                        }
                    },
                );
            });

            if do_save {
                let expanded = expand_tilde(&state.path);
                actions.push(UiAction::ExportScrollback {
                    path: PathBuf::from(expanded),
                    as_markdown: state.as_markdown,
                });
                actions.push(UiAction::CloseModal);
            }
        },
    );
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

    let enter = ctx.input(|i| i.key_pressed(Key::Enter));

    let pal = &UiPalette::from_config(cfg);
    modal_shell(
        ctx,
        UiState::frosted_frame(cfg),
        "Rename Tab",
        [420.0, 196.0],
        |ui| {
            if modal_header(ui, pal, "TAB", "Rename Active Tab", None) {
                actions.push(UiAction::CloseModal);
            }

            recessed_card(ui, pal, false, |ui| {
                let id = egui::Id::unique("rename_tab_input");
            let resp = styled_text_input(
                ui,
                pal,
                id,
                buf,
                "Tab title...",
                f32::INFINITY,
                false,
                false,
            );
            if !ui.ctx().memory(|m| m.has_focus(id)) && !resp.lost_focus() {
                resp.request_focus();
            }
        });

        let mut do_apply = enter;
        ui.with_layout(egui::Layout::bottom_up(egui::Align::LEFT), |ui| {
            modal_footer(ui, pal, None, None, |ui| {
                if keycap_button(ui, "Esc", "Cancel", ActionTone::Neutral, pal).clicked() {
                    actions.push(UiAction::CloseModal);
                }
                if keycap_button(ui, "Enter", "Apply", ActionTone::Primary, pal).clicked() {
                    do_apply = true;
                }
            });
        });

        if do_apply {
            let name = buf.trim().to_string();
            actions.push(UiAction::RenameActiveTab(name));
            actions.push(UiAction::CloseModal);
        }
    });
}

pub fn draw_help_modal(ctx: &egui::Context, cfg: &Config, actions: &mut Vec<UiAction>) {
    if ctx.input(|i| i.key_pressed(Key::Escape)) {
        actions.push(UiAction::CloseModal);
        return;
    }

    let pal = &UiPalette::from_config(cfg);
    modal_shell(
        ctx,
        UiState::frosted_frame(cfg),
        "FrostyTerm Help",
        [740.0, 520.0],
        |ui| {
        let count_pill = format!("{} commands", SLASH_COMMANDS.len());
        if modal_header(
            ui,
            pal,
            "HELP",
            "FrostyTerm Commands & Shortcuts",
            Some((&count_pill, BadgeTone::Accent)),
        ) {
            actions.push(UiAction::CloseModal);
        }

        let hint_line = if cfg!(target_os = "macos") {
            "Drag window: top edge or Option + Click  ·  Links: Cmd + Click  ·  Cmd+C/V/T/W  ·  Panes: Option + Arrows"
        } else {
            "Drag window: top edge or Alt + Click  ·  Links: Ctrl + Click  ·  Smart Ctrl+C  ·  Panes: Alt + Arrows"
        };
        toolbar_card(ui, pal, |ui| {
            ui.label(RichText::new(hint_line).size(11.5).color(pal.text_muted));
        });
        ui.add_space(8.0);

        recessed_card(ui, pal, false, |ui| {
            let scroll_h = (ui.available_height() - 68.0).max(120.0);
            egui::ScrollArea::vertical().max_height(scroll_h).show(ui, |ui| {
                for cmd in SLASH_COMMANDS {
                    ui.horizontal(|ui| {
                        let btn = ui.add(
                            egui::Button::new(
                                RichText::new(format!("{:<20}", cmd.usage))
                                    .monospace()
                                    .size(12.0)
                                    .strong()
                                    .color(pal.accent),
                            )
                            .fill(pal.selection_bg)
                            .stroke(Stroke::new(1.0, pal.border))
                            .corner_radius(CornerRadius::same(7))
                            .min_size(egui::vec2(170.0, 24.0)),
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
                        status_pill(ui, pal, cmd.category.label(), BadgeTone::Muted);
                        ui.label(
                            RichText::new(cmd.description)
                                .size(12.0)
                                .color(pal.text_primary),
                        );
                    });
                    ui.add_space(3.0);
                }
            });
        });

        ui.with_layout(egui::Layout::bottom_up(egui::Align::LEFT), |ui| {
            modal_footer(
                ui,
                pal,
                Some("Click any command pill to run or insert into prompt"),
                None,
                |ui| {
                    if keycap_button(ui, "Esc", "Close", ActionTone::Neutral, pal).clicked() {
                        actions.push(UiAction::CloseModal);
                    }
                },
            );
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

    let pal = &UiPalette::from_config(cfg);
    modal_shell(
        ctx,
        UiState::frosted_frame(cfg),
        "Resize Window",
        [520.0, 368.0],
        |ui| {
        if modal_header(
            ui,
            pal,
            "SIZE",
            "Window Resize",
            Some((display_server.label(), BadgeTone::Accent)),
        ) {
            actions.push(UiAction::CloseModal);
        }

        let resize_subtitle = if display_server.is_wayland() {
            "Wayland doesn't let apps move themselves on screen. Pick a preset or enter custom window dimensions."
        } else {
            "Pick a preset or enter custom window dimensions."
        };
        ui.label(
            RichText::new(resize_subtitle)
                .size(11.5)
                .color(pal.text_muted),
        );
        ui.add_space(8.0);

        section_card(ui, pal, "Presets", None, |ui| {
            ui.horizontal_wrapped(|ui| {
                for (label, w, h) in [
                    ("Compact (820×520)", 820, 520),
                    ("Standard (1080×680)", 1080, 680),
                    ("Ultrawide (1240×1020)", 1240, 1020),
                    ("Wide Focus (1680×920)", 1680, 920),
                ] {
                    if pill_button(ui, label, ActionTone::AccentOutline, pal).clicked() {
                        state.width = w;
                        state.height = h;
                        actions.push(UiAction::ApplyWaylandWindowSize {
                            width: w,
                            height: h,
                        });
                    }
                }
            });
        });
        ui.add_space(8.0);

        section_card(ui, pal, "Custom Dimensions", None, |ui| {
            ui.add(egui::Slider::new(&mut state.width, 420..=3840).text("Width (px)"));
            ui.add(egui::Slider::new(&mut state.height, 280..=2160).text("Height (px)"));
        });

        ui.with_layout(egui::Layout::bottom_up(egui::Align::LEFT), |ui| {
            modal_footer(ui, pal, None, None, |ui| {
                if pill_button(ui, "Apply Size", ActionTone::Primary, pal).clicked() {
                    actions.push(UiAction::ApplyWaylandWindowSize {
                        width: state.width,
                        height: state.height,
                    });
                    actions.push(UiAction::CloseModal);
                }
                if keycap_button(ui, "Esc", "Close", ActionTone::Neutral, pal).clicked() {
                    actions.push(UiAction::CloseModal);
                }
                if pill_button(ui, "Drag Window", ActionTone::Neutral, pal).clicked() {
                    actions.push(UiAction::CloseModal);
                    actions.push(UiAction::StartDragWindow);
                }
            });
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
                ui.horizontal(|ui| {
                    let (dot_rect, _) =
                        ui.allocate_exact_size(egui::vec2(8.0, 8.0), egui::Sense::hover());
                    ui.painter().circle_filled(dot_rect.center(), 4.0, pal.accent);
                    ui.label(RichText::new(message).size(12.5).color(pal.text_primary));
                });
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
