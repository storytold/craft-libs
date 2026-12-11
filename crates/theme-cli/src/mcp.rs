//! `mcp`: the MCP server on stdio. Only the protocol goes to stdout.
//!
//! Route: without `--headless`, tools go to the open ThemeCraft window when its own *Allow Agent Control* setting
//! accepts agents, whether or not the suite's `AI-MCP` flag is on or the ArtCraft Launcher lists ThemeCraft; when the
//! window is closed or refuses agents, the closed-app choice (`--when-closed` or the saved one) or a headless session
//! serves. With `--headless`, always a headless session. `session.info` says which route and why.

use craft_control::agents::WhenAppClosed;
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
    if args.automation.automation_read_root.is_empty() || args.automation.automation_write_root.is_none() {
        return Err(Error::Usage("mcp needs both --automation-read-root and --automation-write-root: files are confined to them".into()));
    }
    let roots = args.automation.roots().map_err(|e| Error::Usage(e.to_string()))?;
    let server = if !args.headless {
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
        ThemecraftMcp::headless(Headless::new(store, Files::Confined(roots)).with_reason("headless: --headless"))
    };
    let runtime = tokio::runtime::Builder::new_multi_thread().enable_all().build()?;
    runtime.block_on(server.serve_stdio()).map_err(|e| Error::Failed(format!("error: mcp: {e}")))
}
