use crate::seal::{self, Key, Lock, Wrong, hex};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::fmt;
use std::fs::{DirBuilder, File, OpenOptions};
use std::io::{self, ErrorKind, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};
use zeroize::Zeroizing;

pub const LOGIN: &str = "login";
pub const DEFAULT: &str = "default";

const MAGIC: &[u8] = b"zestsecrets 1\n";

pub type Attributes = BTreeMap<String, String>;

#[derive(Debug)]
pub enum Failure {
    Locked,
    Missing,
    Exists,
    WrongPassword,
    Damaged,
    Io(io::Error),
}

impl fmt::Display for Failure {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Locked => write!(formatter, "the secrets are locked"),
            Self::Missing => write!(formatter, "not found"),
            Self::Exists => write!(formatter, "the secrets exist already"),
            Self::WrongPassword => write!(formatter, "wrong password"),
            Self::Damaged => write!(formatter, "the file is damaged"),
            Self::Io(error) => write!(formatter, "{error}"),
        }
    }
}

impl From<io::Error> for Failure {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

impl From<Wrong> for Failure {
    fn from(_: Wrong) -> Self {
        Self::Damaged
    }
}

#[derive(Serialize, Deserialize, Debug, Clone, Default, PartialEq, Eq)]
pub struct Item {
    pub label: String,
    pub attributes: Attributes,
    pub secret: Zeroizing<Vec<u8>>,
    pub content_type: String,
    pub created: u64,
    pub modified: u64,
}

#[derive(Serialize, Deserialize, Debug, Clone, Default, PartialEq, Eq)]
pub struct Collection {
    pub label: String,
    pub created: u64,
    pub modified: u64,
    pub items: BTreeMap<u64, Item>,
}

#[derive(Serialize, Deserialize, Debug, Clone, Default, PartialEq, Eq)]
pub struct Contents {
    pub next: u64,
    pub aliases: BTreeMap<String, String>,
    pub collections: BTreeMap<String, Collection>,
}

#[derive(Serialize, Deserialize, Debug, Clone, Default, PartialEq, Eq)]
pub struct Outline {
    #[serde(with = "hex")]
    salt: Vec<u8>,
    pub aliases: BTreeMap<String, String>,
    pub collections: BTreeMap<String, BTreeMap<u64, Vec<String>>>,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
struct Header {
    lock: Lock,
    #[serde(with = "hex")]
    nonce: Vec<u8>,
    outline: Outline,
}

struct Open {
    key: Key,
    contents: Contents,
}

pub struct Vault {
    file: PathBuf,
    lock: Option<Lock>,
    outline: Outline,
    open: Option<Open>,
}

pub fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |time| time.as_secs())
}

fn hash(salt: &[u8], name: &str, value: &str) -> String {
    let mut hash = Sha256::new();
    hash.update(salt);
    hash.update((name.len() as u64).to_le_bytes());
    hash.update(name);
    hash.update(value);
    hex::write(&hash.finalize()[..16])
}

fn matches(attributes: &Attributes, wanted: &Attributes) -> bool {
    wanted
        .iter()
        .all(|(name, value)| attributes.get(name) == Some(value))
}

impl Contents {
    fn new() -> Self {
        let time = now();
        let login = Collection {
            label: "Login".into(),
            created: time,
            modified: time,
            items: BTreeMap::new(),
        };
        Self {
            next: 1,
            aliases: BTreeMap::from([(DEFAULT.into(), LOGIN.into())]),
            collections: BTreeMap::from([(LOGIN.into(), login)]),
        }
    }

    fn outline(&self) -> io::Result<Outline> {
        let salt = seal::random::<16>()?.to_vec();
        let hashes = |item: &Item| {
            item.attributes
                .iter()
                .map(|(name, value)| hash(&salt, name, value))
                .collect()
        };
        let collections = self
            .collections
            .iter()
            .map(|(id, collection)| {
                let items = collection.items.iter();
                (
                    id.clone(),
                    items.map(|(id, item)| (*id, hashes(item))).collect(),
                )
            })
            .collect();
        Ok(Outline {
            collections,
            aliases: self.aliases.clone(),
            salt,
        })
    }
}

fn split(bytes: &[u8]) -> Option<(&[u8], &[u8])> {
    let rest = bytes.strip_prefix(MAGIC)?;
    let (length, rest) = rest.split_first_chunk::<4>()?;
    rest.split_at_checked(u32::from_le_bytes(*length) as usize)
}

impl Vault {
    pub fn load(file: &Path) -> Result<Self, Failure> {
        let mut vault = Self {
            file: file.to_owned(),
            lock: None,
            outline: Outline::default(),
            open: None,
        };
        if let Some((header, _)) = vault.read()? {
            vault.lock = Some(header.lock);
            vault.outline = header.outline;
        }
        Ok(vault)
    }

    fn bytes(&self) -> io::Result<Option<Vec<u8>>> {
        match std::fs::read(&self.file) {
            Ok(bytes) => Ok(Some(bytes)),
            Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error),
        }
    }

    fn read(&self) -> Result<Option<(Header, Vec<u8>)>, Failure> {
        let Some(bytes) = self.bytes()? else {
            return Ok(None);
        };
        let (header, _) = split(&bytes).ok_or(Failure::Damaged)?;
        let header = serde_json::from_slice(header).map_err(|_| Failure::Damaged)?;
        Ok(Some((header, bytes)))
    }

    pub fn exists(&self) -> bool {
        self.lock.is_some()
    }

    pub fn door(&self) -> Option<&Lock> {
        self.lock.as_ref()
    }

    pub fn is_locked(&self) -> bool {
        self.open.is_none()
    }

    pub fn outline(&self) -> &Outline {
        &self.outline
    }

    pub fn open(&mut self, key: &Key) -> Result<(), Failure> {
        let (header, bytes) = self.read()?.ok_or(Failure::Missing)?;
        let (bound, text) = split(&bytes).ok_or(Failure::Damaged)?;
        let text = seal::decrypt(key, &header.nonce, bound, text)?;
        let contents = serde_json::from_slice(&text).map_err(|_| Failure::Damaged)?;
        self.lock = Some(header.lock);
        self.outline = header.outline;
        self.open = Some(Open {
            key: key.clone(),
            contents,
        });
        Ok(())
    }

    pub fn create(&mut self, lock: Lock, key: Key) -> Result<(), Failure> {
        if self.read()?.is_some() {
            return Err(Failure::Exists);
        }
        let contents = Contents::new();
        self.store(lock, Open { key, contents })
    }

    pub fn unlock(&mut self, password: &[u8]) -> Result<(), Failure> {
        if let Some((header, _)) = self.read()? {
            let key = header.lock.open(password);
            return self.open(&key.map_err(|_| Failure::WrongPassword)?);
        }
        let (lock, key) = Lock::new(password)?;
        self.create(lock, key)
    }

    pub fn lock(&mut self) {
        self.open = None;
    }

    pub fn change_key(&mut self, old: &Key, lock: Lock, key: Key) -> Result<(), Failure> {
        let was_locked = self.is_locked();
        self.open(old)?;
        let contents = self.contents()?.clone();
        self.store(lock, Open { key, contents })?;
        if was_locked {
            self.lock();
        }
        Ok(())
    }

    fn store(&mut self, lock: Lock, open: Open) -> Result<(), Failure> {
        let nonce = seal::random::<24>()?;
        let header = Header {
            lock,
            nonce: nonce.to_vec(),
            outline: open.contents.outline()?,
        };
        let bound = serde_json::to_vec(&header).map_err(io::Error::from)?;
        let text = Zeroizing::new(serde_json::to_vec(&open.contents).map_err(io::Error::from)?);
        let length = u32::try_from(bound.len()).map_err(io::Error::other)?;
        let sealed = seal::encrypt(&open.key, &nonce, &bound, &text)?;
        write(
            &self.file,
            &[MAGIC, &length.to_le_bytes(), &bound, &sealed].concat(),
        )?;
        self.lock = Some(header.lock);
        self.outline = header.outline;
        self.open = Some(open);
        Ok(())
    }

    pub fn contents(&self) -> Result<&Contents, Failure> {
        self.open
            .as_ref()
            .map(|open| &open.contents)
            .ok_or(Failure::Locked)
    }

    pub fn edit<T>(
        &mut self,
        change: impl FnOnce(&mut Contents) -> Result<T, Failure>,
    ) -> Result<T, Failure> {
        let open = self.open.as_ref().ok_or(Failure::Locked)?;
        let lock = self.lock.clone().ok_or(Failure::Locked)?;
        let mut contents = open.contents.clone();
        let key = open.key.clone();
        let done = change(&mut contents)?;
        self.store(lock, Open { key, contents })?;
        Ok(done)
    }

    pub fn item(&self, collection: &str, id: u64) -> Result<&Item, Failure> {
        self.contents()?
            .collections
            .get(collection)
            .and_then(|collection| collection.items.get(&id))
            .ok_or(Failure::Missing)
    }

    pub fn has_item(&self, collection: &str, id: u64) -> bool {
        self.outline
            .collections
            .get(collection)
            .is_some_and(|items| items.contains_key(&id))
    }

    pub fn search(&self, wanted: &Attributes) -> Vec<(String, u64)> {
        if let Ok(contents) = self.contents() {
            return contents
                .collections
                .iter()
                .flat_map(|(name, collection)| {
                    let found = collection.items.iter();
                    found
                        .filter(|(_, item)| matches(&item.attributes, wanted))
                        .map(|(id, _)| (name.clone(), *id))
                })
                .collect();
        }
        let hashes: Vec<String> = wanted
            .iter()
            .map(|(name, value)| hash(&self.outline.salt, name, value))
            .collect();
        self.outline
            .collections
            .iter()
            .flat_map(|(name, items)| {
                items
                    .iter()
                    .filter(|(_, found)| hashes.iter().all(|hash| found.contains(hash)))
                    .map(|(id, _)| (name.clone(), *id))
            })
            .collect()
    }

    pub fn put(&mut self, collection: &str, item: Item, replace: bool) -> Result<Put, Failure> {
        self.edit(|contents| {
            let next = contents.next;
            let target = contents
                .collections
                .get_mut(collection)
                .ok_or(Failure::Missing)?;
            target.modified = item.modified;
            let old = target
                .items
                .iter_mut()
                .find(|(_, old)| replace && old.attributes == item.attributes);
            if let Some((id, old)) = old {
                let created = old.created;
                *old = Item { created, ..item };
                return Ok(Put {
                    id: *id,
                    is_new: false,
                });
            }
            target.items.insert(next, item);
            contents.next += 1;
            Ok(Put {
                id: next,
                is_new: true,
            })
        })
    }

    pub fn change_item(
        &mut self,
        collection: &str,
        id: u64,
        change: impl FnOnce(&mut Item),
    ) -> Result<(), Failure> {
        self.edit(|contents| {
            let item = contents
                .collections
                .get_mut(collection)
                .and_then(|collection| collection.items.get_mut(&id))
                .ok_or(Failure::Missing)?;
            change(item);
            item.modified = now();
            Ok(())
        })
    }

    pub fn remove_item(&mut self, collection: &str, id: u64) -> Result<(), Failure> {
        self.edit(|contents| {
            let collection = contents
                .collections
                .get_mut(collection)
                .ok_or(Failure::Missing)?;
            collection.modified = now();
            collection
                .items
                .remove(&id)
                .map(drop)
                .ok_or(Failure::Missing)
        })
    }

    pub fn add_collection(&mut self, label: &str, alias: &str) -> Result<Put<String>, Failure> {
        self.edit(|contents| {
            if let Some(id) = contents.aliases.get(alias)
                && contents.collections.contains_key(id)
            {
                return Ok(Put {
                    id: id.clone(),
                    is_new: false,
                });
            }
            let id = format!("c{}", contents.next);
            contents.next += 1;
            let time = now();
            let collection = Collection {
                label: label.to_owned(),
                created: time,
                modified: time,
                items: BTreeMap::new(),
            };
            contents.collections.insert(id.clone(), collection);
            if !alias.is_empty() {
                contents.aliases.insert(alias.to_owned(), id.clone());
            }
            Ok(Put { id, is_new: true })
        })
    }

    pub fn remove_collection(&mut self, id: &str) -> Result<(), Failure> {
        self.edit(|contents| {
            contents.aliases.retain(|_, target| target != id);
            contents
                .collections
                .remove(id)
                .map(drop)
                .ok_or(Failure::Missing)
        })
    }

    pub fn set_alias(&mut self, alias: &str, id: Option<&str>) -> Result<(), Failure> {
        self.edit(|contents| {
            match id {
                Some(id) if contents.collections.contains_key(id) => {
                    contents.aliases.insert(alias.to_owned(), id.to_owned());
                }
                Some(_) => return Err(Failure::Missing),
                None => {
                    contents.aliases.remove(alias);
                }
            }
            Ok(())
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Put<T = u64> {
    pub id: T,
    pub is_new: bool,
}

fn write(file: &Path, bytes: &[u8]) -> io::Result<()> {
    let folder = file
        .parent()
        .ok_or_else(|| io::Error::from(ErrorKind::InvalidFilename))?;
    DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(folder)?;
    let part = file.with_extension("part");
    let mut target = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(&part)?;
    target.write_all(bytes)?;
    target.sync_all()?;
    std::fs::rename(&part, file)?;
    File::open(folder)?.sync_all()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    fn attributes(pairs: &[(&str, &str)]) -> Attributes {
        pairs
            .iter()
            .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
            .collect()
    }

    fn item(label: &str, pairs: &[(&str, &str)], secret: &str) -> Item {
        Item {
            label: label.into(),
            attributes: attributes(pairs),
            secret: Zeroizing::new(secret.into()),
            ..Item::default()
        }
    }

    fn filled(folder: &Path) -> Vault {
        let mut vault = Vault::load(&folder.join("data/secrets")).unwrap();
        vault.unlock(b"orange").unwrap();
        let mail = item("Mail", &[("site", "mail"), ("user", "sam")], "hidden-word");
        vault.put(LOGIN, mail, true).unwrap();
        vault
    }

    #[test]
    fn what_is_kept_is_found_again_with_the_password() {
        let folder = tempfile::tempdir().unwrap();
        drop(filled(folder.path()));
        let mut vault = Vault::load(&folder.path().join("data/secrets")).unwrap();
        assert!(vault.exists() && vault.is_locked());
        assert!(matches!(
            vault.unlock(b"apple"),
            Err(Failure::WrongPassword)
        ));
        assert!(vault.is_locked());
        vault.unlock(b"orange").unwrap();
        assert_eq!(**vault.item(LOGIN, 1).unwrap().secret, *b"hidden-word");
    }

    #[test]
    fn the_file_shows_neither_secrets_nor_labels_nor_attributes() {
        let folder = tempfile::tempdir().unwrap();
        drop(filled(folder.path()));
        let file = folder.path().join("data/secrets");
        let bytes = std::fs::read(&file).unwrap();
        for word in ["hidden-word", "Mail", "site", "sam", "orange"] {
            assert!(
                !bytes
                    .windows(word.len())
                    .any(|part| part == word.as_bytes()),
                "{word}"
            );
        }
        let mode = |path: &Path| std::fs::metadata(path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&file), 0o600);
        assert_eq!(mode(file.parent().unwrap()), 0o700);
    }

    #[test]
    fn a_locked_vault_finds_items_but_does_not_show_them() {
        let folder = tempfile::tempdir().unwrap();
        let mut vault = filled(folder.path());
        vault.lock();
        let found = vault.search(&attributes(&[("site", "mail")]));
        assert_eq!(found, [(LOGIN.to_owned(), 1)]);
        assert!(vault.search(&attributes(&[("site", "bank")])).is_empty());
        assert!(matches!(vault.item(LOGIN, 1), Err(Failure::Locked)));
        assert!(matches!(vault.remove_item(LOGIN, 1), Err(Failure::Locked)));
    }

    #[test]
    fn an_item_with_the_same_attributes_is_replaced_only_when_asked() {
        let folder = tempfile::tempdir().unwrap();
        let mut vault = filled(folder.path());
        let new = || item("Mail 2", &[("site", "mail"), ("user", "sam")], "new");
        let put = vault.put(LOGIN, new(), true).unwrap();
        assert_eq!((put.id, put.is_new), (1, false));
        let put = vault.put(LOGIN, new(), false).unwrap();
        assert_eq!((put.id, put.is_new), (2, true));
        vault.remove_item(LOGIN, 2).unwrap();
        assert_eq!(vault.put(LOGIN, new(), false).unwrap().id, 3);
    }

    #[test]
    fn the_password_can_be_changed() {
        let folder = tempfile::tempdir().unwrap();
        let mut vault = filled(folder.path());
        vault.lock();
        let old = vault.door().unwrap().open(b"orange").unwrap();
        let (lock, new) = Lock::new(b"pear").unwrap();
        assert!(vault.change_key(&new, lock.clone(), new.clone()).is_err());
        vault.change_key(&old, lock, new).unwrap();
        assert!(vault.is_locked());
        assert!(matches!(vault.open(&old), Err(Failure::Damaged)));
        assert!(matches!(
            vault.unlock(b"orange"),
            Err(Failure::WrongPassword)
        ));
        vault.unlock(b"pear").unwrap();
        assert_eq!(vault.item(LOGIN, 1).unwrap().label, "Mail");
    }

    #[test]
    fn a_changed_file_is_refused() {
        let folder = tempfile::tempdir().unwrap();
        drop(filled(folder.path()));
        let file = folder.path().join("data/secrets");
        let text = String::from_utf8_lossy(&std::fs::read(&file).unwrap()).into_owned();
        assert!(text.contains("\"default\""));
        let mut bytes = std::fs::read(&file).unwrap();
        let at = bytes.windows(9).position(|part| part == b"\"default\"");
        bytes[at.unwrap() + 1] = b'D';
        std::fs::write(&file, &bytes).unwrap();
        let mut vault = Vault::load(&file).unwrap();
        assert!(matches!(vault.unlock(b"orange"), Err(Failure::Damaged)));
        std::fs::write(&file, "something else").unwrap();
        assert!(matches!(Vault::load(&file), Err(Failure::Damaged)));
        assert_eq!(std::fs::read(&file).unwrap(), b"something else");
    }

    #[test]
    fn an_empty_password_is_refused() {
        let folder = tempfile::tempdir().unwrap();
        let mut vault = Vault::load(&folder.path().join("secrets")).unwrap();
        assert!(vault.unlock(b"").is_err());
        assert!(!vault.exists());
        vault.unlock(b"orange").unwrap();
        let (lock, key) = Lock::new(b"pear").unwrap();
        assert!(matches!(vault.create(lock, key), Err(Failure::Exists)));
    }

    #[test]
    fn collections_are_added_and_removed() {
        let folder = tempfile::tempdir().unwrap();
        let mut vault = filled(folder.path());
        assert!(!vault.add_collection("Any", DEFAULT).unwrap().is_new);
        let work = vault.add_collection("Work", "work").unwrap();
        assert!(work.is_new);
        assert_eq!(vault.outline().aliases["work"], work.id);
        vault.remove_collection(&work.id).unwrap();
        assert!(!vault.outline().aliases.contains_key("work"));
        assert!(matches!(
            vault.set_alias("work", Some("none")),
            Err(Failure::Missing)
        ));
    }
}
