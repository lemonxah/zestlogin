use chrono::format::{Item, StrftimeItems};
use chrono::{DateTime, Local, Locale};
use std::collections::BTreeMap;
use std::sync::Arc;

const SYSTEM: [&str; 2] = ["/etc/locale.conf", "/etc/default/locale"];
const ENGLISH: &str = "en";

macro_rules! tables {
    ($($name:literal),* $(,)?) => {
        [$(($name, include_str!(concat!("../data/languages/", $name, ".toml")))),*]
    };
}

pub const LANGUAGES: [(&str, &str); 16] = tables![
    "af", "cs", "da", "de", "es", "fr", "it", "ja", "nl", "pl", "pt", "ru", "sv", "tr", "uk", "zh",
];

#[derive(Clone)]
pub struct Words {
    table: Option<Arc<BTreeMap<String, String>>>,
    pub language: String,
    locale: Locale,
}

impl Default for Words {
    fn default() -> Self {
        Self {
            table: None,
            language: ENGLISH.to_owned(),
            locale: Locale::POSIX,
        }
    }
}

fn language_of(name: &str) -> &str {
    name.split(['_', '.', '@', '-']).next().unwrap_or(name)
}

fn country_of(language: &str) -> String {
    match language {
        "af" => "ZA".into(),
        "cs" => "CZ".into(),
        "da" => "DK".into(),
        "en" => "US".into(),
        "ja" => "JP".into(),
        "sv" => "SE".into(),
        "uk" => "UA".into(),
        "zh" => "CN".into(),
        other => other.to_uppercase(),
    }
}

fn locale_of(name: &str) -> Option<Locale> {
    let (start, modifier) = name.split_once('@').unwrap_or((name, ""));
    let start = start.split('.').next().unwrap_or(start).replace('-', "_");
    let with = format!("{start}@{modifier}");
    with.as_str()
        .try_into()
        .or_else(|_| start.as_str().try_into())
        .or_else(|_| {
            let country = country_of(&start);
            format!("{start}_{country}").as_str().try_into()
        })
        .ok()
}

fn table(text: &str) -> BTreeMap<String, String> {
    toml::from_str(text).unwrap_or_default()
}

fn setting(names: &[&str], read: impl Fn(&str) -> Option<String>) -> Option<String> {
    names
        .iter()
        .find_map(|name| read(name).filter(|value| !value.is_empty()))
}

fn of_the_system(names: &[&str]) -> String {
    let own = setting(names, |name| std::env::var(name).ok());
    own.or_else(|| {
        SYSTEM.iter().find_map(|file| {
            let text = std::fs::read_to_string(file).ok()?;
            setting(names, |name| {
                text.lines()
                    .filter_map(|line| line.trim().strip_prefix(name)?.strip_prefix('='))
                    .map(|value| value.trim_matches(['"', '\'']).to_owned())
                    .next_back()
            })
        })
    })
    .unwrap_or_default()
}

impl Words {
    pub fn of(language: &str, time: &str) -> Self {
        let name = language_of(language);
        let known = LANGUAGES.iter().find(|(known, _)| *known == name);
        Self {
            table: known.map(|(_, text)| Arc::new(table(text))),
            language: known.map_or(ENGLISH, |(known, _)| known).to_owned(),
            locale: locale_of(time).unwrap_or(Locale::POSIX),
        }
    }

    pub fn chosen(language: &str) -> Self {
        if language.is_empty() {
            Self::of(
                &of_the_system(&["LC_ALL", "LC_MESSAGES", "LANG"]),
                &of_the_system(&["LC_ALL", "LC_TIME", "LANG"]),
            )
        } else {
            Self::of(language, language)
        }
    }

    pub fn say(&self, text: &str) -> String {
        self.table
            .as_ref()
            .and_then(|table| table.get(text))
            .map_or(text, String::as_str)
            .to_owned()
    }

    pub fn with(&self, text: &str, parts: &[&str]) -> String {
        let mut parts = parts.iter();
        let text = self.say(text);
        let mut pieces = text.split("{}");
        let mut whole = pieces.next().unwrap_or_default().to_owned();
        for piece in pieces {
            whole.push_str(parts.next().unwrap_or(&""));
            whole.push_str(piece);
        }
        whole
    }

    pub fn time(&self, time: &DateTime<Local>, format: &str) -> String {
        let items = StrftimeItems::new_with_locale(format, self.locale);
        if items.clone().any(|item| item == Item::Error) {
            return time.format(format).to_string();
        }
        time.format_localized_with_items(items, self.locale)
            .to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_language_has_every_text_with_its_gaps() {
        let first = table(LANGUAGES[0].1);
        assert!(first.len() > 30);
        for (language, text) in LANGUAGES {
            let table: BTreeMap<String, String> =
                toml::from_str(text).unwrap_or_else(|error| panic!("{language}: {error}"));
            let keys = |table: &BTreeMap<String, String>| table.keys().cloned().collect::<Vec<_>>();
            assert_eq!(keys(&table), keys(&first), "{language}");
            for (english, own) in &table {
                assert!(!own.trim().is_empty(), "{language}: {english}");
                let gaps = |text: &str| text.matches("{}").count();
                assert_eq!(gaps(english), gaps(own), "{language}: {english}");
            }
            assert!(locale_of(language).is_some(), "{language} has no dates");
        }
    }

    #[test]
    fn names_of_locales_are_read() {
        for name in ["de_DE.UTF-8", "de", "de_AT@euro", "de-CH"] {
            assert_eq!(Words::of(name, name).language, "de", "{name}");
        }
        for name in ["", "C.UTF-8", "en_ZA.UTF-8", "tlh"] {
            assert_eq!(Words::of(name, name).say("Password"), "Password", "{name}");
        }
        assert_eq!(locale_of("en_ZA.UTF-8"), Some(Locale::en_ZA));
    }

    #[test]
    fn dates_are_translated() {
        let time = "2026-12-29T17:04:00+00:00"
            .parse::<DateTime<chrono::FixedOffset>>()
            .unwrap()
            .naive_local()
            .and_local_timezone(Local)
            .unwrap();
        let day = |name| Words::of(name, name).time(&time, "%A, %-d %B");
        assert_eq!(day("en"), "Tuesday, 29 December");
        assert_eq!(day("de"), "Dienstag, 29 Dezember");
        assert_eq!(day("af_ZA.UTF-8"), "Dinsdag, 29 Desember");
    }

    #[test]
    fn gaps_are_filled() {
        let words = Words::default();
        let text = words.with("Press {} again to confirm", &["Restart"]);
        assert_eq!(text, "Press Restart again to confirm");
        assert_eq!(words.with("{} and {}", &["one"]), "one and ");
    }
}
