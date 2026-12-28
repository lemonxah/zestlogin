use crate::layout::Fit;
use crate::look::{self, Publish};
use crate::worker::Role;
use std::path::PathBuf;
use zestwall_engine::{Falling, Settings as Effects};

pub const HELP: &str = "Login service with a graphical login screen.

Usage: zestlogin <command> [options]

Commands:
  serve    Show the login screen on the first console, check the password and
           start the session. Started by zestlogin.service, as root.
  demo     Show the login screen in a window. The password is \"demo\".
           Nothing is started.
  lock     Lock the screen of the running session with the login screen. Ends
           when the password of your user is typed
  look     Set the background, colours and picture of your user.

Commands that serve starts:
  worker   Hold one PAM session: graphical, text or login.
           With unlock, check the password for the lock screen
  child    Give up root and start a program
  greet    Show the login screen. The compositor starts it and writes the
           monitors to its standard input
  text     Ask for the user and the password on the console

Command that the settings app starts through pkexec:
  configure Read changes for everyone as JSON from the standard input, as root

Options of serve, worker, greet, demo and lock:
  --config <file>      Read this file, not /etc/zestlogin/config.toml

Options of look:
  --background <file>  Picture (JPEG, PNG, WebP), GIF or video for all monitors.
                       Replaces the backgrounds that were set before
  --monitor <name> <file>
                       Background of one monitor, such as DP-1. Can be used
                       more than once
  --fit <how>          Whether --background is spread over all monitors
                       (spread) or shown on each one (repeat). Without it,
                       pictures about as wide as all monitors are spread
  --ripples            The pointer makes waves in the background
  --gas                The pointer leaves gas in the colours of the theme
  --particles          The pointer leaves glowing particles in these colours
  --falling <what>     In front of the background: leaves, petals, roses,
                       blossoms, bamboo, feathers, seeds, butterflies,
                       bubbles, snow, rain, fireflies or none
  --amount <number>    How much falls, and how much gas and how many particles
                       there are, from 0 to 4
  --wind <number>      How strong the wind is, from 0 to 3. These six replace
                       the effects that were set before
  --theme <file>       TOML file with colours
  --picture <file>     Picture of the user
  --clear              Remove all of these

  -h, --help           Show this text
  -V, --version        Show the version
";

#[derive(Debug, Clone, PartialEq)]
pub enum Command {
    Print(String),
    Serve { config: Option<PathBuf> },
    Worker { role: Role, config: Option<PathBuf> },
    Child,
    Greet { config: Option<PathBuf> },
    Text,
    Demo { config: Option<PathBuf> },
    Lock { config: Option<PathBuf> },
    Look(Publish),
    ClearLook,
    Configure,
}

pub fn parse(arguments: impl IntoIterator<Item = String>) -> Result<Command, String> {
    let mut arguments = arguments.into_iter();
    let command = arguments.next().ok_or("a command is missing")?;
    match command.as_str() {
        "-h" | "--help" | "help" => return Ok(Command::Print(HELP.into())),
        "-V" | "--version" => {
            return Ok(Command::Print(format!(
                "zestlogin {}\n",
                env!("CARGO_PKG_VERSION")
            )));
        }
        "serve" | "worker" | "child" | "greet" | "text" | "demo" | "lock" | "look"
        | "configure" => {}
        other => return Err(format!("{other} is not a command")),
    }
    let mut role = Role::Login;
    if command == "worker" {
        let name = arguments.next().ok_or("worker needs a role")?;
        role = Role::ALL
            .into_iter()
            .find(|role| role.name() == name)
            .ok_or_else(|| format!("{name} is not a role of worker"))?;
    }
    let mut config = None;
    let mut publish = Publish::default();
    let mut clear = false;
    let mut fit = None;
    while let Some(option) = arguments.next() {
        let place = match (command.as_str(), option.as_str()) {
            (_, "-h" | "--help") => return Ok(Command::Print(HELP.into())),
            ("look", "--clear") => {
                clear = true;
                continue;
            }
            ("look", "--fit") => {
                let name = arguments.next().ok_or("--fit needs a word")?;
                let known = Fit::ALL.into_iter().find(|fit| fit.name() == name);
                fit = Some(known.ok_or_else(|| {
                    format!("{name} is not a way to fit: use auto, spread or repeat")
                })?);
                continue;
            }
            ("look", "--ripples") => {
                publish.effects.get_or_insert_default().ripples = true;
                continue;
            }
            ("look", "--gas") => {
                publish.effects.get_or_insert_default().gas = true;
                continue;
            }
            ("look", "--particles") => {
                publish.effects.get_or_insert_default().particles = true;
                continue;
            }
            ("look", "--falling") => {
                let name = arguments.next().ok_or("--falling needs a word")?;
                let falling = Falling::named(&name).ok_or_else(|| {
                    let known = Falling::ALL.map(Falling::name).join(", ");
                    format!("{name} cannot fall: use {known}")
                })?;
                publish.effects.get_or_insert_default().falling = falling;
                continue;
            }
            ("look", "--amount" | "--wind") => {
                let number = arguments
                    .next()
                    .and_then(|number| number.parse::<f32>().ok())
                    .filter(|number| number.is_finite())
                    .ok_or_else(|| format!("{option} needs a number"))?;
                let effects: &mut Effects = publish.effects.get_or_insert_default();
                if option == "--wind" {
                    effects.wind = number;
                } else {
                    effects.amount = number;
                }
                continue;
            }
            ("look", "--monitor") => {
                let (name, file) = arguments
                    .next()
                    .zip(arguments.next())
                    .ok_or("--monitor needs a name and a file")?;
                if !look::is_a_monitor(&name) {
                    return Err(format!("{name} is not the name of a monitor"));
                }
                publish.monitors.insert(name, file.into());
                continue;
            }
            ("look", "--background") => &mut publish.background,
            ("look", "--theme") => &mut publish.theme,
            ("look", "--picture") => &mut publish.picture,
            ("serve" | "worker" | "greet" | "demo" | "lock", "--config") => &mut config,
            _ => return Err(format!("{option} is not an option of {command}")),
        };
        let value = arguments
            .next()
            .ok_or_else(|| format!("{option} needs a file"))?;
        *place = Some(value.into());
    }
    if fit.is_some() && publish.background.is_none() {
        return Err("--fit needs --background".into());
    }
    publish.fit = fit.unwrap_or_default();
    match command.as_str() {
        "serve" => Ok(Command::Serve { config }),
        "worker" => Ok(Command::Worker { role, config }),
        "child" => Ok(Command::Child),
        "greet" => Ok(Command::Greet { config }),
        "text" => Ok(Command::Text),
        "demo" => Ok(Command::Demo { config }),
        "lock" => Ok(Command::Lock { config }),
        "configure" => Ok(Command::Configure),
        _ if clear && publish == Publish::default() => Ok(Command::ClearLook),
        _ if clear => Err("--clear cannot be used with other options".into()),
        _ if publish == Publish::default() => Err("look needs an option".into()),
        _ => Ok(Command::Look(publish)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(line: &str) -> Result<Command, String> {
        parse(line.split_whitespace().map(str::to_owned))
    }

    #[test]
    fn configure_takes_no_options() {
        assert_eq!(read("configure"), Ok(Command::Configure));
        assert!(read("configure --config a.toml").is_err());
        assert!(read("configure a.toml").is_err());
    }

    #[test]
    fn commands_are_read() {
        assert_eq!(read("serve"), Ok(Command::Serve { config: None }));
        assert_eq!(
            read("worker text --config a.toml"),
            Ok(Command::Worker {
                role: Role::Text,
                config: Some("a.toml".into())
            })
        );
        assert_eq!(
            read("greet --config a.toml"),
            Ok(Command::Greet {
                config: Some("a.toml".into())
            })
        );
        assert_eq!(read("lock"), Ok(Command::Lock { config: None }));
        assert_eq!(
            read("lock --config a.toml"),
            Ok(Command::Lock {
                config: Some("a.toml".into())
            })
        );
        assert_eq!(
            read("worker unlock"),
            Ok(Command::Worker {
                role: Role::Unlock,
                config: None
            })
        );
        assert_eq!(read("look --clear"), Ok(Command::ClearLook));
        assert_eq!(
            read("look --background a.png --theme b"),
            Ok(Command::Look(Publish {
                background: Some("a.png".into()),
                theme: Some("b".into()),
                ..Publish::default()
            }))
        );
        assert_eq!(
            read("look --monitor DP-2 a.gif --monitor DP-1 b.mp4 --background c --fit spread"),
            Ok(Command::Look(Publish {
                background: Some("c".into()),
                monitors: [
                    ("DP-1".to_owned(), "b.mp4".into()),
                    ("DP-2".to_owned(), "a.gif".into())
                ]
                .into(),
                fit: Fit::Spread,
                ..Publish::default()
            }))
        );
    }

    #[test]
    fn effects_are_read() {
        let effects = Effects {
            ripples: true,
            gas: true,
            particles: true,
            falling: Falling::Leaves,
            amount: 2.0,
            ..Effects::default()
        };
        assert_eq!(
            read("look --ripples --gas --particles --falling leaves --amount 2"),
            Ok(Command::Look(Publish {
                effects: Some(effects),
                ..Publish::default()
            }))
        );
    }

    #[test]
    fn mistakes_are_named() {
        for (line, part) in [
            ("", "missing"),
            ("dance", "dance"),
            ("serve --theme a", "--theme"),
            ("lock --theme a", "--theme"),
            ("worker", "role"),
            ("worker dance", "dance"),
            ("look", "option"),
            ("look --theme", "--theme"),
            ("look --monitor DP-1", "--monitor"),
            ("look --monitor ../a b", "../a"),
            ("look --fit spread", "--background"),
            ("look --background a --fit tile", "tile"),
            ("look --falling frogs", "fireflies"),
            ("look --wind strong", "--wind"),
            ("look --clear --theme a", "--clear"),
        ] {
            let error = read(line).unwrap_err();
            assert!(error.contains(part), "{line}: {error}");
        }
    }
}
