use std::{
    mem,
    time::{Duration, Instant},
};

const SGR_PREFIX: &[u8] = b"\x1b[<";

pub enum Event {
    Key(u8),
    Bytes(Vec<u8>),
    Click { row: u16, col: u16 },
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
                if let (Some(0), Some(col), Some(row), None) =
                    (number(), number(), number(), fields.next())
                    && byte == b'M'
                    && row != 0
                    && col != 0
                {
                    return Event::Click {
                        row: row - 1,
                        col: col - 1,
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
