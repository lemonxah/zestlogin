use crate::bus::{NAME, Shared};
use crate::config::Config;
use crate::portal::{self, Portal};
use crate::settings::{self, Settings};
use crate::vault::Vault;
use crate::{control, watch};
use futures_util::StreamExt;
use rustix::stdio::stdin;
use std::io;
use std::os::fd::AsFd;
use std::os::unix::net;
use tokio::net::UnixStream;
use tokio::signal::unix::{SignalKind, signal};
use tokio::sync::mpsc;
use zbus::Connection;
use zbus::fdo::{DBusProxy, RequestNameFlags, RequestNameReply};
use zbus::names::{BusName, WellKnownName};

const STACK: usize = 64 * 1024;
const WAITING: usize = 8;

fn text(error: impl ToString) -> String {
    error.to_string()
}

fn visitors() -> io::Result<mpsc::Receiver<io::Result<net::UnixStream>>> {
    let listener = net::UnixListener::from(stdin().as_fd().try_clone_to_owned()?);
    listener.local_addr()?;
    listener.set_nonblocking(false)?;
    let (sender, visitors) = mpsc::channel(WAITING);
    std::thread::Builder::new()
        .stack_size(STACK)
        .spawn(move || {
            for visitor in listener.incoming() {
                let is_last = visitor.is_err();
                if sender.blocking_send(visitor).is_err() || is_last {
                    return;
                }
            }
        })?;
    Ok(visitors)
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
    let mut reload = signal(SignalKind::hangup()).map_err(text)?;
    let mut visitors = visitors().map_err(|error| {
        format!("the input is not a socket: {error}. This command is started by zestsecrets.socket")
    })?;
    let file = control::file().ok_or("HOME is not set")?;
    let config = control::config().ok_or("HOME is not set")?;
    let shared = Shared::new(Vault::load(&file));
    shared.configure(Config::load(&config));
    tokio::spawn(watch::run(shared.clone()));
    let bus = Connection::session().await.map_err(text)?;
    shared.publish(&bus).await.map_err(text)?;
    let server = bus.object_server();
    let settings = Settings::new(shared.clone());
    server.at(settings::PATH, settings).await.map_err(text)?;
    let portal = Portal(shared.clone());
    server.at(portal::PATH, portal).await.map_err(text)?;
    let proxy = DBusProxy::new(&bus).await.map_err(text)?;
    let mut owners = proxy.receive_name_owner_changed().await.map_err(text)?;
    let name = WellKnownName::try_from(NAME).map_err(text)?;
    let reply = proxy
        .request_name(name, RequestNameFlags::empty())
        .await
        .map_err(text)?;
    for name in [portal::NAME, settings::NAME] {
        let name = WellKnownName::try_from(name).map_err(text)?;
        let flags = RequestNameFlags::DO_NOT_QUEUE;
        if let Err(error) = proxy.request_name(name.clone(), flags).await {
            eprintln!("zestsecrets: {name} is not provided: {error}");
        }
    }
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
            _ = reload.recv() => shared.configure(Config::load(&config)),
            () = bus.closed() => return Err("the session bus has ended".into()),
            Some(visitor) = visitors.recv() => {
                let visitor = visitor.map_err(text)?;
                visitor.set_nonblocking(true).map_err(text)?;
                let stream = UnixStream::from_std(visitor).map_err(text)?;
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
