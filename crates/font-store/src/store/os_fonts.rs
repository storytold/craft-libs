//! Copies of a store family in the OS user font folder, for every app of the user, recorded in a
//! ledger (`os-fonts.json`) so that withdrawing one removes exactly what the store added.
//!
//! Crash safety: the ledger lists a copy as `adding` before it is made, and as `active` once it
//! is in place. Copies go to a dot-file (`.craft-<name>.part`, which neither fontconfig nor macOS
//! reads) and are renamed into place. The next call that changes the ledger settles every
//! `adding` entry: the temporary file goes; a file that has the new sha256 (or, for a
//! replacement, the old one) stays listed, as `active` where the OS has it registered or needs no
//! registration; one that can't be read stays listed as `adding`; any other is dropped from the
//! ledger and left alone. A copy being deleted or replaced is first kept as
//! `.craft-<name>.removing` and checked there, so a file changed at the last moment goes back; one
//! a crash leaves there goes back at the next change, unless another program wrote its place since.
//!
//! An update deletes nothing before every new copy is in place, registered and listed as `active`:
//! when a step before that fails, the new copies go and the earlier ones are what they were. A
//! withdrawal moves the copies aside, saves them as `adding` and `withdrawing`, deletes them, then
//! takes them out of the ledger. A failure, or a crash, puts back the ones not deleted yet. When
//! only the last save fails, the family is withdrawn all the same: the next change drops its
//! `withdrawing` entries, and an update makes no copies for it.
//!
//! On Windows each copy is also a per-user font value in the registry, which the ledger names
//! (listed before the copy is made, like the copy), loaded into the running session with
//! `AddFontResourceW`. Windows keeps a loaded font's file from being replaced or deleted, so a
//! copy is unloaded before either, and its value deleted before it is deleted. A copy that is
//! still in use elsewhere can't be deleted: the withdrawal fails with that error, every copy it
//! was taking out goes back, registered and loaded again, and the next withdrawal tries again. An
//! update that can't delete the earlier build's copy leaves it unregistered until the next one.
//!
//! Everything here blocks (hashing, copying, a catalog rescan): call it off the UI thread.

use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::fs::File;
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::SystemTime;

use craft_font_catalog::{Catalog, FaceInfo, FontEnv, Os, Source, read_faces};
use serde::{Deserialize, Serialize};

use super::{Caller, Cancel, Error, FontStore, InstalledFamily, InstalledFile, io};
use crate::Conflict;
use crate::source::{safe_dir, safe_file_name};
use crate::verify::VerifyError;

mod registry;
use registry::Registry;
#[cfg(test)]
pub(super) use registry::stand_in;

pub(super) const LEDGER: &str = "os-fonts.json";
const LEDGER_VERSION: u32 = 1;
pub(super) const MAX_LEDGER_BYTES: u64 = 16 << 20;
/// More than `withdrawing` and `replacing` add to a file in the ledger.
const WITHDRAWAL_BYTES: u64 = 128;

/// How the OS user font folder is laid out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OsFontLayout {
    /// One folder of files, each named `Craft-<family folder>-<file>`: `~/Library/Fonts`.
    Flat,
    /// A folder per family, `<folder>/<store family folder>/<file>`: `~/.local/share/fonts/Craft`,
    /// which fontconfig reads with its subfolders.
    Folders,
}

/// The OS user font folder the store copies families into, for every app of the user.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OsFontFolder {
    dir: PathBuf,
    layout: OsFontLayout,
    fc_cache: bool,
    /// Windows: each copy is a per-user font value in the registry and loaded into the session.
    registry: Option<Registry>,
}

impl OsFontFolder {
    /// The current user's font folder on the system `env` describes, or why the store can't add
    /// fonts to it:
    ///
    /// - macOS: `~/Library/Fonts`. Not in a sandboxed build (`APP_SANDBOX_CONTAINER_ID` is set),
    ///   such as the Mac App Store's.
    /// - Linux and the BSDs: `$XDG_DATA_HOME/fonts/Craft` (`~/.local/share/fonts/Craft`), and
    ///   `fc-cache` refreshes the user's font cache after each change when it is on `PATH`. In a
    ///   Flatpak, the host's folder (`$HOST_XDG_DATA_HOME`, else `~/.local/share`), only when
    ///   `/.flatpak-info` grants write access to it (`--filesystem=xdg-data/fonts:create`), and
    ///   without `fc-cache`. Not in a Snap (`SNAP` is set).
    /// - Windows 10 1809 and later: `%LOCALAPPDATA%\Microsoft\Windows\Fonts\Craft`, each copy
    ///   listed under `HKCU\Software\Microsoft\Windows NT\CurrentVersion\Fonts` and loaded into
    ///   the running session. Not in a packaged (MSIX) build.
    /// - Haiku and the web: not offered.
    pub fn for_env(env: &FontEnv) -> Result<Self, String> {
        let folder = Self::for_env_with(env, &|k| std::env::var_os(k).filter(|v| !v.is_empty()))?;
        if folder.registry.is_some() {
            craft_font_os_windows::check_supported()?;
        }
        Ok(folder)
    }

    /// [`OsFontFolder::for_env`], reading the variables `FontEnv` doesn't hold through `var`.
    pub(crate) fn for_env_with(env: &FontEnv, var: &dyn Fn(&str) -> Option<OsString>) -> Result<Self, String> {
        const NO_HOME: &str = "there is no home folder";
        match env.os {
            Os::MacOs => {
                if var("APP_SANDBOX_CONTAINER_ID").is_some() {
                    return Err("a sandboxed app (such as the Mac App Store build) can't add fonts to ~/Library/Fonts".into());
                }
                let home = env.home.as_ref().ok_or(NO_HOME)?;
                Ok(Self { dir: home.join("Library/Fonts"), layout: OsFontLayout::Flat, fc_cache: false, registry: None })
            }
            Os::Unix => {
                if var("SNAP").is_some() {
                    return Err("the Snap build can't write the user font folder".into());
                }
                let absolute = |p: &PathBuf| p.is_absolute();
                let local_share = env.home.as_ref().map(|h| h.join(".local/share"));
                let (data, fc_cache) = if env.flatpak {
                    let data = var("HOST_XDG_DATA_HOME").map(PathBuf::from).filter(absolute).or(local_share).ok_or(NO_HOME)?;
                    if !flatpak_can_write(&env.root.join(".flatpak-info"), env.home.as_deref(), &data) {
                        return Err("the Flatpak has no write access to the user font folder (--filesystem=xdg-data/fonts:create)".into());
                    }
                    (data, false)
                } else {
                    (env.xdg_data_home.clone().filter(absolute).or(local_share).ok_or(NO_HOME)?, true)
                };
                Ok(Self { dir: data.join("fonts/Craft"), layout: OsFontLayout::Folders, fc_cache, registry: None })
            }
            Os::Windows => {
                let local = env
                    .local_app_data
                    .clone()
                    .or_else(|| env.home.as_ref().map(|h| h.join("AppData").join("Local")))
                    .filter(|p| p.is_absolute())
                    .ok_or("there is no local app data folder")?;
                let dir = local.join("Microsoft").join("Windows").join("Fonts").join("Craft");
                Ok(Self { dir, layout: OsFontLayout::Folders, fc_cache: false, registry: Some(Registry::Windows) })
            }
            Os::Haiku | Os::None => Err("this system has no user font folder the store can add to".into()),
        }
    }

    /// A folder of `layout` at `dir`, with no font cache refresh: tests, and setups the platform
    /// rules don't cover.
    pub fn at(dir: impl Into<PathBuf>, layout: OsFontLayout) -> Self {
        Self { dir: dir.into(), layout, fc_cache: false, registry: None }
    }

    /// [`OsFontFolder::at`] laid out as on Windows, with the current test's font values and loaded
    /// fonts ([`stand_in`]).
    #[cfg(test)]
    pub(crate) fn like_windows(dir: impl Into<PathBuf>) -> Self {
        Self { registry: Some(Registry::StandIn), ..Self::at(dir, OsFontLayout::Folders) }
    }

    /// The folder.
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Where the copy of `file` of the store family in folder `family_dir` goes.
    fn path_for(&self, family_dir: &str, file: &str) -> PathBuf {
        match self.layout {
            OsFontLayout::Flat => self.dir.join(format!("Craft-{family_dir}-{file}")),
            OsFontLayout::Folders => self.dir.join(family_dir).join(file),
        }
    }

    /// Whether `path` is inside the folder and no folder on the way, nor `path` itself, is a
    /// symbolic link (a dangling one included), so that writes and deletes stay inside. With the
    /// `Folders` layout the store's own `Craft` folder counts too.
    fn no_links(&self, path: &Path) -> bool {
        self.no_links_above(path) && !is_link(path)
    }

    /// [`OsFontFolder::no_links`] for the folders on the way to `path` alone.
    fn no_links_above(&self, path: &Path) -> bool {
        let Ok(rest) = path.strip_prefix(&self.dir) else { return false };
        if rest.components().count() == 0 || !rest.components().all(|c| matches!(c, Component::Normal(_))) {
            return false;
        }
        let mut at = self.dir.clone();
        let mut check = Vec::new();
        if self.layout == OsFontLayout::Folders {
            check.push(at.clone());
        }
        for c in rest.components() {
            at.push(c);
            check.push(at.clone());
        }
        check.pop();
        !check.iter().any(|p| is_link(p))
    }

    /// Whether the ledger's `file` of the family in store folder `dir` is a copy the store may
    /// touch: where the store puts it, with no link on the way.
    fn owns(&self, dir: &str, file: &LedgerFile) -> bool {
        self.owns_place(dir, file) && !is_link(&file.path)
    }

    /// Whether the ledger's `file` is where the store puts it, in a folder with no link on the way.
    /// The file itself may be a link, so only the ones [`aside`] of it may be touched.
    fn owns_place(&self, dir: &str, file: &LedgerFile) -> bool {
        file.mechanism == Mechanism::Copy
            && safe_dir(dir)
            && safe_file_name(&file.store_file)
            && file.path == self.path_for(dir, &file.store_file)
            && self.no_links_above(&file.path)
    }

    /// The registry value name of the store file `file` with these faces, on Windows:
    /// `<full names joined by " & "> (TrueType)`, or `(OpenType)` for CFF outlines.
    fn registry_name(&self, path: &Path, file: &str, faces: &[FaceInfo]) -> Option<String> {
        self.registry?;
        let mut names: Vec<&str> = faces.iter().filter_map(|f| f.full_name.as_deref()).collect();
        names.dedup();
        let stem = Path::new(file).file_stem().map_or(file.into(), |s| s.to_string_lossy());
        let name = if names.is_empty() { stem.into_owned() } else { names.join(" & ") };
        let mut magic = [0u8; 4];
        let cff = File::open(path).and_then(|mut f| std::io::Read::read_exact(&mut f, &mut magic)).is_ok() && &magic == b"OTTO";
        Some(format!("{name} ({})", if cff { "OpenType" } else { "TrueType" }))
    }

    /// Registry values of `planned` that already hold a font other than the family's `earlier`
    /// files: conflicts.
    fn registry_conflicts(&self, planned: &[Planned], earlier: &[LedgerFile]) -> Vec<Conflict> {
        planned
            .iter()
            .filter_map(|p| {
                let held = self.registry?.registered(p.registry.as_deref()?)?;
                (!is_ours(&held, &p.path, earlier)).then_some(Conflict { postscript: None, path: held })
            })
            .collect()
    }

    /// Lists a copy in the registry and loads it into the session, where the OS needs that.
    fn register(&self, f: &LedgerFile) -> Result<(), Error> {
        match self.registry.zip(f.registry.as_deref()) {
            Some((registry, name)) => registry.register(name, &f.path).map_err(io(format!("registering {} with Windows", f.path.display()))),
            None => Ok(()),
        }
    }

    /// The file the copy's registry value names: another one once an update gave the value to a
    /// new build.
    fn registered(&self, f: &LedgerFile) -> Option<PathBuf> {
        self.registry?.registered(f.registry.as_deref()?)
    }

    /// Whether the copy's registry value names the copy.
    fn lists(&self, f: &LedgerFile) -> bool {
        self.registered(f).is_some_and(|held| same_path(&held, &f.path))
    }

    /// Registers and loads the copies again that were `listed` before a change that failed, except
    /// one another program changed or whose value it took.
    fn list_again<'a>(&self, listed: impl IntoIterator<Item = &'a LedgerFile>) {
        for f in listed {
            // A value whose file is gone is one the failed change left.
            let free = self.registered(f).is_none_or(|held| same_path(&held, &f.path) || held.try_exists().is_ok_and(|there| !there));
            if free
                && file_sha256(&f.path).as_ref() == Some(&f.sha256)
                && let Err(e) = self.register(f)
            {
                log::warn!("{} is in place, but isn't loaded: {e}", f.path.display());
            }
        }
    }

    /// Undoes [`OsFontFolder::register`] for a copy about to be deleted.
    fn unregister(&self, f: &LedgerFile) -> Result<(), Error> {
        match self.registry.zip(f.registry.as_deref()) {
            Some((registry, name)) => registry.unregister(name, &f.path).map_err(io(format!("unregistering {} from Windows", f.path.display()))),
            None => Ok(()),
        }
    }

    /// Unloads the file at `path` from the session before it is replaced, where the OS locks it.
    fn unload(&self, path: &Path) {
        if let Some(registry) = self.registry
            && path.exists()
        {
            registry.unload(path);
        }
    }

    /// Tells fontconfig, or the windows of a Windows session, off the calling thread. It isn't
    /// needed for correctness: fontconfig notices changed folders by their mtime.
    fn refresh(&self) {
        if let Some(registry) = self.registry {
            registry.announce();
        }
        if !self.fc_cache {
            return;
        }
        let fonts = self.dir.parent().unwrap_or(&self.dir).to_path_buf();
        let _ = std::thread::Builder::new().name("fc-cache".into()).spawn(move || {
            let _ = std::process::Command::new("fc-cache")
                .arg(fonts)
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status();
        });
    }
}

/// Whether two Windows paths are the same but for letter case.
fn same_path(a: &Path, b: &Path) -> bool {
    a.to_string_lossy().to_lowercase() == b.to_string_lossy().to_lowercase()
}

/// Whether the file `held` a registry value names is where the copy goes, or the family's copy of
/// an earlier build, whose name differs for a family an app made: unchanged, or gone.
fn is_ours(held: &Path, path: &Path, earlier: &[LedgerFile]) -> bool {
    let unchanged = |f: &LedgerFile| is_absent(&f.path) || file_sha256(&f.path).as_ref() == Some(&f.sha256);
    same_path(held, path) || earlier.iter().any(|f| f.mechanism == Mechanism::Copy && same_path(held, &f.path) && unchanged(f))
}

/// Whether `/.flatpak-info` grants write access to `<data>/fonts`. Its `filesystems=` entries
/// apply in order: `!name` revokes an earlier grant of `name`, and `:ro` grants no write.
fn flatpak_can_write(info: &Path, home: Option<&Path>, data: &Path) -> bool {
    let Some(bytes) = std::fs::metadata(info).ok().filter(|m| m.len() <= 1 << 20).and_then(|_| std::fs::read(info).ok()) else { return false };
    let text = String::from_utf8_lossy(&bytes);
    let fonts = data.join("fonts");
    let mut grants: Vec<(String, bool)> = Vec::new();
    for entry in text.lines().filter_map(|l| l.trim().strip_prefix("filesystems=")).flat_map(|l| l.split(';')) {
        let entry = entry.trim();
        let (revoke, entry) = match entry.strip_prefix('!') {
            Some(e) => (true, e),
            None => (false, entry),
        };
        let (name, mode) = entry.rsplit_once(':').unwrap_or((entry, "rw"));
        let name = name.trim_end_matches('/').to_string();
        grants.retain(|(n, _)| *n != name);
        if !revoke && !name.is_empty() {
            grants.push((name, mode != "ro"));
        }
    }
    let covers = |name: &str| -> bool {
        let base = match name {
            "host" => Some(PathBuf::from("/")),
            "home" => home.map(Path::to_path_buf),
            "xdg-data" => Some(data.to_path_buf()),
            _ => match (name.strip_prefix("xdg-data/"), name.strip_prefix("~/")) {
                (Some(sub), _) => Some(data.join(sub)),
                (None, Some(sub)) => home.map(|h| h.join(sub)),
                _ => Some(PathBuf::from(name)).filter(|p| p.is_absolute()),
            },
        };
        base.is_some_and(|b| fonts.starts_with(b))
    };
    grants.iter().any(|(name, write)| *write && covers(name))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
enum State {
    /// Listed before the copy; settled by the next change.
    Adding,
    Active,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Mechanism {
    /// The store copied the file to `path`.
    Copy,
    /// The system already has the same file at `path`: nothing was copied, and nothing is ever
    /// deleted for it.
    Present,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct LedgerFile {
    /// The file's name in the store family's folder.
    store_file: String,
    path: PathBuf,
    /// The store file's sha256.
    sha256: String,
    postscript: Vec<String>,
    mechanism: Mechanism,
    state: State,
    /// The sha256 of the earlier copy this one replaces, until the earlier one is deleted. It is
    /// `sha256` while the copy itself is still aside after a withdrawal that stopped, and another
    /// program put the same file in its place.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    replacing: Option<String>,
    /// Windows: the per-user font value in the registry that names the copy.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    registry: Option<String>,
    /// A withdrawal is taking the file out. Listed before a copy is deleted.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    withdrawing: bool,
}

impl LedgerFile {
    /// Whether a removal of the store files `files`, or of the whole family without them, takes
    /// this one.
    fn touched(&self, files: Option<&[String]>) -> bool {
        files.is_none_or(|names| names.contains(&self.store_file))
    }

    /// Whether a file with the sha256 `sha` is the copy, or the earlier one it replaces.
    fn is_copy(&self, sha: &str) -> bool {
        self.sha256 == sha || self.replacing.as_deref() == Some(sha)
    }

    /// Whether the copy is still aside after a withdrawal that stopped, which unregistered it, and
    /// something else is in its place. A registered font at that path is another program's.
    fn left_aside(&self) -> bool {
        let meta = std::fs::symlink_metadata;
        self.withdrawing && meta(&self.path).is_ok() && meta(&aside(&self.path, "removing")).is_ok_and(|m| m.is_file())
    }

    /// Deletes the copy that is [`LedgerFile::left_aside`]. `true` while it can't be read or
    /// deleted, so that the next change tries again; another file is left alone.
    fn keeps_left_aside(&self) -> bool {
        let removing = aside(&self.path, "removing");
        match file_sha256(&removing) {
            Some(sha) => self.is_copy(&sha) && std::fs::remove_file(&removing).is_err(),
            None => may_be_file(&removing),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct LedgerFamily {
    family: String,
    source: String,
    /// The family's folder in the store.
    dir: String,
    files: Vec<LedgerFile>,
}

impl LedgerFamily {
    fn is(&self, source: &str, name: &str) -> bool {
        self.source == source && self.family.to_lowercase() == name.to_lowercase()
    }

    fn copies(&self) -> impl Iterator<Item = &LedgerFile> {
        self.files.iter().filter(|f| f.mechanism == Mechanism::Copy)
    }

    fn has_copies_for_removal(&self, files: Option<&[String]>) -> bool {
        self.copies().any(|f| f.touched(files))
    }

    /// Whether a withdrawal is taking out every file.
    fn withdrawing(&self) -> bool {
        self.files.iter().all(|f| f.withdrawing)
    }

    /// Once the files are settled: a withdrawal that left a copy in place didn't go through, so the
    /// family stays available. After one that did, the references to system files go too. While a
    /// copy is still listed that may yet go back, they stay as they are.
    fn settle_withdrawal(&mut self) {
        let (mut stopped, mut waiting) = (false, false);
        for f in self.files.iter_mut().filter(|f| f.withdrawing && f.mechanism == Mechanism::Copy) {
            f.withdrawing = is_link(&f.path) || file_sha256(&f.path).as_ref() != Some(&f.sha256);
            stopped |= !f.withdrawing;
            waiting |= f.withdrawing;
        }
        self.files.retain_mut(|f| {
            if f.mechanism == Mechanism::Copy || !f.withdrawing {
                return true;
            }
            f.withdrawing = !stopped;
            stopped || waiting
        });
    }
}

#[derive(Clone, Default, Serialize, Deserialize)]
pub(super) struct Ledger {
    version: u32,
    families: Vec<LedgerFamily>,
}

impl Ledger {
    fn family(&self, source: &str, name: &str) -> Option<&LedgerFamily> {
        self.families.iter().find(|f| f.is(source, name))
    }

    /// Settles every `adding` entry and puts back files a crashed deletion left aside (see the
    /// module comment).
    fn settle(&mut self, folder: &OsFontFolder) {
        for family in &mut self.families {
            let dir = family.dir.clone();
            family.files.retain_mut(|f| {
                let owned = folder.owns(&dir, f);
                if owned {
                    if f.state == State::Active {
                        drop_replaced(f);
                    }
                    // An earlier copy that can't be deleted yet never goes back. The listed copy itself
                    // does, once the file another program put in its place is gone.
                    if f.state == State::Adding || f.replacing.as_ref().is_none_or(|sha| *sha == f.sha256) {
                        restore_removing(&f.path);
                    }
                }
                if f.mechanism == Mechanism::Present {
                    // The system copy is gone: the next make-available copies the file.
                    return !std::fs::metadata(&f.path).is_err_and(|e| is_absence(&e));
                }
                if f.state == State::Active {
                    return true;
                }
                if !owned {
                    // A link took the place of a copy that a withdrawal left aside.
                    return folder.owns_place(&dir, f) && f.left_aside() && f.keeps_left_aside();
                }
                let _ = std::fs::remove_file(aside(&f.path, "part"));
                // An update that stopped: the copy it replaced goes back, but not over a file another
                // program changed since. That one isn't the store's anymore, and stays.
                let replaced = aside(&f.path, "removing");
                if f.replacing.is_some() && file_sha256(&replaced) == f.replacing {
                    match file_sha256(&f.path) {
                        Some(sha) if sha != f.sha256 && f.replacing.as_ref() != Some(&sha) => {
                            let deleted = std::fs::remove_file(&replaced).is_ok();
                            // A withdrawal unregistered it before.
                            return (!f.withdrawing && folder.unregister(f).is_err()) || !deleted;
                        }
                        // It can't be checked, so the earlier copy stays aside for the next change.
                        None if may_be_file(&f.path) => return true,
                        // The same file is in place already, so only the one aside goes, below.
                        Some(sha) if f.replacing.as_ref() == Some(&sha) => {}
                        _ => {
                            let _ = std::fs::rename(&replaced, &f.path);
                        }
                    }
                }
                match file_sha256(&f.path) {
                    Some(sha) if sha == f.sha256 => {}
                    Some(sha) if f.replacing.as_ref() == Some(&sha) => f.sha256 = sha,
                    found if f.withdrawing && (found.is_some() || std::fs::symlink_metadata(&f.path).is_ok_and(|m| !m.is_file())) => {
                        // Something else took the place of the copy, so the withdrawal goes through. It
                        // unregistered the copy, so a font registered there is another program's.
                        return f.left_aside() && f.keeps_left_aside();
                    }
                    // A file that can't be read yet may be the copy, as may one that a withdrawal left
                    // and that can't go back yet: the next change tries again.
                    None if may_be_file(&f.path) || (may_be_file(&replaced) && (f.withdrawing || f.replacing.as_ref() == Some(&f.sha256))) => {
                        return true;
                    }
                    _ => return folder.unregister(f).is_err(),
                }
                // Another program put the same file back, so the one aside is deleted like an earlier
                // copy: below, or at a later change while it can't be read or deleted.
                if f.left_aside() && f.replacing.is_none() {
                    f.replacing = Some(f.sha256.clone());
                }
                // One the OS doesn't list yet waits for the next make-available, which registers it.
                if folder.registry.is_none() || f.registry.is_none() || folder.lists(f) {
                    f.state = State::Active;
                }
                drop_replaced(f);
                true
            });
            family.settle_withdrawal();
        }
        self.families.retain(|f| !f.files.is_empty());
    }

    /// The ledger after an update of `family` that failed: as before it, with the new copies
    /// `left` in place, which couldn't be deleted.
    fn with_left(mut self, family: &InstalledFamily, left: Vec<LedgerFile>) -> Self {
        if left.is_empty() {
            return self;
        }
        match self.families.iter_mut().find(|f| f.is(&family.source, &family.family)) {
            Some(entry) => {
                entry.files.retain(|f| !left.iter().any(|l| l.path == f.path));
                entry.files.extend(left);
            }
            None => {
                self.families.push(LedgerFamily {
                    family: family.family.clone(),
                    source: family.source.clone(),
                    dir: family.dir.clone(),
                    files: left,
                });
                self.families.sort_by_key(|f| (f.family.to_lowercase(), f.source.clone()));
            }
        }
        self
    }
}

/// The last ledger read, while the file's size and modification time are unchanged.
#[derive(Default)]
pub(super) struct LedgerCache(Mutex<Option<(LedgerStamp, Arc<Ledger>)>>);

/// The ledger file's size and modification time.
type LedgerStamp = (u64, Option<SystemTime>);

/// `.craft-<name>.<what>` beside `path`: a copy being made (`part`) or deleted (`removing`).
fn aside(path: &Path, what: &str) -> PathBuf {
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    path.with_file_name(format!(".craft-{name}.{what}"))
}

/// Whether `path` itself is a symbolic link, a dangling one included.
fn is_link(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_symlink())
}

/// Whether a failed look at a path says that nothing is there. Any other error, as in a folder that
/// can't be opened now, leaves that open.
fn is_absence(e: &std::io::Error) -> bool {
    matches!(e.kind(), std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory)
}

/// Whether nothing is at `path`, not even a dangling link.
fn is_absent(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_err_and(|e| is_absence(&e))
}

/// Whether a file, and no link, is at `path`, or what is there can't be told.
fn may_be_file(path: &Path) -> bool {
    std::fs::symlink_metadata(path).map_or_else(|e| !is_absence(&e), |m| m.is_file())
}

/// Puts back a file a crashed deletion left aside.
fn restore_removing(path: &Path) {
    let removing = aside(path, "removing");
    if is_absent(path) && removing.is_file() {
        let _ = std::fs::rename(&removing, path);
    }
}

/// Deletes the earlier copy an update kept aside, once the update is through, or the listed copy a
/// withdrawal that stopped moved aside, once the same file is in its place. While it can't be read
/// or deleted, `replacing` stays, and the next change tries again.
fn drop_replaced(f: &mut LedgerFile) {
    if f.replacing.is_none() {
        return;
    }
    let replaced = aside(&f.path, "removing");
    let left = match file_sha256(&replaced) {
        // With nothing in its place, a file of the listed build is the listed copy, which a
        // withdrawal that stopped moved aside.
        Some(sha) if f.is_copy(&sha) && (sha != f.sha256 || f.path.exists()) => std::fs::remove_file(&replaced).is_err(),
        Some(_) => false,
        None => may_be_file(&replaced),
    };
    if !left {
        f.replacing = None;
    }
}

/// The sha256 of the file at `path`, read in pieces; `None` when it can't be read.
fn file_sha256(path: &Path) -> Option<String> {
    try_file_sha256(path).ok()
}

/// [`file_sha256`], with why the file can't be read.
fn try_file_sha256(path: &Path) -> std::io::Result<String> {
    use sha2::{Digest, Sha256};
    let mut hasher = Sha256::new();
    std::io::copy(&mut File::open(path)?, &mut hasher)?;
    Ok(hasher.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

#[cfg(unix)]
type FileId = (u64, u64);
#[cfg(not(unix))]
type FileId = PathBuf;

/// What makes two paths one file, through links and bind mounts (Flatpak shows the host's user
/// fonts again at `/run/host/user-fonts`).
pub(super) fn file_id(path: &Path) -> Option<FileId> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        std::fs::metadata(path).ok().map(|m| (m.dev(), m.ino()))
    }
    #[cfg(not(unix))]
    {
        std::fs::canonicalize(path).ok()
    }
}

/// A store file to make available.
struct Planned {
    store_file: String,
    source: PathBuf,
    path: PathBuf,
    sha256: String,
    postscript: Vec<String>,
    /// Windows: the registry value name for the copy.
    registry: Option<String>,
}

impl FontStore {
    /// Uses `folder` as the OS user font folder. [`FontStore::for_user`] and
    /// [`FontStore::for_agent`] use [`OsFontFolder::for_env`]; [`FontStore::new`] has none.
    pub fn with_os_fonts(mut self, folder: OsFontFolder) -> Self {
        self.os_fonts = Ok(folder);
        self
    }

    pub(super) fn set_os_fonts(&mut self, folder: Result<OsFontFolder, String>) {
        self.os_fonts = folder;
    }

    /// Whether families can be copied into the OS user font folder here. The interface hides the
    /// action when it is false.
    pub fn available_to_all_supported(&self) -> bool {
        self.os_fonts.is_ok()
    }

    /// Why families can't be copied into the OS user font folder here; `None` when they can.
    pub fn available_to_all_unsupported(&self) -> Option<&str> {
        self.os_fonts.as_ref().err().map(String::as_str)
    }

    /// The OS user font folder, when there is one.
    pub fn os_fonts(&self) -> Option<&OsFontFolder> {
        self.os_fonts.as_ref().ok()
    }

    /// Whether the family of this name installed from `source` has copies in the OS user font
    /// folder (is available to all apps). Cheap enough for every row of a list: it reads the
    /// ledger again only when the file changed. False when the ledger can't be read.
    pub fn is_available(&self, source: &str, name: &str) -> bool {
        self.cached_ledger().is_some_and(|l| l.family(source, name).is_some())
    }

    /// The source and name of the available family whose store folder holds one of `files`; with
    /// no `files`, of the available family called `name` (ignoring case). A family of the same
    /// name from another source doesn't count when `files` are given. Cheap like
    /// [`FontStore::is_available`]: it reads only the ledger.
    pub fn available_family_holding(&self, name: &str, files: &[PathBuf]) -> Option<(String, String)> {
        let ledger = self.cached_ledger()?;
        let found = if files.is_empty() {
            let lower = name.to_lowercase();
            ledger.families.iter().find(|f| f.family.to_lowercase() == lower)
        } else {
            ledger.families.iter().find(|f| safe_dir(&f.dir) && files.iter().any(|p| p.starts_with(self.dir.join(&f.dir))))
        };
        found.map(|f| (f.source.clone(), f.family.clone()))
    }

    /// The family's copies the ledger lists when this build can't change the OS user font folder
    /// (a Flatpak whose access to it was taken away, say): removing the family leaves them in
    /// place. Empty when the folder can be changed or the family has no copies.
    pub fn copies_out_of_reach(&self, source: &str, name: &str) -> Vec<PathBuf> {
        if self.os_fonts.is_ok() {
            return Vec::new();
        }
        self.available_files(source, name)
    }

    /// The copies of the family's files in the OS user font folder.
    pub fn available_files(&self, source: &str, name: &str) -> Vec<PathBuf> {
        self.cached_ledger().and_then(|l| l.family(source, name).map(|f| f.copies().map(|x| x.path.clone()).collect())).unwrap_or_default()
    }

    /// The store files of an available family that have no copy in the OS folder yet, by their
    /// names in its folder: styles installed since (an agent's install doesn't copy them), or
    /// files whose copy is older than the store's, whose copy didn't get as far as being
    /// registered, or whose copy or identical system file is gone (the user deleted it, say). Empty
    /// for a family that isn't available.
    pub fn pending_files(&self, source: &str, name: &str) -> Vec<String> {
        let Some(ledger) = self.cached_ledger() else { return Vec::new() };
        let Some(listed) = ledger.family(source, name) else { return Vec::new() };
        let Some(family) = self.installed_family(source, name) else { return Vec::new() };
        let copied = |f: &InstalledFile, x: &LedgerFile| {
            x.state == State::Active && x.store_file == f.name && x.sha256 == f.sha256 && std::fs::metadata(&x.path).is_ok()
        };
        family.files.iter().filter(|f| !listed.files.iter().any(|x| copied(f, x))).map(|f| f.name.clone()).collect()
    }

    /// Makes the installed family available to all apps, from the user's own action: copies its
    /// font files into the OS user font folder and records them in the ledger. Calling it again
    /// copies styles installed since and brings the copies up to date. Returns the copies.
    ///
    /// Refuses with [`Error::Conflict`], changing nothing, when a font the store didn't copy for
    /// this family has one of its PostScript names (a system font, or another family's copy), or
    /// a file the store didn't add sits where a copy would go. A system file identical to the
    /// store's is no conflict: it isn't copied, and the ledger notes it. [`Error::NotAllowed`]
    /// for an agent, [`Error::Unsupported`] where [`FontStore::available_to_all_supported`] is
    /// false, [`Error::Ledger`] when the ledger can't be used, [`Error::Io`] when `manifest.json`
    /// can't be read, which stays as it is. When a copy can't be made or
    /// registered, the copies made before the call stay as they were, and for a family that has
    /// some the new files are in [`FontStore::pending_files`].
    ///
    /// It blocks (hashing, copying, a catalog rescan): call it off the UI thread. Running apps see
    /// the fonts at once or after a restart, depending on the app.
    pub fn make_available(&self, source: &str, name: &str) -> Result<Vec<PathBuf>, Error> {
        if self.caller != Caller::User {
            return Err(Error::NotAllowed);
        }
        self.share(source, name, false, None)
    }

    /// Takes the family's copies out of the OS user font folder, from the user's own action. Only
    /// files the ledger lists go, and only while unchanged: returns the ones left in place because
    /// they changed since (or were moved or linked elsewhere). [`Error::NotAllowed`] for an agent,
    /// [`Error::Io`] when a copy can't be read or deleted. It is also returned after the copies went
    /// when a removal of the family by an agent that was cut short could still list its references to
    /// system files again: withdraw the family once more when the folder the error names can be changed.
    /// Such an error also names the copies left in place, which that next call no longer returns.
    /// It blocks: call it off the UI thread.
    pub fn withdraw(&self, source: &str, name: &str) -> Result<Vec<PathBuf>, Error> {
        if self.caller != Caller::User {
            return Err(Error::NotAllowed);
        }
        let folder = self.os_fonts.as_ref().map_err(|reason| Error::Unsupported(reason.clone()))?;
        let (withdrawn, is_changed) = {
            let _lock = self.lock()?;
            let before = self.copies_there()?;
            let withdrawn = self.unshare_locked(folder, source, name, None).map(|kept| (kept, self.forget_ledger_backups(source, name)));
            let is_changed = withdrawn.is_ok() || before.changed();
            (withdrawn, is_changed)
        };
        // The copies are gone also when the withdrawal can't be kept from being undone, and some can be when
        // another one couldn't be deleted.
        if is_changed {
            folder.refresh();
            self.rescan();
        }
        let (kept, forgotten) = withdrawn?;
        match forgotten {
            // The caller gets no list with an error, and the next call doesn't know these copies any more.
            Err(Error::Io { what, source }) if !kept.is_empty() => {
                let kept: Vec<_> = kept.iter().map(|path| path.display().to_string()).collect();
                Err(Error::Io { what: format!("{what} (left in place because they changed: {})", kept.join(", ")), source })
            }
            forgotten => forgotten.map(|()| kept),
        }
    }

    /// After the user's install: copies new styles of an available family and brings its copies
    /// up to date. A failure leaves the earlier copies in place and the new files in
    /// [`FontStore::pending_files`], as an agent's install does. A family that another program
    /// withdraws meanwhile stays withdrawn.
    pub(super) fn reshare(&self, source: &str, name: &str, cancel: Option<&Cancel>) -> Result<(), Error> {
        if self.caller == Caller::User && self.is_available(source, name) {
            self.share(source, name, true, cancel)?;
        } else if cancel.is_some_and(|cancel| !cancel.begin_commit()) {
            return Err(Error::Cancelled);
        }
        Ok(())
    }

    /// Whether the ledger records a store-owned OS font copy for this removal, of an earlier build
    /// of an app's own font too. Pass the store file names, or `None` for the whole family.
    pub fn has_copies_for_removal(&self, source: &str, name: &str, files: Option<&[String]>) -> Result<bool, Error> {
        let mut staying = self.installed_family(source, name).map(|f| f.files).unwrap_or_default();
        let installed = !staying.is_empty();
        staying.retain(|f| files.is_some_and(|files| !files.contains(&f.name)));
        // The whole family goes with its last file.
        let files = files.filter(|_| !(installed && staying.is_empty()));
        let copies = files.map(|files| self.copies_to_withdraw(source, name, files, &staying)).transpose()?;
        Ok(self.read_ledger()?.family(source, name).is_some_and(|family| family.has_copies_for_removal(copies.as_deref())))
    }

    /// The names in the store of the family's files the ledger lists.
    pub(super) fn shared_store_files(&self, source: &str, name: &str) -> Result<Vec<String>, Error> {
        let ledger = self.read_ledger()?;
        Ok(ledger.family(source, name).map(|f| f.files.iter().map(|x| x.store_file.clone()).collect()).unwrap_or_default())
    }

    /// Which of the copies the ledger lists are in their places now.
    pub(super) fn copies_there(&self) -> Result<CopiesThere, Error> {
        let ledger = self.read_ledger()?;
        Ok(CopiesThere(ledger.families.iter().flat_map(LedgerFamily::copies).map(|copy| (copy.path.clone(), !is_absent(&copy.path))).collect()))
    }

    /// Whether [`FontStore::withdraw_for_removal`] has anything to withdraw. Refuses when copies
    /// would have to go but an agent asks ([`Error::NotAllowed`]) or the ledger can't be used
    /// ([`Error::Ledger`]).
    pub(super) fn check_withdrawal(&self, source: &str, name: &str, files: Option<&[String]>) -> Result<bool, Error> {
        let ledger = self.read_ledger()?;
        let Some(family) = ledger.family(source, name) else { return Ok(false) };
        if self.caller != Caller::User && family.has_copies_for_removal(files) {
            return Err(Error::NotAllowed);
        }
        Ok(family.files.iter().any(|f| f.touched(files)))
    }

    /// For an agent, the ledger without the references to system files that the family (`files`
    /// only, when given) has: `None` when there are none, and for the user. Unlike a withdrawal it
    /// settles no pending OS folder operation. [`FontStore::check_withdrawal`] allows it first.
    pub(super) fn without_references(&self, source: &str, name: &str, files: Option<&[String]>) -> Result<Option<Ledger>, Error> {
        if self.caller == Caller::User || !self.check_withdrawal(source, name, files)? {
            return Ok(None);
        }
        let mut ledger = self.read_ledger()?;
        for family in ledger.families.iter_mut().filter(|f| f.is(source, name)) {
            family.files.retain(|f| !f.touched(files));
        }
        ledger.families.retain(|f| !f.files.is_empty());
        Ok(Some(ledger))
    }

    /// Lists again the files of the family that `backup`, the bytes of the ledger before
    /// [`FontStore::without_references`], lists and the ledger doesn't, but only the store files that
    /// `is_back` holds for. A backup that can't be parsed was not whole yet when the removal stopped,
    /// so the ledger was not replaced.
    pub(super) fn relist_in_ledger(&self, backup: &[u8], source: &str, name: &str, is_back: &dyn Fn(&String) -> bool) -> Result<(), Error> {
        let Ok(backup) = serde_json::from_slice::<Ledger>(backup) else { return Ok(()) };
        let Some(earlier) = backup.family(source, name).filter(|_| backup.version == LEDGER_VERSION) else { return Ok(()) };
        let mut ledger = self.read_ledger()?;
        let listed: HashSet<&String> = ledger.family(source, name).into_iter().flat_map(|f| &f.files).map(|f| &f.store_file).collect();
        let is_missing = |f: &&LedgerFile| !listed.contains(&f.store_file) && is_back(&f.store_file);
        let missing: Vec<LedgerFile> = earlier.files.iter().filter(is_missing).cloned().collect();
        if missing.is_empty() {
            return Ok(());
        }
        match ledger.families.iter_mut().find(|f| f.is(source, name)) {
            Some(family) => family.files.extend(missing),
            None => ledger.families.push(LedgerFamily { files: missing, ..earlier.clone() }),
        }
        self.write_ledger(&ledger)
    }

    /// While the store is locked, as the family (`files` only, by their store names, when given)
    /// leaves the store: withdraws their copies, once [`FontStore::check_withdrawal`] allows it.
    /// Where this build can't change the OS folder, the copies stay there and in the ledger
    /// ([`FontStore::copies_out_of_reach`]), so a build that can still removes them, and a
    /// reinstall finds them the store's.
    pub(super) fn withdraw_for_removal(&self, source: &str, name: &str, files: Option<&[String]>) -> Result<(), Error> {
        if !self.check_withdrawal(source, name, files)? {
            return Ok(());
        }
        if let Some(ledger) = self.without_references(source, name, files)? {
            return self.write_ledger(&ledger);
        }
        let Ok(folder) = self.os_fonts.as_ref() else { return Ok(()) };
        let before = self.copies_there()?;
        let withdrawn = self.unshare_locked(folder, source, name, files);
        // One can be gone when another one couldn't be deleted.
        if withdrawn.is_ok() || before.changed() {
            folder.refresh();
        }
        withdrawn.map(drop)
    }

    /// Makes the family's copies, or brings them up to date. With `only_listed`, a family the ledger
    /// doesn't list once the store is locked gets none.
    fn share(&self, source: &str, name: &str, only_listed: bool, cancel: Option<&Cancel>) -> Result<Vec<PathBuf>, Error> {
        let folder = self.os_fonts.as_ref().map_err(|reason| Error::Unsupported(reason.clone()));
        let ready = folder.and_then(|folder| {
            // Before the scan, which can take a while.
            if cancel.is_some_and(Cancel::is_cancelled) {
                return Err(Error::Cancelled);
            }
            // `system_conflicts` looks at the scanned fonts with the store locked. The first scan runs the
            // app's callbacks, which may lock the store themselves, so it comes before that.
            if self.catalog.as_ref().is_some_and(|catalog| !catalog.is_ready()) {
                self.rescan();
            }
            // Without a store folder there is no family to share, and none is made.
            let lock = self.lock_existing(cancel)?.ok_or_else(|| Error::NotInstalled(name.to_string()))?;
            Ok((folder, lock))
        });
        let (folder, copies) = {
            // Close cancellation even when sharing cannot proceed and the install can still succeed.
            if matches!(ready, Err(Error::Cancelled)) || cancel.is_some_and(|cancel| !cancel.begin_commit()) {
                return Err(Error::Cancelled);
            }
            let (folder, lock) = ready?;
            let mut ledger = self.read_ledger()?;
            // A family whose copies are only missing, as after a share that stopped, isn't withdrawn.
            let withdrawn = |ledger: &Ledger| only_listed && ledger.family(source, name).is_none_or(LedgerFamily::withdrawing);
            let maybe_withdrawn = withdrawn(&ledger);
            // A manifest that can't be read doesn't show that the family isn't installed.
            let installed = self.try_read_manifest()?.families;
            let family = installed.into_iter().find(|f| f.is(source, name)).ok_or_else(|| Error::NotInstalled(name.to_string()))?;
            let listed = ledger.family(source, name).is_some();
            if listed || !only_listed {
                ledger.settle(folder);
            }
            if maybe_withdrawn && withdrawn(&ledger) {
                // The withdrawal took the copies out, but couldn't save the ledger without them.
                if listed && let Err(e) = self.write_ledger(&ledger) {
                    log::warn!("{e}");
                }
                drop(lock);
                // The installer's last scan may have read the copies.
                self.rescan();
                return Ok(Vec::new());
            }
            let before = ledger.clone();
            let planned = self.plan(folder, &family)?;
            let earlier: Vec<LedgerFile> = ledger.family(source, name).map(|f| f.files.clone()).unwrap_or_default();
            let others: Vec<&LedgerFile> = ledger.families.iter().filter(|f| !f.is(source, name)).flat_map(LedgerFamily::copies).collect();

            // Faces at these files are the store's own, whatever path the catalog reached them
            // by: every family's copies, and whatever sits where a copy goes, which the checks
            // below look at.
            let ours: HashSet<FileId> = ledger
                .families
                .iter()
                .flat_map(|f| f.copies().filter(|x| !x.left_aside() && file_sha256(&x.path).as_ref() == Some(&x.sha256)).map(|x| &x.path))
                .chain(planned.iter().map(|p| &p.path))
                .filter_map(|p| file_id(p))
                .collect();
            let (mut conflicts, present) = self.system_conflicts(&planned, &ours);
            conflicts.extend(folder.registry_conflicts(&planned, &earlier));
            for p in &planned {
                // One that a withdrawal left aside is no font to conflict with.
                for other in others.iter().filter(|x| !x.left_aside()) {
                    for ps in p.postscript.iter().filter(|ps| other.postscript.iter().any(|o| o.eq_ignore_ascii_case(ps))) {
                        conflicts.push(Conflict { postscript: Some(ps.clone()), path: other.path.clone() });
                    }
                }
            }

            let mut files = Vec::new();
            let mut to_copy = Vec::new();
            for p in &planned {
                let earlier_copy = earlier.iter().find(|e| e.mechanism == Mechanism::Copy && e.path == p.path);
                // Only a file not copied yet is left to an identical system file.
                if earlier_copy.is_none()
                    && let Some(system) = present.get(&p.store_file)
                {
                    files.push(LedgerFile {
                        store_file: p.store_file.clone(),
                        path: system.clone(),
                        sha256: p.sha256.clone(),
                        postscript: p.postscript.clone(),
                        mechanism: Mechanism::Present,
                        state: State::Active,
                        replacing: None,
                        registry: None,
                        withdrawing: false,
                    });
                    continue;
                }
                let disk = file_sha256(&p.path);
                // A file where a copy goes is ours when the ledger lists it for this family
                // unchanged, or when it is the store's file already (a copy the ledger lost).
                let blocked = !folder.no_links(&p.path)
                    || others.iter().any(|x| x.path == p.path)
                    || match &disk {
                        Some(sha) => *sha != p.sha256 && earlier_copy.is_none_or(|e| e.sha256 != *sha),
                        None => std::fs::symlink_metadata(&p.path).is_ok(),
                    };
                if blocked {
                    conflicts.push(Conflict { postscript: None, path: p.path.clone() });
                }
                let state = if disk.as_ref() == Some(&p.sha256) {
                    State::Active
                } else {
                    to_copy.push((p, disk.clone()));
                    State::Adding
                };
                files.push(LedgerFile {
                    store_file: p.store_file.clone(),
                    path: p.path.clone(),
                    sha256: p.sha256.clone(),
                    postscript: p.postscript.clone(),
                    mechanism: Mechanism::Copy,
                    state,
                    // A copy that is up to date may still have an earlier one aside to delete.
                    replacing: earlier_copy.and_then(|e| if state == State::Adding { Some(e.sha256.clone()) } else { e.replacing.clone() }),
                    registry: p.registry.clone(),
                    withdrawing: false,
                });
            }
            if !conflicts.is_empty() {
                conflicts.sort_by(|a, b| (&a.postscript, &a.path).cmp(&(&b.postscript, &b.path)));
                conflicts.dedup();
                return Err(Error::Conflict(conflicts));
            }
            let new: Vec<LedgerFile> = files.iter().filter(|f| f.mechanism == Mechanism::Copy).cloned().collect();
            // What is registered now: the earlier copies, and ones the ledger lost.
            let lost = new.iter().filter(|n| !earlier.iter().any(|e| e.path == n.path));
            let listed: Vec<LedgerFile> =
                earlier.iter().filter(|e| e.mechanism == Mechanism::Copy).chain(lost).filter(|f| folder.lists(f)).cloned().collect();
            // Copies of files the store no longer has stay listed until they are deleted below.
            let stale: Vec<LedgerFile> =
                earlier.into_iter().filter(|e| e.mechanism == Mechanism::Copy && !files.iter().any(|f| f.path == e.path)).collect();
            files.extend(stale.iter().cloned());
            ledger.families.retain(|f| !f.is(source, name));
            ledger.families.push(LedgerFamily { family: family.family.clone(), source: family.source.clone(), dir: family.dir.clone(), files });
            ledger.families.retain(|f| !f.files.is_empty());
            ledger.families.sort_by_key(|f| (f.family.to_lowercase(), f.source.clone()));
            // A withdrawal lists more per file before it deletes the copies, so it needs room for that.
            let listed_files: usize = ledger.families.iter().map(|f| f.files.len()).sum();
            self.write_ledger_below(&ledger, MAX_LEDGER_BYTES.saturating_sub(WITHDRAWAL_BYTES * listed_files as u64))?;

            let mut made: Vec<&LedgerFile> = Vec::new();
            let copied = to_copy.into_iter().try_for_each(|(p, found)| {
                copy_in(folder, p, found.as_deref())?;
                made.extend(new.iter().find(|f| f.path == p.path));
                Ok(())
            });
            // The earlier copies stay until every new one is registered and the ledger is saved.
            // A new build in the same file whose name changed gets another value.
            let mut renamed = listed.iter().filter(|l| new.iter().any(|f| f.path == l.path && f.registry != l.registry));
            let registered =
                copied.and_then(|()| renamed.try_for_each(|l| folder.unregister(l))).and_then(|()| new.iter().try_for_each(|f| folder.register(f)));
            let done = registered.and_then(|()| {
                // `replacing` stays, to tell the earlier copy kept aside if deleting it fails. A copy
                // that a withdrawal left stays `adding`, so the next change settles it.
                let entries = ledger.families.iter_mut().filter(|f| f.is(source, name)).flat_map(|f| &mut f.files);
                for f in entries.filter(|f| !f.withdrawing) {
                    f.state = State::Active;
                }
                self.write_ledger(&ledger)
            });
            if let Err(e) = done {
                let left = take_back(folder, &new, &made, &listed);
                let _ = self.write_ledger(&before.with_left(&family, left));
                return Err(e);
            }
            for f in &made {
                let _ = std::fs::remove_file(aside(&f.path, "removing"));
            }
            if !stale.is_empty() {
                if let Some(entry) = ledger.families.iter_mut().find(|f| f.is(source, name)) {
                    let dir = entry.dir.clone();
                    // A stale copy leaves the ledger once deleted, or once changed and so not ours.
                    entry.files.retain(|f| !stale.iter().any(|s| s.path == f.path) || remove_if_unchanged(folder, &dir, f).is_err());
                }
                ledger.families.retain(|f| !f.files.is_empty());
                // The new copies are in place. When this isn't saved, the ledger also lists copies
                // that are gone, and the next change drops them.
                if let Err(e) = self.write_ledger(&ledger) {
                    log::warn!("{e}");
                }
                prune_dirs(folder, stale.iter().map(|s| s.path.as_path()));
            }
            // One that a withdrawal left aside is only listed to be deleted.
            let in_place = |f: &LedgerFamily| f.copies().filter(|x| !x.withdrawing).map(|x| x.path.clone()).collect();
            let copies = ledger.family(source, name).map(in_place).unwrap_or_default();
            (folder, copies)
        };
        folder.refresh();
        self.rescan();
        #[cfg(test)]
        if let (Some(after_share), Some(cancel)) = (self.after_share, cancel) {
            after_share(cancel);
        }
        Ok(copies)
    }

    /// The family's files, checked against the manifest, with their PostScript names: the
    /// faces' and named instances' as a catalog scan reads them, and the index's.
    fn plan(&self, folder: &OsFontFolder, family: &InstalledFamily) -> Result<Vec<Planned>, Error> {
        let store_dir = self.dir.join(&family.dir);
        let mut planned = Vec::new();
        for f in &family.files {
            let from = store_dir.join(&f.name);
            if file_sha256(&from).as_ref() != Some(&f.sha256) {
                return Err(Error::Verify { file: f.name.clone(), error: VerifyError::Sha256 });
            }
            let faces = read_faces(&from, Source::Store);
            let registry = folder.registry_name(&from, &f.name, &faces);
            let mut postscript: Vec<String> = faces.into_iter().filter_map(|x| x.postscript_name).collect();
            postscript.extend(f.postscript.iter().cloned());
            postscript.sort();
            postscript.dedup();
            planned.push(Planned {
                store_file: f.name.clone(),
                source: from,
                path: folder.path_for(&family.dir, &f.name),
                sha256: f.sha256.clone(),
                postscript,
                registry,
            });
        }
        Ok(planned)
    }

    /// System faces (except at the files in `ours`) with a PostScript name of `planned`:
    /// conflicts, and the store files the system already has identical copies of, with where.
    fn system_conflicts(&self, planned: &[Planned], ours: &HashSet<FileId>) -> (Vec<Conflict>, HashMap<String, PathBuf>) {
        // Not `faces()`: it keeps one of two faces alike, which may be the store's.
        let faces = match &self.catalog {
            Some(catalog) => {
                catalog.rescan_if_changed();
                catalog.scanned_faces()
            }
            None => Catalog::new(FontEnv::from_process()).scanned_faces(),
        };
        let mut wanted: HashMap<String, Vec<&Planned>> = HashMap::new();
        for p in planned {
            for ps in &p.postscript {
                wanted.entry(ps.to_ascii_lowercase()).or_default().push(p);
            }
        }
        let mut seen: HashMap<PathBuf, (Option<FileId>, Option<String>)> = HashMap::new();
        let mut conflicts = Vec::new();
        let mut present = HashMap::new();
        for face in faces.iter().filter(|f| f.source == Source::System) {
            let (Some(ps), Some(path)) = (&face.postscript_name, &face.path) else { continue };
            let Some(hits) = wanted.get(&ps.to_ascii_lowercase()) else { continue };
            let (id, sha) = seen.entry(path.clone()).or_insert_with(|| (file_id(path), file_sha256(path)));
            if id.as_ref().is_some_and(|id| ours.contains(id)) {
                continue;
            }
            for p in hits {
                if sha.as_ref() == Some(&p.sha256) {
                    present.insert(p.store_file.clone(), path.clone());
                } else {
                    conflicts.push(Conflict { postscript: Some(ps.clone()), path: path.clone() });
                }
            }
        }
        (conflicts, present)
    }

    fn unshare_locked(&self, folder: &OsFontFolder, source: &str, name: &str, only: Option<&[String]>) -> Result<Vec<PathBuf>, Error> {
        let mut ledger = self.read_ledger()?;
        ledger.settle(folder);
        let before = ledger.clone();
        let mut taken = Withdrawal::default();
        let going = |f: &LedgerFile| only.is_none_or(|o| o.contains(&f.store_file));
        if let Some(entry) = ledger.families.iter_mut().find(|f| f.is(source, name)) {
            taken = Withdrawal::take(folder, &entry.dir, entry.copies().filter(|f| going(f)).cloned().collect())?;
            for f in entry.files.iter_mut().filter(|f| going(f)) {
                f.withdrawing = true;
                if f.mechanism == Mechanism::Copy {
                    f.state = State::Adding;
                }
            }
        }
        // Nothing is deleted before the ledger could be saved. As `adding` entries, the copies a
        // crash leaves aside go back at the next change, and the deleted ones leave the ledger.
        // `withdrawing` tells an update that they weren't lost, so it doesn't make them again.
        if let Err(e) = self.write_ledger(&ledger) {
            taken.put_back(folder);
            return Err(e);
        }
        if let Err(e) = taken.gone.iter().try_for_each(delete_aside) {
            taken.put_back(folder);
            let mut ledger = before;
            let deleted =
                |f: &LedgerFile| taken.gone.iter().any(|g| g.path == f.path) && is_absent(&f.path) && is_absent(&aside(&f.path, "removing"));
            for f in ledger.families.iter_mut().filter(|f| f.is(source, name)) {
                f.files.retain(|f| !deleted(f));
            }
            ledger.families.retain(|f| !f.files.is_empty());
            let _ = self.write_ledger(&ledger);
            return Err(e);
        }
        for f in ledger.families.iter_mut().filter(|f| f.is(source, name)) {
            f.files.retain(|f| !going(f));
        }
        ledger.families.retain(|f| !f.files.is_empty());
        // The copies are gone. When this isn't saved, the next change drops their entries.
        if let Err(e) = self.write_ledger(&ledger) {
            log::warn!("{e}");
        }
        prune_dirs(folder, taken.gone.iter().map(|f| f.path.as_path()));
        Ok(taken.kept.into_iter().map(|f| f.path).collect())
    }

    /// The ledger; empty when there is none. One that can't be read, can't be parsed (an unknown
    /// value, say) or has another version is an error and stays as it is, so nothing it lists is
    /// lost.
    fn read_ledger(&self) -> Result<Ledger, Error> {
        let path = self.dir.join(LEDGER);
        let meta = match std::fs::metadata(&path) {
            Ok(m) => m,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Ledger::default()),
            Err(e) => return Err(io(format!("reading {LEDGER}"))(e)),
        };
        if meta.len() > MAX_LEDGER_BYTES {
            return Err(Error::Ledger(format!("it is larger than {MAX_LEDGER_BYTES} bytes")));
        }
        let bytes = std::fs::read(&path).map_err(io(format!("reading {LEDGER}")))?;
        let ledger: Ledger = serde_json::from_slice(&bytes).map_err(|e| Error::Ledger(e.to_string()))?;
        if ledger.version != LEDGER_VERSION {
            return Err(Error::Ledger(format!("it is version {}, and this app reads version {LEDGER_VERSION}", ledger.version)));
        }
        Ok(ledger)
    }

    /// [`FontStore::read_ledger`] for queries, read again only when the file changed; `None`
    /// when it can't be used.
    fn cached_ledger(&self) -> Option<Arc<Ledger>> {
        let stamp = std::fs::metadata(self.dir.join(LEDGER)).map_or((0, None), |m| (m.len(), m.modified().ok()));
        let mut cache = self.ledger_cache.0.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some((s, ledger)) = cache.as_ref()
            && *s == stamp
        {
            return Some(Arc::clone(ledger));
        }
        let ledger = Arc::new(self.read_ledger().ok()?);
        *cache = Some((stamp, Arc::clone(&ledger)));
        Some(ledger)
    }

    /// Saves the ledger. A failure leaves the one on disk, as does a ledger larger than
    /// [`FontStore::read_ledger`] reads.
    pub(super) fn write_ledger(&self, ledger: &Ledger) -> Result<(), Error> {
        self.write_ledger_below(ledger, MAX_LEDGER_BYTES)
    }

    /// [`FontStore::write_ledger`], for a ledger of `max` bytes at most: indented where that fits.
    fn write_ledger_below(&self, ledger: &Ledger, max: u64) -> Result<(), Error> {
        let ledger = Ledger { version: LEDGER_VERSION, families: ledger.families.clone() };
        let failed = |e| io("saving the OS font ledger")(std::io::Error::other(e));
        let mut bytes = serde_json::to_vec_pretty(&ledger).map_err(failed)?;
        if bytes.len() as u64 > max {
            // Without the indent there is room for what a withdrawal adds to a full ledger.
            bytes = serde_json::to_vec(&ledger).map_err(failed)?;
        }
        if bytes.len() as u64 > max {
            return Err(Error::Ledger(format!("it would be larger than {max} bytes")));
        }
        self.clear_ledger_cache();
        self.write_file(LEDGER, &bytes)
    }

    pub(super) fn clear_ledger_cache(&self) {
        *self.ledger_cache.0.lock().unwrap_or_else(PoisonError::into_inner) = None;
    }
}

/// Copies a store file to its place through a dot-file, checking the copy's sha256. `found` is
/// the sha256 of the file planning found at the place (the family's earlier copy), if any.
fn copy_in(folder: &OsFontFolder, p: &Planned, found: Option<&str>) -> Result<(), Error> {
    let what = || format!("copying {} to {}", p.store_file, p.path.display());
    if let Some(parent) = p.path.parent() {
        std::fs::create_dir_all(parent).map_err(io(what()))?;
    }
    if !folder.no_links(&p.path) {
        return Err(io(what())(std::io::Error::other("a symbolic link is in the way")));
    }
    let part = aside(&p.path, "part");
    let _ = std::fs::remove_file(&part);
    // One writable handle writes and flushes the copy: Windows flushes only through a handle that can write, and the
    // copy doesn't take the source's permissions (`std::fs::copy` would), so a read-only store file still copies.
    let copied = File::open(&p.source).and_then(|mut source| {
        let mut copy = File::create(&part)?;
        std::io::copy(&mut source, &mut copy)?;
        copy.sync_all()
    });
    if let Err(e) = copied {
        let _ = std::fs::remove_file(&part);
        return Err(io(what())(e));
    }
    folder.unload(&p.path);
    let checked = if file_sha256(&part).as_ref() == Some(&p.sha256) {
        Ok(())
    } else {
        Err(Error::Verify { file: p.store_file.clone(), error: VerifyError::Sha256 })
    };
    if let Err(e) = checked.and_then(|()| publish(&part, p, found)) {
        let _ = std::fs::remove_file(&part);
        return Err(e);
    }
    Ok(())
}

/// Moves the checked copy `part` to `p.path`, only over what planning found there: nothing, or
/// the file with sha256 `found`. A file another app put there since is a conflict.
fn publish(part: &Path, p: &Planned, found: Option<&str>) -> Result<(), Error> {
    let conflict = || Error::Conflict(vec![Conflict { postscript: None, path: p.path.clone() }]);
    let absent = || std::fs::symlink_metadata(&p.path).is_err();
    if absent() {
        // A hard link never replaces a file that appeared since the check.
        match std::fs::hard_link(part, &p.path) {
            Ok(()) => {
                let _ = std::fs::remove_file(part);
                return Ok(());
            }
            // A file system without hard links falls through to the rename below.
            Err(e) if e.kind() != std::io::ErrorKind::AlreadyExists && absent() => {}
            Err(_) => return Err(conflict()),
        }
    } else {
        // The earlier copy stays beside the new one until the update is through.
        let replaced = aside(&p.path, "removing");
        let _ = std::fs::remove_file(&replaced);
        std::fs::hard_link(&p.path, &replaced)
            .or_else(|_| std::fs::copy(&p.path, &replaced).map(|_| ()))
            .map_err(io(format!("replacing {}", p.path.display())))?;
        if found.is_none() || file_sha256(&replaced).as_deref() != found {
            let _ = std::fs::remove_file(&replaced);
            return Err(conflict());
        }
    }
    // Over the earlier copy, or without hard links, a file another app writes between the check
    // above and this rename is replaced: std has no rename that refuses to replace.
    std::fs::rename(part, &p.path).map_err(|e| {
        if found.is_some() {
            let _ = std::fs::remove_file(aside(&p.path, "removing"));
        }
        io(format!("copying {} to {}", p.store_file, p.path.display()))(e)
    })
}

/// Deletes a listed copy of the family in store folder `dir` when it is the store's and
/// unchanged: `Ok(true)` when it is gone (or already was), `Ok(false)` when it is left in place.
fn remove_if_unchanged(folder: &OsFontFolder, dir: &str, f: &LedgerFile) -> Result<bool, Error> {
    Ok(take_aside(folder, dir, f)? && delete_aside(f).map(|()| true)?)
}

/// Deletes the copy [`take_aside`] moved aside, if there was one.
fn delete_aside(f: &LedgerFile) -> Result<(), Error> {
    let removing = aside(&f.path, "removing");
    let deleted = match std::fs::symlink_metadata(&removing) {
        Ok(m) if m.is_file() => std::fs::remove_file(removing),
        Err(e) if !is_absence(&e) => Err(e),
        _ => Ok(()),
    };
    deleted.map_err(io(format!("removing {}", f.path.display())))
}

/// Unregisters a listed copy and moves it aside, for [`delete_aside`]: `Ok(true)` when it is out
/// of its place (or already was), `Ok(false)` when it isn't the store's or changed, and stays.
/// The file is checked once aside, so one changed in the meantime goes back. A copy that is
/// [`LedgerFile::left_aside`] is checked too. One that can't be read is an error and stays.
fn take_aside(folder: &OsFontFolder, dir: &str, f: &LedgerFile) -> Result<bool, Error> {
    let what = || format!("removing {}", f.path.display());
    let removing = aside(&f.path, "removing");
    if folder.owns_place(dir, f) && f.left_aside() {
        return Ok(f.is_copy(&try_file_sha256(&removing).map_err(io(what()))?));
    }
    if !folder.owns(dir, f) {
        return Ok(false);
    }
    // In a folder that can't be opened now, the copy may still be there.
    if let Err(e) = std::fs::symlink_metadata(&f.path)
        && !is_absence(&e)
    {
        return Err(io(what())(e));
    }
    // The copy itself is aside too. It is replaced or deleted below, so it has to be readable.
    if f.replacing.as_ref() == Some(&f.sha256) && removing.is_file() {
        try_file_sha256(&removing).map_err(io(what()))?;
    }
    folder.unregister(f)?;
    if f.replacing.is_none() {
        restore_removing(&f.path);
    }
    let _ = std::fs::remove_file(aside(&f.path, "part"));
    if is_absent(&f.path) {
        return Ok(true);
    }
    std::fs::rename(&f.path, &removing).map_err(io(what()))?;
    let found = try_file_sha256(&removing);
    if found.as_ref().is_ok_and(|sha| *sha == f.sha256) {
        return Ok(true);
    }
    std::fs::rename(&removing, &f.path).map_err(io(what()))?;
    match found {
        // It can't be checked, so it stays listed for the next withdrawal.
        Err(e) if f.path.is_file() => Err(io(what())(e)),
        _ => Ok(false),
    }
}

/// The copies the ledger listed at one time, and whether each was in its place.
pub(super) struct CopiesThere(Vec<(PathBuf, bool)>);

impl CopiesThere {
    /// Whether one of them went or came back since.
    pub(super) fn changed(&self) -> bool {
        self.0.iter().any(|(path, was_there)| is_absent(path) == *was_there)
    }
}

/// Copies moved aside by [`take_aside`], for [`delete_aside`] or to go back.
#[derive(Default)]
struct Withdrawal {
    /// Out of their places, or gone before.
    gone: Vec<LedgerFile>,
    /// Left in place: changed, or not the store's.
    kept: Vec<LedgerFile>,
    /// All that are the store's, and those of them that were registered.
    owned: Vec<LedgerFile>,
    listed: Vec<LedgerFile>,
}

impl Withdrawal {
    /// Moves the family's `copies` aside. They go together: while one is in use and can't be
    /// moved, all of them stay, listed and loaded as they were, but for one another program
    /// changed or whose value it took.
    fn take(folder: &OsFontFolder, dir: &str, copies: Vec<LedgerFile>) -> Result<Self, Error> {
        let owned: Vec<LedgerFile> = copies.iter().filter(|f| folder.owns(dir, f)).cloned().collect();
        let listed: Vec<LedgerFile> = owned.iter().filter(|f| folder.lists(f)).cloned().collect();
        // One that can't be read can't be checked, or loaded again, so none is unloaded.
        for f in &listed {
            if let Err(e) = File::open(&f.path)
                && !is_absence(&e)
            {
                return Err(io(format!("removing {}", f.path.display()))(e));
            }
        }
        let mut taken = Self { gone: Vec::new(), kept: Vec::new(), owned, listed };
        for f in copies {
            match take_aside(folder, dir, &f) {
                Ok(true) => taken.gone.push(f),
                Ok(false) => taken.kept.push(f),
                Err(e) => {
                    taken.put_back(folder);
                    return Err(e);
                }
            }
        }
        Ok(taken)
    }

    /// Puts back the copies not deleted yet, registered and loaded as they were.
    fn put_back(&self, folder: &OsFontFolder) {
        for f in &self.owned {
            restore_removing(&f.path);
        }
        folder.list_again(&self.listed);
    }
}

/// Undoes an update of a family to the copies `new` that failed after it made the copies `made`:
/// the earlier copies are in their places, and those `listed` before are registered and loaded.
/// Returns the new copies that couldn't be taken out, to be listed as `adding`.
fn take_back(folder: &OsFontFolder, new: &[LedgerFile], made: &[&LedgerFile], listed: &[LedgerFile]) -> Vec<LedgerFile> {
    for f in new.iter().filter(|f| !listed.iter().any(|l| l.path == f.path && l.registry == f.registry)) {
        let _ = folder.unregister(f);
    }
    let mut left = Vec::new();
    for f in made {
        folder.unload(&f.path);
        let replaced = aside(&f.path, "removing");
        let there = !is_absent(&f.path);
        let undone = match file_sha256(&f.path) {
            // A copy another program changed since isn't the store's anymore.
            Some(sha) if sha != f.sha256 => std::fs::remove_file(&replaced).is_ok() || !replaced.exists(),
            // It can't be checked, so the earlier copy stays aside for the next change.
            None if there => false,
            _ if f.replacing.is_some() && file_sha256(&replaced) == f.replacing => std::fs::rename(&replaced, &f.path).is_ok(),
            // An earlier copy that was gone before the update has nothing to put back.
            _ => !there || std::fs::remove_file(&f.path).is_ok(),
        };
        if !undone {
            left.push(LedgerFile { state: State::Adding, ..(*f).clone() });
        }
    }
    folder.list_again(listed);
    prune_dirs(folder, new.iter().map(|f| f.path.as_path()));
    left
}

/// Removes the folders `removed` files leave empty, up to the OS folder itself.
fn prune_dirs<'a>(folder: &OsFontFolder, removed: impl Iterator<Item = &'a Path>) {
    for path in removed {
        let mut dir = path.parent();
        while let Some(d) = dir.filter(|d| *d != folder.dir && d.starts_with(&folder.dir)) {
            if std::fs::remove_dir(d).is_err() {
                break;
            }
            dir = d.parent();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_registry_value_naming_the_familys_earlier_copy_is_no_conflict() {
        let file = |path: &str, mechanism| LedgerFile {
            store_file: "Old.ttf".into(),
            path: path.into(),
            sha256: String::new(),
            postscript: Vec::new(),
            mechanism,
            state: State::Active,
            replacing: None,
            registry: None,
            withdrawing: false,
        };
        let earlier = [file("fonts/Old.ttf", Mechanism::Copy), file("system/Same.ttf", Mechanism::Present)];
        let ours = |held: &str| is_ours(Path::new(held), Path::new("fonts/New.ttf"), &earlier);
        assert!(ours("Fonts/NEW.ttf") && ours("Fonts/OLD.ttf"));
        assert!(!ours("system/Same.ttf") && !ours("fonts/Other.ttf"));

        // An earlier copy whose bytes another program changed isn't the store's anymore.
        let path = std::env::temp_dir().join(format!("craft-font-store-registry-{}.ttf", std::process::id()));
        std::fs::write(&path, b"copy").unwrap();
        let mut copy = file(&path.to_string_lossy(), Mechanism::Copy);
        assert!(!is_ours(&path, Path::new("New.ttf"), std::slice::from_ref(&copy)));
        copy.sha256 = crate::sha256_hex(b"copy");
        assert!(is_ours(&path, Path::new("New.ttf"), &[copy]));
        std::fs::remove_file(path).unwrap();
    }
}
