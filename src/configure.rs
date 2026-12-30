use crate::arrangement::Arrangement;
use crate::config::{self, Config};
use crate::design::Design;
use crate::look::is_a_monitor;
use crate::{service, shell};
use nix::unistd::{Uid, User, setgid, setgroups, setuid};
use serde_json::{Map, Value as Json};
use std::fs::{File, Permissions};
use std::io::{ErrorKind, Read, Write};
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use toml_edit::{Array, DocumentMut, Item, Table, TableLike, Value};

const LONGEST: u64 = 1 << 20;
const PLAIN: [&str; 15] = [
    "layout",
    "panels",
    "monitor",
    "font",
    "clock",
    "date",
    "language",
    "hidden-users",
    "other-users",
    "fingerprint",
    "power-buttons",
    "lock-power-buttons",
    "screen-off-after",
    "screen-keyboard",
    "speech",
];
const AUTOLOGIN: [&str; 2] = ["user", "session"];
const MONITOR: [&str; 3] = ["mode", "scale", "rotation"];
const KEYBOARD: [&str; 5] = ["layout", "variant", "model", "options", "num-lock"];

pub type Changes = Map<String, Json>;

fn text(error: impl ToString) -> String {
    error.to_string()
}

fn value(json: &Json) -> Option<Value> {
    match json {
        Json::Bool(yes) => Some((*yes).into()),
        Json::Number(number) => number
            .as_i64()
            .map(Value::from)
            .or_else(|| number.as_f64().map(Value::from)),
        Json::String(text) => Some(text.as_str().into()),
        Json::Array(all) => all
            .iter()
            .map(value)
            .collect::<Option<Array>>()
            .map(Value::from),
        Json::Null | Json::Object(_) => None,
    }
}

fn put(table: &mut dyn TableLike, name: &str, json: &Json) -> Result<(), String> {
    if json.is_null() {
        table.remove(name);
        return Ok(());
    }
    let mut new = value(json).ok_or_else(|| format!("{name} cannot be a group"))?;
    match table.get_mut(name).and_then(Item::as_value_mut) {
        Some(old) => {
            *new.decor_mut() = old.decor().clone();
            *old = new;
        }
        None => {
            table.insert(name, new.into());
        }
    }
    Ok(())
}

fn group(
    table: &mut dyn TableLike,
    way: &[&str],
    parts: &Changes,
    known: &[&str],
) -> Result<(), String> {
    let Some((name, rest)) = way.split_first() else {
        for (name, json) in parts {
            if !known.contains(&name.as_str()) {
                return Err(format!("{name} cannot be changed here"));
            }
            put(table, name, json)?;
        }
        return Ok(());
    };
    if table.get(name).is_none() {
        let mut new = Table::new();
        new.set_implicit(!rest.is_empty());
        table.insert(name, Item::Table(new));
    }
    let inner = table
        .get_mut(name)
        .and_then(Item::as_table_like_mut)
        .ok_or_else(|| format!("{name} is not a table"))?;
    group(inner, rest, parts, known)?;
    if inner.is_empty() {
        table.remove(name);
    }
    Ok(())
}

fn is_a_keyboard_name(json: &Json) -> bool {
    let fits = |letter: char| letter.is_ascii_alphanumeric() || "_-,:+().".contains(letter);
    json.is_null() || json.is_boolean() || json.as_str().is_some_and(|name| name.chars().all(fits))
}

fn is_a_layout(name: &str) -> bool {
    let is_a_file = Path::new(name).is_absolute() && name.ends_with(".toml");
    Design::named(name).is_some() || is_a_file
}

fn is_a_name(json: &Json) -> bool {
    json.is_null()
        || json
            .as_str()
            .is_some_and(|name| crate::users::User::typed(name).is_some())
}

pub fn change(old: &str, changes: &Changes) -> Result<String, String> {
    let mut document: DocumentMut = old
        .parse()
        .map_err(|error| format!("{} has a mistake: {error}", config::FILE))?;
    for (name, json) in changes {
        match (name.as_str(), json) {
            ("keyboard", Json::Object(parts)) => {
                if !parts.values().all(is_a_keyboard_name) {
                    return Err("this is not the name of a keyboard layout".into());
                }
                group(document.as_table_mut(), &["keyboard"], parts, &KEYBOARD)?;
            }
            ("autologin", Json::Object(parts)) => {
                if !parts.values().all(is_a_name) {
                    return Err("this is not the name of a user or a session".into());
                }
                group(document.as_table_mut(), &["autologin"], parts, &AUTOLOGIN)?;
            }
            ("monitors", Json::Object(monitors)) => {
                for (monitor, parts) in monitors {
                    let parts = parts
                        .as_object()
                        .filter(|_| is_a_monitor(monitor))
                        .ok_or_else(|| format!("{monitor} is not the name of a monitor"))?;
                    let way = ["monitors", monitor.as_str()];
                    group(document.as_table_mut(), &way, parts, &MONITOR)?;
                }
            }
            ("clock" | "date", Json::String(format)) if !config::is_a_time_format(format) => {
                return Err(format!("{format} is not a time format"));
            }
            ("layout", Json::String(name)) if !is_a_layout(name) => {
                return Err(format!("{name} is not a layout"));
            }
            (name, json) if PLAIN.contains(&name) => put(document.as_table_mut(), name, json)?,
            _ => return Err(format!("{name} cannot be changed here")),
        }
    }
    let new = document.to_string();
    Config::parse(&new).map_err(|error| format!("{} has a mistake: {error}", config::FILE))?;
    Ok(new)
}

pub fn arrangement(json: &Json) -> Result<Arrangement, String> {
    let arrangement: Arrangement = serde_json::from_value(json.clone()).map_err(text)?;
    let wrong = arrangement
        .rows
        .iter()
        .flatten()
        .find(|name| !is_a_monitor(name));
    match wrong {
        Some(name) => Err(format!("{name} is not the name of a monitor")),
        None => Ok(arrangement.without_repeats()),
    }
}

pub fn read(file: &Path) -> Result<String, String> {
    match std::fs::read_to_string(file) {
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(String::new()),
        read => read.map_err(|error| format!("{}: {error}", file.display())),
    }
}

fn save(file: &Path, new: &str) -> Result<(), String> {
    if file.is_symlink() {
        let file = file.display();
        return Err(format!("{file} is a link. Change the file it points to"));
    }
    let part = file.with_extension("new");
    let write = || {
        std::fs::create_dir_all(file.parent().unwrap_or(Path::new("/")))?;
        let mut target = File::create(&part)?;
        target.set_permissions(Permissions::from_mode(0o644))?;
        target.write_all(new.as_bytes())?;
        target.sync_all()?;
        std::fs::rename(&part, file)
    };
    write().map_err(|error| format!("{}: {error}", file.display()))
}

fn become_the_login_screen() -> Result<(), String> {
    let account = User::from_name(service::USER)
        .map_err(text)?
        .ok_or_else(|| format!("the user {} does not exist", service::USER))?;
    setgroups(&[]).map_err(text)?;
    setgid(account.gid).map_err(text)?;
    setuid(account.uid).map_err(text)
}

pub fn run(input: impl Read) -> Result<(), String> {
    if !Uid::effective().is_root() {
        return Err("configure needs root. Use: pkexec zestlogin configure".into());
    }
    let mut changes: Changes = serde_json::from_reader(input.take(LONGEST)).map_err(text)?;
    let arranged = changes
        .remove("arrangement")
        .map(|json| arrangement(&json))
        .transpose()?;
    let file = Path::new(config::FILE);
    let old = read(file)?;
    let new = change(&old, &changes)?;
    if new != old {
        save(file, &new)?;
    }
    if let Some(arranged) = arranged {
        become_the_login_screen()?;
        let file = shell::monitors_file(Path::new(shell::STATE));
        let mut known = Arrangement::load(&file);
        known.merge(&arranged);
        known
            .save(&file)
            .map_err(|error| format!("{}: {error}", file.display()))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn changed(old: &str, changes: Json) -> Result<String, String> {
        change(old, changes.as_object().unwrap())
    }

    #[test]
    fn a_change_keeps_the_rest_of_the_file() {
        let old = "# mine\nclock = \"%H\" # short\nbackground = \"/a.png\"\n\n[monitors.DP-1]\nscale = 2\nbackground = \"/b.png\"\n";
        let new = changed(
            old,
            json!({
                "clock": "%H:%M",
                "monitor": "DP-3",
                "monitors": {"DP-1": {"scale": null, "mode": "1920x1080@60"}, "DP-3": {"scale": 1.25}},
                "keyboard": {"layout": "us", "variant": "intl"},
            }),
        )
        .unwrap();
        for part in [
            "# mine\nclock = \"%H:%M\" # short\n",
            "background = \"/a.png\"",
            "[monitors.DP-1]\nbackground = \"/b.png\"\nmode = \"1920x1080@60\"\n",
            "[monitors.DP-3]\nscale = 1.25\n",
        ] {
            assert!(new.contains(part), "{part} is not in\n{new}");
        }
        let config = Config::parse(&new).unwrap();
        assert_eq!(config.monitor.as_deref(), Some("DP-3"));
        assert_eq!(config.keyboard.variant, "intl");
    }

    #[test]
    fn a_file_is_made_and_emptied() {
        let new = changed("", json!({"monitors": {"DP-1": {"rotation": 90}}})).unwrap();
        assert_eq!(new, "[monitors.DP-1]\nrotation = 90\n");
        let empty = changed(&new, json!({"monitors": {"DP-1": {"rotation": null}}})).unwrap();
        assert_eq!(empty, "");
    }

    #[test]
    fn only_harmless_keys_can_be_changed() {
        for wrong in [
            json!({"session-folders": ["/tmp"]}),
            json!({"console-session-folders": ["/tmp"]}),
            json!({"theme": "/etc/shadow"}),
            json!({"background": "/etc/shadow"}),
            json!({"monitors": {"DP-1": {"background": "/etc/shadow"}}}),
            json!({"monitors": {"../DP-1": {"scale": 1}}}),
            json!({"monitors": {"DP-1": {"scale": 9}}}),
            json!({"monitors": {"DP-1": {"mode": "big"}}}),
            json!({"monitors": {"DP-1": {"rotation": 45}}}),
            json!({"keyboard": {"layout": "../../etc/passwd"}}),
            json!({"keyboard": {"rules": "evdev"}}),
            json!({"clock": "%Q"}),
            json!({"clock": 5}),
            json!({"hidden-users": "sam"}),
            json!({"hidden-users": {"a": 1}}),
            json!({"x11-session-folders": ["/tmp"]}),
            json!({"autologin": {"user": "../sam"}}),
            json!({"autologin": {"user": true}}),
            json!({"autologin": {"password": "a"}}),
            json!({"autologin": "sam"}),
            json!({"power-buttons": ["explode"]}),
            json!({"screen-off-after": -1}),
            json!({"screen-keyboard": "big"}),
            json!({"keyboard": {"layout": true}}),
        ] {
            assert!(changed("", wrong.clone()).is_err(), "{wrong}");
        }
    }

    #[test]
    fn a_file_with_a_mistake_is_not_replaced() {
        for broken in ["clock = ", "clokc = \"%H\"\n"] {
            let error = changed(broken, json!({"clock": "%H:%M"})).unwrap_err();
            assert!(error.contains("has a mistake"), "{error}");
        }
    }

    #[test]
    fn a_link_is_not_followed() {
        let folder = tempfile::tempdir().unwrap();
        let (file, link) = (folder.path().join("a"), folder.path().join("b"));
        save(&file, "new").unwrap();
        assert_eq!(read(&file).unwrap(), "new");
        std::os::unix::fs::symlink(&file, &link).unwrap();
        assert!(save(&link, "other").unwrap_err().contains("is a link"));
        assert_eq!(read(&file).unwrap(), "new");
    }

    #[test]
    fn the_names_of_an_arrangement_are_checked() {
        let good = arrangement(&json!([["DP-2", "DP-3"], ["DP-2"]])).unwrap();
        assert_eq!(good.rows, [["DP-2", "DP-3"]]);
        for wrong in [json!([["a b"]]), json!([["a\nb"]]), json!("DP-1")] {
            assert!(arrangement(&wrong).is_err(), "{wrong}");
        }
    }
}
