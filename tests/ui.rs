use iced::advanced::widget::operation;
use iced::keyboard::key::Named;
use iced::mouse::{self, Button};
use iced::{Event, Point, Rectangle, Size, event, window};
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
use zestlogin::app::{App, Effect, Message, Stage};
use zestlogin::config::Config;
use zestlogin::conversation::{self, Order};
use zestlogin::look::{Background, Backgrounds, Look};
use zestlogin::memory::Memory;
use zestlogin::palette::Palette;
use zestlogin::power::Power;
use zestlogin::protocol::News;
use zestlogin::screens::Monitor;
use zestlogin::sessions::{Kind, Session};
use zestlogin::stand_in::{StandIn, Step};
use zestlogin::users::User;
use zestlogin::{shell, view};

const PASSWORD: Step = Step::Secret("Password: ", "orange");
const PATIENCE: Duration = Duration::from_secs(5);

struct Screen {
    app: App,
    stand_in: StandIn,
    orders: Sender<Order>,
    news: Receiver<(u64, News)>,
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
        let connected = stand_in.clone();
        let orders = conversation::spawn(
            Box::new(move || connected.connect()),
            Arc::new(move |turn, news| {
                let _ = sender.send((turn, news));
            }),
        );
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
            Some("tiny-skia"),
        ))
        .expect("a software renderer");
        let size = Size::new(1600.0, 900.0);
        let mut screen = Self {
            app,
            stand_in,
            orders,
            news,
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
            let (turn, news) = self
                .news
                .recv_timeout(left)
                .unwrap_or_else(|_| panic!("still {:?}, {:?}", self.app.stage, self.app.note));
            self.send(Message::News(turn, news));
        }
    }

    fn until_quit(&mut self) {
        let end = Instant::now() + PATIENCE;
        while !self.quit {
            let left = end.saturating_duration_since(Instant::now());
            let (turn, news) = self.news.recv_timeout(left).expect("the session to start");
            self.send(Message::News(turn, news));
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
        for place in before {
            assert!(
                now.contains(place),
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
        let Some(folder) = std::env::var_os("ZESTLOGIN_PICTURES") else {
            return;
        };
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
        image::RgbaImage::from_raw(size.width as u32, size.height as u32, pixels)
            .unwrap()
            .save(Path::new(&folder).join(format!("{name}.png")))
            .unwrap();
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
        Box::new(move || {
            if away.load(Ordering::SeqCst) {
                Err(std::io::Error::from(std::io::ErrorKind::NotFound))
            } else {
                stand_in.connect()
            }
        }),
        Arc::new(move |turn, news| {
            let _ = sender.send((turn, news));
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

#[test]
fn nothing_moves_when_lists_and_notes_appear() {
    for (width, height) in [(1920.0, 1080.0), (1024.0, 600.0), (1080.0, 1920.0)] {
        let mut screen = Screen::with(
            StandIn::with([PASSWORD]),
            both(),
            sessions(),
            Memory::default(),
        );
        screen.size = Size::new(width, height);
        screen.send(Message::Resized(screen.main, screen.size));
        screen.until(|app| matches!(app.stage, Stage::Asked { .. }));
        let before = screen.places();
        assert!(before.iter().any(|(name, _)| name == "the field"));

        screen.click("Hyprland");
        assert!(screen.app.choosing_session && screen.shows("Sway"));
        screen.assert_unmoved(&before, "the open list");
        screen.press(Named::Escape);
        assert!(!screen.app.choosing_session && !screen.shows("Sway"));

        screen.press(Named::F12);
        assert!(screen.shows("Press Shut down again to confirm"));
        screen.assert_unmoved(&before, "the confirmation");
        screen.press(Named::Escape);

        screen.app.caps_lock = true;
        screen.assert_unmoved(&before, "Caps Lock");
        screen.write("apple");
        screen.press(Named::Enter);
        screen.until(|app| app.note.is_some() && matches!(app.stage, Stage::Asked { .. }));
        assert!(screen.shows("Wrong password") && screen.shows("Caps Lock is on"));
        screen.app.shaken = None;
        screen.assert_unmoved(&before, "the notes");
    }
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
    assert!(screen.app.frost.is_some());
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
        (asked, screen.places())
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
    for (users, sessions) in [(sam(), Vec::new()), (Vec::new(), sessions())] {
        let mut screen = Screen::with(
            StandIn::with([PASSWORD]),
            users,
            sessions,
            Memory::default(),
        );
        let texts = screen.texts();
        assert!(
            texts.iter().any(|(text, _)| text.contains("Ctrl+Alt+F2")),
            "{texts:?}"
        );
        screen.press(Named::Enter);
        screen.press(Named::F2);
        screen.press(Named::F3);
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
    for (name, width, height) in [
        ("wide", 2560.0, 1440.0),
        ("usual", 1920.0, 1080.0),
        ("small", 1024.0, 600.0),
        ("upright", 1080.0, 1920.0),
        ("tiny", 200.0, 100.0),
    ] {
        let mut screen = Screen::with(
            StandIn::with([PASSWORD]),
            both(),
            sessions(),
            Memory::default(),
        );
        screen.size = Size::new(width, height);
        screen.send(Message::Resized(screen.main, screen.size));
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
