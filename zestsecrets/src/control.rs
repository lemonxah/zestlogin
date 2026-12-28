use crate::bus::Shared;
use crate::seal::{Key, Lock};
use crate::vault::{Attributes, Failure, Item, LOGIN, Vault, now};
use serde::{Deserialize, Serialize};
use std::io::{self, Read, Write};
use std::net::Shutdown;
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use zeroize::Zeroizing;

const LONGEST: u64 = 1 << 24;
const PATIENCE: Duration = Duration::from_secs(20);

#[derive(Serialize, Deserialize)]
pub enum Request {
    Status,
    Create {
        lock: Lock,
        key: Key,
    },
    Open(Key),
    Lock,
    ChangeKey {
        old: Key,
        lock: Lock,
        key: Key,
    },
    List,
    Get(Attributes),
    Set {
        label: String,
        attributes: Attributes,
        secret: Zeroizing<Vec<u8>>,
    },
    Remove(Attributes),
}

#[derive(Serialize, Deserialize, Debug, PartialEq, Eq)]
pub enum Reply {
    Done,
    Status {
        door: Option<Lock>,
        locked: bool,
        provider: bool,
    },
    Items(Vec<(String, Attributes)>),
    Secret(Zeroizing<Vec<u8>>),
    Failed(String),
}

pub fn socket() -> Option<PathBuf> {
    let folder = PathBuf::from(std::env::var_os("XDG_RUNTIME_DIR")?);
    Some(folder.join("zestsecrets/socket"))
}

pub fn file() -> Option<PathBuf> {
    let data = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|folder| folder.is_absolute())
        .or_else(|| Some(PathBuf::from(std::env::var_os("HOME")?).join(".local/share")))?;
    Some(data.join("zestsecrets/secrets"))
}

pub struct Client {
    socket: PathBuf,
    patience: Duration,
}

impl Client {
    pub fn new(socket: PathBuf, patience: Duration) -> Self {
        Self { socket, patience }
    }

    pub fn is_served(&self) -> bool {
        UnixStream::connect(&self.socket).is_ok()
    }

    pub fn ask(&self, request: &Request) -> io::Result<Reply> {
        let mut stream = UnixStream::connect(&self.socket)?;
        stream.set_write_timeout(Some(self.patience))?;
        stream.set_read_timeout(Some(self.patience))?;
        stream.write_all(&Zeroizing::new(serde_json::to_vec(request)?))?;
        stream.shutdown(Shutdown::Write)?;
        let mut answer = Zeroizing::new(Vec::new());
        stream.read_to_end(&mut answer)?;
        Ok(serde_json::from_slice(&answer)?)
    }

    fn door(&self) -> io::Result<Option<Lock>> {
        match self.ask(&Request::Status)? {
            Reply::Status { door, .. } => Ok(door),
            _ => Err(io::Error::other("the answer is not a status")),
        }
    }

    pub fn unlock(&self, password: &[u8]) -> io::Result<Reply> {
        let request = match self.door()? {
            Some(door) => match door.open(password) {
                Ok(key) => Request::Open(key),
                Err(_) => return Ok(Reply::Failed(Failure::WrongPassword.to_string())),
            },
            None => {
                let (lock, key) = Lock::new(password)?;
                Request::Create { lock, key }
            }
        };
        self.ask(&request)
    }

    pub fn change_password(&self, old: &[u8], new: &[u8]) -> io::Result<Reply> {
        let Some(door) = self.door()? else {
            return Ok(Reply::Failed(Failure::Missing.to_string()));
        };
        let Ok(old) = door.open(old) else {
            return Ok(Reply::Failed(Failure::WrongPassword.to_string()));
        };
        let (lock, key) = Lock::new(new)?;
        self.ask(&Request::ChangeKey { old, lock, key })
    }
}

pub async fn serve(mut stream: tokio::net::UnixStream, shared: &Shared) -> io::Result<()> {
    let mut text = Zeroizing::new(Vec::new());
    let mut limited = (&mut stream).take(LONGEST);
    tokio::time::timeout(PATIENCE, limited.read_to_end(&mut text)).await??;
    if text.is_empty() {
        return Ok(());
    }
    let reply = match serde_json::from_slice(&text) {
        Ok(request) => {
            let before = shared.shape();
            let reply = {
                let mut state = shared.state();
                let provider = state.provider;
                answer(&mut state.vault, request, provider)
            };
            shared.announce(before).await;
            reply
        }
        Err(error) => Reply::Failed(error.to_string()),
    };
    let answer = Zeroizing::new(serde_json::to_vec(&reply)?);
    stream.write_all(&answer).await
}

fn answer(vault: &mut Vault, request: Request, provider: bool) -> Reply {
    match handle(vault, request, provider) {
        Ok(reply) => reply,
        Err(error) => Reply::Failed(error.to_string()),
    }
}

fn only(vault: &Vault, attributes: &Attributes) -> Result<(String, u64), Failure> {
    vault.contents()?;
    let mut found = vault.search(attributes);
    match found.len() {
        0 => Err(Failure::Missing),
        1 => Ok(found.remove(0)),
        many => Err(Failure::Io(io::Error::other(format!(
            "{many} entries match, add attributes"
        )))),
    }
}

fn handle(vault: &mut Vault, request: Request, provider: bool) -> Result<Reply, Failure> {
    match request {
        Request::Status => {
            return Ok(Reply::Status {
                door: vault.door().cloned(),
                locked: vault.is_locked(),
                provider,
            });
        }
        Request::Create { lock, key } => vault.create(lock, key)?,
        Request::Open(key) => vault.open(&key)?,
        Request::Lock => vault.lock(),
        Request::ChangeKey { old, lock, key } => vault.change_key(&old, lock, key)?,
        Request::List => {
            let collections = vault.contents()?.collections.values();
            let items = collections.flat_map(|collection| collection.items.values());
            return Ok(Reply::Items(
                items
                    .map(|item| (item.label.clone(), item.attributes.clone()))
                    .collect(),
            ));
        }
        Request::Get(attributes) => {
            let (collection, id) = only(vault, &attributes)?;
            return Ok(Reply::Secret(vault.item(&collection, id)?.secret.clone()));
        }
        Request::Set {
            label,
            attributes,
            secret,
        } => {
            let time = now();
            let item = Item {
                label,
                attributes,
                secret,
                content_type: "text/plain".into(),
                created: time,
                modified: time,
            };
            let target = vault.outline().aliases.get(crate::vault::DEFAULT);
            let target = target.cloned().unwrap_or_else(|| LOGIN.into());
            vault.put(&target, item, true)?;
        }
        Request::Remove(attributes) => {
            let (collection, id) = only(vault, &attributes)?;
            vault.remove_item(&collection, id)?;
        }
    }
    Ok(Reply::Done)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::net::UnixListener;
    use std::sync::mpsc::{Receiver, channel};

    fn attributes(pairs: &[(&str, &str)]) -> Attributes {
        pairs
            .iter()
            .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
            .collect()
    }

    #[test]
    fn requests_are_answered() {
        let folder = tempfile::tempdir().unwrap();
        let mut vault = Vault::load(&folder.path().join("secrets")).unwrap();
        let mut ask = |request| answer(&mut vault, request, true);
        let set = |user: &str| Request::Set {
            label: "Mail".into(),
            attributes: attributes(&[("site", "mail"), ("user", user)]),
            secret: Zeroizing::new(user.into()),
        };
        assert_eq!(
            ask(Request::Status),
            Reply::Status {
                door: None,
                locked: true,
                provider: true
            }
        );
        assert!(matches!(ask(set("sam")), Reply::Failed(_)));
        let (lock, key) = Lock::new(b"orange").unwrap();
        assert_eq!(ask(Request::Create { lock, key }), Reply::Done);
        assert_eq!(ask(set("sam")), Reply::Done);
        assert_eq!(ask(set("alex")), Reply::Done);
        let one = attributes(&[("user", "sam")]);
        let both = attributes(&[("site", "mail")]);
        assert_eq!(
            ask(Request::Get(one.clone())),
            Reply::Secret(Zeroizing::new(b"sam".to_vec()))
        );
        assert!(matches!(ask(Request::Get(both.clone())), Reply::Failed(_)));
        assert!(matches!(ask(Request::Remove(both)), Reply::Failed(_)));
        assert_eq!(ask(Request::Remove(one.clone())), Reply::Done);
        assert!(matches!(ask(Request::Get(one)), Reply::Failed(_)));
        assert!(matches!(ask(Request::List), Reply::Items(items) if items.len() == 1));
        assert_eq!(ask(Request::Lock), Reply::Done);
        assert!(matches!(ask(Request::List), Reply::Failed(_)));
    }

    fn listen(folder: &tempfile::TempDir, reply: Reply) -> (Client, Receiver<Vec<u8>>) {
        let socket = folder.path().join("socket");
        let listener = UnixListener::bind(&socket).unwrap();
        let (sender, heard) = channel();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let mut stream = stream.unwrap();
                let mut words = Vec::new();
                stream.read_to_end(&mut words).unwrap();
                sender.send(words).unwrap();
                stream
                    .write_all(&serde_json::to_vec(&reply).unwrap())
                    .unwrap();
            }
        });
        (Client::new(socket, PATIENCE), heard)
    }

    #[test]
    fn a_false_service_does_not_learn_the_password() {
        let (real, _) = Lock::new(b"orange").unwrap();
        let weak = Lock {
            memory: 8,
            ..real.clone()
        };
        for door in [None, Some(real), Some(weak)] {
            let folder = tempfile::tempdir().unwrap();
            let status = Reply::Status {
                door,
                locked: true,
                provider: true,
            };
            let (client, heard) = listen(&folder, status);
            let _ = client.unlock(b"orange");
            let _ = client.change_password(b"orange", b"pear");
            let words: Vec<u8> = heard.try_iter().flatten().collect();
            assert!(!words.is_empty());
            let numbers = |word: &[u8]| {
                let word = serde_json::to_string(word).unwrap();
                word.trim_matches(['[', ']']).to_owned()
            };
            let text = String::from_utf8(words).unwrap();
            for word in ["orange", "pear"] {
                assert!(!text.contains(word) && !text.contains(&numbers(word.as_bytes())));
            }
        }
    }
}
