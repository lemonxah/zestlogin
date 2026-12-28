use crate::tty;
use crate::worker::Role;
use nix::unistd::{Uid, User, chown};
use std::fs::Permissions;
use std::io::{self, ErrorKind};
use std::os::fd::OwnedFd;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{UnixListener, UnixStream};
use tokio::process::Child;
use tokio::runtime::Builder;
use tokio::signal::unix::{Signal, SignalKind, signal};
use tokio::time::{Instant, sleep_until, timeout};

pub const USER: &str = "zestlogin";
pub const PATH: &str = "/run/zestlogin/socket";
pub const SOCKET: &str = "ZESTLOGIN_SOCKET";
pub const CONFIG: &str = "ZESTLOGIN_CONFIG";
pub const READY: u8 = b'r';
pub const GO: u8 = b'g';

const SCREENS: [Role; 3] = [Role::Graphical, Role::Graphical, Role::Text];
const FAREWELL: Duration = Duration::from_secs(5);
const CLOSING: Duration = Duration::from_secs(12);

enum Ended {
    Stopped,
    Failed,
    Chosen(Box<Worker>),
}

struct Worker {
    child: Child,
    link: UnixStream,
}

impl Worker {
    fn start(role: Role, file: &Path, input: Stdio) -> io::Result<Self> {
        let (ours, theirs) = std::os::unix::net::UnixStream::pair()?;
        ours.set_nonblocking(true)?;
        let link = UnixStream::from_std(ours)?;
        let mut command = tokio::process::Command::new("/proc/self/exe");
        command.arg0("zestlogin").args(["worker", role.name()]);
        command.arg("--config").arg(file);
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
}

async fn heard(worker: Option<&mut Worker>) -> bool {
    match worker {
        Some(worker) => worker.link.read_u8().await.is_ok_and(|word| word == READY),
        None => std::future::pending().await,
    }
}

async fn passed(end: Option<Instant>) {
    match end {
        Some(end) => sleep_until(end).await,
        None => std::future::pending().await,
    }
}

struct Service {
    file: PathBuf,
    user: User,
    stop: Signal,
}

pub fn serve(file: &Path) -> Result<(), String> {
    if !Uid::effective().is_root() {
        return Err("serve needs root. It is started by zestlogin.service".into());
    }
    let program = std::env::current_exe().map_err(|error| error.to_string())?;
    let runtime = Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|error| error.to_string())?;
    let goes_on = runtime.block_on(async {
        let user = User::from_name(USER)
            .map_err(|error| error.to_string())?
            .ok_or_else(|| format!("the user {USER} does not exist"))?;
        let mut service = Service {
            file: file.to_owned(),
            user,
            stop: signal(SignalKind::terminate()).map_err(|error| error.to_string())?,
        };
        service.round().await
    })?;
    drop(runtime);
    if !goes_on {
        return Ok(());
    }
    let error = Command::new(&program)
        .args(std::env::args_os().skip(1))
        .exec();
    Err(format!("{}: {error}", program.display()))
}

impl Service {
    async fn round(&mut self) -> Result<bool, String> {
        if let Err(error) = tty::show() {
            eprintln!("zestlogin: {} is not shown: {error}", tty::PATH);
        }
        for screen in SCREENS {
            let ended = self.show(screen).await;
            match ended.map_err(|error| format!("{} login screen: {error}", screen.name()))? {
                Ended::Stopped => return Ok(false),
                Ended::Chosen(session) => return Ok(self.hold(*session).await),
                Ended::Failed => {
                    eprintln!(
                        "zestlogin: the {} login screen has ended without a login",
                        screen.name()
                    );
                }
            }
        }
        Err("the login screen does not start".into())
    }

    fn listen(&self) -> io::Result<UnixListener> {
        match std::fs::remove_file(PATH) {
            Err(error) if error.kind() != ErrorKind::NotFound => return Err(error),
            _ => {}
        }
        let listener = UnixListener::bind(PATH)?;
        std::fs::set_permissions(PATH, Permissions::from_mode(0o600))?;
        chown(PATH, Some(self.user.uid), Some(self.user.gid))?;
        Ok(listener)
    }

    async fn show(&mut self, role: Role) -> io::Result<Ended> {
        let listener = self.listen()?;
        let mut screen = Worker::start(role, &self.file, Stdio::null())?;
        let mut login: Option<Worker> = None;
        let mut chosen = false;
        let mut end = None;
        loop {
            tokio::select! {
                _ = self.stop.recv() => {
                    if let Some(login) = login.take() {
                        login.abandon().await;
                    }
                    screen.close().await;
                    return Ok(Ended::Stopped);
                }
                status = screen.child.wait() => {
                    status?;
                    break;
                }
                accepted = listener.accept(), if !chosen => {
                    if let Some(old) = login.take() {
                        old.abandon().await;
                    }
                    let stream = accepted?.0.into_std()?;
                    stream.set_nonblocking(false)?;
                    let stream = OwnedFd::from(stream);
                    login = Some(Worker::start(Role::Login, &self.file, stream.into())?);
                }
                ready = heard(login.as_mut()), if !chosen => {
                    if ready {
                        chosen = true;
                        end = Some(Instant::now() + FAREWELL);
                    } else if let Some(old) = login.take() {
                        old.abandon().await;
                    }
                }
                () = passed(end) => {
                    eprintln!("zestlogin: the login screen does not end and is closed");
                    end = None;
                    screen.hang_up().await;
                }
            }
        }
        match login {
            Some(login) if chosen => Ok(Ended::Chosen(Box::new(login))),
            Some(login) => {
                login.abandon().await;
                Ok(Ended::Failed)
            }
            None => Ok(Ended::Failed),
        }
    }

    async fn hold(&mut self, mut session: Worker) -> bool {
        if let Err(error) = session.link.write_u8(GO).await {
            eprintln!("zestlogin: the session does not start: {error}");
        }
        tokio::select! {
            _ = session.child.wait() => true,
            _ = self.stop.recv() => {
                session.close().await;
                false
            }
        }
    }
}
