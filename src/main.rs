use iced::futures::channel::mpsc::unbounded;
use rustix::process::{DumpableBehavior, set_dumpable_behavior};
use std::alloc::System;
use std::io::{BufReader, Write};
use std::os::fd::AsFd;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;
use std::time::Duration;
use zeroizing_alloc::ZeroAlloc;
use zestlogin::cli::{self, Command};
use zestlogin::config::{self, Config};
use zestlogin::design::Design;
use zestlogin::ended::Ended;
use zestlogin::own::Own;
use zestlogin::screens::Told;
use zestlogin::service::Orders;
use zestlogin::shell::{self, Setup};
use zestlogin::stand_in::{StandIn, Step};
use zestlogin::{configure, control, lock, look, screens, service, studio, text, worker, x11};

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
        Command::Serve {
            config,
            place,
            is_guest,
        } => service::serve(Orders {
            file: config_file(config),
            place,
            is_guest,
        }),
        Command::Worker {
            role,
            config,
            place,
        } => worker::run(role, &place, &config_file(config)),
        Command::X11(words) => x11::run(&words),
        Command::Switch => control::switch(),
        Command::Child => worker::child(),
        Command::Greet { config } => greet(&config_file(config)),
        Command::Text => socket().and_then(|socket| text::run(&socket)),
        Command::Demo { config, layout } => demo(&config_file(config), layout),
        Command::Layout(design) => layout(design),
        Command::Design { config } => {
            own_folder().and_then(|folder| studio::run(Config::load(&config_file(config)), folder))
        }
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

fn layout(design: Option<Design>) -> Result<(), String> {
    let text = match design {
        Some(design) => Own::from_design(design).text()?,
        None => look::kept(&own_folder()?)
            .ok_or("there is no layout of your own yet")?
            .text()?,
    };
    write!(std::io::stdout(), "{text}").map_err(|error| error.to_string())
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
    let back = link.try_clone().map_err(|error| error.to_string())?;
    let mut lists = BufReader::new(link);
    let Some(Told::Monitors(monitors)) = screens::next(&mut lists) else {
        return Err("there is no list of monitors".into());
    };
    let (tell, changes) = unbounded();
    std::thread::spawn(move || {
        while let Some(told) = screens::next(&mut lists) {
            if tell.unbounded_send(told).is_err() {
                return;
            }
        }
    });
    shell::run(Setup {
        config: Config::load(file),
        connect: Arc::new(move || UnixStream::connect(&socket)),
        monitors,
        changes: Some(changes),
        link: Some(back),
        state: Some(shell::state_file(Path::new(shell::STATE))),
        owner: None,
        switch: None,
        ended: Ended::of_the_environment(),
        is_guest: std::env::var_os(service::GUEST).is_some(),
        demo: false,
        layout: None,
    })
    .map_err(|error| error.to_string())
}

fn demo(file: &Path, layout: Option<PathBuf>) -> Result<(), String> {
    let mut stand_in = StandIn::with([Step::Secret("Password: ", "demo")]);
    stand_in.delay = Duration::from_millis(900);
    shell::run(Setup {
        config: Config::load(file),
        connect: Arc::new(move || stand_in.connect()),
        monitors: Vec::new(),
        changes: None,
        link: None,
        state: None,
        owner: None,
        switch: None,
        ended: None,
        is_guest: false,
        demo: true,
        layout,
    })
    .map_err(|error| error.to_string())
}
