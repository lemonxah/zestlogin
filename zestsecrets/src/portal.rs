use crate::bus::Shared;
use std::collections::HashMap;
use std::fs::File;
use std::io::{self, Write};
use std::sync::Arc;
use tokio::sync::Notify;
use zbus::{ObjectServer, OwnedFd, OwnedObjectPath, OwnedVariant, fdo, interface};
use zeroize::Zeroizing;

pub const NAME: &str = "org.freedesktop.impl.portal.desktop.zestsecrets";
pub const PATH: &str = "/org/freedesktop/portal/desktop";

const DONE: u32 = 0;
const CANCELLED: u32 = 1;
const FAILED: u32 = 2;

pub struct Portal(pub Shared);

struct Request(Arc<Notify>);

#[interface(name = "org.freedesktop.impl.portal.Request")]
impl Request {
    fn close(&self) {
        self.0.notify_one();
    }
}

async fn hand_over(secret: Zeroizing<Vec<u8>>, target: OwnedFd) -> io::Result<()> {
    let write = move || File::from(std::os::fd::OwnedFd::from(target)).write_all(&secret);
    tokio::task::spawn_blocking(write)
        .await
        .map_err(io::Error::other)?
}

impl Portal {
    async fn answer(&self, program: &str, target: OwnedFd) -> u32 {
        match self.0.unlock().await {
            Ok(true) => {}
            Ok(false) => return CANCELLED,
            Err(error) => {
                eprintln!("zestsecrets: the password cannot be asked for: {error}");
                return FAILED;
            }
        }
        let found = self
            .0
            .change(|state| Ok(state.vault.secret_of_program(program)?))
            .await
            .map_err(|error| error.to_string());
        let done = match found {
            Ok(secret) => hand_over(secret, target)
                .await
                .map_err(|error| error.to_string()),
            Err(error) => Err(error),
        };
        match done {
            Ok(()) => DONE,
            Err(error) => {
                eprintln!("zestsecrets: {program} gets no secret: {error}");
                FAILED
            }
        }
    }
}

#[interface(name = "org.freedesktop.impl.portal.Secret")]
impl Portal {
    #[zbus(out_args("response", "results"))]
    async fn retrieve_secret(
        &self,
        handle: OwnedObjectPath,
        app_id: String,
        fd: OwnedFd,
        _options: HashMap<String, OwnedVariant>,
        #[zbus(object_server)] server: &ObjectServer,
    ) -> fdo::Result<(u32, HashMap<String, OwnedVariant>)> {
        let closed = Arc::new(Notify::new());
        server.at(&handle, Request(closed.clone())).await?;
        let response = tokio::select! {
            response = self.answer(&app_id, fd) => response,
            () = closed.notified() => CANCELLED,
        };
        server.remove::<Request, _>(&handle).await?;
        Ok((response, HashMap::new()))
    }

    #[zbus(property, name = "version")]
    fn version(&self) -> u32 {
        1
    }
}
