//! Commands on the theme library folder without the app: the CLI's `run` and a headless MCP session.

use std::path::{Path, PathBuf};

use craft_mcp::roots::{Access, Roots};
use craft_theme::format::{self, MAX_SHARED_THEME_BYTES};
use craft_theme::{ThemeDef, ThemeId, builtins};
use craft_theme_store::{Accepted, Scope, SelectionChange, Store};

use crate::error::{Code, CommandError};
use crate::host::{Committed, Host, Listed, Loaded, Origin, Route, SessionInfo};
use crate::plan::Planned;

/// Which files `library.import` and `theme.exportTheme` may use.
#[derive(Clone, Debug)]
pub enum Files {
    /// Any path the user names: the CLI's `run`; a relative path resolves against the working directory.
    Trusted,
    /// Paths inside the automation roots only (an MCP session). A relative path is taken against each root of its
    /// kind in turn; with no root of a kind, that kind of access is refused.
    Confined(Roots),
}

impl Files {
    /// `path` resolved for `access` as the policy allows: `outside-roots` when it may not be used.
    pub fn resolve(&self, path: &Path, access: Access) -> Result<PathBuf, CommandError> {
        let roots = match self {
            // A relative path is the process working directory's, and results show it absolute.
            Files::Trusted => {
                return if path.is_absolute() {
                    Ok(path.to_path_buf())
                } else {
                    let cwd = std::env::current_dir().map_err(|e| CommandError::invalid(format!("io: {e}")))?;
                    Ok(cwd.join(path))
                };
            }
            Files::Confined(roots) => roots,
        };
        let candidate = if path.is_absolute() {
            path.to_path_buf()
        } else {
            let of_kind = match access {
                Access::Read => roots.read(),
                Access::Write => roots.write(),
            };
            let joined: Vec<PathBuf> = of_kind.iter().map(|root| root.join(path)).collect();
            match access {
                Access::Read => joined.iter().find(|p| p.exists()).or(joined.first()).cloned(),
                Access::Write => joined.first().cloned(),
            }
            .unwrap_or_else(|| path.to_path_buf())
        };
        Ok(roots.check(&candidate, access)?)
    }

    /// Writes `bytes` at `path` resolved for writing; returns the path written.
    pub fn write(&self, path: &Path, bytes: &[u8]) -> Result<PathBuf, CommandError> {
        let path = self.resolve(path, Access::Write)?;
        std::fs::write(&path, bytes).map_err(|e| CommandError::invalid(format!("io: {e}")))?;
        Ok(path)
    }
}

/// The bytes of the theme file at `path` for `library.import`: `not-found` when it can't be read, `invalid` (detail
/// `too-large`) past the shared-file limit.
pub fn read_import(path: &Path) -> Result<Vec<u8>, CommandError> {
    let too_large = std::fs::metadata(path).map(|m| m.len() > MAX_SHARED_THEME_BYTES as u64);
    match too_large {
        Err(_) => Err(CommandError::new(Code::NotFound).detail(path.display().to_string())),
        Ok(true) => Err(CommandError::invalid("too-large")),
        Ok(false) => std::fs::read(path).map_err(|e| CommandError::invalid(format!("io: {e}"))),
    }
}

/// `path` as `theme.exportTheme` writes it: a path with no extension gets `.crafttheme`.
pub fn export_path(path: &Path) -> PathBuf {
    if path.extension().is_some() { path.to_path_buf() } else { path.with_extension(format::THEME_EXTENSION) }
}

/// [`format::builtin_copy`] for an import: only `as_copy`, and a missing copy name is `invalid: name`.
pub fn builtin_copy(bytes: &[u8], as_copy: bool) -> Option<Result<ThemeDef, CommandError>> {
    if !as_copy {
        return None;
    }
    format::builtin_copy(bytes).map(|copy| copy.ok_or_else(|| CommandError::invalid("name")))
}

/// Writes `file` at `path`, refused with `exists` when a file is there and not `replace`.
pub fn write_shared(file: &format::ThemeFile, path: &Path, replace: bool) -> Result<(), CommandError> {
    if path.exists() && !replace {
        return Err(CommandError::new(Code::Exists).detail(path.display().to_string()));
    }
    std::fs::write(path, format::write(file)?).map_err(|e| CommandError::invalid(format!("io: {e}")))
}

/// The headless host: the theme library through a [`Store`], only when the library was granted, and files by
/// [`Files`]. Built-ins are readable without the grant; every write and every library theme needs it.
pub struct Headless {
    store: Option<Store>,
    files: Files,
    last: Option<ThemeId>,
    reason: String,
}

impl Headless {
    /// A host on `store` (`None`: the library is not granted) using files as `files` allows.
    pub fn new(store: Option<Store>, files: Files) -> Self {
        Headless { store, files, last: None, reason: "headless".into() }
    }

    /// This session with `reason` as what `session.info` says about why the route is headless.
    #[must_use]
    pub fn with_reason(mut self, reason: impl Into<String>) -> Self {
        self.reason = reason.into();
        self
    }

    /// The theme the last command loaded or made.
    pub fn last(&self) -> Option<&ThemeId> {
        self.last.as_ref()
    }

    fn store(&mut self) -> Result<&mut Store, CommandError> {
        self.store.as_mut().ok_or_else(|| CommandError::new(Code::NoLibrary))
    }

    /// `path` resolved for `access` as the file policy allows.
    fn path(&self, path: &Path, access: Access) -> Result<PathBuf, CommandError> {
        self.files.resolve(path, access)
    }
}

fn builtin(id: &ThemeId) -> Option<&'static ThemeDef> {
    builtins().iter().find(|theme| &theme.id == id)
}

impl Host for Headless {
    fn info(&self) -> SessionInfo {
        let (trusted_paths, read_roots, write_roots) = match &self.files {
            Files::Trusted => (true, Vec::new(), Vec::new()),
            Files::Confined(roots) => (false, roots.read().to_vec(), roots.write().to_vec()),
        };
        SessionInfo { route: Route::Headless, reason: self.reason.clone(), library: self.store.is_some(), trusted_paths, read_roots, write_roots }
    }

    fn shown(&self) -> Option<ThemeId> {
        None
    }

    fn list(&mut self) -> Result<Vec<Listed>, CommandError> {
        let mut out: Vec<Listed> = builtins().iter().map(|theme| Listed { theme: theme.clone(), origin: Origin::Builtin }).collect();
        if let Some(store) = &mut self.store {
            out.extend(store.library().entries.into_iter().map(|entry| Listed { theme: entry.theme, origin: Origin::Library }));
        }
        Ok(out)
    }

    fn load(&mut self, id: &ThemeId) -> Result<Loaded, CommandError> {
        if id.is_builtin() {
            let theme = builtin(id).ok_or_else(|| CommandError::new(Code::NotFound).detail(id.to_string()))?;
            let base = theme.based_on.as_ref().and_then(|on| builtin(&on.id)).cloned();
            self.last = Some(id.clone());
            return Ok(Loaded { file: format::to_file(theme)?, stamp: None, base });
        }
        let store = self.store()?;
        // The stamp is read before the bytes: a save between the two makes the commit fail as a conflict rather than
        // write over it.
        let stamp = store
            .theme_stamp(id)
            .map_err(|e| CommandError::invalid(format!("io: {e}")))?
            .ok_or_else(|| CommandError::new(Code::NotFound).detail(id.to_string()))?;
        let record = store.load_theme(id)?;
        let file = format::parse(&record.bytes)?;
        let base = file.theme.based_on.as_ref().and_then(|on| store.theme(&on.id));
        self.last = Some(id.clone());
        Ok(Loaded { file, stamp: Some(stamp), base })
    }

    fn commit(&mut self, loaded: &Loaded, planned: &Planned) -> Result<Committed, CommandError> {
        let id = &loaded.theme().id;
        let Some(stamp) = loaded.stamp else {
            return Err(CommandError::new(Code::BuiltinReadOnly).next("theme.new").detail(id.to_string()));
        };
        let store = self.store()?;
        let theme = planned.apply(loaded.theme())?;
        if &theme == loaded.theme() {
            return Ok(Committed { version: theme.version, changed: false });
        }
        let text = format::write(&loaded.file.next_save(theme))?;
        let saved = store.save_theme(id, text.as_bytes(), stamp)?;
        Ok(Committed { version: saved.record.theme.version, changed: true })
    }

    fn create(&mut self, theme: ThemeDef) -> Result<ThemeId, CommandError> {
        let store = self.store()?;
        let text = format::write(&format::to_file(&theme)?)?;
        let imported = store.import(text.as_bytes(), true)?;
        let id = imported.record.theme.id;
        self.last = Some(id.clone());
        Ok(id)
    }

    fn import(&mut self, path: &Path, as_copy: bool) -> Result<ThemeId, CommandError> {
        let path = self.path(path, Access::Read)?;
        self.store()?;
        let bytes = read_import(&path)?;
        if let Some(theme) = builtin_copy(&bytes, as_copy) {
            return self.create(theme?);
        }
        let store = self.store()?;
        let imported = store.import(&bytes, as_copy)?;
        let id = imported.record.theme.id;
        self.last = Some(id.clone());
        Ok(id)
    }

    fn export(&mut self, id: &ThemeId, path: &Path, replace: bool) -> Result<PathBuf, CommandError> {
        let path = self.path(path, Access::Write)?;
        // The file Export › Theme File writes: built-ins name built-in sets only, so they carry none.
        let file = match builtin(id) {
            Some(theme) => format::to_file(theme)?,
            None if id.is_builtin() => return Err(CommandError::new(Code::NotFound).detail(id.to_string())),
            None => self.store()?.export_shared(id)?.0,
        };
        write_shared(&file, &path, replace)?;
        Ok(path)
    }

    fn selection(&mut self) -> Result<Accepted, CommandError> {
        let store = self.store()?;
        // A damaged selection file shows the store's last state.
        let _ = store.load_selection();
        Ok(store.accepted().clone())
    }

    fn use_theme(&mut self, scope: Scope, change: SelectionChange) -> Result<(), CommandError> {
        let store = self.store()?;
        // A damaged selection file is replaced by the write; the store keeps its last state meanwhile.
        let _ = store.load_selection();
        let base = store.accepted().clone();
        store.update(&base, scope, change)?;
        Ok(())
    }

    fn show_in_apps(&mut self, id: &ThemeId, shown: bool) -> Result<(), CommandError> {
        let store = self.store()?;
        let _ = store.load_selection();
        store.show_in_apps(id, shown)?;
        Ok(())
    }

    fn delete(&mut self, id: &ThemeId) -> Result<bool, CommandError> {
        if id.is_builtin() {
            return Err(CommandError::new(Code::BuiltinReadOnly).detail(id.to_string()));
        }
        self.store()?.delete(id)?;
        Ok(true)
    }
}
