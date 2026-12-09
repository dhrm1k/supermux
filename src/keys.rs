#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Normal,
    Locked,
    Pane,
    Tab,
    RenameTab,
    Prefix,
    Theme,
}

impl Mode {
    pub fn label(self) -> &'static str {
        match self {
            Self::Normal => "Normal",
            Self::Locked => "Locked",
            Self::Pane => "Pane",
            Self::Tab => "Tab",
            Self::RenameTab => "Rename",
            Self::Prefix => "Ctrl-B",
            Self::Theme => "Theme",
        }
    }

    pub fn shortcuts(self) -> &'static [(&'static str, &'static str)] {
        match self {
            Self::Normal => &[
                ("Ctrl-p", "Panes"),
                ("Ctrl-t", "Tabs"),
                ("Ctrl-g", "Lock"),
                ("Alt-n", "Split"),
                ("Ctrl-o", "Theme"),
            ],
            Self::Theme => &[("Up/Down", "Preview"), ("Enter", "Save"), ("Esc", "Cancel")],
            Self::Locked => &[("Ctrl-g", "Unlock")],
            Self::Pane => &[
                ("n", "Split"),
                ("r/d", "Right/down"),
                ("hjkl", "Focus"),
                ("p", "Cycle"),
                ("PgUp/Dn", "Scroll"),
                ("f", "Zoom"),
                ("x", "Close"),
                ("Esc", "Done"),
            ],
            Self::Tab => &[
                ("n", "New"),
                ("h/l", "Switch"),
                ("1-9", "Jump"),
                ("r", "Rename"),
                ("x", "Close"),
                ("Esc", "Done"),
            ],
            Self::RenameTab => &[("Enter", "Save"), ("Esc", "Cancel")],
            Self::Prefix => &[
                ("c", "Tab"),
                ("n/p", "Switch"),
                ("%", "Right"),
                ("\"", "Down"),
                ("o", "Focus"),
                ("x", "Close"),
                ("a", "Activity"),
            ],
        }
    }
}

#[derive(Clone, Copy)]
pub enum Direction {
    Left,
    Down,
    Up,
    Right,
}

impl Direction {
    pub fn parse(bytes: &[u8]) -> Option<Self> {
        match bytes {
            b"h" | b"\x1b[D" | b"\x1bOD" | b"\x1b[1;3D" => Some(Self::Left),
            b"j" | b"\x1b[B" | b"\x1bOB" | b"\x1b[1;3B" => Some(Self::Down),
            b"k" | b"\x1b[A" | b"\x1bOA" | b"\x1b[1;3A" => Some(Self::Up),
            b"l" | b"\x1b[C" | b"\x1bOC" | b"\x1b[1;3C" => Some(Self::Right),
            _ => None,
        }
    }

    pub fn previous(self) -> bool {
        matches!(self, Self::Left | Self::Up)
    }
}
