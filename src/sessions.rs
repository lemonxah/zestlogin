use crate::config::Config;
use crate::place::Place;
use crate::x11::SERVER;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
pub enum Kind {
    #[default]
    Wayland,
    X11,
    Console,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Session {
    pub id: String,
    pub kind: Kind,
    pub name: String,
    pub command: Vec<String>,
    pub desktops: Vec<String>,
}

const LOGIN_SHELLS: [&str; 6] = ["bash", "dash", "fish", "ksh", "sh", "zsh"];

const X11: &str = "x11:";
const PROFILE: &str = "[ -r ~/.xprofile ] && . ~/.xprofile; ";
const RETURNS_TO: [&str; 2] = ["wayland", "x11"];

#[derive(Debug, Clone, Copy)]
pub struct Folders<'a> {
    pub wayland: &'a [PathBuf],
    pub x11: &'a [PathBuf],
    pub console: &'a [PathBuf],
}

impl<'a> Folders<'a> {
    pub fn of(config: &'a Config) -> Self {
        Self {
            wayland: &config.session_folders,
            x11: &config.x11_session_folders,
            console: &config.console_session_folders,
        }
    }

    fn all(&self) -> impl Iterator<Item = (Kind, &'a PathBuf)> {
        let with = |kind| move |folder| (kind, folder);
        let wayland = self.wayland.iter().map(with(Kind::Wayland));
        let x11 = self.x11.iter().map(with(Kind::X11));
        let console = self.console.iter().map(with(Kind::Console));
        wayland.chain(x11).chain(console)
    }
}

pub fn list(folders: &Folders<'_>, programs: &[PathBuf]) -> Vec<Session> {
    let mut found = BTreeMap::new();
    let has_x11 = exists(SERVER, programs);
    for (kind, folder) in folders.all() {
        if kind == Kind::X11 && !has_x11 {
            continue;
        }
        let Ok(entries) = std::fs::read_dir(folder) else {
            continue;
        };
        for path in entries.filter_map(Result::ok).map(|entry| entry.path()) {
            if path
                .extension()
                .is_none_or(|extension| extension != "desktop")
            {
                continue;
            }
            let Some(stem) = path.file_stem().and_then(|stem| stem.to_str()) else {
                continue;
            };
            let id = if kind == Kind::X11 {
                format!("{X11}{stem}")
            } else {
                stem.to_owned()
            };
            if found.contains_key(&id) {
                continue;
            }
            if let Ok(text) = std::fs::read_to_string(&path) {
                let session = parse(&id, kind, &text, programs);
                found.insert(id, session);
            }
        }
    }
    let mut sessions: Vec<Session> = found.into_values().flatten().collect();
    sessions.sort_by_key(|session| (session.kind, session.name.to_lowercase()));
    sessions
}

fn ask_logind(words: &[&str]) -> Option<String> {
    let output = Command::new("loginctl").args(words).output().ok()?;
    let is_known = output.status.success();
    is_known.then(|| String::from_utf8_lossy(&output.stdout).into_owned())
}

pub fn can_be_returned_to(description: &str, place: &Place) -> bool {
    let fields: BTreeMap<&str, &str> = description
        .lines()
        .filter_map(|line| line.split_once('='))
        .collect();
    let is = |name: &str, value: &str| fields.get(name) == Some(&value);
    let own = place.console.unwrap_or_default().to_string();
    is("Seat", &place.seat)
        && is("Class", "user")
        && !is("State", "closing")
        && !is("VTNr", "0")
        && !is("VTNr", &own)
        && RETURNS_TO.iter().any(|kind| is("Type", kind))
}

pub fn to_return_to(user: u32, place: &Place) -> Option<String> {
    place.console?;
    let user = user.to_string();
    let all = ask_logind(&["show-user", &user, "-p", "Sessions", "--value"])?;
    all.split_whitespace()
        .find(|id| {
            let mut words = vec!["show-session", id];
            for name in ["Seat", "Class", "State", "VTNr", "Type"] {
                words.extend(["-p", name]);
            }
            ask_logind(&words).is_some_and(|text| can_be_returned_to(&text, place))
        })
        .map(str::to_owned)
}

pub fn activate(id: &str) -> Result<(), String> {
    let done = Command::new("loginctl").args(["activate", id]).status();
    match done {
        Ok(status) if status.success() => Ok(()),
        Ok(status) => Err(format!("The session {id} is not shown: {status}")),
        Err(error) => Err(format!("loginctl: {error}")),
    }
}

pub fn running(known: Vec<Session>, id: &str, desktops: &str) -> Session {
    let desktop = desktops.split(':').next().unwrap_or_default();
    let found = known.into_iter().find(|session| session.id == id);
    found.unwrap_or_else(|| Session {
        id: id.to_owned(),
        name: if desktop.is_empty() {
            "Session".to_owned()
        } else {
            desktop.to_owned()
        },
        ..Session::default()
    })
}

pub fn parse(id: &str, kind: Kind, text: &str, programs: &[PathBuf]) -> Option<Session> {
    let mut fields = BTreeMap::new();
    let mut inside = false;
    for line in text.lines().map(str::trim) {
        if line.starts_with('[') {
            inside = line == "[Desktop Entry]";
        } else if inside
            && !line.starts_with('#')
            && let Some((key, value)) = line.split_once('=')
        {
            fields.entry(key.trim()).or_insert_with(|| value.trim());
        }
    }
    let set = |key: &str| fields.get(key).is_some_and(|value| *value == "true");
    if set("Hidden") || set("NoDisplay") {
        return None;
    }
    if let Some(program) = fields.get("TryExec").filter(|program| !program.is_empty())
        && !exists(program, programs)
    {
        return None;
    }
    let command = split(fields.get("Exec")?);
    if command.is_empty() {
        return None;
    }
    let stem = id.strip_prefix(X11).unwrap_or(id);
    let name = *fields.get("Name").unwrap_or(&stem);
    let tells = ["x11", "xorg"].map(|word| name.to_lowercase().contains(word));
    Some(Session {
        id: id.to_owned(),
        kind,
        name: if kind == Kind::X11 && !tells.contains(&true) {
            format!("{name} (X11)")
        } else {
            name.to_owned()
        },
        command,
        desktops: fields
            .get("DesktopNames")
            .unwrap_or(&"")
            .split([';', ':'])
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .map(str::to_owned)
            .collect(),
    })
}

fn exists(program: &str, programs: &[PathBuf]) -> bool {
    if program.contains('/') {
        Path::new(program).is_file()
    } else {
        programs.iter().any(|folder| folder.join(program).is_file())
    }
}

pub fn split(exec: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut word: Option<String> = None;
    let mut quoted = false;
    let mut letters = exec.chars();
    while let Some(letter) = letters.next() {
        match letter {
            '"' => {
                quoted = !quoted;
                word.get_or_insert_default();
            }
            '\\' if quoted => {
                if let Some(next) = letters.next() {
                    word.get_or_insert_default().push(next);
                }
            }
            '%' => {
                if letters.next() == Some('%') {
                    word.get_or_insert_default().push('%');
                }
            }
            letter if letter.is_whitespace() && !quoted => words.extend(word.take()),
            letter => word.get_or_insert_default().push(letter),
        }
    }
    words.extend(word);
    words
}

pub fn quote(word: &str) -> String {
    let plain = |letter: char| letter.is_ascii_alphanumeric() || "/-_.,:=+@".contains(letter);
    if !word.is_empty() && word.chars().all(plain) {
        word.to_owned()
    } else {
        format!("'{}'", word.replace('\'', r"'\''"))
    }
}

impl Session {
    pub fn command_for(&self, shell: &Path) -> Vec<String> {
        let words: Vec<String> = self.command.iter().map(|word| quote(word)).collect();
        let name = shell.file_name().and_then(|name| name.to_str());
        match (name, shell.to_str()) {
            (Some(name), Some(path)) if LOGIN_SHELLS.contains(&name) => vec![
                quote(path),
                "-l".into(),
                "-c".into(),
                quote(&format!("exec {}", words.join(" "))),
            ],
            _ => words,
        }
    }

    pub fn line_for(&self, shell: &Path) -> String {
        let profile = if self.kind == Kind::X11 { PROFILE } else { "" };
        format!("{profile}exec {}", self.command_for(shell).join(" "))
    }

    pub fn environment(&self) -> Vec<String> {
        if self.kind == Kind::Console {
            return vec!["XDG_SESSION_TYPE=tty".to_owned()];
        }
        let id = self.id.strip_prefix(X11).unwrap_or(&self.id);
        let desktop = self.desktops.first().map_or(id, String::as_str);
        let kind = if self.kind == Kind::X11 {
            "x11"
        } else {
            "wayland"
        };
        let mut environment = vec![
            format!("XDG_SESSION_TYPE={kind}"),
            format!("XDG_SESSION_DESKTOP={desktop}"),
            format!("DESKTOP_SESSION={id}"),
        ];
        if !self.desktops.is_empty() {
            environment.push(format!("XDG_CURRENT_DESKTOP={}", self.desktops.join(":")));
        }
        environment
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HYPRLAND: &str = "[Desktop Entry]
Name=Hyprland
Name[de]=Anders
Exec=/usr/bin/start-hyprland
DesktopNames=Hyprland;wlroots;
[Desktop Action other]
Name=Other
Exec=other
";

    #[test]
    fn a_session_is_read() {
        let session = parse("hyprland", Kind::Wayland, HYPRLAND, &[]).unwrap();
        assert_eq!(session.name, "Hyprland");
        assert_eq!(session.command, ["/usr/bin/start-hyprland"]);
        assert_eq!(session.desktops, ["Hyprland", "wlroots"]);
        assert_eq!(
            session.environment(),
            [
                "XDG_SESSION_TYPE=wayland",
                "XDG_SESSION_DESKTOP=Hyprland",
                "DESKTOP_SESSION=hyprland",
                "XDG_CURRENT_DESKTOP=Hyprland:wlroots",
            ]
        );
    }

    #[test]
    fn a_session_of_a_missing_program_is_left_out() {
        let text = "[Desktop Entry]\nName=A\nExec=a\nTryExec=surely-not-installed\n";
        assert_eq!(parse("a", Kind::Wayland, text, &["/usr/bin".into()]), None);
        let folder = tempfile::tempdir().unwrap();
        std::fs::write(folder.path().join("surely-not-installed"), "").unwrap();
        assert!(parse("a", Kind::Wayland, text, &[folder.path().into()]).is_some());
    }

    #[test]
    fn hidden_sessions_are_left_out() {
        for key in ["Hidden", "NoDisplay"] {
            let text = format!("[Desktop Entry]\nName=A\nExec=a\n{key}=true\n");
            assert_eq!(parse("a", Kind::Wayland, &text, &[]), None);
        }
        assert_eq!(
            parse("a", Kind::Wayland, "[Desktop Entry]\nName=A\n", &[]),
            None
        );
    }

    #[test]
    fn the_first_folder_wins_and_may_hide() {
        let first = tempfile::tempdir().unwrap();
        let second = tempfile::tempdir().unwrap();
        let write = |folder: &Path, name: &str, text: &str| {
            std::fs::write(folder.join(name), format!("[Desktop Entry]\n{text}")).unwrap();
        };
        write(first.path(), "a.desktop", "Name=Mine\nExec=mine\n");
        write(first.path(), "b.desktop", "Name=B\nExec=b\nHidden=true\n");
        write(second.path(), "a.desktop", "Name=Theirs\nExec=theirs\n");
        write(second.path(), "b.desktop", "Name=B\nExec=b\n");
        write(second.path(), "c.desktop", "Name=c\nExec=c\n");
        write(second.path(), "notes.txt", "Name=No\nExec=no\n");
        let folders = [first.path().into(), second.path().into()];
        let sessions = list(
            &Folders {
                wayland: &folders,
                x11: &[],
                console: &[],
            },
            &[],
        );
        let names: Vec<_> = sessions.iter().map(|session| &session.name).collect();
        assert_eq!(names, ["c", "Mine"]);
    }

    #[test]
    fn console_sessions_come_last_and_are_not_wayland() {
        let desktops = tempfile::tempdir().unwrap();
        let consoles = tempfile::tempdir().unwrap();
        let programs = tempfile::tempdir().unwrap();
        let entry = include_str!("../data/console-sessions/zestterm-tty.desktop");
        std::fs::write(consoles.path().join("zestterm-tty.desktop"), entry).unwrap();
        let zoo = "[Desktop Entry]\nName=Zoo\nExec=zoo\n";
        std::fs::write(desktops.path().join("zoo.desktop"), zoo).unwrap();
        let find = || {
            let folders = Folders {
                wayland: &[desktops.path().into()],
                x11: &[],
                console: &[consoles.path().into()],
            };
            list(&folders, &[programs.path().into()])
        };
        assert_eq!(find().len(), 1);
        std::fs::write(programs.path().join("zestterm-tty"), "").unwrap();
        let sessions = find();
        let names: Vec<_> = sessions.iter().map(|session| &session.name).collect();
        assert_eq!(names, ["Zoo", "zestterm-tty"]);
        assert_eq!(sessions[1].environment(), ["XDG_SESSION_TYPE=tty"]);
        assert_eq!(
            sessions[1].command_for("/usr/bin/zsh".as_ref()),
            ["/usr/bin/zsh", "-l", "-c", "'exec zestterm-tty'"]
        );
    }

    #[test]
    fn x11_sessions_need_the_x_server_and_do_not_replace_wayland_ones() {
        let folders = [tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap()];
        for folder in &folders {
            let entry = "[Desktop Entry]\nName=Zoo\nExec=zoo\n";
            std::fs::write(folder.path().join("zoo.desktop"), entry).unwrap();
        }
        let programs = tempfile::tempdir().unwrap();
        let find = || {
            let wayland = [folders[0].path().into()];
            let x11 = [folders[1].path().into()];
            let folders = Folders {
                wayland: &wayland,
                x11: &x11,
                console: &[],
            };
            list(&folders, &[programs.path().into()])
        };
        assert_eq!(find().len(), 1);
        std::fs::write(programs.path().join("Xorg"), "").unwrap();
        let sessions = find();
        let names: Vec<_> = sessions
            .iter()
            .map(|session| session.name.as_str())
            .collect();
        assert_eq!(names, ["Zoo", "Zoo (X11)"]);
        assert_eq!(sessions[1].id, "x11:zoo");
        let environment = sessions[1].environment();
        assert!(environment.contains(&"XDG_SESSION_TYPE=x11".to_owned()));
        assert!(environment.contains(&"DESKTOP_SESSION=zoo".to_owned()));
        assert!(
            sessions[1]
                .line_for("/bin/bash".as_ref())
                .contains(".xprofile")
        );
        assert!(
            !sessions[0]
                .line_for("/bin/bash".as_ref())
                .contains(".xprofile")
        );
    }

    #[test]
    fn only_another_graphical_session_on_this_seat_is_returned_to() {
        let own = Place::default();
        let there = "Seat=seat0\nClass=user\nState=online\nVTNr=7\nType=wayland\n";
        assert!(can_be_returned_to(there, &own));
        for (old, new) in [
            ("VTNr=7", "VTNr=1"),
            ("VTNr=7", "VTNr=0"),
            ("seat0", "seat1"),
            ("=user", "=greeter"),
            ("online", "closing"),
            ("wayland", "tty"),
        ] {
            let other = there.replace(old, new);
            assert!(!can_be_returned_to(&other, &own), "{other}");
        }
    }

    #[test]
    fn commands_are_split_like_desktop_entries_say() {
        assert_eq!(split(r#"a "b c" d%%e %U f"#), ["a", "b c", "d%e", "f"]);
        assert_eq!(split(r#"a "x \"y\" \$z" """#), ["a", r#"x "y" $z"#, ""]);
        assert!(split("  ").is_empty());
    }

    #[test]
    fn the_command_survives_two_shells() {
        let session = Session {
            command: vec!["printf".into(), "%s|".into(), "it's".into(), "$HOME".into()],
            ..Session::default()
        };
        for shell in ["/bin/bash", "/bin/sh"] {
            let line = format!("exec {}", session.command_for(shell.as_ref()).join(" "));
            let output = std::process::Command::new("/bin/sh")
                .args(["-c", &line])
                .output()
                .unwrap();
            let text = String::from_utf8_lossy(&output.stdout).into_owned();
            assert!(text.ends_with("it's|$HOME|"), "{text}");
        }
    }

    #[test]
    fn an_unknown_shell_is_not_asked_to_be_a_login_shell() {
        let session = parse("hyprland", Kind::Wayland, HYPRLAND, &[]).unwrap();
        assert_eq!(
            session.command_for("/usr/bin/nu".as_ref()),
            ["/usr/bin/start-hyprland"]
        );
        assert_eq!(
            session.command_for("/usr/bin/zsh".as_ref()),
            ["/usr/bin/zsh", "-l", "-c", "'exec /usr/bin/start-hyprland'"]
        );
    }
}
