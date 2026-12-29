use crate::control::{Client, Reply, Request, file, socket};
use crate::exchange::{self, Password, needs_password};
use crate::passwordless::{self, COMMAND, PROGRAM};
use crate::seal::{Key, Lock};
use crate::slot::{Kind, find, public};
use crate::vault::{Attributes, Collection, Failure, Vault};
use crate::{gnome, other, recovery, serve, terminal};
use chrono::{DateTime, Local};
use rustix::fs::{FileType, Mode, OFlags, fstat, open};
use rustix::process::{
    DumpableBehavior, Pid, Signal, getegid, geteuid, kill_process, set_dumpable_behavior,
};
use rustix::termios::isatty;
use rustix::thread::{Gid, Uid, set_thread_groups, set_thread_res_gid, set_thread_res_uid};
use std::io::{self, Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, UNIX_EPOCH};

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
  recovery new                           Make a key that opens the secrets when
                                         the password is lost
  recovery use                           Choose a new password with that key
  recovery remove                        Make the key useless
  passwordless on|off                    Also unlock when logging in without a
                                         password
  backups                                Show the copies of earlier states
  restore <number>                       Go back to one of these copies
  export <file>                          Write all secrets to a file with a
                                         password of its own
  export --plain <file>                  The same without encryption, as JSON
  import <file>                          Add the secrets of such a file or of a
                                         file of GNOME Keyring
  import --gnome                         Add all keyrings of GNOME Keyring
  import --running                       Add the secrets of the keyring that
                                         programs use now

Commands that the system starts:
  serve    Provide org.freedesktop.secrets. Started by zestsecrets.service
  login <user> <group>
           Unlock with the password from the input, or create the secrets.
           Started by pam_zestsecrets
  passwordless-login <user> <group>
           Unlock with the key that root keeps. Started by pam_zestsecrets
  reopen <user> <group>
           Unlock with the password from the input. Started by pam_zestsecrets
           in a lock screen
  logout <user> <group>
           Lock. Started by pam_zestsecrets
  changed <user> <group>
           Change the password to the one from the input. Started by
           pam_zestsecrets
  passwordless-key new|remove
           Change the key that root keeps. Started by pkexec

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
            "the service does not answer: {error}. Start it with: systemctl --user start zestsecrets"
        )),
    }
}

fn send(request: &Request) -> Result<Reply, String> {
    answered(client(USUAL)?.ask(request))
}

fn numbers(words: &[String]) -> Result<(u32, u32), String> {
    let numbers: Option<Vec<u32>> = words.iter().map(|word| word.parse().ok()).collect();
    match numbers.as_deref() {
        Some([user, group]) => Ok((*user, *group)),
        _ => Err("the numbers of the user and the group are needed".into()),
    }
}

fn become_user((user, group): (u32, u32)) -> Result<(), String> {
    if (geteuid().as_raw(), getegid().as_raw()) != (user, group) {
        let (user, group) = (Uid::from_raw(user), Gid::from_raw(group));
        set_thread_groups(&[]).map_err(text)?;
        set_thread_res_gid(group, group, group).map_err(text)?;
        set_thread_res_uid(user, user, user).map_err(text)?;
    }
    set_dumpable_behavior(DumpableBehavior::NotDumpable).map_err(text)
}

fn reach_as_root(user: u32) -> Option<UnixStream> {
    if !geteuid().is_root() {
        return None;
    }
    let flags = OFlags::PATH | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    let place = open(socket()?, flags, Mode::empty()).ok()?;
    let found = fstat(&place).ok()?;
    let is_socket = FileType::from_raw_mode(found.st_mode) == FileType::Socket;
    if !is_socket || found.st_uid != user {
        return None;
    }
    UnixStream::connect(format!("/proc/self/fd/{}", place.as_raw_fd())).ok()
}

fn check_words(command: &str, rest: &[String]) -> Result<(), String> {
    let most = match command {
        "get" | "set" | "remove" => return Ok(()),
        "login" | "passwordless-login" | "reopen" | "logout" | "changed" | "export" | "import" => 2,
        "recovery" | "passwordless" | "restore" | COMMAND => 1,
        _ => 0,
    };
    rest.get(most).map_or(Ok(()), |word| {
        Err(format!("{word} is not an option of {command}"))
    })
}

pub fn run(words: &[String]) -> Result<(), String> {
    let (command, rest) = words.split_first().ok_or("a command is missing")?;
    set_dumpable_behavior(DumpableBehavior::NotDumpable).map_err(text)?;
    check_words(command, rest)?;
    let mut out = io::stdout();
    match command.as_str() {
        "-h" | "--help" | "help" => write!(out, "{HELP}").map_err(text),
        "-V" | "--version" => {
            writeln!(out, "zestsecrets {}", env!("CARGO_PKG_VERSION")).map_err(text)
        }
        "serve" => serve::run(),
        "login" => login(numbers(rest)?),
        "passwordless-login" => passwordless_login(numbers(rest)?),
        "reopen" => numbers(rest).and_then(become_user).and_then(|()| reopen()),
        "logout" => numbers(rest).and_then(become_user).and_then(|()| logout()),
        "changed" => numbers(rest).and_then(become_user).and_then(|()| changed()),
        COMMAND => {
            if let Some(answer) = passwordless::root_command(rest)? {
                writeln!(out, "{answer}").map_err(text)?;
            }
            Ok(())
        }
        "status" => status(&mut out),
        "unlock" => unlock(),
        "lock" => send(&Request::Lock).map(drop),
        "password" => {
            let old = terminal::ask("Old password: ").map_err(text)?;
            let new = terminal::ask_twice("New password: ").map_err(text)?;
            answered(client(USUAL)?.change_password(&old, &new, Some(false))).map(drop)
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
        "recovery" => match rest.first().map(String::as_str) {
            Some("new") => new_recovery_key(&mut out),
            Some("use") => use_recovery_key(),
            Some("remove") => {
                be_unlocked()?;
                send(&Request::RemoveSlot(Kind::Recovery)).map(drop)
            }
            _ => Err("recovery needs new, use or remove".into()),
        },
        "passwordless" => match rest.first().map(String::as_str) {
            Some("on") => passwordless_on(),
            Some("off") => passwordless_off(),
            _ => Err("passwordless needs on or off".into()),
        },
        "backups" => backups(&mut out),
        "restore" => restore(rest.first().ok_or("the number of a copy is missing")?),
        "export" => export(rest),
        "import" => import(rest),
        other => Err(format!("{other} is not a command")),
    }
}

fn status(out: &mut impl Write) -> Result<(), String> {
    let Reply::Status {
        door,
        locked,
        provider,
        slots,
        expects,
        entries,
        problem,
        damaged,
        ..
    } = send(&Request::Status)?
    else {
        return Err("the answer is not a status".into());
    };
    let state = match (&door, locked) {
        (None, _) => "not created, use: zestsecrets unlock",
        (Some(_), true) => "locked",
        (Some(_), false) => "unlocked",
    };
    let programs = if provider {
        "zestsecrets"
    } else {
        "another keyring"
    };
    let has = |kind| find(&slots, kind).is_some();
    let recovery = if has(Kind::Recovery) { "yes" } else { "no" };
    let passwordless = if has(Kind::Login) { "on" } else { "off" };
    let mut lines = vec![
        format!("secrets: {state}"),
        format!("programs use: {programs}"),
        format!("entries: {entries}"),
        format!("recovery key: {recovery}"),
        format!("passwordless: {passwordless}"),
    ];
    if expects {
        lines.push(
            "login password: new. Unlock with the old one, after that logging in unlocks again"
                .into(),
        );
    }
    lines.extend(problem.map(|problem| format!("problem: {problem}")));
    lines.extend(
        damaged
            .iter()
            .map(|file| format!("damaged file: {}", file.display())),
    );
    if entries == 0 && gnome::files().is_ok_and(|files| !files.is_empty()) {
        lines.push("GNOME Keyring has saved keyrings, use: zestsecrets import --gnome".into());
    }
    writeln!(out, "{}", lines.join("\n")).map_err(text)
}

fn unlock() -> Result<(), String> {
    let status = send(&Request::Status)?;
    let password = match status {
        Reply::Status { door: None, .. } => {
            eprintln!(
                "The secrets are created. With your login password, logging in unlocks them."
            );
            terminal::ask_twice("New password: ")
        }
        Reply::Status { expects: true, .. } => {
            eprintln!(
                "Your login password is new. After the old one is entered, logging in unlocks the secrets again."
            );
            terminal::ask("Old password: ")
        }
        _ => terminal::ask("Password: "),
    };
    answered(client(USUAL)?.unlock(&password.map_err(text)?)).map(drop)
}

fn be_unlocked() -> Result<(), String> {
    match send(&Request::Status)? {
        Reply::Status { door: None, .. } => Err("there are no secrets yet".into()),
        Reply::Status { locked: false, .. } => Ok(()),
        _ => unlock(),
    }
}

fn known_key() -> Result<Key, String> {
    let door = client(USUAL)?.door().map_err(text)?;
    let door = door.ok_or("there are no secrets yet, use: zestsecrets unlock")?;
    let password = terminal::ask("Password: ").map_err(text)?;
    let key = door.lock.open(&password);
    key.map_err(|_| text(Failure::WrongPassword))
}

fn add_slot(key: Key, kind: Kind, public: Vec<u8>) -> Result<(), String> {
    send(&Request::AddSlot { key, kind, public }).map(drop)
}

fn new_recovery_key(out: &mut impl Write) -> Result<(), String> {
    let key = known_key()?;
    let (words, secret) = recovery::new().map_err(text)?;
    add_slot(key, Kind::Recovery, public(&secret).to_vec())?;
    eprintln!(
        "This key opens the secrets without the password. Write it down and keep it away from this computer. It is not shown again. An older recovery key does not work any more."
    );
    writeln!(out, "{}", *words).map_err(text)
}

fn use_recovery_key() -> Result<(), String> {
    let words = terminal::ask("Recovery key: ").map_err(text)?;
    let secret = std::str::from_utf8(&words).ok().and_then(recovery::read);
    let secret = secret.ok_or("this is not a recovery key, or it has a typing mistake")?;
    let client = client(USUAL)?;
    let key = client
        .open_slot(Kind::Recovery, &secret)
        .map_err(text)?
        .ok_or("this recovery key does not belong to these secrets")?;
    let new = terminal::ask_twice("New password: ").map_err(text)?;
    answered(client.change_key(key, &new, Some(false)))?;
    answered(client.reopen(&new)).map(drop)
}

struct TextAgent(Child);

impl TextAgent {
    fn start() -> Option<Self> {
        let process = format!("--process={}", std::process::id());
        let mut agent = Command::new("pkttyagent")
            .args(["--fallback", "--notify-fd=1", &process])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .ok()?;
        if let Some(mut told) = agent.stdout.take() {
            let _ = told.read_to_end(&mut Vec::new());
        }
        Some(Self(agent))
    }
}

impl Drop for TextAgent {
    fn drop(&mut self) {
        if matches!(self.0.try_wait(), Ok(None)) {
            let _ = kill_process(Pid::from_child(&self.0), Signal::TERM);
        }
        let _ = self.0.wait();
    }
}

fn ask_the_system(word: &str) -> Result<Vec<u8>, String> {
    let _agent = TextAgent::start();
    let answer = Command::new("pkexec")
        .args([PROGRAM, COMMAND, word])
        .stderr(Stdio::inherit())
        .output()
        .map_err(|error| format!("pkexec: {error}"))?;
    if answer.status.success() {
        Ok(answer.stdout)
    } else {
        Err("permission was refused, so nothing was changed".into())
    }
}

fn passwordless_on() -> Result<(), String> {
    let key = known_key()?;
    let public = passwordless::read_public(&ask_the_system("new")?)?;
    add_slot(key, Kind::Login, public)
}

fn passwordless_off() -> Result<(), String> {
    be_unlocked()?;
    ask_the_system("remove")?;
    send(&Request::RemoveSlot(Kind::Login)).map(drop)
}

fn copies() -> Result<Vec<(u64, Option<usize>)>, String> {
    match send(&Request::Copies)? {
        Reply::Copies(copies) => Ok(copies),
        _ => Err("the answer is not a list of copies".into()),
    }
}

fn day(time: u64) -> String {
    let time = UNIX_EPOCH + Duration::from_secs(time.min(1 << 40));
    let time = DateTime::<Local>::from(time);
    time.format("%Y-%m-%d %H:%M").to_string()
}

fn backups(out: &mut impl Write) -> Result<(), String> {
    for (number, (time, entries)) in (1..).zip(copies()?) {
        let entries = entries.map_or("damaged".into(), |entries| format!("{entries} entries"));
        writeln!(out, "{number}  {}  {entries}", day(time)).map_err(text)?;
    }
    Ok(())
}

fn restore(number: &str) -> Result<(), String> {
    let copies = copies()?;
    let place = number.parse::<usize>().ok().and_then(|n| n.checked_sub(1));
    let (time, _) = place
        .and_then(|place| copies.get(place))
        .ok_or_else(|| format!("{number} is not in the list of: zestsecrets backups"))?;
    send(&Request::Restore(*time))?;
    eprintln!(
        "The secrets are those of {}. Unlock them with the password of that time.",
        day(*time)
    );
    Ok(())
}

fn export(words: &[String]) -> Result<(), String> {
    let (is_plain, file) = match words {
        [option, file] if option == "--plain" => (true, file),
        [option, other] => {
            let wrong = if option.starts_with('-') {
                option
            } else {
                other
            };
            return Err(format!("{wrong} is not an option of export"));
        }
        [file] if !file.starts_with('-') => (false, file),
        _ => return Err("the name of a file is missing".into()),
    };
    be_unlocked()?;
    let Reply::Collections(collections) = send(&Request::Export)? else {
        return Err("the answer is not an export".into());
    };
    let bytes = if is_plain {
        exchange::write_plain(collections).map_err(text)?
    } else {
        let password = terminal::ask_twice("Password for the file: ").map_err(text)?;
        let sealed = exchange::write_sealed(collections, &password);
        Password::new(sealed.map_err(text)?)
    };
    exchange::write_new(Path::new(file), &bytes).map_err(|error| format!("{file}: {error}"))
}

fn read_file(file: &Path, last: &mut Password) -> Result<Vec<Collection>, String> {
    let name = file.display();
    let failed = |error: String| format!("{name}: {error}");
    let bytes = Password::new(std::fs::read(file).map_err(|error| failed(text(error)))?);
    if !needs_password(&bytes) {
        return exchange::read(&bytes, &[]).map_err(failed);
    }
    if !last.is_empty()
        && let Ok(found) = exchange::read(&bytes, last)
    {
        return Ok(found);
    }
    *last = terminal::ask(&format!("Password of {name}: ")).map_err(text)?;
    exchange::read(&bytes, last).map_err(failed)
}

fn import(words: &[String]) -> Result<(), String> {
    let words: Vec<&str> = words.iter().map(String::as_str).collect();
    let mut last = Password::default();
    let found = match words.as_slice() {
        ["--gnome"] => {
            let files = gnome::files().map_err(text)?;
            if files.is_empty() {
                return Err("GNOME Keyring has not saved a keyring".into());
            }
            be_unlocked()?;
            let mut found = Vec::new();
            for file in files {
                match read_file(&file, &mut last) {
                    Ok(collections) => found.extend(collections),
                    Err(error) => eprintln!("zestsecrets: not imported: {error}"),
                }
            }
            found
        }
        ["--running"] => {
            if matches!(
                send(&Request::Status)?,
                Reply::Status { provider: true, .. }
            ) {
                return Err("programs use zestsecrets already, so there is no other keyring to copy from. README.md tells how to start the other one first".into());
            }
            be_unlocked()?;
            other::read()?
        }
        [file] if !file.starts_with('-') => {
            be_unlocked()?;
            read_file(Path::new(file), &mut last)?
        }
        [] => return Err("the name of a file, --gnome or --running is missing".into()),
        [first, rest @ ..] => {
            let wrong = rest.first().unwrap_or(first);
            return Err(format!("{wrong} is not an option of import"));
        }
    };
    let Reply::Merged(merged) = send(&Request::Import(found))? else {
        return Err("the answer is not a report".into());
    };
    eprintln!(
        "added: {}, replaced by a newer one: {}, there already: {}",
        merged.added, merged.replaced, merged.skipped
    );
    Ok(())
}

fn login(numbers: (u32, u32)) -> Result<(), String> {
    let from_root = reach_as_root(numbers.0);
    become_user(numbers)?;
    let password = terminal::input().map_err(text)?;
    let client = client(AT_LOGIN)?;
    if password.is_empty() || !client.is_served() {
        return Ok(());
    }
    answered(client.log_in(&password, from_root)).map(drop)
}

fn passwordless_login(numbers: (u32, u32)) -> Result<(), String> {
    let Some(secret) = passwordless::secret(numbers.0)? else {
        return Ok(());
    };
    become_user(numbers)?;
    let client = client(AT_LOGIN)?;
    let key = client.open_slot(Kind::Login, &secret).map_err(text)?;
    let key = key.ok_or("the key of root does not belong to these secrets")?;
    answered(client.ask(&Request::Open(key))).map(drop)
}

fn reopen() -> Result<(), String> {
    let password = terminal::input().map_err(text)?;
    let client = client(AT_LOGIN)?;
    if password.is_empty() || !client.is_served() {
        return Ok(());
    }
    answered(client.reopen(&password)).map(drop)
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
        return answered(client.change_password(old, new, None)).map(drop);
    }
    let file = file().ok_or("HOME is not set")?;
    let mut vault = Vault::load(&file);
    let Some(door) = vault.door() else {
        return Ok(());
    };
    let old = door
        .lock
        .open(old)
        .map_err(|_| text(Failure::WrongPassword))?;
    let (lock, key) = Lock::new(new).map_err(text)?;
    vault.change_key(&old, lock, key, None).map_err(text)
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
            ("reopen 1000", "numbers"),
            ("passwordless-login", "numbers"),
            ("passwordless-key new", "pkexec"),
            ("recovery", "new, use or remove"),
            ("recovery now", "new, use or remove"),
            ("recovery new now", "now"),
            ("passwordless", "on or off"),
            ("restore", "number"),
            ("backups 1", "1 is not"),
            ("export", "file"),
            ("export --plain", "file"),
            ("export --other file", "--other"),
            ("import", "file"),
            ("import --other", "--other"),
            ("import file now", "now"),
        ] {
            let error = run(&words(line)).unwrap_err();
            assert!(error.contains(part), "{line}: {error}");
        }
    }
}
