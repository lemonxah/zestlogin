use crate::backup::{self, Keep, Kept};
use crate::seal::{self, Key, Lock, Prepared, Wrong, hex};
use crate::slot::{Kind, Slot};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::fs::{DirBuilder, File, OpenOptions};
use std::io::{self, ErrorKind, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};
use zeroize::Zeroizing;

pub const LOGIN: &str = "login";
pub const DEFAULT: &str = "default";

const FAMILY: &[u8] = b"zestsecrets ";
const FIRST: &[u8] = b"zestsecrets 1\n";
const SECOND: &[u8] = b"zestsecrets 2\n";
const DAMAGED: &str = "damaged-";
const PORTAL_SCHEMA: &str = "org.freedesktop.portal.Secret";

pub type Attributes = BTreeMap<String, String>;

#[derive(Debug)]
pub enum Failure {
    Locked,
    Missing,
    Exists,
    WrongPassword,
    Damaged,
    Newer,
    Io(io::Error),
}

impl fmt::Display for Failure {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Locked => write!(formatter, "the secrets are locked"),
            Self::Missing => write!(formatter, "not found"),
            Self::Exists => write!(formatter, "the secrets exist already"),
            Self::WrongPassword => write!(formatter, "wrong password"),
            Self::Damaged => write!(formatter, "the file is damaged or was changed"),
            Self::Newer => write!(formatter, "the file is from a newer version of zestsecrets"),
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

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct Door {
    pub lock: Lock,
    #[serde(default)]
    pub slots: Vec<Slot>,
    #[serde(default)]
    pub follows: bool,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
struct Header {
    #[serde(flatten)]
    door: Door,
    #[serde(with = "hex")]
    nonce: Vec<u8>,
    outline: Outline,
}

struct Parsed {
    header: Header,
    bound: Vec<u8>,
    text: Vec<u8>,
    is_first: bool,
}

struct Open {
    key: Key,
    contents: Contents,
}

#[derive(Serialize, Deserialize, Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Merged {
    pub added: usize,
    pub replaced: usize,
    pub skipped: usize,
}

pub struct Vault {
    file: PathBuf,
    door: Option<Door>,
    outline: Outline,
    open: Option<Open>,
    expected: Option<Prepared>,
    touched: BTreeSet<(String, Option<u64>)>,
    problem: Option<String>,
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

    fn merge(
        &mut self,
        from: Collection,
        merged: &mut Merged,
        touched: &mut BTreeSet<(String, Option<u64>)>,
    ) {
        if from.items.is_empty() {
            return;
        }
        let label = from.label.to_lowercase();
        let known = self
            .collections
            .iter()
            .find(|(_, collection)| collection.label.to_lowercase() == label)
            .map(|(id, _)| id.clone());
        let id = known.unwrap_or_else(|| {
            let id = format!("c{}", self.next);
            self.next += 1;
            let collection = Collection {
                items: BTreeMap::new(),
                ..from.clone()
            };
            self.collections.insert(id.clone(), collection);
            id
        });
        let Some(target) = self.collections.get_mut(&id) else {
            return;
        };
        let first_new = self.next;
        for item in from.items.into_values() {
            let is_same = |old: &Item| {
                old.attributes == item.attributes
                    && (!item.attributes.is_empty() || old.label == item.label)
            };
            let mut same: Vec<(&u64, &mut Item)> = target
                .items
                .range_mut(..first_new)
                .filter(|(_, old)| is_same(old))
                .collect();
            if same.iter().any(|(_, old)| old.secret == item.secret) {
                merged.skipped += 1;
                continue;
            }
            same.sort_by_key(|(_, old)| old.modified);
            match same.pop() {
                Some((place, old)) if old.modified < item.modified => {
                    *old = item;
                    touched.insert((id.clone(), Some(*place)));
                    merged.replaced += 1;
                }
                Some(_) => merged.skipped += 1,
                None => {
                    target.items.insert(self.next, item);
                    self.next += 1;
                    merged.added += 1;
                }
            }
        }
    }
}

fn parse(bytes: &[u8]) -> Result<Parsed, Failure> {
    let is_first = bytes.starts_with(FIRST);
    let body = if let Some(body) = bytes.strip_prefix(FIRST) {
        body
    } else if let Some(rest) = bytes.strip_prefix(SECOND) {
        let (sum, body) = rest.split_first_chunk::<32>().ok_or(Failure::Damaged)?;
        if Sha256::digest(body)[..] != sum[..] {
            return Err(Failure::Damaged);
        }
        body
    } else if bytes
        .strip_prefix(FAMILY)
        .and_then(<[u8]>::first)
        .is_some_and(|digit| (b'3'..=b'9').contains(digit))
    {
        return Err(Failure::Newer);
    } else {
        return Err(Failure::Damaged);
    };
    let (length, rest) = body.split_first_chunk::<4>().ok_or(Failure::Damaged)?;
    let length = u32::from_le_bytes(*length) as usize;
    let (header, text) = rest.split_at_checked(length).ok_or(Failure::Damaged)?;
    let (unreadable, bound) = if is_first {
        (Failure::Damaged, header.to_vec())
    } else {
        (Failure::Newer, [SECOND, header].concat())
    };
    Ok(Parsed {
        header: serde_json::from_slice(header).map_err(|_| unreadable)?,
        bound,
        text: text.to_vec(),
        is_first,
    })
}

impl Parsed {
    fn contents(&self, key: &Key) -> Result<Contents, Failure> {
        let text = seal::decrypt(key, &self.header.nonce, &self.bound, &self.text)?;
        serde_json::from_slice(&text).map_err(|_| Failure::Damaged)
    }
}

fn pack(door: &Door, open: &Open) -> io::Result<(Vec<u8>, Outline)> {
    let nonce = seal::random::<24>()?;
    let header = Header {
        door: door.clone(),
        nonce: nonce.to_vec(),
        outline: open.contents.outline()?,
    };
    let head = serde_json::to_vec(&header)?;
    let text = Zeroizing::new(serde_json::to_vec(&open.contents)?);
    let length = u32::try_from(head.len()).map_err(io::Error::other)?;
    let sealed = seal::encrypt(&open.key, &nonce, &[SECOND, &head].concat(), &text)
        .map_err(|_| io::Error::other("the secrets cannot be encrypted"))?;
    let body = [&length.to_le_bytes(), head.as_slice(), &sealed].concat();
    let bytes = [SECOND, &Sha256::digest(&body)[..], &body].concat();
    Ok((bytes, header.outline))
}

pub fn is_vault(bytes: &[u8]) -> bool {
    bytes.starts_with(FAMILY)
}

pub fn write_apart(contents: Contents, password: &[u8]) -> io::Result<Vec<u8>> {
    let (lock, key) = Lock::new(password)?;
    let door = Door {
        lock,
        slots: Vec::new(),
        follows: false,
    };
    Ok(pack(&door, &Open { key, contents })?.0)
}

pub fn read_apart(bytes: &[u8], password: &[u8]) -> Result<Contents, Failure> {
    let parsed = parse(bytes)?;
    let key = parsed.header.door.lock.open(password);
    parsed.contents(&key.map_err(|_| Failure::WrongPassword)?)
}

fn entries(outline: &Outline) -> usize {
    outline.collections.values().map(BTreeMap::len).sum()
}

impl Vault {
    pub fn load(file: &Path) -> Self {
        let mut vault = Self {
            file: file.to_owned(),
            door: None,
            outline: Outline::default(),
            open: None,
            expected: None,
            touched: BTreeSet::new(),
            problem: None,
        };
        vault.refresh();
        if let Some(problem) = &vault.problem {
            eprintln!("zestsecrets: {}: {problem}", file.display());
        }
        vault
    }

    pub fn refresh(&mut self) {
        if self.open.is_some() {
            return;
        }
        let found = self.read();
        self.problem = found.as_ref().err().map(ToString::to_string);
        self.adopt(found.ok().flatten().map(|parsed| parsed.header));
    }

    fn adopt(&mut self, header: Option<Header>) {
        let (door, outline) = header.map(|header| (header.door, header.outline)).unzip();
        self.door = door;
        self.outline = outline.unwrap_or_default();
    }

    fn bytes(&self) -> io::Result<Option<Vec<u8>>> {
        match std::fs::read(&self.file) {
            Ok(bytes) => Ok(Some(bytes)),
            Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error),
        }
    }

    fn read(&self) -> Result<Option<Parsed>, Failure> {
        let Some(bytes) = self.bytes()? else {
            return Ok(None);
        };
        match parse(&bytes) {
            Err(Failure::Damaged) => {
                let copy = self.usable_copy(|_| true)?;
                self.put_aside(copy.as_ref())?;
                Ok(copy.map(|(_, _, parsed)| parsed))
            }
            parsed => parsed.map(Some),
        }
    }

    fn folder(&self) -> PathBuf {
        self.file.with_file_name("backup")
    }

    fn usable_copy(
        &self,
        is_wanted: impl Fn(&Parsed) -> bool,
    ) -> io::Result<Option<(Kept, Vec<u8>, Parsed)>> {
        for copy in backup::list(&self.folder())? {
            let bytes = std::fs::read(&copy.file)?;
            if let Ok(parsed) = parse(&bytes)
                && is_wanted(&parsed)
            {
                return Ok(Some((copy, bytes, parsed)));
            }
        }
        Ok(None)
    }

    fn put_aside(&self, copy: Option<&(Kept, Vec<u8>, Parsed)>) -> io::Result<()> {
        let aside = (now()..)
            .map(|time| self.file.with_file_name(format!("{DAMAGED}{time}")))
            .find(|aside| !aside.exists())
            .unwrap_or_else(|| self.file.with_file_name(DAMAGED));
        std::fs::rename(&self.file, &aside)?;
        let kept = format!(
            "zestsecrets: {} was damaged and is kept as {}",
            self.file.display(),
            aside.display()
        );
        if let Some((copy, bytes, _)) = copy {
            write(&self.file, bytes)?;
            eprintln!("{kept}. The copy {} is used", copy.file.display());
        } else {
            eprintln!("{kept}. There is no copy that can be used");
        }
        Ok(())
    }

    pub fn damaged(&self) -> Vec<PathBuf> {
        let entries = self.file.parent().and_then(|folder| folder.read_dir().ok());
        let mut found: Vec<PathBuf> = entries
            .into_iter()
            .flatten()
            .flatten()
            .filter(|entry| entry.file_name().to_string_lossy().starts_with(DAMAGED))
            .map(|entry| entry.path())
            .collect();
        found.sort();
        found
    }

    pub fn copies(&self) -> io::Result<Vec<(u64, Option<usize>)>> {
        let copies = backup::list(&self.folder())?;
        let count = |copy: Kept| {
            let bytes = std::fs::read(&copy.file).ok();
            let parsed = bytes.and_then(|bytes| parse(&bytes).ok());
            let count = parsed.map(|parsed| entries(&parsed.header.outline));
            (copy.time, count)
        };
        Ok(copies.into_iter().map(count).collect())
    }

    pub fn restore(&mut self, time: u64) -> Result<(), Failure> {
        let copies = backup::list(&self.folder())?;
        let copy = copies.iter().find(|copy| copy.time == time);
        let bytes = std::fs::read(&copy.ok_or(Failure::Missing)?.file)?;
        parse(&bytes)?;
        self.keep(Keep::Always)?;
        write(&self.file, &bytes)?;
        self.lock();
        self.expected = None;
        self.refresh();
        Ok(())
    }

    pub fn exists(&self) -> bool {
        self.door.is_some()
    }

    pub fn door(&self) -> Option<&Door> {
        self.door.as_ref()
    }

    pub fn problem(&self) -> Option<&str> {
        self.problem.as_deref()
    }

    pub fn is_locked(&self) -> bool {
        self.open.is_none()
    }

    pub fn outline(&self) -> &Outline {
        &self.outline
    }

    pub fn entries(&self) -> usize {
        entries(&self.outline)
    }

    pub fn touched(&mut self) -> BTreeSet<(String, Option<u64>)> {
        std::mem::take(&mut self.touched)
    }

    pub fn open(&mut self, key: &Key) -> Result<(), Failure> {
        let mut parsed = self.read()?.ok_or(Failure::Missing)?;
        let mut contents = parsed.contents(key);
        if contents.is_err() && parsed.is_first {
            let copy = self.usable_copy(|copy| copy.contents(key).is_ok())?;
            if copy.is_some() {
                self.put_aside(copy.as_ref())?;
            }
            if let Some((_, _, copy)) = copy {
                contents = copy.contents(key);
                parsed = copy;
            }
        }
        let contents = contents?;
        self.problem = None;
        self.adopt(Some(parsed.header));
        self.open = Some(Open {
            key: key.clone(),
            contents,
        });
        if let Err(error) = self.follow_the_login() {
            eprintln!("zestsecrets: the new login password is not used: {error}");
        }
        Ok(())
    }

    fn follow_the_login(&mut self) -> Result<(), Failure> {
        let Some(open) = &self.open else {
            return Ok(());
        };
        let contents = open.contents.clone();
        let Some(prepared) = self.expected.take() else {
            return Ok(());
        };
        let (lock, key) = prepared.close()?;
        self.store_anew(lock, Open { key, contents }, None)
    }

    pub fn expect(&mut self, prepared: Option<Prepared>) -> Result<(), Failure> {
        if prepared.is_some() && !self.door().is_some_and(|door| door.follows) {
            return Err(Failure::WrongPassword);
        }
        self.expected = prepared;
        self.follow_the_login()
    }

    pub fn expects(&self) -> bool {
        self.expected.is_some()
    }

    pub fn create(&mut self, lock: Lock, key: Key) -> Result<(), Failure> {
        if self.read()?.is_some() {
            return Err(Failure::Exists);
        }
        let contents = Contents::new();
        let door = Door {
            lock,
            slots: Vec::new(),
            follows: false,
        };
        self.store(door, Open { key, contents }, Keep::Daily)
    }

    pub fn unlock(&mut self, password: &[u8]) -> Result<(), Failure> {
        if let Some(parsed) = self.read()? {
            let key = parsed.header.door.lock.open(password);
            return self.open(&key.map_err(|_| Failure::WrongPassword)?);
        }
        let (lock, key) = Lock::new(password)?;
        self.create(lock, key)
    }

    pub fn lock(&mut self) {
        self.open = None;
    }

    fn with_key<T>(
        &mut self,
        key: &Key,
        work: impl FnOnce(&mut Self) -> Result<T, Failure>,
    ) -> Result<T, Failure> {
        let was_locked = self.is_locked();
        self.open(key)?;
        let done = work(self);
        if was_locked {
            self.lock();
        }
        done
    }

    pub fn change_key(
        &mut self,
        old: &Key,
        lock: Lock,
        key: Key,
        follows: Option<bool>,
    ) -> Result<(), Failure> {
        self.expected = None;
        self.with_key(old, |vault| {
            let contents = vault.contents()?.clone();
            vault.store_anew(lock, Open { key, contents }, follows)
        })
    }

    fn store_anew(&mut self, lock: Lock, open: Open, follows: Option<bool>) -> Result<(), Failure> {
        let old = self.door.as_ref().ok_or(Failure::Missing)?;
        let slots: io::Result<_> = old
            .slots
            .iter()
            .map(|slot| slot.closed_again(&open.key))
            .collect();
        let door = Door {
            lock,
            slots: slots?,
            follows: follows.unwrap_or(old.follows),
        };
        self.store(door, open, Keep::Always)
    }

    pub fn follow(&mut self, follows: bool) -> Result<(), Failure> {
        self.change_door(|door, _| {
            let is_new = door.follows != follows;
            door.follows = follows;
            Ok(is_new)
        })
    }

    pub fn add_slot(&mut self, key: &Key, kind: Kind, public: &[u8]) -> Result<(), Failure> {
        self.with_key(key, |vault| {
            vault.change_door(|door, key| {
                let slot = Slot::new(kind, public, key)?;
                door.slots.retain(|slot| slot.kind != kind);
                door.slots.push(slot);
                Ok(true)
            })
        })
    }

    pub fn remove_slot(&mut self, kind: Kind) -> Result<(), Failure> {
        self.change_door(|door, _| {
            let before = door.slots.len();
            door.slots.retain(|slot| slot.kind != kind);
            Ok(door.slots.len() != before)
        })
    }

    fn change_door(
        &mut self,
        change: impl FnOnce(&mut Door, &Key) -> Result<bool, Failure>,
    ) -> Result<(), Failure> {
        let open = self.open.as_ref().ok_or(Failure::Locked)?;
        let mut door = self.door.clone().ok_or(Failure::Locked)?;
        if change(&mut door, &open.key)? {
            let (key, contents) = (open.key.clone(), open.contents.clone());
            self.store(door, Open { key, contents }, Keep::Daily)?;
        }
        Ok(())
    }

    fn keep(&self, rule: Keep) -> Result<(), Failure> {
        let folder = self.folder();
        if rule == Keep::Daily && !backup::is_due(&folder, now())? {
            return Ok(());
        }
        let Some(bytes) = self.bytes()? else {
            return Ok(());
        };
        match parse(&bytes) {
            Ok(_) => Ok(backup::keep(&folder, &bytes, now())?),
            Err(Failure::Newer) => Err(Failure::Newer),
            Err(_) => Ok(()),
        }
    }

    fn store(&mut self, door: Door, open: Open, rule: Keep) -> Result<(), Failure> {
        self.keep(rule)?;
        let (bytes, outline) = pack(&door, &open)?;
        write(&self.file, &bytes)?;
        self.problem = None;
        self.door = Some(door);
        self.outline = outline;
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
        self.edit_with(Keep::Daily, change)
    }

    fn edit_with<T>(
        &mut self,
        rule: Keep,
        change: impl FnOnce(&mut Contents) -> Result<T, Failure>,
    ) -> Result<T, Failure> {
        let open = self.open.as_ref().ok_or(Failure::Locked)?;
        let door = self.door.clone().ok_or(Failure::Locked)?;
        let mut contents = open.contents.clone();
        let key = open.key.clone();
        let done = change(&mut contents)?;
        self.store(door, Open { key, contents }, rule)?;
        Ok(done)
    }

    pub fn merge(&mut self, found: Vec<Collection>) -> Result<Merged, Failure> {
        let (merged, touched) = self.edit_with(Keep::Always, |contents| {
            let mut merged = Merged::default();
            let mut touched = BTreeSet::new();
            for collection in found {
                contents.merge(collection, &mut merged, &mut touched);
            }
            Ok((merged, touched))
        })?;
        self.touched.extend(touched);
        Ok(merged)
    }

    pub fn rename(&mut self, id: &str, label: String) -> Result<(), Failure> {
        self.edit(|contents| {
            let collection = contents.collections.get_mut(id).ok_or(Failure::Missing)?;
            collection.label = label;
            collection.modified = now();
            Ok(())
        })?;
        self.touched.insert((id.to_owned(), None));
        Ok(())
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
        let put = self.edit(|contents| {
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
        })?;
        if !put.is_new {
            self.touched.insert((collection.to_owned(), Some(put.id)));
        }
        Ok(put)
    }

    pub fn secret_of_program(&mut self, program: &str) -> Result<Zeroizing<Vec<u8>>, Failure> {
        self.contents()?;
        let by_name = Attributes::from([("app_id".to_owned(), program.to_owned())]);
        let mut attributes = by_name.clone();
        attributes.insert("xdg:schema".into(), PORTAL_SCHEMA.into());
        let found = self.search(&attributes).into_iter();
        if let Some((collection, id)) = found.chain(self.search(&by_name)).next() {
            return Ok(self.item(&collection, id)?.secret.clone());
        }
        let secret = Zeroizing::new(seal::random::<64>()?.to_vec());
        let time = now();
        let item = Item {
            label: format!("Application key for {program}"),
            attributes,
            secret: secret.clone(),
            content_type: "application/octet-stream".into(),
            created: time,
            modified: time,
        };
        let target = self.default_collection()?;
        self.put(&target, item, false)?;
        Ok(secret)
    }

    pub fn default_collection(&mut self) -> Result<String, Failure> {
        let named = self.outline.aliases.get(DEFAULT).cloned();
        let id = named.unwrap_or_else(|| LOGIN.into());
        if self.outline.collections.contains_key(&id) {
            return Ok(id);
        }
        Ok(self.add_collection("Login", DEFAULT)?.id)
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
        })?;
        self.touched.insert((collection.to_owned(), Some(id)));
        Ok(())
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

pub(crate) fn write(file: &Path, bytes: &[u8]) -> io::Result<()> {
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
        let mut vault = Vault::load(&folder.join("data/secrets"));
        vault.unlock(b"orange").unwrap();
        let mail = item("Mail", &[("site", "mail"), ("user", "sam")], "hidden-word");
        vault.put(LOGIN, mail, true).unwrap();
        vault
    }

    #[test]
    fn what_is_kept_is_found_again_with_the_password() {
        let folder = tempfile::tempdir().unwrap();
        drop(filled(folder.path()));
        let mut vault = Vault::load(&folder.path().join("data/secrets"));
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
        let old = key_of(&vault, b"orange");
        let (lock, new) = Lock::new(b"pear").unwrap();
        let wrong = vault.change_key(&new, lock.clone(), new.clone(), None);
        assert!(wrong.is_err());
        vault.change_key(&old, lock, new, None).unwrap();
        assert!(vault.is_locked());
        assert!(matches!(vault.open(&old), Err(Failure::Damaged)));
        assert!(matches!(
            vault.unlock(b"orange"),
            Err(Failure::WrongPassword)
        ));
        vault.unlock(b"pear").unwrap();
        assert_eq!(vault.item(LOGIN, 1).unwrap().label, "Mail");
    }

    fn key_of(vault: &Vault, password: &[u8]) -> Key {
        vault.door().unwrap().lock.open(password).unwrap()
    }

    fn first_format(file: &Path, contents: &Contents, password: &[u8]) {
        let (lock, key) = Lock::new(password).unwrap();
        let nonce = seal::random::<24>().unwrap();
        let header = serde_json::to_vec(&serde_json::json!({
            "lock": lock,
            "nonce": hex::write(&nonce),
            "outline": contents.outline().unwrap(),
        }))
        .unwrap();
        let text = serde_json::to_vec(contents).unwrap();
        let sealed = seal::encrypt(&key, &nonce, &header, &text).unwrap();
        let length = (header.len() as u32).to_le_bytes();
        write(file, &[FIRST, &length, &header, &sealed].concat()).unwrap();
    }

    fn damage(file: &Path, place: usize) {
        let mut bytes = std::fs::read(file).unwrap();
        let place = place.min(bytes.len() - 1);
        bytes[place] ^= 1;
        std::fs::write(file, bytes).unwrap();
    }

    fn names(folder: &Path) -> Vec<String> {
        let entries = std::fs::read_dir(folder.join("data")).unwrap();
        entries
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .filter(|name| name != "secrets" && name != "backup")
            .collect()
    }

    #[test]
    fn a_changed_file_is_refused() {
        let folder = tempfile::tempdir().unwrap();
        drop(filled(folder.path()));
        let file = folder.path().join("data/secrets");
        let mut bytes = std::fs::read(&file).unwrap();
        let at = bytes.windows(9).position(|part| part == b"\"default\"");
        bytes[at.unwrap() + 1] = b'D';
        let start = SECOND.len();
        let sum = Sha256::digest(&bytes[start + 32..]);
        bytes[start..start + 32].copy_from_slice(&sum);
        std::fs::write(&file, &bytes).unwrap();
        let mut vault = Vault::load(&file);
        assert!(matches!(vault.unlock(b"orange"), Err(Failure::Damaged)));
        assert_eq!(std::fs::read(&file).unwrap(), bytes);
    }

    #[test]
    fn a_file_of_the_first_format_is_read_and_written_in_the_second() {
        let folder = tempfile::tempdir().unwrap();
        let contents = filled(folder.path()).contents().unwrap().clone();
        let file = folder.path().join("data/secrets");
        first_format(&file, &contents, b"pear");
        let first = std::fs::read(&file).unwrap();
        let mut vault = Vault::load(&file);
        vault.unlock(b"pear").unwrap();
        assert_eq!(vault.contents().unwrap(), &contents);
        assert_eq!(std::fs::read(&file).unwrap(), first);
        vault.remove_item(LOGIN, 1).unwrap();
        assert!(std::fs::read(&file).unwrap().starts_with(SECOND));
        assert!(Vault::load(&file).unlock(b"pear").is_ok());
    }

    #[test]
    fn the_newest_copy_replaces_a_damaged_file() {
        let folder = tempfile::tempdir().unwrap();
        let mut vault = filled(folder.path());
        let file = folder.path().join("data/secrets");
        let length = std::fs::metadata(&file).unwrap().len() as usize;
        for (count, place) in [0, 20, 60, length / 2, length].into_iter().enumerate() {
            vault.keep(Keep::Always).unwrap();
            damage(&file, place);
            vault = Vault::load(&file);
            assert!(vault.problem().is_none() && vault.exists(), "{place}");
            vault.unlock(b"orange").unwrap();
            assert_eq!(vault.item(LOGIN, 1).unwrap().label, "Mail");
            assert_eq!(vault.damaged().len(), count + 1);
        }
    }

    #[test]
    fn a_damaged_file_is_kept_when_there_is_no_copy() {
        let folder = tempfile::tempdir().unwrap();
        drop(filled(folder.path()));
        let file = folder.path().join("data/secrets");
        std::fs::remove_dir_all(folder.path().join("data/backup")).unwrap();
        std::fs::write(&file, "something else").unwrap();
        let mut vault = Vault::load(&file);
        assert!(!vault.exists());
        let damaged = vault.damaged();
        assert_eq!(std::fs::read(&damaged[0]).unwrap(), b"something else");
        vault.unlock(b"pear").unwrap();
        assert!(
            vault.contents().unwrap().collections[LOGIN]
                .items
                .is_empty()
        );
    }

    #[test]
    fn damaged_contents_of_the_first_format_are_replaced_by_a_copy_that_opens() {
        let folder = tempfile::tempdir().unwrap();
        let contents = filled(folder.path()).contents().unwrap().clone();
        let file = folder.path().join("data/secrets");
        first_format(&file, &contents, b"pear");
        Vault::load(&file).keep(Keep::Always).unwrap();
        damage(&file, usize::MAX);
        let mut vault = Vault::load(&file);
        assert!(vault.exists() && names(folder.path()).is_empty());
        let other = seal::new_key().unwrap();
        assert!(matches!(vault.open(&other), Err(Failure::Damaged)));
        assert!(names(folder.path()).is_empty());
        vault.unlock(b"pear").unwrap();
        assert_eq!(vault.contents().unwrap(), &contents);
        assert_eq!(names(folder.path()).len(), 1);
    }

    #[test]
    fn a_file_from_a_newer_version_is_left_alone() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("secrets");
        std::fs::write(&file, "zestsecrets 3\nmore").unwrap();
        let mut vault = Vault::load(&file);
        assert!(vault.problem().unwrap().contains("newer"));
        assert!(matches!(vault.unlock(b"orange"), Err(Failure::Newer)));
        let (lock, key) = Lock::new(b"pear").unwrap();
        assert!(matches!(vault.create(lock, key), Err(Failure::Newer)));
        assert_eq!(std::fs::read(&file).unwrap(), b"zestsecrets 3\nmore");
    }

    #[test]
    fn an_earlier_state_is_restored() {
        let folder = tempfile::tempdir().unwrap();
        let mut vault = filled(folder.path());
        vault.keep(Keep::Always).unwrap();
        let (time, entries) = vault.copies().unwrap()[0];
        assert_eq!(entries, Some(1));
        let old = key_of(&vault, b"orange");
        let (lock, new) = Lock::new(b"pear").unwrap();
        vault.change_key(&old, lock, new, None).unwrap();
        vault.remove_item(LOGIN, 1).unwrap();
        vault.restore(time).unwrap();
        assert!(vault.is_locked());
        assert!(matches!(vault.unlock(b"pear"), Err(Failure::WrongPassword)));
        vault.unlock(b"orange").unwrap();
        assert_eq!(vault.item(LOGIN, 1).unwrap().label, "Mail");
        let before = vault.copies().unwrap()[0].0;
        vault.restore(before).unwrap();
        vault.unlock(b"pear").unwrap();
        assert_eq!(vault.entries(), 0);
        assert!(matches!(vault.restore(1), Err(Failure::Missing)));
    }

    #[test]
    fn slots_open_the_vault_also_after_a_new_password() {
        let folder = tempfile::tempdir().unwrap();
        let mut vault = filled(folder.path());
        let secret = seal::new_key().unwrap();
        let key = key_of(&vault, b"orange");
        vault.lock();
        let wrong = seal::new_key().unwrap();
        let public = crate::slot::public(&secret);
        assert!(vault.add_slot(&wrong, Kind::Recovery, &public).is_err());
        vault.add_slot(&key, Kind::Recovery, &public).unwrap();
        vault.add_slot(&key, Kind::Login, &public).unwrap();
        vault.add_slot(&key, Kind::Recovery, &public).unwrap();
        assert!(vault.is_locked());
        assert_eq!(vault.door().unwrap().slots.len(), 2);
        let (lock, new) = Lock::new(b"pear").unwrap();
        vault.change_key(&key, lock, new, None).unwrap();
        let slots = vault.door().unwrap().slots.clone();
        for slot in &slots {
            vault.open(&slot.open(&secret).unwrap()).unwrap();
        }
        vault.remove_slot(Kind::Recovery).unwrap();
        let slots = Vault::load(&folder.path().join("data/secrets"));
        let slots = &slots.door().unwrap().slots;
        assert_eq!((slots.len(), slots[0].kind), (1, Kind::Login));
        vault.lock();
        assert!(matches!(
            vault.remove_slot(Kind::Login),
            Err(Failure::Locked)
        ));
    }

    #[test]
    fn a_new_login_password_is_taken_over() {
        let folder = tempfile::tempdir().unwrap();
        let mut vault = filled(folder.path());
        let new = || Some(Prepared::new(b"pear").unwrap());
        vault.lock();
        assert!(vault.expect(new()).is_err());
        vault.unlock(b"orange").unwrap();
        vault.follow(true).unwrap();
        vault.lock();
        vault.expect(new()).unwrap();
        assert!(vault.expects());
        assert!(vault.unlock(b"pear").is_err());
        assert!(vault.expects());
        vault.unlock(b"orange").unwrap();
        assert!(!vault.expects());
        vault.lock();
        assert!(vault.unlock(b"orange").is_err());
        vault.unlock(b"pear").unwrap();
        assert!(vault.door().unwrap().follows);
        assert_eq!(vault.item(LOGIN, 1).unwrap().label, "Mail");
        vault.expect(Some(Prepared::new(b"plum").unwrap())).unwrap();
        assert!(!vault.expects());
        vault.lock();
        vault.unlock(b"plum").unwrap();
    }

    #[test]
    fn a_login_password_that_is_not_wanted_any_more_is_forgotten() {
        let folder = tempfile::tempdir().unwrap();
        let mut vault = filled(folder.path());
        vault.follow(true).unwrap();
        vault.lock();
        vault.expect(Some(Prepared::new(b"pear").unwrap())).unwrap();
        vault.expect(None).unwrap();
        vault.unlock(b"orange").unwrap();
        vault.lock();
        vault.expect(Some(Prepared::new(b"pear").unwrap())).unwrap();
        let old = key_of(&vault, b"orange");
        let (lock, key) = Lock::new(b"plum").unwrap();
        vault.change_key(&old, lock, key, Some(false)).unwrap();
        assert!(!vault.expects() && !vault.door().unwrap().follows);
        vault.unlock(b"plum").unwrap();
    }

    #[test]
    fn imported_entries_replace_older_ones_only() {
        let folder = tempfile::tempdir().unwrap();
        let mut vault = filled(folder.path());
        let dated = |label: &str, pairs: &[(&str, &str)], secret: &str, modified: u64| Item {
            modified,
            ..item(label, pairs, secret)
        };
        let mail = [("site", "mail"), ("user", "sam")];
        let bank = [("site", "bank")];
        let from = |label: &str, items: Vec<Item>| Collection {
            label: label.into(),
            items: crate::exchange::numbered(items),
            ..Collection::default()
        };
        vault
            .put(LOGIN, dated("Bank", &bank, "old", 100), true)
            .unwrap();
        vault
            .put(LOGIN, dated("Mail", &mail, "hidden-word", 100), true)
            .unwrap();
        vault.touched();
        let found = || {
            vec![
                from(
                    "LOGIN",
                    vec![
                        dated("Mail", &mail, "older", 50),
                        dated("Bank", &bank, "newer", 200),
                        dated("One", &[("site", "shop")], "one", 1),
                        dated("Two", &[("site", "shop")], "two", 2),
                        dated("Note", &[], "note", 0),
                        dated("Other note", &[], "other note", 0),
                    ],
                ),
                from("Work", vec![dated("Mail", &mail, "work", 5)]),
                from("Empty", vec![]),
            ]
        };
        let merged = vault.merge(found()).unwrap();
        let counts = |merged: Merged| (merged.added, merged.replaced, merged.skipped);
        assert_eq!(counts(merged), (5, 1, 1));
        assert_eq!(vault.touched(), [(LOGIN.to_owned(), Some(2))].into());
        assert_eq!(**vault.item(LOGIN, 1).unwrap().secret, *b"hidden-word");
        assert_eq!(**vault.item(LOGIN, 2).unwrap().secret, *b"newer");
        assert_eq!(vault.contents().unwrap().collections.len(), 2);
        assert_eq!(counts(vault.merge(found()).unwrap()), (0, 0, 7));
    }

    #[test]
    fn a_program_gets_the_same_secret_again() {
        let folder = tempfile::tempdir().unwrap();
        let mut vault = filled(folder.path());
        let one = vault.secret_of_program("org.one").unwrap();
        assert_eq!(one.len(), 64);
        assert_ne!(vault.secret_of_program("org.two").unwrap(), one);
        assert_eq!(vault.secret_of_program("org.one").unwrap(), one);
        let old = item("GNOME", &[("app_id", "org.old")], "word");
        vault.put(LOGIN, old, false).unwrap();
        assert_eq!(**vault.secret_of_program("org.old").unwrap(), *b"word");
        vault.lock();
        assert!(matches!(
            vault.secret_of_program("org.one"),
            Err(Failure::Locked)
        ));
        vault.unlock(b"orange").unwrap();
        vault.remove_collection(LOGIN).unwrap();
        assert_eq!(vault.secret_of_program("org.one").unwrap().len(), 64);
    }

    #[test]
    fn an_empty_password_is_refused() {
        let folder = tempfile::tempdir().unwrap();
        let mut vault = Vault::load(&folder.path().join("secrets"));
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
