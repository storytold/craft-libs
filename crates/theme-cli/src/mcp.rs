//! `mcp`: the MCP server on stdio, over a headless session on the theme library. Only the protocol goes to stdout.

use craft_theme_automation::{Files, Headless, ThemecraftMcp};
use craft_theme_store::{Store, StoreOptions, SuiteDir};

use crate::args::McpArgs;
use crate::error::{Error, Result};

/// Serves until the client disconnects. A root that cannot be used is a usage error, before the server answers.
pub(crate) fn serve(dir: &SuiteDir, args: &McpArgs) -> Result {
    if args.automation.automation_read_root.is_empty() || args.automation.automation_write_root.is_none() {
        return Err(Error::Usage("mcp needs both --automation-read-root and --automation-write-root: files are confined to them".into()));
    }
    let roots = args.automation.roots().map_err(|e| Error::Usage(e.to_string()))?;
    let store = args.automation.library.then(|| Store::open(dir, StoreOptions::new(concat!("themecraft-cli ", env!("CARGO_PKG_VERSION")))));
    let server = ThemecraftMcp::headless(Headless::new(store, Files::Confined(roots)));
    let runtime = tokio::runtime::Builder::new_multi_thread().enable_all().build()?;
    runtime.block_on(server.serve_stdio()).map_err(|e| Error::Failed(format!("error: mcp: {e}")))
}
