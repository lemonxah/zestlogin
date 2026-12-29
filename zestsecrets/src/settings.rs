use crate::bus::Shared;
use crate::config::{self, Config, LOCK_BEFORE_SLEEP, LOCK_WITH_SCREEN};
use crate::exchange::{self, needs_password, write_new};
use crate::passwordless::{self, COMMAND, PROGRAM};
use crate::seal::Lock;
use crate::slot::{Kind, find, public};
use crate::vault::Collection;
use crate::{control, gnome, recovery};
use chrono::Local;
use serde_json::{Map, Value as Json, json};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use tokio::process::Command;
use zbus::object_server::SignalEmitter;
use zbus::{Connection, fdo, interface};
use zeroize::Zeroizing;

pub const NAME: &str = "org.zest.Secrets";
pub const PATH: &str = "/org/zest/Settings1";

const PASSWORDLESS: &str = "passwordless";
const RECOVERY_FILE: &str = "zestsecrets-recovery-key.txt";
const LOCKED: &str = "The keyring is locked, so nothing was done.";

pub struct Settings {
    shared: Shared,
    changing: tokio::sync::Mutex<()>,
}

struct Facts {
    exists: bool,
    locked: bool,
    provider: bool,
    entries: usize,
    passwordless: bool,
    recovery: bool,
    gnome: bool,
    config: Config,
    problem: Option<String>,
}

fn text(error: impl ToString) -> String {
    error.to_string()
}

fn state_of(facts: &Facts) -> String {
    let state = match (facts.exists, facts.locked) {
        (false, _) => "Not created yet",
        (true, true) => "Locked",
        (true, false) => "Unlocked",
    };
    let programs = if facts.provider {
        "Programs use this keyring"
    } else {
        "Programs use another keyring"
    };
    let recovery = if facts.recovery { "yes" } else { "no" };
    format!(
        "{state}. Entries: {}. {programs}. Recovery key: {recovery}.",
        facts.entries
    )
}

fn action(id: &str, label: &str, button: &str, help: &str) -> Json {
    json!({"id": id, "label": label, "type": "action", "button": button, "help": help})
}

fn toggle(id: &str, label: &str, value: bool, help: &str) -> Json {
    json!({"id": id, "label": label, "type": "toggle", "value": value, "usual": false, "help": help})
}

fn describe(facts: &Facts) -> Json {
    let mut copies = vec![
        action(
            "recovery",
            "Recovery key",
            "Make",
            &format!(
                "Opens the keyring when the password is lost. It is saved to {RECOVERY_FILE} in your home folder. Print it or move it to another device, because whoever has it can open the keyring. A new key replaces the old one."
            ),
        ),
        action(
            "export",
            "Export",
            "Save",
            "Saves all entries to a file in your home folder, with a password of its own. \"zestsecrets import\" reads it.",
        ),
    ];
    if facts.gnome {
        copies.push(action(
            "import-gnome",
            "GNOME Keyring",
            "Import",
            "Copies the entries of the keyrings that GNOME Keyring has saved. They stay there too.",
        ));
    }
    json!({
        "protocol": 1,
        "problem": facts.problem,
        "pages": [{
            "title": "Keyring",
            "note": "Keeps the passwords that programs save. Logging in unlocks it.",
            "groups": [
                {"title": "State", "note": state_of(facts), "fields": [
                    action("unlock", "Unlock", "Unlock", "Asks for the password. If there is no keyring yet, it is created."),
                    action("lock", "Lock", "Lock", "Programs then ask for the password when they need an entry."),
                ]},
                {"title": "Password", "fields": [
                    action("password", "Password of the keyring", "Change", "With your login password, logging in unlocks the keyring."),
                    toggle(PASSWORDLESS, "Unlock without a password", facts.passwordless,
                        "Also unlocks when you log in with a fingerprint or automatically. The key is kept by the system, in its TPM chip if there is one."),
                ]},
                {"title": "Lock", "note": "The lock screen has to unlock the keyring again, as the one of zestlogin does with your password. With other lock screens, programs ask for the password.", "fields": [
                    toggle(LOCK_WITH_SCREEN, "With the screen", facts.config.lock_with_screen, ""),
                    toggle(LOCK_BEFORE_SLEEP, "Before the computer sleeps", facts.config.lock_before_sleep, ""),
                ]},
                {"title": "Copies", "fields": copies},
            ],
        }],
    })
}

fn wanted(changes: &str) -> Result<Vec<(String, Option<bool>)>, String> {
    let changes: Map<String, Json> = serde_json::from_str(changes).map_err(text)?;
    changes
        .into_iter()
        .map(|(id, value)| {
            if ![LOCK_WITH_SCREEN, LOCK_BEFORE_SLEEP, PASSWORDLESS].contains(&id.as_str()) {
                return Err(format!("{id} is not a setting"));
            }
            match value {
                Json::Null => Ok((id, None)),
                Json::Bool(value) => Ok((id, Some(value))),
                other => Err(format!("{other} does not fit {id}")),
            }
        })
        .collect()
}

fn home() -> Result<PathBuf, String> {
    let home = std::env::var_os("HOME").ok_or("HOME is not set")?;
    Ok(home.into())
}

fn new_file(name: &str) -> Result<PathBuf, String> {
    let file = home()?.join(name);
    if file.exists() {
        return Err(format!(
            "{} exists already. Move it or delete it first.",
            file.display()
        ));
    }
    Ok(file)
}

fn save(file: &Path, bytes: &[u8]) -> Result<(), String> {
    write_new(file, bytes).map_err(|error| format!("{}: {error}", file.display()))
}

async fn ask_the_system(word: &str) -> Result<Vec<u8>, String> {
    let answer = Command::new("systemd-run")
        .args(["--user", "--pipe", "--wait", "--collect", "--quiet", "--"])
        .args(["pkexec", PROGRAM, COMMAND, word])
        .stdin(Stdio::null())
        .output()
        .await
        .map_err(text)?;
    if answer.status.success() {
        return Ok(answer.stdout);
    }
    let messages = String::from_utf8_lossy(&answer.stderr);
    let last = messages.lines().rfind(|line| !line.trim().is_empty());
    Err(format!(
        "The system did not change its key: {}",
        last.unwrap_or("permission was refused")
    ))
}

impl Settings {
    pub fn new(shared: Shared) -> Self {
        Self {
            shared,
            changing: tokio::sync::Mutex::default(),
        }
    }

    fn facts(&self) -> Facts {
        let config = *self.shared.config().borrow();
        let mut state = self.shared.state();
        state.vault.refresh();
        let slots = state.vault.door().map(|door| door.slots.clone());
        let slots = slots.unwrap_or_default();
        let vault = &state.vault;
        let damaged = vault.damaged();
        let damaged = damaged.last().map(|file| {
            format!(
                "The keyring was damaged and an older copy may be in use. The damaged file is {}.",
                file.display()
            )
        });
        let problem = vault.problem().map(str::to_owned);
        Facts {
            exists: vault.exists(),
            locked: vault.is_locked(),
            provider: state.provider,
            entries: vault.entries(),
            passwordless: find(&slots, Kind::Login).is_some(),
            recovery: find(&slots, Kind::Recovery).is_some(),
            gnome: gnome::files().is_ok_and(|files| !files.is_empty()),
            config,
            problem: problem.or_else(|| state.problem.clone()).or(damaged),
        }
    }

    async fn unlocked(&self) -> Result<(), String> {
        match self.shared.unlock().await {
            Ok(true) => Ok(()),
            Ok(false) => Err(LOCKED.into()),
            Err(error) => Err(format!("The password cannot be asked for: {error}")),
        }
    }

    async fn change_password(&self) -> Result<(), String> {
        let old = self
            .shared
            .known_key("Enter the present password of your keyring.")
            .await?;
        let new = self
            .shared
            .password("Choose the new password of your keyring. With your login password, logging in unlocks it.", true)
            .await?;
        let (lock, key) = Lock::new(&new).map_err(text)?;
        self.shared
            .change(|state| Ok(state.vault.change_key(&old, lock, key, Some(false))?))
            .await
            .map_err(text)
    }

    async fn make_recovery_key(&self) -> Result<(), String> {
        let file = new_file(RECOVERY_FILE)?;
        let key = self
            .shared
            .known_key("Enter the password of your keyring to make a recovery key.")
            .await?;
        let (words, secret) = recovery::new().map_err(text)?;
        let page = Zeroizing::new(format!(
            "Recovery key of the zestsecrets keyring, made on {}\n\n{}\n\nUse it with: zestsecrets recovery use\n",
            Local::now().format("%Y-%m-%d"),
            *words
        ));
        save(&file, page.as_bytes())?;
        let public = public(&secret);
        let done = self
            .shared
            .change(|state| Ok(state.vault.add_slot(&key, Kind::Recovery, &public)?))
            .await;
        done.map_err(|error| {
            let _ = std::fs::remove_file(&file);
            text(error)
        })
    }

    async fn export(&self) -> Result<(), String> {
        let name = format!("zestsecrets-export-{}", Local::now().format("%Y-%m-%d"));
        let file = new_file(&name)?;
        self.unlocked().await?;
        let password = self
            .shared
            .password(&format!("Choose a password for the file {name}."), true)
            .await?;
        let collections = self.collections()?;
        save(
            &file,
            &exchange::write_sealed(collections, &password).map_err(text)?,
        )
    }

    fn collections(&self) -> Result<Vec<Collection>, String> {
        let state = self.shared.state();
        let contents = state.vault.contents().map_err(text)?;
        Ok(contents.collections.values().cloned().collect())
    }

    async fn import(&self) -> Result<(), String> {
        self.unlocked().await?;
        let mut found = Vec::new();
        for file in gnome::files().map_err(text)? {
            let name = file.file_stem().unwrap_or_default().to_string_lossy();
            let failed = |error: String| format!("{name}: {error}, so nothing was imported.");
            let bytes = std::fs::read(&file).map_err(|error| failed(text(error)))?;
            let password = if needs_password(&bytes) {
                let question = format!(
                    "Enter the password of the GNOME keyring \"{name}\". It is often your login password."
                );
                self.shared.password(&question, false).await?
            } else {
                Zeroizing::default()
            };
            found.extend(exchange::read(&bytes, &password).map_err(failed)?);
        }
        self.shared
            .change(|state| Ok(state.vault.merge(found)?))
            .await
            .map(drop)
            .map_err(text)
    }

    async fn passwordless(&self, wanted: bool) -> Result<(), String> {
        if !wanted {
            self.unlocked().await?;
            ask_the_system("remove").await?;
            let change = self
                .shared
                .change(|state| Ok(state.vault.remove_slot(Kind::Login)?));
            return change.await.map_err(text);
        }
        let key = self
            .shared
            .known_key("Enter the password of your keyring. After that, logging in without a password unlocks it too.")
            .await?;
        let public = passwordless::read_public(&ask_the_system("new").await?)?;
        self.shared
            .change(|state| Ok(state.vault.add_slot(&key, Kind::Login, &public)?))
            .await
            .map_err(text)
    }

    async fn change_all(&self, changes: &str) -> Result<(), String> {
        let wanted = wanted(changes)?;
        let (system, own): (Vec<_>, Vec<_>) = wanted.iter().partition(|(id, _)| id == PASSWORDLESS);
        if let Some((_, value)) = system.first() {
            let value = value.unwrap_or_default();
            if value != self.facts().passwordless {
                self.passwordless(value).await?;
            }
        }
        if !own.is_empty() {
            let file = control::config().ok_or("HOME is not set")?;
            let own: Vec<(&str, Option<bool>)> = own
                .iter()
                .map(|(id, value)| (id.as_str(), *value))
                .collect();
            config::change(&file, &own)?;
            self.shared.configure(Config::load(&file));
        }
        Ok(())
    }

    async fn act(&self, action: &str) -> Result<(), String> {
        match action {
            "unlock" => self.unlocked().await,
            "lock" => {
                self.shared.lock().await;
                Ok(())
            }
            "password" => self.change_password().await,
            "recovery" => self.make_recovery_key().await,
            "export" => self.export().await,
            "import-gnome" => self.import().await,
            other => Err(format!("{other} is not an action")),
        }
    }
}

pub async fn announce(bus: &Connection) -> zbus::Result<()> {
    Settings::changed(&SignalEmitter::new(bus, PATH)?).await
}

#[interface(name = "org.zest.Settings1")]
impl Settings {
    #[zbus(out_args("description"))]
    fn describe(&self) -> String {
        describe(&self.facts()).to_string()
    }

    async fn apply(
        &self,
        changes: String,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
    ) -> fdo::Result<()> {
        let _turn = self.changing.lock().await;
        let done = self.change_all(&changes).await;
        Self::changed(&emitter).await?;
        done.map_err(fdo::Error::Failed)
    }

    async fn run(
        &self,
        action: String,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
    ) -> fdo::Result<()> {
        let _turn = self.changing.lock().await;
        let done = self.act(&action).await;
        Self::changed(&emitter).await?;
        done.map_err(fdo::Error::Failed)
    }

    #[zbus(signal)]
    async fn changed(emitter: &SignalEmitter<'_>) -> zbus::Result<()>;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn facts() -> Facts {
        Facts {
            exists: true,
            locked: false,
            provider: true,
            entries: 12,
            passwordless: false,
            recovery: true,
            gnome: true,
            config: Config::default(),
            problem: None,
        }
    }

    #[test]
    fn every_setting_can_be_applied_and_is_named_once() {
        let description = describe(&facts());
        let mut names = Vec::new();
        for group in description["pages"][0]["groups"].as_array().unwrap() {
            for field in group["fields"].as_array().unwrap() {
                let id = field["id"].as_str().unwrap();
                assert!(!names.contains(&id.to_owned()), "{id}");
                names.push(id.to_owned());
                if field["type"] == "toggle" {
                    let changes = json!({id: !field["value"].as_bool().unwrap()}).to_string();
                    assert_eq!(wanted(&changes).unwrap(), [(id.to_owned(), Some(true))]);
                } else {
                    assert_eq!(field["type"], "action");
                    assert!(field["button"].is_string());
                }
            }
        }
        assert_eq!(names.len(), 9);
    }

    #[test]
    fn the_rows_stay_when_the_keyring_is_locked() {
        let rows = |facts: &Facts| {
            let description = describe(facts);
            let groups = description["pages"][0]["groups"]
                .as_array()
                .unwrap()
                .clone();
            let ids = groups.iter().flat_map(|group| {
                let fields = group["fields"].as_array().unwrap().iter();
                fields.map(|field| field["id"].to_string())
            });
            ids.collect::<Vec<_>>()
        };
        let other = Facts {
            exists: false,
            locked: true,
            provider: false,
            recovery: false,
            ..facts()
        };
        assert_eq!(rows(&facts()), rows(&other));
        assert!(state_of(&other).starts_with("Not created yet. Entries: 12. Programs use another"));
    }

    #[test]
    fn wrong_changes_are_refused() {
        for wrong in [
            "[]",
            r#"{"lock-with-screen": 1}"#,
            r#"{"unlock": true}"#,
            r#"{"file": null}"#,
        ] {
            assert!(wanted(wrong).is_err(), "{wrong}");
        }
        let usual = wanted(r#"{"passwordless": null}"#).unwrap();
        assert_eq!(usual, [("passwordless".to_owned(), None)]);
    }
}
