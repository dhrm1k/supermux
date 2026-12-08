use crate::activity::State;
use std::{
    env, fs,
    io::{self, Write},
    path::PathBuf,
};

pub type Rgb = u32;

pub struct Theme {
    pub name: &'static str,
    pub foreground: Rgb,
    pub background: Rgb,
    pub bar: Rgb,
    pub tab: Rgb,
    pub accent: Rgb,
    pub accent_text: Rgb,
    pub divider: Rgb,
    pub muted: Rgb,
    pub statuses: [Rgb; 5],
    pub ansi: [Rgb; 16],
}

pub const THEMES: &[Theme] = &[
    Theme {
        name: "lagoon",
        foreground: 0xd5e7ef,
        background: 0x101b24,
        bar: 0x192a36,
        tab: 0x254153,
        accent: 0x62daca,
        accent_text: 0x082e31,
        divider: 0x457b89,
        muted: 0x9bafbc,
        statuses: [0x9bafbc, 0x8cc9ff, 0x9ddf92, 0xffd084, 0xffa0b0],
        ansi: [
            0x213542, 0xf08497, 0x8fd397, 0xe5c279, 0x84b7ec, 0xbe9cec, 0x69d5c7, 0xc6dce6,
            0x657d89, 0xffa2af, 0xb8ef9e, 0xffdc90, 0xa8d0ff, 0xdcb5ff, 0x98f3e1, 0xeffaff,
        ],
    },
    Theme {
        name: "ember",
        foreground: 0xf1ddce,
        background: 0x23191a,
        bar: 0x352424,
        tab: 0x52322d,
        accent: 0xfaa975,
        accent_text: 0x361c18,
        divider: 0x945d4b,
        muted: 0xc5a89b,
        statuses: [0xc5a89b, 0xa9c6f1, 0xc8dc96, 0xffd083, 0xffa4a3],
        ansi: [
            0x3b2828, 0xf28785, 0xb9c786, 0xecb870, 0x9bb3db, 0xdb9cc1, 0x91c2bd, 0xead2bf,
            0x896c63, 0xffaaa4, 0xd5e39a, 0xffd48f, 0xbcd5ff, 0xf4b9de, 0xb8e0d7, 0xfff2e5,
        ],
    },
    Theme {
        name: "iris",
        foreground: 0xe7ddfa,
        background: 0x1b1728,
        bar: 0x2b223e,
        tab: 0x413358,
        accent: 0xc7a4f4,
        accent_text: 0x261837,
        divider: 0x7b649c,
        muted: 0xbcacd1,
        statuses: [0xbcacd1, 0xaec4ff, 0xa8e7b4, 0xffd594, 0xffa6c4],
        ansi: [
            0x342843, 0xe88daa, 0x99d3a6, 0xe4c087, 0xa4b8f0, 0xc695ec, 0x90c9d5, 0xd9ccee,
            0x817092, 0xffafc8, 0xb7efbf, 0xffdba0, 0xc3d1ff, 0xe2b1ff, 0xb0e9ec, 0xfaf3ff,
        ],
    },
    Theme {
        name: "paper",
        foreground: 0x252d36,
        background: 0xf8f2e8,
        bar: 0xebe1d2,
        tab: 0xe1d5c4,
        accent: 0x295e79,
        accent_text: 0xffffff,
        divider: 0x887a69,
        muted: 0x62594d,
        statuses: [0x62594d, 0x254d96, 0x2e6639, 0x795017, 0x9b2c4b],
        ansi: [
            0x302c28, 0x9b233c, 0x35663d, 0x795015, 0x2a5693, 0x744782, 0x22666c, 0x6a5d50,
            0x51473d, 0xb32e47, 0x3b753f, 0x895b16, 0x3466a8, 0x875193, 0x287880, 0xfdf7ed,
        ],
    },
];

impl Theme {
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

pub fn named(name: &str) -> io::Result<usize> {
    THEMES
        .iter()
        .position(|theme| theme.name == name)
        .ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("unknown theme {name:?} (see --list-themes)"),
            )
        })
}

pub fn load() -> io::Result<usize> {
    let Some(path) = path() else { return Ok(0) };
    match fs::read_to_string(path) {
        Ok(name) => named(name.trim()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(0),
        Err(error) => Err(error),
    }
}

pub fn save(index: usize) -> io::Result<()> {
    let path = path().ok_or_else(|| io::Error::other("No configuration directory is available"))?;
    fs::create_dir_all(path.parent().unwrap())?;
    let temporary = path.with_extension(format!("{}.tmp", std::process::id()));
    let mut file = fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(&temporary)?;
    let result =
        writeln!(file, "{}", THEMES[index].name).and_then(|()| fs::rename(&temporary, &path));
    if result.is_err() {
        let _ = fs::remove_file(temporary);
    }
    result
}

fn path() -> Option<PathBuf> {
    env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .or_else(|| {
            env::var_os("HOME")
                .map(PathBuf::from)
                .filter(|path| path.is_absolute())
                .map(|path| path.join(".config"))
        })
        .map(|path| path.join("dmux").join("theme"))
}

pub fn rgb(output: &mut impl Write, base: u8, value: Rgb) -> io::Result<()> {
    write!(
        output,
        ";{base};2;{};{};{}",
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
