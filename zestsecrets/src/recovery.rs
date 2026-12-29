use crate::seal::{Key, random};
use crate::slot::stretch;
use sha2::{Digest, Sha256};
use std::io;
use zeroize::Zeroizing;

const LETTERS: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";
const PURPOSE: &[u8] = b"zestsecrets recovery key";
const SIZE: usize = 20;
const LENGTH: usize = 36;
const GROUP: usize = 4;

fn write(bytes: &[u8]) -> Zeroizing<String> {
    let mut hash = Sha256::new();
    hash.update(PURPOSE);
    hash.update(bytes);
    let mut all = Zeroizing::new(bytes.to_vec());
    all.extend_from_slice(&hash.finalize()[..3]);
    let bit = |at: usize| all.get(at / 8).copied().unwrap_or_default() >> (7 - at % 8) & 1;
    let mut text = Zeroizing::new(String::with_capacity(LENGTH + LENGTH / GROUP));
    for place in 0..LENGTH {
        if place > 0 && place % GROUP == 0 {
            text.push('-');
        }
        let number = (0..5).fold(0, |number, next| number << 1 | bit(place * 5 + next));
        text.push(LETTERS[usize::from(number)].into());
    }
    text
}

fn number(letter: char) -> Option<u8> {
    let letter = match letter.to_ascii_uppercase() {
        'O' => '0',
        'I' | 'L' => '1',
        letter => letter,
    };
    let place = LETTERS
        .iter()
        .position(|known| char::from(*known) == letter)?;
    place.try_into().ok()
}

fn bytes(text: &str) -> Option<Zeroizing<Vec<u8>>> {
    let mut numbers = Zeroizing::new(Vec::with_capacity(LENGTH));
    for letter in text.chars().filter(|letter| !" -\t\r\n".contains(*letter)) {
        if numbers.len() == LENGTH {
            return None;
        }
        numbers.push(number(letter)?);
    }
    let mut found = Zeroizing::new(vec![0; SIZE]);
    for at in 0..SIZE * 8 {
        let bit = numbers.get(at / 5)? >> (4 - at % 5) & 1;
        found[at / 8] |= bit << (7 - at % 8);
    }
    let again = write(&found);
    let again = again.chars().filter(|letter| *letter != '-');
    again
        .map(number)
        .eq(numbers.iter().copied().map(Some))
        .then_some(found)
}

pub fn read(text: &str) -> Option<Key> {
    stretch(&bytes(text)?, PURPOSE).ok()
}

pub fn new() -> io::Result<(Zeroizing<String>, Key)> {
    let bytes = Zeroizing::new(random::<SIZE>()?);
    let key = stretch(&*bytes, PURPOSE).map_err(|_| io::Error::other("no key can be made"))?;
    Ok((write(&*bytes), key))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_key_is_read_as_it_was_written() {
        for _ in 0..50 {
            let (text, key) = new().unwrap();
            assert_eq!(text.len(), 44);
            assert_eq!(read(&text).unwrap(), key);
            let typed = text.to_lowercase().replace('-', " ").replace('0', "o");
            assert_eq!(read(&typed.replace('1', "l")).unwrap(), key);
        }
    }

    #[test]
    fn a_typing_mistake_is_noticed() {
        let (text, _) = new().unwrap();
        for (place, letter) in text.char_indices().filter(|(_, letter)| *letter != '-') {
            let other = if letter == '7' { "8" } else { "7" };
            let mut wrong = text.to_string();
            wrong.replace_range(place..=place, other);
            assert!(read(&wrong).is_none(), "{place}");
        }
        assert!(read("").is_none());
        assert!(read(&text[..40]).is_none());
        assert!(read(&format!("{}7", *text)).is_none());
        assert!(read(&text.replace('-', "_")).is_none());
    }
}
