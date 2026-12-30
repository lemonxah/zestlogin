use crate::design::{Design, Panels};
use crate::layout::Fit;
use crate::look::{self, Publish};
use crate::place::{self, Place};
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
  switch   Lock the running session and show a login screen for another user.
           A user who is already logged in gets the running session back
  look     Set the layout, background, colours and picture of your user.
  design   Open a window to make a layout of your own
  layout   Write a layout as a TOML file to the standard output: the name of a
           built-in one, or own for yours

Commands that serve starts:
  worker   Hold one PAM session: graphical, text or login.
           With automatic, log in the user of [autologin].
           With unlock, check the password for the lock screen
  child    Give up root and start a program
  greet    Show the login screen. The compositor starts it and writes the
           monitors to its standard input
  text     Ask for the user and the password on the console
  x11      Start the X server and run the given program in it

Command that the settings app starts through pkexec:
  configure Read changes for everyone as JSON from the standard input, as root

Options of serve, worker, greet, demo, design and lock:
  --config <file>      Read this file, not /etc/zestlogin/config.toml

Options of serve and worker, which serve sets for its other login screens:
  --console <number>   Use this console of the first seat, not 1
  --seat <name>        Use this seat, not seat0
  --guest              End when the user goes back. Only for serve

Options of demo:
  --layout <layout>    Show this layout. A TOML file is read again whenever it
                       changes

Options of look:
  --layout <layout>    Where the parts of the login and lock screens are:
                       classic, centre, side-panel, dock, tiles, corners,
                       big-clock, a TOML file with a layout of your own, or
                       own for the last such file
  --panels <kind>      Whether the background shines through the panels
                       (frosted) or not (solid)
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
    Serve {
        config: Option<PathBuf>,
        place: Place,
        is_guest: bool,
    },
    Worker {
        role: Role,
        config: Option<PathBuf>,
        place: Place,
    },
    X11(Vec<String>),
    Switch,
    Child,
    Greet {
        config: Option<PathBuf>,
    },
    Text,
    Demo {
        config: Option<PathBuf>,
        layout: Option<PathBuf>,
    },
    Layout(Option<Design>),
    Design {
        config: Option<PathBuf>,
    },
    Lock {
        config: Option<PathBuf>,
    },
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
        "x11" => {
            let words: Vec<_> = arguments.collect();
            return if words.is_empty() {
                Err("x11 needs a program".into())
            } else {
                Ok(Command::X11(words))
            };
        }
        "layout" => {
            let name = arguments
                .next()
                .ok_or("layout needs the name of a layout")?;
            if matches!(name.as_str(), "-h" | "--help") {
                return Ok(Command::Print(HELP.into()));
            }
            let design = Design::named(&name);
            if design.is_none() && name != look::KEPT {
                let known = Design::ALL.map(Design::name).join(", ");
                return Err(format!("{name} is not a layout: use {known} or own"));
            }
            return match arguments.next() {
                Some(option) => Err(format!("{option} is not an option of layout")),
                None => Ok(Command::Layout(design)),
            };
        }
        "serve" | "worker" | "child" | "greet" | "text" | "demo" | "design" | "lock" | "look"
        | "switch" | "configure" => {}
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
    let mut chosen = Place::default();
    let mut is_guest = false;
    let mut publish = Publish::default();
    let mut clear = false;
    let mut fit = None;
    let mut layout = None;
    while let Some(option) = arguments.next() {
        let place = match (command.as_str(), option.as_str()) {
            (_, "-h" | "--help") => return Ok(Command::Print(HELP.into())),
            ("serve", "--guest") => {
                is_guest = true;
                continue;
            }
            ("serve" | "worker", "--console") => {
                let number = arguments.next().ok_or("--console needs a number")?;
                let number = place::read_console(&number)
                    .ok_or_else(|| format!("{number} is not the number of a console"))?;
                chosen = Place::console(number);
                continue;
            }
            ("serve" | "worker", "--seat") => {
                let name = arguments.next().ok_or("--seat needs a name")?;
                if !place::is_a_seat(&name) {
                    return Err(format!("{name} is not the name of a seat"));
                }
                chosen = Place::seat(&name);
                continue;
            }
            ("look", "--clear") => {
                clear = true;
                continue;
            }
            ("look", "--layout") => {
                let name = arguments.next().ok_or("--layout needs a name or a file")?;
                if name != look::KEPT && !name.ends_with(".toml") && Design::named(&name).is_none()
                {
                    let known = Design::ALL.map(Design::name).join(", ");
                    return Err(format!(
                        "{name} is not a layout: use {known}, own or a TOML file"
                    ));
                }
                publish.layout = Some(name);
                continue;
            }
            ("look", "--panels") => {
                let name = arguments.next().ok_or("--panels needs a word")?;
                let panels = Panels::named(&name);
                let mistake = || format!("{name} is not a kind of panel: use frosted or solid");
                publish.panels = Some(panels.ok_or_else(mistake)?);
                continue;
            }
            ("demo", "--layout") => &mut layout,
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
            ("serve" | "worker" | "greet" | "demo" | "design" | "lock", "--config") => &mut config,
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
        "serve" => Ok(Command::Serve {
            config,
            place: chosen,
            is_guest,
        }),
        "worker" => Ok(Command::Worker {
            role,
            config,
            place: chosen,
        }),
        "switch" => Ok(Command::Switch),
        "child" => Ok(Command::Child),
        "greet" => Ok(Command::Greet { config }),
        "text" => Ok(Command::Text),
        "demo" => Ok(Command::Demo { config, layout }),
        "design" => Ok(Command::Design { config }),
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
        assert_eq!(
            read("serve"),
            Ok(Command::Serve {
                config: None,
                place: Place::default(),
                is_guest: false
            })
        );
        assert_eq!(
            read("serve --console 8 --guest"),
            Ok(Command::Serve {
                config: None,
                place: Place::console(8),
                is_guest: true
            })
        );
        assert_eq!(
            read("worker login --seat seat1"),
            Ok(Command::Worker {
                role: Role::Login,
                config: None,
                place: Place::seat("seat1")
            })
        );
        assert_eq!(read("switch"), Ok(Command::Switch));
        assert_eq!(
            read("x11 sh -c startx"),
            Ok(Command::X11(vec![
                "sh".into(),
                "-c".into(),
                "startx".into()
            ]))
        );
        assert_eq!(
            read("worker text --config a.toml"),
            Ok(Command::Worker {
                role: Role::Text,
                config: Some("a.toml".into()),
                place: Place::default()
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
                config: None,
                place: Place::default()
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
    fn layouts_are_read() {
        assert_eq!(
            read("look --layout side-panel --panels solid"),
            Ok(Command::Look(Publish {
                layout: Some("side-panel".into()),
                panels: Some(Panels::Solid),
                ..Publish::default()
            }))
        );
        assert_eq!(read("layout dock"), Ok(Command::Layout(Some(Design::Dock))));
        assert_eq!(read("layout own"), Ok(Command::Layout(None)));
        assert_eq!(read("design"), Ok(Command::Design { config: None }));
        assert_eq!(
            read("demo --layout my.toml"),
            Ok(Command::Demo {
                config: None,
                layout: Some("my.toml".into())
            })
        );
        for name in ["own", "a.toml"] {
            assert_eq!(
                read(&format!("look --layout {name}")),
                Ok(Command::Look(Publish {
                    layout: Some(name.into()),
                    ..Publish::default()
                }))
            );
        }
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
            ("serve --console 99", "99"),
            ("serve --seat ../a", "../a"),
            ("worker login --guest", "--guest"),
            ("x11", "program"),
            ("worker", "role"),
            ("worker dance", "dance"),
            ("look", "option"),
            ("look --theme", "--theme"),
            ("look --layout", "--layout"),
            ("look --layout round", "side-panel"),
            ("look --panels wood", "frosted"),
            ("lock --layout dock", "--layout"),
            ("layout", "name"),
            ("layout round", "big-clock"),
            ("layout dock --file", "--file"),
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
