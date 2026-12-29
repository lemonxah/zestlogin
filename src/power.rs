use serde::Deserialize;
use std::process::Command;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Power {
    Suspend,
    Restart,
    ShutDown,
}

impl Power {
    pub const ALL: [Self; 3] = [Self::Suspend, Self::Restart, Self::ShutDown];

    pub fn name(self) -> &'static str {
        match self {
            Self::Suspend => "suspend",
            Self::Restart => "restart",
            Self::ShutDown => "shut-down",
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Self::Suspend => "Suspend",
            Self::Restart => "Restart",
            Self::ShutDown => "Shut down",
        }
    }

    pub fn needs_a_second_press(self) -> bool {
        self != Self::Suspend
    }

    pub fn run(self) -> Result<(), String> {
        let verb = match self {
            Self::Suspend => "suspend",
            Self::Restart => "reboot",
            Self::ShutDown => "poweroff",
        };
        let output = Command::new("systemctl")
            .args(["--no-ask-password", verb])
            .output()
            .map_err(|error| format!("systemctl: {error}"))?;
        if output.status.success() {
            Ok(())
        } else {
            let text = String::from_utf8_lossy(&output.stderr);
            Err(text
                .lines()
                .next()
                .unwrap_or("systemctl failed")
                .trim()
                .to_owned())
        }
    }
}
