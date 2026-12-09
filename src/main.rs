mod activity;
mod chrome;
mod keys;
mod layout;
mod mouse;
mod mux;
mod picker;
mod prompt;
mod render;
mod terminal;
mod theme;

use std::{
    env,
    io::{self, IsTerminal},
    os::unix::process::ExitStatusExt,
    process::{Command, ExitCode},
};

fn main() -> ExitCode {
    match run() {
        Ok(status) => ExitCode::from(status),
        Err(error) => {
            eprintln!("dmux: {error}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> io::Result<u8> {
    let mut args = env::args_os().skip(1);
    let mut theme = None;
    let mut bash_prompt = None;
    let command = loop {
        match args.next().as_deref() {
            Some(arg) if arg == "--help" || arg == "-h" => {
                println!(
                    "Usage: dmux [--theme NAME] [--no-prompt] | dmux -- COMMAND [ARG...]\n\nRun a multiplexer, or run a standalone PTY command with --.\nPanes use Bash with a themed Git prompt by default.\nUse --no-prompt to open your usual shell instead.\n\nCtrl-P opens Pane mode. Use n to split, r/d to split right/down,\n  arrows or h/j/k/l to focus, f to zoom, and x to close.\nCtrl-T opens Tab mode. Use n to create, arrows or h/l to switch,\n  1-9 to jump, r to rename, and x to close.\nCtrl-G locks or unlocks shortcuts. Alt-N splits from Normal mode.\nCtrl-B opens the original shortcuts, including a for activity.\nCtrl-O opens the theme picker. Use --list-themes to list the palettes.\nCustom themes: $XDG_CONFIG_HOME/dmux/themes/*.toml (default: ~/.config/dmux/themes)."
                );
                return Ok(0);
            }
            Some(arg) if arg == "--list-themes" => {
                let catalog = theme::Catalog::discover();
                report_theme_warnings(&catalog);
                for theme in &catalog.themes {
                    println!("{}", theme.name);
                }
                return Ok(0);
            }
            Some(arg) if arg == "--theme" => {
                let name = args
                    .next()
                    .and_then(|value| value.into_string().ok())
                    .ok_or_else(|| {
                        io::Error::new(
                            io::ErrorKind::InvalidInput,
                            "expected a theme name after --theme",
                        )
                    })?;
                theme = Some(name);
            }
            Some(arg) if arg == "--prompt" => bash_prompt = Some(true),
            Some(arg) if arg == "--no-prompt" => bash_prompt = Some(false),
            Some(arg) if arg == "--" && theme.is_none() && bash_prompt.is_none() => {
                let program = args.next().ok_or_else(|| {
                    io::Error::new(io::ErrorKind::InvalidInput, "expected a command after --")
                })?;
                let mut command = Command::new(program);
                command.args(args);
                break Some(command);
            }
            Some(_) => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "unexpected argument (see dmux --help)",
                ));
            }
            None => break None,
        }
    };

    let status = match command {
        Some(command) => {
            require_terminal()?;
            terminal::run(command)?
        }
        None => {
            let catalog = theme::Catalog::discover();
            report_theme_warnings(&catalog);
            let index = match theme {
                Some(name) => catalog.named(&name)?,
                None => catalog.preferred(),
            };
            require_terminal()?;
            mux::run(catalog, index, bash_prompt.unwrap_or(true))?
        }
    };
    Ok(status
        .code()
        .unwrap_or_else(|| 128 + status.signal().unwrap_or(0)) as u8)
}

fn require_terminal() -> io::Result<()> {
    if !io::stdin().is_terminal() || !io::stdout().is_terminal() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "standard input and output must be terminals",
        ));
    }
    Ok(())
}

fn report_theme_warnings(catalog: &theme::Catalog) {
    for warning in &catalog.warnings {
        let readable = warning
            .chars()
            .map(|ch| {
                if ch.is_control() && !matches!(ch, '\n' | '\t') {
                    '�'
                } else {
                    ch
                }
            })
            .collect::<String>();
        eprintln!("dmux: {readable}");
    }
}

fn shell_command() -> Command {
    let shell = env::var_os("SHELL")
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| "/bin/sh".into());
    let mut command = Command::new(shell);
    command.arg("-i");
    command
}
