use futures_util::StreamExt;
use rustix::process::{Pid, Signal, getuid, kill_process};
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read};
use std::os::fd::OwnedFd;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::process::{Child, Command, Output, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use zbus::object_server::SignalEmitter;
use zbus::proxy::SignalStream;
use zbus::{Connection, OwnedObjectPath, OwnedVariant, Variant, connection::Builder, interface};
use zestsecrets::control::{Client as Control, Reply, Request};
use zestsecrets::seal::new_key;
use zestsecrets::slot::{Kind, public};
use zestsecrets::transport::{ENCRYPTED, Offer, PLAIN, Transport};
use zestsecrets::vault::{Attributes, Collection, Item};
use zestsecrets::{exchange, recovery};

const NAME: &str = "org.freedesktop.secrets";
const SERVICE: &str = "/org/freedesktop/secrets";
const DEFAULT: &str = "/org/freedesktop/secrets/aliases/default";
const LOGIN: &str = "/org/freedesktop/secrets/collection/login";
const PATIENCE: Duration = Duration::from_secs(10);
const PINENTRY: &str = r#"#!/bin/sh
echo "OK ready"
while read -r line; do
    case "$line" in
        GETPIN)
            answer=$(head -n 1 "$ANSWERS")
            sed -i 1d "$ANSWERS"
            if [ -n "$answer" ]; then echo "D $answer"; echo OK; else echo "ERR 83886179 cancelled"; fi ;;
        *) echo "$line" >> "$ANSWERS.asked"; echo OK ;;
    esac
done
"#;

type Secret = (OwnedObjectPath, Vec<u8>, Vec<u8>, String);

struct Place {
    folder: tempfile::TempDir,
    address: String,
    bus: Child,
    daemon: Option<Child>,
    input: Option<UnixListener>,
    name: &'static str,
}

impl Drop for Place {
    fn drop(&mut self) {
        for child in self.daemon.iter_mut().chain([&mut self.bus]) {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

impl Place {
    fn empty() -> Self {
        let folder = tempfile::tempdir().unwrap();
        let config = folder.path().join("bus.conf");
        let rules = format!(
            "<busconfig><type>session</type><listen>unix:dir={}</listen><auth>EXTERNAL</auth>\
             <policy context=\"default\"><allow send_destination=\"*\" eavesdrop=\"true\"/>\
             <allow eavesdrop=\"true\"/><allow own=\"*\"/></policy></busconfig>",
            folder.path().display()
        );
        std::fs::write(&config, rules).unwrap();
        let pinentry = folder.path().join("pinentry");
        std::fs::write(&pinentry, PINENTRY).unwrap();
        std::fs::set_permissions(&pinentry, std::fs::Permissions::from_mode(0o700)).unwrap();
        std::fs::write(folder.path().join("answers"), "").unwrap();
        let mut bus = Command::new("dbus-daemon")
            .arg(format!("--config-file={}", config.display()))
            .args(["--nofork", "--print-address"])
            .stdout(Stdio::piped())
            .spawn()
            .expect("dbus-daemon is needed for this test");
        let mut address = String::new();
        BufReader::new(bus.stdout.take().unwrap())
            .read_line(&mut address)
            .unwrap();
        Self {
            folder,
            address: address.trim().to_owned(),
            bus,
            daemon: None,
            input: None,
            name: "one",
        }
    }

    fn new() -> Self {
        let mut place = Self::empty();
        place.start();
        place
    }

    fn home(&self) -> PathBuf {
        self.folder.path().join(self.name)
    }

    fn data(&self) -> PathBuf {
        self.home().join(".local/share")
    }

    fn socket(&self) -> PathBuf {
        self.home().join("zestsecrets/socket")
    }

    fn program(&self) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_zestsecrets"));
        command
            .env("DBUS_SESSION_BUS_ADDRESS", &self.address)
            .env("DBUS_SYSTEM_BUS_ADDRESS", &self.address)
            .env("HOME", self.home())
            .env("XDG_RUNTIME_DIR", self.home())
            .env_remove("XDG_DATA_HOME")
            .env_remove("XDG_CONFIG_HOME")
            .env("ZESTSECRETS_PINENTRY", self.folder.path().join("pinentry"))
            .env("ANSWERS", self.folder.path().join("answers"));
        command
    }

    fn run(&self, words: &[&str]) -> Output {
        self.program().args(words).output().unwrap()
    }

    fn start(&mut self) {
        std::fs::create_dir_all(self.socket().parent().unwrap()).unwrap();
        let _ = std::fs::remove_file(self.socket());
        let listener = UnixListener::bind(self.socket()).unwrap();
        self.input = Some(listener.try_clone().unwrap());
        let daemon = self
            .program()
            .arg("serve")
            .stdin(OwnedFd::from(listener))
            .spawn()
            .unwrap();
        self.daemon = Some(daemon);
        let end = Instant::now() + PATIENCE;
        while matches!(self.ask(&Request::Status), Reply::Failed(_)) {
            assert!(Instant::now() < end);
        }
    }

    fn configure(&self, text: &str) {
        let folder = self.home().join(".config/zestsecrets");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("config.toml"), text).unwrap();
    }

    fn reload(&self) {
        let input = self.input.as_ref().unwrap();
        input.set_nonblocking(false).unwrap();
        let daemon = Pid::from_child(self.daemon.as_ref().unwrap());
        kill_process(daemon, Signal::HUP).unwrap();
    }

    fn is_locked(&self) -> bool {
        match self.ask(&Request::Status) {
            Reply::Status { locked, .. } => locked,
            reply => panic!("{reply:?}"),
        }
    }

    async fn wait(&self, name: &str, is_done: impl Fn(&Self) -> bool) {
        let end = Instant::now() + PATIENCE;
        while !is_done(self) {
            assert!(Instant::now() < end, "{name}");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    fn stop(&mut self) {
        self.input = None;
        if let Some(mut daemon) = self.daemon.take() {
            daemon.kill().unwrap();
            daemon.wait().unwrap();
        }
    }

    fn control(&self) -> Control {
        Control::new(self.socket(), PATIENCE)
    }

    fn ask(&self, request: &Request) -> Reply {
        self.control().ask(request).unwrap()
    }

    fn unlock(&self, password: &str) -> Reply {
        self.control().unlock(password.as_bytes()).unwrap()
    }

    fn will_answer(&self, answers: &str) {
        std::fs::write(self.folder.path().join("answers"), answers).unwrap();
    }

    fn asked(&self) -> String {
        std::fs::read_to_string(self.folder.path().join("answers.asked")).unwrap_or_default()
    }

    async fn client(&self) -> Client {
        Client::connect(&self.address, false).await
    }
}

struct Client {
    bus: Connection,
    session: OwnedObjectPath,
    transport: Transport,
}

impl Client {
    async fn connect(address: &str, encrypted: bool) -> Self {
        let bus = Builder::address(address).build().await.unwrap();
        let offer = Offer::new().unwrap();
        let (algorithm, input) = if encrypted {
            (ENCRYPTED, Variant::from(offer.public.clone()))
        } else {
            (PLAIN, Variant::from(""))
        };
        let (output, session): (OwnedVariant, OwnedObjectPath) =
            call(&bus, SERVICE, "Service", "OpenSession", &(algorithm, input))
                .await
                .unwrap();
        let transport = if encrypted {
            let theirs = Vec::<u8>::try_from(output).unwrap();
            offer.accept(&theirs).unwrap()
        } else {
            Transport::Plain
        };
        Self {
            bus,
            session,
            transport,
        }
    }

    async fn store(&self, path: &str, user: &str, secret: &str) -> zbus::Result<OwnedObjectPath> {
        let attributes = HashMap::from([("site", "mail"), ("user", user)]);
        let properties = HashMap::from([
            ("org.freedesktop.Secret.Item.Label", Variant::from("Mail")),
            (
                "org.freedesktop.Secret.Item.Attributes",
                Variant::from(attributes),
            ),
        ]);
        let (start, value) = self.transport.wrap(secret.as_bytes()).unwrap();
        let secret: Secret = (self.session.clone(), start, value, "text/plain".into());
        let body = (properties, secret, true);
        call::<_, (OwnedObjectPath, OwnedObjectPath)>(
            &self.bus,
            path,
            "Collection",
            "CreateItem",
            &body,
        )
        .await
        .map(|(item, _)| item)
    }

    async fn search(&self, user: &str) -> (Vec<OwnedObjectPath>, Vec<OwnedObjectPath>) {
        let wanted = HashMap::from([("user", user)]);
        call(&self.bus, SERVICE, "Service", "SearchItems", &(wanted,))
            .await
            .unwrap()
    }

    async fn read(&self, item: &OwnedObjectPath) -> zbus::Result<String> {
        let (secret,): (Secret,) = call(
            &self.bus,
            item.as_str(),
            "Item",
            "GetSecret",
            &(&self.session,),
        )
        .await?;
        let value = self.transport.unwrap(&secret.1, &secret.2).unwrap();
        Ok(String::from_utf8(value.to_vec()).unwrap())
    }

    async fn property(&self, path: &str, face: &str, name: &str) -> OwnedVariant {
        let face = format!("org.freedesktop.Secret.{face}");
        let reply = self
            .bus
            .call_method(
                Some(NAME),
                path,
                Some("org.freedesktop.DBus.Properties"),
                "Get",
                &(face, name),
            )
            .await
            .unwrap();
        reply.body().deserialize().unwrap()
    }

    async fn unlock(&self, objects: &[OwnedObjectPath]) -> (bool, Vec<OwnedObjectPath>) {
        let (unlocked, prompt): (Vec<OwnedObjectPath>, OwnedObjectPath) =
            call(&self.bus, SERVICE, "Service", "Unlock", &(objects,))
                .await
                .unwrap();
        assert!(unlocked.is_empty());
        let (dismissed, found) = answer(&mut self.show(&prompt).await).await;
        (dismissed, Vec::try_from(found).unwrap())
    }

    async fn show(&self, prompt: &OwnedObjectPath) -> SignalStream<'static> {
        let completed = self.signals(prompt.as_str(), "Prompt", "Completed").await;
        call::<_, ()>(&self.bus, prompt.as_str(), "Prompt", "Prompt", &("",))
            .await
            .unwrap();
        completed
    }

    async fn signals(&self, path: &str, face: &str, name: &'static str) -> SignalStream<'static> {
        let face = format!("org.freedesktop.Secret.{face}");
        let proxy = zbus::Proxy::new(&self.bus, NAME, path.to_owned(), face);
        proxy.await.unwrap().receive_signal(name).await.unwrap()
    }

    async fn delete(&self, path: &str, face: &str) -> OwnedObjectPath {
        call(&self.bus, path, face, "Delete", &()).await.unwrap()
    }

    async fn set(&self, path: &str, face: &str, name: &str, value: Variant<'_>) {
        let face = format!("org.freedesktop.Secret.{face}");
        let body = (face, name, value);
        let properties = Some("org.freedesktop.DBus.Properties");
        self.bus
            .call_method(Some(NAME), path, properties, "Set", &body)
            .await
            .unwrap();
    }
}

async fn next(signals: &mut SignalStream<'_>) -> zbus::Message {
    let signal = tokio::time::timeout(PATIENCE, signals.next()).await;
    signal.unwrap().unwrap()
}

async fn answer(completed: &mut SignalStream<'_>) -> (bool, OwnedVariant) {
    next(completed).await.body().deserialize().unwrap()
}

async fn told(signals: &mut SignalStream<'_>) -> OwnedObjectPath {
    next(signals).await.body().deserialize().unwrap()
}

async fn call<B, R>(
    bus: &Connection,
    path: &str,
    face: &str,
    name: &str,
    body: &B,
) -> zbus::Result<R>
where
    B: serde::Serialize + zbus::DynamicType,
    R: serde::de::DeserializeOwned + zbus::Type,
{
    let face = format!("org.freedesktop.Secret.{face}");
    bus.call_method(Some(NAME), path, Some(face.as_str()), name, body)
        .await?
        .body()
        .deserialize()
}

fn error_name<T: std::fmt::Debug>(result: zbus::Result<T>) -> String {
    match result.unwrap_err() {
        zbus::Error::MethodError(name, _, _) => name.to_string(),
        zbus::Error::FDO(error) => format!("{error:?}"),
        other => panic!("{other}"),
    }
}

fn site() -> Attributes {
    Attributes::from([("site".to_owned(), "mail".to_owned())])
}

#[tokio::test]
async fn a_program_keeps_a_secret_and_finds_it_again() {
    let mut place = Place::new();
    assert_eq!(place.unlock("orange"), Reply::Done);
    for encrypted in [false, true] {
        let client = Client::connect(&place.address, encrypted).await;
        let item = client.store(DEFAULT, "sam", "word").await.unwrap();
        assert!(item.as_str().starts_with(LOGIN), "{item}");
        assert_eq!(client.search("sam").await, (vec![item.clone()], vec![]));
        assert_eq!(client.search("alex").await, (vec![], vec![]));
        assert_eq!(client.read(&item).await.unwrap(), "word");
        let label = client.property(item.as_str(), "Item", "Label").await;
        assert_eq!(String::try_from(label).unwrap(), "Mail");
    }
    place.stop();
    place.start();
    let client = place.client().await;
    let (unlocked, locked) = client.search("sam").await;
    assert!(unlocked.is_empty());
    assert_eq!(locked.len(), 1);
    assert_eq!(place.unlock("orange"), Reply::Done);
    assert_eq!(client.read(&locked[0]).await.unwrap(), "word");
}

#[tokio::test]
async fn locked_secrets_are_given_only_after_the_password() {
    let place = Place::new();
    place.unlock("orange");
    let client = place.client().await;
    let item = client.store(DEFAULT, "sam", "word").await.unwrap();
    place.ask(&Request::Lock);
    let locked = client.property(LOGIN, "Collection", "Locked").await;
    assert!(bool::try_from(locked).unwrap());
    let refused = "org.freedesktop.Secret.Error.IsLocked";
    assert_eq!(error_name(client.read(&item).await), refused);
    assert_eq!(
        error_name(client.store(DEFAULT, "sam", "other").await),
        refused
    );
    let label = client.property(item.as_str(), "Item", "Label").await;
    assert_eq!(String::try_from(label).unwrap(), "");

    place.will_answer("\n");
    assert_eq!(
        client.unlock(std::slice::from_ref(&item)).await,
        (true, vec![])
    );
    assert_eq!(error_name(client.read(&item).await), refused);

    place.will_answer("apple\norange\n");
    let (dismissed, unlocked) = client.unlock(std::slice::from_ref(&item)).await;
    assert!(!dismissed);
    assert_eq!(unlocked, std::slice::from_ref(&item));
    assert!(place.asked().contains("SETERROR Wrong password"));
    assert_eq!(client.read(&item).await.unwrap(), "word");
}

#[tokio::test]
async fn the_first_password_can_be_chosen_in_a_prompt() {
    let place = Place::new();
    let client = place.client().await;
    place.will_answer("50%25 orange\n");
    let (dismissed, _) = client.unlock(&[]).await;
    assert!(!dismissed);
    assert!(place.asked().contains("SETREPEAT"));
    place.ask(&Request::Lock);
    assert_eq!(place.unlock("50% orange"), Reply::Done);
    client.store(DEFAULT, "sam", "word").await.unwrap();
}

#[tokio::test]
async fn a_session_belongs_to_the_program_that_opened_it() {
    let place = Place::new();
    place.unlock("orange");
    let (one, mut other) = (place.client().await, place.client().await);
    let item = one.store(DEFAULT, "sam", "word").await.unwrap();
    assert_eq!(other.read(&item).await.unwrap(), "word");
    other.session = one.session.clone();
    assert_eq!(
        error_name(other.read(&item).await),
        "org.freedesktop.Secret.Error.NoSession"
    );
    let unknown = call::<_, (OwnedVariant, OwnedObjectPath)>(
        &one.bus,
        SERVICE,
        "Service",
        "OpenSession",
        &("rot13", Variant::from("")),
    )
    .await;
    assert!(error_name(unknown).contains("NotSupported"));
}

#[tokio::test]
async fn changes_are_told_to_other_programs() {
    let place = Place::new();
    place.unlock("orange");
    let client = place.client().await;
    let proxy = zbus::Proxy::new(
        &client.bus,
        NAME,
        LOGIN,
        "org.freedesktop.Secret.Collection",
    )
    .await
    .unwrap();
    let mut created = proxy.receive_signal("ItemCreated").await.unwrap();
    let mut deleted = proxy.receive_signal("ItemDeleted").await.unwrap();
    let item = client.store(DEFAULT, "sam", "word").await.unwrap();
    let soon = |signal| tokio::time::timeout(PATIENCE, signal);
    let told = soon(created.next()).await.unwrap().unwrap();
    assert_eq!(told.body().deserialize::<OwnedObjectPath>().unwrap(), item);
    assert_eq!(place.ask(&Request::Remove(site())), Reply::Done);
    let told = soon(deleted.next()).await.unwrap().unwrap();
    assert_eq!(told.body().deserialize::<OwnedObjectPath>().unwrap(), item);
    let items = client.property(LOGIN, "Collection", "Items").await;
    assert!(Vec::<OwnedObjectPath>::try_from(items).unwrap().is_empty());
}

fn provides(place: &Place) -> bool {
    match place.ask(&Request::Status) {
        Reply::Status { provider, .. } => provider,
        reply => panic!("{reply:?}"),
    }
}

#[tokio::test]
async fn another_keyring_is_not_pushed_aside() {
    let mut place = Place::empty();
    let other = Builder::address(place.address.as_str())
        .name(NAME)
        .build()
        .await
        .unwrap();
    place.start();
    let end = Instant::now() + Duration::from_millis(300);
    while Instant::now() < end {
        assert!(!provides(&place));
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    other.close().await.unwrap();
    let end = Instant::now() + PATIENCE;
    while !provides(&place) {
        assert!(Instant::now() < end);
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

#[tokio::test]
async fn a_changed_entry_is_told_to_other_programs() {
    let place = Place::new();
    place.unlock("orange");
    let client = place.client().await;
    let item = client.store(DEFAULT, "sam", "word").await.unwrap();
    let path = item.as_str();
    let mut changed = client.signals(LOGIN, "Collection", "ItemChanged").await;
    let mut collection = client
        .signals(SERVICE, "Service", "CollectionChanged")
        .await;

    let secret: Secret = (
        client.session.clone(),
        Vec::new(),
        b"new".to_vec(),
        "text/plain".into(),
    );
    call::<_, ()>(&client.bus, path, "Item", "SetSecret", &(secret,))
        .await
        .unwrap();
    assert_eq!(told(&mut changed).await, item);
    assert_eq!(told(&mut collection).await.as_str(), LOGIN);
    assert_eq!(client.read(&item).await.unwrap(), "new");

    client.set(path, "Item", "Label", "Post".into()).await;
    assert_eq!(told(&mut changed).await, item);
    let attributes = Variant::from(HashMap::from([("site", "mail"), ("user", "alex")]));
    client.set(path, "Item", "Attributes", attributes).await;
    assert_eq!(told(&mut changed).await, item);
    assert_eq!(client.search("alex").await.0, std::slice::from_ref(&item));
    assert_eq!(client.store(DEFAULT, "alex", "other").await.unwrap(), item);
    assert_eq!(told(&mut changed).await, item);
    let set = Request::Set {
        label: "Mail".into(),
        attributes: Attributes::from([
            ("site".to_owned(), "mail".to_owned()),
            ("user".to_owned(), "alex".to_owned()),
        ]),
        secret: zeroize::Zeroizing::new(b"word".to_vec()),
    };
    assert_eq!(place.ask(&set), Reply::Done);
    assert_eq!(told(&mut changed).await, item);

    for _ in 0..4 {
        assert_eq!(told(&mut collection).await.as_str(), LOGIN);
    }
    client
        .set(LOGIN, "Collection", "Label", "Home".into())
        .await;
    assert_eq!(told(&mut collection).await.as_str(), LOGIN);
    let label = client.property(LOGIN, "Collection", "Label").await;
    assert_eq!(String::try_from(label).unwrap(), "Home");
}

#[tokio::test]
async fn deleting_a_locked_entry_asks_for_the_password() {
    let place = Place::new();
    place.unlock("orange");
    let client = place.client().await;
    let item = client.store(DEFAULT, "sam", "word").await.unwrap();
    client.store(DEFAULT, "alex", "word").await.unwrap();
    assert_eq!(client.delete(item.as_str(), "Item").await.as_str(), "/");
    assert_eq!(client.search("sam").await, (vec![], vec![]));
    let item = client.search("alex").await.0.remove(0);
    place.ask(&Request::Lock);

    place.will_answer("\n");
    let prompt = client.delete(item.as_str(), "Item").await;
    assert!(answer(&mut client.show(&prompt).await).await.0);
    assert_eq!(client.search("alex").await.1, std::slice::from_ref(&item));

    place.will_answer("orange\n");
    let prompt = client.delete(item.as_str(), "Item").await;
    assert!(!answer(&mut client.show(&prompt).await).await.0);
    assert_eq!(client.search("alex").await, (vec![], vec![]));

    place.ask(&Request::Lock);
    place.will_answer("orange\n");
    let prompt = client.delete(LOGIN, "Collection").await;
    assert!(!answer(&mut client.show(&prompt).await).await.0);
    let left = client.property(SERVICE, "Service", "Collections").await;
    assert!(Vec::<OwnedObjectPath>::try_from(left).unwrap().is_empty());
}

type Brakes = Arc<Mutex<Vec<UnixStream>>>;

struct Logind(Brakes);

struct Seat(Arc<Mutex<bool>>);

type Row = (String, u32, String, String, OwnedObjectPath);

const LOGIND: &str = "/org/freedesktop/login1";
const SESSION: &str = "/org/freedesktop/login1/session/_31";

#[interface(name = "org.freedesktop.login1.Manager")]
impl Logind {
    fn list_sessions(&self) -> Vec<Row> {
        let user = getuid().as_raw();
        let row = |number: &str, user: u32| {
            let path = format!("/org/freedesktop/login1/session/_3{number}");
            let path = OwnedObjectPath::try_from(path).unwrap();
            (number.into(), user, "sam".into(), "seat0".into(), path)
        };
        vec![row("1", user), row("2", user + 1), row("9", user)]
    }

    fn inhibit(&self, what: &str, _who: &str, _why: &str, mode: &str) -> zbus::OwnedFd {
        assert_eq!((what, mode), ("sleep", "delay"));
        let (ours, theirs) = UnixStream::pair().unwrap();
        self.0.lock().unwrap().push(ours);
        OwnedFd::from(theirs).into()
    }

    #[zbus(signal)]
    async fn prepare_for_sleep(emitter: &SignalEmitter<'_>, start: bool) -> zbus::Result<()>;
}

#[interface(name = "org.freedesktop.login1.Session")]
impl Seat {
    #[zbus(property)]
    fn locked_hint(&self) -> bool {
        *self.0.lock().unwrap()
    }

    #[zbus(property)]
    fn active(&self) -> bool {
        true
    }

    #[zbus(property, name = "Type")]
    fn kind(&self) -> &str {
        "wayland"
    }

    #[zbus(property)]
    fn class(&self) -> &str {
        "user"
    }

    #[zbus(property)]
    fn state(&self) -> &str {
        "active"
    }
}

struct System {
    bus: Connection,
    is_locked: Arc<Mutex<bool>>,
    brakes: Brakes,
}

impl System {
    async fn new(place: &Place) -> Self {
        let is_locked = Arc::new(Mutex::new(false));
        let brakes = Brakes::default();
        let bus = Builder::address(place.address.as_str())
            .name("org.freedesktop.login1")
            .serve_at(LOGIND, Logind(brakes.clone()))
            .serve_at(SESSION, Seat(is_locked.clone()))
            .build()
            .await
            .unwrap();
        Self {
            bus,
            is_locked,
            brakes,
        }
    }

    async fn lock(&self, is_locked: bool) {
        *self.is_locked.lock().unwrap() = is_locked;
        let server = self.bus.object_server();
        let seat = server.interface::<_, Seat>(SESSION).await.unwrap();
        let emitter = seat.signal_emitter();
        seat.get().await.locked_hint_changed(emitter).await.unwrap();
    }

    async fn sleep(&self, start: bool) {
        let emitter = SignalEmitter::new(&self.bus, LOGIND).unwrap();
        Logind::prepare_for_sleep(&emitter, start).await.unwrap();
    }

    fn holds(&self) -> usize {
        let mut brakes = self.brakes.lock().unwrap();
        brakes.retain(|brake| {
            brake.set_nonblocking(true).unwrap();
            let waits = |error: std::io::Error| error.kind() == std::io::ErrorKind::WouldBlock;
            (&*brake).read(&mut [0]).is_err_and(waits)
        });
        brakes.len()
    }
}

#[tokio::test]
async fn the_screen_and_sleep_lock_the_secrets_only_when_wanted() {
    let mut place = Place::empty();
    let system = System::new(&place).await;
    place.start();
    place.unlock("orange");
    system.lock(true).await;
    system.sleep(true).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(!place.is_locked());
    assert_eq!(system.holds(), 0);
    system.lock(false).await;

    place.configure("lock-before-sleep = true\n");
    place.reload();
    place.wait("a brake", |_| system.holds() == 1).await;
    system.lock(true).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(!place.is_locked());
    system.lock(false).await;
    system.sleep(true).await;
    place.wait("no brake", |_| system.holds() == 0).await;
    assert!(place.is_locked());
    system.sleep(false).await;
    place.wait("a new brake", |_| system.holds() == 1).await;

    place.unlock("orange");
    place.configure("lock-with-screen = true\n");
    place.reload();
    place.wait("no brake", |_| system.holds() == 0).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(!place.is_locked());
    system.lock(true).await;
    place.wait("locked secrets", Place::is_locked).await;
}

#[tokio::test]
async fn a_prompt_waits_until_the_screen_is_open() {
    let mut place = Place::empty();
    let system = System::new(&place).await;
    place.configure("lock-with-screen = true\n");
    place.start();
    place.unlock("orange");
    let client = place.client().await;
    let item = client.store(DEFAULT, "sam", "word").await.unwrap();
    tokio::time::sleep(Duration::from_millis(300)).await;
    let ask = async || {
        let objects = std::slice::from_ref(&item);
        let (_, prompt): (Vec<OwnedObjectPath>, OwnedObjectPath) =
            call(&client.bus, SERVICE, "Service", "Unlock", &(objects,))
                .await
                .unwrap();
        prompt
    };

    system.lock(true).await;
    place.wait("locked secrets", Place::is_locked).await;
    let mut completed = client.show(&ask().await).await;
    let early = tokio::time::timeout(Duration::from_millis(400), completed.next()).await;
    assert!(early.is_err());
    assert_eq!(place.asked(), "");
    assert_eq!(place.unlock("orange"), Reply::Done);
    system.lock(false).await;
    assert!(!answer(&mut completed).await.0);
    assert_eq!(place.asked(), "");
    assert_eq!(client.read(&item).await.unwrap(), "word");

    system.lock(true).await;
    place.wait("locked secrets", Place::is_locked).await;
    place.will_answer("orange\n");
    let mut completed = client.show(&ask().await).await;
    let given_up = ask().await;
    let mut other = client.show(&given_up).await;
    call::<_, ()>(&client.bus, given_up.as_str(), "Prompt", "Dismiss", &())
        .await
        .unwrap();
    assert!(answer(&mut other).await.0);
    system.lock(false).await;
    assert!(!answer(&mut completed).await.0);
    assert!(
        place
            .asked()
            .contains("SETDESC A program needs your secrets")
    );
}

const PORTAL: &str = "org.freedesktop.impl.portal.desktop.zestsecrets";
const DESKTOP: &str = "/org/freedesktop/portal/desktop";
const HANDLE: &str = "/org/freedesktop/portal/desktop/request/1_1/one";

async fn retrieve(bus: &Connection, program: &str) -> (u32, Vec<u8>) {
    let (ours, theirs) = UnixStream::pair().unwrap();
    let handle = OwnedObjectPath::try_from(HANDLE).unwrap();
    let target = zbus::OwnedFd::from(OwnedFd::from(theirs));
    let options = HashMap::<&str, Variant>::new();
    let body = (handle, program, target, options);
    let face = Some("org.freedesktop.impl.portal.Secret");
    let reply = bus
        .call_method(Some(PORTAL), DESKTOP, face, "RetrieveSecret", &body)
        .await
        .unwrap();
    drop(body);
    let (response, _): (u32, HashMap<String, OwnedVariant>) = reply.body().deserialize().unwrap();
    let mut secret = Vec::new();
    ours.set_read_timeout(Some(PATIENCE)).unwrap();
    (&ours).read_to_end(&mut secret).unwrap();
    (response, secret)
}

#[tokio::test]
async fn sandboxed_programs_get_a_secret_of_their_own() {
    let place = Place::new();
    place.unlock("orange");
    let client = place.client().await;
    let (response, one) = retrieve(&client.bus, "org.one").await;
    assert_eq!((response, one.len()), (0, 64));
    assert_ne!(retrieve(&client.bus, "org.two").await.1, one);
    place.ask(&Request::Lock);
    place.will_answer("\n");
    assert_eq!(retrieve(&client.bus, "org.one").await, (1, vec![]));
    place.will_answer("orange\n");
    assert_eq!(retrieve(&client.bus, "org.one").await, (0, one));
    let face = "org.freedesktop.impl.portal.Secret";
    let proxy = zbus::Proxy::new(&client.bus, PORTAL, DESKTOP, face);
    let version: u32 = proxy.await.unwrap().get_property("version").await.unwrap();
    assert_eq!(version, 1);
}

#[tokio::test]
async fn a_request_of_the_portal_can_be_closed() {
    let mut place = Place::empty();
    let system = System::new(&place).await;
    place.configure("lock-with-screen = true\n");
    place.start();
    place.unlock("orange");
    let client = place.client().await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    system.lock(true).await;
    place.wait("locked secrets", Place::is_locked).await;
    let bus = client.bus.clone();
    let request = tokio::spawn(async move { retrieve(&bus, "org.one").await });
    let end = Instant::now() + PATIENCE;
    loop {
        let face = Some("org.freedesktop.impl.portal.Request");
        let closed = client
            .bus
            .call_method(Some(PORTAL), HANDLE, face, "Close", &())
            .await;
        if closed.is_ok() {
            break;
        }
        assert!(Instant::now() < end);
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let answer = tokio::time::timeout(PATIENCE, request).await;
    assert_eq!(answer.unwrap().unwrap(), (1, vec![]));
    assert_eq!(place.asked(), "");
}

async fn settings<B>(bus: &Connection, name: &str, body: &B) -> zbus::Result<zbus::Message>
where
    B: serde::Serialize + zbus::DynamicType,
{
    let face = Some("org.zest.Settings1");
    bus.call_method(
        Some("org.zest.Secrets"),
        "/org/zest/Settings1",
        face,
        name,
        body,
    )
    .await
}

async fn described(bus: &Connection) -> serde_json::Value {
    let answer = settings(bus, "Describe", &()).await.unwrap();
    let text: String = answer.body().deserialize().unwrap();
    serde_json::from_str(&text).unwrap()
}

#[tokio::test]
async fn the_settings_page_changes_the_keyring() {
    let place = Place::new();
    let client = place.client().await;
    let bus = &client.bus;
    let state = async || {
        let description = described(bus).await;
        let note = &description["pages"][0]["groups"][0]["note"];
        note.as_str().unwrap().to_owned()
    };
    let act = async |action: &str| {
        let done = settings(bus, "Run", &(action,)).await;
        done.map(drop).map_err(|error| error.to_string())
    };
    assert!(state().await.starts_with("Not created yet"));
    assert!(act("password").await.unwrap_err().contains("no keyring"));
    place.will_answer("orange\n");
    act("unlock").await.unwrap();
    client.store(DEFAULT, "sam", "word").await.unwrap();
    assert!(state().await.starts_with("Unlocked. Entries: 1."));
    act("lock").await.unwrap();
    assert!(place.is_locked());

    place.will_answer("\n");
    assert!(act("password").await.unwrap_err().contains("not entered"));
    place.will_answer("apple\norange\npear\n");
    act("password").await.unwrap();
    assert!(place.is_locked());
    assert!(matches!(place.unlock("orange"), Reply::Failed(_)));
    assert_eq!(place.unlock("pear"), Reply::Done);

    place.will_answer("pear\n");
    act("recovery").await.unwrap();
    assert!(state().await.contains("Recovery key: yes"));
    let file = place.home().join("zestsecrets-recovery-key.txt");
    let mode = std::fs::metadata(&file).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o600);
    let page = std::fs::read_to_string(&file).unwrap();
    let secret = page.lines().find_map(recovery::read).unwrap();
    let key = place.control().open_slot(Kind::Recovery, &secret).unwrap();
    assert_eq!(place.ask(&Request::Open(key.unwrap())), Reply::Done);
    assert!(
        act("recovery")
            .await
            .unwrap_err()
            .contains("exists already")
    );
    assert_eq!(std::fs::read_to_string(&file).unwrap(), page);

    place.will_answer("plum\n");
    act("export").await.unwrap();
    let export = std::fs::read_dir(place.home())
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .find(|path| path.to_str().unwrap().contains("zestsecrets-export-"))
        .unwrap();
    let found = exchange::read(&std::fs::read(export).unwrap(), b"plum").unwrap();
    assert_eq!(*found[0].items[&1].secret, b"word");
    assert!(act("dance").await.is_err());
}

#[tokio::test]
async fn the_settings_page_changes_the_configuration() {
    let place = Place::new();
    let client = place.client().await;
    let bus = &client.bus;
    let mut changed = zbus::Proxy::new(
        bus,
        "org.zest.Secrets",
        "/org/zest/Settings1",
        "org.zest.Settings1",
    )
    .await
    .unwrap()
    .receive_signal("Changed")
    .await
    .unwrap();
    let apply = async |changes: &str| settings(bus, "Apply", &(changes,)).await;
    let value = async || {
        let description = described(bus).await;
        let groups = description["pages"][0]["groups"].clone();
        groups[2]["fields"][0]["value"].as_bool().unwrap()
    };
    assert!(!value().await);
    assert!(
        apply(r#"{"lock-with-screen": true, "other": 1}"#)
            .await
            .is_err()
    );
    assert!(!value().await);
    apply(r#"{"lock-with-screen": true}"#).await.unwrap();
    next(&mut changed).await;
    assert!(value().await);
    let file = place.home().join(".config/zestsecrets/config.toml");
    let text = std::fs::read_to_string(&file).unwrap();
    assert_eq!(text, "lock-with-screen = true\n");
    apply(r#"{"lock-with-screen": null}"#).await.unwrap();
    assert!(!value().await);
    place.configure("wrong = 1\n");
    place.reload();
    let end = Instant::now() + PATIENCE;
    while described(bus).await["problem"].is_null() {
        assert!(Instant::now() < end);
    }
}

#[tokio::test]
async fn keyrings_of_gnome_are_imported() {
    let place = Place::new();
    place.unlock("orange");
    let client = place.client().await;
    let groups = described(&client.bus).await["pages"][0]["groups"].clone();
    assert!(!groups.to_string().contains("import-gnome"));
    let folder = place.data().join("keyrings");
    std::fs::create_dir_all(&folder).unwrap();
    let keyring = "[keyring]\ndisplay-name=Login\n\n[1]\nitem-type=0\ndisplay-name=Mail\n\
        secret=word\nmtime=5\n\n[1:attribute0]\nname=user\ntype=string\nvalue=sam\n";
    std::fs::write(folder.join("login.keyring"), keyring).unwrap();
    let status = place.run(&["status"]);
    let status = String::from_utf8(status.stdout).unwrap();
    assert!(status.contains("import --gnome"), "{status}");
    settings(&client.bus, "Run", &("import-gnome",))
        .await
        .unwrap();
    let item = client.search("sam").await.0.remove(0);
    assert_eq!(client.read(&item).await.unwrap(), "word");
    let again = place.run(&["import", "--gnome"]);
    let report = String::from_utf8(again.stderr).unwrap();
    assert!(
        report.contains("added: 0") && report.contains("already: 1"),
        "{report}"
    );
}

#[tokio::test]
async fn the_entries_of_a_running_keyring_are_copied() {
    let mut other = Place::new();
    other.unlock("apple");
    let client = other.client().await;
    client.store(DEFAULT, "sam", "word").await.unwrap();
    client.store(DEFAULT, "alex", "wörd").await.unwrap();
    other.ask(&Request::Lock);
    other.will_answer("apple\n");
    let first = other.daemon.take();
    other.name = "two";
    other.start();
    assert!(!provides(&other));
    assert_eq!(other.unlock("orange"), Reply::Done);
    let copied = other.run(&["import", "--running"]);
    let report = String::from_utf8(copied.stderr).unwrap();
    assert!(report.contains("added: 2"), "{report}");
    let user = Attributes::from([("user".to_owned(), "alex".to_owned())]);
    let Reply::Secret(secret) = other.ask(&Request::Get(user)) else {
        panic!("{report}");
    };
    assert_eq!(*secret, "wörd".as_bytes());
    let mut first = first.unwrap();
    first.kill().unwrap();
    first.wait().unwrap();
    other.wait("the name", provides).await;
    let refused = other.run(&["import", "--running"]);
    let reason = String::from_utf8(refused.stderr).unwrap();
    assert!(reason.contains("no other keyring"), "{reason}");
}

#[tokio::test]
async fn copies_and_exports_are_used_from_the_command_line() {
    let mut place = Place::new();
    place.unlock("orange");
    let client = place.client().await;
    client.store(DEFAULT, "sam", "word").await.unwrap();
    let said = |output: Output| {
        assert!(output.status.success(), "{output:?}");
        String::from_utf8(output.stdout).unwrap()
    };
    let export = place.home().join("export.json");
    let words = ["export", "--plain", export.to_str().unwrap()];
    said(place.run(&words));
    assert!(!place.run(&words).status.success());
    assert!(std::fs::read_to_string(&export).unwrap().contains("word"));

    assert!(said(place.run(&["backups"])).contains("0 entries"));
    said(place.run(&["restore", "1"]));
    assert!(place.is_locked());
    place.unlock("orange");
    assert!(client.search("sam").await.0.is_empty());
    assert!(!place.run(&["restore", "9"]).status.success());
    said(place.run(&["import", export.to_str().unwrap()]));
    assert_eq!(client.search("sam").await.0.len(), 1);

    place.stop();
    let file = place.data().join("zestsecrets/secrets");
    std::fs::write(&file, "zestsecrets 2\nbroken").unwrap();
    place.start();
    let status = said(place.run(&["status"]));
    assert!(status.contains("damaged file: "), "{status}");
    assert!(status.contains("secrets: locked"), "{status}");
    assert_eq!(place.unlock("orange"), Reply::Done);
}

#[tokio::test]
async fn a_slot_opens_the_secrets_after_the_password_was_changed() {
    let place = Place::new();
    place.unlock("orange");
    let client = place.client().await;
    let item = client.store(DEFAULT, "sam", "word").await.unwrap();
    let control = place.control();
    let secret = new_key().unwrap();
    let key = control.door().unwrap().unwrap().lock.open(b"orange");
    let add = Request::AddSlot {
        key: key.unwrap(),
        kind: Kind::Login,
        public: public(&secret).to_vec(),
    };
    assert_eq!(place.ask(&add), Reply::Done);
    let changed = control.change_password(b"orange", b"pear", None);
    assert_eq!(changed.unwrap(), Reply::Done);
    place.ask(&Request::Lock);
    assert!(matches!(
        control.reopen(b"orange").unwrap(),
        Reply::Failed(_)
    ));
    let key = control.open_slot(Kind::Login, &secret).unwrap().unwrap();
    assert_eq!(place.ask(&Request::Open(key)), Reply::Done);
    assert_eq!(client.read(&item).await.unwrap(), "word");
}

#[tokio::test]
async fn a_lock_screen_never_creates_a_keyring() {
    let place = Place::new();
    let mut reopen = place
        .program()
        .args([
            "reopen",
            &getuid().as_raw().to_string(),
            &rustix::process::getgid().as_raw().to_string(),
        ])
        .stdin(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    std::io::Write::write_all(&mut reopen.stdin.take().unwrap(), b"orange").unwrap();
    assert!(!reopen.wait().unwrap().success());
    assert!(matches!(
        place.ask(&Request::Status),
        Reply::Status { door: None, .. }
    ));
    assert!(!place.data().join("zestsecrets/secrets").exists());
}

#[tokio::test]
async fn an_import_tells_what_it_changed() {
    let place = Place::new();
    place.unlock("orange");
    let client = place.client().await;
    let item = client.store(DEFAULT, "sam", "word").await.unwrap();
    let mut created = client.signals(LOGIN, "Collection", "ItemCreated").await;
    let mut changed = client.signals(LOGIN, "Collection", "ItemChanged").await;
    let entry = |user: &str| Item {
        label: "Mail".into(),
        attributes: Attributes::from([
            ("site".to_owned(), "mail".to_owned()),
            ("user".to_owned(), user.to_owned()),
        ]),
        secret: zeroize::Zeroizing::new(b"other".to_vec()),
        modified: u64::MAX,
        ..Item::default()
    };
    let collection = Collection {
        label: "Login".into(),
        items: exchange::numbered([entry("sam"), entry("alex")]),
        ..Collection::default()
    };
    let merged = place.ask(&Request::Import(vec![collection]));
    assert!(matches!(merged, Reply::Merged(merged) if (merged.added, merged.replaced) == (1, 1)));
    assert_eq!(told(&mut changed).await, item);
    assert_ne!(told(&mut created).await, item);
    assert_eq!(client.read(&item).await.unwrap(), "other");
}
