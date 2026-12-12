use crate::commands::{SLASH_COMMANDS, matching_autocomplete, parse_slash_command};
use crate::config::{Config, ThemePreset};
use crate::system::keyring::SshCatalog;
use crate::system::shell_quote;
use crate::system::x11_wayland::DisplayServer;
use crate::terminal::{Bookmark, BookmarkStore, HistoryStore, SearchMatch};
use crate::ui::tab_bar::TAB_BAR_HEIGHT_LOGICAL;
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
            width: cur_w.clamp(420, 3840),
            height: cur_h.clamp(280, 2160),
        }
    }
}

#[derive(Debug, Clone)]
pub struct SearchBarState {
    pub query: String,
    pub matches: Vec<SearchMatch>,
    pub current_idx: usize,
    pub regex_error: Option<String>,
    pub needs_focus: bool,
}

impl Default for SearchBarState {
    fn default() -> Self {
        Self {
            query: String::new(),
            matches: Vec::new(),
            current_idx: 0,
            regex_error: None,
            needs_focus: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedFindQuery<'a> {
    pub pattern: &'a str,
    pub case_sensitive: bool,
    pub regex: bool,
    pub whole_word: bool,
    pub is_close_command: bool,
}

pub fn parse_find_query(raw: &str) -> ParsedFindQuery<'_> {
    let trimmed = raw.trim();
    if matches!(trimmed, ":q" | "/close" | "/exit") {
        return ParsedFindQuery {
            pattern: "",
            case_sensitive: false,
            regex: false,
            whole_word: false,
            is_close_command: true,
        };
    }

    let mut rest = raw.trim_start();
    let mut case_sensitive = false;
    let mut regex = false;
    let mut whole_word = false;

    loop {
        if let Some(after) = rest.strip_prefix("-- ") {
            rest = after;
            break;
        }
        if rest == "--" {
            rest = "";
            break;
        }
        let (tok, after_ws) = match rest.find(char::is_whitespace) {
            Some(idx) => (&rest[..idx], rest[idx..].trim_start()),
            None => (rest, ""),
        };
        if tok.len() >= 2
            && tok.starts_with('-')
            && tok[1..].chars().all(|c| matches!(c, 'c' | 'r' | 'w'))
        {
            for ch in tok[1..].chars() {
                match ch {
                    'c' => case_sensitive = true,
                    'r' => regex = true,
                    'w' => whole_word = true,
                    _ => {}
                }
            }
            rest = after_ws;
            if rest.is_empty() {
                break;
            }
        } else {
            break;
        }
    }

    ParsedFindQuery {
        pattern: rest,
        case_sensitive,
        regex,
        whole_word,
        is_close_command: false,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PaletteKind {
    Command,
    Theme,
    Ssh,
    Sftp,
    Bookmark,
}

impl PaletteKind {
    pub fn label(self) -> &'static str {
        match self {
            PaletteKind::Command => "Command",
            PaletteKind::Theme => "Theme",
            PaletteKind::Ssh => "SSH",
            PaletteKind::Sftp => "SFTP",
            PaletteKind::Bookmark => "Bookmark",
        }
    }

    pub fn tone(self) -> BadgeTone {
        match self {
            PaletteKind::Command | PaletteKind::Theme => BadgeTone::Accent,
            PaletteKind::Ssh | PaletteKind::Sftp | PaletteKind::Bookmark => BadgeTone::Muted,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PaletteExecute {
    SlashCommand(String),
    ThemePreset(String),
    ConnectSsh {
        command: String,
        target_hint: String,
    },
    OpenSftp {
        host_id: String,
        remote_dir: Option<String>,
    },
    CdBookmark(String),
}

#[derive(Debug, Clone)]
pub struct PaletteEntry {
    pub kind: PaletteKind,
    pub title: String,
    pub subtitle: String,
    pub search_text: String,
    pub action: PaletteExecute,
}

#[derive(Debug, Clone)]
pub struct CommandPaletteState {
    pub query: String,
    pub selected: usize,
    pub needs_focus: bool,
}

impl Default for CommandPaletteState {
    fn default() -> Self {
        Self {
            query: String::new(),
            selected: 0,
            needs_focus: true,
        }
    }
}

fn is_word_boundary(prev: Option<char>) -> bool {
    matches!(
        prev,
        None | Some(' ' | '/' | ':' | '-' | '_' | '|' | '@' | '.')
    )
}

fn score_single_token(token: &[char], cand: &[char]) -> Option<i32> {
    if token.is_empty() {
        return Some(0);
    }
    if token.len() <= cand.len() {
        let mut best_sub: Option<i32> = None;
        for start in 0..=cand.len() - token.len() {
            if cand[start..start + token.len()] == *token {
                let boundary = is_word_boundary(start.checked_sub(1).map(|i| cand[i]));
                let score = 200
                    + if boundary { 80 } else { 0 }
                    + if start == 0 { 40 } else { 0 }
                    - (start as i32 * 2);
                best_sub = Some(best_sub.map_or(score, |b| b.max(score)));
            }
        }
        if best_sub.is_some() {
            return best_sub;
        }
    }

    let mut score = 0i32;
    let mut ti = 0usize;
    let mut prev_match_idx: Option<usize> = None;
    for (ci, &ch) in cand.iter().enumerate() {
        if ti < token.len() && ch == token[ti] {
            score += 20;
            if is_word_boundary(ci.checked_sub(1).map(|i| cand[i])) {
                score += 25;
            }
            if prev_match_idx.is_some_and(|p| p + 1 == ci) {
                score += 18;
            }
            if ci == 0 {
                score += 15;
            }
            prev_match_idx = Some(ci);
            ti += 1;
        }
    }
    if ti == token.len() {
        Some(score - (cand.len() as i32 / 4))
    } else {
        None
    }
}

/// Scores how well a whitespace-delimited fuzzy query matches `candidate`.
/// Every non-empty token must match (substring or ordered subsequence).
pub fn fuzzy_match_score(query: &str, candidate: &str) -> Option<i32> {
    let trimmed = query.trim();
    if trimmed.is_empty() {
        return Some(0);
    }
    let cand_chars: Vec<char> = candidate.to_lowercase().chars().collect();
    let mut total = 0i32;
    for part in trimmed.split_whitespace() {
        let tok: Vec<char> = part.to_lowercase().chars().collect();
        total += score_single_token(&tok, &cand_chars)?;
    }
    Some(total - (cand_chars.len() as i32 / 8))
}

pub fn score_palette_entry(query: &str, entry: &PaletteEntry) -> Option<i32> {
    if query.trim().is_empty() {
        return Some(0);
    }
    if let Some(title_score) = fuzzy_match_score(query, &entry.title) {
        return Some(title_score + 500 - (entry.title.chars().count() as i32));
    }
    fuzzy_match_score(query, &entry.search_text)
        .map(|s| s - (entry.title.chars().count() as i32 / 2))
}

pub fn build_command_palette_entries(
    ssh_catalog: &SshCatalog,
    bookmarks: &BookmarkStore,
) -> Vec<PaletteEntry> {
    let mut entries = Vec::new();
    for spec in SLASH_COMMANDS {
        entries.push(PaletteEntry {
            kind: PaletteKind::Command,
            title: spec.name.to_string(),
            subtitle: format!("{} — {}", spec.usage, spec.description),
            search_text: format!("{} {} {}", spec.name, spec.usage, spec.description),
            action: PaletteExecute::SlashCommand(spec.name.to_string()),
        });
        if spec.name == "/split" {
            for (arg, desc) in [
                ("h", "Split horizontally (left | right)"),
                ("v", "Split vertically (top / bottom)"),
                ("balance", "Equalize all split pane ratios in active tab"),
            ] {
                let cmd = format!("/split {arg}");
                entries.push(PaletteEntry {
                    kind: PaletteKind::Command,
                    title: cmd.clone(),
                    subtitle: desc.to_string(),
                    search_text: format!("{cmd} split pane {desc}"),
                    action: PaletteExecute::SlashCommand(cmd),
                });
            }
        }
    }

    for preset in ThemePreset::all() {
        let luma = (preset.bg[0] as u32 * 299 + preset.bg[1] as u32 * 587 + preset.bg[2] as u32 * 114)
            / 1000;
        let mode = if luma > 128 { "light" } else { "dark" };
        let title = format!("Theme: {}", preset.name);
        entries.push(PaletteEntry {
            kind: PaletteKind::Theme,
            title: title.clone(),
            subtitle: format!("Switch to {} {mode} theme", preset.name),
            search_text: format!("{title} {mode} theme preset"),
            action: PaletteExecute::ThemePreset(preset.name.to_string()),
        });
    }

    for host in &ssh_catalog.hosts {
        let target = host.display_target();
        let title = if host.label.trim().is_empty() {
            target.clone()
        } else {
            format!("{} ({target})", host.label.trim())
        };
        let command = host.build_command();
        entries.push(PaletteEntry {
            kind: PaletteKind::Ssh,
            title: title.clone(),
            subtitle: command.clone(),
            search_text: format!("ssh {title} {target} {command}"),
            action: PaletteExecute::ConnectSsh {
                command,
                target_hint: target,
            },
        });
        let sftp_cmd = host.build_sftp_command();
        let remote_dir = {
            let trimmed = host.sftp_remote_dir.trim();
            (!trimmed.is_empty()).then(|| trimmed.to_string())
        };
        entries.push(PaletteEntry {
            kind: PaletteKind::Sftp,
            title: format!("SFTP: {title}"),
            subtitle: sftp_cmd.clone(),
            search_text: format!("sftp {title} {sftp_cmd}"),
            action: PaletteExecute::OpenSftp {
                host_id: host.id.clone(),
                remote_dir,
            },
        });
    }

    for bm in &bookmarks.bookmarks {
        let title = format!("cd {}", bm.label);
        entries.push(PaletteEntry {
            kind: PaletteKind::Bookmark,
            title: title.clone(),
            subtitle: bm.path.clone(),
            search_text: format!("bookmark {title} {}", bm.path),
            action: PaletteExecute::CdBookmark(bm.path.clone()),
        });
    }

    entries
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
    tab_bar_visible: bool,
) -> Option<egui::Rect> {
    let top_y = liquid_glass_pill_top_y(tab_bar_visible);
    let rect = draw_liquid_glass_pill(
        ctx,
        cfg,
        egui::Id::unique("pw_autofill_prompt"),
        top_y,
        |ui, pal| {
            ui.label(
                RichText::new("Enter · Esc")
                    .size(12.5)
                    .color(pal.text_muted),
            );
            ui.add_space(6.0);
            ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                ui.add(
                    egui::Label::new(
                        RichText::new(message)
                            .size(15.5)
                            .color(pal.text_primary),
                    )
                    .truncate(),
                );
            });
        },
    );
    Some(rect)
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
                    let total_avail = ui.available_width();
                    let save_reserve = 74.0;
                    let label_w = ((total_avail - save_reserve) * 0.28).clamp(80.0, 140.0);
                    ui.horizontal(|ui| {
                        let lbl_edit = styled_text_input(
                            ui,
                            pal,
                            egui::Id::unique("bookmark_label_input"),
                            &mut state.new_label,
                            "Label",
                            label_w,
                            false,
                            false,
                        );
                        if state.needs_focus {
                            lbl_edit.request_focus();
                            state.needs_focus = false;
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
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
                            ui.add_space(4.0);
                            styled_text_input(
                                ui,
                                pal,
                                egui::Id::unique("bookmark_path_input"),
                                &mut state.new_path,
                                "/path/to/directory",
                                f32::INFINITY,
                                true,
                                false,
                            );
                        });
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
            "Find toggle: Cmd+F (-c/-r/-w, :q)  ·  Palette: Cmd+Shift+P  ·  Zoom: Cmd+Shift+Z  ·  Prompts: Cmd+↑/↓  ·  Drag: Option+Click"
        } else {
            "Find toggle: Ctrl+Shift+F (-c/-r/-w, :q)  ·  Palette: Ctrl+Shift+P  ·  Zoom: Ctrl+Shift+Z  ·  Prompts: Ctrl+Shift+↑/↓  ·  Drag: Alt+Click"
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

pub fn filter_and_rank_palette_entries<'a>(
    entries: &'a [PaletteEntry],
    query: &str,
) -> Vec<&'a PaletteEntry> {
    if query.trim().is_empty() {
        return entries.iter().collect();
    }
    let mut scored: Vec<(i32, usize, &'a PaletteEntry)> = entries
        .iter()
        .enumerate()
        .filter_map(|(idx, e)| score_palette_entry(query, e).map(|score| (score, idx, e)))
        .collect();
    scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    scored.into_iter().map(|(_, _, e)| e).collect()
}

fn push_palette_execution(action: &PaletteExecute, actions: &mut Vec<UiAction>) {
    actions.push(UiAction::CloseModal);
    match action {
        PaletteExecute::SlashCommand(raw) => {
            actions.push(UiAction::RunSlashCommand(parse_slash_command(raw)));
        }
        PaletteExecute::ThemePreset(name) => {
            actions.push(UiAction::RunSlashCommand(
                crate::commands::ParsedSlashCommand::Theme(Some(name.clone())),
            ));
        }
        PaletteExecute::ConnectSsh {
            command,
            target_hint,
        } => {
            actions.push(UiAction::ConnectSsh {
                command: command.clone(),
                new_tab: false,
                target_hint: target_hint.clone(),
            });
        }
        PaletteExecute::OpenSftp {
            host_id,
            remote_dir,
        } => {
            actions.push(UiAction::OpenSftpBrowser {
                host_id: Some(host_id.clone()),
                remote_dir: remote_dir.clone(),
            });
        }
        PaletteExecute::CdBookmark(path) => {
            let expanded = expand_tilde(path);
            let cmd = format!("cd {}\n", shell_quote(&expanded));
            actions.push(UiAction::SendBytesToActivePane(cmd.into_bytes()));
        }
    }
}

pub fn draw_command_palette(
    ctx: &egui::Context,
    cfg: &Config,
    state: &mut CommandPaletteState,
    ssh_catalog: &SshCatalog,
    bookmarks: &BookmarkStore,
    actions: &mut Vec<UiAction>,
) {
    let entries = build_command_palette_entries(ssh_catalog, bookmarks);
    let matches = filter_and_rank_palette_entries(&entries, &state.query);
    if !matches.is_empty() {
        state.selected = state.selected.min(matches.len() - 1);
    } else {
        state.selected = 0;
    }

    let key_esc = ctx.input(|i| i.key_pressed(Key::Escape));
    let key_down = ctx.input(|i| i.key_pressed(Key::ArrowDown));
    let key_up = ctx.input(|i| i.key_pressed(Key::ArrowUp));
    let key_enter = ctx.input(|i| i.key_pressed(Key::Enter));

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
    if key_enter && let Some(entry) = matches.get(state.selected) {
        push_palette_execution(&entry.action, actions);
        return;
    }

    let pal = &UiPalette::from_config(cfg);
    modal_shell(
        ctx,
        UiState::frosted_frame(cfg),
        "Command Palette",
        [680.0, 470.0],
        |ui| {
            let count_pill = format!("{} items", matches.len());
            if modal_header(
                ui,
                pal,
                "CMD",
                "Command Palette",
                Some((&count_pill, BadgeTone::Accent)),
            ) {
                actions.push(UiAction::CloseModal);
            }

            toolbar_card(ui, pal, |ui| {
                let te = styled_text_input(
                    ui,
                    pal,
                    egui::Id::unique("command_palette_input"),
                    &mut state.query,
                    "Type a command, theme, SSH host, or bookmark...",
                    f32::INFINITY,
                    true,
                    false,
                );
                if te.changed() {
                    state.selected = 0;
                }
                if state.needs_focus {
                    te.request_focus();
                    state.needs_focus = false;
                }
            });
            ui.add_space(8.0);

            recessed_card(ui, pal, false, |ui| {
                let scroll_h = (ui.available_height() - 68.0).max(120.0);
                egui::ScrollArea::vertical()
                    .max_height(scroll_h)
                    .show(ui, |ui| {
                        if matches.is_empty() {
                            ui.label(
                                RichText::new("No matching commands, themes, SSH hosts, or bookmarks.")
                                    .color(pal.text_muted),
                            );
                        }
                        for (idx, entry) in matches.iter().enumerate() {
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
                                .inner_margin(egui::Margin::symmetric(9, 6))
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.horizontal(|ui| {
                                        status_pill(
                                            ui,
                                            pal,
                                            entry.kind.label(),
                                            entry.kind.tone(),
                                        );
                                        ui.add_space(6.0);
                                        ui.label(
                                            RichText::new(&entry.title)
                                                .monospace()
                                                .size(12.5)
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
                                                RichText::new(&entry.subtitle)
                                                    .size(11.5)
                                                    .color(pal.text_muted),
                                            )
                                            .truncate(),
                                        );
                                    });
                                })
                                .response;
                            if is_sel {
                                resp.scroll_to_me(Some(egui::Align::Center));
                            }
                            let click_resp = resp
                                .interact(egui::Sense::click())
                                .on_hover_cursor(egui::CursorIcon::PointingHand);
                            if click_resp.clicked() {
                                push_palette_execution(&entry.action, actions);
                            }
                        }
                    });
            });

            ui.with_layout(egui::Layout::bottom_up(egui::Align::LEFT), |ui| {
                modal_footer(
                    ui,
                    pal,
                    Some("Enter Execute · ↑↓ Navigate"),
                    None,
                    |ui| {
                        if keycap_button(ui, "Esc", "Close", ActionTone::Neutral, pal).clicked() {
                            actions.push(UiAction::CloseModal);
                        }
                    },
                );
            });
        },
    );
}

fn blend_rgb(a: [u8; 3], b: [u8; 3], t: f32) -> [u8; 3] {
    let mix = |x: u8, y: u8| -> u8 {
        ((x as f32) + ((y as f32) - (x as f32)) * t)
            .round()
            .clamp(0.0, 255.0) as u8
    };
    [mix(a[0], b[0]), mix(a[1], b[1]), mix(a[2], b[2])]
}

fn draw_pill_modifier_text_badge(ui: &mut egui::Ui, pal: &UiPalette, label: &str) {
    let badge_bg = Color32::from_rgba_unmultiplied(
        pal.accent.r(),
        pal.accent.g(),
        pal.accent.b(),
        if pal.is_light { 36 } else { 42 },
    );
    egui::Frame::NONE
        .fill(badge_bg)
        .stroke(Stroke::new(
            1.0,
            Color32::from_rgba_unmultiplied(pal.accent.r(), pal.accent.g(), pal.accent.b(), 95),
        ))
        .corner_radius(CornerRadius::same(7))
        .inner_margin(egui::Margin::symmetric(6, 2))
        .show(ui, |ui| {
            ui.label(
                RichText::new(label)
                    .monospace()
                    .size(11.0)
                    .strong()
                    .color(pal.accent),
            );
        });
}

pub fn liquid_glass_pill_top_y(tab_bar_visible: bool) -> f32 {
    if tab_bar_visible {
        TAB_BAR_HEIGHT_LOGICAL + 14.0
    } else {
        18.0
    }
}

/// Computes the exact centered top liquid-glass capsule rectangle (`520×48` clamped smoothly on
/// narrow viewports) aligned to whole logical pixels.
pub fn liquid_glass_pill_rect(viewport: egui::Rect, top_y: f32) -> egui::Rect {
    let pill_w = (viewport.width() - 32.0).clamp(260.0, 520.0);
    let pill_h = 48.0_f32;
    let x = (viewport.left() + (viewport.width() - pill_w) * 0.5).round();
    egui::Rect::from_min_size(egui::pos2(x, top_y.round()), egui::vec2(pill_w, pill_h))
}

/// Renders the shared full-capsule liquid-glass pill surface used by `/find` and the Keyring
/// autofill prompt. Interior widgets are laid out right-to-left (`Align::Center`) inside symmetric
/// horizontal padding so right-side hints/badges stay vertically centered without shifting.
pub fn draw_liquid_glass_pill(
    ctx: &egui::Context,
    cfg: &Config,
    area_id: egui::Id,
    top_y: f32,
    add_contents: impl FnOnce(&mut egui::Ui, &UiPalette),
) -> egui::Rect {
    let pal = UiPalette::from_config(cfg);
    let target_rect = liquid_glass_pill_rect(ctx.viewport_rect(), top_y);
    let pill_w = target_rect.width();
    let pill_h = target_rect.height();
    let pill_r = cfg.find_bar_border_radius.clamp(0.0, pill_h * 0.5);

    let body_rgb = blend_rgb(
        cfg.bg_color,
        cfg.accent_color,
        if pal.is_light { 0.09 } else { 0.14 },
    );
    let body_alpha = if pal.is_light {
        (cfg.find_bar_opacity * 155.0).round().clamp(40.0, 220.0) as u8
    } else {
        (cfg.find_bar_opacity * 112.0).round().clamp(28.0, 195.0) as u8
    };
    let glass_body =
        Color32::from_rgba_unmultiplied(body_rgb[0], body_rgb[1], body_rgb[2], body_alpha);

    let outer_stroke_col = if pal.is_light {
        Color32::from_rgba_unmultiplied(255, 255, 255, 165)
    } else {
        Color32::from_rgba_unmultiplied(255, 255, 255, 68)
    };
    let top_sheen_col = if pal.is_light {
        Color32::from_rgba_unmultiplied(255, 255, 255, 210)
    } else {
        Color32::from_rgba_unmultiplied(255, 255, 255, 125)
    };
    let bot_rim_col = Color32::from_rgba_unmultiplied(
        cfg.accent_color[0],
        cfg.accent_color[1],
        cfg.accent_color[2],
        if pal.is_light { 70 } else { 85 },
    );

    let area_resp = egui::Area::new(area_id)
        .fixed_pos(target_rect.min)
        .order(egui::Order::Foreground)
        .show(ctx, |ui| {
            let (pill_rect, _) =
                ui.allocate_exact_size(egui::vec2(pill_w, pill_h), egui::Sense::hover());
            let painter = ui.painter();

            // 1. Soft ambient outer glow / shadow behind the capsule
            let shadow_steps: &[(f32, u8)] = if pal.is_light {
                &[(9.0, 7), (5.0, 11), (2.0, 16)]
            } else {
                &[(9.0, 10), (5.0, 16), (2.0, 24)]
            };
            for &(expand, alpha) in shadow_steps {
                let r = (pill_r + expand).round().clamp(0.0, 255.0) as u8;
                painter.rect_filled(
                    pill_rect.expand(expand),
                    CornerRadius::same(r),
                    Color32::from_rgba_unmultiplied(0, 0, 0, alpha),
                );
            }

            // 2. Translucent liquid-glass body
            let body_cr = CornerRadius::same(pill_r.round() as u8);
            painter.rect_filled(pill_rect, body_cr, glass_body);

            // 3. Specular liquid-glass rim (1.25px outer + top sheen + bottom accent rim)
            painter.rect_stroke(
                pill_rect,
                body_cr,
                Stroke::new(1.25, outer_stroke_col),
                egui::StrokeKind::Inside,
            );
            let inner_rect = pill_rect.shrink(1.25);
            let inner_cr = CornerRadius::same((pill_r - 1.25).max(0.0).round() as u8);
            let top_clip = egui::Rect::from_min_max(
                pill_rect.min,
                egui::pos2(pill_rect.max.x, pill_rect.center().y),
            );
            painter.with_clip_rect(top_clip).rect_stroke(
                inner_rect,
                inner_cr,
                Stroke::new(1.0, top_sheen_col),
                egui::StrokeKind::Inside,
            );
            let bot_clip = egui::Rect::from_min_max(
                egui::pos2(pill_rect.min.x, pill_rect.center().y),
                pill_rect.max,
            );
            painter.with_clip_rect(bot_clip).rect_stroke(
                inner_rect,
                inner_cr,
                Stroke::new(1.0, bot_rim_col),
                egui::StrokeKind::Inside,
            );

            let inner_pad = pill_rect.shrink2(egui::vec2(20.0, 6.0));
            ui.scope_builder(
                egui::UiBuilder::new()
                    .max_rect(inner_pad)
                    .layout(egui::Layout::right_to_left(egui::Align::Center)),
                |ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    add_contents(ui, &pal);
                },
            );

            pill_rect
        });
    area_resp.inner
}

pub fn draw_search_bar(
    ctx: &egui::Context,
    cfg: &Config,
    state: &mut SearchBarState,
    tab_bar_visible: bool,
    actions: &mut Vec<UiAction>,
) -> Option<egui::Rect> {
    let top_y = liquid_glass_pill_top_y(tab_bar_visible);
    let (flag_case, flag_regex, flag_word, is_close_cmd, pattern_empty, query_empty) = {
        let p = parse_find_query(&state.query);
        (
            p.case_sensitive,
            p.regex,
            p.whole_word,
            p.is_close_command,
            p.pattern.is_empty(),
            state.query.is_empty(),
        )
    };
    let has_any_flag = flag_case || flag_regex || flag_word;

    let rect = draw_liquid_glass_pill(
        ctx,
        cfg,
        egui::Id::unique("floating_search_bar"),
        top_y,
        |ui, pal| {
            if !query_empty {
                if is_close_cmd {
                    ui.label(
                        RichText::new("close [Enter]")
                            .size(12.0)
                            .color(pal.accent),
                    );
                } else if state.regex_error.is_some() {
                    ui.label(
                        RichText::new("invalid regex")
                            .size(12.0)
                            .color(pal.danger),
                    );
                } else if !pattern_empty {
                    let (count_text, count_col) = if state.matches.is_empty() {
                        ("0 / 0".to_string(), pal.warning)
                    } else {
                        (
                            format!("{} / {}", state.current_idx + 1, state.matches.len()),
                            pal.text_muted,
                        )
                    };
                    ui.label(
                        RichText::new(count_text)
                            .monospace()
                            .size(12.5)
                            .color(count_col),
                    );
                }

                if has_any_flag {
                    if flag_word {
                        draw_pill_modifier_text_badge(ui, pal, "W");
                    }
                    if flag_regex {
                        draw_pill_modifier_text_badge(ui, pal, ".*");
                    }
                    if flag_case {
                        draw_pill_modifier_text_badge(ui, pal, "Aa");
                    }
                }
            }

            let edit_w = ui.available_width().max(80.0);
            let edit_resp = ui.add(
                egui::TextEdit::singleline(&mut state.query)
                    .id(egui::Id::unique("search_bar_input"))
                    .frame(egui::Frame::NONE)
                    .hint_text(
                        RichText::new("Search…  (-c case · -r regex · -w word · :q or Esc)")
                            .size(15.0)
                            .color(pal.text_subtle),
                    )
                    .font(egui::FontId::proportional(15.5))
                    .text_color(pal.text_primary)
                    .desired_width(edit_w),
            );
            if state.needs_focus || !edit_resp.has_focus() {
                edit_resp.request_focus();
                state.needs_focus = false;
            }
            if edit_resp.changed() {
                actions.push(UiAction::SearchQueryChanged);
            }
        },
    );
    Some(rect)
}

pub fn draw_file_drop_overlay(
    ctx: &egui::Context,
    cfg: &Config,
    window_border_radius: f32,
) {
    let pal = UiPalette::from_config(cfg);
    let screen = ctx.viewport_rect();
    let painter = ctx.layer_painter(egui::LayerId::new(
        egui::Order::Foreground,
        egui::Id::unique("file_drop_overlay_border"),
    ));
    let fill = Color32::from_rgba_unmultiplied(pal.accent.r(), pal.accent.g(), pal.accent.b(), 18);
    let stroke = Stroke::new(
        2.0,
        Color32::from_rgba_unmultiplied(pal.accent.r(), pal.accent.g(), pal.accent.b(), 190),
    );
    let radius = (window_border_radius - 6.0).max(8.0);
    painter.rect(
        screen.shrink(6.0),
        CornerRadius::same(radius.round() as u8),
        fill,
        stroke,
        egui::StrokeKind::Inside,
    );

    egui::Area::new(egui::Id::unique("file_drop_overlay_pill"))
        .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
        .interactable(false)
        .order(egui::Order::Foreground)
        .show(ctx, |ui| {
            UiState::pill_frame(cfg).show(ui, |ui| {
                ui.horizontal(|ui| {
                    accent_tag(ui, &pal, "DROP");
                    ui.label(
                        RichText::new("Drop files to paste paths")
                            .size(13.0)
                            .strong()
                            .color(pal.text_primary),
                    );
                });
            });
        });
}

pub fn draw_scroll_to_bottom_pill(
    ctx: &egui::Context,
    cfg: &Config,
    unread_output: bool,
    toast_visible: bool,
    actions: &mut Vec<UiAction>,
) {
    let pal = UiPalette::from_config(cfg);
    let offset_y = if toast_visible { -64.0 } else { -20.0 };
    let border_col = if unread_output { pal.accent } else { pal.border };
    let frame = egui::Frame::NONE
        .fill(pal.card_bg)
        .stroke(Stroke::new(1.1, border_col))
        .corner_radius(CornerRadius::same(18))
        .inner_margin(egui::Margin::symmetric(12, 7));

    egui::Area::new(egui::Id::unique("scroll_to_bottom_pill"))
        .anchor(Align2::RIGHT_BOTTOM, [-20.0, offset_y])
        .order(egui::Order::Foreground)
        .show(ctx, |ui| {
            let resp = frame
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        if unread_output {
                            let (dot_rect, _) =
                                ui.allocate_exact_size(egui::vec2(8.0, 8.0), egui::Sense::hover());
                            ui.painter().circle_filled(dot_rect.center(), 4.0, pal.accent);
                        }
                        let text = if unread_output {
                            "↓ New output"
                        } else {
                            "↓ Jump to bottom"
                        };
                        ui.label(
                            RichText::new(text)
                                .size(12.0)
                                .strong()
                                .color(pal.text_primary),
                        );
                    });
                })
                .response
                .interact(egui::Sense::click())
                .on_hover_cursor(egui::CursorIcon::PointingHand);
            if resp.clicked() {
                actions.push(UiAction::ScrollActivePaneToBottom);
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::system::keyring::SshHost;

    #[test]
    fn command_palette_fuzzy_ranking_prioritizes_expected_matches() {
        let mut catalog = SshCatalog::default();
        catalog.hosts.push(SshHost {
            label: "Prod Web".to_string(),
            host: "10.0.0.5".to_string(),
            user: "ubuntu".to_string(),
            ..Default::default()
        });
        let bookmarks = BookmarkStore {
            bookmarks: vec![Bookmark {
                label: "projects".to_string(),
                path: "~/Projects".to_string(),
            }],
        };

        let entries = build_command_palette_entries(&catalog, &bookmarks);

        let theme_ranked = filter_and_rank_palette_entries(&entries, "th tok");
        assert!(!theme_ranked.is_empty());
        assert_eq!(theme_ranked[0].kind, PaletteKind::Theme);
        assert!(theme_ranked[0].title.contains("Tokyo Night"));

        let split_ranked = filter_and_rank_palette_entries(&entries, "sp v");
        assert!(!split_ranked.is_empty());
        assert_eq!(split_ranked[0].title, "/split v");

        let ssh_ranked = filter_and_rank_palette_entries(&entries, "prod web");
        assert!(!ssh_ranked.is_empty());
        assert_eq!(ssh_ranked[0].kind, PaletteKind::Ssh);

        assert!(fuzzy_match_score("zzzz", "Theme: Tokyo Night").is_none());
    }

    #[test]
    fn parse_find_query_supports_inline_flags_escapes_and_close_commands() {
        assert_eq!(
            parse_find_query("hello world"),
            ParsedFindQuery {
                pattern: "hello world",
                case_sensitive: false,
                regex: false,
                whole_word: false,
                is_close_command: false,
            }
        );
        assert_eq!(
            parse_find_query("-c Error"),
            ParsedFindQuery {
                pattern: "Error",
                case_sensitive: true,
                regex: false,
                whole_word: false,
                is_close_command: false,
            }
        );
        assert_eq!(
            parse_find_query("-rw \\d+"),
            ParsedFindQuery {
                pattern: "\\d+",
                case_sensitive: false,
                regex: true,
                whole_word: true,
                is_close_command: false,
            }
        );
        assert_eq!(
            parse_find_query("-wcr foo"),
            ParsedFindQuery {
                pattern: "foo",
                case_sensitive: true,
                regex: true,
                whole_word: true,
                is_close_command: false,
            }
        );
        assert_eq!(
            parse_find_query("-c -r error\\d+"),
            ParsedFindQuery {
                pattern: "error\\d+",
                case_sensitive: true,
                regex: true,
                whole_word: false,
                is_close_command: false,
            }
        );
        assert_eq!(
            parse_find_query("-- -c"),
            ParsedFindQuery {
                pattern: "-c",
                case_sensitive: false,
                regex: false,
                whole_word: false,
                is_close_command: false,
            }
        );
        assert_eq!(
            parse_find_query("-c -- -w"),
            ParsedFindQuery {
                pattern: "-w",
                case_sensitive: true,
                regex: false,
                whole_word: false,
                is_close_command: false,
            }
        );
        assert_eq!(
            parse_find_query("-x literal"),
            ParsedFindQuery {
                pattern: "-x literal",
                case_sensitive: false,
                regex: false,
                whole_word: false,
                is_close_command: false,
            }
        );

        for cmd in [":q", " :q ", "/close", "/exit"] {
            assert_eq!(
                parse_find_query(cmd),
                ParsedFindQuery {
                    pattern: "",
                    case_sensitive: false,
                    regex: false,
                    whole_word: false,
                    is_close_command: true,
                }
            );
        }
    }

    #[test]
    fn liquid_glass_pill_rect_centers_across_standard_and_narrow_viewports() {
        // Wide viewport: clamped to 520px wide, strictly centered horizontally
        let wide = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(1280.0, 800.0));
        let r_wide = liquid_glass_pill_rect(wide, 18.0);
        assert!((r_wide.width() - 520.0).abs() < f32::EPSILON);
        assert!((r_wide.height() - 48.0).abs() < f32::EPSILON);
        assert!((r_wide.center().x - wide.center().x).abs() <= 0.5);
        assert!((r_wide.top() - 18.0).abs() < f32::EPSILON);

        // Narrow viewport (360px wide): 360 - 32 = 328px wide, centered with 16px side margins
        let narrow = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(360.0, 500.0));
        let r_narrow = liquid_glass_pill_rect(narrow, 48.0);
        assert!((r_narrow.width() - 328.0).abs() < f32::EPSILON);
        assert!((r_narrow.center().x - narrow.center().x).abs() <= 0.5);

        // Ultra-narrow viewport clamps smoothly to min 260px
        let tiny = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(260.0, 400.0));
        let r_tiny = liquid_glass_pill_rect(tiny, 18.0);
        assert!((r_tiny.width() - 260.0).abs() < f32::EPSILON);
        assert!((r_tiny.center().x - tiny.center().x).abs() <= 0.5);
    }
}
