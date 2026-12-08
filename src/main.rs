mod activity;
mod chrome;
mod layout;
mod mouse;
mod mux;
mod terminal;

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
    let command = match args.next().as_deref() {
        Some(arg) if arg == "--help" || arg == "-h" => {
            println!(
                "Usage: dmux [-- COMMAND [ARG...]]\n\nRun a multiplexer, or run a standalone PTY command with --.\n\nIn dmux, press Ctrl-B then:\n  c   new tab\n  n/p next/previous tab\n  1-9 select tab by number\n  %   split side by side\n  \"   split top and bottom\n  o   focus next pane\n  x   close focused pane\n  a   jump to reported program activity\n  Ctrl-B   send Ctrl-B to the pane"
            );
            return Ok(0);
        }
        Some(arg) if arg == "--" => {
            let program = args.next().ok_or_else(|| {
                io::Error::new(io::ErrorKind::InvalidInput, "expected a command after --")
            })?;
            let mut command = Command::new(program);
            command.args(args);
            Some(command)
        }
        Some(_) => {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "expected -- before a command (see dmux --help)",
            ));
        }
        None => None,
    };

    if !io::stdin().is_terminal() || !io::stdout().is_terminal() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "standard input and output must be terminals",
        ));
    }

    let status = match command {
        Some(command) => terminal::run(command)?,
        None => mux::run()?,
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
