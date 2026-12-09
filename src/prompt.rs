use std::{
    io::{self, Write},
    process::Command,
};
use tempfile::NamedTempFile;

pub struct BashPrompt(NamedTempFile);

impl BashPrompt {
    pub fn new() -> io::Result<Self> {
        let mut file = NamedTempFile::new()?;
        file.write_all(include_bytes!("prompt.bash"))?;
        Ok(Self(file))
    }

    pub fn command(&self) -> Command {
        let mut command = Command::new("bash");
        command.arg("--rcfile").arg(self.0.path()).arg("-i");
        command
    }
}
