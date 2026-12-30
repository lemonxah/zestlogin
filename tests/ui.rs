use iced::advanced::widget::operation;
use iced::keyboard::key::Named;
use iced::mouse::{self, Button};
use iced::{Event, Point, Rectangle, Size, event, touch, window};
use iced_test::core::renderer::Headless;
use iced_test::core::{Font, Pixels, clipboard, renderer as drawing};
use iced_test::runtime::user_interface::{Cache, UserInterface};
use iced_test::selector::{Candidate, Selector};
use iced_test::simulator;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};
use zestlogin::app::{Abilities, App, Effect, Message, Stage};
use zestlogin::battery::Battery;
use zestlogin::board::Press;
use zestlogin::config::{Config, Keyboard, ScreenKeyboard};
use zestlogin::conversation::{self, Order};
use zestlogin::design::{Design, Panels};
use zestlogin::ended::{Ended, Report};
use zestlogin::keyboard::{self, Layout};
use zestlogin::look::{Background, Backgrounds, Look, Shape};
use zestlogin::memory::Memory;
use zestlogin::own::Own;
use zestlogin::palette::Palette;
use zestlogin::power::Power;
use zestlogin::protocol::News;
use zestlogin::screens::Monitor;
use zestlogin::sessions::{Kind, Session};
use zestlogin::stand_in::{StandIn, Step};
use zestlogin::users::User;
use zestlogin::words::{LANGUAGES, Words};
use zestlogin::{shell, view};

const PASSWORD: Step = Step::Secret("Password: ", "orange");
const PATIENCE: Duration = Duration::from_secs(5);

struct Screen {
    app: App,
    stand_in: StandIn,
    orders: Sender<Order>,
    fingers: Sender<Order>,
    news: Receiver<Message>,
    said: Vec<String>,
    layouts: Vec<usize>,
    switched: usize,
    powers: Vec<Power>,
    remembered: Option<Memory>,
    arranged: Option<String>,
    quit: bool,
    size: Size,
    cache: Option<Cache>,
    renderer: iced::Renderer,
    main: window::Id,
}

fn user(name: &str, title: &str, id: u32) -> User {
    User {
        name: name.into(),
        title: title.into(),
        id,
        home: PathBuf::from("/home").join(name),
        shell: "/usr/bin/zsh".into(),
    }
}

fn session(id: &str, name: &str) -> Session {
    Session {
        id: id.into(),
        name: name.into(),
        kind: Kind::Wayland,
        command: vec![format!("/usr/bin/{id}")],
        desktops: vec![name.into()],
    }
}

fn sam() -> Vec<User> {
    vec![user("sam", "Sam Example", 1000)]
}

fn both() -> Vec<User> {
    vec![user("sam", "Sam Example", 1000), user("alex", "Alex", 1001)]
}

fn sessions() -> Vec<Session> {
    vec![session("hyprland", "Hyprland"), session("sway", "Sway")]
}

impl Screen {
    fn new(steps: impl Into<Vec<Step>>) -> Self {
        Self::with(StandIn::with(steps), sam(), sessions(), Memory::default())
    }

    fn with(stand_in: StandIn, users: Vec<User>, sessions: Vec<Session>, memory: Memory) -> Self {
        let (sender, news) = channel();
        let talk = |hear: fn(u64, News) -> Message| {
            let (sender, connected) = (sender.clone(), stand_in.clone());
            conversation::spawn(
                Arc::new(move || connected.connect()),
                Arc::new(move |turn, news| {
                    let _ = sender.send(hear(turn, news));
                }),
            )
        };
        let orders = talk(Message::News);
        let fingers = talk(Message::Finger);
        let now = "2026-12-25T17:04:00+02:00"
            .parse::<chrono::DateTime<chrono::FixedOffset>>()
            .unwrap()
            .naive_local()
            .and_local_timezone(chrono::Local)
            .unwrap();
        let mut app = App::new(Config::default(), users, sessions, memory, now);
        let main = window::Id::unique();
        app.main = Some(main);
        let renderer = iced::futures::executor::block_on(<iced::Renderer as Headless>::new(
            Font::with_name("Fira Sans"),
            Pixels(16.0),
            Some(&std::env::var("ZESTLOGIN_RENDERER").unwrap_or("tiny-skia".into())),
        ))
        .expect("a software renderer");
        let size = Size::new(1600.0, 900.0);
        let mut screen = Self {
            app,
            stand_in,
            orders,
            fingers,
            news,
            said: Vec::new(),
            layouts: Vec::new(),
            switched: 0,
            powers: Vec::new(),
            remembered: None,
            arranged: None,
            quit: false,
            size,
            cache: Some(Cache::new()),
            renderer,
            main,
        };
        screen.send(Message::Resized(main, size));
        screen
    }

    fn ready(steps: impl Into<Vec<Step>>) -> Self {
        let mut screen = Self::new(steps);
        screen.until(|app| !matches!(app.stage, Stage::Waiting));
        screen
    }

    fn send(&mut self, message: Message) {
        self.app.handle(message);
        self.perform();
    }

    fn perform(&mut self) {
        for effect in self.app.take_effects() {
            match effect {
                Effect::Order(order) => self.orders.send(order).unwrap(),
                Effect::Finger(order) => self.fingers.send(order).unwrap(),
                Effect::Say(text) => self.said.push(text),
                Effect::Layout(at) => self.layouts.push(at),
                Effect::Switch => self.switched += 1,
                Effect::Focus => self.interface(|interface, renderer| {
                    interface.operate(
                        renderer,
                        &mut operation::focusable::focus::<()>(view::answer_id()),
                    );
                }),
                Effect::Power(power) => self.powers.push(power),
                Effect::Remember(memory) => self.remembered = Some(memory),
                Effect::Arranged(arrangement) => self.arranged = Some(arrangement.text()),
                Effect::Quit => self.quit = true,
                Effect::Load(_) => {}
            }
        }
    }

    fn until(&mut self, wanted: impl Fn(&App) -> bool) {
        let end = Instant::now() + PATIENCE;
        while !wanted(&self.app) {
            let left = end.saturating_duration_since(Instant::now());
            let message = self
                .news
                .recv_timeout(left)
                .unwrap_or_else(|_| panic!("still {:?}, {:?}", self.app.stage, self.app.note));
            self.send(message);
        }
    }

    fn until_quit(&mut self) {
        let end = Instant::now() + PATIENCE;
        while !self.quit {
            let left = end.saturating_duration_since(Instant::now());
            let message = self.news.recv_timeout(left).expect("the session to start");
            self.send(message);
        }
    }

    fn interface<T>(
        &mut self,
        work: impl FnOnce(
            &mut UserInterface<'_, Message, iced::Theme, iced::Renderer>,
            &mut iced::Renderer,
        ) -> T,
    ) -> T {
        let cache = self.cache.take().unwrap_or_default();
        let mut interface = UserInterface::build(
            view::window(&self.app, self.main, Some("DP-3")),
            self.size,
            cache,
            &mut self.renderer,
        );
        let result = work(&mut interface, &mut self.renderer);
        self.cache = Some(interface.into_cache());
        result
    }

    fn events(&mut self, events: &[Event], cursor: Option<Point>) {
        let cursor = cursor.map_or(mouse::Cursor::Unavailable, mouse::Cursor::Available);
        for event in events {
            let mut messages = Vec::new();
            let statuses = self.interface(|interface, renderer| {
                interface
                    .update(
                        std::slice::from_ref(event),
                        cursor,
                        renderer,
                        &mut clipboard::Null,
                        &mut messages,
                    )
                    .1
            });
            let status = statuses.first().copied().unwrap_or(event::Status::Ignored);
            for message in messages {
                self.send(message);
            }
            if let Some(message) = shell::heard(event.clone(), status, self.main)
                && !matches!(message, Message::CapsLock(_))
            {
                self.send(message);
            }
        }
    }

    fn write(&mut self, text: &str) {
        for letter in text.chars() {
            let events: Vec<_> = simulator::typewrite(&letter.to_string()).collect();
            self.events(&events, None);
        }
    }

    fn press(&mut self, key: Named) {
        let events: Vec<_> = simulator::tap_key(key, None).collect();
        self.events(&events, None);
    }

    fn texts(&mut self) -> Vec<(String, Point)> {
        let mut operation = Selector::find_all(|candidate: Candidate<'_>| match candidate {
            Candidate::Text {
                content, bounds, ..
            } => Some((content.to_owned(), bounds.center())),
            _ => None,
        });
        self.interface(|interface, renderer| {
            interface.operate(renderer, &mut operation::black_box(&mut operation));
        });
        match iced::advanced::widget::Operation::finish(&operation) {
            operation::Outcome::Some(found) => found,
            _ => Vec::new(),
        }
    }

    fn places(&mut self) -> Vec<(String, Rectangle)> {
        let mut operation = Selector::find_all(|candidate: Candidate<'_>| match candidate {
            Candidate::Text {
                content, bounds, ..
            } => Some((content.to_owned(), bounds)),
            Candidate::TextInput { bounds, .. } => Some(("the field".to_owned(), bounds)),
            _ => None,
        });
        self.interface(|interface, renderer| {
            interface.operate(renderer, &mut operation::black_box(&mut operation));
        });
        match iced::advanced::widget::Operation::finish(&operation) {
            operation::Outcome::Some(found) => found,
            _ => Vec::new(),
        }
    }

    fn assert_unmoved(&mut self, before: &[(String, Rectangle)], what: &str) {
        let now = self.places();
        let is_close = |one: &Rectangle, other: &Rectangle| {
            let apart = [
                one.x - other.x,
                one.y - other.y,
                one.width - other.width,
                one.height - other.height,
            ];
            apart.iter().all(|by| by.abs() < 0.01)
        };
        for place in before {
            assert!(
                now.iter()
                    .any(|(words, area)| *words == place.0 && is_close(area, &place.1)),
                "{what}: {place:?} is not where it was: {now:?}"
            );
        }
    }

    fn shows(&mut self, text: &str) -> bool {
        self.texts().iter().any(|(content, _)| content == text)
    }

    fn click_at(&mut self, point: Point) {
        self.events(
            &[
                Event::Mouse(mouse::Event::CursorMoved { position: point }),
                Event::Mouse(mouse::Event::ButtonPressed(Button::Left)),
                Event::Mouse(mouse::Event::ButtonReleased(Button::Left)),
            ],
            Some(point),
        );
    }

    fn click(&mut self, text: &str) {
        let point = self
            .texts()
            .into_iter()
            .find(|(content, _)| content == text)
            .unwrap_or_else(|| panic!("{text} is not shown"))
            .1;
        self.click_at(point);
    }

    fn started(&self) -> Option<zestlogin::stand_in::Started> {
        self.stand_in.started.lock().unwrap().clone()
    }

    fn save(&mut self, name: &str) {
        if let Some(folder) = std::env::var_os("ZESTLOGIN_PICTURES") {
            let file = Path::new(&folder).join(format!("{name}.png"));
            self.drawn().save(file).unwrap();
        }
    }

    fn drawn(&mut self) -> image::RgbaImage {
        self.app.instant += Duration::from_secs(1);
        let size = self.size;
        let pixels = self.interface(|interface, renderer| {
            let theme = iced::Theme::Dark;
            let style = drawing::Style {
                text_color: iced::Color::WHITE,
            };
            let _ = interface.update(
                &[Event::Window(
                    window::Event::RedrawRequested(Instant::now()),
                )],
                mouse::Cursor::Unavailable,
                renderer,
                &mut clipboard::Null,
                &mut Vec::new(),
            );
            interface.draw(renderer, &theme, &style, mouse::Cursor::Unavailable);
            renderer.screenshot(
                Size::new(size.width as u32, size.height as u32),
                1.0,
                iced::Color::BLACK,
            )
        });
        image::RgbaImage::from_raw(size.width as u32, size.height as u32, pixels).unwrap()
    }

    fn wear(&mut self, shape: impl Into<Shape>) {
        self.app.plain.shape = shape.into();
        for user in self.app.users.clone() {
            let look = Look {
                shape: self.app.plain.shape.clone(),
                ..self.app.looks.remove(&user.name).unwrap_or_default()
            };
            self.send(Message::Loaded(user.name, Box::new(look)));
        }
    }

    fn resize(&mut self, width: f32, height: f32) {
        self.size = Size::new(width, height);
        self.send(Message::Resized(self.main, self.size));
    }

    fn dress(&mut self) {
        let picture = std::env::var_os("ZESTLOGIN_WALLPAPER").map_or_else(
            || {
                image::RgbaImage::from_fn(1600, 900, |x, y| {
                    image::Rgba([(x / 8) as u8, (y / 4) as u8, 120, 255])
                })
            },
            |path| image::open(path).unwrap().into_rgba8(),
        );
        let palette = std::env::var_os("ZESTLOGIN_THEME").map_or_else(Palette::default, |path| {
            Palette::parse(&std::fs::read_to_string(path).unwrap()).unwrap()
        });
        for user in self.app.users.clone() {
            let look = Look {
                palette,
                backgrounds: Backgrounds {
                    every: Some(Background::new(picture.clone().into(), None)),
                    ..Backgrounds::default()
                },
                picture: None,
                shape: self.app.plain.shape.clone(),
                ..Look::default()
            };
            self.send(Message::Loaded(user.name, Box::new(look)));
        }
    }
}

#[test]
fn the_right_password_starts_the_session() {
    let mut screen = Screen::ready([PASSWORD]);
    screen.write("orange");
    screen.press(Named::Enter);
    screen.until_quit();
    let started = screen.started().unwrap();
    assert_eq!(started.user, "sam");
    assert_eq!(started.session.as_deref(), Some("hyprland"));
    let memory = screen.remembered.unwrap();
    assert_eq!(memory.user.as_deref(), Some("sam"));
    assert_eq!(memory.sessions["sam"], "hyprland");
}

#[test]
fn a_wrong_password_is_told_and_can_be_corrected() {
    let mut screen = Screen::ready([PASSWORD]);
    screen.write("apple");
    screen.press(Named::Enter);
    assert_eq!(screen.app.stage, Stage::Checking);
    screen.until(|app| app.note.is_some());
    assert!(screen.shows("Wrong password"));
    assert!(screen.app.answer.is_empty());
    assert!(screen.started().is_none());
    screen.until(|app| matches!(app.stage, Stage::Asked { .. }));
    assert!(screen.shows("Wrong password"));
    screen.write("o");
    assert!(!screen.shows("Wrong password"));
    screen.write("range");
    screen.press(Named::Enter);
    screen.until_quit();
    assert!(screen.started().is_some());
}

#[test]
fn a_password_typed_before_the_question_is_sent_when_it_is_asked() {
    let mut screen = Screen::new([PASSWORD]);
    assert_eq!(screen.app.stage, Stage::Waiting);
    screen.write("orange");
    screen.press(Named::Enter);
    screen.until_quit();
    assert!(screen.started().is_some());
}

#[test]
fn a_user_without_a_password_is_not_logged_in_without_a_key_press() {
    let mut screen = Screen::ready([]);
    assert_eq!(screen.app.stage, Stage::Ready);
    assert!(screen.started().is_none());
    screen.press(Named::Enter);
    screen.until_quit();
    assert!(screen.started().is_some());
}

#[test]
fn a_fingerprint_logs_in_without_a_key_press() {
    let mut screen = Screen::new([Step::Info("Place your finger on the reader")]);
    screen.until_quit();
    assert!(screen.started().is_some());
}

#[test]
fn a_second_question_is_asked_and_its_answer_is_readable() {
    let mut screen = Screen::ready([PASSWORD, Step::Visible("Code: ", "123")]);
    assert_eq!(view::hint(&screen.app), "Password");
    screen.write("orange");
    screen.press(Named::Enter);
    screen.until(|app| matches!(app.stage, Stage::Asked { secret: false, .. }));
    assert_eq!(view::hint(&screen.app), "Code");
    screen.write("123");
    screen.press(Named::Enter);
    screen.until_quit();
    assert!(screen.started().is_some());
}

#[test]
fn the_reason_from_the_system_is_shown_and_not_replaced() {
    let mut screen = Screen::ready([
        PASSWORD,
        Step::Error("The account is locked due to 3 failed logins."),
        Step::Refuse,
    ]);
    screen.write("orange");
    screen.press(Named::Enter);
    screen.until(|app| app.shaken.is_some());
    assert!(screen.shows("The account is locked due to 3 failed logins."));
}

#[test]
fn a_user_who_is_refused_at_once_is_not_tried_again_and_again() {
    let mut screen = Screen::ready([Step::Error("System is going down."), Step::Refuse]);
    assert_eq!(screen.app.stage, Stage::Idle);
    assert!(screen.shows("System is going down."));
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(screen.stand_in.begun.lock().unwrap().len(), 1);
    screen.press(Named::Enter);
    screen.until(|app| app.stage == Stage::Idle);
    assert_eq!(screen.stand_in.begun.lock().unwrap().len(), 2);
}

#[test]
fn a_service_that_is_gone_is_told_and_asked_again() {
    let (sender, news) = channel();
    let gone = Arc::new(AtomicBool::new(true));
    let mut screen = Screen::ready([PASSWORD]);
    let (away, stand_in) = (gone.clone(), screen.stand_in.clone());
    screen.orders = conversation::spawn(
        Arc::new(move || {
            if away.load(Ordering::SeqCst) {
                Err(std::io::Error::from(std::io::ErrorKind::NotFound))
            } else {
                stand_in.connect()
            }
        }),
        Arc::new(move |turn, news| {
            let _ = sender.send(Message::News(turn, news));
        }),
    );
    screen.news = news;
    screen.app.stage = Stage::Idle;
    screen.write("orange");
    screen.press(Named::Enter);
    screen.until(|app| app.note.is_some());
    assert_eq!(screen.app.stage, Stage::Idle);
    assert!(
        screen
            .app
            .note
            .as_ref()
            .unwrap()
            .text
            .contains("login service")
    );
    gone.store(false, Ordering::SeqCst);
    screen.press(Named::Enter);
    screen.until_quit();
    assert!(screen.started().is_some());
}

#[test]
fn the_last_user_and_session_are_chosen() {
    let mut memory = Memory {
        user: Some("alex".into()),
        ..Memory::default()
    };
    memory.sessions.insert("alex".into(), "sway".into());
    let mut screen = Screen::with(StandIn::with([PASSWORD]), both(), sessions(), memory);
    assert!(screen.shows("Alex") && screen.shows("Sway"));
    screen.until(|app| matches!(app.stage, Stage::Asked { .. }));
    screen.press(Named::F3);
    assert!(screen.shows("Sam Example") && screen.shows("Hyprland"));
    screen.press(Named::F3);
    assert!(screen.shows("Alex") && screen.shows("Sway"));
}

#[test]
fn another_user_starts_a_new_conversation() {
    let mut screen = Screen::with(
        StandIn::with([PASSWORD]),
        both(),
        sessions(),
        Memory::default(),
    );
    screen.until(|app| matches!(app.stage, Stage::Asked { .. }));
    screen.write("half");
    screen.click("A");
    assert!(screen.app.answer.is_empty());
    screen.until(|app| matches!(app.stage, Stage::Asked { .. }));
    screen.write("orange");
    screen.press(Named::Enter);
    screen.until_quit();
    assert_eq!(screen.started().unwrap().user, "alex");
    assert_eq!(*screen.stand_in.begun.lock().unwrap(), ["sam", "alex"]);
}

#[test]
fn a_session_is_chosen_with_the_mouse_and_with_the_keyboard() {
    let mut screen = Screen::ready([PASSWORD]);
    screen.click("Hyprland");
    screen.click("Sway");
    assert!(!screen.app.choosing_session);
    screen.write("orange");
    screen.press(Named::Enter);
    screen.until_quit();
    assert_eq!(screen.started().unwrap().session.as_deref(), Some("sway"));

    let mut screen = Screen::ready([PASSWORD]);
    screen.press(Named::F2);
    assert!(screen.shows("Sway") && !screen.shows("Hyprland"));
}

const SIZES: [(f32, f32); 3] = [(1920.0, 1080.0), (1024.0, 600.0), (1080.0, 1920.0)];

fn every_design_and_size() -> impl Iterator<Item = (Design, f32, f32)> {
    let sizes = |design| SIZES.map(|(width, height)| (design, width, height));
    Design::ALL.into_iter().flat_map(sizes)
}

#[test]
fn nothing_moves_when_lists_and_notes_appear() {
    for (design, width, height) in every_design_and_size() {
        let name = format!("{} {width}", design.name());
        let mut screen = Screen::with(
            StandIn::with([PASSWORD]),
            both(),
            sessions(),
            Memory::default(),
        );
        screen.wear(design);
        screen.resize(width, height);
        screen.until(|app| matches!(app.stage, Stage::Asked { .. }));
        let before = screen.places();
        assert!(before.iter().any(|(name, _)| name == "the field"));

        screen.click("Hyprland");
        assert!(screen.app.choosing_session && screen.shows("Sway"));
        screen.assert_unmoved(&before, &format!("{name}: the open list"));
        screen.press(Named::Escape);
        assert!(!screen.app.choosing_session && !screen.shows("Sway"));

        screen.press(Named::F12);
        assert!(screen.shows("Press Shut down again to confirm"));
        screen.assert_unmoved(&before, &format!("{name}: the confirmation"));
        screen.press(Named::Escape);

        screen.app.caps_lock = true;
        screen.assert_unmoved(&before, &format!("{name}: Caps Lock"));
        screen.write("apple");
        screen.press(Named::Enter);
        screen.until(|app| app.note.is_some() && matches!(app.stage, Stage::Asked { .. }));
        assert!(screen.shows("Wrong password") && screen.shows("Caps Lock is on"));
        screen.app.shaken = None;
        screen.assert_unmoved(&before, &format!("{name}: the notes"));
    }
}

#[test]
fn a_session_is_chosen_from_the_list_of_every_design() {
    for (design, width, height) in every_design_and_size() {
        let mut screen = Screen::ready([PASSWORD]);
        screen.wear(design);
        screen.resize(width, height);
        screen.click("Hyprland");
        screen.click("Sway");
        assert_eq!(screen.app.session, 1, "{} {width}", design.name());
        assert!(!screen.app.choosing_session);
    }
}

#[test]
fn a_new_design_keeps_what_was_typed() {
    let mut screen = Screen::ready([PASSWORD]);
    let mut expected = String::new();
    for (design, letter) in Design::ALL.into_iter().rev().zip("orange!".chars()) {
        screen.wear(design);
        screen.write(&letter.to_string());
        expected.push(letter);
        assert_eq!(screen.app.answer, expected, "{}", design.name());
    }
}

#[test]
fn every_panel_is_drawn_with_and_without_a_picture() {
    for design in Design::ALL {
        for (has_picture, panels) in [
            (false, Panels::Frosted),
            (true, Panels::Frosted),
            (true, Panels::Solid),
        ] {
            let mut screen = full([PASSWORD]);
            screen.resize(1920.0, 1080.0);
            screen.wear(design);
            let before = screen.places();
            if has_picture {
                screen.dress();
                screen.assert_unmoved(&before, &format!("{design:?}: the picture"));
            }
            for user in screen.app.users.clone() {
                let look = screen.app.looks.remove(&user.name).unwrap_or_default();
                let look = Look { panels, ..look };
                screen.send(Message::Loaded(user.name, Box::new(look)));
            }
            let picture = screen.drawn();
            let bright = |x: f32, y: f32| {
                let pixel = picture.get_pixel(x as u32, y as u32).0;
                pixel[..3].iter().map(|part| i32::from(*part)).sum::<i32>()
            };
            let panes = screen.app.plan().panes;
            assert!(!panes.is_empty(), "{design:?} has no panels");
            for pane in panes {
                let (x, y) = (pane.area.center_x(), pane.area.y.round());
                let edge = (-1..=1).map(|by| bright(x, y + by as f32)).max().unwrap();
                let inside = bright(x, y + 4.0);
                assert!(
                    edge > inside + 20,
                    "{design:?} {panels:?} {has_picture}: {pane:?} is not drawn: {edge} {inside}"
                );
                if panels == Panels::Solid {
                    let ground = screen.app.look().palette.background.into_rgba8();
                    let inside = picture.get_pixel(x as u32, y as u32 + 4).0;
                    assert_eq!(inside[..3], ground[..3], "{design:?}: {pane:?}");
                }
            }
        }
    }
}

#[test]
fn a_layout_with_extreme_numbers_is_drawn() {
    let mut text = String::from("[password]\nplace = { width = 400, height = 56 }\n");
    text.push_str(
        "[clock]\nplace = { width = 8000, height = 8000 }\nsize = 900\ndate-size = 900\n",
    );
    for at in 0..24 {
        text.push_str(&format!(
            "[[panels]]\nplace = {{ left = {}, top = -4000, width = 8000, height = 8000 }}\nradius = 1000\n",
            at * 300 - 8000
        ));
    }
    for size in [6, 900] {
        let words = "Workshop ".repeat(20);
        text.push_str(&format!(
            "[[texts]]\ntext = \"{words}\"\nsize = {size}\nplace = {{ width = 8000, height = 8000 }}\n"
        ));
    }
    let own = Own::parse(&text).unwrap();
    let mut screen = full([PASSWORD]);
    screen.resize(3840.0, 2160.0);
    screen.wear(Shape::Own(own.into()));
    screen.dress();
    screen.save("extreme");
    screen.write("orange");
    screen.press(Named::Enter);
    screen.until_quit();
    assert!(screen.started().is_some());
}

#[test]
fn an_own_layout_is_drawn_and_gives_way_where_it_does_not_fit() {
    let text = r#"
        [password]
        place = { left = 100, bottom = 100, width = 500, height = 60 }

        [user-name]
        place = { left = 100, bottom = 170, width = 500, height = 40 }
        align = "left"

        [[texts]]
        text = "Workshop"
        place = { right = 80, top = 60, width = 600, height = 90 }
        align = "right"
        size = 60
        colour = "accent"
    "#;
    let own = Own::parse(text).unwrap();
    let mut screen = full([PASSWORD]);
    screen.resize(1920.0, 1080.0);
    screen.wear(Shape::Own(own.into()));
    screen.dress();
    assert!(screen.shows("Workshop") && screen.shows("Sam Example"));
    assert!(!screen.shows("Hyprland"));
    assert_eq!(
        screen.app.plan().field,
        Rectangle::new(Point::new(100.0, 920.0), Size::new(500.0, 60.0))
    );
    screen.save("own");
    screen.press(Named::F6);
    screen.save("own-board");
    screen.press(Named::F6);
    screen.write("ora");
    screen.resize(1080.0, 1920.0);
    assert!(!screen.shows("Workshop") && screen.shows("Hyprland"));
    screen.write("nge");
    screen.press(Named::Enter);
    screen.until_quit();
    assert!(screen.started().is_some());
}

#[test]
fn the_session_list_closes_with_a_click_elsewhere_and_hides_no_confirmation() {
    let mut screen = Screen::ready([PASSWORD]);
    screen.click("Hyprland");
    screen.click_at(Point::new(1400.0, 100.0));
    assert!(!screen.app.choosing_session);
    screen.press(Named::F12);
    screen.click("Hyprland");
    assert!(screen.app.choosing_session);
    assert_eq!(screen.app.confirming, None);
    screen.press(Named::F12);
    assert!(!screen.app.choosing_session);
    assert!(screen.powers.is_empty());
}

#[test]
fn many_sessions_stay_inside_the_panel() {
    let many: Vec<_> = (0..40)
        .map(|at| session(&format!("s{at}"), &format!("Session {at}")))
        .collect();
    let mut screen = Screen::with(StandIn::with([PASSWORD]), sam(), many, Memory::default());
    let before = screen.places();
    screen.send(Message::ToggleSessions);
    screen.assert_unmoved(&before, "a long list");
    screen.dress();
    screen.save("many-sessions");
}

#[test]
fn typing_goes_to_the_password_after_a_click_elsewhere() {
    let mut screen = Screen::ready([PASSWORD]);
    screen.click_at(Point::new(1400.0, 100.0));
    screen.write("orange");
    assert_eq!(screen.app.answer, "orange");
}

#[test]
fn typing_goes_to_the_password_after_the_background_appears() {
    let mut screen = Screen::ready([PASSWORD]);
    screen.write("ora");
    screen.dress();
    assert!(screen.app.is_frosted());
    screen.write("nge");
    assert_eq!(screen.app.answer, "orange");
}

#[test]
fn the_lock_screen_looks_like_the_login_screen() {
    let shown = |locks| {
        let one = vec![session("hyprland", "Hyprland")];
        let mut screen = Screen::with(StandIn::with([PASSWORD]), sam(), one, Memory::default());
        screen.app.locks = locks;
        screen.until(|app| !matches!(app.stage, Stage::Waiting));
        let asked = screen.places();
        screen.write("apple");
        screen.press(Named::Enter);
        screen.until(|app| app.note.is_some());
        [asked, screen.places()]
    };
    assert_eq!(shown(true), shown(false));
}

#[test]
fn enter_without_a_password_is_not_an_attempt_to_unlock() {
    let mut screen = Screen::ready([PASSWORD]);
    screen.app.locks = true;
    screen.press(Named::Enter);
    assert!(matches!(screen.app.stage, Stage::Asked { .. }));
    screen.write("orange");
    screen.press(Named::Enter);
    screen.until_quit();
}

#[test]
fn the_lock_screen_speaks_of_unlocking() {
    let mut screen = Screen::ready([]);
    screen.app.locks = true;
    assert_eq!(view::hint(&screen.app), "Press Enter to unlock");
    screen.app.handle(three_monitors());
    assert!(!screen.app.can_arrange());
    screen.press(Named::Enter);
    screen.until_quit();
}

#[test]
fn shutting_down_needs_a_second_press() {
    let mut screen = Screen::ready([PASSWORD]);
    screen.press(Named::F12);
    assert!(screen.powers.is_empty());
    assert!(screen.shows("Press Shut down again to confirm"));
    screen.press(Named::F11);
    assert!(screen.powers.is_empty());
    screen.press(Named::Escape);
    screen.press(Named::F12);
    assert!(screen.powers.is_empty());
    screen.press(Named::F12);
    assert_eq!(screen.powers, [Power::ShutDown]);
    screen.press(Named::F10);
    assert_eq!(screen.powers, [Power::ShutDown, Power::Suspend]);
}

#[test]
fn without_sessions_or_users_the_text_console_is_named() {
    for (users, sessions, other_users) in
        [(sam(), Vec::new(), true), (Vec::new(), sessions(), false)]
    {
        let config = Config {
            other_users,
            ..Config::default()
        };
        let now = chrono::Local::now();
        let app = App::new(config, users, sessions, Memory::default(), now);
        let mut screen = Screen::ready([PASSWORD]);
        let main = screen.app.main;
        screen.app = app;
        screen.app.main = main;
        let texts = screen.texts();
        assert!(
            texts.iter().any(|(text, _)| text.contains("Ctrl+Alt+F2")),
            "{texts:?}"
        );
        screen.press(Named::Enter);
        screen.press(Named::F2);
        screen.press(Named::F3);
        screen.press(Named::F8);
    }
}

#[test]
fn the_password_is_not_drawn_as_text() {
    let mut screen = Screen::ready([PASSWORD]);
    screen.write("orange");
    assert!(screen.texts().iter().all(|(text, _)| text != "orange"));
}

#[test]
fn every_state_fits_every_size() {
    let sizes = [
        ("large", 3840.0, 2160.0),
        ("wide", 2560.0, 1440.0),
        ("usual", 1920.0, 1080.0),
        ("small", 1024.0, 600.0),
        ("upright", 1080.0, 1920.0),
        ("tiny", 200.0, 100.0),
    ];
    let all = Design::ALL.into_iter().flat_map(|design| {
        let sizes = sizes.into_iter();
        sizes.map(move |(name, width, height)| (design, name, width, height))
    });
    for (design, name, width, height) in all {
        let name = format!("{}-{name}", design.name());
        let mut screen = Screen::with(
            StandIn::with([PASSWORD]),
            both(),
            sessions(),
            Memory::default(),
        );
        screen.wear(design);
        screen.resize(width, height);
        screen.save(&format!("{name}-plain"));
        screen.dress();
        screen.until(|app| matches!(app.stage, Stage::Asked { .. }));
        screen.write("apple");
        screen.save(&format!("{name}-typed"));
        screen.press(Named::Enter);
        screen.until(|app| app.note.is_some());
        screen.app.caps_lock = true;
        screen.send(Message::ToggleSessions);
        screen.send(Message::Power(Power::Restart));
        screen.save(&format!("{name}-full"));
        screen.send(Message::ToggleSessions);
        screen.save(&format!("{name}-sessions"));
        if height >= 600.0 {
            for (text, point) in screen.texts() {
                assert!(
                    point.x > 0.0 && point.x < width && point.y > 0.0 && point.y < height,
                    "{name}: {text} is at {point:?}"
                );
            }
        }
    }
}

#[test]
fn a_new_size_or_scale_is_measured_and_not_taken_from_the_event() {
    let id = window::Id::unique();
    for event in [
        window::Event::Resized(Size::new(1266.0, 683.0)),
        window::Event::Rescaled(1.0),
        window::Event::Opened {
            position: None,
            size: Size::new(1.0, 1.0),
        },
    ] {
        assert!(matches!(
            shell::heard(Event::Window(event), event::Status::Ignored, id),
            Some(Message::Measure(measured)) if measured == id
        ));
    }
}

fn three_monitors() -> Message {
    let monitor = |name: &str, width, height| Monitor {
        name: name.into(),
        width,
        height,
        ..Monitor::default()
    };
    Message::Monitors(vec![vec![
        monitor("DP-1", 1920.0, 1080.0),
        monitor("DP-2", 1920.0, 1080.0),
        monitor("DP-3", 2560.0, 1440.0),
    ]])
}

#[test]
fn monitors_are_arranged_with_the_keyboard() {
    let mut screen = Screen::ready([PASSWORD]);
    screen.press(Named::F4);
    assert!(
        screen.app.arranging.is_none(),
        "there is nothing to arrange"
    );
    screen.send(three_monitors());
    screen.write("ora");
    screen.press(Named::F4);
    screen.dress();
    assert!(screen.shows("DP-3   2560 × 1440"));
    screen.write("1");
    assert_eq!(screen.app.arranging.as_ref().unwrap().selected, "DP-1");
    screen.press(Named::ArrowRight);
    screen.press(Named::ArrowRight);
    screen.press(Named::ArrowRight);
    screen.save("arrange");
    screen.press(Named::F12);
    assert_eq!(screen.app.confirming, None);
    screen.press(Named::Enter);
    assert_eq!(screen.arranged.as_deref(), Some("DP-2 DP-3 DP-1\n"));
    assert!(screen.app.arranging.is_none());
    screen.write("nge");
    screen.press(Named::Enter);
    screen.until_quit();
}

#[test]
fn monitors_are_arranged_with_the_mouse() {
    let mut screen = Screen::ready([PASSWORD]);
    screen.send(three_monitors());
    screen.send(Message::Arrange);
    screen.click("DP-2");
    assert_eq!(screen.app.arranging.as_ref().unwrap().selected, "DP-2");
    screen.send(Message::Shift(zestlogin::arrangement::Towards::Up));
    screen.dress();
    screen.save("arrange-rows");
    screen.click("Save");
    assert_eq!(screen.arranged.as_deref(), Some("DP-2\nDP-1 DP-3\n"));
}

#[test]
fn leaving_the_arrangement_saves_nothing() {
    let mut screen = Screen::ready([PASSWORD]);
    screen.send(three_monitors());
    for leave in [Named::Escape, Named::F4] {
        screen.press(Named::F4);
        screen.press(Named::ArrowLeft);
        screen.press(leave);
        assert!(screen.app.arranging.is_none());
    }
    screen.press(Named::F4);
    screen.click("Cancel");
    assert!(screen.app.arranging.is_none());
    assert_eq!(screen.arranged, None);
}

#[test]
fn unplugging_a_monitor_while_arranging_keeps_the_rest() {
    let mut screen = Screen::ready([PASSWORD]);
    screen.send(three_monitors());
    screen.press(Named::F4);
    screen.press(Named::ArrowLeft);
    let Message::Monitors(mut rows) = three_monitors() else {
        unreachable!()
    };
    rows[0].pop();
    screen.send(Message::Monitors(rows.clone()));
    let arranging = screen.app.arranging.clone().unwrap();
    assert_eq!(arranging.arrangement.text(), "DP-1 DP-2\n");
    assert_eq!(arranging.selected, "DP-1");
    rows[0].pop();
    screen.send(Message::Monitors(rows));
    assert!(screen.app.arranging.is_none());
}

fn layouts() -> Vec<Layout> {
    let wanted = Keyboard {
        layout: "us,de".into(),
        ..Keyboard::default()
    };
    keyboard::layouts(&wanted)
}

fn full(steps: impl Into<Vec<Step>>) -> Screen {
    let mut screen = Screen::ready(steps);
    screen.app.can = Abilities {
        changes_layout: true,
        speaks: true,
        ..Abilities::default()
    };
    screen.app.layouts = layouts();
    screen.app.battery = Some(Battery {
        level: 80,
        charges: false,
    });
    screen
}

#[test]
fn another_user_logs_in_with_a_typed_name() {
    let mut screen = Screen::ready([PASSWORD]);
    assert!(!screen.shows("Other user"));
    screen.press(Named::F3);
    assert!(screen.shows("Sam Example"));
    screen.press(Named::F8);
    assert_eq!(screen.app.stage, Stage::Naming);
    assert!(screen.shows("Other user"));
    screen.write("olga");
    assert!(!screen.app.can_reveal());
    screen.press(Named::Enter);
    screen.until(|app| matches!(app.stage, Stage::Asked { .. }));
    assert!(screen.shows("olga"));
    screen.write("orange");
    screen.press(Named::Enter);
    screen.until_quit();
    assert_eq!(screen.started().unwrap().user, "olga");
    assert_eq!(screen.remembered.unwrap().user.as_deref(), Some("olga"));
}

#[test]
fn a_typed_name_can_be_corrected_and_left() {
    let mut screen = Screen::ready([PASSWORD]);
    screen.press(Named::F8);
    screen.press(Named::Enter);
    screen.write("../olga");
    screen.press(Named::Enter);
    assert_eq!(screen.app.stage, Stage::Naming);
    screen.press(Named::Escape);
    assert!(screen.app.answer.is_empty());
    screen.write("olag");
    screen.press(Named::Enter);
    screen.until(|app| matches!(app.stage, Stage::Asked { .. }));
    screen.press(Named::Escape);
    assert_eq!(screen.app.stage, Stage::Naming);
    screen.app.can.leaves = true;
    screen.press(Named::Escape);
    assert!(screen.shows("Sam Example") && !screen.quit);
}

#[test]
fn typing_a_name_is_switched_on_and_off_and_moves_nothing() {
    let mut memory = Memory {
        user: Some("alex".into()),
        ..Memory::default()
    };
    memory.sessions.insert("alex".into(), "hyprland".into());
    let mut screen = full([PASSWORD]);
    let main = screen.app.main;
    let now = chrono::Local::now();
    screen.app = App::new(Config::default(), both(), sessions(), memory, now);
    screen.app.main = main;
    screen.app.layouts = layouts();
    screen.app.can.speaks = true;
    screen.send(Message::Resized(screen.main, Size::new(1600.0, 900.0)));
    screen.dress();
    screen.save("other-off");
    let before = screen.places();
    let still: Vec<_> = before
        .iter()
        .filter(|(name, area)| name != "Alex" && (name != "A" || area.height < 30.0))
        .cloned()
        .collect();
    assert!(still.len() + 2 == before.len(), "{before:?}");
    for back in [Named::F8, Named::F3, Named::Escape] {
        screen.press(Named::F8);
        assert!(screen.app.is_other() && screen.shows("Other user"));
        screen.assert_unmoved(&still, "the typed name");
        screen.save("other-on");
        screen.press(back);
        assert!(!screen.app.is_other() && screen.shows("Alex"));
        screen.assert_unmoved(&before, "the user who was chosen before");
    }
}

#[test]
fn a_name_that_was_typed_the_last_time_is_filled_in_unless_it_is_hidden() {
    let named = |users: Vec<User>, hidden: Vec<String>| {
        let memory = Memory {
            user: Some("olga".into()),
            ..Memory::default()
        };
        let config = Config {
            hidden_users: hidden,
            ..Config::default()
        };
        let now = chrono::Local::now();
        App::new(config, users, sessions(), memory, now)
    };
    let filled = |app: App| {
        assert_eq!(app.stage, Stage::Naming);
        app.answer
    };
    assert_eq!(filled(named(Vec::new(), Vec::new())), "olga");
    assert_eq!(filled(named(Vec::new(), vec!["olga".into()])), "");
    for (hidden, name) in [(Vec::new(), "olga"), (vec!["olga".into()], "")] {
        let mut app = named(sam(), hidden);
        assert_eq!(app.chosen().unwrap().name, "sam");
        assert!(app.answer.is_empty());
        app.handle(Message::ToggleOther);
        assert_eq!(filled(app), name);
    }
}

#[test]
fn names_are_not_typed_when_this_is_switched_off() {
    let mut screen = Screen::ready([PASSWORD]);
    screen.app.config.other_users = false;
    screen.press(Named::F8);
    assert!(screen.shows("Sam Example"));
}

#[test]
fn a_finger_and_a_password_are_awaited_at_the_same_time() {
    let mut stand_in = StandIn::with([PASSWORD]);
    stand_in.delay = Duration::from_millis(300);
    stand_in.touches = Some(vec![Step::Info("Swipe"), Step::Wait]);
    let mut screen = Screen::with(stand_in, sam(), sessions(), Memory::default());
    let before = screen.places();
    screen.until(|app| app.finger && matches!(app.stage, Stage::Asked { .. }));
    assert!(screen.shows("Or use the fingerprint reader"));
    screen.assert_unmoved(&before[..2], "the hint");
    screen.write("half");
    screen.until_quit();
    assert!(screen.app.answer.is_empty());
    assert_eq!(screen.started().unwrap().user, "sam");
}

#[test]
fn a_password_works_while_a_finger_is_awaited() {
    let mut stand_in = StandIn::with([PASSWORD]);
    stand_in.touches = Some(vec![Step::Info("Swipe"), Step::Refuse]);
    let mut screen = Screen::with(stand_in, sam(), sessions(), Memory::default());
    screen.until(|app| app.finger && matches!(app.stage, Stage::Asked { .. }));
    screen.write("orange");
    screen.press(Named::Enter);
    screen.until_quit();
    assert!(screen.started().is_some());
}

fn fingers_asked_for(refusal: Step) -> usize {
    let mut stand_in = StandIn::with([PASSWORD]);
    stand_in.touches = Some(vec![Step::Info("Swipe"), refusal]);
    let mut screen = Screen::with(stand_in, both(), sessions(), Memory::default());
    for _ in 0..8 {
        std::thread::sleep(Duration::from_millis(30));
        while let Ok(message) = screen.news.try_recv() {
            screen.send(message);
        }
        screen.send(Message::Tick(screen.app.now));
    }
    screen.press(Named::F3);
    std::thread::sleep(Duration::from_millis(30));
    screen.stand_in.touched.lock().unwrap().len()
}

#[test]
fn wrong_fingers_are_refused_three_times_and_a_reader_that_waits_goes_on() {
    assert_eq!(fingers_asked_for(Step::Fail("wrong")), 3);
    assert!(fingers_asked_for(Step::Refuse) > 4);
}

#[test]
fn a_hidden_screen_does_not_take_a_finger() {
    let mut stand_in = StandIn::with([PASSWORD]);
    stand_in.delay = Duration::from_millis(100);
    stand_in.touches = Some(vec![Step::Info("Swipe"), Step::Wait]);
    let mut screen = Screen::with(stand_in, sam(), sessions(), Memory::default());
    screen.until(|app| app.finger);
    screen.send(Message::Shown(false));
    std::thread::sleep(Duration::from_millis(250));
    while let Ok(message) = screen.news.try_recv() {
        screen.send(message);
    }
    screen.send(Message::Tick(screen.app.now));
    assert!(screen.started().is_none());
    assert_eq!(screen.stand_in.touched.lock().unwrap().len(), 1);
    screen.send(Message::Shown(true));
    screen.until_quit();
    assert_eq!(screen.started().unwrap().user, "sam");
}

#[test]
fn no_finger_is_awaited_without_a_reader_or_for_a_typed_name() {
    let mut screen = Screen::ready([PASSWORD]);
    std::thread::sleep(Duration::from_millis(100));
    while let Ok(message) = screen.news.try_recv() {
        screen.send(message);
    }
    assert!(!screen.app.finger && screen.app.note.is_none());
    let mut stand_in = StandIn::with([PASSWORD]);
    stand_in.touches = Some(Vec::new());
    let mut screen = Screen::with(stand_in, Vec::new(), sessions(), Memory::default());
    screen.write("olga");
    screen.press(Named::Enter);
    screen.until(|app| matches!(app.stage, Stage::Asked { .. }));
    std::thread::sleep(Duration::from_millis(100));
    assert!(screen.started().is_none());
}

#[test]
fn the_password_is_shown_only_while_it_is_wanted() {
    let mut screen = Screen::ready([PASSWORD]);
    let before = screen.places();
    screen.write("apple");
    screen.press(Named::F7);
    assert!(screen.app.revealed);
    screen.assert_unmoved(&before[..2], "the shown password");
    screen.press(Named::Enter);
    assert!(!screen.app.revealed);
    screen.until(|app| app.note.is_some() && matches!(app.stage, Stage::Asked { .. }));
    screen.press(Named::F7);
    screen.press(Named::F8);
    assert!(!screen.app.revealed);
}

#[test]
fn a_failed_session_is_told_in_its_place() {
    let mut screen = Screen::ready([PASSWORD]);
    let before = screen.places();
    let ended = Ended {
        report: Report {
            session: "Hyprland".into(),
            is_desktop: true,
            signal: Some(11),
            ..Report::default()
        },
        seconds: 1,
    };
    screen.app.tell_the_end(&ended);
    let texts = screen.texts();
    let note = texts
        .iter()
        .find(|(text, _)| text.starts_with("Hyprland ended after 1 s"))
        .unwrap();
    assert!(note.0.contains("journalctl -t zestlogin-session"));
    screen.assert_unmoved(&before, "the reason");
    screen.dress();
    screen.save("failed");
    screen.write("o");
    assert!(screen.app.note.is_none());
}

#[test]
fn the_layout_is_shown_and_changed() {
    let mut screen = full([PASSWORD]);
    assert!(screen.shows("US") || !keyboard::has_names());
    screen.press(Named::F5);
    assert_eq!(screen.layouts, [1]);
    let before = screen.places();
    screen.send(Message::Layout(1));
    assert_eq!(screen.app.keys().unwrap().rows[1][5][0], Some('z'));
    let moved = |(name, _): &(String, Rectangle)| name != "US";
    let before: Vec<_> = before.into_iter().filter(moved).collect();
    screen.assert_unmoved(&before, "the other layout");
    screen.app.can.changes_layout = false;
    screen.press(Named::F5);
    assert_eq!(screen.layouts, [1]);
}

#[test]
fn the_keyboard_on_the_screen_types() {
    for (design, width, height) in every_design_and_size() {
        let name = format!("{}-{width}", design.name());
        let mut screen = full([PASSWORD]);
        screen.wear(design);
        screen.resize(width, height);
        let before = screen.places();
        let field = before.iter().find(|(name, _)| name == "the field");
        let field = field.unwrap().1;
        let plan = screen.app.plan();
        let is_covered = |area: &Rectangle| {
            plan.board.intersects(&plan.clock.area) && area.intersects(&plan.clock.area)
        };
        let still: Vec<_> = before
            .iter()
            .filter(|(_, area)| !is_covered(area))
            .cloned()
            .collect();
        assert!(design == Design::Tiles || still.len() == before.len());
        screen.press(Named::F6);
        screen.assert_unmoved(&still, &format!("{name}: the keyboard"));
        assert!(
            !plan.board.intersects(&field),
            "{name}: the field is covered"
        );
        for letter in ["o", "r", "a", "n", "g", "e"] {
            screen.click(letter);
        }
        assert_eq!(screen.app.answer, "orange", "{name}");
        screen.send(Message::Board(Press::Shift));
        screen.click("Q");
        screen.send(Message::Board(Press::Erase));
        screen.dress();
        screen.save(&format!("board-{name}"));
        screen.send(Message::Board(Press::Hide));
        screen.assert_unmoved(&before, &format!("{name}: the hidden keyboard"));
        screen.press(Named::F6);
        screen.click("Log in");
        screen.until_quit();
        assert!(screen.started().is_some());
    }
}

#[test]
fn a_touch_opens_the_keyboard_once_and_only_if_it_is_wanted() {
    let touch = |place| {
        [
            touch::Event::FingerPressed {
                id: touch::Finger(1),
                position: place,
            },
            touch::Event::FingerLifted {
                id: touch::Finger(1),
                position: place,
            },
        ]
        .map(Event::Touch)
    };
    let mut screen = full([PASSWORD]);
    let place = Point::new(1400.0, 100.0);
    screen.events(&touch(place), Some(place));
    assert!(screen.app.board.is_some());
    screen.press(Named::F6);
    screen.events(&touch(place), Some(place));
    assert!(screen.app.board.is_none());
    let mut screen = full([PASSWORD]);
    screen.app.config.screen_keyboard = ScreenKeyboard::Never;
    screen.events(&touch(place), Some(place));
    screen.press(Named::F6);
    assert!(screen.app.board.is_none());
}

#[test]
fn hidden_power_buttons_do_nothing() {
    let mut screen = Screen::ready([PASSWORD]);
    screen.app.config.lock_power_buttons = vec![Power::Suspend];
    screen.app.locks = true;
    screen.press(Named::F12);
    screen.press(Named::F12);
    screen.press(Named::F11);
    screen.press(Named::F11);
    assert!(screen.powers.is_empty() && screen.app.confirming.is_none());
    screen.press(Named::F10);
    assert_eq!(screen.powers, [Power::Suspend]);
    screen.app.locks = false;
    screen.press(Named::F12);
    screen.press(Named::F12);
    assert_eq!(screen.powers, [Power::Suspend, Power::ShutDown]);
}

#[test]
fn the_lock_screen_asks_for_another_user_and_a_guest_goes_back() {
    let mut screen = Screen::ready([PASSWORD]);
    screen.app.locks = true;
    screen.app.can.switches = true;
    screen.press(Named::F3);
    assert_eq!(screen.switched, 1);
    assert!(screen.shows("Sam Example"));

    let mut screen = Screen::ready([PASSWORD]);
    screen.press(Named::Escape);
    assert!(!screen.quit);
    screen.app.can.leaves = true;
    screen.write("half");
    screen.press(Named::Escape);
    assert!(!screen.quit && screen.app.answer.is_empty());
    screen.press(Named::Escape);
    assert!(screen.quit && screen.started().is_none());
}

#[test]
fn the_screen_is_read_aloud_without_the_password() {
    let mut screen = full([PASSWORD]);
    screen.press(Named::F1);
    assert!(screen.said[0].contains("Sam Example") && screen.said[0].contains("Password"));
    screen.write("apple");
    screen.press(Named::F7);
    screen.press(Named::Enter);
    screen.until(|app| app.note.is_some());
    screen.press(Named::F2);
    assert!(screen.said.contains(&"Wrong password".to_owned()));
    assert!(screen.said.contains(&"Session: Sway".to_owned()));
    let is_secret = |text: &String| text.contains("apple") || text.chars().count() == 1;
    assert!(!screen.said.iter().any(is_secret), "{:?}", screen.said);
    screen.press(Named::F1);
    let count = screen.said.len();
    screen.press(Named::F2);
    assert_eq!(screen.said.len(), count);
}

#[test]
fn every_language_fits_every_design() {
    for (language, _) in LANGUAGES {
        let words = Words::of(language, language);
        let now = chrono::Local::now();
        let app = App::with(
            words.clone(),
            Config::default(),
            both(),
            sessions(),
            Memory::default(),
            now,
        );
        let mut screen = full([PASSWORD]);
        let main = screen.app.main;
        screen.app = app;
        screen.app.main = main;
        screen.app.layouts = layouts();
        screen.app.can.speaks = true;
        screen.app.caps_lock = true;
        screen.app.finger = true;
        for (design, width, height) in every_design_and_size() {
            let name = format!("{language}-{}-{width}", design.name());
            screen.wear(design);
            screen.resize(width, height);
            if std::env::var_os("ZESTLOGIN_PICTURES").is_some() {
                screen.dress();
            }
            let panes = screen.app.plan().panes;
            let whole = Rectangle::with_size(screen.size);
            for (text, place) in screen.places() {
                let holder = panes.iter().map(|pane| pane.area);
                let holder = holder
                    .into_iter()
                    .find(|area| area.contains(place.center()))
                    .unwrap_or(whole);
                assert!(
                    place.x >= holder.x - 0.5
                        && place.x + place.width <= holder.x + holder.width + 0.5,
                    "{name}: {text} is at {place:?}, not in {holder:?}"
                );
            }
            if width > 1900.0 {
                screen.save(&format!("language-{name}"));
            }
        }
    }
}

#[test]
fn a_sleeping_screen_does_not_move() {
    let mut screen = Screen::ready([PASSWORD]);
    screen.send(Message::Asleep(true));
    assert!(!screen.app.is_drifting() && screen.app.reels().is_empty());
}
