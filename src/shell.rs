use crate::app::{Abilities, App, Effect, Message, Pointer};
use crate::battery::{self, Battery};
use crate::config::Config;
use crate::control::Lock;
use crate::conversation::{self, Connect, Order};
use crate::ended::Ended;
use crate::film::{Film, Playing};
use crate::layout;
use crate::look::{Look, Shape, Sources};
use crate::memory::Memory;
use crate::protocol::News;
use crate::screens::{self, Place, Rows, Told, Wish};
use crate::sessions::{self, Folders, Kind, Session};
use crate::speech::Speaker;
use crate::tty;
use crate::users::{self, User};
use crate::view;
use crate::words::Words;
use crate::{keyboard as layouts, place};
use chrono::Local;
use iced::futures::channel::mpsc::{UnboundedReceiver, UnboundedSender, unbounded};
use iced::keyboard::{self, Key, key::Named};
use iced::{
    Element, Event, Font, Size, Subscription, Task, Theme, event, mouse, time, touch, window,
};
use std::collections::{BTreeMap, BTreeSet};
use std::io::Write;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::sync::mpsc::Sender;
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant, SystemTime};

pub const USERS: &str = "/var/lib/zestlogin/users";
pub const STATE: &str = "/var/lib/zestlogin/state";
pub const PICTURES: &str = "/var/lib/AccountsService/icons";
const DRIFT: Duration = Duration::from_millis(16);
const LEVEL: Duration = Duration::from_secs(20);

pub struct Owner {
    pub user: User,
    pub session: Session,
}

pub struct Setup {
    pub config: Config,
    pub connect: Connect,
    pub monitors: Rows,
    pub changes: Option<UnboundedReceiver<Told>>,
    pub link: Option<UnixStream>,
    pub state: Option<PathBuf>,
    pub owner: Option<Owner>,
    pub switch: Option<Arc<Lock>>,
    pub ended: Option<Ended>,
    pub is_guest: bool,
    pub demo: bool,
    pub layout: Option<PathBuf>,
}

pub(crate) struct Shell {
    app: App,
    orders: Sender<Order>,
    fingers: Sender<Order>,
    sources: Sources,
    state: Option<PathBuf>,
    link: Option<UnixStream>,
    switch: Option<Arc<Lock>>,
    console: Option<u8>,
    speaker: Option<Speaker>,
    titles: BTreeMap<window::Id, String>,
    moved: UnboundedSender<u64>,
    unplayable: BTreeSet<u64>,
    demo: bool,
    trial: Option<(PathBuf, Option<SystemTime>)>,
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

pub(crate) fn sessions_here(config: &Config) -> Vec<Session> {
    let mut found = sessions::list(&Folders::of(config), &search_path());
    if std::env::var("XDG_SEAT").is_ok_and(|seat| !seat.is_empty() && seat != place::SEAT) {
        found.retain(|session| session.kind != Kind::Console);
    }
    found
}

fn own_console() -> Option<u8> {
    place::read_console(&std::env::var("XDG_VTNR").ok()?)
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
        let talk = |hear: fn(u64, News) -> Message| {
            let tell = tell.clone();
            conversation::spawn(
                setup.connect.clone(),
                Arc::new(move |turn, news| {
                    let _ = tell.unbounded_send(hear(turn, news));
                }),
            )
        };
        let orders = talk(Message::News);
        let fingers = talk(Message::Finger);
        let sources = Sources::of(&setup.config);
        let locks = setup.owner.is_some();
        let (users, sessions) = match setup.owner {
            Some(owner) => (vec![owner.user], vec![owner.session]),
            None => (
                users::list(&setup.config.hidden_users),
                sessions_here(&setup.config),
            ),
        };
        let words = Words::chosen(&setup.config.language);
        let speaker = Speaker::find(&words.language);
        let wants_speech = setup.config.speech;
        let keyboard = setup.config.keyboard.clone();
        let memory = setup.state.as_deref().map(Memory::load).unwrap_or_default();
        let (moved, films) = unbounded();
        let mut shell = Self {
            app: App::with(words, setup.config, users, sessions, memory, Local::now()),
            orders,
            fingers,
            sources,
            state: setup.state,
            link: setup.link,
            switch: setup.switch,
            console: own_console().filter(|_| locks),
            speaker,
            titles: BTreeMap::new(),
            moved,
            unplayable: BTreeSet::new(),
            demo: setup.demo,
            trial: setup.layout.map(|file| (file, None)),
        };
        shell.read_the_trial();
        for user in shell.app.users.clone() {
            let first = Look::first(&user, &shell.sources);
            shell.app.looks.insert(user.name, first);
        }
        shell.app.locks = locks;
        shell.app.can = Abilities {
            changes_layout: shell.link.is_some(),
            speaks: shell.speaker.is_some(),
            switches: shell.switch.is_some(),
            leaves: setup.is_guest,
        };
        shell.app.caps_lock = caps_lock();
        shell.app.battery = Battery::read(Path::new(battery::FOLDER));
        if !locks {
            shell.app.layouts = layouts::layouts(&keyboard.or_of_the_system());
        }
        if let Some(ended) = &setup.ended {
            shell.app.tell_the_end(ended);
        }
        if wants_speech {
            shell.app.start_speaking();
        }
        let windows = shell.arrange(setup.monitors);
        let effects = shell.perform();
        let news = Task::run(news, |message| message);
        let changes = setup.changes.map_or_else(Task::none, |changes| {
            Task::run(changes, |told| match told {
                Told::Monitors(monitors) => Message::Monitors(monitors),
                Told::Layout(at) => Message::Layout(at),
                Told::Asleep(asleep) => Message::Asleep(asleep),
                Told::Shown(shown) => Message::Shown(shown),
            })
        });
        let films = Task::run(films, Message::Film);
        (shell, Task::batch([windows, effects, news, changes, films]))
    }

    pub(crate) fn main(&self) -> Option<window::Id> {
        self.app.main
    }

    pub(crate) fn titles(&self) -> &BTreeMap<window::Id, String> {
        &self.titles
    }

    fn read_the_trial(&mut self) {
        let Some((file, read)) = &mut self.trial else {
            return;
        };
        let changed = std::fs::metadata(&*file)
            .and_then(|data| data.modified())
            .ok();
        if read.is_some() && (*read == changed || changed.is_none()) {
            return;
        }
        *read = changed.or(Some(SystemTime::UNIX_EPOCH));
        match Shape::read(&file.to_string_lossy()) {
            Ok(shape) => {
                self.app.wear(&shape);
                self.sources.trial = Some(shape);
            }
            Err(error) => eprintln!("zestlogin: {error}"),
        }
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
        if matches!(message, Message::Tick(_)) {
            self.read_the_trial();
        }
        let depends = matches!(message, Message::Tick(_) | Message::Finger(..));
        if let Some(own) = self.console.filter(|_| depends) {
            let shown = tty::active().is_none_or(|active| active == own);
            self.app.handle(Message::Shown(shown));
        }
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

    fn ask(&self, wish: &Wish) {
        if let Some(mut link) = self.link.as_ref()
            && let Err(error) = link.write_all(screens::write(wish).as_bytes())
        {
            eprintln!("zestlogin: the compositor does not answer: {error}");
        }
    }

    fn run(&mut self, effect: Effect) -> Task<Message> {
        match effect {
            Effect::Order(order) => {
                if self.orders.send(order).is_err() {
                    eprintln!("zestlogin: the conversation with the login service has ended");
                }
                Task::none()
            }
            Effect::Finger(order) => {
                if self.fingers.send(order).is_err() {
                    eprintln!("zestlogin: fingerprints are not read any more");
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
            Effect::Power(_) if self.demo => Task::done(Message::Failed(
                "The demo does not change the power state".into(),
            )),
            Effect::Power(power) => {
                Task::perform(tokio::task::spawn_blocking(move || power.run()), |done| {
                    done.unwrap_or_else(|error| Err(error.to_string()))
                })
                .then(|done| match done {
                    Ok(()) => Task::none(),
                    Err(error) => Task::done(Message::Failed(error)),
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
                self.ask(&Wish::Arrange(arrangement));
                Task::none()
            }
            Effect::Layout(at) => {
                self.ask(&Wish::Layout(at));
                Task::none()
            }
            Effect::Say(text) => {
                if let Some(speaker) = &mut self.speaker {
                    speaker.say(&text);
                }
                Task::none()
            }
            Effect::Switch => {
                self.app.handle(Message::Shown(false));
                let asked = self.switch.as_ref().map(|lock| lock.switch());
                let problem = asked.and_then(Result::err).map(|error| error.to_string());
                let failed =
                    problem.map_or_else(Task::none, |problem| Task::done(Message::Failed(problem)));
                Task::batch([self.perform(), failed])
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
            time::every(LEVEL).map(|_| Message::Battery(Battery::read(Path::new(battery::FOLDER)))),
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
        Event::Touch(touch::Event::FingerMoved { position, .. }) => Pointer::At(position),
        Event::Touch(touch::Event::FingerPressed { .. }) => Pointer::Pressed,
        Event::Touch(_) => Pointer::Left,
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
        Event::Touch(touch::Event::FingerLifted { .. }) => Some(Message::Touched),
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
            Named::Enter | Named::Escape => Some(Message::Key(key)),
            Named::F1 | Named::F2 | Named::F3 | Named::F4 => Some(Message::Key(key)),
            Named::F5 | Named::F6 | Named::F7 | Named::F8 => Some(Message::Key(key)),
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
