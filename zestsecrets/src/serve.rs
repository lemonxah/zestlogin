use crate::bus::{NAME, Shared};
use crate::control;
use crate::vault::Vault;
use futures_util::StreamExt;
use rustix::stdio::stdin;
use std::io;
use std::os::fd::AsFd;
use tokio::net::UnixListener;
use tokio::signal::unix::{SignalKind, signal};
use zbus::Connection;
use zbus::fdo::{DBusProxy, RequestNameFlags, RequestNameReply};
use zbus::names::{BusName, WellKnownName};

fn text(error: impl ToString) -> String {
    error.to_string()
}

fn listener() -> io::Result<UnixListener> {
    let input = stdin().as_fd().try_clone_to_owned()?;
    let listener = std::os::unix::net::UnixListener::from(input);
    listener.set_nonblocking(true)?;
    listener.local_addr()?;
    UnixListener::from_std(listener)
}

pub fn run() -> Result<(), String> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(text)?;
    runtime.block_on(serve())
}

async fn serve() -> Result<(), String> {
    let mut stop = signal(SignalKind::terminate()).map_err(text)?;
    let listener = listener().map_err(|error| {
        format!("the input is not a socket: {error}. This command is started by zestsecrets.socket")
    })?;
    let file = control::file().ok_or("HOME is not set")?;
    let vault = Vault::load(&file).map_err(|error| format!("{}: {error}", file.display()))?;
    let shared = Shared::new(vault);
    let bus = Connection::session().await.map_err(text)?;
    shared.publish(&bus).await.map_err(text)?;
    let proxy = DBusProxy::new(&bus).await.map_err(text)?;
    let mut owners = proxy.receive_name_owner_changed().await.map_err(text)?;
    let name = WellKnownName::try_from(NAME).map_err(text)?;
    let reply = proxy
        .request_name(name, RequestNameFlags::empty())
        .await
        .map_err(text)?;
    let is_provider = reply == RequestNameReply::PrimaryOwner;
    shared.state().provider = is_provider;
    if !is_provider {
        eprintln!(
            "zestsecrets: another keyring provides {NAME}. zestsecrets takes over when it ends"
        );
    }
    let us = bus.unique_name().map(ToString::to_string);
    loop {
        tokio::select! {
            _ = stop.recv() => return Ok(()),
            () = bus.closed() => return Err("the session bus has ended".into()),
            accepted = listener.accept() => {
                let (stream, _) = accepted.map_err(text)?;
                let shared = shared.clone();
                tokio::spawn(async move {
                    if let Err(error) = control::serve(stream, &shared).await {
                        eprintln!("zestsecrets: a request is not answered: {error}");
                    }
                });
            }
            Some(change) = owners.next() => {
                let Ok(change) = change.args() else {
                    continue;
                };
                let owner = change.new_owner.as_ref().map(ToString::to_string);
                match &change.name {
                    BusName::Unique(name) if owner.is_none() => shared.forget(name.as_str()),
                    BusName::WellKnown(name) if *name == NAME => {
                        shared.state().provider = owner == us;
                    }
                    _ => {}
                }
            }
        }
    }
}
