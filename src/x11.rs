use crate::sessions::quote;
use nix::sys::signal::{Signal, kill};
use nix::unistd::Pid;
use rustix::io::{FdFlags, fcntl_setfd};
use std::fs::OpenOptions;
use std::io::{self, PipeReader, Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::fs::OpenOptionsExt;
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;
use tokio::process::{Child, Command};
use tokio::runtime::Builder;
use tokio::signal::unix::{SignalKind, signal};
use tokio::time::timeout;

pub const SERVER: &str = "Xorg";

const WILD: u16 = 0xffff;
const COOKIE: &str = "MIT-MAGIC-COOKIE-1";
const START: Duration = Duration::from_secs(20);
const FAREWELL: Duration = Duration::from_secs(2);
const HELP: Duration = Duration::from_secs(5);
const SHELL_SIGNALS: i32 = 128;

fn text(error: impl ToString) -> String {
    error.to_string()
}

fn authority(cookie: &[u8]) -> Vec<u8> {
    let mut words = WILD.to_be_bytes().to_vec();
    for part in [&[][..], &[], COOKIE.as_bytes(), cookie] {
        words.extend_from_slice(&u16::try_from(part.len()).unwrap_or_default().to_be_bytes());
        words.extend_from_slice(part);
    }
    words
}

fn write_authority(file: &Path) -> io::Result<()> {
    let mut cookie = [0; 16];
    std::fs::File::open("/dev/urandom")?.read_exact(&mut cookie)?;
    let _ = std::fs::remove_file(file);
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(file)?
        .write_all(&authority(&cookie))
}

pub fn arguments(seat: &str, console: Option<&str>) -> Vec<String> {
    let mut arguments: Vec<String> = ["-keeptty", "-noreset", "-nolisten", "tcp"]
        .map(str::to_owned)
        .into();
    match console {
        Some(number) => arguments.push(format!("vt{number}")),
        None => arguments.extend(["-seat".to_owned(), seat.to_owned()]),
    }
    arguments
}

async fn end(child: &mut Child) {
    if let Some(id) = child.id() {
        let _ = kill(Pid::from_raw(id.cast_signed()), Signal::SIGTERM);
    }
    if timeout(FAREWELL, child.wait()).await.is_err() {
        let _ = child.kill().await;
    }
}

async fn helps(mut command: Command) -> bool {
    let status = timeout(HELP, command.kill_on_drop(true).status()).await;
    matches!(status, Ok(Ok(status)) if status.success())
}

async fn tell_the_services(display: &str, file: &Path) {
    let names = ["DISPLAY", "XAUTHORITY"];
    for (program, first) in [
        ("dbus-update-activation-environment", &["--systemd"][..]),
        ("systemctl", &["--user", "import-environment"]),
    ] {
        let mut command = Command::new(program);
        command.args(first).args(names);
        command.env("DISPLAY", display).env("XAUTHORITY", file);
        command.stdin(Stdio::null()).stdout(Stdio::null());
        if helps(command).await {
            return;
        }
    }
}

async fn read_resources(display: &str, file: &Path) {
    let Some(own) = std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".Xresources"))
    else {
        return;
    };
    if own.is_file() {
        let mut command = Command::new("xrdb");
        command.arg("-merge").arg(own);
        command.env("DISPLAY", display).env("XAUTHORITY", file);
        helps(command).await;
    }
}

fn start(file: &Path) -> Result<(Child, PipeReader), String> {
    let read = |name: &str| std::env::var(name).ok().filter(|value| !value.is_empty());
    let (numbers, theirs) = io::pipe().map_err(text)?;
    fcntl_setfd(&theirs, FdFlags::empty()).map_err(text)?;
    let seat = read("XDG_SEAT").unwrap_or_else(|| crate::place::SEAT.to_owned());
    let mut command = Command::new(SERVER);
    command.args(arguments(&seat, read("XDG_VTNR").as_deref()));
    command.arg("-auth").arg(file);
    command
        .arg("-displayfd")
        .arg(theirs.as_raw_fd().to_string());
    let server = command
        .spawn()
        .map_err(|error| format!("{SERVER}: {error}"))?;
    Ok((server, numbers))
}

async fn display(mut numbers: PipeReader) -> Option<String> {
    let number = tokio::task::spawn_blocking(move || {
        let mut words = String::new();
        let mut letter = [0];
        while numbers.read(&mut letter).is_ok_and(|length| length == 1) && letter != *b"\n" {
            words.push(char::from(letter[0]));
        }
        words
    });
    let number = timeout(START, number).await.ok()?.ok()?;
    let number: u32 = number.trim().parse().ok()?;
    Some(format!(":{number}"))
}

async fn prepare(numbers: PipeReader, file: &Path) -> Option<String> {
    let display = display(numbers).await?;
    tell_the_services(&display, file).await;
    read_resources(&display, file).await;
    Some(display)
}

pub fn run(words: &[String]) -> Result<(), String> {
    let (program, arguments) = words.split_first().ok_or("there is no session to start")?;
    let folder = std::env::var_os("XDG_RUNTIME_DIR").ok_or("XDG_RUNTIME_DIR is not set")?;
    let file = Path::new(&folder).join(format!("zestlogin-x11-{}", std::process::id()));
    write_authority(&file).map_err(|error| format!("{}: {error}", file.display()))?;
    let runtime = Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(text)?;
    let status = runtime.block_on(async {
        let mut stop = signal(SignalKind::terminate()).map_err(text)?;
        let (mut server, numbers) = start(&file)?;
        let display = tokio::select! {
            display = prepare(numbers, &file) => display,
            _ = server.wait() => None,
            _ = stop.recv() => {
                end(&mut server).await;
                return Ok(None);
            }
        };
        let Some(display) = display else {
            end(&mut server).await;
            return Err(format!("{SERVER} does not start"));
        };
        let session = Command::new(program)
            .args(arguments)
            .env("DISPLAY", &display)
            .env("XAUTHORITY", &file)
            .spawn();
        let mut session = match session {
            Ok(session) => session,
            Err(error) => {
                end(&mut server).await;
                return Err(format!("{}: {error}", quote(program)));
            }
        };
        let status = tokio::select! {
            status = session.wait() => Some(status.map_err(text)?),
            _ = server.wait() => {
                eprintln!("zestlogin: {SERVER} has ended before the session");
                end(&mut session).await;
                None
            }
            _ = stop.recv() => {
                end(&mut session).await;
                None
            }
        };
        end(&mut server).await;
        Ok(status)
    });
    let _ = std::fs::remove_file(&file);
    match status? {
        Some(status) if !status.success() => {
            let signal = status.signal().map(|signal| SHELL_SIGNALS + signal);
            std::process::exit(status.code().or(signal).unwrap_or(1))
        }
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_authority_fits_every_display() {
        let words = authority(&[7; 16]);
        assert_eq!(words[..6], [0xff, 0xff, 0, 0, 0, 0]);
        assert_eq!(words[6..8], [0, 18]);
        assert_eq!(&words[8..26], COOKIE.as_bytes());
        assert_eq!(words[26..28], [0, 16]);
        assert_eq!(words[28..], [7; 16]);
    }

    #[test]
    fn the_server_takes_the_console_or_the_seat() {
        let home = arguments("seat0", Some("7"));
        assert!(home.contains(&"vt7".to_owned()) && !home.contains(&"-seat".to_owned()));
        let other = arguments("seat1", None);
        assert_eq!(other[4..], ["-seat", "seat1"]);
    }
}
