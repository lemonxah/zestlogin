use crate::connected::Connected;
use crate::facts::{Facts, common_theme};
use crate::keyboards;
use chrono::{DateTime, Local};
use serde_json::{Value as Json, json};
use std::collections::BTreeMap;
use std::path::PathBuf;
use zestlogin::config::{self, Config, Picture, Rotation, ScreenKeyboard};
use zestlogin::layout::Fit;
use zestlogin::look;
use zestlogin::palette::Palette;
use zestlogin::power::Power;
use zestlogin::words::LANGUAGES;
use zestwall_engine::Falling;

const SCALES: [f64; 9] = [0.75, 1.0, 1.25, 1.5, 1.75, 2.0, 2.5, 3.0, 4.0];
const CLOCKS: [&str; 4] = ["%H:%M", "%H:%M:%S", "%-I:%M %p", "%-I:%M:%S %p"];
const DATES: [&str; 6] = [
    "%A, %-d %B",
    "%A, %B %-d",
    "%a, %-d %b %Y",
    "%-d %B %Y",
    "%d/%m/%Y",
    "%Y-%m-%d",
];
const RESTS: [(u32, &str); 7] = [
    (60, "After 1 minute"),
    (120, "After 2 minutes"),
    (300, "After 5 minutes"),
    (600, "After 10 minutes"),
    (900, "After 15 minutes"),
    (1800, "After 30 minutes"),
    (0, "Never"),
];
const NAMES: [(&str, &str); 17] = [
    ("af", "Afrikaans"),
    ("cs", "Čeština"),
    ("da", "Dansk"),
    ("de", "Deutsch"),
    ("en", "English"),
    ("es", "Español"),
    ("fr", "Français"),
    ("it", "Italiano"),
    ("ja", "日本語"),
    ("nl", "Nederlands"),
    ("pl", "Polski"),
    ("pt", "Português"),
    ("ru", "Русский"),
    ("sv", "Svenska"),
    ("tr", "Türkçe"),
    ("uk", "Українська"),
    ("zh", "中文"),
];
const PICTURES: [&str; 4] = ["jpg", "jpeg", "png", "webp"];
const FILMS: [&str; 9] = [
    "gif", "mp4", "m4v", "mov", "mkv", "webm", "avi", "ts", "ogv",
];
pub const COLOURS: [(&str, &str); 10] = [
    ("background", "Background"),
    ("surface", "Panel"),
    ("surface-raised", "Fields and buttons"),
    ("text", "Text"),
    ("text-muted", "Secondary text"),
    ("accent", "Accent"),
    ("accent-text", "Text on the accent colour"),
    ("border", "Borders"),
    ("warning", "Warnings"),
    ("danger", "Errors"),
];

fn choice(value: impl Into<String>, label: impl Into<String>) -> Json {
    json!({"value": value.into(), "label": label.into()})
}

fn with_current(mut options: Vec<Json>, current: Option<&str>) -> Vec<Json> {
    if let Some(current) = current
        && !options.iter().any(|option| option["value"] == current)
    {
        options.insert(0, choice(current, current));
    }
    options
}

fn times(formats: &[&str], current: &str, now: &DateTime<Local>) -> Vec<Json> {
    let label = |format: &str| {
        if config::is_a_time_format(format) {
            now.format(format).to_string()
        } else {
            format.to_owned()
        }
    };
    let mut options: Vec<Json> = formats
        .iter()
        .map(|format| choice(*format, label(format)))
        .collect();
    if !formats.contains(&current) {
        options.push(choice(current, label(current)));
    }
    options
}

fn size(picture: &Picture, monitor: &Connected) -> (f64, f64) {
    let (width, height) = picture
        .mode
        .map(|mode| (mode.width, mode.height))
        .or_else(|| {
            let mode = monitor.modes.get(monitor.preferred)?;
            Some((mode.width, mode.height))
        })
        .unwrap_or((1920, 1080));
    let (width, height) = match picture.rotation {
        Rotation::None | Rotation::Half => (width, height),
        Rotation::Quarter | Rotation::ThreeQuarters => (height, width),
    };
    let scale = picture.scale.0;
    (
        (f64::from(width) / scale).round(),
        (f64::from(height) / scale).round(),
    )
}

fn background(id: &str, label: &str, help: &str, still: Option<PathBuf>) -> Json {
    let endings: Vec<&str> = PICTURES.into_iter().chain(FILMS).collect();
    json!({
        "id": id, "label": label, "help": help, "type": "file",
        "value": still, "picture": still, "endings": endings,
    })
}

fn plain(number: f32) -> f64 {
    (f64::from(number) * 100.0).round() / 100.0
}

fn effects(facts: &Facts, config: &Config) -> Json {
    let usual = config.effects;
    let now = look::effects(&facts.folder).unwrap_or(usual);
    let falling: Vec<Json> = Falling::ALL
        .into_iter()
        .map(|falling| choice(falling.name(), falling.label()))
        .collect();
    json!([
        {"id": "own.effects.ripples", "label": "Waves", "type": "toggle",
         "help": "The pointer makes waves in the background.",
         "value": now.ripples, "usual": usual.ripples},
        {"id": "own.effects.gas", "label": "Gas", "type": "toggle",
         "help": "The pointer leaves gas in the colours below.",
         "value": now.gas, "usual": usual.gas},
        {"id": "own.effects.particles", "label": "Particles", "type": "toggle",
         "help": "The pointer leaves glowing particles in the colours below.",
         "value": now.particles, "usual": usual.particles},
        {"id": "own.effects.falling", "label": "Falling", "type": "choice",
         "help": "The pointer blows it away.",
         "value": now.falling.name(), "usual": usual.falling.name(), "options": falling},
        {"id": "own.effects.amount", "label": "Amount", "type": "number",
         "help": "How much falls, and how much gas and how many particles there are.",
         "value": plain(now.amount), "usual": plain(usual.amount),
         "min": 0.0, "max": 4.0, "step": 0.1},
        {"id": "own.effects.wind", "label": "Wind", "type": "number",
         "value": plain(now.wind), "usual": plain(usual.wind),
         "min": 0.0, "max": 3.0, "step": 0.1},
    ])
}

fn own_page(facts: &Facts, config: &Config) -> Json {
    let folder = &facts.folder;
    let mut backgrounds = vec![background(
        "own.background",
        "All monitors",
        "Shown on every monitor without a background of its own.",
        look::still(folder, None),
    )];
    let fit = look::fit(folder);
    backgrounds.push(json!({
        "id": "own.fit", "label": "With several monitors", "type": "choice",
        "value": fit.name(), "usual": Fit::default().name(),
        "options": [
            choice(Fit::Auto.name(), "Decide by the shape of the background"),
            choice(Fit::Spread.name(), "One background over all monitors"),
            choice(Fit::Repeat.name(), "The whole background on each monitor"),
        ],
    }));
    let monitors = facts.known(config);
    if monitors.len() > 1 {
        backgrounds.extend(monitors.iter().map(|name| {
            background(
                &format!("own.monitors.{name}"),
                &facts.title(name),
                "",
                look::still(folder, Some(name)),
            )
        }));
    }
    let portrait = look::portrait(folder);
    let theme = look::theme(folder);
    let texts = |theme: Option<&str>| -> BTreeMap<&str, String> {
        let palette = theme.and_then(|theme| Palette::parse(theme).ok());
        palette.unwrap_or_default().texts().into_iter().collect()
    };
    let common = common_theme(config);
    let usual = texts(common.as_deref());
    let now = texts(theme.as_deref().or(common.as_deref()));
    let file = theme.is_some().then(|| look::theme_file(folder));
    let mut colours = vec![json!({
        "id": "own.theme", "label": "Colour file", "type": "file",
        "help": "A TOML file with colours, such as a theme of zestfiles. It replaces the colours below.",
        "value": file, "endings": ["toml"],
    })];
    colours.extend(COLOURS.iter().map(|(name, label)| {
        json!({
            "id": format!("own.colours.{name}"), "label": label, "type": "colour",
            "value": now[name], "usual": usual[name],
        })
    }));
    let note = if facts.films {
        "Pictures, GIFs and videos."
    } else {
        "Pictures. GIFs and videos need ffmpeg and bubblewrap, which are not installed."
    };
    json!({
        "title": "Your look",
        "note": "How the login screen looks when your name is selected, and how your lock screen looks. Other users have their own.",
        "groups": [
            {"title": "Background", "note": note, "fields": backgrounds},
            {"title": "Effects", "fields": effects(facts, config)},
            {"title": "You", "fields": [
                {"id": "own.picture", "label": "Your picture", "type": "file",
                 "value": portrait, "picture": portrait, "endings": PICTURES},
                {"id": "preview", "label": "Preview", "type": "action", "button": "Open",
                 "help": "Shows the saved login screen in a window. The password is \"demo\"."},
            ]},
            {"title": "Colours", "fields": colours},
        ],
    })
}

fn monitor_group(name: &str, facts: &Facts, config: &Config) -> Json {
    let picture = config.monitors.get(name).cloned().unwrap_or_default();
    let connected = facts.connected.iter().find(|monitor| monitor.name == name);
    let mode = picture.mode.map(|mode| mode.text());
    let modes = connected.map_or(&[][..], |monitor| &monitor.modes);
    let modes = modes
        .iter()
        .map(|mode| {
            let size = format!("{} × {}", mode.width, mode.height);
            let label = match mode.rate {
                Some(rate) => format!("{size}, {rate} Hz"),
                None => size,
            };
            choice(mode.text(), label)
        })
        .collect();
    let scale = picture.scale.0;
    let mut scales = SCALES.to_vec();
    if !scales.contains(&scale) {
        scales.push(scale);
        scales.sort_by(f64::total_cmp);
    }
    let scales: Vec<Json> = scales
        .iter()
        .map(|scale| choice(scale.to_string(), format!("{} %", (scale * 100.0).round())))
        .collect();
    let turns: Vec<Json> = Rotation::ALL
        .iter()
        .map(|rotation| {
            let label = match rotation {
                Rotation::None => "Not turned",
                Rotation::Quarter => "90° clockwise",
                Rotation::Half => "Upside down",
                Rotation::ThreeQuarters => "270° clockwise",
            };
            choice(rotation.degrees().to_string(), label)
        })
        .collect();
    let id = |part: &str| format!("monitors.{name}.{part}");
    json!({
        "title": facts.title(name),
        "admin": true,
        "fields": [
            {"id": id("mode"), "label": "Resolution", "type": "choice", "value": mode,
             "unset": "Chosen by the monitor",
             "options": with_current(modes, mode.as_deref())},
            {"id": id("scale"), "label": "Scale", "type": "choice", "value": scale.to_string(),
             "usual": "1", "options": scales},
            {"id": id("rotation"), "label": "Rotation", "type": "choice",
             "value": picture.rotation.degrees().to_string(),
             "usual": "0", "options": turns},
        ],
    })
}

fn monitors_page(facts: &Facts, config: &Config) -> Json {
    let names: Vec<&str> = facts
        .connected
        .iter()
        .map(|monitor| monitor.name.as_str())
        .collect();
    let options: Vec<Json> = names
        .iter()
        .map(|name| choice(*name, facts.title(name)))
        .collect();
    let mut fields = Vec::new();
    if names.len() > 1 {
        let shapes: Vec<Json> = facts
            .connected
            .iter()
            .map(|monitor| {
                let picture = config.monitors.get(&monitor.name).cloned();
                let (width, height) = size(&picture.unwrap_or_default(), monitor);
                json!({
                    "name": monitor.name, "label": monitor.title,
                    "width": width, "height": height,
                })
            })
            .collect();
        fields.push(json!({
            "id": "arrangement", "label": "Arrangement", "type": "monitors",
            "help": "Where the monitors stand on your desk. F4 on the login screen changes the same arrangement.",
            "value": facts.arrangement.of(&names), "monitors": shapes,
        }));
    }
    fields.push(json!({
        "id": "monitor", "label": "Password field", "type": "choice",
        "help": "The monitor that asks for the password.",
        "value": config.monitor, "unset": "On the largest monitor",
        "options": with_current(options, config.monitor.as_deref()),
    }));
    let rest = config.screen_off_after.to_string();
    let rests = RESTS
        .iter()
        .map(|(seconds, label)| choice(seconds.to_string(), *label))
        .collect();
    fields.push(json!({
        "id": "screen-off-after", "label": "Turn off", "type": "choice",
        "help": "When nobody uses the login screen. A key, the pointer or a touch turns the monitors on.",
        "value": rest, "usual": Config::default().screen_off_after.to_string(),
        "options": with_current(rests, Some(&rest)),
    }));
    let mut groups = vec![json!({"title": "All monitors", "admin": true, "fields": fields})];
    let known = facts.known(config);
    groups.extend(known.iter().map(|name| monitor_group(name, facts, config)));
    json!({
        "title": "Monitors",
        "note": "For the login screen. The lock screen only uses the password field setting and the backgrounds. The monitors of your desktop stay as they are.",
        "groups": groups,
    })
}

fn input_page(facts: &Facts, config: &Config, now: &DateTime<Local>) -> Json {
    let keyboard = &config.keyboard;
    let layout = keyboards::join(&keyboard.layout, &keyboard.variant);
    let layout = (!layout.is_empty()).then_some(layout);
    let layouts = facts
        .layouts
        .iter()
        .map(|layout| choice(&layout.value, &layout.title))
        .collect();
    let fonts = facts.fonts.iter().map(|name| choice(name, name)).collect();
    let usual = Config::default();
    let num_lock = keyboard.num_lock.map(|on| if on { "on" } else { "off" });
    let boards = ScreenKeyboard::ALL.map(|when| {
        let label = match when {
            ScreenKeyboard::Auto => "Opens with the first touch",
            ScreenKeyboard::Always => "Open from the start",
            ScreenKeyboard::Never => "Never shown",
        };
        choice(when.name(), label)
    });
    let language = (!config.language.is_empty()).then(|| config.language.clone());
    let languages = NAMES
        .iter()
        .filter(|(name, _)| *name == "en" || LANGUAGES.iter().any(|(known, _)| known == name))
        .map(|(name, label)| choice(*name, *label))
        .collect();
    json!({
        "title": "Keyboard and time",
        "groups": [
            {"title": "Keyboard", "admin": true, "note": "The lock screen uses the layout and Num Lock of your desktop.", "fields": [
                {"id": "keyboard", "label": "Layout", "type": "choice", "value": layout,
                 "unset": "Layout of the system",
                 "options": with_current(layouts, layout.as_deref())},
                {"id": "num-lock", "label": "Num Lock", "type": "choice", "value": num_lock,
                 "unset": "Off at the start",
                 "options": [choice("on", "On"), choice("off", "Off")]},
                {"id": "screen-keyboard", "label": "On-screen keyboard", "type": "choice",
                 "help": "Its button is at the top of the panel, unless it is never shown.",
                 "value": config.screen_keyboard.name(), "usual": usual.screen_keyboard.name(),
                 "options": boards},
            ]},
            {"title": "Language, time and font", "admin": true, "fields": [
                {"id": "language", "label": "Language", "type": "choice", "value": language,
                 "unset": "Language of the system",
                 "options": with_current(languages, language.as_deref())},
                {"id": "clock", "label": "Time", "type": "choice", "value": config.clock,
                 "usual": usual.clock, "options": times(&CLOCKS, &config.clock, now)},
                {"id": "date", "label": "Date", "type": "choice", "value": config.date,
                 "usual": usual.date, "options": times(&DATES, &config.date, now)},
                {"id": "font", "label": "Font", "type": "choice", "value": config.font,
                 "unset": "Fira Sans",
                 "help": "Fonts that are installed for all users.",
                 "options": with_current(fonts, config.font.as_deref())},
            ]},
        ],
    })
}

fn users_page(facts: &Facts, config: &Config) -> Json {
    let names: Vec<&String> = facts.users.iter().map(|user| &user.name).collect();
    let mut shown = names.clone();
    shown.retain(|name| !config.hidden_users.contains(name));
    let options: Vec<Json> = facts
        .users
        .iter()
        .map(|user| {
            if user.title == user.name {
                choice(&user.name, &user.name)
            } else {
                choice(&user.name, format!("{} ({})", user.title, user.name))
            }
        })
        .collect();
    let automatic = Some(config.autologin.user.as_str()).filter(|name| !name.is_empty());
    let usual = Config::default();
    json!({
        "title": "Users",
        "groups": [{"title": "Users", "admin": true, "note": "The lock screen shows only you.", "fields": [
            {"id": "users", "label": "Shown on the login screen", "type": "several",
             "help": "A hidden user can still log in by typing the name.",
             "value": shown, "usual": names, "options": options},
            {"id": "other-users", "label": "Type a name", "type": "toggle",
             "help": "Shows a button on the login screen for users who are not in the list.",
             "value": config.other_users, "usual": usual.other_users},
        ]}, {"title": "Without a password", "admin": true, "fields": [
            {"id": "autologin", "label": "Log in when the computer starts", "type": "choice",
             "help": "Everyone who can switch the computer on can then use this account.",
             "value": automatic, "unset": "Nobody",
             "options": with_current(options.clone(), automatic)},
            {"id": "fingerprint", "label": "Fingerprint", "type": "toggle",
             "help": "Reads a finger while the password is asked, if there is a reader and fprintd.",
             "value": config.fingerprint, "usual": usual.fingerprint},
        ]}],
    })
}

fn access_page(config: &Config) -> Json {
    let usual = Config::default();
    let names = |powers: &[Power]| powers.iter().map(|power| power.name()).collect::<Vec<_>>();
    let options = Power::ALL.map(|power| choice(power.name(), power.title()));
    json!({
        "title": "Buttons and speech",
        "groups": [{"title": "Power buttons", "admin": true, "note": "The keys F10, F11 and F12 work only for the buttons that are shown.", "fields": [
            {"id": "power-buttons", "label": "On the login screen", "type": "several",
             "value": names(&config.power_buttons), "usual": names(&usual.power_buttons),
             "options": options},
            {"id": "lock-power-buttons", "label": "On the lock screen", "type": "several",
             "value": names(&config.lock_power_buttons), "usual": names(&usual.lock_power_buttons),
             "options": options},
        ]}, {"title": "Speech", "admin": true, "fields": [
            {"id": "speech", "label": "Read the screen aloud", "type": "toggle",
             "help": "Needs espeak-ng or spd-say. F1 switches it on both screens. Passwords are not read.",
             "value": config.speech, "usual": usual.speech},
        ]}],
    })
}

pub fn describe(facts: &Facts, now: &DateTime<Local>) -> Json {
    let (config, problem) = match Config::parse(&facts.config) {
        Ok(config) => (config, None),
        Err(error) => {
            let first = error.lines().next().unwrap_or_default().to_owned();
            let problem = format!(
                "{} has a mistake and is not used: {first}. Correct it before changing the settings for everyone.",
                config::FILE
            );
            (Config::default(), Some(problem))
        }
    };
    json!({
        "protocol": 1,
        "problem": problem,
        "pages": [
            own_page(facts, &config),
            monitors_page(facts, &config),
            input_page(facts, &config, now),
            users_page(facts, &config),
            access_page(&config),
        ],
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sample::{facts, fields};

    #[test]
    fn everything_is_described() {
        let folder = tempfile::tempdir().unwrap();
        let config = "hidden-users = [\"kim\"]\nclock = \"%Hh\"\n[monitors.DP-3]\nmode = \"2560x1440@144\"\nrotation = 90\n[keyboard]\nlayout = \"us\"\nvariant = \"intl\"\n";
        let description = describe(&facts(folder.path(), config), &Local::now());
        assert_eq!(description["protocol"], 1);
        assert_eq!(description["problem"], Json::Null);
        let fields = fields(&description);
        let value = |id: &str| fields[id]["value"].clone();
        assert_eq!(value("arrangement"), json!([["DP-3", "DP-1"]]));
        assert_eq!(fields["arrangement"]["monitors"][1]["width"], 1440.0);
        assert_eq!(value("monitors.DP-3.mode"), "2560x1440@144");
        assert_eq!(value("monitors.DP-3.rotation"), "90");
        assert_eq!(value("monitors.DP-1.mode"), Json::Null);
        assert_eq!(value("keyboard"), "us intl");
        assert_eq!(value("users"), json!(["sam"]));
        assert_eq!(value("own.colours.accent"), "#8cc4ff");
        assert_eq!(value("screen-off-after"), "300");
        assert_eq!(value("autologin"), Json::Null);
        assert_eq!(
            value("lock-power-buttons"),
            json!(["suspend", "restart", "shut-down"])
        );
        for (id, field) in &fields {
            assert_eq!(
                field["admin"] == true,
                !id.starts_with("own.") && id != "preview",
                "{id}"
            );
            if field["type"] == "choice" && !field["value"].is_null() {
                let options = field["options"].as_array().unwrap();
                let is_there = options
                    .iter()
                    .any(|option| option["value"] == field["value"]);
                assert!(is_there, "the value of {id} is not an option");
            }
        }
    }

    #[test]
    fn every_language_has_a_name() {
        for (language, _) in LANGUAGES {
            assert!(
                NAMES.iter().any(|(name, _)| *name == language),
                "{language}"
            );
        }
    }

    #[test]
    fn a_mistake_in_the_file_is_told() {
        let folder = tempfile::tempdir().unwrap();
        let description = describe(&facts(folder.path(), "clokc = 1\n"), &Local::now());
        let problem = description["problem"].as_str().unwrap();
        assert!(problem.contains("has a mistake"), "{problem}");
    }
}
