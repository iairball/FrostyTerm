mod app;
mod commands;
mod config;
mod render;
mod system;
mod terminal;
mod ui;

use app::{App, LaunchOptions};
use std::path::PathBuf;
use winit::event_loop::EventLoop;

fn parse_cli_args() -> LaunchOptions {
    match parse_cli_args_from(std::env::args().skip(1)) {
        Ok(opts) => opts,
        Err(()) => {
            println!(
                "FrostyTerm — GPU-accelerated frosted Linux & macOS terminal\n\n\
                 USAGE:\n  frostyterm [OPTIONS]\n\n\
                 OPTIONS:\n  \
                   -c, --config <PATH>            Use a custom config.toml file\n  \
                       --working-directory <DIR>  Start shell in directory\n  \
                   -e, --command <CMD...>         Run command in initial shell\n  \
                   -h, --help                     Show this help\n"
            );
            std::process::exit(0);
        }
    }
}

fn parse_cli_args_from<I>(iter: I) -> Result<LaunchOptions, ()>
where
    I: IntoIterator<Item = String>,
{
    let mut args = iter.into_iter();
    let mut opts = LaunchOptions {
        config_path: None,
        working_dir: None,
        initial_command: None,
    };

    while let Some(arg) = args.next() {
        if let Some(p) = arg.strip_prefix("--config=") {
            if !p.is_empty() {
                opts.config_path = Some(PathBuf::from(p));
            }
            continue;
        }
        if let Some(p) = arg
            .strip_prefix("--working-directory=")
            .or_else(|| arg.strip_prefix("--cwd="))
        {
            if !p.is_empty() {
                opts.working_dir = Some(PathBuf::from(p));
            }
            continue;
        }

        match arg.as_str() {
            "--config" | "-c" => {
                if let Some(p) = args.next()
                    && !p.is_empty()
                {
                    opts.config_path = Some(PathBuf::from(p));
                }
            }
            "--working-directory" | "--cwd" => {
                if let Some(p) = args.next()
                    && !p.is_empty()
                {
                    opts.working_dir = Some(PathBuf::from(p));
                }
            }
            "-e" | "--command" => {
                let rest: Vec<String> = args.collect();
                if rest.len() == 1 {
                    opts.initial_command = Some(rest[0].clone());
                } else if !rest.is_empty() {
                    let quoted: Vec<String> = rest.iter().map(|a| shell_quote(a)).collect();
                    opts.initial_command = Some(quoted.join(" "));
                }
                break;
            }
            "--help" | "-h" => return Err(()),
            _ => {}
        }
    }
    Ok(opts)
}

fn shell_quote(arg: &str) -> String {
    if !arg.is_empty()
        && arg
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"@%_+=:,./-".contains(&b))
    {
        return arg.to_string();
    }
    format!("'{}'", arg.replace('\'', "'\\''"))
}

fn main() {
    let opts = parse_cli_args();
    let event_loop = EventLoop::new().expect("Failed creating winit event loop");
    let mut app = App::new(opts);
    event_loop
        .run_app(&mut app)
        .expect("Event loop exited with error");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_cli_args_supports_equals_and_space_flags() {
        let opts = parse_cli_args_from([
            "--working-directory=/tmp/foo".to_string(),
            "--config=/tmp/cfg.toml".to_string(),
        ])
        .unwrap();
        assert_eq!(opts.working_dir, Some(PathBuf::from("/tmp/foo")));
        assert_eq!(opts.config_path, Some(PathBuf::from("/tmp/cfg.toml")));

        let opts_cwd = parse_cli_args_from([
            "--cwd=/tmp/bar".to_string(),
            "-c".to_string(),
            "/tmp/other.toml".to_string(),
            "-e".to_string(),
            "ls".to_string(),
            "-la".to_string(),
        ])
        .unwrap();
        assert_eq!(opts_cwd.working_dir, Some(PathBuf::from("/tmp/bar")));
        assert_eq!(opts_cwd.config_path, Some(PathBuf::from("/tmp/other.toml")));
        assert_eq!(opts_cwd.initial_command.as_deref(), Some("ls -la"));

        assert!(parse_cli_args_from(["--help".to_string()]).is_err());
    }
}
