use iced::advanced::graphics::text::cosmic_text::{Stretch, Style};
use iced::advanced::graphics::text::{Paragraph, font_system};
use iced::advanced::text::{self, Paragraph as _};
use iced::font::{Family, Weight};
use iced::{Font, Size, alignment};
use std::collections::{BTreeMap, HashMap};
use std::sync::{Mutex, PoisonError};

const MOST: usize = 400;
const MEASURED: f32 = 100.0;

const WEIGHTS: [(u16, Weight); 9] = [
    (100, Weight::Thin),
    (200, Weight::ExtraLight),
    (300, Weight::Light),
    (400, Weight::Normal),
    (500, Weight::Medium),
    (600, Weight::Semibold),
    (700, Weight::Bold),
    (800, Weight::ExtraBold),
    (900, Weight::Black),
];

fn weights(family: &str) -> Vec<u16> {
    let mut system = font_system()
        .write()
        .unwrap_or_else(PoisonError::into_inner);
    let fonts = system.raw().db();
    let faces = fonts
        .faces()
        .filter(|face| face.style == Style::Normal && face.stretch == Stretch::Normal)
        .filter(|face| face.families.iter().any(|(name, _)| name == family));
    faces.map(|face| face.weight.0).collect()
}

fn closest(wanted: Weight, known: &[u16]) -> Weight {
    let number = |weight| WEIGHTS.iter().find(|(_, other)| *other == weight);
    let Some((wanted_number, _)) = number(wanted) else {
        return wanted;
    };
    WEIGHTS
        .iter()
        .filter(|(number, _)| known.contains(number))
        .min_by_key(|(number, _)| (number.abs_diff(*wanted_number), *number))
        .map_or(wanted, |(_, weight)| *weight)
}

pub fn available(font: Font) -> Font {
    static KNOWN: Mutex<Option<HashMap<&'static str, Vec<u16>>>> = Mutex::new(None);
    let Family::Name(family) = font.family else {
        return font;
    };
    let mut known = KNOWN.lock().unwrap_or_else(PoisonError::into_inner);
    let known = known.get_or_insert_default();
    let known = known.entry(family).or_insert_with(|| weights(family));
    Font {
        weight: closest(font.weight, known),
        ..font
    }
}

fn measure(words: &str, font: Font) -> f32 {
    let paragraph = Paragraph::with_text(text::Text {
        content: words,
        bounds: Size::INFINITE,
        size: MEASURED.into(),
        line_height: text::LineHeight::default(),
        font,
        align_x: text::Alignment::Default,
        align_y: alignment::Vertical::Top,
        shaping: text::Shaping::Advanced,
        wrapping: text::Wrapping::None,
    });
    paragraph.min_width() / MEASURED
}

pub fn width(words: &str, font: Font) -> f32 {
    static KNOWN: Mutex<BTreeMap<String, f32>> = Mutex::new(BTreeMap::new());
    let key = format!("{:?} {:?} {words}", font.family, font.weight);
    let mut known = KNOWN.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(width) = known.get(&key) {
        return *width;
    }
    let width = measure(words, font);
    if known.len() >= MOST {
        known.clear();
    }
    known.insert(key, width);
    width
}

pub fn digits(words: &str) -> String {
    let same = |letter: char| if letter.is_ascii_digit() { '0' } else { letter };
    words.chars().map(same).collect()
}

pub fn fitting(words: &str, font: Font, size: f32, room: f32) -> f32 {
    let wide = width(words, font) * size;
    if wide <= room || wide <= 0.0 {
        size
    } else {
        size * room / wide
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_weight_that_the_font_does_not_have_becomes_the_closest_one() {
        let hurmit = [300, 400, 700];
        assert_eq!(closest(Weight::Medium, &hurmit), Weight::Normal);
        assert_eq!(closest(Weight::Semibold, &hurmit), Weight::Bold);
        assert_eq!(closest(Weight::Light, &hurmit), Weight::Light);
        assert_eq!(closest(Weight::Light, &[400]), Weight::Normal);
        assert_eq!(closest(Weight::Medium, &[]), Weight::Medium);
    }

    #[test]
    fn the_built_in_font_is_found() {
        assert!(weights("Fira Sans").contains(&400));
        let missing = Font {
            weight: Weight::Medium,
            ..Font::with_name("No such font")
        };
        assert_eq!(available(missing), missing);
    }
}
