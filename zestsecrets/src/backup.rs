use crate::vault::write;
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};

const DAY: u64 = 24 * 60 * 60;
const NEWEST: usize = 5;
const NAME: &str = "secrets-";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Kept {
    pub time: u64,
    pub file: PathBuf,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Keep {
    Daily,
    Always,
}

fn place(folder: &Path, time: u64) -> PathBuf {
    folder.join(format!("{NAME}{time}"))
}

pub fn list(folder: &Path) -> io::Result<Vec<Kept>> {
    let entries = match std::fs::read_dir(folder) {
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
        entries => entries?,
    };
    let mut copies = Vec::new();
    for entry in entries {
        let name = entry?.file_name();
        let time = name.to_str().and_then(|name| name.strip_prefix(NAME));
        if let Some(time) = time.and_then(|time| time.parse().ok()) {
            let file = place(folder, time);
            copies.push(Kept { time, file });
        }
    }
    copies.sort_by_key(|copy| std::cmp::Reverse(copy.time));
    Ok(copies)
}

pub fn is_due(folder: &Path, now: u64) -> io::Result<bool> {
    let copies = list(folder)?;
    Ok(!copies.iter().any(|copy| copy.time.abs_diff(now) < DAY))
}

pub fn keep(folder: &Path, bytes: &[u8], now: u64) -> io::Result<()> {
    let copies = list(folder)?;
    let is_taken = |time: &u64| copies.iter().any(|copy| copy.time == *time);
    let time = (now..).find(|time| !is_taken(time)).unwrap_or(now);
    write(&place(folder, time), bytes)?;
    for copy in list(folder)?.iter().skip(NEWEST) {
        std::fs::remove_file(&copy.file)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn times(folder: &Path) -> Vec<u64> {
        let copies = list(folder).unwrap();
        copies.iter().map(|copy| copy.time).collect()
    }

    #[test]
    fn the_newest_copies_are_kept() {
        let folder = tempfile::tempdir().unwrap();
        let folder = folder.path().join("backup");
        assert!(times(&folder).is_empty());
        for (number, bytes) in [b"one", b"two", b"six"].iter().enumerate() {
            keep(&folder, *bytes, 1_000_000 + number as u64).unwrap();
        }
        std::fs::write(folder.join("secrets-more"), "").unwrap();
        for _ in 0..4 {
            keep(&folder, b"more", 2_000_000).unwrap();
        }
        let newest = [2_000_003, 2_000_002, 2_000_001, 2_000_000, 1_000_002];
        assert_eq!(times(&folder), newest);
        let copies = list(&folder).unwrap();
        assert_eq!(std::fs::read(&copies[4].file).unwrap(), b"six");
        assert!(folder.join("secrets-more").exists());
    }

    #[test]
    fn a_copy_is_due_after_a_day_or_with_a_wrong_clock() {
        let folder = tempfile::tempdir().unwrap();
        let folder = folder.path();
        assert!(is_due(folder, 1_000_000).unwrap());
        keep(folder, b"one", 1_000_000).unwrap();
        assert!(!is_due(folder, 1_000_000 + DAY - 1).unwrap());
        assert!(is_due(folder, 1_000_000 + DAY).unwrap());
        assert!(is_due(folder, 1_000_000 - DAY).unwrap());
    }
}
