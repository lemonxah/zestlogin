use crate::app::{App, Arranging, Message, Stage};
use crate::arrangement::Towards;
use crate::layout::{self, Spot};
use crate::look::Background;
use crate::palette::Palette;
use crate::power::Power;
use crate::projector::{Overlay, Picture, Projection};
use crate::screens::Monitor;
use crate::style;
use crate::symbols;
use crate::users::User;
use iced::alignment::{Horizontal, Vertical};
use iced::widget::text::Wrapping;
use iced::widget::{
    Id, Shader, Space, button, column, container, image, mouse_area, opaque, responsive, row,
    scrollable, stack, svg, text, text_input,
};
use iced::{
    Center, ContentFit, Element, Fill, Font, Padding, Rectangle, Shrink, Size, font, window,
};
use std::hash::{DefaultHasher, Hash, Hasher};

const TOOL: f32 = 42.0;
const NOTES: f32 = 44.0;
const EDGE: Padding = Padding {
    top: 44.0,
    right: 36.0,
    bottom: 24.0,
    left: 36.0,
};

pub fn answer_id() -> Id {
    Id::new("answer")
}

#[derive(Clone, Copy)]
struct Window<'a> {
    id: window::Id,
    monitor: Option<&'a str>,
}

pub fn window<'a>(app: &'a App, id: window::Id, monitor: Option<&'a str>) -> Element<'a, Message> {
    let window = Window { id, monitor };
    if let Some(arranging) = &app.arranging {
        arrange(app, arranging, window)
    } else if app.main == Some(id) {
        main(app, window)
    } else {
        behind(app, window)
    }
}

fn film(app: &App, background: &Background, soft: bool) -> Option<Picture> {
    let film = app.films.get(&background.reel.as_ref()?.id)?;
    let frame = film.shown.clone()?;
    Some(Picture::Film { frame, soft })
}

fn projection(
    app: &App,
    window: Window<'_>,
    picture: Option<(Picture, Rectangle)>,
    overlay: Overlay,
    radius: f32,
) -> Projection {
    let mut hasher = DefaultHasher::new();
    window.id.hash(&mut hasher);
    radius.to_bits().hash(&mut hasher);
    let (picture, part) = picture.unzip();
    Projection {
        picture,
        part: part.unwrap_or_default(),
        overlay,
        window: hasher.finish(),
        radius,
        opacity: shown(app),
    }
}

fn part(background: &Background, spot: &Spot, area: Rectangle) -> Rectangle {
    let size = background.size;
    let part = spot.part(area, size);
    Rectangle {
        x: part.x / size.width,
        y: part.y / size.height,
        width: part.width / size.width,
        height: part.height / size.height,
    }
}

fn behind<'a>(app: &'a App, window: Window<'a>) -> Element<'a, Message> {
    let palette = app.look().palette;
    let base = container(Space::new())
        .width(Fill)
        .height(Fill)
        .style(move |_| style::backdrop(&palette));
    let mut layers = stack![base].width(Fill).height(Fill);
    let scene = app.scene(window.monitor);
    if let Some((background, spot)) = &scene {
        let mut still = image(background.still.clone())
            .width(Fill)
            .height(Fill)
            .content_fit(ContentFit::Cover)
            .opacity(shown(app));
        if spot.canvas != spot.area.size() {
            let whole = Rectangle::with_size(spot.area.size());
            still = still.crop(layout::pixels(spot.part(whole, background.size)));
        }
        layers = layers.push(still);
    }
    let has_ripples = app
        .scenery
        .as_ref()
        .is_some_and(|scenery| scenery.settings.ripples);
    let picture = scene.and_then(|(background, spot)| {
        let still = || {
            has_ripples.then(|| Picture::Still {
                picture: background.still.clone(),
                life: background.small.clone(),
            })
        };
        let picture = film(app, background, false).or_else(still)?;
        let whole = Rectangle::with_size(spot.area.size());
        Some((picture, part(background, &spot, whole)))
    });
    let overlay = app.overlay(window.monitor);
    if picture.is_some() || overlay.gas.is_some() || !overlay.sprites.is_empty() {
        let projection = projection(app, window, picture, overlay, 0.0);
        layers = layers.push(Shader::new(projection).width(Fill).height(Fill));
    }
    layers.into()
}

fn main<'a>(app: &'a App, window: Window<'a>) -> Element<'a, Message> {
    let area = layout::panel(app.size);
    let placed = container(
        container(panel(app, window))
            .width(area.width)
            .height(area.height)
            .clip(true),
    )
    .padding(Padding {
        top: area.y,
        left: area.x,
        ..Padding::ZERO
    });
    mouse_area(stack![behind(app, window), placed].width(Fill).height(Fill))
        .on_release(Message::Released)
        .into()
}

fn shown(app: &App) -> f32 {
    app.appear.interpolate(0.0, 1.0, app.instant)
}

fn face(app: &App, weight: font::Weight) -> Font {
    Font {
        weight,
        ..app
            .config
            .font
            .as_ref()
            .map_or(Font::with_name("Fira Sans"), |name| {
                crate::shell::font(name)
            })
    }
}

fn panel<'a>(app: &'a App, window: Window<'a>) -> Element<'a, Message> {
    let unit = layout::unit(app.size);
    let palette = app.look().palette;
    let radius = layout::radius(app.size);
    let frosted = app.frost.is_some();
    let content = column![
        clock(app, &palette, unit),
        Space::new().height(Fill),
        person(app, palette, unit),
        Space::new().height(Fill),
        foot(app, palette, unit),
    ]
    .align_x(Center)
    .width(Fill)
    .height(Fill);
    let front = container(content)
        .padding(Padding {
            top: EDGE.top * unit,
            right: EDGE.right * unit,
            bottom: EDGE.bottom * unit,
            left: EDGE.left * unit,
        })
        .width(Fill)
        .height(Fill)
        .style(move |_| style::panel(&palette, radius, frosted));
    let empty = || Element::from(Space::new().width(Fill).height(Fill));
    let frost = app.frost.as_ref().map_or_else(empty, |frost| {
        image(frost.clone())
            .width(Fill)
            .height(Fill)
            .content_fit(ContentFit::Fill)
            .opacity(shown(app))
            .into()
    });
    let moving = app.scene(window.monitor).and_then(|(background, spot)| {
        let panel = part(background, &spot, layout::panel(app.size));
        Some((film(app, background, true)?, panel))
    });
    let glass = app.glass(window.monitor);
    let glass = if moving.is_some() || glass.is_some() {
        let projection = projection(app, window, moving, glass.unwrap_or_default(), radius);
        Shader::new(projection).width(Fill).height(Fill).into()
    } else {
        empty()
    };
    let mut layers = stack![frost, glass, front].width(Fill).height(Fill);
    if app.choosing_session {
        layers = layers.push(above_foot(session_list(app, palette, unit), unit));
    } else if let Some(power) = app.confirming {
        layers = layers.push(above_foot(confirmation(app, power, palette, unit), unit));
    }
    layers.into()
}

fn above_foot(content: Element<'_, Message>, unit: f32) -> Element<'_, Message> {
    container(content)
        .padding(Padding {
            top: EDGE.top * unit,
            right: EDGE.right * unit,
            bottom: (EDGE.bottom + TOOL + 10.0) * unit,
            left: EDGE.left * unit,
        })
        .width(Fill)
        .height(Fill)
        .align_y(Vertical::Bottom)
        .into()
}

fn session_list(app: &App, palette: Palette, unit: f32) -> Element<'_, Message> {
    let names = app.sessions.iter().enumerate().map(|(at, session)| {
        let chosen = at == app.session;
        button(
            text(&session.name)
                .size(15.0 * unit)
                .font(face(app, font::Weight::Normal)),
        )
        .width(Fill)
        .padding([8.0 * unit, 14.0 * unit])
        .on_press(Message::ChooseSession(at))
        .style(move |_, status| style::quiet(&palette, status, 10.0 * unit, chosen))
        .into()
    });
    let names = iced::widget::Column::with_children(names).spacing(2.0 * unit);
    opaque(
        container(scrollable(names))
            .padding(6.0 * unit)
            .width(Fill)
            .style(move |_| style::list(&palette, 14.0 * unit)),
    )
}

fn confirmation(app: &App, power: Power, palette: Palette, unit: f32) -> Element<'_, Message> {
    text(format!("Press {} again to confirm", power.title()))
        .size(14.0 * unit)
        .font(face(app, font::Weight::Normal))
        .color(palette.warning)
        .align_x(Horizontal::Right)
        .width(Fill)
        .into()
}

fn clock<'a>(app: &'a App, palette: &Palette, unit: f32) -> Element<'a, Message> {
    column![
        text(app.now.format(&app.config.clock).to_string())
            .size(112.0 * unit)
            .line_height(1.0)
            .font(face(app, font::Weight::Light))
            .wrapping(Wrapping::None)
            .color(palette.text),
        text(app.now.format(&app.config.date).to_string())
            .size(20.0 * unit)
            .font(face(app, font::Weight::Normal))
            .color(palette.muted),
    ]
    .spacing(10.0 * unit)
    .align_x(Center)
    .into()
}

fn picture<'a>(app: &'a App, user: &'a User, side: f32) -> Element<'a, Message> {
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
    let initial: String = user
        .title
        .chars()
        .next()
        .map(|letter| letter.to_uppercase().collect())
        .unwrap_or_default();
    container(
        text(initial)
            .size(side * 0.44)
            .line_height(1.0)
            .font(face(app, font::Weight::Medium)),
    )
    .center(side)
    .style(move |_| style::circle(&palette, side / 2.0))
    .into()
}

fn person(app: &App, palette: Palette, unit: f32) -> Element<'_, Message> {
    let mut parts = column![].align_x(Center).width(Fill);
    if let Some(user) = app.chosen() {
        parts = parts
            .push(picture(app, user, 116.0 * unit))
            .push(Space::new().height(18.0 * unit))
            .push(
                text(&user.title)
                    .size(27.0 * unit)
                    .font(face(app, font::Weight::Medium)),
            )
            .push(Space::new().height(24.0 * unit))
            .push(field(app, palette, unit));
    }
    parts = parts
        .push(Space::new().height(12.0 * unit))
        .push(notes(app, palette, unit));
    if app.users.len() > 1 {
        parts = parts.push(others(app, palette, unit));
    }
    parts.into()
}

pub fn hint(app: &App) -> String {
    match &app.stage {
        Stage::Checking => "Checking…".into(),
        Stage::Starting if app.locks => "Unlocking…".into(),
        Stage::Starting => "Starting the session…".into(),
        Stage::Ready if app.locks => "Press Enter to unlock".into(),
        Stage::Ready => "Press Enter to log in".into(),
        _ if app.early => "Checking…".into(),
        Stage::Asked { prompt, .. } => {
            let prompt = prompt.trim().trim_end_matches(':').trim_end();
            if prompt.is_empty() {
                "Password".into()
            } else {
                prompt.to_owned()
            }
        }
        Stage::Idle | Stage::Waiting => "Password".into(),
    }
}

fn field(app: &App, palette: Palette, unit: f32) -> Element<'_, Message> {
    let height = 52.0 * unit;
    let radius = height / 2.0;
    let busy = app.is_busy();
    let secret = !matches!(app.stage, Stage::Asked { secret: false, .. });
    let wrong = app.shaken.is_some();
    let input = text_input(&hint(app), &app.answer)
        .id(answer_id())
        .secure(secret)
        .on_input(Message::Typed)
        .on_submit(Message::Submit)
        .size(17.0 * unit)
        .font(face(app, font::Weight::Normal))
        .padding(Padding {
            top: 0.0,
            right: 8.0 * unit,
            bottom: 0.0,
            left: 22.0 * unit,
        })
        .style(move |_, _| style::input(&palette));
    let side = 38.0 * unit;
    let go = button(
        container(
            svg(symbols::ARROW.clone())
                .width(20.0 * unit)
                .height(20.0 * unit)
                .style(style::symbol(palette.accent_text)),
        )
        .center(Fill),
    )
    .width(side)
    .height(side)
    .padding(0)
    .on_press_maybe((!busy).then_some(Message::Submit))
    .style(move |_, status| style::strong(&palette, status, side / 2.0));
    let shift = 14.0 * unit * app.shake();
    let rest = 14.0 * unit;
    container(
        container(row![input, go].align_y(Center))
            .padding(Padding {
                right: (height - side) / 2.0,
                ..Padding::ZERO
            })
            .height(height)
            .align_y(Vertical::Center)
            .style(move |_| style::field(&palette, radius, wrong, busy)),
    )
    .padding(Padding {
        top: 0.0,
        right: rest - shift,
        bottom: 0.0,
        left: rest + shift,
    })
    .width(Fill)
    .into()
}

fn notes(app: &App, palette: Palette, unit: f32) -> Element<'_, Message> {
    let line = |content: String, colour| {
        text(content)
            .size(15.0 * unit)
            .font(face(app, font::Weight::Normal))
            .color(colour)
            .align_x(Horizontal::Center)
            .width(Fill)
    };
    let mut lines = column![].spacing(4.0 * unit).width(Fill);
    if let Some(note) = &app.note {
        let colour = if note.error {
            palette.danger
        } else {
            palette.muted
        };
        lines = lines.push(line(note.text.clone(), colour));
    }
    if app.caps_lock {
        lines = lines.push(line("Caps Lock is on".into(), palette.warning));
    }
    row![Space::new().height(NOTES * unit), lines]
        .width(Fill)
        .height(Shrink)
        .into()
}

fn others(app: &App, palette: Palette, unit: f32) -> Element<'_, Message> {
    let side = 44.0 * unit;
    let faces = app.users.iter().enumerate().map(|(at, user)| {
        let chosen = at == app.user;
        let radius = (side + 8.0 * unit) / 2.0;
        button(picture(app, user, side))
            .padding(4.0 * unit)
            .on_press(Message::ChooseUser(at))
            .style(move |_, status| style::quiet(&palette, status, radius, chosen))
            .into()
    });
    container(
        iced::widget::Row::with_children(faces)
            .spacing(6.0 * unit)
            .wrap(),
    )
    .padding(Padding::ZERO.top(14.0 * unit))
    .into()
}

fn tool<'a>(
    app: &'a App,
    palette: Palette,
    unit: f32,
    symbol: iced::widget::svg::Handle,
    title: &'a str,
    marked: bool,
    message: Message,
) -> Element<'a, Message> {
    let side = TOOL * unit;
    let colour = if marked {
        palette.warning
    } else {
        palette.text
    };
    let press = button(
        container(
            svg(symbol)
                .width(21.0 * unit)
                .height(21.0 * unit)
                .style(style::symbol(colour)),
        )
        .center(Fill),
    )
    .width(side)
    .height(side)
    .padding(0)
    .on_press(message)
    .style(move |_, status| style::quiet(&palette, status, side / 2.0, marked));
    iced::widget::tooltip(
        press,
        container(
            text(title)
                .size(13.0 * unit)
                .font(face(app, font::Weight::Normal)),
        )
        .padding([5.0 * unit, 10.0 * unit])
        .style(move |_| {
            container::Style::default()
                .background(palette.raised)
                .color(palette.text)
                .border(iced::border::rounded(8.0 * unit))
        }),
        iced::widget::tooltip::Position::Top,
    )
    .into()
}

fn foot(app: &App, palette: Palette, unit: f32) -> Element<'_, Message> {
    let powers = Power::ALL.map(|power| {
        let marked = app.confirming == Some(power);
        let symbol = symbols::power(power);
        tool(
            app,
            palette,
            unit,
            symbol,
            power.title(),
            marked,
            Message::Power(power),
        )
    });
    let arrange = app.can_arrange().then(|| {
        let symbol = symbols::MONITORS.clone();
        tool(
            app,
            palette,
            unit,
            symbol,
            "Arrange monitors (F4)",
            false,
            Message::Arrange,
        )
    });
    let tools = arrange.into_iter().chain(powers);
    let name = app
        .sessions
        .get(app.session)
        .map_or("No session", |session| session.name.as_str());
    let open = if app.choosing_session {
        symbols::DOWN.clone()
    } else {
        symbols::UP.clone()
    };
    let session = button(
        row![
            text(name)
                .size(15.0 * unit)
                .font(face(app, font::Weight::Normal))
                .wrapping(Wrapping::None),
            svg(open)
                .width(16.0 * unit)
                .height(16.0 * unit)
                .style(style::symbol(palette.muted)),
        ]
        .spacing(8.0 * unit)
        .align_y(Center),
    )
    .padding([10.0 * unit, 14.0 * unit])
    .on_press_maybe((app.sessions.len() > 1).then_some(Message::ToggleSessions))
    .style(move |_, status| style::quiet(&palette, status, 12.0 * unit, false));
    row![
        container(session).width(Fill).clip(true),
        iced::widget::Row::with_children(tools).spacing(2.0 * unit),
    ]
    .height(TOOL * unit)
    .align_y(Center)
    .into()
}

fn size_of(monitor: &Monitor) -> String {
    format!("{:.0} × {:.0}", monitor.width, monitor.height)
}

fn arrange<'a>(app: &'a App, arranging: &'a Arranging, window: Window<'a>) -> Element<'a, Message> {
    let card = responsive(move |size| card(app, arranging, window.monitor, size));
    stack![behind(app, window), card]
        .width(Fill)
        .height(Fill)
        .into()
}

fn card<'a>(
    app: &'a App,
    arranging: &'a Arranging,
    monitor: Option<&str>,
    size: Size,
) -> Element<'a, Message> {
    let palette = app.look().palette;
    let numbered = app.numbered();
    let own = numbered
        .iter()
        .enumerate()
        .find(|(_, other)| Some(other.name.as_str()) == monitor);
    let unit = layout::unit(size)
        .min(size.width / 900.0)
        .min(size.height / 940.0);
    let line = |content: String, size: f32, weight, colour| {
        text(content)
            .size(size * unit)
            .font(face(app, weight))
            .color(colour)
    };
    let mut parts = column![].align_x(Center).spacing(8.0 * unit);
    if let Some((at, own)) = own {
        let number = (at + 1).to_string();
        parts = parts
            .push(line(number, 150.0, font::Weight::Light, palette.accent).line_height(1.0))
            .push(line(
                format!("{}   {}", own.name, size_of(own)),
                20.0,
                font::Weight::Medium,
                palette.text,
            ))
            .push(Space::new().height(18.0 * unit));
    }
    let direction = |symbol: &std::sync::LazyLock<iced::widget::svg::Handle>, title, towards| {
        let symbol = (*symbol).clone();
        tool(
            app,
            palette,
            unit,
            symbol,
            title,
            false,
            Message::Shift(towards),
        )
    };
    let label = |content, weight| {
        text(content)
            .size(16.0 * unit)
            .font(face(app, weight))
            .align_x(Horizontal::Center)
            .width(96.0 * unit)
    };
    let radius = 21.0 * unit;
    let controls = row![
        direction(&symbols::LEFT, "Left", Towards::Left),
        direction(&symbols::RIGHT, "Right", Towards::Right),
        direction(&symbols::UP, "Up", Towards::Up),
        direction(&symbols::DOWN, "Down", Towards::Down),
        Space::new().width(28.0 * unit),
        button(label("Cancel", font::Weight::Normal))
            .padding([10.0 * unit, 6.0 * unit])
            .on_press(Message::Arrange)
            .style(move |_, status| style::quiet(&palette, status, radius, false)),
        button(label("Save", font::Weight::Medium))
            .padding([10.0 * unit, 6.0 * unit])
            .on_press(Message::SaveArrangement)
            .style(move |_, status| style::strong(&palette, status, radius)),
    ]
    .spacing(6.0 * unit)
    .align_y(Center);
    parts = parts
        .push(desk(app, arranging, &numbered, unit))
        .push(Space::new().height(18.0 * unit))
        .push(controls)
        .push(Space::new().height(14.0 * unit));
    for help in [
        "Arrange the monitors to match your desk",
        "Arrow keys move the highlighted monitor. Tab, a number or a click picks another",
        "Enter saves, Escape leaves without saving",
    ] {
        parts = parts.push(line(help.into(), 15.0, font::Weight::Normal, palette.muted));
    }
    let card = container(parts)
        .padding(40.0 * unit)
        .style(move |_| style::card(&palette, 26.0 * unit));
    container(card).center(Fill).into()
}

fn desk<'a>(
    app: &'a App,
    arranging: &'a Arranging,
    numbered: &[&'a Monitor],
    unit: f32,
) -> Element<'a, Message> {
    let palette = app.look().palette;
    let find = |name: &str| {
        numbered
            .iter()
            .enumerate()
            .find(|(_, monitor)| monitor.name == name)
            .map(|(at, monitor)| (at + 1, *monitor))
    };
    let rows: Vec<Vec<_>> = arranging
        .arrangement
        .rows
        .iter()
        .map(|row| row.iter().filter_map(|name| find(name)).collect())
        .collect();
    let part = layout::desk(
        &rows
            .iter()
            .map(|row| {
                row.iter()
                    .map(|(_, monitor)| Size::new(monitor.width, monitor.height))
                    .collect()
            })
            .collect::<Vec<_>>(),
        Size::new(740.0 * unit, 330.0 * unit),
    );
    let gap = 6.0 * unit;
    let last = rows.len().saturating_sub(1);
    let rows = rows.into_iter().enumerate().map(|(at, row)| {
        let boxes = row.into_iter().map(|(number, monitor)| {
            let selected = arranging.selected == monitor.name;
            let line = |content, size: f32, weight, colour| {
                text(content)
                    .size(size * unit)
                    .font(face(app, weight))
                    .color(colour)
                    .wrapping(Wrapping::None)
            };
            button(
                container(
                    column![
                        line(number.to_string(), 30.0, font::Weight::Medium, palette.text),
                        line(
                            monitor.name.clone(),
                            14.0,
                            font::Weight::Medium,
                            palette.text
                        ),
                        line(size_of(monitor), 12.0, font::Weight::Normal, palette.muted),
                    ]
                    .align_x(Center),
                )
                .center(Fill)
                .clip(true),
            )
            .padding(0)
            .width((monitor.width * part).max(84.0 * unit))
            .height((monitor.height * part).max(84.0 * unit))
            .on_press(Message::Pick(monitor.name.clone()))
            .style(move |_, status| style::monitor(&palette, status, 10.0 * unit, selected))
            .into()
        });
        iced::widget::Row::with_children(boxes)
            .spacing(gap)
            .align_y(if at == last {
                Vertical::Top
            } else {
                Vertical::Bottom
            })
            .into()
    });
    iced::widget::Column::with_children(rows)
        .spacing(gap)
        .align_x(Center)
        .into()
}
