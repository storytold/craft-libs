//! Installs, removals, preview downloads and copies to the OS user font folder, run through the Host's jobs, one at a
//! time.

use std::cell::Cell;
use std::collections::{BTreeMap, VecDeque};
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, PoisonError};

use craft_font_catalog::FaceInfo;
use craft_host::{Host, Wake};

use crate::Catalog;
use crate::index::Index;
use crate::store::{Cancel, Conflict, Downloaded, Installer, MadeAvailable, Progress, RemoveRequest, StoreError};

type Task = Box<dyn FnOnce() + Send>;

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
    /// The installed files the job removes: a removal's, or those a replacement removes first.
    removes: Vec<PathBuf>,
    /// The latest report of the installer.
    pub progress: Progress,
    /// Stops the download; none for a job that can't be canceled.
    cancel: Option<Cancel>,
}

impl Running {
    /// Whether the user can cancel the job: a download of an installer that stops one, not canceled yet.
    pub fn can_cancel(&self) -> bool {
        self.cancel.as_ref().is_some_and(|cancel| !cancel.is_cancelled())
    }

    /// How far along, when the size is known.
    pub fn fraction(&self) -> Option<f32> {
        (self.progress.total > 0).then(|| (self.progress.done as f32 / self.progress.total as f32).clamp(0.0, 1.0))
    }
}

/// How a job ended well.
#[non_exhaustive]
pub enum Finished {
    /// The family or file is installed, with what copying the family into the OS user font folder did, when it was
    /// copied.
    Installed(Option<Result<MadeAvailable, StoreError>>),
    /// The files are removed.
    Removed,
    /// The preview faces were downloaded.
    Previewed(Vec<Downloaded>),
    /// What a family's switch did: copied it, with the outcome, or withdrew it (`None`).
    Switched(Option<MadeAvailable>),
    /// The families a conflict kept out of the OS user font folder at start.
    SharedAtStart(Vec<(String, Vec<Conflict>)>),
    /// The user canceled the download before it ended: nothing is installed or previewed.
    Canceled,
}

enum Msg {
    Progress(u64, Progress),
    InstallReturned(u64),
    Done(u64, Result<Finished, StoreError>),
}

/// What to start.
#[non_exhaustive]
pub enum Request {
    /// A family of the index, by position, and whether to copy it into the OS user font folder (and record that as its
    /// choice); `None` keeps its recorded choice, else takes the default.
    Install(Arc<Index>, usize, Option<bool>),
    /// One file of a family of the index, by its path in the index.
    InstallFile(Arc<Index>, usize, String),
    /// Installed files to remove.
    Remove(RemoveRequest),
    /// A family of the index, by position.
    Preview(Arc<Index>, usize),
    /// Records a store family's choice, by name and store files, then copies it into the OS user font folder (`true`)
    /// or withdraws it.
    AvailableToAll(String, Vec<PathBuf>, bool),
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
        Jobs { queue: Arc::default(), tx, rx, next: 0, running: BTreeMap::new(), wake: None }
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

    /// The first queued or running job for `family` of `source` (any source when empty).
    pub fn of(&self, source: &str, family: &str) -> Option<&Running> {
        self.all(source, family).next()
    }

    /// The jobs, queued or running, for `family` of `source` (any source when empty), in request order.
    pub fn all<'a, 'b>(&'a self, source: &'b str, family: &'b str) -> impl Iterator<Item = &'a Running> + use<'a, 'b> {
        self.running
            .values()
            .filter(move |r| r.family.eq_ignore_ascii_case(family) && (source.is_empty() || r.source.is_empty() || r.source == source))
    }

    /// Whether a job, queued or running, removes the file of `face`.
    pub(crate) fn removing(&self, face: &FaceInfo) -> bool {
        face.path.as_ref().is_some_and(|path| self.running.values().any(|job| job.removes.contains(path)))
    }

    /// The install, queued or running, of a family named `family` from a source other than `source`, if any.
    pub fn installing_elsewhere(&self, source: &str, family: &str) -> Option<&Running> {
        self.running.values().find(|r| r.kind == Kind::Install && !r.source.is_empty() && r.source != source && r.family.eq_ignore_ascii_case(family))
    }

    /// Cancels the download with this ID if it can still be canceled. A queued job is dropped at once. A running
    /// download stops when its installer sees the flag.
    pub fn cancel(&mut self, id: u64) {
        let Some(cancel) = self.running.get(&id).and_then(|job| job.cancel.as_ref()) else { return };
        let mut queue = self.queue.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(at) = queue.tasks.iter().position(|(queued, _)| *queued == id) {
            queue.tasks.remove(at);
            self.running.remove(&id);
        } else {
            cancel.cancel();
        }
    }

    /// Runs `request` through `installer`, then rescans `catalog` after an install or removal. An install also records
    /// the family's choice and copies it into the OS user font folder when that is the choice.
    pub fn start(&mut self, host: Option<&Arc<Host>>, installer: Arc<dyn Installer>, catalog: Arc<Catalog>, request: Request) {
        let id = self.next;
        self.next += 1;
        let install = match &request {
            Request::Replace(_, install) => install.as_ref(),
            other => other,
        };
        let share = if let Request::Install(_, _, share) = install { *share } else { None };
        let (source, family, kind, file, total) = match install {
            Request::Install(index, i, _) | Request::Preview(index, i) => {
                let Some(f) = index.families().get(*i) else { return };
                let kind = if matches!(install, Request::Install(..)) { Kind::Install } else { Kind::Preview };
                (f.source.clone(), f.family.clone(), kind, None, f.size())
            }
            Request::InstallFile(index, i, path) => {
                let Some(f) = index.families().get(*i) else { return };
                let size = f.files.iter().find(|x| &x.path == path).map_or(0, |x| x.size);
                (f.source.clone(), f.family.clone(), Kind::Install, Some(path.clone()), size)
            }
            Request::Remove(r) => {
                let file = if r.whole { None } else { r.files.first().map(|p| p.display().to_string()) };
                (String::new(), r.family.clone(), Kind::Remove, file, 0)
            }
            Request::AvailableToAll(family, ..) => (String::new(), family.clone(), Kind::SystemFonts, None, 0),
            Request::ShareAtStart | Request::Replace(..) => (String::new(), String::new(), Kind::SystemFonts, None, 0),
        };
        // Canceling a replacement could leave the family it removed first missing, so it runs to its end.
        let downloads = matches!(kind, Kind::Install | Kind::Preview) && !matches!(request, Request::Replace(..));
        let flag = Cancel::new();
        let cancel = (downloads && installer.can_cancel()).then(|| flag.clone());
        let removes = match &request {
            Request::Remove(r) => r.files.clone(),
            Request::Replace(removals, _) => removals.iter().flat_map(|r| r.files.iter().cloned()).collect(),
            _ => Vec::new(),
        };
        self.running.insert(id, Running { id, source, family, kind, file, share, removes, progress: Progress { done: 0, total }, cancel });
        let tx = self.tx.clone();
        let wake = self.waker();
        let task: Task = Box::new(move || {
            let mut progress = |p: Progress| {
                let _ = tx.send(Msg::Progress(id, p));
                wake.wake();
            };
            let family = |index: &Index, i: usize| index.families().get(i).cloned().ok_or_else(|| StoreError("no such family".into()));
            let installed = Cell::new(false);
            let finish_install = |done: Result<Option<()>, StoreError>, name: &str, share: Option<bool>| {
                let _ = tx.send(Msg::InstallReturned(id));
                wake.wake();
                if done?.is_none() {
                    return Ok(Finished::Canceled);
                }
                installed.set(true);
                if !installer.available_to_all_supported() {
                    return Ok(Finished::Installed(None));
                }
                let share = share.unwrap_or_else(|| installer.shares(name, &[]));
                installer.set_available_to_all_choice(name, &[], share)?;
                Ok(Finished::Installed(share.then(|| installer.make_available(name, &[]))))
            };
            let (removals, request) = match request {
                Request::Replace(removals, install) => (removals, *install),
                request => (Vec::new(), request),
            };
            let removed = removals.iter().try_for_each(|r| installer.remove(r));
            let result = removed.and_then(|()| match request {
                Request::Install(index, i, share) => {
                    let f = family(&index, i)?;
                    let done = installer.install_cancelable(&index, &f, &flag, &mut progress);
                    finish_install(done, &f.family, share)
                }
                Request::InstallFile(index, i, path) => {
                    let f = family(&index, i)?;
                    let done = installer.install_file_cancelable(&index, &f, &path, &flag, &mut progress);
                    finish_install(done, &f.family, None)
                }
                Request::Remove(r) => installer.remove(&r).map(|()| Finished::Removed),
                Request::Preview(index, i) => {
                    let files = installer.download_cancelable(&index, &family(&index, i)?, &flag, &mut progress)?;
                    Ok(files.map_or(Finished::Canceled, Finished::Previewed))
                }
                Request::AvailableToAll(name, files, on) => installer.set_available_to_all_choice(&name, &files, on).and_then(|()| {
                    if on { installer.make_available(&name, &files).map(Some) } else { installer.withdraw(&name, &files).map(|_| None) }
                        .map(Finished::Switched)
                }),
                Request::ShareAtStart => share_at_start(installer.as_ref()).map(Finished::SharedAtStart),
                Request::Replace(..) => Err(StoreError::new("a replacement holds an install")),
            });
            if !removals.is_empty() || installed.get() || matches!(result, Ok(Finished::Removed)) {
                catalog.rescan();
            }
            let _ = tx.send(Msg::Done(id, result));
            wake.wake();
        });
        let start_runner = {
            let mut queue = self.queue.lock().unwrap_or_else(PoisonError::into_inner);
            queue.tasks.push_back((id, task));
            !std::mem::replace(&mut queue.draining, true)
        };
        if start_runner {
            let queue = Arc::clone(&self.queue);
            spawn(
                host,
                "font-jobs",
                Box::new(move || {
                    loop {
                        let next = {
                            let mut queue = queue.lock().unwrap_or_else(PoisonError::into_inner);
                            let next = queue.tasks.pop_front();
                            queue.draining = next.is_some();
                            next
                        };
                        match next {
                            Some((_, task)) => task(),
                            None => break,
                        }
                    }
                }),
            );
        }
    }

    /// Takes the progress reports, and returns the jobs that ended.
    pub fn poll(&mut self) -> Vec<(Running, Result<Finished, StoreError>)> {
        let mut done = Vec::new();
        while let Ok(msg) = self.rx.try_recv() {
            match msg {
                Msg::Progress(id, p) => {
                    if let Some(job) = self.running.get_mut(&id) {
                        job.progress = p;
                    }
                }
                Msg::InstallReturned(id) => {
                    if let Some(job) = self.running.get_mut(&id) {
                        job.cancel = None;
                    }
                }
                Msg::Done(id, result) => {
                    if let Some(job) = self.running.remove(&id) {
                        done.push((job, result));
                    }
                }
            }
        }
        done
    }
}

/// The work of [`Request::ShareAtStart`]: returns the families a conflict refused.
fn share_at_start(installer: &dyn Installer) -> Result<Vec<(String, Vec<Conflict>)>, StoreError> {
    let mut refused = Vec::new();
    for (family, files) in installer.store_families() {
        let there = installer.is_available_to_all(&family, &files) && installer.not_yet_available(&family, &files).is_empty();
        if there || !installer.shares(&family, &files) {
            continue;
        }
        if let MadeAvailable::Refused(conflicts) = installer.make_available(&family, &files)? {
            refused.push((family, conflicts));
        }
    }
    Ok(refused)
}
