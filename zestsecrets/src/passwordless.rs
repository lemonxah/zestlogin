use crate::seal::{Key, hex, inner, new_key};
use crate::slot::public;
use crate::vault::write;
use rustix::process::geteuid;
use std::io::{ErrorKind, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use zeroize::Zeroizing;

pub const COMMAND: &str = "passwordless-key";
pub const PROGRAM: &str = "/usr/bin/zestsecrets";

const FOLDER: &str = "/var/lib/zestsecrets";
const CREDENTIALS: &str = "/usr/bin/systemd-creds";

fn text(error: impl ToString) -> String {
    error.to_string()
}

fn place(user: u32) -> PathBuf {
    Path::new(FOLDER).join(user.to_string())
}

fn asking_user(value: Option<&str>) -> Result<u32, String> {
    value
        .filter(|value| value.bytes().all(|byte| byte.is_ascii_digit()))
        .and_then(|value| value.parse().ok())
        .filter(|user| *user != 0)
        .ok_or_else(|| "this command is started by pkexec for a user".into())
}

fn credentials(
    command: &str,
    options: &[&str],
    user: u32,
    input: &[u8],
) -> Result<Zeroizing<Vec<u8>>, String> {
    let mut child = Command::new(CREDENTIALS)
        .arg(command)
        .args(options)
        .args([&format!("--name=zestsecrets-{user}"), "-", "-"])
        .env_clear()
        .env("PATH", "/usr/bin:/usr/sbin")
        .current_dir("/")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .map_err(|error| format!("{CREDENTIALS} of systemd 250 or newer is needed: {error}"))?;
    if let Some(mut stdin) = child.stdin.take() {
        stdin.write_all(input).map_err(text)?;
    }
    let mut found = Zeroizing::new(Vec::with_capacity(4096));
    if let Some(mut stdout) = child.stdout.take() {
        stdout.read_to_end(&mut found).map_err(text)?;
    }
    if child.wait().map_err(text)?.success() {
        Ok(found)
    } else {
        Err(format!("{CREDENTIALS} {command} has failed"))
    }
}

pub fn root_command(words: &[String]) -> Result<Option<String>, String> {
    if !geteuid().is_root() {
        return Err("this command is started by pkexec for a user".into());
    }
    let user = asking_user(std::env::var("PKEXEC_UID").ok().as_deref())?;
    let words: Vec<&str> = words.iter().map(String::as_str).collect();
    match words.as_slice() {
        ["new"] => {
            let secret = new_key().map_err(text)?;
            let sealed = credentials("encrypt", &["--tpm2-pcrs="], user, &*secret)?;
            write(&place(user), &sealed).map_err(text)?;
            Ok(Some(hex::write(&public(&secret))))
        }
        ["remove"] => match std::fs::remove_file(place(user)) {
            Err(error) if error.kind() != ErrorKind::NotFound => Err(text(error)),
            _ => Ok(None),
        },
        _ => Err(format!("{COMMAND} needs new or remove")),
    }
}

pub fn secret(user: u32) -> Result<Option<Key>, String> {
    let sealed = match std::fs::read(place(user)) {
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
        sealed => sealed.map_err(text)?,
    };
    let secret = credentials("decrypt", &[], user, &sealed)?;
    inner(&secret)
        .map(Some)
        .map_err(|_| "the key is not usable".into())
}

pub fn read_public(output: &[u8]) -> Result<Vec<u8>, String> {
    std::str::from_utf8(output)
        .ok()
        .and_then(|text| hex::read(text.trim()))
        .filter(|public| public.len() == 32)
        .ok_or_else(|| "the answer is not a key".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_user_who_asks_through_pkexec_is_accepted() {
        assert_eq!(asking_user(Some("1000")), Ok(1000));
        for wrong in [
            None,
            Some(""),
            Some("0"),
            Some("-1"),
            Some("+5"),
            Some("../1000"),
            Some("4294967296"),
        ] {
            assert!(asking_user(wrong).is_err(), "{wrong:?}");
        }
    }

    #[test]
    fn the_answer_has_to_be_a_key() {
        assert_eq!(read_public(b"").ok(), None);
        assert_eq!(read_public(b"00ff\n").ok(), None);
        let key = hex::write(&[7; 32]);
        assert_eq!(read_public(format!("{key}\n").as_bytes()), Ok(vec![7; 32]));
    }
}
