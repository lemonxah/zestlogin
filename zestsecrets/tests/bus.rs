use futures_util::StreamExt;
use std::collections::HashMap;
use std::io::{BufRead, BufReader};
use std::os::fd::OwnedFd;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixListener;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};
use zbus::{Connection, OwnedObjectPath, OwnedVariant, Variant, connection::Builder};
use zestsecrets::control::{Client as Control, Reply, Request};
use zestsecrets::transport::{ENCRYPTED, Offer, PLAIN, Transport};
use zestsecrets::vault::Attributes;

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
        }
    }

    fn new() -> Self {
        let mut place = Self::empty();
        place.start();
        place
    }

    fn socket(&self) -> PathBuf {
        self.folder.path().join("socket")
    }

    fn start(&mut self) {
        let _ = std::fs::remove_file(self.socket());
        let listener = UnixListener::bind(self.socket()).unwrap();
        let daemon = Command::new(env!("CARGO_BIN_EXE_zestsecrets"))
            .arg("serve")
            .env("DBUS_SESSION_BUS_ADDRESS", &self.address)
            .env("XDG_DATA_HOME", self.folder.path().join("data"))
            .env("ZESTSECRETS_PINENTRY", self.folder.path().join("pinentry"))
            .env("ANSWERS", self.folder.path().join("answers"))
            .stdin(OwnedFd::from(listener))
            .spawn()
            .unwrap();
        self.daemon = Some(daemon);
        let end = Instant::now() + PATIENCE;
        while matches!(self.ask(&Request::Status), Reply::Failed(_)) {
            assert!(Instant::now() < end);
        }
    }

    fn stop(&mut self) {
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
        std::fs::read_to_string(self.folder.path().join("answers.asked")).unwrap()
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
        let proxy = zbus::Proxy::new(
            &self.bus,
            NAME,
            prompt.as_str(),
            "org.freedesktop.Secret.Prompt",
        )
        .await
        .unwrap();
        let mut completed = proxy.receive_signal("Completed").await.unwrap();
        proxy.call_method("Prompt", &("",)).await.unwrap();
        let signal = tokio::time::timeout(PATIENCE, completed.next())
            .await
            .unwrap()
            .unwrap();
        let (dismissed, found): (bool, OwnedVariant) = signal.body().deserialize().unwrap();
        (dismissed, Vec::try_from(found).unwrap())
    }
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

#[tokio::test]
async fn another_keyring_is_not_pushed_aside() {
    let mut place = Place::empty();
    let other = Builder::address(place.address.as_str())
        .name(NAME)
        .build()
        .await
        .unwrap();
    place.start();
    let provides = |place: &Place| match place.ask(&Request::Status) {
        Reply::Status { provider, .. } => provider,
        reply => panic!("{reply:?}"),
    };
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
