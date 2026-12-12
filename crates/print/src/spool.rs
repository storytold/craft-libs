//! The print job layer: discovery of printers and submission of jobs as host jobs, per platform.

#[cfg(any(windows, test))]
pub mod isolated;

use std::sync::mpsc::Receiver;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};

use crate::Job;
use crate::submission::{Failure, Outcome, Receipt};

/// The print job layer, run as host jobs. Desktop backends call the existing
/// [`submit_cancellable`](crate::submit_cancellable) and [`printer_queues`](crate::printer_queues).
/// On wasm the backend prints through the browser, lists no printers and
/// [`chooses_printer`](Spool::chooses_printer) is false.
#[derive(Clone)]
pub struct Spool {
    inner: Arc<Inner>,
}

struct Inner {
    jobs: Arc<dyn craft_host::Jobs>,
    backend: Arc<dyn SpoolBackend>,
    /// Every submitted job until it is done or shut down, oldest first: `Jobs::spawn` gives no
    /// handle, so shutdown reaches a job only through its entry.
    entries: Mutex<Vec<Entry>>,
}

/// Whether a job's work has ended. A job being sent is told apart from a waiting one only by
/// its cancel's answer, at the moment it is asked; it is never stored.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Phase {
    Waiting,
    Done,
}

type Done = Arc<(Mutex<Phase>, Condvar)>;

#[derive(Clone)]
struct Entry {
    cancel: Arc<dyn Fn() -> bool + Send + Sync>,
    stop_sending: Option<Arc<dyn Fn() + Send + Sync>>,
    waits_after_cancel: bool,
    done: Done,
}

impl Entry {
    /// A user's cancel: the job is never sent (`true`), or, being sent already, it sends no
    /// further part of it after the one under way (`false`). Shutdown cancels with `cancel` alone.
    fn cancel_by_user(&self) -> bool {
        let cancelled = (self.cancel)();
        if !cancelled && let Some(stop) = &self.stop_sending {
            stop();
        }
        cancelled
    }

    fn finished(&self) -> bool {
        *lock(&self.done.0) == Phase::Done
    }

    fn wait(&self) {
        let (phase, signal) = &*self.done;
        let mut phase = lock(phase);
        while *phase == Phase::Waiting {
            phase = signal.wait(phase).unwrap_or_else(PoisonError::into_inner);
        }
    }
}

/// Receives the number of source sheets processed and the total. Called on the submission worker;
/// return promptly. Processing the last sheet can still be followed by a submission failure.
pub type SheetObserver = Box<dyn FnMut(usize, usize) + Send>;

/// One submission, with its own cancellation request and final queue result.
pub struct TrackedJob {
    /// The one terminal result. Dropping this receiver does not cancel the job.
    pub outcome: Receiver<Outcome>,
    entry: Entry,
}

impl TrackedJob {
    /// Request cancellation of this job only. A refusal to cancel leaves its result available.
    /// A job already being sent completes the part under way and sends no further one: collated
    /// copies a Windows driver takes one job each stop before the next copy.
    pub fn cancel(&self) -> bool {
        !self.entry.finished() && self.entry.cancel_by_user()
    }
}

/// Marks its job done when dropped: after the job ran, or when the host dropped it unrun (a
/// thread that could not start), so shutdown never waits on a job that will not run.
struct Finish(Done);

impl Drop for Finish {
    fn drop(&mut self) {
        *lock(&self.0.0) = Phase::Done;
        self.0.1.notify_all();
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Spool {
    /// A spool for this platform that runs its work on `jobs`.
    pub fn new(jobs: Arc<dyn craft_host::Jobs>) -> Self {
        Self::with_backend(jobs, Arc::new(SystemBackend))
    }

    /// A spool over `backend`, for trials and tests that fake the platform.
    pub fn with_backend(jobs: Arc<dyn craft_host::Jobs>, backend: Arc<dyn SpoolBackend>) -> Self {
        Self { inner: Arc::new(Inner { jobs, backend, entries: Mutex::new(Vec::new()) }) }
    }

    /// Whether the user chooses a printer (false on wasm, where the browser's dialog does).
    pub fn chooses_printer(&self) -> bool {
        self.inner.backend.chooses_printer()
    }

    /// Lists the printers in a job; the list arrives on the receiver.
    pub fn discover(&self) -> Receiver<Vec<crate::Printer>> {
        self.listed(|printer| printer)
    }

    /// The printer discovery the print dialog takes, mapping each printer to `ui::Printer`.
    #[cfg(feature = "ui")]
    pub fn discoverer(&self) -> crate::ui::Discover {
        let spool = self.clone();
        Box::new(move || {
            spool.listed(|printer| crate::ui::Printer { name: printer.name, label: printer.description, default: printer.default, own_dialog: None })
        })
    }

    /// Asks the backend for its printers in a job and sends them through `map`; a platform that
    /// lists none sends an empty list.
    fn listed<T: Send + 'static>(&self, map: impl Fn(crate::Printer) -> T + Send + 'static) -> Receiver<Vec<T>> {
        let (sender, receiver) = std::sync::mpsc::channel();
        let backend = self.inner.backend.clone();
        self.inner.jobs.spawn(
            "print-discovery",
            Box::new(move || {
                let printers = backend.printers().unwrap_or_default();
                let _ = sender.send(printers.into_iter().map(map).collect());
            }),
        );
        receiver
    }

    /// Prints `pdf` with `job` in a job; the job's id or the failure arrives on the receiver.
    /// The job's copies are clamped to 1..=[`MOST_COPIES`](crate::MOST_COPIES), as [`Job::copies`] documents.
    pub fn submit(&self, pdf: Vec<u8>, job: Job) -> Receiver<Result<String, String>> {
        let job = Job { copies: job.copies.clamp(1, crate::MOST_COPIES), ..job };
        self.enqueue(self.inner.backend.prepare(pdf, job).map(|result| result.map_err(|error| error.to_string()))).0
    }

    /// Submit once, with a queue acknowledgement or a diagnostic that distinguishes an ambiguous
    /// outcome from a confirmed refusal. A disconnected receiver is not proof of non-submission.
    pub fn submit_with_receipt(&self, pdf: Vec<u8>, job: Job) -> Receiver<Outcome> {
        let job = Job { copies: job.copies.clamp(1, crate::MOST_COPIES), ..job };
        self.enqueue(self.inner.backend.prepare_with_receipt(pdf, job)).0
    }

    /// Submit once, watch source sheets being prepared, and cancel this specific job before sending.
    /// Backends that do not report per-sheet progress still deliver their terminal outcome.
    /// A panicking observer is detached, and the original submission still delivers its result.
    pub fn submit_tracked(&self, pdf: Vec<u8>, job: Job, progress: impl FnMut(usize, usize) + Send + 'static) -> TrackedJob {
        let job = Job { copies: job.copies.clamp(1, crate::MOST_COPIES), ..job };
        // A failed progress display must not drop a receipt for a job already at the printer.
        let mut observer = Some(progress);
        let report = Box::new(move |sent, total| {
            if let Some(callback) = &mut observer
                && std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| callback(sent, total))).is_err()
            {
                observer = None;
            }
        });
        let (outcome, entry) = self.enqueue(self.inner.backend.prepare_observed(pdf, job, Some(report)));
        TrackedJob { outcome, entry }
    }

    fn enqueue<T: LogFailure + Send + 'static>(&self, pending: Pending<T>) -> (Receiver<T>, Entry) {
        let (sender, receiver) = std::sync::mpsc::channel();
        let done: Done = Arc::new((Mutex::new(Phase::Waiting), Condvar::new()));
        let entry = Entry {
            cancel: Arc::from(pending.cancel),
            stop_sending: pending.stop_sending.map(Arc::from),
            waits_after_cancel: pending.waits_after_cancel,
            done: done.clone(),
        };
        {
            let mut entries = lock(&self.inner.entries);
            entries.retain(|entry| !entry.finished());
            entries.push(entry.clone());
        }
        let finish = Finish(done);
        let run = pending.run;
        // The entry is listed before the spawn: `InlineJobs` runs the job inside this call.
        self.inner.jobs.spawn(
            "print-submit",
            Box::new(move || {
                let _finish = finish;
                let sent = run();
                sent.log_failure();
                let _ = sender.send(sent);
            }),
        );
        (receiver, entry)
    }

    /// Cancels the latest submitted job; whether there was one to cancel. `true` also when no job
    /// was submitted; `false` when the latest job was already being sent (or has been sent), so
    /// its receipt still arrives. A job being sent sends no further part after the one under way.
    pub fn cancel_latest(&self) -> bool {
        // Called outside the lock: a backend's cancel may wait for an acknowledgement.
        let latest = lock(&self.inner.entries).last().cloned();
        latest.is_none_or(|entry| entry.cancel_by_user())
    }

    /// Stops the spool's work: every job is cancelled first, so a waiting job can't start sending
    /// while another is waited for; then it waits for the jobs already being sent (their cancel
    /// answered `false`) and for those whose backend still answers after a cancel, so the spooler
    /// has them before the process exits. A job being sent is never stopped
    /// ([`Pending::stop_sending`] is not called), so it sends every copy. A job still waiting (on a
    /// sleeping printer's driver, say) is never sent and not waited for.
    pub fn shutdown(&self) {
        let entries = std::mem::take(&mut *lock(&self.inner.entries));
        let finishing: Vec<Entry> = entries
            .into_iter()
            .filter(|entry| {
                let cancelled = (entry.cancel)();
                entry.waits_after_cancel || !cancelled
            })
            .collect();
        for entry in &finishing {
            entry.wait();
        }
    }
}

/// The platform seam of [`Spool`].
pub trait SpoolBackend: Send + Sync {
    /// The printers, or `None` when the platform lists none.
    fn printers(&self) -> Option<Vec<crate::Printer>>;

    /// Prepares the print of `pdf` with `job`: how to cancel it and how to run it.
    fn prepare(&self, pdf: Vec<u8>, job: Job) -> Pending;

    /// Prepares a print with queue evidence. An existing backend's untyped failure remains
    /// ambiguous unless that backend implements a more precise classification.
    fn prepare_with_receipt(&self, pdf: Vec<u8>, job: Job) -> Pending<Outcome> {
        self.prepare(pdf, job).map(|result| result.map(Receipt::message).map_err(|error| Failure::unknown(error.to_string())))
    }

    /// Prepare a receipted job with an optional sheet observer. Backends without sheet progress
    /// retain their existing receipt and cancellation behavior.
    fn prepare_observed(&self, pdf: Vec<u8>, job: Job, _progress: Option<SheetObserver>) -> Pending<Outcome> {
        self.prepare_with_receipt(pdf, job)
    }

    /// Whether the user chooses a printer for a job; false where the platform's own print dialog
    /// does (the browser). [`Spool::chooses_printer`] answers it.
    fn chooses_printer(&self) -> bool {
        true
    }
}

/// A terminal job result whose failure is logged where the application receives it.
pub(crate) trait LogFailure {
    fn log_failure(&self);
}

impl<T, E: std::fmt::Display> LogFailure for Result<T, E> {
    fn log_failure(&self) {
        if let Err(error) = self {
            crate::log_job_error(error);
        }
    }
}

/// A prepared print: run it on a job, cancel it from anywhere.
pub struct Pending<T = Result<String, crate::Error>> {
    /// Cancels the print. `true`: it will never be sent. `false`: it was already being sent,
    /// which completes as usual (or it has been sent).
    pub cancel: Box<dyn Fn() -> bool + Send + Sync>,
    /// Stops a print that is being sent after the part under way: collated copies a Windows
    /// driver takes one job each get no further job. A user's cancel ([`TrackedJob::cancel`],
    /// [`Spool::cancel_latest`]) calls it when `cancel` answers `false`; [`Spool::shutdown`] never
    /// does, so a job being sent when the app exits sends every copy. `None` where a print being
    /// sent can't be stopped.
    pub stop_sending: Option<Box<dyn Fn() + Send + Sync>>,
    /// Sends the print and answers with its result.
    pub run: Box<dyn FnOnce() -> T + Send>,
    /// The print still ends with an answer after a cancel, which the caller waits for.
    pub waits_after_cancel: bool,
}

impl<T: 'static> Pending<T> {
    fn map<R>(self, result: impl FnOnce(T) -> R + Send + 'static) -> Pending<R> {
        let Self { cancel, stop_sending, run, waits_after_cancel } = self;
        Pending { cancel, stop_sending, run: Box::new(move || result(run())), waits_after_cancel }
    }
}

/// This platform's spooler: `lp` through [`submit_cancellable`](crate::submit_cancellable) on
/// macOS and Linux, a helper process per job on Windows, the browser's print dialog on wasm.
struct SystemBackend;

impl SpoolBackend for SystemBackend {
    fn printers(&self) -> Option<Vec<crate::Printer>> {
        #[cfg(not(target_arch = "wasm32"))]
        {
            // No driver is asked: a networked printer in power save can hold a capability query
            // for a long time, and the list must not wait on it.
            Some(crate::printer_queues())
        }
        #[cfg(target_arch = "wasm32")]
        {
            None
        }
    }

    fn chooses_printer(&self) -> bool {
        cfg!(not(target_arch = "wasm32"))
    }

    fn prepare(&self, pdf: Vec<u8>, job: Job) -> Pending {
        #[cfg(target_arch = "wasm32")]
        {
            Pending {
                // The browser's dialog takes the job at once; there is nothing left to cancel.
                cancel: Box::new(|| false),
                stop_sending: None,
                run: Box::new(move || {
                    let _ = job;
                    crate::browser::print_pdf(&pdf).map(|()| String::new()).map_err(crate::Error::Spool)
                }),
                waits_after_cancel: false,
            }
        }
        #[cfg(not(target_arch = "wasm32"))]
        self.prepare_with_receipt(pdf, job)
            .map(|result| result.map(|receipt| receipt.message).map_err(|error| crate::Error::Spool(error.to_string())))
    }

    fn prepare_with_receipt(&self, pdf: Vec<u8>, job: Job) -> Pending<Outcome> {
        self.prepare_observed(pdf, job, None)
    }

    fn prepare_observed(&self, pdf: Vec<u8>, job: Job, progress: Option<SheetObserver>) -> Pending<Outcome> {
        #[cfg(windows)]
        {
            // One process per job: a cancelled driver cannot keep another job's provider lock.
            let submission = isolated::Submission::new();
            let token = submission.clone();
            let stopping = submission.clone();
            Pending {
                cancel: Box::new(move || submission.cancel()),
                stop_sending: Some(Box::new(move || stopping.stop_sending())),
                run: Box::new(move || token.submit(&pdf, &job, progress)),
                waits_after_cancel: true,
            }
        }
        #[cfg(target_arch = "wasm32")]
        {
            let _ = (pdf, job, progress);
            Pending {
                cancel: Box::new(|| true),
                stop_sending: None,
                run: Box::new(|| Err(Failure::not_submitted("the browser's print dialog does not expose a queue receipt"))),
                waits_after_cancel: false,
            }
        }
        #[cfg(not(any(windows, target_arch = "wasm32")))]
        {
            let cancel = crate::Cancel::new();
            let token = cancel.clone();
            Pending {
                cancel: Box::new(move || cancel.cancel()),
                // `lp` takes the job at once: there is no further part to stop.
                stop_sending: None,
                run: Box::new(move || {
                    let mut report = progress.unwrap_or_else(|| Box::new(|_, _| {}));
                    crate::send_to_spooler(&pdf, &job, report.as_mut(), &token)
                }),
                waits_after_cancel: false,
            }
        }
    }
}
