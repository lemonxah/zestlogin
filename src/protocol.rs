use serde::{Deserialize, Serialize};
use std::io::{self, Read, Write};
use zeroize::Zeroizing;

const LONGEST: u32 = 1 << 16;

#[derive(Serialize, Deserialize, Clone, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum Request {
    Begin { user: String },
    Touch { user: String },
    Answer { text: Zeroizing<String> },
    Start { session: Option<String> },
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum News {
    Note { error: bool, text: String },
    Ask { secret: bool, prompt: String },
    Accepted,
    Refused { reason: Option<String> },
    Started,
    Broken(String),
}

pub fn send<T: Serialize>(stream: &mut impl Write, message: &T) -> io::Result<()> {
    let payload = Zeroizing::new(serde_json::to_vec(message)?);
    let length = u32::try_from(payload.len()).map_err(io::Error::other)?;
    stream.write_all(&length.to_ne_bytes())?;
    stream.write_all(&payload)?;
    stream.flush()
}

pub fn receive<T: for<'a> Deserialize<'a>>(stream: &mut impl Read) -> io::Result<T> {
    let mut length = [0; 4];
    stream.read_exact(&mut length)?;
    let length = u32::from_ne_bytes(length);
    if length > LONGEST {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("a message of {length} bytes is too long"),
        ));
    }
    let mut payload = Zeroizing::new(vec![0; length as usize]);
    stream.read_exact(&mut payload)?;
    serde_json::from_slice(&payload).map_err(io::Error::from)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_sent_is_received() {
        let mut bytes = Vec::new();
        let begin = Request::Begin { user: "sam".into() };
        let answer = Request::Answer {
            text: Zeroizing::new("orange".into()),
        };
        send(&mut bytes, &begin).unwrap();
        send(&mut bytes, &answer).unwrap();
        let mut left = bytes.as_slice();
        assert!(receive::<Request>(&mut left).unwrap() == begin);
        assert!(receive::<Request>(&mut left).unwrap() == answer);
        assert_eq!(
            receive::<Request>(&mut left).err().unwrap().kind(),
            io::ErrorKind::UnexpectedEof
        );
    }

    #[test]
    fn a_message_that_is_too_long_is_refused() {
        let mut bytes: &[u8] = &u32::MAX.to_ne_bytes();
        assert_eq!(
            receive::<News>(&mut bytes).unwrap_err().kind(),
            io::ErrorKind::InvalidData
        );
    }
}
