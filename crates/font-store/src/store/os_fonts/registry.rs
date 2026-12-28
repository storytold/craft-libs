//! Where the OS keeps a list of the user's fonts besides their folder: on Windows the user's font
//! registry key and the fonts loaded into the session.

use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Registry {
    Windows,
    /// Values and loaded fonts of the current test ([`stand_in`]), with the rules of
    /// `craft_font_os_windows`.
    #[cfg(test)]
    StandIn,
}

impl Registry {
    /// The path the font value `name` holds, when there is one.
    pub(super) fn registered(self, name: &str) -> Option<PathBuf> {
        match self {
            Self::Windows => craft_font_os_windows::registered(name),
            #[cfg(test)]
            Self::StandIn => stand_in::registered(name),
        }
    }

    /// Gives the font value `name` to the file at `path`, then loads it. The value stays when the
    /// font can't be loaded.
    pub(super) fn register(self, name: &str, path: &Path) -> std::io::Result<()> {
        match self {
            Self::Windows => craft_font_os_windows::register(name, path),
            #[cfg(test)]
            Self::StandIn => stand_in::register(name, path),
        }
    }

    /// Unloads the font at `path` and deletes the font value `name` while it holds that path.
    pub(super) fn unregister(self, name: &str, path: &Path) -> std::io::Result<()> {
        match self {
            Self::Windows => craft_font_os_windows::unregister(name, path),
            #[cfg(test)]
            Self::StandIn => {
                stand_in::unregister(name, path);
                Ok(())
            }
        }
    }

    /// Unloads the font at `path`, so that the file can be replaced or deleted.
    pub(super) fn unload(self, path: &Path) {
        match self {
            Self::Windows => craft_font_os_windows::unload(path),
            #[cfg(test)]
            Self::StandIn => stand_in::unload(path),
        }
    }

    /// Tells the session's windows that the fonts changed, off the calling thread.
    pub(super) fn announce(self) {
        if self == Self::Windows {
            let _ = std::thread::Builder::new().name("font-change".into()).spawn(craft_font_os_windows::broadcast_font_change);
        }
    }
}

/// The font values and loaded fonts of the test running on this thread.
#[cfg(test)]
pub(crate) mod stand_in {
    use std::cell::RefCell;
    use std::collections::BTreeMap;
    use std::path::{Path, PathBuf};

    #[derive(Default)]
    struct Session {
        values: BTreeMap<String, PathBuf>,
        loaded: Vec<PathBuf>,
        /// How many more fonts load before one is refused.
        refuse_after: Option<usize>,
    }

    thread_local! {
        static SESSION: RefCell<Session> = RefCell::default();
    }

    fn with<R>(f: impl FnOnce(&mut Session) -> R) -> R {
        SESSION.with_borrow_mut(f)
    }

    /// Loads `fonts` more fonts, then refuses one.
    pub(crate) fn refuse_after(fonts: usize) {
        with(|s| s.refuse_after = Some(fonts));
    }

    /// Whether a refusal asked for with [`refuse_after`] hasn't happened.
    pub(crate) fn still_refusing() -> bool {
        with(|s| s.refuse_after.is_some())
    }

    /// The files the font values hold, and the loaded files, both sorted and each once.
    pub(crate) fn fonts() -> (Vec<PathBuf>, Vec<PathBuf>) {
        let once = |mut paths: Vec<PathBuf>| {
            paths.sort();
            paths.dedup();
            paths
        };
        with(|s| (once(s.values.values().cloned().collect()), once(s.loaded.clone())))
    }

    /// The names of the font values.
    pub(crate) fn names() -> Vec<String> {
        with(|s| s.values.keys().cloned().collect())
    }

    pub(super) fn registered(name: &str) -> Option<PathBuf> {
        with(|s| s.values.get(name).cloned())
    }

    pub(super) fn register(name: &str, path: &Path) -> std::io::Result<()> {
        with(|s| {
            s.values.insert(name.to_string(), path.to_path_buf());
            let refused = s.refuse_after == Some(0);
            s.refuse_after = s.refuse_after.and_then(|n| n.checked_sub(1));
            if refused || !path.is_file() {
                return Err(std::io::Error::other("the font wasn't loaded"));
            }
            s.loaded.push(path.to_path_buf());
            Ok(())
        })
    }

    pub(super) fn unregister(name: &str, path: &Path) {
        unload(path);
        with(|s| s.values.retain(|n, p| n != name || p != path));
    }

    pub(super) fn unload(path: &Path) {
        with(|s| s.loaded.retain(|p| p != path));
    }
}
