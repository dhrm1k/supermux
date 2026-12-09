use base64::{
    Engine, alphabet,
    engine::{
        DecodePaddingMode,
        general_purpose::{GeneralPurpose, GeneralPurposeConfig},
    },
};
use std::collections::BTreeMap;

const MAX_RECORDS: usize = 256;
// The parser buffers 1024 OSC bytes including the four-byte command ID.
// Reject a full buffer because the remaining bytes may have been truncated.
const MAX_PAYLOAD_BYTES: usize = 1019;
const MAX_REPLY_BYTES: usize = 8192;
const TEXT_ENCODING: GeneralPurpose = GeneralPurpose::new(
    &alphabet::STANDARD,
    GeneralPurposeConfig::new().with_decode_padding_mode(DecodePaddingMode::Indifferent),
);

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum State {
    Idle,
    Done,
    Working,
    Blocked,
    Error,
}

impl State {
    pub fn label(self) -> &'static str {
        match self {
            Self::Idle => "Idle",
            Self::Working => "Working",
            Self::Done => "Done",
            Self::Blocked => "Blocked",
            Self::Error => "Failed",
        }
    }

    pub fn badge(self) -> char {
        match self {
            Self::Idle => '-',
            Self::Working => '~',
            Self::Done => '+',
            Self::Blocked => '?',
            Self::Error => '!',
        }
    }
}

#[derive(PartialEq, Eq)]
struct Report {
    state: State,
    progress: Option<u8>,
    app: Option<String>,
    kind: Option<String>,
    title: Option<String>,
    message: Option<String>,
}

struct Record {
    report: Report,
    updated: u64,
    current: bool,
}

#[derive(Default)]
pub struct Activity {
    records: BTreeMap<String, Record>,
    update_clock: u64,
    pub revision: u64,
    pub replies: Vec<u8>,
}

impl Activity {
    pub fn state(&self) -> Option<State> {
        self.records
            .values()
            .map(|record| record.report.state)
            .max()
    }

    fn app_for<'a>(&'a self, mut id: &str, current_only: bool) -> Option<&'a str> {
        loop {
            if let Some(app) = self
                .records
                .get(id)
                .filter(|record| !current_only || record.current)
                .and_then(|record| record.report.app.as_deref())
            {
                return Some(app);
            }
            if id.is_empty() {
                return None;
            }
            id = id.rsplit_once('/').map_or("", |(parent, _)| parent);
        }
    }

    pub fn program(&self) -> Option<&str> {
        self.records
            .iter()
            .filter(|(_, record)| record.current)
            .filter_map(|(id, record)| Some((record.report.state, self.app_for(id, true)?)))
            .max_by_key(|(state, _)| *state)
            .map(|(_, app)| app)
    }

    pub fn summary(&self) -> Option<String> {
        let (id, record) = self
            .records
            .iter()
            .max_by_key(|(_, record)| record.report.state)?;
        let report = &record.report;
        let mut summary = report.state.label().to_owned();
        if let Some(progress) = report.progress {
            summary.push_str(&format!(" {progress}%"));
        }
        for text in [
            self.app_for(id, false),
            report.title.as_deref(),
            report.kind.as_deref(),
            report.message.as_deref(),
        ]
        .into_iter()
        .flatten()
        {
            summary.push_str(" / ");
            summary.push_str(text);
        }
        Some(summary)
    }

    fn reply(&mut self, bytes: &[u8]) {
        if self.replies.len() + bytes.len() <= MAX_REPLY_BYTES {
            self.replies.extend_from_slice(bytes);
        }
    }

    fn update(&mut self, payload: &[u8]) {
        if payload == b"?" {
            self.reply(b"\x1b]7501;?\x1b\\");
            return;
        }
        let Some(fields) = Fields::parse(payload) else {
            return;
        };
        let id = fields.id.unwrap_or("");
        if fields.id.is_some() && !valid_id(id) {
            return;
        }
        // Validate both text fields before changing any record, including on clear.
        let (Ok(title), Ok(message)) = (decode(fields.title, 192), decode(fields.message, 2048))
        else {
            return;
        };
        let state = match fields.state {
            Some("idle") => State::Idle,
            Some("working") => State::Working,
            Some("done") => State::Done,
            Some("blocked") => State::Blocked,
            Some("error") => State::Error,
            Some("clear") => {
                self.remove(|key, _| {
                    id.is_empty()
                        || key == id
                        || key
                            .strip_prefix(id)
                            .is_some_and(|suffix| suffix.starts_with('/'))
                });
                return;
            }
            _ => return,
        };
        let report = Report {
            state,
            progress: fields
                .progress
                .and_then(|value| value.parse::<u8>().ok())
                .filter(|value| *value <= 100 && matches!(state, State::Working | State::Blocked)),
            app: fields
                .app
                .filter(|value| valid_segment(value))
                .map(str::to_owned),
            kind: fields
                .kind
                .filter(|value| {
                    state == State::Blocked && matches!(*value, "permission" | "question" | "auth")
                })
                .map(str::to_owned),
            title,
            message,
        };
        self.update_clock = self.update_clock.wrapping_add(1);
        if let Some(record) = self.records.get_mut(id) {
            record.updated = self.update_clock;
            if record.current && record.report == report {
                return;
            }
            record.current = true;
            record.report = report;
        } else {
            if self.records.len() == MAX_RECORDS {
                let oldest = self
                    .records
                    .iter()
                    .max_by_key(|(_, record)| self.update_clock.wrapping_sub(record.updated))
                    .map(|(id, _)| id.clone())
                    .unwrap();
                self.records.remove(&oldest);
            }
            self.records.insert(
                id.to_owned(),
                Record {
                    report,
                    current: true,
                    updated: self.update_clock,
                },
            );
        }
        self.revision = self.revision.wrapping_add(1);
    }

    fn remove(&mut self, predicate: impl Fn(&str, &Report) -> bool) {
        let previous = self.records.len();
        self.records
            .retain(|key, value| !predicate(key, &value.report));
        if previous != self.records.len() {
            self.revision = self.revision.wrapping_add(1);
        }
    }
}

impl vt100::Callbacks for Activity {
    fn unhandled_csi(
        &mut self,
        screen: &mut vt100::Screen,
        prefix: Option<u8>,
        second: Option<u8>,
        params: &[&[u16]],
        action: char,
    ) {
        match (prefix, second, action, params) {
            (None, None, 'n', [[5]]) => self.reply(b"\x1b[0n"),
            (None, None, 'n', [[6]]) | (Some(b'?'), None, 'n', [[6]]) => {
                let (row, col) = screen.cursor_position();
                let (rows, cols) = screen.size();
                let private = if prefix.is_some() { "?" } else { "" };
                let row = row.saturating_add(1).min(rows.get());
                let col = col.saturating_add(1).min(cols.get());
                self.reply(format!("\x1b[{private}{row};{col}R").as_bytes());
            }
            (None, None, 'c', [] | [[0]]) => self.reply(b"\x1b[?6c"),
            (Some(b'>'), None, 'c', [] | [[0]]) => self.reply(b"\x1b[>0;0;0c"),
            _ => {}
        }
    }

    fn unhandled_escape(
        &mut self,
        _: &mut vt100::Screen,
        first: Option<u8>,
        second: Option<u8>,
        byte: u8,
    ) {
        if (first, second, byte) == (None, None, b'Z') {
            self.reply(b"\x1b[?6c");
        }
    }

    fn unhandled_osc(&mut self, _: &mut vt100::Screen, params: &[&[u8]]) {
        match params {
            [b"7501", payload] => self.update(payload),
            [b"133", b"A", ..] => {
                self.remove(|_, report| {
                    matches!(report.state, State::Working | State::Blocked | State::Idle)
                });
                for record in self.records.values_mut().filter(|record| record.current) {
                    record.current = false;
                    self.revision = self.revision.wrapping_add(1);
                }
            }
            _ => {}
        }
    }
}

#[derive(Default)]
struct Fields<'a> {
    id: Option<&'a str>,
    state: Option<&'a str>,
    app: Option<&'a str>,
    kind: Option<&'a str>,
    progress: Option<&'a str>,
    title: Option<&'a str>,
    message: Option<&'a str>,
}

impl<'a> Fields<'a> {
    fn parse(payload: &'a [u8]) -> Option<Self> {
        if payload.len() > MAX_PAYLOAD_BYTES {
            return None;
        }
        let mut fields = Self::default();
        for pair in payload.split(|byte| *byte == b':') {
            let Some(separator) = pair.iter().position(|byte| *byte == b'=') else {
                continue;
            };
            let key = pair[..separator].trim_ascii();
            let value = pair[separator + 1..].trim_ascii();
            if key.len() > 16 {
                return None;
            }
            if !value
                .iter()
                .all(|byte| byte.is_ascii_alphanumeric() || b"_.,+/=-".contains(byte))
            {
                continue;
            }
            let (field, limit) = match key {
                b"id" => (&mut fields.id, 128),
                b"state" => (&mut fields.state, MAX_PAYLOAD_BYTES),
                b"app" => (&mut fields.app, 32),
                b"kind" => (&mut fields.kind, MAX_PAYLOAD_BYTES),
                b"progress" => (&mut fields.progress, MAX_PAYLOAD_BYTES),
                b"title" => (&mut fields.title, 256),
                b"msg" => (&mut fields.message, 2732),
                _ => continue,
            };
            if value.len() > limit {
                return None;
            }
            *field = std::str::from_utf8(value).ok();
        }
        Some(fields)
    }
}

fn valid_id(value: &str) -> bool {
    let mut segments = value.split('/');
    segments.by_ref().take(8).all(valid_segment) && segments.next().is_none()
}

fn valid_segment(value: &str) -> bool {
    (1..=32).contains(&value.len())
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"_.+-".contains(&byte))
}

fn decode(value: Option<&str>, decoded_limit: usize) -> Result<Option<String>, ()> {
    let Some(value) = value else { return Ok(None) };
    let bytes = TEXT_ENCODING.decode(value).map_err(|_| ())?;
    let text = String::from_utf8(bytes).map_err(|_| ())?;
    if text.len() > decoded_limit || text.chars().any(char::is_control) {
        return Err(());
    }
    Ok(Some(text))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::num::NonZeroU16;

    #[test]
    fn accepts_unpadded_text_and_whitespace_but_rejects_invalid_updates_atomically() {
        let mut activity = Activity::default();
        activity.update(b"state=idle: state = working :msg=SGk:ignored=1");
        assert_eq!(activity.summary().as_deref(), Some("Working / Hi"));
        let revision = activity.revision;
        for invalid in [
            &b"state=done:msg=Z"[..],
            b"state=done:title=Cg",
            b"state=clear:msg=Gg",
            b"state=done:id=bad//path",
            b"state=done:id=a/b/c/d/e/f/g/h/i",
        ] {
            activity.update(invalid);
            assert_eq!(activity.revision, revision);
        }

        let oversized = format!("state=clear:title={}", "A".repeat(257));
        activity.update(oversized.as_bytes());
        assert_eq!(activity.summary().as_deref(), Some("Working / Hi"));
    }

    #[test]
    fn a_new_record_replaces_the_least_recently_updated_record() {
        let mut activity = Activity::default();
        for id in 0..MAX_RECORDS {
            activity.update(format!("id={id}:state=working").as_bytes());
        }
        let unchanged = activity.revision;
        activity.update(b"id=0:state=working");
        assert_eq!(activity.revision, unchanged);
        activity.update(b"id=new:state=blocked");
        assert!(!activity.records.contains_key("1"));
        assert!(activity.records.contains_key("0"));
        assert_eq!(activity.summary().as_deref(), Some("Blocked"));
        assert_eq!(activity.records.len(), MAX_RECORDS);
    }

    #[test]
    fn tab_identity_expires_at_the_prompt_while_completed_badges_survive() {
        let mut activity = Activity::default();
        activity.update(b"state=working:app=cargo");
        activity.update(b"id=test:state=blocked");
        assert_eq!(activity.program(), Some("cargo"));

        activity.update(b"state=done:app=cargo");
        let size = NonZeroU16::new(10).unwrap();
        let mut parser = vt100::Parser::new_with_callbacks(size, size, 0, activity);
        parser.process(b"\x1b]133;A\x07");
        assert_eq!(parser.callbacks().program(), None);
        assert!(parser.callbacks().state() == Some(State::Done));
        parser.process(b"\x1b]7501;state=done:app=cargo\x07");
        assert_eq!(parser.callbacks().program(), Some("cargo"));
    }

    #[test]
    fn terminal_queries_receive_pane_local_responses() {
        let rows = NonZeroU16::new(24).unwrap();
        let cols = NonZeroU16::new(80).unwrap();
        let mut parser = vt100::Parser::new_with_callbacks(rows, cols, 0, Activity::default());
        parser.process(b"\x1b]7501;?\x1b\\\x1b[c\x1b[>0c\x1b[5n\x1b[3;9H\x1b[6n\x1b[?6n");
        assert_eq!(
            parser.callbacks().replies,
            b"\x1b]7501;?\x1b\\\x1b[?6c\x1b[>0;0;0c\x1b[0n\x1b[3;9R\x1b[?3;9R"
        );

        for _ in 0..MAX_REPLY_BYTES {
            parser.process(b"\x1b[5n");
        }
        assert!(parser.callbacks().replies.len() <= MAX_REPLY_BYTES);
    }
}
