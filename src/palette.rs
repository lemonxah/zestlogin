use iced::Color;
use std::collections::BTreeMap;
use zestwall_engine::{Tints, tints};

const SECOND: &str = "accent-second";

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Palette {
    pub background: Color,
    pub surface: Color,
    pub raised: Color,
    pub text: Color,
    pub muted: Color,
    pub accent: Color,
    pub second: Option<Color>,
    pub accent_text: Color,
    pub border: Color,
    pub warning: Color,
    pub danger: Color,
}

impl Default for Palette {
    fn default() -> Self {
        Self {
            background: Color::from_rgb8(0x10, 0x12, 0x16),
            surface: Color::from_rgb8(0x1a, 0x1d, 0x23),
            raised: Color::from_rgb8(0x28, 0x2c, 0x34),
            text: Color::from_rgb8(0xe8, 0xea, 0xee),
            muted: Color::from_rgb8(0xb0, 0xb6, 0xc2),
            accent: Color::from_rgb8(0x8c, 0xc4, 0xff),
            second: None,
            accent_text: Color::from_rgb8(0x06, 0x23, 0x3d),
            border: Color::from_rgb8(0x45, 0x4b, 0x57),
            warning: Color::from_rgb8(0xff, 0xc4, 0x6b),
            danger: Color::from_rgb8(0xff, 0xa8, 0xa3),
        }
    }
}

impl Palette {
    fn places(&mut self) -> [(&'static str, &mut Color); 10] {
        [
            ("background", &mut self.background),
            ("surface", &mut self.surface),
            ("surface-raised", &mut self.raised),
            ("text", &mut self.text),
            ("text-muted", &mut self.muted),
            ("accent", &mut self.accent),
            ("accent-text", &mut self.accent_text),
            ("border", &mut self.border),
            ("warning", &mut self.warning),
            ("danger", &mut self.danger),
        ]
    }

    pub fn parse(text: &str) -> Result<Self, String> {
        let colours: BTreeMap<String, toml::Value> =
            toml::from_str(text).map_err(|error| error.to_string())?;
        let mut palette = Self::default();
        let read = |name: &str| {
            let wrong = || format!("{name} is not a colour like \"#8cc4ff\"");
            let value = colours.get(name);
            value
                .map(|value| value.as_str().and_then(colour).ok_or_else(wrong))
                .transpose()
        };
        for (name, place) in palette.places() {
            if let Some(colour) = read(name)? {
                *place = colour;
            }
        }
        palette.second = read(SECOND)?;
        Ok(palette)
    }

    pub fn tints(&self) -> Tints {
        let parts = |colour: Color| [colour.r, colour.g, colour.b];
        tints(
            parts(self.accent),
            self.second.map(parts),
            parts(self.danger),
            parts(self.text),
        )
    }

    pub fn texts(mut self) -> [(&'static str, String); 10] {
        self.places().map(|(name, colour)| {
            let [red, green, blue, _] = colour.into_rgba8();
            (name, format!("#{red:02x}{green:02x}{blue:02x}"))
        })
    }
}

fn colour(text: &str) -> Option<Color> {
    let digits = text.strip_prefix('#')?;
    if digits.len() != 6 || !digits.bytes().all(|digit| digit.is_ascii_hexdigit()) {
        return None;
    }
    let part = |at: usize| u8::from_str_radix(&digits[at..at + 2], 16).ok();
    Some(Color::from_rgb8(part(0)?, part(2)?, part(4)?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colours_are_read_and_the_rest_keeps_its_default() {
        let palette = Palette::parse("accent = \"#ffb779\"\nsidebar = \"#25190f\"\n").unwrap();
        assert_eq!(palette.accent, Color::from_rgb8(0xff, 0xb7, 0x79));
        assert_eq!(palette.text, Palette::default().text);
    }

    #[test]
    fn colours_are_written_as_they_are_read() {
        let palette = Palette::parse("accent = \"#ffb779\"\n").unwrap();
        let text: String = palette
            .texts()
            .iter()
            .map(|(name, colour)| format!("{name} = \"{colour}\"\n"))
            .collect();
        assert!(text.contains("accent = \"#ffb779\""), "{text}");
        assert_eq!(Palette::parse(&text).unwrap(), palette);
    }

    #[test]
    fn effects_have_the_colours_of_the_theme() {
        let own = Palette::parse("accent = \"#ff0000\"\naccent-second = \"#00ff00\"\n");
        let tints = own.unwrap().tints();
        assert_eq!((tints[0], tints[1]), ([1.0, 0.0, 0.0], [0.0, 1.0, 0.0]));
        let usual = Palette::default().tints();
        assert!(usual[0] != usual[1] && usual[1] != usual[2]);
    }

    #[test]
    fn a_wrong_colour_is_named() {
        for wrong in ["\"red\"", "\"#12\"", "\"#gggggg\"", "5", "\"#ééé\""] {
            let error = Palette::parse(&format!("accent = {wrong}")).unwrap_err();
            assert!(error.contains("accent"), "{error}");
        }
        assert!(Palette::parse("accent-second = 5").is_err());
    }
}
