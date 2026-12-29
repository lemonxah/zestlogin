use crate::bus::Shared;
use crate::seal::{Key, Lock, Prepared};
use crate::slot::{Kind, Slot};
use crate::vault::{Attributes, Collection, Door, Failure, Item, Merged, Vault, now};
use serde::{Deserialize, Serialize};
use std::io::{self, Read, Write};
use std::net::Shutdown;
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use zeroize::Zeroizing;

const LONGEST: u64 = 1 << 26;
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
        #[serde(default)]
        follows: Option<bool>,
    },
    List,
    Get(Attributes),
    Set {
        label: String,
        attributes: Attributes,
        secret: Zeroizing<Vec<u8>>,
    },
    Remove(Attributes),
    Follow(bool),
    Expect(Option<Prepared>),
    AddSlot {
        key: Key,
        kind: Kind,
        public: Vec<u8>,
    },
    RemoveSlot(Kind),
    Export,
    Import(Vec<Collection>),
    Copies,
    Restore(u64),
}

#[derive(Serialize, Deserialize, Debug, PartialEq, Eq)]
pub enum Reply {
    Done,
    Status {
        door: Option<Lock>,
        locked: bool,
        provider: bool,
        #[serde(default)]
        slots: Vec<Slot>,
        #[serde(default)]
        follows: bool,
        #[serde(default)]
        expects: bool,
        #[serde(default)]
        entries: usize,
        #[serde(default)]
        problem: Option<String>,
        #[serde(default)]
        damaged: Vec<PathBuf>,
    },
    Items(Vec<(String, Attributes)>),
    Secret(Zeroizing<Vec<u8>>),
    Collections(Vec<Collection>),
    Merged(Merged),
    Copies(Vec<(u64, Option<usize>)>),
    Failed(String),
}

fn wrong_password() -> Reply {
    Reply::Failed(Failure::WrongPassword.to_string())
}

fn missing() -> Reply {
    Reply::Failed(Failure::Missing.to_string())
}

pub fn socket() -> Option<PathBuf> {
    let folder = PathBuf::from(std::env::var_os("XDG_RUNTIME_DIR")?);
    Some(folder.join("zestsecrets/socket"))
}

fn folder(name: &str, usual: &str) -> Option<PathBuf> {
    std::env::var_os(name)
        .map(PathBuf::from)
        .filter(|folder| folder.is_absolute())
        .or_else(|| Some(PathBuf::from(std::env::var_os("HOME")?).join(usual)))
}

pub fn data() -> Option<PathBuf> {
    folder("XDG_DATA_HOME", ".local/share")
}

pub fn config() -> Option<PathBuf> {
    Some(folder("XDG_CONFIG_HOME", ".config")?.join("zestsecrets/config.toml"))
}

pub fn file() -> Option<PathBuf> {
    Some(data()?.join("zestsecrets/secrets"))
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
        self.ask_through(UnixStream::connect(&self.socket)?, request)
    }

    pub fn ask_through(&self, mut stream: UnixStream, request: &Request) -> io::Result<Reply> {
        stream.set_write_timeout(Some(self.patience))?;
        stream.set_read_timeout(Some(self.patience))?;
        stream.write_all(&Zeroizing::new(serde_json::to_vec(request)?))?;
        stream.shutdown(Shutdown::Write)?;
        let mut answer = Zeroizing::new(Vec::new());
        stream.read_to_end(&mut answer)?;
        Ok(serde_json::from_slice(&answer)?)
    }

    pub fn door(&self) -> io::Result<Option<Door>> {
        match self.ask(&Request::Status)? {
            Reply::Status {
                door,
                slots,
                follows,
                ..
            } => Ok(door.map(|lock| Door {
                lock,
                slots,
                follows,
            })),
            _ => Err(io::Error::other("the answer is not a status")),
        }
    }

    pub fn unlock(&self, password: &[u8]) -> io::Result<Reply> {
        let Some(door) = self.door()? else {
            let (lock, key) = Lock::new(password)?;
            return self.ask(&Request::Create { lock, key });
        };
        self.open(&door, password)
    }

    pub fn reopen(&self, password: &[u8]) -> io::Result<Reply> {
        match self.door()? {
            Some(door) => self.open(&door, password),
            None => Ok(missing()),
        }
    }

    fn open(&self, door: &Door, password: &[u8]) -> io::Result<Reply> {
        match door.lock.open(password) {
            Ok(key) => self.ask(&Request::Open(key)),
            Err(_) => Ok(wrong_password()),
        }
    }

    pub fn log_in(&self, password: &[u8], from_root: Option<UnixStream>) -> io::Result<Reply> {
        let door = self.door()?;
        let tell = |prepared| {
            let request = Request::Expect(prepared);
            from_root.map_or(Ok(Reply::Done), |stream| self.ask_through(stream, &request))
        };
        let is_open = match &door {
            None => self.unlock(password)?,
            Some(door) => match door.lock.open(password) {
                Ok(key) => {
                    tell(None)?;
                    self.ask(&Request::Open(key))?
                }
                Err(_) => {
                    if door.follows {
                        tell(Some(Prepared::new(password)?))?;
                    }
                    return Ok(wrong_password());
                }
            },
        };
        if is_open == Reply::Done && !door.is_some_and(|door| door.follows) {
            return self.ask(&Request::Follow(true));
        }
        Ok(is_open)
    }

    pub fn open_slot(&self, kind: Kind, secret: &Key) -> io::Result<Option<Key>> {
        let door = self.door()?;
        let slots = door.map(|door| door.slots).unwrap_or_default();
        let slot = crate::slot::find(&slots, kind);
        Ok(slot.and_then(|slot| slot.open(secret).ok()))
    }

    pub fn change_password(
        &self,
        old: &[u8],
        new: &[u8],
        follows: Option<bool>,
    ) -> io::Result<Reply> {
        let Some(door) = self.door()? else {
            return Ok(missing());
        };
        let Ok(old) = door.lock.open(old) else {
            return Ok(wrong_password());
        };
        self.change_key(old, new, follows)
    }

    pub fn change_key(&self, old: Key, new: &[u8], follows: Option<bool>) -> io::Result<Reply> {
        let (lock, key) = Lock::new(new)?;
        self.ask(&Request::ChangeKey {
            old,
            lock,
            key,
            follows,
        })
    }
}

pub async fn serve(mut stream: tokio::net::UnixStream, shared: &Shared) -> io::Result<()> {
    let mut text = Zeroizing::new(Vec::new());
    let mut limited = (&mut stream).take(LONGEST);
    tokio::time::timeout(PATIENCE, limited.read_to_end(&mut text)).await??;
    if text.is_empty() {
        return Ok(());
    }
    let from_root = stream.peer_cred()?.uid() == 0;
    let reply = match serde_json::from_slice(&text) {
        Ok(request) => {
            let before = shared.shape();
            let reply = {
                let mut state = shared.state();
                let provider = state.provider;
                answer(&mut state.vault, request, provider, from_root)
            };
            shared.announce(before).await;
            reply
        }
        Err(error) => Reply::Failed(error.to_string()),
    };
    let answer = Zeroizing::new(serde_json::to_vec(&reply)?);
    stream.write_all(&answer).await
}

fn answer(vault: &mut Vault, request: Request, provider: bool, from_root: bool) -> Reply {
    if matches!(request, Request::Expect(_)) && !from_root {
        return Reply::Failed("only a login may do this".into());
    }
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
            vault.refresh();
            let door = vault.door().cloned();
            return Ok(Reply::Status {
                locked: vault.is_locked(),
                provider,
                expects: vault.expects(),
                entries: vault.entries(),
                problem: vault.problem().map(str::to_owned),
                damaged: vault.damaged(),
                follows: door.as_ref().is_some_and(|door| door.follows),
                slots: door
                    .as_ref()
                    .map_or_else(Vec::new, |door| door.slots.clone()),
                door: door.map(|door| door.lock),
            });
        }
        Request::Create { lock, key } => vault.create(lock, key)?,
        Request::Open(key) => vault.open(&key)?,
        Request::Lock => vault.lock(),
        Request::ChangeKey {
            old,
            lock,
            key,
            follows,
        } => vault.change_key(&old, lock, key, follows)?,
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
            let target = vault.default_collection()?;
            vault.put(&target, item, true)?;
        }
        Request::Remove(attributes) => {
            let (collection, id) = only(vault, &attributes)?;
            vault.remove_item(&collection, id)?;
        }
        Request::Follow(follows) => vault.follow(follows)?,
        Request::Expect(prepared) => vault.expect(prepared)?,
        Request::AddSlot { key, kind, public } => vault.add_slot(&key, kind, &public)?,
        Request::RemoveSlot(kind) => vault.remove_slot(kind)?,
        Request::Export => {
            let collections = vault.contents()?.collections.values();
            return Ok(Reply::Collections(collections.cloned().collect()));
        }
        Request::Import(collections) => return Ok(Reply::Merged(vault.merge(collections)?)),
        Request::Copies => return Ok(Reply::Copies(vault.copies()?)),
        Request::Restore(time) => vault.restore(time)?,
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
        let mut vault = Vault::load(&folder.path().join("secrets"));
        let mut ask = |request| answer(&mut vault, request, true, false);
        let set = |user: &str| Request::Set {
            label: "Mail".into(),
            attributes: attributes(&[("site", "mail"), ("user", user)]),
            secret: Zeroizing::new(user.into()),
        };
        assert!(matches!(
            ask(Request::Status),
            Reply::Status {
                door: None,
                locked: true,
                provider: true,
                follows: false,
                entries: 0,
                problem: None,
                ..
            }
        ));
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

    #[test]
    fn only_root_tells_the_new_login_password() {
        let folder = tempfile::tempdir().unwrap();
        let mut vault = Vault::load(&folder.path().join("secrets"));
        vault.unlock(b"orange").unwrap();
        vault.follow(true).unwrap();
        vault.lock();
        let request = || Request::Expect(Some(Prepared::new(b"pear").unwrap()));
        let refused = answer(&mut vault, request(), true, false);
        assert!(matches!(refused, Reply::Failed(_)) && !vault.expects());
        assert_eq!(answer(&mut vault, request(), true, true), Reply::Done);
        assert!(vault.expects());
    }

    #[test]
    fn an_answer_of_an_older_service_is_read() {
        let old = r#"{"Status":{"door":null,"locked":true,"provider":false}}"#;
        assert!(matches!(
            serde_json::from_str(old).unwrap(),
            Reply::Status {
                locked: true,
                follows: false,
                ..
            }
        ));
    }

    fn listen(folder: &tempfile::TempDir, reply: Reply) -> (Client, Receiver<Vec<u8>>) {
        let socket = folder.path().join("socket");
        let listener = UnixListener::bind(&socket).unwrap();
        let (sender, heard) = channel();
        std::thread::spawn(move || {
            let reply = serde_json::to_vec(&reply).unwrap();
            for stream in listener.incoming() {
                let (mut stream, reply, sender) = (stream.unwrap(), reply.clone(), sender.clone());
                std::thread::spawn(move || {
                    let mut words = Vec::new();
                    stream.read_to_end(&mut words).unwrap();
                    let _ = sender.send(words);
                    let _ = stream.write_all(&reply);
                });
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
        for (door, follows) in [
            (None, false),
            (Some(real.clone()), false),
            (Some(real), true),
            (Some(weak), true),
        ] {
            let folder = tempfile::tempdir().unwrap();
            let status = Reply::Status {
                door,
                locked: true,
                provider: true,
                slots: Vec::new(),
                follows,
                expects: false,
                entries: 0,
                problem: None,
                damaged: Vec::new(),
            };
            let (client, heard) = listen(&folder, status);
            let _ = client.unlock(b"orange");
            let _ = client.reopen(b"orange");
            for password in [b"orange".as_slice(), b"pear"] {
                let from_root = UnixStream::connect(folder.path().join("socket")).unwrap();
                let _ = client.log_in(password, Some(from_root));
            }
            let _ = client.change_password(b"orange", b"pear", None);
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
