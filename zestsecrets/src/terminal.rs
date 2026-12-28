use rustix::termios::{LocalModes, OptionalActions, isatty, tcgetattr, tcsetattr};
use std::fs::File;
use std::io::{self, ErrorKind, Read, Write};
use zeroize::Zeroizing;

const LONGEST: usize = 1 << 16;

fn line(from: &mut impl Read) -> io::Result<Zeroizing<Vec<u8>>> {
    let mut bytes = Zeroizing::new(Vec::with_capacity(512));
    let mut next = [0];
    while from.read(&mut next)? == 1 && next[0] != b'\n' {
        if bytes.len() == LONGEST {
            return Err(ErrorKind::FileTooLarge.into());
        }
        bytes.push(next[0]);
    }
    Ok(bytes)
}

pub fn ask(prompt: &str) -> io::Result<Zeroizing<Vec<u8>>> {
    let mut tty = File::options().read(true).write(true).open("/dev/tty")?;
    let usual = tcgetattr(&tty)?;
    let mut modes = usual.clone();
    modes.local_modes.remove(LocalModes::ECHO);
    write!(tty, "{prompt}")?;
    tcsetattr(&tty, OptionalActions::Flush, &modes)?;
    let answer = line(&mut tty);
    tcsetattr(&tty, OptionalActions::Now, &usual)?;
    writeln!(tty)?;
    answer
}

pub fn ask_twice(prompt: &str) -> io::Result<Zeroizing<Vec<u8>>> {
    let first = ask(prompt)?;
    if first == ask("Repeat: ")? {
        Ok(first)
    } else {
        Err(io::Error::other("the two are not the same"))
    }
}

pub fn input() -> io::Result<Zeroizing<Vec<u8>>> {
    let mut bytes = Zeroizing::new(Vec::with_capacity(4096));
    io::stdin().read_to_end(&mut bytes)?;
    Ok(bytes)
}

pub fn secret() -> io::Result<Zeroizing<Vec<u8>>> {
    if isatty(io::stdin()) {
        return ask("Secret: ");
    }
    let mut bytes = input()?;
    if bytes.last() == Some(&b'\n') {
        bytes.pop();
    }
    Ok(bytes)
}
