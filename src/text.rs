use crate::ended::{Ended, JOURNAL};
use crate::protocol::{News, Request, receive, send};
use rustix::termios::{LocalModes, OptionalActions, SpecialCodeIndex, tcgetattr, tcsetattr};
use std::fs::File;
use std::io::{self, Read, Write};
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::time::Duration;
use zeroize::Zeroizing;

const LONGEST: usize = 512;
const PAUSE: Duration = Duration::from_secs(1);

pub fn run(socket: &Path) -> Result<(), String> {
    talk(socket).map_err(|error| error.to_string())
}

fn talk(socket: &Path) -> io::Result<()> {
    let mut tty = File::options().read(true).write(true).open("/dev/tty")?;
    let mut modes = tcgetattr(&tty)?;
    modes.local_modes.remove(LocalModes::ISIG);
    modes.special_codes[SpecialCodeIndex::VEOF] = 0;
    tcsetattr(&tty, OptionalActions::Now, &modes)?;
    let host = std::fs::read_to_string("/proc/sys/kernel/hostname")?;
    writeln!(
        tty,
        "The login screen does not start. Its messages: journalctl -t zestlogin\n"
    )?;
    if let Some(Ended { report, seconds }) = Ended::of_the_environment() {
        let cause = report.cause();
        writeln!(
            tty,
            "{} ended after {seconds} s{cause}\n{}\n",
            report.name(),
            report
                .problem
                .unwrap_or_else(|| format!("Its messages: journalctl -t {JOURNAL}"))
        )?;
    }
    loop {
        let user = ask(&mut tty, &format!("{} login: ", host.trim()), false)?;
        if user.trim().is_empty() {
            continue;
        }
        match attempt(&mut tty, socket, user.trim()) {
            Ok(true) => return Ok(()),
            Ok(false) => {}
            Err(error) => {
                writeln!(tty, "The login service does not answer: {error}")?;
                std::thread::sleep(PAUSE);
            }
        }
        writeln!(tty)?;
    }
}

fn attempt(tty: &mut File, socket: &Path, user: &str) -> io::Result<bool> {
    let mut stream = UnixStream::connect(socket)?;
    let user = user.to_owned();
    send(&mut stream, &Request::Begin { user })?;
    loop {
        match receive(&mut stream)? {
            News::Note { text, .. } => writeln!(tty, "{text}")?,
            News::Ask { secret, prompt } => {
                let text = ask(tty, &prompt, secret)?;
                send(&mut stream, &Request::Answer { text })?;
            }
            News::Accepted => send(&mut stream, &Request::Start { session: None })?,
            News::Started => return Ok(true),
            News::Refused { reason } => {
                writeln!(tty, "{}", reason.as_deref().unwrap_or("Login incorrect"))?;
                return Ok(false);
            }
            News::Broken(text) => {
                writeln!(tty, "{text}")?;
                return Ok(false);
            }
        }
    }
}

fn ask(tty: &mut File, prompt: &str, secret: bool) -> io::Result<Zeroizing<String>> {
    let usual = tcgetattr(&*tty)?;
    let mut modes = usual.clone();
    modes.local_modes.set(LocalModes::ECHO, !secret);
    tcsetattr(&*tty, OptionalActions::Flush, &modes)?;
    write!(tty, "{prompt}")?;
    let answer = line(tty);
    tcsetattr(&*tty, OptionalActions::Now, &usual)?;
    if secret {
        writeln!(tty)?;
    }
    answer
}

fn line(from: &mut impl Read) -> io::Result<Zeroizing<String>> {
    let mut bytes = Zeroizing::new(Vec::with_capacity(LONGEST));
    let mut next = [0];
    loop {
        if from.read(&mut next)? == 0 {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        if next[0] == b'\n' {
            let text = std::str::from_utf8(&bytes).unwrap_or_default();
            return Ok(Zeroizing::new(text.to_owned()));
        }
        if bytes.len() < LONGEST {
            bytes.push(next[0]);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_ends_at_the_end_of_the_line() {
        let mut input: &[u8] = b"sam\norange\nleft";
        assert_eq!(*line(&mut input).unwrap(), "sam");
        assert_eq!(*line(&mut input).unwrap(), "orange");
        assert!(line(&mut input).is_err());
    }

    #[test]
    fn a_line_that_is_cut_inside_a_letter_is_empty() {
        let long = format!("{}é\n", "a".repeat(LONGEST - 1));
        assert_eq!(*line(&mut long.as_bytes()).unwrap(), "");
    }

    #[test]
    fn a_line_that_is_too_long_is_cut() {
        let input = [vec![b'a'; LONGEST + 9], vec![b'\n']].concat();
        assert_eq!(line(&mut input.as_slice()).unwrap().len(), LONGEST);
    }
}
