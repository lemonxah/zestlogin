use crate::connected::{self, Connected};
use crate::keyboards::{self, Layout};
use nix::unistd::getuid;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use zestlogin::arrangement::{Arrangement, by_name};
use zestlogin::config::{self, Config};
use zestlogin::look::{self, is_a_monitor};
use zestlogin::users::{self, User};
use zestlogin::{configure, shell};

const FONTS: &str = "/usr/";

pub struct Facts {
    pub folder: PathBuf,
    pub config: String,
    pub arrangement: Arrangement,
    pub connected: Vec<Connected>,
    pub layouts: Vec<Layout>,
    pub fonts: Vec<String>,
    pub users: Vec<User>,
    pub owner: u32,
    pub session: Option<String>,
    pub films: bool,
}

fn fonts() -> Vec<String> {
    let output = Command::new("fc-list")
        .args(["--format", "%{file}\t%{family[0]}\n"])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output();
    let output = output.map(|output| output.stdout).unwrap_or_default();
    let names: BTreeSet<String> = String::from_utf8_lossy(&output)
        .lines()
        .filter_map(|line| line.split_once('\t'))
        .filter(|(file, name)| file.starts_with(FONTS) && !name.is_empty())
        .map(|(_, name)| name.to_owned())
        .collect();
    names.into_iter().collect()
}

impl Facts {
    pub fn collect(folder: PathBuf) -> Result<Self, String> {
        let monitors = shell::monitors_file(Path::new(shell::STATE));
        Ok(Self {
            folder,
            config: configure::read(Path::new(config::FILE))?,
            arrangement: Arrangement::load(&monitors),
            connected: connected::list(),
            layouts: keyboards::list(),
            fonts: fonts(),
            users: users::list(&[]),
            owner: getuid().as_raw(),
            session: std::env::var("XDG_CURRENT_DESKTOP").ok(),
            films: ["/usr/bin/ffmpeg", "/usr/bin/bwrap"]
                .iter()
                .all(|program| Path::new(program).exists()),
        })
    }

    pub fn known(&self, config: &Config) -> Vec<String> {
        let mut names: Vec<String> = self
            .connected
            .iter()
            .map(|monitor| monitor.name.clone())
            .chain(config.monitors.keys().cloned())
            .chain(look::published(&self.folder))
            .filter(|name| is_a_monitor(name))
            .collect();
        names.sort_by(|one, other| by_name(one, other));
        names.dedup();
        names
    }

    pub fn title(&self, name: &str) -> String {
        let connected = self.connected.iter().find(|monitor| monitor.name == name);
        match connected {
            Some(Connected {
                title: Some(title), ..
            }) => format!("{name}, {title}"),
            Some(_) => name.to_owned(),
            None => format!("{name}, not connected"),
        }
    }
}

pub fn common_theme(config: &Config) -> Option<String> {
    std::fs::read_to_string(config.theme.as_ref()?).ok()
}
