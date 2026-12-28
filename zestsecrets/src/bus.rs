use crate::prompt::Prompt;
use crate::transport::{ENCRYPTED, Offer, PLAIN, Transport};
use crate::vault::{Attributes, Failure, Item, Outline, Vault, now};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::io;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use zbus::message::Header;
use zbus::object_server::SignalEmitter;
use zbus::{Connection, DBusError, OwnedObjectPath, OwnedVariant, Type, Variant, fdo, interface};
use zeroize::Zeroizing;

pub const NAME: &str = "org.freedesktop.secrets";
pub const SERVICE: &str = "/org/freedesktop/secrets";
pub const COLLECTIONS: &str = "/org/freedesktop/secrets/collection";
pub const ALIASES: &str = "/org/freedesktop/secrets/aliases";
pub const SESSIONS: &str = "/org/freedesktop/secrets/session";
pub const PROMPTS: &str = "/org/freedesktop/secrets/prompt";

const ATTEMPTS: usize = 3;
const COLLECTION_LABEL: &str = "org.freedesktop.Secret.Collection.Label";
const ITEM_LABEL: &str = "org.freedesktop.Secret.Item.Label";
const ITEM_ATTRIBUTES: &str = "org.freedesktop.Secret.Item.Attributes";
const GENERIC: &str = "org.freedesktop.Secret.Generic";
const DISPLAY: [&str; 6] = [
    "DISPLAY",
    "LANG",
    "WAYLAND_DISPLAY",
    "XAUTHORITY",
    "XDG_CURRENT_DESKTOP",
    "XDG_SESSION_TYPE",
];

#[derive(DBusError, Debug)]
#[zbus(prefix = "org.freedesktop.Secret.Error")]
pub enum Problem {
    #[zbus(error)]
    Bus(zbus::Error),
    IsLocked(String),
    NoSession(String),
    NoSuchObject(String),
}

impl From<Failure> for Problem {
    fn from(failure: Failure) -> Self {
        let text = failure.to_string();
        match failure {
            Failure::Locked => Self::IsLocked(text),
            Failure::Missing => Self::NoSuchObject(text),
            _ => fdo::Error::Failed(text).into(),
        }
    }
}

impl From<fdo::Error> for Problem {
    fn from(error: fdo::Error) -> Self {
        Self::Bus(error.into())
    }
}

impl From<io::Error> for Problem {
    fn from(error: io::Error) -> Self {
        fdo::Error::Failed(error.to_string()).into()
    }
}

#[derive(Serialize, Deserialize, Type, Debug)]
pub struct Secret {
    session: OwnedObjectPath,
    parameters: Vec<u8>,
    value: Vec<u8>,
    content_type: String,
}

#[derive(Clone)]
enum Wish {
    Unlock(Vec<OwnedObjectPath>),
    Create { label: String, alias: String },
}

struct Session {
    owner: String,
    transport: Transport,
}

struct Waiting {
    owner: String,
    wish: Wish,
}

pub struct State {
    pub vault: Vault,
    pub provider: bool,
    sessions: HashMap<String, Session>,
    prompts: HashMap<String, Waiting>,
    next: u64,
}

#[derive(Clone)]
pub struct Shared {
    state: Arc<Mutex<State>>,
    connection: Arc<OnceLock<Connection>>,
}

#[derive(Clone, PartialEq, Eq)]
pub struct Shape {
    locked: bool,
    outline: Outline,
}

pub struct ServiceFace(Shared);
pub struct CollectionFace(Shared);
pub struct ItemFace(Shared);
pub struct SessionFace(Shared);
pub struct PromptFace(Shared);

fn path(text: impl Into<String>) -> OwnedObjectPath {
    OwnedObjectPath::try_from(text.into()).unwrap_or_default()
}

fn nothing() -> OwnedObjectPath {
    path("/")
}

fn collection_path(id: &str) -> OwnedObjectPath {
    path(format!("{COLLECTIONS}/{id}"))
}

fn item_path(collection: &str, id: u64) -> OwnedObjectPath {
    path(format!("{COLLECTIONS}/{collection}/{id}"))
}

fn item_paths(found: Vec<(String, u64)>) -> Vec<OwnedObjectPath> {
    found
        .iter()
        .map(|(collection, id)| item_path(collection, *id))
        .collect()
}

fn missing(path: &str) -> fdo::Error {
    fdo::Error::UnknownObject(format!("{path} does not exist"))
}

fn sender(header: &Header<'_>) -> String {
    header.sender().map(ToString::to_string).unwrap_or_default()
}

fn wished<T: TryFrom<OwnedVariant>>(
    properties: &mut HashMap<String, OwnedVariant>,
    name: &str,
) -> Result<Option<T>, Problem> {
    properties
        .remove(name)
        .map(|value| {
            T::try_from(value)
                .map_err(|_| fdo::Error::InvalidArgs(format!("{name} has another type")).into())
        })
        .transpose()
}

impl State {
    fn collection(&self, path: &str) -> Option<String> {
        let id = if let Some(alias) = path.strip_prefix(ALIASES) {
            let alias = alias.strip_prefix('/')?;
            self.vault.outline().aliases.get(alias)?.clone()
        } else {
            path.strip_prefix(COLLECTIONS)?
                .strip_prefix('/')?
                .to_owned()
        };
        self.vault
            .outline()
            .collections
            .contains_key(&id)
            .then_some(id)
    }

    fn item(&self, path: &str) -> Option<(String, u64)> {
        let (collection, id) = path
            .strip_prefix(COLLECTIONS)?
            .strip_prefix('/')?
            .split_once('/')?;
        let id = id.parse().ok()?;
        self.vault
            .has_item(collection, id)
            .then(|| (collection.to_owned(), id))
    }

    fn name(&mut self, folder: &str) -> String {
        self.next += 1;
        format!("{folder}/{}", self.next)
    }

    fn transport(&self, session: &str, owner: &str) -> Result<&Transport, Problem> {
        self.sessions
            .get(session)
            .filter(|session| session.owner == owner)
            .map(|session| &session.transport)
            .ok_or_else(|| Problem::NoSession(format!("{session} does not exist")))
    }

    fn give(&self, item: &str, session: &OwnedObjectPath, owner: &str) -> Result<Secret, Problem> {
        let (collection, id) = self.item(item).ok_or(Failure::Missing)?;
        let item = self.vault.item(&collection, id)?;
        let transport = self.transport(session.as_str(), owner)?;
        let (parameters, value) = transport.wrap(&item.secret)?;
        Ok(Secret {
            session: session.clone(),
            parameters,
            value,
            content_type: item.content_type.clone(),
        })
    }

    fn take(&self, secret: &Secret, owner: &str) -> Result<Zeroizing<Vec<u8>>, Problem> {
        self.transport(secret.session.as_str(), owner)?
            .unwrap(&secret.parameters, &secret.value)
            .ok_or_else(|| fdo::Error::InvalidArgs("the secret cannot be read".into()).into())
    }

    fn prompt(&mut self, owner: String, wish: Wish) -> OwnedObjectPath {
        let name = self.name(PROMPTS);
        self.prompts.insert(name.clone(), Waiting { owner, wish });
        path(name)
    }

    fn collections(&self) -> Vec<OwnedObjectPath> {
        let ids = self.vault.outline().collections.keys();
        ids.map(|id| collection_path(id)).collect()
    }
}

impl Shared {
    pub fn new(vault: Vault) -> Self {
        Self {
            state: Arc::new(Mutex::new(State {
                vault,
                provider: false,
                sessions: HashMap::new(),
                prompts: HashMap::new(),
                next: 0,
            })),
            connection: Arc::new(OnceLock::new()),
        }
    }

    pub fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn shape(&self) -> Shape {
        let state = self.state();
        Shape {
            locked: state.vault.is_locked(),
            outline: state.vault.outline().clone(),
        }
    }

    pub async fn publish(&self, connection: &Connection) -> zbus::Result<()> {
        let server = connection.object_server();
        server.at(SERVICE, ServiceFace(self.clone())).await?;
        for folder in [COLLECTIONS, ALIASES] {
            let face = CollectionFace(self.clone());
            server.at_fallback(folder, face).await?;
        }
        server
            .at_fallback(COLLECTIONS, ItemFace(self.clone()))
            .await?;
        server
            .at_fallback(SESSIONS, SessionFace(self.clone()))
            .await?;
        server
            .at_fallback(PROMPTS, PromptFace(self.clone()))
            .await?;
        let _ = self.connection.set(connection.clone());
        Ok(())
    }

    pub fn forget(&self, owner: &str) {
        let mut state = self.state();
        state.sessions.retain(|_, session| session.owner != owner);
        state.prompts.retain(|_, waiting| waiting.owner != owner);
    }

    pub async fn announce(&self, before: Shape) {
        let after = self.shape();
        let Some(connection) = self.connection.get() else {
            return;
        };
        if before != after
            && let Err(error) = self.signal(connection, &before, &after).await
        {
            eprintln!("zestsecrets: a change is not announced: {error}");
        }
    }

    async fn signal(&self, bus: &Connection, before: &Shape, after: &Shape) -> zbus::Result<()> {
        let empty = BTreeMap::new();
        let service = SignalEmitter::new(bus, SERVICE)?;
        let (old, new) = (&before.outline.collections, &after.outline.collections);
        let relocked = before.locked != after.locked;
        for id in new.keys().filter(|id| !old.contains_key(*id)) {
            ServiceFace::collection_created(&service, collection_path(id)).await?;
        }
        for id in old.keys().filter(|id| !new.contains_key(*id)) {
            ServiceFace::collection_deleted(&service, collection_path(id)).await?;
        }
        if !old.keys().eq(new.keys()) {
            ServiceFace(self.clone())
                .collections_changed(&service)
                .await?;
        }
        for (id, items) in new {
            let was = old.get(id).unwrap_or(&empty);
            if was == items && !relocked {
                continue;
            }
            let collection = SignalEmitter::new(bus, collection_path(id))?;
            for item in items.keys().filter(|item| !was.contains_key(item)) {
                CollectionFace::item_created(&collection, item_path(id, *item)).await?;
            }
            for item in was.keys().filter(|item| !items.contains_key(item)) {
                CollectionFace::item_deleted(&collection, item_path(id, *item)).await?;
            }
            let face = CollectionFace(self.clone());
            if !was.keys().eq(items.keys()) {
                face.items_changed(&collection).await?;
            }
            if relocked {
                face.locked_changed(&collection).await?;
                for item in items.keys() {
                    let emitter = SignalEmitter::new(bus, item_path(id, *item))?;
                    ItemFace(self.clone()).locked_changed(&emitter).await?;
                }
            }
            ServiceFace::collection_changed(&service, collection_path(id)).await?;
        }
        Ok(())
    }

    async fn change<T>(
        &self,
        change: impl FnOnce(&mut State) -> Result<T, Problem>,
    ) -> Result<T, Problem> {
        let before = self.shape();
        let done = change(&mut self.state());
        self.announce(before).await;
        done
    }

    async fn environment(&self) -> BTreeMap<String, String> {
        let Some(connection) = self.connection.get() else {
            return BTreeMap::new();
        };
        let found = connection
            .call_method(
                Some("org.freedesktop.systemd1"),
                "/org/freedesktop/systemd1",
                Some("org.freedesktop.DBus.Properties"),
                "Get",
                &("org.freedesktop.systemd1.Manager", "Environment"),
            )
            .await
            .and_then(|reply| reply.body().deserialize::<OwnedVariant>())
            .and_then(Vec::<String>::try_from);
        let mut environment: BTreeMap<String, String> = found
            .unwrap_or_default()
            .iter()
            .filter_map(|pair| pair.split_once('='))
            .filter(|(name, _)| DISPLAY.contains(name))
            .map(|(name, value)| (name.to_owned(), value.to_owned()))
            .collect();
        if environment.contains_key("WAYLAND_DISPLAY") {
            environment.insert("XDG_SESSION_TYPE".into(), "wayland".into());
        }
        environment
    }

    async fn unlock(&self) -> io::Result<bool> {
        let mut prompt = Prompt::open(&self.environment().await).await?;
        let mut problem = None;
        for _ in 0..ATTEMPTS {
            let is_new = {
                let state = self.state();
                if !state.vault.is_locked() {
                    return Ok(true);
                }
                !state.vault.exists()
            };
            let description = if is_new {
                "Choose a password for your secrets. With your login password, logging in unlocks them."
            } else {
                "A program needs your secrets. Enter the password to unlock them."
            };
            let answer = prompt.ask(description, problem, is_new).await?;
            let Some(password) = answer else {
                return Ok(false);
            };
            let before = self.shape();
            let unlocked = self.state().vault.unlock(&password);
            match unlocked {
                Ok(()) => {
                    self.announce(before).await;
                    return Ok(true);
                }
                Err(Failure::WrongPassword) => problem = Some("Wrong password"),
                Err(error) => return Err(io::Error::other(error.to_string())),
            }
        }
        Ok(false)
    }

    async fn fulfil(&self, wish: Wish) -> Option<Variant<'static>> {
        match self.unlock().await {
            Ok(true) => {}
            Ok(false) => return None,
            Err(error) => {
                eprintln!("zestsecrets: the password cannot be asked for: {error}");
                return None;
            }
        }
        match wish {
            Wish::Unlock(paths) => Some(Variant::from(paths)),
            Wish::Create { label, alias } => {
                let made = self
                    .change(|state| Ok(state.vault.add_collection(&label, &alias)?))
                    .await;
                match made {
                    Ok(made) => Some(Variant::from(collection_path(&made.id))),
                    Err(error) => {
                        eprintln!("zestsecrets: no collection is made: {error}");
                        None
                    }
                }
            }
        }
    }
}

#[interface(name = "org.freedesktop.Secret.Service")]
impl ServiceFace {
    #[zbus(out_args("output", "result"))]
    async fn open_session(
        &self,
        algorithm: &str,
        input: Variant<'_>,
        #[zbus(header)] header: Header<'_>,
    ) -> Result<(OwnedVariant, OwnedObjectPath), Problem> {
        let (output, transport) = match algorithm {
            PLAIN => (Variant::from(""), Transport::Plain),
            ENCRYPTED => {
                let theirs = Vec::<u8>::try_from(input)?;
                let offer = Offer::new()?;
                let transport = offer
                    .accept(&theirs)
                    .ok_or_else(|| fdo::Error::InvalidArgs("the key is not usable".into()))?;
                (Variant::from(offer.public), transport)
            }
            other => {
                let text = format!("{other} is not supported");
                return Err(fdo::Error::NotSupported(text).into());
            }
        };
        let output = output.try_to_owned()?;
        let owner = sender(&header);
        let mut state = self.0.state();
        let name = state.name(SESSIONS);
        let session = Session { owner, transport };
        state.sessions.insert(name.clone(), session);
        Ok((output, path(name)))
    }

    #[zbus(out_args("collection", "prompt"))]
    async fn create_collection(
        &self,
        mut properties: HashMap<String, OwnedVariant>,
        alias: String,
        #[zbus(header)] header: Header<'_>,
    ) -> Result<(OwnedObjectPath, OwnedObjectPath), Problem> {
        let label: String = wished(&mut properties, COLLECTION_LABEL)?.unwrap_or_default();
        self.0
            .change(|state| {
                if state.vault.is_locked() {
                    let wish = Wish::Create { label, alias };
                    return Ok((nothing(), state.prompt(sender(&header), wish)));
                }
                let made = state.vault.add_collection(&label, &alias)?;
                Ok((collection_path(&made.id), nothing()))
            })
            .await
    }

    #[zbus(out_args("unlocked", "locked"))]
    fn search_items(&self, attributes: Attributes) -> (Vec<OwnedObjectPath>, Vec<OwnedObjectPath>) {
        let state = self.0.state();
        let found = item_paths(state.vault.search(&attributes));
        if state.vault.is_locked() {
            (Vec::new(), found)
        } else {
            (found, Vec::new())
        }
    }

    #[zbus(out_args("unlocked", "prompt"))]
    fn unlock(
        &self,
        objects: Vec<OwnedObjectPath>,
        #[zbus(header)] header: Header<'_>,
    ) -> (Vec<OwnedObjectPath>, OwnedObjectPath) {
        let mut state = self.0.state();
        if state.vault.is_locked() {
            let prompt = state.prompt(sender(&header), Wish::Unlock(objects));
            (Vec::new(), prompt)
        } else {
            (objects, nothing())
        }
    }

    #[zbus(out_args("locked", "prompt"))]
    async fn lock(
        &self,
        objects: Vec<OwnedObjectPath>,
    ) -> Result<(Vec<OwnedObjectPath>, OwnedObjectPath), Problem> {
        self.0
            .change(|state| {
                state.vault.lock();
                Ok((objects, nothing()))
            })
            .await
    }

    #[zbus(out_args("secrets"))]
    fn get_secrets(
        &self,
        items: Vec<OwnedObjectPath>,
        session: OwnedObjectPath,
        #[zbus(header)] header: Header<'_>,
    ) -> Result<HashMap<OwnedObjectPath, Secret>, Problem> {
        let state = self.0.state();
        let owner = sender(&header);
        items
            .into_iter()
            .map(|item| {
                let secret = state.give(item.as_str(), &session, &owner)?;
                Ok((item, secret))
            })
            .collect()
    }

    #[zbus(out_args("collection"))]
    fn read_alias(&self, name: &str) -> OwnedObjectPath {
        let state = self.0.state();
        state
            .collection(&format!("{ALIASES}/{name}"))
            .map_or_else(nothing, |id| collection_path(&id))
    }

    async fn set_alias(&self, name: &str, collection: OwnedObjectPath) -> Result<(), Problem> {
        self.0
            .change(|state| {
                if collection == nothing() {
                    return Ok(state.vault.set_alias(name, None)?);
                }
                let id = state
                    .collection(collection.as_str())
                    .ok_or(Failure::Missing)?;
                Ok(state.vault.set_alias(name, Some(&id))?)
            })
            .await
    }

    #[zbus(property)]
    fn collections(&self) -> Vec<OwnedObjectPath> {
        self.0.state().collections()
    }

    #[zbus(signal)]
    async fn collection_created(
        emitter: &SignalEmitter<'_>,
        collection: OwnedObjectPath,
    ) -> zbus::Result<()>;

    #[zbus(signal)]
    async fn collection_deleted(
        emitter: &SignalEmitter<'_>,
        collection: OwnedObjectPath,
    ) -> zbus::Result<()>;

    #[zbus(signal)]
    async fn collection_changed(
        emitter: &SignalEmitter<'_>,
        collection: OwnedObjectPath,
    ) -> zbus::Result<()>;
}

impl CollectionFace {
    fn read<T>(
        &self,
        emitter: &SignalEmitter<'_>,
        read: impl FnOnce(&State, &str) -> T,
    ) -> fdo::Result<T> {
        let state = self.0.state();
        let path = emitter.path().as_str();
        let id = state.collection(path).ok_or_else(|| missing(path))?;
        Ok(read(&state, &id))
    }

    fn detail<T: Default>(
        &self,
        emitter: &SignalEmitter<'_>,
        read: impl FnOnce(&crate::vault::Collection) -> T,
    ) -> fdo::Result<T> {
        self.read(emitter, |state, id| {
            let contents = state.vault.contents().ok();
            contents
                .and_then(|contents| contents.collections.get(id))
                .map(read)
                .unwrap_or_default()
        })
    }
}

#[interface(name = "org.freedesktop.Secret.Collection")]
impl CollectionFace {
    #[zbus(out_args("prompt"))]
    async fn delete(
        &self,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
    ) -> Result<OwnedObjectPath, Problem> {
        self.0
            .change(|state| {
                let id = state
                    .collection(emitter.path().as_str())
                    .ok_or(Failure::Missing)?;
                state.vault.remove_collection(&id)?;
                Ok(nothing())
            })
            .await
    }

    #[zbus(out_args("results"))]
    fn search_items(
        &self,
        attributes: Attributes,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
    ) -> Result<Vec<OwnedObjectPath>, Problem> {
        let state = self.0.state();
        let id = state
            .collection(emitter.path().as_str())
            .ok_or(Failure::Missing)?;
        let mut found = state.vault.search(&attributes);
        found.retain(|(collection, _)| *collection == id);
        Ok(item_paths(found))
    }

    #[zbus(out_args("item", "prompt"))]
    async fn create_item(
        &self,
        mut properties: HashMap<String, OwnedVariant>,
        secret: Secret,
        replace: bool,
        #[zbus(header)] header: Header<'_>,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
    ) -> Result<(OwnedObjectPath, OwnedObjectPath), Problem> {
        let label = wished(&mut properties, ITEM_LABEL)?.unwrap_or_default();
        let attributes: HashMap<String, String> =
            wished(&mut properties, ITEM_ATTRIBUTES)?.unwrap_or_default();
        let owner = sender(&header);
        let (made, collection) = self
            .0
            .change(|state| {
                let collection = state
                    .collection(emitter.path().as_str())
                    .ok_or(Failure::Missing)?;
                state.vault.contents()?;
                let time = now();
                let item = Item {
                    label,
                    attributes: attributes.into_iter().collect(),
                    secret: state.take(&secret, &owner)?,
                    content_type: secret.content_type,
                    created: time,
                    modified: time,
                };
                let made = state.vault.put(&collection, item, replace)?;
                Ok((made, collection))
            })
            .await?;
        let item = item_path(&collection, made.id);
        if !made.is_new {
            let emitter = SignalEmitter::new(emitter.connection(), collection_path(&collection))?;
            Self::item_changed(&emitter, item.clone()).await?;
        }
        Ok((item, nothing()))
    }

    #[zbus(property)]
    fn items(
        &self,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
    ) -> fdo::Result<Vec<OwnedObjectPath>> {
        self.read(&emitter, |state, id| {
            let items = state.vault.outline().collections.get(id);
            items.map_or_else(Vec::new, |items| {
                items.keys().map(|item| item_path(id, *item)).collect()
            })
        })
    }

    #[zbus(property)]
    fn label(&self, #[zbus(signal_emitter)] emitter: SignalEmitter<'_>) -> fdo::Result<String> {
        self.detail(&emitter, |collection| collection.label.clone())
    }

    #[zbus(property)]
    async fn set_label(
        &self,
        label: String,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
    ) -> fdo::Result<()> {
        let mut state = self.0.state();
        let path = emitter.path().as_str();
        let id = state.collection(path).ok_or_else(|| missing(path))?;
        let done = state.vault.edit(|contents| {
            let collection = contents.collections.get_mut(&id).ok_or(Failure::Missing)?;
            collection.label = label;
            collection.modified = now();
            Ok(())
        });
        done.map_err(|error| fdo::Error::Failed(error.to_string()))
    }

    #[zbus(property)]
    fn locked(&self, #[zbus(signal_emitter)] emitter: SignalEmitter<'_>) -> fdo::Result<bool> {
        self.read(&emitter, |state, _| state.vault.is_locked())
    }

    #[zbus(property)]
    fn created(&self, #[zbus(signal_emitter)] emitter: SignalEmitter<'_>) -> fdo::Result<u64> {
        self.detail(&emitter, |collection| collection.created)
    }

    #[zbus(property)]
    fn modified(&self, #[zbus(signal_emitter)] emitter: SignalEmitter<'_>) -> fdo::Result<u64> {
        self.detail(&emitter, |collection| collection.modified)
    }

    #[zbus(signal)]
    async fn item_created(emitter: &SignalEmitter<'_>, item: OwnedObjectPath) -> zbus::Result<()>;

    #[zbus(signal)]
    async fn item_deleted(emitter: &SignalEmitter<'_>, item: OwnedObjectPath) -> zbus::Result<()>;

    #[zbus(signal)]
    async fn item_changed(emitter: &SignalEmitter<'_>, item: OwnedObjectPath) -> zbus::Result<()>;
}

impl ItemFace {
    fn detail<T: Default>(
        &self,
        emitter: &SignalEmitter<'_>,
        read: impl FnOnce(&Item) -> T,
    ) -> fdo::Result<T> {
        let state = self.0.state();
        let path = emitter.path().as_str();
        let (collection, id) = state.item(path).ok_or_else(|| missing(path))?;
        let item = state.vault.item(&collection, id);
        Ok(item.map(read).unwrap_or_default())
    }

    fn edit(&self, emitter: &SignalEmitter<'_>, change: impl FnOnce(&mut Item)) -> fdo::Result<()> {
        let mut state = self.0.state();
        let path = emitter.path().as_str();
        let (collection, id) = state.item(path).ok_or_else(|| missing(path))?;
        state
            .vault
            .change_item(&collection, id, change)
            .map_err(|error| fdo::Error::Failed(error.to_string()))
    }
}

#[interface(name = "org.freedesktop.Secret.Item")]
impl ItemFace {
    #[zbus(out_args("prompt"))]
    async fn delete(
        &self,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
    ) -> Result<OwnedObjectPath, Problem> {
        self.0
            .change(|state| {
                let (collection, id) = state
                    .item(emitter.path().as_str())
                    .ok_or(Failure::Missing)?;
                state.vault.remove_item(&collection, id)?;
                Ok(nothing())
            })
            .await
    }

    #[zbus(out_args("secret"))]
    fn get_secret(
        &self,
        session: OwnedObjectPath,
        #[zbus(header)] header: Header<'_>,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
    ) -> Result<(Secret,), Problem> {
        let state = self.0.state();
        let secret = state.give(emitter.path().as_str(), &session, &sender(&header))?;
        Ok((secret,))
    }

    fn set_secret(
        &self,
        secret: Secret,
        #[zbus(header)] header: Header<'_>,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
    ) -> Result<(), Problem> {
        let mut state = self.0.state();
        let (collection, id) = state
            .item(emitter.path().as_str())
            .ok_or(Failure::Missing)?;
        state.vault.contents()?;
        let value = state.take(&secret, &sender(&header))?;
        state.vault.change_item(&collection, id, |item| {
            item.secret = value;
            item.content_type = secret.content_type;
        })?;
        Ok(())
    }

    #[zbus(property)]
    fn locked(&self, #[zbus(signal_emitter)] emitter: SignalEmitter<'_>) -> fdo::Result<bool> {
        self.detail(&emitter, |_| ())?;
        Ok(self.0.state().vault.is_locked())
    }

    #[zbus(property)]
    fn attributes(
        &self,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
    ) -> fdo::Result<HashMap<String, String>> {
        self.detail(&emitter, |item| {
            item.attributes.clone().into_iter().collect()
        })
    }

    #[zbus(property)]
    async fn set_attributes(
        &self,
        attributes: HashMap<String, String>,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
    ) -> fdo::Result<()> {
        self.edit(&emitter, |item| {
            item.attributes = attributes.into_iter().collect();
        })
    }

    #[zbus(property)]
    fn label(&self, #[zbus(signal_emitter)] emitter: SignalEmitter<'_>) -> fdo::Result<String> {
        self.detail(&emitter, |item| item.label.clone())
    }

    #[zbus(property)]
    async fn set_label(
        &self,
        label: String,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
    ) -> fdo::Result<()> {
        self.edit(&emitter, |item| item.label = label)
    }

    #[zbus(property, name = "Type")]
    fn kind(&self, #[zbus(signal_emitter)] emitter: SignalEmitter<'_>) -> fdo::Result<String> {
        self.detail(&emitter, |item| {
            let schema = item.attributes.get("xdg:schema");
            schema.cloned().unwrap_or_else(|| GENERIC.into())
        })
    }

    #[zbus(property)]
    fn created(&self, #[zbus(signal_emitter)] emitter: SignalEmitter<'_>) -> fdo::Result<u64> {
        self.detail(&emitter, |item| item.created)
    }

    #[zbus(property)]
    fn modified(&self, #[zbus(signal_emitter)] emitter: SignalEmitter<'_>) -> fdo::Result<u64> {
        self.detail(&emitter, |item| item.modified)
    }
}

#[interface(name = "org.freedesktop.Secret.Session")]
impl SessionFace {
    fn close(
        &self,
        #[zbus(header)] header: Header<'_>,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
    ) -> Result<(), Problem> {
        let mut state = self.0.state();
        let name = emitter.path().as_str();
        state.transport(name, &sender(&header))?;
        state.sessions.remove(name);
        Ok(())
    }
}

impl PromptFace {
    fn take(&self, header: &Header<'_>, emitter: &SignalEmitter<'_>) -> Result<Wish, Problem> {
        let mut state = self.0.state();
        let name = emitter.path().as_str();
        let owner = sender(header);
        let is_owned = |waiting: &Waiting| waiting.owner == owner;
        if !state.prompts.get(name).is_some_and(is_owned) {
            return Err(Failure::Missing.into());
        }
        let waiting = state.prompts.remove(name).ok_or(Failure::Missing)?;
        Ok(waiting.wish)
    }
}

#[interface(name = "org.freedesktop.Secret.Prompt")]
impl PromptFace {
    fn prompt(
        &self,
        _window: &str,
        #[zbus(header)] header: Header<'_>,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
    ) -> Result<(), Problem> {
        let wish = self.take(&header, &emitter)?;
        let shared = self.0.clone();
        let emitter = emitter.into_owned();
        tokio::spawn(async move {
            let dismissed = match &wish {
                Wish::Unlock(_) => Variant::from(Vec::<OwnedObjectPath>::new()),
                Wish::Create { .. } => Variant::from(nothing()),
            };
            let result = shared.fulfil(wish).await;
            let (failed, result) = (result.is_none(), result.unwrap_or(dismissed));
            if let Err(error) = Self::completed(&emitter, failed, result).await {
                eprintln!("zestsecrets: a prompt is not answered: {error}");
            }
        });
        Ok(())
    }

    async fn dismiss(
        &self,
        #[zbus(header)] header: Header<'_>,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
    ) -> Result<(), Problem> {
        self.take(&header, &emitter)?;
        Self::completed(&emitter, true, Variant::from("")).await?;
        Ok(())
    }

    #[zbus(signal)]
    async fn completed(
        emitter: &SignalEmitter<'_>,
        dismissed: bool,
        result: Variant<'_>,
    ) -> zbus::Result<()>;
}
