use crate::app::{App, Effect, Message, Pointer};
use crate::config::Config;
use crate::conversation::{self, Connect, Order};
use crate::film::{Film, Playing};
use crate::layout;
use crate::look::{Look, Sources};
use crate::memory::Memory;
use crate::screens::{self, Place, Rows};
use crate::sessions::{self, Session};
use crate::users::{self, User};
use crate::view;
use chrono::Local;
use iced::futures::channel::mpsc::{UnboundedReceiver, UnboundedSender, unbounded};
use iced::keyboard::{self, Key, key::Named};
use iced::{Element, Event, Font, Size, Subscription, Task, Theme, event, mouse, time, window};
use std::collections::{BTreeMap, BTreeSet};
use std::io::Write;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::sync::mpsc::Sender;
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};

pub const USERS: &str = "/var/lib/zestlogin/users";
pub const STATE: &str = "/var/lib/zestlogin/state";
const PICTURES: &str = "/var/lib/AccountsService/icons";
const DRIFT: Duration = Duration::from_millis(16);

pub struct Owner {
    pub user: User,
    pub session: Session,
}

pub struct Setup {
    pub config: Config,
    pub connect: Connect,
    pub monitors: Rows,
    pub changes: Option<UnboundedReceiver<Rows>>,
    pub arranged: Option<UnixStream>,
    pub state: Option<PathBuf>,
    pub owner: Option<Owner>,
    pub demo: bool,
}

pub(crate) struct Shell {
    app: App,
    orders: Sender<Order>,
    sources: Sources,
    state: Option<PathBuf>,
    arranged: Option<UnixStream>,
    titles: BTreeMap<window::Id, String>,
    moved: UnboundedSender<u64>,
    unplayable: BTreeSet<u64>,
    demo: bool,
}

pub fn font(name: &str) -> Font {
    static NAMES: LazyLock<Mutex<BTreeMap<String, &'static str>>> = LazyLock::new(Mutex::default);
    let Ok(mut names) = NAMES.lock() else {
        return Font::DEFAULT;
    };
    let kept = names
        .entry(name.to_owned())
        .or_insert_with(|| Box::leak(name.to_owned().into_boxed_str()));
    Font::with_name(kept)
}

fn caps_lock() -> bool {
    let Ok(lights) = std::fs::read_dir("/sys/class/leds") else {
        return false;
    };
    lights
        .filter_map(Result::ok)
        .filter(|light| light.file_name().to_string_lossy().ends_with("capslock"))
        .filter_map(|light| std::fs::read_to_string(light.path().join("brightness")).ok())
        .any(|brightness| brightness.trim() != "0")
}

pub(crate) fn search_path() -> Vec<PathBuf> {
    std::env::var_os("PATH")
        .map(|path| std::env::split_paths(&path).collect())
        .unwrap_or_else(|| vec!["/usr/bin".into()])
}

pub fn run(setup: Setup) -> iced::Result {
    let setup = Mutex::new(Some(setup));
    iced::daemon(
        move || {
            let setup = setup
                .lock()
                .ok()
                .and_then(|mut setup| setup.take())
                .unwrap_or_else(|| std::process::exit(1));
            Shell::new(setup)
        },
        Shell::update,
        Shell::view,
    )
    .title(|shell: &Shell, id| shell.titles.get(&id).cloned().unwrap_or_default())
    .subscription(Shell::subscription)
    .theme(|_: &Shell, _| Theme::Dark)
    .antialiasing(true)
    .run()
}

impl Shell {
    pub(crate) fn new(setup: Setup) -> (Self, Task<Message>) {
        let (tell, news) = unbounded();
        let orders = conversation::spawn(
            setup.connect,
            Arc::new(move |turn, news| {
                let _ = tell.unbounded_send((turn, news));
            }),
        );
        let sources = Sources {
            users: USERS.into(),
            pictures: PICTURES.into(),
            background: setup.config.background.clone(),
            monitors: setup
                .config
                .monitors
                .iter()
                .filter_map(|(name, picture)| Some((name.clone(), picture.background.clone()?)))
                .collect(),
            fit: setup.config.background_fit,
            effects: setup.config.effects,
            theme: setup.config.theme.clone(),
        };
        let locks = setup.owner.is_some();
        let (users, sessions) = match setup.owner {
            Some(owner) => (vec![owner.user], vec![owner.session]),
            None => (
                users::list(&setup.config.hidden_users),
                sessions::list(
                    &setup.config.session_folders,
                    &setup.config.console_session_folders,
                    &search_path(),
                ),
            ),
        };
        let memory = setup.state.as_deref().map(Memory::load).unwrap_or_default();
        let (moved, films) = unbounded();
        let mut shell = Self {
            app: App::new(setup.config, users, sessions, memory, Local::now()),
            orders,
            sources,
            state: setup.state,
            arranged: setup.arranged,
            titles: BTreeMap::new(),
            moved,
            unplayable: BTreeSet::new(),
            demo: setup.demo,
        };
        shell.app.locks = locks;
        shell.app.caps_lock = caps_lock();
        let windows = shell.arrange(setup.monitors);
        let effects = shell.perform();
        let news = Task::run(news, |(turn, news)| Message::News(turn, news));
        let changes = setup
            .changes
            .map_or_else(Task::none, |changes| Task::run(changes, Message::Monitors));
        let films = Task::run(films, Message::Film);
        (shell, Task::batch([windows, effects, news, changes, films]))
    }

    pub(crate) fn main(&self) -> Option<window::Id> {
        self.app.main
    }

    pub(crate) fn titles(&self) -> &BTreeMap<window::Id, String> {
        &self.titles
    }

    fn arrange(&mut self, monitors: Rows) -> Task<Message> {
        let chosen = screens::main_monitor(&monitors, self.app.config.monitor.as_deref());
        let mut tasks = Vec::new();
        match (self.app.main, chosen) {
            (Some(id), Some(monitor)) => {
                self.titles.insert(id, Place::main(&monitor.name).title());
            }
            (Some(_), None) => {}
            (None, chosen) => {
                let (title, size) = chosen.map_or_else(
                    || (screens::TITLE.to_owned(), Size::new(1600.0, 900.0)),
                    |monitor| {
                        (
                            Place::main(&monitor.name).title(),
                            Size::new(monitor.width, monitor.height),
                        )
                    },
                );
                let (id, task) = self.window(title, size);
                self.app.main = Some(id);
                tasks.push(task);
            }
        }
        let mut missing: BTreeMap<String, Size> = monitors
            .iter()
            .flatten()
            .filter(|monitor| Some(*monitor) != chosen)
            .map(|monitor| {
                (
                    Place::behind(&monitor.name).title(),
                    Size::new(monitor.width, monitor.height),
                )
            })
            .collect();
        let main = self.app.main;
        let unused: Vec<_> = self
            .titles
            .iter()
            .filter(|(id, title)| Some(**id) != main && missing.remove(*title).is_none())
            .map(|(id, _)| *id)
            .collect();
        for id in unused {
            self.titles.remove(&id);
            tasks.push(window::close(id));
        }
        for (title, size) in missing {
            tasks.push(self.window(title, size).1);
        }
        self.app.handle(Message::Monitors(monitors));
        Task::batch(tasks)
    }

    fn window(&mut self, title: String, size: Size) -> (window::Id, Task<Message>) {
        let mut settings = window::Settings {
            size,
            fullscreen: !self.demo,
            decorations: self.demo,
            ..window::Settings::default()
        };
        settings.platform_specific.application_id = if self.demo {
            "zestlogin-demo".to_owned()
        } else {
            "zestlogin".to_owned()
        };
        let (id, task) = window::open(settings);
        self.titles.insert(id, title);
        (id, task.discard())
    }

    pub(crate) fn update(&mut self, message: Message) -> Task<Message> {
        if let Message::Measure(id) = message {
            return window::size(id).map(move |size| Message::Resized(id, size));
        }
        if let Message::Monitors(monitors) = message {
            let windows = self.arrange(monitors);
            self.project();
            return windows;
        }
        self.app.instant = Instant::now();
        if let Message::Pointer(id, pointer) = message {
            let title = self.titles.get(&id);
            let monitor = title.and_then(|title| screens::monitor_of(title));
            self.app.point(monitor, pointer);
            return Task::none();
        }
        self.app.handle(message);
        self.project();
        self.perform()
    }

    fn project(&mut self) {
        let reels = self.app.reels();
        self.app
            .films
            .retain(|id, _| reels.iter().any(|(reel, _)| reel.id == *id));
        for (reel, cover) in reels {
            let id = reel.id;
            if self.app.films.contains_key(&id) || self.unplayable.contains(&id) {
                continue;
            }
            let moved = self.moved.clone();
            let cover = layout::shared_size(cover);
            let film = Film::play(&reel, cover, Playing::default(), move || {
                let _ = moved.unbounded_send(id);
            });
            match film {
                Ok(film) => {
                    self.app.films.insert(id, film);
                }
                Err(error) => {
                    eprintln!("zestlogin: a background does not move: {error}");
                    self.unplayable.insert(id);
                }
            }
        }
    }

    fn perform(&mut self) -> Task<Message> {
        let tasks: Vec<_> = self
            .app
            .take_effects()
            .into_iter()
            .map(|effect| self.run(effect))
            .collect();
        Task::batch(tasks)
    }

    fn run(&self, effect: Effect) -> Task<Message> {
        match effect {
            Effect::Order(order) => {
                if self.orders.send(order).is_err() {
                    eprintln!("zestlogin: the conversation with the login service has ended");
                }
                Task::none()
            }
            Effect::Load(user) => {
                let sources = self.sources.clone();
                let name = user.name.clone();
                Task::perform(
                    tokio::task::spawn_blocking(move || Look::load(&user, &sources)),
                    move |look| Message::Loaded(name.clone(), Box::new(look.unwrap_or_default())),
                )
            }
            Effect::Power(_) if self.demo => Task::done(Message::PowerFailed(
                "The demo does not change the power state".into(),
            )),
            Effect::Power(power) => {
                Task::perform(tokio::task::spawn_blocking(move || power.run()), |done| {
                    done.unwrap_or_else(|error| Err(error.to_string()))
                })
                .then(|done| match done {
                    Ok(()) => Task::none(),
                    Err(error) => Task::done(Message::PowerFailed(error)),
                })
            }
            Effect::Remember(memory) => {
                if let Some(file) = &self.state
                    && let Err(error) = memory.save(file)
                {
                    eprintln!("zestlogin: {}: {error}", file.display());
                }
                Task::none()
            }
            Effect::Arranged(arrangement) => {
                if let Some(mut link) = self.arranged.as_ref()
                    && let Err(error) = link.write_all(screens::write(&arrangement).as_bytes())
                {
                    eprintln!("zestlogin: the arrangement of the monitors is not saved: {error}");
                }
                Task::none()
            }
            Effect::Focus => iced::widget::operation::focus(view::answer_id()),
            Effect::Quit => iced::exit(),
        }
    }

    pub(crate) fn view(&self, id: window::Id) -> Element<'_, Message> {
        let title = self.titles.get(&id);
        let monitor = title.and_then(|title| screens::monitor_of(title));
        view::window(&self.app, id, monitor)
    }

    pub(crate) fn subscription(&self) -> Subscription<Message> {
        let mut all = vec![
            time::every(Duration::from_secs(1)).map(|_| Message::Tick(Local::now())),
            time::every(Duration::from_secs(1)).map(|_| Message::CapsLock(caps_lock())),
            event::listen_with(heard),
        ];
        if self.app.is_drifting() {
            all.push(time::every(DRIFT).map(Message::Frame));
        } else if self.app.is_moving() {
            all.push(window::frames().map(Message::Frame));
        }
        if self.app.scenery.is_some() {
            all.push(event::listen_with(pointed));
        }
        Subscription::batch(all)
    }
}

pub fn pointed(event: Event, _: event::Status, id: window::Id) -> Option<Message> {
    let pointer = match event {
        Event::Mouse(mouse::Event::CursorMoved { position }) => Pointer::At(position),
        Event::Mouse(mouse::Event::ButtonPressed(_)) => Pointer::Pressed,
        Event::Mouse(mouse::Event::CursorLeft) => Pointer::Left,
        _ => return None,
    };
    Some(Message::Pointer(id, pointer))
}

pub fn heard(event: Event, status: event::Status, id: window::Id) -> Option<Message> {
    match event {
        Event::Window(
            window::Event::Opened { .. } | window::Event::Resized(_) | window::Event::Rescaled(_),
        ) => Some(Message::Measure(id)),
        Event::Window(window::Event::CloseRequested) => None,
        Event::Keyboard(keyboard::Event::KeyReleased {
            key: Key::Named(Named::CapsLock),
            ..
        }) => Some(Message::CapsLock(caps_lock())),
        Event::Keyboard(keyboard::Event::KeyPressed {
            key: Key::Named(key),
            repeat: false,
            ..
        }) => match key {
            Named::Enter if status == event::Status::Captured => None,
            Named::Enter | Named::Escape | Named::F2 | Named::F3 | Named::F4 => {
                Some(Message::Key(key))
            }
            Named::ArrowLeft | Named::ArrowRight | Named::ArrowUp | Named::ArrowDown => {
                Some(Message::Key(key))
            }
            Named::Tab => Some(Message::Key(key)),
            Named::F10 | Named::F11 | Named::F12 => Some(Message::Key(key)),
            _ => None,
        },
        Event::Keyboard(keyboard::Event::KeyPressed {
            key: Key::Character(text),
            repeat: false,
            ..
        }) if status == event::Status::Ignored => text.parse().ok().map(Message::Number),
        _ => None,
    }
}

pub fn state_file(folder: &Path) -> PathBuf {
    folder.join("last.toml")
}

pub fn monitors_file(folder: &Path) -> PathBuf {
    folder.join("monitors")
}
