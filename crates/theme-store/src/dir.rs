//! Where the suite theme folder is.

#[cfg(not(target_arch = "wasm32"))]
use std::ffi::OsString;
use std::path::Path;
#[cfg(not(target_arch = "wasm32"))]
use std::path::PathBuf;

/// Overrides the suite theme folder. Set but empty: themes stay in memory and nothing on disk is
/// read or written, so tests and agents never touch the real folder.
pub const SUITE_DIR_ENV: &str = "CRAFT_SUITE_DIR";

/// Which rule chose the folder.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DirSource {
    /// [`SUITE_DIR_ENV`] named a folder.
    Env,
    /// [`SUITE_DIR_ENV`] was set but empty: in memory.
    IsolatedByEnv,
    /// The app runs without a disk store (tests, portable installs): in memory.
    IsolatedByApp,
    /// `ArtCraft/themes` in the platform's local config folder.
    Platform,
    /// The platform has no config folder: in memory.
    NoPlatformFolder,
    /// [`SuiteDir::at`] or [`SuiteDir::memory`].
    Explicit,
    /// Web builds: the page's localStorage.
    Web,
    /// Web builds whose page has no localStorage it may use (a worker, private modes, a sandboxed frame): in memory.
    NoBrowserStorage,
}

/// How much of the browser's storage the suite may take, in UTF-8 bytes of keys and values (never fewer than the
/// browser's own count of UTF-16 units). Browsers give a site about 5 million characters, shared by everything it
/// stores; the rest stays free for app settings and drafts. A library write that would take the suite's items past
/// it fails with `io::ErrorKind::QuotaExceeded`; selection writes are never refused by it, so a full library never
/// stops a pick.
pub const BROWSER_BUDGET: usize = 3_000_000;

/// Where the suite's files are.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Place {
    Memory,
    #[cfg(not(target_arch = "wasm32"))]
    Folder(PathBuf),
    /// The page's localStorage, one item per file under `ArtCraft/themes/`.
    #[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
    Browser,
}

/// The suite theme folder, the browser's storage in web builds, or in memory when there is neither.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SuiteDir {
    place: Place,
    source: DirSource,
}

impl SuiteDir {
    /// The folder the desktop shells open, in this order: [`SUITE_DIR_ENV`] (empty means in
    /// memory); in memory when `app_isolated`; else `ArtCraft/themes` under the local config
    /// folder (`~/.config` on Linux and the BSDs, `~/Library/Application Support` on macOS,
    /// `%LOCALAPPDATA%` on Windows).
    #[cfg(not(target_arch = "wasm32"))]
    pub fn resolve(app_isolated: bool) -> SuiteDir {
        Self::resolve_from(std::env::var_os(SUITE_DIR_ENV), app_isolated, dirs::config_local_dir())
    }

    /// Web builds keep the suite in the page's localStorage; in memory when `app_isolated` or when the page has no
    /// localStorage it may use.
    #[cfg(target_arch = "wasm32")]
    pub fn resolve(app_isolated: bool) -> SuiteDir {
        if app_isolated {
            SuiteDir { place: Place::Memory, source: DirSource::IsolatedByApp }
        } else if craft_settings::LocalStorage::available() {
            SuiteDir { place: Place::Browser, source: DirSource::Web }
        } else {
            SuiteDir { place: Place::Memory, source: DirSource::NoBrowserStorage }
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn resolve_from(env: Option<OsString>, app_isolated: bool, config_local: Option<PathBuf>) -> SuiteDir {
        match env {
            Some(v) if v.is_empty() => SuiteDir { place: Place::Memory, source: DirSource::IsolatedByEnv },
            Some(v) => SuiteDir { place: Place::Folder(PathBuf::from(v)), source: DirSource::Env },
            None if app_isolated => SuiteDir { place: Place::Memory, source: DirSource::IsolatedByApp },
            None => match config_local {
                Some(base) => SuiteDir { place: Place::Folder(base.join("ArtCraft").join("themes")), source: DirSource::Platform },
                None => SuiteDir { place: Place::Memory, source: DirSource::NoPlatformFolder },
            },
        }
    }

    /// A given folder, such as a test's temporary one.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn at(path: impl Into<PathBuf>) -> SuiteDir {
        SuiteDir { place: Place::Folder(path.into()), source: DirSource::Explicit }
    }

    /// An in-memory suite with no folder, for tests.
    pub fn memory() -> SuiteDir {
        SuiteDir { place: Place::Memory, source: DirSource::Explicit }
    }

    /// The folder; `None` in memory and in the browser.
    pub fn path(&self) -> Option<&Path> {
        match &self.place {
            #[cfg(not(target_arch = "wasm32"))]
            Place::Folder(path) => Some(path),
            Place::Memory | Place::Browser => None,
        }
    }

    /// Whether the suite lives in memory, so nothing outlives the process.
    pub fn is_memory(&self) -> bool {
        self.place == Place::Memory
    }

    /// Whether the suite lives in the page's localStorage.
    pub fn is_browser(&self) -> bool {
        self.place == Place::Browser
    }

    /// Where the folder came from.
    pub fn source(&self) -> DirSource {
        self.source
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {}
