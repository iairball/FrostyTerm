use crate::config::ThemePreset;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommandCategory {
    Window,
    Session,
    Customization,
    Tools,
}

impl CommandCategory {
    pub fn label(self) -> &'static str {
        match self {
            CommandCategory::Window => "Window",
            CommandCategory::Session => "Tabs & Panes",
            CommandCategory::Customization => "Customization",
            CommandCategory::Tools => "Tools & Workflow",
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct SlashCommandSpec {
    pub name: &'static str,
    pub usage: &'static str,
    pub description: &'static str,
    pub category: CommandCategory,
}

pub const SLASH_COMMANDS: &[SlashCommandSpec] = &[
    SlashCommandSpec {
        name: "/ssh",
        usage: "/ssh",
        description: "Manage saved SSH hosts, keyring credentials, and connect",
        category: CommandCategory::Tools,
    },
    SlashCommandSpec {
        name: "/sftp",
        usage: "/sftp [host]",
        description: "Open the two-pane SFTP file browser for a saved SSH host",
        category: CommandCategory::Tools,
    },
    SlashCommandSpec {
        name: "/exit",
        usage: "/exit",
        description: "Close the current pane/tab or exit the terminal",
        category: CommandCategory::Window,
    },
    SlashCommandSpec {
        name: "/min",
        usage: "/min",
        description: "Minimize the terminal window",
        category: CommandCategory::Window,
    },
    SlashCommandSpec {
        name: "/max",
        usage: "/max",
        description: "Maximize / restore window to current display (ultrawide ready)",
        category: CommandCategory::Window,
    },
    SlashCommandSpec {
        name: "/fullscreen",
        usage: "/fullscreen",
        description: "Toggle true borderless fullscreen mode",
        category: CommandCategory::Window,
    },
    SlashCommandSpec {
        name: "/pin",
        usage: "/pin",
        description: "Toggle Always-on-Top floating window mode",
        category: CommandCategory::Window,
    },
    SlashCommandSpec {
        name: "/resize",
        usage: "/resize",
        description: "Drag-select a screen area to resize & move window (Wayland fallback)",
        category: CommandCategory::Window,
    },
    SlashCommandSpec {
        name: "/newtab",
        usage: "/newtab",
        description: "Open a new terminal tab",
        category: CommandCategory::Session,
    },
    SlashCommandSpec {
        name: "/newwin",
        usage: "/newwin",
        description: "Open a new terminal window",
        category: CommandCategory::Session,
    },
    SlashCommandSpec {
        name: "/split",
        usage: "/split [h|v|balance]",
        description: "Split active pane (h/v) or equalize split ratios (balance)",
        category: CommandCategory::Session,
    },
    SlashCommandSpec {
        name: "/zoom",
        usage: "/zoom",
        description: "Toggle zoom on the active split pane",
        category: CommandCategory::Session,
    },
    SlashCommandSpec {
        name: "/sync",
        usage: "/sync",
        description: "Broadcast keyboard & paste input to all panes in active tab",
        category: CommandCategory::Session,
    },
    SlashCommandSpec {
        name: "/rename",
        usage: "/rename <name>",
        description: "Rename the current tab",
        category: CommandCategory::Session,
    },
    SlashCommandSpec {
        name: "/python",
        usage: "/python",
        description: "Open nano-style Python scratchpad (Save / Run / Run & Save)",
        category: CommandCategory::Tools,
    },
    SlashCommandSpec {
        name: "/config",
        usage: "/config",
        description: "Open full customization, geometry, QOL & default terminal settings",
        category: CommandCategory::Customization,
    },
    SlashCommandSpec {
        name: "/setup",
        usage: "/setup",
        description: "Re-open the First-Time Setup Wizard",
        category: CommandCategory::Customization,
    },
    SlashCommandSpec {
        name: "/theme",
        usage: "/theme <name>",
        description: "Switch color theme & accent preset instantly",
        category: CommandCategory::Customization,
    },
    SlashCommandSpec {
        name: "/opacity",
        usage: "/opacity <0-100>",
        description: "Adjust frosted window transparency percentage",
        category: CommandCategory::Customization,
    },
    SlashCommandSpec {
        name: "/reload",
        usage: "/reload",
        description: "Reload FrostyTerm config and source ~/.bashrc or ~/.zshrc",
        category: CommandCategory::Tools,
    },
    SlashCommandSpec {
        name: "/clear",
        usage: "/clear",
        description: "Clear screen and scrollback buffer",
        category: CommandCategory::Tools,
    },
    SlashCommandSpec {
        name: "/history",
        usage: "/history",
        description: "Searchable command history popup",
        category: CommandCategory::Tools,
    },
    SlashCommandSpec {
        name: "/bookmark",
        usage: "/bookmark",
        description: "Save and jump to bookmarked directories",
        category: CommandCategory::Tools,
    },
    SlashCommandSpec {
        name: "/export",
        usage: "/export [file.txt|md]",
        description: "Save terminal output & scrollback to a .txt or .md file",
        category: CommandCategory::Tools,
    },
    SlashCommandSpec {
        name: "/find",
        usage: "/find [query]",
        description: "Find in terminal (-c case, -r regex, -w word, :q close)",
        category: CommandCategory::Tools,
    },
    SlashCommandSpec {
        name: "/sys",
        usage: "/sys",
        description: "Print compact CPU, RAM, and GPU usage snapshot",
        category: CommandCategory::Tools,
    },
    SlashCommandSpec {
        name: "/frosty",
        usage: "/frosty",
        description: "Animated FrostyTerm & system info card",
        category: CommandCategory::Tools,
    },
    SlashCommandSpec {
        name: "/help",
        usage: "/help",
        description: "List all / commands and shortcuts",
        category: CommandCategory::Tools,
    },
];

#[derive(Debug, Clone)]
pub struct AutocompleteItem {
    pub insert_text: String,
    pub display_label: String,
    pub description: String,
    pub auto_execute: bool,
}

/// Returns true when the current slash-mode buffer looks like a Linux filesystem path
/// (or non-command) and should immediately dismiss the popup and pass straight to the shell.
pub fn should_dismiss_slash_as_path(buf: &str) -> bool {
    if !buf.starts_with('/') {
        return true;
    }
    // Any second slash (e.g., `/usr/`, `/sys/`, `/etc/`) is unambiguously a filesystem path.
    if buf[1..].contains('/') {
        // Exception: allow paths inside arguments for commands like `/export /tmp/out.md` or `/rename`
        if let Some((cmd_part, _arg)) = buf.split_once(' ') {
            let exact_cmd = SLASH_COMMANDS.iter().any(|c| c.name.eq_ignore_ascii_case(cmd_part));
            if exact_cmd {
                return false;
            }
        }
        return true;
    }

    if let Some((cmd_part, _)) = buf.split_once(' ') {
        // Once space is typed, the command word must be an exact known command
        return !SLASH_COMMANDS.iter().any(|c| c.name.eq_ignore_ascii_case(cmd_part));
    }

    let q = buf.to_lowercase();
    !SLASH_COMMANDS.iter().any(|c| c.name.starts_with(&q))
}

pub fn matching_autocomplete(buf: &str) -> Vec<AutocompleteItem> {
    if !buf.starts_with('/') {
        return Vec::new();
    }

    if let Some((cmd_part, arg_part)) = buf.split_once(' ') {
        let cmd_lc = cmd_part.to_lowercase();
        let arg_q = arg_part.trim().to_lowercase();
        if cmd_lc == "/theme" {
            return ThemePreset::all()
                .into_iter()
                .filter(|t| arg_q.is_empty() || t.name.to_lowercase().contains(&arg_q))
                .map(|t| AutocompleteItem {
                    insert_text: format!("/theme {}", t.name),
                    display_label: format!("/theme {}", t.name),
                    description: "Apply theme preset".to_string(),
                    auto_execute: true,
                })
                .collect();
        }
        if cmd_lc == "/split" {
            return [
                ("h", "Split horizontally (side-by-side left | right)"),
                ("v", "Split vertically (stacked top / bottom)"),
                ("balance", "Equalize all split pane ratios in the active tab"),
            ]
            .into_iter()
            .filter(|(dir, _)| arg_q.is_empty() || dir.starts_with(&arg_q))
            .map(|(dir, desc)| AutocompleteItem {
                insert_text: format!("/split {dir}"),
                display_label: format!("/split {dir}"),
                description: desc.to_string(),
                auto_execute: true,
            })
            .collect();
        }
        if cmd_lc == "/opacity" {
            return [25, 50, 70, 78, 88, 95]
                .into_iter()
                .filter(|pct| arg_q.is_empty() || pct.to_string().starts_with(&arg_q))
                .map(|pct| AutocompleteItem {
                    insert_text: format!("/opacity {pct}"),
                    display_label: format!("/opacity {pct}"),
                    description: format!("Set frosted window opacity to {pct}%"),
                    auto_execute: true,
                })
                .collect();
        }
        if let Some(spec) = SLASH_COMMANDS.iter().find(|c| c.name == cmd_lc) {
            return vec![AutocompleteItem {
                insert_text: buf.to_string(),
                display_label: spec.usage.to_string(),
                description: spec.description.to_string(),
                auto_execute: true,
            }];
        }
        return Vec::new();
    }

    let q = buf.to_lowercase();
    let mut prefix_matches = Vec::new();
    let mut substring_matches = Vec::new();
    for spec in SLASH_COMMANDS {
        if spec.name.starts_with(&q) {
            prefix_matches.push(spec);
        } else if q.len() > 1 && spec.name.contains(&q[1..]) {
            substring_matches.push(spec);
        }
    }
    prefix_matches
        .into_iter()
        .chain(substring_matches)
        .map(|spec| {
            let needs_arg = matches!(spec.name, "/rename" | "/theme" | "/opacity");
            AutocompleteItem {
                insert_text: if needs_arg {
                    format!("{} ", spec.name)
                } else {
                    spec.name.to_string()
                },
                display_label: spec.usage.to_string(),
                description: spec.description.to_string(),
                auto_execute: !needs_arg,
            }
        })
        .collect()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ParsedSlashCommand {
    Ssh,
    Sftp(Option<String>),
    Exit,
    Min,
    Max,
    Fullscreen,
    Pin,
    NewTab,
    NewWin,
    Split(SplitDirection),
    SplitBalance,
    Zoom,
    Sync,
    Find(Option<String>),
    Rename(Option<String>),
    Resize,
    Python,
    Config,
    Setup,
    Theme(Option<String>),
    Opacity(Option<u8>),
    Reload,
    Clear,
    History,
    Bookmark,
    Export(Option<String>),
    Sys,
    Frosty,
    Help,
    Unknown(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum SplitDirection {
    Horizontal,
    Vertical,
}

pub fn parse_slash_command(raw: &str) -> ParsedSlashCommand {
    let trimmed = raw.trim();
    let mut parts = trimmed.splitn(2, char::is_whitespace);
    let cmd = parts.next().unwrap_or("").to_lowercase();
    let arg = parts.next().map(|s| s.trim().to_string()).filter(|s| !s.is_empty());

    match cmd.as_str() {
        "/ssh" => ParsedSlashCommand::Ssh,
        "/sftp" => ParsedSlashCommand::Sftp(arg),
        "/exit" => ParsedSlashCommand::Exit,
        "/min" => ParsedSlashCommand::Min,
        "/max" => ParsedSlashCommand::Max,
        "/fullscreen" => ParsedSlashCommand::Fullscreen,
        "/pin" => ParsedSlashCommand::Pin,
        "/newtab" => ParsedSlashCommand::NewTab,
        "/newwin" => ParsedSlashCommand::NewWin,
        "/split" => match arg.as_deref().map(|s| s.to_lowercase()).as_deref() {
            Some("balance") | Some("eq") | Some("equal") => ParsedSlashCommand::SplitBalance,
            Some("v") | Some("vertical") => ParsedSlashCommand::Split(SplitDirection::Vertical),
            _ => ParsedSlashCommand::Split(SplitDirection::Horizontal),
        },
        "/zoom" => ParsedSlashCommand::Zoom,
        "/sync" => ParsedSlashCommand::Sync,
        "/find" => ParsedSlashCommand::Find(arg),
        "/rename" => ParsedSlashCommand::Rename(arg),
        "/resize" => ParsedSlashCommand::Resize,
        "/python" => ParsedSlashCommand::Python,
        "/config" => ParsedSlashCommand::Config,
        "/setup" => ParsedSlashCommand::Setup,
        "/theme" => ParsedSlashCommand::Theme(arg),
        "/opacity" => {
            let pct = arg.and_then(|s| s.trim_end_matches('%').parse::<u8>().ok());
            ParsedSlashCommand::Opacity(pct)
        }
        "/reload" => ParsedSlashCommand::Reload,
        "/clear" => ParsedSlashCommand::Clear,
        "/history" => ParsedSlashCommand::History,
        "/bookmark" => ParsedSlashCommand::Bookmark,
        "/export" => ParsedSlashCommand::Export(arg),
        "/sys" => ParsedSlashCommand::Sys,
        "/frosty" => ParsedSlashCommand::Frosty,
        "/help" => ParsedSlashCommand::Help,
        _ => ParsedSlashCommand::Unknown(trimmed.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn path_safety_dismisses_filesystem_paths() {
        assert!(!should_dismiss_slash_as_path("/"));
        assert!(!should_dismiss_slash_as_path("/s"));
        assert!(!should_dismiss_slash_as_path("/sys"));
        assert!(should_dismiss_slash_as_path("/sys/"));
        assert!(should_dismiss_slash_as_path("/sys/class"));
        assert!(should_dismiss_slash_as_path("/usr"));
        assert!(should_dismiss_slash_as_path("/usr/bin"));
        assert!(should_dismiss_slash_as_path("/et"));
        assert!(should_dismiss_slash_as_path("/etc/hosts"));
        assert!(should_dismiss_slash_as_path("/home/ayaan"));
    }

    #[test]
    fn autocomplete_matches_commands_and_themes() {
        let all = matching_autocomplete("/");
        assert_eq!(all.len(), SLASH_COMMANDS.len());

        let theme_items = matching_autocomplete("/theme cat");
        assert!(theme_items.iter().any(|i| i.insert_text == "/theme Catppuccin Mocha"));

        let split_items = matching_autocomplete("/split v");
        assert_eq!(split_items.len(), 1);
        assert_eq!(split_items[0].insert_text, "/split v");

        let frosty_items = matching_autocomplete("/fr");
        assert_eq!(frosty_items.len(), 1);
        assert_eq!(frosty_items[0].insert_text, "/frosty");
        assert!(frosty_items[0].auto_execute);
    }

    #[test]
    fn parse_commands_correctly() {
        assert_eq!(parse_slash_command("/split v"), ParsedSlashCommand::Split(SplitDirection::Vertical));
        assert_eq!(parse_slash_command("/split balance"), ParsedSlashCommand::SplitBalance);
        assert_eq!(parse_slash_command("/split eq"), ParsedSlashCommand::SplitBalance);
        assert_eq!(parse_slash_command("/zoom"), ParsedSlashCommand::Zoom);
        assert_eq!(parse_slash_command("/sync"), ParsedSlashCommand::Sync);
        assert_eq!(parse_slash_command("/find err"), ParsedSlashCommand::Find(Some("err".into())));
        assert_eq!(parse_slash_command("/find"), ParsedSlashCommand::Find(None));
        assert_eq!(parse_slash_command("/opacity 75"), ParsedSlashCommand::Opacity(Some(75)));
        assert_eq!(parse_slash_command("/rename dev"), ParsedSlashCommand::Rename(Some("dev".into())));
        assert_eq!(parse_slash_command("/max"), ParsedSlashCommand::Max);
        assert_eq!(parse_slash_command("/frosty"), ParsedSlashCommand::Frosty);
        assert_eq!(parse_slash_command("/sftp"), ParsedSlashCommand::Sftp(None));
        assert_eq!(
            parse_slash_command("/sftp prod"),
            ParsedSlashCommand::Sftp(Some("prod".into()))
        );
    }
}

