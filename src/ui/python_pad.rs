use crate::config::Config;
use crate::ui::overlays::expand_tilde;
use crate::ui::{UiAction, UiPalette, UiState};
use egui::{Align2, Color32, Key, Modifiers, RichText};
use std::fs;
use std::path::PathBuf;

#[derive(Debug, Clone)]
pub struct PythonPadState {
    pub code: String,
    pub save_path: String,
    pub modified: bool,
    pub status_msg: Option<String>,
    pub needs_focus: bool,
}

impl Default for PythonPadState {
    fn default() -> Self {
        let home = std::env::var("HOME").unwrap_or_else(|_| ".".to_string());
        Self {
            code: "def main():\n    print(\"Hello from FrostTerm Python scratchpad!\")\n\nif __name__ == \"__main__\":\n    main()\n".to_string(),
            save_path: format!("{home}/Downloads/scratch.py"),
            modified: false,
            status_msg: None,
            needs_focus: true,
        }
    }
}

pub fn draw(
    ctx: &egui::Context,
    cfg: &Config,
    state: &mut PythonPadState,
    actions: &mut Vec<UiAction>,
) {
    let ctrl_o = ctx.input(|i| i.modifiers.ctrl && i.key_pressed(Key::O));
    let ctrl_r = ctx.input(|i| i.modifiers.ctrl && i.key_pressed(Key::R));
    let ctrl_x = ctx.input(|i| i.modifiers.ctrl && i.key_pressed(Key::X));
    let esc = ctx.input(|i| i.key_pressed(Key::Escape));

    if esc {
        actions.push(UiAction::CloseModal);
        return;
    }

    let mut do_save = ctrl_o;
    let mut do_run = ctrl_r;
    let mut do_run_and_save = ctrl_x;

    let pal = UiPalette::from_config(cfg);
    let accent = pal.accent;

    egui::Window::new("Python Scratchpad")
        .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
        .fixed_size([740.0, 510.0])
        .collapsible(false)
        .resizable(false)
        .title_bar(false)
        .frame(UiState::frosted_frame(cfg))
        .show(ctx, |ui| {
            // nano-style header bar
            egui::Frame::NONE
                .fill(pal.selection_bg)
                .corner_radius(egui::CornerRadius::same(8))
                .inner_margin(egui::Margin::symmetric(10, 6))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new("  GNU nano style · Python 3 Scratchpad")
                                .monospace()
                                .strong()
                                .color(pal.text_primary),
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if state.modified {
                                ui.label(
                                    RichText::new("Modified")
                                        .monospace()
                                        .size(11.5)
                                        .color(accent),
                                );
                            }
                        });
                    });
                });

            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.label(RichText::new("File Path:").monospace().size(12.5));
                ui.add(
                    egui::TextEdit::singleline(&mut state.save_path)
                        .font(egui::TextStyle::Monospace)
                        .desired_width(f32::INFINITY),
                );
            });
            ui.add_space(6.0);

            // Code editor with line numbers
            let line_count = state.code.lines().count().max(1);
            let line_nums: String = (1..=line_count)
                .map(|n| format!("{n:>3}"))
                .collect::<Vec<_>>()
                .join("\n");

            egui::ScrollArea::vertical()
                .max_height(335.0)
                .show(ui, |ui| {
                    ui.horizontal_top(|ui| {
                        ui.add(
                            egui::Label::new(
                                RichText::new(line_nums)
                                    .monospace()
                                    .size(13.5)
                                    .color(pal.text_subtle),
                            )
                            .selectable(false),
                        );
                        let code_edit = ui.add(
                            egui::TextEdit::multiline(&mut state.code)
                                .font(egui::FontId::monospace(13.5))
                                .code_editor()
                                .desired_rows(18)
                                .desired_width(f32::INFINITY)
                                .lock_focus(true),
                        );
                        if state.needs_focus {
                            code_edit.request_focus();
                            state.needs_focus = false;
                        }
                        if code_edit.changed() {
                            state.modified = true;
                        }
                        // Support Tab inserting 4 spaces cleanly while focused
                        if code_edit.has_focus()
                            && ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Tab))
                        {
                            state.code.push_str("    ");
                            state.modified = true;
                        }
                    });
                });

            ui.add_space(6.0);
            if let Some(msg) = &state.status_msg {
                ui.label(RichText::new(msg).monospace().size(12.0).color(accent));
            } else {
                ui.label(
                    RichText::new(format!("[ {line_count} lines · {} chars ]", state.code.len()))
                        .monospace()
                        .size(11.5)
                        .color(pal.text_muted),
                );
            }
            ui.add_space(6.0);

            // nano-style bottom shortcut bar
            ui.horizontal(|ui| {
                if ui
                    .button(RichText::new("^O  Save (.py)").monospace().color(accent).strong())
                    .clicked()
                {
                    do_save = true;
                }
                if ui
                    .button(RichText::new("^R  Run").monospace().color(accent).strong())
                    .clicked()
                {
                    do_run = true;
                }
                if ui
                    .button(
                        RichText::new("^X  Run & Save")
                            .monospace()
                            .color(accent)
                            .strong(),
                    )
                    .clicked()
                {
                    do_run_and_save = true;
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button(RichText::new("Esc  Close").monospace()).clicked() {
                        actions.push(UiAction::CloseModal);
                    }
                });
            });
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
        let tmp_path = tmp_dir.join(format!("frostterm_scratch_{ts}.py"));
        match save_python_file(&tmp_path, &state.code) {
            Ok(()) => {
                let cmd = format!("python3 '{}'\n", tmp_path.to_string_lossy().replace('\'', "'\\''"));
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
                actions.push(UiAction::ShowToast(format!("Saved & running {}", p.display())));
                actions.push(UiAction::CloseModal);
            }
            Err(e) => state.status_msg = Some(e),
        }
    }
}

fn save_python_file(path: &PathBuf, code: &str) -> Result<(), String> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent).map_err(|e| format!("Failed creating folder: {e}"))?;
    }
    fs::write(path, code).map_err(|e| format!("Write failed: {e}"))
}
