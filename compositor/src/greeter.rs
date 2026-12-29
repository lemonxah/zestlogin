use crate::state::Client;
use crate::text;
use rustix::io::{FdFlags, fcntl_setfd};
use smithay::reexports::wayland_server::DisplayHandle;
use std::ffi::OsString;
use std::io::{Read, Write};
use std::os::fd::{AsRawFd, OwnedFd};
use std::os::unix::net::UnixStream;
use std::process::{Child, Command};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use zestlogin::screens::{self, Rows, Told, Wish};

const PATIENCE: Duration = Duration::from_secs(2);
const LONGEST: usize = 64 * 1024;

pub enum Ended {
    Stopped,
    Left,
    Failed(String),
}

pub struct Heard {
    pub wishes: Vec<Wish>,
    pub more: bool,
}

pub struct Greeter {
    command: Vec<OsString>,
    running: Option<(Child, UnixStream)>,
    list: String,
    heard: Vec<u8>,
    gone: Arc<AtomicBool>,
    pub shown: bool,
}

impl Greeter {
    pub fn new(command: Vec<OsString>) -> Self {
        Self {
            command,
            running: None,
            list: String::new(),
            heard: Vec::new(),
            gone: Arc::default(),
            shown: false,
        }
    }

    pub fn has_started(&self) -> bool {
        self.running.is_some()
    }

    pub fn is_gone(&self) -> bool {
        self.gone.load(Ordering::Relaxed)
    }

    pub fn tell(&mut self, told: &Told) -> Result<(), String> {
        match &mut self.running {
            Some((_, link)) => link
                .write_all(screens::write(told).as_bytes())
                .map_err(text),
            None => Ok(()),
        }
    }

    pub fn tell_monitors(
        &mut self,
        display: &mut DisplayHandle,
        monitors: &Rows,
    ) -> Result<Option<UnixStream>, String> {
        let list = screens::write(&Told::Monitors(monitors.clone()));
        if list == self.list || (monitors.is_empty() && self.running.is_none()) {
            return Ok(None);
        }
        let mut new = None;
        if self.running.is_none() {
            let (child, link) = self.start(display)?;
            new = Some(link.try_clone().map_err(text)?);
            self.running = Some((child, link));
        }
        if let Some((_, link)) = &mut self.running {
            link.write_all(list.as_bytes()).map_err(text)?;
        }
        self.list = list;
        Ok(new)
    }

    pub fn hear(&mut self, link: &mut &UnixStream) -> Heard {
        let mut part = [0; 4096];
        let mut wishes = Vec::new();
        match link.read(&mut part) {
            Ok(0) | Err(_) => {
                return Heard {
                    wishes,
                    more: false,
                };
            }
            Ok(length) => self.heard.extend_from_slice(&part[..length]),
        }
        let Some(end) = self.heard.iter().rposition(|byte| *byte == b'\n') else {
            return Heard {
                wishes,
                more: self.heard.len() < LONGEST,
            };
        };
        let lines: Vec<u8> = self.heard.drain(..=end).collect();
        let mut lines = lines.as_slice();
        while let Some(wish) = screens::next(&mut lines) {
            wishes.push(wish);
        }
        Heard { wishes, more: true }
    }

    fn start(&self, display: &mut DisplayHandle) -> Result<(Child, UnixStream), String> {
        let (program, arguments) = self
            .command
            .split_first()
            .ok_or("there is no program to start")?;
        let (ours, theirs) = UnixStream::pair().map_err(text)?;
        display
            .insert_client(ours, Arc::new(Client::new(self.gone.clone())))
            .map_err(text)?;
        fcntl_setfd(&theirs, FdFlags::empty()).map_err(text)?;
        let (link, input) = UnixStream::pair().map_err(text)?;
        let child = Command::new(program)
            .args(arguments)
            .env("WAYLAND_SOCKET", theirs.as_raw_fd().to_string())
            .env_remove("WAYLAND_DISPLAY")
            .env_remove("DISPLAY")
            .stdin(OwnedFd::from(input))
            .spawn()
            .map_err(|error| format!("{}: {error}", program.display()))?;
        Ok((child, link))
    }

    pub fn end(&mut self, ended: Ended) -> Result<(), String> {
        let Some((mut child, link)) = self.running.take() else {
            return match ended {
                Ended::Failed(error) => Err(error),
                Ended::Stopped | Ended::Left => Ok(()),
            };
        };
        drop(link);
        let start = Instant::now();
        while matches!(ended, Ended::Left) && start.elapsed() < PATIENCE {
            if let Some(status) = child.try_wait().map_err(text)? {
                return if status.success() {
                    Ok(())
                } else {
                    Err(format!("the login screen has ended: {status}"))
                };
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        let _ = child.kill();
        child.wait().map_err(text)?;
        match ended {
            Ended::Stopped => Ok(()),
            Ended::Left => Err("the login screen did not end".into()),
            Ended::Failed(error) => Err(error),
        }
    }
}
