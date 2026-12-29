#![allow(unsafe_code)]

use rustix::fs::OFlags;
use rustix::ioctl::{Getter, IntegerSetter, NoArg, Setter, ioctl};
use rustix::termios::{InputModes, OptionalActions, tcgetattr, tcsetattr};
use std::fs::{File, OpenOptions, Permissions};
use std::io::{self, Write};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt, chown, fchown};

const ACTIVE: &str = "/sys/class/tty/tty0/active";
const CURRENT: &str = "/dev/tty0";
const CLEAR: &[u8] = b"\x1bc\x1b[H\x1b[2J\x1b[3J";
const TEXT: usize = 0;
const UNICODE: usize = 3;
const FREE: [u8; 6] = [7, 8, 9, 10, 11, 12];

#[repr(C)]
struct Switching {
    mode: u8,
    wait: u8,
    release: i16,
    acquire: i16,
    force: i16,
}

#[repr(C)]
struct State {
    active: u16,
    signal: u16,
    used: u16,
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

pub fn path(number: u8) -> String {
    format!("/dev/tty{number}")
}

pub fn show(number: u8) -> io::Result<()> {
    let console = open(CURRENT)?;
    let number = usize::from(number);
    unsafe {
        ioctl(&console, IntegerSetter::<0x5606>::new_usize(number))?;
        ioctl(&console, IntegerSetter::<0x5607>::new_usize(number))?;
    }
    Ok(())
}

pub fn active() -> Option<u8> {
    let name = std::fs::read_to_string(ACTIVE).ok()?;
    name.trim().strip_prefix("tty")?.parse().ok()
}

pub fn owner(number: u8) -> Option<u32> {
    std::fs::metadata(path(number))
        .ok()
        .map(|console| console.uid())
}

pub fn free(taken: &[u8]) -> io::Result<Option<u8>> {
    let console = open(CURRENT)?;
    let state = unsafe { ioctl(&console, Getter::<0x5603, State>::new())? };
    Ok(FREE
        .into_iter()
        .find(|number| state.used & (1 << number) == 0 && !taken.contains(number)))
}

pub fn give_back(number: u8) {
    let Ok(console) = open(CURRENT) else {
        return;
    };
    let _ = unsafe { ioctl(&console, IntegerSetter::<0x5608>::new_usize(number.into())) };
    let _ = chown(path(number), Some(0), None);
}

pub fn prepare(number: u8, owner: u32) -> io::Result<File> {
    let path = path(number);
    let old = open(&path)?;
    unsafe {
        ioctl(&old, IntegerSetter::<0x4B3A>::new_usize(TEXT))?;
        ioctl(&old, IntegerSetter::<0x4B45>::new_usize(UNICODE))?;
        ioctl(&old, Setter::<0x5602, Switching>::new(AUTOMATIC))?;
        ioctl(&old, NoArg::<0x5437>::new())?;
    }
    drop(old);
    let mut tty = open(&path)?;
    fchown(&tty, Some(owner), None)?;
    tty.set_permissions(Permissions::from_mode(0o600))?;
    let mut modes = tcgetattr(&tty)?;
    modes.input_modes |= InputModes::IUTF8;
    tcsetattr(&tty, OptionalActions::Now, &modes)?;
    tty.write_all(CLEAR)?;
    Ok(tty)
}
