//! The font store folder: consent, installs, the manifest, removal and checks.
//!
//! Layout of the folder ([`craft_font_catalog::font_store_dir`]):
//!
//! ```text
//! settings.json        the consent setting, the sources the user added and the other settings
//! manifest.json        what is installed
//! os-fonts.json        the ledger of copies in the OS user font folder
//! indexes/             the last indexes fetched: sources.json, one file per source; the accepted
//!                      signed record and key list, each with its signature (index-pin.json.saved,
//!                      index-keys.json.saved)
//! previews/            preview subsets from the preview service (WOFF2), a cache of at most 50 MB
//! <family dir>/        google/fonts' folder name, or <source>/<family>: the fonts and the licence;
//!                      own-<app>-<family>-<hash> for a family an app made (`own`)
//! language-packs/      installed Language packs, one folder per locale (`crate::language_packs`)
//! language-packs.json  which Language packs are installed, from which index entry
//! .staging/            downloads being installed, and the files they replace; nothing a font scan picks up
//! .removing/           staged font removals, and what a failed one or a failed install couldn't put
//!                      back; swept only for a removal that ended before it was through or before all
//!                      its files could be deleted
//! .lock                held while the store changes
//! ```

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsStr;
use std::fs::File;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::time::{Duration, SystemTime};

use craft_font_catalog::{Catalog, FontEnv, font_store_dir};
use serde::{Deserialize, Serialize};

use crate::cancel::Cancel;
use crate::http::{Client, FetchError};
use crate::index::{
    Face, Family, FontFile, GOOGLE_FONTS, Index, IndexError, LicenseFile, MAX_INDEX_BYTES, MAX_LICENSE_BYTES, ProblemKind, SourceProblem, Unavailable,
};
use crate::pin::IndexPin;
use crate::service::{LegalText, PREVIEW_SERVICE_ENV, PreviewServiceSource};
use crate::source::{is_source_address, safe_dir, safe_file_name, same_source_address, slug};
use crate::sources::{MAX_SOURCES_BYTES, SourceEntry, SourcesFile};
use crate::verify::{VerifyError, is_font, sha256_hex, verify_font};
use crate::{Conflict, UserSource};

pub(crate) mod archive;
use archive::{Archives, Wanted};
mod folder;
pub(crate) use folder::Dir;
use folder::{BeforeMove, Folder, find_staged, go_on, put_back, remove_staged};
mod follow;
mod os_fonts;
mod own;
mod signed;
mod sources;
mod transaction;

pub use follow::CHECK_INTERVAL;
pub use os_fonts::{OsFontFolder, OsFontLayout};
pub use own::{MAX_OWN_FAMILY_BYTES, MAX_OWN_FILES, OwnFontError, OwnInstallError, own_source};
pub(crate) use transaction::Stage;
use transaction::{Commit, LEDGER_BACKUP, Removal, StoreLock, TakenOut, WHOLE, forget_failed, merge_entry};

const SETTINGS: &str = "settings.json";
const MANIFEST: &str = "manifest.json";
pub(crate) const INDEX_CACHE: &str = "indexes";
const PREVIEWS: &str = "previews";
const SOURCES_CACHE: &str = "sources.json";
const STAGING: &str = ".staging";
/// Where a removal moves files, or a link in the place of an app family's folder, and where a failed
/// install leaves a file it can't put back. Unlike in [`STAGING`], only the folder of a removal that ended
/// before it was through, or before all its files could be deleted, is cleared
/// (`FontStore::settle_unfinished_removals`).
const REMOVING: &str = ".removing";
const LOCK: &str = ".lock";
const MAX_MANIFEST_BYTES: u64 = 16 << 20;
const MAX_SETTINGS_BYTES: u64 = 1 << 20;
const MAX_USER_SOURCES: usize = 64;
/// Staging folders older than this belong to an install that crashed.
const STALE: Duration = Duration::from_secs(3600);

/// Whether the store may download.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Network {
    /// No requests. The default.
    #[default]
    Off,
    /// The user allowed downloads from jsDelivr and GitHub.
    On,
}

/// Who drives the store. Only a person in the app can turn the network on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Caller {
    /// The app's own interface, acting on the user's click.
    User,
    /// An agent (MCP, the CLI, scripting): it can install when the user has turned the network
    /// on, and can never turn it on.
    Agent,
}

/// Why a store operation failed.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// Downloading is off; the user turns it on in the app.
    #[error("downloading fonts is turned off")]
    NetworkOff,
    /// An agent tried what only the user may do: turn the network on, change a setting or the list
    /// of sources, or add or remove a family's copies in the OS user font folder.
    #[error("only the user can do this, in the app")]
    NotAllowed,
    /// Not an https URL a source can be added from.
    #[error("{0} is not an https URL")]
    BadUrl(String),
    /// The address is already one of the sources the user added.
    #[error("{0} is already in the list")]
    SourceListed(String),
    /// The user already added the most sources the store keeps.
    #[error("the list already has {0} sources, the most it holds")]
    TooManySources(usize),
    /// The source to change is no longer one the user added.
    #[error("{0} is no longer in the list")]
    SourceNotListed(String),
    /// Not a usable preview service address.
    #[error("{0} is not an https URL, or an http URL to 127.0.0.1 or [::1]")]
    BadServiceUrl(String),
    /// The family is from a host's index, which the store folder doesn't hold fonts of.
    #[error("{0} is from a host's index, whose fonts the store folder doesn't install")]
    HostFamily(String),
    /// No exact match in the index.
    #[error(transparent)]
    Unavailable(#[from] Unavailable),
    /// The index can't be used.
    #[error(transparent)]
    Index(#[from] IndexError),
    /// Every URL failed.
    #[error("downloading {what} failed: {}", reasons.join("; "))]
    Download {
        /// The file.
        what: String,
        /// Each URL's failure.
        reasons: Vec<String>,
    },
    /// The downloaded file isn't the one the index describes.
    #[error("{file} was rejected: {error}")]
    Verify {
        /// The file.
        file: String,
        /// What was wrong.
        error: VerifyError,
    },
    /// The family isn't installed.
    #[error("{0} is not installed")]
    NotInstalled(String),
    /// The operation was cancelled.
    #[error("cancelled")]
    Cancelled,
    /// Families can't be copied into the OS user font folder here; the reason says why.
    #[error("{0}")]
    Unsupported(String),
    /// Fonts the store didn't add already have the family's PostScript names, or sit where its
    /// copies would go.
    #[error("the family can't be copied into your fonts folder: {}", .0.iter().map(|c| match &c.postscript {
        Some(ps) => format!("{} already has the name {ps}", c.path.display()),
        None => format!("{} is in the way", c.path.display()),
    }).collect::<Vec<_>>().join("; "))]
    Conflict(Vec<Conflict>),
    /// The ledger of copies in the OS user font folder (`os-fonts.json`) can't be read or
    /// understood (damaged, or from a newer version), or a change would make it too large to be read
    /// again. It is kept as it is, and nothing that would change it runs.
    #[error("the record of fonts copied into your fonts folder (os-fonts.json in the font store) can't be used: {0}")]
    Ledger(String),
    /// A signed index record or key list was refused.
    #[error(transparent)]
    Signed(#[from] crate::signed::SignedError),
    /// Reading or writing the store failed.
    #[error("{what}: {source}")]
    Io {
        /// What was being done.
        what: String,
        /// The error.
        source: std::io::Error,
    },
}

pub(crate) fn io(what: impl Into<String>) -> impl FnOnce(std::io::Error) -> Error {
    let what = what.into();
    move |source| Error::Io { what, source }
}

/// Download progress of an install.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Progress {
    /// The file being downloaded, from 0.
    pub file: usize,
    /// Files to download.
    pub files: usize,
    /// Bytes downloaded, of all files.
    pub done: u64,
    /// Bytes of all files.
    pub total: u64,
}

/// An installed font file.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct InstalledFile {
    /// The file's name in the family folder.
    pub name: String,
    /// Its path in its source's repository; its name for a font an app made.
    pub path: String,
    /// Bytes.
    pub size: u64,
    /// sha256, lowercase hex.
    pub sha256: String,
    /// The commit of the index it was installed from; empty for a font an app made.
    pub commit: String,
    /// Its PostScript names.
    #[serde(default)]
    pub postscript: Vec<String>,
}

/// An installed family.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct InstalledFamily {
    /// The family name.
    pub family: String,
    /// The ID of the source it was installed from; [`own_source`] for a family an app made.
    #[serde(default = "google_fonts")]
    pub source: String,
    /// The folder in the store holding its files.
    pub dir: String,
    /// `OFL`, `APACHE2` or `UFL`; empty for a family an app made.
    pub license: String,
    /// The licence file's name in the folder.
    pub license_file: Option<String>,
    /// The installed files: all of the family's, or some faces.
    pub files: Vec<InstalledFile>,
    /// Whether to copy this family into the OS user font folder (`true`) or keep it in Craft
    /// apps only (`false`). New families installed by an agent start with `false`.
    /// With no recorded value, [`FontStore::craft_apps_only`] decides.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub available_to_all: Option<bool>,
}

#[derive(Default, Serialize, Deserialize)]
struct Manifest {
    version: u32,
    families: Vec<InstalledFamily>,
    /// The temporary folders in [`REMOVING`] of removals that were saved, each until it is gone: what is left
    /// there never goes back. A new removal takes none of these names.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    removed: Vec<String>,
    /// For the temporary folder in [`REMOVING`] of a removal that stopped and wasn't settled yet: the files
    /// it was taking out that a later write no longer listed. Only this tells that they were removed since,
    /// as a manifest that was lost and started again doesn't list them either.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    dropped: BTreeMap<String, BTreeSet<String>>,
}

fn google_fonts() -> String {
    GOOGLE_FONTS.into()
}

#[derive(Clone, Serialize, Deserialize)]
struct Settings {
    /// `None` until the user chooses. Files written before this field could be absent always
    /// hold a value, so an `off` there counts as the user's choice.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    network: Option<Network>,
    #[serde(default)]
    user_sources: Vec<UserSource>,
    #[serde(default)]
    preview_service: Option<String>,
    #[serde(default = "on")]
    previews: bool,
    /// The user keeps store fonts in Craft apps only: the font manager doesn't copy families
    /// into the OS user font folder.
    #[serde(default)]
    craft_apps_only: bool,
    /// The file exists but couldn't be read or parsed.
    #[serde(skip)]
    unreadable: bool,
}

fn on() -> bool {
    true
}

impl Default for Settings {
    fn default() -> Self {
        Self { network: None, user_sources: Vec::new(), preview_service: None, previews: true, craft_apps_only: false, unreadable: false }
    }
}

impl Settings {
    /// What a `settings.json` that can't be read or parsed stands for: the network off and no
    /// preview service, not even the host's default. A write starts from these.
    fn unreadable() -> Self {
        Self { network: Some(Network::Off), unreadable: true, ..Self::default() }
    }
}

/// Something [`FontStore::verify`] found wrong with an installed file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Problem {
    /// The family.
    pub family: String,
    /// The file.
    pub file: String,
    /// What is wrong; `None` when the file is missing.
    pub error: Option<VerifyError>,
}

/// A licence or NOTICE file's size and sha256, when the index has them. A format 1.0 index has
/// neither for the licence: the size cap is then the only check.
/// Appends the URLs `urls` doesn't have yet: an index's `{sha256}` template can name the preview
/// service already asked.
fn add_new(urls: &mut Vec<String>, more: Vec<String>) {
    for u in more {
        if !urls.contains(&u) {
            urls.push(u);
        }
    }
}

fn check_license(file: Option<&LicenseFile>, bytes: &[u8]) -> Result<(), VerifyError> {
    match file {
        Some(f) if bytes.len() as u64 != f.size => Err(VerifyError::Size { expected: f.size, actual: bytes.len() as u64 }),
        Some(f) if sha256_hex(bytes) != f.sha256 => Err(VerifyError::Sha256),
        _ => Ok(()),
    }
}

/// Called with the path of a file about to be written.
#[cfg(test)]
pub(crate) type WriteHook = Box<dyn Fn(&Path) + Send + Sync>;

/// The suite's font store.
///
/// Nothing here touches the network on its own: only [`FontStore::fetch_indexes`] and the installs
/// do, and only while the user has turned the network on.
pub struct FontStore {
    dir: PathBuf,
    caller: Caller,
    client: Client,
    catalog: Option<Arc<Catalog>>,
    pub(crate) pack_removal_cursor: AtomicUsize,
    pub(crate) pack_removal_round_end: AtomicUsize,
    /// The host's preview service, used while neither the environment nor the setting names one.
    /// Never saved.
    default_preview_service: Option<String>,
    /// The host's network setting, used while the user hasn't chosen. Never saved.
    default_network: Option<Network>,
    /// The OS user font folder, or why there is none.
    os_fonts: Result<OsFontFolder, String>,
    ledger_cache: os_fonts::LedgerCache,
    /// Tests: stands in for the environment variable.
    #[cfg(test)]
    preview_env: Option<Option<String>>,
    /// Signals that a call tried the lock while it was held, and whether it looks for a cancel before it tries again.
    #[cfg(test)]
    pub(crate) lock_contended: Option<std::sync::mpsc::Sender<bool>>,
    /// Runs after sharing finishes copying the files.
    #[cfg(test)]
    pub(crate) after_share: Option<fn(&Cancel)>,
    /// Runs immediately before the store attempts an atomic write.
    #[cfg(test)]
    pub(crate) before_write: Option<WriteHook>,
    /// Runs when an app's own family is in and the store is unlocked, before its copies are made.
    #[cfg(test)]
    own_unlocked: Option<Box<dyn Fn() + Send + Sync>>,
    /// Runs before each file of an app's own family is read, compared or prepared.
    #[cfg(test)]
    own_file: Option<Box<dyn Fn() + Send + Sync>>,
}

impl std::fmt::Debug for FontStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FontStore").field("dir", &self.dir).field("caller", &self.caller).finish_non_exhaustive()
    }
}

impl FontStore {
    /// The store for the app's own interface, in the folder every app reads.
    /// `None` where there is no per-user folder.
    pub fn for_user(env: &FontEnv) -> Option<Self> {
        let mut store = Self::new(font_store_dir(env)?, Caller::User);
        store.set_os_fonts(OsFontFolder::for_env(env));
        Some(store)
    }

    /// The store for an agent (MCP, CLI): it can never turn the network on.
    pub fn for_agent(env: &FontEnv) -> Option<Self> {
        let mut store = Self::new(font_store_dir(env)?, Caller::Agent);
        store.set_os_fonts(OsFontFolder::for_env(env));
        Some(store)
    }

    /// A store in `dir`, with no OS user font folder ([`FontStore::with_os_fonts`] sets one).
    pub fn new(dir: PathBuf, caller: Caller) -> Self {
        Self {
            dir,
            caller,
            client: Client::default(),
            catalog: None,
            pack_removal_cursor: AtomicUsize::new(0),
            pack_removal_round_end: AtomicUsize::new(0),
            default_preview_service: None,
            default_network: None,
            os_fonts: Err("no user font folder was given".into()),
            ledger_cache: os_fonts::LedgerCache::default(),
            #[cfg(test)]
            preview_env: None,
            #[cfg(test)]
            lock_contended: None,
            #[cfg(test)]
            after_share: None,
            #[cfg(test)]
            before_write: None,
            #[cfg(test)]
            own_unlocked: None,
            #[cfg(test)]
            own_file: None,
        }
    }

    /// Tests: reads `env` instead of [`PREVIEW_SERVICE_ENV`].
    #[cfg(test)]
    pub(crate) fn with_preview_env(mut self, env: Option<&str>) -> Self {
        self.preview_env = Some(env.map(str::to_string));
        self
    }

    /// The download client. Clones share the preview service's down state, so a pool built on one
    /// stops asking a service the store found unreachable, and the reverse.
    pub fn client(&self) -> Client {
        self.client.clone()
    }

    /// Uses `url` as the preview service while neither [`PREVIEW_SERVICE_ENV`] nor the user's
    /// setting names one. The host's default is never written to `settings.json`, so clearing
    /// the setting brings it back, and other apps sharing the store don't see it. An unusable
    /// URL counts as none.
    pub fn with_default_preview_service(mut self, url: &str) -> Self {
        self.default_preview_service = normalize_service_url(url);
        debug_assert!(self.default_preview_service.is_some(), "unusable preview service URL {url:?}");
        self
    }

    /// Uses `network` while the user hasn't chosen (no saved choice in `settings.json`). The
    /// host's default is never saved: the user's [`FontStore::enable_network`] or
    /// [`FontStore::disable_network`] beats it from then on, and other apps sharing the store
    /// don't see it. An agent's store ignores it, as an agent can never turn the network on.
    pub fn with_default_network(mut self, network: Network) -> Self {
        if self.caller == Caller::User {
            self.default_network = Some(network);
        }
        self
    }

    /// Uses `client` for downloads (other timeouts).
    pub fn with_client(mut self, client: Client) -> Self {
        self.client = client;
        self
    }

    /// Rescans `catalog` after each install and removal, so the app sees the change at once.
    /// Apps pass `Catalog::global().clone()`.
    pub fn with_catalog(mut self, catalog: Arc<Catalog>) -> Self {
        self.catalog = Some(catalog);
        self
    }

    /// The store's folder.
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// The folder for the preview service's subsets, which craft-font-manager caches. The store
    /// itself never reads or writes it.
    pub fn previews_dir(&self) -> PathBuf {
        self.dir.join(PREVIEWS)
    }

    /// Who drives this store.
    pub fn caller(&self) -> Caller {
        self.caller
    }

    // ----- install

    /// Installs every file of `family`. Files already installed with the same sha256 aren't
    /// downloaded again. When the family has copies in the OS user font folder, the user's install
    /// also copies the new files there; an agent's leaves them in [`FontStore::pending_files`].
    pub fn install_family(
        &self,
        index: &Index,
        family: &Family,
        cancel: &Cancel,
        progress: &mut dyn FnMut(Progress),
    ) -> Result<InstalledFamily, Error> {
        let files: Vec<&FontFile> = family.files.iter().collect();
        self.install(index, family, &files, cancel, progress)
    }

    /// Installs the file of one face (from [`Index::find_face`] or [`Index::find_postscript`]),
    /// with the family's licence.
    pub fn install_face(&self, index: &Index, face: Face<'_>, cancel: &Cancel, progress: &mut dyn FnMut(Progress)) -> Result<InstalledFamily, Error> {
        self.install(index, face.family, &[face.file], cancel, progress)
    }

    fn install(
        &self,
        index: &Index,
        family: &Family,
        files: &[&FontFile],
        cancel: &Cancel,
        progress: &mut dyn FnMut(Progress),
    ) -> Result<InstalledFamily, Error> {
        // The store folder is native only; a host's index belongs to a build without one (RFC-0034).
        if family.source.starts_with("host:") {
            return Err(Error::HostFamily(family.family.clone()));
        }
        let installed = self.installed_family(&family.source, &family.family);
        let folder = self.dir.join(family.dir());
        let have = |f: &FontFile| installed.as_ref().is_some_and(|i| i.files.iter().any(|x| x.name == f.file_name() && x.sha256 == f.sha256));
        let wanted: Vec<&FontFile> = files.iter().copied().filter(|f| !have(f) || !folder.join(f.file_name()).is_file()).collect();
        let license_missing = family.license_file_name().is_some_and(|name| !folder.join(name).is_file());
        if wanted.is_empty() && !license_missing {
            // Copies that can't be brought up to date show in `pending_files`.
            if let Err(Error::Cancelled) = self.reshare(&family.source, &family.family, Some(cancel)) {
                return Err(Error::Cancelled);
            }
            return installed.ok_or_else(|| Error::NotInstalled(family.family.clone()));
        }
        self.require_network()?;
        std::fs::create_dir_all(&self.dir).map_err(io("creating the font store folder"))?;
        self.sweep_staging();
        let stage = Stage::new(&self.dir)?;

        let total: u64 = wanted.iter().map(|f| f.size).sum();
        let mut done_before = 0u64;
        let mut staged = Vec::new();
        let mut archives = Archives::new();
        for (i, file) in wanted.iter().enumerate() {
            let mut on_bytes = |n: u64| progress(Progress { file: i, files: wanted.len(), done: done_before + n, total });
            let bytes =
                self.fetch_or_unpack(&self.font_wanted(index, family, file), &mut archives, cancel, &mut on_bytes, &|b| verify_font(file, b))?;
            done_before += file.size;
            staged.push(stage.write(file.file_name(), &bytes)?);
        }
        if license_missing && let Some(name) = family.license_file_name() {
            // A format 1.0 index has no size or sha256 for the licence: the size cap is the only
            // check.
            let max = family.license_file.as_ref().map_or(MAX_LICENSE_BYTES, |f| f.size);
            let check = |bytes: &[u8]| check_license(family.license_file.as_ref(), bytes);
            // Without a sha256 there is no mirror address.
            let mut urls = family.license_file.as_ref().map(|f| self.mirror_urls(family, "licences", &f.sha256)).unwrap_or_default();
            let mirrors = urls.len();
            add_new(&mut urls, index.license_urls(family));
            let archive = family.license_file.as_ref().and_then(|f| f.archive.as_ref());
            let want = Wanted { urls, mirrors, max, what: name, archive };
            let bytes = self.fetch_or_unpack(&want, &mut archives, cancel, &mut |_| {}, &check)?;
            staged.push(stage.write(name, &bytes)?);
        }
        let result = {
            let _lock = self.lock_with_cancel(Some(cancel))?;
            if !cancel.begin_commit() {
                return Err(Error::Cancelled);
            }
            let mut manifest = self.read_manifest();
            let commit = Commit::apply(Folder::ByPath(folder), &stage, &staged, &go_on)?;
            let entry = merge_entry(&mut manifest, index, family, &wanted, self.initial_choice());
            match self.write_manifest(&manifest) {
                Ok(()) => {
                    commit.keep();
                    Ok(entry)
                }
                Err(e) => Err(commit.undo(e)),
            }
        };
        drop(stage);
        self.rescan();
        if result.is_ok() {
            // Copies that can't be brought up to date show in `pending_files`.
            let _ = self.reshare(&family.source, &family.family, None);
        }
        result
    }

    /// The [`InstalledFamily::available_to_all`] of a new family: an agent's stays in Craft apps.
    fn initial_choice(&self) -> Option<bool> {
        (self.caller == Caller::Agent).then_some(false)
    }

    /// The bytes of `files` of `family`, in order, each checked as an install checks it (size,
    /// sha256, faces), without installing them: from the preview service, the index's URLs, or the
    /// archive a file is in. `progress` gets the bytes done of all the files. Every file comes, or
    /// the call fails.
    pub fn download_files(
        &self,
        index: &Index,
        family: &Family,
        files: &[&FontFile],
        cancel: &Cancel,
        progress: &mut dyn FnMut(u64),
    ) -> Result<Vec<Vec<u8>>, Error> {
        self.require_network()?;
        let mut archives = Archives::new();
        let mut done = 0u64;
        let mut out = Vec::with_capacity(files.len());
        for file in files {
            let mut on_bytes = |n: u64| progress(done.saturating_add(n));
            out.push(self.fetch_or_unpack(&self.font_wanted(index, family, file), &mut archives, cancel, &mut on_bytes, &|b| verify_font(file, b))?);
            done = done.saturating_add(file.size);
        }
        Ok(out)
    }

    /// Where a font file comes from: the preview service, then the index's URLs, then its archive.
    fn font_wanted<'a>(&self, index: &Index, family: &Family, file: &'a FontFile) -> Wanted<'a> {
        let mut urls = self.mirror_urls(family, "files", &file.sha256);
        let mirrors = urls.len();
        add_new(&mut urls, index.file_urls(family, file));
        Wanted { urls, mirrors, max: file.size, what: file.file_name(), archive: file.archive.as_ref() }
    }

    /// The text of `family`'s licence or NOTICE file: the copy installed beside its fonts, else
    /// downloaded and checked like an install's licence, from the preview service first.
    /// `Ok(None)` when the family has no such file.
    pub fn legal_text(&self, index: &Index, family: &Family, which: LegalText, cancel: &Cancel) -> Result<Option<String>, Error> {
        let (file, name, urls) = match which {
            LegalText::License => (family.license_file.as_ref(), family.license_file_name(), index.license_urls(family)),
            LegalText::Notice => (family.notice_file.as_ref(), family.notice_file.as_ref().map(LicenseFile::file_name), index.notice_urls(family)),
        };
        let Some(name) = name else { return Ok(None) };
        let max = file.map_or(MAX_LICENSE_BYTES, |f| f.size);
        let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).into_owned();
        let installed = self.dir.join(family.dir()).join(name);
        if std::fs::metadata(&installed).is_ok_and(|m| m.is_file() && m.len() <= max)
            && let Ok(bytes) = std::fs::read(&installed)
            && check_license(file, &bytes).is_ok()
        {
            return Ok(Some(text(&bytes)));
        }
        self.require_network()?;
        let mut all = file.map(|f| self.mirror_urls(family, "licences", &f.sha256)).unwrap_or_default();
        let mirrors = all.len();
        add_new(&mut all, urls);
        let want = Wanted { urls: all, mirrors, max, what: name, archive: file.and_then(|f| f.archive.as_ref()) };
        let bytes = self.fetch_or_unpack(&want, &mut Archives::new(), cancel, &mut |_| {}, &|b| check_license(file, b))?;
        Ok(Some(text(&bytes)))
    }

    /// The preview service's address for a file of `family` by its sha256; empty without a
    /// service, and for a family the user's sources added: the service holds only the built-in
    /// sources' files, and asking would tell it the file's hash.
    fn mirror_urls(&self, family: &Family, kind: &str, sha256: &str) -> Vec<String> {
        if !family.is_curated() {
            return Vec::new();
        }
        self.preview_service().map(|base| format!("{base}/v1/{kind}/{sha256}")).into_iter().collect()
    }

    /// Downloads from each URL in turn until one gives bytes that pass `check`. The first
    /// `mirrors` URLs come from the preview-service setting and may use loopback http; the rest
    /// are https only.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn fetch(
        &self,
        urls: &[String],
        mirrors: usize,
        max: u64,
        what: &str,
        cancel: &Cancel,
        on_bytes: &mut dyn FnMut(u64),
        check: &dyn Fn(&[u8]) -> Result<(), VerifyError>,
    ) -> Result<Vec<u8>, Error> {
        let mut reasons = Vec::new();
        // A rejection by an index URL is a corrupt file; a mirror's alone is one more failed source.
        let mut rejected = None;
        for (i, url) in urls.iter().enumerate() {
            let got =
                if i < mirrors { self.client.get_from_service(url, max, cancel, on_bytes) } else { self.client.get(url, max, cancel, on_bytes) };
            match got {
                Ok(bytes) => match check(&bytes) {
                    Ok(()) => return Ok(bytes),
                    Err(e) => {
                        reasons.push(format!("{}: {e}", host(url)));
                        if i >= mirrors {
                            rejected.get_or_insert(e);
                        }
                    }
                },
                Err(FetchError::Cancelled) => return Err(Error::Cancelled),
                Err(e) => reasons.push(format!("{}: {e}", host(url))),
            }
        }
        match rejected {
            Some(error) => Err(Error::Verify { file: what.to_string(), error }),
            None => Err(Error::Download { what: what.to_string(), reasons }),
        }
    }

    // ----- installed fonts

    /// The installed families, sorted by name.
    pub fn installed(&self) -> Vec<InstalledFamily> {
        self.read_manifest().families
    }

    /// The family of this name installed from `source`, ignoring case.
    pub fn installed_family(&self, source: &str, name: &str) -> Option<InstalledFamily> {
        self.installed().into_iter().find(|f| f.is(source, name))
    }

    /// Whether `file` is installed, with the index's sha256.
    pub fn is_installed(&self, family: &Family, file: &FontFile) -> bool {
        self.installed_family(&family.source, &family.family)
            .is_some_and(|i| i.files.iter().any(|x| x.name == file.file_name() && x.sha256 == file.sha256))
    }

    /// Removes the family of this name installed from `source`: its copies in the OS user font
    /// folder (as [`FontStore::withdraw`]), its files, its licence and its manifest entry. Its
    /// folder disappears at once and is deleted after. A family with copies in the OS folder is
    /// the user's to remove: an agent gets [`Error::NotAllowed`] and nothing changes. Copies this
    /// build can't reach ([`FontStore::copies_out_of_reach`]) stay, listed in the ledger. A family
    /// an app made ([`FontStore::install_own_family`]) goes file by file, as
    /// [`FontStore::remove_files`] takes them, and other files in its folder stay. Where a link is
    /// in the place of that folder, only the link goes.
    pub fn remove_family(&self, source: &str, name: &str) -> Result<(), Error> {
        if own::is_own_source(source) {
            // Windows moves a file an app has mapped, but not the folder it is in.
            return self.remove_files_with(source, name, None, &go_on);
        }
        let result = self.take_folder_out(source, name);
        self.rescan();
        result
    }

    fn take_folder_out(&self, source: &str, name: &str) -> Result<(), Error> {
        let lock = self.lock()?;
        let mut manifest = self.read_manifest();
        let Some(pos) = manifest.families.iter().position(|f| f.is(source, name)) else { return self.finish_removal(&lock, source, name, None) };
        self.check_withdrawal(source, name, None)?;
        let entry = manifest.families.remove(pos);
        let folder = self.dir.join(&entry.dir);
        let stage = Stage::in_dir_excluding(&self.dir.join(REMOVING), &manifest.taken_stages())?;
        let store = Folder::ByPath(self.dir.clone());
        let moving = [(folder, stage.dir.join(WHOLE))];
        let unlisted: Vec<String> = entry.files.into_iter().map(|f| f.name).collect();
        let removal = Removal { manifest: &manifest, source, name, dir: &entry.dir, unlisted: &unlisted, copies: None };
        self.commit_removal(stage, &store, &moving, &removal, &go_on)
    }

    /// Withdraws copies left by an interrupted removal of a family missing from the manifest, unless taking
    /// `lock` did that.
    fn finish_removal(&self, lock: &StoreLock<'_>, source: &str, name: &str, files: Option<&[String]>) -> Result<(), Error> {
        let copies = files.map(|f| self.copies_to_withdraw(source, name, f, &[])).transpose()?;
        if self.available_to_all_supported() && self.withdraw_left(lock, source, name, copies.as_deref())? {
            return Ok(());
        }
        if lock.has_withdrawn(source, name, files) { Ok(()) } else { Err(Error::NotInstalled(name.to_string())) }
    }

    /// Withdraws the copies of the store files `copies` of the family, or of all without them, but none that
    /// taking `lock` withdrew, which the ledger can still list. Tells whether there were any.
    fn withdraw_left(&self, lock: &StoreLock<'_>, source: &str, name: &str, copies: Option<&[String]>) -> Result<bool, Error> {
        let is_left = |file: &String| copies.is_none_or(|copies| copies.contains(file)) && !lock.has_withdrawn_copy(source, name, file);
        let left: Vec<String> = self.shared_store_files(source, name)?.into_iter().filter(is_left).collect();
        let is_any_left = self.check_withdrawal(source, name, Some(&left))?;
        if is_any_left {
            self.withdraw_for_removal(source, name, Some(&left))?;
        }
        Ok(is_any_left)
    }

    /// `files` and, for a family an app made, the files of earlier builds of the same faces whose
    /// copies are still in the OS user font folder, unless `staying` has the face.
    fn copies_to_withdraw(&self, source: &str, name: &str, files: &[String], staying: &[InstalledFile]) -> Result<Vec<String>, Error> {
        let mut copies = files.to_vec();
        if own::is_own_source(source) {
            let earlier = |n: &String| files.iter().any(|f| own::same_face(f, n)) && !staying.iter().any(|f| own::same_face(&f.name, n));
            copies.extend(self.shared_store_files(source, name)?.into_iter().filter(earlier));
        }
        Ok(copies)
    }

    /// Removes some files of an installed family (one style, say), by their names in its folder,
    /// with their copies in the OS user font folder. Taking out the last one removes the family.
    /// Names missing from the manifest can still have copies to withdraw. Files with copies in the OS
    /// folder are the user's to remove: an agent gets [`Error::NotAllowed`] and nothing changes.
    /// Copies this build can't reach stay, as for [`FontStore::remove_family`]. When a file can't
    /// be moved out or a copy can't be withdrawn, the files moved so far go back and the family
    /// keeps them all. The error names the folder of a file that can't go back.
    pub fn remove_files(&self, source: &str, name: &str, files: &[String]) -> Result<(), Error> {
        self.remove_files_with(source, name, Some(files), &go_on)
    }

    /// [`FontStore::remove_files`], running `before` before each file moves out; every file
    /// without `files`.
    fn remove_files_with(&self, source: &str, name: &str, files: Option<&[String]>, before: BeforeMove<'_>) -> Result<(), Error> {
        let result = self.take_files_out(source, name, files, before);
        self.rescan();
        result
    }

    /// Removes a family an app made when a link is in the place of its folder: the link goes, and
    /// the manifest no longer lists the family. The link is moved aside and looked at there before it
    /// is deleted. Anything else goes back, or stays in [`REMOVING`] when it can't.
    fn take_link_out(&self, removal: &Removal<'_>, link: PathBuf, before: BeforeMove<'_>) -> Result<(), Error> {
        let name = removal.name;
        let aside = self.dir.join(REMOVING);
        // Never deleted with what is in it, which may not be the store's.
        let stage = Stage::in_dir_excluding(&aside, &removal.manifest.taken_stages())?.keep_for_recovery();
        let dir = stage.dir.clone();
        let moved = dir.join(WHOLE);
        let store = Folder::ByPath(self.dir.clone());
        let mut taken = TakenOut::new(&store, &stage)?;
        let moving = [(link.clone(), moved.clone())];
        let record = self.note_removal(removal, &moving, &taken.stage, &dir)?;
        let result = taken.take(&moving, before).and_then(|()| {
            let gone_or_link = match find_staged(&taken.stage, &moved) {
                Ok(there) => there.is_symlink(),
                Err(e) => e.kind() == std::io::ErrorKind::NotFound,
            };
            if gone_or_link {
                return self.record_removal(&stage, &mut taken, removal, &record);
            }
            taken.kept = true;
            Err(match before(&moved, &link).and_then(|()| put_back(&taken.stage, &moved, &link)) {
                Ok(()) => io(format!("removing {name}"))(std::io::Error::other("its folder changed meanwhile")),
                Err(e) => {
                    let stage = taken.stage.place();
                    io(format!("removing {name}: its folder changed meanwhile, and what took its place is now \"removed\" in {stage}"))(e)
                }
            })
        });
        let result = if taken.kept {
            if result.is_ok() {
                // A link that can't be deleted now stays with the record, and the next call tries again.
                record.finish(&self.dir, &taken.stage, &dir);
            } else {
                let _ = remove_staged(&taken.stage, &dir.join(LEDGER_BACKUP));
                if !taken.needs_record {
                    forget_failed(&taken.stage, &dir);
                }
            }
            // Closes the stage, which is deleted below.
            drop(taken);
            result
        } else {
            result.map_err(|error| self.put_removal_back(stage, taken, error))
        };
        // Neither goes while it holds anything.
        let _ = std::fs::remove_dir(&dir).and_then(|()| std::fs::remove_dir(&aside));
        result
    }

    fn take_files_out(&self, source: &str, name: &str, files: Option<&[String]>, before: BeforeMove<'_>) -> Result<(), Error> {
        let lock = self.lock()?;
        let mut manifest = self.read_manifest();
        let taken_stages = manifest.taken_stages();
        let pos = manifest.families.iter().position(|f| f.is(source, name));
        let Some((pos, entry)) = pos.and_then(|pos| Some((pos, manifest.families.get_mut(pos)?))) else {
            return self.finish_removal(&lock, source, name, files);
        };
        // Only listed, safe names become paths, so a request can't reach outside the folder.
        let asked = |n: &String| safe_file_name(n) && files.is_none_or(|f| f.contains(n));
        let removing: Vec<String> = entry.files.iter().map(|f| f.name.clone()).filter(asked).collect();
        let listed = entry.files.clone();
        entry.files.retain(|f| !removing.contains(&f.name));
        // Names the manifest no longer lists can still have copies.
        let copies = files.map(|f| self.copies_to_withdraw(source, name, f, &entry.files)).transpose()?;
        if removing.is_empty() && files.is_some() {
            return self.withdraw_left(&lock, source, name, copies.as_deref()).map(drop);
        }
        let last = entry.files.is_empty();
        let copies = copies.as_deref().filter(|_| !last);
        self.check_withdrawal(source, name, copies)?;
        let dir = entry.dir.clone();
        let folder = self.dir.join(&dir);
        // The files a link leads to aren't the store's.
        let linked = own::is_own_source(source) && own::is_link(&folder);
        if linked && !last {
            return Err(io(format!("removing {name}"))(std::io::Error::other("a link is in the place of its folder")));
        }
        if linked {
            manifest.families.remove(pos);
            let removal = Removal { manifest: &manifest, source, name, dir: &dir, unlisted: &removing, copies: None };
            return self.take_link_out(&removal, folder, before);
        }
        // Files are read and move through the folder held here, also when a link takes its place later.
        let own = own::is_own_source(source);
        let held = if own { Folder::hold(&folder).map_err(io(format!("removing {name}")))? } else { Folder::ByPath(folder.clone()) };
        let stage = Stage::in_dir_excluding(&self.dir.join(REMOVING), &taken_stages)?;
        let taking = |n: &OsStr| (folder.join(n), stage.dir.join(n));
        let mut moving: Vec<(PathBuf, PathBuf)> = removing.iter().map(|f| taking(f.as_ref())).collect();
        if own {
            // Earlier builds of an app's styles go too, whose files have other names.
            let earlier = |n: &str| last || removing.iter().any(|r| own::same_face(r, n));
            for old in own::old_files(&held, &listed, &[]).map_err(io(format!("removing {name}")))? {
                if old.name.to_str().is_some_and(earlier) {
                    // One that can't be read, and so not checked, would stay behind.
                    old.checked.map_err(io(format!("removing {}", folder.join(&old.name).display())))?;
                    moving.push(taking(&old.name));
                }
            }
        }
        if last {
            // The licence goes with the last style. Files the store didn't install stay, and
            // keep the folder.
            if let Some(licence) = entry.license_file.clone().filter(|n| safe_file_name(n) && !removing.contains(n)) {
                moving.push(taking(licence.as_ref()));
            }
            manifest.families.remove(pos);
        }
        // A folder with a file's name isn't the store's.
        moving.retain(|(from, _)| !held.has_folder(from));
        let removal = Removal { manifest: &manifest, source, name, dir: &dir, unlisted: &removing, copies };
        self.commit_removal(stage, &held, &moving, &removal, before)?;
        if last {
            held.remove_if_empty();
        }
        Ok(())
    }

    /// Checks every installed file against the manifest: present, the right size and sha256,
    /// and a font.
    pub fn verify(&self) -> Vec<Problem> {
        let mut problems = Vec::new();
        for fam in self.installed() {
            for f in &fam.files {
                let path = self.dir.join(&fam.dir).join(&f.name);
                let problem = |error| Problem { family: fam.family.clone(), file: f.name.clone(), error };
                let Ok(bytes) = std::fs::read(&path) else {
                    problems.push(problem(None));
                    continue;
                };
                let error = if bytes.len() as u64 != f.size {
                    Some(VerifyError::Size { expected: f.size, actual: bytes.len() as u64 })
                } else if sha256_hex(&bytes) != f.sha256 {
                    Some(VerifyError::Sha256)
                } else if !is_font(&bytes) {
                    Some(VerifyError::NotAFont)
                } else {
                    None
                };
                if error.is_some() {
                    problems.push(problem(error));
                }
            }
        }
        problems
    }
}

impl InstalledFamily {
    fn empty() -> Self {
        Self {
            family: String::new(),
            source: String::new(),
            dir: String::new(),
            license: String::new(),
            license_file: None,
            files: Vec::new(),
            available_to_all: None,
        }
    }

    /// Whether this is the family `name` (ignoring case) from `source`.
    pub fn is(&self, source: &str, name: &str) -> bool {
        self.source == source && self.family.to_lowercase() == name.to_lowercase()
    }
}

pub(crate) fn read_limited(path: &Path, max: u64) -> Option<Vec<u8>> {
    if std::fs::metadata(path).ok()?.len() > max {
        return None;
    }
    std::fs::read(path).ok()
}

/// The environment value when set and not empty, else the setting; an unusable value counts as
/// unset.
#[cfg(test)]
pub(crate) fn resolve_preview_service(env: Option<&str>, setting: Option<&str>) -> Option<String> {
    resolve_preview_source(env, setting, None).0
}

/// The service in effect and where it came from: the environment value when set and not empty
/// (alone: an unusable one means no service), else the setting when usable, else the host's
/// default.
pub(crate) fn resolve_preview_source(env: Option<&str>, setting: Option<&str>, default: Option<&str>) -> (Option<String>, PreviewServiceSource) {
    let (url, source) = match env.map(str::trim).filter(|e| !e.is_empty()) {
        Some(e) => (normalize_service_url(e), PreviewServiceSource::Env),
        None => match setting.and_then(normalize_service_url) {
            Some(url) => (Some(url), PreviewServiceSource::Saved),
            None => (default.and_then(normalize_service_url), PreviewServiceSource::Default),
        },
    };
    if url.is_some() { (url, source) } else { (None, PreviewServiceSource::None) }
}

/// The preview-service address `url` stands for: without a trailing slash, when it is an https URL,
/// or an http one for a loopback host, with no credentials, query or fragment. [`Error::BadServiceUrl`]
/// otherwise.
pub fn check_preview_service(url: &str) -> Result<String, Error> {
    normalize_service_url(url).ok_or_else(|| Error::BadServiceUrl(url.trim().chars().take(200).collect()))
}

/// `url` without a trailing slash, when it is an https URL, or an http one for a loopback host,
/// with no credentials, query or fragment.
fn normalize_service_url(url: &str) -> Option<String> {
    let url = url.trim().trim_end_matches('/');
    if url.len() > 2000 || url.chars().any(|c| c.is_control() || c.is_whitespace() || c == '\\') {
        return None;
    }
    let (https, rest) = match (url.strip_prefix("https://"), url.strip_prefix("http://")) {
        (Some(r), _) => (true, r),
        (None, Some(r)) => (false, r),
        _ => return None,
    };
    let authority = rest.split('/').next().unwrap_or_default();
    if authority.is_empty() || authority.contains('@') || url.contains(['?', '#']) {
        return None;
    }
    let host = match authority.strip_prefix('[') {
        Some(v6) => v6.split(']').next().unwrap_or_default(),
        None => authority.split(':').next().unwrap_or_default(),
    };
    let loopback = matches!(host.to_ascii_lowercase().as_str(), "127.0.0.1" | "::1");
    (https || loopback).then(|| url.to_string())
}

fn host(url: &str) -> &str {
    url.split("://").nth(1).and_then(|r| r.split('/').next()).unwrap_or(url)
}
