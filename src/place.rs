use std::path::PathBuf;

pub const SEAT: &str = "seat0";
pub const HOME: u8 = 1;
const SOCKETS: &str = "/run/zestlogin/socket";
const LAST: u8 = 63;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Place {
    pub seat: String,
    pub console: Option<u8>,
}

impl Default for Place {
    fn default() -> Self {
        Self::console(HOME)
    }
}

impl Place {
    pub fn console(number: u8) -> Self {
        Self {
            seat: SEAT.to_owned(),
            console: Some(number),
        }
    }

    pub fn seat(name: &str) -> Self {
        Self {
            seat: name.to_owned(),
            console: (name == SEAT).then_some(HOME),
        }
    }

    pub fn arguments(&self) -> Vec<String> {
        match self.console {
            Some(number) => vec!["--console".to_owned(), number.to_string()],
            None => vec!["--seat".to_owned(), self.seat.clone()],
        }
    }

    pub fn terminal(&self) -> Option<String> {
        self.console.map(|number| format!("/dev/tty{number}"))
    }

    pub fn socket(&self) -> PathBuf {
        match self.console {
            Some(HOME) => SOCKETS.into(),
            Some(number) => format!("{SOCKETS}-tty{number}").into(),
            None => format!("{SOCKETS}-{}", self.seat).into(),
        }
    }

    pub fn environment(&self) -> Vec<String> {
        let mut environment = vec![format!("XDG_SEAT={}", self.seat)];
        environment.extend(self.console.map(|number| format!("XDG_VTNR={number}")));
        environment
    }
}

pub fn is_a_seat(name: &str) -> bool {
    let fits = |letter: char| letter.is_ascii_alphanumeric() || "-_".contains(letter);
    name.strip_prefix("seat")
        .is_some_and(|rest| !rest.is_empty() && rest.len() < 64 && rest.chars().all(fits))
}

pub fn read_console(number: &str) -> Option<u8> {
    number
        .parse()
        .ok()
        .filter(|number| (1..=LAST).contains(number))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_place_has_a_socket_of_its_own() {
        let places = [
            Place::default(),
            Place::console(7),
            Place::seat("seat1"),
            Place::seat("seat-left"),
        ];
        for place in &places {
            let same = places.iter().filter(|one| one.socket() == place.socket());
            assert_eq!(same.count(), 1);
        }
        assert_eq!(Place::seat(SEAT), Place::default());
    }

    #[test]
    fn only_the_first_seat_has_consoles() {
        assert_eq!(
            Place::console(7).environment(),
            ["XDG_SEAT=seat0", "XDG_VTNR=7"]
        );
        assert_eq!(Place::seat("seat1").environment(), ["XDG_SEAT=seat1"]);
        assert_eq!(Place::seat("seat1").terminal(), None);
        assert_eq!(Place::console(7).terminal().as_deref(), Some("/dev/tty7"));
    }

    #[test]
    fn names_of_seats_and_numbers_of_consoles_are_checked() {
        for good in ["seat0", "seat1", "seat-usb_2"] {
            assert!(is_a_seat(good), "{good}");
        }
        for wrong in ["", "seat", "chair1", "seat/../x", "seat 1"] {
            assert!(!is_a_seat(wrong), "{wrong}");
        }
        assert_eq!(read_console("7"), Some(7));
        for wrong in ["0", "64", "x", "-1"] {
            assert_eq!(read_console(wrong), None);
        }
    }
}
