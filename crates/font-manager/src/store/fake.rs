//! The in-memory font store used by tests.

use std::collections::VecDeque;
use std::time::Duration;

use craft_font_store::{is_source_address, same_source_address};

use super::{
    AtomicBool, Cancel, Condvar, Conflict, Downloaded, Family, HashMap, Index, Installer, MadeAvailable, Mutex, Ordering, Path, PathBuf, Progress,
    RemoveRequest, StoreError, StoreFamily, UserSource, err,
};
use super::{LegalText, PreviewServiceSource, PreviewStore};

/// How often a held download looks at its cancel flag.
const CANCEL_POLL: Duration = Duration::from_millis(5);
const MAX_USER_SOURCES: usize = 64;

type Failure = Box<dyn FnOnce() -> String + Send>;

/// What a [`FakeStore`] was asked to do.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Call {
    /// Asked to install the family.
    Install(String),
    /// The family and the file's path in the index.
    InstallFile(String, String),
    /// Asked to remove the family.
    Remove(String),
    /// Asked to download the family.
    Download(String),
    /// Asked to copy the family into the OS user font folder.
    MakeAvailable(String),
    /// Asked to take the family's copies out of the OS user font folder.
    Withdraw(String),
}

/// A font store without a network: "downloads" come from a table of file bytes by index path,
/// and installs write them into a folder as the real store does: `<dir>/<family>/<file>` for
/// Google Fonts, `<dir>/<family's folder>/<file>` for other sources. It records the source of each
/// family it installed, and refuses to download while downloads are off, like the real one.
/// It takes and refuses the same source addresses as the real one.
pub struct FakeStore {
    dir: PathBuf,
    files: HashMap<String, Vec<u8>>,
    allowed: AtomicBool,
    automation: AtomicBool,
    #[cfg(feature = "suite")]
    automation_store: Option<std::sync::Arc<FakeStore>>,
    calls: Mutex<Vec<Call>>,
    failure: Mutex<Option<Failure>>,
    #[cfg(feature = "suite")]
    removal_failure: Mutex<Option<Failure>>,
    #[cfg(feature = "suite")]
    source_removal_failure: Mutex<Option<StoreError>>,
    /// A google/fonts checkout to read files missing from `files` from.
    folder: Option<PathBuf>,
    /// The built-in indexes; the bundled ones when not given.
    builtin: Option<Index>,
    /// Index files user sources "download", by URL.
    served_indexes: HashMap<String, Vec<u8>>,
    user: Mutex<Vec<UserSource>>,
    preview_service: Mutex<Option<String>>,
    previews: Mutex<bool>,
    /// User sources downloaded so far, and those whose file changed since.
    fetched: Mutex<Vec<String>>,
    changed: Mutex<Vec<String>>,
    /// Downloads stop halfway while this is true.
    held: (Mutex<bool>, Condvar),
    /// Families made available to all apps, by name.
    available: Mutex<Vec<String>>,
    craft_apps_only: AtomicBool,
    /// Families' recorded choices, by lower-case name.
    choices: Mutex<HashMap<String, bool>>,
    /// What upcoming [`Installer::make_available`] calls refuse with.
    refusals: Mutex<VecDeque<Vec<Conflict>>>,
    /// Copies the next withdrawal leaves in place.
    left_in_place: Mutex<Vec<PathBuf>>,
    #[cfg(feature = "suite")]
    withdrawal_failure: Mutex<Option<StoreError>>,
    #[cfg(feature = "suite")]
    choice_failure: Mutex<Option<StoreError>>,
    #[cfg(feature = "suite")]
    before_copy: Mutex<Option<Box<dyn FnOnce() + Send>>>,
    #[cfg(feature = "suite")]
    before_write: Mutex<Option<Box<dyn FnOnce() + Send>>>,
    #[cfg(feature = "suite")]
    after_install: Mutex<Option<Box<dyn FnOnce() + Send>>>,
    #[cfg(feature = "suite")]
    after_download: Mutex<Option<Box<dyn FnOnce() + Send>>>,
    #[cfg(feature = "suite")]
    after_fetch: Mutex<Option<Box<dyn FnOnce() + Send>>>,
    #[cfg(feature = "suite")]
    hide_removal_target: bool,
    #[cfg(feature = "suite")]
    no_os_fonts: bool,
    /// The families it installed, with their sources.
    installed: Mutex<Vec<StoreFamily>>,
}

impl FakeStore {
    /// A store that installs into `dir` and serves downloads from `files`, keyed by index path.
    pub fn new(dir: impl Into<PathBuf>, files: HashMap<String, Vec<u8>>) -> FakeStore {
        FakeStore {
            dir: dir.into(),
            files,
            allowed: AtomicBool::new(false),
            automation: AtomicBool::new(true),
            #[cfg(feature = "suite")]
            automation_store: None,
            calls: Mutex::new(Vec::new()),
            failure: Mutex::new(None),
            #[cfg(feature = "suite")]
            removal_failure: Mutex::new(None),
            #[cfg(feature = "suite")]
            source_removal_failure: Mutex::new(None),
            folder: None,
            builtin: None,
            served_indexes: HashMap::new(),
            user: Mutex::new(Vec::new()),
            preview_service: Mutex::new(None),
            previews: Mutex::new(true),
            fetched: Mutex::new(Vec::new()),
            changed: Mutex::new(Vec::new()),
            held: (Mutex::new(false), Condvar::new()),
            available: Mutex::new(Vec::new()),
            craft_apps_only: AtomicBool::new(false),
            choices: Mutex::new(HashMap::new()),
            refusals: Mutex::new(VecDeque::new()),
            left_in_place: Mutex::new(Vec::new()),
            #[cfg(feature = "suite")]
            withdrawal_failure: Mutex::new(None),
            #[cfg(feature = "suite")]
            choice_failure: Mutex::new(None),
            #[cfg(feature = "suite")]
            before_copy: Mutex::new(None),
            #[cfg(feature = "suite")]
            before_write: Mutex::new(None),
            #[cfg(feature = "suite")]
            after_install: Mutex::new(None),
            #[cfg(feature = "suite")]
            after_download: Mutex::new(None),
            #[cfg(feature = "suite")]
            after_fetch: Mutex::new(None),
            #[cfg(feature = "suite")]
            hide_removal_target: false,
            #[cfg(feature = "suite")]
            no_os_fonts: false,
            installed: Mutex::new(Vec::new()),
        }
    }

    /// Uses `index` as the built-in indexes.
    pub fn with_index(mut self, index: Index) -> FakeStore {
        self.builtin = Some(index);
        self
    }

    /// Whether to provide an installer for automation.
    pub fn set_automation_installer(&self, enabled: bool) {
        self.automation.store(enabled, Ordering::SeqCst);
    }

    /// Uses a separate store for automation operations when the automation installer is enabled.
    #[cfg(feature = "suite")]
    pub fn with_automation_store(mut self, store: std::sync::Arc<FakeStore>) -> FakeStore {
        self.automation_store = Some(store);
        self
    }

    /// Reports that it cannot copy fonts to the OS user font folder.
    #[cfg(feature = "suite")]
    pub fn without_os_fonts(mut self) -> FakeStore {
        self.no_os_fonts = true;
        self
    }

    /// Hides recorded families and resolves whole-family removals only when they run.
    #[cfg(feature = "suite")]
    pub fn without_removal_target(mut self) -> FakeStore {
        self.hide_removal_target = true;
        self
    }

    /// Has the index at `url` "download" as `bytes` once added as a source.
    /// A registration replaces any earlier one that matches by [`same_source_address`],
    /// so lookup has one match.
    pub fn serving_index(mut self, url: &str, bytes: Vec<u8>) -> FakeStore {
        self.served_indexes.retain(|address, _| !same_source_address(address, url));
        self.served_indexes.insert(url.to_owned(), bytes);
        self
    }

    /// The index at `url` now differs from the one first downloaded. A source matches by [`same_source_address`].
    pub fn change_index(&self, url: &str) {
        if let Ok(mut changed) = self.changed.lock() {
            changed.push(url.to_owned());
        }
    }

    /// Also "downloads" files from a google/fonts checkout, by their path in the index.
    pub fn serving(mut self, checkout: impl Into<PathBuf>) -> FakeStore {
        self.folder = Some(checkout.into());
        self
    }

    /// The next download fails with `error`, as when the network is down.
    pub fn fail_next(&self, error: &str) {
        let error = error.to_owned();
        self.fail_next_with(move || error);
    }

    /// The next download runs `failure` on its worker to get the error message.
    pub fn fail_next_with(&self, failure: impl FnOnce() -> String + Send + 'static) {
        if let Ok(mut next) = self.failure.lock() {
            *next = Some(Box::new(failure));
        }
    }

    /// The next removal runs `failure` on its worker to get the error message.
    #[cfg(feature = "suite")]
    pub fn fail_next_removal_with(&self, failure: impl FnOnce() -> String + Send + 'static) {
        *self.removal_failure.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(Box::new(failure));
    }

    /// Refuses the next attempt to remove a source.
    #[cfg(feature = "suite")]
    pub fn fail_next_source_removal(&self, error: &str) {
        *self.source_removal_failure.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(StoreError::new(error));
    }

    /// Clears the download state for an address while the source list is locked.
    fn forget_source(&self, url: &str) -> Result<(), StoreError> {
        let mut fetched = self.fetched.lock().map_err(err)?;
        let mut changed = self.changed.lock().map_err(err)?;
        fetched.retain(|address| !same_source_address(address, url));
        changed.retain(|address| !same_source_address(address, url));
        Ok(())
    }

    /// The next [`Installer::make_available`] is refused for `conflicts`.
    pub fn refuse_next(&self, conflicts: Vec<Conflict>) {
        self.refuse_next_copies([conflicts]);
    }

    /// Each upcoming [`Installer::make_available`] call is refused with the next list of conflicts.
    pub fn refuse_next_copies(&self, conflicts: impl IntoIterator<Item = Vec<Conflict>>) {
        if let Ok(mut refusals) = self.refusals.lock() {
            *refusals = conflicts.into_iter().collect();
        }
    }

    /// The next withdrawal leaves these changed copies in place.
    pub fn leave_on_next_withdrawal(&self, files: Vec<PathBuf>) {
        if let Ok(mut left_in_place) = self.left_in_place.lock() {
            *left_in_place = files;
        }
    }

    /// The next withdrawal fails before taking back any copies.
    #[cfg(feature = "suite")]
    pub fn fail_next_withdrawal(&self, error: &str) {
        *self.withdrawal_failure.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(StoreError::new(error));
    }

    /// The next attempt to save a family's sharing choice fails.
    #[cfg(feature = "suite")]
    pub fn fail_next_sharing_choice(&self, error: &str) {
        *self.choice_failure.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(StoreError::new(error));
    }

    /// Runs `before` at the start of the next copy to the OS font folder.
    #[cfg(feature = "suite")]
    pub fn before_next_copy(&self, before: impl FnOnce() + Send + 'static) {
        *self.before_copy.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(Box::new(before));
    }

    /// Runs `before` when the next install has committed to writing its files.
    #[cfg(feature = "suite")]
    pub fn before_next_write(&self, before: impl FnOnce() + Send + 'static) {
        *self.before_write.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(Box::new(before));
    }

    /// Runs `after` once the next install has written its files and recorded the family.
    #[cfg(feature = "suite")]
    pub fn after_next_install(&self, after: impl FnOnce() + Send + 'static) {
        *self.after_install.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(Box::new(after));
    }

    /// Runs `after` once the next preview download has read its files and passed its last cancellation check.
    #[cfg(feature = "suite")]
    pub fn after_next_download(&self, after: impl FnOnce() + Send + 'static) {
        *self.after_download.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(Box::new(after));
    }

    /// Runs `after` once the next download of the sources' indexes has read them, before it returns them.
    #[cfg(feature = "suite")]
    pub fn after_next_fetch(&self, after: impl FnOnce() + Send + 'static) {
        *self.after_fetch.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(Box::new(after));
    }

    /// Downloads report half their bytes, then wait until [`FakeStore::release`] or their cancel flag (with
    /// `Runner::Thread`).
    pub fn hold(&self) {
        if let Ok(mut held) = self.held.0.lock() {
            *held = true;
        }
    }

    /// Let held downloads finish; see [`FakeStore::hold`].
    pub fn release(&self) {
        if let Ok(mut held) = self.held.0.lock() {
            *held = false;
        }
        self.held.1.notify_all();
    }

    fn wait_while_held(&self, cancel: &Cancel) {
        let Ok(mut held) = self.held.0.lock() else { return };
        while *held && !cancel.is_cancelled() {
            match self.held.1.wait_timeout(held, CANCEL_POLL) {
                Ok((h, _)) => held = h,
                Err(_) => return,
            }
        }
    }

    /// Everything asked of it, downloads refused for lack of consent included.
    pub fn calls(&self) -> Vec<Call> {
        self.calls.lock().map(|c| c.clone()).unwrap_or_default()
    }

    fn record(&self, call: Call) {
        if let Ok(mut calls) = self.calls.lock() {
            calls.push(call);
        }
    }

    /// The files of `family`, or the one at `only`; `None` when `cancel` stopped it.
    fn fetch(
        &self,
        family: &Family,
        only: Option<&str>,
        cancel: &Cancel,
        progress: &mut dyn FnMut(Progress),
    ) -> Result<Option<Vec<Downloaded>>, StoreError> {
        if !self.downloads_allowed() {
            return Err(StoreError("downloading fonts is turned off".into()));
        }
        let failure = self.failure.lock().ok().and_then(|mut f| f.take());
        if let Some(failure) = failure {
            return Err(StoreError(failure()));
        }
        let wanted: Vec<_> = family.files.iter().filter(|f| only.is_none_or(|p| p == f.path)).collect();
        let total = wanted.iter().map(|f| f.size).sum();
        progress(Progress { done: total / 2, total });
        self.wait_while_held(cancel);
        if cancel.is_cancelled() {
            return Ok(None);
        }
        let mut done = 0u64;
        let mut out = Vec::new();
        for file in wanted {
            if cancel.is_cancelled() {
                return Ok(None);
            }
            let from_folder = || self.folder.as_ref().and_then(|dir| std::fs::read(dir.join(&file.path)).ok());
            let bytes =
                self.files.get(&file.path).cloned().or_else(from_folder).ok_or_else(|| StoreError(format!("{} isn't available", file.path)))?;
            done = done.saturating_add(file.size);
            progress(Progress { done, total });
            out.push(Downloaded { path: file.path.clone(), bytes });
        }
        Ok((!cancel.is_cancelled()).then_some(out))
    }

    fn write_install(&self, family: &Family, files: Vec<Downloaded>, cancel: &Cancel) -> Result<Option<()>, StoreError> {
        if !cancel.begin_commit() {
            return Ok(None);
        }
        #[cfg(feature = "suite")]
        {
            let before = self.before_write.lock().map_err(err)?.take();
            if let Some(before) = before {
                before();
            }
        }
        let dir = if family.source == "google/fonts" { self.dir.join(&family.family) } else { self.dir.join(family.dir()) };
        std::fs::create_dir_all(&dir).map_err(err)?;
        for file in files {
            let name = file.path.rsplit('/').next().unwrap_or(&file.path);
            std::fs::write(dir.join(name), &file.bytes).map_err(err)?;
        }
        {
            let mut installed = self.installed.lock().map_err(err)?;
            if !installed.iter().any(|f| f.dir == dir) {
                installed.push(StoreFamily::new(family.source.clone(), family.family.clone(), dir));
            }
        }
        #[cfg(feature = "suite")]
        {
            let after = self.after_install.lock().map_err(err)?.take();
            if let Some(after) = after {
                after();
            }
        }
        Ok(Some(()))
    }

    /// The recorded family whose folder holds one of `files`.
    fn recorded(&self, files: &[PathBuf]) -> Option<StoreFamily> {
        let installed = self.installed.lock().ok()?;
        installed.iter().find(|f| files.iter().any(|path| path.starts_with(&f.dir))).cloned()
    }

    fn in_store(&self, path: &Path) -> bool {
        path.starts_with(&self.dir)
    }
}

/// Checks the scheme, that the font store takes the address, and that no source but the one at `replacing` has it.
fn check_new_address(user: &[UserSource], url: &str, replacing: Option<&str>) -> Result<(), StoreError> {
    if !url.starts_with("https://") {
        return Err(StoreError("an index address starts with https://".into()));
    }
    if !is_source_address(url) {
        return Err(StoreError(format!("{url} is not a valid HTTPS address")));
    }
    if replacing != Some(url) && user.iter().any(|s| replacing != Some(s.url.as_str()) && same_source_address(&s.url, url)) {
        return Err(StoreError(format!("{url} is already in the list")));
    }
    Ok(())
}

impl Installer for FakeStore {
    fn for_automation(&self) -> Option<&dyn Installer> {
        #[cfg(feature = "suite")]
        if let Some(store) = &self.automation_store {
            return self.automation.load(Ordering::SeqCst).then_some(store.as_ref() as &dyn Installer);
        }
        // Installs write only to the store.
        self.automation.load(Ordering::SeqCst).then_some(self as &dyn Installer)
    }

    fn records_automation_sharing_choice(&self) -> bool {
        false
    }

    fn downloads_allowed(&self) -> bool {
        self.allowed.load(Ordering::SeqCst)
    }

    fn allow_downloads(&self, allowed: bool) -> Result<(), StoreError> {
        self.allowed.store(allowed, Ordering::SeqCst);
        Ok(())
    }

    fn install(&self, index: &Index, family: &Family, progress: &mut dyn FnMut(Progress)) -> Result<(), StoreError> {
        self.install_cancelable(index, family, &Cancel::new(), progress).map(drop)
    }

    fn install_file(&self, index: &Index, family: &Family, path: &str, progress: &mut dyn FnMut(Progress)) -> Result<(), StoreError> {
        self.install_file_cancelable(index, family, path, &Cancel::new(), progress).map(drop)
    }

    fn can_cancel(&self) -> bool {
        true
    }

    fn install_cancelable(&self, _: &Index, family: &Family, cancel: &Cancel, progress: &mut dyn FnMut(Progress)) -> Result<Option<()>, StoreError> {
        self.record(Call::Install(family.family.clone()));
        match self.fetch(family, None, cancel, progress)? {
            Some(files) => self.write_install(family, files, cancel),
            None => Ok(None),
        }
    }

    fn install_file_cancelable(
        &self,
        _: &Index,
        family: &Family,
        path: &str,
        cancel: &Cancel,
        progress: &mut dyn FnMut(Progress),
    ) -> Result<Option<()>, StoreError> {
        self.record(Call::InstallFile(family.family.clone(), path.to_owned()));
        match self.fetch(family, Some(path), cancel, progress)? {
            Some(files) => self.write_install(family, files, cancel),
            None => Ok(None),
        }
    }

    fn remove(&self, request: &RemoveRequest) -> Result<(), StoreError> {
        self.record(Call::Remove(request.family.clone()));
        #[cfg(feature = "suite")]
        {
            let failure = self.removal_failure.lock().map_err(err)?.take();
            if let Some(failure) = failure {
                return Err(StoreError(failure()));
            }
        }
        if let Some(outside) = request.files.iter().find(|f| !self.in_store(f)) {
            return Err(StoreError(format!("{} isn't in the font store", outside.display())));
        }
        if request.whole {
            self.available.lock().map_err(err)?.retain(|f| !f.eq_ignore_ascii_case(&request.family));
            self.choices.lock().map_err(err)?.remove(&request.family.to_lowercase());
        }
        if request.whole
            && let Some(family) = request.target.clone().or_else(|| self.recorded(&request.files))
        {
            std::fs::remove_dir_all(&family.dir).map_err(err)?;
            self.installed.lock().map_err(err)?.retain(|f| f.dir != family.dir);
            return Ok(());
        }
        for file in &request.files {
            std::fs::remove_file(file).map_err(err)?;
        }
        Ok(())
    }

    fn removal_target(&self, request: &RemoveRequest) -> Option<StoreFamily> {
        #[cfg(feature = "suite")]
        if self.hide_removal_target {
            return None;
        }
        if request.files.iter().any(|file| !self.in_store(file)) {
            return None;
        }
        self.recorded(&request.files)
    }

    fn download(&self, index: &Index, family: &Family, progress: &mut dyn FnMut(Progress)) -> Result<Vec<Downloaded>, StoreError> {
        self.download_cancelable(index, family, &Cancel::new(), progress).map(Option::unwrap_or_default)
    }

    fn download_cancelable(
        &self,
        _: &Index,
        family: &Family,
        cancel: &Cancel,
        progress: &mut dyn FnMut(Progress),
    ) -> Result<Option<Vec<Downloaded>>, StoreError> {
        self.record(Call::Download(family.family.clone()));
        let files = self.fetch(family, None, cancel, progress)?;
        #[cfg(feature = "suite")]
        if files.is_some() {
            let after = self.after_download.lock().map_err(err)?.take();
            if let Some(after) = after {
                after();
            }
        }
        Ok(files)
    }

    fn indexes(&self) -> Result<Index, StoreError> {
        let builtin = match &self.builtin {
            Some(index) => index.clone(),
            None => crate::index::bundled().map_err(err)?,
        };
        let fetched = self.fetched.lock().map(|f| f.clone()).unwrap_or_default();
        let changed = self.changed.lock().map(|c| c.clone()).unwrap_or_default();
        let mut users = Vec::new();
        let mut problems = Vec::new();
        for source in self.user_sources() {
            let problem = |error: String| craft_font_store::SourceProblem {
                source: source.url.clone(),
                name: source.url.clone(),
                error,
                kind: craft_font_store::ProblemKind::Source,
            };
            if !fetched.contains(&source.url) {
                problems.push(problem("not downloaded yet".into()));
                continue;
            }
            let served = self.served_indexes.iter().find(|(url, _)| same_source_address(url, &source.url));
            match served.map(|(_, bytes)| Index::from_user_bytes(bytes, &source.url)) {
                Some(Ok(mut index)) => {
                    if changed.iter().any(|address| same_source_address(address, &source.url)) {
                        index.mark_changed();
                    }
                    users.push(index);
                }
                Some(Err(e)) => problems.push(problem(e.to_string())),
                None => problems.push(problem("nothing at this address".into())),
            }
        }
        Ok(Index::merge(std::iter::once(builtin).chain(users)).with_problems(problems))
    }

    fn fetch_indexes(&self) -> Result<Index, StoreError> {
        if !self.downloads_allowed() {
            return Err(StoreError("downloading fonts is turned off".into()));
        }
        {
            let user = self.user.lock().map_err(err)?;
            *self.fetched.lock().map_err(err)? = user.iter().map(|s| s.url.clone()).collect();
        }
        let index = self.indexes();
        #[cfg(feature = "suite")]
        {
            let after = self.after_fetch.lock().map_err(err)?.take();
            if let Some(after) = after {
                after();
            }
        }
        index
    }

    fn user_sources(&self) -> Vec<UserSource> {
        self.user.lock().map(|u| u.clone()).unwrap_or_default()
    }

    fn add_user_source(&self, url: &str) -> Result<(), StoreError> {
        let url = url.trim();
        let mut user = self.user.lock().map_err(err)?;
        check_new_address(&user, url, None)?;
        if user.len() >= MAX_USER_SOURCES {
            return Err(StoreError(format!("the list already has {MAX_USER_SOURCES} sources")));
        }
        user.push(UserSource { url: url.to_owned(), added_at: 0, last_sha256: None });
        Ok(())
    }

    fn replace_user_source(&self, url: &str, new_url: &str) -> Result<(), StoreError> {
        let new_url = new_url.trim();
        let mut user = self.user.lock().map_err(err)?;
        check_new_address(&user, new_url, Some(url))?;
        let source = user.iter_mut().find(|s| s.url == url).ok_or_else(|| StoreError(format!("{url} is no longer in the list")))?;
        if new_url == url {
            return Ok(());
        }
        self.forget_source(url)?;
        *source = UserSource { url: new_url.to_owned(), added_at: 0, last_sha256: None };
        Ok(())
    }

    fn remove_user_source(&self, url: &str) -> Result<(), StoreError> {
        #[cfg(feature = "suite")]
        if let Some(error) = self.source_removal_failure.lock().map_err(err)?.take() {
            return Err(error);
        }
        let mut user = self.user.lock().map_err(err)?;
        // Another spelling of a listed address is not in the list, and that source keeps its download.
        if user.iter().any(|s| s.url == url) {
            self.forget_source(url)?;
            user.retain(|s| s.url != url);
        }
        Ok(())
    }

    fn preview_service_source(&self) -> PreviewServiceSource {
        if self.preview_service().is_some() { PreviewServiceSource::Saved } else { PreviewServiceSource::None }
    }

    fn set_previews_enabled(&self, enabled: bool) -> Result<(), StoreError> {
        *self.previews.lock().map_err(err)? = enabled;
        Ok(())
    }

    fn set_preview_service(&self, url: Option<&str>) -> Result<(), StoreError> {
        // The address check is the native store's; the browser has no preview service to reach.
        #[cfg(not(target_arch = "wasm32"))]
        let url = url.map(craft_font_store::check_preview_service).transpose().map_err(err)?;
        #[cfg(target_arch = "wasm32")]
        let url = url.map(str::to_owned);
        *self.preview_service.lock().map_err(err)? = url;
        Ok(())
    }

    /// Served from the file table by the index path, like a font.
    fn legal_text(&self, _: &Index, family: &Family, which: LegalText) -> Result<Option<String>, StoreError> {
        let path = match which {
            LegalText::License => family.license_file.as_ref().map(|f| f.path.as_str()).or(family.license_path.as_deref()),
            LegalText::Notice => family.notice_file.as_ref().map(|f| f.path.as_str()),
        };
        let Some(path) = path else { return Ok(None) };
        if !self.downloads_allowed() {
            return Err(StoreError("downloading fonts is turned off".into()));
        }
        let bytes = self.files.get(path).ok_or_else(|| StoreError(format!("{path} isn't available")))?;
        Ok(Some(String::from_utf8_lossy(bytes).into_owned()))
    }

    fn available_to_all_supported(&self) -> bool {
        #[cfg(feature = "suite")]
        {
            !self.no_os_fonts
        }
        #[cfg(not(feature = "suite"))]
        {
            true
        }
    }

    fn is_available_to_all(&self, family: &str, _files: &[PathBuf]) -> bool {
        self.available.lock().is_ok_and(|a| a.iter().any(|f| f.eq_ignore_ascii_case(family)))
    }

    fn craft_apps_only(&self) -> bool {
        self.craft_apps_only.load(Ordering::SeqCst)
    }

    fn set_craft_apps_only(&self, on: bool) -> Result<(), StoreError> {
        self.craft_apps_only.store(on, Ordering::SeqCst);
        Ok(())
    }

    /// The families it installed, and the other folders in its folder but the preview cache and the folders of
    /// other sources' families, as families.
    fn store_families(&self) -> Vec<(String, Vec<PathBuf>)> {
        let previews = self.preview_cache();
        let installed = self.installed_families();
        let dirs = std::fs::read_dir(&self.dir).into_iter().flatten().flatten().map(|e| e.path());
        let others = dirs.filter(|dir| dir.is_dir() && Some(dir) != previews.as_ref() && !installed.iter().any(|f| f.dir.starts_with(dir)));
        let others = others.map(|dir| (dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(), vec![dir]));
        installed.iter().map(|f| (f.family.clone(), vec![f.dir.clone()])).chain(others).collect()
    }

    fn installed_families(&self) -> Vec<StoreFamily> {
        #[cfg(feature = "suite")]
        if self.hide_removal_target {
            return Vec::new();
        }
        self.installed.lock().map(|i| i.clone()).unwrap_or_default()
    }

    fn tracks_installed_sources(&self) -> bool {
        #[cfg(feature = "suite")]
        {
            !self.hide_removal_target
        }
        #[cfg(not(feature = "suite"))]
        {
            true
        }
    }

    fn available_to_all_choice(&self, family: &str, _files: &[PathBuf]) -> Option<bool> {
        self.choices.lock().ok()?.get(&family.to_lowercase()).copied()
    }

    fn set_available_to_all_choice(&self, family: &str, _files: &[PathBuf], on: bool) -> Result<(), StoreError> {
        #[cfg(feature = "suite")]
        if let Some(error) = self.choice_failure.lock().map_err(err)?.take() {
            return Err(error);
        }
        self.choices.lock().map_err(err)?.insert(family.to_lowercase(), on);
        Ok(())
    }

    fn make_available(&self, family: &str, _files: &[PathBuf]) -> Result<MadeAvailable, StoreError> {
        #[cfg(feature = "suite")]
        {
            let before = self.before_copy.lock().map_err(err)?.take();
            if let Some(before) = before {
                before();
            }
        }
        self.record(Call::MakeAvailable(family.to_owned()));
        if let Some(conflicts) = self.refusals.lock().map_err(err)?.pop_front() {
            return Ok(MadeAvailable::Refused(conflicts));
        }
        let mut available = self.available.lock().map_err(err)?;
        if !available.iter().any(|f| f.eq_ignore_ascii_case(family)) {
            available.push(family.to_owned());
        }
        Ok(MadeAvailable::Done)
    }

    fn withdraw(&self, family: &str, _files: &[PathBuf]) -> Result<Vec<PathBuf>, StoreError> {
        self.record(Call::Withdraw(family.to_owned()));
        #[cfg(feature = "suite")]
        if let Some(error) = self.withdrawal_failure.lock().map_err(err)?.take() {
            return Err(error);
        }
        self.available.lock().map_err(err)?.retain(|f| !f.eq_ignore_ascii_case(family));
        Ok(std::mem::take(&mut *self.left_in_place.lock().map_err(err)?))
    }
}

impl PreviewStore for FakeStore {
    fn preview_service(&self) -> Option<String> {
        self.preview_service.lock().ok()?.clone()
    }

    fn previews_enabled(&self) -> bool {
        self.previews.lock().map_or(true, |p| *p)
    }

    fn preview_cache(&self) -> Option<PathBuf> {
        Some(self.dir.join("previews"))
    }
}
