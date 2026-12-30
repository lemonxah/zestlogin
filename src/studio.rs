use crate::app::{Abilities, App, Message as Shown, Note, Stage};
use crate::battery::Battery;
use crate::board::Board;
use crate::config::Config;
use crate::design::{Design, Tone};
use crate::draft::{Change, Draft, Grip, Part};
use crate::keyboard as layouts;
use crate::look::{self, Changes, Look, Shape, Sources};
use crate::memory::Memory;
use crate::own::{Align, Hold, Own, Text, Weight};
use crate::palette::Palette;
use crate::parts;
use crate::ruler;
use crate::sessions::{Kind, Session};
use crate::shell;
use crate::style;
use crate::symbols;
use crate::users::{self, User};
use crate::view::{Window, face};
use crate::words::Words;
use chrono::Local;
use iced::keyboard::{self, Key, Modifiers, key::Named};
use iced::mouse::{self, Interaction};
use iced::widget::text::Wrapping;
use iced::widget::{
    Column, Space, Stack, button, checkbox, column, container, mouse_area, opaque, pin, row,
    scrollable, slider, stack, svg, text, text_input,
};
use iced::{
    Border, Center, Color, Element, Event, Fill, Font, Point, Rectangle, Right, Size, Subscription,
    Task, Theme, Vector, event, font, window,
};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

const START: &str = "Start from a layout";
const LEFT: f32 = 236.0;
const RIGHT: f32 = 316.0;
const TOP: f32 = 58.0;
const FOOT: f32 = 38.0;
const GAP: f32 = 22.0;
const REACH: f32 = 9.0;
const LINE: f32 = 34.0;
const SCREENS: [(&str, f32, f32); 6] = [
    ("16:9", 1920.0, 1080.0),
    ("16:10", 1920.0, 1200.0),
    ("21:9", 3440.0, 1440.0),
    ("32:9", 5120.0, 1440.0),
    ("4:3", 1024.0, 768.0),
    ("9:16", 1080.0, 1920.0),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Field {
    X,
    Y,
    Width,
    Height,
}

impl Field {
    const ALL: [Self; 4] = [Self::X, Self::Y, Self::Width, Self::Height];

    fn label(self) -> &'static str {
        match self {
            Self::X => "Left",
            Self::Y => "Top",
            Self::Width => "Width",
            Self::Height => "Height",
        }
    }

    fn of(self, area: Rectangle) -> f32 {
        match self {
            Self::X => area.x,
            Self::Y => area.y,
            Self::Width => area.width,
            Self::Height => area.height,
        }
    }

    fn change(self, number: f32) -> Change {
        match self {
            Self::X => Change::X(number),
            Self::Y => Change::Y(number),
            Self::Width => Change::Width(number),
            Self::Height => Change::Height(number),
        }
    }
}

#[derive(Clone)]
pub enum Message {
    Nothing,
    Tick,
    Loaded(Box<Look>),
    Resized(Size),
    Modifiers(Modifiers),
    Pointer(Point),
    Press,
    Release,
    Choose(Option<Part>),
    Show(Part, bool),
    AddPanel,
    AddText,
    Remove,
    Raise(bool),
    ShowStarts(bool),
    StartFrom(Design),
    Name(String),
    Upright(bool),
    Number(Field, String),
    Change(Change),
    Nudge(Vector),
    Undo,
    Redo,
    Locks(bool),
    Screen(usize),
    ShowBoard,
    Save,
    Close,
    Stay,
    Leave,
}

pub struct Studio {
    app: App,
    config: Config,
    user: User,
    look: Look,
    sources: Sources,
    folder: PathBuf,
    pub draft: Draft,
    id: window::Id,
    size: Size,
    pointer: Point,
    modifiers: Modifiers,
    screen: usize,
    locks: bool,
    has_board: bool,
    typing: Option<(Field, String)>,
    news: Option<(bool, String)>,
    is_leaving: bool,
    is_starting: bool,
}

pub fn run(config: Config, folder: PathBuf) -> Result<(), String> {
    let user = users::own()?;
    let start = move || {
        let studio = Studio::new(config.clone(), user.clone(), folder.clone());
        let (user, sources) = (studio.user.clone(), studio.sources.clone());
        let load = tokio::task::spawn_blocking(move || Look::load(&user, &sources));
        let load = Task::perform(load, |look| {
            Message::Loaded(Box::new(look.unwrap_or_default()))
        });
        (studio, load)
    };
    iced::application(start, Studio::update, Studio::view)
        .title("Login and lock screen layout")
        .theme(Studio::theme)
        .subscription(Studio::subscription)
        .antialiasing(true)
        .exit_on_close_request(false)
        .window(window::Settings {
            size: Size::new(1500.0, 860.0),
            min_size: Some(Size::new(1240.0, 640.0)),
            platform_specific: window::settings::PlatformSpecific {
                application_id: "zestlogin-design".into(),
                ..window::settings::PlatformSpecific::default()
            },
            ..window::Settings::default()
        })
        .run()
        .map_err(|error| error.to_string())
}

impl Studio {
    pub fn new(config: Config, user: User, folder: PathBuf) -> Self {
        let sources = Sources::of(&config);
        let look = Look::first(&user, &sources);
        let own = look::kept(&folder).map(|own| (*own).clone());
        let used = match &look.shape {
            Shape::Known(design) => *design,
            Shape::Own(_) => Design::default(),
        };
        let mut studio = Self {
            app: App::new(
                config.clone(),
                Vec::new(),
                Vec::new(),
                Memory::default(),
                Local::now(),
            ),
            config,
            user,
            look,
            sources,
            folder,
            draft: Draft::first(own, used),
            id: window::Id::unique(),
            size: Size::new(1500.0, 860.0),
            pointer: Point::ORIGIN,
            modifiers: Modifiers::default(),
            screen: 0,
            locks: false,
            has_board: false,
            typing: None,
            news: None,
            is_leaving: false,
            is_starting: false,
        };
        studio.set_up();
        studio
    }

    fn set_up(&mut self) {
        let mut users = vec![self.user.clone()];
        if !self.locks {
            users.extend(["Sam", "Kim", "Alex"].map(|name| User {
                name: format!("{name} of the example"),
                title: name.into(),
                ..User::default()
            }));
        }
        let mut sessions = shell::sessions_here(&self.config);
        if sessions.is_empty() {
            sessions.push(Session {
                id: "example".into(),
                name: "Session".into(),
                kind: Kind::Wayland,
                command: Vec::new(),
                desktops: Vec::new(),
            });
        }
        let memory = Memory {
            user: Some(self.user.name.clone()),
            ..Memory::default()
        };
        let words = Words::chosen(&self.config.language);
        let mut app = App::with(
            words,
            self.config.clone(),
            users,
            sessions,
            memory,
            Local::now(),
        );
        app.main = Some(self.id);
        app.locks = self.locks;
        app.can = Abilities {
            changes_layout: true,
            speaks: true,
            switches: self.locks,
            leaves: false,
        };
        app.layouts = layouts::layouts(&self.config.keyboard.clone().or_of_the_system());
        app.battery = Some(Battery {
            level: 80,
            charges: false,
        });
        app.stage = Stage::Asked {
            secret: true,
            prompt: String::new(),
        };
        app.note = Some(Note {
            error: true,
            text: app.words.say("Wrong password"),
        });
        app.caps_lock = true;
        app.board = self.has_board.then(Board::default);
        app.plain.palette = self.look.palette;
        app.plain.panels = self.look.panels;
        let mut look = self.look.clone();
        look.effects = zestwall_engine::Settings::default();
        let backgrounds = &mut look.backgrounds;
        if backgrounds.every.is_none() {
            backgrounds.every = backgrounds.monitors.values().next().cloned();
        }
        backgrounds.monitors.clear();
        self.app = app;
        self.fit();
        self.app
            .handle(Shown::Loaded(self.user.name.clone(), Box::new(look)));
        self.app.instant = Instant::now() + Duration::from_secs(60);
        self.wear();
    }

    fn wear(&mut self) {
        let shape = Shape::Own(Arc::new(self.draft.own.clone()));
        self.app.wear(&shape);
        self.app.take_effects();
    }

    fn fit(&mut self) {
        self.app.stands_for = Some(self.stands_for());
        let size = self.canvas().size();
        self.app.handle(Shown::Resized(self.id, size));
    }

    fn stands_for(&self) -> Size {
        let (_, width, height) = SCREENS[self.screen];
        Size::new(width, height)
    }

    fn canvas(&self) -> Rectangle {
        let room = Size::new(
            (self.size.width - LEFT - RIGHT - 2.0 * GAP).max(100.0),
            (self.size.height - TOP - FOOT - 2.0 * GAP).max(60.0),
        );
        let screen = self.stands_for();
        let part = (room.width / screen.width).min(room.height / screen.height);
        let size = Size::new(
            (screen.width * part).round(),
            (screen.height * part).round(),
        );
        let corner = Point::new(
            (LEFT + GAP + (room.width - size.width) / 2.0).round(),
            (TOP + GAP + (room.height - size.height) / 2.0).round(),
        );
        Rectangle::new(corner, size)
    }

    fn frame(&self) -> Option<(Size, f32)> {
        let screen = self.stands_for();
        let (room, unit) = self.draft.own.frame(screen)?;
        Some((room, unit * self.canvas().width / screen.width))
    }

    fn room(&self) -> Size {
        self.frame().map_or(crate::own::ROOM, |(room, _)| room)
    }

    pub fn theme(&self) -> Theme {
        let palette = self.look.palette;
        let colours = iced::theme::Palette {
            background: palette.background,
            text: palette.text,
            primary: palette.accent,
            success: palette.accent,
            warning: palette.warning,
            danger: palette.danger,
        };
        Theme::custom("zestlogin", colours)
    }

    fn subscription(&self) -> Subscription<Message> {
        Subscription::batch([
            event::listen_with(heard),
            iced::time::every(Duration::from_secs(1)).map(|_| Message::Tick),
        ])
    }

    pub fn update(&mut self, message: Message) -> Task<Message> {
        let room = self.room();
        let is_edit = !matches!(
            message,
            Message::Nothing
                | Message::Tick
                | Message::Pointer(_)
                | Message::Modifiers(_)
                | Message::Release
        );
        if is_edit && !matches!(message, Message::Number(..)) {
            self.typing = None;
        }
        if is_edit && !matches!(message, Message::Save) {
            self.news = None;
        }
        let was_starting = self.is_starting;
        self.is_starting &= !is_edit;
        match message {
            Message::Nothing => {}
            Message::Choose(None) if was_starting => {}
            Message::ShowStarts(is_shown) => self.is_starting = is_shown,
            Message::Tick => {
                self.app.handle(Shown::Tick(Local::now()));
                self.app.take_effects();
            }
            Message::Loaded(look) => {
                self.look = *look;
                self.set_up();
            }
            Message::Resized(size) => {
                self.size = size;
                self.fit();
            }
            Message::Modifiers(modifiers) => self.modifiers = modifiers,
            Message::Pointer(point) => {
                let Some((room, scale)) = self.frame() else {
                    return Task::none();
                };
                self.pointer = Point::new(point.x / scale, point.y / scale);
                if self.draft.is_dragging() {
                    let is_free = self.modifiers.alt();
                    self.draft.drag(self.pointer, room, scale, is_free);
                    self.wear();
                }
            }
            Message::Press => {
                if let Some((room, scale)) = self.frame() {
                    let alone = self.modifiers.shift();
                    self.draft.press(self.pointer, room, REACH / scale, alone);
                }
            }
            Message::Release => self.draft.release(),
            Message::Choose(part) => self.draft.chosen = part,
            Message::Show(part, is_shown) => self.draft.show(part, is_shown),
            Message::AddPanel => self.draft.add_panel(),
            Message::AddText => self.draft.add_text(),
            Message::Remove => self.draft.remove(),
            Message::Raise(is_up) => self.draft.raise(is_up),
            Message::StartFrom(design) => self.draft.start_from(Own::from_design(design)),
            Message::Name(name) => self.draft.rename(name),
            Message::Upright(upright) => self.draft.set_upright(upright),
            Message::Number(field, words) => {
                if let Ok(number) = words.trim().parse::<f32>()
                    && number.is_finite()
                    && number.abs() <= 6000.0
                {
                    self.draft.change(field.change(number), room);
                }
                self.typing = Some((field, words));
            }
            Message::Change(change) => self.draft.change(change, room),
            Message::Nudge(by) => {
                let far = if self.modifiers.shift() { 10.0 } else { 1.0 };
                self.draft.nudge(by * far, room);
            }
            Message::Undo => self.draft.undo(),
            Message::Redo => self.draft.redo(),
            Message::Locks(locks) => {
                self.locks = locks;
                self.set_up();
            }
            Message::Screen(at) => {
                self.screen = at.min(SCREENS.len() - 1);
                self.fit();
            }
            Message::ShowBoard => {
                self.has_board = !self.has_board;
                self.app.board = self.has_board.then(Board::default);
            }
            Message::Save => {
                self.news = Some(match self.save() {
                    Ok(()) => (
                        false,
                        "Saved. The login and lock screens use this layout.".into(),
                    ),
                    Err(error) => (true, error),
                });
            }
            Message::Close if self.draft.is_changed() => self.is_leaving = true,
            Message::Stay => self.is_leaving = false,
            Message::Close | Message::Leave => return iced::exit(),
        }
        if is_edit && !self.draft.is_dragging() {
            self.wear();
        }
        Task::none()
    }

    fn save(&mut self) -> Result<(), String> {
        let own = self.draft.finished()?;
        let changes = Changes {
            shape: Some(Some(Shape::Own(own.into()))),
            ..Changes::default()
        };
        look::change(&changes, &self.folder)?;
        self.draft.keep();
        Ok(())
    }

    fn palette(&self) -> Palette {
        self.look.palette
    }

    fn font(&self, weight: font::Weight) -> Font {
        face(&self.app, weight)
    }

    fn words<'a>(&self, words: impl ToString, size: f32, ink: Color) -> Element<'a, Message> {
        text(words.to_string())
            .size(size)
            .font(self.font(font::Weight::Normal))
            .color(ink)
            .into()
    }

    fn title<'a>(&self, words: &str) -> Element<'a, Message> {
        text(words.to_owned())
            .size(13)
            .font(self.font(font::Weight::Medium))
            .color(self.palette().muted)
            .into()
    }

    fn button<'a>(
        &self,
        words: &str,
        message: Option<Message>,
        look: fn(&Palette, button::Status, f32) -> button::Style,
    ) -> button::Button<'a, Message> {
        let palette = self.palette();
        let ink = if message.is_some() { 1.0 } else { 0.4 };
        let words = text(words.to_owned())
            .size(13.5)
            .font(self.font(font::Weight::Medium))
            .wrapping(Wrapping::None);
        button(container(words).center_y(Fill))
            .height(LINE)
            .padding([0, 14])
            .on_press_maybe(message)
            .style(move |_, status| {
                let style = look(&palette, status, 9.0);
                button::Style {
                    text_color: style::fade(style.text_color, ink),
                    ..style
                }
            })
    }

    fn segments<'a, T: Copy + PartialEq + 'a>(
        &self,
        options: impl IntoIterator<Item = (T, &'static str)>,
        current: Option<T>,
        choose: impl Fn(T) -> Message + 'a,
    ) -> Element<'a, Message> {
        let palette = self.palette();
        let options = options.into_iter().map(|(option, label)| {
            let is_chosen = current == Some(option);
            let label = text(label)
                .size(13)
                .font(self.font(font::Weight::Medium))
                .wrapping(Wrapping::None);
            button(container(label).center(Fill))
                .width(Fill)
                .height(LINE - 6.0)
                .padding(0)
                .on_press(choose(option))
                .style(move |_, status| style::lit(&palette, status, 7.0, is_chosen))
                .into()
        });
        container(iced::widget::Row::with_children(options).spacing(2))
            .padding(3)
            .style(move |_| container::Style {
                background: Some(style::fade(palette.text, 0.07).into()),
                border: iced::border::rounded(9),
                ..container::Style::default()
            })
            .into()
    }

    pub fn view(&self) -> Element<'_, Message> {
        let middle = row![self.parts(), Space::new().width(Fill), self.inspector()].height(Fill);
        let base = column![self.bar(), middle, self.foot()];
        let palette = self.palette();
        let base = container(base).width(Fill).height(Fill).style(move |_| {
            container::Style::default()
                .background(palette.background)
                .color(palette.text)
        });
        let area = self.canvas();
        let screen = parts::whole(
            &self.app,
            Window {
                id: self.id,
                monitor: None,
            },
        )
        .map(|_| Message::Nothing);
        let screen = container(screen)
            .width(area.width)
            .height(area.height)
            .clip(true);
        let layers = stack![
            base,
            pin(screen).position(area.position()),
            pin(self.handles(area.size())).position(area.position()),
        ]
        .width(Fill)
        .height(Fill);
        if self.is_leaving {
            layers.push(self.question()).into()
        } else if self.is_starting {
            layers.push(self.starts()).into()
        } else {
            layers.into()
        }
    }

    fn starts(&self) -> Element<'_, Message> {
        let palette = self.palette();
        let designs = Design::ALL.map(|design| {
            self.button(
                design.label(),
                Some(Message::StartFrom(design)),
                |palette, status, radius| style::quiet(palette, status, radius, false),
            )
            .width(Fill)
            .into()
        });
        let list = container(Column::with_children(designs))
            .width(178)
            .padding(6)
            .style(move |_| style::list(&palette, 12.0));
        let list = pin(list).position(Point::new(16.0, TOP - 4.0));
        opaque(mouse_area(list).on_press(Message::ShowStarts(false)))
    }

    fn question(&self) -> Element<'_, Message> {
        let palette = self.palette();
        let content = column![
            self.words("The layout is not saved.", 16.0, palette.text),
            row![
                self.button("Leave without saving", Some(Message::Leave), style::boxed),
                self.button("Back to the layout", Some(Message::Stay), style::strong),
            ]
            .spacing(10),
        ]
        .spacing(18);
        let card = container(content)
            .padding(24)
            .style(move |_| style::list(&palette, 16.0));
        opaque(container(card).center(Fill).style(move |_| {
            container::Style::default().background(Color::from_rgba(0.0, 0.0, 0.0, 0.5))
        }))
    }

    fn bar(&self) -> Element<'_, Message> {
        let palette = self.palette();
        let face = self.font(font::Weight::Medium);
        let start = text(START)
            .font(face)
            .size(ruler::fitting(START, face, 13.5, 132.0))
            .wrapping(Wrapping::None);
        let arrow = svg(symbols::DOWN.clone())
            .width(16)
            .height(16)
            .style(style::symbol(palette.text));
        let start = row![start, Space::new().width(Fill), arrow].align_y(Center);
        let start = button(container(start).center_y(Fill))
            .width(178)
            .height(LINE)
            .padding([0, 12])
            .on_press(Message::ShowStarts(!self.is_starting))
            .style(move |_, status| style::boxed(&palette, status, 9.0));
        let undo = self.draft.can_undo().then_some(Message::Undo);
        let redo = self.draft.can_redo().then_some(Message::Redo);
        let screens = SCREENS
            .iter()
            .enumerate()
            .map(|(at, screen)| (at, screen.0));
        let screens = self.segments(screens, Some(self.screen), Message::Screen);
        let views = self.segments(
            [(false, "Login"), (true, "Lock")],
            Some(self.locks),
            Message::Locks,
        );
        let boards = self.segments([(true, "Keyboard")], Some(self.has_board), |_| {
            Message::ShowBoard
        });
        let content = row![
            start,
            self.button("Undo", undo, style::boxed),
            self.button("Redo", redo, style::boxed),
            Space::new().width(Fill),
            container(views).width(140),
            container(screens).width(340),
            container(boards).width(100),
            Space::new().width(Fill),
            self.button("Close", Some(Message::Close), style::boxed),
            self.button("Save and use", Some(Message::Save), style::strong),
        ]
        .spacing(8)
        .align_y(Center);
        container(content)
            .height(TOP)
            .padding([0, 16])
            .align_y(Center)
            .into()
    }

    fn foot(&self) -> Element<'_, Message> {
        let palette = self.palette();
        let (ink, words) = match &self.news {
            Some((true, words)) => (palette.danger, words.clone()),
            Some((false, words)) => (palette.accent, words.clone()),
            None if self.frame().is_none() => (
                palette.warning,
                "This layout is not used on this screen. A built-in layout is shown instead.".into(),
            ),
            None => (
                palette.muted,
                "Drag a part to move it, or its edges to resize it. Arrow keys move it by 1, with Shift by 10. Alt turns off snapping.".into(),
            ),
        };
        container(self.words(words, 13.0, ink))
            .height(FOOT)
            .width(Fill)
            .padding([0, 20])
            .align_y(Center)
            .clip(true)
            .into()
    }

    fn part_row(&self, part: Part, is_shown: Option<bool>) -> Element<'_, Message> {
        let palette = self.palette();
        let is_chosen = self.draft.chosen == Some(part);
        let is_there = is_shown != Some(false);
        let ink = if is_there {
            palette.text
        } else {
            palette.muted
        };
        let name = match part {
            Part::Text(at) => {
                let words = self.draft.own.texts.get(at).map(|text| text.text.trim());
                let words = words.filter(|words| !words.is_empty());
                words.map_or_else(|| part.label(), str::to_owned)
            }
            _ => part.label(),
        };
        let name = text(name)
            .size(14)
            .font(self.font(font::Weight::Normal))
            .wrapping(Wrapping::None)
            .color(ink);
        let press = if is_there {
            Message::Choose(Some(part))
        } else {
            Message::Show(part, true)
        };
        let name = button(container(name).center_y(Fill).clip(true))
            .width(Fill)
            .height(30)
            .padding([0, 10])
            .on_press(press)
            .style(move |_, status| style::quiet(&palette, status, 8.0, is_chosen));
        let check: Element<'_, Message> = match is_shown {
            None if part != Part::Password => Space::new().width(16).into(),
            _ => checkbox(is_there)
                .size(16)
                .on_toggle_maybe(is_shown.map(|_| move |is_shown| Message::Show(part, is_shown)))
                .into(),
        };
        row![check, name].spacing(6).align_y(Center).into()
    }

    fn parts(&self) -> Element<'_, Message> {
        let name = text_input("Name of the layout", &self.draft.own.name)
            .on_input(Message::Name)
            .font(self.font(font::Weight::Normal))
            .size(14)
            .padding([8, 12]);
        let single = Part::SINGLE.into_iter().map(|part| {
            let is_shown = self.draft.place(part).is_some();
            self.part_row(part, (part != Part::Password).then_some(is_shown))
        });
        let panels = (0..self.draft.own.panels.len()).rev();
        let panels = panels.map(|at| self.part_row(Part::Panel(at), None));
        let texts = 0..self.draft.own.texts.len();
        let texts = texts.map(|at| self.part_row(Part::Text(at), None));
        let list = column![
            self.title("Parts"),
            Column::with_children(single).spacing(2),
            Space::new().height(4),
            row![
                self.title("Panels"),
                Space::new().width(Fill),
                self.button("Add", Some(Message::AddPanel), style::boxed),
            ]
            .align_y(Center),
            Column::with_children(panels).spacing(2),
            Space::new().height(4),
            row![
                self.title("Texts"),
                Space::new().width(Fill),
                self.button("Add", Some(Message::AddText), style::boxed),
            ]
            .align_y(Center),
            Column::with_children(texts).spacing(2),
        ]
        .spacing(8)
        .padding(iced::Padding {
            right: 14.0,
            ..iced::Padding::ZERO
        });
        column![name, scrollable(list).height(Fill)]
            .spacing(14)
            .padding(iced::Padding {
                left: 16.0,
                right: 4.0,
                ..iced::Padding::ZERO
            })
            .width(LEFT)
            .height(Fill)
            .into()
    }

    fn setting<'a>(
        &self,
        label: &str,
        content: impl Into<Element<'a, Message>>,
    ) -> Element<'a, Message> {
        column![self.title(label), content.into()].spacing(5).into()
    }

    fn slide<'a>(
        &self,
        label: &str,
        value: f32,
        (least, most, step): (f32, f32, f32),
        change: fn(f32) -> Change,
    ) -> Element<'a, Message> {
        let shown = if step < 1.0 {
            format!("{:.0} %", value * 100.0)
        } else {
            format!("{value:.0}")
        };
        let shown = container(self.words(shown, 13.0, self.palette().text))
            .width(52)
            .align_x(Right);
        let line = slider(least..=most, value, move |value| {
            Message::Change(change(value))
        })
        .step(step);
        self.setting(
            label,
            row![line, shown].spacing(8).align_y(Center).height(24),
        )
    }

    fn check<'a>(
        &self,
        label: &str,
        value: bool,
        change: fn(bool) -> Change,
    ) -> Element<'a, Message> {
        checkbox(value)
            .label(label.to_owned())
            .size(17)
            .text_size(14)
            .font(self.font(font::Weight::Normal))
            .on_toggle(move |value| Message::Change(change(value)))
            .into()
    }

    fn aligns<'a>(&self, align: Align, can_spread: bool) -> Element<'a, Message> {
        let all = Align::ALL.map(|align| {
            let label = match align {
                Align::Left => "Left",
                Align::Centre => "Centre",
                Align::Right => "Right",
                Align::Spread => "Spread",
            };
            (align, label)
        });
        let all = all
            .into_iter()
            .filter(|(align, _)| can_spread || *align != Align::Spread);
        let all = self.segments(all, Some(align), |align| {
            Message::Change(Change::Align(align))
        });
        self.setting("Alignment", all)
    }

    fn weights<'a>(&self, weight: Weight) -> Element<'a, Message> {
        let all = Weight::ALL.map(|weight| {
            let label = match weight {
                Weight::Light => "Light",
                Weight::Normal => "Normal",
                Weight::Medium => "Medium",
                Weight::Bold => "Bold",
            };
            (weight, label)
        });
        let all = self.segments(all, Some(weight), |weight| {
            Message::Change(Change::Weight(weight))
        });
        self.setting("Weight", all)
    }

    fn text_settings<'a>(&self, text: &Text, usual: f32) -> Vec<Element<'a, Message>> {
        let size = text.size.unwrap_or(usual);
        vec![
            self.aligns(text.align, false),
            self.slide("Size", size, (8.0, 200.0, 1.0), Change::Size),
        ]
    }

    fn own_settings(&self, part: Part) -> Vec<Element<'_, Message>> {
        let own = &self.draft.own;
        let buttons = |buttons: &crate::own::Buttons, can_spread| {
            vec![
                self.aligns(buttons.align, can_spread),
                self.check("Names below the symbols", buttons.names, Change::Names),
            ]
        };
        match part {
            Part::Password => vec![self.check("Round ends", own.password.pill, Change::Pill)],
            Part::Messages => own
                .messages
                .iter()
                .flat_map(|text| self.text_settings(text, 15.0))
                .collect(),
            Part::Name => own
                .user
                .iter()
                .flat_map(|text| self.text_settings(text, 27.0))
                .collect(),
            Part::SmallClock => own
                .small_clock
                .iter()
                .flat_map(|text| self.text_settings(text, 18.0))
                .collect(),
            Part::Users => own
                .users
                .iter()
                .flat_map(|all| buttons(all, false))
                .collect(),
            Part::Status => own
                .status
                .iter()
                .flat_map(|all| buttons(all, true))
                .collect(),
            Part::Power => own
                .power
                .iter()
                .flat_map(|all| buttons(all, true))
                .collect(),
            Part::Clock => own
                .clock
                .iter()
                .flat_map(|clock| {
                    [
                        self.aligns(clock.align, false),
                        self.slide(
                            "Size of the time",
                            clock.size,
                            (12.0, 700.0, 1.0),
                            Change::Size,
                        ),
                        self.slide(
                            "Size of the date",
                            clock.date_size,
                            (8.0, 120.0, 1.0),
                            Change::DateSize,
                        ),
                        self.weights(clock.weight),
                        self.check("Hours above the minutes", clock.two_lines, Change::TwoLines),
                    ]
                })
                .collect(),
            Part::Session => own
                .session
                .iter()
                .map(|session| self.check("Box behind the name", session.is_boxed, Change::Boxed))
                .collect(),
            Part::Panel(at) => own
                .panels
                .get(at)
                .into_iter()
                .flat_map(|panel| {
                    let last = own.panels.len() - 1;
                    let up = (at < last).then_some(Message::Raise(true));
                    let down = (at > 0).then_some(Message::Raise(false));
                    [
                        self.slide("Corners", panel.radius, (0.0, 200.0, 1.0), Change::Radius),
                        self.slide("Opacity", panel.opacity, (0.0, 1.0, 0.01), Change::Opacity),
                        self.check("Border", panel.border, Change::Border),
                        row![
                            self.button("Forwards", up, style::boxed),
                            self.button("Backwards", down, style::boxed),
                        ]
                        .spacing(8)
                        .into(),
                    ]
                })
                .collect(),
            Part::Text(at) => own
                .texts
                .get(at)
                .into_iter()
                .flat_map(|own| {
                    let words = text_input("Text", &own.text)
                        .on_input(|words| Message::Change(Change::Words(words)))
                        .font(self.font(font::Weight::Normal))
                        .size(14)
                        .padding([8, 12]);
                    let tones = Tone::ALL.map(|tone| {
                        let label = match tone {
                            Tone::Text => "Text",
                            Tone::Muted => "Muted",
                            Tone::Accent => "Accent",
                        };
                        (tone, label)
                    });
                    let tones = self.segments(tones, Some(own.colour), |tone| {
                        Message::Change(Change::Colour(tone))
                    });
                    let mut all = vec![self.setting("Words", words)];
                    all.extend(self.text_settings(own, 20.0));
                    all.push(self.weights(own.weight.unwrap_or_default()));
                    all.push(self.setting("Colour", tones));
                    all
                })
                .collect(),
            Part::Picture | Part::Keyboard => Vec::new(),
        }
    }

    fn inspector(&self) -> Element<'_, Message> {
        let palette = self.palette();
        let padding = iced::Padding {
            left: 4.0,
            right: 16.0,
            ..iced::Padding::ZERO
        };
        let chosen = self.draft.chosen.and_then(|part| {
            let place = self.draft.place(part)?;
            Some((part, place.on(self.room()), place.holds()))
        });
        let Some((part, area, (across, down))) = chosen else {
            let upright = checkbox(self.draft.own.upright)
                .label("Also use it on upright screens")
                .size(17)
                .text_size(14)
                .font(self.font(font::Weight::Normal))
                .on_toggle(Message::Upright);
            let words = "Choose a part to change it.";
            return column![self.words(words, 14.0, palette.muted), upright]
                .spacing(18)
                .padding(padding)
                .width(RIGHT)
                .into();
        };
        let number = |field: Field| {
            let known = format!("{:.0}", field.of(area));
            let typed = self.typing.as_ref().filter(|(typed, _)| *typed == field);
            let shown = typed.map_or(known.as_str(), |(_, words)| words.as_str());
            let input = text_input("", shown)
                .on_input(move |words| Message::Number(field, words))
                .font(self.font(font::Weight::Normal))
                .size(14)
                .padding([7, 10]);
            self.setting(field.label(), input)
        };
        let [x, y, width, height] = Field::ALL.map(number);
        let name = |hold, words: [&'static str; 4]| {
            let at = Hold::ALL.iter().position(|one| *one == hold).unwrap_or(0);
            words[at]
        };
        let sideways =
            Hold::ALL.map(|hold| (hold, name(hold, ["Left", "Centre", "Right", "Both"])));
        let upwards = Hold::ALL.map(|hold| (hold, name(hold, ["Top", "Centre", "Bottom", "Both"])));
        let sideways = self.segments(sideways, Some(across), |hold| {
            Message::Change(Change::Across(hold))
        });
        let upwards = self.segments(upwards, Some(down), |hold| {
            Message::Change(Change::Down(hold))
        });
        let mut settings = column![
            self.words(part.note(), 13.0, palette.muted),
            row![x, y].spacing(10),
            row![width, height].spacing(10),
            self.setting("Keep the distance to", sideways),
            upwards,
        ]
        .spacing(14)
        .padding(iced::Padding {
            right: 12.0,
            ..iced::Padding::ZERO
        });
        for setting in self.own_settings(part) {
            settings = settings.push(setting);
        }
        let can_remove = part != Part::Password;
        let remove = self.button(
            "Remove",
            can_remove.then_some(Message::Remove),
            style::boxed,
        );
        let title = text(part.label())
            .size(17)
            .font(self.font(font::Weight::Medium));
        column![
            row![title, Space::new().width(Fill), remove].align_y(Center),
            scrollable(settings).height(Fill),
        ]
        .spacing(12)
        .padding(padding)
        .width(RIGHT)
        .height(Fill)
        .into()
    }

    fn handles(&self, size: Size) -> Element<'_, Message> {
        let palette = self.palette();
        let mut layers = Vec::new();
        let mut interaction = Interaction::Idle;
        if let Some((room, scale)) = self.frame() {
            let hit = self.draft.at(self.pointer, room);
            interaction = if hit.is_some() {
                Interaction::Grab
            } else {
                Interaction::Idle
            };
            for part in self.draft.parts() {
                let Some(area) = self.draft.area(part, room) else {
                    continue;
                };
                let is_chosen = self.draft.chosen == Some(part);
                let (colour, width) = if is_chosen {
                    (palette.accent, 2.0)
                } else if hit == Some(part) {
                    (style::fade(palette.accent, 0.8), 1.0)
                } else {
                    (Color::from_rgba(1.0, 1.0, 1.0, 0.28), 1.0)
                };
                let outline = container(Space::new())
                    .width((area.width * scale).max(1.0))
                    .height((area.height * scale).max(1.0))
                    .style(move |_| container::Style {
                        border: Border {
                            color: colour,
                            width,
                            radius: 2.0.into(),
                        },
                        ..container::Style::default()
                    });
                layers.push(pin(outline).x(area.x * scale).y(area.y * scale).into());
            }
            for (from, to) in &self.draft.guides {
                let line = container(Space::new())
                    .width(((to.x - from.x) * scale).max(1.0))
                    .height(((to.y - from.y) * scale).max(1.0))
                    .style(move |_| container::Style::default().background(palette.warning));
                layers.push(pin(line).x(from.x * scale).y(from.y * scale).into());
            }
            let chosen = self.draft.chosen;
            if let Some(area) = chosen.and_then(|part| self.draft.area(part, room)) {
                for (_, across, down) in Grip::ALL {
                    let x = (area.x + area.width * across) * scale - 5.0;
                    let y = (area.y + area.height * down) * scale - 5.0;
                    let handle = container(Space::new())
                        .width(10)
                        .height(10)
                        .style(move |_| container::Style {
                            background: Some(palette.accent.into()),
                            border: Border {
                                color: palette.accent_text,
                                width: 1.0,
                                radius: 3.0.into(),
                            },
                            ..container::Style::default()
                        });
                    layers.push(pin(handle).x(x).y(y).into());
                }
                interaction = match self.draft.grip_at(self.pointer, room, REACH / scale) {
                    Some(grip) => pointer_of(grip),
                    None => interaction,
                };
            }
            if self.draft.is_dragging() {
                interaction = match interaction {
                    Interaction::Grab | Interaction::Idle => Interaction::Grabbing,
                    other => other,
                };
            }
        }
        let layers = Stack::with_children(layers)
            .width(size.width)
            .height(size.height)
            .clip(true);
        mouse_area(layers)
            .on_move(Message::Pointer)
            .on_press(Message::Press)
            .on_release(Message::Release)
            .interaction(interaction)
            .into()
    }
}

fn pointer_of(grip: Grip) -> Interaction {
    match grip {
        Grip::Whole => Interaction::Grab,
        Grip::Edges {
            left,
            right,
            top,
            bottom,
        } => match (left || right, top || bottom) {
            (true, false) => Interaction::ResizingHorizontally,
            (false, true) => Interaction::ResizingVertically,
            _ if left == top => Interaction::ResizingDiagonallyDown,
            _ => Interaction::ResizingDiagonallyUp,
        },
    }
}

pub fn heard(event: Event, status: event::Status, _: window::Id) -> Option<Message> {
    match event {
        Event::Window(window::Event::Opened { size, .. } | window::Event::Resized(size)) => {
            Some(Message::Resized(size))
        }
        Event::Window(window::Event::CloseRequested) => Some(Message::Close),
        Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) => Some(Message::Release),
        Event::Keyboard(keyboard::Event::ModifiersChanged(modifiers)) => {
            Some(Message::Modifiers(modifiers))
        }
        Event::Keyboard(keyboard::Event::KeyPressed { key, modifiers, .. })
            if status == event::Status::Ignored =>
        {
            pressed(&key, modifiers)
        }
        _ => None,
    }
}

pub fn pressed(key: &Key, modifiers: Modifiers) -> Option<Message> {
    match key.as_ref() {
        Key::Named(Named::ArrowLeft) => Some(Message::Nudge(Vector::new(-1.0, 0.0))),
        Key::Named(Named::ArrowRight) => Some(Message::Nudge(Vector::new(1.0, 0.0))),
        Key::Named(Named::ArrowUp) => Some(Message::Nudge(Vector::new(0.0, -1.0))),
        Key::Named(Named::ArrowDown) => Some(Message::Nudge(Vector::new(0.0, 1.0))),
        Key::Named(Named::Delete | Named::Backspace) => Some(Message::Remove),
        Key::Named(Named::Escape) => Some(Message::Choose(None)),
        Key::Character("z") if modifiers.command() && modifiers.shift() => Some(Message::Redo),
        Key::Character("Z") if modifiers.command() => Some(Message::Redo),
        Key::Character("z") if modifiers.command() => Some(Message::Undo),
        Key::Character("y") if modifiers.command() => Some(Message::Redo),
        Key::Character("s") if modifiers.command() => Some(Message::Save),
        _ => None,
    }
}
