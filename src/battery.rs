use std::path::Path;

pub const FOLDER: &str = "/sys/class/power_supply";

const LOW: u8 = 15;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Battery {
    pub level: u8,
    pub charges: bool,
}

impl Battery {
    pub fn is_low(self) -> bool {
        self.level <= LOW && !self.charges
    }

    pub fn read(folder: &Path) -> Option<Self> {
        let mut levels: Vec<u32> = Vec::new();
        let mut charges = false;
        for supply in std::fs::read_dir(folder).ok()?.filter_map(Result::ok) {
            let read = |name: &str| {
                std::fs::read_to_string(supply.path().join(name))
                    .map(|text| text.trim().to_owned())
                    .unwrap_or_default()
            };
            if read("type") != "Battery" || read("scope") == "Device" {
                continue;
            }
            levels.extend(read("capacity").parse::<u32>());
            charges |= ["Charging", "Full", "Not charging"].contains(&read("status").as_str());
        }
        let count = u32::try_from(levels.len())
            .ok()
            .filter(|count| *count > 0)?;
        let level = (levels.iter().sum::<u32>() / count).min(100);
        Some(Self {
            level: u8::try_from(level).unwrap_or(100),
            charges,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn supply(folder: &Path, name: &str, files: &[(&str, &str)]) {
        let folder = folder.join(name);
        std::fs::create_dir(&folder).unwrap();
        for (file, text) in files {
            std::fs::write(folder.join(file), format!("{text}\n")).unwrap();
        }
    }

    #[test]
    fn the_batteries_of_the_computer_are_read_and_not_those_of_a_mouse() {
        let folder = tempfile::tempdir().unwrap();
        let read = || Battery::read(folder.path());
        assert_eq!(read(), None);
        supply(folder.path(), "AC", &[("type", "Mains"), ("online", "1")]);
        let mouse = [("type", "Battery"), ("scope", "Device"), ("capacity", "3")];
        supply(folder.path(), "hidpp_battery_0", &mouse);
        assert_eq!(read(), None);
        let first = [
            ("type", "Battery"),
            ("capacity", "10"),
            ("status", "Discharging"),
        ];
        supply(folder.path(), "BAT0", &first);
        assert!(read().unwrap().is_low());
        let second = [
            ("type", "Battery"),
            ("capacity", "91"),
            ("status", "Charging"),
        ];
        supply(folder.path(), "BAT1", &second);
        let both = Battery {
            level: 50,
            charges: true,
        };
        assert_eq!(read(), Some(both));
        assert!(!both.is_low());
    }
}
