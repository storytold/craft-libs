//! Writes the root scripts `craft_update::repo` runs, exactly as built, into a folder:
//! `cargo run -p craft-update --example repo_scripts -- <dir>`. `tests/repo-containers.sh`
//! runs them in distribution containers.

fn main() -> std::io::Result<()> {
    let dir = std::path::PathBuf::from(std::env::args_os().nth(1).unwrap_or_else(|| ".".into()));
    std::fs::write(dir.join("setup.sh"), craft_update::repo::SETUP_SCRIPT)?;
    std::fs::write(dir.join("flatpak-system.sh"), craft_update::repo::SYSTEM_FLATPAK_SCRIPT)
}
