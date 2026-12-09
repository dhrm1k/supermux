use crate::theme::{self, Color};
use serde::Deserialize;
use std::{
    fs,
    io::{self, Write},
    process::Command,
};
use tempfile::NamedTempFile;

pub struct BashPrompt(NamedTempFile);

impl BashPrompt {
    pub fn new() -> io::Result<Self> {
        let mut file = NamedTempFile::new()?;
        PromptConfig::load().write_settings(&mut file)?;
        file.write_all(include_bytes!("prompt.bash"))?;
        Ok(Self(file))
    }

    pub fn command(&self) -> Command {
        let mut command = Command::new("bash");
        command.arg("--rcfile").arg(self.0.path()).arg("-i");
        command
    }
}

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct PromptConfig {
    show_context: Option<bool>,
    colors: PromptColors,
}

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct PromptColors {
    context: Option<Color>,
    directory: Option<Color>,
    git_clean: Option<Color>,
    git_dirty: Option<Color>,
    git_conflict: Option<Color>,
    failure: Option<Color>,
    text: Option<Color>,
}

impl PromptConfig {
    fn load() -> Self {
        let Some(path) = theme::config_dir().map(|dir| dir.join("prompt.toml")) else {
            return Self::default();
        };
        match fs::read_to_string(&path) {
            Ok(contents) => match toml::from_str(&contents) {
                Ok(config) => return config,
                Err(error) => crate::report_warning(&format!("{path:?}: {error}")),
            },
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => crate::report_warning(&format!("{path:?}: {error}")),
        }
        Self::default()
    }

    fn write_settings(self, file: &mut impl Write) -> io::Result<()> {
        let colors = self.colors;
        // Only numeric, validated settings are written into the generated Bash file.
        writeln!(
            file,
            "__dmux_show_context={}",
            u8::from(self.show_context.unwrap_or(true))
        )?;
        for (segment, custom, ansi) in [
            ("context", colors.context, 8),
            ("directory", colors.directory, 12),
            ("git_clean", colors.git_clean, 10),
            ("git_dirty", colors.git_dirty, 11),
            ("git_conflict", colors.git_conflict, 9),
            ("failure", colors.failure, 9),
        ] {
            write!(file, "__dmux_color_{segment}='")?;
            match custom {
                Some(color) => theme::rgb_parameters(file, color.0)?,
                None => write!(file, "5;{ansi}")?,
            }
            writeln!(file, "'")?;
        }
        write!(file, "__dmux_color_text='")?;
        if let Some(color) = colors.text {
            theme::rgb_parameters(file, color.0)?;
        }
        writeln!(file, "'")
    }
}
