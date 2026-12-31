use crate::connected::{Connected, Shape};
use crate::facts::{Facts, common_theme};
use crate::keyboards;
use chrono::{DateTime, Local};
use serde_json::{Value as Json, json};
use std::cmp::Reverse;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use zestlogin::config::{self, Config, Picture, Rotation, ScreenKeyboard};
use zestlogin::design::{Design, Panels};
use zestlogin::drawing;
use zestlogin::layout::Fit;
use zestlogin::look::{self, Shape as Drawn};
use zestlogin::palette::Palette;
use zestlogin::power::Power;
use zestlogin::words::LANGUAGES;
use zestwall_engine::{Falling, Settings as Effects};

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
pub const EACH: &str = "each";
const GLOWING: [&str; 3] = ["accent", "danger", "text"];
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

fn shapes(facts: &Facts, config: &Config) -> Vec<Json> {
    let shape = |monitor: &Connected| {
        let picture = config.monitors.get(&monitor.name).cloned();
        let (width, height) = size(&picture.unwrap_or_default(), monitor);
        json!({
            "name": monitor.name, "label": monitor.title,
            "width": width, "height": height,
        })
    };
    facts.connected.iter().map(shape).collect()
}

fn largest(shapes: &[Json]) -> Option<&str> {
    let side = |shape: &Json, name: &str| shape[name].as_f64().unwrap_or_default();
    let area = |shape: &Json| (side(shape, "width") * side(shape, "height")) as i64;
    let name = |shape: &'_ Json| shape["name"].as_str().map(str::to_owned);
    let first = shapes
        .iter()
        .min_by_key(|shape| (Reverse(area(shape)), name(shape)));
    first?["name"].as_str()
}

fn background(id: &str, label: &str, still: Option<PathBuf>, ways: Option<&[&str]>) -> Json {
    let endings: Vec<&str> = PICTURES.into_iter().chain(FILMS).collect();
    json!({
        "id": id, "label": label, "type": "file", "offers": true,
        "when": ways.map(|ways| json!({"id": "own.way", "values": ways, "hides": true})),
        "value": still, "picture": still, "endings": endings,
    })
}

fn plain(number: f32) -> f64 {
    (f64::from(number) * 100.0).round() / 100.0
}

pub fn trail(effects: Effects) -> Vec<&'static str> {
    let trails = [
        ("ripples", effects.ripples),
        ("gas", effects.gas),
        ("particles", effects.particles),
    ];
    let on = trails.into_iter().filter(|(_, is_on)| *is_on);
    on.map(|(name, _)| name).collect()
}

pub fn common_picture(facts: &Facts) -> Option<PathBuf> {
    let config = Config::parse(&facts.config).unwrap_or_default();
    let known = facts.known(&config);
    let shapes = shapes(facts, &config);
    let main = largest(&shapes);
    let main = known.iter().filter(|name| Some(name.as_str()) == main);
    let mut own = main
        .chain(&known)
        .filter_map(|name| look::still(&facts.folder, Some(name)));
    look::still(&facts.folder, None).or_else(|| own.next())
}

fn way(folder: &Path) -> &'static str {
    let has_own = look::published(folder)
        .iter()
        .any(|name| look::still(folder, Some(name)).is_some());
    if has_own {
        EACH
    } else {
        look::fit(folder).name()
    }
}

fn scene(facts: &Facts, config: &Config, now: &DateTime<Local>) -> Json {
    let monitors = shapes(facts, config);
    let names: Vec<&str> = facts
        .connected
        .iter()
        .map(|monitor| monitor.name.as_str())
        .collect();
    let has_ways = facts.known(config).len() > 1;
    let main = config
        .monitor
        .as_deref()
        .filter(|name| names.contains(name))
        .or_else(|| largest(&monitors));
    let monitors: Vec<Json> = monitors
        .iter()
        .map(|monitor| {
            let name = monitor["name"].as_str().unwrap_or_default();
            let mut monitor = monitor.clone();
            monitor["main"] = (Some(name) == main).into();
            if has_ways {
                monitor["opens"] = format!("own.monitors.{name}").into();
            }
            monitor
        })
        .collect();
    let user = facts.users.iter().find(|user| user.id == facts.owner);
    let time = |format: &str| now.format(format).to_string();
    let signs = |powers: &[Power]| {
        let known = [
            (Power::Suspend, "moon"),
            (Power::Restart, "refresh-cw"),
            (Power::ShutDown, "power"),
        ];
        let shown = known
            .into_iter()
            .filter(|(power, _)| powers.contains(power));
        shown.map(|(_, sign)| sign).collect::<Vec<_>>()
    };
    let mut fields = json!({
        "pointer": "own.effects.pointer",
        "falling": "own.effects.falling",
        "amount": "own.effects.amount",
        "wind": "own.effects.wind",
        "picture": "own.background",
        "face": "own.picture",
        "background": "own.colours.background",
        "accent": "own.colours.accent",
        "danger": "own.colours.danger",
        "text": "own.colours.text",
        "muted": "own.colours.text-muted",
        "raised": "own.colours.surface-raised",
        "border": "own.colours.border",
        "layout": "own.layout",
        "panels": "own.panels",
    });
    if has_ways {
        fields["way"] = "own.way".into();
    }
    json!({
        "id": "scene", "label": "Preview", "type": "monitors", "fixed": true,
        "help": "Only yours. Other users have their own look.",
        "value": facts.arrangement.of(&names), "monitors": monitors,
        "live": {
            "fields": fields,
            "tip": if has_ways {
                "Move the pointer over the screens to try the effects. Click a screen to change its picture."
            } else {
                "Move the pointer over the screen to try the effects."
            },
            "card": {
                "clock": time(&config.clock), "date": time(&config.date),
                "name": user.map_or("", |user| user.title.as_str()), "ask": "Password",
                "views": [
                    {"value": "lock", "label": "Lock", "signs": signs(&config.lock_power_buttons)},
                    {"value": "login", "label": "Login", "words": facts.session,
                     "signs": signs(&config.power_buttons)},
                ],
                "button": {"id": "preview", "label": "Try it in a window"},
            },
        },
    })
}

fn effects(facts: &Facts, config: &Config) -> Json {
    let usual = config.effects;
    let now = look::effects(&facts.folder).unwrap_or(usual);
    let falling: Vec<Json> = Falling::ALL
        .into_iter()
        .map(|falling| choice(falling.name(), falling.label()))
        .collect();
    let trails = [
        ("ripples", "Waves", "waves"),
        ("gas", "Gas", "cloud"),
        ("particles", "Particles", "sparkles"),
    ];
    let options = trails.map(|(value, label, sign)| {
        json!({
            "value": value, "label": label, "sign": sign,
        })
    });
    json!([
        {"id": "own.effects.pointer", "label": "What the pointer leaves behind", "type": "several",
         "value": trail(now), "usual": trail(usual), "options": options},
        {"id": "own.effects.falling", "label": "What falls", "type": "choice",
         "help": "The pointer blows it away.",
         "value": now.falling.name(), "usual": usual.falling.name(), "options": falling},
        {"id": "own.effects.amount", "label": "Amount", "type": "number",
         "help": "How much falls, and how much gas and how many particles there are.",
         "value": plain(now.amount), "usual": plain(usual.amount),
         "min": 0.0, "max": 4.0, "step": 0.1, "unit": "×"},
        {"id": "own.effects.wind", "label": "Wind", "type": "number",
         "value": plain(now.wind), "usual": plain(usual.wind),
         "min": 0.0, "max": 3.0, "step": 0.1, "unit": "×"},
    ])
}

fn drawing(facts: &Facts, config: &Config, shape: &Drawn) -> Json {
    let names = facts.users.iter().map(|user| &user.name);
    let users = names.filter(|name| !config.hidden_users.contains(name));
    let users = users.count();
    let draw = |locks| drawing::shape(shape, config, users, locks);
    json!({"lock": draw(true), "login": draw(false)})
}

fn panel_options() -> [Json; 2] {
    Panels::ALL.map(|panels| choice(panels.name(), panels.label()))
}

fn layouts(facts: &Facts, config: &Config) -> Json {
    let drawn = |value: &str, label: &str, shape: &Drawn| {
        let mut option = choice(value, label);
        option["drawing"] = drawing(facts, config, shape);
        option
    };
    let mut options: Vec<Json> = Design::ALL
        .into_iter()
        .map(|design| drawn(design.name(), design.label(), &design.into()))
        .collect();
    let common = config.shape();
    if let Drawn::Own(own) = &common {
        let label = if own.name.is_empty() {
            "Layout for everyone"
        } else {
            &own.name
        };
        options.push(drawn(&config.layout, label, &common));
    }
    let kept = look::kept(&facts.folder);
    if let Some(own) = &kept {
        let label = if own.name.is_empty() {
            "Your own"
        } else {
            &own.name
        };
        options.push(drawn(look::KEPT, label, &Drawn::Own(own.clone())));
    }
    let usual = match &common {
        Drawn::Known(design) => design.name(),
        Drawn::Own(_) => &config.layout,
    };
    let shape = look::shape(&facts.folder);
    let value = match &shape {
        Some(Drawn::Known(design)) => design.name(),
        Some(Drawn::Own(_)) => look::KEPT,
        None => usual,
    };
    let file = (value == look::KEPT).then(|| look::layout_file(&facts.folder));
    let panels = look::panels(&facts.folder).unwrap_or(config.panels);
    json!([
        {"id": "own.layout", "label": "Layout", "type": "choice",
         "help": "Where the parts of the login and lock screens are.",
         "value": value, "usual": usual, "options": options},
        {"id": "own.panels", "label": "Panels", "type": "choice", "spread": true,
         "value": panels.name(), "usual": config.panels.name(), "options": panel_options()},
        {"id": "own.layout-edit", "label": "Your own layout", "type": "action",
         "help": "Opens a window in which you move and resize the parts of the screen.",
         "button": if kept.is_some() { "Change it" } else { "Make one" }},
        {"id": "own.layout-file", "label": "Layout file", "type": "file",
         "help": "A TOML file with a layout, such as one from another computer.",
         "value": file, "endings": ["toml"]},
    ])
}

fn own_page(facts: &Facts, config: &Config, now: &DateTime<Local>) -> Json {
    let folder = &facts.folder;
    let monitors = facts.known(config);
    let common = look::still(folder, None);
    let mut backgrounds = Vec::new();
    if monitors.len() > 1 {
        let way_now = way(folder);
        let ways = [
            (EACH, "Each", "Every screen has its own picture."),
            (
                Fit::Repeat.name(),
                "Same",
                "Every screen shows the whole picture.",
            ),
            (
                Fit::Spread.name(),
                "Across",
                "One picture over all screens.",
            ),
            (
                Fit::Auto.name(),
                "Auto",
                "The shape of the picture decides.",
            ),
        ];
        let ways = ways.map(|(value, label, note)| {
            json!({
                "value": value, "label": label, "note": note,
            })
        });
        backgrounds.push(json!({
            "id": "own.way", "label": "Screens", "type": "choice", "spread": true,
            "value": way_now, "usual": Fit::default().name(), "options": ways,
        }));
        let every = common_picture(facts);
        let shared = Fit::ALL.map(Fit::name);
        backgrounds.push(background(
            "own.background",
            "Picture",
            every,
            Some(&shared),
        ));
        backgrounds.extend(monitors.iter().map(|name| {
            background(
                &format!("own.monitors.{name}"),
                &format!("Picture on {name}"),
                look::still(folder, Some(name)),
                Some(&[EACH]),
            )
        }));
    } else {
        backgrounds.push(background("own.background", "Picture", common, None));
    }
    let portrait = look::portrait(folder);
    let theme = look::theme(folder);
    let texts = |theme: Option<&str>| -> BTreeMap<&str, String> {
        let palette = theme.and_then(|theme| Palette::parse(theme).ok());
        palette.unwrap_or_default().texts().into_iter().collect()
    };
    let common = common_theme(config);
    let usual = texts(common.as_deref());
    let now_texts = texts(theme.as_deref().or(common.as_deref()));
    let file = theme.is_some().then(|| look::theme_file(folder));
    let mut colours = vec![json!({
        "id": "own.theme", "label": "Colour file", "type": "file",
        "help": "A TOML file with colours, such as a theme of zestfiles. It replaces all colours here.",
        "value": file, "endings": ["toml"],
    })];
    let colour = |(name, label): &(&str, &str)| {
        json!({
            "id": format!("own.colours.{name}"), "label": label, "type": "colour",
            "value": now_texts[name], "usual": usual[name],
        })
    };
    let (seen, others): (Vec<_>, Vec<_>) =
        COLOURS.iter().partition(|(name, _)| GLOWING.contains(name));
    colours.extend(seen.into_iter().map(colour));
    let others: Vec<Json> = others.into_iter().map(colour).collect();
    let note = if facts.films {
        "Pictures, GIFs and videos."
    } else {
        "Pictures. GIFs and videos need ffmpeg and bubblewrap, which are not installed."
    };
    let mut own = vec![json!({
        "id": "own.picture", "label": "Your picture", "type": "file", "round": true,
        "value": portrait, "picture": portrait, "endings": PICTURES,
    })];
    own.extend(colours);
    json!({
        "title": "Your look",
        "first": true,
        "columns": true,
        "groups": [
            {"fields": [scene(facts, config, now)]},
            {"title": "Layout", "fields": layouts(facts, config)},
            {"title": "Background", "note": note, "fields": backgrounds},
            {"title": "Effects", "fields": effects(facts, config)},
            {"title": "You and your colours", "fields": own},
            {"title": "Other colours", "fields": others},
        ],
    })
}

fn modes(monitor: Option<&Connected>, current: Option<&str>) -> (Vec<Json>, Option<&'static str>) {
    let modes = monitor.map_or(&[][..], |monitor| &monitor.modes);
    let is_whole = |text: &str| modes.iter().any(|mode| mode.text() == text);
    let has_rates = modes.iter().all(|mode| mode.rate.is_some()) && current.is_none_or(is_whole);
    let mut sorted: Vec<&Shape> = modes.iter().collect();
    let first = |shape: &Shape| {
        let same = |other: &Shape| (other.width, other.height) == (shape.width, shape.height);
        modes.iter().position(same)
    };
    sorted.sort_by_key(|shape| (first(shape), shape.rate));
    let options = sorted.into_iter().map(|mode| {
        let size = format!("{} × {}", mode.width, mode.height);
        match mode.rate {
            Some(rate) if has_rates => {
                json!({"value": mode.text(), "label": rate.to_string(), "group": size})
            }
            Some(rate) => choice(mode.text(), format!("{size}, {rate} Hz")),
            None => choice(mode.text(), size),
        }
    });
    let options = with_current(options.collect(), current);
    let has_rates = has_rates && !options.is_empty();
    (options, has_rates.then_some("Refresh rate in Hz"))
}

fn monitor_item(name: &str, facts: &Facts, config: &Config) -> Json {
    let picture = config.monitors.get(name).cloned().unwrap_or_default();
    let connected = facts.connected.iter().find(|monitor| monitor.name == name);
    let mode = picture.mode.map(|mode| mode.text());
    let (modes, second) = modes(connected, mode.as_deref());
    let scale = picture.scale.0;
    let mut scales = SCALES.to_vec();
    if !scales.contains(&scale) {
        scales.push(scale);
        scales.sort_by(f64::total_cmp);
    }
    let scales: Vec<Json> = scales
        .iter()
        .map(|scale| choice(scale.to_string(), format!("{}%", (scale * 100.0).round())))
        .collect();
    let turns: Vec<Json> = Rotation::ALL
        .iter()
        .map(|rotation| {
            let (label, sign) = match rotation {
                Rotation::None => ("Not turned", "monitor"),
                Rotation::Quarter => ("90° clockwise", "monitor-right"),
                Rotation::Half => ("Upside down", "monitor-down"),
                Rotation::ThreeQuarters => ("270° clockwise", "monitor-left"),
            };
            json!({"value": rotation.degrees().to_string(), "label": label, "sign": sign})
        })
        .collect();
    let id = |part: &str| format!("monitors.{name}.{part}");
    let model = connected.and_then(|monitor| monitor.title.clone());
    let state = connected.is_none().then_some("Not connected");
    json!({
        "id": format!("monitors.{name}"),
        "title": model.as_deref().unwrap_or(name),
        "named": true,
        "about": name,
        "state": state,
        "sign": "monitor",
        "on": connected.is_some(),
        "buttons": connected.map(|_| json!([{
            "id": id("main"), "label": "Ask for the password here", "other": "Asks for the password",
            "sets": {"id": "monitor", "value": name},
        }])).unwrap_or_else(|| json!([])),
        "tabs": [{"title": "", "groups": [
            {"title": "Picture", "admin": true, "fields": [
                {"id": id("mode"), "label": "Resolution", "type": "choice", "value": mode,
                 "unset": "Chosen by the monitor", "second": second, "spread": true,
                 "options": modes},
            ]},
            {"title": "Size", "admin": true, "fields": [
                {"id": id("scale"), "label": "Scale", "type": "choice", "value": scale.to_string(),
                 "usual": "1", "spread": true, "options": scales},
            ]},
            {"title": "Position", "admin": true, "fields": [
                {"id": id("rotation"), "label": "Rotation", "type": "choice",
                 "value": picture.rotation.degrees().to_string(),
                 "usual": "0", "spread": true, "options": turns},
            ]},
        ]}],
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
    let has_desk = !names.is_empty();
    if has_desk {
        let shapes = shapes(facts, config);
        let main = largest(&shapes).map(str::to_owned);
        let monitors: Vec<Json> = shapes
            .into_iter()
            .map(|mut monitor| {
                let name = monitor["name"].as_str().unwrap_or_default().to_owned();
                monitor["main"] = (Some(&name) == main.as_ref()).into();
                monitor["opens"] = format!("monitors.{name}").into();
                monitor["picture"] = json!(look::still(&facts.folder, Some(&name)));
                monitor
            })
            .collect();
        fields.push(json!({
            "id": "arrangement", "label": "Arrangement", "type": "monitors",
            "help": "Where the monitors stand on your desk. F4 on the login screen changes the same arrangement.",
            "value": facts.arrangement.of(&names), "monitors": monitors, "main": "monitor",
            "live": {"values": {
                "way": look::fit(&facts.folder).name(),
                "picture": look::still(&facts.folder, None),
            }},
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
    let rest = json!({
        "id": "screen-off-after", "label": "Turn off", "type": "choice",
        "help": "When nobody uses the login screen. A key, the pointer or a touch turns the monitors on.",
        "value": rest, "usual": Config::default().screen_off_after.to_string(),
        "options": with_current(rests, Some(&rest)),
    });
    let known = facts.known(config);
    let items: Vec<Json> = known
        .iter()
        .map(|name| monitor_item(name, facts, config))
        .collect();
    json!({
        "title": "Monitors",
        "first": true,
        "note": "For the login screen. The lock screen only uses the password field setting and the backgrounds. The monitors of your desktop stay as they are.",
        "picker": has_desk.then_some("arrangement"),
        "items": items,
        "groups": [
            {"admin": true, "fields": fields},
            {"title": "All monitors", "admin": true, "fields": [rest]},
        ],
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
        ]}, common_layout(config)],
    })
}

fn common_layout(config: &Config) -> Json {
    let usual = Config::default();
    let designs = Design::ALL.map(|design| choice(design.name(), design.label()));
    json!({
        "title": "Layout", "admin": true,
        "note": "For users who have not chosen a layout.",
        "fields": [
            {"id": "layout", "label": "Layout", "type": "choice",
             "value": config.layout, "usual": usual.layout,
             "options": with_current(designs.into(), Some(&config.layout))},
            {"id": "panels", "label": "Panels", "type": "choice", "spread": true,
             "value": config.panels.name(), "usual": usual.panels.name(),
             "options": panel_options()},
        ],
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
            own_page(facts, &config, now),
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
        let pages = description["pages"].as_array().unwrap();
        let first = pages.iter().filter(|page| page["first"] == true);
        let first: Vec<&Json> = first.map(|page| &page["title"]).collect();
        assert_eq!(first, ["Your look", "Monitors"]);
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
        assert_eq!(value("own.way"), "auto");
        assert_eq!(value("own.effects.pointer"), json!([]));
        assert_eq!(value("scene"), json!([["DP-3", "DP-1"]]));
        assert_eq!(value("screen-off-after"), "300");
        assert_eq!(value("autologin"), Json::Null);
        assert_eq!(
            value("lock-power-buttons"),
            json!(["suspend", "restart", "shut-down"])
        );
        for (id, field) in &fields {
            assert_eq!(
                field["admin"] == true,
                !id.starts_with("own.") && id != "scene",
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
    fn the_preview_uses_fields_that_exist() {
        let folder = tempfile::tempdir().unwrap();
        let description = describe(&facts(folder.path(), ""), &Local::now());
        let fields = fields(&description);
        let live = &fields["scene"]["live"];
        for (role, id) in live["fields"].as_object().unwrap() {
            assert!(fields.contains_key(id.as_str().unwrap()), "{role}: {id}");
        }
        let monitors = fields["scene"]["monitors"].as_array().unwrap();
        let main: Vec<_> = monitors.iter().filter(|one| one["main"] == true).collect();
        assert_eq!(main.len(), 1);
        assert_eq!(main[0]["name"], "DP-3");
        for monitor in monitors {
            assert!(fields.contains_key(monitor["opens"].as_str().unwrap()));
        }
        let card = &live["card"];
        assert_eq!(card["name"], "Sam Example");
        assert_eq!(card["views"][1]["words"], "Zest");
        assert_eq!(card["button"]["id"], "preview");
    }

    #[test]
    fn every_layout_is_offered_with_a_drawing() {
        let folder = tempfile::tempdir().unwrap();
        let mut facts = facts(folder.path(), "layout = \"dock\"\npanels = \"solid\"\n");
        facts.folder = folder.path().join("own");
        let shown = |facts: &Facts| fields(&describe(facts, &Local::now()));
        let known = shown(&facts);
        let layout = &known["own.layout"];
        assert_eq!(
            (&layout["value"], &layout["usual"]),
            (&json!("dock"), &json!("dock"))
        );
        assert_eq!(known["own.panels"]["value"], "solid");
        assert_eq!(known["layout"]["value"], "dock");
        assert_eq!(known["own.layout-edit"]["button"], "Make one");
        let options = layout["options"].as_array().unwrap();
        assert_eq!(options.len(), Design::ALL.len());
        for option in options {
            for view in ["lock", "login"] {
                let parts = option["drawing"][view].as_array().unwrap();
                assert!(parts.iter().any(|part| part["kind"] == "field"));
                assert!(parts.iter().all(|part| part["x"].is_number()));
            }
        }
        let own = zestlogin::own::Own::from_design(Design::Tiles);
        let changes = look::Changes {
            shape: Some(Some(Drawn::Own(own.into()))),
            ..look::Changes::default()
        };
        look::change(&changes, &facts.folder).unwrap();
        let known = shown(&facts);
        let layout = &known["own.layout"];
        assert_eq!(layout["value"], "own");
        let last = layout["options"].as_array().unwrap().last().unwrap();
        assert_eq!(
            (&last["value"], &last["label"]),
            (&json!("own"), &json!("My tiles"))
        );
        assert!(known["own.layout-file"]["value"].is_string());
        assert_eq!(known["own.layout-edit"]["button"], "Change it");
    }

    #[test]
    fn one_monitor_has_no_way_to_choose() {
        let folder = tempfile::tempdir().unwrap();
        let mut facts = facts(folder.path(), "");
        facts.connected.truncate(1);
        let fields = fields(&describe(&facts, &Local::now()));
        assert!(!fields.contains_key("own.way"));
        assert!(!fields.contains_key("own.monitors.DP-1"));
        assert!(fields.contains_key("own.background"));
        assert!(fields["scene"]["live"]["fields"].get("way").is_none());
    }

    #[test]
    fn own_pictures_mean_each() {
        let folder = tempfile::tempdir().unwrap();
        let facts = facts(folder.path(), "");
        std::fs::create_dir_all(&facts.folder).unwrap();
        std::fs::write(facts.folder.join("background.fit"), "spread").unwrap();
        assert_eq!(way(&facts.folder), "spread");
        assert_eq!(common_picture(&facts), None);
        let own = facts.folder.join("monitor-DP-1.jpg");
        std::fs::write(&own, "").unwrap();
        let known = look::still(&facts.folder, Some("DP-1"));
        assert_eq!(known, Some(own.clone()));
        assert_eq!(way(&facts.folder), EACH);
        assert_eq!(common_picture(&facts), Some(own));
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
