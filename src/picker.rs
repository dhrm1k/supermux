use crate::{
    activity::State,
    chrome::position,
    layout::Rect,
    theme::{self, Theme},
};
use std::io::{self, Write};

const SAMPLE_WIDTH: u16 = 32;
const SAMPLE_HEIGHT: u16 = 6;

pub fn draw(
    output: &mut impl Write,
    area: Rect,
    themes: &[Theme],
    selected: usize,
) -> io::Result<()> {
    let theme = &themes[selected];
    let side_by_side = area.cols >= SAMPLE_WIDTH + 24 && area.rows > SAMPLE_HEIGHT;
    let stacked = !side_by_side && area.cols >= 24 && area.rows >= SAMPLE_HEIGHT + 2;
    let title = u16::from(area.rows > 1);
    let reserve = if stacked { SAMPLE_HEIGHT } else { 0 };
    let rows = usize::from(area.rows - title - reserve).min(themes.len());
    let start = selected.saturating_sub(rows / 2).min(themes.len() - rows);
    let width = area.cols.min(if side_by_side { 70 } else { 40 });
    let height = (rows as u16).max(if side_by_side { SAMPLE_HEIGHT } else { 0 }) + title + reserve;
    let row = area.row + (area.rows - height) / 2;
    let col = area.col + (area.cols - width) / 2;
    let list_width = if side_by_side {
        width - SAMPLE_WIDTH
    } else {
        width
    };
    if title != 0 {
        position(output, row, col)?;
        theme::style(output, theme.accent, theme.bar, true)?;
        fill(output, " Theme preview", width.into())?;
    }

    for (line, option) in themes[start..start + rows].iter().enumerate() {
        let focused = start + line == selected;
        position(output, row + title + line as u16, col)?;
        let (fg, bg) = if focused {
            (theme.accent_text, theme.accent)
        } else {
            (theme.foreground, theme.tab)
        };
        theme::style(output, fg, bg, focused)?;
        let marker = if focused { '>' } else { ' ' };
        let label = format!(" {marker} {}", option.name);
        let cells = usize::from(list_width);
        if cells < 34 {
            fill(output, &label, cells)?;
            continue;
        }
        fill(output, &label, cells - 17)?;
        for &color in &option.ansi {
            theme::style(output, fg, color, false)?;
            output.write_all(b" ")?;
        }
        theme::style(output, fg, bg, focused)?;
        output.write_all(b" ")?;
    }

    if side_by_side {
        sample(output, row + title, col + list_width, SAMPLE_WIDTH, theme)?;
    } else if stacked {
        sample(output, row + title + rows as u16, col, width, theme)?;
    }
    output.write_all(b"\x1b[0m")
}

fn sample(
    output: &mut impl Write,
    row: u16,
    col: u16,
    width: u16,
    theme: &Theme,
) -> io::Result<()> {
    let width = usize::from(width);
    position(output, row, col)?;
    theme::style(output, theme.muted, theme.bar, true)?;
    fill(output, " Sample workspace", width)?;

    position(output, row + 1, col)?;
    theme::style(output, theme.accent_text, theme.accent, true)?;
    output.write_all(b" Shell ")?;
    theme::style(output, theme.foreground, theme.tab, false)?;
    fill(output, " Build ", width - 7)?;

    position(output, row + 2, col)?;
    theme::style(output, theme.foreground, theme.background, false)?;
    fill(output, " $ cargo check", width)?;

    position(output, row + 3, col)?;
    theme::style(output, theme.muted, theme.background, false)?;
    fill(output, "   Checking workspace", width)?;

    for (line, states) in [
        &[State::Idle, State::Working, State::Done][..],
        &[State::Blocked, State::Error][..],
    ]
    .into_iter()
    .enumerate()
    {
        position(output, row + 4 + line as u16, col)?;
        let mut used = 0;
        for &state in states {
            let label = state.label();
            theme::style(output, theme.status(state), theme.bar, true)?;
            write!(output, " {label}")?;
            used += label.len() + 1;
        }
        fill(output, "", width - used)?;
    }
    Ok(())
}

// Theme IDs and the sample labels are ASCII and occupy one cell per byte.
fn fill(output: &mut impl Write, text: &str, width: usize) -> io::Result<()> {
    write!(output, "{:<width$}", &text[..text.len().min(width)])
}
