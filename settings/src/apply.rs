use crate::describe::{COLOURS, EACH, common_picture, trail};
use crate::facts::{Facts, common_theme};
use serde_json::{Map, Value as Json};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use zestlogin::config::{Config, Mode};
use zestlogin::configure::{self, Changes};
use zestlogin::design::{Design, Panels};
use zestlogin::layout::Fit;
use zestlogin::look::{self, Shape, is_a_monitor};
use zestlogin::palette::Palette;
use zestwall_engine::{Falling, Settings as Effects};

const NOT_ALLOWED: &str = "The password was not entered, so nothing was changed.";
const REFUSED: &str = "Permission was refused, so nothing was changed. If you were not asked for a password, start a polkit agent in the session.";

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Wanted {
    pub own: look::Changes,
    pub everyone: Changes,
}

fn text(error: impl ToString) -> String {
    error.to_string()
}

fn path(id: &str, json: &Json) -> Result<Option<PathBuf>, String> {
    match json {
        Json::Null => Ok(None),
        Json::String(path) if path.starts_with('/') => Ok(Some(path.into())),
        _ => Err(format!("{id} needs the full path of a file")),
    }
}

fn number(json: &Json) -> Json {
    let Some(text) = json.as_str() else {
        return json.clone();
    };
    text.parse::<i64>()
        .map(Json::from)
        .or_else(|_| text.parse::<f64>().map(Json::from))
        .unwrap_or_else(|_| json.clone())
}

fn inner<'a>(changes: &'a mut Changes, name: &str) -> Result<&'a mut Changes, String> {
    changes
        .entry(name)
        .or_insert_with(|| Map::new().into())
        .as_object_mut()
        .ok_or_else(|| format!("{name} is not a group"))
}

fn change_trails(effects: &mut Effects, usual: Effects, json: &Json) -> Result<(), String> {
    let wrong = || format!("{json} does not fit own.effects.pointer");
    let trails: Vec<&str> = match json {
        Json::Null => trail(usual),
        Json::Array(all) => {
            let all: Option<Vec<&str>> = all.iter().map(Json::as_str).collect();
            all.ok_or_else(wrong)?
        }
        _ => return Err(wrong()),
    };
    let known = ["ripples", "gas", "particles"];
    if trails.iter().any(|name| !known.contains(name)) {
        return Err(wrong());
    }
    let has = |name: &str| trails.contains(&name);
    effects.ripples = has("ripples");
    effects.gas = has("gas");
    effects.particles = has("particles");
    Ok(())
}

fn change_way(facts: &Facts, json: &Json, wanted: &mut look::Changes) -> Result<(), String> {
    let name = json.as_str().unwrap_or(Fit::Auto.name());
    let known = facts.known(&Config::parse(&facts.config).unwrap_or_default());
    let still = |name: Option<&str>| look::still(&facts.folder, name);
    if name == EACH {
        wanted.background = None;
        let common = still(None);
        for monitor in known {
            if still(Some(&monitor)).is_none() && !wanted.monitors.contains_key(&monitor) {
                wanted.monitors.insert(monitor, common.clone());
            }
        }
        return Ok(());
    }
    let fit = Fit::ALL.into_iter().find(|fit| fit.name() == name);
    wanted.fit = Some(fit.ok_or_else(|| format!("{name} is not a way to show pictures"))?);
    if wanted.background.is_none() && still(None).is_none() {
        let shown = common_picture(facts);
        wanted.background = shown.map(Some);
    }
    let all = known.into_iter().chain(look::published(&facts.folder));
    wanted.monitors = all.map(|monitor| (monitor, None)).collect();
    Ok(())
}

fn change_effect(
    effects: &mut Effects,
    usual: Effects,
    name: &str,
    json: &Json,
) -> Result<(), String> {
    let wrong = || format!("{json} does not fit own.effects.{name}");
    let number = |usual: f32| match json {
        Json::Null => Ok(usual),
        _ => json.as_f64().map(|number| number as f32).ok_or_else(wrong),
    };
    match name {
        "pointer" => change_trails(effects, usual, json)?,
        "falling" => {
            effects.falling = match json {
                Json::Null => usual.falling,
                _ => json.as_str().and_then(Falling::named).ok_or_else(wrong)?,
            }
        }
        "amount" => effects.amount = number(usual.amount)?,
        "wind" => effects.wind = number(usual.wind)?,
        _ => return Err(format!("own.effects.{name} is not a setting")),
    }
    Ok(())
}

pub fn sort(facts: &Facts, changes: &Changes) -> Result<Wanted, String> {
    let mut wanted = Wanted::default();
    let mut colours: Option<toml::Table> = None;
    let common = Config::parse(&facts.config).unwrap_or_default().effects;
    let mut effects = None;
    let read = |text: &str| toml::from_str::<toml::Table>(text).map_err(text_of_theme);
    if let Some(json) = changes.get("own.theme") {
        let table = match path("own.theme", json)? {
            Some(file) => {
                let name = file.display();
                let text = std::fs::read_to_string(&file).map_err(|e| format!("{name}: {e}"))?;
                Palette::parse(&text).map_err(|error| format!("{name}: {error}"))?;
                read(&text)?
            }
            None => toml::Table::new(),
        };
        colours = Some(table);
    }
    for (id, json) in changes {
        if let Some(name) = id.strip_prefix("own.colours.") {
            if !COLOURS.iter().any(|(known, _)| *known == name) {
                return Err(format!("{id} is not a setting"));
            }
            let table = colours.get_or_insert_with(|| {
                look::theme(&facts.folder)
                    .or_else(|| common_theme(&Config::parse(&facts.config).ok()?))
                    .and_then(|theme| read(&theme).ok())
                    .unwrap_or_default()
            });
            match json {
                Json::Null => drop(table.remove(name)),
                Json::String(colour) => drop(table.insert(name.into(), colour.clone().into())),
                _ => return Err(format!("{id} is not a colour")),
            }
        } else if let Some(name) = id.strip_prefix("own.effects.") {
            let effects =
                effects.get_or_insert_with(|| look::effects(&facts.folder).unwrap_or(common));
            change_effect(effects, common, name, json)?;
        } else if let Some(monitor) = id.strip_prefix("own.monitors.") {
            if !is_a_monitor(monitor) {
                return Err(format!("{monitor} is not the name of a monitor"));
            }
            wanted
                .own
                .monitors
                .insert(monitor.to_owned(), path(id, json)?);
        } else if let Some((monitor, part)) = id
            .strip_prefix("monitors.")
            .and_then(|rest| rest.split_once('.'))
        {
            let json = if part == "mode" {
                if let Some(mode) = json.as_str() {
                    Mode::try_from(mode.to_owned())?;
                }
                json.clone()
            } else {
                number(json)
            };
            let monitors = inner(&mut wanted.everyone, "monitors")?;
            inner(monitors, monitor)?.insert(part.to_owned(), json);
        } else {
            sort_one(facts, id, json, &mut wanted)?;
        }
    }
    change_layout(facts, changes, &mut wanted.own)?;
    if let Some(json) = changes.get("own.way") {
        change_way(facts, json, &mut wanted.own)?;
    }
    wanted.own.effects = effects
        .map(Effects::checked)
        .map(|effects| (effects != common).then_some(effects));
    if let Some(table) = colours {
        let theme = toml::to_string(&table).map_err(text)?;
        Palette::parse(&theme)?;
        wanted.own.theme = Some((!table.is_empty()).then_some(theme));
    }
    Ok(wanted)
}

fn change_layout(
    facts: &Facts,
    changes: &Changes,
    wanted: &mut look::Changes,
) -> Result<(), String> {
    if let Some(json) = changes.get("own.layout-file") {
        match path("own.layout-file", json)? {
            Some(file) => {
                let shape = Shape::read(&file.to_string_lossy())?;
                if let Shape::Own(own) = &shape {
                    wanted.kept = Some(own.clone());
                }
                wanted.shape = Some(Some(shape));
            }
            None if matches!(look::shape(&facts.folder), Some(Shape::Own(_))) => {
                wanted.shape = Some(None);
            }
            None => {}
        }
    }
    let Some(json) = changes.get("own.layout") else {
        return Ok(());
    };
    let name = match json {
        Json::Null => None,
        _ => Some(
            json.as_str()
                .ok_or("own.layout needs the name of a layout")?,
        ),
    };
    wanted.shape = Some(match name {
        None => None,
        Some(name) if name.ends_with(".toml") => None,
        Some(look::KEPT) => {
            let own = wanted.kept.clone().or_else(|| look::kept(&facts.folder));
            Some(Shape::Own(own.ok_or("there is no layout of your own")?))
        }
        Some(name) => {
            let design = Design::named(name);
            Some(
                design
                    .ok_or_else(|| format!("{name} is not a layout"))?
                    .into(),
            )
        }
    });
    Ok(())
}

fn text_of_theme(error: toml::de::Error) -> String {
    format!("the colours cannot be read: {error}")
}

fn sort_one(facts: &Facts, id: &str, json: &Json, wanted: &mut Wanted) -> Result<(), String> {
    match id {
        "own.theme" => {}
        "own.background" => wanted.own.background = Some(path(id, json)?),
        "own.picture" => wanted.own.picture = Some(path(id, json)?),
        "own.way" | "own.layout" | "own.layout-file" | "scene" => {}
        "own.panels" => {
            let panels = match json {
                Json::Null => None,
                _ => {
                    let named = json.as_str().and_then(Panels::named);
                    Some(named.ok_or_else(|| format!("{json} does not fit own.panels"))?)
                }
            };
            wanted.own.panels = Some(panels);
        }
        "arrangement" => {
            configure::arrangement(json)?;
            wanted.everyone.insert(id.into(), json.clone());
        }
        "keyboard" => {
            let value = json.as_str().unwrap_or_default();
            let (layout, variant) = value.split_once(' ').unwrap_or((value, ""));
            let part = |name: &str| (!name.is_empty()).then(|| name.to_owned());
            let keyboard = inner(&mut wanted.everyone, "keyboard")?;
            keyboard.insert("layout".into(), part(layout).into());
            keyboard.insert("variant".into(), part(variant).into());
        }
        "num-lock" => {
            let on = match json.as_str() {
                None => Json::Null,
                Some("on") => true.into(),
                Some("off") => false.into(),
                Some(other) => return Err(format!("{other} is neither on nor off")),
            };
            inner(&mut wanted.everyone, "keyboard")?.insert(id.into(), on);
        }
        "autologin" => {
            let mut parts = Map::new();
            parts.insert("user".into(), json.clone());
            if json.is_null() {
                parts.insert("session".into(), Json::Null);
            }
            wanted.everyone.insert(id.into(), parts.into());
        }
        "screen-off-after" => {
            wanted.everyone.insert(id.into(), number(json));
        }
        "users" => {
            let shown: Vec<String> = match json {
                Json::Null => facts.users.iter().map(|user| user.name.clone()).collect(),
                _ => serde_json::from_value(json.clone()).map_err(text)?,
            };
            let config = Config::parse(&facts.config).unwrap_or_default();
            let is_listed = |name: &String| facts.users.iter().any(|user| user.name == *name);
            let mut hidden: Vec<String> = config.hidden_users;
            hidden.retain(|name| !is_listed(name));
            let listed = facts.users.iter().map(|user| user.name.clone());
            hidden.extend(listed.filter(|name| !shown.contains(name)));
            let hidden = if hidden.is_empty() {
                Json::Null
            } else {
                hidden.into()
            };
            wanted.everyone.insert("hidden-users".into(), hidden);
        }
        "layout" | "panels" | "monitor" | "font" | "clock" | "date" | "language"
        | "other-users" | "fingerprint" | "power-buttons" | "lock-power-buttons"
        | "screen-keyboard" | "speech" => {
            wanted.everyone.insert(id.into(), json.clone());
        }
        _ => return Err(format!("{id} is not a setting")),
    }
    Ok(())
}

pub fn login_program(own: &Path) -> PathBuf {
    let prefix = own.ancestors().nth(3).unwrap_or(Path::new("/usr"));
    prefix.join("bin/zestlogin")
}

fn as_root(changes: &Changes) -> Result<(), String> {
    let program = login_program(&std::env::current_exe().map_err(text)?);
    let words = serde_json::to_vec(changes).map_err(text)?;
    let mut child = Command::new("pkexec")
        .arg(program)
        .arg("configure")
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| format!("pkexec cannot be started: {error}"))?;
    if let Some(mut input) = child.stdin.take() {
        let _ = input.write_all(&words);
    }
    let output = child.wait_with_output().map_err(text)?;
    match output.status.code() {
        Some(0) => Ok(()),
        Some(126) => Err(NOT_ALLOWED.into()),
        Some(127) => Err(REFUSED.into()),
        _ => {
            let said = String::from_utf8_lossy(&output.stderr);
            let last = said.lines().last().unwrap_or("it is not known why");
            let last = last.strip_prefix("zestlogin: ").unwrap_or(last);
            Err(format!("The settings for everyone are not changed: {last}"))
        }
    }
}

pub fn apply(facts: &Facts, changes: &str) -> Result<(), String> {
    let changes: Changes = serde_json::from_str(changes).map_err(text)?;
    let wanted = sort(facts, &changes)?;
    if !wanted.everyone.is_empty() {
        let mut changes = wanted.everyone.clone();
        changes.remove("arrangement");
        configure::change(&facts.config, &changes)?;
        as_root(&wanted.everyone)?;
    }
    if wanted.own != look::Changes::default() {
        look::change(&wanted.own, &facts.folder)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::describe::describe;
    use crate::sample::{facts, fields};
    use chrono::Local;
    use serde_json::json;
    use std::collections::BTreeMap;
    use zestlogin::config::Picture;

    fn sorted(facts: &Facts, changes: Json) -> Result<Wanted, String> {
        sort(facts, changes.as_object().unwrap())
    }

    #[test]
    fn a_layout_is_chosen_and_an_own_one_is_never_lost() {
        let folder = tempfile::tempdir().unwrap();
        let facts = facts(folder.path(), "");
        let own = |changes| sorted(&facts, changes).map(|wanted| wanted.own);
        let put = |changes| look::change(&own(changes).unwrap(), &facts.folder).unwrap();
        let shown = || look::shape(&facts.folder);
        put(json!({"own.layout": "dock", "own.panels": "solid"}));
        assert_eq!(shown(), Some(Design::Dock.into()));
        assert_eq!(look::panels(&facts.folder), Some(Panels::Solid));
        assert!(own(json!({"own.layout": "own"})).is_err());

        let file = folder.path().join("mine.toml");
        let mine = zestlogin::own::Own::from_design(Design::Corners);
        std::fs::write(&file, mine.text().unwrap()).unwrap();
        let mine = Shape::Own(mine.into());
        put(json!({"own.layout-file": file}));
        assert_eq!(shown(), Some(mine.clone()));
        put(json!({"own.layout-file": null, "own.panels": null}));
        assert_eq!((shown(), look::panels(&facts.folder)), (None, None));
        put(json!({"own.layout": "own"}));
        assert_eq!(shown(), Some(mine.clone()));
        put(json!({"own.layout": null}));
        assert_eq!(shown(), None);
        std::fs::remove_file(look::layout_file(&facts.folder)).unwrap();
        put(json!({"own.layout-file": file, "own.layout": "tiles"}));
        assert_eq!(shown(), Some(Design::Tiles.into()));
        assert!(look::kept(&facts.folder).is_some());
        for wrong in [
            json!({"own.layout": "round"}),
            json!({"own.layout": 3}),
            json!({"own.panels": "wood"}),
            json!({"own.layout-file": "mine.toml"}),
            json!({"own.layout-file": "/none.toml"}),
        ] {
            assert!(own(wrong.clone()).is_err(), "{wrong}");
        }
        let everyone = sorted(&facts, json!({"layout": "tiles"})).unwrap().everyone;
        assert_eq!(everyone["layout"], "tiles");
    }

    #[test]
    fn the_login_program_is_found_after_an_update_too() {
        for own in [
            "/usr/lib/zestlogin/settings",
            "/usr/lib/zestlogin/settings (deleted)",
        ] {
            assert_eq!(login_program(own.as_ref()), Path::new("/usr/bin/zestlogin"));
        }
    }

    #[test]
    fn every_described_value_can_be_applied() {
        let folder = tempfile::tempdir().unwrap();
        let config = "monitor = \"DP-1\"\nfont = \"Noto\"\n[monitors.DP-3]\nscale = 1.3\n";
        let facts = facts(folder.path(), config);
        let mut values = Map::new();
        let mut nothing = Map::new();
        for (id, field) in fields(&describe(&facts, &Local::now())) {
            if field["type"] == "action" {
                continue;
            }
            nothing.insert(id.clone(), Json::Null);
            if field["type"] != "file" {
                values.insert(id, field["value"].clone());
            }
        }
        let wanted = sort(&facts, &values).unwrap();
        let mut everyone = wanted.everyone;
        everyone.remove("arrangement").unwrap();
        let new = configure::change(&facts.config, &everyone).unwrap();
        let effect = |text: &str| {
            let mut config = Config::parse(text).unwrap();
            config.monitors.retain(|_, one| *one != Picture::default());
            config
        };
        assert_eq!(effect(config), effect(&new));

        nothing.remove("arrangement");
        let wanted = sort(&facts, &nothing).unwrap();
        let new = configure::change(&facts.config, &wanted.everyone).unwrap();
        assert_eq!(new, "");
        assert_eq!(wanted.own.theme, Some(None));
        assert_eq!(wanted.own.background, Some(None));
        assert_eq!(wanted.own.effects, Some(None));
    }

    #[test]
    fn changes_are_sorted_by_who_may_make_them() {
        let folder = tempfile::tempdir().unwrap();
        let facts = facts(folder.path(), "hidden-users = [\"gone\"]\n");
        let wanted = sorted(
            &facts,
            json!({
                "own.background": "/a.png", "own.way": "spread", "scene": [["DP-1"]],
                "own.colours.accent": "#ffb779",
                "users": ["kim"], "monitors.DP-3.scale": "1.25", "monitors.DP-3.rotation": "90",
                "keyboard": "us intl", "num-lock": "on", "autologin": "sam",
                "screen-off-after": "0", "arrangement": [["DP-1", "DP-3"]],
            }),
        )
        .unwrap();
        assert_eq!(wanted.own.background, Some(Some("/a.png".into())));
        let cleared = [("DP-1".into(), None), ("DP-3".into(), None)];
        assert_eq!(wanted.own.monitors, cleared.into());
        assert_eq!(wanted.own.fit, Some(Fit::Spread));
        assert_eq!(
            wanted.own.theme,
            Some(Some("accent = \"#ffb779\"\n".into()))
        );
        assert_eq!(
            Json::Object(wanted.everyone),
            json!({
                "hidden-users": ["gone", "sam"],
                "monitors": {"DP-3": {"scale": 1.25, "rotation": 90}},
                "keyboard": {"layout": "us", "variant": "intl", "num-lock": true},
                "autologin": {"user": "sam"},
                "screen-off-after": 0,
                "arrangement": [["DP-1", "DP-3"]],
            })
        );
    }

    #[test]
    fn each_monitor_starts_with_the_common_picture() {
        let folder = tempfile::tempdir().unwrap();
        let facts = facts(folder.path(), "");
        std::fs::create_dir_all(&facts.folder).unwrap();
        let common = facts.folder.join("background.jpg");
        std::fs::write(&common, "").unwrap();
        let own = |changes| sorted(&facts, changes).unwrap().own;
        let each = own(json!({"own.way": "each", "own.monitors.DP-1": "/b.png"}));
        let wanted = [
            ("DP-1".into(), Some("/b.png".into())),
            ("DP-3".into(), Some(common.clone())),
        ];
        assert_eq!(each.monitors, wanted.into());
        assert_eq!((each.background, each.fit), (None, None));

        std::fs::remove_file(&common).unwrap();
        let big = facts.folder.join("monitor-DP-3.jpg");
        std::fs::write(&big, "").unwrap();
        let same = own(json!({"own.way": "repeat"}));
        assert_eq!(same.background, Some(Some(big)));
        assert_eq!(same.fit, Some(Fit::Repeat));
        assert!(same.monitors.values().all(Option::is_none));
        let other = own(json!({"own.way": "repeat", "own.background": "/c.png"}));
        assert_eq!(other.background, Some(Some("/c.png".into())));
    }

    #[test]
    fn effects_like_those_of_everyone_are_not_kept() {
        let folder = tempfile::tempdir().unwrap();
        let facts = facts(folder.path(), "[effects]\nfalling = \"snow\"\n");
        let own = |changes| sorted(&facts, changes).unwrap().own.effects;
        let effects = own(json!({"own.effects.pointer": ["ripples"], "own.effects.amount": 9}));
        let effects = effects.unwrap().unwrap();
        assert!(effects.ripples);
        assert_eq!((effects.falling, effects.amount), (Falling::Snow, 4.0));
        assert_eq!(own(json!({"own.effects.falling": "snow"})), Some(None));
        assert_eq!(own(json!({"own.effects.falling": null})), Some(None));
        assert_eq!(own(json!({"own.way": "auto"})), None);
        let trail = json!({"own.effects.pointer": ["gas", "particles"]});
        let effects = own(trail).unwrap().unwrap();
        assert!(effects.gas && effects.particles && !effects.ripples);
        let usual = json!({"own.effects.pointer": null});
        assert_eq!(own(usual), Some(None));
    }

    #[test]
    fn a_colour_file_is_changed_by_the_colours_with_it() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("theme.toml");
        std::fs::write(&file, "accent = \"#000000\"\ntext = \"#111111\"\n").unwrap();
        let facts = facts(folder.path(), "");
        let changes = json!({"own.theme": file, "own.colours.accent": "#ffb779"});
        let theme = sorted(&facts, changes).unwrap().own.theme.unwrap().unwrap();
        let palette = Palette::parse(&theme).unwrap();
        let texts: BTreeMap<_, _> = palette.texts().into_iter().collect();
        assert_eq!(
            (texts["accent"].as_str(), texts["text"].as_str()),
            ("#ffb779", "#111111")
        );
    }

    #[test]
    fn one_colour_is_changed_on_top_of_the_common_ones() {
        let folder = tempfile::tempdir().unwrap();
        let common = folder.path().join("common.toml");
        std::fs::write(&common, "text = \"#111111\"\n").unwrap();
        let config = format!("theme = {:?}\n", common.display().to_string());
        let facts = facts(folder.path(), &config);
        let described = fields(&describe(&facts, &Local::now()));
        assert_eq!(described["own.colours.text"]["value"], "#111111");
        assert_eq!(described["own.colours.text"]["usual"], "#111111");
        let wanted = sorted(&facts, json!({"own.colours.accent": "#ffb779"})).unwrap();
        let theme = wanted.own.theme.unwrap().unwrap();
        assert!(
            theme.contains("#111111") && theme.contains("#ffb779"),
            "{theme}"
        );
    }

    #[test]
    fn wrong_changes_are_refused() {
        let folder = tempfile::tempdir().unwrap();
        let facts = facts(folder.path(), "");
        for wrong in [
            json!({"session-folders": ["/tmp"]}),
            json!({"own.background": "wall.png"}),
            json!({"own.colours.accent": "blue"}),
            json!({"own.colours.sidebar": "#ffffff"}),
            json!({"own.monitors.a/b": "/a.png"}),
            json!({"own.way": "tile"}),
            json!({"own.fit": "auto"}),
            json!({"own.effects.falling": "frogs"}),
            json!({"own.effects.wind": "strong"}),
            json!({"own.effects.fog": true}),
            json!({"own.effects.pointer": "gas"}),
            json!({"own.effects.pointer": ["fog"]}),
            json!({"own.effects.pointer": [1]}),
            json!({"monitors.DP-1.mode": "big"}),
            json!({"arrangement": [["a b"]]}),
            json!({"users": "sam"}),
            json!({"num-lock": "maybe"}),
            json!({"x11-session-folders": ["/tmp"]}),
        ] {
            assert!(sorted(&facts, wrong.clone()).is_err(), "{wrong}");
        }
    }
}
