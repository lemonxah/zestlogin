use crate::config::Keyboard;
use serde::{Deserialize, Serialize};
use std::path::Path;
use xkbcommon::xkb::{self, Keycode, Keymap, Keysym};

const CONSOLE: &str = "/etc/vconsole.conf";
const DEBIAN: &str = "/etc/default/keyboard";
const X11: &str = "/etc/X11/xorg.conf.d/00-keyboard.conf";
const MODELS: &str = "/usr/share/systemd/kbd-model-map";
const NAMES: &str = "/usr/share/X11/xkb/rules/evdev.lst";
const OFFSET: u32 = 8;
const LEVELS: u32 = 4;
const ROWS: [&[u32]; 4] = [
    &[41, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13],
    &[16, 17, 18, 19, 20, 21, 22, 23, 24, 25, 26, 27],
    &[30, 31, 32, 33, 34, 35, 36, 37, 38, 39, 40, 43],
    &[86, 44, 45, 46, 47, 48, 49, 50, 51, 52, 53],
];

pub type Key = Vec<Option<char>>;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Layout {
    pub name: String,
    pub short: String,
    pub rows: Vec<Vec<Key>>,
}

fn shell_value<'a>(text: &'a str, name: &str) -> Option<&'a str> {
    text.lines()
        .filter_map(|line| line.trim().strip_prefix(name)?.strip_prefix('='))
        .map(|value| value.trim().trim_matches(['"', '\'']))
        .rfind(|value| !value.is_empty())
}

fn of_names(text: &str) -> Option<Keyboard> {
    let read = |name| shell_value(text, name).unwrap_or_default().to_owned();
    Some(Keyboard {
        layout: shell_value(text, "XKBLAYOUT")?.to_owned(),
        variant: read("XKBVARIANT"),
        model: read("XKBMODEL"),
        options: shell_value(text, "XKBOPTIONS").map(str::to_owned),
        ..Keyboard::default()
    })
}

fn of_x11(text: &str) -> Option<Keyboard> {
    let read = |wanted: &str| {
        text.lines().find_map(|line| {
            let mut words = line.split('"').skip(1).step_by(2);
            (words.next()?.eq_ignore_ascii_case(wanted)).then_some(())?;
            words.next().map(str::to_owned)
        })
    };
    Some(Keyboard {
        layout: read("XkbLayout").filter(|layout| !layout.is_empty())?,
        variant: read("XkbVariant").unwrap_or_default(),
        model: read("XkbModel").unwrap_or_default(),
        options: read("XkbOptions"),
        ..Keyboard::default()
    })
}

fn of_console(text: &str, models: &str) -> Option<Keyboard> {
    let wanted = shell_value(text, "KEYMAP")?;
    let fields = models
        .lines()
        .filter(|line| !line.starts_with('#'))
        .map(|line| line.split_whitespace().collect::<Vec<_>>())
        .find(|fields| fields.len() >= 4 && fields[0] == wanted);
    let read = |at: usize| {
        let field = fields.as_ref()?.get(at)?;
        (*field != "-").then(|| (*field).to_owned())
    };
    let plain = || {
        let name = wanted.split(['-', '_']).next().unwrap_or(wanted);
        let is_known = name.len() == 2 && name.chars().all(|letter| letter.is_ascii_lowercase());
        is_known.then(|| name.to_owned())
    };
    Some(Keyboard {
        layout: read(1).or_else(plain)?,
        model: read(2).unwrap_or_default(),
        variant: read(3).unwrap_or_default(),
        ..Keyboard::default()
    })
}

fn of_files(read: impl Fn(&str) -> String) -> Option<Keyboard> {
    let console = read(CONSOLE);
    of_names(&console)
        .or_else(|| of_names(&read(DEBIAN)))
        .or_else(|| of_x11(&read(X11)))
        .or_else(|| of_console(&console, &read(MODELS)))
}

pub fn of_the_system() -> Keyboard {
    of_files(|file| std::fs::read_to_string(file).unwrap_or_default()).unwrap_or_default()
}

impl Keyboard {
    pub fn or_of_the_system(self) -> Self {
        if self.layout.is_empty() {
            let system = of_the_system();
            Self {
                model: if self.model.is_empty() {
                    system.model
                } else {
                    self.model
                },
                options: self.options.or(system.options),
                layout: system.layout,
                variant: system.variant,
                num_lock: self.num_lock,
            }
        } else {
            self
        }
    }
}

fn short(name: &str, names: &str) -> String {
    let mut part = "";
    let mut code = None;
    for line in names.lines() {
        if let Some(name) = line.strip_prefix('!') {
            part = name.trim();
            continue;
        }
        let Some((first, title)) = line.trim().split_once(char::is_whitespace) else {
            continue;
        };
        let title = title.trim();
        code = match part {
            "layout" if title == name => Some(first),
            "variant" => title
                .split_once(':')
                .filter(|(_, title)| title.trim() == name)
                .map(|(layout, _)| layout),
            _ => None,
        };
        if code.is_some() {
            break;
        }
    }
    let code = code.unwrap_or(name);
    code.chars().take(2).collect::<String>().to_uppercase()
}

fn letter(symbol: Keysym) -> Option<char> {
    symbol.key_char().filter(|letter| !letter.is_control())
}

fn rows(keymap: &Keymap, layout: u32) -> Vec<Vec<Key>> {
    let key = |code: &u32| {
        let code = Keycode::new(code + OFFSET);
        let levels = keymap.num_levels_for_key(code, layout).min(LEVELS);
        (0..levels)
            .map(|level| {
                let symbols = keymap.key_get_syms_by_level(code, layout, level);
                symbols.first().copied().and_then(letter)
            })
            .collect::<Key>()
    };
    ROWS.iter()
        .map(|row| {
            row.iter()
                .map(key)
                .filter(|key| key.iter().any(Option::is_some))
        })
        .map(Iterator::collect)
        .collect()
}

fn read(keymap: &Keymap) -> Vec<Layout> {
    let names = std::fs::read_to_string(NAMES).unwrap_or_default();
    (0..keymap.num_layouts())
        .map(|at| {
            let name = keymap.layout_get_name(at).to_owned();
            Layout {
                short: short(&name, &names),
                rows: rows(keymap, at),
                name,
            }
        })
        .collect()
}

pub fn layouts(wanted: &Keyboard) -> Vec<Layout> {
    let context = xkb::Context::new(xkb::CONTEXT_NO_FLAGS);
    let make = |keyboard: &Keyboard| {
        Keymap::new_from_names(
            &context,
            "",
            &keyboard.model,
            &keyboard.layout,
            &keyboard.variant,
            keyboard.options.clone(),
            xkb::KEYMAP_COMPILE_NO_FLAGS,
        )
    };
    make(wanted)
        .or_else(|| make(&Keyboard::default()))
        .map(|keymap| read(&keymap))
        .unwrap_or_default()
}

pub fn layouts_of(keymap: String) -> Vec<Layout> {
    let context = xkb::Context::new(xkb::CONTEXT_NO_FLAGS);
    Keymap::new_from_string(
        &context,
        keymap,
        xkb::KEYMAP_FORMAT_TEXT_V1,
        xkb::KEYMAP_COMPILE_NO_FLAGS,
    )
    .map(|keymap| read(&keymap))
    .unwrap_or_default()
}

pub fn has_names() -> bool {
    Path::new(NAMES).exists()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn keyboard(layout: &str, variant: &str) -> Keyboard {
        Keyboard {
            layout: layout.into(),
            variant: variant.into(),
            ..Keyboard::default()
        }
    }

    #[test]
    fn the_layout_of_the_system_is_found_in_every_distribution() {
        let files = |wanted: &'static [(&'static str, &'static str)]| {
            of_files(|file| {
                let found = wanted.iter().find(|(name, _)| *name == file);
                found
                    .map(|(_, text)| (*text).to_owned())
                    .unwrap_or_default()
            })
        };
        let arch = files(&[(
            CONSOLE,
            "KEYMAP=de-latin1\nXKBLAYOUT=de\nXKBVARIANT=\"neo\"\n",
        )]);
        assert_eq!(arch, Some(keyboard("de", "neo")));
        let debian = files(&[(DEBIAN, "XKBLAYOUT=\"fr,us\"\nXKBVARIANT=\"\"\n")]);
        assert_eq!(debian, Some(keyboard("fr,us", "")));
        let x11 = "Section \"InputClass\"\n Option \"XkbLayout\" \"cz\"\n Option \"XkbVariant\" \"qwerty\"\nEndSection\n";
        assert_eq!(of_x11(x11), Some(keyboard("cz", "qwerty")));
        let models = "# console\nuk\tgb\tpc105\t-\tterminate\nsg ch pc105 de_nodeadkeys -\n";
        let console = files(&[(CONSOLE, "KEYMAP=uk\n"), (MODELS, "uk gb pc105 - x\n")]);
        assert_eq!(console.unwrap().layout, "gb");
        assert_eq!(
            of_console("KEYMAP=sg", models).unwrap().variant,
            "de_nodeadkeys"
        );
        assert_eq!(of_console("KEYMAP=fr-bepo", models).unwrap().layout, "fr");
        assert_eq!(of_console("KEYMAP=dvorak", models), None);
        assert_eq!(files(&[]), None);
    }

    #[test]
    fn a_layout_of_the_configuration_is_kept() {
        let wanted = keyboard("de", "nodeadkeys");
        assert_eq!(wanted.clone().or_of_the_system(), wanted);
    }

    #[test]
    fn the_keys_of_a_layout_are_read() {
        let found = layouts(&keyboard("us,de", ""));
        assert_eq!(found.len(), 2);
        let first = |layout: &Layout| {
            layout.rows[1]
                .iter()
                .take(6)
                .map(|key| key[0])
                .collect::<Option<String>>()
        };
        assert_eq!(first(&found[0]).as_deref(), Some("qwerty"));
        assert_eq!(first(&found[1]).as_deref(), Some("qwertz"));
        assert_eq!(found[0].rows[0][1][..2], [Some('1'), Some('!')]);
        assert!(found.iter().all(|layout| layout.rows.len() == ROWS.len()));
        if has_names() {
            assert_eq!([&found[0].short, &found[1].short], ["US", "DE"]);
        }
    }

    #[test]
    fn a_wrong_layout_gives_the_usual_one() {
        let found = layouts(&keyboard("surely-not-there", ""));
        assert_eq!(found[0].rows[1][0][0], Some('q'));
    }

    #[test]
    fn variants_are_named_like_their_layout() {
        let names = "! layout\n  us  English (US)\n  de  German\n! variant\n  nodeadkeys  de: German (no dead keys)\n";
        assert_eq!(short("German (no dead keys)", names), "DE");
        assert_eq!(short("English (US)", names), "US");
        assert_eq!(short("Klingon", names), "KL");
    }
}
