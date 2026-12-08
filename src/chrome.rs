use crate::{activity::State, keys::Mode};
use std::{
    io::{self, Write},
    ops::Range,
};

const BAR: &str = "\x1b[0;48;5;235;38;5;253m";
const FOCUS: &str = "\x1b[0;1;48;5;45;38;5;16m";
const TAB: &str = "\x1b[0;48;5;239;38;5;255m";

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
        label_for: impl Fn(usize) -> (Option<&'a str>, Option<State>),
    ) -> io::Result<()> {
        write!(output, "{BAR}")?;
        if self.lead != 0 {
            write!(output, "\x1b[1;38;5;117m dmux ")?;
        }
        for index in self.tabs() {
            let (name, status) = label_for(index);
            let marker = if index == active { '>' } else { ' ' };
            let inner = self.chip.saturating_sub(1).max(1);
            let label = if let Some(name) = name.filter(|_| self.chip >= 16) {
                let number = index + 1;
                let badge = status.map(State::badge).unwrap_or(' ');
                let prefix = format!("{marker}{number} ");
                let length = inner.saturating_sub(prefix.len() + 2).min(name.len());
                format!("{prefix}{} {badge}", &name[..length])
            } else if self.chip >= 16 {
                format!(
                    "{marker}Tab {} {}",
                    index + 1,
                    status.map(State::label).unwrap_or("")
                )
            } else {
                format!(
                    "{marker}{}{}",
                    index + 1,
                    status.map(State::badge).unwrap_or(' ')
                )
            };
            let style = if index == active { FOCUS } else { TAB };
            write!(output, "{style}")?;
            if let Some(status) = status.filter(|_| index != active) {
                write!(output, "\x1b[38;5;{}m", status.color())?;
            }
            write!(output, "{:<inner$}", &label[..label.len().min(inner)])?;
            if self.chip > inner {
                write!(output, "{BAR} ")?;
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
            write!(output, "{BAR}{counter:>available$}")?;
        }
        output.write_all(b"\x1b[0m")
    }
}

pub fn shortcuts(output: &mut impl Write, width: usize, mode: Mode) -> io::Result<()> {
    let style = if mode == Mode::Normal { BAR } else { FOCUS };
    let badge = format!(" {} ", mode.label());
    let count = width.min(badge.len());
    write!(output, "{style}{}{BAR}", &badge[..count])?;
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
        write!(output, " \x1b[1;38;5;117m{key}{BAR}")?;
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
) -> io::Result<()> {
    let text = text
        .chars()
        .map(|ch| {
            if ch.is_ascii_graphic() || ch == ' ' {
                ch
            } else {
                ' '
            }
        })
        .take(width.saturating_sub(1))
        .collect::<String>();
    let label = format!(" {text}");
    write!(
        output,
        "{BAR}\x1b[38;5;{}m{label:<width$}\x1b[0m",
        state.map(State::color).unwrap_or(250)
    )
}
