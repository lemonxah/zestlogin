use crate::design::Pane;
use crate::palette::Palette;
use iced::border::{self, Border};
use iced::gradient::Linear;
use iced::widget::{button, container, svg, text_input};
use iced::{Background, Color, Radians, Shadow, Theme, Vector};

pub fn fade(colour: Color, alpha: f32) -> Color {
    Color {
        a: colour.a * alpha,
        ..colour
    }
}

pub fn mix(from: Color, to: Color, part: f32) -> Color {
    let between = |from: f32, to: f32| from + (to - from) * part;
    Color {
        r: between(from.r, to.r),
        g: between(from.g, to.g),
        b: between(from.b, to.b),
        a: between(from.a, to.a),
    }
}

pub fn backdrop(palette: &Palette) -> container::Style {
    let gradient = Linear::new(Radians(2.4))
        .add_stop(0.0, mix(palette.background, palette.accent, 0.04))
        .add_stop(1.0, mix(palette.background, palette.accent, 0.26));
    container::Style::default().background(Background::Gradient(gradient.into()))
}

pub fn pane(palette: &Palette, pane: &Pane) -> container::Style {
    container::Style {
        text_color: Some(palette.text),
        background: Some(fade(palette.background, pane.opacity).into()),
        border: Border {
            color: fade(palette.text, 0.12),
            width: if pane.has_border { 1.0 } else { 0.0 },
            radius: border::radius(pane.radius),
        },
        ..container::Style::default()
    }
}

pub fn lit(palette: &Palette, status: button::Status, radius: f32, marked: bool) -> button::Style {
    if marked {
        strong(palette, status, radius)
    } else {
        quiet(palette, status, radius, false)
    }
}

pub fn boxed(palette: &Palette, status: button::Status, radius: f32) -> button::Style {
    let alpha = match status {
        button::Status::Hovered => 0.16,
        button::Status::Pressed => 0.22,
        button::Status::Active | button::Status::Disabled => 0.08,
    };
    button::Style {
        background: Some(fade(palette.text, alpha).into()),
        text_color: palette.text,
        border: border::rounded(radius),
        ..button::Style::default()
    }
}

pub fn card(palette: &Palette, radius: f32) -> container::Style {
    let area = Pane {
        area: iced::Rectangle::default(),
        radius,
        opacity: 0.86,
        has_border: true,
    };
    pane(palette, &area)
}

pub fn list(palette: &Palette, radius: f32) -> container::Style {
    container::Style {
        text_color: Some(palette.text),
        background: Some(palette.raised.into()),
        border: Border {
            color: fade(palette.text, 0.18),
            width: 1.0,
            radius: border::radius(radius),
        },
        shadow: Shadow {
            color: Color::from_rgba(0.0, 0.0, 0.0, 0.35),
            offset: Vector::new(0.0, 4.0),
            blur_radius: 18.0,
        },
        ..container::Style::default()
    }
}

pub fn circle(palette: &Palette, radius: f32) -> container::Style {
    container::Style {
        text_color: Some(palette.accent_text),
        background: Some(palette.accent.into()),
        border: border::rounded(radius),
        ..container::Style::default()
    }
}

pub fn field(palette: &Palette, radius: f32, wrong: bool, busy: bool) -> container::Style {
    container::Style {
        background: Some(fade(palette.background, if busy { 0.45 } else { 0.72 }).into()),
        border: Border {
            color: if wrong {
                palette.danger
            } else {
                fade(palette.accent, if busy { 0.35 } else { 0.85 })
            },
            width: 1.5,
            radius: border::radius(radius),
        },
        shadow: Shadow {
            color: Color::from_rgba(0.0, 0.0, 0.0, 0.25),
            offset: Vector::new(0.0, 2.0),
            blur_radius: 10.0,
        },
        ..container::Style::default()
    }
}

pub fn input(palette: &Palette) -> text_input::Style {
    text_input::Style {
        background: Color::TRANSPARENT.into(),
        border: Border::default(),
        icon: palette.muted,
        placeholder: fade(palette.muted, 0.85),
        value: palette.text,
        selection: fade(palette.accent, 0.4),
    }
}

pub fn strong(palette: &Palette, status: button::Status, radius: f32) -> button::Style {
    let background = match status {
        button::Status::Hovered => mix(palette.accent, palette.text, 0.2),
        button::Status::Pressed => mix(palette.accent, palette.background, 0.2),
        button::Status::Active => palette.accent,
        button::Status::Disabled => fade(palette.accent, 0.3),
    };
    button::Style {
        background: Some(background.into()),
        text_color: palette.accent_text,
        border: border::rounded(radius),
        ..button::Style::default()
    }
}

pub fn quiet(
    palette: &Palette,
    status: button::Status,
    radius: f32,
    marked: bool,
) -> button::Style {
    let alpha = match status {
        button::Status::Hovered => 0.16,
        button::Status::Pressed => 0.24,
        button::Status::Active | button::Status::Disabled => 0.0,
    };
    let (background, text_color) = if marked {
        (fade(palette.accent, 0.24 + alpha), palette.text)
    } else {
        (fade(palette.text, alpha), palette.text)
    };
    button::Style {
        background: Some(background.into()),
        text_color,
        border: border::rounded(radius),
        ..button::Style::default()
    }
}

pub fn key(palette: &Palette, status: button::Status, radius: f32, marked: bool) -> button::Style {
    let lit = match status {
        button::Status::Hovered => 0.08,
        button::Status::Pressed => 0.22,
        button::Status::Active | button::Status::Disabled => 0.0,
    };
    let base = if marked {
        mix(palette.raised, palette.accent, 0.4)
    } else {
        palette.raised
    };
    button::Style {
        background: Some(mix(base, palette.text, lit).into()),
        text_color: if status == button::Status::Disabled {
            palette.muted
        } else {
            palette.text
        },
        border: border::rounded(radius),
        ..button::Style::default()
    }
}

pub fn monitor(
    palette: &Palette,
    status: button::Status,
    radius: f32,
    selected: bool,
) -> button::Style {
    let lit = match status {
        button::Status::Hovered => 0.08,
        button::Status::Pressed => 0.14,
        button::Status::Active | button::Status::Disabled => 0.0,
    };
    let base = if selected {
        mix(palette.raised, palette.accent, 0.22)
    } else {
        palette.raised
    };
    button::Style {
        background: Some(mix(base, palette.text, lit).into()),
        text_color: palette.text,
        border: Border {
            color: if selected {
                palette.accent
            } else {
                fade(palette.text, 0.18)
            },
            width: if selected { 2.5 } else { 1.0 },
            radius: border::radius(radius),
        },
        ..button::Style::default()
    }
}

pub fn symbol(colour: Color) -> impl Fn(&Theme, svg::Status) -> svg::Style {
    move |_, _| svg::Style {
        color: Some(colour),
    }
}
