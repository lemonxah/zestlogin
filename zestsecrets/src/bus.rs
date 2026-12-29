use crate::config::Config;
use crate::settings;
use crate::transport::{ENCRYPTED, Offer, PLAIN, Transport};
use crate::vault::{Attributes, Failure, Item, Outline, Vault, now};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::io;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use tokio::sync::watch;
use tokio::task::AbortHandle;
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

const COLLECTION_LABEL: &str = "org.freedesktop.Secret.Collection.Label";
const ITEM_LABEL: &str = "org.freedesktop.Secret.Item.Label";
const ITEM_ATTRIBUTES: &str = "org.freedesktop.Secret.Item.Attributes";
const GENERIC: &str = "org.freedesktop.Secret.Generic";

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

impl From<Problem> for fdo::Error {
    fn from(problem: Problem) -> Self {
        match problem {
            Problem::Bus(zbus::Error::FDO(error)) => *error,
            problem => Self::Failed(problem.to_string()),
        }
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
    pub(crate) parameters: Vec<u8>,
    pub(crate) value: Vec<u8>,
    pub(crate) content_type: String,
}

#[derive(Clone)]
enum Wish {
    Unlock(Vec<OwnedObjectPath>),
    Create { label: String, alias: String },
    Delete(OwnedObjectPath),
}

struct Session {
    owner: String,
    transport: Transport,
}

struct Waiting {
    owner: String,
    wish: Wish,
}

struct Shown {
    owner: String,
    task: AbortHandle,
}

pub struct State {
    pub vault: Vault,
    pub provider: bool,
    pub problem: Option<String>,
    sessions: HashMap<String, Session>,
    prompts: HashMap<String, Waiting>,
    shown: HashMap<String, Shown>,
    next: u64,
}

#[derive(Clone)]
pub struct Shared {
    state: Arc<Mutex<State>>,
    connection: Arc<OnceLock<Connection>>,
    turn: Arc<tokio::sync::Mutex<()>>,
    screen: Arc<watch::Sender<bool>>,
    config: Arc<watch::Sender<Config>>,
}

type Touched = BTreeSet<(String, Option<u64>)>;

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

    fn delete(&mut self, path: &str) -> Result<(), Problem> {
        if let Some((collection, id)) = self.item(path) {
            return Ok(self.vault.remove_item(&collection, id)?);
        }
        let id = self.collection(path).ok_or(Failure::Missing)?;
        Ok(self.vault.remove_collection(&id)?)
    }
}

impl Shared {
    pub fn new(vault: Vault) -> Self {
        Self {
            state: Arc::new(Mutex::new(State {
                vault,
                provider: false,
                problem: None,
                sessions: HashMap::new(),
                prompts: HashMap::new(),
                shown: HashMap::new(),
                next: 0,
            })),
            connection: Arc::new(OnceLock::new()),
            turn: Arc::default(),
            screen: Arc::new(watch::Sender::new(false)),
            config: Arc::new(watch::Sender::new(Config::default())),
        }
    }

    pub fn connection(&self) -> Option<&Connection> {
        self.connection.get()
    }

    pub async fn asking(&self) -> tokio::sync::MutexGuard<'_, ()> {
        self.turn.lock().await
    }

    pub fn config(&self) -> watch::Receiver<Config> {
        self.config.subscribe()
    }

    pub fn configure(&self, config: Result<Config, String>) {
        let problem = config.as_ref().err().cloned();
        if let Some(problem) = &problem {
            eprintln!("zestsecrets: {problem}");
        }
        self.state().problem = problem;
        self.config.send_replace(config.unwrap_or_default());
    }

    pub fn screen(&self, is_locked: bool) {
        self.screen.send_replace(is_locked);
    }

    pub async fn until_the_screen_is_open(&self) {
        let _ = self.screen.subscribe().wait_for(|locked| !locked).await;
    }

    pub async fn lock(&self) {
        let before = self.shape();
        self.state().vault.lock();
        self.announce(before).await;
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
        state.shown.retain(|_, shown| {
            let is_gone = shown.owner == owner;
            if is_gone {
                shown.task.abort();
            }
            !is_gone
        });
    }

    pub async fn announce(&self, before: Shape) {
        let after = self.shape();
        let touched = self.state().vault.touched();
        let Some(connection) = self.connection.get() else {
            return;
        };
        if before == after && touched.is_empty() {
            return;
        }
        let told = self.signal(connection, &before, &after, &touched).await;
        if let Err(error) = told {
            eprintln!("zestsecrets: a change is not announced: {error}");
        }
    }

    async fn signal(
        &self,
        bus: &Connection,
        before: &Shape,
        after: &Shape,
        touched: &Touched,
    ) -> zbus::Result<()> {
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
            let has_other_items = !was.keys().eq(items.keys());
            let is_touched = touched.iter().any(|(collection, _)| collection == id);
            if !has_other_items && !relocked && !is_touched {
                continue;
            }
            let collection = SignalEmitter::new(bus, collection_path(id))?;
            for item in items.keys().filter(|item| !was.contains_key(item)) {
                CollectionFace::item_created(&collection, item_path(id, *item)).await?;
            }
            for item in was.keys().filter(|item| !items.contains_key(item)) {
                CollectionFace::item_deleted(&collection, item_path(id, *item)).await?;
            }
            for item in items.keys().filter(|item| was.contains_key(item)) {
                if touched.contains(&(id.clone(), Some(*item))) {
                    CollectionFace::item_changed(&collection, item_path(id, *item)).await?;
                    let emitter = SignalEmitter::new(bus, item_path(id, *item))?;
                    let face = ItemFace(self.clone());
                    face.label_changed(&emitter).await?;
                    face.attributes_changed(&emitter).await?;
                    face.modified_changed(&emitter).await?;
                }
            }
            let face = CollectionFace(self.clone());
            if has_other_items {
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
        settings::announce(bus).await
    }

    pub async fn change<T>(
        &self,
        change: impl FnOnce(&mut State) -> Result<T, Problem>,
    ) -> Result<T, Problem> {
        let before = self.shape();
        let done = change(&mut self.state());
        self.announce(before).await;
        done
    }

    async fn delete(&self, owner: &str, path: &str) -> Result<OwnedObjectPath, Problem> {
        self.change(|state| {
            if state.item(path).is_none() && state.collection(path).is_none() {
                return Err(Failure::Missing.into());
            }
            if state.vault.is_locked() {
                let target = self::path(path);
                return Ok(state.prompt(owner.to_owned(), Wish::Delete(target)));
            }
            state.delete(path)?;
            Ok(nothing())
        })
        .await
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
            Wish::Delete(path) => match self.change(|state| state.delete(path.as_str())).await {
                Ok(()) => Some(Variant::from("")),
                Err(error) => {
                    eprintln!("zestsecrets: {path} is not deleted: {error}");
                    None
                }
            },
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
        #[zbus(header)] header: Header<'_>,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
    ) -> Result<OwnedObjectPath, Problem> {
        self.0
            .delete(&sender(&header), emitter.path().as_str())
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
        self.0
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
                Ok((item_path(&collection, made.id), nothing()))
            })
            .await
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
        let path = emitter.path().as_str();
        let done = self.0.change(|state| {
            let id = state.collection(path).ok_or_else(|| missing(path))?;
            Ok(state.vault.rename(&id, label)?)
        });
        Ok(done.await?)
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

    async fn edit(
        &self,
        emitter: &SignalEmitter<'_>,
        change: impl FnOnce(&mut Item),
    ) -> fdo::Result<()> {
        let path = emitter.path().as_str();
        let done = self.0.change(|state| {
            let (collection, id) = state.item(path).ok_or_else(|| missing(path))?;
            Ok(state.vault.change_item(&collection, id, change)?)
        });
        Ok(done.await?)
    }
}

#[interface(name = "org.freedesktop.Secret.Item")]
impl ItemFace {
    #[zbus(out_args("prompt"))]
    async fn delete(
        &self,
        #[zbus(header)] header: Header<'_>,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
    ) -> Result<OwnedObjectPath, Problem> {
        self.0
            .delete(&sender(&header), emitter.path().as_str())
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

    async fn set_secret(
        &self,
        secret: Secret,
        #[zbus(header)] header: Header<'_>,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
    ) -> Result<(), Problem> {
        self.0
            .change(|state| {
                let (collection, id) = state
                    .item(emitter.path().as_str())
                    .ok_or(Failure::Missing)?;
                state.vault.contents()?;
                let value = state.take(&secret, &sender(&header))?;
                Ok(state.vault.change_item(&collection, id, |item| {
                    item.secret = value;
                    item.content_type = secret.content_type;
                })?)
            })
            .await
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
        .await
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
        self.edit(&emitter, |item| item.label = label).await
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

    fn end(&self, header: &Header<'_>, emitter: &SignalEmitter<'_>) -> bool {
        let mut state = self.0.state();
        let name = emitter.path().as_str();
        let owner = sender(header);
        if !state
            .shown
            .get(name)
            .is_some_and(|shown| shown.owner == owner)
        {
            return false;
        }
        if let Some(shown) = state.shown.remove(name) {
            shown.task.abort();
        }
        true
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
        let name = emitter.path().to_string();
        let task = tokio::spawn(async move {
            let dismissed = match &wish {
                Wish::Unlock(_) => Variant::from(Vec::<OwnedObjectPath>::new()),
                Wish::Create { .. } => Variant::from(nothing()),
                Wish::Delete(_) => Variant::from(""),
            };
            let result = shared.fulfil(wish).await;
            shared.state().shown.remove(emitter.path().as_str());
            let (failed, result) = (result.is_none(), result.unwrap_or(dismissed));
            if let Err(error) = Self::completed(&emitter, failed, result).await {
                eprintln!("zestsecrets: a prompt is not answered: {error}");
            }
        });
        let shown = Shown {
            owner: sender(&header),
            task: task.abort_handle(),
        };
        self.0.state().shown.insert(name, shown);
        Ok(())
    }

    async fn dismiss(
        &self,
        #[zbus(header)] header: Header<'_>,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
    ) -> Result<(), Problem> {
        if !self.end(&header, &emitter) {
            self.take(&header, &emitter)?;
        }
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
