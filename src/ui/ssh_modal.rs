use crate::config::Config;
use crate::system::keyring::{self, SshCatalog, SshHost, generate_host_id};
use crate::ui::{UiAction, UiPalette, UiState};
use egui::{Align2, Color32, CornerRadius, Key, RichText, Stroke};
use zeroize::Zeroize;

#[derive(Debug, Clone, Default)]
pub struct SshModalState {
    pub selected_idx: Option<usize>,
    pub draft: SshHost,
    pub password_draft: String,
    pub status_msg: Option<String>,
    pub connect_in_new_tab: bool,
}

pub fn draw(
    ctx: &egui::Context,
    cfg: &Config,
    state: &mut SshModalState,
    catalog: &mut SshCatalog,
    actions: &mut Vec<UiAction>,
) {
    if ctx.input(|i| i.key_pressed(Key::Escape)) {
        actions.push(UiAction::CloseModal);
        return;
    }

    let pal = UiPalette::from_config(cfg);
    let accent = pal.accent;

    egui::Window::new("SSH Manager")
        .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
        .fixed_size([720.0, 470.0])
        .collapsible(false)
        .resizable(false)
        .title_bar(false)
        .frame(UiState::frosted_frame(cfg))
        .show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new("SSH Connections & Keyring")
                        .size(17.0)
                        .strong()
                        .color(accent),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button("Close [Esc]").clicked() {
                        actions.push(UiAction::CloseModal);
                    }
                    ui.checkbox(&mut state.connect_in_new_tab, "Open in new tab");
                });
            });
            ui.add_space(8.0);

            ui.columns(2, |cols| {
                // Left column: Saved SSH hosts
                cols[0].horizontal(|ui| {
                    ui.label(RichText::new("Saved Hosts").strong());
                    if ui.small_button("+ New Host").clicked() {
                        state.selected_idx = None;
                        state.draft = SshHost::default();
                        state.password_draft.clear();
                        state.status_msg = None;
                    }
                });
                cols[0].add_space(4.0);

                let mut delete_idx: Option<usize> = None;
                egui::ScrollArea::vertical()
                    .max_height(355.0)
                    .show(&mut cols[0], |ui| {
                        if catalog.hosts.is_empty() {
                            ui.label(
                                RichText::new("No saved SSH hosts yet. Add one on the right.")
                                    .size(12.0)
                                    .color(pal.text_muted),
                            );
                        }
                        for (idx, host) in catalog.hosts.iter().enumerate() {
                            let is_sel = state.selected_idx == Some(idx);
                            let fill = if is_sel {
                                pal.selection_bg
                            } else {
                                pal.surface_bg
                            };
                            let stroke = if is_sel {
                                Stroke::new(1.0, accent)
                            } else {
                                Stroke::NONE
                            };
                            egui::Frame::NONE
                                .fill(fill)
                                .stroke(stroke)
                                .corner_radius(CornerRadius::same(10))
                                .inner_margin(egui::Margin::symmetric(10, 7))
                                .show(ui, |ui| {
                                    ui.horizontal(|ui| {
                                        let title = if host.label.is_empty() {
                                            host.display_target()
                                        } else {
                                            host.label.clone()
                                        };
                                        if ui
                                            .selectable_label(is_sel, RichText::new(title).strong())
                                            .clicked()
                                        {
                                            state.selected_idx = Some(idx);
                                            state.draft = host.clone();
                                            state.password_draft.clear();
                                            state.status_msg = None;
                                        }
                                        ui.with_layout(
                                            egui::Layout::right_to_left(egui::Align::Center),
                                            |ui| {
                                                if ui
                                                    .button(RichText::new("Connect").color(accent))
                                                    .clicked()
                                                {
                                                    actions.push(UiAction::ConnectSsh {
                                                        command: host.build_command(),
                                                        new_tab: state.connect_in_new_tab,
                                                        target_hint: host.display_target(),
                                                    });
                                                    actions.push(UiAction::CloseModal);
                                                }
                                                if ui.small_button("Del").clicked() {
                                                    delete_idx = Some(idx);
                                                }
                                            },
                                        );
                                    });
                                    ui.label(
                                        RichText::new(format!(
                                            "{}:{}  {}",
                                            host.display_target(),
                                            host.port,
                                            if host.has_saved_password {
                                                "[Keyring saved]"
                                            } else {
                                                ""
                                            }
                                        ))
                                        .size(11.0)
                                        .color(pal.text_muted),
                                    );
                                });
                            ui.add_space(4.0);
                        }
                    });

                if let Some(idx) = delete_idx {
                    let removed = catalog.hosts.remove(idx);
                    let _ = keyring::delete_ssh_password(&removed.id);
                    let _ = catalog.save();
                    if state.selected_idx == Some(idx) {
                        state.selected_idx = None;
                        state.draft = SshHost::default();
                    }
                    actions.push(UiAction::SaveAndReloadSshCatalog);
                }

                // Right column: Host Editor
                cols[1].label(
                    RichText::new(if state.selected_idx.is_some() {
                        "Edit SSH Profile"
                    } else {
                        "Add New SSH Profile"
                    })
                    .strong(),
                );
                cols[1].add_space(6.0);

                egui::Grid::new("ssh_edit_grid")
                    .num_columns(2)
                    .spacing([10.0, 8.0])
                    .show(&mut cols[1], |ui| {
                        ui.label("Label:");
                        ui.add(
                            egui::TextEdit::singleline(&mut state.draft.label)
                                .hint_text("e.g. Homelab Server")
                                .desired_width(210.0),
                        );
                        ui.end_row();

                        ui.label("Host / IP:");
                        ui.add(
                            egui::TextEdit::singleline(&mut state.draft.host)
                                .hint_text("192.168.1.50 or server.example.com")
                                .desired_width(210.0),
                        );
                        ui.end_row();

                        ui.label("Username:");
                        ui.add(
                            egui::TextEdit::singleline(&mut state.draft.user)
                                .desired_width(210.0),
                        );
                        ui.end_row();

                        ui.label("Port:");
                        ui.add(egui::DragValue::new(&mut state.draft.port).range(1..=65535));
                        ui.end_row();

                        ui.label("Identity (-i):");
                        ui.add(
                            egui::TextEdit::singleline(&mut state.draft.identity_file)
                                .hint_text("Optional ~/.ssh/id_ed25519")
                                .desired_width(210.0),
                        );
                        ui.end_row();

                        ui.label("Extra Args:");
                        ui.add(
                            egui::TextEdit::singleline(&mut state.draft.extra_args)
                                .hint_text("e.g. -A -L 8080:localhost:80")
                                .desired_width(210.0),
                        );
                        ui.end_row();

                        ui.label("Keyring Password:");
                        ui.add(
                            egui::TextEdit::singleline(&mut state.password_draft)
                                .password(true)
                                .hint_text(if state.draft.has_saved_password {
                                    "Saved in GNOME Keyring (type to replace)"
                                } else {
                                    "Optional (stored in GNOME Keyring)"
                                })
                                .desired_width(210.0),
                        );
                        ui.end_row();
                    });

                cols[1].add_space(10.0);
                cols[1].horizontal(|ui| {
                    if ui
                        .button(RichText::new("Save Host").color(accent).strong())
                        .clicked()
                    {
                        if state.draft.host.trim().is_empty() {
                            state.status_msg = Some("Host cannot be empty.".to_string());
                        } else {
                            if state.draft.id.is_empty() {
                                state.draft.id = generate_host_id(if state.draft.label.is_empty() {
                                    &state.draft.host
                                } else {
                                    &state.draft.label
                                });
                            }
                            let mut keyring_err: Option<String> = None;
                            if !state.password_draft.is_empty() {
                                match keyring::set_ssh_password(
                                    &state.draft.id,
                                    &state.password_draft,
                                ) {
                                    Ok(()) => {
                                        state.draft.has_saved_password = true;
                                        state.password_draft.zeroize();
                                    }
                                    Err(e) => {
                                        keyring_err = Some(format!("Keyring error: {e}"));
                                    }
                                }
                            }
                            if let Some(idx) = state.selected_idx {
                                if idx < catalog.hosts.len() {
                                    catalog.hosts[idx] = state.draft.clone();
                                }
                            } else {
                                catalog.hosts.push(state.draft.clone());
                                state.selected_idx = Some(catalog.hosts.len() - 1);
                            }
                            let _ = catalog.save();
                            actions.push(UiAction::SaveAndReloadSshCatalog);
                            state.status_msg = Some(
                                keyring_err
                                    .unwrap_or_else(|| "SSH host saved securely.".to_string()),
                            );
                        }
                    }

                    if state.draft.has_saved_password
                        && ui.button("Clear Keyring Pw").clicked()
                    {
                        let _ = keyring::delete_ssh_password(&state.draft.id);
                        state.draft.has_saved_password = false;
                        if let Some(idx) = state.selected_idx
                            && let Some(h) = catalog.hosts.get_mut(idx)
                        {
                            h.has_saved_password = false;
                        }
                        let _ = catalog.save();
                        state.status_msg = Some("Cleared keyring password.".to_string());
                    }

                    if !state.draft.host.trim().is_empty()
                        && ui.button("Connect Now").clicked()
                    {
                        actions.push(UiAction::ConnectSsh {
                            command: state.draft.build_command(),
                            new_tab: state.connect_in_new_tab,
                            target_hint: state.draft.display_target(),
                        });
                        actions.push(UiAction::CloseModal);
                    }
                });

                if let Some(msg) = &state.status_msg {
                    cols[1].add_space(6.0);
                    cols[1].label(RichText::new(msg).size(12.0).color(accent));
                }
            });
        });
}
