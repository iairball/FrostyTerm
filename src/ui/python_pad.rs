use crate::config::Config;
use crate::ui::overlays::expand_tilde;
use crate::ui::{
    ActionTone, BadgeTone, UiAction, UiPalette, UiState, keycap_button, modal_footer, modal_header,
    modal_shell, pill_button, recessed_card, styled_text_input, toolbar_card,
};
use egui::text::{CCursor, CCursorRange};
use egui::{Key, Modifiers, RichText, Stroke};
use std::fs;
use std::path::PathBuf;

#[derive(Debug, Clone)]
pub struct PythonPadState {
    pub code: String,
    pub save_path: String,
    pub modified: bool,
    pub status_msg: Option<String>,
    pub needs_focus: bool,
    pub editor_focused: bool,
    pub cursor_line_col: (usize, usize),
}

impl Default for PythonPadState {
    fn default() -> Self {
        let home = std::env::var("HOME").unwrap_or_else(|_| ".".to_string());
        Self {
            code: "def main():\n    print(\"Hello from FrostyTerm Python scratchpad!\")\n\nif __name__ == \"__main__\":\n    main()\n".to_string(),
            save_path: format!("{home}/Downloads/scratch.py"),
            modified: false,
            status_msg: None,
            needs_focus: true,
            editor_focused: false,
            cursor_line_col: (1, 1),
        }
    }
}

pub fn draw(
    ctx: &egui::Context,
    cfg: &Config,
    state: &mut PythonPadState,
    actions: &mut Vec<UiAction>,
) {
    let ctrl_o = ctx.input(|i| i.modifiers.command && i.key_pressed(Key::O));
    let ctrl_r = ctx.input(|i| i.modifiers.command && i.key_pressed(Key::R));
    let ctrl_shift_x =
        ctx.input(|i| i.modifiers.command && i.modifiers.shift && i.key_pressed(Key::X));
    let esc = ctx.input(|i| i.key_pressed(Key::Escape));

    if esc {
        actions.push(UiAction::CloseModal);
        return;
    }

    let mut do_save = ctrl_o;
    let mut do_run = ctrl_r;
    let mut do_run_and_save = ctrl_shift_x;

    let pal = UiPalette::from_config(cfg);
    modal_shell(
        ctx,
        UiState::frosted_frame(cfg),
        "Python Scratchpad",
        [760.0, 536.0],
        |ui| {
            let pal = &pal;
            let status = if state.modified {
                ("Modified", BadgeTone::Warning)
            } else {
                ("Saved", BadgeTone::Accent)
            };
            if modal_header(ui, pal, "PY", "Python 3 Scratchpad", Some(status)) {
                actions.push(UiAction::CloseModal);
            }

            // File Path Toolbar + Compact Clear Action
            toolbar_card(ui, pal, |ui| {
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new("File Path")
                            .size(12.0)
                            .strong()
                            .color(pal.text_muted),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if pill_button(ui, "Clear", ActionTone::Neutral, pal)
                            .on_hover_text("Clear editor buffer")
                            .clicked()
                        {
                            state.code.clear();
                            state.modified = false;
                            state.cursor_line_col = (1, 1);
                            state.status_msg = Some("Cleared editor buffer".to_string());
                            state.needs_focus = true;
                        }
                        ui.add_space(4.0);
                        styled_text_input(
                            ui,
                            pal,
                            egui::Id::unique("python_pad_save_path"),
                        &mut state.save_path,
                        "~/Downloads/scratch.py",
                        f32::INFINITY,
                        true,
                        false,
                    );
                });
            });
        });

        ui.add_space(8.0);

        // Recessed Frosted Code Editor with Aligned Line-Number Gutter & Focus Accent Ring
        let line_count = state.code.split('\n').count().max(1);
        let line_nums: String = (1..=line_count)
            .map(|n| format!("{n:>3}"))
            .collect::<Vec<_>>()
            .join("\n");

        recessed_card(ui, pal, state.editor_focused, |ui| {
            egui::ScrollArea::vertical()
                .max_height((ui.available_height() - 68.0).max(120.0))
                .show(ui, |ui| {
                    ui.horizontal_top(|ui| {
                        let gutter_resp = ui.add(
                            egui::Label::new(
                                RichText::new(line_nums)
                                    .font(egui::FontId::monospace(13.5))
                                    .color(pal.text_subtle),
                            )
                            .selectable(false),
                        );
                        let div_x = gutter_resp.rect.right() + 7.0;
                        let top_y = gutter_resp.rect.top().min(ui.clip_rect().top());
                        let bot_y = gutter_resp
                            .rect
                            .bottom()
                            .max(ui.cursor().top() + 294.0);
                        ui.painter().vline(
                            div_x,
                            top_y..=bot_y,
                            Stroke::new(1.0, pal.subtle_border),
                        );
                        ui.add_space(10.0);

                        let mut output = egui::TextEdit::multiline(&mut state.code)
                            .font(egui::FontId::monospace(13.5))
                            .code_editor()
                            .frame(egui::Frame::NONE)
                            .desired_rows(18)
                            .desired_width(f32::INFINITY)
                            .lock_focus(true)
                            .show(ui);

                        if state.needs_focus {
                            output.response.request_focus();
                            state.needs_focus = false;
                        }
                        state.editor_focused = output.response.has_focus();
                        if output.response.changed() {
                            state.modified = true;
                        }
                        if let Some(cr) = output.cursor_range {
                            state.cursor_line_col =
                                cursor_line_col(&state.code, usize::from(cr.primary.index));
                        }

                        // Insert 4 spaces at current cursor on Tab
                        if output.response.has_focus()
                            && ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Tab))
                        {
                            let new_idx =
                                insert_tab_at_cursor(&mut state.code, output.cursor_range);
                            state.modified = true;
                            state.cursor_line_col = cursor_line_col(&state.code, new_idx);
                            output
                                .state
                                .cursor
                                .set_char_range(Some(CCursorRange::one(CCursor::new(new_idx))));
                            output.state.store(ctx, output.response.id);
                        }
                    });
                });
        });

        // Footer Bar: Cursor / Doc Stats on Left, Keycap Action Buttons on Right
        let (ln, col) = state.cursor_line_col;
        let char_count = state.code.chars().count();
        let stats = format!("Ln {ln}, Col {col} · {line_count} lines · {char_count} chars");
        modal_footer(
            ui,
            pal,
            Some(&stats),
            state.status_msg.as_deref(),
            |ui| {
                let (run_save_cap, run_cap, save_cap) = if cfg!(target_os = "macos") {
                    ("⌘⇧X", "⌘R", "⌘O")
                } else {
                    ("^⇧X", "^R", "^O")
                };
                if keycap_button(ui, "Esc", "Close", ActionTone::Neutral, pal).clicked() {
                    actions.push(UiAction::CloseModal);
                }
                if keycap_button(ui, run_save_cap, "Run & Save", ActionTone::Primary, pal)
                    .clicked()
                {
                    do_run_and_save = true;
                }
                if keycap_button(ui, run_cap, "Run", ActionTone::AccentOutline, pal).clicked() {
                    do_run = true;
                }
                if keycap_button(ui, save_cap, "Save", ActionTone::Neutral, pal).clicked() {
                    do_save = true;
                }
            },
        );
    });

    if do_save {
        let p = PathBuf::from(expand_tilde(&state.save_path));
        match save_python_file(&p, &state.code) {
            Ok(()) => {
                state.modified = false;
                state.status_msg = Some(format!("Saved to {}", p.display()));
                actions.push(UiAction::ShowToast(format!("Saved {}", p.display())));
            }
            Err(e) => state.status_msg = Some(e),
        }
    } else if do_run {
        let tmp_dir = std::env::temp_dir();
        let ts = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or(0);
        let tmp_path = tmp_dir.join(format!("frostyterm_scratch_{ts}.py"));
        match save_python_file(&tmp_path, &state.code) {
            Ok(()) => {
                let cmd = format!(
                    "python3 '{}'\n",
                    tmp_path.to_string_lossy().replace('\'', "'\\''")
                );
                actions.push(UiAction::SendBytesToActivePane(cmd.into_bytes()));
                actions.push(UiAction::CloseModal);
            }
            Err(e) => state.status_msg = Some(e),
        }
    } else if do_run_and_save {
        let p = PathBuf::from(expand_tilde(&state.save_path));
        match save_python_file(&p, &state.code) {
            Ok(()) => {
                state.modified = false;
                let cmd = format!("python3 '{}'\n", p.to_string_lossy().replace('\'', "'\\''"));
                actions.push(UiAction::SendBytesToActivePane(cmd.into_bytes()));
                actions.push(UiAction::ShowToast(format!(
                    "Saved & running {}",
                    p.display()
                )));
                actions.push(UiAction::CloseModal);
            }
            Err(e) => state.status_msg = Some(e),
        }
    }
}

/// Computes 1-based `(line, column)` from a UTF-8 buffer and character index.
fn cursor_line_col(text: &str, char_idx: usize) -> (usize, usize) {
    let mut line = 1usize;
    let mut col = 1usize;
    for ch in text.chars().take(char_idx) {
        if ch == '\n' {
            line += 1;
            col = 1;
        } else {
            col += 1;
        }
    }
    (line, col)
}

/// Replaces any active selection or inserts 4 spaces at the cursor character index,
/// returning the updated cursor character index.
fn insert_tab_at_cursor(text: &mut String, cursor_range: Option<CCursorRange>) -> usize {
    let (start_ch, end_ch): (usize, usize) = cursor_range
        .map(|r| {
            let [a, b] = r.sorted_cursors();
            (usize::from(a.index), usize::from(b.index))
        })
        .unwrap_or_else(|| {
            let len = text.chars().count();
            (len, len)
        });
    let char_to_byte = |idx: usize| -> usize {
        text.char_indices()
            .nth(idx)
            .map(|(b, _)| b)
            .unwrap_or(text.len())
    };
    let start_b = char_to_byte(start_ch);
    let end_b = char_to_byte(end_ch);
    text.replace_range(start_b..end_b, "    ");
    start_ch + 4
}

fn save_python_file(path: &PathBuf, code: &str) -> Result<(), String> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent).map_err(|e| format!("Failed creating folder: {e}"))?;
    }
    fs::write(path, code).map_err(|e| format!("Write failed: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cursor_line_col_tracks_multiline_unicode_positions() {
        let s = "print('hi')\n    π = 3.14";
        assert_eq!(cursor_line_col(s, 0), (1, 1));
        assert_eq!(cursor_line_col(s, 11), (1, 12));
        assert_eq!(cursor_line_col(s, 12), (2, 1));
        assert_eq!(cursor_line_col(s, 17), (2, 6));
    }

    #[test]
    fn insert_tab_inserts_at_cursor_and_replaces_selection() {
        let mut s = "def f():\nreturn 1".to_string();
        let range = CCursorRange::one(CCursor::new(9));
        let next = insert_tab_at_cursor(&mut s, Some(range));
        assert_eq!(s, "def f():\n    return 1");
        assert_eq!(next, 13);

        let sel = CCursorRange::two(CCursor::new(9), CCursor::new(13));
        let next2 = insert_tab_at_cursor(&mut s, Some(sel));
        assert_eq!(s, "def f():\n    return 1");
        assert_eq!(next2, 13);
    }
}
