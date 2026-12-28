use crate::look::read_owned;
use nix::sys::signal::{Signal, kill};
use nix::unistd::{Pid, User, getpid};
use std::path::Path;

const WAITING: &[u8] = b"--pam-login";

fn is_enabled(settings: &str) -> bool {
    let mut group = "";
    let mut enabled = true;
    for line in settings.lines().map(str::trim) {
        if line.starts_with('[') {
            group = line;
        } else if let Some((name, value)) = line.split_once('=')
            && group == "[Wallet]"
            && name.trim() == "Enabled"
        {
            enabled = !matches!(
                value.trim().to_lowercase().as_str(),
                "false" | "0" | "off" | "no"
            );
        }
    }
    enabled
}

pub fn is_used(user: &User) -> bool {
    let settings = read_owned(&user.dir.join(".config/kwalletrc"), user.uid.as_raw());
    match settings {
        Ok(settings) => is_enabled(&String::from_utf8_lossy(&settings)),
        Err(_) => user.dir.join(".local/share/kwalletd").is_dir(),
    }
}

pub fn end_waiting() {
    let Ok(group) = std::fs::read_to_string("/proc/self/cgroup") else {
        return;
    };
    let Some(group) = group.lines().find_map(|line| line.strip_prefix("0::/")) else {
        return;
    };
    if !group.contains("/session-") {
        return;
    }
    let list = Path::new("/sys/fs/cgroup").join(group).join("cgroup.procs");
    let programs = std::fs::read_to_string(list).unwrap_or_default();
    let programs = programs.lines().filter_map(|line| line.parse().ok());
    for program in programs.map(Pid::from_raw).filter(|id| *id != getpid()) {
        let words = std::fs::read(format!("/proc/{program}/cmdline")).unwrap_or_default();
        if words.split(|byte| *byte == 0).any(|word| word == WAITING) {
            let _ = kill(program, Signal::SIGTERM);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nix::unistd::getuid;

    #[test]
    fn a_disabled_wallet_is_left_alone() {
        for (settings, enabled) in [
            ("[Wallet]\nEnabled=true\n", true),
            ("[Wallet]\nFirst Use=false\n", true),
            ("[Wallet]\nEnabled=false\n[Other]\nEnabled=true\n", false),
            ("[Wallet]\n Enabled = False \n", false),
            ("[Other]\nEnabled=false\n", true),
            ("", true),
        ] {
            assert_eq!(is_enabled(settings), enabled, "{settings}");
        }
    }

    #[test]
    fn a_wallet_is_used_when_there_are_settings_or_wallets() {
        let folder = tempfile::tempdir().unwrap();
        let mut user = User::from_uid(getuid()).unwrap().unwrap();
        user.dir = folder.path().to_owned();
        assert!(!is_used(&user));
        std::fs::create_dir_all(user.dir.join(".local/share/kwalletd")).unwrap();
        assert!(is_used(&user));
        std::fs::create_dir(user.dir.join(".config")).unwrap();
        let settings = user.dir.join(".config/kwalletrc");
        std::fs::write(&settings, "[Wallet]\nEnabled=false\n").unwrap();
        assert!(!is_used(&user));
        std::fs::write(&settings, "[Wallet]\nEnabled=true\n").unwrap();
        assert!(is_used(&user));
    }
}
