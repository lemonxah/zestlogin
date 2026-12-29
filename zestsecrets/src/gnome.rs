use crate::exchange::numbered;
use crate::seal::hex;
use crate::vault::{Attributes, Collection, Item};
use aes::Aes128;
use cbc::cipher::block_padding::NoPadding;
use cbc::cipher::{BlockModeDecrypt, KeyIvInit};
use md5::Md5;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::io;
use std::path::PathBuf;
use zeroize::Zeroizing;

const MAGIC: &[u8] = b"GnomeKeyring\n\r\0\n";
const KEY_OF_A_KEYRING: u32 = 3;
const SCHEMA: &str = "xdg:schema";
const MOST_ROUNDS: u32 = 10_000_000;
const DAMAGED: &str = "the file is damaged";

fn with_schema(mut attributes: Attributes, kind: u32) -> Attributes {
    let schema = match kind & 0xffff {
        0 => "org.freedesktop.Secret.Generic",
        1 => "org.gnome.keyring.NetworkPassword",
        2 => "org.gnome.keyring.Note",
        4 => "org.gnome.keyring.EncryptionKey",
        0x100 => "org.gnome.keyring.PkStorage",
        _ => return attributes,
    };
    attributes
        .entry(SCHEMA.into())
        .or_insert_with(|| schema.into());
    attributes
}

struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn take(&mut self, length: usize) -> Option<&'a [u8]> {
        let (found, rest) = self.0.split_at_checked(length)?;
        self.0 = rest;
        Some(found)
    }

    fn number(&mut self) -> Option<u32> {
        let bytes = self.take(4)?.try_into().ok()?;
        Some(u32::from_be_bytes(bytes))
    }

    fn time(&mut self) -> Option<u64> {
        Some(u64::from(self.number()?) << 32 | u64::from(self.number()?))
    }

    fn bytes(&mut self) -> Option<&'a [u8]> {
        match self.number()? {
            u32::MAX => Some(&[]),
            length => self.take(length.try_into().ok()?),
        }
    }

    fn text(&mut self) -> Option<String> {
        self.bytes()
            .map(|bytes| String::from_utf8_lossy(bytes).into_owned())
    }

    fn attributes(&mut self) -> Option<Attributes> {
        let mut found = Attributes::new();
        for _ in 0..self.number()? {
            let name = self.text()?;
            let value = match self.number()? {
                0 => self.text()?,
                1 => self.number()?.to_string(),
                _ => return None,
            };
            found.insert(name, value);
        }
        Some(found)
    }

    fn item(&mut self) -> Option<Item> {
        let label = self.text()?;
        let secret = Zeroizing::new(self.bytes()?.to_vec());
        let (created, modified) = (self.time()?, self.time()?);
        self.bytes()?;
        self.take(16)?;
        let attributes = self.attributes()?;
        for _ in 0..self.number()? {
            self.number()?;
            for _ in 0..3 {
                self.bytes()?;
            }
            self.number()?;
        }
        Some(Item {
            label,
            attributes,
            secret,
            content_type: "text/plain".into(),
            created,
            modified,
        })
    }
}

struct Sealed<'a> {
    label: String,
    created: u64,
    modified: u64,
    rounds: u32,
    salt: &'a [u8],
    kinds: Vec<u32>,
    text: &'a [u8],
}

fn parse(bytes: &[u8]) -> Option<Sealed<'_>> {
    let mut reader = Reader(bytes.strip_prefix(MAGIC)?);
    if reader.take(4)? != [0; 4] {
        return None;
    }
    let label = reader.text()?;
    let (created, modified) = (reader.time()?, reader.time()?);
    reader.take(8)?;
    let rounds = reader.number()?;
    let salt = reader.take(8)?;
    reader.take(16)?;
    let mut kinds = Vec::new();
    for _ in 0..reader.number()? {
        reader.number()?;
        kinds.push(reader.number()?);
        reader.attributes()?;
    }
    let length = reader.number()?;
    Some(Sealed {
        label,
        created,
        modified,
        rounds,
        salt,
        kinds,
        text: reader.take(length.try_into().ok()?)?,
    })
}

impl Sealed<'_> {
    fn open(&self, password: &[u8]) -> Option<Zeroizing<Vec<u8>>> {
        let mut hash = Sha256::new();
        hash.update(password);
        hash.update(self.salt);
        let mut digest = Zeroizing::new(<[u8; 32]>::from(hash.finalize()));
        for _ in 1..self.rounds {
            *digest = Sha256::digest(*digest).into();
        }
        let (key, start) = digest.split_at(16);
        let text = cbc::Decryptor::<Aes128>::new_from_slices(key, start)
            .ok()?
            .decrypt_padded_vec::<NoPadding>(self.text)
            .map(Zeroizing::new)
            .ok()?;
        let (sum, rest) = text.split_at_checked(16)?;
        (Md5::digest(rest)[..] == *sum).then(|| Zeroizing::new(rest.to_vec()))
    }
}

pub fn is_sealed(bytes: &[u8]) -> bool {
    bytes.starts_with(MAGIC)
}

pub fn read_sealed(bytes: &[u8], password: &[u8]) -> Result<Collection, String> {
    let sealed = parse(bytes)
        .filter(|sealed| sealed.rounds <= MOST_ROUNDS)
        .ok_or(DAMAGED)?;
    let text = sealed.open(password).ok_or("wrong password")?;
    let mut reader = Reader(&text);
    let mut items = Vec::new();
    for kind in &sealed.kinds {
        let mut item = reader.item().ok_or(DAMAGED)?;
        if kind & 0xffff != KEY_OF_A_KEYRING {
            item.attributes = with_schema(item.attributes, *kind);
            items.push(item);
        }
    }
    Ok(Collection {
        label: sealed.label,
        created: sealed.created,
        modified: sealed.modified,
        items: numbered(items),
    })
}

type Group = BTreeMap<String, String>;

fn unescape(value: &str) -> String {
    let mut text = String::with_capacity(value.len());
    let mut letters = value.chars();
    while let Some(letter) = letters.next() {
        if letter != '\\' {
            text.push(letter);
            continue;
        }
        match letters.next() {
            Some('s') => text.push(' '),
            Some('n') => text.push('\n'),
            Some('t') => text.push('\t'),
            Some('r') => text.push('\r'),
            Some(other) => text.push(other),
            None => {}
        }
    }
    text
}

fn groups(text: &str) -> Vec<(String, Group)> {
    let mut found: Vec<(String, Group)> = Vec::new();
    for line in text.lines() {
        let name = line
            .strip_prefix('[')
            .and_then(|rest| rest.trim_end().strip_suffix(']'));
        if let Some(name) = name {
            found.push((name.to_owned(), Group::new()));
        } else if let Some((name, value)) = line.split_once('=')
            && let Some((_, group)) = found.last_mut()
        {
            group.insert(name.trim_end().to_owned(), unescape(value.trim_start()));
        }
    }
    found
}

fn number(group: &Group, name: &str) -> u64 {
    group
        .get(name)
        .and_then(|value| value.trim().parse().ok())
        .unwrap_or_default()
}

fn text(group: &Group, name: &str) -> String {
    group.get(name).cloned().unwrap_or_default()
}

pub fn is_open(bytes: &[u8]) -> bool {
    bytes.trim_ascii_start().starts_with(b"[keyring]")
}

pub fn read_open(bytes: &[u8]) -> Result<Collection, String> {
    let all = std::str::from_utf8(bytes).map_err(|_| DAMAGED)?;
    let groups = groups(all);
    let (_, keyring) = groups
        .iter()
        .find(|(name, _)| name == "keyring")
        .ok_or(DAMAGED)?;
    let is_item = |name: &str| !name.is_empty() && name.bytes().all(|byte| byte.is_ascii_digit());
    let mut items = Vec::new();
    for (id, group) in groups.iter().filter(|(name, _)| is_item(name)) {
        let kind = u32::try_from(number(group, "item-type")).unwrap_or_default();
        if kind & 0xffff == KEY_OF_A_KEYRING {
            continue;
        }
        let prefix = format!("{id}:attribute");
        let attributes = groups
            .iter()
            .filter(|(name, _)| name.starts_with(&prefix))
            .map(|(_, group)| (text(group, "name"), text(group, "value")))
            .collect();
        let secret = match (group.get("secret"), group.get("binary-secret")) {
            (Some(secret), _) => secret.as_bytes().to_vec(),
            (None, Some(secret)) => hex::read(secret).ok_or(DAMAGED)?,
            (None, None) => Vec::new(),
        };
        items.push(Item {
            label: text(group, "display-name"),
            attributes: with_schema(attributes, kind),
            secret: Zeroizing::new(secret),
            content_type: "text/plain".into(),
            created: number(group, "ctime"),
            modified: number(group, "mtime"),
        });
    }
    Ok(Collection {
        label: text(keyring, "display-name"),
        created: number(keyring, "ctime"),
        modified: number(keyring, "mtime"),
        items: numbered(items),
    })
}

pub fn files() -> io::Result<Vec<PathBuf>> {
    let Some(folder) = crate::control::data().map(|data| data.join("keyrings")) else {
        return Ok(Vec::new());
    };
    let entries = match folder.read_dir() {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        entries => entries?,
    };
    let mut files = Vec::new();
    for entry in entries {
        let file = entry?.path();
        if file.extension().is_some_and(|ending| ending == "keyring") {
            files.push(file);
        }
    }
    files.sort();
    Ok(files)
}

#[cfg(test)]
mod tests {
    use super::*;
    use cbc::cipher::BlockModeEncrypt;

    const SALT: &[u8] = b"saltsalt";

    fn text_of(words: &[u8]) -> Vec<u8> {
        [&(words.len() as u32).to_be_bytes(), words].concat()
    }

    fn numbers(numbers: &[u32]) -> Vec<u8> {
        numbers
            .iter()
            .flat_map(|number| number.to_be_bytes())
            .collect()
    }

    fn sealed_item(label: &str, secret: &[u8], modified: u32) -> Vec<u8> {
        [
            text_of(label.as_bytes()),
            text_of(secret),
            numbers(&[0, 5, 0, modified, u32::MAX, 0, 0, 0, 0, 2]),
            text_of(b"site"),
            numbers(&[0]),
            text_of(label.as_bytes()),
            text_of(b"port"),
            numbers(&[1, 443, 1, 7]),
            text_of(b"program"),
            text_of(b"/usr/bin/program"),
            numbers(&[u32::MAX, 0]),
        ]
        .concat()
    }

    fn file(password: &[u8], items: &[(u32, Vec<u8>)]) -> Vec<u8> {
        let mut text: Vec<u8> = items.iter().flat_map(|(_, item)| item.clone()).collect();
        text.resize(text.len().next_multiple_of(16), 0);
        let text = [&Md5::digest(&text)[..], &text].concat();
        let mut digest: [u8; 32] = Sha256::digest([password, SALT].concat()).into();
        for _ in 1..1500 {
            digest = Sha256::digest(digest).into();
        }
        let sealed = cbc::Encryptor::<Aes128>::new_from_slices(&digest[..16], &digest[16..])
            .unwrap()
            .encrypt_padded_vec::<NoPadding>(&text);
        let mut hashed = numbers(&[items.len() as u32]);
        for (number, (kind, _)) in items.iter().enumerate() {
            hashed.extend(numbers(&[number as u32, *kind, 2]));
            hashed.extend(text_of(b"site"));
            hashed.extend(numbers(&[0]));
            hashed.extend(text_of(b"5f4dcc3b5aa765d61d8327deb882cf99"));
            hashed.extend(text_of(b"port"));
            hashed.extend(numbers(&[1, 77]));
        }
        [
            MAGIC,
            &[0; 4],
            &text_of(b"Login"),
            &numbers(&[0, 1, 0, 2, 0, 0, 1500]),
            SALT,
            &[0; 16],
            &hashed,
            &text_of(&sealed),
        ]
        .concat()
    }

    #[test]
    fn a_sealed_file_is_read_with_its_password() {
        let items = [
            (0, sealed_item("mail", b"word", 9)),
            (KEY_OF_A_KEYRING, sealed_item("keyring", b"other", 9)),
            (0, sealed_item("bank", &[0, 255], 10)),
        ];
        let bytes = file(b"orange", &items);
        assert!(is_sealed(&bytes));
        assert_eq!(read_sealed(&bytes, b"apple").unwrap_err(), "wrong password");
        let found = read_sealed(&bytes, b"orange").unwrap();
        assert_eq!((found.label.as_str(), found.modified), ("Login", 2));
        let labels: Vec<&str> = found
            .items
            .values()
            .map(|item| item.label.as_str())
            .collect();
        assert_eq!(labels, ["mail", "bank"]);
        let item = &found.items[&1];
        assert_eq!((&**item.secret, item.created), (&b"word"[..], 5));
        assert_eq!(item.modified, 9);
        assert_eq!(item.attributes["site"], "mail");
        assert_eq!(item.attributes["port"], "443");
        assert_eq!(**found.items[&2].secret, [0, 255]);
    }

    #[test]
    fn an_entry_gets_the_schema_that_gnome_keyring_shows() {
        let own = Attributes::from([(SCHEMA.to_owned(), "org.one".to_owned())]);
        assert_eq!(with_schema(own.clone(), 0), own);
        let network = with_schema(Attributes::new(), 0x0001_0001);
        assert_eq!(network[SCHEMA], "org.gnome.keyring.NetworkPassword");
        assert!(with_schema(Attributes::new(), 9).is_empty());
    }

    #[test]
    fn a_damaged_file_is_refused() {
        let bytes = file(b"orange", &[(0, sealed_item("mail", b"word", 9))]);
        for length in 0..bytes.len() {
            assert!(read_sealed(&bytes[..length], b"orange").is_err());
        }
        for place in 0..bytes.len() {
            let mut wrong = bytes.clone();
            wrong[place] ^= 0x80;
            let _ = read_sealed(&wrong, b"orange");
        }
    }

    #[test]
    fn a_file_without_a_password_is_read() {
        let bytes = br"[keyring]
display-name=Default keyring
ctime=3
mtime=4

[1]
item-type=0
display-name=Mail
secret=\sa\\b=c
mtime=6
ctime=5

[1:attribute0]
name=site
type=string
value=mail

[12]
item-type=0
display-name=Key
binary-secret=00FF

[12:attribute0]
name=port
type=uint32
value=443

[13]
item-type=3
secret=other
";
        assert!(is_open(bytes) && !is_sealed(bytes));
        let found = read_open(bytes).unwrap();
        assert_eq!(found.label, "Default keyring");
        assert_eq!(found.items.len(), 2);
        assert_eq!(**found.items[&1].secret, *br" a\b=c");
        assert_eq!(found.items[&1].attributes.len(), 2);
        assert_eq!(found.items[&1].attributes["site"], "mail");
        let schema = &found.items[&1].attributes[SCHEMA];
        assert_eq!(schema, "org.freedesktop.Secret.Generic");
        assert_eq!(**found.items[&2].secret, [0, 255]);
        assert_eq!(found.items[&2].attributes["port"], "443");
    }
}
