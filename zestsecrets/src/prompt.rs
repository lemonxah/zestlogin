use std::collections::BTreeMap;
use std::io::{self, ErrorKind};
use std::process::Stdio;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};
use zeroize::Zeroizing;

pub const PROGRAM: &str = "ZESTSECRETS_PINENTRY";

pub struct Prompt {
    _child: Child,
    input: ChildStdin,
    output: BufReader<ChildStdout>,
}

fn escape(text: &str) -> String {
    text.replace('%', "%25")
        .replace('\n', "%0A")
        .replace('\r', "%0D")
}

fn unescape(text: &str) -> Zeroizing<Vec<u8>> {
    let mut found = Zeroizing::new(Vec::with_capacity(text.len()));
    let mut rest = text.as_bytes();
    while let Some((first, after)) = rest.split_first() {
        let code = after
            .get(..2)
            .filter(|_| *first == b'%')
            .and_then(|code| u8::from_str_radix(std::str::from_utf8(code).ok()?, 16).ok());
        if let Some(byte) = code {
            found.push(byte);
            rest = &after[2..];
        } else {
            found.push(*first);
            rest = after;
        }
    }
    found
}

impl Prompt {
    pub async fn open(environment: &BTreeMap<String, String>) -> io::Result<Self> {
        let program = std::env::var(PROGRAM).unwrap_or_else(|_| "pinentry".into());
        let mut child = Command::new(program)
            .envs(environment)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .kill_on_drop(true)
            .spawn()?;
        let missing = || io::Error::from(ErrorKind::BrokenPipe);
        let input = child.stdin.take().ok_or_else(missing)?;
        let output = BufReader::new(child.stdout.take().ok_or_else(missing)?);
        let mut prompt = Self {
            _child: child,
            input,
            output,
        };
        prompt.answer().await?;
        Ok(prompt)
    }

    async fn answer(&mut self) -> io::Result<Option<Zeroizing<Vec<u8>>>> {
        let mut data = Zeroizing::new(Vec::new());
        loop {
            let mut line = Zeroizing::new(String::new());
            if self.output.read_line(&mut line).await? == 0 {
                return Err(ErrorKind::UnexpectedEof.into());
            }
            let text = line.trim_end_matches('\n');
            if let Some(part) = text.strip_prefix("D ") {
                data = unescape(part);
            } else if text == "OK" || text.starts_with("OK ") {
                return Ok(Some(data));
            } else if text.starts_with("ERR") {
                return Ok(None);
            }
        }
    }

    async fn order(&mut self, line: &str) -> io::Result<Option<Zeroizing<Vec<u8>>>> {
        self.input.write_all(format!("{line}\n").as_bytes()).await?;
        self.answer().await
    }

    pub async fn ask(
        &mut self,
        description: &str,
        problem: Option<&str>,
        repeat: bool,
    ) -> io::Result<Option<Zeroizing<Vec<u8>>>> {
        self.order("SETTITLE zestsecrets").await?;
        self.order("SETPROMPT Password:").await?;
        self.order(&format!("SETDESC {}", escape(description)))
            .await?;
        if let Some(problem) = problem {
            self.order(&format!("SETERROR {}", escape(problem))).await?;
        }
        if repeat {
            self.order("SETREPEAT Repeat:").await?;
        }
        self.order("GETPIN").await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_survives_the_way_to_pinentry_and_back() {
        for text in ["plain", "50% off\nnext\r", "%41", "ünï"] {
            assert_eq!(**unescape(&escape(text)), *text.as_bytes());
        }
        assert_eq!(**unescape("%"), *b"%");
        assert_eq!(**unescape("%zz"), *b"%zz");
    }
}
