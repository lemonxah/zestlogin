use crate::arrangement::Arrangement;
use iced::{Point, Rectangle, Size};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use std::io::BufRead;

pub const TITLE: &str = "zestlogin";
const MAIN: &str = "zestlogin on ";
const BEHIND: &str = "zestlogin behind ";

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Monitor {
    pub name: String,
    pub width: f32,
    pub height: f32,
    #[serde(default)]
    pub x: f32,
    #[serde(default)]
    pub y: f32,
    #[serde(default)]
    pub scale: f32,
}

impl Monitor {
    pub fn area(&self) -> Rectangle {
        Rectangle::new(
            Point::new(self.x, self.y),
            Size::new(self.width, self.height),
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Place {
    pub main: bool,
    pub monitor: String,
}

impl Place {
    pub fn main(monitor: &str) -> Self {
        Self {
            main: true,
            monitor: monitor.to_owned(),
        }
    }

    pub fn behind(monitor: &str) -> Self {
        Self {
            main: false,
            monitor: monitor.to_owned(),
        }
    }

    pub fn title(&self) -> String {
        let start = if self.main { MAIN } else { BEHIND };
        format!("{start}{}", self.monitor)
    }

    pub fn read(title: &str) -> Option<Self> {
        title
            .strip_prefix(MAIN)
            .map(Self::main)
            .or_else(|| title.strip_prefix(BEHIND).map(Self::behind))
    }
}

pub fn monitor_of(title: &str) -> Option<&str> {
    [MAIN, BEHIND]
        .into_iter()
        .find_map(|start| title.strip_prefix(start))
}

pub type Rows = Vec<Vec<Monitor>>;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Told {
    Monitors(Rows),
    Layout(usize),
    Asleep(bool),
    Shown(bool),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Wish {
    Arrange(Arrangement),
    Layout(usize),
}

pub fn main_monitor<'a>(rows: &'a [Vec<Monitor>], wanted: Option<&str>) -> Option<&'a Monitor> {
    let area = |monitor: &Monitor| monitor.width * monitor.height;
    rows.iter()
        .flatten()
        .find(|monitor| Some(monitor.name.as_str()) == wanted)
        .or_else(|| {
            rows.iter().flatten().reduce(|largest, monitor| {
                if area(monitor) > area(largest) {
                    monitor
                } else {
                    largest
                }
            })
        })
}

pub fn write(message: &impl Serialize) -> String {
    let mut line = serde_json::to_string(message).unwrap_or_default();
    line.push('\n');
    line
}

pub fn next<T: DeserializeOwned>(from: &mut impl BufRead) -> Option<T> {
    let mut line = String::new();
    loop {
        line.clear();
        if from.read_line(&mut line).ok()? == 0 {
            return None;
        }
        match serde_json::from_str(&line) {
            Ok(message) => return Some(message),
            Err(error) => eprintln!("zestlogin: a message about the monitors is wrong: {error}"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn monitor(name: &str, width: f32, height: f32) -> Monitor {
        Monitor {
            name: name.into(),
            width,
            height,
            ..Monitor::default()
        }
    }

    #[test]
    fn the_wanted_monitor_is_the_main_one_or_else_the_largest() {
        let monitors = [
            vec![
                monitor("DP-2", 1920.0, 1080.0),
                monitor("DP-3", 2560.0, 1440.0),
            ],
            vec![monitor("DP-1", 1920.0, 1080.0)],
        ];
        let main = |rows: &[Vec<Monitor>], wanted| {
            main_monitor(rows, wanted).map(|monitor| monitor.name.clone())
        };
        assert_eq!(main(&monitors, Some("DP-1")).as_deref(), Some("DP-1"));
        assert_eq!(main(&monitors, Some("DP-9")).as_deref(), Some("DP-3"));
        assert_eq!(main(&monitors, None).as_deref(), Some("DP-3"));
        let same = [monitors[0][..1].to_vec(), monitors[1].clone()];
        assert_eq!(main(&same, None).as_deref(), Some("DP-2"));
        assert_eq!(main(&[], None), None);
    }

    #[test]
    fn a_title_names_the_place_of_a_window() {
        for place in [Place::main("DP-3"), Place::behind("HDMI-A-1")] {
            assert_eq!(Place::read(&place.title()), Some(place));
        }
        assert_eq!(Place::read(TITLE), None);
    }

    #[test]
    fn messages_are_read_line_by_line() {
        let lists: [Rows; 3] = [
            vec![vec![monitor("DP-1", 1.0, 2.0)]],
            vec![],
            vec![
                vec![monitor("a", 3.0, 4.0), monitor("b", 5.0, 6.0)],
                vec![monitor("c", 7.0, 8.0)],
            ],
        ];
        let text = format!(
            "{}nonsense\n{}{}",
            write(&lists[0]),
            write(&lists[1]),
            write(&lists[2])
        );
        let mut from = text.as_bytes();
        for list in lists {
            assert_eq!(next(&mut from), Some(list));
        }
        assert_eq!(next::<Rows>(&mut from), None);
    }
}
