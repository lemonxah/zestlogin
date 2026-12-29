use serde::{Deserialize, Serialize};
use std::io::ErrorKind;
use std::path::Path;
use toml_edit::{DocumentMut, value};

#[derive(Serialize, Deserialize, Debug, Clone, Copy, Default, PartialEq, Eq)]
#[serde(default, deny_unknown_fields, rename_all = "kebab-case")]
pub struct Config {
    pub lock_with_screen: bool,
    pub lock_before_sleep: bool,
}

pub const LOCK_WITH_SCREEN: &str = "lock-with-screen";
pub const LOCK_BEFORE_SLEEP: &str = "lock-before-sleep";

fn text(file: &Path) -> Result<String, String> {
    match std::fs::read_to_string(file) {
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(String::new()),
        text => text.map_err(|error| format!("{}: {error}", file.display())),
    }
}

impl Config {
    pub fn load(file: &Path) -> Result<Self, String> {
        toml::from_str(&text(file)?).map_err(|error| format!("{}: {error}", file.display()))
    }

    pub fn watches(self) -> bool {
        self.lock_with_screen || self.lock_before_sleep
    }
}

pub fn change(file: &Path, changes: &[(&str, Option<bool>)]) -> Result<(), String> {
    let failed = |error: &dyn ToString| format!("{}: {}", file.display(), error.to_string());
    let mut document: DocumentMut = text(file)?.parse().map_err(|error| failed(&error))?;
    for (name, wanted) in changes {
        match wanted {
            Some(wanted) => document[name] = value(*wanted),
            None => drop(document.remove(name)),
        }
    }
    let changed = document.to_string();
    toml::from_str::<Config>(&changed).map_err(|error| failed(&error))?;
    crate::vault::write(file, changed.as_bytes()).map_err(|error| failed(&error))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_setting_is_changed_and_the_rest_is_kept() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("zestsecrets/config.toml");
        assert_eq!(Config::load(&file).unwrap(), Config::default());
        change(&file, &[(LOCK_WITH_SCREEN, Some(true))]).unwrap();
        assert!(Config::load(&file).unwrap().lock_with_screen);
        std::fs::write(&file, "# kept\nlock-with-screen = true\n").unwrap();
        let both = [(LOCK_WITH_SCREEN, None), (LOCK_BEFORE_SLEEP, Some(true))];
        change(&file, &both).unwrap();
        let text = std::fs::read_to_string(&file).unwrap();
        assert!(!text.contains(LOCK_WITH_SCREEN), "{text}");
        let config = Config::load(&file).unwrap();
        assert!(config.lock_before_sleep && !config.lock_with_screen && config.watches());
    }

    #[test]
    fn a_mistake_is_named_and_not_overwritten() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("config.toml");
        std::fs::write(&file, "lock-with-scren = true\n").unwrap();
        assert!(Config::load(&file).unwrap_err().contains("lock-with-scren"));
        assert!(change(&file, &[(LOCK_WITH_SCREEN, Some(true))]).is_err());
        let text = std::fs::read_to_string(&file).unwrap();
        assert_eq!(text, "lock-with-scren = true\n");
    }
}
