use crate::{
    activity::{Activity, State},
    chrome::{self, TabStrip, position},
    keys::{Direction, Mode},
    layout::{Axis, Layout, Node, PaneId, Rect},
    mouse::{Decoder, Event, Report},
    picker,
    prompt::BashPrompt,
    render::Renderer,
    terminal::{self, INPUT, RestoreTerminal, Signals},
    theme::{self, Catalog, Theme},
};
use std::{
    collections::{BTreeMap, VecDeque},
    fs::File,
    io::{self, Read, Write},
    num::NonZeroU16,
    os::fd::AsRawFd,
    process::{Child, ExitStatus},
    time::{Duration, Instant},
};

const PREFIX: u8 = 2;
const SCROLLBACK_ROWS: usize = 2000;
const MAX_PANE_INPUT: usize = 128 * 1024;
const CHILD_CHECK_INTERVAL: Duration = Duration::from_millis(50);

pub fn run(catalog: Catalog, theme_index: usize) -> io::Result<ExitStatus> {
    let prompt = BashPrompt::new()?;
    let signals = Signals::install()?;
    let (raw, settings) = terminal::raw_input()?;
    let (area, footer) = pane_area(terminal::window_size()?);
    let mut mux = Mux {
        brand: chrome::terminal_brand(),
        tabs: Vec::new(),
        panes: BTreeMap::new(),
        active: 0,
        next_id: 0,
        settings,
        mode: Mode::Normal,
        prompt,
        rename: String::new(),
        theme: catalog.themes[theme_index].clone(),
        catalog,
        theme_preview: theme_index,
        pasting: false,
        mouse_capture: None,
        notice: None,
    };
    mux.new_tab(area)?;

    let mut output = io::stdout().lock();
    let mut display = Display::enter(&mut output)?;
    let result = mux.event_loop(&mut display, area, footer, &signals, &raw);
    drop(display);
    drop(raw);
    result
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
    brand: &'static str,
    tabs: Vec<Tab>,
    panes: BTreeMap<PaneId, Pane>,
    active: usize,
    next_id: PaneId,
    settings: libc::termios,
    mode: Mode,
    prompt: BashPrompt,
    rename: String,
    theme: Theme,
    catalog: Catalog,
    theme_preview: usize,
    pasting: bool,
    mouse_capture: Option<(PaneId, Rect)>,
    notice: Option<String>,
}

impl Mux {
    fn spawn(&mut self, area: Rect) -> io::Result<PaneId> {
        let mut command = self.prompt.command();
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
                parser: vt100::Parser::new_with_callbacks(
                    rows,
                    cols,
                    SCROLLBACK_ROWS,
                    Activity::default(),
                ),
                foreground: None,
                pending: VecDeque::new(),
                hung_up: false,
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
        let index = self
            .tabs
            .iter()
            .position(|tab| tab.root.contains(id))
            .unwrap();
        if matches!(self.tabs[index].root, Node::Pane(_)) {
            self.close_tab(index);
            return;
        }
        let tab = self.tabs.remove(index);
        let root = tab.root.remove(id).unwrap();
        let focus = if tab.focus == id {
            root.first()
        } else {
            tab.focus
        };
        self.tabs.insert(index, Tab { root, focus, ..tab });
        self.panes.remove(&id);
    }

    fn close_tab(&mut self, index: usize) {
        let tab = self.tabs.remove(index);
        let mut ids = Vec::new();
        tab.root.ids(&mut ids);
        for id in ids {
            self.panes.remove(&id);
        }
        if index < self.active || self.active == self.tabs.len() && self.active != 0 {
            self.active -= 1;
        }
    }

    fn send(&mut self, bytes: &[u8]) -> bool {
        let id = self.tabs[self.active].focus;
        let screen = self.panes.get_mut(&id).unwrap().parser.screen_mut();
        let scrolled = screen.scrollback() != 0;
        if scrolled {
            screen.set_scrollback(0);
        }
        self.send_to(id, bytes) || scrolled
    }

    fn send_to(&mut self, id: PaneId, bytes: &[u8]) -> bool {
        let pane = self.panes.get_mut(&id).unwrap();
        if bytes.len() <= MAX_PANE_INPUT - pane.pending.len() {
            pane.pending.extend(bytes);
            return false;
        }
        // Keep the mux shortcuts responsive if a pane stops reading input.
        self.notice = Some("Pane input buffer is full; some input was dropped".into());
        true
    }

    fn key(&mut self, bytes: &[u8], area: Rect) -> bool {
        if bytes == b"\x1b[200~" || bytes == b"\x1b[201~" || self.pasting {
            if bytes == b"\x1b[200~" {
                self.pasting = true;
            } else if bytes == b"\x1b[201~" {
                self.pasting = false;
            }
            if matches!(self.mode, Mode::Normal | Mode::Locked) {
                return self.send(bytes);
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
                    self.theme = self.catalog.themes[self.theme_preview].clone();
                    self.mode = Mode::Normal;
                    self.notice = Some(match theme::save(&self.theme) {
                        Ok(()) => format!("Saved theme: {}", self.theme.name),
                        Err(error) => format!("Theme applied for this session / {error}"),
                    });
                }
                _ => {
                    if let Some(direction) = Direction::parse(bytes) {
                        let count = self.catalog.themes.len();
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
            return self.send(bytes);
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
                self.catalog = Catalog::discover();
                self.theme_preview = self.catalog.find(&self.theme.name).unwrap_or(0);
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
            return self.send(bytes);
        }
        if matches!(bytes, b"\x1b" | b"\r" | b"\n") {
            self.mode = Mode::Normal;
            return true;
        }

        if self.mode == Mode::Pane && matches!(bytes, b"\x1b[5~" | b"\x1b[6~") {
            let pane = self.panes.get_mut(&self.tabs[self.active].focus).unwrap();
            let rows = usize::from(pane.parser.screen().size().0.get());
            return pane.scroll(bytes == b"\x1b[5~", rows);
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
                self.close_tab(self.active);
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
        display: &mut Display<'_, impl Write>,
        mut area: Rect,
        mut footer: u16,
        signals: &Signals,
        raw: &RestoreTerminal,
    ) -> io::Result<ExitStatus> {
        let mut buffer = [0; 8192];
        let mut mouse = Decoder::default();
        let mut renderer = Renderer::default();
        let mut fds = Vec::new();
        let mut closed = Vec::new();
        let mut layout = self.tabs[self.active].arrange(area);
        let mut layout_changed = true;
        let mut redraw = true;
        let mut next_child_check = Instant::now();
        let mut next_program_check = Instant::now();

        loop {
            if let Some(status) = signals.termination() {
                return Ok(status);
            }
            if signals.suspend_requested() {
                display.leave()?;
                raw.suspend()?;
                display.resume()?;
                renderer.invalidate();
                redraw = true;
            }
            let (current, current_footer) = pane_area(terminal::window_size()?);
            if (current.row, current.rows, current.cols, current_footer)
                != (area.row, area.rows, area.cols, footer)
            {
                footer = current_footer;
                area = current;
                layout_changed = true;
                for (index, tab) in self.tabs.iter().enumerate() {
                    if index != self.active {
                        for (id, rect) in tab.arrange(area).panes {
                            self.panes.get_mut(&id).unwrap().resize(rect)?;
                        }
                    }
                }
            }
            if layout_changed {
                layout = self.tabs[self.active].arrange(area);
                for (id, rect) in &layout.panes {
                    self.panes.get_mut(id).unwrap().resize(*rect)?;
                }
                layout_changed = false;
                redraw = true;
            }
            let now = Instant::now();
            if now >= next_program_check {
                next_program_check = now + Duration::from_millis(300);
                for tab in &self.tabs {
                    let pane = self.panes.get_mut(&tab.focus).unwrap();
                    let name = crate::program::foreground(pane.master.as_raw_fd(), pane.child.id());
                    if pane.foreground != name {
                        pane.foreground = name;
                        redraw = true;
                    }
                }
            }
            if redraw {
                self.draw(display.output, area, footer, &layout, &mut renderer)?;
                redraw = false;
            }

            fds.clear();
            fds.push(libc::pollfd {
                fd: INPUT,
                events: libc::POLLIN,
                revents: 0,
            });
            fds.extend(self.panes.values().map(|pane| libc::pollfd {
                fd: if pane.hung_up {
                    -1
                } else {
                    pane.master.as_raw_fd()
                },
                events: libc::POLLIN
                    | if pane.pending.is_empty() {
                        0
                    } else {
                        libc::POLLOUT
                    },
                revents: 0,
            }));
            // The timeout checks size and child exits even if a slave stays open.
            if let Err(error) =
                unsafe { terminal::check(libc::poll(fds.as_mut_ptr(), fds.len() as _, 50)) }
            {
                if error.kind() == io::ErrorKind::Interrupted {
                    continue;
                }
                return Err(error);
            }

            if fds.iter().any(|fd| fd.revents & libc::POLLNVAL != 0) {
                return Err(io::Error::from_raw_os_error(libc::EBADF));
            }
            let now = Instant::now();
            let check_children = now >= next_child_check;
            if check_children {
                next_child_check = now + CHILD_CHECK_INTERVAL;
            }
            for ((id, pane), descriptor) in self.panes.iter_mut().zip(&fds[1..]) {
                let events = descriptor.revents;
                let hangup = events & (libc::POLLHUP | libc::POLLERR) != 0;
                if events & libc::POLLIN != 0 || hangup {
                    let revision = pane.parser.callbacks().revision;
                    let received = pane.read(&mut buffer)?;
                    if received && layout.panes.iter().any(|(visible, _)| visible == id) {
                        renderer.mark_pane_dirty(*id);
                        redraw = true;
                    }
                    redraw |= revision != pane.parser.callbacks().revision;
                    if hangup && !received {
                        // poll reports HUP continuously, even with no requested events.
                        pane.hung_up = true;
                    }
                }
                if check_children || hangup {
                    if let Some(status) = pane.child.try_wait()? {
                        closed.push((*id, status));
                        continue;
                    }
                    if check_children && descriptor.fd == -1 {
                        // An application may reopen a slave after closing it.
                        pane.hung_up = false;
                    }
                }
                if !pane.hung_up && events & libc::POLLOUT != 0 {
                    pane.write()?;
                }
            }
            for (id, status) in closed.drain(..) {
                self.close(id);
                if self.tabs.is_empty() {
                    return Ok(status);
                }
                layout_changed = true;
            }

            if let Some(bytes) = mouse.expired() {
                layout_changed |= self.key(&bytes, area);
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
                    layout_changed |= match mouse.push(byte) {
                        Event::Key(byte) => self.key(&[byte], area),
                        Event::Bytes(bytes) => self.key(&bytes, area),
                        Event::Mouse { raw, .. } if self.pasting => self.key(&raw, area),
                        Event::Mouse { report, .. } => self.mouse(area, report),
                        Event::Pending => false,
                    };
                    if self.tabs.is_empty() {
                        // Closing the final pane with a shortcut is a successful exit.
                        use std::os::unix::process::ExitStatusExt;
                        return Ok(ExitStatus::from_raw(0));
                    }
                }
            }
        }
    }

    fn mouse(&mut self, area: Rect, report: Report) -> bool {
        if matches!(self.mode, Mode::RenameTab | Mode::Theme) {
            return false;
        }

        if let Some((id, previous_rect)) = self.mouse_capture {
            if report.continues_drag() {
                if report.released() {
                    self.mouse_capture = None;
                }
                if let Some(pane) = self.panes.get(&id) {
                    let layout = self.tabs[self.active].arrange(area);
                    let rect = layout
                        .panes
                        .iter()
                        .find(|(pane_id, _)| *pane_id == id)
                        .map_or(previous_rect, |(_, rect)| *rect);
                    if let Some(bytes) = mouse_bytes(pane, &report, rect) {
                        return self.send_to(id, &bytes);
                    }
                    return false;
                }
            }
            self.mouse_capture = None;
        }

        let clickable = self.mode != Mode::Locked && report.primary_press();
        let (row, col) = (report.row, report.col);
        if area.row != 0 && row == 0 {
            if clickable
                && let Some(tab) =
                    TabStrip::new(area.cols.into(), self.tabs.len(), self.active, self.brand)
                        .tab_at(col.into())
            {
                self.active = tab;
                self.mode = Mode::Normal;
                self.notice = None;
                return true;
            }
            return false;
        }

        let tab = &mut self.tabs[self.active];
        let layout = tab.arrange(area);
        let Some((id, rect)) = layout.panes.iter().find(|(_, rect)| {
            (rect.row..rect.row + rect.rows).contains(&row)
                && (rect.col..rect.col + rect.cols).contains(&col)
        }) else {
            return false;
        };
        if let Some(up) = report.wheel_up()
            && (self.mode != Mode::Locked || tab.focus == *id)
        {
            let pane = self.panes.get_mut(id).unwrap();
            if pane.parser.screen().mouse_protocol_mode() == vt100::MouseProtocolMode::None {
                return pane.scroll(up, 3);
            }
        }
        let changed = tab.focus != *id && clickable;
        if changed {
            tab.focus = *id;
        }
        if tab.focus != *id || !matches!(self.mode, Mode::Normal | Mode::Locked) {
            return changed;
        }

        if let Some(bytes) = mouse_bytes(&self.panes[id], &report, *rect) {
            if report.drag_button() {
                self.mouse_capture = Some((*id, *rect));
            }
            return self.send_to(*id, &bytes) || changed;
        }
        changed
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
        renderer: &mut Renderer,
    ) -> io::Result<()> {
        let theme = if self.mode == Mode::Theme {
            &self.catalog.themes[self.theme_preview]
        } else {
            &self.theme
        };
        let overlay = self.mode == Mode::Theme;
        let full = renderer.start(area, footer, layout, theme, overlay);
        if full {
            let frame = renderer.frame();
            theme::style(frame, theme.divider, theme.background, false)?;
            frame.write_all(b"\x1b[2J")?;
            for &(axis, rect) in &layout.dividers {
                match axis {
                    Axis::Columns => {
                        for row in rect.row..rect.row + rect.rows {
                            position(frame, row, rect.col)?;
                            if theme.glow.is_some() {
                                theme::style(
                                    frame,
                                    theme.divider_at(row - rect.row, rect.rows),
                                    theme.background,
                                    false,
                                )?;
                            }
                            frame.write_all("│".as_bytes())?;
                        }
                    }
                    Axis::Rows => {
                        position(frame, rect.row, rect.col)?;
                        if theme.glow.is_some() {
                            for col in 0..rect.cols {
                                theme::style(
                                    frame,
                                    theme.divider_at(col, rect.cols),
                                    theme.background,
                                    false,
                                )?;
                                frame.write_all("─".as_bytes())?;
                            }
                        } else {
                            frame.write_all("─".repeat(rect.cols.into()).as_bytes())?;
                        }
                    }
                }
            }
        }
        for &(id, rect) in &layout.panes {
            renderer.pane(id, self.panes[&id].parser.screen(), rect, theme, full)?;
        }

        let tab = &self.tabs[self.active];
        renderer.chrome(full, overlay, |frame| {
            if area.row != 0 {
                position(frame, 0, 0)?;
                TabStrip::new(area.cols.into(), self.tabs.len(), self.active, self.brand).draw(
                    frame,
                    area.cols.into(),
                    self.tabs.len(),
                    self.active,
                    theme,
                    |index| {
                        let tab = &self.tabs[index];
                        let pane = &self.panes[&tab.focus];
                        let program = pane
                            .parser
                            .callbacks()
                            .program()
                            .or(pane.foreground.as_deref())
                            .unwrap_or("Terminal");
                        let (icon, name) = crate::program::label(program);
                        (
                            icon,
                            tab.name.as_deref().unwrap_or(name),
                            self.tab_status(index),
                        )
                    },
                )?;
            }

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
                position(frame, bottom, 0)?;
                let detail = if self.mode == Mode::RenameTab {
                    format!("Tab name: {}_", self.rename)
                } else if self.mode == Mode::Theme && !self.catalog.warnings.is_empty() {
                    format!(
                        "{} theme load warning(s) / run supermux --list-themes for details",
                        self.catalog.warnings.len()
                    )
                } else {
                    detail
                };
                chrome::detail(frame, area.cols.into(), activity.state(), &detail, theme)?;
                bottom += 1;
            }
            if footer > 0 {
                position(frame, bottom, 0)?;
                chrome::shortcuts(frame, area.cols.into(), self.mode, theme)?;
            }

            if self.mode == Mode::Theme {
                picker::draw(frame, area, &self.catalog.themes, self.theme_preview)?;
            }

            Ok(())
        })?;

        let screen = self.panes[&tab.focus].parser.screen();
        let rect = layout
            .panes
            .iter()
            .find(|(id, _)| *id == tab.focus)
            .unwrap()
            .1;
        renderer.finish(output, |frame| {
            let (row, col) = screen.cursor_position();
            position(
                frame,
                rect.row + row.min(rect.rows - 1),
                rect.col + col.min(rect.cols - 1),
            )?;
            frame.write_all(if screen.application_cursor() {
                b"\x1b[?1h"
            } else {
                b"\x1b[?1l"
            })?;
            frame.write_all(if screen.application_keypad() {
                b"\x1b="
            } else {
                b"\x1b>"
            })?;
            let cursor = match screen.cursor_style() {
                vt100::CursorStyle::Default => 0,
                vt100::CursorStyle::BlinkBlock => 1,
                vt100::CursorStyle::SteadyBlock => 2,
                vt100::CursorStyle::BlinkUnderline => 3,
                vt100::CursorStyle::SteadyUnderline => 4,
                vt100::CursorStyle::BlinkVerticalBar => 5,
                vt100::CursorStyle::SteadyVerticalBar => 6,
            };
            write!(frame, "\x1b[{cursor} q")?;
            frame.write_all(if screen.bracketed_paste() {
                b"\x1b[?2004h"
            } else {
                b"\x1b[?2004l"
            })?;
            crate::mouse::tracking(frame, screen.mouse_protocol_mode())?;
            frame.write_all(
                if screen.scrollback() == 0 && !screen.hide_cursor() && !overlay {
                    b"\x1b[?25h"
                } else {
                    b"\x1b[?25l"
                },
            )?;
            Ok(())
        })
    }
}

fn mouse_bytes(pane: &Pane, report: &Report, rect: Rect) -> Option<Vec<u8>> {
    let screen = pane.parser.screen();
    report.encode(
        screen.mouse_protocol_mode(),
        screen.mouse_protocol_encoding(),
        report.row.saturating_sub(rect.row).min(rect.rows - 1),
        report.col.saturating_sub(rect.col).min(rect.cols - 1),
    )
}

struct Pane {
    master: File,
    child: Child,
    parser: vt100::Parser<Activity>,
    pending: VecDeque<u8>,
    hung_up: bool,
    foreground: Option<String>,
}

impl Pane {
    fn scroll(&mut self, up: bool, rows: usize) -> bool {
        let screen = self.parser.screen_mut();
        let previous = screen.scrollback();
        let offset = if up {
            previous.saturating_add(rows)
        } else {
            previous.saturating_sub(rows)
        };
        screen.set_scrollback(offset);
        previous != screen.scrollback()
    }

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
                let replies = &mut self.parser.callbacks_mut().replies;
                if replies.len() <= MAX_PANE_INPUT - self.pending.len() {
                    self.pending.extend(replies.drain(..));
                } else {
                    replies.clear();
                }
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
        match self.master.write(self.pending.as_slices().0) {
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
        let mut display = Self { output };
        display.resume()?;
        Ok(display)
    }

    fn resume(&mut self) -> io::Result<()> {
        self.output
            .write_all(b"\x1b[?1049h\x1b[?7l\x1b[?1000h\x1b[?1006h")?;
        self.output.flush()
    }

    fn leave(&mut self) -> io::Result<()> {
        self.output.write_all(
            b"\x1b[0m\x1b[?7h\x1b[?25h\x1b[?1l\x1b[?2004l\x1b[?1006l\x1b[?1003l\x1b[?1002l\x1b[?1000l\x1b[?1049l\x1b>\x1b[0 q",
        )?;
        self.output.flush()
    }
}

impl<W: Write> Drop for Display<'_, W> {
    fn drop(&mut self) {
        let _ = self.leave();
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
