//! `themecraft-cli mcp` with the open window: tools go to the open ThemeCraft when the person lets agents use it, found
//! through its connection file, and otherwise to a headless session. The file is looked up again before every tool
//! call, so the app may start, quit or move to another port while the MCP client stays connected. While agents may use
//! the app but it is closed, the closed-app choice (`--when-closed` or the saved setting) starts it, serves a headless
//! session or reports an error; a session that went headless stays headless.
//!
//! The lookup is the framework's, shared by every Craft app (`craft_control::agents::Live`); this module supplies
//! ThemeCraft's parts: its saved settings, its window client ([`Bridge`]) and its headless session ([`Headless`]).

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use craft_control::agents::{self, AgentFolders, Consent, HeadlessFolders, Route, Window};
use craft_mcp::roots::Roots;
use craft_theme_store::Store;

use crate::agent_link;
use crate::bridge::Bridge;
use crate::headless::{Files, Headless};

pub use craft_control::agents::{LAUNCH_TIMEOUT, LaunchFn, WhenAppClosed};

/// The app's name in the lookup's messages.
const APP_NAME: &str = "ThemeCraft";
/// The desktop app's file name beside the CLI (without `.exe`).
const APP_EXE: &str = "themecraft";

/// Opens the theme library for a headless session (`--library`).
pub type OpenStore = Box<dyn Fn() -> Store + Send + Sync>;

/// What [`Live`] needs.
#[non_exhaustive]
pub struct LiveConfig {
    /// The app's settings folder: connection file, token and saved settings.
    pub config_dir: PathBuf,
    /// Overrides the saved closed-app choice (`--when-closed`).
    pub when_closed: Option<WhenAppClosed>,
    /// The folders a headless session may use (`--automation-read-root`, repeatable, and `--automation-write-root`);
    /// while agents may use the app, they override its folders.
    pub read_roots: Vec<PathBuf>,
    /// See `read_roots`.
    pub write_root: Option<PathBuf>,
    /// Starts the app; `None` when this install can't.
    pub launch: Option<LaunchFn>,
    /// How long a started app may take to answer.
    pub launch_timeout: Duration,
    /// The default agent folder for an empty folder setting (`Documents/ArtCraft/Agents/ThemeCraft`); tests replace it.
    pub default_folder: Option<PathBuf>,
    /// Opens the library for a headless session; `None` leaves the library ungranted.
    pub open_store: Option<OpenStore>,
}

impl LiveConfig {
    /// A configuration for the settings folder `config_dir`.
    pub fn new(config_dir: PathBuf) -> Self {
        LiveConfig {
            config_dir,
            when_closed: None,
            read_roots: Vec::new(),
            write_root: None,
            launch: None,
            launch_timeout: LAUNCH_TIMEOUT,
            default_folder: agents::default_folder(APP_NAME),
            open_store: None,
        }
    }
}

/// Where a tool call goes once [`Live::resolve`] has run.
#[derive(Clone)]
pub(crate) enum Target {
    Window(Arc<Bridge>),
    Headless(Arc<Mutex<Headless>>),
}

impl From<Route<Arc<Bridge>, Arc<Mutex<Headless>>>> for Target {
    fn from(route: Route<Arc<Bridge>, Arc<Mutex<Headless>>>) -> Self {
        match route {
            Route::Window(window) => Target::Window(window),
            Route::Headless(host) => Target::Headless(host),
        }
    }
}

type Shared = agents::Live<Arc<Bridge>, Arc<Mutex<Headless>>>;

/// The route choice for one MCP session.
pub struct Live {
    shared: Arc<Shared>,
    config_dir: PathBuf,
    default_folder: Option<PathBuf>,
}

impl Live {
    /// The lookup over `cfg`.
    pub fn new(cfg: LiveConfig) -> Self {
        let LiveConfig { config_dir, when_closed, read_roots, write_root, launch, launch_timeout, default_folder, open_store } = cfg;
        // ThemeCraft's own setting is the only consent (`Live::resolve` also requires `allow_agent_control`).
        let consent = move |dir: &Path| Consent::new(true, agent_link::read_agent_settings(dir));
        let connect = |w: &Window| Bridge::new(&w.addr(), w.token.clone()).map(Arc::new);
        let settings_dir = config_dir.clone();
        let headless = move |folders: &HeadlessFolders| {
            let reason = if agent_link::read_agent_settings(&settings_dir).allow_agent_control {
                "headless: no window"
            } else {
                "headless: window refuses agents"
            };
            let write: Vec<PathBuf> = folders.write.iter().cloned().collect();
            let roots = Roots::new(&folders.read, &write).map_err(|e| e.to_string())?;
            Ok(Arc::new(Mutex::new(Headless::new(open_store.as_ref().map(|open| open()), Files::Confined(roots)).with_reason(reason))))
        };
        let mut shared = agents::LiveConfig::new(APP_NAME, config_dir.clone(), consent, connect, headless);
        shared.when_closed = when_closed;
        shared.read_roots = read_roots;
        shared.write_root = write_root;
        shared.launch = launch;
        shared.launch_timeout = launch_timeout;
        shared.default_folder = default_folder.clone();
        Live { shared: Arc::new(agents::Live::new(shared)), config_dir, default_folder }
    }

    /// The folders the open window lets agents use: its saved agent folders, the default one for an empty setting.
    /// Reads the settings file, so it runs off the async runtime.
    pub(crate) async fn window_folders(&self) -> Result<AgentFolders, String> {
        let (dir, default) = (self.config_dir.clone(), self.default_folder.clone());
        tokio::task::spawn_blocking(move || agent_link::read_agent_settings(&dir).folders_with(default.as_deref()))
            .await
            .map_err(|e| format!("task failed: {e}"))
    }

    /// The server's `instructions` sentence about files: the open window confines them to its own agent folders, so the
    /// roots the server was started with serve only a headless session. Names the folders as saved (the default folder
    /// is not created here).
    pub(crate) fn folder_note(&self) -> String {
        let settings = agent_link::read_agent_settings(&self.config_dir);
        let show =
            |folder: Option<PathBuf>| folder.or_else(|| self.default_folder.clone()).map_or_else(|| "none".to_owned(), |p| p.display().to_string());
        format!(
            " In the open ThemeCraft window, files are confined to its agent folders (read: {}; write: {}), not to --automation-read-root and --automation-write-root, which serve only a headless session.",
            show(settings.read_folder()),
            show(settings.write_folder())
        )
    }

    /// Where calls go now, as the last [`Self::resolve`] left it.
    pub(crate) fn current(&self) -> Option<Target> {
        self.shared.current().map(Target::from)
    }

    /// Finds the app (or applies the closed-app choice) before a tool call. The error is the tool's result. The lookup
    /// blocks (file reads, a loopback probe, polling while the app starts), so it runs off the async runtime.
    pub(crate) async fn resolve(&self) -> Result<(), String> {
        let shared = Arc::clone(&self.shared);
        tokio::task::spawn_blocking(move || shared.resolve().map(|_| ())).await.map_err(|e| format!("task failed: {e}"))?
    }
}

/// How to start the desktop app that ships with the CLI at `cli` (detached, with no standard streams).
pub fn launcher(cli: &Path) -> Option<LaunchFn> {
    agents::launcher(cli, APP_EXE)
}
