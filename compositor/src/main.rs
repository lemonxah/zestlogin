mod graphics;
mod greeter;
mod input;
mod layout;
mod protocols;
mod rest;
mod state;

use rustix::process::{DumpableBehavior, set_dumpable_behavior};
use smithay::reexports::calloop::EventLoop;
use smithay::reexports::wayland_server::Display;
use state::State;
use std::ffi::OsString;
use std::path::PathBuf;
use std::process::ExitCode;
use tracing_subscriber::filter::LevelFilter;
use zestlogin::config::{self, Config};
use zestlogin::service::CONFIG;

const USAGE: &str = "usage: zestlogin-compositor PROGRAM [ARGUMENTS]

Shows the windows of one program on all monitors. zestlogin serve starts it.";

fn main() -> ExitCode {
    let command: Vec<OsString> = std::env::args_os().skip(1).collect();
    if command
        .first()
        .is_none_or(|word| word.as_encoded_bytes().starts_with(b"-"))
    {
        eprintln!("{USAGE}");
        return ExitCode::from(2);
    }
    tracing_subscriber::fmt()
        .with_max_level(LevelFilter::WARN)
        .with_writer(std::io::stderr)
        .with_ansi(false)
        .without_time()
        .init();
    match run(command) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("zestlogin: {error}");
            ExitCode::FAILURE
        }
    }
}

pub fn text(error: impl ToString) -> String {
    error.to_string()
}

fn run(command: Vec<OsString>) -> Result<(), String> {
    set_dumpable_behavior(DumpableBehavior::NotDumpable).map_err(text)?;
    let file = std::env::var_os(CONFIG).map_or_else(|| config::FILE.into(), PathBuf::from);
    let mut events: EventLoop<'static, State> = EventLoop::try_new().map_err(text)?;
    let display: Display<State> = Display::new().map_err(text)?;
    let mut state = State::new(&events, display, Config::load(&file), command)?;
    loop {
        state.refresh();
        state.display.flush_clients().map_err(text)?;
        if let Some(ended) = state.ended.take() {
            return state.greeter.end(ended);
        }
        events.dispatch(None, &mut state).map_err(text)?;
    }
}
