//! A dialog-scoped capability cache with one cancellable selection query. UI frameworks only
//! supply host jobs and a repaint callback; they do not implement cache policy or stale-response handling.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, TryRecvError};

use crate::CapabilitiesSource;

struct Read {
    printer: String,
    cancelled: Arc<AtomicBool>,
    answer: Receiver<Option<crate::query::Capabilities>>,
}

impl Drop for Read {
    fn drop(&mut self) {
        self.cancelled.store(true, Ordering::Release);
    }
}

struct Wake(craft_host::Wake);

impl Drop for Wake {
    fn drop(&mut self) {
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| self.0.wake()));
    }
}

/// Own one print dialog's capability knowledge. Call [`Self::refresh`] on opening the dialog
/// and [`Self::invalidate`] after a printer's driver settings close or its configuration changes.
/// Call [`Self::select`] when selection changes and after refresh or invalidation, even if the
/// selection stays the same. Call [`Self::poll`] after a wake, and select `None` when the dialog closes.
/// Successful answers are reused within this session; failures retry after reselection or
/// refresh. Dropping this value cancels the active reader. No state is persisted to disk.
pub struct CapabilitiesSession {
    jobs: Arc<dyn craft_host::Jobs>,
    selected: Option<String>,
    answers: BTreeMap<String, Option<crate::query::Capabilities>>,
    active: Option<Read>,
}

impl CapabilitiesSession {
    /// A dialog session whose selected-printer reads run through the host's jobs service.
    pub fn new(jobs: Arc<dyn craft_host::Jobs>) -> Self {
        Self { jobs, selected: None, answers: BTreeMap::new(), active: None }
    }

    /// Forget all answers and cancel the active read when opening a new dialog.
    pub fn refresh(&mut self) {
        self.active = None;
        self.selected = None;
        self.answers.clear();
    }

    /// Forget one printer's answer and cancel its read, without affecting other printers.
    pub fn invalidate(&mut self, printer: &str) {
        self.answers.remove(printer);
        if self.selected.as_deref() == Some(printer) {
            self.active = None;
            self.selected = None;
        }
    }

    /// `None` means unread, `Some(&None)` means unavailable; a successful answer includes
    /// paper metadata and independently unknown or known two-sided support.
    pub fn answer(&self, printer: &str) -> Option<&Option<crate::query::Capabilities>> {
        self.answers.get(printer)
    }

    /// Select a printer, cancelling the old read and reusing successful session answers.
    /// The callback requests a frame after the result is available.
    pub fn select(&mut self, printer: Option<&str>, source: &CapabilitiesSource, wake: craft_host::Wake) {
        if self.selected.as_deref() != printer {
            self.active = None;
            self.selected = printer.map(str::to_owned);
            self.answers.retain(|_, answer| answer.is_some());
        }
        let Some(printer) = printer else { return };
        if self.active.is_some() || self.answers.contains_key(printer) {
            return;
        }
        let name = printer.to_owned();
        let asked = name.clone();
        let cancelled = Arc::new(AtomicBool::new(false));
        let cancel = cancelled.clone();
        let source = source.clone();
        let wake = Wake(wake);
        let (sender, answer) = mpsc::channel();
        self.active = Some(Read { printer: name, cancelled, answer });
        self.jobs.spawn(
            "printer capability",
            Box::new(move || {
                let _wake = wake;
                let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    if cancel.load(Ordering::Acquire) { None } else { source(&asked, &cancel) }
                }))
                .ok()
                .flatten();
                let _ = sender.send(result);
            }),
        );
    }

    /// Record a completed reply for the current selection without blocking.
    pub fn poll(&mut self) {
        let Some(read) = &self.active else { return };
        let answer = match read.answer.try_recv() {
            Ok(answer) => Some(answer),
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => Some(None),
        };
        if let Some(answer) = answer {
            self.answers.insert(read.printer.clone(), answer);
            self.active = None;
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use craft_ui::testing::trial;
    use std::sync::atomic::AtomicUsize;
    use std::time::{Duration, Instant};

    fn known(value: bool) -> Option<crate::query::Capabilities> {
        Some(crate::query::Capabilities {
            two_sided: Some(value),
            papers: vec![crate::query::Paper {
                name: if value { "A4" } else { "Letter" }.into(),
                size: crate::query::PaperSize { width_pt: if value { 595.28 } else { 612.0 }, height_pt: 841.89 },
            }],
            default_paper: Some(crate::query::PaperSize { width_pt: if value { 595.28 } else { 612.0 }, height_pt: 841.89 }),
        })
    }

    fn settle(session: &mut CapabilitiesSession, printer: &str) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while session.answer(printer).is_none() && Instant::now() < deadline {
            session.poll();
            std::thread::sleep(Duration::from_millis(1));
        }
        assert!(session.answer(printer).is_some());
    }

    #[trial]
    fn successes_cache_failures_retry_and_refresh_rereads() {
        let calls = Arc::new(AtomicUsize::new(0));
        let count = calls.clone();
        let source: CapabilitiesSource = Arc::new(move |_, _| match count.fetch_add(1, Ordering::SeqCst) {
            0 => None,
            1 => known(true),
            _ => known(false),
        });
        let wake: craft_host::Wake = craft_host::Wake::none();
        let mut session = CapabilitiesSession::new(Arc::new(craft_host::ThreadJobs));
        session.select(Some("Office"), &source, wake.clone());
        settle(&mut session, "Office");
        assert_eq!(session.answer("Office"), Some(&None));
        session.select(None, &source, wake.clone());
        session.select(Some("Office"), &source, wake.clone());
        settle(&mut session, "Office");
        assert_eq!(session.answer("Office"), Some(&known(true)));
        session.select(None, &source, wake.clone());
        session.select(Some("Office"), &source, wake.clone());
        assert_eq!(calls.load(Ordering::SeqCst), 2);
        session.refresh();
        session.select(Some("Office"), &source, wake.clone());
        settle(&mut session, "Office");
        assert_eq!(session.answer("Office"), Some(&known(false)));
        session.invalidate("Office");
        assert_eq!(session.answer("Office"), None);
        session.select(Some("Office"), &source, wake);
        settle(&mut session, "Office");
        assert_eq!(session.answer("Office"), Some(&known(false)));
        assert_eq!(calls.load(Ordering::SeqCst), 4, "invalidating the current selection starts a fresh read on select");
    }

    #[trial]
    fn invalidation_preserves_another_printers_pending_read_and_cached_answer() {
        let reads = Arc::new(AtomicUsize::new(0));
        let count = reads.clone();
        let released = Arc::new(AtomicBool::new(false));
        let release = released.clone();
        let source: CapabilitiesSource = Arc::new(move |printer, cancel| {
            if printer == "Office" {
                return known(count.fetch_add(1, Ordering::SeqCst) > 0);
            }
            let deadline = Instant::now() + Duration::from_secs(5);
            while !release.load(Ordering::Acquire) && !cancel.load(Ordering::Acquire) && Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(1));
            }
            (!cancel.load(Ordering::Acquire)).then(|| known(false)).flatten()
        });
        let wake: craft_host::Wake = craft_host::Wake::none();
        let mut session = CapabilitiesSession::new(Arc::new(craft_host::ThreadJobs));
        session.select(Some("Office"), &source, wake.clone());
        settle(&mut session, "Office");
        session.select(Some("Other"), &source, wake.clone());
        session.invalidate("Office");
        assert_eq!(session.answer("Office"), None);
        released.store(true, Ordering::Release);
        settle(&mut session, "Other");
        assert_eq!(session.answer("Other"), Some(&known(false)), "the pending read was not cancelled");
        session.select(Some("Office"), &source, wake.clone());
        settle(&mut session, "Office");
        assert_eq!(session.answer("Office"), Some(&known(true)), "the affected printer was read again");
        session.invalidate("Office");
        session.select(Some("Other"), &source, wake);
        assert_eq!(session.answer("Other"), Some(&known(false)), "the cached answer survives");
        assert_eq!(reads.load(Ordering::SeqCst), 2);
    }

    #[trial]
    fn switching_selection_cancels_the_old_read_and_discards_its_late_answer() {
        let (started, ready) = mpsc::channel();
        let (stopped, cancelled) = mpsc::channel();
        let (woke, delivered) = mpsc::channel();
        let released = Arc::new(AtomicBool::new(false));
        let release = released.clone();
        let source: CapabilitiesSource = Arc::new(move |printer, cancel| {
            if printer != "Slow" {
                return known(true);
            }
            started.send(()).unwrap();
            let deadline = Instant::now() + Duration::from_secs(5);
            while !cancel.load(Ordering::Acquire) && Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(1));
            }
            stopped.send(cancel.load(Ordering::Acquire)).unwrap();
            while !release.load(Ordering::Acquire) && Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(1));
            }
            known(false)
        });
        let mut session = CapabilitiesSession::new(Arc::new(craft_host::ThreadJobs));
        session.select(
            Some("Slow"),
            &source,
            craft_host::Wake::new(move || {
                let _ = woke.send(());
            }),
        );
        ready.recv_timeout(Duration::from_secs(5)).unwrap();
        session.select(Some("Office"), &source, craft_host::Wake::none());
        assert!(cancelled.recv_timeout(Duration::from_secs(5)).unwrap());
        settle(&mut session, "Office");
        released.store(true, Ordering::Release);
        delivered.recv_timeout(Duration::from_secs(5)).unwrap();
        session.poll();
        assert_eq!(session.answer("Office"), Some(&known(true)));
        assert_eq!(session.answer("Slow"), None);
    }

    #[trial]
    fn dropping_a_session_cancels_its_reader_and_panic_becomes_unknown() {
        let (started, ready) = mpsc::channel();
        let (stopped, cancelled) = mpsc::channel();
        let source: CapabilitiesSource = Arc::new(move |_, cancel| {
            started.send(()).unwrap();
            let deadline = Instant::now() + Duration::from_secs(5);
            while !cancel.load(Ordering::Acquire) && Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(1));
            }
            stopped.send(cancel.load(Ordering::Acquire)).unwrap();
            known(false)
        });
        let mut session = CapabilitiesSession::new(Arc::new(craft_host::ThreadJobs));
        session.select(Some("Slow"), &source, craft_host::Wake::none());
        ready.recv_timeout(Duration::from_secs(5)).unwrap();
        drop(session);
        assert!(cancelled.recv_timeout(Duration::from_secs(5)).unwrap());
        let panic: CapabilitiesSource = Arc::new(|_, _| panic!("driver failed"));
        let mut session = CapabilitiesSession::new(Arc::new(craft_host::ThreadJobs));
        session.select(Some("Broken"), &panic, craft_host::Wake::none());
        settle(&mut session, "Broken");
        assert_eq!(session.answer("Broken"), Some(&None));
    }
    #[trial]
    fn queued_obsolete_reads_do_not_run_or_replace_the_current_selection() {
        let jobs = Arc::new(craft_host::ManualJobs::new());
        let mut session = CapabilitiesSession::new(jobs.clone());
        let asked = Arc::new(std::sync::Mutex::new(Vec::new()));
        let calls = asked.clone();
        let source: CapabilitiesSource = Arc::new(move |name, _| {
            calls.lock().unwrap().push(name.to_owned());
            known(true)
        });
        for name in ["Office", "Away", "Label"] {
            session.select(Some(name), &source, craft_host::Wake::none());
        }
        jobs.run_all();
        session.poll();
        assert_eq!(*asked.lock().unwrap(), ["Label"]);
        assert_eq!(session.answer("Label"), Some(&known(true)));
        assert!(session.answer("Office").is_none() && session.answer("Away").is_none());
    }
}
