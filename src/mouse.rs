use std::{
    io::{self, Write},
    mem,
    time::{Duration, Instant},
};
use vt100::{MouseProtocolEncoding as Encoding, MouseProtocolMode as Mode};

const SGR_PREFIX: &[u8] = b"\x1b[<";

pub enum Event {
    Key(u8),
    Bytes(Vec<u8>),
    Mouse { report: Report, raw: Vec<u8> },
    Pending,
}

#[derive(Default)]
pub struct Decoder {
    bytes: Vec<u8>,
    started: Option<Instant>,
}

impl Decoder {
    pub fn push(&mut self, byte: u8) -> Event {
        if self.bytes.is_empty() && byte != 27 {
            return Event::Key(byte);
        }
        self.started.get_or_insert_with(Instant::now);
        self.bytes.push(byte);
        if SGR_PREFIX.starts_with(&self.bytes) || self.bytes == b"\x1bO" {
            return Event::Pending;
        }
        if self.bytes.starts_with(SGR_PREFIX) && self.bytes.len() <= 32 {
            if matches!(byte, b'M' | b'm') {
                let bytes = self.take();
                let mut fields = bytes[3..bytes.len() - 1].split(|byte| *byte == b';');
                let mut number = || {
                    std::str::from_utf8(fields.next()?)
                        .ok()?
                        .parse::<u16>()
                        .ok()
                };
                if let (Some(button), Some(col), Some(row), None) =
                    (number(), number(), number(), fields.next())
                    && button <= 255
                    && row != 0
                    && col != 0
                {
                    return Event::Mouse {
                        report: Report {
                            button,
                            row: row - 1,
                            col: col - 1,
                            released: byte == b'm',
                        },
                        raw: bytes,
                    };
                }
                return Event::Pending;
            }
            if byte.is_ascii_digit() || byte == b';' {
                return Event::Pending;
            }
        }
        if self.bytes.starts_with(b"\x1b[")
            && self.bytes.len() <= 32
            && (0x20..=0x3f).contains(&byte)
        {
            return Event::Pending;
        }
        Event::Bytes(self.take())
    }

    pub fn expired(&mut self) -> Option<Vec<u8>> {
        if self
            .started
            .is_some_and(|start| start.elapsed() >= Duration::from_millis(50))
        {
            Some(self.take())
        } else {
            None
        }
    }

    fn take(&mut self) -> Vec<u8> {
        self.started = None;
        mem::take(&mut self.bytes)
    }
}

pub struct Report {
    button: u16,
    pub row: u16,
    pub col: u16,
    released: bool,
}

impl Report {
    pub fn wheel_up(&self) -> Option<bool> {
        match (self.button & !28, self.released) {
            (64, false) => Some(true),
            (65, false) => Some(false),
            _ => None,
        }
    }

    pub fn primary_press(&self) -> bool {
        // Shift, Alt and Control do not change which button was pressed.
        self.button & !28 == 0 && !self.released
    }

    pub fn drag_button(&self) -> bool {
        self.button & !28 < 3 && !self.released
    }

    pub fn continues_drag(&self) -> bool {
        self.released || self.button & 32 != 0
    }

    pub fn released(&self) -> bool {
        self.released
    }

    pub fn encode(&self, mode: Mode, encoding: Encoding, row: u16, col: u16) -> Option<Vec<u8>> {
        let motion = self.button & 32 != 0;
        if mode == Mode::None
            || mode == Mode::Press && (self.released || motion)
            || mode == Mode::PressRelease && motion
            || mode == Mode::ButtonMotion && motion && self.button & 3 == 3
        {
            return None;
        }
        let x = u32::from(col) + 1;
        let y = u32::from(row) + 1;
        if encoding == Encoding::Sgr {
            let end = if self.released { 'm' } else { 'M' };
            return Some(format!("\x1b[<{};{x};{y}{end}", self.button).into_bytes());
        }

        let button = if self.released {
            (self.button & 28) | 3
        } else {
            self.button
        };
        let values = [u32::from(button) + 32, x + 32, y + 32];
        let mut bytes = b"\x1b[M".to_vec();
        for value in values {
            match encoding {
                Encoding::Default => bytes.push(u8::try_from(value).ok()?),
                Encoding::Utf8 => {
                    let mut buffer = [0; 4];
                    bytes.extend_from_slice(
                        char::from_u32(value)?.encode_utf8(&mut buffer).as_bytes(),
                    );
                }
                Encoding::Sgr => unreachable!(),
            }
        }
        Some(bytes)
    }
}

pub fn tracking(output: &mut impl Write, mode: Mode) -> io::Result<()> {
    output.write_all(match mode {
        Mode::ButtonMotion => b"\x1b[?1003l\x1b[?1002h",
        Mode::AnyMotion => b"\x1b[?1002l\x1b[?1003h",
        _ => b"\x1b[?1003l\x1b[?1002l\x1b[?1000h",
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn translates_press_and_release_to_pane_coordinates() {
        let mut decoder = Decoder::default();
        for &byte in b"\x1b[<0;45;10" {
            assert!(matches!(decoder.push(byte), Event::Pending));
        }
        let Event::Mouse { report, .. } = decoder.push(b'M') else {
            panic!("expected mouse press")
        };
        assert_eq!((report.row, report.col), (9, 44));
        assert!(report.primary_press());
        assert_eq!(
            report
                .encode(Mode::PressRelease, Encoding::Sgr, 8, 3)
                .unwrap(),
            b"\x1b[<0;4;9M"
        );

        let release = Report {
            released: true,
            ..report
        };
        assert!(release.encode(Mode::Press, Encoding::Sgr, 8, 3).is_none());
        assert_eq!(
            release
                .encode(Mode::PressRelease, Encoding::Default, 8, 3)
                .unwrap(),
            b"\x1b[M#$)"
        );
    }
}
