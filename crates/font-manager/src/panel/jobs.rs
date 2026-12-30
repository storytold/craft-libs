//! Installs, removals, preview downloads and copies to the OS user font folder, run through the Host's jobs, one at a
//! time.

use std::cell::Cell;
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, PoisonError};

use craft_font_catalog::{FaceInfo, Source};
use craft_host::{Host, Wake};

use crate::Catalog;
use crate::index::{Family, Index};
use crate::installed::same_family_name;
use crate::panel::app::{Failure, family_key};
use crate::panel::installs::StoreKey;
use crate::store::{Cancel, Downloaded, Installer, MadeAvailable, Progress, RemoveRequest, StoreError, StoreFamily};

type Task = Box<dyn FnOnce() + Send>;

/// None when the current input policy refused the job before it started.
pub(crate) type JobResult<T> = Option<Result<T, StoreError>>;

/// Selects the installer whose download permission and operations apply to this input.
pub(crate) fn download_installer(installer: &dyn Installer, injected: bool) -> &dyn Installer {
    if injected { installer.for_automation().unwrap_or(installer) } else { installer }
}

pub(crate) fn install_requires_user(installer: &dyn Installer, automation: Option<&dyn Installer>) -> bool {
    automation.is_none() && installer.available_to_all_supported()
}

/// Runs `task` as a job of `host`, or of the Host builder's default jobs without one.
pub fn spawn(host: Option<&Arc<Host>>, name: &str, task: Task) {
    match host {
        Some(host) => host.jobs().spawn(name, task),
        None => craft_host::Jobs::spawn(&*craft_host::default_jobs(), name, task),
    }
}

/// The jobs waiting, and whether a runner is draining them.
#[derive(Default)]
struct Queue {
    /// Each job's task, with the job's ID.
    tasks: VecDeque<(u64, Task)>,
    draining: bool,
}

/// Why a job ended when the host dropped its runner before it ran.
const NOT_STARTED: &str = "the background job couldn't start";
/// Why a job ended when its task panicked.
const STOPPED: &str = "the background job stopped unexpectedly";

/// Runs the waiting jobs in order, as one job of the host. Dropped before it ran (a thread that could not start), it
/// ends the waiting jobs with [`NOT_STARTED`] and lets the next request start another runner.
struct Runner {
    /// None once [`Runner::run`] has taken it.
    queue: Option<Arc<Mutex<Queue>>>,
    tx: Sender<Msg>,
    wake: Wake,
}

impl Runner {
    /// Runs jobs until none waits. A job that panics ends with [`STOPPED`], and the next one runs.
    fn run(mut self) {
        let Some(queue) = self.queue.take() else { return };
        loop {
            let next = {
                let mut queue = queue.lock().unwrap_or_else(PoisonError::into_inner);
                let next = queue.tasks.pop_front();
                queue.draining = next.is_some();
                next
            };
            let Some((id, task)) = next else { return };
            // The task reports a panic of its own steps; this one came before them.
            if catch_unwind(AssertUnwindSafe(task)).is_err() {
                let _ = self.tx.send(Msg::Done(id, Some(Err(StoreError::new(STOPPED))), Vec::new()));
                self.wake.wake();
            }
        }
    }
}

impl Drop for Runner {
    fn drop(&mut self) {
        let Some(queue) = self.queue.take() else { return };
        let waiting = {
            let mut queue = queue.lock().unwrap_or_else(PoisonError::into_inner);
            queue.draining = false;
            std::mem::take(&mut queue.tasks)
        };
        for (id, _) in waiting {
            let _ = self.tx.send(Msg::Done(id, Some(Err(StoreError::new(NOT_STARTED))), Vec::new()));
        }
        self.wake.wake();
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
/// What a job does.
#[non_exhaustive]
pub enum Kind {
    /// Installs a family or one of its files.
    Install,
    /// Removes installed files.
    Remove,
    /// Downloads a family for preview only.
    Preview,
    /// Copies to or withdraws from the OS user font folder: a family's switch, or the start-up copy, which has no
    /// family.
    SystemFonts,
}

/// A job that has not ended.
#[non_exhaustive]
pub struct Running {
    /// The job's ID within the panel.
    pub id: u64,
    /// The family's source; empty for a removal, which goes by the installed files.
    pub source: String,
    /// The family's name.
    pub family: String,
    /// What the job does.
    pub kind: Kind,
    /// One file's index path or store path, when the job is for one style.
    pub file: Option<String>,
    /// An install's choice of the OS user font folder (see [`Request::Install`]).
    pub share: Option<bool>,
    /// Exact paths named by removals and replacements.
    removes: Vec<PathBuf>,
    /// The folders this job removes in full.
    pub(crate) removes_families: Vec<StoreFamily>,
    /// Whole store families whose folders could not be resolved when the job was queued.
    removes_by_name: Vec<String>,
    /// Store files whose availability this job changes.
    switches: Vec<PathBuf>,
    /// Whether the panel must stay alive to show this job's result.
    busy: bool,
    /// The latest report of the installer.
    pub progress: Progress,
    pub(crate) hidden_download: Option<Failure>,
    /// Stops the download; none for a job that can't be canceled.
    cancel: Option<Cancel>,
}

impl Running {
    pub(crate) fn matches(&self, source: &str, family: &str) -> bool {
        self.source == source && same_family_name(&self.family, family)
    }

    /// Whether this job removes the store face.
    fn removes_file(&self, face: &FaceInfo) -> bool {
        face.source == Source::Store && self.removes(&face.family, face.path.as_slice(), None)
    }

    /// Whether this job removes any of the files, overlaps the folder, or removes the whole family by name.
    fn removes(&self, family: &str, files: &[PathBuf], folder: Option<&Path>) -> bool {
        self.removes_by_name.iter().any(|name| same_family_name(name, family))
            || self.removes.iter().any(|path| files.contains(path) || folder.is_some_and(|dir| path.starts_with(dir)))
            || self.removes_families.iter().any(|target| {
                files.iter().any(|path| path.starts_with(&target.dir))
                    || folder.is_some_and(|dir| dir.starts_with(&target.dir) || target.dir.starts_with(dir))
            })
    }

    pub(crate) fn removes_any(&self, faces: &[FaceInfo]) -> bool {
        faces.iter().any(|face| self.removes_file(face))
    }

    /// Whether this job overlaps the removal request.
    pub(crate) fn removed_by(&self, removal: &RemoveRequest) -> bool {
        if let Some(target) = removal.target.as_ref().filter(|_| removal.whole) {
            self.removes(&removal.family, &[], Some(&target.dir))
        } else {
            self.removes(&removal.family, &removal.files, None)
        }
    }

    /// A replacement appears as a removal for the faces it will remove.
    pub(crate) fn kind_for(&self, faces: &[FaceInfo]) -> Kind {
        if self.removes_any(faces) { Kind::Remove } else { self.kind }
    }

    /// Whether the job still accepts cancellation.
    pub fn can_cancel(&self) -> bool {
        self.cancel.as_ref().is_some_and(Cancel::can_cancel)
    }

    /// Whether the user canceled the job.
    pub(crate) fn canceled(&self) -> bool {
        self.cancel.as_ref().is_some_and(Cancel::is_cancelled)
    }

    /// How far along, when the size is known.
    pub fn fraction(&self) -> Option<f32> {
        (self.progress.total > 0).then(|| (self.progress.done as f32 / self.progress.total as f32).clamp(0.0, 1.0))
    }
}

/// The outcome of updating a family's system font copies or its sharing choice.
pub(crate) enum SystemFontChange {
    /// The copy result and the leftover paths that were missing before copying.
    Copied(Result<MadeAvailable, StoreError>, Vec<PathBuf>),
    /// On success, the copies left in place because they had changed.
    Withdrawn(Result<Vec<PathBuf>, StoreError>),
    ChoiceSaved,
    ChoiceFailed(StoreError),
}

pub(crate) fn copy_is_missing(path: &Path) -> bool {
    path.symlink_metadata().is_err_and(|error| error.kind() == std::io::ErrorKind::NotFound)
}

fn copy_to_system(installer: &dyn Installer, family: &str, files: &[PathBuf], leftovers: &[PathBuf]) -> SystemFontChange {
    let missing = leftovers.iter().filter(|path| copy_is_missing(path)).cloned().collect();
    SystemFontChange::Copied(caught(|| installer.make_available(family, files)), missing)
}

/// One step of a job: a panic in it is its failure, so the outcome of the steps before it is still reported.
fn caught<T>(step: impl FnOnce() -> Result<T, StoreError>) -> Result<T, StoreError> {
    catch_unwind(AssertUnwindSafe(step)).unwrap_or_else(|_| Err(StoreError::new(STOPPED)))
}

/// How a job ended well.
#[non_exhaustive]
pub(crate) enum Finished {
    /// The family or file is installed, with the result of any change to its copies.
    Installed {
        /// The source recorded by the store, empty for a store without source information.
        source: String,
        change: Option<SystemFontChange>,
    },
    /// The files are removed.
    Removed,
    /// The preview faces were downloaded.
    Previewed(Vec<Downloaded>),
    /// What a family's switch did.
    Switched(SystemFontChange),
    /// The result of copying each family at startup.
    SharedAtStart { changes: Vec<(StoreKey, SystemFontChange)>, interrupted: bool },
    /// The user canceled the download before it ended: nothing is installed or previewed.
    Canceled,
}

enum Msg {
    Progress(u64, Progress),
    Done(u64, JobResult<Finished>, Vec<RemoveRequest>),
}

pub(crate) struct Completed {
    pub job: Running,
    pub result: JobResult<Finished>,
    pub removed: Vec<RemoveRequest>,
}

/// What to start.
#[non_exhaustive]
pub enum Request {
    /// A family of the index, by position, and whether to copy it into the OS user font folder (and record that as its
    /// choice); `None` keeps its recorded choice, else takes the default. Injected input keeps new
    /// families in Craft apps only and preserves existing choices.
    Install(Arc<Index>, usize, Option<bool>, bool),
    /// One file of a family of the index, by its path in the index, and whether injected input triggered the install.
    InstallFile(Arc<Index>, usize, String, bool),
    /// Installed files to remove, and whether injected input requested it.
    Remove(RemoveRequest, bool),
    /// A family of the index, by position.
    Preview(Arc<Index>, usize, bool),
    /// Records a store family's choice, by name and store files, then copies it into the OS user font folder (`true`)
    /// or withdraws it, with the last flag marking injected input.
    AvailableToAll(StoreKey, Vec<PathBuf>, bool, bool),
    /// Copies the store families whose choice is the OS user font folder and that aren't all there yet: those
    /// installed before installs copied, or whose copy failed.
    ShareAtStart,
    /// Removes other sources' families of the same name, then runs the install (a [`Request::Install`] or
    /// [`Request::InstallFile`]), as one job: a failure of either ends it with that error.
    Replace(Vec<RemoveRequest>, Box<Request>),
}

/// The panel's install, removal and preview jobs.
pub struct Jobs {
    /// Jobs run one at a time in request order: an install and a removal of one family, and the
    /// catalog rescans after them, never overlap.
    queue: Arc<Mutex<Queue>>,
    injected_installs: Arc<AtomicBool>,
    tx: Sender<Msg>,
    rx: Receiver<Msg>,
    next: u64,
    running: BTreeMap<u64, Running>,
    /// Asks the UI for a pass when a job reports or ends.
    wake: Option<Wake>,
}

impl Jobs {
    /// An empty queue.
    pub fn new() -> Jobs {
        let (tx, rx) = channel();
        Jobs { queue: Arc::default(), injected_installs: Arc::new(AtomicBool::new(true)), tx, rx, next: 0, running: BTreeMap::new(), wake: None }
    }

    pub(crate) fn allow_injected_installs(&self, allow: bool) {
        self.injected_installs.store(allow, Ordering::Relaxed);
    }

    pub(crate) fn refuses(&self, injected: bool, personal: bool) -> bool {
        refuses(&self.injected_installs, injected, personal)
    }

    /// Checks the input policy when the worker takes the task.
    pub(crate) fn guarded(&self, injected: bool, personal: bool, task: impl FnOnce(bool) + Send + 'static) -> Task {
        let policy = Arc::clone(&self.injected_installs);
        Box::new(move || task(refuses(&policy, injected, personal)))
    }

    /// Whether a user-started job awaits its result.
    pub(crate) fn is_busy(&self) -> bool {
        self.running.values().any(|job| job.busy)
    }

    pub(crate) fn get(&self, id: u64) -> Option<&Running> {
        self.running.get(&id)
    }

    /// Sets what the job threads call when a report or a result is ready, so the UI runs a pass: `make` runs once, on
    /// the first call. Jobs started before it ran have no wake.
    pub fn wake_with(&mut self, make: impl FnOnce() -> Wake) {
        if self.wake.is_none() {
            self.wake = Some(make());
        }
    }

    /// The wake the job threads call; does nothing before [`Jobs::wake_with`] ran.
    pub fn waker(&self) -> Wake {
        self.wake.clone().unwrap_or_else(Wake::none)
    }

    /// The jobs for a card or sheet, in request order. Removals follow the affected files across views.
    pub(crate) fn related<'a, 'b, F>(&'a self, faces: &'b [FaceInfo], matches: F) -> impl Iterator<Item = &'a Running> + use<'a, 'b, F>
    where
        F: Fn(&Running) -> bool + 'b,
    {
        self.running.values().filter(move |job| match job.kind {
            Kind::Remove => job.removes_any(faces),
            Kind::SystemFonts => faces.iter().any(|face| face.path.as_ref().is_some_and(|path| job.switches.contains(path))),
            Kind::Install => job.removes_any(faces) || matches(job),
            Kind::Preview => matches(job),
        })
    }

    /// Whether a job, queued or running, removes the file of `face`.
    pub(crate) fn removing(&self, face: &FaceInfo) -> bool {
        self.running.values().any(|job| job.removes_file(face))
    }

    /// The install, queued or running, of a family named `family` from a source other than `source`, if any.
    pub fn installing_elsewhere(&self, source: &str, family: &str) -> Option<&Running> {
        self.running.values().find(|r| r.kind == Kind::Install && !r.source.is_empty() && r.source != source && same_family_name(&r.family, family))
    }

    pub(crate) fn installing_any(&self, families: &[StoreKey]) -> Option<&Running> {
        self.running.values().find(|job| job.kind == Kind::Install && families.iter().any(|key| job.matches(&key.source, &key.family)))
    }

    /// Whether a queued or running job removes any part of this family.
    pub(crate) fn pending_removal(&self, removal: &RemoveRequest) -> bool {
        self.running.values().any(|job| job.removed_by(removal))
    }

    /// Cancels the download with this ID if it can still be canceled. A queued job is dropped at once. A running
    /// download stops when its installer sees the flag.
    pub fn cancel(&mut self, id: u64) {
        let Some(cancel) = self.running.get(&id).and_then(|job| job.cancel.as_ref()) else { return };
        let mut queue = self.queue.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(at) = queue.tasks.iter().position(|(queued, _)| *queued == id) {
            queue.tasks.remove(at);
            drop(queue);
            let _ = self.tx.send(Msg::Done(id, Some(Ok(Finished::Canceled)), Vec::new()));
            self.waker().wake();
        } else {
            cancel.cancel();
        }
    }

    /// Runs `request` through `installer`, then rescans `catalog` after an install or removal. An install also records
    /// the family's choice and copies it into the OS user font folder when that is the choice and the user started
    /// the install. Returns the queued job's ID.
    pub(crate) fn start(
        &mut self,
        host: Option<&Arc<Host>>,
        installer: Arc<dyn Installer>,
        catalog: Arc<Catalog>,
        mut request: Request,
        leftovers: &HashMap<String, Vec<PathBuf>>,
        hidden_download: Option<Failure>,
    ) -> Option<u64> {
        let install = match &request {
            Request::Replace(_, install) => install.as_ref(),
            other => other,
        };
        let share = if let Request::Install(_, _, share, _) = install { *share } else { None };
        let injected = match install {
            Request::Install(.., injected)
            | Request::InstallFile(.., injected)
            | Request::Preview(.., injected)
            | Request::Remove(_, injected)
            | Request::AvailableToAll(.., injected) => *injected,
            Request::ShareAtStart | Request::Replace(..) => false,
        };
        let personal = share.is_some() || matches!(install, Request::AvailableToAll(..));
        let (source, family, kind, file, total) = match install {
            Request::Install(index, i, ..) | Request::Preview(index, i, _) => {
                let f = index.families().get(*i)?;
                let kind = if matches!(install, Request::Install(..)) { Kind::Install } else { Kind::Preview };
                (f.source.clone(), f.family.clone(), kind, None, f.size())
            }
            Request::InstallFile(index, i, path, _) => {
                let f = index.families().get(*i)?;
                let size = f.files.iter().find(|x| &x.path == path).map_or(0, |x| x.size);
                (f.source.clone(), f.family.clone(), Kind::Install, Some(path.clone()), size)
            }
            Request::Remove(r, _) => {
                let file = if r.whole { None } else { r.files.first().map(|p| p.display().to_string()) };
                (String::new(), r.family.clone(), Kind::Remove, file, 0)
            }
            Request::AvailableToAll(key, ..) => (key.source.clone(), key.family.clone(), Kind::SystemFonts, None, 0),
            Request::ShareAtStart | Request::Replace(..) => (String::new(), String::new(), Kind::SystemFonts, None, 0),
        };
        let id = self.next;
        self.next += 1;
        // Canceling a replacement could leave the family it removed first missing, so it runs to its end.
        let active = download_installer(installer.as_ref(), injected);
        let cancelable = matches!(kind, Kind::Install | Kind::Preview) && !matches!(request, Request::Replace(..)) && active.can_cancel();
        let wake = self.waker();
        let cancel = cancelable.then(|| {
            let on_commit = wake.clone();
            Cancel::with_commit_notification(move || on_commit.wake())
        });
        let flag = cancel.clone().unwrap_or_default();
        let switches = match &request {
            Request::AvailableToAll(_, files, ..) => files.clone(),
            _ => Vec::new(),
        };
        let removals: &mut [RemoveRequest] = match &mut request {
            Request::Remove(r, _) => std::slice::from_mut(r),
            Request::Replace(removals, _) => removals,
            _ => &mut [],
        };
        let mut removes = Vec::new();
        let mut removes_families = Vec::new();
        let mut removes_by_name = Vec::new();
        for removal in removals {
            if removal.whole {
                if removal.target.is_none() {
                    removal.target = active.removal_target(removal);
                }
                if let Some(target) = &removal.target {
                    removes_families.push(target.clone());
                    continue;
                }
                removes_by_name.push(removal.family.clone());
            }
            removes.extend(removal.files.iter().cloned());
        }
        let leftovers = if matches!(kind, Kind::Install | Kind::SystemFonts) { leftovers.clone() } else { HashMap::new() };
        self.running.insert(
            id,
            Running {
                id,
                source,
                family,
                kind,
                file,
                share,
                removes,
                removes_families,
                removes_by_name,
                switches,
                busy: !matches!(request, Request::ShareAtStart),
                progress: Progress { done: 0, total },
                hidden_download,
                cancel,
            },
        );
        let tx = self.tx.clone();
        let injected_installs = Arc::clone(&self.injected_installs);
        let task = self.guarded(injected, personal, move |refused| {
            let user_installer = installer.as_ref();
            let automation = if injected && !refused { user_installer.for_automation() } else { None };
            if refused || (injected && kind == Kind::Install && install_requires_user(user_installer, automation)) {
                let _ = tx.send(Msg::Done(id, None, Vec::new()));
                wake.wake();
                return;
            }
            let save_automation_choice = automation.is_some_and(|installer| !installer.records_automation_sharing_choice());
            let installer = automation.unwrap_or(user_installer);
            let leftovers_for = |source: &str, name: &str| leftovers.get(&family_key(source, name)).map_or(&[][..], Vec::as_slice);
            let mut progress = |p: Progress| {
                let _ = tx.send(Msg::Progress(id, p));
                wake.wake();
            };
            let family = |index: &Index, i: usize| index.families().get(i).cloned().ok_or_else(|| StoreError("no such family".into()));
            let installed = Cell::new(false);
            // When the panel saves an automation choice, only new families get one.
            let already_installed = |family: &Family| {
                if !save_automation_choice {
                    return false;
                }
                let recorded = installer.installed_families();
                recorded.iter().any(|f| f.source == family.source && same_family_name(&f.family, &family.family))
                    || installer.store_families().iter().any(|(name, files)| {
                        same_family_name(name, &family.family) && !recorded.iter().any(|f| files.iter().any(|path| path.starts_with(&f.dir)))
                    })
            };
            let finish_install = |done: Result<Option<()>, StoreError>, family: &Family, share: Option<bool>, existing: bool| {
                if done?.is_none() {
                    return Ok(Finished::Canceled);
                }
                // An installer can return successfully without reporting its commit.
                flag.begin_commit();
                installed.set(true);
                let no_choice = if injected { !save_automation_choice || existing } else { !installer.available_to_all_supported() };
                if no_choice {
                    return Ok(Finished::Installed { source: family.source.clone(), change: None });
                }
                let entries = installer.installed_families();
                let tracks_sources = !entries.is_empty() || installer.tracks_installed_sources();
                let mut matching =
                    entries.iter().filter(|entry| entry.source == family.source && same_family_name(&entry.family, &family.family)).peekable();
                let target = matching.peek().copied();
                let files: Vec<_> = matching.map(|entry| entry.dir.clone()).collect();
                if files.is_empty() && tracks_sources {
                    let error = || StoreError::new(format!("{} is no longer installed", family.family));
                    if injected {
                        return Err(error());
                    }
                    let change = share.map(|_| SystemFontChange::ChoiceFailed(error()));
                    return Ok(Finished::Installed { source: family.source.clone(), change });
                }
                let name = &family.family;
                let source = if files.is_empty() { String::new() } else { family.source.clone() };
                let available = !injected && share.unwrap_or_else(|| installer.shares(name, &files));
                let change = if let Err(error) = caught(|| installer.set_available_to_all_choice(name, &files, available)) {
                    if injected {
                        let files = if files.is_empty() {
                            installer
                                .store_families()
                                .into_iter()
                                .find(|(family, _)| same_family_name(family, name))
                                .map_or_else(Vec::new, |(_, files)| files)
                        } else {
                            files
                        };
                        let mut removal = RemoveRequest::new(name.as_str(), files, true);
                        let rollback = if removal.files.is_empty() {
                            Err(StoreError::new(format!("{name} could not be located in the font store")))
                        } else {
                            removal.target = target.cloned().or_else(|| installer.removal_target(&removal));
                            installer.remove(&removal)
                        };
                        return Err(match rollback {
                            Ok(()) => error,
                            Err(removal_error) => StoreError::new(format!("{error}. Couldn't remove {name} after installing it: {removal_error}")),
                        });
                    }
                    Some(SystemFontChange::ChoiceFailed(error))
                } else if share == Some(false) {
                    Some(SystemFontChange::Withdrawn(caught(|| installer.withdraw(name, &files))))
                } else if available {
                    Some(copy_to_system(installer, name, &files, leftovers_for(&source, name)))
                } else {
                    Some(SystemFontChange::ChoiceSaved)
                };
                Ok(Finished::Installed { source, change })
            };
            let preflight = if injected { injected_removal_affects_os_fonts(user_installer, installer, &request) } else { Ok(false) };
            let preflight = match preflight {
                Ok(true) => {
                    let _ = tx.send(Msg::Done(id, None, Vec::new()));
                    wake.wake();
                    return;
                }
                Ok(false) => Ok(()),
                Err(error) => Err(error),
            };
            let (removals, request) = match request {
                Request::Replace(removals, install) => (removals, *install),
                request => (Vec::new(), request),
            };
            let mut attempted_removal = false;
            let mut removed = Vec::new();
            let mut remove = |mut request: RemoveRequest| {
                if request.target.is_none() {
                    request.target = installer.removal_target(&request);
                }
                attempted_removal = true;
                installer.remove(&request)?;
                removed.push(request);
                Ok(())
            };
            let work = || -> Result<Finished, StoreError> {
                preflight?;
                removals.into_iter().try_for_each(&mut remove)?;
                match request {
                    Request::Install(index, i, share, _) => {
                        let f = family(&index, i)?;
                        let existing = already_installed(&f);
                        let done = installer.install_cancelable(&index, &f, &flag, &mut progress);
                        finish_install(done, &f, share, existing)
                    }
                    Request::InstallFile(index, i, path, _) => {
                        let f = family(&index, i)?;
                        let existing = already_installed(&f);
                        let done = installer.install_file_cancelable(&index, &f, &path, &flag, &mut progress);
                        finish_install(done, &f, None, existing)
                    }
                    Request::Remove(r, _) => remove(r).map(|()| Finished::Removed),
                    Request::Preview(index, i, _) => {
                        let files = installer.download_cancelable(&index, &family(&index, i)?, &flag, &mut progress)?;
                        Ok(files.filter(|_| flag.begin_commit()).map_or(Finished::Canceled, Finished::Previewed))
                    }
                    Request::AvailableToAll(key, files, on, _) => {
                        let change = if let Err(error) = caught(|| installer.set_available_to_all_choice(&key.family, &files, on)) {
                            SystemFontChange::ChoiceFailed(error)
                        } else if on {
                            copy_to_system(installer, &key.family, &files, leftovers_for(&key.source, &key.family))
                        } else {
                            SystemFontChange::Withdrawn(caught(|| installer.withdraw(&key.family, &files)))
                        };
                        Ok(Finished::Switched(change))
                    }
                    Request::ShareAtStart => Ok(share_at_start(installer, &injected_installs)),
                    Request::Replace(..) => Err(StoreError::new("a replacement holds an install")),
                }
            };
            // An installer that panics may have changed the store by then, so the rescan and the removals are kept.
            let ran = catch_unwind(AssertUnwindSafe(work));
            let panicked = ran.is_err();
            let result = ran.unwrap_or_else(|_| Err(StoreError::new(STOPPED)));
            if (panicked || attempted_removal || installed.get()) && catch_unwind(AssertUnwindSafe(|| catalog.rescan())).is_err() {
                log::warn!("the font rescan after a job stopped unexpectedly");
            }
            let _ = tx.send(Msg::Done(id, Some(result), removed));
            wake.wake();
        });
        let start_runner = {
            let mut queue = self.queue.lock().unwrap_or_else(PoisonError::into_inner);
            queue.tasks.push_back((id, task));
            !std::mem::replace(&mut queue.draining, true)
        };
        if start_runner {
            let runner = Runner { queue: Some(Arc::clone(&self.queue)), tx: self.tx.clone(), wake: self.waker() };
            spawn(host, "font-jobs", Box::new(move || runner.run()));
        }
        Some(id)
    }

    /// Takes the progress reports, and returns the jobs that ended.
    pub(crate) fn poll(&mut self) -> Vec<Completed> {
        let mut done = Vec::new();
        while let Ok(msg) = self.rx.try_recv() {
            match msg {
                Msg::Progress(id, p) => {
                    if let Some(job) = self.running.get_mut(&id) {
                        job.progress = p;
                    }
                }
                Msg::Done(id, result, removed) => {
                    if let Some(job) = self.running.remove(&id) {
                        // An accepted cancel comes before the install's commit, so no failure after it matters.
                        let result = if job.canceled() && !matches!(result, Some(Ok(_))) { Some(Ok(Finished::Canceled)) } else { result };
                        done.push(Completed { job, result, removed });
                    }
                }
            }
        }
        done
    }
}

fn refuses(injected_installs: &AtomicBool, injected: bool, personal: bool) -> bool {
    injected && (personal || !injected_installs.load(Ordering::Relaxed))
}

fn injected_removal_affects_os_fonts(user_installer: &dyn Installer, installer: &dyn Installer, request: &Request) -> Result<bool, StoreError> {
    let removals = match request {
        Request::Replace(removals, _) => removals.as_slice(),
        Request::Remove(removal, _) => std::slice::from_ref(removal),
        _ => &[],
    };
    for removal in removals {
        if user_installer.removal_affects_os_fonts(removal)? || installer.removal_affects_os_fonts(removal)? {
            return Ok(true);
        }
    }
    Ok(false)
}

/// The work of [`Request::ShareAtStart`]: copy each family whose choice is to share it.
fn share_at_start(installer: &dyn Installer, injected_installs: &AtomicBool) -> Finished {
    let mut changes = Vec::new();
    if refuses(injected_installs, true, false) {
        return Finished::SharedAtStart { changes, interrupted: true };
    }
    let recorded = installer.installed_families();
    for (family, files) in installer.store_families() {
        let there = installer.is_available_to_all(&family, &files) && installer.not_yet_available(&family, &files).is_empty();
        if there || !installer.shares(&family, &files) {
            continue;
        }
        if refuses(injected_installs, true, false) {
            return Finished::SharedAtStart { changes, interrupted: true };
        }
        let result = caught(|| installer.make_available(&family, &files));
        let key = recorded
            .iter()
            .find(|entry| files.iter().any(|path| path.starts_with(&entry.dir)))
            .map_or_else(|| StoreKey { source: String::new(), family }, StoreKey::from);
        changes.push((key, SystemFontChange::Copied(result, Vec::new())));
    }
    Finished::SharedAtStart { changes, interrupted: false }
}

#[cfg(feature = "suite")]
pub(crate) mod runner_tests {
    use std::panic::resume_unwind;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::mpsc::{Receiver, channel};
    use std::sync::{Arc, Mutex, PoisonError};

    use craft_host::Wake;
    use craft_ui::testing::trial;

    use super::{Finished, JobResult, Jobs, Kind, Msg, NOT_STARTED, Queue, Runner, Running, STOPPED, Task};
    use crate::store::{Cancel, Progress};

    /// A runner of `tasks`, numbered from 0, with its queue, its messages and the count of its wakes.
    fn runner(tasks: Vec<Task>) -> (Runner, Arc<Mutex<Queue>>, Receiver<Msg>, Arc<AtomicUsize>) {
        let queue = Arc::new(Mutex::new(Queue { tasks: (0..).zip(tasks).collect(), draining: true }));
        let (tx, rx) = channel();
        let wakes = Arc::new(AtomicUsize::new(0));
        let counted = Arc::clone(&wakes);
        let wake = Wake::new(move || {
            counted.fetch_add(1, Ordering::SeqCst);
        });
        (Runner { queue: Some(Arc::clone(&queue)), tx, wake }, queue, rx, wakes)
    }

    /// The jobs that ended with an error, and the errors.
    fn failures(rx: &Receiver<Msg>) -> Vec<(u64, String)> {
        rx.try_iter()
            .filter_map(|msg| match msg {
                Msg::Done(id, Some(Err(error)), _) => Some((id, error.0)),
                _ => None,
            })
            .collect()
    }

    fn idle(queue: &Mutex<Queue>) -> bool {
        let queue = queue.lock().unwrap_or_else(PoisonError::into_inner);
        !queue.draining && queue.tasks.is_empty()
    }

    #[trial]
    fn a_runner_dropped_unrun_ends_the_waiting_jobs_and_wakes_the_panel() {
        let ran = Arc::new(AtomicUsize::new(0));
        let task = || -> Task {
            let ran = Arc::clone(&ran);
            Box::new(move || {
                ran.fetch_add(1, Ordering::SeqCst);
            })
        };
        let (runner, queue, rx, wakes) = runner(vec![task(), task()]);
        drop(runner);
        assert_eq!(failures(&rx), [(0, NOT_STARTED.to_owned()), (1, NOT_STARTED.to_owned())]);
        assert!(idle(&queue), "the next request starts a runner");
        assert_eq!(wakes.load(Ordering::SeqCst), 1);
        assert_eq!(ran.load(Ordering::SeqCst), 0);
    }

    /// The result the panel gets for a job whose runner was dropped and whose Cancel, if any, came just after.
    fn dropped_job(canceled: bool) -> JobResult<Finished> {
        let mut jobs = Jobs::new();
        let cancel = Cancel::new();
        let job = Running {
            id: 0,
            source: String::new(),
            family: "Hack".to_owned(),
            kind: Kind::Install,
            file: None,
            share: None,
            removes: Vec::new(),
            removes_families: Vec::new(),
            removes_by_name: Vec::new(),
            switches: Vec::new(),
            busy: true,
            progress: Progress { done: 0, total: 0 },
            hidden_download: None,
            cancel: Some(cancel.clone()),
        };
        jobs.running.insert(0, job);
        jobs.queue.lock().unwrap_or_else(PoisonError::into_inner).tasks.push_back((0, Box::new(|| {})));
        drop(Runner { queue: Some(Arc::clone(&jobs.queue)), tx: jobs.tx.clone(), wake: Wake::none() });
        if canceled {
            jobs.cancel(0);
            assert!(cancel.is_cancelled());
        }
        let mut done = jobs.poll();
        assert_eq!(done.len(), 1);
        done.remove(0).result
    }

    #[trial]
    fn a_cancel_after_the_runner_was_dropped_ends_the_job_as_canceled() {
        assert!(matches!(dropped_job(true), Some(Ok(Finished::Canceled))));
        assert!(matches!(dropped_job(false), Some(Err(error)) if error.0 == NOT_STARTED));
    }

    #[trial]
    fn a_task_that_panics_ends_its_job_and_the_next_task_runs() {
        let ran = Arc::new(AtomicUsize::new(0));
        let counted = Arc::clone(&ran);
        let next: Task = Box::new(move || {
            counted.fetch_add(1, Ordering::SeqCst);
        });
        let (runner, queue, rx, wakes) = runner(vec![Box::new(|| resume_unwind(Box::new("the task panics"))), next]);
        runner.run();
        assert_eq!(failures(&rx), [(0, STOPPED.to_owned())]);
        assert_eq!(ran.load(Ordering::SeqCst), 1);
        assert!(idle(&queue), "the next request starts a runner");
        assert_eq!(wakes.load(Ordering::SeqCst), 1);
    }
}
