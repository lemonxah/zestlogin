use crate::apply::{apply, login_program};
use crate::describe::describe;
use crate::facts::Facts;
use chrono::Local;
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime};
use tokio::io::AsyncReadExt;
use tokio::process::Command;
use tokio::signal::unix::{SignalKind, signal};
use tokio::sync::mpsc::{UnboundedSender, unbounded_channel};
use tokio::time::{Instant, sleep, sleep_until, timeout};
use zbus::object_server::SignalEmitter;
use zbus::{connection, fdo, interface};
use zestlogin::look;

pub const NAME: &str = "org.zest.Login";
pub const PATH: &str = "/org/zest/Settings1";

const IDLE: Duration = Duration::from_secs(30);
const START: Duration = Duration::from_secs(1);
const FAREWELL: Duration = Duration::from_millis(200);

struct State {
    busy: usize,
    last: Instant,
}

#[derive(Clone)]
struct Use(Arc<Mutex<State>>);

struct Task(Use);

struct Watched {
    file: PathBuf,
    seen: Option<SystemTime>,
}

struct Settings {
    folder: PathBuf,
    used: Use,
    changing: tokio::sync::Mutex<()>,
}

impl Use {
    fn state(&self) -> MutexGuard<'_, State> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn start(&self) -> Task {
        self.state().busy += 1;
        Task(self.clone())
    }

    fn ends(&self) -> Option<Instant> {
        let state = self.state();
        (state.busy == 0).then(|| state.last + IDLE)
    }

    async fn idle(&self) {
        loop {
            match self.ends() {
                Some(end) if end <= Instant::now() => return,
                Some(end) => sleep_until(end).await,
                None => sleep(IDLE).await,
            }
        }
    }
}

impl Drop for Task {
    fn drop(&mut self) {
        let mut state = self.0.state();
        state.busy -= 1;
        state.last = Instant::now();
    }
}

fn failed(error: impl ToString) -> fdo::Error {
    fdo::Error::Failed(error.to_string())
}

impl Settings {
    async fn work<T: Send + 'static>(
        &self,
        work: impl FnOnce(&Facts) -> Result<T, String> + Send + 'static,
    ) -> fdo::Result<T> {
        let folder = self.folder.clone();
        tokio::task::spawn_blocking(move || work(&Facts::collect(folder)?))
            .await
            .map_err(failed)?
            .map_err(failed)
    }
}

impl Watched {
    fn new(file: PathBuf) -> Self {
        let mut watched = Self { file, seen: None };
        watched.has_changed();
        watched
    }

    fn has_changed(&mut self) -> bool {
        let now = std::fs::metadata(&self.file).and_then(|data| data.modified());
        let now = now.ok();
        std::mem::replace(&mut self.seen, now) != now
    }
}

async fn start(
    command: &mut Command,
    task: Task,
    mut watched: Watched,
    news: UnboundedSender<()>,
) -> Result<(), String> {
    let text = |error: std::io::Error| error.to_string();
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(text)?;
    let mut messages = child.stderr.take().ok_or("there are no messages")?;
    if let Ok(ended) = timeout(START, child.wait()).await {
        if ended.map_err(text)?.success() {
            if watched.has_changed() {
                let _ = news.send(());
            }
            return Ok(());
        }
        let mut reason = String::new();
        let _ = timeout(START, messages.read_to_string(&mut reason)).await;
        let last = reason
            .lines()
            .rfind(|line| !line.trim().is_empty() && !line.starts_with("note: "));
        return Err(last.unwrap_or("the program ended at once").to_owned());
    }
    tokio::spawn(async move { tokio::io::copy(&mut messages, &mut tokio::io::sink()).await });
    tokio::spawn(async move {
        loop {
            let has_ended = timeout(START, child.wait()).await.is_ok();
            if watched.has_changed() {
                let _ = news.send(());
            }
            if has_ended {
                break;
            }
        }
        drop(task);
    });
    Ok(())
}

#[interface(name = "org.zest.Settings1")]
impl Settings {
    #[zbus(out_args("description"))]
    async fn describe(&self) -> fdo::Result<String> {
        let _task = self.used.start();
        self.work(|facts| Ok(describe(facts, &Local::now()).to_string()))
            .await
    }

    async fn apply(
        &self,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
        changes: String,
    ) -> fdo::Result<()> {
        let _task = self.used.start();
        let _turn = self.changing.lock().await;
        self.work(move |facts| apply(facts, &changes)).await?;
        Self::changed(&emitter).await.map_err(failed)
    }

    async fn run(
        &self,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
        action: &str,
    ) -> fdo::Result<()> {
        let task = self.used.start();
        let command = match action {
            "preview" => "demo",
            "own.layout-edit" => "design",
            _ => return Err(failed(format!("{action} is not an action"))),
        };
        let program = login_program(&std::env::current_exe().map_err(failed)?);
        let emitter = emitter.into_owned();
        let watched = Watched::new(look::layout_file(&self.folder));
        let (news, mut heard) = unbounded_channel();
        tokio::spawn(async move {
            while heard.recv().await.is_some() {
                let _ = Self::changed(&emitter).await;
            }
        });
        start(Command::new(program).arg(command), task, watched, news)
            .await
            .map_err(failed)
    }

    #[zbus(signal)]
    async fn changed(emitter: &SignalEmitter<'_>) -> zbus::Result<()>;
}

fn unused() -> Use {
    Use(Arc::new(Mutex::new(State {
        busy: 0,
        last: Instant::now(),
    })))
}

pub async fn serve(folder: PathBuf) -> Result<(), String> {
    let text = |error: zbus::Error| error.to_string();
    let mut stop = signal(SignalKind::terminate()).map_err(|error| error.to_string())?;
    let used = unused();
    let settings = Settings {
        folder,
        used: used.clone(),
        changing: tokio::sync::Mutex::default(),
    };
    let bus = connection::Builder::session()
        .serve_at(PATH, settings)
        .name(NAME)
        .build()
        .await
        .map_err(text)?;
    tokio::select! {
        () = used.idle() => {}
        () = bus.closed() => return Ok(()),
        _ = stop.recv() => return Ok(()),
    }
    bus.release_name(NAME).await.map_err(text)?;
    sleep(FAREWELL).await;
    while used.ends().is_none() {
        sleep(FAREWELL).await;
    }
    bus.graceful_shutdown().await;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test(start_paused = true)]
    async fn the_service_is_idle_after_the_last_task() {
        let used = unused();
        let start = Instant::now();
        used.idle().await;
        assert_eq!(start.elapsed().as_secs(), IDLE.as_secs());

        let task = used.start();
        assert!(timeout(IDLE * 100, used.idle()).await.is_err());
        drop(task);
        let end = Instant::now();
        used.idle().await;
        assert!((IDLE..IDLE * 2).contains(&end.elapsed()));
    }

    #[tokio::test]
    async fn a_program_that_fails_tells_why() {
        let used = unused();
        let shell = |words: &str| {
            let mut command = Command::new("sh");
            command.args(["-c", words]);
            command
        };
        let failure = shell("echo first >&2; echo no display >&2; echo note: more >&2; exit 1");
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("layout.toml");
        let (news, mut heard) = unbounded_channel();
        let run = |mut command: Command| {
            let (task, news) = (used.start(), news.clone());
            let watched = Watched::new(file.clone());
            async move { start(&mut command, task, watched, news).await }
        };
        assert_eq!(run(failure).await.unwrap_err(), "no display");
        assert_eq!(run(shell("exit 0")).await, Ok(()));
        assert!(used.ends().is_some());
        assert!(heard.try_recv().is_err());
        let words = format!("sleep 1.5; echo > {}; exec sleep 1", file.display());
        assert_eq!(run(shell(&words)).await, Ok(()));
        assert!(used.ends().is_none());
        timeout(START * 5, async {
            while used.ends().is_none() {
                sleep(FAREWELL).await;
            }
        })
        .await
        .unwrap();
        assert!(heard.try_recv().is_ok());
        assert!(heard.try_recv().is_err());
    }
}
