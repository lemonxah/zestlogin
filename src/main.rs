use iced::futures::channel::mpsc::unbounded;
use rustix::process::{DumpableBehavior, set_dumpable_behavior};
use std::alloc::System;
use std::io::{BufReader, Write};
use std::os::fd::AsFd;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Duration;
use zeroizing_alloc::ZeroAlloc;
use zestlogin::cli::{self, Command};
use zestlogin::config::{self, Config};
use zestlogin::shell::{self, Setup};
use zestlogin::stand_in::{StandIn, Step};
use zestlogin::{configure, lock, look, screens, service, text, worker};

#[global_allocator]
static MEMORY: ZeroAlloc<System> = ZeroAlloc(System);

fn main() -> ExitCode {
    let command = match cli::parse(std::env::args().skip(1)) {
        Ok(command) => command,
        Err(error) => {
            eprintln!("zestlogin: {error}\nRun zestlogin --help for the commands.");
            return ExitCode::from(2);
        }
    };
    let result = match command {
        Command::Print(text) => write!(std::io::stdout(), "{text}").map_err(|e| e.to_string()),
        Command::Serve { config } => service::serve(&config_file(config)),
        Command::Worker { role, config } => worker::run(role, &config_file(config)),
        Command::Child => worker::child(),
        Command::Greet { config } => greet(&config_file(config)),
        Command::Text => socket().and_then(|socket| text::run(&socket)),
        Command::Demo { config } => demo(&config_file(config)),
        Command::Lock { config } => lock::run(&config_file(config)),
        Command::Look(what) => own_folder().and_then(|folder| look::publish(&what, &folder)),
        Command::ClearLook => own_folder().and_then(|folder| look::forget(&folder)),
        Command::Configure => configure::run(std::io::stdin()),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("zestlogin: {error}");
            ExitCode::FAILURE
        }
    }
}

fn config_file(given: Option<PathBuf>) -> PathBuf {
    given
        .or_else(|| std::env::var_os(service::CONFIG).map(PathBuf::from))
        .unwrap_or_else(|| config::FILE.into())
}

fn own_folder() -> Result<PathBuf, String> {
    let name = std::env::var("USER").map_err(|_| "USER is not set")?;
    if name.is_empty() || name.contains('/') || name.starts_with('.') {
        return Err("USER is not a user name".into());
    }
    Ok(Path::new(shell::USERS).join(name))
}

fn socket() -> Result<PathBuf, String> {
    set_dumpable_behavior(DumpableBehavior::NotDumpable).map_err(|error| error.to_string())?;
    std::env::var_os(service::SOCKET)
        .map(PathBuf::from)
        .ok_or_else(|| {
            let name = service::SOCKET;
            format!("{name} is not set. zestlogin serve starts this command. To try the login screen, use: zestlogin demo")
        })
}

fn greet(file: &Path) -> Result<(), String> {
    let socket = socket()?;
    let link = std::io::stdin().as_fd().try_clone_to_owned();
    let link = UnixStream::from(link.map_err(|error| error.to_string())?);
    let arranged = link.try_clone().map_err(|error| error.to_string())?;
    let mut lists = BufReader::new(link);
    let monitors = screens::next(&mut lists).ok_or("there is no list of monitors")?;
    let (tell, changes) = unbounded();
    std::thread::spawn(move || {
        while let Some(monitors) = screens::next(&mut lists) {
            if tell.unbounded_send(monitors).is_err() {
                return;
            }
        }
    });
    shell::run(Setup {
        config: Config::load(file),
        connect: Box::new(move || UnixStream::connect(&socket)),
        monitors,
        changes: Some(changes),
        arranged: Some(arranged),
        state: Some(shell::state_file(Path::new(shell::STATE))),
        owner: None,
        demo: false,
    })
    .map_err(|error| error.to_string())
}

fn demo(file: &Path) -> Result<(), String> {
    let mut stand_in = StandIn::with([Step::Secret("Password: ", "demo")]);
    stand_in.delay = Duration::from_millis(900);
    shell::run(Setup {
        config: Config::load(file),
        connect: Box::new(move || stand_in.connect()),
        monitors: Vec::new(),
        changes: None,
        arranged: None,
        state: None,
        owner: None,
        demo: true,
    })
    .map_err(|error| error.to_string())
}
