use std::{fs, os::fd::RawFd};

/// On Linux the foreground process group belongs to the PTY, even when the
/// shell is waiting silently and there is nothing new to render.
pub fn foreground(master: RawFd, shell: u32) -> Option<String> {
    let group = unsafe { libc::tcgetpgrp(master) };
    if group <= 0 {
        return None;
    }
    if let Some(name) = member_name(group, group) {
        return Some(name);
    }

    // The first command in a pipeline can exit while later stages still run.
    let children = fs::read_to_string(format!("/proc/{shell}/task/{shell}/children")).ok()?;
    children.split_whitespace().find_map(|child| {
        let pid = child.parse().ok()?;
        member_name(pid, group)
    })
}

fn member_name(pid: i32, group: i32) -> Option<String> {
    let stat = fs::read(format!("/proc/{pid}/stat")).ok()?;
    let stat = String::from_utf8_lossy(&stat);
    let (_, rest) = stat.split_once('(')?;
    let (name, fields) = rest.rsplit_once(") ")?;
    let mut fields = fields.split_ascii_whitespace();
    if fields.next()? == "Z" || fields.nth(1)?.parse::<i32>().ok()? != group {
        return None;
    }
    // A Linux process can set its own name. Only display printable text.
    let name: String = name
        .chars()
        .map(|ch| {
            if ch.is_alphanumeric() || ch.is_ascii_punctuation() || ch == ' ' {
                ch
            } else {
                '?'
            }
        })
        .collect();
    (!name.trim().is_empty()).then_some(name)
}

pub fn label(program: &str) -> (char, &str) {
    match program {
        "bash" => ('⌘', "Bash"),
        "zsh" | "fish" | "sh" | "dash" => ('⌘', program),
        "nvim" | "neovim" => ('✎', "Neovim"),
        "vim" | "vi" | "nano" | "emacs" => ('✎', program),
        "cargo" => ('⚙', "Cargo"),
        "make" | "cmake" | "rustc" => ('⚙', program),
        "git" | "lazygit" => ('⑂', program),
        "python" | "python3" | "node" | "ruby" => ('λ', program),
        "codex" => ('◈', "Codex"),
        "claude" | "claude-code" => ('◈', "Claude"),
        "ssh" => ('⇄', "SSH"),
        "less" | "more" | "cat" => ('≡', program),
        _ => ('▣', program),
    }
}
