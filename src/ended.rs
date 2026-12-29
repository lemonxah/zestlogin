use serde::{Deserialize, Serialize};

pub const ENDED: &str = "ZESTLOGIN_ENDED";
pub const JOURNAL: &str = "zestlogin-session";

const SHORT: u64 = 5;
const EARLY: u64 = 60;
const LONGEST: usize = 24;
const SHELL_SIGNALS: i32 = 128;
const CRASHES: [i32; 7] = [4, 5, 6, 7, 8, 11, 31];

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Report {
    pub session: String,
    pub is_desktop: bool,
    pub was_stopped: bool,
    pub code: Option<i32>,
    pub signal: Option<i32>,
    pub problem: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Ended {
    pub report: Report,
    pub seconds: u64,
}

impl Report {
    fn signal(&self) -> Option<i32> {
        self.signal
            .or_else(|| self.code.map(|code| code - SHELL_SIGNALS))
            .filter(|signal| *signal > 0)
    }

    fn has_crashed(&self) -> bool {
        self.signal()
            .is_some_and(|signal| CRASHES.contains(&signal))
    }

    fn has_failed(&self) -> bool {
        self.signal().is_none() && self.code.is_some_and(|code| code != 0)
    }

    pub fn name(&self) -> String {
        let mut name: String = self.session.chars().take(LONGEST).collect();
        if name.len() < self.session.len() {
            name.push('…');
        }
        name
    }

    pub fn cause(&self) -> String {
        if self.has_crashed() {
            format!(" (signal {})", self.signal().unwrap_or_default())
        } else if self.has_failed() {
            format!(" (exit code {})", self.code.unwrap_or_default())
        } else {
            String::new()
        }
    }
}

impl Ended {
    pub fn is_a_failure(&self) -> bool {
        let report = &self.report;
        if report.problem.is_some() {
            return true;
        }
        if !report.is_desktop || report.was_stopped {
            return false;
        }
        report.has_crashed()
            || self.seconds < SHORT
            || (report.has_failed() && self.seconds < EARLY)
    }

    pub fn write(&self) -> String {
        serde_json::to_string(self).unwrap_or_default()
    }

    pub fn read(text: &str) -> Option<Self> {
        serde_json::from_str(text).ok()
    }

    pub fn of_the_environment() -> Option<Self> {
        Self::read(&std::env::var(ENDED).ok()?)
    }

    pub fn time(&self) -> String {
        match self.seconds {
            seconds @ ..60 => format!("{seconds} s"),
            seconds @ ..3600 => format!("{} min", seconds / 60),
            seconds => format!("{} h", seconds / 3600),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ended(seconds: u64, code: Option<i32>, signal: Option<i32>) -> Ended {
        Ended {
            report: Report {
                session: "Hyprland".into(),
                is_desktop: true,
                code,
                signal,
                ..Report::default()
            },
            seconds,
        }
    }

    #[test]
    fn a_session_that_ends_at_once_or_crashes_is_a_failure() {
        for wrong in [
            ended(1, Some(0), None),
            ended(30, Some(1), None),
            ended(9000, None, Some(11)),
            ended(9000, Some(134), None),
        ] {
            assert!(wrong.is_a_failure(), "{wrong:?}");
        }
    }

    #[test]
    fn a_session_that_is_left_is_no_failure() {
        let mut stopped = ended(1, Some(0), None);
        stopped.report.was_stopped = true;
        let mut console = ended(1, Some(130), None);
        console.report.is_desktop = false;
        for good in [
            ended(600, Some(0), None),
            ended(600, Some(1), None),
            ended(600, None, Some(15)),
            ended(600, Some(143), None),
            stopped,
            console,
        ] {
            assert!(!good.is_a_failure(), "{good:?}");
        }
    }

    #[test]
    fn a_session_that_does_not_open_is_a_failure_of_any_kind() {
        let mut console = ended(0, None, None);
        console.report.is_desktop = false;
        console.report.problem = Some("no".into());
        assert!(console.is_a_failure());
    }

    #[test]
    fn a_report_survives_the_environment() {
        let ended = ended(65, Some(1), None);
        assert_eq!(Ended::read(&ended.write()), Some(ended.clone()));
        assert_eq!(ended.time(), "1 min");
        assert_eq!(ended.report.cause(), " (exit code 1)");
        assert_eq!(Ended::read("nonsense"), None);
    }

    #[test]
    fn a_long_name_is_cut() {
        let report = Report {
            session: "x".repeat(80),
            ..Report::default()
        };
        assert_eq!(report.name().chars().count(), LONGEST + 1);
    }
}
