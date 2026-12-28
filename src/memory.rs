use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs::Permissions;
use std::io;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Memory {
    pub user: Option<String>,
    pub sessions: BTreeMap<String, String>,
}

impl Memory {
    pub fn load(file: &Path) -> Self {
        std::fs::read_to_string(file)
            .ok()
            .and_then(|text| toml::from_str(&text).ok())
            .unwrap_or_default()
    }

    pub fn save(&self, file: &Path) -> io::Result<()> {
        let text = toml::to_string(self).map_err(io::Error::other)?;
        let part = file.with_extension("part");
        std::fs::write(&part, text)?;
        std::fs::set_permissions(&part, Permissions::from_mode(0o600))?;
        std::fs::rename(part, file)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_saved_is_loaded() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("last.toml");
        assert_eq!(Memory::load(&file), Memory::default());
        let mut memory = Memory {
            user: Some("sam".into()),
            ..Memory::default()
        };
        memory.sessions.insert("sam".into(), "hyprland".into());
        memory.save(&file).unwrap();
        assert_eq!(Memory::load(&file), memory);
        std::fs::write(&file, "user = [").unwrap();
        assert_eq!(Memory::load(&file), Memory::default());
    }
}
