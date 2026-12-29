use crate::seal::{Key, Wrong, decrypt, encrypt, hex, inner, new_key, random};
use hkdf::Hkdf;
use serde::{Deserialize, Serialize};
use sha2::Sha256;
use std::io;
use x25519_dalek::{PublicKey, StaticSecret};
use zeroize::Zeroizing;

const BOUND: &[u8] = b"zestsecrets slot";

#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum Kind {
    Recovery,
    Login,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct Slot {
    pub kind: Kind,
    #[serde(with = "hex")]
    pub public: Vec<u8>,
    #[serde(with = "hex")]
    sender: Vec<u8>,
    #[serde(with = "hex")]
    nonce: Vec<u8>,
    #[serde(with = "hex")]
    key: Vec<u8>,
}

pub fn public(secret: &Key) -> [u8; 32] {
    PublicKey::from(&StaticSecret::from(**secret)).to_bytes()
}

fn agree(ours: &Key, theirs: &[u8], sender: &[u8], receiver: &[u8]) -> Result<Key, Wrong> {
    let theirs: [u8; 32] = theirs.try_into().map_err(|_| Wrong)?;
    let shared = StaticSecret::from(**ours).diffie_hellman(&PublicKey::from(theirs));
    if !shared.was_contributory() {
        return Err(Wrong);
    }
    let mut key = Key::default();
    Hkdf::<Sha256>::new(Some(&[sender, receiver].concat()), shared.as_bytes())
        .expand(BOUND, &mut *key)
        .map_err(|_| Wrong)?;
    Ok(key)
}

impl Slot {
    pub fn new(kind: Kind, receiver: &[u8], key: &Key) -> io::Result<Self> {
        let failed = |_| io::Error::other("the key of the slot is not usable");
        let ours = new_key()?;
        let sender = public(&ours);
        let nonce = random::<24>()?;
        let outer = agree(&ours, receiver, &sender, receiver).map_err(failed)?;
        Ok(Self {
            kind,
            public: receiver.to_vec(),
            sender: sender.to_vec(),
            nonce: nonce.to_vec(),
            key: encrypt(&outer, &nonce, BOUND, &**key).map_err(failed)?,
        })
    }

    pub fn open(&self, secret: &Key) -> Result<Key, Wrong> {
        let outer = agree(secret, &self.sender, &self.sender, &public(secret))?;
        inner(&decrypt(&outer, &self.nonce, BOUND, &self.key)?)
    }

    pub fn closed_again(&self, key: &Key) -> io::Result<Self> {
        Self::new(self.kind, &self.public, key)
    }
}

pub fn find(slots: &[Slot], kind: Kind) -> Option<&Slot> {
    slots.iter().find(|slot| slot.kind == kind)
}

pub fn stretch(bytes: &[u8], purpose: &[u8]) -> Result<Key, Wrong> {
    let mut key = Zeroizing::new([0; 32]);
    Hkdf::<Sha256>::new(None, bytes)
        .expand(purpose, &mut *key)
        .map_err(|_| Wrong)?;
    Ok(key)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_secret_of_the_slot_opens_it() {
        let (secret, other) = (new_key().unwrap(), new_key().unwrap());
        let key = new_key().unwrap();
        let slot = Slot::new(Kind::Recovery, &public(&secret), &key).unwrap();
        assert_eq!(slot.open(&secret).unwrap(), key);
        assert_eq!(slot.open(&other), Err(Wrong));
        let next = new_key().unwrap();
        let again = slot.closed_again(&next).unwrap();
        assert_eq!(again.open(&secret).unwrap(), next);
        assert_ne!(again.sender, slot.sender);
    }

    #[test]
    fn a_public_key_that_gives_the_key_away_is_refused() {
        let key = new_key().unwrap();
        assert!(Slot::new(Kind::Login, &[0; 32], &key).is_err());
        assert!(Slot::new(Kind::Login, &[1; 31], &key).is_err());
        let secret = new_key().unwrap();
        let slot = Slot::new(Kind::Login, &public(&secret), &key).unwrap();
        let empty = Slot {
            sender: vec![0; 32],
            ..slot
        };
        assert_eq!(empty.open(&secret), Err(Wrong));
    }
}
