use crate::gnome;
use crate::seal::hex;
use crate::vault::{self, Attributes, Collection, Contents, Item, now};
use serde::{Deserialize, Serialize};
use std::fs::OpenOptions;
use std::io::{self, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;
use zeroize::Zeroizing;

const VERSION: u32 = 1;

pub type Password = Zeroizing<Vec<u8>>;

#[derive(Serialize, Deserialize)]
struct Plain {
    zestsecrets: u32,
    collections: Vec<PlainCollection>,
}

#[derive(Serialize, Deserialize)]
struct PlainCollection {
    label: String,
    #[serde(default)]
    created: u64,
    #[serde(default)]
    modified: u64,
    items: Vec<PlainItem>,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
struct PlainItem {
    label: String,
    #[serde(default)]
    attributes: Attributes,
    #[serde(skip_serializing_if = "Option::is_none")]
    secret: Option<Zeroizing<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    secret_hex: Option<Zeroizing<String>>,
    #[serde(default)]
    content_type: String,
    #[serde(default)]
    created: u64,
    #[serde(default)]
    modified: u64,
}

impl From<Item> for PlainItem {
    fn from(item: Item) -> Self {
        let text = std::str::from_utf8(&item.secret).ok();
        let secret = text.map(|text| Zeroizing::new(text.to_owned()));
        Self {
            secret_hex: secret
                .is_none()
                .then(|| Zeroizing::new(hex::write(&item.secret))),
            secret,
            label: item.label,
            attributes: item.attributes,
            content_type: item.content_type,
            created: item.created,
            modified: item.modified,
        }
    }
}

impl TryFrom<PlainItem> for Item {
    type Error = String;

    fn try_from(item: PlainItem) -> Result<Self, String> {
        let secret = match (item.secret, item.secret_hex) {
            (Some(text), None) => Some(text.as_bytes().to_vec()),
            (None, Some(text)) => hex::read(&text),
            _ => None,
        };
        let missing = || format!("{} needs either secret or secret-hex", item.label);
        Ok(Self {
            secret: Zeroizing::new(secret.ok_or_else(missing)?),
            label: item.label,
            attributes: item.attributes,
            content_type: item.content_type,
            created: item.created,
            modified: item.modified,
        })
    }
}

pub fn numbered(items: impl IntoIterator<Item = Item>) -> std::collections::BTreeMap<u64, Item> {
    (1..).zip(items).collect()
}

fn contents(collections: Vec<Collection>) -> Contents {
    let named = |(number, collection)| (format!("c{number}"), collection);
    Contents {
        collections: (1..).zip(collections).map(named).collect(),
        ..Contents::default()
    }
}

pub fn write_plain(collections: Vec<Collection>) -> io::Result<Password> {
    let plain = Plain {
        zestsecrets: VERSION,
        collections: collections
            .into_iter()
            .map(|collection| PlainCollection {
                label: collection.label,
                created: collection.created,
                modified: collection.modified,
                items: collection.items.into_values().map(Into::into).collect(),
            })
            .collect(),
    };
    let mut text = Zeroizing::new(serde_json::to_vec_pretty(&plain)?);
    text.push(b'\n');
    Ok(text)
}

pub fn write_sealed(collections: Vec<Collection>, password: &[u8]) -> io::Result<Vec<u8>> {
    vault::write_apart(contents(collections), password)
}

pub fn write_new(file: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut target = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(file)?;
    target.write_all(bytes)?;
    target.sync_all()
}

fn read_plain(bytes: &[u8]) -> Result<Vec<Collection>, String> {
    let plain: Plain = serde_json::from_slice(bytes).map_err(|error| error.to_string())?;
    if plain.zestsecrets != VERSION {
        return Err("the file is from a newer version of zestsecrets".into());
    }
    let time = now();
    let known = |given: u64| if given == 0 { time } else { given };
    plain
        .collections
        .into_iter()
        .map(|collection| {
            let items: Result<Vec<Item>, String> =
                collection.items.into_iter().map(Item::try_from).collect();
            Ok(Collection {
                label: collection.label,
                created: known(collection.created),
                modified: known(collection.modified),
                items: numbered(items?),
            })
        })
        .collect()
}

pub fn needs_password(bytes: &[u8]) -> bool {
    vault::is_vault(bytes) || gnome::is_sealed(bytes)
}

pub fn read(bytes: &[u8], password: &[u8]) -> Result<Vec<Collection>, String> {
    if vault::is_vault(bytes) {
        let contents = vault::read_apart(bytes, password).map_err(|error| error.to_string())?;
        Ok(contents.collections.into_values().collect())
    } else if gnome::is_sealed(bytes) {
        gnome::read_sealed(bytes, password).map(|collection| vec![collection])
    } else if gnome::is_open(bytes) {
        gnome::read_open(bytes).map(|collection| vec![collection])
    } else if bytes.trim_ascii_start().starts_with(b"{") {
        read_plain(bytes)
    } else {
        Err("this is not an export of zestsecrets or a file of GNOME Keyring".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    fn collections() -> Vec<Collection> {
        let item = |label: &str, secret: &[u8]| Item {
            label: label.into(),
            attributes: Attributes::from([("site".to_owned(), label.to_owned())]),
            secret: Zeroizing::new(secret.to_vec()),
            content_type: "text/plain".into(),
            created: 5,
            modified: 7,
        };
        vec![Collection {
            label: "Login".into(),
            created: 1,
            modified: 2,
            items: numbered([item("mail", "wörd\n".as_bytes()), item("key", &[0, 255])]),
        }]
    }

    #[test]
    fn an_export_is_read_again() {
        let sealed = write_sealed(collections(), b"pear").unwrap();
        assert!(needs_password(&sealed));
        assert_eq!(read(&sealed, b"pear").unwrap(), collections());
        assert_eq!(read(&sealed, b"apple").unwrap_err(), "wrong password");

        let plain = write_plain(collections()).unwrap();
        assert!(!needs_password(&plain));
        assert_eq!(read(&plain, b"").unwrap(), collections());
        let text = std::str::from_utf8(&plain).unwrap();
        assert!(text.contains(r#""secret": "wörd\n""#), "{text}");
        assert!(text.contains(r#""secret-hex": "00ff""#), "{text}");
    }

    #[test]
    fn a_plain_file_can_be_written_by_hand() {
        let text = br#" {"zestsecrets": 1, "collections": [{"label": "Work", "items": [
            {"label": "Mail", "attributes": {"site": "mail"}, "secret": "word"}]}]}"#;
        let found = read(text, b"").unwrap();
        assert_eq!(*found[0].items[&1].secret, b"word");
        assert!(found[0].items[&1].modified == 0 && found[0].modified > 0);
        for wrong in [
            r#"{"zestsecrets": 2, "collections": []}"#,
            r#"{"zestsecrets": 1, "collections": [{"label": "a", "items": [{"label": "b"}]}]}"#,
            "{",
            "word",
            "",
        ] {
            assert!(read(wrong.as_bytes(), b"").is_err(), "{wrong}");
        }
    }

    #[test]
    fn an_export_does_not_replace_a_file() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("export");
        write_new(&file, b"one").unwrap();
        assert!(write_new(&file, b"two").is_err());
        assert_eq!(std::fs::read(&file).unwrap(), b"one");
        let mode = std::fs::metadata(&file).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }
}
