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
    let mut args = std::env::args().skip(1);
    let mut opts = LaunchOptions {
        config_path: None,
        working_dir: None,
        initial_command: None,
    };

    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--config" | "-c" => {
                if let Some(p) = args.next() {
                    opts.config_path = Some(PathBuf::from(p));
                }
            }
            "--working-directory" | "--cwd" => {
                if let Some(p) = args.next() {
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
            "--help" | "-h" => {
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
            _ => {}
        }
    }
    opts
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
