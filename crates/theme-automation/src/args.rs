//! The launch options that give an MCP session its folders, as clap types for `themecraft-cli mcp` to flatten.

use std::ffi::OsString;
use std::path::PathBuf;

use clap::Args;
use clap::builder::{OsStringValueParser, TypedValueParser};
use craft_mcp::roots::{AccessError, Roots};

/// What a headless session may touch. Without a root, that direction of file access is refused; without `--library`
/// the theme library is not available (built-in themes stay readable).
#[derive(Args, Clone, Debug, Default)]
pub struct AutomationArgs {
    /// Ordered folders automation may read theme files from; repeat for more roots (none without it)
    #[arg(long, value_name = "DIR", value_parser = root_path())]
    pub automation_read_root: Vec<PathBuf>,
    /// The folder automation may write theme files to (none without it)
    #[arg(long, value_name = "DIR", value_parser = root_path())]
    pub automation_write_root: Option<PathBuf>,
    /// Let a headless session use the theme library (the themes every Craft app shows)
    #[arg(long)]
    pub library: bool,
}

fn root_path() -> impl TypedValueParser<Value = PathBuf> {
    OsStringValueParser::new()
        .try_map(|value: OsString| if value.is_empty() { Err("root needs a non-empty directory".to_owned()) } else { Ok(PathBuf::from(value)) })
}

impl AutomationArgs {
    /// The roots, opened; a root that cannot be used is an error before the server answers.
    pub fn roots(&self) -> Result<Roots, AccessError> {
        let write: Vec<PathBuf> = self.automation_write_root.iter().cloned().collect();
        Roots::new(&self.automation_read_root, &write)
    }
}
