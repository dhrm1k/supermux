use crate::{
    chrome::position,
    layout::{Layout, PaneId, Rect},
    theme::{self, Theme},
};
use std::{
    collections::BTreeMap,
    io::{self, Write},
    mem,
};

#[derive(Default)]
pub struct Renderer {
    view: Option<View>,
    dirty_panes: Vec<PaneId>,
    pane_rows: BTreeMap<PaneId, PaneRows>,
    chrome: Vec<u8>,
    cursor: Vec<u8>,
    scratch: Vec<u8>,
    frame: Vec<u8>,
}

struct PaneRows {
    scrollback: usize,
    rows: Vec<Vec<u8>>,
}

struct View {
    area: Rect,
    footer: u16,
    layout: Layout,
    theme: Theme,
    overlay: bool,
}

impl Renderer {
    pub fn invalidate(&mut self) {
        self.view = None;
    }

    pub fn mark_pane_dirty(&mut self, id: PaneId) {
        if !self.dirty_panes.contains(&id) {
            self.dirty_panes.push(id);
        }
    }

    pub fn start(
        &mut self,
        area: Rect,
        footer: u16,
        layout: &Layout,
        theme: &Theme,
        overlay: bool,
    ) -> bool {
        self.frame.clear();
        if self.view.as_ref().is_some_and(|last| {
            last.area == area
                && last.footer == footer
                && last.layout == *layout
                && last.theme == *theme
                && last.overlay == overlay
        }) {
            return false;
        }
        self.view = Some(View {
            area,
            footer,
            layout: layout.clone(),
            theme: theme.clone(),
            overlay,
        });
        self.pane_rows.clear();
        true
    }

    pub fn frame(&mut self) -> &mut Vec<u8> {
        &mut self.frame
    }

    pub fn pane(
        &mut self,
        id: PaneId,
        screen: &vt100::Screen,
        area: Rect,
        theme: &Theme,
        full: bool,
    ) -> io::Result<()> {
        let previous = self.pane_rows.entry(id).or_insert_with(|| PaneRows {
            scrollback: 0,
            rows: vec![Vec::new(); area.rows.into()],
        });
        if !full && !self.dirty_panes.contains(&id) && previous.scrollback == screen.scrollback() {
            return Ok(());
        }
        previous.scrollback = screen.scrollback();
        for row in 0..area.rows {
            self.scratch.clear();
            draw_row(&mut self.scratch, screen, row, area.cols, theme)?;
            let cached = &mut previous.rows[usize::from(row)];
            if full || self.scratch != *cached {
                position(&mut self.frame, area.row + row, area.col)?;
                self.frame.extend_from_slice(&self.scratch);
                mem::swap(cached, &mut self.scratch);
            }
        }
        Ok(())
    }

    pub fn chrome(
        &mut self,
        full: bool,
        overlay: bool,
        draw: impl FnOnce(&mut Vec<u8>) -> io::Result<()>,
    ) -> io::Result<()> {
        self.scratch.clear();
        draw(&mut self.scratch)?;
        // Pane updates can paint behind the picker. Draw the overlay again
        // whenever we emitted any pane rows, even if its data is unchanged.
        if full || self.scratch != self.chrome || overlay && !self.frame.is_empty() {
            self.frame.extend_from_slice(&self.scratch);
            mem::swap(&mut self.chrome, &mut self.scratch);
        }
        Ok(())
    }

    pub fn finish(
        &mut self,
        output: &mut impl Write,
        cursor: impl FnOnce(&mut Vec<u8>) -> io::Result<()>,
    ) -> io::Result<()> {
        self.dirty_panes.clear();
        self.scratch.clear();
        cursor(&mut self.scratch)?;
        if self.frame.is_empty() && self.scratch == self.cursor {
            return Ok(());
        }
        if !self.frame.is_empty() {
            output.write_all(b"\x1b[?25l")?;
        }
        self.frame.extend_from_slice(&self.scratch);
        mem::swap(&mut self.cursor, &mut self.scratch);
        output.write_all(&self.frame)?;
        output.flush()
    }
}

fn draw_row(
    output: &mut impl Write,
    screen: &vt100::Screen,
    row: u16,
    cols: u16,
    theme: &Theme,
) -> io::Result<()> {
    let mut style = Style::default();
    style.write(output, theme)?;
    for col in 0..cols {
        let cell = screen.cell(row, col);
        if cell.is_some_and(vt100::Cell::is_wide_continuation) {
            continue;
        }
        let next = cell.map(Style::from_cell).unwrap_or_default();
        if next != style {
            next.write(output, theme)?;
            style = next;
        }
        if let Some(cell) =
            cell.filter(|cell| cell.has_contents() && (!cell.is_wide() || col != cols - 1))
        {
            output.write_all(cell.contents().as_bytes())?;
        } else {
            output.write_all(b" ")?;
        }
    }
    output.write_all(b"\x1b[0m")
}

#[derive(Default, PartialEq, Eq)]
struct Style {
    fg: vt100::Color,
    bg: vt100::Color,
    bold: bool,
    dim: bool,
    italic: bool,
    underline: bool,
    inverse: bool,
}

impl Style {
    fn from_cell(cell: &vt100::Cell) -> Self {
        Self {
            fg: cell.fgcolor(),
            bg: cell.bgcolor(),
            bold: cell.bold(),
            dim: cell.dim(),
            italic: cell.italic(),
            underline: cell.underline(),
            inverse: cell.inverse(),
        }
    }

    fn write(&self, output: &mut impl Write, theme: &Theme) -> io::Result<()> {
        output.write_all(b"\x1b[0")?;
        for (enabled, code) in [
            (self.bold, 1),
            (self.dim, 2),
            (self.italic, 3),
            (self.underline, 4),
            (self.inverse, 7),
        ] {
            if enabled {
                write!(output, ";{code}")?;
            }
        }
        for (color, base) in [(self.fg, 38), (self.bg, 48)] {
            match color {
                vt100::Color::Default => theme::rgb(
                    output,
                    base,
                    if base == 38 {
                        theme.foreground
                    } else {
                        theme.background
                    },
                )?,
                vt100::Color::Idx(index) if index < 16 => {
                    theme::rgb(output, base, theme.ansi[usize::from(index)])?
                }
                vt100::Color::Idx(index) => write!(output, ";{base};5;{index}")?,
                vt100::Color::Rgb(r, g, b) => write!(output, ";{base};2;{r};{g};{b}")?,
            }
        }
        output.write_all(b"m")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::Node;
    use std::num::NonZeroU16;

    const AREA: Rect = Rect {
        row: 1,
        col: 0,
        rows: 3,
        cols: 12,
    };

    fn theme() -> Theme {
        Theme {
            name: "test".into(),
            foreground: 0xe0e0e0,
            background: 0x202020,
            bar: 0x303030,
            tab: 0x404040,
            accent: 0x80c0d0,
            accent_text: 0x101010,
            divider: 0xa0a0a0,
            glow: None,
            muted: 0xc0c0c0,
            statuses: [0x909090; 5],
            ansi: [0xc0c0c0; 16],
        }
    }

    fn render(
        renderer: &mut Renderer,
        parser: &vt100::Parser,
        theme: &Theme,
        overlay: bool,
    ) -> Vec<u8> {
        let layout = Node::Pane(0).arrange(AREA, 0);
        let full = renderer.start(AREA, 2, &layout, theme, overlay);
        renderer.mark_pane_dirty(0);
        renderer
            .pane(0, parser.screen(), AREA, theme, full)
            .unwrap();
        renderer
            .chrome(full, overlay, |frame| frame.write_all(b"header"))
            .unwrap();
        let mut output = Vec::new();
        renderer
            .finish(&mut output, |frame| frame.write_all(b"cursor"))
            .unwrap();
        output
    }

    #[test]
    fn redraws_only_changed_rows_and_clears_stale_cells() {
        let mut renderer = Renderer::default();
        let mut parser = vt100::Parser::new(
            NonZeroU16::new(AREA.rows).unwrap(),
            NonZeroU16::new(AREA.cols).unwrap(),
            0,
        );
        let theme = theme();
        render(&mut renderer, &parser, &theme, false);
        assert!(render(&mut renderer, &parser, &theme, false).is_empty());

        parser.process("x\r\n界".as_bytes());
        let delta = String::from_utf8(render(&mut renderer, &parser, &theme, false)).unwrap();
        assert!(delta.contains("\x1b[2;1H"));
        assert!(delta.contains("\x1b[3;1H"));
        assert!(!delta.contains("\x1b[4;1H"));
        assert!(!delta.contains("header"));

        parser.process(b"\r\x1b[K");
        let delta = String::from_utf8(render(&mut renderer, &parser, &theme, false)).unwrap();
        assert!(delta.contains("\x1b[3;1H"));
        assert!(delta.contains("            "));
        assert!(!delta.contains("界"));
    }

    #[test]
    fn changing_scrollback_repaints_without_new_pty_output() {
        let mut renderer = Renderer::default();
        let mut parser = vt100::Parser::new(
            NonZeroU16::new(AREA.rows).unwrap(),
            NonZeroU16::new(AREA.cols).unwrap(),
            10,
        );
        parser.process(b"first\r\nsecond\r\nthird\r\nfourth");
        let theme = theme();
        render(&mut renderer, &parser, &theme, false);

        for (offset, expected) in [(1, "first"), (0, "fourth")] {
            renderer.start(AREA, 2, &Node::Pane(0).arrange(AREA, 0), &theme, false);
            parser.screen_mut().set_scrollback(offset);
            renderer
                .pane(0, parser.screen(), AREA, &theme, false)
                .unwrap();
            let mut output = Vec::new();
            renderer.finish(&mut output, |_| Ok(())).unwrap();
            assert!(String::from_utf8(output).unwrap().contains(expected));
        }
    }

    #[test]
    fn repaints_overlays_and_invalidated_views() {
        let mut renderer = Renderer::default();
        let mut parser = vt100::Parser::new(
            NonZeroU16::new(AREA.rows).unwrap(),
            NonZeroU16::new(AREA.cols).unwrap(),
            0,
        );
        let mut theme = theme();
        render(&mut renderer, &parser, &theme, true);
        parser.process(b"x");
        let overlay = String::from_utf8(render(&mut renderer, &parser, &theme, true)).unwrap();
        assert!(overlay.contains("header"));
        assert!(!overlay.contains("\x1b[3;1H"));

        theme.background = 0x111111;
        let changed = String::from_utf8(render(&mut renderer, &parser, &theme, true)).unwrap();
        assert!(changed.contains(";48;2;17;17;17m"));
        assert!(changed.contains("\x1b[4;1H"));

        renderer.invalidate();
        let resumed = String::from_utf8(render(&mut renderer, &parser, &theme, true)).unwrap();
        assert!(resumed.contains("\x1b[4;1H"));
    }
}
