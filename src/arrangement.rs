use serde::{Deserialize, Serialize};
use std::cmp::Ordering;
use std::fs::Permissions;
use std::io;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Towards {
    Left,
    Right,
    Up,
    Down,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Arrangement {
    pub rows: Vec<Vec<String>>,
}

pub fn by_name(one: &str, other: &str) -> Ordering {
    let split = |name: &str| {
        let start = name.trim_end_matches(|c: char| c.is_ascii_digit()).len();
        let number: u64 = name[start..].parse().unwrap_or(0);
        (name[..start].to_owned(), number)
    };
    split(one).cmp(&split(other))
}

impl Arrangement {
    pub fn load(file: &Path) -> Self {
        match std::fs::read_to_string(file) {
            Ok(text) => Self::parse(&text),
            Err(error) => {
                if error.kind() != io::ErrorKind::NotFound {
                    eprintln!("zestlogin: {}: {error}", file.display());
                }
                Self::default()
            }
        }
    }

    pub fn save(&self, file: &Path) -> io::Result<()> {
        let new = file.with_extension("new");
        std::fs::write(&new, self.text())?;
        std::fs::set_permissions(&new, Permissions::from_mode(0o644))?;
        std::fs::rename(new, file)
    }

    pub fn parse(text: &str) -> Self {
        Self {
            rows: text
                .lines()
                .map(|line| line.split_whitespace().map(str::to_owned).collect())
                .collect(),
        }
        .without_repeats()
    }

    pub fn text(&self) -> String {
        self.rows.iter().map(|row| row.join(" ") + "\n").collect()
    }

    pub fn without_repeats(self) -> Self {
        let mut clean = Self::default();
        for names in self.rows {
            let mut row: Vec<String> = Vec::new();
            for name in names {
                if clean.place(&name).is_none() && !row.contains(&name) {
                    row.push(name);
                }
            }
            if !row.is_empty() {
                clean.rows.push(row);
            }
        }
        clean
    }

    fn place(&self, name: &str) -> Option<(usize, usize)> {
        self.rows
            .iter()
            .enumerate()
            .find_map(|(row, names)| Some((row, names.iter().position(|known| known == name)?)))
    }

    pub fn add(&mut self, name: &str) {
        if self.place(name).is_some() {
            return;
        }
        match self.rows.last_mut() {
            Some(row) => row.push(name.to_owned()),
            None => self.rows.push(vec![name.to_owned()]),
        }
    }

    pub fn of(&self, present: &[&str]) -> Self {
        let rows = self
            .rows
            .iter()
            .map(|row| {
                row.iter()
                    .filter(|name| present.contains(&name.as_str()))
                    .cloned()
                    .collect::<Vec<_>>()
            })
            .filter(|row| !row.is_empty())
            .collect();
        let mut arrangement = Self { rows };
        let mut names = present.to_vec();
        names.sort_by(|one, other| by_name(one, other));
        for name in names {
            arrangement.add(name);
        }
        arrangement
    }

    pub fn merge(&mut self, arranged: &Self) {
        let mut merged = arranged.clone();
        for row in &self.rows {
            for (column, name) in row.iter().enumerate() {
                if merged.place(name).is_some() {
                    continue;
                }
                let before = row[..column]
                    .iter()
                    .rev()
                    .find_map(|known| merged.place(known));
                match before {
                    Some((row, column)) => merged.rows[row].insert(column + 1, name.clone()),
                    None => merged.add(name),
                }
            }
        }
        *self = merged;
    }

    pub fn shift(&mut self, name: &str, towards: Towards) {
        let Some((row, column)) = self.place(name) else {
            return;
        };
        match towards {
            Towards::Left if column > 0 => self.rows[row].swap(column, column - 1),
            Towards::Right if column + 1 < self.rows[row].len() => {
                self.rows[row].swap(column, column + 1);
            }
            Towards::Left | Towards::Right => {}
            Towards::Up | Towards::Down => {
                let up = towards == Towards::Up;
                let edge = if up { 0 } else { self.rows.len() - 1 };
                if row == edge && self.rows[row].len() == 1 {
                    return;
                }
                let name = self.rows[row].remove(column);
                if row == edge {
                    let at = if up { 0 } else { self.rows.len() };
                    self.rows.insert(at, vec![name]);
                    return;
                }
                let target = if up { row - 1 } else { row + 1 };
                let at = column.min(self.rows[target].len());
                self.rows[target].insert(at, name);
                self.rows.retain(|row| !row.is_empty());
            }
        }
    }

    pub fn after(&self, name: &str) -> Option<&str> {
        let all: Vec<&String> = self.rows.iter().flatten().collect();
        let at = all.iter().position(|known| *known == name)?;
        all.get((at + 1) % all.len()).map(|name| name.as_str())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_saved_arrangement_reads_back_without_repeats() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("monitors");
        assert_eq!(Arrangement::load(&file), Arrangement::default());
        let arrangement = Arrangement::parse("D\nA B C A\n\nB\n");
        assert_eq!(arrangement.text(), "D\nA B C\n");
        arrangement.save(&file).unwrap();
        assert_eq!(Arrangement::load(&file), arrangement);
    }

    #[test]
    fn monitors_move_within_and_between_rows() {
        let mut arrangement = Arrangement::parse("A B C");
        for (name, towards, wanted) in [
            ("A", Towards::Right, "B A C\n"),
            ("B", Towards::Left, "B A C\n"),
            ("A", Towards::Up, "A\nB C\n"),
            ("A", Towards::Up, "A\nB C\n"),
            ("C", Towards::Up, "A C\nB\n"),
            ("B", Towards::Up, "B A C\n"),
            ("C", Towards::Down, "B A\nC\n"),
            ("C", Towards::Down, "B A\nC\n"),
            ("nobody", Towards::Down, "B A\nC\n"),
        ] {
            arrangement.shift(name, towards);
            assert_eq!(arrangement.text(), wanted, "{name} {towards:?}");
        }
    }

    #[test]
    fn the_next_monitor_follows_the_rows() {
        let arrangement = Arrangement::parse("D\nA B");
        assert_eq!(arrangement.after("D"), Some("A"));
        assert_eq!(arrangement.after("B"), Some("D"));
        assert_eq!(arrangement.after("E"), None);
    }

    #[test]
    fn new_monitors_are_added_by_name() {
        let arrangement = Arrangement::default().of(&["DP-10", "DP-9", "DP-1"]);
        assert_eq!(arrangement.text(), "DP-1 DP-9 DP-10\n");
        let saved = Arrangement::parse("DP-2 DP-3 DP-1");
        assert_eq!(saved.of(&["DP-1", "DP-2", "DP-3"]), saved);
        assert_eq!(
            saved.of(&["DP-1", "DP-4", "DP-3"]).text(),
            "DP-3 DP-1 DP-4\n"
        );
    }

    #[test]
    fn unplugged_monitors_keep_their_place() {
        let mut saved = Arrangement::parse("A B C");
        let mut arranged = saved.of(&["A", "C"]);
        arranged.shift("A", Towards::Right);
        saved.merge(&arranged);
        assert_eq!(saved.text(), "C A B\n");
    }
}
