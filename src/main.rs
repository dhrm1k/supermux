mod activity;
mod chrome;
mod keys;
mod layout;
mod mouse;
mod mux;
mod picker;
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
    let command = loop {
        match args.next().as_deref() {
            Some(arg) if arg == "--help" || arg == "-h" => {
                println!(
                    "Usage: dmux [--theme NAME] | dmux -- COMMAND [ARG...]\n\nRun a multiplexer, or run a standalone PTY command with --.\n\nCtrl-P opens Pane mode. Use n to split, r/d to split right/down,\n  arrows or h/j/k/l to focus, f to zoom, and x to close.\nCtrl-T opens Tab mode. Use n to create, arrows or h/l to switch,\n  1-9 to jump, r to rename, and x to close.\nCtrl-G locks or unlocks shortcuts. Alt-N splits from Normal mode.\nCtrl-B opens the original shortcuts, including a for activity.\nCtrl-O opens the theme picker. Use --list-themes to list the palettes."
                );
                return Ok(0);
            }
            Some(arg) if arg == "--list-themes" => {
                for theme in theme::THEMES {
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
                theme = Some(theme::named(&name)?);
            }
            Some(arg) if arg == "--" && theme.is_none() => {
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

    if !io::stdin().is_terminal() || !io::stdout().is_terminal() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "standard input and output must be terminals",
        ));
    }

    let status = match command {
        Some(command) => terminal::run(command)?,
        None => mux::run(match theme {
            Some(theme) => theme,
            None => theme::load()?,
        })?,
    };
    Ok(status
        .code()
        .unwrap_or_else(|| 128 + status.signal().unwrap_or(0)) as u8)
}

fn shell_command() -> Command {
    let shell = env::var_os("SHELL")
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| "/bin/sh".into());
    let mut command = Command::new(shell);
    command.arg("-i");
    command
}
