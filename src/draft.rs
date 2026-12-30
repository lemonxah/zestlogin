use crate::design::{Design, Tone};
use crate::own::{
    Align, Buttons, Hold, LEAST_FIELD, MOST_PANELS, MOST_TEXTS, Own, Panel, Place, Portrait, ROOM,
    Session, Text, Time, Weight,
};
use iced::{Point, Rectangle, Size, Vector};

const NEAR: f32 = 7.0;
const MOST_STEPS: usize = 200;
const LEAST: Size = Size::new(16.0, 12.0);

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Part {
    Password,
    Messages,
    Picture,
    Name,
    Users,
    Clock,
    SmallClock,
    Status,
    Session,
    Power,
    Keyboard,
    Panel(usize),
    Text(usize),
}

impl Part {
    pub const SINGLE: [Self; 11] = [
        Self::Password,
        Self::Messages,
        Self::Picture,
        Self::Name,
        Self::Users,
        Self::Clock,
        Self::SmallClock,
        Self::Status,
        Self::Session,
        Self::Power,
        Self::Keyboard,
    ];

    pub fn label(self) -> String {
        match self {
            Self::Password => "Password".into(),
            Self::Messages => "Messages".into(),
            Self::Picture => "Picture".into(),
            Self::Name => "Name".into(),
            Self::Users => "Other users".into(),
            Self::Clock => "Clock".into(),
            Self::SmallClock => "Small clock".into(),
            Self::Status => "Status buttons".into(),
            Self::Session => "Session".into(),
            Self::Power => "Power buttons".into(),
            Self::Keyboard => "Screen keyboard".into(),
            Self::Panel(at) => format!("Panel {}", at + 1),
            Self::Text(at) => format!("Text {}", at + 1),
        }
    }

    pub fn note(self) -> &'static str {
        match self {
            Self::Password => "Always shown.",
            Self::Messages => "Wrong password, Caps Lock and other messages.",
            Self::Picture => "The picture is as large as the shorter side.",
            Self::Name => "The name of the chosen user.",
            Self::Users => "Shown on the login screen when there is more than one user.",
            Self::Clock => "The time and the date.",
            Self::SmallClock => "Shown while the screen keyboard covers the clock.",
            Self::Status => "Battery, other user, speech, keyboard layout and screen keyboard.",
            Self::Session => "The desktop that starts after the login.",
            Self::Power => "Monitors, suspend, restart and shut down.",
            Self::Keyboard => "Where the screen keyboard opens.",
            Self::Panel(_) => {
                "Moving a panel also moves the parts on it. Hold Shift to move it alone."
            }
            Self::Text(_) => "Words of your own.",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Grip {
    Whole,
    Edges {
        left: bool,
        right: bool,
        top: bool,
        bottom: bool,
    },
}

impl Grip {
    pub const ALL: [(Self, f32, f32); 8] = [
        (Self::edges(true, false, true, false), 0.0, 0.0),
        (Self::edges(false, false, true, false), 0.5, 0.0),
        (Self::edges(false, true, true, false), 1.0, 0.0),
        (Self::edges(true, false, false, false), 0.0, 0.5),
        (Self::edges(false, true, false, false), 1.0, 0.5),
        (Self::edges(true, false, false, true), 0.0, 1.0),
        (Self::edges(false, false, false, true), 0.5, 1.0),
        (Self::edges(false, true, false, true), 1.0, 1.0),
    ];

    const fn edges(left: bool, right: bool, top: bool, bottom: bool) -> Self {
        Self::Edges {
            left,
            right,
            top,
            bottom,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Change {
    X(f32),
    Y(f32),
    Width(f32),
    Height(f32),
    Across(Hold),
    Down(Hold),
    Align(Align),
    Size(f32),
    DateSize(f32),
    Weight(Weight),
    TwoLines(bool),
    Names(bool),
    Pill(bool),
    Boxed(bool),
    Radius(f32),
    Opacity(f32),
    Border(bool),
    Colour(Tone),
    Words(String),
}

#[derive(Debug, Clone, PartialEq)]
struct Drag {
    grip: Grip,
    from: Point,
    before: Own,
    riders: Vec<Part>,
    has_moved: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Draft {
    pub own: Own,
    pub chosen: Option<Part>,
    pub guides: Vec<(Point, Point)>,
    past: Vec<Own>,
    next: Vec<Own>,
    saved: Own,
    last: Option<(Option<Part>, String)>,
    drag: Option<Drag>,
}

fn middle(room: Size, width: f32, height: f32) -> Place {
    let area = Rectangle::new(
        Point::new((room.width - width) / 2.0, (room.height - height) / 2.0),
        Size::new(width, height),
    );
    Place::held(area, room, (Hold::Middle, Hold::Middle))
}

impl Draft {
    pub fn new(own: Own) -> Self {
        Self {
            saved: own.clone(),
            own,
            chosen: None,
            guides: Vec::new(),
            past: Vec::new(),
            next: Vec::new(),
            last: None,
            drag: None,
        }
    }

    pub fn is_changed(&self) -> bool {
        self.own != self.saved
    }

    pub fn keep(&mut self) {
        self.saved = self.own.clone();
    }

    pub fn can_undo(&self) -> bool {
        !self.past.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.next.is_empty()
    }

    pub fn is_dragging(&self) -> bool {
        self.drag.is_some()
    }

    fn remember(&mut self, old: Own, what: Option<String>) {
        let last = what.map(|what| (self.chosen, what));
        let is_same = last.is_some() && last == self.last && self.next.is_empty();
        self.last = last;
        if !is_same {
            self.past.push(old);
            if self.past.len() > MOST_STEPS {
                self.past.remove(0);
            }
        }
        self.next.clear();
    }

    fn edit(&mut self, what: Option<&str>, change: impl FnOnce(&mut Own)) {
        let old = self.own.clone();
        change(&mut self.own);
        if self.own != old {
            self.remember(old, what.map(str::to_owned));
        }
        self.drop_the_missing();
    }

    fn drop_the_missing(&mut self) {
        if self.chosen.is_some_and(|part| self.place(part).is_none()) {
            self.chosen = None;
        }
    }

    pub fn undo(&mut self) {
        if let Some(old) = self.past.pop() {
            self.next.push(std::mem::replace(&mut self.own, old));
            self.last = None;
            self.drop_the_missing();
        }
    }

    pub fn redo(&mut self) {
        if let Some(new) = self.next.pop() {
            self.past.push(std::mem::replace(&mut self.own, new));
            self.last = None;
            self.drop_the_missing();
        }
    }

    pub fn start_from(&mut self, own: Own) {
        self.edit(None, |old| *old = own);
        self.chosen = None;
    }

    pub fn rename(&mut self, name: String) {
        let name = name
            .chars()
            .filter(|letter| !letter.is_control())
            .take(60)
            .collect();
        self.edit(Some("name of the layout"), |own| own.name = name);
    }

    pub fn set_upright(&mut self, upright: bool) {
        self.edit(None, |own| own.upright = upright);
    }

    pub fn parts(&self) -> Vec<Part> {
        let panels = (0..self.own.panels.len()).map(Part::Panel);
        let texts = (0..self.own.texts.len()).map(Part::Text);
        let single = Part::SINGLE.into_iter();
        let single = single.filter(|part| self.place(*part).is_some());
        panels.chain(single).chain(texts).collect()
    }

    pub fn place(&self, part: Part) -> Option<&Place> {
        let own = &self.own;
        match part {
            Part::Password => Some(&own.password.place),
            Part::Messages => own.messages.as_ref().map(|text| &text.place),
            Part::Picture => own.picture.as_ref().map(|picture| &picture.place),
            Part::Name => own.user.as_ref().map(|text| &text.place),
            Part::Users => own.users.as_ref().map(|users| &users.place),
            Part::Clock => own.clock.as_ref().map(|clock| &clock.place),
            Part::SmallClock => own.small_clock.as_ref().map(|text| &text.place),
            Part::Status => own.status.as_ref().map(|status| &status.place),
            Part::Session => own.session.as_ref().map(|session| &session.place),
            Part::Power => own.power.as_ref().map(|power| &power.place),
            Part::Keyboard => own.keyboard.as_ref().map(|keyboard| &keyboard.place),
            Part::Panel(at) => own.panels.get(at).map(|panel| &panel.place),
            Part::Text(at) => own.texts.get(at).map(|text| &text.place),
        }
    }

    pub fn area(&self, part: Part, room: Size) -> Option<Rectangle> {
        self.place(part).map(|place| place.on(room))
    }

    pub fn at(&self, point: Point, room: Size) -> Option<Part> {
        let size = |part: Part| {
            let area = self.area(part, room)?;
            area.contains(point)
                .then_some((part, area.width * area.height))
        };
        let hits = self.parts().into_iter().filter_map(size);
        hits.min_by(|one, other| one.1.total_cmp(&other.1))
            .map(|(part, _)| part)
    }

    pub fn grip_at(&self, point: Point, room: Size, reach: f32) -> Option<Grip> {
        let area = self.area(self.chosen?, room)?;
        Grip::ALL.into_iter().find_map(|(grip, across, down)| {
            let corner = Point::new(area.x + area.width * across, area.y + area.height * down);
            let far = point - corner;
            (far.x.abs() <= reach && far.y.abs() <= reach).then_some(grip)
        })
    }

    fn riders(&self, part: Part, room: Size) -> Vec<Part> {
        let (Part::Panel(_), Some(area)) = (part, self.area(part, room)) else {
            return Vec::new();
        };
        let rides = |other: &Part| {
            let place = self.area(*other, room);
            *other != part && place.is_some_and(|place| place.is_within(&area))
        };
        self.parts().into_iter().filter(rides).collect()
    }

    pub fn press(&mut self, point: Point, room: Size, reach: f32, alone: bool) {
        self.last = None;
        let grip = self.grip_at(point, room, reach);
        let holds_chosen = self
            .chosen
            .and_then(|part| self.area(part, room))
            .is_some_and(|area| area.contains(point));
        if grip.is_none() {
            let hit = self.at(point, room);
            let is_a_panel = matches!(self.chosen, Some(Part::Panel(_)));
            let hits_a_panel = matches!(hit, Some(Part::Panel(_)));
            if !holds_chosen || (is_a_panel && !hits_a_panel) {
                self.chosen = hit;
            }
        }
        let Some(chosen) = self.chosen else {
            return;
        };
        let grip = grip.unwrap_or(Grip::Whole);
        let riders = if grip == Grip::Whole && !alone {
            self.riders(chosen, room)
        } else {
            Vec::new()
        };
        self.drag = Some(Drag {
            grip,
            from: point,
            before: self.own.clone(),
            riders,
            has_moved: false,
        });
    }

    pub fn release(&mut self) {
        self.guides.clear();
        if let Some(drag) = self.drag.take()
            && drag.before != self.own
        {
            self.remember(drag.before, None);
        }
    }

    pub fn drag(&mut self, to: Point, room: Size, scale: f32, is_free: bool) {
        let (Some(drag), Some(chosen)) = (self.drag.take(), self.chosen) else {
            return;
        };
        let shift = to - drag.from;
        let is_small = shift.x.abs().max(shift.y.abs()) * scale < 3.0;
        if !drag.has_moved && is_small {
            self.drag = Some(drag);
            return;
        }
        let start = Self::new(drag.before.clone());
        let Some(old) = start.area(chosen, room) else {
            return;
        };
        let near = if is_free { 0.0 } else { NEAR / scale };
        let lines = self.lines(chosen, &drag.riders, room);
        self.guides.clear();
        let new = match drag.grip {
            Grip::Whole => {
                let area = old + shift;
                let x = snap(
                    &[area.x, area.center_x(), area.x + area.width],
                    &lines.0,
                    near,
                );
                let y = snap(
                    &[area.y, area.center_y(), area.y + area.height],
                    &lines.1,
                    near,
                );
                self.guide(x, y, room);
                let [x, y] = [x, y].map(|snapped| snapped.map_or(0.0, |(by, _)| by));
                area + Vector::new(x, y)
            }
            Grip::Edges {
                left,
                right,
                top,
                bottom,
            } => {
                let by = |is_held: bool, edge: f32, shift: f32, lines: &[f32]| {
                    if !is_held {
                        return (edge, None);
                    }
                    let snapped = snap(&[edge + shift], lines, near);
                    let by = snapped.map_or(0.0, |(by, _)| by);
                    (edge + shift + by, snapped)
                };
                let (x, one) = by(left, old.x, shift.x, &lines.0);
                let (x_end, two) = by(right, old.x + old.width, shift.x, &lines.0);
                let (y, three) = by(top, old.y, shift.y, &lines.1);
                let (y_end, four) = by(bottom, old.y + old.height, shift.y, &lines.1);
                self.guide(one.or(two), three.or(four), room);
                let x = if left { x.min(x_end - LEAST.width) } else { x };
                let y = if top { y.min(y_end - LEAST.height) } else { y };
                Rectangle {
                    x,
                    y,
                    width: (x_end - x).max(LEAST.width),
                    height: (y_end - y).max(LEAST.height),
                }
            }
        };
        self.own = drag.before.clone();
        self.put(chosen, new, room);
        let moved = Vector::new(new.x - old.x, new.y - old.y);
        for rider in &drag.riders {
            if let Some(area) = start.area(*rider, room) {
                self.put(*rider, area + moved, room);
            }
        }
        self.drag = Some(Drag {
            has_moved: true,
            ..drag
        });
    }

    fn guide(&mut self, x: Option<(f32, f32)>, y: Option<(f32, f32)>, room: Size) {
        let down = x.map(|(_, x)| (Point::new(x, 0.0), Point::new(x, room.height)));
        let across = y.map(|(_, y)| (Point::new(0.0, y), Point::new(room.width, y)));
        self.guides.extend(down.into_iter().chain(across));
    }

    fn lines(&self, chosen: Part, riders: &[Part], room: Size) -> (Vec<f32>, Vec<f32>) {
        let mut across = vec![0.0, room.width / 2.0, room.width];
        let mut down = vec![0.0, room.height / 2.0, room.height];
        let others = self.parts().into_iter();
        for part in others.filter(|part| *part != chosen && !riders.contains(part)) {
            if let Some(area) = self.area(part, room) {
                across.extend([area.x, area.center_x(), area.x + area.width]);
                down.extend([area.y, area.center_y(), area.y + area.height]);
            }
        }
        (across, down)
    }

    fn place_mut(&mut self, part: Part) -> Option<&mut Place> {
        let own = &mut self.own;
        match part {
            Part::Password => Some(&mut own.password.place),
            Part::Messages => own.messages.as_mut().map(|text| &mut text.place),
            Part::Picture => own.picture.as_mut().map(|picture| &mut picture.place),
            Part::Name => own.user.as_mut().map(|text| &mut text.place),
            Part::Users => own.users.as_mut().map(|users| &mut users.place),
            Part::Clock => own.clock.as_mut().map(|clock| &mut clock.place),
            Part::SmallClock => own.small_clock.as_mut().map(|text| &mut text.place),
            Part::Status => own.status.as_mut().map(|status| &mut status.place),
            Part::Session => own.session.as_mut().map(|session| &mut session.place),
            Part::Power => own.power.as_mut().map(|power| &mut power.place),
            Part::Keyboard => own.keyboard.as_mut().map(|keyboard| &mut keyboard.place),
            Part::Panel(at) => own.panels.get_mut(at).map(|panel| &mut panel.place),
            Part::Text(at) => own.texts.get_mut(at).map(|text| &mut text.place),
        }
    }

    fn put(&mut self, part: Part, area: Rectangle, room: Size) {
        let area = if part == Part::Password {
            inside(area, room)
        } else {
            area
        };
        if let Some(place) = self.place_mut(part) {
            *place = Place::held(area, room, place.holds());
        }
    }

    pub fn nudge(&mut self, by: Vector, room: Size) {
        let Some((part, area)) = self
            .chosen
            .and_then(|part| Some((part, self.area(part, room)?)))
        else {
            return;
        };
        let old = self.own.clone();
        self.put(part, area + by, room);
        self.remember(old, Some("nudge".into()));
    }

    pub fn show(&mut self, part: Part, is_shown: bool) {
        let text = |width, size| Text {
            place: middle(ROOM, width, 36.0),
            size: Some(size),
            ..Text::default()
        };
        let buttons = |width| Buttons {
            place: middle(ROOM, width, 48.0),
            ..Buttons::default()
        };
        self.edit(None, |own| match part {
            Part::Messages => own.messages = is_shown.then(|| text(440.0, 15.0)),
            Part::Picture => {
                own.picture = is_shown.then(|| Portrait {
                    place: middle(ROOM, 140.0, 140.0),
                });
            }
            Part::Name => own.user = is_shown.then(|| text(440.0, 27.0)),
            Part::Users => own.users = is_shown.then(|| buttons(300.0)),
            Part::Clock => {
                own.clock = is_shown.then(|| Time {
                    place: middle(ROOM, 620.0, 230.0),
                    ..Time::default()
                });
            }
            Part::SmallClock => own.small_clock = is_shown.then(|| text(360.0, 18.0)),
            Part::Status => own.status = is_shown.then(|| buttons(270.0)),
            Part::Session => {
                own.session = is_shown.then(|| Session {
                    place: middle(ROOM, 280.0, 56.0),
                    is_boxed: true,
                });
            }
            Part::Power => own.power = is_shown.then(|| buttons(190.0)),
            Part::Keyboard => {
                own.keyboard = is_shown.then(|| Portrait {
                    place: Place {
                        bottom: Some(34.0),
                        width: Some(880.0),
                        height: Some(311.0),
                        ..Place::default()
                    },
                });
            }
            Part::Password | Part::Panel(_) | Part::Text(_) => {}
        });
        self.chosen = is_shown.then_some(part).or(self.chosen);
        self.drop_the_missing();
    }

    pub fn add_panel(&mut self) {
        if self.own.panels.len() < MOST_PANELS {
            let panel = Panel {
                place: middle(ROOM, 480.0, 320.0),
                ..Panel::default()
            };
            self.edit(None, |own| own.panels.push(panel));
            self.chosen = Some(Part::Panel(self.own.panels.len() - 1));
        }
    }

    pub fn add_text(&mut self) {
        if self.own.texts.len() < MOST_TEXTS {
            let text = Text {
                text: "Text".into(),
                place: middle(ROOM, 480.0, 60.0),
                size: Some(32.0),
                ..Text::default()
            };
            self.edit(None, |own| own.texts.push(text));
            self.chosen = Some(Part::Text(self.own.texts.len() - 1));
        }
    }

    pub fn remove(&mut self) {
        match self.chosen {
            Some(Part::Password) | None => {}
            Some(Part::Panel(at)) => {
                self.edit(None, |own| {
                    own.panels.remove(at);
                });
                self.chosen = None;
            }
            Some(Part::Text(at)) => {
                self.edit(None, |own| {
                    own.texts.remove(at);
                });
                self.chosen = None;
            }
            Some(part) => self.show(part, false),
        }
    }

    pub fn raise(&mut self, is_up: bool) {
        let Some(Part::Panel(at)) = self.chosen else {
            return;
        };
        let last = self.own.panels.len() - 1;
        let to = if is_up {
            (at + 1).min(last)
        } else {
            at.saturating_sub(1)
        };
        self.edit(None, |own| own.panels.swap(at, to));
        self.chosen = Some(Part::Panel(to));
    }

    pub fn change(&mut self, change: Change, room: Size) {
        let Some(part) = self.chosen else {
            return;
        };
        let Some(area) = self.area(part, room) else {
            return;
        };
        let name = format!("{change:?}");
        let name = name.split('(').next().unwrap_or_default().to_owned();
        let old = self.own.clone();
        let holds = self.place(part).map(Place::holds);
        let (across, down) = holds.unwrap_or((Hold::Start, Hold::Start));
        let new = match change {
            Change::X(x) => Rectangle { x, ..area },
            Change::Y(y) => Rectangle { y, ..area },
            Change::Width(width) => Rectangle {
                width: width.max(LEAST.width),
                ..area
            },
            Change::Height(height) => Rectangle {
                height: height.max(LEAST.height),
                ..area
            },
            _ => area,
        };
        let holds = match change {
            Change::Across(hold) => (hold, down),
            Change::Down(hold) => (across, hold),
            _ => (across, down),
        };
        if new != area || holds != (across, down) {
            if let Some(place) = self.place_mut(part) {
                *place = Place::held(area, room, holds);
            }
            self.put(part, new, room);
        }
        self.dress(part, change);
        if self.own != old {
            self.remember(old, Some(name));
        }
    }

    fn dress(&mut self, part: Part, change: Change) {
        let own = &mut self.own;
        let text = match part {
            Part::Messages => own.messages.as_mut(),
            Part::Name => own.user.as_mut(),
            Part::SmallClock => own.small_clock.as_mut(),
            Part::Text(at) => own.texts.get_mut(at),
            _ => None,
        };
        let buttons = match part {
            Part::Users => own.users.as_mut(),
            Part::Status => own.status.as_mut(),
            Part::Power => own.power.as_mut(),
            _ => None,
        };
        let clock = own.clock.as_mut().filter(|_| part == Part::Clock);
        if let Some(text) = text {
            match change {
                Change::Align(align) => text.align = align,
                Change::Size(size) => text.size = Some(size),
                Change::Weight(weight) => text.weight = Some(weight),
                Change::Colour(colour) => text.colour = colour,
                Change::Words(words) => {
                    let words = words.chars().filter(|letter| !letter.is_control());
                    text.text = words.take(200).collect();
                }
                _ => {}
            }
        } else if let Some(buttons) = buttons {
            match change {
                Change::Align(align) => buttons.align = align,
                Change::Names(names) => buttons.names = names,
                _ => {}
            }
        } else if let Some(clock) = clock {
            match change {
                Change::Align(align) => clock.align = align,
                Change::Size(size) => clock.size = size,
                Change::DateSize(size) => clock.date_size = size,
                Change::Weight(weight) => clock.weight = weight,
                Change::TwoLines(two) => clock.two_lines = two,
                _ => {}
            }
        } else if let Part::Panel(at) = part
            && let Some(panel) = own.panels.get_mut(at)
        {
            match change {
                Change::Radius(radius) => panel.radius = radius,
                Change::Opacity(opacity) => panel.opacity = opacity,
                Change::Border(border) => panel.border = border,
                _ => {}
            }
        } else {
            match (part, change) {
                (Part::Password, Change::Pill(pill)) => own.password.pill = pill,
                (Part::Session, Change::Boxed(boxed)) => {
                    if let Some(session) = &mut own.session {
                        session.is_boxed = boxed;
                    }
                }
                _ => {}
            }
        }
    }

    pub fn finished(&self) -> Result<Own, String> {
        let mut own = self.own.clone();
        own.texts.retain(|text| !text.text.trim().is_empty());
        own.check()?;
        Ok(own)
    }

    pub fn first(folder_own: Option<Own>, design: Design) -> Self {
        Self::new(folder_own.unwrap_or_else(|| Own::from_design(design)))
    }
}

fn inside(area: Rectangle, room: Size) -> Rectangle {
    let width = area.width.max(LEAST_FIELD.width).min(room.width);
    let height = area.height.max(LEAST_FIELD.height).min(room.height);
    Rectangle {
        x: area.x.min(room.width - width).max(0.0),
        y: area.y.min(room.height - height).max(0.0),
        width,
        height,
    }
}

fn snap(edges: &[f32], lines: &[f32], near: f32) -> Option<(f32, f32)> {
    let gaps = edges
        .iter()
        .flat_map(|edge| lines.iter().map(move |line| (line - edge, *line)));
    gaps.filter(|(gap, _)| gap.abs() < near)
        .min_by(|one, other| one.0.abs().total_cmp(&other.0.abs()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn draft() -> Draft {
        Draft::new(Own::from_design(Design::Corners))
    }

    fn drag(draft: &mut Draft, from: Point, by: Vector, alone: bool) {
        draft.press(from, ROOM, 8.0, alone);
        draft.drag(from + by, ROOM, 1.0, true);
        draft.release();
    }

    #[test]
    fn a_part_is_moved_and_the_move_is_undone() {
        let mut draft = draft();
        let before = draft.own.clone();
        let old = draft.area(Part::Clock, ROOM).unwrap();
        drag(&mut draft, old.center(), Vector::new(120.0, 80.0), false);
        assert_eq!(draft.chosen, Some(Part::Clock));
        let new = draft.area(Part::Clock, ROOM).unwrap();
        assert_eq!(new, old + Vector::new(120.0, 80.0));
        assert!(draft.is_changed() && draft.can_undo());
        draft.undo();
        assert_eq!(draft.own, before);
        assert!(!draft.is_changed() && draft.can_redo());
        draft.redo();
        assert_eq!(draft.area(Part::Clock, ROOM), Some(new));
    }

    #[test]
    fn a_click_changes_nothing() {
        let mut draft = draft();
        let area = draft.area(Part::Password, ROOM).unwrap();
        drag(&mut draft, area.center(), Vector::new(1.0, 1.0), false);
        assert_eq!(draft.chosen, Some(Part::Password));
        assert!(!draft.is_changed() && !draft.can_undo());
        draft.press(Point::new(960.0, 300.0), ROOM, 8.0, false);
        assert_eq!(draft.chosen, None);
    }

    #[test]
    fn a_panel_takes_the_parts_on_it_along() {
        let on_a_panel = Point::new(60.0, 1040.0);
        for alone in [false, true] {
            let mut draft = draft();
            let old = draft.area(Part::Password, ROOM).unwrap();
            let part = draft.at(on_a_panel, ROOM).unwrap();
            assert!(matches!(part, Part::Panel(_)), "{part:?}");
            drag(&mut draft, on_a_panel, Vector::new(200.0, -100.0), alone);
            let by = if alone { 0.0 } else { 1.0 };
            let expected = old + Vector::new(200.0, -100.0) * by;
            assert_eq!(draft.area(Part::Password, ROOM), Some(expected));
        }
    }

    #[test]
    fn an_edge_is_pulled_and_stops_before_the_other() {
        let mut draft = draft();
        draft.chosen = Some(Part::Password);
        let old = draft.area(Part::Password, ROOM).unwrap();
        let edge = Point::new(old.x + old.width, old.center_y());
        drag(&mut draft, edge, Vector::new(100.0, 40.0), false);
        let wide = draft.area(Part::Password, ROOM).unwrap();
        assert_eq!((wide.width, wide.height), (old.width + 100.0, old.height));
        assert_eq!(wide.x, old.x);
        let edge = Point::new(wide.x, wide.center_y());
        drag(&mut draft, edge, Vector::new(5000.0, 0.0), false);
        let narrow = draft.area(Part::Password, ROOM).unwrap();
        assert_eq!(narrow.width, LEAST_FIELD.width);
        drag(
            &mut draft,
            narrow.center(),
            Vector::new(9000.0, -9000.0),
            false,
        );
        let corner = draft.area(Part::Password, ROOM).unwrap();
        assert_eq!((corner.x + corner.width, corner.y), (ROOM.width, 0.0));
        assert!(draft.finished().is_ok());
    }

    #[test]
    fn a_part_snaps_to_the_middle_and_shows_a_line() {
        let mut draft = draft();
        let area = draft.area(Part::Clock, ROOM).unwrap();
        draft.press(area.center(), ROOM, 8.0, false);
        draft.drag(Point::new(957.0, 543.0), ROOM, 1.0, false);
        let new = draft.area(Part::Clock, ROOM).unwrap();
        assert!((new.center_x() - 960.0).abs() <= 1.0, "{new:?}");
        assert!((new.center_y() - 540.0).abs() <= 1.0, "{new:?}");
        assert_eq!(draft.guides.len(), 2);
        draft.release();
        assert!(draft.guides.is_empty());
    }

    #[test]
    fn a_hold_does_not_move_a_part_but_keeps_it_on_other_screens() {
        let mut draft = draft();
        draft.chosen = Some(Part::Password);
        let old = draft.area(Part::Password, ROOM).unwrap();
        for across in Hold::ALL {
            for down in Hold::ALL {
                draft.change(Change::Across(across), ROOM);
                draft.change(Change::Down(down), ROOM);
                assert_eq!(draft.place(Part::Password).unwrap().holds(), (across, down));
                let new = draft.area(Part::Password, ROOM).unwrap();
                assert!((new.x - old.x).abs() <= 1.0 && (new.y - old.y).abs() <= 1.0);
            }
        }
        draft.change(Change::Across(Hold::End), ROOM);
        let wide = Size::new(2560.0, 1080.0);
        let there = draft.area(Part::Password, wide).unwrap();
        assert!((wide.width - there.x - (ROOM.width - old.x)).abs() <= 1.0);
    }

    #[test]
    fn steps_of_one_kind_are_undone_together() {
        let mut draft = draft();
        let before = draft.own.clone();
        draft.chosen = Some(Part::Clock);
        for size in 60..90 {
            draft.change(Change::Size(size as f32), ROOM);
        }
        draft.change(Change::Weight(Weight::Bold), ROOM);
        for _ in 0..5 {
            draft.nudge(Vector::new(1.0, 0.0), ROOM);
        }
        draft.undo();
        draft.undo();
        assert_eq!(draft.own.clock.as_ref().unwrap().size, 89.0);
        draft.undo();
        assert_eq!(draft.own, before);
        assert!(!draft.can_undo());
    }

    #[test]
    fn parts_are_added_and_removed_but_the_password_stays() {
        let mut draft = draft();
        for part in Part::SINGLE {
            draft.show(part, false);
            assert_eq!(draft.place(part).is_some(), part == Part::Password);
            draft.show(part, true);
            assert!(draft.place(part).is_some(), "{part:?}");
        }
        draft.chosen = Some(Part::Password);
        draft.remove();
        let panels = draft.own.panels.len();
        draft.add_panel();
        draft.raise(false);
        assert_eq!(draft.chosen, Some(Part::Panel(panels - 1)));
        draft.remove();
        assert_eq!((draft.own.panels.len(), draft.chosen), (panels, None));
        draft.add_text();
        draft.change(Change::Words(" ".into()), ROOM);
        assert!(draft.finished().unwrap().texts.is_empty());
        for _ in 0..40 {
            draft.add_panel();
            draft.add_text();
        }
        assert!(draft.finished().is_ok());
        assert_eq!(
            Own::parse(&draft.finished().unwrap().text().unwrap()),
            draft.finished()
        );
    }
}
