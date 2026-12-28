mod apply;
mod bus;
mod connected;
mod describe;
mod facts;
mod keyboards;
#[cfg(test)]
mod sample;

use nix::unistd::{Uid, User};
use std::path::Path;
use std::process::ExitCode;
use tokio::runtime::Builder;

fn run() -> Result<(), String> {
    if std::env::args_os().len() > 1 {
        return Err("this program has no options. D-Bus starts it as org.zest.Login".into());
    }
    let user = User::from_uid(Uid::current())
        .map_err(|error| error.to_string())?
        .ok_or("this user has no name")?;
    let runtime = Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|error| error.to_string())?;
    let folder = Path::new(zestlogin::shell::USERS).join(user.name);
    runtime.block_on(bus::serve(folder))
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("zestlogin-settings: {error}");
            ExitCode::FAILURE
        }
    }
}
