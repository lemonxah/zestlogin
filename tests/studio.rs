use iced::advanced::widget::operation;
use iced::keyboard::{Key, Modifiers, key::Named};
use iced::mouse::{self, Button};
use iced::{Event, Point, Rectangle, Size, Theme, window};
use iced_test::core::renderer::Headless;
use iced_test::core::{Font, Pixels, clipboard, renderer as drawing};
use iced_test::runtime::user_interface::{Cache, UserInterface};
use iced_test::selector::{Candidate, Selector};
use std::path::Path;
use std::time::Instant;
use zestlogin::config::Config;
use zestlogin::design::Design;
use zestlogin::draft::{Change, Part};
use zestlogin::look::{self, Background, Backgrounds, Look, Shape};
use zestlogin::own::Own;
use zestlogin::palette::Palette;
use zestlogin::studio::{self, Message, Studio, pressed};
use zestlogin::users::User;

struct Desk {
    studio: Studio,
    folder: tempfile::TempDir,
    size: Size,
    cache: Option<Cache>,
    renderer: iced::Renderer,
}

impl Desk {
    fn new(design: Design) -> Self {
        let folder = tempfile::tempdir().unwrap();
        let config = Config {
            layout: design.name().into(),
            ..Config::default()
        };
        let user = User {
            name: "nora".into(),
            title: "Nora Lind".into(),
            id: 1000,
            ..User::default()
        };
        let renderer = iced::futures::executor::block_on(<iced::Renderer as Headless>::new(
            Font::with_name("Fira Sans"),
            Pixels(16.0),
            Some("tiny-skia"),
        ))
        .expect("a software renderer");
        let studio = Studio::new(config, user, folder.path().join("nora"));
        let mut desk = Self {
            studio,
            folder,
            size: Size::new(1500.0, 860.0),
            cache: Some(Cache::new()),
            renderer,
        };
        desk.send(Message::Resized(desk.size));
        desk
    }

    fn send(&mut self, message: Message) {
        drop(self.studio.update(message));
    }

    fn interface<T>(
        &mut self,
        work: impl FnOnce(
            &mut UserInterface<'_, Message, Theme, iced::Renderer>,
            &mut iced::Renderer,
        ) -> T,
    ) -> T {
        let cache = self.cache.take().unwrap_or_default();
        let view = self.studio.view();
        let mut interface = UserInterface::build(view, self.size, cache, &mut self.renderer);
        let result = work(&mut interface, &mut self.renderer);
        self.cache = Some(interface.into_cache());
        result
    }

    fn event(&mut self, event: mouse::Event, at: Point) {
        let mut messages = Vec::new();
        let event = Event::Mouse(event);
        let status = self.interface(|interface, renderer| {
            let (_, statuses) = interface.update(
                std::slice::from_ref(&event),
                mouse::Cursor::Available(at),
                renderer,
                &mut clipboard::Null,
                &mut messages,
            );
            statuses[0]
        });
        messages.extend(studio::heard(event, status, window::Id::unique()));
        for message in messages {
            self.send(message);
        }
    }

    fn drag(&mut self, from: Point, to: Point) {
        self.event(mouse::Event::CursorMoved { position: from }, from);
        self.event(mouse::Event::ButtonPressed(Button::Left), from);
        self.event(mouse::Event::CursorMoved { position: to }, to);
        self.event(mouse::Event::ButtonReleased(Button::Left), to);
    }

    fn places(&mut self) -> Vec<(String, Rectangle)> {
        let mut operation = Selector::find_all(|candidate: Candidate<'_>| match candidate {
            Candidate::Text {
                content, bounds, ..
            } => Some((content.to_owned(), bounds)),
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

    fn click(&mut self, words: &str) {
        let places = self.places();
        let place = places.iter().find(|(content, _)| content == words);
        let at = place
            .unwrap_or_else(|| panic!("{words} is not shown: {places:?}"))
            .1
            .center();
        self.drag(at, at);
    }

    fn save(&mut self, name: &str) {
        let Some(folder) = std::env::var_os("ZESTLOGIN_PICTURES") else {
            return;
        };
        let (size, theme) = (self.size, self.studio.theme());
        let pixels = self.interface(|interface, renderer| {
            let style = drawing::Style {
                text_color: iced::Color::WHITE,
            };
            let redraw = Event::Window(window::Event::RedrawRequested(Instant::now()));
            let cursor = mouse::Cursor::Unavailable;
            let _ = interface.update(
                &[redraw],
                cursor,
                renderer,
                &mut clipboard::Null,
                &mut Vec::new(),
            );
            interface.draw(renderer, &theme, &style, cursor);
            let pixels = Size::new(size.width as u32, size.height as u32);
            renderer.screenshot(pixels, 1.0, iced::Color::BLACK)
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
        let look = Look {
            palette,
            backgrounds: Backgrounds {
                every: Some(Background::new(picture.into(), None)),
                ..Backgrounds::default()
            },
            ..Look::default()
        };
        self.send(Message::Loaded(Box::new(look)));
    }

    fn area(&self, part: Part) -> Rectangle {
        self.studio.draft.area(part, zestlogin::own::ROOM).unwrap()
    }
}

#[test]
fn a_part_is_dragged_and_nothing_else_moves() {
    let mut desk = Desk::new(Design::Corners);
    let own = desk.studio.draft.own.clone();
    assert_eq!(own, Own::from_design(Design::Corners));
    let before = desk.places();
    let (_, clock) = before
        .iter()
        .find(|(words, area)| words.contains(':') && area.height > 30.0)
        .cloned()
        .unwrap();
    let old = desk.area(Part::Clock);
    let from = clock.center();
    desk.drag(from, from + iced::Vector::new(150.0, 90.0));
    assert_eq!(desk.studio.draft.chosen, Some(Part::Clock));
    let new = desk.area(Part::Clock);
    assert!(new.x > old.x + 100.0 && new.y > old.y + 60.0, "{new:?}");
    let after = desk.places();
    let on_the_screen = Rectangle::new(Point::new(236.0, 58.0), Size::new(948.0, 764.0));
    let around = before
        .iter()
        .filter(|(_, area)| !on_the_screen.contains(area.center()) && area.x < 1184.0);
    for place in around {
        assert!(after.contains(place), "{place:?} has moved");
    }
    desk.click("Undo");
    assert_eq!(desk.studio.draft.own, own);
    let shown = desk.places();
    assert!(shown.iter().any(|(_, area)| *area == clock));
}

#[test]
fn the_list_of_layouts_closes_without_a_change() {
    let mut desk = Desk::new(Design::Classic);
    let before = desk.places();
    let is_shown = |desk: &mut Desk| desk.places().iter().any(|(words, _)| words == "Tiles");
    desk.click("Start from a layout");
    assert!(is_shown(&mut desk));
    let open = desk.places();
    for place in &before {
        assert!(open.contains(place), "{place:?} has moved");
    }
    let clock = before
        .iter()
        .find(|(words, _)| words.contains(':'))
        .unwrap()
        .1
        .center();
    desk.drag(clock, clock);
    assert_eq!(desk.places(), before);
    assert_eq!(desk.studio.draft.chosen, None);
    desk.click("Start from a layout");
    desk.send(Message::Choose(None));
    assert_eq!(desk.places(), before);
    assert!(!desk.studio.draft.is_changed());
}

#[test]
fn a_layout_is_made_and_saved() {
    let mut desk = Desk::new(Design::Classic);
    let folder = desk.folder.path().join("nora");
    desk.click("Start from a layout");
    desk.click("Big clock");
    let clock = desk.studio.draft.own.clock.as_ref();
    assert!(clock.is_some_and(|clock| clock.two_lines));
    desk.send(Message::Name("Mine".into()));
    desk.click("Power buttons");
    assert_eq!(desk.studio.draft.chosen, Some(Part::Power));
    desk.click("Remove");
    assert!(desk.studio.draft.own.power.is_none());
    desk.send(Message::AddText);
    desk.send(Message::Change(Change::Words("Workshop".into())));
    let places = desk.places();
    assert!(
        places
            .iter()
            .filter(|(words, _)| words == "Workshop")
            .count()
            >= 2
    );
    assert!(look::shape(&folder).is_none());
    desk.click("Save and use");
    let Some(Shape::Own(own)) = look::shape(&folder) else {
        panic!("nothing is saved");
    };
    assert_eq!((own.name.as_str(), own.texts.len()), ("Mine", 1));
    assert!(!desk.studio.draft.is_changed());
    let words = "Saved. The login and lock screens use this layout.";
    assert!(desk.places().iter().any(|(shown, _)| shown == words));
}

#[test]
fn closing_asks_first_when_something_is_not_saved() {
    let mut desk = Desk::new(Design::Dock);
    let words = "The layout is not saved.";
    desk.send(Message::AddPanel);
    desk.click("Close");
    assert!(desk.places().iter().any(|(shown, _)| shown == words));
    desk.click("Back to the layout");
    assert!(!desk.places().iter().any(|(shown, _)| shown == words));
}

#[test]
fn numbers_and_keys_move_a_part() {
    let mut desk = Desk::new(Design::Centre);
    desk.send(Message::Choose(Some(Part::Clock)));
    let field = zestlogin::studio::Field::X;
    desk.send(Message::Number(field, "12".into()));
    desk.send(Message::Number(field, "120".into()));
    assert_eq!(desk.area(Part::Clock).x, 120.0);
    desk.send(Message::Number(field, String::new()));
    desk.event(
        mouse::Event::ButtonReleased(Button::Left),
        Point::new(5.0, 5.0),
    );
    desk.send(Message::Pointer(Point::new(4.0, 4.0)));
    assert_eq!(desk.area(Part::Clock).x, 120.0);
    let key = |key| pressed(&Key::Named(key), Modifiers::default()).unwrap();
    desk.send(key(Named::ArrowRight));
    assert_eq!(desk.area(Part::Clock).x, 121.0);
    desk.send(key(Named::Delete));
    assert!(desk.studio.draft.own.clock.is_none());
    let undo = pressed(&Key::Character("z".into()), Modifiers::CTRL).unwrap();
    desk.send(undo);
    assert_eq!(desk.area(Part::Clock).x, 121.0);
}

#[test]
fn every_setting_is_inside_the_window() {
    for design in [Design::Tiles, Design::SidePanel] {
        let mut desk = Desk::new(design);
        for size in [Size::new(1240.0, 640.0), Size::new(1500.0, 860.0)] {
            desk.size = size;
            desk.send(Message::Resized(size));
            desk.send(Message::AddText);
            for part in desk.studio.draft.parts() {
                desk.send(Message::Choose(Some(part)));
                for (words, area) in desk.places() {
                    let is_inside = area.x >= 0.0 && area.x + area.width <= size.width + 0.5;
                    assert!(is_inside, "{part:?}: {words} is at {area:?}");
                }
            }
        }
    }
}

#[test]
fn the_editor_is_drawn() {
    if std::env::var_os("ZESTLOGIN_PICTURES").is_none() {
        return;
    }
    let mut desk = Desk::new(Design::Corners);
    desk.dress();
    desk.save("studio-start");
    desk.send(Message::Choose(Some(Part::Clock)));
    desk.save("studio-clock");
    desk.send(Message::Choose(Some(Part::Panel(1))));
    desk.send(Message::ShowBoard);
    desk.save("studio-panel");
    desk.send(Message::Screen(2));
    desk.send(Message::Locks(true));
    desk.save("studio-wide");
    desk.send(Message::Screen(5));
    desk.save("studio-upright");
    desk.send(Message::Upright(true));
    desk.send(Message::AddText);
    desk.save("studio-text");
    desk.size = Size::new(1240.0, 640.0);
    desk.send(Message::Resized(desk.size));
    desk.send(Message::Screen(0));
    desk.send(Message::Close);
    desk.save("studio-small");
}
