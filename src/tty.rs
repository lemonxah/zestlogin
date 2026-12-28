#![allow(unsafe_code)]

use rustix::fs::OFlags;
use rustix::ioctl::{IntegerSetter, NoArg, Setter, ioctl};
use rustix::termios::{InputModes, OptionalActions, tcgetattr, tcsetattr};
use std::fs::{File, OpenOptions, Permissions};
use std::io::{self, Write};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt, fchown};

pub const NUMBER: u8 = 1;
pub const PATH: &str = "/dev/tty1";

const CURRENT: &str = "/dev/tty0";
const CLEAR: &[u8] = b"\x1bc\x1b[H\x1b[2J\x1b[3J";
const TEXT: usize = 0;
const UNICODE: usize = 3;

#[repr(C)]
struct Switching {
    mode: u8,
    wait: u8,
    release: i16,
    acquire: i16,
    force: i16,
}

const AUTOMATIC: Switching = Switching {
    mode: 0,
    wait: 0,
    release: 0,
    acquire: 0,
    force: 0,
};

fn open(path: &str) -> io::Result<File> {
    OpenOptions::new()
        .read(true)
        .write(true)
        .custom_flags(OFlags::NOCTTY.bits().cast_signed())
        .open(path)
}

pub fn show() -> io::Result<()> {
    let console = open(CURRENT)?;
    let number = usize::from(NUMBER);
    unsafe {
        ioctl(&console, IntegerSetter::<0x5606>::new_usize(number))?;
        ioctl(&console, IntegerSetter::<0x5607>::new_usize(number))?;
    }
    Ok(())
}

pub fn prepare(owner: u32) -> io::Result<File> {
    let old = open(PATH)?;
    unsafe {
        ioctl(&old, IntegerSetter::<0x4B3A>::new_usize(TEXT))?;
        ioctl(&old, IntegerSetter::<0x4B45>::new_usize(UNICODE))?;
        ioctl(&old, Setter::<0x5602, Switching>::new(AUTOMATIC))?;
        ioctl(&old, NoArg::<0x5437>::new())?;
    }
    drop(old);
    let mut tty = open(PATH)?;
    fchown(&tty, Some(owner), None)?;
    tty.set_permissions(Permissions::from_mode(0o600))?;
    let mut modes = tcgetattr(&tty)?;
    modes.input_modes |= InputModes::IUTF8;
    tcsetattr(&tty, OptionalActions::Now, &modes)?;
    tty.write_all(CLEAR)?;
    Ok(tty)
}
