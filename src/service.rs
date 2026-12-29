use crate::config::Config;
use crate::ended::{ENDED, Ended, Report};
use crate::guests::{self, GREETS, Guests, HOLDS, Home};
use crate::place::Place;
use crate::tty;
use crate::worker::Role;
use nix::unistd::{Uid, User, chown};
use std::fs::Permissions;
use std::io::{self, ErrorKind};
use std::os::fd::OwnedFd;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::os::unix::process::CommandExt;
use std::path::PathBuf;
use std::pin::Pin;
use std::process::{Command, ExitStatus, Stdio};
use std::task::Poll;
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt, ReadBuf};
use tokio::net::{UnixListener, UnixStream};
use tokio::process::Child;
use tokio::runtime::Builder;
use tokio::signal::unix::{Signal, SignalKind, signal};
use tokio::time::{Instant, sleep, sleep_until, timeout};

pub const USER: &str = "zestlogin";
pub const SOCKET: &str = "ZESTLOGIN_SOCKET";
pub const CONFIG: &str = "ZESTLOGIN_CONFIG";
pub const GUEST: &str = "ZESTLOGIN_GUEST";
pub const READY: u8 = b'r';
pub const GO: u8 = b'g';
pub const BACK: u8 = b'b';

const SCREENS: [Role; 3] = [Role::Graphical, Role::Graphical, Role::Text];
const FAREWELL: Duration = Duration::from_secs(5);
const CLOSING: Duration = Duration::from_secs(12);
const REPORTING: Duration = Duration::from_secs(1);
const AUTOMATIC: &str = "/run/zestlogin.automatic";
const AGAIN: Duration = Duration::from_secs(5);
const MOST: usize = 3;

pub struct Orders {
    pub file: PathBuf,
    pub place: Place,
    pub is_guest: bool,
}

enum Shown {
    Stopped,
    Failed,
    Left,
    Returned,
    Chosen(Box<Worker>),
}

struct Worker {
    child: Child,
    link: UnixStream,
}

impl Worker {
    fn start(role: Role, service: &Service, input: Stdio) -> io::Result<Self> {
        let (ours, theirs) = std::os::unix::net::UnixStream::pair()?;
        ours.set_nonblocking(true)?;
        let link = UnixStream::from_std(ours)?;
        let mut command = tokio::process::Command::new("/proc/self/exe");
        command.arg0("zestlogin").args(["worker", role.name()]);
        command.args(service.place.arguments());
        command.arg("--config").arg(&service.file);
        command.env_remove(ENDED).env_remove(GUEST);
        if role != Role::Login {
            if let Some(ended) = &service.ended {
                command.env(ENDED, ended.write());
            }
            if service.is_guest {
                command.env(GUEST, "1");
            }
        }
        command.stdin(input).stdout(OwnedFd::from(theirs));
        let child = command.spawn()?;
        Ok(Self { child, link })
    }

    async fn hang_up(&mut self) {
        let _ = self.link.shutdown().await;
    }

    async fn close(mut self) {
        self.hang_up().await;
        if timeout(CLOSING, self.child.wait()).await.is_err() {
            eprintln!("zestlogin: a session does not close and is killed");
            let _ = self.child.kill().await;
        }
    }

    async fn abandon(mut self) {
        let _ = self.child.kill().await;
    }

    async fn report(&mut self) -> Report {
        let mut words = Vec::new();
        let _ = timeout(REPORTING, self.link.read_to_end(&mut words)).await;
        serde_json::from_slice(&words).unwrap_or_default()
    }
}

async fn heard(logins: &mut [Worker]) -> (usize, Option<u8>) {
    std::future::poll_fn(|context| {
        for (at, login) in logins.iter_mut().enumerate() {
            let mut word = [0];
            let mut buffer = ReadBuf::new(&mut word);
            if let Poll::Ready(read) = Pin::new(&mut login.link).poll_read(context, &mut buffer) {
                let word = read.ok().and_then(|()| buffer.filled().first().copied());
                return Poll::Ready((at, word));
            }
        }
        Poll::Pending
    })
    .await
}

async fn passed(end: Option<Instant>) {
    match end {
        Some(end) => sleep_until(end).await,
        None => std::future::pending().await,
    }
}

async fn tend(guests: &mut Option<Guests>, home: Home) {
    match guests {
        Some(guests) => guests.tend(home).await,
        None => std::future::pending().await,
    }
}

struct Service {
    file: PathBuf,
    place: Place,
    is_guest: bool,
    user: User,
    stop: Signal,
    guests: Option<Guests>,
    ended: Option<Ended>,
}

pub fn serve(orders: Orders) -> Result<(), String> {
    if !Uid::effective().is_root() {
        return Err("serve needs root. It is started by zestlogin.service".into());
    }
    let program = std::env::current_exe().map_err(|error| error.to_string())?;
    let runtime = Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|error| error.to_string())?;
    let (goes_on, ended) = runtime.block_on(async {
        let user = User::from_name(USER)
            .map_err(|error| error.to_string())?
            .ok_or_else(|| format!("the user {USER} does not exist"))?;
        let stop = signal(SignalKind::terminate()).map_err(|error| error.to_string())?;
        let is_first = orders.place == Place::default();
        let mut service = Service {
            guests: is_first.then(|| Guests::new(&orders.file)),
            file: orders.file,
            place: orders.place,
            is_guest: orders.is_guest,
            user,
            stop,
            ended: Ended::of_the_environment(),
        };
        let done = service.run().await;
        if let Some(guests) = &mut service.guests {
            guests.close().await;
        }
        done.map(|goes_on| (goes_on, service.ended))
    })?;
    drop(runtime);
    if !goes_on {
        return Ok(());
    }
    let mut command = Command::new(&program);
    command.args(std::env::args_os().skip(1)).env_remove(ENDED);
    if let Some(ended) = ended {
        command.env(ENDED, ended.write());
    }
    let error = command.exec();
    Err(format!("{}: {error}", program.display()))
}

fn is_the_first_time() -> bool {
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(AUTOMATIC)
        .inspect_err(|error| {
            if error.kind() != ErrorKind::AlreadyExists {
                eprintln!("zestlogin: {AUTOMATIC}: {error}");
            }
        })
        .is_ok()
}

impl Service {
    fn is_alone(&self) -> bool {
        self.guests.as_ref().is_none_or(Guests::are_none)
    }

    fn has_guests(&self) -> bool {
        self.guests.as_ref().is_some_and(Guests::are_here)
    }

    fn is_shown(&self) -> bool {
        self.place
            .console
            .zip(tty::active())
            .is_none_or(|(own, active)| own == active)
    }

    fn tell(&self, word: u8) {
        if self.is_guest {
            guests::tell(word);
        }
    }

    async fn run(&mut self) -> Result<bool, String> {
        if let Some(session) = self.log_in_alone().await? {
            self.show_console();
            if !self.finish(session).await || !self.is_wanted().await {
                return Ok(false);
            }
            if self.is_alone() {
                return Ok(true);
            }
        }
        loop {
            self.tell(GREETS);
            self.show_console();
            let shown = match self.greet().await {
                Ok(Shown::Left) if self.is_guest => return Ok(false),
                Ok(Shown::Left | Shown::Failed) => Err("the login screen does not start".into()),
                shown => shown,
            };
            let goes_on = match shown {
                Ok(Shown::Chosen(session)) => {
                    self.tell(HOLDS);
                    let goes_on = self.finish(*session).await;
                    goes_on && self.is_wanted().await
                }
                Ok(Shown::Returned) => {
                    self.ended = None;
                    !self.is_guest && self.rest().await
                }
                Ok(_) => false,
                Err(error) if self.is_guest || !self.has_guests() => return Err(error),
                Err(error) => {
                    eprintln!("zestlogin: {error}. It is started again, for the others");
                    self.pause().await && self.is_wanted().await
                }
            };
            if !goes_on {
                return Ok(false);
            }
            if self.is_alone() {
                return Ok(true);
            }
        }
    }

    async fn is_wanted(&mut self) -> bool {
        if self.is_guest {
            self.ended.is_some() && self.is_shown()
        } else {
            self.is_shown() || self.rest().await
        }
    }

    async fn rest(&mut self) -> bool {
        tokio::select! {
            () = tend(&mut self.guests, Home::Rests) => true,
            _ = self.stop.recv() => false,
        }
    }

    async fn pause(&mut self) -> bool {
        tokio::select! {
            () = tend(&mut self.guests, Home::Holds) => true,
            () = sleep(AGAIN) => true,
            _ = self.stop.recv() => false,
        }
    }

    fn show_console(&self) {
        if let Some(number) = self.place.console
            && let Err(error) = tty::show(number)
        {
            eprintln!("zestlogin: tty{number} is not shown: {error}");
        }
    }

    async fn finish(&mut self, session: Worker) -> bool {
        self.ended = None;
        let Some(ended) = self.hold(session).await else {
            return false;
        };
        if ended.is_a_failure() {
            let report = &ended.report;
            let (name, time, cause) = (&report.session, ended.time(), report.cause());
            eprintln!("zestlogin: {name} has ended after {time}{cause}");
            self.ended = Some(ended);
        }
        true
    }

    async fn log_in_alone(&mut self) -> Result<Option<Worker>, String> {
        let automatic = Config::load(&self.file).autologin;
        if self.place != Place::default() || automatic.user.is_empty() || !is_the_first_time() {
            return Ok(None);
        }
        let started = Worker::start(Role::Automatic, self, Stdio::null());
        let mut worker = started.map_err(|error| error.to_string())?;
        if worker.link.read_u8().await.is_ok_and(|word| word == READY) {
            return Ok(Some(worker));
        }
        worker.close().await;
        eprintln!(
            "zestlogin: {} is not logged in automatically",
            automatic.user
        );
        Ok(None)
    }

    async fn greet(&mut self) -> Result<Shown, String> {
        for screen in SCREENS {
            if screen == Role::Text && self.place.console.is_none() {
                continue;
            }
            let shown = self.show(screen).await;
            match shown.map_err(|error| format!("{} login screen: {error}", screen.name()))? {
                Shown::Left if self.is_guest => return Ok(Shown::Left),
                Shown::Left | Shown::Failed => {
                    eprintln!(
                        "zestlogin: the {} login screen has ended without a login",
                        screen.name()
                    );
                }
                shown => return Ok(shown),
            }
        }
        Ok(Shown::Failed)
    }

    fn listen(&self) -> io::Result<UnixListener> {
        let path = self.place.socket();
        match std::fs::remove_file(&path) {
            Err(error) if error.kind() != ErrorKind::NotFound => return Err(error),
            _ => {}
        }
        let listener = UnixListener::bind(&path)?;
        std::fs::set_permissions(&path, Permissions::from_mode(0o600))?;
        chown(&path, Some(self.user.uid), Some(self.user.gid))?;
        Ok(listener)
    }

    async fn show(&mut self, role: Role) -> io::Result<Shown> {
        let listener = self.listen()?;
        let mut screen = Worker::start(role, self, Stdio::null())?;
        let mut logins: Vec<Worker> = Vec::new();
        let mut chosen: Option<Shown> = None;
        let mut end = None;
        let status: ExitStatus = loop {
            tokio::select! {
                _ = self.stop.recv() => {
                    for login in logins {
                        login.abandon().await;
                    }
                    screen.close().await;
                    return Ok(Shown::Stopped);
                }
                () = tend(&mut self.guests, Home::Greets) => {}
                status = screen.child.wait() => break status?,
                accepted = listener.accept(), if chosen.is_none() => {
                    if logins.len() == MOST {
                        logins.remove(0).abandon().await;
                    }
                    let stream = accepted?.0.into_std()?;
                    stream.set_nonblocking(false)?;
                    let stream = OwnedFd::from(stream);
                    logins.push(Worker::start(Role::Login, self, stream.into())?);
                }
                (at, word) = heard(&mut logins), if chosen.is_none() => {
                    let login = logins.remove(at);
                    match word {
                        Some(READY) => chosen = Some(Shown::Chosen(Box::new(login))),
                        Some(BACK) => {
                            login.close().await;
                            chosen = Some(Shown::Returned);
                        }
                        _ => login.abandon().await,
                    }
                    if chosen.is_some() {
                        end = Some(Instant::now() + FAREWELL);
                    }
                }
                () = passed(end) => {
                    eprintln!("zestlogin: the login screen does not end and is closed");
                    end = None;
                    screen.hang_up().await;
                }
            }
        };
        for login in logins {
            login.abandon().await;
        }
        Ok(match chosen {
            Some(chosen) => chosen,
            None if status.success() => Shown::Left,
            None => Shown::Failed,
        })
    }

    async fn hold(&mut self, mut session: Worker) -> Option<Ended> {
        let start = Instant::now();
        if let Err(error) = session.link.write_u8(GO).await {
            eprintln!("zestlogin: the session does not start: {error}");
        }
        loop {
            tokio::select! {
                _ = session.child.wait() => break,
                () = tend(&mut self.guests, Home::Holds) => {}
                _ = self.stop.recv() => {
                    session.close().await;
                    return None;
                }
            }
        }
        Some(Ended {
            report: session.report().await,
            seconds: start.elapsed().as_secs(),
        })
    }
}
