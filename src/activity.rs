use base64::{Engine, engine::general_purpose::STANDARD};
use std::collections::BTreeMap;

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

    pub fn color(self) -> u8 {
        match self {
            Self::Idle => 250,
            Self::Working => 81,
            Self::Done => 120,
            Self::Blocked => 222,
            Self::Error => 211,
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
pub struct Report {
    pub state: State,
    progress: Option<u8>,
    app: Option<String>,
    kind: Option<String>,
    title: Option<String>,
    message: Option<String>,
}

#[derive(Default)]
pub struct Activity {
    records: BTreeMap<String, Report>,
    pub revision: u64,
    pub replies: Vec<u8>,
}

impl Activity {
    pub fn state(&self) -> Option<State> {
        self.records.values().map(|report| report.state).max()
    }

    pub fn summary(&self) -> Option<String> {
        let (id, report) = self.records.iter().max_by_key(|(_, report)| report.state)?;
        let mut summary = report.state.label().to_owned();
        if let Some(progress) = report.progress {
            summary.push_str(&format!(" {progress}%"));
        }
        let mut parent = id.as_str();
        let app = loop {
            if let Some(app) = self
                .records
                .get(parent)
                .and_then(|record| record.app.as_deref())
            {
                break Some(app);
            }
            if parent.is_empty() {
                break None;
            }
            parent = parent.rsplit_once('/').map_or("", |(parent, _)| parent);
        };
        for text in [
            app,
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

    fn update(&mut self, payload: &[u8]) {
        if payload == b"?" {
            self.replies.extend_from_slice(b"\x1b]7501;?\x1b\\");
            return;
        }
        let Ok(payload) = std::str::from_utf8(payload) else {
            return;
        };
        let fields: BTreeMap<_, _> = payload
            .split(':')
            .filter_map(|part| part.split_once('='))
            .collect();
        let id = fields.get("id").copied().unwrap_or("");
        if fields.contains_key("id") && !id.split('/').all(valid_segment) {
            return;
        }
        let state = match fields.get("state").copied() {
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
                .get("progress")
                .and_then(|value| value.parse::<u8>().ok())
                .filter(|value| *value <= 100 && matches!(state, State::Working | State::Blocked)),
            app: fields
                .get("app")
                .copied()
                .filter(|value| valid_segment(value))
                .map(str::to_owned),
            kind: fields
                .get("kind")
                .copied()
                .filter(|value| {
                    state == State::Blocked && matches!(*value, "permission" | "question" | "auth")
                })
                .map(str::to_owned),
            title: decode(fields.get("title").copied()),
            message: decode(fields.get("msg").copied()),
        };
        if self.records.get(id) != Some(&report)
            && (self.records.len() < 256 || self.records.contains_key(id))
        {
            self.records.insert(id.to_owned(), report);
            self.revision = self.revision.wrapping_add(1);
        }
    }

    fn remove(&mut self, predicate: impl Fn(&str, &Report) -> bool) {
        let previous = self.records.len();
        self.records.retain(|key, value| !predicate(key, value));
        if previous != self.records.len() {
            self.revision = self.revision.wrapping_add(1);
        }
    }
}

impl vt100::Callbacks for Activity {
    fn unhandled_osc(&mut self, _: &mut vt100::Screen, params: &[&[u8]]) {
        match params {
            [b"7501", payload] => self.update(payload),
            [b"133", b"A", ..] => {
                self.remove(|_, report| matches!(report.state, State::Working | State::Blocked))
            }
            _ => {}
        }
    }
}

fn valid_segment(value: &str) -> bool {
    (1..=32).contains(&value.len())
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"_.+-".contains(&byte))
}

fn decode(value: Option<&str>) -> Option<String> {
    let bytes = STANDARD.decode(value?).ok()?;
    let text = String::from_utf8(bytes).ok()?;
    Some(
        text.chars()
            .take(160)
            .map(|ch| if ch.is_control() { ' ' } else { ch })
            .collect(),
    )
}
