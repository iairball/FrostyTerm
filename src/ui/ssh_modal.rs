use crate::config::Config;
use crate::system::keyring::{self, SshCatalog, SshHost, generate_host_id};
use crate::ui::{
    ActionTone, BadgeTone, UiAction, UiPalette, UiState, keycap_button, modal_footer, modal_header,
    modal_shell, pill_button, recessed_card, status_pill, styled_text_input, toolbar_card,
};
use egui::{CornerRadius, Key, RichText, Stroke};
use zeroize::Zeroize;

#[derive(Debug, Clone, Default)]
pub struct SshModalState {
    pub selected_idx: Option<usize>,
    pub draft: SshHost,
    pub password_draft: String,
    pub status_msg: Option<String>,
    pub connect_in_new_tab: bool,
}

impl Drop for SshModalState {
    fn drop(&mut self) {
        self.password_draft.zeroize();
    }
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

    let pal = &UiPalette::from_config(cfg);
    modal_shell(
        ctx,
        UiState::frosted_frame(cfg),
        "SSH Manager",
        [760.0, 510.0],
        |ui| {
        let count = catalog.hosts.len();
        let count_pill = if count == 1 {
            "1 host".to_string()
        } else {
            format!("{count} hosts")
        };
        if modal_header(
            ui,
            pal,
            "SSH",
            "SSH Connections & Keyring",
            Some((&count_pill, BadgeTone::Accent)),
        ) {
            actions.push(UiAction::CloseModal);
        }

        toolbar_card(ui, pal, |ui| {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new("Saved Profiles")
                        .size(12.5)
                        .strong()
                        .color(pal.text_primary),
                );
                if pill_button(ui, "+ New Host", ActionTone::AccentOutline, pal).clicked() {
                    state.selected_idx = None;
                    state.draft = SshHost::default();
                    state.password_draft.zeroize();
                    state.status_msg = None;
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.checkbox(&mut state.connect_in_new_tab, "Open in new tab");
                });
            });
        });
        ui.add_space(8.0);

        ui.columns(2, |cols| {
            // Left column: Saved SSH hosts
            let mut delete_idx: Option<usize> = None;
            recessed_card(&mut cols[0], pal, false, |ui| {
                egui::ScrollArea::vertical()
                    .max_height((ui.available_height() - 72.0).max(120.0))
                    .show(ui, |ui| {
                        if catalog.hosts.is_empty() {
                            ui.add_space(12.0);
                            ui.label(
                                RichText::new("No saved SSH hosts yet.\nFill out the profile form on the right to add one.")
                                    .size(12.0)
                                    .color(pal.text_muted),
                            );
                        }
                        for (idx, host) in catalog.hosts.iter().enumerate() {
                            let is_sel = state.selected_idx == Some(idx);
                            let fill = if is_sel {
                                pal.selection_bg
                            } else {
                                pal.toolbar_bg
                            };
                            let stroke = if is_sel {
                                Stroke::new(1.1, pal.border)
                            } else {
                                Stroke::new(1.0, pal.subtle_border)
                            };
                            egui::Frame::NONE
                                .fill(fill)
                                .stroke(stroke)
                                .corner_radius(CornerRadius::same(9))
                                .inner_margin(egui::Margin::symmetric(10, 8))
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.horizontal(|ui| {
                                        let title = if host.label.is_empty() {
                                            host.display_target()
                                        } else {
                                            host.label.clone()
                                        };
                                        if ui
                                            .add(
                                                egui::Button::new(
                                                    RichText::new(title).strong().color(
                                                        if is_sel {
                                                            pal.text_primary
                                                        } else {
                                                            pal.text_muted
                                                        },
                                                    ),
                                                )
                                                .frame(false),
                                            )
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
                                                if pill_button(
                                                    ui,
                                                    "Connect",
                                                    ActionTone::AccentOutline,
                                                    pal,
                                                )
                                                .clicked()
                                                {
                                                    actions.push(UiAction::ConnectSsh {
                                                        command: host.build_command(),
                                                        new_tab: state.connect_in_new_tab,
                                                        target_hint: host.display_target(),
                                                    });
                                                    actions.push(UiAction::CloseModal);
                                                }
                                                if pill_button(
                                                    ui,
                                                    "SFTP",
                                                    ActionTone::Neutral,
                                                    pal,
                                                )
                                                .clicked()
                                                {
                                                    let rdir = host.sftp_remote_dir.trim();
                                                    actions.push(UiAction::OpenSftpBrowser {
                                                        host_id: Some(host.id.clone()),
                                                        remote_dir: (!rdir.is_empty())
                                                            .then(|| rdir.to_string()),
                                                    });
                                                }
                                                if pill_button(ui, "Del", ActionTone::Danger, pal)
                                                    .clicked()
                                                {
                                                    delete_idx = Some(idx);
                                                }
                                            },
                                        );
                                    });
                                    ui.horizontal(|ui| {
                                        ui.label(
                                            RichText::new(format!(
                                                "{}:{}",
                                                host.display_target(),
                                                host.port
                                            ))
                                            .monospace()
                                            .size(11.0)
                                            .color(pal.text_muted),
                                        );
                                        if host.has_saved_password {
                                            status_pill(ui, pal, "Keyring", BadgeTone::Accent);
                                        }
                                    });
                                });
                            ui.add_space(5.0);
                        }
                    });
            });

            if let Some(idx) = delete_idx
                && let Some(removed) = delete_ssh_host_from_state(state, &mut catalog.hosts, idx)
            {
                let _ = keyring::delete_ssh_password(&removed.id);
                if let Err(e) = catalog.save() {
                    state.status_msg = Some(format!("Failed saving SSH hosts: {e}"));
                }
                actions.push(UiAction::SaveAndReloadSshCatalog);
            }

            // Right column: Host Editor
            recessed_card(&mut cols[1], pal, false, |ui| {
                ui.label(
                    RichText::new(if state.selected_idx.is_some() {
                        "Edit SSH Profile"
                    } else {
                        "Add New SSH Profile"
                    })
                    .size(13.0)
                    .strong()
                    .color(pal.text_primary),
                );
                ui.add_space(8.0);

                let field_w = (ui.available_width() - 102.0).max(130.0);
                egui::Grid::new("ssh_edit_grid")
                    .num_columns(2)
                    .spacing([10.0, 8.0])
                    .show(ui, |ui| {
                        ui.label(RichText::new("Label").size(12.0).color(pal.text_muted));
                        styled_text_input(
                            ui,
                            pal,
                            egui::Id::unique("ssh_draft_label"),
                            &mut state.draft.label,
                            "e.g. Homelab Server",
                            field_w,
                            false,
                            false,
                        );
                        ui.end_row();

                        ui.label(RichText::new("Host / IP").size(12.0).color(pal.text_muted));
                        styled_text_input(
                            ui,
                            pal,
                            egui::Id::unique("ssh_draft_host"),
                            &mut state.draft.host,
                            "192.168.1.50 or server.example.com",
                            field_w,
                            true,
                            false,
                        );
                        ui.end_row();

                        ui.label(RichText::new("Username").size(12.0).color(pal.text_muted));
                        styled_text_input(
                            ui,
                            pal,
                            egui::Id::unique("ssh_draft_user"),
                            &mut state.draft.user,
                            "username",
                            field_w,
                            true,
                            false,
                        );
                        ui.end_row();

                        ui.label(RichText::new("Port").size(12.0).color(pal.text_muted));
                        ui.add(egui::DragValue::new(&mut state.draft.port).range(1..=65535));
                        ui.end_row();

                        ui.label(
                            RichText::new("Identity (-i)")
                                .size(12.0)
                                .color(pal.text_muted),
                        );
                        styled_text_input(
                            ui,
                            pal,
                            egui::Id::unique("ssh_draft_identity"),
                            &mut state.draft.identity_file,
                            "Optional ~/.ssh/id_ed25519",
                            field_w,
                            true,
                            false,
                        );
                        ui.end_row();

                        ui.label(
                            RichText::new("Extra Args")
                                .size(12.0)
                                .color(pal.text_muted),
                        );
                        styled_text_input(
                            ui,
                            pal,
                            egui::Id::unique("ssh_draft_extra"),
                            &mut state.draft.extra_args,
                            "e.g. -A -L 8080:localhost:80",
                            field_w,
                            true,
                            false,
                        );
                        ui.end_row();

                        ui.label(
                            RichText::new("SFTP Dir")
                                .size(12.0)
                                .color(pal.text_muted),
                        );
                        styled_text_input(
                            ui,
                            pal,
                            egui::Id::unique("ssh_draft_sftp_dir"),
                            &mut state.draft.sftp_remote_dir,
                            "Optional default remote SFTP path (e.g. /srv/app)",
                            field_w,
                            true,
                            false,
                        );
                        ui.end_row();

                        ui.label(
                            RichText::new("Keyring Pw")
                                .size(12.0)
                                .color(pal.text_muted),
                        );
                        styled_text_input(
                            ui,
                            pal,
                            egui::Id::unique("ssh_draft_password"),
                            &mut state.password_draft,
                            if state.draft.has_saved_password {
                                "Saved in OS Keyring (type to replace)"
                            } else {
                                "Optional (stored in OS Keyring)"
                            },
                            field_w,
                            false,
                            true,
                        );
                        ui.end_row();
                    });

                ui.add_space(12.0);
                ui.horizontal_wrapped(|ui| {
                    if pill_button(ui, "Save Host", ActionTone::AccentOutline, pal).clicked() {
                        save_ssh_draft(state, catalog, actions);
                    }
                    if state.draft.has_saved_password
                        && pill_button(ui, "Clear Keyring Pw", ActionTone::Danger, pal).clicked()
                    {
                        let _ = keyring::delete_ssh_password(&state.draft.id);
                        state.draft.has_saved_password = false;
                        if let Some(idx) = state.selected_idx
                            && let Some(h) = catalog.hosts.get_mut(idx)
                        {
                            h.has_saved_password = false;
                        }
                        match catalog.save() {
                            Ok(()) => {
                                state.status_msg = Some("Cleared keyring password.".to_string());
                            }
                            Err(e) => {
                                state.status_msg =
                                    Some(format!("Cleared keyring, but save failed: {e}"));
                            }
                        }
                    }
                    if !state.draft.host.trim().is_empty()
                        && pill_button(ui, "Connect Now", ActionTone::Primary, pal).clicked()
                    {
                        actions.push(UiAction::ConnectSsh {
                            command: state.draft.build_command(),
                            new_tab: state.connect_in_new_tab,
                            target_hint: state.draft.display_target(),
                        });
                        actions.push(UiAction::CloseModal);
                    }
                    if !state.draft.host.trim().is_empty()
                        && pill_button(ui, "SFTP Now", ActionTone::AccentOutline, pal).clicked()
                    {
                        save_ssh_draft(state, catalog, actions);
                        if !state.draft.id.is_empty() {
                            let rdir = state.draft.sftp_remote_dir.trim();
                            actions.push(UiAction::OpenSftpBrowser {
                                host_id: Some(state.draft.id.clone()),
                                remote_dir: (!rdir.is_empty()).then(|| rdir.to_string()),
                            });
                        }
                    }
                });
            });
        });

        ui.with_layout(egui::Layout::bottom_up(egui::Align::LEFT), |ui| {
            modal_footer(
                ui,
                pal,
                Some("Credentials live in OS Keyring (GNOME Keyring / macOS Keychain)"),
                state.status_msg.as_deref(),
                |ui| {
                    if keycap_button(ui, "Esc", "Close", ActionTone::Neutral, pal).clicked() {
                        actions.push(UiAction::CloseModal);
                    }
                },
            );
        });
    });
}

fn save_ssh_draft(
    state: &mut SshModalState,
    catalog: &mut SshCatalog,
    actions: &mut Vec<UiAction>,
) {
    if state.draft.host.trim().is_empty() {
        state.status_msg = Some("Host cannot be empty.".to_string());
        return;
    }
    if state.draft.id.is_empty() {
        state.draft.id = generate_host_id(if state.draft.label.is_empty() {
            &state.draft.host
        } else {
            &state.draft.label
        });
    }
    let mut keyring_err: Option<String> = None;
    if !state.password_draft.is_empty() {
        match keyring::set_ssh_password(&state.draft.id, &state.password_draft) {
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
    let save_err = catalog
        .save()
        .err()
        .map(|e| format!("Failed saving SSH hosts: {e}"));
    actions.push(UiAction::SaveAndReloadSshCatalog);
    state.status_msg = Some(
        save_err
            .or(keyring_err)
            .unwrap_or_else(|| "SSH host saved securely.".to_string()),
    );
}

fn delete_ssh_host_from_state(
    state: &mut SshModalState,
    hosts: &mut Vec<SshHost>,
    idx: usize,
) -> Option<SshHost> {
    if idx >= hosts.len() {
        return None;
    }
    let removed = hosts.remove(idx);
    match state.selected_idx {
        Some(sel) if sel == idx => {
            state.selected_idx = None;
            state.draft = SshHost::default();
            state.password_draft.zeroize();
        }
        Some(sel) if sel > idx => {
            state.selected_idx = Some(sel - 1);
        }
        _ => {}
    }
    Some(removed)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn host(id: &str) -> SshHost {
        SshHost {
            id: id.to_string(),
            label: id.to_string(),
            host: format!("{id}.example.com"),
            ..Default::default()
        }
    }

    #[test]
    fn ssh_host_deletion_updates_selected_index_cleanly() {
        let mut hosts = vec![host("a"), host("b"), host("c")];
        let mut state = SshModalState {
            selected_idx: Some(2),
            draft: hosts[2].clone(),
            password_draft: "secret".to_string(),
            status_msg: None,
            connect_in_new_tab: false,
        };

        // Deleting an earlier item shifts selected_idx down cleanly.
        let removed_a = delete_ssh_host_from_state(&mut state, &mut hosts, 0);
        assert_eq!(removed_a.as_ref().map(|h| h.id.as_str()), Some("a"));
        assert_eq!(state.selected_idx, Some(1));
        assert_eq!(hosts[1].id, "c");

        // Deleting the currently selected item clears selection and sensitive draft.
        let removed_c = delete_ssh_host_from_state(&mut state, &mut hosts, 1);
        assert_eq!(removed_c.as_ref().map(|h| h.id.as_str()), Some("c"));
        assert_eq!(state.selected_idx, None);
        assert!(state.draft.host.is_empty());
        assert!(state.password_draft.is_empty());

        // Deleting out-of-range index is a no-op.
        assert!(delete_ssh_host_from_state(&mut state, &mut hosts, 9).is_none());
    }
}
