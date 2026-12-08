use crate::{
    activity::{Activity, State},
    chrome::{self, TabStrip},
    keys::{Direction, Mode},
    layout::{Axis, Layout, Node, PaneId, Rect},
    mouse::{Decoder, Event},
    terminal::{self, INPUT},
    theme::{self, THEMES, Theme},
};
use std::{
    collections::BTreeMap,
    fs::File,
    io::{self, Read, Write},
    num::NonZeroU16,
    os::fd::AsRawFd,
    process::{Child, ExitStatus},
};

const PREFIX: u8 = 2;

pub fn run(theme_index: usize) -> io::Result<ExitStatus> {
    let (_raw, settings) = terminal::raw_input()?;
    let (area, footer) = pane_area(terminal::window_size()?);
    let mut mux = Mux {
        tabs: Vec::new(),
        panes: BTreeMap::new(),
        active: 0,
        next_id: 0,
        settings,
        mode: Mode::Normal,
        rename: String::new(),
        theme_index,
        theme_preview: theme_index,
        pasting: false,
        notice: None,
    };
    mux.new_tab(area)?;

    let mut output = io::stdout().lock();
    let display = Display::enter(&mut output)?;
    mux.event_loop(display.output, area, footer)
}

struct Tab {
    root: Node,
    focus: PaneId,
    fullscreen: bool,
    name: Option<String>,
}

impl Tab {
    fn arrange(&self, area: Rect) -> Layout {
        if self.fullscreen {
            return Node::Pane(self.focus).arrange(area, self.focus);
        }
        self.root.arrange(area, self.focus)
    }
}

struct Mux {
    tabs: Vec<Tab>,
    panes: BTreeMap<PaneId, Pane>,
    active: usize,
    next_id: PaneId,
    settings: libc::termios,
    mode: Mode,
    rename: String,
    theme_index: usize,
    theme_preview: usize,
    pasting: bool,
    notice: Option<String>,
}

impl Mux {
    fn spawn(&mut self, area: Rect) -> io::Result<PaneId> {
        let mut command = crate::shell_command();
        command.env("TERM", "xterm-256color");
        let (child, master) = terminal::spawn(command, &self.settings, &pty_size(area))?;
        let (rows, cols) = dimensions(area);
        let id = self.next_id;
        self.next_id += 1;
        self.panes.insert(
            id,
            Pane {
                master,
                child,
                parser: vt100::Parser::new_with_callbacks(rows, cols, 0, Activity::default()),
                pending: Vec::new(),
            },
        );
        Ok(id)
    }

    fn new_tab(&mut self, area: Rect) -> io::Result<()> {
        let id = self.spawn(area)?;
        self.tabs.push(Tab {
            root: Node::Pane(id),
            focus: id,
            fullscreen: false,
            name: None,
        });
        self.active = self.tabs.len() - 1;
        Ok(())
    }

    fn split(&mut self, area: Rect, axis: Option<Axis>) -> io::Result<()> {
        let tab = &self.tabs[self.active];
        let layout = tab.root.arrange(area, tab.focus);
        let focused = layout
            .panes
            .iter()
            .find(|(id, _)| *id == tab.focus)
            .unwrap()
            .1;
        let axis = axis.unwrap_or({
            if focused.cols >= 3 && (focused.rows < 3 || focused.cols / 2 >= focused.rows) {
                Axis::Columns
            } else {
                Axis::Rows
            }
        });
        if layout.panes.len() == 1 && matches!(tab.root, Node::Split(..))
            || matches!(axis, Axis::Columns) && focused.cols < 3
            || matches!(axis, Axis::Rows) && focused.rows < 3
        {
            return Err(io::Error::other("Terminal is too small to split this pane"));
        }
        let child_area = match axis {
            Axis::Columns => Rect {
                cols: (focused.cols - 1) / 2,
                ..focused
            },
            Axis::Rows => Rect {
                rows: (focused.rows - 1) / 2,
                ..focused
            },
        };
        let id = self.spawn(child_area)?;
        let tab = &mut self.tabs[self.active];
        tab.root.split(tab.focus, id, axis);
        tab.focus = id;
        tab.fullscreen = false;
        Ok(())
    }

    fn close(&mut self, id: PaneId) {
        self.panes.remove(&id);
        let index = self
            .tabs
            .iter()
            .position(|tab| {
                let mut ids = Vec::new();
                tab.root.ids(&mut ids);
                ids.contains(&id)
            })
            .unwrap();
        let tab = self.tabs.remove(index);
        if let Some(root) = tab.root.remove(id) {
            let mut ids = Vec::new();
            root.ids(&mut ids);
            let focus = if tab.focus == id { ids[0] } else { tab.focus };
            self.tabs.insert(index, Tab { root, focus, ..tab });
        } else if index < self.active || self.active == self.tabs.len() && self.active != 0 {
            self.active -= 1;
        }
    }

    fn send(&mut self, bytes: &[u8]) {
        let id = self.tabs[self.active].focus;
        self.panes
            .get_mut(&id)
            .unwrap()
            .pending
            .extend_from_slice(bytes);
    }

    fn key(&mut self, bytes: &[u8], area: Rect) -> bool {
        if bytes == b"\x1b[200~" || bytes == b"\x1b[201~" || self.pasting {
            if bytes == b"\x1b[200~" {
                self.pasting = true;
            } else if bytes == b"\x1b[201~" {
                self.pasting = false;
            }
            if matches!(self.mode, Mode::Normal | Mode::Locked) {
                self.send(bytes);
            }
            return false;
        }
        if self.mode == Mode::Theme {
            match bytes {
                b"\x1b" | b"\x0f" | b"\x03" => {
                    self.mode = Mode::Normal;
                    self.notice = None;
                }
                b"\r" | b"\n" => {
                    self.theme_index = self.theme_preview;
                    self.mode = Mode::Normal;
                    self.notice = Some(match theme::save(self.theme_index) {
                        Ok(()) => format!("Saved theme: {}", THEMES[self.theme_index].name),
                        Err(error) => format!("Theme applied for this session / {error}"),
                    });
                }
                _ => {
                    if let Some(direction) = Direction::parse(bytes) {
                        let count = THEMES.len();
                        self.theme_preview = (self.theme_preview
                            + if direction.previous() { count - 1 } else { 1 })
                            % count;
                    }
                }
            }
            return true;
        }
        if bytes == b"\x07" {
            self.mode = if self.mode == Mode::Locked {
                Mode::Normal
            } else {
                Mode::Locked
            };
            return true;
        }
        if self.mode == Mode::Locked {
            self.send(bytes);
            return false;
        }
        if self.mode == Mode::RenameTab {
            match bytes {
                b"\r" | b"\n" => {
                    let name = self.rename.trim();
                    self.tabs[self.active].name = (!name.is_empty()).then(|| name.to_owned());
                    self.mode = Mode::Normal;
                }
                b"\x1b" => self.mode = Mode::Tab,
                b"\x03" => self.mode = Mode::Normal,
                [8 | 127] => {
                    self.rename.pop();
                }
                [byte @ b' '..=b'~'] if self.rename.len() < 48 => {
                    self.rename.push(char::from(*byte))
                }
                _ => {}
            }
            return true;
        }

        let next = match bytes {
            b"\x10" => Some(Mode::Pane),
            b"\x14" => Some(Mode::Tab),
            b"\x0f" => {
                self.theme_preview = self.theme_index;
                Some(Mode::Theme)
            }
            [PREFIX] if self.mode != Mode::Prefix => Some(Mode::Prefix),
            _ => None,
        };
        if let Some(next) = next {
            self.mode = if next == self.mode {
                Mode::Normal
            } else {
                next
            };
            self.notice = None;
            return true;
        }

        if self.mode == Mode::Prefix && bytes == [PREFIX] {
            self.mode = Mode::Normal;
            self.send(bytes);
            return true;
        }

        self.notice = None;
        if bytes == b"\x1bn" {
            let result = self.split(area, None);
            self.show_error(result);
            return true;
        }
        let alt_direction = match bytes {
            [27, letter @ (b'h' | b'j' | b'k' | b'l')] => Direction::parse(&[*letter]),
            [27, b'[', b'1', b';', b'3', _] => Direction::parse(bytes),
            _ => None,
        };
        if let Some(direction) = alt_direction {
            if !self.focus_direction(area, direction)
                && matches!(direction, Direction::Left | Direction::Right)
            {
                self.switch_tab(direction.previous());
            }
            return true;
        }
        if self.mode == Mode::Normal {
            self.send(bytes);
            return false;
        }
        if matches!(bytes, b"\x1b" | b"\r" | b"\n") {
            self.mode = Mode::Normal;
            return true;
        }

        if let Some(direction) = Direction::parse(bytes) {
            match self.mode {
                Mode::Pane => {
                    self.focus_direction(area, direction);
                    return true;
                }
                Mode::Tab => {
                    self.switch_tab(direction.previous());
                    return true;
                }
                _ => {}
            }
        }

        let result = match (self.mode, bytes) {
            (Mode::Pane, b"p") => {
                self.cycle_focus();
                return true;
            }
            (Mode::Pane, b"n") => self.split(area, None),
            (Mode::Pane, b"r") | (Mode::Prefix, b"%") => self.split(area, Some(Axis::Columns)),
            (Mode::Pane, b"d") | (Mode::Prefix, b"\"") => self.split(area, Some(Axis::Rows)),
            (Mode::Pane, b"f") | (Mode::Prefix, b"z") => {
                let tab = &mut self.tabs[self.active];
                tab.fullscreen = !tab.fullscreen;
                Ok(())
            }
            (Mode::Tab, b"r") | (Mode::Prefix, b",") => {
                self.rename.clear();
                self.mode = Mode::RenameTab;
                return true;
            }
            (Mode::Tab, b"x") => {
                let mut ids = Vec::new();
                self.tabs[self.active].root.ids(&mut ids);
                for id in ids {
                    self.close(id);
                }
                Ok(())
            }
            (Mode::Tab, b"n") | (Mode::Prefix, b"c") => self.new_tab(area),
            (Mode::Prefix, b"n") => {
                self.switch_tab(false);
                Ok(())
            }
            (Mode::Prefix, b"p") => {
                self.switch_tab(true);
                Ok(())
            }
            (Mode::Tab | Mode::Prefix, [key @ b'1'..=b'9']) => {
                let index = usize::from(key - b'1');
                if index < self.tabs.len() {
                    self.active = index;
                }
                Ok(())
            }
            (Mode::Prefix, b"a") => {
                let mut target = None;
                for offset in 1..=self.tabs.len() {
                    let index = (self.active + offset) % self.tabs.len();
                    let mut ids = Vec::new();
                    self.tabs[index].root.ids(&mut ids);
                    for id in ids {
                        if let Some(state) = self.panes[&id].parser.callbacks().state()
                            && state != State::Idle
                            && target.is_none_or(|(priority, _, _)| state > priority)
                        {
                            target = Some((state, index, id));
                        }
                    }
                }
                if let Some((_, index, id)) = target {
                    self.active = index;
                    self.tabs[index].focus = id;
                } else {
                    self.notice = Some("No programs have reported activity".into());
                }
                Ok(())
            }
            (Mode::Prefix, b"o") => {
                self.cycle_focus();
                Ok(())
            }
            (Mode::Pane | Mode::Prefix, b"x") => {
                self.close(self.tabs[self.active].focus);
                Ok(())
            }
            _ => return false,
        };
        self.mode = Mode::Normal;
        self.show_error(result);
        true
    }

    fn show_error(&mut self, result: io::Result<()>) {
        if let Err(error) = result {
            self.notice = Some(error.to_string());
        }
    }

    fn switch_tab(&mut self, previous: bool) {
        let count = self.tabs.len();
        self.active = (self.active + if previous { count - 1 } else { 1 }) % count;
    }

    fn focus_direction(&mut self, area: Rect, direction: Direction) -> bool {
        let tab = &mut self.tabs[self.active];
        if let Some(id) = tab
            .root
            .arrange(area, tab.focus)
            .neighbor(tab.focus, direction)
        {
            tab.focus = id;
            return true;
        }
        false
    }

    fn cycle_focus(&mut self) {
        let tab = &mut self.tabs[self.active];
        let mut ids = Vec::new();
        tab.root.ids(&mut ids);
        let index = ids.iter().position(|id| *id == tab.focus).unwrap();
        tab.focus = ids[(index + 1) % ids.len()];
    }

    fn event_loop(
        &mut self,
        output: &mut impl Write,
        mut area: Rect,
        mut footer: u16,
    ) -> io::Result<ExitStatus> {
        let mut buffer = [0; 8192];
        let mut dirty = true;
        let mut mouse = Decoder::default();
        loop {
            let (current, current_footer) = pane_area(terminal::window_size()?);
            if (current.row, current.rows, current.cols, current_footer)
                != (area.row, area.rows, area.cols, footer)
            {
                footer = current_footer;
                area = current;
                dirty = true;
            }
            if dirty {
                let tab = &self.tabs[self.active];
                let layout = tab.arrange(area);
                for (id, rect) in &layout.panes {
                    self.panes.get_mut(id).unwrap().resize(*rect)?;
                }
                self.draw(output, area, footer, &layout)?;
            }

            let mut fds = Vec::with_capacity(self.panes.len() + 1);
            fds.push(libc::pollfd {
                fd: INPUT,
                events: libc::POLLIN,
                revents: 0,
            });
            fds.extend(self.panes.values().map(|pane| libc::pollfd {
                fd: pane.master.as_raw_fd(),
                events: libc::POLLIN
                    | if pane.pending.is_empty() {
                        0
                    } else {
                        libc::POLLOUT
                    },
                revents: 0,
            }));
            // The timeout also checks for resizes and exits with a slave still open.
            if let Err(error) =
                unsafe { terminal::check(libc::poll(fds.as_mut_ptr(), fds.len() as _, 50)) }
            {
                if error.kind() == io::ErrorKind::Interrupted {
                    continue;
                }
                return Err(error);
            }

            dirty = false;
            let mut closed = Vec::new();
            let tab = &self.tabs[self.active];
            let mut visible = Vec::new();
            tab.root.ids(&mut visible);
            for ((id, pane), descriptor) in self.panes.iter_mut().zip(&fds[1..]) {
                if descriptor.revents & (libc::POLLIN | libc::POLLHUP | libc::POLLERR) != 0 {
                    let revision = pane.parser.callbacks().revision;
                    dirty |= (pane.read(&mut buffer)? && visible.contains(id))
                        || revision != pane.parser.callbacks().revision;
                }
                if let Some(status) = pane.child.try_wait()? {
                    closed.push((*id, status));
                } else if descriptor.revents & libc::POLLOUT != 0 {
                    pane.write()?;
                }
            }
            for (id, status) in closed {
                self.close(id);
                if self.tabs.is_empty() {
                    return Ok(status);
                }
                dirty = true;
            }

            if let Some(bytes) = mouse.expired() {
                dirty |= self.key(&bytes, area);
            }
            if fds[0].revents & (libc::POLLIN | libc::POLLHUP | libc::POLLERR) != 0 {
                let count = unsafe { libc::read(INPUT, buffer.as_mut_ptr().cast(), buffer.len()) };
                if count <= 0 {
                    let error = io::Error::last_os_error();
                    if count < 0 && terminal::retryable(&error) {
                        continue;
                    }
                    return Err(if count == 0 {
                        io::Error::other("Terminal disconnected")
                    } else {
                        error
                    });
                }
                for &byte in &buffer[..count as usize] {
                    match mouse.push(byte) {
                        Event::Key(byte) => dirty |= self.key(&[byte], area),
                        Event::Bytes(bytes) => dirty |= self.key(&bytes, area),
                        Event::Click { row, col } => {
                            dirty |= self.click(area, row, col);
                        }
                        Event::Pending => {}
                    }
                    if self.tabs.is_empty() {
                        // Closing the final pane with a shortcut is a successful exit.
                        use std::os::unix::process::ExitStatusExt;
                        return Ok(ExitStatus::from_raw(0));
                    }
                }
            }
        }
    }

    fn click(&mut self, area: Rect, row: u16, col: u16) -> bool {
        if matches!(self.mode, Mode::Locked | Mode::RenameTab | Mode::Theme) || self.pasting {
            return false;
        }
        if area.row != 0 && row == 0 {
            if let Some(tab) =
                TabStrip::new(area.cols.into(), self.tabs.len(), self.active).tab_at(col.into())
            {
                self.active = tab;
                self.mode = Mode::Normal;
                self.notice = None;
                return true;
            }
        } else {
            let tab = &mut self.tabs[self.active];
            let layout = tab.arrange(area);
            if let Some((id, _)) = layout.panes.iter().find(|(_, rect)| {
                (rect.row..rect.row + rect.rows).contains(&row)
                    && (rect.col..rect.col + rect.cols).contains(&col)
            }) {
                tab.focus = *id;
                return true;
            }
        }
        false
    }

    fn tab_status(&self, index: usize) -> Option<State> {
        let mut ids = Vec::new();
        self.tabs[index].root.ids(&mut ids);
        ids.into_iter()
            .filter_map(|id| self.panes[&id].parser.callbacks().state())
            .max()
    }

    fn draw(
        &self,
        output: &mut impl Write,
        area: Rect,
        footer: u16,
        layout: &Layout,
    ) -> io::Result<()> {
        let theme = &THEMES[if self.mode == Mode::Theme {
            self.theme_preview
        } else {
            self.theme_index
        }];
        let mut frame = Vec::new();
        frame.write_all(b"\x1b[?25l")?;
        theme::style(&mut frame, theme.divider, theme.background, false)?;
        frame.write_all(b"\x1b[2J")?;
        for &(axis, rect) in &layout.dividers {
            match axis {
                Axis::Columns => {
                    for row in rect.row..rect.row + rect.rows {
                        position(&mut frame, row, rect.col)?;
                        frame.write_all("│".as_bytes())?;
                    }
                }
                Axis::Rows => {
                    position(&mut frame, rect.row, rect.col)?;
                    frame.write_all("─".repeat(rect.cols.into()).as_bytes())?;
                }
            }
        }
        frame.write_all(b"\x1b[0m")?;
        for &(id, rect) in &layout.panes {
            draw_pane(&mut frame, self.panes[&id].parser.screen(), rect, theme)?;
        }
        if area.row != 0 {
            position(&mut frame, 0, 0)?;
            TabStrip::new(area.cols.into(), self.tabs.len(), self.active).draw(
                &mut frame,
                area.cols.into(),
                self.tabs.len(),
                self.active,
                theme,
                |index| (self.tabs[index].name.as_deref(), self.tab_status(index)),
            )?;
        }

        let tab = &self.tabs[self.active];
        let mut bottom = area.row + area.rows;
        if footer == 2 {
            let activity = self.panes[&tab.focus].parser.callbacks();
            let detail = self
                .notice
                .clone()
                .or_else(|| activity.summary())
                .unwrap_or_else(|| {
                    format!(
                        "Tab {} of {}  /  Pane {}",
                        self.active + 1,
                        self.tabs.len(),
                        tab.focus + 1
                    )
                });
            position(&mut frame, bottom, 0)?;
            let detail = if self.mode == Mode::RenameTab {
                format!("Tab name: {}_", self.rename)
            } else {
                detail
            };
            chrome::detail(
                &mut frame,
                area.cols.into(),
                activity.state(),
                &detail,
                theme,
            )?;
            bottom += 1;
        }
        if footer > 0 {
            position(&mut frame, bottom, 0)?;
            chrome::shortcuts(&mut frame, area.cols.into(), self.mode, theme)?;
        }

        if self.mode == Mode::Theme {
            draw_theme_picker(&mut frame, area, self.theme_preview)?;
        }

        let screen = self.panes[&tab.focus].parser.screen();
        let rect = layout
            .panes
            .iter()
            .find(|(id, _)| *id == tab.focus)
            .unwrap()
            .1;
        let (row, col) = screen.cursor_position();
        position(
            &mut frame,
            rect.row + row.min(rect.rows - 1),
            rect.col + col.min(rect.cols - 1),
        )?;
        frame.write_all(if screen.application_cursor() {
            b"\x1b[?1h"
        } else {
            b"\x1b[?1l"
        })?;
        frame.write_all(if screen.bracketed_paste() {
            b"\x1b[?2004h"
        } else {
            b"\x1b[?2004l"
        })?;
        if !screen.hide_cursor() && self.mode != Mode::Theme {
            frame.write_all(b"\x1b[?25h")?;
        }
        output.write_all(&frame)?;
        output.flush()
    }
}

struct Pane {
    master: File,
    child: Child,
    parser: vt100::Parser<Activity>,
    pending: Vec<u8>,
}

impl Pane {
    fn resize(&mut self, area: Rect) -> io::Result<()> {
        let (rows, cols) = dimensions(area);
        if self.parser.screen().size() != (rows, cols) {
            terminal::resize(&self.master, &pty_size(area))?;
            self.parser.set_size(rows, cols);
        }
        Ok(())
    }

    fn read(&mut self, buffer: &mut [u8]) -> io::Result<bool> {
        match self.master.read(buffer) {
            Ok(count) => {
                self.parser.process(&buffer[..count]);
                self.pending
                    .append(&mut self.parser.callbacks_mut().replies);
                Ok(count != 0)
            }
            Err(error)
                if terminal::retryable(&error) || error.raw_os_error() == Some(libc::EIO) =>
            {
                Ok(false)
            }
            Err(error) => Err(error),
        }
    }

    fn write(&mut self) -> io::Result<()> {
        match self.master.write(&self.pending) {
            Ok(count) => {
                self.pending.drain(..count);
                Ok(())
            }
            Err(error)
                if terminal::retryable(&error) || error.raw_os_error() == Some(libc::EIO) =>
            {
                Ok(())
            }
            Err(error) => Err(error),
        }
    }
}

impl Drop for Pane {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

struct Display<'a, W: Write> {
    output: &'a mut W,
}

impl<'a, W: Write> Display<'a, W> {
    fn enter(output: &'a mut W) -> io::Result<Self> {
        let display = Self { output };
        display
            .output
            .write_all(b"\x1b[?1049h\x1b[?7l\x1b[?1000h\x1b[?1006h")?;
        display.output.flush()?;
        Ok(display)
    }
}

impl<W: Write> Drop for Display<'_, W> {
    fn drop(&mut self) {
        let _ = self.output.write_all(
            b"\x1b[0m\x1b[?7h\x1b[?25h\x1b[?1l\x1b[?2004l\x1b[?1006l\x1b[?1000l\x1b[?1049l",
        );
        let _ = self.output.flush();
    }
}

fn pane_area(size: libc::winsize) -> (Rect, u16) {
    let row = u16::from(size.ws_row > 1);
    let footer = size.ws_row.saturating_sub(2).min(2);
    (
        Rect {
            row,
            col: 0,
            rows: (size.ws_row - row - footer).max(1),
            cols: size.ws_col.max(1),
        },
        footer,
    )
}

fn pty_size(area: Rect) -> libc::winsize {
    libc::winsize {
        ws_row: area.rows,
        ws_col: area.cols,
        ws_xpixel: 0,
        ws_ypixel: 0,
    }
}

fn dimensions(area: Rect) -> (NonZeroU16, NonZeroU16) {
    (
        NonZeroU16::new(area.rows).unwrap(),
        NonZeroU16::new(area.cols).unwrap(),
    )
}

fn position(output: &mut impl Write, row: u16, col: u16) -> io::Result<()> {
    write!(output, "\x1b[{};{}H", row + 1, col + 1)
}

fn draw_pane(
    output: &mut impl Write,
    screen: &vt100::Screen,
    area: Rect,
    theme: &Theme,
) -> io::Result<()> {
    let mut style = Style::default();
    style.write(output, theme)?;
    for row in 0..area.rows {
        position(output, area.row + row, area.col)?;
        for col in 0..area.cols {
            let Some(cell) = screen.cell(row, col) else {
                continue;
            };
            if cell.is_wide_continuation() {
                continue;
            }
            let next = Style::from_cell(cell);
            if next != style {
                next.write(output, theme)?;
                style = next;
            }
            if cell.contents().is_empty() || cell.is_wide() && col == area.cols - 1 {
                output.write_all(b" ")?;
            } else {
                output.write_all(cell.contents().as_bytes())?;
            }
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

fn draw_theme_picker(output: &mut impl Write, area: Rect, selected: usize) -> io::Result<()> {
    let theme = &THEMES[selected];
    let width = area.cols.min(40);
    let col = area.col + (area.cols - width) / 2;
    let title = usize::from(area.rows > 1);
    let rows = (usize::from(area.rows) - title).min(THEMES.len());
    let start = selected.saturating_sub(rows / 2).min(THEMES.len() - rows);
    let row = area.row + (area.rows - (rows + title) as u16) / 2;
    if title != 0 {
        position(output, row, col)?;
        theme::style(output, theme.accent, theme.bar, true)?;
        let label = " Theme preview";
        let width = usize::from(width);
        write!(output, "{:<width$}", &label[..label.len().min(width)])?;
    }

    for (line, option) in THEMES[start..start + rows].iter().enumerate() {
        let focused = start + line == selected;
        position(output, row + (line + title) as u16, col)?;
        let (fg, bg) = if focused {
            (theme.accent_text, theme.accent)
        } else {
            (theme.foreground, theme.tab)
        };
        theme::style(output, fg, bg, focused)?;
        let marker = if focused { '>' } else { ' ' };
        let label = format!(" {marker} {}", option.name);
        let width = usize::from(width);
        if width < 24 {
            write!(output, "{:<width$}", &label[..label.len().min(width)])?;
            continue;
        }
        let label_width = width - 17;
        write!(output, "{label:<label_width$}")?;
        for &color in &option.ansi {
            theme::style(output, fg, color, false)?;
            output.write_all(b" ")?;
        }
        theme::style(output, fg, bg, focused)?;
        output.write_all(b" ")?;
    }
    output.write_all(b"\x1b[0m")
}
