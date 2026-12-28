use aes::Aes128;
use cbc::cipher::block_padding::Pkcs7;
use cbc::cipher::{BlockModeDecrypt, BlockModeEncrypt, KeyIvInit};
use hkdf::Hkdf;
use num_bigint::BigUint;
use sha2::Sha256;
use std::io;
use zeroize::Zeroizing;

pub const PLAIN: &str = "plain";
pub const ENCRYPTED: &str = "dh-ietf1024-sha256-aes128-cbc-pkcs7";

const SIZE: usize = 128;
const PRIME: &str = "FFFFFFFFFFFFFFFFC90FDAA22168C234C4C6628B80DC1CD129024E088A67CC74\
020BBEA63B139B22514A08798E3404DDEF9519B3CD3A431B302B0A6DF25F1437\
4FE1356D6D51C245E485B576625E7EC6F44C42E9A637ED6B0BFF5CB6F406B7ED\
EE386BFB5A899FA5AE9F24117C4B1FE649286651ECE65381FFFFFFFFFFFFFFFF";

pub enum Transport {
    Plain,
    Encrypted(Zeroizing<[u8; 16]>),
}

pub struct Offer {
    secret: BigUint,
    pub public: Vec<u8>,
}

fn prime() -> BigUint {
    BigUint::parse_bytes(PRIME.as_bytes(), 16).unwrap_or_default()
}

fn wide(number: &BigUint) -> Zeroizing<Vec<u8>> {
    let bytes = Zeroizing::new(number.to_bytes_be());
    let mut wide = Zeroizing::new(vec![0; SIZE.saturating_sub(bytes.len())]);
    wide.extend_from_slice(&bytes);
    wide
}

impl Offer {
    pub fn new() -> io::Result<Self> {
        let mut bytes = Zeroizing::new([0; SIZE]);
        getrandom::fill(&mut *bytes).map_err(io::Error::other)?;
        let secret = BigUint::from_bytes_be(&*bytes);
        let public = wide(&BigUint::from(2u8).modpow(&secret, &prime())).to_vec();
        Ok(Self { secret, public })
    }

    pub fn accept(&self, theirs: &[u8]) -> Option<Transport> {
        let theirs = BigUint::from_bytes_be(theirs);
        let one = BigUint::from(1u8);
        if theirs <= one || theirs >= prime() - one {
            return None;
        }
        let shared = wide(&theirs.modpow(&self.secret, &prime()));
        let mut key = Zeroizing::new([0; 16]);
        Hkdf::<Sha256>::new(None, &shared)
            .expand(&[], &mut *key)
            .ok()?;
        Some(Transport::Encrypted(key))
    }
}

impl Transport {
    pub fn wrap(&self, secret: &[u8]) -> io::Result<(Vec<u8>, Vec<u8>)> {
        match self {
            Self::Plain => Ok((Vec::new(), secret.to_vec())),
            Self::Encrypted(key) => {
                let start = crate::seal::random::<16>()?;
                let text = cbc::Encryptor::<Aes128>::new((&**key).into(), &start.into())
                    .encrypt_padded_vec::<Pkcs7>(secret);
                Ok((start.to_vec(), text))
            }
        }
    }

    pub fn unwrap(&self, start: &[u8], text: &[u8]) -> Option<Zeroizing<Vec<u8>>> {
        match self {
            Self::Plain => Some(Zeroizing::new(text.to_vec())),
            Self::Encrypted(key) => {
                let start: [u8; 16] = start.try_into().ok()?;
                cbc::Decryptor::<Aes128>::new((&**key).into(), &start.into())
                    .decrypt_padded_vec::<Pkcs7>(text)
                    .ok()
                    .map(Zeroizing::new)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_sides_read_each_other() {
        let (ours, theirs) = (Offer::new().unwrap(), Offer::new().unwrap());
        assert_eq!(ours.public.len(), SIZE);
        let one = ours.accept(&theirs.public).unwrap();
        let other = theirs.accept(&ours.public).unwrap();
        for text in ["", "a word", "sixteen letters!"] {
            let (start, wrapped) = one.wrap(text.as_bytes()).unwrap();
            assert!(text.is_empty() || !wrapped.starts_with(text.as_bytes()));
            assert_eq!(**other.unwrap(&start, &wrapped).unwrap(), *text.as_bytes());
        }
        assert!(other.unwrap(&[0; 16], b"short").is_none());
        assert!(other.unwrap(b"", &[0; 16]).is_none());
    }

    #[test]
    fn numbers_that_give_the_key_away_are_refused() {
        let ours = Offer::new().unwrap();
        let last = prime() - BigUint::from(1u8);
        for number in [BigUint::default(), BigUint::from(1u8), last, prime()] {
            assert!(ours.accept(&number.to_bytes_be()).is_none());
        }
    }
}
