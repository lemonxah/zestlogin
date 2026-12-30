use crate::design::{
    self, Bar, Clock, Design, Line, Pane, Plan, Popup, Spread, Tone, Words, above, at, below, blank,
};
use iced::alignment::{Horizontal, Vertical};
use iced::font;
use iced::{Point, Rectangle, Size};
use serde::{Deserialize, Serialize};

pub const ROOM: Size = Size::new(1920.0, 1080.0);
pub const LEAST_FIELD: Size = Size::new(120.0, 30.0);
const LEAST: f32 = 0.5;
const MOST: f32 = 2.4;
const FARTHEST: f32 = 8000.0;
pub const MOST_PANELS: usize = 24;
pub const MOST_TEXTS: usize = 12;
const LONGEST_TEXT: usize = 200;
const NEAR_AN_EDGE: f32 = 0.38;

fn is_zero(number: &f32) -> bool {
    *number == 0.0
}

fn is_usual<T: Default + PartialEq>(value: &T) -> bool {
    *value == T::default()
}

#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields, rename_all = "kebab-case")]
pub struct Place {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub left: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub right: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub top: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bottom: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub width: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub height: Option<f32>,
    #[serde(skip_serializing_if = "is_zero")]
    pub x: f32,
    #[serde(skip_serializing_if = "is_zero")]
    pub y: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Align {
    Left,
    #[default]
    Centre,
    Right,
    Spread,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Weight {
    Light,
    #[default]
    Normal,
    Medium,
    Bold,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields, rename_all = "kebab-case")]
pub struct Panel {
    pub place: Place,
    pub radius: f32,
    pub opacity: f32,
    pub border: bool,
}

impl Default for Panel {
    fn default() -> Self {
        Self {
            place: Place::default(),
            radius: 24.0,
            opacity: 0.74,
            border: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields, rename_all = "kebab-case")]
pub struct Time {
    pub place: Place,
    pub align: Align,
    pub size: f32,
    pub date_size: f32,
    pub weight: Weight,
    pub two_lines: bool,
}

impl Default for Time {
    fn default() -> Self {
        Self {
            place: Place::default(),
            align: Align::Centre,
            size: 150.0,
            date_size: 24.0,
            weight: Weight::Medium,
            two_lines: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields, rename_all = "kebab-case")]
pub struct Portrait {
    pub place: Place,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields, rename_all = "kebab-case")]
pub struct Text {
    #[serde(skip_serializing_if = "String::is_empty")]
    pub text: String,
    pub place: Place,
    pub align: Align,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub size: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub weight: Option<Weight>,
    #[serde(skip_serializing_if = "is_usual")]
    pub colour: Tone,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields, rename_all = "kebab-case")]
pub struct Password {
    pub place: Place,
    #[serde(skip_serializing_if = "is_usual")]
    pub pill: bool,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields, rename_all = "kebab-case")]
pub struct Buttons {
    pub place: Place,
    pub align: Align,
    #[serde(skip_serializing_if = "is_usual")]
    pub names: bool,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields, rename_all = "kebab-case")]
pub struct Session {
    pub place: Place,
    #[serde(rename = "box", skip_serializing_if = "is_usual")]
    pub is_boxed: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields, rename_all = "kebab-case")]
pub struct Own {
    #[serde(skip_serializing_if = "String::is_empty")]
    pub name: String,
    pub least_width: f32,
    #[serde(skip_serializing_if = "is_usual")]
    pub upright: bool,
    pub password: Password,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub messages: Option<Text>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub picture: Option<Portrait>,
    #[serde(rename = "user-name", skip_serializing_if = "Option::is_none")]
    pub user: Option<Text>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub users: Option<Buttons>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub clock: Option<Time>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub small_clock: Option<Text>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status: Option<Buttons>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub session: Option<Session>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub power: Option<Buttons>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub keyboard: Option<Portrait>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub panels: Vec<Panel>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub texts: Vec<Text>,
}

impl Default for Own {
    fn default() -> Self {
        Self {
            name: String::new(),
            least_width: 1400.0,
            upright: false,
            password: Password::default(),
            messages: None,
            picture: None,
            user: None,
            users: None,
            clock: None,
            small_clock: None,
            status: None,
            session: None,
            power: None,
            keyboard: None,
            panels: Vec::new(),
            texts: Vec::new(),
        }
    }
}

impl Align {
    pub const ALL: [Self; 4] = [Self::Left, Self::Centre, Self::Right, Self::Spread];

    fn across(self) -> Horizontal {
        match self {
            Self::Left => Horizontal::Left,
            Self::Centre | Self::Spread => Horizontal::Center,
            Self::Right => Horizontal::Right,
        }
    }

    fn of(align: Horizontal) -> Self {
        match align {
            Horizontal::Left => Self::Left,
            Horizontal::Center => Self::Centre,
            Horizontal::Right => Self::Right,
        }
    }
}

impl Weight {
    pub const ALL: [Self; 4] = [Self::Light, Self::Normal, Self::Medium, Self::Bold];

    fn real(self) -> font::Weight {
        match self {
            Self::Light => font::Weight::Light,
            Self::Normal => font::Weight::Normal,
            Self::Medium => font::Weight::Medium,
            Self::Bold => font::Weight::Bold,
        }
    }

    fn of(weight: font::Weight) -> Self {
        match weight {
            font::Weight::Light => Self::Light,
            font::Weight::Medium => Self::Medium,
            font::Weight::Bold => Self::Bold,
            _ => Self::Normal,
        }
    }
}

fn along(
    start: Option<f32>,
    end: Option<f32>,
    size: Option<f32>,
    shift: f32,
    room: f32,
) -> [f32; 2] {
    let size = size.unwrap_or_default();
    match (start, end) {
        (Some(start), Some(end)) => [start, (room - start - end).max(0.0)],
        (Some(start), None) => [start, size],
        (None, Some(end)) => [room - end - size, size],
        (None, None) => [(room - size) / 2.0 + shift, size],
    }
}

fn held(
    start: f32,
    size: f32,
    room: f32,
    holder: Option<(f32, f32)>,
) -> (Option<f32>, Option<f32>, f32) {
    let end = room - start - size;
    let (from, length) = holder.unwrap_or((start, size));
    let middle = (from + length / 2.0) / room;
    if holder.is_none() && start < room * 0.06 && end < room * 0.06 {
        (Some(start), Some(end), 0.0)
    } else if middle < NEAR_AN_EDGE {
        (Some(start), None, 0.0)
    } else if middle > 1.0 - NEAR_AN_EDGE {
        (None, Some(end), 0.0)
    } else {
        (None, None, start + size / 2.0 - room / 2.0)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hold {
    Start,
    Middle,
    End,
    Both,
}

impl Hold {
    pub const ALL: [Self; 4] = [Self::Start, Self::Middle, Self::End, Self::Both];

    fn of(start: Option<f32>, end: Option<f32>) -> Self {
        match (start, end) {
            (Some(_), Some(_)) => Self::Both,
            (Some(_), None) => Self::Start,
            (None, Some(_)) => Self::End,
            (None, None) => Self::Middle,
        }
    }

    fn parts(self, start: f32, size: f32, room: f32) -> ([Option<f32>; 3], f32) {
        let end = (room - start - size).round();
        let middle = (start + size / 2.0 - room / 2.0).round();
        let (start, size) = (start.round(), size.round());
        match self {
            Self::Start => ([Some(start), None, Some(size)], 0.0),
            Self::Middle => ([None, None, Some(size)], middle),
            Self::End => ([None, Some(end), Some(size)], 0.0),
            Self::Both => ([Some(start), Some(end), None], 0.0),
        }
    }
}

impl Place {
    pub fn holds(&self) -> (Hold, Hold) {
        (
            Hold::of(self.left, self.right),
            Hold::of(self.top, self.bottom),
        )
    }

    pub fn held(area: Rectangle, room: Size, (across, down): (Hold, Hold)) -> Self {
        let ([left, right, width], x) = across.parts(area.x, area.width, room.width);
        let ([top, bottom, height], y) = down.parts(area.y, area.height, room.height);
        Self {
            left,
            right,
            top,
            bottom,
            width,
            height,
            x,
            y,
        }
    }

    pub fn on(&self, room: Size) -> Rectangle {
        let [x, width] = along(self.left, self.right, self.width, self.x, room.width);
        let [y, height] = along(self.top, self.bottom, self.height, self.y, room.height);
        at(x, y, width, height)
    }

    pub fn of(area: Rectangle, holder: Option<Rectangle>) -> Self {
        let across = holder.map(|holder| (holder.x, holder.width));
        let down = holder.map(|holder| (holder.y, holder.height));
        let (left, right, x) = held(area.x, area.width, ROOM.width, across);
        let (top, bottom, y) = held(area.y, area.height, ROOM.height, down);
        Self {
            left: left.map(f32::round),
            right: right.map(f32::round),
            top: top.map(f32::round),
            bottom: bottom.map(f32::round),
            width: (left.is_none() || right.is_none()).then(|| area.width.round()),
            height: (top.is_none() || bottom.is_none()).then(|| area.height.round()),
            x: x.round(),
            y: y.round(),
        }
    }

    fn check(&self, what: &str) -> Result<(), String> {
        let numbers = [
            self.left,
            self.right,
            self.top,
            self.bottom,
            self.width,
            self.height,
        ];
        let numbers = numbers.into_iter().flatten().chain([self.x, self.y]);
        for number in numbers {
            if !number.is_finite() || number.abs() > FARTHEST {
                return Err(format!("{what}: {number} is too far away"));
            }
        }
        if self.width.is_none() && (self.left.is_none() || self.right.is_none()) {
            return Err(format!("{what} needs a width, or left and right"));
        }
        if self.height.is_none() && (self.top.is_none() || self.bottom.is_none()) {
            return Err(format!("{what} needs a height, or top and bottom"));
        }
        Ok(())
    }
}

fn check_size(what: &str, size: Option<f32>) -> Result<(), String> {
    match size {
        Some(size) if !(6.0..=900.0).contains(&size) => {
            Err(format!("{what}: the size {size} is not between 6 and 900"))
        }
        _ => Ok(()),
    }
}

impl Own {
    pub fn parse(text: &str) -> Result<Self, String> {
        let own: Self = toml::from_str(text).map_err(|error| error.to_string())?;
        own.check()?;
        Ok(own)
    }

    pub fn text(&self) -> Result<String, String> {
        toml::to_string(self).map_err(|error| error.to_string())
    }

    fn places(&self) -> Vec<(&'static str, &Place)> {
        let texts = [
            ("messages", &self.messages),
            ("user-name", &self.user),
            ("small-clock", &self.small_clock),
        ];
        let buttons = [
            ("users", &self.users),
            ("status", &self.status),
            ("power", &self.power),
        ];
        let pictures = [("picture", &self.picture), ("keyboard", &self.keyboard)];
        let mut places = vec![("password", &self.password.place)];
        places.extend(
            texts
                .iter()
                .filter_map(|(what, text)| Some((*what, &text.as_ref()?.place))),
        );
        places.extend(
            buttons
                .iter()
                .filter_map(|(what, bar)| Some((*what, &bar.as_ref()?.place))),
        );
        places.extend(
            pictures
                .iter()
                .filter_map(|(what, one)| Some((*what, &one.as_ref()?.place))),
        );
        places.extend(self.clock.iter().map(|clock| ("clock", &clock.place)));
        places.extend(
            self.session
                .iter()
                .map(|session| ("session", &session.place)),
        );
        places.extend(self.panels.iter().map(|panel| ("panels", &panel.place)));
        places.extend(self.texts.iter().map(|text| ("texts", &text.place)));
        places
    }

    pub fn check(&self) -> Result<(), String> {
        for (what, place) in self.places() {
            place.check(what)?;
        }
        if self.panels.len() > MOST_PANELS || self.texts.len() > MOST_TEXTS {
            return Err(format!(
                "there can be {MOST_PANELS} panels and {MOST_TEXTS} texts"
            ));
        }
        if self.name.chars().count() > 60 {
            return Err("name is longer than 60 letters".into());
        }
        if !(400.0..=6000.0).contains(&self.least_width) {
            return Err("least-width is not between 400 and 6000".into());
        }
        for panel in &self.panels {
            if !(0.0..=1.0).contains(&panel.opacity) || !(0.0..=1000.0).contains(&panel.radius) {
                return Err("panels: opacity goes from 0 to 1 and radius from 0 to 1000".into());
            }
        }
        for text in &self.texts {
            if text.text.trim().is_empty() || text.text.chars().count() > LONGEST_TEXT {
                return Err(format!("texts: a text has 1 to {LONGEST_TEXT} letters"));
            }
        }
        let texts = [&self.messages, &self.user, &self.small_clock];
        for text in texts.into_iter().flatten().chain(&self.texts) {
            check_size("a text", text.size)?;
        }
        if let Some(clock) = &self.clock {
            check_size("clock", Some(clock.size))?;
            check_size("clock", Some(clock.date_size))?;
        }
        let field = self.password.place.on(ROOM);
        if !is_usable(field, ROOM) {
            return Err(format!(
                "password is not whole on the screen or smaller than {} x {}",
                LEAST_FIELD.width, LEAST_FIELD.height
            ));
        }
        Ok(())
    }

    pub fn frame(&self, window: Size) -> Option<(Size, f32)> {
        if window.width < window.height && !self.upright {
            return None;
        }
        let unit = (window.height / ROOM.height)
            .min(window.width / self.least_width)
            .clamp(LEAST, MOST);
        let room = Size::new(window.width / unit, window.height / unit);
        is_usable(self.password.place.on(room), room).then_some((room, unit))
    }

    fn panes(&self, room: Size, content: design::Content) -> Vec<Pane> {
        let is_empty = |what: &str| match what {
            "users" => content.users < 2,
            "status" => !content.has_status(),
            "power" => content.tools == 0,
            _ => false,
        };
        let parts = self.places().into_iter();
        let parts = parts.filter(|(what, _)| !["panels", "keyboard", "small-clock"].contains(what));
        let (empty, shown): (Vec<_>, Vec<_>) = parts
            .map(|(what, place)| (is_empty(what), place.on(room).center()))
            .partition(|(is_empty, _)| *is_empty);
        let holds = |area: Rectangle, parts: &[(bool, Point)]| {
            parts.iter().any(|(_, middle)| area.contains(*middle))
        };
        let panes = self.panels.iter().map(|panel| panel.pane(room));
        panes
            .filter(|pane| !holds(pane.area, &empty) || holds(pane.area, &shown))
            .collect()
    }

    pub fn plan(&self, window: Size, content: design::Content) -> Option<Plan> {
        let (room, unit) = self.frame(window)?;
        let field = self.password.place.on(room);
        let mut plan = blank();
        plan.panes = self.panes(room, content);
        plan.field = field;
        plan.is_pill = self.password.pill;
        plan.notes = self.messages.as_ref().map_or_else(
            || Line {
                area: at(
                    field.x,
                    field.y + field.height + 8.0,
                    field.width,
                    design::NOTES,
                ),
                align: Horizontal::Center,
                size: 15.0,
            },
            |text| text.line(room, 15.0),
        );
        if let Some(picture) = &self.picture {
            let area = picture.place.on(room);
            let side = area.width.min(area.height);
            let (x, y) = (area.center_x() - side / 2.0, area.center_y() - side / 2.0);
            plan.face = at(x, y, side, side);
        }
        plan.name.area = Rectangle::default();
        if let Some(name) = &self.user {
            plan.name = name.line(room, 27.0);
        }
        let users = self.users.as_ref().filter(|_| content.users > 1);
        plan.others = users.map(|users| users.bar(room));
        plan.clock.size = 0.0;
        if let Some(clock) = &self.clock {
            plan.clock = clock.real(room);
            plan.clock.is_bare = !plan.is_on_a_pane(plan.clock.area);
        }
        plan.small_clock = self.small_clock.as_ref().map(|text| text.line(room, 18.0));
        if let Some(status) = &self.status {
            plan.status = status.bar(room);
        }
        if let Some(power) = &self.power {
            plan.tools = power.bar(room);
            plan.question = popup(plan.tools.area, 420.0, room);
        } else {
            plan.question = popup(plan.field, 420.0, room);
        }
        if let Some(session) = &self.session {
            plan.session = session.place.on(room);
            plan.is_boxed = session.is_boxed;
            plan.list = popup(plan.session, plan.session.width.max(260.0), room);
        }
        let usual = Place {
            bottom: Some(34.0),
            width: Some(880.0),
            height: Some(311.0),
            ..Place::default()
        };
        let keyboard = self
            .keyboard
            .as_ref()
            .map_or(usual, |keyboard| keyboard.place);
        plan.board = keyboard.on(room);
        plan.texts = self.texts.iter().map(|text| text.words(room)).collect();
        Some(plan.scaled(Design::Classic, unit))
    }

    pub fn from_design(design: Design) -> Self {
        let content = design::Content {
            users: 4,
            tools: 4,
            buttons: 3,
            has_battery: true,
            has_keys: true,
        };
        let plan = Plan::of(design, ROOM, content);
        let holder = |area: Rectangle| {
            let middle = area.center();
            let holds = |pane: &&Pane| pane.area.contains(middle);
            plan.panes.iter().find(holds).map(|pane| pane.area)
        };
        let place = |area: Rectangle| Place::of(area, holder(area));
        let text = |line: &Line| Text {
            place: place(line.area),
            align: Align::of(line.align),
            size: Some(line.size),
            ..Text::default()
        };
        let buttons = |bar: &Bar| Buttons {
            place: place(bar.area),
            align: match bar.spread {
                Spread::Close(align) => Align::of(align),
                Spread::Even | Spread::Named => Align::Spread,
            },
            names: bar.spread == Spread::Named,
        };
        let is_shown = |area: Rectangle| area.width > 1.0 && area.height > 1.0;
        let panel = |pane: &Pane| Panel {
            place: Place::of(pane.area, None),
            radius: pane.radius.round(),
            opacity: pane.opacity,
            border: pane.has_border,
        };
        Self {
            name: format!("My {}", design.label().to_lowercase()),
            password: Password {
                place: place(plan.field),
                pill: plan.is_pill,
            },
            messages: Some(text(&plan.notes)),
            picture: is_shown(plan.face).then(|| Portrait {
                place: place(plan.face),
            }),
            user: Some(text(&plan.name)),
            users: plan.others.as_ref().map(buttons),
            clock: Some(Time {
                place: place(plan.clock.area),
                align: Align::of(plan.clock.align),
                size: plan.clock.size.round(),
                date_size: plan.clock.date.round(),
                weight: Weight::of(plan.clock.weight),
                two_lines: plan.clock.is_split,
            }),
            small_clock: plan.small_clock.as_ref().map(text),
            status: Some(buttons(&plan.status)),
            session: Some(Session {
                place: place(plan.session),
                is_boxed: plan.is_boxed,
            }),
            power: Some(buttons(&plan.tools)),
            keyboard: Some(Portrait {
                place: place(plan.board),
            }),
            panels: plan.panes.iter().map(panel).collect(),
            ..Self::default()
        }
    }
}

fn is_usable(field: Rectangle, room: Size) -> bool {
    field.width >= LEAST_FIELD.width
        && field.height >= LEAST_FIELD.height
        && field.x >= 0.0
        && field.y >= 0.0
        && field.x + field.width <= room.width
        && field.y + field.height <= room.height
}

fn popup(area: Rectangle, width: f32, room: Size) -> Popup {
    let align = if area.center_x() < room.width / 2.0 {
        Horizontal::Left
    } else {
        Horizontal::Right
    };
    let is_low = area.center_y() > room.height / 2.0;
    let mut popup = if is_low {
        above(area, width, align)
    } else {
        below(area, width, align, room.height)
    };
    let last = (room.width - popup.area.width).max(0.0);
    popup.area.x = popup.area.x.clamp(0.0, last);
    popup.down = if is_low {
        Vertical::Bottom
    } else {
        Vertical::Top
    };
    popup
}

impl Panel {
    fn pane(&self, room: Size) -> Pane {
        Pane {
            area: self.place.on(room),
            radius: self.radius,
            opacity: self.opacity,
            has_border: self.border,
        }
    }
}

impl Text {
    fn line(&self, room: Size, usual: f32) -> Line {
        Line {
            area: self.place.on(room),
            align: self.align.across(),
            size: self.size.unwrap_or(usual),
        }
    }

    fn words(&self, room: Size) -> Words {
        Words {
            text: self.text.clone(),
            line: self.line(room, 20.0),
            weight: self.weight.unwrap_or_default().real(),
            tone: self.colour,
        }
    }
}

impl Buttons {
    fn bar(&self, room: Size) -> Bar {
        Bar {
            area: self.place.on(room),
            spread: match (self.names, self.align) {
                (true, _) => Spread::Named,
                (false, Align::Spread) => Spread::Even,
                (false, align) => Spread::Close(align.across()),
            },
        }
    }
}

impl Time {
    fn real(&self, room: Size) -> Clock {
        Clock {
            area: self.place.on(room),
            align: self.align.across(),
            size: self.size,
            date: self.date_size,
            weight: self.weight.real(),
            is_split: self.two_lines,
            is_bare: true,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::design::Content;

    const CONTENT: Content = Content {
        users: 4,
        tools: 4,
        buttons: 3,
        has_battery: true,
        has_keys: true,
    };

    fn near(one: Rectangle, other: Rectangle) -> bool {
        let sides = [
            one.x - other.x,
            one.y - other.y,
            one.width - other.width,
            one.height - other.height,
        ];
        sides.into_iter().all(|side| side.abs() <= 1.0)
    }

    #[test]
    fn a_copy_of_every_design_looks_the_same_and_can_be_read() {
        for design in Design::ALL {
            let own = Own::from_design(design);
            let text = own.text().unwrap();
            let read = Own::parse(&text).unwrap_or_else(|error| panic!("{error}\n{text}"));
            assert_eq!(read, own);
            let copy = read.plan(ROOM, CONTENT).unwrap();
            let plan = Plan::of(design, ROOM, CONTENT);
            let name = design.name();
            assert_eq!(copy.panes.len(), plan.panes.len(), "{name}");
            for (one, other) in copy.panes.iter().zip(&plan.panes) {
                assert!(near(one.area, other.area), "{name}: {one:?} {other:?}");
            }
            for (part, one, other) in [
                ("clock", copy.clock.area, plan.clock.area),
                ("face", copy.face, plan.face),
                ("name", copy.name.area, plan.name.area),
                ("field", copy.field, plan.field),
                ("notes", copy.notes.area, plan.notes.area),
                ("status", copy.status.area, plan.status.area),
                ("session", copy.session, plan.session),
                ("tools", copy.tools.area, plan.tools.area),
                ("board", copy.board, plan.board),
            ] {
                assert!(near(one, other), "{name}: {part} {one:?} {other:?}");
            }
            assert_eq!(copy.clock.is_bare, plan.clock.is_bare, "{name}");
            assert_eq!(copy.status.spread, plan.status.spread, "{name}");
        }
    }

    #[test]
    fn a_place_holds_on_to_its_edges() {
        let small = Size::new(1400.0, 1000.0);
        let read = |text: &str| toml::from_str::<Place>(text).unwrap().on(small);
        assert_eq!(
            read("left = 10\ntop = 20\nwidth = 100\nheight = 50"),
            at(10.0, 20.0, 100.0, 50.0)
        );
        assert_eq!(
            read("right = 10\nbottom = 20\nwidth = 100\nheight = 50"),
            at(1290.0, 930.0, 100.0, 50.0)
        );
        assert_eq!(
            read("left = 10\nright = 10\ntop = 5\nbottom = 5"),
            at(10.0, 5.0, 1380.0, 990.0)
        );
        assert_eq!(
            read("width = 100\nheight = 50\nx = 30"),
            at(680.0, 475.0, 100.0, 50.0)
        );
    }

    #[test]
    fn mistakes_are_named() {
        let field = "[password]\nplace = { width = 400, height = 56 }\n";
        assert!(Own::parse(field).is_ok());
        for (text, part) in [
            ("", "password"),
            ("[password]\nplace = { width = 400 }\n", "height"),
            (
                "[password]\nplace = { width = 40, height = 20 }\n",
                "smaller",
            ),
            (
                "[password]\nplace = { left = -200, width = 400, height = 56 }\n",
                "screen",
            ),
            (&format!("{field}[clokc]\n"), "clokc"),
            (
                &format!("{field}[clock]\nplace = {{ width = 1, height = 1 }}\nsize = 5000\n"),
                "5000",
            ),
            (
                &format!("{field}[[texts]]\nplace = {{ width = 1, height = 1 }}\n"),
                "letters",
            ),
            (
                &format!("{field}[[panels]]\nplace = {{ width = 1, height = 1 }}\nopacity = 7\n"),
                "opacity",
            ),
            (
                &format!("{field}[clock]\nplace = {{ left = nan, width = 1, height = 1 }}\n"),
                "NaN",
            ),
        ] {
            let error = Own::parse(text).unwrap_err();
            assert!(error.contains(part), "{text}: {error}");
        }
    }

    #[test]
    fn a_field_that_leaves_a_small_screen_gives_no_plan() {
        let text =
            "least-width = 400\n[password]\nplace = { left = 1500, width = 400, height = 56 }\n";
        let own = Own::parse(text).unwrap();
        assert!(own.plan(ROOM, CONTENT).is_some());
        assert!(own.plan(Size::new(1280.0, 1024.0), CONTENT).is_none());
        assert!(own.plan(Size::new(1080.0, 1920.0), CONTENT).is_none());
    }

    #[test]
    fn the_example_in_the_readme_is_a_layout() {
        let readme = include_str!("../README.md");
        let start = readme.find("name = \"Workshop\"").unwrap();
        let text = readme[start..].split("```").next().unwrap();
        let own = Own::parse(text).unwrap();
        assert_eq!((own.panels.len(), own.texts.len()), (1, 1));
        let field = own.plan(ROOM, CONTENT).unwrap().field;
        assert_eq!(field, at(80.0, 934.0, 460.0, 56.0));
    }
}
