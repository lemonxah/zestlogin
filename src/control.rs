use crate::protocol::{receive, send};
use crate::tty;
use nix::unistd::Uid;
use serde::{Deserialize, Serialize};
use std::io;
use std::os::unix::net::UnixStream;
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

pub const PATH: &str = "/run/zestlogin/control";

const PATIENCE: Duration = Duration::from_secs(10);
const PAUSE: Duration = Duration::from_millis(100);
const ANSWER: Duration = Duration::from_secs(3);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Call {
    Locked,
    Switch,
    Open { user: u32 },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Answer {
    Open,
    Done,
    NotLocked,
    Refused(String),
}

pub fn can_switch() -> bool {
    Path::new(PATH).exists()
        && std::env::var("XDG_VTNR").is_ok_and(|number| !number.is_empty())
        && tty::active().is_some()
}

pub struct Lock {
    stream: UnixStream,
}

impl Lock {
    pub fn register(
        told: impl Fn(Answer) + Send + 'static,
        ended: impl FnOnce() + Send + 'static,
    ) -> io::Result<Self> {
        let stream = UnixStream::connect(PATH)?;
        let mut from = stream.try_clone()?;
        std::thread::spawn(move || {
            while let Ok(answer) = receive(&mut from) {
                told(answer);
            }
            ended();
        });
        Ok(Self { stream })
    }

    pub fn say_locked(&self) -> io::Result<()> {
        send(&mut &self.stream, &Call::Locked)
    }

    pub fn switch(&self) -> io::Result<()> {
        send(&mut &self.stream, &Call::Switch)
    }
}

pub fn open(user: Uid) -> io::Result<()> {
    let mut stream = UnixStream::connect(PATH)?;
    stream.set_read_timeout(Some(ANSWER))?;
    stream.set_write_timeout(Some(ANSWER))?;
    let user = user.as_raw();
    send(&mut stream, &Call::Open { user })?;
    receive::<Answer>(&mut stream).map(drop)
}

fn ask_to_switch() -> io::Result<Answer> {
    let mut stream = UnixStream::connect(PATH)?;
    send(&mut stream, &Call::Switch)?;
    receive(&mut stream)
}

fn lock_first() -> Result<(), String> {
    let mut command = Command::new("/proc/self/exe");
    command.arg0("zestlogin").arg("lock").process_group(0);
    command.stdin(Stdio::null()).stdout(Stdio::null());
    command
        .spawn()
        .map(drop)
        .map_err(|error| format!("the screen is not locked: {error}"))
}

pub fn switch() -> Result<(), String> {
    let mut locks = false;
    let end = Instant::now() + PATIENCE;
    loop {
        let answer = ask_to_switch()
            .map_err(|error| format!("the login service does not answer: {error}"))?;
        match answer {
            Answer::Done | Answer::Open => return Ok(()),
            Answer::Refused(reason) => return Err(reason),
            Answer::NotLocked if !locks => {
                lock_first()?;
                locks = true;
            }
            Answer::NotLocked if Instant::now() > end => {
                return Err("the screen is not locked, so nothing else is shown".into());
            }
            Answer::NotLocked => std::thread::sleep(PAUSE),
        }
    }
}
