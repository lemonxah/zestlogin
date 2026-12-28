use crate::arrangement::{Arrangement, Towards, by_name};
use crate::config::Config;
use crate::conversation::Order;
use crate::film::{Film, Reel};
use crate::layout::{self, Spot};
use crate::look::{self, Background, Look};
use crate::memory::Memory;
use crate::power::Power;
use crate::projector::{Grid, Overlay};
use crate::protocol::{News, Request};
use crate::screens::{self, Monitor, Rows};
use crate::sessions::Session;
use crate::users::User;
use chrono::{DateTime, Local};
use iced::animation::{Animation, Easing};
use iced::keyboard::key::Named;
use iced::widget::image::Handle;
use iced::{Point, Rectangle, Size, Vector, window};
use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use zeroize::{Zeroize, Zeroizing};
use zestwall_engine::Effects;

const SHAKE: Duration = Duration::from_millis(420);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Stage {
    Idle,
    Waiting,
    Asked { secret: bool, prompt: String },
    Checking,
    Ready,
    Starting,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Note {
    pub error: bool,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Arranging {
    pub arrangement: Arrangement,
    pub selected: String,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Pointer {
    At(Point),
    Pressed,
    Left,
}

#[derive(Clone)]
pub enum Message {
    Tick(DateTime<Local>),
    Frame(Instant),
    CapsLock(bool),
    Typed(String),
    Submit,
    Key(Named),
    Released,
    News(u64, News),
    ChooseUser(usize),
    ChooseSession(usize),
    ToggleSessions,
    Power(Power),
    PowerFailed(String),
    Loaded(String, Box<Look>),
    Monitors(Rows),
    Film(u64),
    Arrange,
    Pick(String),
    Number(usize),
    Shift(Towards),
    SaveArrangement,
    Measure(window::Id),
    Resized(window::Id, Size),
    Pointer(window::Id, Pointer),
}

#[derive(Clone, PartialEq, Eq)]
pub enum Effect {
    Order(Order),
    Load(User),
    Power(Power),
    Remember(Memory),
    Arranged(Arrangement),
    Focus,
    Quit,
}

pub struct App {
    pub config: Config,
    pub locks: bool,
    pub users: Vec<User>,
    pub user: usize,
    pub sessions: Vec<Session>,
    pub session: usize,
    pub memory: Memory,
    pub looks: BTreeMap<String, Look>,
    pub plain: Look,
    pub frost: Option<Handle>,
    pub answer: String,
    pub stage: Stage,
    pub note: Option<Note>,
    pub caps_lock: bool,
    pub choosing_session: bool,
    pub confirming: Option<Power>,
    pub monitors: Rows,
    pub films: BTreeMap<u64, Film>,
    pub scenery: Option<Effects>,
    waves: Option<Grid>,
    gas: Option<Grid>,
    pointer: Option<Point>,
    pub arranging: Option<Arranging>,
    pub now: DateTime<Local>,
    pub instant: Instant,
    pub appear: Animation<bool>,
    pub shaken: Option<Instant>,
    pub main: Option<window::Id>,
    pub size: Size,
    turn: u64,
    pub early: bool,
    submitted: bool,
    asked: bool,
    noted: bool,
    effects: Vec<Effect>,
}

impl App {
    pub fn new(
        config: Config,
        users: Vec<User>,
        sessions: Vec<Session>,
        memory: Memory,
        now: DateTime<Local>,
    ) -> Self {
        let user = users
            .iter()
            .position(|user| memory.user.as_ref() == Some(&user.name))
            .unwrap_or(0);
        let mut app = Self {
            config,
            locks: false,
            users,
            user,
            sessions,
            session: 0,
            memory,
            looks: BTreeMap::new(),
            plain: Look::default(),
            frost: None,
            answer: String::new(),
            stage: Stage::Idle,
            note: None,
            caps_lock: false,
            choosing_session: false,
            confirming: None,
            monitors: Rows::new(),
            films: BTreeMap::new(),
            scenery: None,
            waves: None,
            gas: None,
            pointer: None,
            arranging: None,
            now,
            instant: Instant::now(),
            appear: Animation::new(false)
                .duration(Duration::from_millis(350))
                .easing(Easing::EaseOutCubic),
            shaken: None,
            main: None,
            size: Size::new(1920.0, 1080.0),
            turn: 0,
            early: false,
            submitted: false,
            asked: false,
            noted: false,
            effects: Vec::new(),
        };
        app.effects
            .extend(app.users.iter().cloned().map(Effect::Load));
        app.enter();
        if app.users.is_empty() {
            app.fail("No users found. Log in on a text console with Ctrl+Alt+F2.");
        } else if app.sessions.is_empty() {
            app.fail("No sessions found. Log in on a text console with Ctrl+Alt+F2.");
        }
        app
    }

    pub fn take_effects(&mut self) -> Vec<Effect> {
        std::mem::take(&mut self.effects)
    }

    pub fn chosen(&self) -> Option<&User> {
        self.users.get(self.user)
    }

    pub fn look(&self) -> &Look {
        self.chosen()
            .and_then(|user| self.looks.get(&user.name))
            .unwrap_or(&self.plain)
    }

    pub fn is_busy(&self) -> bool {
        matches!(self.stage, Stage::Checking | Stage::Starting) || self.early
    }

    pub fn is_moving(&self) -> bool {
        self.appear.is_animating(self.instant) || self.shaken.is_some()
    }

    pub fn is_drifting(&self) -> bool {
        self.scenery.as_ref().is_some_and(Effects::moves)
    }

    pub fn shake(&self) -> f32 {
        self.shaken.map_or(0.0, |start| {
            let part =
                self.instant.saturating_duration_since(start).as_secs_f32() / SHAKE.as_secs_f32();
            if part >= 1.0 {
                0.0
            } else {
                (part * std::f32::consts::TAU * 3.0).sin() * (1.0 - part)
            }
        })
    }

    fn fail(&mut self, text: impl Into<String>) {
        self.note = Some(Note {
            error: true,
            text: text.into(),
        });
    }

    fn enter(&mut self) {
        self.answer.zeroize();
        self.note = None;
        self.confirming = None;
        let Some(user) = self.chosen().cloned() else {
            return;
        };
        let last = self.memory.sessions.get(&user.name);
        self.session = self
            .sessions
            .iter()
            .position(|session| Some(&session.id) == last)
            .unwrap_or(0);
        self.refresh();
        self.begin();
    }

    fn begin(&mut self) {
        let Some(user) = self.chosen() else {
            return;
        };
        let user = user.name.clone();
        self.turn += 1;
        self.stage = Stage::Waiting;
        self.early = false;
        self.submitted = false;
        self.asked = false;
        self.noted = false;
        self.order(Request::Begin { user });
        self.effects.push(Effect::Focus);
    }

    fn order(&mut self, request: Request) {
        self.effects.push(Effect::Order(Order {
            turn: self.turn,
            request,
        }));
    }

    fn submit(&mut self) {
        if self.is_busy() {
            return;
        }
        match self.stage {
            Stage::Idle => {
                self.note = None;
                self.begin();
                self.early = true;
            }
            Stage::Waiting => self.early = true,
            Stage::Asked { secret: true, .. } if self.locks && self.answer.is_empty() => {}
            Stage::Asked { .. } => self.answer(),
            Stage::Ready => self.start(),
            Stage::Checking | Stage::Starting => {}
        }
    }

    fn answer(&mut self) {
        self.early = false;
        self.submitted = true;
        self.note = None;
        self.stage = Stage::Checking;
        self.order(Request::Answer {
            text: Zeroizing::new(self.answer.clone()),
        });
        self.answer.zeroize();
    }

    fn start(&mut self) {
        let Some(session) = self.sessions.get(self.session) else {
            self.fail("No sessions found. Log in on a text console with Ctrl+Alt+F2.");
            self.stage = Stage::Idle;
            return;
        };
        let session = Some(session.id.clone());
        self.stage = Stage::Starting;
        self.order(Request::Start { session });
    }

    fn hear(&mut self, news: News) {
        match news {
            News::Note { error, text } => {
                self.noted = true;
                let text = text.trim();
                if !text.is_empty() {
                    self.note = Some(Note {
                        error,
                        text: text.to_owned(),
                    });
                }
            }
            News::Ask { secret, prompt } => {
                self.asked = true;
                self.stage = Stage::Asked { secret, prompt };
                self.effects.push(Effect::Focus);
                if std::mem::take(&mut self.early) && secret && !self.answer.is_empty() {
                    self.answer();
                }
            }
            News::Accepted => {
                if self.submitted || self.early || self.noted {
                    self.start();
                } else {
                    self.stage = Stage::Ready;
                }
            }
            News::Refused { reason } => {
                self.shaken = Some(self.instant);
                self.answer.zeroize();
                let told = self.noted && self.note.as_ref().is_some_and(|note| note.error);
                if let Some(reason) = reason {
                    self.fail(reason);
                } else if !told {
                    self.fail(if self.asked {
                        "Wrong password"
                    } else if self.locks {
                        "The password cannot be checked"
                    } else {
                        "This user cannot log in"
                    });
                }
                if self.asked {
                    self.begin();
                } else {
                    self.stage = Stage::Idle;
                    self.early = false;
                }
            }
            News::Started => {
                if let (Some(user), Some(session)) =
                    (self.users.get(self.user), self.sessions.get(self.session))
                {
                    self.memory.user = Some(user.name.clone());
                    self.memory
                        .sessions
                        .insert(user.name.clone(), session.id.clone());
                    self.effects.push(Effect::Remember(self.memory.clone()));
                }
                self.effects.push(Effect::Quit);
            }
            News::Broken(text) => {
                self.fail(text);
                self.stage = Stage::Idle;
                self.early = false;
            }
        }
    }

    fn choose_user(&mut self, at: usize) {
        if at < self.users.len() && at != self.user && !self.is_busy() {
            self.user = at;
            self.enter();
        }
    }

    fn choose_session(&mut self, at: usize) {
        if at < self.sessions.len() {
            self.session = at;
        }
        self.choosing_session = false;
        self.effects.push(Effect::Focus);
    }

    fn press_power(&mut self, power: Power) {
        self.choosing_session = false;
        if power.needs_a_second_press() && self.confirming != Some(power) {
            self.confirming = Some(power);
        } else {
            self.confirming = None;
            self.effects.push(Effect::Power(power));
        }
        self.effects.push(Effect::Focus);
    }

    pub fn numbered(&self) -> Vec<&Monitor> {
        let mut monitors: Vec<_> = self.monitors.iter().flatten().collect();
        monitors.sort_by(|one, other| by_name(&one.name, &other.name));
        monitors
    }

    pub fn can_arrange(&self) -> bool {
        !self.locks && self.monitors.iter().flatten().count() > 1
    }

    fn known(&self, monitor: Option<&str>) -> Option<&Monitor> {
        self.monitors
            .iter()
            .flatten()
            .find(|known| Some(known.name.as_str()) == monitor)
    }

    fn area(&self, monitor: Option<&str>) -> Rectangle {
        self.known(monitor)
            .map_or_else(|| Rectangle::with_size(self.size), Monitor::area)
    }

    pub fn overlay(&self, monitor: Option<&str>) -> Overlay {
        let Some(scenery) = &self.scenery else {
            return Overlay::default();
        };
        let area = layout::shared_area(self.area(monitor));
        let mut sprites = Vec::new();
        scenery.sprites(area, &mut sprites);
        Overlay {
            waves: self.waves.clone(),
            spot: scenery.spot(area),
            gas: self.gas.clone(),
            haze: scenery.gas_spot(area),
            sprites: Arc::new(sprites),
            has_drawings: scenery.has_drawings(),
        }
    }

    pub fn glass(&self, monitor: Option<&str>) -> Option<Overlay> {
        let scenery = self.scenery.as_ref()?;
        if !scenery.settings.gas {
            return None;
        }
        let corner = self.area(monitor).position();
        let panel = layout::panel(self.size) + Vector::new(corner.x, corner.y);
        Some(Overlay {
            gas: self.gas.clone(),
            haze: scenery.gas_spot(layout::shared_area(panel)),
            ..Overlay::default()
        })
    }

    pub fn point(&mut self, monitor: Option<&str>, pointer: Pointer) {
        let corner = self.area(monitor).position();
        let Some(scenery) = &mut self.scenery else {
            return;
        };
        match pointer {
            Pointer::At(at) => {
                let at = at + Vector::new(corner.x, corner.y);
                self.pointer = Some(at);
                scenery.point([at.x, at.y], self.instant);
            }
            Pointer::Pressed => {
                if let Some(at) = self.pointer {
                    scenery.press([at.x, at.y]);
                }
            }
            Pointer::Left => {
                self.pointer = None;
                scenery.leave();
            }
        }
    }

    fn drift(&mut self) {
        let Some(scenery) = &mut self.scenery else {
            return;
        };
        scenery.advance(self.instant);
        if !scenery.moves() {
            scenery.rest();
        }
        let size = scenery.grid().filter(|_| scenery.has_waves());
        self.waves = size.map(|size| {
            let mut heights = Vec::new();
            scenery.heights(&mut heights);
            Grid {
                size,
                cells: Arc::new(heights),
            }
        });
        let size = scenery.gas_grid().filter(|_| scenery.has_gas());
        self.gas = size.map(|size| {
            let mut colours = Vec::new();
            scenery.gas_colours(&mut colours);
            Grid {
                size,
                cells: Arc::new(colours),
            }
        });
    }

    fn refresh_scenery(&mut self) {
        let settings = self.look().effects.checked();
        let tints = self.look().palette.tints();
        let desk = if self.monitors.iter().flatten().next().is_some() {
            layout::desk_size(&self.monitors)
        } else {
            self.size
        };
        let desk = layout::shared_size(desk);
        let is_same = |scenery: &Effects| scenery.settings == settings && scenery.desk() == desk;
        if let Some(scenery) = self.scenery.as_mut().filter(|scenery| is_same(scenery)) {
            scenery.paint(tints);
            return;
        }
        let seed = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(1, |time| time.as_nanos() as u64);
        self.waves = None;
        self.gas = None;
        self.scenery = settings.is_active().then(|| {
            let mut scenery = Effects::new(settings, desk, seed);
            scenery.paint(tints);
            scenery
        });
    }

    pub fn scene(&self, monitor: Option<&str>) -> Option<(&Background, Spot)> {
        let backgrounds = &self.look().backgrounds;
        let known = self.known(monitor);
        let window = known.map_or(self.size, |known| known.area().size());
        if let Some(own) = monitor.and_then(|name| backgrounds.monitors.get(name)) {
            return Some((own, Spot::whole(window)));
        }
        let background = backgrounds.every.as_ref()?;
        let main = screens::main_monitor(&self.monitors, self.config.monitor.as_deref());
        let spot = known.zip(main).map(|(known, main)| {
            let canvas = layout::desk_size(&self.monitors);
            let spreads = backgrounds.fit.spreads(
                layout::shared_size(background.size),
                layout::shared_size(canvas),
                layout::shared_size(main.area().size()),
            );
            if spreads {
                let area = known.area();
                Spot { area, canvas }
            } else {
                Spot::whole(window)
            }
        });
        Some((background, spot.unwrap_or_else(|| Spot::whole(window))))
    }

    pub fn reels(&self) -> Vec<(Reel, Size)> {
        let mut reels: Vec<(Reel, Size)> = Vec::new();
        let mut windows: Vec<_> = self
            .monitors
            .iter()
            .flatten()
            .map(|monitor| (Some(monitor.name.as_str()), monitor.scale.max(1.0)))
            .collect();
        if windows.is_empty() {
            windows.push((None, 1.0));
        }
        for (monitor, scale) in windows {
            let Some((background, spot)) = self.scene(monitor) else {
                continue;
            };
            let Some(reel) = &background.reel else {
                continue;
            };
            let cover = spot.canvas * scale;
            match reels.iter_mut().find(|(known, _)| known.id == reel.id) {
                Some((_, size)) => {
                    size.width = size.width.max(cover.width);
                    size.height = size.height.max(cover.height);
                }
                None => reels.push((reel.clone(), cover)),
            }
        }
        reels
    }

    fn main_monitor(&self) -> Option<String> {
        screens::main_monitor(&self.monitors, self.config.monitor.as_deref())
            .map(|monitor| monitor.name.clone())
    }

    fn take_monitors(&mut self, monitors: Rows) {
        self.monitors = monitors;
        self.refresh();
        if !self.can_arrange() {
            self.stop_arranging();
            return;
        }
        let main = self.main_monitor();
        let names: Vec<_> = self
            .monitors
            .iter()
            .flatten()
            .map(|monitor| monitor.name.as_str())
            .collect();
        if let Some(arranging) = &mut self.arranging {
            arranging.arrangement = arranging.arrangement.of(&names);
            if !names.contains(&arranging.selected.as_str()) {
                arranging.selected = main.unwrap_or_default();
            }
        }
    }

    fn arrange(&mut self) {
        if self.arranging.is_some() {
            self.stop_arranging();
        } else if self.can_arrange() {
            let rows = self.monitors.iter().map(|row| {
                row.iter()
                    .map(|monitor| monitor.name.clone())
                    .collect::<Vec<_>>()
            });
            self.choosing_session = false;
            self.confirming = None;
            self.arranging = Some(Arranging {
                arrangement: Arrangement {
                    rows: rows.collect(),
                },
                selected: self.main_monitor().unwrap_or_default(),
            });
        }
    }

    fn stop_arranging(&mut self) {
        if self.arranging.take().is_some() {
            self.effects.push(Effect::Focus);
        }
    }

    fn save_arrangement(&mut self) {
        if let Some(arranging) = &self.arranging {
            self.effects
                .push(Effect::Arranged(arranging.arrangement.clone()));
        }
        self.stop_arranging();
    }

    fn pick(&mut self, number: usize) {
        let name = number
            .checked_sub(1)
            .and_then(|at| self.numbered().get(at).map(|monitor| monitor.name.clone()));
        if let (Some(arranging), Some(name)) = (&mut self.arranging, name) {
            arranging.selected = name;
        }
    }

    fn shift(&mut self, towards: Towards) {
        if let Some(arranging) = &mut self.arranging {
            arranging.arrangement.shift(&arranging.selected, towards);
        }
    }

    fn press_arranging(&mut self, key: Named) {
        match key {
            Named::ArrowLeft => self.shift(Towards::Left),
            Named::ArrowRight => self.shift(Towards::Right),
            Named::ArrowUp => self.shift(Towards::Up),
            Named::ArrowDown => self.shift(Towards::Down),
            Named::Tab => {
                if let Some(arranging) = &mut self.arranging
                    && let Some(next) = arranging.arrangement.after(&arranging.selected)
                {
                    arranging.selected = next.to_owned();
                }
            }
            Named::Enter => self.save_arrangement(),
            Named::Escape | Named::F4 => self.stop_arranging(),
            _ => {}
        }
    }

    fn press(&mut self, key: Named) {
        if self.arranging.is_some() {
            self.press_arranging(key);
            return;
        }
        match key {
            Named::F4 => self.arrange(),
            Named::Escape => {
                self.choosing_session = false;
                self.confirming = None;
                if !self.is_busy() {
                    self.answer.zeroize();
                }
                self.effects.push(Effect::Focus);
            }
            Named::Enter if self.stage == Stage::Ready => self.submit(),
            Named::F2 if !self.sessions.is_empty() => {
                self.session = (self.session + 1) % self.sessions.len();
            }
            Named::F3 if !self.users.is_empty() => {
                self.choose_user((self.user + 1) % self.users.len());
            }
            Named::F10 => self.press_power(Power::Suspend),
            Named::F11 => self.press_power(Power::Restart),
            Named::F12 => self.press_power(Power::ShutDown),
            _ => {}
        }
    }

    fn refresh(&mut self) {
        self.refresh_scenery();
        let main = self.main_monitor();
        self.frost = self
            .scene(main.as_deref())
            .and_then(|(background, spot)| look::frost(&background.small, self.size, &spot));
    }

    pub fn handle(&mut self, message: Message) {
        match message {
            Message::Tick(now) => self.now = now,
            Message::Measure(_) | Message::Pointer(..) => {}
            Message::Monitors(monitors) => self.take_monitors(monitors),
            Message::Film(id) => {
                if let Some(film) = self.films.get_mut(&id) {
                    film.advance();
                    if let Some(problem) = film.problem() {
                        eprintln!("zestlogin: {problem}");
                    }
                }
            }
            Message::Arrange => self.arrange(),
            Message::Pick(name) => {
                if let Some(arranging) = &mut self.arranging {
                    arranging.selected = name;
                }
            }
            Message::Number(number) => self.pick(number),
            Message::Shift(towards) => self.shift(towards),
            Message::SaveArrangement => self.save_arrangement(),
            Message::Frame(instant) => {
                self.instant = instant;
                if self
                    .shaken
                    .is_some_and(|start| instant.saturating_duration_since(start) >= SHAKE)
                {
                    self.shaken = None;
                }
                self.drift();
            }
            Message::CapsLock(on) => self.caps_lock = on,
            Message::Typed(mut text) => {
                if self.is_busy() {
                    text.zeroize();
                } else {
                    self.answer.zeroize();
                    self.answer = text;
                    self.confirming = None;
                    if self.submitted || !self.noted {
                        self.note = None;
                    }
                }
            }
            Message::Submit => self.submit(),
            Message::Key(key) => self.press(key),
            Message::Released => {
                self.choosing_session = false;
                self.effects.push(Effect::Focus);
            }
            Message::News(turn, news) => {
                if turn == self.turn {
                    self.hear(news);
                }
            }
            Message::ChooseUser(at) => self.choose_user(at),
            Message::ChooseSession(at) => self.choose_session(at),
            Message::ToggleSessions => {
                self.choosing_session = !self.choosing_session;
                self.confirming = None;
                self.effects.push(Effect::Focus);
            }
            Message::Power(power) => self.press_power(power),
            Message::PowerFailed(text) => self.fail(text),
            Message::Loaded(user, look) => {
                let shown = self.chosen().is_some_and(|chosen| chosen.name == user);
                self.looks.insert(user, *look);
                if shown {
                    self.refresh();
                    self.appear.go_mut(true, self.instant);
                }
            }
            Message::Resized(id, size) => {
                if self.main == Some(id) && self.size != size {
                    self.size = size;
                    self.refresh();
                }
            }
        }
    }
}
