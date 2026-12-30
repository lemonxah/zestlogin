use crate::app::{App, Message};
use crate::keyboard::{Key, Layout};
use crate::ruler;
use crate::style;
use crate::symbols;
use iced::widget::svg::Handle;
use iced::widget::{Space, button, container, opaque, svg, text};
use iced::{Center, Element, Fill, Rectangle, font};

const SIDES: f32 = 15.0;
const LINES: f32 = 5.0;
const GAP: f32 = 5.0;
const ENTER: f32 = 2.8;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Shift {
    #[default]
    Off,
    Once,
    Locked,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Board {
    pub shift: Shift,
    pub other: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Press {
    Hide,
    Letter(char),
    Erase,
    Enter,
    Shift,
    Other,
}

impl Board {
    fn level(self) -> usize {
        usize::from(self.shift != Shift::Off) + 2 * usize::from(self.other)
    }

    pub fn turn_shift(&mut self) {
        self.shift = match self.shift {
            Shift::Off => Shift::Once,
            Shift::Once => Shift::Locked,
            Shift::Locked => Shift::Off,
        };
    }

    pub fn after_a_letter(&mut self) {
        if self.shift == Shift::Once {
            self.shift = Shift::Off;
        }
        self.other = false;
    }

    pub fn letter(self, key: &Key) -> Option<char> {
        let own = key.get(self.level()).copied().flatten();
        let small = |key: &Key| {
            let mut large = key.first().copied().flatten()?.to_uppercase();
            large.next().filter(|_| large.next().is_none())
        };
        match own {
            None if self.shift != Shift::Off && !self.other && key.len() < 2 => small(key),
            own => own,
        }
    }
}

struct Look<'a> {
    app: &'a App,
    side: f32,
}

impl<'a> Look<'a> {
    fn cap(
        &self,
        face: Element<'a, Message>,
        width: f32,
        press: Option<Press>,
        marked: bool,
    ) -> Element<'a, Message> {
        let palette = self.app.look().palette;
        let side = self.side;
        button(container(face).center(Fill))
            .width(side * width + GAP * side / 48.0 * (width - 1.0))
            .height(side)
            .padding(0)
            .on_press_maybe(press.map(Message::Board))
            .style(move |_, status| style::key(&palette, status, side * 0.2, marked))
            .into()
    }

    fn letter(&self, key: &Key, board: Board) -> Element<'a, Message> {
        let letter = board.letter(key);
        let face = text(letter.map(String::from).unwrap_or_default())
            .size(self.side * 0.42)
            .font(crate::view::face(self.app, font::Weight::Normal));
        self.cap(face.into(), 1.0, letter.map(Press::Letter), false)
    }

    fn symbol(
        &self,
        symbol: &Handle,
        width: f32,
        press: Press,
        marked: bool,
    ) -> Element<'a, Message> {
        let palette = self.app.look().palette;
        let face = svg(symbol.clone())
            .width(self.side * 0.44)
            .height(self.side * 0.44)
            .style(style::symbol(palette.text));
        self.cap(face.into(), width, Some(press), marked)
    }

    fn row(&self, keys: Vec<Element<'a, Message>>) -> Element<'a, Message> {
        iced::widget::Row::with_children(keys)
            .spacing(GAP * self.side / 48.0)
            .into()
    }
}

pub fn side(area: Rectangle, unit: f32) -> f32 {
    let wide = area.width / (SIDES * (1.0 + GAP / 48.0));
    let high = area.height / ((LINES + 0.5) * (1.0 + GAP / 48.0));
    wide.min(high).min(58.0 * unit).max(1.0)
}

pub fn view<'a>(
    app: &'a App,
    board: Board,
    keys: &'a Layout,
    area: Rectangle,
    unit: f32,
    is_bare: bool,
) -> Element<'a, Message> {
    let palette = app.look().palette;
    let side = side(area, unit);
    let look = Look { app, side };
    let has_others = keys.rows.iter().flatten().any(|key| key.len() > 2);
    let last = keys.rows.len().saturating_sub(1);
    let mut rows = Vec::new();
    for (at, row) in keys.rows.iter().enumerate() {
        let mut caps: Vec<_> = row.iter().map(|key| look.letter(key, board)).collect();
        if at == 0 {
            caps.push(look.symbol(&symbols::ERASE, 1.5, Press::Erase, false));
        } else if at == last {
            let marked = board.shift != Shift::Off;
            caps.insert(0, look.symbol(&symbols::SHIFT, 1.5, Press::Shift, marked));
        }
        rows.push(look.row(caps));
    }
    let word = |words: String, weight| {
        text(words)
            .size(side * 0.3)
            .font(crate::view::face(app, weight))
            .wrapping(text::Wrapping::None)
    };
    let others = has_others.then_some(Press::Other);
    let title = app.words.say(if app.locks { "Unlock" } else { "Log in" });
    let font = crate::view::face(app, font::Weight::Medium);
    let wide = side * ENTER;
    let size = ruler::fitting(&title, font, side * 0.32, wide * 0.86);
    let enter = button(container(text(title).size(size).font(font)).center(Fill))
        .width(wide)
        .height(side)
        .padding(0)
        .on_press_maybe((!app.is_busy()).then_some(Message::Board(Press::Enter)))
        .style(move |_, status| style::strong(&palette, status, side * 0.2));
    let normal = font::Weight::Normal;
    rows.push(look.row(vec![
        look.symbol(&symbols::NO_KEYBOARD, 1.6, Press::Hide, false),
        look.cap(
            word("AltGr".into(), normal).into(),
            1.6,
            others,
            board.other,
        ),
        look.cap(Space::new().into(), 6.0, Some(Press::Letter(' ')), false),
        look.cap(word(keys.short.clone(), normal).into(), 1.4, None, false),
        enter.into(),
    ]));
    let rows = iced::widget::Column::with_children(rows)
        .spacing(GAP * side / 48.0)
        .align_x(Center);
    if is_bare {
        return opaque(rows);
    }
    opaque(
        container(rows)
            .padding(side * 0.22)
            .style(move |_| style::card(&palette, side * 0.4)),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shift_is_for_one_letter_and_stays_after_a_second_press() {
        let key = vec![Some('q'), Some('Q'), Some('@')];
        let mut board = Board::default();
        assert_eq!(board.letter(&key), Some('q'));
        board.turn_shift();
        assert_eq!(board.letter(&key), Some('Q'));
        board.after_a_letter();
        assert_eq!(board.letter(&key), Some('q'));
        board.turn_shift();
        board.turn_shift();
        board.after_a_letter();
        assert_eq!(board.letter(&key), Some('Q'));
        board.turn_shift();
        assert_eq!(board, Board::default());
        board.other = true;
        assert_eq!(board.letter(&key), Some('@'));
        board.shift = Shift::Once;
        assert_eq!(board.letter(&key), None);
    }

    #[test]
    fn a_key_without_a_second_level_gives_its_large_letter() {
        let board = Board {
            shift: Shift::Once,
            other: false,
        };
        assert_eq!(board.letter(&vec![Some('é')]), Some('É'));
        assert_eq!(board.letter(&vec![Some('ß')]), None);
    }
}
