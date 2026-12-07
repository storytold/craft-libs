//! `mcp`: the MCP server on stdio. Only the protocol goes to stdout.

use craft_theme_automation::{Files, Headless, ThemecraftMcp};
use craft_theme_store::{Store, StoreOptions, SuiteDir};

use crate::args::McpArgs;
use crate::error::{Error, Result};

/// Serves until the client disconnects. A root that cannot be used is a usage error, before the server answers.
/// The open-window route is not available yet, so every session is headless whatever `--when-closed` says.
pub(crate) fn serve(dir: &SuiteDir, args: &McpArgs) -> Result {
    let roots = args.automation.roots().map_err(|e| Error::Usage(e.to_string()))?;
    let store = args.automation.library.then(|| Store::open(dir, StoreOptions::new(concat!("themecraft-cli ", env!("CARGO_PKG_VERSION")))));
    let host = Headless::new(store, Files::Confined(roots));
    let runtime = tokio::runtime::Builder::new_multi_thread().enable_all().build()?;
    runtime.block_on(ThemecraftMcp::headless(host).serve_stdio()).map_err(|e| Error::Failed(format!("error: mcp: {e}")))
}
