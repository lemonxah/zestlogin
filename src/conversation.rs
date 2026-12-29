use crate::protocol::{News, Request, receive, send};
use std::io;
use std::net::Shutdown;
use std::os::unix::net::UnixStream;
use std::sync::Arc;
use std::sync::mpsc::{Sender, channel};
use std::thread;

#[derive(Clone, PartialEq, Eq)]
pub struct Order {
    pub turn: u64,
    pub request: Option<Request>,
}

pub type Connect = Arc<dyn Fn() -> io::Result<UnixStream> + Send + Sync>;
pub type Tell = Arc<dyn Fn(u64, News) + Send + Sync>;

pub fn spawn(connect: Connect, tell: Tell) -> Sender<Order> {
    let (sender, orders) = channel::<Order>();
    thread::spawn(move || {
        let mut stream = None;
        let mut current = 0;
        while let Ok(Order { turn, request }) = orders.recv() {
            let Some(request) = request else {
                hang_up(stream.take());
                current = turn;
                continue;
            };
            if begins(&request) {
                hang_up(stream.take());
                current = turn;
            } else if turn != current {
                continue;
            }
            if let Err(error) = pass_on(&mut stream, &connect, &tell, turn, &request) {
                hang_up(stream.take());
                tell(turn, broken(&error));
            }
        }
        hang_up(stream);
    });
    sender
}

fn begins(request: &Request) -> bool {
    matches!(request, Request::Begin { .. } | Request::Touch { .. })
}

fn broken(error: &io::Error) -> News {
    News::Broken(format!("The login service does not answer: {error}"))
}

fn hang_up(stream: Option<UnixStream>) {
    if let Some(stream) = stream {
        let _ = stream.shutdown(Shutdown::Both);
    }
}

fn pass_on(
    stream: &mut Option<UnixStream>,
    connect: &Connect,
    tell: &Tell,
    turn: u64,
    request: &Request,
) -> io::Result<()> {
    if stream.is_none() && begins(request) {
        let new = connect()?;
        let listener = new.try_clone()?;
        let tell = tell.clone();
        thread::spawn(move || listen(listener, turn, &tell));
        *stream = Some(new);
    }
    let stream = stream
        .as_mut()
        .ok_or_else(|| io::Error::from(io::ErrorKind::NotConnected))?;
    send(stream, request)
}

fn listen(mut stream: UnixStream, turn: u64, tell: &Tell) {
    loop {
        match receive::<News>(&mut stream) {
            Ok(news) => {
                let last = matches!(news, News::Refused { .. } | News::Started | News::Broken(_));
                tell(turn, news);
                if last {
                    return;
                }
            }
            Err(error) => {
                tell(turn, broken(&error));
                return;
            }
        }
    }
}
