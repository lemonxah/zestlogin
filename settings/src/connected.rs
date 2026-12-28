use drm::control::{Device as _, ModeTypeFlags};
use std::collections::BTreeMap;
use std::fs::File;
use std::os::fd::{AsFd, BorrowedFd};
use std::path::Path;

const MONITORS: &str = "/sys/class/drm";
const CARDS: &str = "/dev/dri";
const DESCRIPTORS: [usize; 4] = [54, 72, 90, 108];
const TITLE: [u8; 5] = [0, 0, 0, 0xfc, 0];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Shape {
    pub width: u16,
    pub height: u16,
    pub rate: Option<u32>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Connected {
    pub name: String,
    pub title: Option<String>,
    pub modes: Vec<Shape>,
    pub preferred: usize,
}

struct Card(File);

impl AsFd for Card {
    fn as_fd(&self) -> BorrowedFd<'_> {
        self.0.as_fd()
    }
}

impl drm::Device for Card {}
impl drm::control::Device for Card {}

impl Shape {
    pub fn text(&self) -> String {
        let Self { width, height, .. } = self;
        match self.rate {
            Some(rate) => format!("{width}x{height}@{rate}"),
            None => format!("{width}x{height}"),
        }
    }
}

fn title(edid: &[u8]) -> Option<String> {
    let text = DESCRIPTORS
        .into_iter()
        .filter_map(|at| edid.get(at..at + 18))
        .find_map(|part| part.strip_prefix(&TITLE))?;
    let text = text.split(|byte| *byte == b'\n').next()?;
    let text = String::from_utf8_lossy(text);
    let clean: String = text.chars().filter(|letter| !letter.is_control()).collect();
    let clean = clean.trim();
    (!clean.is_empty()).then(|| clean.to_owned())
}

fn shapes(text: &str) -> Vec<Shape> {
    let mut modes: Vec<Shape> = Vec::new();
    for line in text.lines() {
        let Some((width, height)) = line.split_once('x') else {
            continue;
        };
        let (Ok(width), Ok(height)) = (width.parse(), height.parse()) else {
            continue;
        };
        let shape = Shape {
            width,
            height,
            rate: None,
        };
        if !modes.contains(&shape) {
            modes.push(shape);
        }
    }
    modes
}

fn asked(card: &Path) -> BTreeMap<String, (Vec<Shape>, usize)> {
    let ask = || {
        let card = Card(File::options().read(true).write(true).open(card).ok()?);
        let _ = drm::Device::release_master_lock(&card);
        let mut found = BTreeMap::new();
        for handle in card.resource_handles().ok()?.connectors() {
            let Ok(connector) = card.get_connector(*handle, false) else {
                continue;
            };
            let mut modes: Vec<Shape> = Vec::new();
            let mut preferred = None;
            for mode in connector.modes() {
                let (width, height) = mode.size();
                let shape = Shape {
                    width,
                    height,
                    rate: Some(mode.vrefresh()),
                };
                let at = modes.iter().position(|known| *known == shape);
                let at = at.unwrap_or_else(|| {
                    modes.push(shape);
                    modes.len() - 1
                });
                if preferred.is_none() && mode.mode_type().contains(ModeTypeFlags::PREFERRED) {
                    preferred = Some(at);
                }
            }
            found.insert(connector.to_string(), (modes, preferred.unwrap_or(0)));
        }
        Some(found)
    };
    ask().unwrap_or_default()
}

pub fn list() -> Vec<Connected> {
    let mut cards: BTreeMap<String, BTreeMap<String, (Vec<Shape>, usize)>> = BTreeMap::new();
    let mut found: Vec<Connected> = Vec::new();
    let entries = std::fs::read_dir(MONITORS).into_iter().flatten();
    for entry in entries.filter_map(Result::ok) {
        let place = entry.path();
        let Some((card, name)) = place
            .file_name()
            .and_then(|name| name.to_str())
            .and_then(|name| name.split_once('-'))
        else {
            continue;
        };
        let status = std::fs::read_to_string(place.join("status")).unwrap_or_default();
        if status.trim() != "connected" || found.iter().any(|known| known.name == name) {
            continue;
        }
        let known = cards
            .entry(card.to_owned())
            .or_insert_with(|| asked(&Path::new(CARDS).join(card)));
        let (modes, preferred) = known
            .remove(name)
            .filter(|(modes, _)| !modes.is_empty())
            .unwrap_or_else(|| {
                let text = std::fs::read_to_string(place.join("modes")).unwrap_or_default();
                (shapes(&text), 0)
            });
        found.push(Connected {
            name: name.to_owned(),
            title: std::fs::read(place.join("edid"))
                .ok()
                .and_then(|edid| title(&edid)),
            modes,
            preferred,
        });
    }
    found.sort_by(|one, other| zestlogin::arrangement::by_name(&one.name, &other.name));
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_title_is_read() {
        let mut edid = vec![0; 128];
        assert_eq!(title(&edid), None);
        edid[72..77].copy_from_slice(&TITLE);
        edid[77..90].copy_from_slice(b"DELL U2720Q\n ");
        assert_eq!(title(&edid).unwrap(), "DELL U2720Q");
        assert_eq!(title(&edid[..80]), None);
    }

    #[test]
    fn a_mode_is_listed_once() {
        let modes = shapes("1920x1080\n1920x1080\nwrong\n1280x720\n");
        let texts: Vec<_> = modes.iter().map(Shape::text).collect();
        assert_eq!(texts, ["1920x1080", "1280x720"]);
        let fast = Shape {
            rate: Some(144),
            ..modes[0]
        };
        assert_eq!(fast.text(), "1920x1080@144");
    }
}
