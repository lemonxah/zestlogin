use argon2::{Algorithm, Argon2, Params, Version};
use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use serde::{Deserialize, Serialize};
use std::ops::RangeInclusive;
use zeroize::Zeroizing;

pub type Key = Zeroizing<[u8; 32]>;

const KEY: &[u8] = b"zestsecrets key";
const SALT: usize = 16;
const MEMORY: RangeInclusive<u32> = 64 * 1024..=1024 * 1024;
const PASSES: RangeInclusive<u32> = 3..=16;
const LANES: RangeInclusive<u32> = 1..=4;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Wrong;

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct Lock {
    pub memory: u32,
    pub passes: u32,
    pub lanes: u32,
    #[serde(with = "hex")]
    pub salt: Vec<u8>,
    #[serde(with = "hex")]
    pub nonce: Vec<u8>,
    #[serde(with = "hex")]
    pub key: Vec<u8>,
}

#[derive(Serialize, Deserialize)]
pub struct Prepared {
    lock: Lock,
    outer: Key,
}

pub fn random<const N: usize>() -> std::io::Result<[u8; N]> {
    let mut bytes = [0; N];
    getrandom::fill(&mut bytes).map_err(std::io::Error::other)?;
    Ok(bytes)
}

pub fn new_key() -> std::io::Result<Key> {
    let mut key = Key::default();
    getrandom::fill(&mut *key).map_err(std::io::Error::other)?;
    Ok(key)
}

pub fn encrypt(key: &Key, nonce: &[u8; 24], bound: &[u8], text: &[u8]) -> Result<Vec<u8>, Wrong> {
    let payload = Payload {
        msg: text,
        aad: bound,
    };
    XChaCha20Poly1305::new((&**key).into())
        .encrypt(&XNonce::from(*nonce), payload)
        .map_err(|_| Wrong)
}

pub fn decrypt(
    key: &Key,
    nonce: &[u8],
    bound: &[u8],
    text: &[u8],
) -> Result<Zeroizing<Vec<u8>>, Wrong> {
    let nonce: [u8; 24] = nonce.try_into().map_err(|_| Wrong)?;
    let payload = Payload {
        msg: text,
        aad: bound,
    };
    XChaCha20Poly1305::new((&**key).into())
        .decrypt(&XNonce::from(nonce), payload)
        .map(Zeroizing::new)
        .map_err(|_| Wrong)
}

fn not_sealed(_: Wrong) -> std::io::Error {
    std::io::Error::other("the key cannot be encrypted")
}

pub(crate) fn inner(found: &[u8]) -> Result<Key, Wrong> {
    let key: &[u8; 32] = found.try_into().map_err(|_| Wrong)?;
    Ok(Zeroizing::new(*key))
}

impl Prepared {
    pub fn new(password: &[u8]) -> std::io::Result<Self> {
        let lock = Lock {
            memory: *MEMORY.start(),
            passes: *PASSES.start(),
            lanes: *LANES.start(),
            salt: random::<SALT>()?.to_vec(),
            nonce: Vec::new(),
            key: Vec::new(),
        };
        let outer = lock.derive(password).map_err(not_sealed)?;
        Ok(Self { lock, outer })
    }

    pub fn close(self) -> std::io::Result<(Lock, Key)> {
        let key = new_key()?;
        let nonce = random::<24>()?;
        let lock = Lock {
            nonce: nonce.to_vec(),
            key: encrypt(&self.outer, &nonce, KEY, &*key).map_err(not_sealed)?,
            ..self.lock
        };
        Ok((lock, key))
    }
}

impl Lock {
    pub fn new(password: &[u8]) -> std::io::Result<(Self, Key)> {
        Prepared::new(password)?.close()
    }

    pub fn open(&self, password: &[u8]) -> Result<Key, Wrong> {
        let outer = self.derive(password)?;
        inner(&decrypt(&outer, &self.nonce, KEY, &self.key)?)
    }

    pub(crate) fn derive(&self, password: &[u8]) -> Result<Key, Wrong> {
        let is_usual = MEMORY.contains(&self.memory)
            && PASSES.contains(&self.passes)
            && LANES.contains(&self.lanes)
            && self.salt.len() == SALT;
        if !is_usual || password.is_empty() {
            return Err(Wrong);
        }
        let mut key = Key::default();
        let params =
            Params::new(self.memory, self.passes, self.lanes, Some(32)).map_err(|_| Wrong)?;
        Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
            .hash_password_into(password, &self.salt, &mut *key)
            .map_err(|_| Wrong)?;
        Ok(key)
    }
}

pub mod hex {
    use serde::{Deserialize, Deserializer, Serializer, de::Error};
    use std::fmt::Write;

    pub fn write(bytes: &[u8]) -> String {
        bytes.iter().fold(String::new(), |mut text, byte| {
            let _ = write!(text, "{byte:02x}");
            text
        })
    }

    pub fn read(text: &str) -> Option<Vec<u8>> {
        let digits: Option<Vec<u8>> = text
            .chars()
            .map(|digit| digit.to_digit(16).and_then(|digit| digit.try_into().ok()))
            .collect();
        let pairs = digits?;
        pairs
            .len()
            .is_multiple_of(2)
            .then(|| pairs.chunks(2).map(|pair| pair[0] << 4 | pair[1]).collect())
    }

    pub fn serialize<S: Serializer>(bytes: &[u8], serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&write(bytes))
    }

    pub fn deserialize<'a, D: Deserializer<'a>>(deserializer: D) -> Result<Vec<u8>, D::Error> {
        read(&String::deserialize(deserializer)?).ok_or_else(|| D::Error::custom("not hexadecimal"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_right_password_opens_the_lock() {
        let (lock, key) = Lock::new(b"orange").unwrap();
        assert_eq!(lock.open(b"orange").unwrap(), key);
        assert_eq!(lock.open(b"apple"), Err(Wrong));
        assert!(Lock::new(b"").is_err());
    }

    #[test]
    fn a_lock_that_makes_guessing_cheap_is_refused() {
        let (lock, _) = Lock::new(b"orange").unwrap();
        for weak in [
            Lock {
                memory: 8,
                ..lock.clone()
            },
            Lock {
                passes: 1,
                ..lock.clone()
            },
            Lock {
                memory: u32::MAX,
                ..lock.clone()
            },
            Lock {
                salt: Vec::new(),
                ..lock.clone()
            },
        ] {
            assert_eq!(weak.derive(b"orange"), Err(Wrong));
        }
        assert!(lock.derive(b"orange").is_ok());
    }

    #[test]
    fn a_prepared_lock_opens_with_its_password() {
        let (lock, key) = Prepared::new(b"orange").unwrap().close().unwrap();
        assert_eq!(lock.open(b"orange").unwrap(), key);
        assert_eq!(lock.open(b"apple"), Err(Wrong));
        assert!(Prepared::new(b"").is_err());
    }

    #[test]
    fn a_change_is_noticed() {
        let key = new_key().unwrap();
        let nonce = random().unwrap();
        let mut text = encrypt(&key, &nonce, b"head", b"text").unwrap();
        assert_eq!(**decrypt(&key, &nonce, b"head", &text).unwrap(), *b"text");
        assert_eq!(decrypt(&key, &nonce, b"dead", &text), Err(Wrong));
        text[0] ^= 1;
        assert_eq!(decrypt(&key, &nonce, b"head", &text), Err(Wrong));
    }

    #[test]
    fn hexadecimal_is_read_and_written() {
        assert_eq!(hex::write(&[0, 171, 255]), "00abff");
        assert_eq!(hex::read("00abff"), Some(vec![0, 171, 255]));
        assert_eq!(hex::read("0"), None);
        assert_eq!(hex::read("zz"), None);
    }
}
