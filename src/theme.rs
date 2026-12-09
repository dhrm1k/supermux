use crate::activity::State;
use serde::Deserialize;
use std::{
    borrow::Cow,
    env, fs,
    io::{self, Write},
    path::{Path, PathBuf},
};

pub type Rgb = u32;

#[derive(Clone, PartialEq, Eq)]
pub struct Theme {
    pub name: Cow<'static, str>,
    pub foreground: Rgb,
    pub background: Rgb,
    pub bar: Rgb,
    pub tab: Rgb,
    pub accent: Rgb,
    pub accent_text: Rgb,
    pub divider: Rgb,
    pub glow: Option<Rgb>,
    pub muted: Rgb,
    pub statuses: [Rgb; 5],
    pub ansi: [Rgb; 16],
}

const BUILT_INS: &[Theme] = &[
    Theme {
        name: Cow::Borrowed("lagoon"),
        foreground: 0xd5e7ef,
        background: 0x101b24,
        bar: 0x192a36,
        tab: 0x254153,
        accent: 0x62daca,
        accent_text: 0x082e31,
        divider: 0x457b89,
        glow: None,
        muted: 0x9bafbc,
        statuses: [0x9bafbc, 0x8cc9ff, 0x9ddf92, 0xffd084, 0xffa0b0],
        ansi: [
            0x213542, 0xf08497, 0x8fd397, 0xe5c279, 0x84b7ec, 0xbe9cec, 0x69d5c7, 0xc6dce6,
            0x657d89, 0xffa2af, 0xb8ef9e, 0xffdc90, 0xa8d0ff, 0xdcb5ff, 0x98f3e1, 0xeffaff,
        ],
    },
    Theme {
        name: Cow::Borrowed("ember"),
        foreground: 0xf1ddce,
        background: 0x23191a,
        bar: 0x352424,
        tab: 0x52322d,
        accent: 0xfaa975,
        accent_text: 0x361c18,
        divider: 0x945d4b,
        glow: None,
        muted: 0xc5a89b,
        statuses: [0xc5a89b, 0xa9c6f1, 0xc8dc96, 0xffd083, 0xffa4a3],
        ansi: [
            0x3b2828, 0xf28785, 0xb9c786, 0xecb870, 0x9bb3db, 0xdb9cc1, 0x91c2bd, 0xead2bf,
            0x896c63, 0xffaaa4, 0xd5e39a, 0xffd48f, 0xbcd5ff, 0xf4b9de, 0xb8e0d7, 0xfff2e5,
        ],
    },
    Theme {
        name: Cow::Borrowed("iris"),
        foreground: 0xe7ddfa,
        background: 0x1b1728,
        bar: 0x2b223e,
        tab: 0x413358,
        accent: 0xc7a4f4,
        accent_text: 0x261837,
        divider: 0x7b649c,
        glow: None,
        muted: 0xbcacd1,
        statuses: [0xbcacd1, 0xaec4ff, 0xa8e7b4, 0xffd594, 0xffa6c4],
        ansi: [
            0x342843, 0xe88daa, 0x99d3a6, 0xe4c087, 0xa4b8f0, 0xc695ec, 0x90c9d5, 0xd9ccee,
            0x817092, 0xffafc8, 0xb7efbf, 0xffdba0, 0xc3d1ff, 0xe2b1ff, 0xb0e9ec, 0xfaf3ff,
        ],
    },
    Theme {
        name: Cow::Borrowed("paper"),
        foreground: 0x252d36,
        background: 0xf8f2e8,
        bar: 0xebe1d2,
        tab: 0xe1d5c4,
        accent: 0x295e79,
        accent_text: 0xffffff,
        divider: 0x887a69,
        glow: None,
        muted: 0x62594d,
        statuses: [0x62594d, 0x254d96, 0x2e6639, 0x795017, 0x9b2c4b],
        ansi: [
            0x302c28, 0x9b233c, 0x35663d, 0x795015, 0x2a5693, 0x744782, 0x22666c, 0x6a5d50,
            0x51473d, 0xb32e47, 0x3b753f, 0x895b16, 0x3466a8, 0x875193, 0x287880, 0xfdf7ed,
        ],
    },
    Theme {
        name: Cow::Borrowed("aqua"),
        foreground: 0xd8f2f7,
        background: 0x071c25,
        bar: 0x0b2a38,
        tab: 0x124255,
        accent: 0x63e0e2,
        accent_text: 0x06242e,
        divider: 0x237b90,
        glow: Some(0x22bfae),
        muted: 0x8ab4c3,
        statuses: [0x8ab4c3, 0x81ccff, 0x79e6ab, 0xffce78, 0xff9eaf],
        ansi: [
            0x12313c, 0xe97b8d, 0x61c991, 0xe0ae68, 0x6ba9eb, 0xb995d7, 0x47cad1, 0xc5e9f0,
            0x527c8b, 0xff9bad, 0x8becaf, 0xffd784, 0x99cbff, 0xdabbae, 0x82f2f0, 0xeeffff,
        ],
    },
    Theme {
        name: Cow::Borrowed("fire"),
        foreground: 0xffe7d6,
        background: 0x1d1516,
        bar: 0x302022,
        tab: 0x4a2825,
        accent: 0xffa550,
        accent_text: 0x33180c,
        divider: 0x8e443c,
        glow: Some(0xf46b45),
        muted: 0xc6a198,
        statuses: [0xc6a198, 0xa9d5ff, 0xaee793, 0xffda79, 0xff9aa4],
        ansi: [
            0x3a2525, 0xee737b, 0x96c97e, 0xe7ad56, 0x87b0e5, 0xd99bbb, 0x8acbc0, 0xe9c5b0,
            0x856764, 0xffa3aa, 0xbfefa2, 0xffd780, 0xafdaff, 0xfab4d7, 0xb2efd9, 0xfff4e7,
        ],
    },
    Theme {
        name: Cow::Borrowed("summer"),
        foreground: 0x392b1b,
        background: 0xfffae8,
        bar: 0xffefbc,
        tab: 0xffe5a2,
        accent: 0xf4bb44,
        accent_text: 0x442606,
        divider: 0xa87c2e,
        glow: Some(0xe3b658),
        muted: 0x695336,
        statuses: [0x695336, 0x185b7e, 0x30652e, 0x783d06, 0xa02e39],
        ansi: [
            0x352a20, 0xa32637, 0x38642f, 0x80530b, 0x26568b, 0x78447c, 0x21676a, 0x736149,
            0x564638, 0xb22e42, 0x477544, 0x8c5f14, 0x2862a0, 0x8c4f8c, 0x2b7176, 0xfffefe,
        ],
    },
    Theme {
        name: Cow::Borrowed("high-contrast"),
        foreground: 0xffffff,
        background: 0x000000,
        bar: 0x151515,
        tab: 0x303030,
        accent: 0xffffff,
        accent_text: 0x000000,
        divider: 0xffffff,
        glow: None,
        muted: 0xd0d0d0,
        statuses: [0xd0d0d0, 0x6bddff, 0x67ff67, 0xffff42, 0xff7186],
        ansi: [
            0x000000, 0xff596f, 0x55e955, 0xffec40, 0x748fff, 0xec70ff, 0x41e9ff, 0xe2e2e2,
            0x999999, 0xff8a96, 0x8dff80, 0xffff86, 0xb1c0ff, 0xf7b4ff, 0xa0ffff, 0xffffff,
        ],
    },
];

impl Theme {
    pub fn divider_at(&self, index: u16, length: u16) -> Rgb {
        let Some(glow) = self.glow else {
            return self.divider;
        };
        let span = u32::from(length.saturating_sub(1).max(1));
        let progress = u32::from(index);
        let mut color = 0;
        for shift in [16, 8, 0] {
            let start = (self.divider >> shift) & 255;
            let end = (glow >> shift) & 255;
            color |= ((start * (span - progress) + end * progress) / span) << shift;
        }
        color
    }

    pub fn status(&self, state: State) -> Rgb {
        self.statuses[match state {
            State::Idle => 0,
            State::Working => 1,
            State::Done => 2,
            State::Blocked => 3,
            State::Error => 4,
        }]
    }
}

pub struct Catalog {
    pub themes: Vec<Theme>,
    pub warnings: Vec<String>,
}

impl Catalog {
    pub fn discover() -> Self {
        let mut catalog = Self {
            themes: BUILT_INS.to_vec(),
            warnings: Vec::new(),
        };
        if let Some(dir) = config_dir() {
            catalog.read_directory(&dir.with_file_name("dmux").join("themes"));
            catalog.read_directory(&dir.join("themes"));
        }
        catalog
    }

    fn read_directory(&mut self, directory: &Path) {
        let entries = match fs::read_dir(directory) {
            Ok(entries) => entries,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return,
            Err(error) => {
                self.warnings.push(format!("{directory:?}: {error}"));
                return;
            }
        };
        let mut paths = Vec::new();
        for entry in entries {
            match entry {
                Ok(entry) if entry.path().extension().is_some_and(|ext| ext == "toml") => {
                    paths.push(entry.path())
                }
                Ok(_) => {}
                Err(error) => self.warnings.push(format!("{directory:?}: {error}")),
            }
        }
        paths.sort();
        for path in paths {
            if path.is_dir() {
                continue;
            }
            match read_theme(&path) {
                Ok(theme) => match self.find(&theme.name) {
                    Some(index) => self.themes[index] = theme,
                    None => self.themes.push(theme),
                },
                Err(error) => self.warnings.push(format!("{path:?}: {error}")),
            }
        }
    }

    pub fn find(&self, name: &str) -> Option<usize> {
        self.themes.iter().position(|theme| theme.name == name)
    }

    pub fn named(&self, name: &str) -> io::Result<usize> {
        self.find(name).ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("unknown theme {name:?} (see --list-themes)"),
            )
        })
    }

    pub fn preferred(&self) -> usize {
        let Some(path) = config_file("theme") else {
            return 0;
        };
        match fs::read_to_string(&path) {
            Ok(name) => {
                if let Some(index) = self.find(name.trim()) {
                    return index;
                }
                eprintln!(
                    "supermux: saved theme {:?} is unavailable. Using lagoon.",
                    name.trim()
                );
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => {
                eprintln!("supermux: cannot read saved theme at {path:?}: {error}. Using lagoon.")
            }
        }
        0
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ThemeFile {
    extends: Option<String>,
    foreground: Option<Color>,
    background: Option<Color>,
    bar: Option<Color>,
    tab: Option<Color>,
    accent: Option<Color>,
    accent_text: Option<Color>,
    divider: Option<Color>,
    glow: Option<String>,
    muted: Option<Color>,
    ansi: Option<[Color; 16]>,
    status: Option<StatusColors>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct StatusColors {
    idle: Option<Color>,
    working: Option<Color>,
    done: Option<Color>,
    blocked: Option<Color>,
    error: Option<Color>,
}

#[derive(Deserialize)]
#[serde(try_from = "String")]
pub(crate) struct Color(pub Rgb);

impl TryFrom<String> for Color {
    type Error = &'static str;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        if let Some(hex) = value.strip_prefix('#')
            && hex.len() == 6
            && hex.bytes().all(|byte| byte.is_ascii_hexdigit())
        {
            return u32::from_str_radix(hex, 16)
                .map(Self)
                .map_err(|_| "expected a color in #RRGGBB format");
        }
        Err("expected a color in #RRGGBB format")
    }
}

fn read_theme(path: &Path) -> io::Result<Theme> {
    let id = path.file_stem().and_then(|stem| stem.to_str()).filter(|stem| {
        !stem.is_empty() && stem.bytes().all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || matches!(byte, b'-' | b'_'))
    }).ok_or_else(|| invalid("theme filenames may only use lowercase ASCII letters, digits, hyphens, and underscores"))?;
    if BUILT_INS.iter().any(|theme| theme.name == id) {
        return Err(invalid("theme ID is reserved by a built-in theme"));
    }
    if !path.is_file() {
        return Err(invalid("expected a theme file"));
    }

    let contents = fs::read_to_string(path)?;
    let file: ThemeFile = toml::from_str(&contents).map_err(|error| invalid(error.to_string()))?;
    let base = match file.extends.as_deref() {
        Some(name) => BUILT_INS
            .iter()
            .find(|theme| theme.name == name)
            .ok_or_else(|| invalid(format!("extends must name a built-in theme, got {name:?}")))?,
        None => &BUILT_INS[0],
    };

    let glow = match file.glow {
        None => base.glow,
        Some(value) if value == "none" => None,
        Some(value) => Some(
            Color::try_from(value)
                .map_err(|_| invalid("glow must be a color in #RRGGBB format or \"none\""))?
                .0,
        ),
    };
    let mut statuses = base.statuses;
    if let Some(status) = file.status {
        for (slot, color) in statuses.iter_mut().zip([
            status.idle,
            status.working,
            status.done,
            status.blocked,
            status.error,
        ]) {
            if let Some(color) = color {
                *slot = color.0;
            }
        }
    }

    Ok(Theme {
        name: Cow::Owned(id.to_owned()),
        foreground: file.foreground.map_or(base.foreground, |color| color.0),
        background: file.background.map_or(base.background, |color| color.0),
        bar: file.bar.map_or(base.bar, |color| color.0),
        tab: file.tab.map_or(base.tab, |color| color.0),
        accent: file.accent.map_or(base.accent, |color| color.0),
        accent_text: file.accent_text.map_or(base.accent_text, |color| color.0),
        divider: file.divider.map_or(base.divider, |color| color.0),
        glow,
        muted: file.muted.map_or(base.muted, |color| color.0),
        statuses,
        ansi: file
            .ansi
            .map_or(base.ansi, |ansi| ansi.map(|color| color.0)),
    })
}

fn invalid(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message.into())
}

pub fn save(theme: &Theme) -> io::Result<()> {
    let directory =
        config_dir().ok_or_else(|| io::Error::other("No configuration directory is available"))?;
    fs::create_dir_all(&directory)?;
    let mut file = tempfile::NamedTempFile::new_in(&directory)?;
    writeln!(file, "{}", theme.name)?;
    file.persist(directory.join("theme"))
        .map_err(io::Error::from)?;
    Ok(())
}

pub(crate) fn config_file(name: &str) -> Option<PathBuf> {
    let dir = config_dir()?;
    let preferred = dir.join(name);
    if matches!(preferred.try_exists(), Ok(false)) {
        let legacy = dir.with_file_name("dmux").join(name);
        if legacy.is_file() {
            return Some(legacy);
        }
    }
    Some(preferred)
}

fn config_dir() -> Option<PathBuf> {
    env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .or_else(|| {
            env::var_os("HOME")
                .map(PathBuf::from)
                .filter(|path| path.is_absolute())
                .map(|path| path.join(".config"))
        })
        .map(|path| path.join("supermux"))
}

pub fn rgb(output: &mut impl Write, base: u8, value: Rgb) -> io::Result<()> {
    write!(output, ";{base};")?;
    rgb_parameters(output, value)
}

pub(crate) fn rgb_parameters(output: &mut impl Write, value: Rgb) -> io::Result<()> {
    write!(
        output,
        "2;{};{};{}",
        value >> 16,
        (value >> 8) & 255,
        value & 255
    )
}

pub fn style(output: &mut impl Write, fg: Rgb, bg: Rgb, bold: bool) -> io::Result<()> {
    output.write_all(if bold { b"\x1b[0;1" } else { b"\x1b[0" })?;
    rgb(output, 38, fg)?;
    rgb(output, 48, bg)?;
    output.write_all(b"m")
}
