use crate::bus::Shared;
use crate::config::Config;
use futures_util::StreamExt;
use rustix::process::getuid;
use std::collections::HashMap;
use std::time::Duration;
use tokio::time::sleep;
use zbus::message::Type;
use zbus::{Connection, MatchRule, MessageStream, OwnedFd, OwnedObjectPath, OwnedVariant, proxy};

const RETRY: Duration = Duration::from_secs(30);
const SESSIONS: &str = "/org/freedesktop/login1/session";
const SESSION: &str = "org.freedesktop.login1.Session";

type Session = (String, u32, String, String, OwnedObjectPath);

#[proxy(
    interface = "org.freedesktop.login1.Manager",
    default_service = "org.freedesktop.login1",
    default_path = "/org/freedesktop/login1"
)]
trait Manager {
    fn list_sessions(&self) -> zbus::Result<Vec<Session>>;

    fn inhibit(&self, what: &str, who: &str, why: &str, mode: &str) -> zbus::Result<OwnedFd>;

    #[zbus(signal)]
    fn prepare_for_sleep(&self, start: bool) -> zbus::Result<()>;

    #[zbus(signal)]
    fn session_new(&self, id: String, path: OwnedObjectPath) -> zbus::Result<()>;

    #[zbus(signal)]
    fn session_removed(&self, id: String, path: OwnedObjectPath) -> zbus::Result<()>;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Screen {
    active: bool,
    locked: bool,
}

fn is_locked(screens: &[Screen]) -> bool {
    screens.iter().any(|screen| screen.locked)
        && !screens.iter().any(|screen| screen.active && !screen.locked)
}

fn text(properties: &HashMap<String, OwnedVariant>, name: &str) -> String {
    let value = properties
        .get(name)
        .and_then(|value| value.downcast_ref::<&str>().ok());
    value.unwrap_or_default().to_owned()
}

fn screen(properties: &HashMap<String, OwnedVariant>) -> Option<Screen> {
    let flag = |name: &str| {
        let value = properties.get(name);
        value.is_some_and(|value| value.downcast_ref::<bool>().unwrap_or_default())
    };
    let is_graphical = matches!(text(properties, "Type").as_str(), "wayland" | "x11" | "mir");
    let is_ours = text(properties, "Class").starts_with("user");
    (is_graphical && is_ours && text(properties, "State") != "closing").then(|| Screen {
        active: flag("Active"),
        locked: flag("LockedHint"),
    })
}

async fn screens(bus: &Connection, manager: &ManagerProxy<'_>) -> zbus::Result<Vec<Screen>> {
    let user = getuid().as_raw();
    let mut found = Vec::new();
    for (_, owner, _, _, path) in manager.list_sessions().await? {
        if owner != user {
            continue;
        }
        let answer = bus
            .call_method(
                Some("org.freedesktop.login1"),
                &path,
                Some("org.freedesktop.DBus.Properties"),
                "GetAll",
                &(SESSION,),
            )
            .await;
        if let Ok(answer) = answer {
            found.extend(screen(&answer.body().deserialize()?));
        }
    }
    Ok(found)
}

async fn brake(manager: &ManagerProxy<'_>, config: Config) -> zbus::Result<Option<OwnedFd>> {
    if !config.lock_before_sleep {
        return Ok(None);
    }
    let held = manager
        .inhibit("sleep", "zestsecrets", "Lock the secrets", "delay")
        .await?;
    Ok(Some(held))
}

async fn follow(shared: &Shared, config: Config) -> zbus::Result<()> {
    let bus = Connection::system().await?;
    let manager = ManagerProxy::new(&bus).await?;
    let rule = MatchRule::builder()
        .msg_type(Type::Signal)
        .sender("org.freedesktop.login1")
        .interface("org.freedesktop.DBus.Properties")
        .member("PropertiesChanged")
        .path_namespace(SESSIONS)
        .build()?;
    let mut changes = MessageStream::for_match_rule(rule, &bus, None).await?;
    let mut sleeps = manager.receive_prepare_for_sleep().await?;
    let mut new = manager.receive_session_new().await?;
    let mut removed = manager.receive_session_removed().await?;
    let mut held = brake(&manager, config).await?;
    let mut was_locked = false;
    loop {
        let locked = is_locked(&screens(&bus, &manager).await?);
        if locked && !was_locked && config.lock_with_screen {
            shared.lock().await;
        }
        was_locked = locked;
        shared.screen(locked);
        tokio::select! {
            Some(_) = changes.next() => {}
            Some(_) = new.next() => {}
            Some(_) = removed.next() => {}
            Some(change) = sleeps.next() => {
                if change.args()?.start {
                    if config.lock_before_sleep {
                        shared.lock().await;
                    }
                    held = None;
                } else if held.is_none() {
                    held = brake(&manager, config).await?;
                }
            }
            else => return Err(zbus::Error::Failure("the system bus has ended".into())),
        }
    }
}

pub async fn run(shared: Shared) {
    let mut wanted = shared.config();
    loop {
        let config = *wanted.borrow_and_update();
        let work = async {
            if !config.watches() {
                return std::future::pending().await;
            }
            loop {
                if let Err(error) = follow(&shared, config).await {
                    eprintln!("zestsecrets: the screen and sleep are not watched: {error}");
                }
                shared.screen(false);
                sleep(RETRY).await;
            }
        };
        tokio::select! {
            () = work => {}
            changed = wanted.changed() => {
                if changed.is_err() {
                    return;
                }
            }
        }
        shared.screen(false);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_screen_in_use_counts_more_than_a_locked_one() {
        let screen = |active, locked| Screen { active, locked };
        assert!(!is_locked(&[]));
        assert!(!is_locked(&[screen(true, false)]));
        assert!(is_locked(&[screen(true, true)]));
        assert!(is_locked(&[screen(false, true)]));
        assert!(is_locked(&[screen(false, true), screen(false, false)]));
        assert!(!is_locked(&[screen(false, true), screen(true, false)]));
    }
}
