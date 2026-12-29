use crate::bus::Shared;
use crate::exchange::Password;
use crate::prompt::Prompt;
use crate::seal::Key;
use crate::vault::Failure;
use std::collections::BTreeMap;
use std::io;
use zbus::OwnedVariant;

const ATTEMPTS: usize = 3;
const DISPLAY: [&str; 6] = [
    "DISPLAY",
    "LANG",
    "WAYLAND_DISPLAY",
    "XAUTHORITY",
    "XDG_CURRENT_DESKTOP",
    "XDG_SESSION_TYPE",
];
const WRONG: &str = "Wrong password";
const FIRST: &str =
    "Choose a password for your secrets. With your login password, logging in unlocks them.";
const USUAL: &str = "A program needs your secrets. Enter the password to unlock them.";
const CHANGED: &str = "Your login password is new. Enter the old one to unlock your secrets. After that, logging in unlocks them again.";
const NOT_ENTERED: &str = "The password was not entered, so nothing was changed.";

fn failed(error: io::Error) -> String {
    format!("The password cannot be asked for: {error}")
}

impl Shared {
    async fn environment(&self) -> BTreeMap<String, String> {
        let Some(connection) = self.connection() else {
            return BTreeMap::new();
        };
        let found = connection
            .call_method(
                Some("org.freedesktop.systemd1"),
                "/org/freedesktop/systemd1",
                Some("org.freedesktop.DBus.Properties"),
                "Get",
                &("org.freedesktop.systemd1.Manager", "Environment"),
            )
            .await
            .and_then(|reply| reply.body().deserialize::<OwnedVariant>())
            .and_then(Vec::<String>::try_from);
        let mut environment: BTreeMap<String, String> = found
            .unwrap_or_default()
            .iter()
            .filter_map(|pair| pair.split_once('='))
            .filter(|(name, _)| DISPLAY.contains(name))
            .map(|(name, value)| (name.to_owned(), value.to_owned()))
            .collect();
        if environment.contains_key("WAYLAND_DISPLAY") {
            environment.insert("XDG_SESSION_TYPE".into(), "wayland".into());
        }
        environment
    }

    pub async fn unlock(&self) -> io::Result<bool> {
        let _turn = self.asking().await;
        self.until_the_screen_is_open().await;
        if !self.state().vault.is_locked() {
            return Ok(true);
        }
        let mut prompt = Prompt::open(&self.environment().await).await?;
        let mut problem = None;
        for _ in 0..ATTEMPTS {
            let (is_new, description) = {
                let state = self.state();
                if !state.vault.is_locked() {
                    return Ok(true);
                }
                match (state.vault.exists(), state.vault.expects()) {
                    (false, _) => (true, FIRST),
                    (true, true) => (false, CHANGED),
                    (true, false) => (false, USUAL),
                }
            };
            let answer = prompt.ask(description, problem, is_new).await?;
            let Some(password) = answer else {
                return Ok(false);
            };
            let before = self.shape();
            let unlocked = self.state().vault.unlock(&password);
            match unlocked {
                Ok(()) => {
                    self.announce(before).await;
                    return Ok(true);
                }
                Err(Failure::WrongPassword) => problem = Some(WRONG),
                Err(error) => return Err(io::Error::other(error.to_string())),
            }
        }
        Ok(false)
    }

    pub async fn known_key(&self, description: &str) -> Result<Key, String> {
        let _turn = self.asking().await;
        let door = self.state().vault.door().cloned();
        let lock = door
            .ok_or("There is no keyring yet. Unlock it first, which creates it.")?
            .lock;
        let mut prompt = Prompt::open(&self.environment().await)
            .await
            .map_err(failed)?;
        let mut problem = None;
        for _ in 0..ATTEMPTS {
            let answer = prompt.ask(description, problem, false).await;
            let password = answer.map_err(failed)?.ok_or(NOT_ENTERED)?;
            if let Ok(key) = lock.open(&password) {
                return Ok(key);
            }
            problem = Some(WRONG);
        }
        Err("The password was wrong, so nothing was changed.".into())
    }

    pub async fn password(&self, description: &str, repeat: bool) -> Result<Password, String> {
        let _turn = self.asking().await;
        let mut prompt = Prompt::open(&self.environment().await)
            .await
            .map_err(failed)?;
        let answer = prompt.ask(description, None, repeat).await;
        answer
            .map_err(failed)?
            .filter(|password| !(repeat && password.is_empty()))
            .ok_or_else(|| NOT_ENTERED.into())
    }
}
