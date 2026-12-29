use crate::config::Config;
use crate::ended::{self, ENDED, Report};
use crate::memory::Memory;
use crate::place::Place;
use crate::protocol::{News, Request, receive, send};
use crate::service::{self, BACK, CONFIG, GO, GUEST, READY, SOCKET};
use crate::sessions::{self, Kind, Session};
use crate::{control, fingers, kwallet, shell, tty};
use nix::sys::signal::{Signal, kill};
use nix::unistd::{Gid, Pid, Uid, User, chdir, initgroups, setgid, setsid, setuid};
use pam_client2::{Context, ConversationHandler, ErrorCode, Flag};
use rustix::event::{PollFd, PollFlags, poll};
use rustix::mm::{MlockAllFlags, mlockall};
use rustix::process::{DumpableBehavior, ioctl_tiocsctty, set_dumpable_behavior};
use rustix::stdio::{dup2_stderr, dup2_stdin, dup2_stdout, stderr, stdin, stdout};
use serde::{Deserialize, Serialize};
use std::cell::Cell;
use std::ffi::{CStr, CString};
use std::fs::File;
use std::io::{self, Read, Write};
use std::os::fd::AsFd;
use std::os::unix::net::UnixStream;
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use tokio::io::AsyncReadExt;
use tokio::runtime::{Builder, Runtime};
use tokio::signal::unix::{Signal as Signals, SignalKind, signal};

const PERSON: &str = "zestlogin";
const WITH_KWALLET: &str = "zestlogin-kwallet";
const SCREEN: &str = "zestlogin-greeter";
const AUTOMATIC: &str = "zestlogin-autologin";
pub(crate) const LOCK: &str = "zestlogin-lock";
const JOURNAL: &str = "/run/systemd/journal/stdout";
const PROGRAMS: &str = "/usr/local/sbin:/usr/local/bin:/usr/bin";
const PATIENCE: Duration = Duration::from_secs(5);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    Graphical,
    Text,
    Login,
    Unlock,
    Automatic,
}

impl Role {
    pub const ALL: [Self; 5] = [
        Self::Graphical,
        Self::Text,
        Self::Login,
        Self::Unlock,
        Self::Automatic,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Graphical => "graphical",
            Self::Text => "text",
            Self::Login => "login",
            Self::Unlock => "unlock",
            Self::Automatic => "automatic",
        }
    }
}

#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
enum Output {
    Terminal,
    Service,
    Journal,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
struct Program {
    user: u32,
    group: u32,
    home: PathBuf,
    environment: Vec<(String, String)>,
    path: PathBuf,
    name: String,
    arguments: Vec<String>,
    terminal: Option<String>,
    output: Output,
}

struct Plan {
    path: PathBuf,
    name: String,
    arguments: Vec<String>,
    environment: Vec<String>,
    output: Output,
    end: Signal,
    title: String,
    is_desktop: bool,
}

struct Relay {
    stream: UnixStream,
    told: Cell<bool>,
}

impl Relay {
    fn tell(&self, error: bool, text: &CStr) {
        self.told.set(self.told.get() || error);
        let text = text.to_string_lossy().into_owned();
        let _ = send(&mut &self.stream, &News::Note { error, text });
    }

    fn ask(&self, secret: bool, prompt: &CStr) -> Result<CString, ErrorCode> {
        let prompt = prompt.to_string_lossy().into_owned();
        let asked = send(&mut &self.stream, &News::Ask { secret, prompt });
        match asked.and_then(|()| receive(&mut &self.stream)) {
            Ok(Request::Answer { text }) => {
                CString::new(text.as_bytes()).map_err(|_| ErrorCode::CONV_ERR)
            }
            Err(_) => std::process::exit(0),
            _ => Err(ErrorCode::CONV_ERR),
        }
    }
}

impl ConversationHandler for Relay {
    fn prompt_echo_on(&mut self, prompt: &CStr) -> Result<CString, ErrorCode> {
        self.ask(false, prompt)
    }

    fn prompt_echo_off(&mut self, prompt: &CStr) -> Result<CString, ErrorCode> {
        self.ask(true, prompt)
    }

    fn text_info(&mut self, text: &CStr) {
        self.tell(false, text);
    }

    fn error_msg(&mut self, text: &CStr) {
        self.tell(true, text);
    }
}

struct Silent;

impl ConversationHandler for Silent {
    fn prompt_echo_on(&mut self, _: &CStr) -> Result<CString, ErrorCode> {
        Err(ErrorCode::CONV_ERR)
    }

    fn prompt_echo_off(&mut self, _: &CStr) -> Result<CString, ErrorCode> {
        Err(ErrorCode::CONV_ERR)
    }

    fn text_info(&mut self, _: &CStr) {}

    fn error_msg(&mut self, text: &CStr) {
        eprintln!("zestlogin: {}", text.to_string_lossy());
    }
}

fn text(error: impl ToString) -> String {
    error.to_string()
}

pub fn run(role: Role, place: &Place, file: &Path) -> Result<(), String> {
    set_dumpable_behavior(DumpableBehavior::NotDumpable).map_err(text)?;
    if role == Role::Unlock {
        return unlock(stdin().try_clone_to_owned().map_err(text)?.into());
    }
    mlockall(MlockAllFlags::CURRENT | MlockAllFlags::FUTURE).map_err(text)?;
    let nothing = || File::options().read(true).write(true).open("/dev/null");
    let stream = stdin().try_clone_to_owned().map_err(text)?;
    let link = stdout().try_clone_to_owned().map_err(text)?;
    dup2_stdin(nothing().map_err(text)?).map_err(text)?;
    dup2_stdout(nothing().map_err(text)?).map_err(text)?;
    match role {
        Role::Login => login(stream.into(), link.into(), place, file),
        Role::Automatic => log_in_alone(link.into(), place, file),
        _ => screen(role, link.into(), place, file),
    }
}

fn account(name: &str) -> Result<User, String> {
    User::from_name(name)
        .map_err(text)?
        .ok_or_else(|| format!("the user {name} does not exist"))
}

fn screen(role: Role, link: UnixStream, place: &Place, file: &Path) -> Result<(), String> {
    let account = account(service::USER)?;
    let (path, name, arguments, kind) = if role == Role::Text {
        (
            "/proc/self/exe".into(),
            "zestlogin",
            vec!["text".to_owned()],
            "tty",
        )
    } else {
        let (compositor, login) = programs(&std::env::current_exe().map_err(text)?);
        let login = login.to_string_lossy().into_owned();
        let arguments = vec![login, "greet".to_owned()];
        (compositor, "zestlogin-compositor", arguments, "wayland")
    };
    let mut environment = vec![
        format!("XDG_SESSION_TYPE={kind}"),
        "XDG_SESSION_CLASS=greeter".to_owned(),
        format!("XDG_CACHE_HOME={}/cache", shell::STATE),
        format!("{SOCKET}={}", place.socket().display()),
        format!("{CONFIG}={}", file.display()),
    ];
    for name in [ENDED, GUEST] {
        environment.extend(std::env::var(name).map(|value| format!("{name}={value}")));
    }
    let plan = Plan {
        path,
        name: name.to_owned(),
        arguments,
        environment,
        output: Output::Service,
        end: Signal::SIGTERM,
        title: name.to_owned(),
        is_desktop: false,
    };
    let mut context = Context::new(SCREEN, Some(service::USER), Silent).map_err(text)?;
    context.set_tty(place.terminal().as_deref()).map_err(text)?;
    let report = hold(&mut context, &account, plan, place, link)?;
    if report.was_stopped || report.code == Some(0) {
        Ok(())
    } else {
        Err(format!("the login screen has ended{}", report.cause()))
    }
}

fn programs(own: &Path) -> (PathBuf, PathBuf) {
    let folder = own.parent().unwrap_or(Path::new("/usr/bin"));
    let prefix = folder.parent().unwrap_or(Path::new("/usr"));
    (
        prefix.join("lib/zestlogin/compositor"),
        folder.join("zestlogin"),
    )
}

fn leave_with(stream: &UnixStream) -> Result<Arc<AtomicBool>, String> {
    let stream = stream.try_clone().map_err(text)?;
    let waits = Arc::new(AtomicBool::new(true));
    let still_waits = Arc::clone(&waits);
    std::thread::spawn(move || {
        let mut wanted = [PollFd::new(&stream, PollFlags::RDHUP)];
        while poll(&mut wanted, None).is_err() {}
        if still_waits.load(Ordering::SeqCst) {
            std::process::exit(0);
        }
    });
    Ok(waits)
}

fn login(
    mut stream: UnixStream,
    link: UnixStream,
    place: &Place,
    file: &Path,
) -> Result<(), String> {
    let (user, by_finger) = match receive(&mut stream) {
        Ok(Request::Begin { user }) => (user, false),
        Ok(Request::Touch { user }) => (user, true),
        _ => return Ok(()),
    };
    if by_finger && !fingers::are_read() {
        return send(&mut stream, &News::Refused { reason: None }).map_err(text);
    }
    let waits = by_finger.then(|| leave_with(&stream)).transpose()?;
    let relay = Relay {
        stream: stream.try_clone().map_err(text)?,
        told: Cell::new(false),
    };
    let rules = if by_finger {
        fingers::RULES
    } else if account(&user).is_ok_and(|user| kwallet::is_used(&user)) {
        WITH_KWALLET
    } else {
        PERSON
    };
    let mut context = Context::new(rules, Some(&user), relay).map_err(text)?;
    context.set_tty(place.terminal().as_deref()).map_err(text)?;
    if let Err(error) = check(&mut context) {
        let name = account(&user).map_or_else(|_| "an unknown user".to_owned(), |user| user.name);
        let _ = send(&mut stream, &refusal(&context, &name, &error, by_finger));
        return Ok(());
    }
    if let Some(waits) = waits {
        waits.store(false, Ordering::SeqCst);
    }
    if send(&mut stream, &News::Accepted).is_err() {
        return Ok(());
    }
    let Ok(Request::Start { session }) = receive(&mut stream) else {
        return Ok(());
    };
    let account = context.user().map_err(text).and_then(|name| account(&name));
    if let Ok(account) = &account
        && let Some(id) = sessions::to_return_to(account.uid.as_raw(), place)
    {
        return go_back(&mut context, account, &id, stream, link);
    }
    let plan = account.and_then(|account| Ok((plan(session.as_deref(), &account, file)?, account)));
    let (plan, account) = match plan {
        Ok(found) => found,
        Err(error) => {
            let _ = send(&mut stream, &News::Broken(error.clone()));
            return Err(error);
        }
    };
    send(&mut stream, &News::Started).map_err(text)?;
    start_when_told(&mut context, &account, plan, place, link)
}

fn start_when_told<T: ConversationHandler>(
    context: &mut Context<T>,
    account: &User,
    plan: Plan,
    place: &Place,
    mut link: UnixStream,
) -> Result<(), String> {
    link.write_all(&[READY]).map_err(text)?;
    let mut answer = [0];
    if link.read_exact(&mut answer).is_err() || answer != [GO] {
        return Ok(());
    }
    let mut last = link.try_clone().map_err(text)?;
    let (session, is_desktop) = (plan.title.clone(), plan.is_desktop);
    let held = hold(context, account, plan, place, link);
    let report = held.clone().unwrap_or_else(|problem| Report {
        session,
        is_desktop,
        problem: Some(problem),
        ..Report::default()
    });
    last.set_nonblocking(false).map_err(text)?;
    let words = serde_json::to_vec(&report).map_err(text)?;
    let _ = last.write_all(&words);
    held.map(drop)
}

fn go_back(
    context: &mut Context<Relay>,
    account: &User,
    id: &str,
    mut stream: UnixStream,
    mut link: UnixStream,
) -> Result<(), String> {
    if let Err(error) = context.reinitialize_credentials(Flag::NONE) {
        eprintln!("zestlogin: the credentials of {}: {error}", account.name);
    }
    if let Err(error) = sessions::activate(id) {
        let _ = send(&mut stream, &News::Broken(error.clone()));
        return Err(error);
    }
    if let Err(error) = control::open(account.uid) {
        eprintln!("zestlogin: the lock screen of {}: {error}", account.name);
    }
    send(&mut stream, &News::Started).map_err(text)?;
    link.write_all(&[BACK]).map_err(text)
}

fn log_in_alone(link: UnixStream, place: &Place, file: &Path) -> Result<(), String> {
    let config = Config::load(file);
    let account = account(&config.autologin.user)?;
    if account.uid.is_root() {
        return Err("root is not logged in automatically".into());
    }
    let session = if config.autologin.session.is_empty() {
        let memory = Memory::load(&shell::state_file(Path::new(shell::STATE)));
        memory.sessions.get(&account.name).cloned()
    } else {
        Some(config.autologin.session.clone())
    };
    let known = known_sessions(&config);
    let session = known
        .iter()
        .find(|known| Some(&known.id) == session.as_ref())
        .or(known.first())
        .ok_or("there is no session to start")?;
    let plan = start(session, &account.shell);
    let mut context = Context::new(AUTOMATIC, Some(&account.name), Silent).map_err(text)?;
    context.set_tty(place.terminal().as_deref()).map_err(text)?;
    context.authenticate(Flag::NONE).map_err(text)?;
    context.acct_mgmt(Flag::NONE).map_err(text)?;
    start_when_told(&mut context, &account, plan, place, link)
}

fn refusal(
    context: &Context<Relay>,
    name: &str,
    error: &pam_client2::Error,
    by_finger: bool,
) -> News {
    if by_finger {
        let wrong = matches!(error.code(), ErrorCode::AUTH_ERR | ErrorCode::MAXTRIES);
        return News::Refused {
            reason: wrong.then(|| error.to_string()),
        };
    }
    eprintln!("zestlogin: {name} is refused: {error}");
    let wrong = matches!(
        error.code(),
        ErrorCode::AUTH_ERR | ErrorCode::USER_UNKNOWN | ErrorCode::MAXTRIES
    );
    let told = context.conversation().told.get();
    News::Refused {
        reason: (!wrong && !told).then(|| error.to_string()),
    }
}

fn unlock(mut stream: UnixStream) -> Result<(), String> {
    let (user, by_finger) = match receive(&mut stream) {
        Ok(Request::Begin { user }) => (user, false),
        Ok(Request::Touch { user }) => (user, true),
        _ => return Ok(()),
    };
    if by_finger && !fingers::are_read() {
        return send(&mut stream, &News::Refused { reason: None }).map_err(text);
    }
    let own = User::from_uid(Uid::current())
        .map_err(text)?
        .filter(|own| own.name == user)
        .ok_or("only the user of the session can unlock the screen")?;
    let waits = by_finger.then(|| leave_with(&stream)).transpose()?;
    let relay = Relay {
        stream: stream.try_clone().map_err(text)?,
        told: Cell::new(false),
    };
    let rules = if by_finger { fingers::RULES } else { LOCK };
    let mut context = Context::new(rules, Some(&own.name), relay).map_err(text)?;
    if let Err(error) = context.authenticate(Flag::NONE) {
        let _ = send(
            &mut stream,
            &refusal(&context, &own.name, &error, by_finger),
        );
        return Ok(());
    }
    if let Some(waits) = waits {
        waits.store(false, Ordering::SeqCst);
    }
    if let Err(error) = context.reinitialize_credentials(Flag::NONE) {
        eprintln!("zestlogin: the credentials are not renewed: {error}");
    }
    send(&mut stream, &News::Accepted).map_err(text)?;
    if let Ok(Request::Start { .. }) = receive(&mut stream) {
        send(&mut stream, &News::Started).map_err(text)?;
    }
    Ok(())
}

fn check(context: &mut Context<Relay>) -> pam_client2::Result<()> {
    context.authenticate(Flag::NONE)?;
    match context.acct_mgmt(Flag::NONE) {
        Err(error) if error.code() == ErrorCode::NEW_AUTHTOK_REQD => {
            context.chauthtok(Flag::CHANGE_EXPIRED_AUTHTOK)
        }
        done => done,
    }
}

fn known_sessions(config: &Config) -> Vec<Session> {
    let programs: Vec<PathBuf> = std::env::split_paths(PROGRAMS).collect();
    sessions::list(&sessions::Folders::of(config), &programs)
}

fn plan(session: Option<&str>, account: &User, file: &Path) -> Result<Plan, String> {
    let Some(id) = session else {
        let name = account
            .shell
            .file_name()
            .map_or_else(|| "sh".into(), |name| name.to_string_lossy());
        return Ok(Plan {
            path: account.shell.clone(),
            name: format!("-{name}"),
            arguments: Vec::new(),
            environment: console(vec!["XDG_SESSION_TYPE=tty".to_owned()]),
            output: Output::Terminal,
            end: Signal::SIGHUP,
            title: name.into_owned(),
            is_desktop: false,
        });
    };
    let session = known_sessions(&Config::load(file))
        .into_iter()
        .find(|session| session.id == id)
        .ok_or_else(|| format!("The session {id} does not exist"))?;
    Ok(start(&session, &account.shell))
}

fn start(session: &Session, shell: &Path) -> Plan {
    let line = session.line_for(shell);
    let on_console = session.kind == Kind::Console;
    let environment = session.environment();
    let line = ["-l".to_owned(), "-c".to_owned(), line];
    let (path, name, arguments) = if session.kind == Kind::X11 {
        let start = ["x11".to_owned(), "/bin/sh".to_owned()];
        let arguments = start.into_iter().chain(line).collect();
        ("/proc/self/exe", "zestlogin", arguments)
    } else {
        ("/bin/sh", "sh", line.to_vec())
    };
    Plan {
        path: path.into(),
        name: name.into(),
        arguments,
        environment: if on_console {
            console(environment)
        } else {
            environment
        },
        output: if on_console {
            Output::Terminal
        } else {
            Output::Journal
        },
        end: if on_console {
            Signal::SIGHUP
        } else {
            Signal::SIGTERM
        },
        title: session.name.clone(),
        is_desktop: !on_console,
    }
}

fn console(mut environment: Vec<String>) -> Vec<String> {
    environment.push("TERM=linux".to_owned());
    environment
}

fn hold<T: ConversationHandler>(
    context: &mut Context<T>,
    account: &User,
    plan: Plan,
    place: &Place,
    link: UnixStream,
) -> Result<Report, String> {
    let runtime = Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(text)?;
    let stop = {
        let _inside = runtime.enter();
        signal(SignalKind::terminate()).map_err(text)?
    };
    let terminal = place
        .console
        .map(|number| {
            tty::prepare(number, account.uid.as_raw())
                .map_err(|error| format!("{}: {error}", tty::path(number)))
        })
        .transpose()?;
    let name = CString::new(account.name.as_str()).map_err(text)?;
    initgroups(&name, account.gid).map_err(|error| format!("groups: {error}"))?;
    let usual = [
        format!("PATH={PROGRAMS}"),
        format!("USER={}", account.name),
        format!("LOGNAME={}", account.name),
        format!("HOME={}", account.dir.display()),
        format!("SHELL={}", account.shell.display()),
        "XDG_SESSION_CLASS=user".to_owned(),
    ];
    let console = place.terminal();
    let seat = place.environment();
    for pair in usual.iter().chain(&seat).chain(&plan.environment) {
        context.putenv(pair).map_err(text)?;
    }
    let session = context
        .open_session(Flag::NONE)
        .map_err(|error| format!("the session of {} does not open: {error}", account.name))?;
    let environment = session
        .envlist()
        .iter_tuples()
        .map(|(name, value)| {
            let read = |part: &std::ffi::OsStr| part.to_string_lossy().into_owned();
            (read(name), read(value))
        })
        .collect();
    let program = Program {
        user: account.uid.as_raw(),
        group: account.gid.as_raw(),
        home: account.dir.clone(),
        environment,
        path: plan.path,
        name: plan.name,
        arguments: plan.arguments,
        terminal: console,
        output: plan.output,
    };
    let status = watch(&runtime, &program, terminal, link, stop, plan.end);
    kwallet::end_waiting();
    if let Err(error) = session.close(Flag::NONE) {
        eprintln!("zestlogin: the session does not close: {error}");
    }
    let status = status.map_err(|error| format!("{}: {error}", program.path.display()))?;
    Ok(Report {
        session: plan.title,
        is_desktop: plan.is_desktop,
        was_stopped: status.is_none(),
        code: status.and_then(|status| status.code()),
        signal: status.and_then(|status| status.signal()),
        problem: None,
    })
}

fn watch(
    runtime: &Runtime,
    program: &Program,
    terminal: Option<File>,
    link: UnixStream,
    mut stop: Signals,
    end: Signal,
) -> io::Result<Option<ExitStatus>> {
    runtime.block_on(async {
        link.set_nonblocking(true)?;
        let mut link = tokio::net::UnixStream::from_std(link)?;
        let (theirs, mut ours) = io::pipe()?;
        let mut command = tokio::process::Command::new("/proc/self/exe");
        command.arg0("zestlogin").arg("child").env_clear();
        command.stdin(theirs);
        let (output, errors) = match terminal {
            Some(terminal) => (terminal.try_clone()?.into(), terminal.into()),
            None => (Stdio::null(), Stdio::inherit()),
        };
        command.stdout(output).stderr(match program.output {
            Output::Service => Stdio::inherit(),
            Output::Terminal | Output::Journal => errors,
        });
        let mut child = command.spawn()?;
        drop(command);
        ours.write_all(&serde_json::to_vec(program)?)?;
        drop(ours);
        tokio::select! {
            status = child.wait() => {
                let status = status?;
                eprintln!("zestlogin: {} has ended: {status}", program.name);
                return Ok(Some(status));
            }
            _ = link.read_u8() => {}
            _ = stop.recv() => {}
        }
        if let Some(id) = child.id() {
            let _ = kill(Pid::from_raw(id.cast_signed()), end);
        }
        if tokio::time::timeout(PATIENCE, child.wait()).await.is_err() {
            child.kill().await?;
        }
        Ok(None)
    })
}

fn journal() -> io::Result<UnixStream> {
    let mut stream = UnixStream::connect(JOURNAL)?;
    stream.write_all(format!("{}\n\n6\n0\n0\n0\n0\n", ended::JOURNAL).as_bytes())?;
    Ok(stream)
}

pub fn child() -> Result<(), String> {
    let mut words = Vec::new();
    io::stdin().read_to_end(&mut words).map_err(text)?;
    let program: Program = serde_json::from_slice(&words).map_err(text)?;
    setsid().map_err(|error| format!("setsid: {error}"))?;
    dup2_stdin(stdout()).map_err(text)?;
    if let Some(terminal) = &program.terminal {
        ioctl_tiocsctty(stdin()).map_err(|error| format!("{terminal}: {error}"))?;
    }
    if program.output == Output::Service {
        dup2_stdout(stderr().as_fd()).map_err(text)?;
    }
    setgid(Gid::from_raw(program.group)).map_err(|error| format!("setgid: {error}"))?;
    setuid(Uid::from_raw(program.user)).map_err(|error| format!("setuid: {error}"))?;
    if program.output == Output::Journal {
        match journal() {
            Ok(journal) => {
                dup2_stdout(&journal).map_err(text)?;
                dup2_stderr(&journal).map_err(text)?;
            }
            Err(error) => eprintln!("zestlogin: {JOURNAL}: {error}"),
        }
    }
    if let Err(error) = chdir(&program.home) {
        eprintln!("zestlogin: {}: {error}", program.home.display());
        chdir("/").map_err(text)?;
    }
    let error = Command::new(&program.path)
        .arg0(&program.name)
        .args(&program.arguments)
        .env_clear()
        .envs(program.environment)
        .exec();
    Err(format!("{}: {error}", program.path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session(kind: Kind) -> Session {
        Session {
            id: "one".into(),
            kind,
            name: "One".into(),
            command: vec!["one".into(), "it's".into()],
            desktops: Vec::new(),
        }
    }

    #[test]
    fn a_session_starts_in_the_login_shell() {
        let plan = start(&session(Kind::Wayland), "/usr/bin/zsh".as_ref());
        assert_eq!(plan.path, PathBuf::from("/bin/sh"));
        assert_eq!(plan.arguments[..2], ["-l", "-c"]);
        assert!(plan.arguments[2].starts_with("exec /usr/bin/zsh -l -c "));
        assert!(!plan.environment.contains(&"TERM=linux".to_owned()));
        assert_eq!(plan.end, Signal::SIGTERM);
    }

    #[test]
    fn a_console_session_has_a_terminal() {
        let plan = start(&session(Kind::Console), "/usr/bin/zsh".as_ref());
        assert_eq!(plan.environment, ["XDG_SESSION_TYPE=tty", "TERM=linux"]);
        assert_eq!(plan.end, Signal::SIGHUP);
    }

    #[test]
    fn the_compositor_is_found_after_an_update_too() {
        for own in ["/usr/bin/zestlogin", "/usr/bin/zestlogin (deleted)"] {
            let (compositor, login) = programs(own.as_ref());
            assert_eq!(compositor, PathBuf::from("/usr/lib/zestlogin/compositor"));
            assert_eq!(login, PathBuf::from("/usr/bin/zestlogin"));
        }
    }

    #[test]
    fn roles_are_named_once() {
        for role in Role::ALL {
            let same = Role::ALL.iter().filter(|other| other.name() == role.name());
            assert_eq!(same.count(), 1);
        }
    }
}
