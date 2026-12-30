use crate::config::Config;
use crate::design::{Clock, Content, Plan};
use crate::look::Shape;
use iced::alignment::Horizontal;
use iced::{Rectangle, Size};
use serde::Serialize;

pub const SCREEN: Size = Size::new(1920.0, 1080.0);
const DIGITS: f32 = 1.16;

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Drawn {
    pub kind: &'static str,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub align: &'static str,
    pub radius: f32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lines: Option<u8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub opacity: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
}

fn part(kind: &'static str, area: Rectangle) -> Drawn {
    let round = |number: f32| (number * 10_000.0).round() / 10_000.0;
    let left = area.x.clamp(0.0, SCREEN.width);
    let top = area.y.clamp(0.0, SCREEN.height);
    let right = (area.x + area.width).clamp(left, SCREEN.width);
    let bottom = (area.y + area.height).clamp(top, SCREEN.height);
    Drawn {
        kind,
        x: round(left / SCREEN.width),
        y: round(top / SCREEN.height),
        width: round((right - left) / SCREEN.width),
        height: round((bottom - top) / SCREEN.height),
        align: "centre",
        radius: 0.0,
        lines: None,
        opacity: None,
        text: None,
    }
}

impl Drawn {
    fn aligned(self, align: Horizontal) -> Self {
        let align = match align {
            Horizontal::Left => "left",
            Horizontal::Center => "centre",
            Horizontal::Right => "right",
        };
        Self { align, ..self }
    }

    fn rounded(self, radius: f32) -> Self {
        let radius = (radius / SCREEN.height * 10_000.0).round() / 10_000.0;
        Self { radius, ..self }
    }
}

fn clock(clock: &Clock, unit: f32) -> [Drawn; 2] {
    let area = clock.area;
    let gap = 10.0 * unit;
    let date = clock.date * 1.3;
    let free = (area.height - date - gap).max(1.0);
    let (time, gap) = if clock.is_split {
        let size = clock.size.min(free / 1.56).min(area.width / DIGITS);
        (size * 1.56, gap * 2.0)
    } else {
        (clock.size.min(free), gap)
    };
    let whole = time + gap + date;
    let top = if clock.is_bare && !clock.is_split {
        area.y
    } else {
        area.y + (area.height - whole).max(0.0) / 2.0
    };
    let line = |y, height| Rectangle { y, height, ..area };
    let lines = if clock.is_split { 2 } else { 1 };
    [
        Drawn {
            lines: Some(lines),
            ..part("clock", line(top, time)).aligned(clock.align)
        },
        part("date", line(top + time + gap, date)).aligned(if clock.is_split {
            Horizontal::Left
        } else {
            clock.align
        }),
    ]
}

pub fn of(plan: &Plan) -> Vec<Drawn> {
    let mut all: Vec<Drawn> = plan
        .panes
        .iter()
        .map(|pane| Drawn {
            opacity: Some(pane.opacity),
            ..part("pane", pane.area).rounded(pane.radius)
        })
        .collect();
    if plan.clock.size > 0.0 {
        all.extend(clock(&plan.clock, plan.unit));
    }
    all.push(part("face", plan.face).rounded(plan.face.height / 2.0));
    all.push(part("name", plan.name.area).aligned(plan.name.align));
    let round = if plan.is_pill { 0.5 } else { 0.23 };
    all.push(part("field", plan.field).rounded(plan.field.height * round));
    all.push(part("note", plan.notes.area).aligned(plan.notes.align));
    let mut bar = |kind, bar: &crate::design::Bar| {
        let align = match bar.spread {
            crate::design::Spread::Close(align) => align,
            _ => Horizontal::Center,
        };
        all.push(part(kind, bar.area).aligned(align));
    };
    if let Some(others) = &plan.others {
        bar("users", others);
    }
    bar("status", &plan.status);
    bar("tools", &plan.tools);
    all.push(part("session", plan.session).aligned(Horizontal::Left));
    all.extend(plan.texts.iter().map(|words| Drawn {
        text: Some(words.text.clone()),
        ..part("text", words.line.area).aligned(words.line.align)
    }));
    all.retain(|drawn| drawn.width > 0.0 && drawn.height > 0.0);
    all
}

pub fn content(config: &Config, users: usize, locks: bool) -> Content {
    let powers = if locks {
        &config.lock_power_buttons
    } else {
        &config.power_buttons
    };
    Content {
        users: if locks { 1 } else { users.max(1) },
        tools: powers.len() + 1,
        buttons: if locks { 2 } else { 3 },
        has_battery: false,
        has_keys: true,
    }
}

pub fn shape(shape: &Shape, config: &Config, users: usize, locks: bool) -> Vec<Drawn> {
    of(&shape.plan(SCREEN, content(config, users, locks)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::design::Design;
    use crate::own::Own;

    #[test]
    fn every_design_has_a_drawing_that_fits_the_screen() {
        let config = Config::default();
        for design in Design::ALL {
            for locks in [false, true] {
                let known = shape(&design.into(), &config, 3, locks);
                let name = design.name();
                let has = |kind| known.iter().any(|drawn| drawn.kind == kind);
                for kind in ["pane", "clock", "date", "face", "name", "field", "session"] {
                    assert!(has(kind), "{name}: {kind}");
                }
                assert_eq!(has("users"), !locks, "{name}");
                for drawn in &known {
                    let (right, bottom) = (drawn.x + drawn.width, drawn.y + drawn.height);
                    assert!(right <= 1.001 && bottom <= 1.001, "{name}: {drawn:?}");
                }
                let own = Shape::Own(Own::from_design(design).into());
                assert_eq!(shape(&own, &config, 3, locks).len(), known.len(), "{name}");
            }
        }
        let big = shape(&Design::BigClock.into(), &config, 1, true);
        let clock = big.iter().find(|drawn| drawn.kind == "clock").unwrap();
        assert_eq!(clock.lines, Some(2));
        assert!(clock.height > 0.6, "{clock:?}");
    }
}
