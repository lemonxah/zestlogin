use crate::app::{App, Arranging, Message, Stage};
use crate::arrangement::Towards;
use crate::design::{Pane, TOOL};
use crate::layout;
use crate::look::Background;
use crate::parts;
use crate::projector::{Overlay, Picture, Projection};
use crate::screens::Monitor;
use crate::style;
use crate::symbols;
use iced::alignment::{Horizontal, Vertical};
use iced::widget::text::Wrapping;
use iced::widget::{
    Id, Shader, Space, button, column, container, image, mouse_area, responsive, row, stack, svg,
    text,
};
use iced::{Center, ContentFit, Element, Fill, Font, Rectangle, Size, font, window};
use std::hash::{DefaultHasher, Hash, Hasher};

pub fn answer_id() -> Id {
    Id::new("answer")
}

#[derive(Clone, Copy)]
pub struct Window<'a> {
    pub id: window::Id,
    pub monitor: Option<&'a str>,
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

pub fn film(app: &App, background: &Background, soft: bool) -> Option<Picture> {
    let film = app.films.get(&background.reel.as_ref()?.id)?;
    let frame = film.shown.clone()?;
    Some(Picture::Film { frame, soft })
}

pub fn projection(
    app: &App,
    window: Window<'_>,
    picture: Option<(Picture, Rectangle)>,
    overlay: Overlay,
    pane: Option<&Pane>,
) -> Projection {
    let radius = pane.map_or(0.0, |pane| pane.radius);
    let area = pane.map(|pane| pane.area).unwrap_or_default();
    let mut hasher = DefaultHasher::new();
    window.id.hash(&mut hasher);
    for number in [radius, area.x, area.y, area.width, area.height] {
        number.to_bits().hash(&mut hasher);
    }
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

pub fn behind<'a>(app: &'a App, window: Window<'a>) -> Element<'a, Message> {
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
        Some((picture, spot.share(whole, background.size)))
    });
    let overlay = app.overlay(window.monitor);
    if picture.is_some() || overlay.gas.is_some() || !overlay.sprites.is_empty() {
        let projection = projection(app, window, picture, overlay, None);
        layers = layers.push(Shader::new(projection).width(Fill).height(Fill));
    }
    layers.into()
}

fn main<'a>(app: &'a App, window: Window<'a>) -> Element<'a, Message> {
    mouse_area(parts::whole(app, window))
        .on_release(Message::Released)
        .into()
}

pub fn shown(app: &App) -> f32 {
    app.appear.interpolate(0.0, 1.0, app.instant)
}

pub fn face(app: &App, weight: font::Weight) -> Font {
    let family = app.config.font.as_ref();
    let family = family.map_or(Font::with_name("Fira Sans"), |name| {
        crate::shell::font(name)
    });
    crate::ruler::available(Font { weight, ..family })
}

pub fn hint(app: &App) -> String {
    let words = match &app.stage {
        Stage::Naming => "User name",
        Stage::Checking => "Checking…",
        Stage::Starting if app.locks => "Unlocking…",
        Stage::Starting => "Starting the session…",
        Stage::Ready if app.locks => "Press Enter to unlock",
        Stage::Ready => "Press Enter to log in",
        _ if app.early => "Checking…",
        Stage::Asked { prompt, .. } => {
            let prompt = prompt.trim().trim_end_matches(':').trim_end();
            if prompt.is_empty() {
                "Password"
            } else {
                prompt
            }
        }
        Stage::Idle | Stage::Waiting => "Password",
    };
    app.words.say(words)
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
    let direction = |symbol: &svg::Handle, title, towards| {
        let side = TOOL * unit;
        let symbol = svg(symbol.clone())
            .width(21.0 * unit)
            .height(21.0 * unit)
            .style(style::symbol(palette.text));
        let title = text(app.words.say(title))
            .size(13.0 * unit)
            .font(face(app, font::Weight::Normal));
        let title = container(title)
            .padding([5.0 * unit, 10.0 * unit])
            .style(move |_| style::list(&palette, 8.0 * unit));
        let press = button(container(symbol).center(Fill))
            .width(side)
            .height(side)
            .padding(0)
            .on_press(Message::Shift(towards))
            .style(move |_, status| style::quiet(&palette, status, side / 2.0, false));
        iced::widget::tooltip(press, title, iced::widget::tooltip::Position::Top)
    };
    let label = |content, weight| {
        text(app.words.say(content))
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
        parts = parts.push(line(
            app.words.say(help),
            15.0,
            font::Weight::Normal,
            palette.muted,
        ));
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
