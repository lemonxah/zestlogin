use crate::bus::{NAME, SERVICE, Secret};
use crate::exchange::numbered;
use crate::transport::{ENCRYPTED, Offer, PLAIN, Transport};
use crate::vault::{Attributes, Collection, Item};
use futures_util::StreamExt;
use std::collections::HashMap;
use zbus::{Connection, OwnedObjectPath, OwnedVariant, Proxy, Variant};

const FACE: &str = "org.freedesktop.Secret";

fn text(error: impl ToString) -> String {
    error.to_string()
}

struct Other {
    bus: Connection,
    session: OwnedObjectPath,
    transport: Transport,
}

async fn proxy<'a>(bus: &Connection, path: &'a str, face: &str) -> zbus::Result<Proxy<'a>> {
    zbus::proxy::Builder::new(bus)
        .destination(NAME)
        .path(path)
        .interface(format!("{FACE}.{face}"))
        .cache_properties(zbus::proxy::CacheProperties::No)
        .build()
        .await
}

impl Other {
    async fn meet(bus: Connection) -> Result<Self, String> {
        let service = proxy(&bus, SERVICE, "Service").await.map_err(text)?;
        let offer = Offer::new().map_err(text)?;
        let input = Variant::from(offer.public.clone());
        let answer = service.call("OpenSession", &(ENCRYPTED, input)).await;
        let (session, transport) = if let Ok(answer) = answer {
            let (theirs, session): (OwnedVariant, OwnedObjectPath) = answer;
            let theirs = Vec::<u8>::try_from(theirs).map_err(text)?;
            let transport = offer.accept(&theirs);
            (session, transport.ok_or("the other key is not usable")?)
        } else {
            let (_, session): (OwnedVariant, OwnedObjectPath) = service
                .call("OpenSession", &(PLAIN, Variant::from("")))
                .await
                .map_err(text)?;
            (session, Transport::Plain)
        };
        Ok(Self {
            bus,
            session,
            transport,
        })
    }

    async fn unlock(&self, objects: &[OwnedObjectPath]) -> Result<(), String> {
        let service = proxy(&self.bus, SERVICE, "Service").await.map_err(text)?;
        let (_, prompt): (Vec<OwnedObjectPath>, OwnedObjectPath) =
            service.call("Unlock", &(objects,)).await.map_err(text)?;
        if prompt.as_str() == "/" {
            return Ok(());
        }
        let prompt = proxy(&self.bus, prompt.as_str(), "Prompt")
            .await
            .map_err(text)?;
        let mut completed = prompt.receive_signal("Completed").await.map_err(text)?;
        prompt.call_method("Prompt", &("",)).await.map_err(text)?;
        let answer = completed
            .next()
            .await
            .ok_or("the other keyring has ended")?;
        let (dismissed, _): (bool, OwnedVariant) = answer.body().deserialize().map_err(text)?;
        if dismissed {
            return Err("the other keyring was not unlocked".into());
        }
        Ok(())
    }

    async fn item(&self, path: &OwnedObjectPath) -> zbus::Result<Item> {
        let item = proxy(&self.bus, path.as_str(), "Item").await?;
        let (secret,): (Secret,) = item.call("GetSecret", &(&self.session,)).await?;
        let value = self.transport.unwrap(&secret.parameters, &secret.value);
        let value = value.ok_or_else(|| zbus::Error::Failure("a secret cannot be read".into()))?;
        let attributes: HashMap<String, String> = item.get_property("Attributes").await?;
        Ok(Item {
            label: item.get_property("Label").await?,
            attributes: attributes.into_iter().collect::<Attributes>(),
            secret: value,
            content_type: secret.content_type,
            created: item.get_property("Created").await.unwrap_or_default(),
            modified: item.get_property("Modified").await.unwrap_or_default(),
        })
    }

    async fn collection(&self, path: &OwnedObjectPath) -> Result<Collection, String> {
        let collection = proxy(&self.bus, path.as_str(), "Collection")
            .await
            .map_err(text)?;
        let label: String = collection.get_property("Label").await.map_err(text)?;
        let paths: Vec<OwnedObjectPath> = collection.get_property("Items").await.map_err(text)?;
        let mut items = Vec::new();
        for path in &paths {
            match self.item(path).await {
                Ok(item) => items.push(item),
                Err(error) => eprintln!("zestsecrets: {path} is not copied: {error}"),
            }
        }
        Ok(Collection {
            label,
            created: collection.get_property("Created").await.unwrap_or_default(),
            modified: collection
                .get_property("Modified")
                .await
                .unwrap_or_default(),
            items: numbered(items),
        })
    }
}

async fn collect() -> Result<Vec<Collection>, String> {
    let bus = Connection::session().await.map_err(text)?;
    let other = Other::meet(bus)
        .await
        .map_err(|error| format!("no other keyring answers: {error}"))?;
    let service = proxy(&other.bus, SERVICE, "Service").await.map_err(text)?;
    let paths: Vec<OwnedObjectPath> = service.get_property("Collections").await.map_err(text)?;
    let mut found = Vec::new();
    for path in paths {
        let unlocked = other.unlock(std::slice::from_ref(&path)).await;
        match unlocked {
            Ok(()) => found.push(other.collection(&path).await?),
            Err(error) => eprintln!("zestsecrets: {path} is not copied: {error}"),
        }
    }
    Ok(found)
}

pub fn read() -> Result<Vec<Collection>, String> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(text)?
        .block_on(collect())
}
