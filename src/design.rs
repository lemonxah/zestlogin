use iced::alignment::{Horizontal, Vertical};
use iced::font::Weight;
use iced::{Point, Rectangle, Size};
use serde::{Deserialize, Serialize};

pub const FACE: f32 = 44.0;
pub const TOOL: f32 = 42.0;
pub const NOTES: f32 = 67.0;
pub const FACE_ROOM: f32 = FACE + 8.0;
pub const APART: f32 = 6.0;

const LEVEL: f32 = 79.0;
const KEYS: f32 = 48.0;
const NEAR: f32 = 2.0;
const MARGIN: f32 = 34.0;
const BAR: f32 = 62.0;
const GAP: f32 = 16.0;
const FIELD: f32 = 56.0;
const NAME: f32 = 36.0;
const OTHERS: f32 = FACE_ROOM + 14.0;
const BOARD: Size = Size::new(880.0, 311.0);
const LIST: f32 = 460.0;
const LEAST: f32 = 0.7;
const MOST: f32 = 2.4;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Design {
    #[default]
    Classic,
    Centre,
    SidePanel,
    Dock,
    Tiles,
    Corners,
    BigClock,
}

impl Design {
    pub const ALL: [Self; 7] = [
        Self::Classic,
        Self::Centre,
        Self::SidePanel,
        Self::Dock,
        Self::Tiles,
        Self::Corners,
        Self::BigClock,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Classic => "classic",
            Self::Centre => "centre",
            Self::SidePanel => "side-panel",
            Self::Dock => "dock",
            Self::Tiles => "tiles",
            Self::Corners => "corners",
            Self::BigClock => "big-clock",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Classic => "Classic",
            Self::Centre => "Centre",
            Self::SidePanel => "Side panel",
            Self::Dock => "Dock",
            Self::Tiles => "Tiles",
            Self::Corners => "Corners",
            Self::BigClock => "Big clock",
        }
    }

    pub fn named(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|design| design.name() == name)
    }

    fn room(self) -> f32 {
        match self {
            Self::Classic => 0.0,
            Self::Centre => 600.0,
            Self::SidePanel => 1240.0,
            Self::Dock | Self::Tiles | Self::Corners | Self::BigClock => 1400.0,
        }
    }

    pub fn fitting(self, window: Size) -> Self {
        let is_narrow = window.width < window.height || window.width < self.room() * LEAST;
        match self {
            Self::Classic | Self::Centre => self,
            _ if is_narrow => Self::Centre,
            _ => self,
        }
    }

    pub fn unit(self, window: Size) -> f32 {
        let high = window.height / 1080.0;
        let wide = if self == Self::Classic {
            high
        } else {
            window.width / self.room()
        };
        high.min(wide).clamp(LEAST, MOST)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Content {
    pub users: usize,
    pub tools: usize,
    pub buttons: usize,
    pub has_battery: bool,
    pub has_keys: bool,
}

impl Content {
    fn status(self) -> f32 {
        let buttons = self.buttons as f32;
        let mut parts = buttons;
        let mut width = buttons * TOOL;
        for (is_there, room) in [(self.has_battery, LEVEL), (self.has_keys, KEYS)] {
            if is_there {
                width += room;
                parts += 1.0;
            }
        }
        width + NEAR * (parts - 1.0).max(0.0)
    }

    pub fn has_status(self) -> bool {
        self.buttons > 0 || self.has_battery || self.has_keys
    }

    fn tools(self) -> f32 {
        let tools = self.tools as f32;
        tools * TOOL + NEAR * (tools - 1.0).max(0.0)
    }

    fn faces(self) -> f32 {
        let users = self.users as f32;
        (users * FACE_ROOM + APART * (users - 1.0)).max(0.0)
    }

    fn has_others(self) -> bool {
        self.users > 1
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Pane {
    pub area: Rectangle,
    pub radius: f32,
    pub opacity: f32,
    pub has_border: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Tone {
    #[default]
    Text,
    Muted,
    Accent,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Words {
    pub text: String,
    pub line: Line,
    pub weight: Weight,
    pub tone: Tone,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Clock {
    pub area: Rectangle,
    pub align: Horizontal,
    pub size: f32,
    pub date: f32,
    pub weight: Weight,
    pub is_split: bool,
    pub is_bare: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Line {
    pub area: Rectangle,
    pub align: Horizontal,
    pub size: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Spread {
    Close(Horizontal),
    Even,
    Named,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Bar {
    pub area: Rectangle,
    pub spread: Spread,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Popup {
    pub area: Rectangle,
    pub across: Horizontal,
    pub down: Vertical,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Plan {
    pub design: Design,
    pub unit: f32,
    pub panes: Vec<Pane>,
    pub texts: Vec<Words>,
    pub clock: Clock,
    pub face: Rectangle,
    pub name: Line,
    pub field: Rectangle,
    pub is_pill: bool,
    pub notes: Line,
    pub others: Option<Bar>,
    pub status: Bar,
    pub session: Rectangle,
    pub is_boxed: bool,
    pub tools: Bar,
    pub list: Popup,
    pub question: Popup,
    pub board: Rectangle,
    pub small_clock: Option<Line>,
}

pub fn at(x: f32, y: f32, width: f32, height: f32) -> Rectangle {
    let size = Size::new(width.max(0.0), height.max(0.0));
    Rectangle::new(Point::new(x, y), size)
}

fn inside(area: Rectangle, across: f32, down: f32) -> Rectangle {
    at(
        area.x + across,
        area.y + down,
        area.width - 2.0 * across,
        area.height - 2.0 * down,
    )
}

impl Popup {
    fn keep_off(&mut self, field: Rectangle, gap: f32) {
        if !self.area.intersects(&field) {
            return;
        }
        let bottom = self.area.y + self.area.height;
        if self.down == Vertical::Bottom {
            let top = (field.y + field.height + gap).min(bottom);
            self.area.y = top;
            self.area.height = bottom - top;
        } else {
            self.area.height = (field.y - gap - self.area.y).max(0.0);
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Panels {
    #[default]
    Frosted,
    Solid,
}

impl Tone {
    pub const ALL: [Self; 3] = [Self::Text, Self::Muted, Self::Accent];
}

impl Panels {
    pub const ALL: [Self; 2] = [Self::Frosted, Self::Solid];

    pub fn name(self) -> &'static str {
        match self {
            Self::Frosted => "frosted",
            Self::Solid => "solid",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Frosted => "Frosted glass",
            Self::Solid => "Solid",
        }
    }

    pub fn named(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|panels| panels.name() == name)
    }
}

pub fn above(area: Rectangle, width: f32, align: Horizontal) -> Popup {
    let bottom = area.y - 10.0;
    let height = bottom.min(LIST);
    Popup {
        area: beside(area, width, align, bottom - height, height),
        across: align,
        down: Vertical::Bottom,
    }
}

pub fn below(area: Rectangle, width: f32, align: Horizontal, room: f32) -> Popup {
    let top = area.y + area.height + 10.0;
    Popup {
        area: beside(area, width, align, top, (room - top - 10.0).min(LIST)),
        across: align,
        down: Vertical::Top,
    }
}

fn beside(area: Rectangle, width: f32, align: Horizontal, top: f32, height: f32) -> Rectangle {
    let x = match align {
        Horizontal::Left => area.x,
        Horizontal::Center => area.center_x() - width / 2.0,
        Horizontal::Right => area.x + area.width - width,
    };
    at(x, top, width, height)
}

struct Person {
    face: f32,
    gaps: [f32; 3],
}

impl Person {
    fn height(&self, content: Content) -> f32 {
        let [one, two, three] = self.gaps;
        let others = if content.has_others() { OTHERS } else { 0.0 };
        self.face + one + NAME + two + FIELD + three + NOTES + others
    }
}

fn board_height(room: Size) -> f32 {
    (room.height * 0.3).min(BOARD.height)
}

impl Plan {
    pub fn of(design: Design, window: Size, content: Content) -> Self {
        let design = design.fitting(window);
        let unit = design.unit(window);
        let room = Size::new(window.width / unit, window.height / unit);
        let plan = match design {
            Design::Classic => classic(room, content),
            Design::Centre => centre(room, content),
            Design::SidePanel => side_panel(room, content),
            Design::Dock => dock(room, content),
            Design::Tiles => tiles(room, content),
            Design::Corners => corners(room, content),
            Design::BigClock => big_clock(room, content),
        };
        plan.scaled(design, unit)
    }

    pub fn is_on_a_pane(&self, area: Rectangle) -> bool {
        let middle = area.center();
        self.panes.iter().any(|pane| pane.area.contains(middle))
    }

    pub fn zoomed(self, part: f32) -> Self {
        let (design, unit) = (self.design, self.unit * part);
        Self {
            unit,
            ..self.scaled(design, part)
        }
    }

    pub fn scaled(mut self, design: Design, unit: f32) -> Self {
        let grow = |area: &mut Rectangle| {
            let (left, top) = ((area.x * unit).round(), (area.y * unit).round());
            let right = ((area.x + area.width) * unit).round();
            let bottom = ((area.y + area.height) * unit).round();
            *area = at(left, top, right - left, bottom - top);
        };
        self.design = design;
        self.unit = unit;
        for pane in &mut self.panes {
            grow(&mut pane.area);
            pane.radius *= unit;
        }
        self.clock.size *= unit;
        self.clock.date *= unit;
        let mut lines = vec![&mut self.name, &mut self.notes];
        lines.extend(&mut self.small_clock);
        lines.extend(self.texts.iter_mut().map(|words| &mut words.line));
        for line in lines {
            grow(&mut line.area);
            line.size *= unit;
        }
        let areas = [
            &mut self.clock.area,
            &mut self.face,
            &mut self.field,
            &mut self.status.area,
            &mut self.session,
            &mut self.tools.area,
            &mut self.list.area,
            &mut self.question.area,
            &mut self.board,
        ];
        for area in areas {
            grow(area);
        }
        if let Some(others) = &mut self.others {
            grow(&mut others.area);
        }
        if design != Design::Classic {
            self.list.keep_off(self.field, 10.0 * unit);
            self.question.keep_off(self.field, 10.0 * unit);
        }
        self
    }

    fn person(mut self, person: &Person, area: Rectangle, align: Horizontal, more: bool) -> Self {
        let [one, two, three] = person.gaps;
        let side = person.face;
        self.face = beside(area, side, align, area.y, side);
        let mut top = area.y + side + one;
        self.name = Line {
            area: at(area.x, top, area.width, NAME),
            align,
            size: 27.0,
        };
        top += NAME + two;
        self.field = at(area.x, top, area.width, FIELD);
        top += FIELD + three;
        self.notes = Line {
            area: at(area.x, top, area.width, NOTES),
            align,
            size: 15.0,
        };
        top += NOTES;
        self.others = more.then(|| Bar {
            area: at(area.x, top + OTHERS - FACE_ROOM, area.width, FACE_ROOM),
            spread: Spread::Close(align),
        });
        self
    }
}

pub fn blank() -> Plan {
    let line = Line {
        area: Rectangle::default(),
        align: Horizontal::Center,
        size: 15.0,
    };
    let popup = Popup {
        area: Rectangle::default(),
        across: Horizontal::Left,
        down: Vertical::Bottom,
    };
    let bar = Bar {
        area: Rectangle::default(),
        spread: Spread::Close(Horizontal::Right),
    };
    Plan {
        design: Design::Classic,
        unit: 1.0,
        panes: Vec::new(),
        texts: Vec::new(),
        clock: Clock {
            area: Rectangle::default(),
            align: Horizontal::Center,
            size: 112.0,
            date: 20.0,
            weight: Weight::Light,
            is_split: false,
            is_bare: false,
        },
        face: Rectangle::default(),
        name: line,
        field: Rectangle::default(),
        is_pill: false,
        notes: line,
        others: None,
        status: bar,
        session: Rectangle::default(),
        is_boxed: true,
        tools: bar,
        list: popup,
        question: popup,
        board: Rectangle::default(),
        small_clock: None,
    }
}

fn pane(area: Rectangle, radius: f32) -> Pane {
    Pane {
        area,
        radius,
        opacity: 0.74,
        has_border: true,
    }
}

fn classic(room: Size, content: Content) -> Plan {
    let margin = 28.0;
    let width = 460.0_f32.min(room.width - 2.0 * margin);
    let panel = at(margin, margin, width, room.height - 2.0 * margin);
    let inner = at(
        panel.x + 36.0,
        panel.y + 44.0,
        panel.width - 72.0,
        panel.height - 68.0,
    );
    let foot = at(inner.x, inner.y + inner.height - TOOL, inner.width, TOOL);
    let clock = at(inner.x, inner.y, inner.width, 148.0);
    let person = Person {
        face: 116.0,
        gaps: [18.0, 23.0, 12.0],
    };
    let height = person.height(content) - FIELD + 52.0 + OTHERS;
    let height = if content.has_others() {
        height - OTHERS
    } else {
        height
    };
    let free = (foot.y - clock.y - clock.height - height).max(0.0);
    let area = at(
        inner.x,
        clock.y + clock.height + free / 2.0,
        inner.width,
        height,
    );
    let more = content.has_others();
    let mut plan = blank().person(&person, area, Horizontal::Center, more);
    plan.field = at(inner.x + 14.0, plan.field.y, inner.width - 28.0, 52.0);
    plan.notes.area.y -= 4.0;
    if let Some(others) = &mut plan.others {
        others.area.y -= 4.0;
        others.spread = Spread::Close(Horizontal::Center);
    }
    plan.panes = vec![Pane {
        opacity: 0.62,
        ..pane(panel, 26.0)
    }];
    plan.is_pill = true;
    plan.clock.area = clock;
    plan.status.area = at(panel.x + 16.0, panel.y + 9.0, panel.width - 32.0, 34.0);
    let tools = content.tools().min(foot.width);
    plan.session = at(foot.x, foot.y, foot.width - tools, foot.height);
    plan.is_boxed = false;
    plan.tools.area = at(foot.x + foot.width - tools, foot.y, tools, foot.height);
    let bottom = foot.y - 10.0;
    plan.list = Popup {
        area: at(inner.x, inner.y, inner.width, bottom - inner.y),
        across: Horizontal::Left,
        down: Vertical::Bottom,
    };
    plan.question = Popup {
        across: Horizontal::Right,
        ..plan.list
    };
    let left = panel.x + panel.width + margin;
    let beside = room.width - left - margin;
    let (x, width, part) = if beside >= 560.0 {
        (left, beside, 0.45)
    } else {
        (margin, room.width - 2.0 * margin, 0.29)
    };
    let height = room.height * part;
    plan.board = at(x, room.height - margin - height, width, height);
    plan
}

fn centre(room: Size, content: Content) -> Plan {
    let mut plan = blank();
    let is_narrow = room.width < 1100.0;
    let bottom = room.height - MARGIN;
    let tools_width = content.tools() + 24.0;
    let session_width = 260.0_f32.min(room.width - 2.0 * MARGIN - GAP - tools_width);
    let session = at(MARGIN, bottom - BAR, session_width, BAR);
    let tools = at(
        room.width - MARGIN - tools_width,
        bottom - BAR,
        tools_width,
        BAR,
    );
    let status_width = content.status() + 24.0;
    let status = at(
        room.width - MARGIN - status_width,
        MARGIN,
        status_width,
        BAR,
    );
    let aside = session.width.max(tools.width) + MARGIN + GAP;
    let board = if is_narrow {
        let width = room.width - 2.0 * MARGIN;
        let height = board_height(room).min(width * 0.42);
        at(MARGIN, session.y - GAP - height, width, height)
    } else {
        let width = (room.width - 2.0 * aside).min(BOARD.width);
        let height = board_height(room);
        at((room.width - width) / 2.0, bottom - height, width, height)
    };
    let person = Person {
        face: if room.height < 950.0 { 84.0 } else { 104.0 },
        gaps: [14.0, 14.0, 10.0],
    };
    let more = content.has_others();
    let card = Size::new(
        520.0_f32.min(room.width - 2.0 * MARGIN),
        person.height(content) + 28.0 + if more { 20.0 } else { 10.0 },
    );
    let clock_top = if is_narrow {
        MARGIN + BAR + 10.0
    } else {
        MARGIN - 6.0
    };
    let highest = clock_top + if is_narrow { 190.0 } else { 100.0 };
    let top = (room.height * 0.24)
        .max(highest)
        .min(board.y - GAP - card.height)
        .max(0.0);
    let card = at(
        (room.width - card.width) / 2.0,
        top,
        card.width,
        card.height,
    );
    let inner = inside(card, 30.0, 28.0);
    plan = plan.person(&person, inner, Horizontal::Center, more);
    let beside_status = if is_narrow {
        MARGIN
    } else {
        MARGIN + status_width + GAP
    };
    let height = (top - GAP - clock_top).max(20.0);
    plan.clock = Clock {
        area: at(
            beside_status,
            clock_top,
            room.width - 2.0 * beside_status,
            height,
        ),
        size: (height - 38.0).clamp(20.0, 150.0),
        date: 24.0,
        weight: Weight::Medium,
        is_bare: true,
        ..plan.clock
    };
    plan.panes = vec![pane(card, 24.0), pane(session, 18.0), pane(tools, 18.0)];
    if content.has_status() {
        plan.panes.push(pane(status, 18.0));
    }
    plan.status = Bar {
        area: inside(status, 12.0, 10.0),
        spread: Spread::Close(Horizontal::Right),
    };
    plan.session = inside(session, 6.0, 6.0);
    plan.is_boxed = false;
    plan.tools.area = inside(tools, 12.0, 10.0);
    plan.list = above(session, session.width.max(260.0), Horizontal::Left);
    plan.question = above(tools, 420.0, Horizontal::Right);
    plan.board = board;
    plan
}

fn side_panel(room: Size, content: Content) -> Plan {
    let panel = at(24.0, 24.0, 500.0, room.height - 48.0);
    let inner = inside(panel, 44.0, 24.0);
    let bottom = inner.y + inner.height;
    let tools = at(inner.x, bottom - 74.0, inner.width, 74.0);
    let session = at(inner.x, tools.y - 14.0 - 60.0, inner.width, 60.0);
    let status = at(inner.x, inner.y, inner.width, TOOL);
    let person = Person {
        face: 128.0,
        gaps: [16.0, 14.0, 10.0],
    };
    let more = content.has_others();
    let height = person.height(content);
    let top = status.y + status.height + GAP;
    let free = (session.y - 40.0 - top - height).max(0.0);
    let area = at(inner.x, top + free * 0.45, inner.width, height);
    let mut plan = blank().person(&person, area, Horizontal::Left, more);
    let left = panel.x + panel.width;
    let height = board_height(room);
    plan.panes = vec![pane(panel, 28.0)];
    plan.clock = Clock {
        area: at(left + 50.0, 52.0, room.width - left - 110.0, 280.0),
        align: Horizontal::Right,
        size: 215.0,
        date: 32.0,
        weight: Weight::Light,
        is_bare: true,
        ..plan.clock
    };
    plan.status = Bar {
        area: status,
        spread: Spread::Even,
    };
    plan.session = session;
    plan.tools = Bar {
        area: tools,
        spread: Spread::Named,
    };
    plan.list = above(session, session.width, Horizontal::Left);
    plan.question = above(session, session.width, Horizontal::Right);
    let beside = room.width - left - 2.0 * MARGIN;
    let width = beside.min(BOARD.width);
    plan.board = at(
        left + MARGIN + (beside - width) / 2.0,
        room.height - MARGIN - height,
        width,
        height,
    );
    plan
}

fn dock(room: Size, content: Content) -> Plan {
    let width = (room.width - 2.0 * MARGIN).min(1852.0);
    let left = (room.width - width) / 2.0;
    let dock = at(left, room.height - MARGIN - 155.0, width, 155.0);
    let pad = 26.0;
    let face = at(dock.x + pad, dock.y + 25.0, 105.0, 105.0);
    let name_width = if room.width < 1700.0 { 200.0 } else { 240.0 };
    let name = at(face.x + face.width + 20.0, dock.y + 34.0, name_width, NAME);
    let right_width = content.status().max(content.tools());
    let right = at(
        dock.x + dock.width - pad - right_width,
        dock.y + 31.0,
        right_width,
        TOOL,
    );
    let others_width = if content.has_others() {
        content.faces().clamp(FACE_ROOM, 226.0)
    } else {
        0.0
    };
    let others = at(
        right.x - 28.0 - others_width,
        dock.y + (155.0 - 2.0 * FACE_ROOM - APART) / 2.0,
        others_width,
        2.0 * FACE_ROOM + APART,
    );
    let from = name.x + name.width + 24.0;
    let to = others.x - if others_width > 0.0 { 24.0 } else { 0.0 };
    let field_width = (to - from).clamp(0.0, 500.0);
    let field_left =
        (dock.center_x() - field_width / 2.0).clamp(from, (to - field_width).max(from));
    let field = at(field_left, dock.y + 17.0, field_width, FIELD);
    let height = board_height(room);
    let board_width = (room.width - 2.0 * MARGIN).min(BOARD.width);
    let board_left = (field.center_x() - board_width / 2.0)
        .clamp(MARGIN, (room.width - MARGIN - board_width).max(MARGIN));
    let board = at(board_left, dock.y - GAP - height, board_width, height);
    let more = content.has_others();
    let mut plan = blank();
    plan.panes = vec![pane(dock, 24.0)];
    plan.face = face;
    plan.name = Line {
        area: name,
        align: Horizontal::Left,
        size: 27.0,
    };
    plan.field = field;
    plan.notes = Line {
        area: at(field.x, field.y + FIELD + 6.0, field.width, NOTES),
        align: Horizontal::Left,
        size: 15.0,
    };
    plan.others = more.then_some(Bar {
        area: others,
        spread: Spread::Close(Horizontal::Right),
    });
    plan.status.area = right;
    plan.tools.area = at(right.x, right.y + TOOL + 8.0, right.width, TOOL);
    plan.session = at(name.x - 12.0, name.y + NAME + 6.0, name.width + 12.0, 42.0);
    plan.is_boxed = false;
    plan.clock = Clock {
        area: at(
            dock.x + pad,
            36.0,
            dock.width / 2.0,
            (board.y - 52.0).min(300.0),
        ),
        align: Horizontal::Left,
        size: 230.0,
        date: 38.0,
        weight: Weight::Bold,
        is_bare: true,
        ..plan.clock
    };
    plan.list = above(dock, 300.0, Horizontal::Left);
    plan.question = above(dock, 420.0, Horizontal::Right);
    plan.board = board;
    plan
}

fn tiles(room: Size, content: Content) -> Plan {
    let (column, wide) = (430.0, 438.0);
    let both = 2.0 * column + GAP;
    let (first, middle, last) = (127.0, 334.0, 109.0);
    let height = first + middle + last + 2.0 * GAP;
    let left = (room.width - both - GAP - wide) / 2.0;
    let top = ((room.height - height) / 2.0).max(0.0);
    let second = left + column + GAP;
    let more = content.has_others();
    let faces = at(left, top, column, first);
    let status = if more {
        at(second, top, column, first)
    } else {
        at(left, top, both, first)
    };
    let centre = at(left, top + first + GAP, both, middle);
    let foot = centre.y + middle + GAP;
    let session = at(left, foot, column, last);
    let tools = at(second, foot, column, last);
    let card = at(second + column + GAP, top, wide, height);
    let person = Person {
        face: 160.0,
        gaps: [18.0, 16.0, 10.0],
    };
    let alone = Content {
        users: 1,
        ..content
    };
    let own = person.height(alone);
    let area = at(
        card.x + 32.0,
        card.y + (height - own) / 2.0 - 10.0,
        card.width - 64.0,
        own,
    );
    let mut plan = blank().person(&person, area, Horizontal::Center, false);
    plan.panes = vec![pane(centre, 24.0), pane(session, 24.0), pane(tools, 24.0)];
    plan.panes.push(pane(card, 24.0));
    if more {
        plan.panes.push(pane(faces, 24.0));
    }
    if more || content.has_status() {
        plan.panes.push(pane(status, 24.0));
    }
    plan.clock = Clock {
        area: inside(centre, 30.0, 30.0),
        size: 200.0,
        date: 34.0,
        weight: Weight::Medium,
        ..plan.clock
    };
    plan.others = more.then(|| Bar {
        area: inside(faces, 12.0, 14.0),
        spread: Spread::Named,
    });
    plan.status = Bar {
        area: inside(status, 12.0, 22.0),
        spread: Spread::Named,
    };
    plan.session = inside(session, 18.0, 24.0);
    plan.tools = Bar {
        area: inside(tools, 12.0, 17.0),
        spread: Spread::Named,
    };
    let under = room.height - foot - last;
    plan.list = if under >= 190.0 {
        below(session, column, Horizontal::Left, room.height)
    } else {
        above(session, column, Horizontal::Left)
    };
    plan.question = if under >= 60.0 {
        below(tools, column, Horizontal::Right, room.height)
    } else {
        above(tools, column, Horizontal::Right)
    };
    plan.board = inside(centre, 14.0, 12.0);
    plan.small_clock = Some(Line {
        area: at(
            card.x + 24.0,
            card.y + height - 58.0,
            card.width - 48.0,
            34.0,
        ),
        align: Horizontal::Center,
        size: 18.0,
    });
    plan
}

fn corners(room: Size, content: Content) -> Plan {
    let bottom = room.height - MARGIN;
    let more = content.has_others();
    let high = 28.0 + 84.0 + 14.0 + FIELD + 8.0 + NOTES + if more { OTHERS + 22.0 } else { 14.0 };
    let clock = at(MARGIN, MARGIN, 479.0, 223.0);
    let card = at(MARGIN, bottom - high, 479.0, high);
    let foot = at(room.width - MARGIN - 440.0, bottom - 216.0, 440.0, 216.0);
    let status_width = content.status() + 24.0;
    let status = at(
        room.width - MARGIN - status_width,
        MARGIN,
        status_width,
        BAR,
    );
    let inner = inside(card, 30.0, 28.0);
    let face = at(inner.x, inner.y, 84.0, 84.0);
    let field = at(inner.x, inner.y + 84.0 + 14.0, inner.width, FIELD);
    let notes = at(inner.x, field.y + FIELD + 8.0, inner.width, NOTES);
    let between = foot.x - card.x - card.width - 2.0 * GAP;
    let height = board_height(room);
    let low = at(
        card.x + card.width + GAP + (between - between.min(BOARD.width)) / 2.0,
        bottom - height,
        between.min(BOARD.width),
        height,
    );
    let top = clock.y + clock.height + GAP;
    let lift = (card.y - GAP - top).clamp(0.0, BOARD.height);
    let width = (room.width - 2.0 * MARGIN).min(BOARD.width);
    let raised = at((room.width - width) / 2.0, card.y - GAP - lift, width, lift);
    let mut plan = blank();
    plan.panes = vec![pane(clock, 24.0), pane(card, 24.0), pane(foot, 24.0)];
    if content.has_status() {
        plan.panes.push(pane(status, 18.0));
    }
    plan.clock = Clock {
        area: inside(clock, 32.0, 22.0),
        align: Horizontal::Left,
        size: 138.0,
        date: 26.0,
        weight: Weight::Medium,
        ..plan.clock
    };
    plan.face = face;
    plan.name = Line {
        area: at(
            face.x + face.width + 18.0,
            face.center_y() - NAME / 2.0,
            inner.width - face.width - 18.0,
            NAME,
        ),
        align: Horizontal::Left,
        size: 27.0,
    };
    plan.field = field;
    plan.notes = Line {
        area: notes,
        align: Horizontal::Left,
        size: 15.0,
    };
    plan.others = more.then(|| Bar {
        area: at(
            inner.x,
            notes.y + NOTES + OTHERS - FACE_ROOM,
            inner.width,
            FACE_ROOM,
        ),
        spread: Spread::Close(Horizontal::Left),
    });
    plan.status.area = inside(status, 12.0, 10.0);
    let inner = inside(foot, 26.0, 26.0);
    plan.session = at(inner.x, inner.y, inner.width, 60.0);
    plan.tools = Bar {
        area: at(inner.x, inner.y + inner.height - 78.0, inner.width, 78.0),
        spread: Spread::Named,
    };
    plan.list = above(foot, foot.width, Horizontal::Left);
    plan.question = above(foot, foot.width, Horizontal::Right);
    plan.board = if low.width >= BOARD.width * 0.8 || key(low) >= key(raised) {
        low
    } else {
        raised
    };
    plan
}

fn key(area: Rectangle) -> f32 {
    (area.width / 15.0).min(area.height / 5.5)
}

fn big_clock(room: Size, content: Content) -> Plan {
    let whole = room.width.min(2100.0);
    let left = (room.width - whole) / 2.0;
    let edge = if room.width < 1700.0 { 50.0 } else { 84.0 };
    let width = (whole * 0.46).clamp(640.0, 880.0);
    let column = left + whole - edge - width;
    let session = at(column, MARGIN, 230.0, BAR);
    let status_width = content.status() + 24.0;
    let status = at(column + width - status_width, MARGIN, status_width, BAR);
    let height = board_height(room);
    let board = at(column, room.height - MARGIN - height, width, height);
    let card_height = 238.0;
    let top = MARGIN + BAR + GAP;
    let free = (board.y - GAP - top - card_height - GAP - BAR).max(0.0);
    let card = at(column, top + free / 2.0, width, card_height);
    let bars = card.y + card_height + GAP;
    let tools_width = content.tools() + 24.0;
    let tools = at(column + width - tools_width, bars, tools_width, BAR);
    let faces_width = (content.faces() + 16.0).min(width - tools_width - GAP);
    let faces = at(column, bars, faces_width, BAR);
    let face = at(card.x + 36.0, card.y + 34.0, 170.0, 170.0);
    let text = face.x + face.width + 34.0;
    let text_width = card.x + card.width - 40.0 - text;
    let field = at(text, card.y + 28.0 + NAME + 10.0, text_width, FIELD);
    let more = content.has_others();
    let mut plan = blank();
    plan.panes = vec![pane(card, 24.0), pane(session, 18.0), pane(tools, 18.0)];
    if content.has_status() {
        plan.panes.push(pane(status, 18.0));
    }
    if more {
        plan.panes.push(pane(faces, BAR / 2.0));
    }
    let area = at(
        left + edge,
        60.0,
        column - 50.0 - left - edge,
        room.height - 120.0,
    );
    plan.clock = Clock {
        area,
        align: Horizontal::Center,
        size: 490.0,
        date: 38.0,
        weight: Weight::Bold,
        is_split: true,
        is_bare: true,
    };
    plan.face = face;
    plan.name = Line {
        area: at(text, card.y + 28.0, text_width, NAME),
        align: Horizontal::Left,
        size: 27.0,
    };
    plan.field = field;
    plan.notes = Line {
        area: at(text, field.y + FIELD + 8.0, text_width, NOTES),
        align: Horizontal::Left,
        size: 15.0,
    };
    plan.others = more.then(|| Bar {
        area: inside(faces, 8.0, 5.0),
        spread: Spread::Close(Horizontal::Left),
    });
    plan.status.area = inside(status, 12.0, 10.0);
    plan.session = inside(session, 6.0, 6.0);
    plan.is_boxed = false;
    plan.tools.area = inside(tools, 12.0, 10.0);
    plan.list = below(session, 230.0, Horizontal::Left, room.height);
    plan.question = below(tools, 420.0, Horizontal::Right, room.height);
    plan.board = board;
    plan
}

#[cfg(test)]
mod tests {
    use super::*;

    const LOGIN: Content = Content {
        users: 4,
        tools: 4,
        buttons: 3,
        has_battery: true,
        has_keys: true,
    };
    const LOCK: Content = Content {
        users: 1,
        buttons: 2,
        ..LOGIN
    };
    const SIZES: [(f32, f32); 9] = [
        (1920.0, 1080.0),
        (2560.0, 1440.0),
        (3840.0, 2160.0),
        (3440.0, 1440.0),
        (5120.0, 1440.0),
        (1280.0, 1024.0),
        (1366.0, 768.0),
        (1024.0, 600.0),
        (1080.0, 1920.0),
    ];

    fn is_within(inner: Rectangle, outer: Rectangle) -> bool {
        inner.x >= outer.x - 1.0
            && inner.y >= outer.y - 1.0
            && inner.x + inner.width <= outer.x + outer.width + 1.0
            && inner.y + inner.height <= outer.y + outer.height + 1.0
    }

    fn every_plan() -> Vec<(String, Rectangle, Plan)> {
        let mut plans = Vec::new();
        for design in Design::ALL {
            for (width, height) in SIZES {
                for (kind, content) in [("login", LOGIN), ("lock", LOCK)] {
                    let window = Size::new(width, height);
                    let name = format!("{} {kind} {width}x{height}", design.name());
                    let plan = Plan::of(design, window, content);
                    plans.push((name, Rectangle::with_size(window), plan));
                }
            }
        }
        plans
    }

    fn parts(plan: &Plan) -> Vec<(&'static str, Rectangle)> {
        let mut parts = vec![
            ("face", plan.face),
            ("name", plan.name.area),
            ("field", plan.field),
            ("notes", plan.notes.area),
            ("status", plan.status.area),
            ("session", plan.session),
            ("tools", plan.tools.area),
        ];
        parts.extend(plan.others.map(|others| ("others", others.area)));
        parts
    }

    #[test]
    fn every_part_is_on_the_screen_and_covers_no_other() {
        for (name, window, plan) in every_plan() {
            let mut parts = parts(&plan);
            parts.push(("clock", plan.clock.area));
            for (at, (part, area)) in parts.iter().enumerate() {
                assert!(
                    area.width > 1.0 && area.height > 1.0 && is_within(*area, window),
                    "{name}: {part} is at {area:?}"
                );
                for (other, place) in &parts[at + 1..] {
                    let overlap = area.intersection(place);
                    let is_shared =
                        overlap.is_some_and(|both| both.width > 1.0 && both.height > 1.0);
                    let is_classic = plan.design == Design::Classic;
                    let may = is_classic && [*part, *other].contains(&"status");
                    assert!(!is_shared || may, "{name}: {part} covers {other}");
                }
            }
            for pane in &plan.panes {
                assert!(is_within(pane.area, window), "{name}: {:?}", pane.area);
            }
        }
    }

    #[test]
    fn the_keyboard_covers_nothing_that_is_needed_with_it() {
        for (name, window, plan) in every_plan() {
            assert!(is_within(plan.board, window), "{name}: {:?}", plan.board);
            assert!(plan.board.height > 90.0, "{name}: {:?}", plan.board);
            for (part, area) in parts(&plan) {
                let needed = ["face", "name", "field", "notes"].contains(&part);
                let is_classic = plan.design == Design::Classic;
                assert!(
                    !plan.board.intersects(&area) || (is_classic && !needed),
                    "{name}: the keyboard covers {part}"
                );
            }
        }
    }

    #[test]
    fn lists_have_room_and_do_not_leave_the_screen() {
        for (name, window, plan) in every_plan() {
            for (part, popup) in [("list", plan.list), ("question", plan.question)] {
                assert!(is_within(popup.area, window), "{name}: {part}");
                let least = if part == "list" { 150.0 } else { 34.0 };
                assert!(
                    popup.area.height >= least * plan.unit,
                    "{name}: {part} is {:?}",
                    popup.area
                );
                let is_classic = plan.design == Design::Classic;
                assert!(
                    is_classic || !popup.area.intersects(&plan.field),
                    "{name}: {part} covers the field"
                );
            }
        }
    }

    #[test]
    fn a_design_that_does_not_fit_gives_way_to_the_centre() {
        let upright = Size::new(1080.0, 1920.0);
        for design in Design::ALL {
            let shown = Plan::of(design, upright, LOGIN).design;
            let expected = match design {
                Design::Classic => Design::Classic,
                _ => Design::Centre,
            };
            assert_eq!(shown, expected);
            let usual = Size::new(1920.0, 1080.0);
            assert_eq!(Plan::of(design, usual, LOGIN).design, design);
        }
    }

    #[test]
    fn names_are_read_back() {
        for design in Design::ALL {
            assert_eq!(Design::named(design.name()), Some(design));
        }
        assert_eq!(Design::named("round"), None);
    }
}
