//! `mcp`: the MCP server on stdio. Only the protocol goes to stdout.
//!
//! Route, as every Craft app's `<id>-cli mcp` chooses it: with the suite's `AI-MCP` flag on and no `--headless`, tools go
//! to the open ThemeCraft window when the person lets agents use it, and otherwise (by `--when-closed` or the saved
//! choice) to a headless session; without the flag, or with `--headless`, always to a headless session.

use craft_control::agents::{WhenAppClosed, mcp_flag};
use craft_theme_automation::live::{self, LiveConfig};
use craft_theme_automation::{Files, Headless, ThemecraftMcp, agent_link};
use craft_theme_store::{Store, StoreOptions, SuiteDir};

use crate::args::{McpArgs, WhenClosed};
use crate::error::{Error, Result};

fn open_store(dir: &SuiteDir) -> Store {
    Store::open(dir, StoreOptions::new(concat!("themecraft-cli ", env!("CARGO_PKG_VERSION"))))
}

/// Serves until the client disconnects. A root that cannot be used is a usage error, before the server answers.
pub(crate) fn serve(dir: &SuiteDir, args: &McpArgs) -> Result {
    let roots = args.automation.roots().map_err(|e| Error::Usage(e.to_string()))?;
    let server = if !args.headless && mcp_flag() {
        let config_dir = agent_link::settings_dir().ok_or_else(|| Error::Failed("error: mcp: can't find ThemeCraft's settings folder".into()))?;
        let mut config = LiveConfig::new(config_dir);
        config.when_closed = args.when_closed.map(|choice| match choice {
            WhenClosed::Launch => WhenAppClosed::Launch,
            WhenClosed::Headless => WhenAppClosed::Headless,
            WhenClosed::Error => WhenAppClosed::Error,
        });
        config.read_roots.clone_from(&args.automation.automation_read_root);
        config.write_root.clone_from(&args.automation.automation_write_root);
        config.launch = std::env::current_exe().ok().and_then(|exe| live::launcher(&exe));
        if args.automation.library {
            let dir = dir.clone();
            config.open_store = Some(Box::new(move || open_store(&dir)));
        }
        ThemecraftMcp::live(config)
    } else {
        let store = args.automation.library.then(|| open_store(dir));
        ThemecraftMcp::headless(Headless::new(store, Files::Confined(roots)))
    };
    let runtime = tokio::runtime::Builder::new_multi_thread().enable_all().build()?;
    runtime.block_on(server.serve_stdio()).map_err(|e| Error::Failed(format!("error: mcp: {e}")))
}
