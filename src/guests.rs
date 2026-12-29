use crate::control::{self, Answer, Call};
use crate::place::{self, HOME, Place, SEAT};
use crate::tty;
use nix::sys::signal::{Signal, kill};
use nix::unistd::Pid;
use rustix::fs::inotify::{self, CreateFlags, WatchFlags};
use std::fs::Permissions;
use std::io::{self, ErrorKind, Write};
use std::os::fd::OwnedFd;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::pin::{Pin, pin};
use std::process::Stdio;
use std::task::{Context, Poll};
use std::time::Duration;
use tokio::io::{AsyncRead, ReadBuf};
use tokio::net::{UnixListener, UnixStream};
use tokio::process::{Child, Command};
use tokio::task::JoinHandle;
use tokio::time::{Instant, MissedTickBehavior, interval_at, sleep_until, timeout};

pub const GREETS: u8 = b'l';
pub const HOLDS: u8 = b'h';

const SEATS: &str = "/run/systemd/seats";
const LONGEST: usize = 512;
const WATCH_STACK: usize = 64 * 1024;
const MOST: usize = 32;
const MOST_OF_ONE: usize = 8;
const AGAIN: Duration = Duration::from_secs(5);
const LOOK: Duration = Duration::from_secs(1);
const CLOSING: Duration = Duration::from_secs(20);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Home {
    Greets,
    Holds,
    Rests,
}

struct Link {
    stream: UnixStream,
    user: u32,
    locks: bool,
    is_deaf: bool,
    heard: Vec<u8>,
}

impl Link {
    fn answer(&mut self, answer: &Answer) {
        let mut bytes = Vec::new();
        let is_whole = crate::protocol::send(&mut bytes, answer).is_ok()
            && rustix::io::write(&self.stream, &bytes).is_ok_and(|length| length == bytes.len());
        self.is_deaf |= !is_whole;
    }
}

struct Guest {
    place: Place,
    child: Child,
    link: UnixStream,
    greets: bool,
    from: u8,
}

pub struct Guests {
    file: PathBuf,
    listener: Option<UnixListener>,
    links: Vec<Link>,
    next: usize,
    guests: Vec<Guest>,
    leaving: Vec<JoinHandle<()>>,
    seats: Option<UnixStream>,
    look_for_seats: Option<Instant>,
}

enum Event {
    Came(io::Result<UnixStream>),
    Said(usize, Vec<Call>),
    Left(usize),
    Told(usize, u8),
    Gone(usize),
    Seats,
}

fn read(
    stream: &mut UnixStream,
    context: &mut Context<'_>,
    bytes: &mut [u8],
) -> Poll<Option<usize>> {
    let mut buffer = ReadBuf::new(bytes);
    match Pin::new(stream).poll_read(context, &mut buffer) {
        Poll::Ready(Ok(())) if !buffer.filled().is_empty() => {
            Poll::Ready(Some(buffer.filled().len()))
        }
        Poll::Ready(_) => Poll::Ready(None),
        Poll::Pending => Poll::Pending,
    }
}

fn calls(heard: &mut Vec<u8>) -> Option<Vec<Call>> {
    let mut found = Vec::new();
    while let Some((head, rest)) = heard.split_first_chunk::<4>() {
        let length = u32::from_ne_bytes(*head) as usize;
        if length > LONGEST {
            return None;
        }
        let Some(words) = rest.get(..length) else {
            break;
        };
        found.push(serde_json::from_slice(words).ok()?);
        heard.drain(..4 + length);
    }
    Some(found)
}

fn listen() -> io::Result<UnixListener> {
    match std::fs::remove_file(control::PATH) {
        Err(error) if error.kind() != ErrorKind::NotFound => return Err(error),
        _ => {}
    }
    let listener = UnixListener::bind(control::PATH)?;
    std::fs::set_permissions(control::PATH, Permissions::from_mode(0o666))?;
    Ok(listener)
}

fn watch_seats() -> io::Result<UnixStream> {
    let watch = inotify::init(CreateFlags::CLOEXEC)?;
    let changes = WatchFlags::CREATE | WatchFlags::MOVED_TO | WatchFlags::DELETE;
    inotify::add_watch(&watch, SEATS, changes)?;
    let (ours, mut theirs) = std::os::unix::net::UnixStream::pair()?;
    ours.set_nonblocking(true)?;
    std::thread::Builder::new()
        .stack_size(WATCH_STACK)
        .spawn(move || {
            let mut part = [0; 4096];
            while rustix::io::read(&watch, &mut part).is_ok_and(|length| length > 0) {
                if theirs.write_all(&[0]).is_err() {
                    return;
                }
            }
        })?;
    UnixStream::from_std(ours)
}

async fn graphical_seats() -> Vec<String> {
    let Ok(entries) = std::fs::read_dir(SEATS) else {
        return Vec::new();
    };
    let mut seats = Vec::new();
    for entry in entries.filter_map(Result::ok) {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name == SEAT || !place::is_a_seat(&name) {
            continue;
        }
        let shown = Command::new("loginctl")
            .args(["show-seat", &name, "-p", "CanGraphical", "--value"])
            .stdin(Stdio::null())
            .output()
            .await;
        if shown.is_ok_and(|shown| shown.stdout.trim_ascii() == b"yes") {
            seats.push(name);
        }
    }
    seats
}

async fn seats_from(start: Option<Instant>) -> Vec<String> {
    match start {
        Some(start) => sleep_until(start).await,
        None => std::future::pending().await,
    }
    graphical_seats().await
}

impl Guests {
    pub fn new(file: &Path) -> Self {
        let listener = listen()
            .inspect_err(|error| eprintln!("zestlogin: {}: {error}", control::PATH))
            .ok();
        let seats = watch_seats()
            .inspect_err(|error| eprintln!("zestlogin: {SEATS}: {error}"))
            .ok();
        Self {
            file: file.to_owned(),
            listener,
            links: Vec::new(),
            next: 0,
            guests: Vec::new(),
            leaving: Vec::new(),
            look_for_seats: seats.is_some().then(Instant::now),
            seats,
        }
    }

    pub fn are_here(&self) -> bool {
        !self.guests.is_empty()
    }

    pub fn are_none(&self) -> bool {
        self.guests.is_empty() && !self.links.iter().any(|link| link.locks)
    }

    fn poll(&mut self, context: &mut Context<'_>) -> Poll<Event> {
        for (at, guest) in self.guests.iter_mut().enumerate() {
            let mut word = [0];
            match read(&mut guest.link, context, &mut word) {
                Poll::Ready(Some(_)) => return Poll::Ready(Event::Told(at, word[0])),
                Poll::Ready(None) => return Poll::Ready(Event::Gone(at)),
                Poll::Pending => {}
            }
        }
        let mut part = [0; LONGEST];
        if let Some(seats) = &mut self.seats
            && let Poll::Ready(more) = read(seats, context, &mut part)
        {
            if more.is_none() {
                self.seats = None;
            }
            return Poll::Ready(Event::Seats);
        }
        let turns = self.links.len() + 1;
        for turn in 0..turns {
            let at = (self.next + turn) % turns;
            let Some(link) = self.links.get_mut(at) else {
                if let Some(listener) = &self.listener
                    && let Poll::Ready(came) = listener.poll_accept(context)
                {
                    self.next = 0;
                    return Poll::Ready(Event::Came(came.map(|(stream, _)| stream)));
                }
                continue;
            };
            if let Poll::Ready(length) = read(&mut link.stream, context, &mut part) {
                self.next = at + 1;
                let Some(length) = length else {
                    return Poll::Ready(Event::Left(at));
                };
                link.heard.extend_from_slice(&part[..length]);
                return Poll::Ready(match calls(&mut link.heard) {
                    Some(calls) => Event::Said(at, calls),
                    None => Event::Left(at),
                });
            }
        }
        Poll::Pending
    }

    pub async fn tend(&mut self, home: Home) {
        let mut look = self.look_for_seats;
        let mut looking = pin!(seats_from(look));
        let mut ticks = interval_at(Instant::now() + LOOK, LOOK);
        ticks.set_missed_tick_behavior(MissedTickBehavior::Delay);
        loop {
            if look != self.look_for_seats {
                look = self.look_for_seats;
                looking.set(seats_from(look));
            }
            let event = tokio::select! {
                event = std::future::poll_fn(|context| self.poll(context)) => event,
                seats = &mut looking => {
                    self.use_seats(&seats);
                    look = None;
                    looking.set(seats_from(None));
                    continue;
                }
                _ = ticks.tick(), if home == Home::Rests => {
                    if tty::active() == Some(HOME) {
                        return;
                    }
                    continue;
                }
            };
            match event {
                Event::Came(stream) => self.welcome(stream),
                Event::Said(at, calls) => {
                    let wants_home = calls
                        .into_iter()
                        .map(|call| self.hear(at, call, home))
                        .fold(false, |wants, more| wants | more);
                    self.links.retain(|link| !link.is_deaf);
                    if wants_home {
                        return;
                    }
                }
                Event::Left(at) => drop(self.links.remove(at)),
                Event::Told(at, word) => self.guests[at].greets = word == GREETS,
                Event::Gone(at) => {
                    self.see_off(at, home);
                    if home == Home::Rests && tty::active() == Some(HOME) {
                        return;
                    }
                }
                Event::Seats => self.look_for_seats = Some(Instant::now()),
            }
        }
    }

    fn welcome(&mut self, stream: io::Result<UnixStream>) {
        let Ok(stream) = stream else {
            return;
        };
        let Ok(user) = stream.peer_cred().map(|peer| peer.uid()) else {
            return;
        };
        let same = self.links.iter().filter(|link| link.user == user).count();
        if user == 0 || (self.links.len() < MOST && same < MOST_OF_ONE) {
            self.links.push(Link {
                stream,
                user,
                locks: false,
                is_deaf: false,
                heard: Vec::new(),
            });
        }
    }

    fn hear(&mut self, at: usize, call: Call, home: Home) -> bool {
        let user = self.links[at].user;
        match call {
            Call::Locked => {
                self.links[at].locks = true;
                false
            }
            Call::Open { user: wanted } => {
                if user == 0 {
                    for link in &mut self.links {
                        if link.locks && link.user == wanted {
                            link.answer(&Answer::Open);
                        }
                    }
                }
                self.links[at].answer(&Answer::Done);
                false
            }
            Call::Switch => {
                let (reply, wants_home) = self.switch(user, home);
                self.links[at].answer(&reply);
                wants_home
            }
        }
    }

    fn switch(&mut self, user: u32, home: Home) -> (Answer, bool) {
        let refused = |reason: &str| (Answer::Refused(reason.to_owned()), false);
        let Some(from) = tty::active() else {
            return refused("this computer has no consoles to switch between");
        };
        if user != 0 {
            if tty::owner(from) != Some(user) {
                return refused("another session is shown");
            }
            let is_locked = self
                .links
                .iter()
                .any(|link| link.locks && link.user == user);
            if !is_locked {
                return (Answer::NotLocked, false);
            }
        }
        if home == Home::Rests {
            return (Answer::Done, true);
        }
        let waiting = self
            .guests
            .iter()
            .filter(|guest| guest.greets)
            .find_map(|guest| guest.place.console);
        let there = match waiting {
            Some(number) => Some(number),
            None => (home == Home::Greets).then_some(HOME),
        };
        let shown = match there {
            Some(number) => tty::show(number),
            None => self.invite(from),
        };
        match shown {
            Ok(()) => (Answer::Done, false),
            Err(error) => {
                eprintln!("zestlogin: there is no second login screen: {error}");
                refused("there is no console left for another login screen")
            }
        }
    }

    fn invite(&mut self, from: u8) -> io::Result<()> {
        let taken = self.guests.iter().filter_map(|guest| guest.place.console);
        let taken: Vec<u8> = taken.collect();
        let number = tty::free(&taken)?.ok_or(ErrorKind::NotFound)?;
        self.start(Place::console(number), from)
    }

    fn start(&mut self, place: Place, from: u8) -> io::Result<()> {
        let (ours, theirs) = std::os::unix::net::UnixStream::pair()?;
        ours.set_nonblocking(true)?;
        let link = UnixStream::from_std(ours)?;
        let mut command = Command::new("/proc/self/exe");
        command.arg0("zestlogin").arg("serve");
        command.args(place.arguments());
        if place.console.is_some() {
            command.arg("--guest");
        }
        command.arg("--config").arg(&self.file);
        command.stdin(Stdio::null()).stdout(OwnedFd::from(theirs));
        self.guests.push(Guest {
            place,
            child: command.spawn()?,
            link,
            greets: true,
            from,
        });
        Ok(())
    }

    fn see_off(&mut self, at: usize, home: Home) {
        let mut guest = self.guests.remove(at);
        self.leaving.retain(|leaving| !leaving.is_finished());
        self.leaving.push(tokio::spawn(async move {
            let _ = guest.child.wait().await;
        }));
        let Some(number) = guest.place.console else {
            self.look_for_seats = Some(Instant::now() + AGAIN);
            return;
        };
        if tty::active() == Some(number) {
            let mut others: Vec<u8> = self
                .guests
                .iter()
                .filter_map(|guest| guest.place.console)
                .collect();
            if home != Home::Rests {
                others.push(HOME);
            }
            let back = if others.contains(&guest.from) {
                guest.from
            } else {
                others.last().copied().unwrap_or(HOME)
            };
            if let Err(error) = tty::show(back) {
                eprintln!("zestlogin: the last console is not shown: {error}");
            }
        }
        tty::give_back(number);
    }

    fn use_seats(&mut self, seats: &[String]) {
        self.look_for_seats = None;
        for guest in &self.guests {
            let place = &guest.place;
            if place.console.is_none() && !seats.contains(&place.seat) {
                end(guest);
            }
        }
        for seat in seats {
            if self.guests.iter().any(|guest| guest.place.seat == *seat) {
                continue;
            }
            eprintln!("zestlogin: {seat} gets a login screen");
            if let Err(error) = self.start(Place::seat(seat), HOME) {
                eprintln!("zestlogin: {seat}: {error}");
            }
        }
    }

    pub async fn close(&mut self) {
        for guest in &self.guests {
            end(guest);
        }
        let all = async {
            for guest in &mut self.guests {
                let _ = guest.child.wait().await;
            }
            for leaving in self.leaving.drain(..) {
                let _ = leaving.await;
            }
        };
        if timeout(CLOSING, all).await.is_err() {
            eprintln!("zestlogin: a login screen on another console does not end");
        }
    }
}

fn end(guest: &Guest) {
    if let Some(id) = guest.child.id() {
        let _ = kill(Pid::from_raw(id.cast_signed()), Signal::SIGTERM);
    }
}

pub fn tell(word: u8) {
    let _ = rustix::io::write(rustix::stdio::stdout(), &[word]);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn message(call: &Call) -> Vec<u8> {
        let mut bytes = Vec::new();
        crate::protocol::send(&mut bytes, call).unwrap();
        bytes
    }

    #[test]
    fn calls_are_read_when_they_are_whole() {
        let (one, two) = (message(&Call::Locked), message(&Call::Switch));
        let mut heard = [one.as_slice(), &two[..6]].concat();
        assert_eq!(calls(&mut heard), Some(vec![Call::Locked]));
        assert_eq!(calls(&mut heard), Some(vec![]));
        heard.extend_from_slice(&two[6..]);
        assert_eq!(calls(&mut heard), Some(vec![Call::Switch]));
        assert!(heard.is_empty());
    }

    #[test]
    fn nonsense_and_long_calls_end_the_link() {
        assert_eq!(calls(&mut u32::MAX.to_ne_bytes().to_vec()), None);
        let mut wrong = 3u32.to_ne_bytes().to_vec();
        wrong.extend_from_slice(b"yes");
        assert_eq!(calls(&mut wrong), None);
    }
}
