use crate::design::{Design, Panels};
use crate::layout::Fit;
use crate::look::Shape;
use crate::power::Power;
use serde::Deserialize;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use zestwall_engine::Settings as Effects;

pub const FILE: &str = "/etc/zestlogin/config.toml";
const USUAL_BACKGROUND: &str = "/usr/share/backgrounds/zest/lime-peel.jpg";

#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(try_from = "String")]
pub struct Mode {
    pub width: u16,
    pub height: u16,
    pub rate: Option<f64>,
}

impl TryFrom<String> for Mode {
    type Error = String;

    fn try_from(text: String) -> Result<Self, String> {
        let read = || {
            let (size, rate) = match text.split_once('@') {
                Some((size, rate)) => (size, Some(rate.parse().ok()?)),
                None => (text.as_str(), None),
            };
            let (width, height) = size.split_once('x')?;
            Some(Self {
                width: width.parse().ok()?,
                height: height.parse().ok()?,
                rate,
            })
        };
        read().ok_or_else(|| format!("{text} is not a mode such as 1920x1080 or 2560x1440@120"))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(try_from = "u16")]
pub enum Rotation {
    #[default]
    None,
    Quarter,
    Half,
    ThreeQuarters,
}

impl TryFrom<u16> for Rotation {
    type Error = String;

    fn try_from(degrees: u16) -> Result<Self, String> {
        match degrees {
            0 => Ok(Self::None),
            90 => Ok(Self::Quarter),
            180 => Ok(Self::Half),
            270 => Ok(Self::ThreeQuarters),
            _ => Err(format!(
                "the rotation {degrees} is not 0, 90, 180 or 270 degrees"
            )),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(try_from = "f64")]
pub struct Scale(pub f64);

impl Mode {
    pub fn text(&self) -> String {
        let Self { width, height, .. } = self;
        match self.rate {
            Some(rate) => format!("{width}x{height}@{rate}"),
            None => format!("{width}x{height}"),
        }
    }
}

impl Rotation {
    pub const ALL: [Self; 4] = [Self::None, Self::Quarter, Self::Half, Self::ThreeQuarters];

    pub fn degrees(self) -> u16 {
        match self {
            Self::None => 0,
            Self::Quarter => 90,
            Self::Half => 180,
            Self::ThreeQuarters => 270,
        }
    }
}

impl Default for Scale {
    fn default() -> Self {
        Self(1.0)
    }
}

impl TryFrom<f64> for Scale {
    type Error = String;

    fn try_from(scale: f64) -> Result<Self, String> {
        if (0.5..=4.0).contains(&scale) {
            Ok(Self(scale))
        } else {
            Err(format!("the scale {scale} is not between 0.5 and 4"))
        }
    }
}

#[derive(Debug, Clone, PartialEq, Default, Deserialize)]
#[serde(default, deny_unknown_fields, rename_all = "kebab-case")]
pub struct Picture {
    pub background: Option<PathBuf>,
    pub mode: Option<Mode>,
    pub scale: Scale,
    pub rotation: Rotation,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize)]
#[serde(default, deny_unknown_fields, rename_all = "kebab-case")]
pub struct Keyboard {
    pub layout: String,
    pub variant: String,
    pub model: String,
    pub options: Option<String>,
    pub num_lock: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize)]
#[serde(default, deny_unknown_fields, rename_all = "kebab-case")]
pub struct Autologin {
    pub user: String,
    pub session: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ScreenKeyboard {
    #[default]
    Auto,
    Always,
    Never,
}

impl ScreenKeyboard {
    pub const ALL: [Self; 3] = [Self::Auto, Self::Always, Self::Never];

    pub fn name(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Always => "always",
            Self::Never => "never",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields, rename_all = "kebab-case")]
pub struct Config {
    pub monitor: Option<String>,
    pub monitors: BTreeMap<String, Picture>,
    pub keyboard: Keyboard,
    pub layout: String,
    pub panels: Panels,
    pub background: Option<PathBuf>,
    pub background_fit: Fit,
    pub effects: Effects,
    pub theme: Option<PathBuf>,
    pub font: Option<String>,
    pub clock: String,
    pub date: String,
    pub language: String,
    pub hidden_users: Vec<String>,
    pub other_users: bool,
    pub autologin: Autologin,
    pub fingerprint: bool,
    pub power_buttons: Vec<Power>,
    pub lock_power_buttons: Vec<Power>,
    pub screen_off_after: u32,
    pub screen_keyboard: ScreenKeyboard,
    pub speech: bool,
    pub session_folders: Vec<PathBuf>,
    pub x11_session_folders: Vec<PathBuf>,
    pub console_session_folders: Vec<PathBuf>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            monitor: None,
            monitors: BTreeMap::new(),
            keyboard: Keyboard::default(),
            layout: Design::default().name().into(),
            panels: Panels::default(),
            background: None,
            background_fit: Fit::Auto,
            effects: Effects::default(),
            theme: None,
            font: None,
            clock: "%H:%M".into(),
            date: "%A, %-d %B".into(),
            language: String::new(),
            hidden_users: Vec::new(),
            other_users: true,
            autologin: Autologin::default(),
            fingerprint: true,
            power_buttons: Power::ALL.into(),
            lock_power_buttons: Power::ALL.into(),
            screen_off_after: 300,
            screen_keyboard: ScreenKeyboard::Auto,
            speech: false,
            session_folders: vec![
                "/usr/local/share/wayland-sessions".into(),
                "/usr/share/wayland-sessions".into(),
            ],
            x11_session_folders: vec![
                "/usr/local/share/xsessions".into(),
                "/usr/share/xsessions".into(),
            ],
            console_session_folders: vec![
                "/etc/zestlogin/console-sessions".into(),
                "/usr/share/zestlogin/console-sessions".into(),
            ],
        }
    }
}

pub fn is_a_time_format(format: &str) -> bool {
    chrono::format::StrftimeItems::new(format).all(|item| item != chrono::format::Item::Error)
}

impl Config {
    pub fn parse(text: &str) -> Result<Self, String> {
        let mut config: Self = toml::from_str(text).map_err(|error| error.to_string())?;
        config.effects = config.effects.checked();
        let usual = Self::default();
        for (name, format, usual) in [
            ("clock", &mut config.clock, usual.clock),
            ("date", &mut config.date, usual.date),
        ] {
            if !is_a_time_format(format) {
                eprintln!("zestlogin: {name} is not a time format: {format}");
                *format = usual;
            }
        }
        Ok(config)
    }

    pub fn common_background(&self) -> Option<PathBuf> {
        self.background_or(Path::new(USUAL_BACKGROUND))
    }

    fn background_or(&self, usual: &Path) -> Option<PathBuf> {
        match &self.background {
            Some(none) if none.as_os_str().is_empty() => None,
            Some(own) => Some(own.clone()),
            None => usual.is_file().then(|| usual.to_owned()),
        }
    }

    pub fn shape(&self) -> Shape {
        Shape::read(&self.layout)
            .inspect_err(|error| eprintln!("zestlogin: layout: {error}"))
            .unwrap_or_default()
    }

    pub fn load(file: &Path) -> Self {
        match std::fs::read_to_string(file) {
            Ok(text) => Self::parse(&text).unwrap_or_else(|error| {
                eprintln!("zestlogin: {}: {error}", file.display());
                Self::default()
            }),
            Err(error) => {
                if error.kind() != std::io::ErrorKind::NotFound {
                    eprintln!("zestlogin: {}: {error}", file.display());
                }
                Self::default()
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_missing_or_wrong_file_gives_the_defaults() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("config.toml");
        assert_eq!(Config::load(&file), Config::default());
        std::fs::write(&file, "clokc = \"%H\"\n").unwrap();
        assert_eq!(Config::load(&file), Config::default());
    }

    #[test]
    fn the_usual_background_is_used_until_one_is_chosen() {
        let folder = tempfile::tempdir().unwrap();
        let usual = folder.path().join("usual.jpg");
        let with = |text: &str| Config::parse(text).unwrap().background_or(&usual);
        assert_eq!(with(""), None);
        std::fs::write(&usual, "").unwrap();
        assert_eq!(with(""), Some(usual.clone()));
        assert_eq!(with("background = \"\""), None);
        assert_eq!(with("background = \"/a.png\""), Some("/a.png".into()));
    }

    #[test]
    fn values_are_read() {
        let config = Config::parse("monitor = \"DP-3\"\nhidden-users = [\"guest\"]\n").unwrap();
        assert_eq!(config.monitor.as_deref(), Some("DP-3"));
        assert_eq!(config.hidden_users, ["guest"]);
        assert_eq!(config.clock, "%H:%M");
    }

    #[test]
    fn monitors_and_the_keyboard_are_read() {
        let config = Config::parse(
            "background = \"/wide.mp4\"
background-fit = \"spread\"
[monitors.DP-3]
background = \"/one.png\"
mode = \"2560x1440@119.998\"
scale = 2
[monitors.\"HDMI-A-1\"]
mode = \"1920x1080\"
rotation = 90
[keyboard]
layout = \"de\"
",
        )
        .unwrap();
        let first = &config.monitors["DP-3"];
        assert_eq!(config.background.as_deref(), Some(Path::new("/wide.mp4")));
        assert_eq!(config.background_fit, Fit::Spread);
        assert_eq!(first.background.as_deref(), Some(Path::new("/one.png")));
        assert_eq!(first.scale, Scale(2.0));
        assert_eq!(first.rotation, Rotation::None);
        let mode = |width, height, rate| Mode {
            width,
            height,
            rate,
        };
        assert_eq!(first.mode, Some(mode(2560, 1440, Some(119.998))));
        let second = &config.monitors["HDMI-A-1"];
        assert_eq!(second.scale, Scale(1.0));
        assert_eq!(second.rotation, Rotation::Quarter);
        assert_eq!(second.mode, Some(mode(1920, 1080, None)));
        assert_eq!(config.keyboard.layout, "de");
    }

    #[test]
    fn effects_are_read_and_brought_into_range() {
        let config = Config::parse(
            "[effects]\nripples = true\ngas = true\nfalling = \"leaves\"\namount = 99\n",
        )
        .unwrap();
        assert!(config.effects.ripples && config.effects.gas && !config.effects.particles);
        assert_eq!(config.effects.falling.name(), "leaves");
        assert_eq!((config.effects.amount, config.effects.wind), (4.0, 1.0));
        let error = Config::parse("[effects]\nfalling = \"frogs\"\n").unwrap_err();
        assert!(error.contains("frogs"), "{error}");
    }

    #[test]
    fn the_ways_to_log_in_are_read() {
        let config = Config::parse(
            "power-buttons = [\"suspend\"]
lock-power-buttons = []
screen-off-after = 0
screen-keyboard = \"always\"
other-users = false
[autologin]
user = \"sam\"
[keyboard]
num-lock = true
",
        )
        .unwrap();
        assert_eq!(config.power_buttons, [Power::Suspend]);
        assert!(config.lock_power_buttons.is_empty() && !config.other_users);
        assert_eq!(config.screen_off_after, 0);
        assert_eq!(config.screen_keyboard, ScreenKeyboard::Always);
        assert_eq!(config.autologin.user, "sam");
        assert_eq!(config.keyboard.num_lock, Some(true));
        let error = Config::parse("power-buttons = [\"explode\"]\n").unwrap_err();
        assert!(error.contains("explode"), "{error}");
    }

    #[test]
    fn mistakes_in_monitors_are_named() {
        for (value, part) in [
            ("mode = \"big\"", "big"),
            ("mode = \"1920x1080@fast\"", "1920x1080@fast"),
            ("scale = 0", "scale"),
            ("rotation = 45", "45"),
            ("background-fit = \"tile\"", "background-fit"),
        ] {
            let error = Config::parse(&format!("[monitors.DP-3]\n{value}\n")).unwrap_err();
            assert!(error.contains(part), "{value}: {error}");
        }
    }

    #[test]
    fn a_wrong_time_format_does_not_reach_the_clock() {
        let config = Config::parse("clock = \"%Q!\"\ndate = \"%d\"\n").unwrap();
        assert_eq!(config.clock, "%H:%M");
        assert_eq!(config.date, "%d");
    }

    #[test]
    fn the_example_holds_the_defaults() {
        let text = include_str!("../data/config.toml");
        assert_eq!(Config::parse(text).unwrap(), Config::default());
    }
}
