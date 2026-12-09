use crate::{
    activity::State,
    keys::Mode,
    theme::{self, Theme},
};
use std::{
    io::{self, Write},
    ops::Range,
};

use unicode_width::UnicodeWidthChar;

pub struct TabStrip {
    start: usize,
    end: usize,
    chip: usize,
    lead: usize,
}

impl TabStrip {
    pub fn new(width: usize, count: usize, active: usize) -> Self {
        let digits = count.to_string().len();
        let lead = if width >= 26 { 6 } else { 0 };
        let wide = digits + 15;
        let compact = digits + 4;
        let available = width.saturating_sub(lead);
        let chip = if count <= available / wide {
            wide
        } else {
            compact.min(available)
        };
        let slots = (available / chip.max(1)).max(1);
        let start = active
            .saturating_sub(slots / 2)
            .min(count.saturating_sub(slots));
        Self {
            start,
            end: (start + slots).min(count),
            chip,
            lead,
        }
    }

    pub fn tabs(&self) -> Range<usize> {
        self.start..self.end
    }

    pub fn tab_at(&self, column: usize) -> Option<usize> {
        let index = self.start + column.checked_sub(self.lead)? / self.chip.max(1);
        (index < self.end).then_some(index)
    }

    pub fn draw<'a>(
        &self,
        output: &mut impl Write,
        width: usize,
        count: usize,
        active: usize,
        theme: &Theme,
        label_for: impl Fn(usize) -> (Option<&'a str>, Option<State>),
    ) -> io::Result<()> {
        theme::style(output, theme.foreground, theme.bar, false)?;
        if self.lead != 0 {
            theme::style(output, theme.accent, theme.bar, true)?;
            output.write_all(b" dmux ")?;
        }
        for index in self.tabs() {
            let (name, status) = label_for(index);
            let icon = if index == active { '▣' } else { '▫' };
            let inner = self.chip.saturating_sub(1).max(1);
            // Count the one-cell icon separately from the ASCII label.
            let label_width = inner - 1;
            let label = if let Some(name) = name.filter(|_| self.chip >= 16) {
                let number = index + 1;
                let badge = status.map(State::badge).unwrap_or(' ');
                let prefix = format!(" {number} ");
                let length = label_width.saturating_sub(prefix.len() + 2).min(name.len());
                format!("{prefix}{} {badge}", &name[..length])
            } else if self.chip >= 16 {
                format!(
                    " Tab {} {}",
                    index + 1,
                    status.map(State::label).unwrap_or("")
                )
            } else {
                format!("{}{}", index + 1, status.map(State::badge).unwrap_or(' '))
            };
            if index == active {
                theme::style(output, theme.accent_text, theme.accent, true)?;
            } else {
                theme::style(
                    output,
                    status.map_or(theme.foreground, |state| theme.status(state)),
                    theme.tab,
                    false,
                )?;
            }
            write!(
                output,
                "{icon}{:<label_width$}",
                &label[..label.len().min(label_width)]
            )?;
            if self.chip > inner {
                theme::style(output, theme.foreground, theme.bar, false)?;
                output.write_all(b" ")?;
            }
        }
        let used = self.lead + self.tabs().len() * self.chip;
        let available = width.saturating_sub(used);
        let counter = if self.tabs().len() < count {
            format!("{}/{}", active + 1, count)
        } else {
            String::new()
        };
        if counter.len() <= available {
            theme::style(output, theme.foreground, theme.bar, false)?;
            write!(output, "{counter:>available$}")?;
        }
        output.write_all(b"\x1b[0m")
    }
}

pub fn shortcuts(
    output: &mut impl Write,
    width: usize,
    mode: Mode,
    theme: &Theme,
) -> io::Result<()> {
    let badge = format!(" {} ", mode.label());
    let count = width.min(badge.len());
    if mode == Mode::Normal {
        theme::style(output, theme.foreground, theme.bar, false)?;
    } else {
        theme::style(output, theme.accent_text, theme.accent, true)?;
    }
    output.write_all(&badge.as_bytes()[..count])?;
    theme::style(output, theme.foreground, theme.bar, false)?;
    let mut remaining = width - count;
    let keys = mode.shortcuts();
    let labels_fit = keys
        .iter()
        .map(|(key, label)| key.len() + label.len() + 2)
        .sum::<usize>()
        <= remaining;
    for (key, label) in keys {
        let label = if labels_fit { *label } else { "" };
        let count = key.len() + label.len() + if labels_fit { 2 } else { 1 };
        if count > remaining {
            break;
        }
        theme::style(output, theme.accent, theme.bar, true)?;
        write!(output, " {key}")?;
        theme::style(output, theme.foreground, theme.bar, false)?;
        if labels_fit {
            write!(output, " {label}")?;
        }
        remaining -= count;
    }
    write!(output, "{:remaining$}\x1b[0m", "")
}

pub fn detail(
    output: &mut impl Write,
    width: usize,
    state: Option<State>,
    text: &str,
    theme: &Theme,
) -> io::Result<()> {
    theme::style(
        output,
        state.map_or(theme.muted, |state| theme.status(state)),
        theme.bar,
        false,
    )?;
    if width == 0 {
        return output.write_all(b"\x1b[0m");
    }
    let mut remaining = width - 1;
    output.write_all(b" ")?;
    for ch in text.chars() {
        if matches!(ch, '\u{061c}' | '\u{200e}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        {
            continue;
        }
        let (ch, cells) = ch.width().map_or((' ', 1), |cells| (ch, cells));
        if cells > remaining {
            break;
        }
        write!(output, "{ch}")?;
        remaining -= cells;
    }
    write!(output, "{:remaining$}\x1b[0m", "")
}

pub fn position(output: &mut impl Write, row: u16, col: u16) -> io::Result<()> {
    write!(output, "\x1b[{};{}H", row + 1, col + 1)
}
