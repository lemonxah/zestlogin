use crate::arrangement::{Arrangement, Towards, by_name};
use crate::battery::Battery;
use crate::board::{Board, Press};
use crate::config::{Config, ScreenKeyboard};
use crate::conversation::Order;
use crate::design::{Content, Pane, Panels, Plan};
use crate::ended::{Ended, JOURNAL};
use crate::film::{Film, Reel};
use crate::keyboard::Layout;
use crate::layout::{self, Spot};
use crate::look::{self, Background, Look, Shape};
use crate::memory::Memory;
use crate::power::Power;
use crate::projector::{Grid, Overlay};
use crate::protocol::{News, Request};
use crate::screens::{self, Monitor, Rows};
use crate::sessions::Session;
use crate::users::User;
use crate::words::Words;
use chrono::{DateTime, Local};
use iced::animation::{Animation, Easing};
use iced::keyboard::key::Named;
use iced::widget::image::Handle;
use iced::{Point, Rectangle, Size, Vector, window};
use image::RgbaImage;
use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use zeroize::{Zeroize, Zeroizing};
use zestwall_engine::Effects;

const SHAKE: Duration = Duration::from_millis(420);
const MOST_WRONG_FINGERS: u8 = 3;
const READER_TRIES: u8 = 2;
const READER_PAUSE: u8 = 3;
const NO_USERS: &str = "No users found. Log in on a text console with Ctrl+Alt+F2.";
const NO_SESSIONS: &str = "No sessions found. Log in on a text console with Ctrl+Alt+F2.";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Stage {
    Naming,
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
    Finger(u64, News),
    ChooseUser(usize),
    ToggleOther,
    ChooseSession(usize),
    ToggleSessions,
    Power(Power),
    Failed(String),
    Reveal,
    NextLayout,
    Layout(usize),
    Layouts(Vec<Layout>),
    ToggleBoard,
    Board(Press),
    Touched,
    Battery(Option<Battery>),
    ToggleSpeech,
    Leave,
    Asleep(bool),
    Shown(bool),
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
    Finger(Order),
    Load(User),
    Power(Power),
    Remember(Memory),
    Arranged(Arrangement),
    Layout(usize),
    Say(String),
    Switch,
    Focus,
    Quit,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Abilities {
    pub changes_layout: bool,
    pub speaks: bool,
    pub switches: bool,
    pub leaves: bool,
}

pub struct App {
    pub config: Config,
    pub locks: bool,
    pub can: Abilities,
    pub words: Words,
    pub users: Vec<User>,
    pub user: usize,
    listed: usize,
    pub typed: Option<User>,
    pub sessions: Vec<Session>,
    pub session: usize,
    pub memory: Memory,
    pub looks: BTreeMap<String, Look>,
    pub plain: Look,
    soft: Option<(RgbaImage, Spot)>,
    frosts: Vec<(Pane, Option<Handle>)>,
    pub answer: String,
    pub stage: Stage,
    pub note: Option<Note>,
    pub finger: bool,
    pub revealed: bool,
    pub caps_lock: bool,
    pub layouts: Vec<Layout>,
    pub layout: usize,
    pub board: Option<Board>,
    pub battery: Option<Battery>,
    pub speaks: bool,
    pub asleep: bool,
    shown: bool,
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
    refused: bool,
    pub main: Option<window::Id>,
    pub size: Size,
    pub stands_for: Option<Size>,
    turn: u64,
    finger_turn: u64,
    finger_again: Option<u8>,
    finger_tries: u8,
    wrong_fingers: u8,
    by_finger: bool,
    was_touched: bool,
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
        Self::with(Words::default(), config, users, sessions, memory, now)
    }

    pub fn with(
        words: Words,
        config: Config,
        users: Vec<User>,
        sessions: Vec<Session>,
        memory: Memory,
        now: DateTime<Local>,
    ) -> Self {
        let last = memory.user.as_ref();
        let known = users.iter().position(|user| last == Some(&user.name));
        let user = known.unwrap_or(0);
        let plain = Look {
            shape: config.shape(),
            panels: config.panels,
            ..Look::default()
        };
        let wants_board = config.screen_keyboard == ScreenKeyboard::Always;
        let mut app = Self {
            config,
            locks: false,
            can: Abilities::default(),
            words,
            users,
            user,
            listed: user,
            typed: None,
            sessions,
            session: 0,
            memory,
            looks: BTreeMap::new(),
            plain,
            soft: None,
            frosts: Vec::new(),
            answer: String::new(),
            stage: Stage::Idle,
            note: None,
            finger: false,
            revealed: false,
            caps_lock: false,
            layouts: Vec::new(),
            layout: 0,
            board: wants_board.then(Board::default),
            battery: None,
            speaks: false,
            asleep: false,
            shown: true,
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
            refused: false,
            main: None,
            size: Size::new(1920.0, 1080.0),
            stands_for: None,
            turn: 0,
            finger_turn: 0,
            finger_again: None,
            finger_tries: 0,
            wrong_fingers: 0,
            by_finger: false,
            was_touched: false,
            early: false,
            submitted: false,
            asked: false,
            noted: false,
            effects: Vec::new(),
        };
        app.effects
            .extend(app.users.iter().cloned().map(Effect::Load));
        app.enter();
        app.recall_name();
        if app.sessions.is_empty() {
            app.fail(NO_SESSIONS);
        } else if app.users.is_empty() && !app.has_other() {
            app.fail(NO_USERS);
        }
        app
    }

    pub fn tell_the_end(&mut self, ended: &Ended) {
        let (report, words) = (&ended.report, &self.words);
        let cause = report.cause();
        let first = words.with(
            "{} ended after {}{}",
            &[&report.name(), &ended.time(), &cause],
        );
        let second = match &report.problem {
            Some(problem) => problem.clone(),
            None => words.with("Details: {}", &[&format!("journalctl -t {JOURNAL}")]),
        };
        self.note = Some(Note {
            error: true,
            text: format!("{first}\n{second}"),
        });
    }

    pub fn has_other(&self) -> bool {
        !self.locks && self.config.other_users
    }

    pub fn is_other(&self) -> bool {
        self.user == self.users.len()
    }

    pub fn powers(&self) -> &[Power] {
        if self.locks {
            &self.config.lock_power_buttons
        } else {
            &self.config.power_buttons
        }
    }

    pub fn keys(&self) -> Option<&Layout> {
        self.layouts.get(self.layout).or(self.layouts.first())
    }

    fn say(&mut self, text: impl Into<String>) {
        if self.speaks {
            self.effects.push(Effect::Say(text.into()));
        }
    }

    pub fn description(&self) -> String {
        let title = self.words.say(if self.locks {
            "The screen is locked"
        } else {
            "Login screen"
        });
        let name = self.name();
        let hint = crate::view::hint(self);
        let note = self.note.as_ref().map(|note| note.text.as_str());
        let caps_lock = self.caps_lock.then(|| self.words.say("Caps Lock is on"));
        [
            Some(title.as_str()),
            Some(&name),
            Some(&hint),
            note,
            caps_lock.as_deref(),
        ]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(". ")
    }

    pub fn name(&self) -> String {
        self.chosen()
            .map_or_else(|| self.words.say("Other user"), |user| user.title.clone())
    }

    fn say_user(&mut self) {
        let text = format!("{}. {}", self.name(), crate::view::hint(self));
        self.say(text);
    }

    pub fn take_effects(&mut self) -> Vec<Effect> {
        std::mem::take(&mut self.effects)
    }

    pub fn chosen(&self) -> Option<&User> {
        self.users.get(self.user).or(self.typed.as_ref())
    }

    pub fn look(&self) -> &Look {
        self.chosen()
            .and_then(|user| self.looks.get(&user.name))
            .unwrap_or(&self.plain)
    }

    pub fn is_wrong(&self) -> bool {
        self.shaken.is_some() || self.refused && self.note.as_ref().is_some_and(|note| note.error)
    }

    pub fn content(&self) -> Content {
        let buttons = [self.has_other(), self.can.speaks, self.has_board()];
        let tools = [self.can.leaves, self.can.switches, self.can_arrange()];
        let count = |all: [bool; 3]| all.into_iter().filter(|is_there| *is_there).count();
        Content {
            users: self.users.len(),
            tools: count(tools) + self.powers().len(),
            buttons: count(buttons),
            has_battery: self.battery.is_some(),
            has_keys: self.keys().is_some(),
        }
    }

    pub fn plan(&self) -> Plan {
        let look = self.look();
        let mut plan = match self.stands_for {
            Some(screen) => {
                let part = self.size.width / screen.width.max(1.0);
                look.shape.plan(screen, self.content()).zoomed(part)
            }
            None => look.shape.plan(self.size, self.content()),
        };
        if look.panels == Panels::Solid {
            for pane in &mut plan.panes {
                pane.opacity = 1.0;
            }
        }
        plan
    }

    pub fn wear(&mut self, shape: &Shape) {
        self.plain.shape = shape.clone();
        for look in self.looks.values_mut() {
            look.shape = shape.clone();
        }
        self.frost_panes();
    }

    pub fn frost(&self, pane: &Pane) -> Option<&Handle> {
        let known = self.frosts.iter().find(|(known, _)| known == pane);
        known.and_then(|(_, frost)| frost.as_ref())
    }

    pub fn is_frosted(&self) -> bool {
        self.frosts.iter().any(|(_, frost)| frost.is_some())
    }

    pub fn light(&self, area: Rectangle) -> Option<f32> {
        let main = self.main_monitor();
        let (background, spot) = self.scene(main.as_deref())?;
        look::light(&background.small, spot.share(area, background.size))
    }

    fn frost_panes(&mut self) {
        let panes = self.plan().panes;
        if self.frosts.len() == panes.len()
            && self
                .frosts
                .iter()
                .zip(&panes)
                .all(|((known, _), pane)| known == pane)
        {
            return;
        }
        let soft = self.soft.as_ref();
        let old = std::mem::take(&mut self.frosts);
        let frost = |pane: &Pane| {
            let same = |(known, _): &&(Pane, _)| {
                (known.area, known.radius) == (pane.area, pane.radius) && known.opacity < 1.0
            };
            if let Some((_, frost)) = old.iter().find(same) {
                return frost.clone().filter(|_| pane.opacity < 1.0);
            }
            let (picture, spot) = soft.filter(|_| pane.opacity < 1.0)?;
            look::frost(picture, spot, pane)
        };
        self.frosts = panes.into_iter().map(|pane| (pane, frost(&pane))).collect();
    }

    pub fn is_busy(&self) -> bool {
        matches!(self.stage, Stage::Checking | Stage::Starting) || self.early
    }

    pub fn is_moving(&self) -> bool {
        self.appear.is_animating(self.instant) || self.shaken.is_some()
    }

    pub fn is_drifting(&self) -> bool {
        !self.asleep && self.scenery.as_ref().is_some_and(Effects::moves)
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
        let text = self.words.say(&text.into());
        self.say(text.clone());
        self.note = Some(Note { error: true, text });
    }

    fn enter(&mut self) {
        self.answer.zeroize();
        self.note = None;
        self.confirming = None;
        self.revealed = false;
        self.finger = false;
        self.finger_tries = 0;
        self.by_finger = false;
        self.refresh();
        let Some(user) = self.chosen().cloned() else {
            self.hang_up();
            self.stage = if self.has_other() {
                Stage::Naming
            } else {
                Stage::Idle
            };
            self.effects.push(Effect::Focus);
            return;
        };
        let last = self.memory.sessions.get(&user.name);
        self.session = self
            .sessions
            .iter()
            .position(|session| Some(&session.id) == last)
            .unwrap_or(0);
        self.ask_for_a_finger();
        self.begin();
    }

    fn hang_up(&mut self) {
        self.turn += 1;
        self.finger_turn += 1;
        self.early = false;
        for (turn, make) in [
            (self.turn, Effect::Order as fn(Order) -> Effect),
            (self.finger_turn, Effect::Finger),
        ] {
            let request = None;
            self.effects.push(make(Order { turn, request }));
        }
    }

    fn ask_for_a_finger(&mut self) {
        self.finger_again = None;
        self.finger_turn += 1;
        let user = self
            .users
            .get(self.user)
            .filter(|_| self.shown && self.config.fingerprint)
            .filter(|_| self.wrong_fingers < MOST_WRONG_FINGERS)
            .map(|user| user.name.clone());
        self.effects.push(Effect::Finger(Order {
            turn: self.finger_turn,
            request: user.map(|user| Request::Touch { user }),
        }));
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

    fn take_name(&mut self) {
        let Some(user) = User::typed(&self.answer) else {
            return;
        };
        self.typed = Some(user);
        self.enter();
        self.say_user();
    }

    fn order(&mut self, request: Request) {
        let request = Some(request);
        self.effects.push(if self.by_finger {
            let turn = self.finger_turn;
            Effect::Finger(Order { turn, request })
        } else {
            let turn = self.turn;
            Effect::Order(Order { turn, request })
        });
    }

    fn submit(&mut self) {
        if self.is_busy() {
            return;
        }
        match self.stage {
            Stage::Naming => self.take_name(),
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
        self.refused = false;
        self.note = None;
        self.revealed = false;
        self.stage = Stage::Checking;
        self.order(Request::Answer {
            text: Zeroizing::new(self.answer.clone()),
        });
        self.answer.zeroize();
    }

    fn start(&mut self) {
        let Some(session) = self.sessions.get(self.session) else {
            self.fail(NO_SESSIONS);
            self.stage = Stage::Idle;
            return;
        };
        let session = Some(session.id.clone());
        self.stage = Stage::Starting;
        self.order(Request::Start { session });
    }

    fn hear_the_finger(&mut self, news: News) {
        if self.by_finger {
            if matches!(news, News::Started | News::Broken(_)) {
                self.hear(news);
            }
            return;
        }
        match news {
            News::Note { error: false, .. } => {
                if !self.finger {
                    self.say(self.words.say("Or use the fingerprint reader"));
                }
                self.finger = true;
            }
            News::Note { error: true, text } => {
                if !self.is_busy() && !text.trim().is_empty() {
                    self.fail(text.trim());
                }
            }
            News::Accepted if self.stage != Stage::Starting => {
                self.turn += 1;
                let (turn, request) = (self.turn, None);
                self.effects.push(Effect::Order(Order { turn, request }));
                self.early = false;
                self.answer.zeroize();
                self.note = None;
                self.by_finger = true;
                self.start();
            }
            News::Accepted | News::Ask { .. } => {
                self.finger_turn += 1;
                let (turn, request) = (self.finger_turn, None);
                self.effects.push(Effect::Finger(Order { turn, request }));
            }
            News::Refused { reason } => {
                self.wrong_fingers += u8::from(reason.is_some());
                self.finger_again = if self.finger {
                    Some(0)
                } else {
                    self.finger_tries += 1;
                    (self.finger_tries <= READER_TRIES).then_some(READER_PAUSE)
                };
            }
            News::Started | News::Broken(_) => {}
        }
    }

    fn hear(&mut self, news: News) {
        match news {
            News::Note { error, text } => {
                self.noted = true;
                let text = text.trim();
                if !text.is_empty() {
                    self.say(text);
                    self.note = Some(Note {
                        error,
                        text: text.to_owned(),
                    });
                }
            }
            News::Ask { secret, prompt } => {
                let is_another = std::mem::replace(&mut self.asked, true);
                self.stage = Stage::Asked { secret, prompt };
                if is_another {
                    self.say(crate::view::hint(self));
                }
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
                self.refused = self.asked;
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
                    (self.chosen().cloned(), self.sessions.get(self.session))
                {
                    if !self.config.hidden_users.contains(&user.name) {
                        self.memory.user = Some(user.name.clone());
                    }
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
                self.by_finger = false;
            }
        }
    }

    fn recall_name(&mut self) {
        let Some(name) = &self.memory.user else {
            return;
        };
        let is_listed = self.users.iter().any(|user| user.name == *name);
        if self.stage == Stage::Naming && !is_listed && !self.config.hidden_users.contains(name) {
            self.answer = name.clone();
        }
    }

    fn turn_to(&mut self, at: usize) {
        self.user = at;
        self.typed = None;
        self.enter();
        self.say_user();
    }

    fn choose_user(&mut self, at: usize) {
        if at < self.users.len() && at != self.user && !self.is_busy() {
            self.turn_to(at);
        }
    }

    fn toggle_other(&mut self) {
        if self.is_other() {
            self.choose_user(self.listed);
        } else if self.has_other() && !self.is_busy() {
            self.listed = self.user;
            self.turn_to(self.users.len());
            self.recall_name();
        }
        self.effects.push(Effect::Focus);
    }

    fn next_user(&mut self) {
        if self.can.switches {
            self.effects.push(Effect::Switch);
            return;
        }
        let next = if self.is_other() {
            self.listed
        } else {
            (self.user + 1) % self.users.len()
        };
        self.choose_user(next);
    }

    fn say_session(&mut self) {
        if let Some(session) = self.sessions.get(self.session) {
            let text = self.words.with("Session: {}", &[&session.name]);
            self.say(text);
        }
    }

    fn choose_session(&mut self, at: usize) {
        if at < self.sessions.len() {
            self.session = at;
            self.say_session();
        }
        self.choosing_session = false;
        self.effects.push(Effect::Focus);
    }

    fn press_power(&mut self, power: Power) {
        if !self.powers().contains(&power) {
            return;
        }
        self.choosing_session = false;
        if power.needs_a_second_press() && self.confirming != Some(power) {
            self.confirming = Some(power);
            self.say(self.confirmation(power));
        } else {
            self.confirming = None;
            self.effects.push(Effect::Power(power));
        }
        self.effects.push(Effect::Focus);
    }

    pub fn confirmation(&self, power: Power) -> String {
        let title = self.words.say(power.title());
        self.words.with("Press {} again to confirm", &[&title])
    }

    fn leave(&mut self) {
        if self.can.leaves && !self.is_busy() {
            self.answer.zeroize();
            self.effects.push(Effect::Quit);
        }
    }

    fn escape(&mut self) {
        let was_open = self.choosing_session || self.confirming.is_some();
        self.choosing_session = false;
        self.confirming = None;
        if !self.is_busy() {
            if !self.answer.is_empty() {
                self.answer.zeroize();
            } else if !was_open && self.typed.take().is_some() {
                self.enter();
                self.say_user();
            } else if !was_open && self.is_other() && !self.users.is_empty() {
                self.choose_user(self.listed);
            } else if !was_open {
                self.leave();
            }
        }
        self.effects.push(Effect::Focus);
    }

    pub fn can_reveal(&self) -> bool {
        self.stage != Stage::Naming && !matches!(self.stage, Stage::Asked { secret: false, .. })
    }

    fn reveal(&mut self) {
        self.revealed = !self.revealed && self.can_reveal();
        self.effects.push(Effect::Focus);
    }

    fn next_layout(&mut self) {
        if self.can.changes_layout && self.layouts.len() > 1 {
            self.effects
                .push(Effect::Layout((self.layout + 1) % self.layouts.len()));
        }
        self.effects.push(Effect::Focus);
    }

    fn use_layout(&mut self, at: usize) {
        if self.layout != at {
            self.layout = at;
            if let Some(keys) = self.keys() {
                let text = self.words.with("Keyboard layout: {}", &[&keys.name]);
                self.say(text);
            }
        }
    }

    pub fn has_board(&self) -> bool {
        self.config.screen_keyboard != ScreenKeyboard::Never && !self.layouts.is_empty()
    }

    fn toggle_board(&mut self) {
        self.board = match self.board {
            None if self.has_board() => Some(Board::default()),
            _ => None,
        };
        self.effects.push(Effect::Focus);
    }

    fn press_board(&mut self, press: Press) {
        let Some(board) = &mut self.board else {
            return;
        };
        match press {
            Press::Letter(letter) => {
                board.after_a_letter();
                let mut text = Zeroizing::new(self.answer.clone());
                text.push(letter);
                self.take_text(std::mem::take(&mut *text));
            }
            Press::Erase => {
                let mut text = Zeroizing::new(self.answer.clone());
                text.pop();
                self.take_text(std::mem::take(&mut *text));
            }
            Press::Enter => self.submit(),
            Press::Hide => self.board = None,
            Press::Shift => board.turn_shift(),
            Press::Other => board.other = !board.other,
        }
        self.effects.push(Effect::Focus);
    }

    fn take_text(&mut self, mut text: String) {
        if self.is_busy() {
            text.zeroize();
            return;
        }
        if self.stage == Stage::Naming && text.len() > self.answer.len() {
            let last = text.chars().next_back().map(String::from);
            self.say(last.unwrap_or_default());
        }
        self.answer.zeroize();
        self.answer = text;
        self.confirming = None;
        if self.submitted || !self.noted {
            self.note = None;
        }
    }

    fn toggle_speech(&mut self) {
        if !self.can.speaks {
            return;
        }
        if self.speaks {
            self.say(self.words.say("Speech is off"));
            self.speaks = false;
        } else {
            self.start_speaking();
        }
        self.effects.push(Effect::Focus);
    }

    pub fn start_speaking(&mut self) {
        self.speaks = self.can.speaks;
        self.say(self.description());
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

    pub fn glass(&self, monitor: Option<&str>, area: Rectangle) -> Option<Overlay> {
        let scenery = self.scenery.as_ref()?;
        if !scenery.settings.gas {
            return None;
        }
        let corner = self.area(monitor).position();
        let panel = area + Vector::new(corner.x, corner.y);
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
        if self.asleep {
            return reels;
        }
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
            Named::Escape => self.escape(),
            Named::Enter if self.stage == Stage::Ready => self.submit(),
            Named::F2 if !self.sessions.is_empty() => {
                self.session = (self.session + 1) % self.sessions.len();
                self.say_session();
            }
            Named::F1 => self.toggle_speech(),
            Named::F3 => self.next_user(),
            Named::F5 => self.next_layout(),
            Named::F6 => self.toggle_board(),
            Named::F7 => self.reveal(),
            Named::F8 => self.toggle_other(),
            Named::F10 => self.press_power(Power::Suspend),
            Named::F11 => self.press_power(Power::Restart),
            Named::F12 => self.press_power(Power::ShutDown),
            _ => {}
        }
    }

    fn refresh(&mut self) {
        self.refresh_scenery();
        let main = self.main_monitor();
        self.soft = self
            .scene(main.as_deref())
            .map(|(background, spot)| (look::soften(&background.small), spot));
        self.frosts.clear();
        self.frost_panes();
    }

    pub fn handle(&mut self, message: Message) {
        let is_drawing = matches!(message, Message::Frame(_) | Message::Film(_));
        self.act(message);
        if !is_drawing {
            self.frost_panes();
        }
    }

    fn act(&mut self, message: Message) {
        match message {
            Message::Tick(now) => {
                self.now = now;
                match self.finger_again {
                    Some(0) if !self.is_busy() => self.ask_for_a_finger(),
                    Some(ticks) => self.finger_again = Some(ticks.saturating_sub(1)),
                    None => {}
                }
            }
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
            Message::CapsLock(on) => {
                if on && !self.caps_lock {
                    self.say(self.words.say("Caps Lock is on"));
                }
                self.caps_lock = on;
            }
            Message::Typed(text) => self.take_text(text),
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
            Message::Finger(turn, news) => {
                if turn == self.finger_turn {
                    self.hear_the_finger(news);
                }
            }
            Message::ChooseUser(at) => {
                if self.can.switches {
                    self.effects.push(Effect::Switch);
                } else {
                    self.choose_user(at);
                }
            }
            Message::ToggleOther => self.toggle_other(),
            Message::ChooseSession(at) => self.choose_session(at),
            Message::ToggleSessions => {
                self.choosing_session = !self.choosing_session;
                self.confirming = None;
                self.effects.push(Effect::Focus);
            }
            Message::Power(power) => self.press_power(power),
            Message::Failed(text) => {
                self.refused = false;
                self.fail(text);
            }
            Message::Reveal => self.reveal(),
            Message::NextLayout => self.next_layout(),
            Message::Layout(at) => self.use_layout(at),
            Message::Layouts(layouts) => self.layouts = layouts,
            Message::ToggleBoard => self.toggle_board(),
            Message::Board(press) => self.press_board(press),
            Message::Touched => {
                let wants = self.config.screen_keyboard == ScreenKeyboard::Auto;
                if !std::mem::replace(&mut self.was_touched, true) && wants && self.board.is_none()
                {
                    self.toggle_board();
                }
            }
            Message::Battery(battery) => self.battery = battery,
            Message::ToggleSpeech => self.toggle_speech(),
            Message::Leave => self.leave(),
            Message::Asleep(asleep) => self.asleep = asleep,
            Message::Shown(shown) => {
                if std::mem::replace(&mut self.shown, shown) != shown && !self.is_busy() {
                    self.finger_tries = 0;
                    self.ask_for_a_finger();
                }
            }
            Message::Loaded(user, look) => {
                let shown = self.chosen().is_some_and(|chosen| chosen.name == user);
                self.looks.insert(user, *look);
                if shown {
                    self.refresh();
                    self.appear.go_mut(true, self.instant);
                    self.effects.push(Effect::Focus);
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
