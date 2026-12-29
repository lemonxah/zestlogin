use crate::shell::search_path;
use std::io::Write;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};

const PROGRAMS: [&str; 2] = ["espeak-ng", "spd-say"];

pub struct Speaker {
    program: PathBuf,
    language: String,
    speaking: Option<Child>,
}

impl Speaker {
    pub fn find(language: &str) -> Option<Self> {
        let program = PROGRAMS.iter().find_map(|name| {
            search_path()
                .into_iter()
                .map(|folder| folder.join(name))
                .find(|program| program.is_file())
        })?;
        Some(Self {
            program,
            language: language.to_owned(),
            speaking: None,
        })
    }

    pub fn be_quiet(&mut self) {
        if let Some(mut speaking) = self.speaking.take() {
            let _ = speaking.kill();
            let _ = speaking.wait();
        }
    }

    pub fn say(&mut self, text: &str) {
        self.be_quiet();
        let mut command = Command::new(&self.program);
        if self.program.ends_with(PROGRAMS[0]) {
            command.args(["-v", &self.language, "--stdin"]);
        } else {
            command.args(["--wait", "--pipe-mode", "--language", &self.language]);
        }
        let started = command
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();
        match started {
            Ok(mut child) => {
                if let Some(mut input) = child.stdin.take() {
                    let _ = writeln!(input, "{text}");
                }
                self.speaking = Some(child);
            }
            Err(error) => eprintln!("zestlogin: {}: {error}", self.program.display()),
        }
    }
}

impl Drop for Speaker {
    fn drop(&mut self) {
        self.be_quiet();
    }
}
