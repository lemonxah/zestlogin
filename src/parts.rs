use crate::app::{App, Message};
use crate::board;
use crate::design::{
    APART, Bar, Design, FACE, FACE_ROOM, Line, Pane, Plan, Popup, Spread, TOOL, Tone,
};
use crate::palette::Palette;
use crate::power::Power;
use crate::ruler;
use crate::style;
use crate::symbols;
use crate::users::User;
use crate::view::{Window, answer_id, behind, face, film, hint, projection, shown};
use iced::alignment::{Horizontal, Vertical};
use iced::widget::svg::Handle;
use iced::widget::text::Wrapping;
use iced::widget::tooltip::Position;
use iced::widget::{
    Column, Row, Shader, Space, Stack, button, column, container, image, opaque, pin, row,
    scrollable, stack, svg, text, text_input, tooltip,
};
use iced::{Center, Color, ContentFit, Element, Fill, Padding, Rectangle, font};

const NEAR: f32 = 2.0;
const LABEL: f32 = 12.0;
const SMALLEST: f32 = 20.0;

struct Item {
    sign: Sign,
    label: String,
    title: Option<String>,
    is_marked: bool,
    warns: bool,
    message: Option<Message>,
    width: f32,
}

enum Sign {
    Symbol(Handle),
    Word(String),
    Level(Handle, String, bool),
}

#[derive(Clone, Copy)]
struct Look<'a> {
    app: &'a App,
    palette: Palette,
    unit: f32,
    is_classic: bool,
}

const SHADOW: f32 = 1.5;

fn empty<'a>() -> Element<'a, Message> {
    Space::new().into()
}

fn placed<'a>(area: Rectangle, content: impl Into<Element<'a, Message>>) -> Element<'a, Message> {
    let content = container(content).width(area.width).height(area.height);
    pin(content).position(area.position()).into()
}

fn is_shown(area: Rectangle) -> bool {
    area.width >= 1.0 && area.height >= 1.0
}

pub fn whole<'a>(app: &'a App, window: Window<'a>) -> Element<'a, Message> {
    let plan = app.plan();
    let look = Look {
        app,
        palette: app.look().palette,
        unit: plan.unit,
        is_classic: plan.design == Design::Classic && plan.is_pill,
    };
    let has_person = app.chosen().is_some() || app.has_other();
    let panes = plan.panes.iter().map(|pane| look.pane(window, pane));
    let texts = plan.texts.iter().map(|words| look.words(&plan, words));
    let board = app.board.zip(app.keys());
    let covers_clock = board.is_some() && plan.board.intersects(&plan.clock.area);
    let layers = [
        behind(app, window),
        Stack::with_children(panes).width(Fill).height(Fill).into(),
        if covers_clock {
            empty()
        } else {
            look.clock(&plan)
        },
        if has_person {
            look.field(&plan)
        } else {
            empty()
        },
        if has_person {
            look.person(&plan)
        } else {
            empty()
        },
        look.notes(&plan.notes),
        plan.others
            .as_ref()
            .map_or_else(empty, |others| look.others(others)),
        look.bar(&plan.status, look.status()),
        look.session(&plan),
        look.bar(&plan.tools, look.tools()),
        Stack::with_children(texts).width(Fill).height(Fill).into(),
        plan.small_clock
            .as_ref()
            .filter(|_| covers_clock)
            .map_or_else(empty, |line| look.small_clock(line)),
        board.map_or_else(empty, |(board, keys)| {
            let is_bare = plan.is_on_a_pane(plan.board) && covers_clock;
            let keys = board::view(app, board, keys, plan.board, plan.unit, is_bare);
            let down = if is_bare {
                Vertical::Center
            } else {
                Vertical::Bottom
            };
            let keys = container(keys)
                .width(plan.board.width)
                .height(plan.board.height)
                .align_x(Horizontal::Center)
                .align_y(down);
            placed(plan.board, keys)
        }),
        if app.choosing_session {
            look.popup(&plan.list, look.sessions(&plan.list))
        } else if let Some(power) = app.confirming {
            look.popup(&plan.question, look.question(power))
        } else {
            empty()
        },
    ];
    Stack::with_children(layers).width(Fill).height(Fill).into()
}

impl<'a> Look<'a> {
    fn pane(&self, window: Window<'a>, pane: &Pane) -> Element<'a, Message> {
        let app = self.app;
        let frost = app.frost(pane).map_or_else(empty, |frost| {
            image(frost.clone())
                .width(Fill)
                .height(Fill)
                .content_fit(ContentFit::Fill)
                .opacity(shown(app))
                .into()
        });
        let moving = app.scene(window.monitor).and_then(|(background, spot)| {
            let part = spot.share(pane.area, background.size);
            Some((film(app, background, true)?, part))
        });
        let glass = app.glass(window.monitor, pane.area);
        let glass = if moving.is_some() || glass.is_some() {
            let overlay = glass.unwrap_or_default();
            let projection = projection(app, window, moving, overlay, Some(pane));
            Shader::new(projection).width(Fill).height(Fill).into()
        } else {
            empty()
        };
        let (palette, own) = (self.palette, *pane);
        let front = container(Space::new())
            .width(Fill)
            .height(Fill)
            .style(move |_| style::pane(&palette, &own));
        let layers = stack![frost, glass, front].width(Fill).height(Fill);
        placed(pane.area, layers)
    }

    fn inks(&self, area: Rectangle, is_bare: bool) -> (Color, Option<Color>) {
        let palette = &self.palette;
        if !is_bare {
            return (palette.text, None);
        }
        let Some(light) = self.app.light(area) else {
            return (palette.text, Some(Color::TRANSPARENT));
        };
        let level = |colour: Color| 0.299 * colour.r + 0.587 * colour.g + 0.114 * colour.b;
        let far = |colour: Color| (level(colour) - light).abs();
        let (ink, other) = if far(palette.text) >= far(palette.background) {
            (palette.text, palette.background)
        } else {
            (palette.background, palette.text)
        };
        (ink, Some(style::fade(other, 0.3)))
    }

    fn shadowed(
        &self,
        shadow: Option<Color>,
        ink: Color,
        draw: impl Fn(Color) -> Element<'a, Message>,
    ) -> Element<'a, Message> {
        let Some(shadow) = shadow else {
            return draw(ink);
        };
        let side = SHADOW * self.unit;
        let layer = |colour: Color, x: f32, y: f32| {
            let padding = Padding {
                top: y * side,
                left: x * side,
                bottom: (2.0 - y) * side,
                right: (2.0 - x) * side,
            };
            container(draw(colour)).padding(padding).into()
        };
        let corners = [(0.0, 0.0), (2.0, 0.0), (0.0, 2.0), (2.0, 2.0)];
        let around = corners.into_iter().filter(|_| shadow.a > 0.0);
        let around = around.map(|(x, y)| layer(shadow, x, y));
        Stack::with_children(around.chain([layer(ink, 1.0, 1.0)])).into()
    }

    fn clock(&self, plan: &Plan) -> Element<'a, Message> {
        let (app, clock) = (self.app, &plan.clock);
        let area = clock.area;
        if clock.size < 1.0 || !is_shown(area) {
            return empty();
        }
        let (ink, shadow) = self.inks(area, clock.is_bare);
        let muted = if clock.is_bare {
            ink
        } else {
            self.palette.muted
        };
        let time = app.words.time(&app.now, &app.config.clock);
        let date = app.words.time(&app.now, &app.config.date);
        let font = face(app, clock.weight);
        let is_bold = clock.is_bare && clock.weight != font::Weight::Light;
        let small = face(
            app,
            if is_bold {
                font::Weight::Medium
            } else {
                font::Weight::Normal
            },
        );
        let date_size = ruler::fitting(&ruler::digits(&date), small, clock.date, area.width);
        let gap = 10.0 * self.unit;
        let left = (area.height - date_size * 1.3 - gap).max(1.0);
        let parts = clock.is_split.then(|| split(&time)).flatten();
        let content = if let Some((hours, minutes, rest)) = parts {
            let wide = ruler::width(&ruler::digits(&hours), font)
                .max(ruler::width(&ruler::digits(&minutes), font));
            let size = clock.size.min(left / 1.56).min(area.width / wide.max(0.1));
            let room = (area.width - wide * size).max(0.0);
            let rest_size = ruler::fitting(&ruler::digits(&rest), small, size * 0.16, room);
            let draw = |ink: Color| {
                let line = |words: &str| {
                    text(words.to_owned())
                        .size(size)
                        .line_height(0.78)
                        .font(font)
                        .wrapping(Wrapping::None)
                        .color(ink)
                };
                let rest = text(rest.clone())
                    .size(rest_size.max(1.0))
                    .font(small)
                    .wrapping(Wrapping::None)
                    .color(ink);
                let minutes =
                    row![line(&minutes).width(wide * size), rest].align_y(Vertical::Bottom);
                let date = text(date.clone())
                    .size(date_size)
                    .font(small)
                    .wrapping(Wrapping::None)
                    .color(ink);
                column![line(&hours), minutes, Space::new().height(gap * 2.0), date].into()
            };
            let whole = self.shadowed(shadow, ink, draw);
            container(whole).width((wide * size + 2.0 * SHADOW * self.unit).max(1.0))
        } else {
            let size = ruler::fitting(
                &ruler::digits(&time),
                font,
                clock.size.min(left),
                area.width,
            );
            let align = clock.align;
            let draw = |ink: Color| {
                let muted = if ink.a < 1.0 || clock.is_bare {
                    ink
                } else {
                    muted
                };
                column![
                    text(time.clone())
                        .size(size)
                        .line_height(1.0)
                        .font(font)
                        .wrapping(Wrapping::None)
                        .color(ink),
                    text(date.clone())
                        .size(date_size)
                        .font(small)
                        .wrapping(Wrapping::None)
                        .color(muted),
                ]
                .spacing(gap)
                .align_x(align)
                .into()
            };
            container(self.shadowed(shadow, ink, draw))
        };
        let down = if clock.is_bare && !clock.is_split {
            Vertical::Top
        } else {
            Vertical::Center
        };
        let whole = container(content)
            .width(Fill)
            .height(Fill)
            .align_x(clock.align)
            .align_y(down);
        placed(area, whole)
    }

    fn line(
        &self,
        words: String,
        line: &Line,
        weight: font::Weight,
        ink: Color,
    ) -> Element<'a, Message> {
        let font = face(self.app, weight);
        let size = ruler::fitting(&ruler::digits(&words), font, line.size, line.area.width);
        let words = text(words)
            .size(size.max(line.size * 0.5))
            .font(font)
            .wrapping(Wrapping::None)
            .color(ink);
        container(words)
            .width(line.area.width)
            .height(line.area.height)
            .align_x(line.align)
            .align_y(Vertical::Center)
            .clip(true)
            .into()
    }

    fn small_clock(&self, line: &Line) -> Element<'a, Message> {
        let app = self.app;
        let time = app.words.time(&app.now, &app.config.clock);
        let date = app.words.time(&app.now, &app.config.date);
        let words = format!("{time}   {date}");
        let words = self.line(words, line, font::Weight::Normal, self.palette.muted);
        placed(line.area, words)
    }

    fn words(&self, plan: &Plan, words: &crate::design::Words) -> Element<'a, Message> {
        let line = &words.line;
        let is_bare = !plan.is_on_a_pane(line.area);
        let (ink, shadow) = self.inks(line.area, is_bare);
        let ink = match words.tone {
            Tone::Text => ink,
            Tone::Muted if is_bare => ink,
            Tone::Muted => self.palette.muted,
            Tone::Accent => self.palette.accent,
        };
        let draw = |ink: Color| self.line(words.text.clone(), line, words.weight, ink);
        placed(line.area, self.shadowed(shadow, ink, draw))
    }

    fn portrait(&self, user: &'a User, side: f32) -> Element<'a, Message> {
        let app = self.app;
        let look = app.looks.get(&user.name).unwrap_or(&app.plain);
        let palette = look.palette;
        if let Some(picture) = &look.picture {
            return image(picture.clone())
                .width(side)
                .height(side)
                .content_fit(ContentFit::Cover)
                .border_radius(side / 2.0)
                .into();
        }
        let initial = user.title.chars().next();
        let initial: String = initial
            .map(|letter| letter.to_uppercase().collect())
            .unwrap_or_default();
        let initial = text(initial)
            .size(side * 0.44)
            .line_height(1.0)
            .font(face(app, font::Weight::Medium));
        container(initial)
            .center(side)
            .style(move |_| style::circle(&palette, side / 2.0))
            .into()
    }

    fn person(&self, plan: &Plan) -> Element<'a, Message> {
        let side = plan.face.width;
        let palette = self.palette;
        let picture = is_shown(plan.face).then(|| {
            let picture = self.app.chosen().map_or_else(
                || {
                    container(self.symbol(&symbols::PERSON, side * 0.5, palette.accent_text))
                        .center(side)
                        .style(move |_| style::circle(&palette, side / 2.0))
                        .into()
                },
                |user| self.portrait(user, side),
            );
            placed(plan.face, picture)
        });
        let line = &plan.name;
        let name = is_shown(line.area).then(|| {
            let is_bare = !plan.is_on_a_pane(line.area);
            let (ink, shadow) = self.inks(line.area, is_bare);
            let name = self.app.name();
            let draw = |ink: Color| self.line(name.clone(), line, font::Weight::Medium, ink);
            placed(line.area, self.shadowed(shadow, ink, draw))
        });
        Stack::with_children(picture.into_iter().chain(name))
            .width(Fill)
            .height(Fill)
            .into()
    }

    fn symbol(&self, symbol: &Handle, side: f32, colour: Color) -> Element<'a, Message> {
        svg(symbol.clone())
            .width(side)
            .height(side)
            .style(style::symbol(colour))
            .into()
    }

    fn field(&self, plan: &Plan) -> Element<'a, Message> {
        let (app, palette) = (self.app, self.palette);
        let area = plan.field;
        let part = area.height / 52.0;
        let radius = if plan.is_pill {
            area.height / 2.0
        } else {
            area.height * 0.23
        };
        let busy = app.is_busy();
        let wrong = app.is_wrong();
        let secret = app.can_reveal() && !app.revealed;
        let input = text_input(&hint(app), &app.answer)
            .id(answer_id())
            .secure(secret)
            .on_input(Message::Typed)
            .on_submit(Message::Submit)
            .size(17.0 * part)
            .font(face(app, font::Weight::Normal))
            .padding(Padding {
                right: 8.0 * part,
                left: if plan.is_pill { 22.0 } else { 18.0 } * part,
                ..Padding::ZERO
            })
            .style(move |_, _| style::input(&palette));
        let side = 38.0 * part;
        let round = if plan.is_pill {
            side / 2.0
        } else {
            side * 0.22
        };
        let arrow = self.symbol(&symbols::ARROW, 20.0 * part, palette.accent_text);
        let go = button(container(arrow).center(Fill))
            .width(side)
            .height(side)
            .padding(0)
            .on_press_maybe((!busy).then_some(Message::Submit))
            .style(move |_, status| style::strong(&palette, status, round));
        let can_reveal = app.can_reveal();
        let (sign, title) = if app.revealed && can_reveal {
            (&symbols::CLOSED_EYE, "Hide the password")
        } else {
            (&symbols::EYE, "Show the password")
        };
        let colour = if can_reveal {
            palette.muted
        } else {
            style::fade(palette.muted, 0.25)
        };
        let sign = self.symbol(sign, 20.0 * part, colour);
        let reveal = button(container(sign).center(Fill))
            .width(side)
            .height(side)
            .padding(0)
            .on_press_maybe(can_reveal.then_some(Message::Reveal))
            .style(move |_, status| style::quiet(&palette, status, round, false));
        let reveal = self.named(reveal, self.key(title, "F7"), Position::Top);
        let shift = 14.0 * self.unit * app.shake();
        let whole = container(row![input, reveal, go].spacing(4.0 * part).align_y(Center))
            .padding(Padding {
                right: (area.height - side) / 2.0,
                ..Padding::ZERO
            })
            .width(area.width)
            .height(area.height)
            .align_y(Vertical::Center)
            .style(move |_| style::field(&palette, radius, wrong, busy));
        let area = Rectangle {
            x: area.x + shift,
            ..area
        };
        placed(area, whole)
    }

    fn key(&self, words: &str, key: &str) -> String {
        format!("{} ({key})", self.app.words.say(words))
    }

    fn named(
        &self,
        content: impl Into<Element<'a, Message>>,
        title: String,
        place: Position,
    ) -> Element<'a, Message> {
        let (palette, unit) = (self.palette, self.unit);
        let title = text(title)
            .size(13.0 * unit)
            .font(face(self.app, font::Weight::Normal));
        let title = container(title)
            .padding([5.0 * unit, 10.0 * unit])
            .style(move |_| {
                container::Style::default()
                    .background(palette.raised)
                    .color(palette.text)
                    .border(iced::border::rounded(8.0 * unit))
            });
        tooltip(content, title, place).into()
    }

    fn notes(&self, line: &Line) -> Element<'a, Message> {
        let (app, palette) = (self.app, self.palette);
        if !is_shown(line.area) {
            return empty();
        }
        let mut notes = Vec::new();
        if let Some(note) = &app.note {
            let colour = if note.error {
                palette.danger
            } else {
                palette.muted
            };
            notes.push((
                note.error.then_some(&symbols::ALERT),
                note.text.clone(),
                colour,
            ));
        } else if app.finger && !app.is_busy() {
            let words = app.words.say("Or use the fingerprint reader");
            notes.push((None, words, palette.muted));
        }
        if app.caps_lock {
            let words = app.words.say("Caps Lock is on");
            notes.push((Some(&symbols::SHIFT), words, palette.warning));
        }
        let font = face(app, font::Weight::Normal);
        let sign_room = if self.is_classic {
            0.0
        } else {
            24.0 * self.unit
        };
        let room = (line.area.width - sign_room).max(1.0);
        let lines = |size: f32| -> f32 {
            let all = notes.iter().flat_map(|(_, words, _)| words.lines());
            all.map(|words| (ruler::width(words, font) * size / room).ceil().max(1.0))
                .sum()
        };
        let sizes = [1.0, 0.9, 0.8, 0.7].map(|part| line.size * part);
        let fits = |size: &f32| lines(*size) * size * 1.3 + 4.0 * self.unit <= line.area.height;
        let size = sizes.into_iter().find(fits).unwrap_or(line.size * 0.7);
        let notes = notes.into_iter().map(|(sign, words, colour)| {
            let words = text(words)
                .size(size)
                .font(font)
                .color(colour)
                .align_x(line.align);
            if self.is_classic {
                return words.width(Fill).into();
            }
            let sign = sign.map(|sign| self.symbol(sign, 17.0 * self.unit, colour));
            row![sign, words]
                .spacing(7.0 * self.unit)
                .align_y(Vertical::Top)
                .into()
        });
        let notes = Column::with_children(notes)
            .spacing(4.0 * self.unit)
            .width(Fill)
            .align_x(line.align);
        placed(line.area, container(notes).clip(true))
    }

    fn others(&self, bar: &Bar) -> Element<'a, Message> {
        let (app, palette, unit) = (self.app, self.palette, self.unit);
        let area = bar.area;
        let count = app.users.len();
        let cell = area.width / count.max(1) as f32;
        let is_named = bar.spread == Spread::Named && cell >= 72.0 * unit;
        let room = FACE_ROOM * unit;
        let gap = APART * unit;
        let fits = |whole: f32| {
            let across = ((area.width + gap) / (whole + gap)).floor().max(1.0);
            let down = (count as f32 / across).ceil();
            down * (whole + gap) - gap <= area.height + 1.0
        };
        let mut whole = if is_named {
            (area.height - 26.0 * unit).min(66.0 * unit)
        } else {
            room.min(area.height)
        };
        while !is_named && whole > SMALLEST * unit && !fits(whole) {
            whole -= unit;
        }
        let pad = whole * (FACE_ROOM - FACE) / FACE_ROOM / 2.0;
        let place = self.tip(area);
        let faces = app.users.iter().enumerate().map(|(at, user)| {
            let chosen = at == app.user;
            let picture = self.portrait(user, whole - 2.0 * pad);
            let press = button(picture)
                .padding(pad)
                .on_press(Message::ChooseUser(at))
                .style(move |_, status| style::quiet(&palette, status, whole / 2.0, chosen));
            if !is_named {
                return self.named(press, user.title.clone(), place);
            }
            let font = face(app, font::Weight::Normal);
            let size = ruler::fitting(&user.title, font, 13.0 * unit, cell * 0.92);
            let name = text(&user.title)
                .size(size.max(9.0 * unit))
                .font(font)
                .wrapping(Wrapping::None);
            let name = container(name).width(cell).align_x(Center).clip(true);
            column![press, name]
                .spacing(4.0 * unit)
                .width(cell)
                .align_x(Center)
                .into()
        });
        let align = match bar.spread {
            Spread::Close(align) => align,
            Spread::Even | Spread::Named => Horizontal::Center,
        };
        let faces: Element<'a, Message> = if is_named {
            Row::with_children(faces).into()
        } else {
            let faces = Row::with_children(faces).spacing(gap);
            faces.wrap().vertical_spacing(gap).align_x(align).into()
        };
        let down = if self.is_classic {
            Vertical::Bottom
        } else {
            Vertical::Center
        };
        let faces = container(faces)
            .width(area.width)
            .height(area.height)
            .align_x(align)
            .align_y(down)
            .clip(true);
        placed(area, faces)
    }

    fn tip(&self, area: Rectangle) -> Position {
        if area.center_y() > self.app.size.height / 2.0 && !self.is_classic {
            Position::Top
        } else {
            Position::Bottom
        }
    }

    fn item(
        &self,
        sign: Sign,
        label: &str,
        title: Option<String>,
        message: Option<Message>,
    ) -> Item {
        Item {
            sign,
            label: self.app.words.say(label),
            title,
            is_marked: false,
            warns: false,
            message,
            width: TOOL,
        }
    }

    fn status(&self) -> Vec<Item> {
        let app = self.app;
        let symbol = |symbol: &Handle| Sign::Symbol(symbol.clone());
        let mut items = Vec::new();
        if let Some(battery) = app.battery {
            let sign = if battery.charges {
                symbols::CHARGING.clone()
            } else {
                symbols::BATTERY.clone()
            };
            let level = format!("{} %", battery.level);
            let mut item = self.item(
                Sign::Level(sign, level.clone(), battery.is_low()),
                "",
                None,
                None,
            );
            item.label = level;
            item.width = 79.0;
            items.push(item);
        }
        if app.has_other() {
            let title = self.key("Other user", "F8");
            let message = Some(Message::ToggleOther);
            let mut item = self.item(symbol(&symbols::PERSON), "Other user", Some(title), message);
            item.is_marked = app.is_other();
            items.push(item);
        }
        if app.can.speaks {
            let title = self.key("Read the screen aloud", "F1");
            let message = Some(Message::ToggleSpeech);
            let mut item = self.item(
                symbol(&symbols::SPEAKER),
                "Read aloud",
                Some(title),
                message,
            );
            item.is_marked = app.speaks;
            items.push(item);
        }
        if let Some(keys) = app.keys() {
            let can_change = app.can.changes_layout && app.layouts.len() > 1;
            let mut title = app.words.with("Keyboard layout: {}", &[&keys.name]);
            if can_change {
                title.push_str(" (F5)");
            }
            let message = can_change.then_some(Message::NextLayout);
            let mut item = self.item(
                Sign::Word(keys.short.clone()),
                "Layout",
                Some(title),
                message,
            );
            item.width = 48.0;
            items.push(item);
        }
        if app.has_board() {
            let title = self.key("On-screen keyboard", "F6");
            let message = Some(Message::ToggleBoard);
            let mut item = self.item(symbol(&symbols::KEYBOARD), "Keyboard", Some(title), message);
            item.is_marked = app.board.is_some();
            items.push(item);
        }
        items
    }

    fn tools(&self) -> Vec<Item> {
        let app = self.app;
        let symbol = |symbol: &Handle| Sign::Symbol(symbol.clone());
        let mut items = Vec::new();
        if app.can.leaves {
            let title = self.key("Back", "Escape");
            items.push(self.item(
                symbol(&symbols::BACK),
                "Back",
                Some(title),
                Some(Message::Leave),
            ));
        }
        if app.can.switches {
            let title = self.key("Switch user", "F3");
            let message = Some(Message::ChooseUser(0));
            items.push(self.item(
                symbol(&symbols::PEOPLE),
                "Switch user",
                Some(title),
                message,
            ));
        }
        if app.can_arrange() {
            let title = self.key("Arrange monitors", "F4");
            let message = Some(Message::Arrange);
            items.push(self.item(symbol(&symbols::MONITORS), "Monitors", Some(title), message));
        }
        for power in Power::ALL {
            if app.powers().contains(&power) {
                let title = app.words.say(power.title());
                let message = Some(Message::Power(power));
                let sign = Sign::Symbol(symbols::power(power));
                let mut item = self.item(sign, power.title(), Some(title), message);
                item.is_marked = app.confirming == Some(power);
                item.warns = item.is_marked;
                items.push(item);
            }
        }
        items
    }

    fn bar(&self, bar: &Bar, items: Vec<Item>) -> Element<'a, Message> {
        let area = bar.area;
        if items.is_empty() || !is_shown(area) {
            return empty();
        }
        let place = self.tip(area);
        let count = items.len() as f32;
        let content: Element<'a, Message> = match bar.spread {
            Spread::Close(align) => {
                let height = area.height.min(TOOL * self.unit);
                let items = items.into_iter().map(|item| {
                    let width = item.width * self.unit;
                    self.press(item, width, height, None, place)
                });
                let items = Row::with_children(items)
                    .spacing(NEAR * self.unit)
                    .align_y(Center);
                container(items)
                    .width(Fill)
                    .height(Fill)
                    .align_x(align)
                    .align_y(Center)
                    .into()
            }
            Spread::Even => {
                let height = area.height.min(TOOL * self.unit);
                let last = items.len() - 1;
                let mut parts = row![].height(Fill).align_y(Center);
                for (at, item) in items.into_iter().enumerate() {
                    let width = item.width * self.unit;
                    parts = parts.push(self.press(item, width, height, None, place));
                    if at < last {
                        parts = parts.push(Space::new().width(Fill));
                    }
                }
                parts.width(Fill).into()
            }
            Spread::Named => {
                let width = (area.width / count).min(128.0 * self.unit);
                let font = face(self.app, font::Weight::Normal);
                let size = items
                    .iter()
                    .map(|item| ruler::fitting(&item.label, font, LABEL * self.unit, width * 0.92))
                    .fold(LABEL * self.unit, f32::min);
                let items = items
                    .into_iter()
                    .map(|item| self.press(item, width, area.height, Some(size), place));
                container(Row::with_children(items)).center(Fill).into()
            }
        };
        placed(area, content)
    }

    fn press(
        &self,
        item: Item,
        width: f32,
        height: f32,
        label: Option<f32>,
        place: Position,
    ) -> Element<'a, Message> {
        let (app, palette, unit) = (self.app, self.palette, self.unit);
        let fills = !self.is_classic && !item.warns;
        let colour = match &item.sign {
            Sign::Level(_, _, true) => palette.danger,
            _ if item.warns => palette.warning,
            _ if item.is_marked && fills => palette.accent_text,
            _ => palette.text,
        };
        let word = |words: String, size: f32| {
            text(words)
                .size(size)
                .font(face(app, font::Weight::Medium))
                .wrapping(Wrapping::None)
                .color(colour)
        };
        let side = if place == Position::Top && label.is_none() {
            21.0
        } else {
            20.0
        } * unit;
        let is_static = matches!(item.sign, Sign::Level(..));
        let sign: Element<'a, Message> = match item.sign {
            Sign::Symbol(symbol) => self.symbol(&symbol, side, colour),
            Sign::Word(words) => word(words, 14.0 * unit).into(),
            Sign::Level(symbol, _, _) if label.is_some() => self.symbol(&symbol, side, colour),
            Sign::Level(symbol, level, _) => row![
                self.symbol(&symbol, 21.0 * unit, colour),
                word(level, 14.0 * unit).width(52.0 * unit),
            ]
            .spacing(6.0 * unit)
            .align_y(Center)
            .into(),
        };
        let content: Element<'a, Message> = match label {
            Some(size) => column![
                container(sign).height(24.0 * unit).align_y(Center),
                text(item.label)
                    .size(size)
                    .font(face(app, font::Weight::Normal))
                    .wrapping(Wrapping::None)
                    .color(colour),
            ]
            .spacing(5.0 * unit)
            .align_x(Center)
            .into(),
            None => sign,
        };
        if is_static {
            return container(content)
                .width(width)
                .height(height)
                .center_y(height)
                .align_x(if label.is_some() {
                    Horizontal::Center
                } else {
                    Horizontal::Left
                })
                .into();
        }
        let radius = if label.is_some() {
            12.0 * unit
        } else if self.is_classic {
            height / 2.0
        } else {
            11.0 * unit
        };
        let is_marked = item.is_marked;
        let press = button(container(content).center(Fill))
            .width(width)
            .height(height)
            .padding(0)
            .on_press_maybe(item.message)
            .style(move |_, status| {
                if fills {
                    style::lit(&palette, status, radius, is_marked)
                } else {
                    style::quiet(&palette, status, radius, is_marked)
                }
            });
        match item.title {
            Some(title) => self.named(press, title, place),
            None => press.into(),
        }
    }

    fn session(&self, plan: &Plan) -> Element<'a, Message> {
        let (app, palette, unit) = (self.app, self.palette, self.unit);
        let area = plan.session;
        if !is_shown(area) {
            return empty();
        }
        let name = app.sessions.get(app.session);
        let name = name.map_or_else(
            || app.words.say("No session"),
            |session| session.name.clone(),
        );
        let can_choose = app.sessions.len() > 1;
        let message = can_choose.then_some(Message::ToggleSessions);
        let name = text(name)
            .size(15.0 * unit)
            .font(face(app, font::Weight::Normal))
            .wrapping(Wrapping::None);
        if self.is_classic {
            let open = if app.choosing_session {
                &symbols::DOWN
            } else {
                &symbols::UP
            };
            let open = self.symbol(open, 16.0 * unit, palette.muted);
            let session = button(row![name, open].spacing(8.0 * unit).align_y(Center))
                .padding([10.0 * unit, 14.0 * unit])
                .on_press_maybe(message)
                .style(move |_, status| style::quiet(&palette, status, 12.0 * unit, false));
            let session = container(session).width(Fill).height(Fill).align_y(Center);
            return placed(area, session.clip(true));
        }
        let sort = can_choose.then(|| self.symbol(&symbols::SORT, 17.0 * unit, palette.muted));
        let content = row![
            self.symbol(&symbols::WINDOW, 18.0 * unit, palette.text),
            container(name).width(Fill).clip(true),
            sort
        ]
        .spacing(10.0 * unit)
        .height(Fill)
        .align_y(Center);
        let is_boxed = plan.is_boxed;
        let session = button(content)
            .width(Fill)
            .height(Fill)
            .padding([0.0, 14.0 * unit])
            .on_press_maybe(message)
            .style(move |_, status| {
                if is_boxed {
                    style::boxed(&palette, status, 14.0 * unit)
                } else {
                    style::quiet(&palette, status, 13.0 * unit, false)
                }
            });
        placed(area, session)
    }

    fn sessions(&self, popup: &Popup) -> Element<'a, Message> {
        let (app, palette, unit) = (self.app, self.palette, self.unit);
        let names = app.sessions.iter().enumerate().map(|(at, session)| {
            let chosen = at == app.session;
            let name = text(&session.name)
                .size(15.0 * unit)
                .font(face(app, font::Weight::Normal));
            let check = chosen.then(|| self.symbol(&symbols::CHECK, 16.0 * unit, palette.accent));
            button(row![name.width(Fill), check].align_y(Center))
                .width(Fill)
                .padding([8.0 * unit, 14.0 * unit])
                .on_press(Message::ChooseSession(at))
                .style(move |_, status| style::quiet(&palette, status, 10.0 * unit, chosen))
                .into()
        });
        let names = Column::with_children(names).spacing(2.0 * unit);
        let list = container(scrollable(names))
            .padding(6.0 * unit)
            .width(popup.area.width)
            .style(move |_| style::list(&palette, 14.0 * unit));
        opaque(list)
    }

    fn question(&self, power: Power) -> Element<'a, Message> {
        let (app, palette, unit) = (self.app, self.palette, self.unit);
        let words = text(app.confirmation(power))
            .size(14.0 * unit)
            .font(face(app, font::Weight::Normal))
            .color(palette.warning);
        if self.is_classic {
            return words.align_x(Horizontal::Right).width(Fill).into();
        }
        container(words)
            .padding([8.0 * unit, 14.0 * unit])
            .style(move |_| style::list(&palette, 12.0 * unit))
            .into()
    }

    fn popup(&self, popup: &Popup, content: Element<'a, Message>) -> Element<'a, Message> {
        let content = container(content)
            .width(popup.area.width)
            .height(popup.area.height)
            .align_x(popup.across)
            .align_y(popup.down);
        placed(popup.area, content)
    }
}

fn split(time: &str) -> Option<(String, String, String)> {
    let is_digit = |letter: &char| letter.is_ascii_digit();
    let hours: String = time.chars().take_while(is_digit).collect();
    let rest: String = time
        .chars()
        .skip(hours.len())
        .skip_while(|one| !is_digit(one))
        .collect();
    let minutes: String = rest.chars().take_while(is_digit).collect();
    if hours.is_empty() || minutes.is_empty() {
        return None;
    }
    let after = rest.chars().skip(minutes.len());
    let after: String = after.skip_while(|letter| ": .".contains(*letter)).collect();
    Some((hours, minutes, after))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_time_is_split_into_hours_and_minutes() {
        let parts = |time| split(time).unwrap();
        let own = |one: &str, two: &str, three: &str| (one.into(), two.into(), three.into());
        assert_eq!(parts("10:24"), own("10", "24", ""));
        assert_eq!(parts("9:05:33 PM"), own("9", "05", "33 PM"));
        assert_eq!(parts("17.04"), own("17", "04", ""));
        assert_eq!(split("noon"), None);
    }
}
