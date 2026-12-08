//! ThemeCraft's side of agents in the open window, as `themecraft-cli mcp` reads it: the agent settings the app saved
//! (the `[agents]` table of its `config.toml`, [`AgentSettings`]) and whether the person lets agents in now. The switch,
//! the connection file and the link host are the framework's (`craft_control::agents`); adding ThemeCraft to MCP
//! clients is the ArtCraft Launcher's job.

use std::path::{Path, PathBuf};

use craft_control::agents::{AgentSettings, agents_allowed, launcher_allows, mcp_flag};
use craft_settings::paths::{self, Location, Portable, Probe};

/// The id the ArtCraft Launcher's app list names ThemeCraft by, and ThemeCraft's settings id.
pub const LAUNCHER_APP_ID: &str = "themecraft";

/// The settings table the app saves [`AgentSettings`] in.
const SECTION: &str = "agents";
/// The largest settings file read; a larger one counts as unreadable.
const MAX_BYTES: u64 = 1 << 20;

/// The folder ThemeCraft keeps its settings, its connection file and its token in; `None` when there is none.
pub fn settings_dir() -> Option<PathBuf> {
    paths::resolve(LAUNCHER_APP_ID, &Portable::DEFAULT, &Location::Auto, &Probe::default()).dir
}

/// The agent settings saved in `dir`: defaults when nothing is saved or the file or the table is unreadable (the CLI
/// must not fail over the app's settings).
pub fn read_agent_settings(dir: &Path) -> AgentSettings {
    let path = dir.join("config.toml");
    let Ok(file) = std::fs::File::open(&path) else { return AgentSettings::default() };
    let mut text = String::new();
    if std::io::Read::read_to_string(&mut std::io::Read::take(file, MAX_BYTES), &mut text).is_err() {
        return AgentSettings::default();
    }
    let Ok(doc) = craft_settings::document::parse(&text) else { return AgentSettings::default() };
    doc.get(SECTION).and_then(|table| toml_edit::de::from_str(&table.to_string()).ok()).unwrap_or_default()
}

/// Whether agents may use the open window now ([`agents_allowed`]): with the suite's `AI-MCP` flag the launcher's
/// switch, without it always (ThemeCraft has no earlier consent setting to honour). Allow Agent Control off still
/// refuses them ([`AgentSettings::allow_agent_control`]).
pub fn agents_allowed_now() -> bool {
    agents_allowed(mcp_flag(), launcher_allows(LAUNCHER_APP_ID), true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use craft_control::agents::WhenAppClosed;

    #[test]
    fn settings_come_from_the_agents_table_or_default() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(read_agent_settings(dir.path()), AgentSettings::default());
        std::fs::write(dir.path().join("config.toml"), "not toml [").unwrap();
        assert_eq!(read_agent_settings(dir.path()), AgentSettings::default());
        std::fs::write(dir.path().join("config.toml"), "[agents]\nwhenAppClosed = \"error\"\nreadRoot = \"/in\"\n").unwrap();
        let settings = read_agent_settings(dir.path());
        assert_eq!(settings.when_app_closed, WhenAppClosed::Error);
        assert_eq!(settings.read_folder(), Some(PathBuf::from("/in")));
        // A table of the wrong shape falls back to the defaults.
        std::fs::write(dir.path().join("config.toml"), "[agents]\nwhenAppClosed = 5\n").unwrap();
        assert_eq!(read_agent_settings(dir.path()), AgentSettings::default());
    }
}
