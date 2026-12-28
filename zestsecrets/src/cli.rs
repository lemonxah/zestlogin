use crate::control::{Client, Reply, Request, file, socket};
use crate::seal::Lock;
use crate::vault::{Attributes, Failure, Vault};
use crate::{serve, terminal};
use rustix::process::{DumpableBehavior, set_dumpable_behavior};
use rustix::termios::isatty;
use rustix::thread::{Gid, Uid, set_thread_groups, set_thread_res_gid, set_thread_res_uid};
use std::io::{self, Write};
use std::time::Duration;

pub const HELP: &str = "Keyring that is unlocked by logging in.

Usage: zestsecrets <command>

Commands:
  status                                 Show whether the secrets are unlocked
  unlock                                 Unlock the secrets, or create them
  lock                                   Lock the secrets
  password                               Change the password
  list                                   Show labels and attributes
  get <name=value>...                    Print the secret with these attributes
  set <label> <name=value>...            Keep a secret, asked for or read from
                                         the input
  remove <name=value>...                 Remove the secret with these attributes

Commands that the system starts:
  serve    Provide org.freedesktop.secrets. Started by zestsecrets.service
  login <user> <group>
           Unlock with the password from the input. Started by pam_zestsecrets
  logout <user> <group>
           Lock. Started by pam_zestsecrets
  changed <user> <group>
           Change the password to the one from the input. Started by
           pam_zestsecrets

  -h, --help     Show this text
  -V, --version  Show the version
";

fn text(error: impl ToString) -> String {
    error.to_string()
}

fn attributes(words: &[String]) -> Result<Attributes, String> {
    if words.is_empty() {
        return Err("name=value is missing".into());
    }
    words
        .iter()
        .map(|word| {
            let (name, value) = word
                .split_once('=')
                .filter(|(name, _)| !name.is_empty())
                .ok_or_else(|| format!("{word} is not name=value"))?;
            Ok((name.to_owned(), value.to_owned()))
        })
        .collect()
}

const USUAL: Duration = Duration::from_secs(20);
const AT_LOGIN: Duration = Duration::from_secs(5);

fn client(patience: Duration) -> Result<Client, String> {
    let socket = socket().ok_or("XDG_RUNTIME_DIR is not set")?;
    Ok(Client::new(socket, patience))
}

fn answered(reply: io::Result<Reply>) -> Result<Reply, String> {
    match reply {
        Ok(Reply::Failed(error)) => Err(error),
        Ok(reply) => Ok(reply),
        Err(error) => Err(format!(
            "the service does not answer: {error}. Start it with: systemctl --user enable --now zestsecrets"
        )),
    }
}

fn send(request: &Request) -> Result<Reply, String> {
    answered(client(USUAL)?.ask(request))
}

fn become_user(words: &[String]) -> Result<(), String> {
    let numbers: Option<Vec<u32>> = words.iter().map(|word| word.parse().ok()).collect();
    let Some([user, group]) = numbers.as_deref() else {
        return Err("the numbers of the user and the group are needed".into());
    };
    let (user, group) = (Uid::from_raw(*user), Gid::from_raw(*group));
    set_thread_groups(&[]).map_err(text)?;
    set_thread_res_gid(group, group, group).map_err(text)?;
    set_thread_res_uid(user, user, user).map_err(text)?;
    set_dumpable_behavior(DumpableBehavior::NotDumpable).map_err(text)
}

pub fn run(words: &[String]) -> Result<(), String> {
    let (command, rest) = words.split_first().ok_or("a command is missing")?;
    set_dumpable_behavior(DumpableBehavior::NotDumpable).map_err(text)?;
    let takes_words = matches!(
        command.as_str(),
        "get" | "set" | "remove" | "login" | "logout" | "changed"
    );
    if let Some(word) = rest.first().filter(|_| !takes_words) {
        return Err(format!("{word} is not an option of {command}"));
    }
    let mut out = io::stdout();
    match command.as_str() {
        "-h" | "--help" | "help" => write!(out, "{HELP}").map_err(text),
        "-V" | "--version" => {
            writeln!(out, "zestsecrets {}", env!("CARGO_PKG_VERSION")).map_err(text)
        }
        "serve" => serve::run(),
        "login" => become_user(rest).and_then(|()| login()),
        "logout" => become_user(rest).and_then(|()| logout()),
        "changed" => become_user(rest).and_then(|()| changed()),
        "status" => status(&mut out),
        "unlock" => unlock(),
        "lock" => send(&Request::Lock).map(drop),
        "password" => {
            let old = terminal::ask("Old password: ").map_err(text)?;
            let new = terminal::ask_twice("New password: ").map_err(text)?;
            answered(client(USUAL)?.change_password(&old, &new)).map(drop)
        }
        "list" => {
            let Reply::Items(items) = send(&Request::List)? else {
                return Err("the answer is not a list".into());
            };
            for (label, attributes) in items {
                writeln!(out, "{label}").map_err(text)?;
                for (name, value) in attributes {
                    writeln!(out, "  {name}={value}").map_err(text)?;
                }
            }
            Ok(())
        }
        "get" => {
            let Reply::Secret(secret) = send(&Request::Get(attributes(rest)?))? else {
                return Err("the answer is not a secret".into());
            };
            out.write_all(&secret).map_err(text)?;
            if isatty(&out) {
                writeln!(out).map_err(text)?;
            }
            out.flush().map_err(text)
        }
        "set" => {
            let (label, rest) = rest.split_first().ok_or("a label is missing")?;
            let attributes = attributes(rest)?;
            let secret = terminal::secret().map_err(text)?;
            let label = label.clone();
            let request = Request::Set {
                label,
                attributes,
                secret,
            };
            send(&request).map(drop)
        }
        "remove" => send(&Request::Remove(attributes(rest)?)).map(drop),
        other => Err(format!("{other} is not a command")),
    }
}

fn status(out: &mut impl Write) -> Result<(), String> {
    let Reply::Status {
        door,
        locked,
        provider,
    } = send(&Request::Status)?
    else {
        return Err("the answer is not a status".into());
    };
    let state = match (door, locked) {
        (None, _) => "not created, use: zestsecrets unlock",
        (Some(_), true) => "locked",
        (Some(_), false) => "unlocked",
    };
    let programs = if provider {
        "zestsecrets"
    } else {
        "another keyring"
    };
    writeln!(out, "secrets: {state}\nprograms use: {programs}").map_err(text)
}

fn unlock() -> Result<(), String> {
    let status = send(&Request::Status)?;
    let password = if let Reply::Status { door: None, .. } = status {
        eprintln!("The secrets are created. With your login password, logging in unlocks them.");
        terminal::ask_twice("New password: ")
    } else {
        terminal::ask("Password: ")
    };
    answered(client(USUAL)?.unlock(&password.map_err(text)?)).map(drop)
}

fn login() -> Result<(), String> {
    let password = terminal::input().map_err(text)?;
    let client = client(AT_LOGIN)?;
    if password.is_empty() || !client.is_served() {
        return Ok(());
    }
    answered(client.unlock(&password)).map(drop)
}

fn logout() -> Result<(), String> {
    let client = client(AT_LOGIN)?;
    if !client.is_served() {
        return Ok(());
    }
    answered(client.ask(&Request::Lock)).map(drop)
}

fn changed() -> Result<(), String> {
    let words = terminal::input().map_err(text)?;
    let mut parts = words.splitn(2, |byte| *byte == 0);
    let (Some(old), Some(new)) = (parts.next(), parts.next()) else {
        return Err("two passwords are needed".into());
    };
    let client = client(AT_LOGIN)?;
    if client.is_served() {
        return answered(client.change_password(old, new)).map(drop);
    }
    let file = file().ok_or("HOME is not set")?;
    let mut vault = Vault::load(&file).map_err(text)?;
    let Some(door) = vault.door() else {
        return Ok(());
    };
    let old = door.open(old).map_err(|_| text(Failure::WrongPassword))?;
    let (lock, key) = Lock::new(new).map_err(text)?;
    vault.change_key(&old, lock, key).map_err(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(line: &str) -> Vec<String> {
        line.split_whitespace().map(str::to_owned).collect()
    }

    #[test]
    fn attributes_are_read() {
        let found = attributes(&words("site=mail query=a=b empty=")).unwrap();
        assert_eq!(found["site"], "mail");
        assert_eq!(found["query"], "a=b");
        assert_eq!(found["empty"], "");
    }

    #[test]
    fn mistakes_are_named() {
        for (line, part) in [
            ("", "missing"),
            ("dance", "dance"),
            ("lock now", "now"),
            ("get", "name=value"),
            ("get mail", "mail"),
            ("get =mail", "=mail"),
            ("set", "label"),
            ("set Mail", "name=value"),
            ("login", "numbers"),
            ("login 1000 sam", "numbers"),
            ("logout", "numbers"),
        ] {
            let error = run(&words(line)).unwrap_err();
            assert!(error.contains(part), "{line}: {error}");
        }
    }
}
