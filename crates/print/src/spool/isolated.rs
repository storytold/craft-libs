//! The Windows print helper process and its protocol. The module compiles under
//! `cfg(any(windows, test))` so its protocol trials run on every platform.
//!
//! One driver submission per process: a cancelled driver cannot retain another job's provider
//! lock. The child acknowledges its [`Cancel`](crate::Cancel) token before it exits.

use std::{
    io::{BufRead, BufReader, Read, Write},
    path::Path,
    process::{Child, ChildStdin, Command, Stdio},
    sync::{Arc, Condvar, Mutex},
    time::Duration,
};

use serde::{Deserialize, Serialize};

use crate::submission::{Failure, NativeStatus, Outcome, Receipt};

#[cfg(windows)]
const FLAG: &str = "--craft-print-helper";
const PREFIX: &str = "CRAFT_PRINT:";
const MAX_MESSAGE: u64 = 64 * 1024;
/// The job's options, and a driver's settings of up to 1 MiB written as hex.
const MAX_REQUEST: u64 = MAX_MESSAGE + 2 * 1024 * 1024;
const MAX_PDF: u64 = 512 * 1024 * 1024;
pub(crate) const CANCELLED: &str = "the print job was cancelled before anything was sent to the printer";

/// The wire form of [`crate::Duplex`], kept apart so the public type carries no serde.
#[derive(Serialize, Deserialize)]
enum Duplex {
    Off,
    LongEdge,
    ShortEdge,
}

/// The wire form of [`crate::Staple`].
#[derive(Serialize, Deserialize)]
enum Staple {
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
    DualLeft,
    DualRight,
    DualTop,
    DualBottom,
    Saddle,
}

impl Staple {
    fn from_job(staple: crate::Staple) -> Self {
        match staple {
            crate::Staple::TopLeft => Self::TopLeft,
            crate::Staple::TopRight => Self::TopRight,
            crate::Staple::BottomLeft => Self::BottomLeft,
            crate::Staple::BottomRight => Self::BottomRight,
            crate::Staple::DualLeft => Self::DualLeft,
            crate::Staple::DualRight => Self::DualRight,
            crate::Staple::DualTop => Self::DualTop,
            crate::Staple::DualBottom => Self::DualBottom,
            crate::Staple::Saddle => Self::Saddle,
        }
    }

    fn job(self) -> crate::Staple {
        match self {
            Self::TopLeft => crate::Staple::TopLeft,
            Self::TopRight => crate::Staple::TopRight,
            Self::BottomLeft => crate::Staple::BottomLeft,
            Self::BottomRight => crate::Staple::BottomRight,
            Self::DualLeft => crate::Staple::DualLeft,
            Self::DualRight => crate::Staple::DualRight,
            Self::DualTop => crate::Staple::DualTop,
            Self::DualBottom => crate::Staple::DualBottom,
            Self::Saddle => crate::Staple::Saddle,
        }
    }
}

/// The wire form of a [`crate::Punch`]'s edge.
#[derive(Serialize, Deserialize)]
enum Edge {
    Left,
    Top,
    Right,
    Bottom,
}

/// The wire form of a [`crate::Finishing`].
#[derive(Serialize, Deserialize)]
struct Finishing {
    staple: Option<Staple>,
    punch: Option<(Edge, Option<u8>)>,
    output_bin: Option<String>,
}

impl Finishing {
    fn from_job(f: &crate::Finishing) -> Self {
        let punch = f.punch.map(|p| {
            let edge = match p.edge {
                crate::Edge::Left => Edge::Left,
                crate::Edge::Top => Edge::Top,
                crate::Edge::Right => Edge::Right,
                crate::Edge::Bottom => Edge::Bottom,
            };
            (edge, p.holes)
        });
        Self { staple: f.staple.map(Staple::from_job), punch, output_bin: f.output_bin.clone() }
    }

    fn job(self) -> crate::Finishing {
        let punch = self.punch.map(|(edge, holes)| crate::Punch {
            edge: match edge {
                Edge::Left => crate::Edge::Left,
                Edge::Top => crate::Edge::Top,
                Edge::Right => crate::Edge::Right,
                Edge::Bottom => crate::Edge::Bottom,
            },
            holes,
        });
        crate::Finishing { staple: self.staple.map(Staple::job), punch, output_bin: self.output_bin }
    }
}

/// The wire form of a [`crate::Job`].
#[derive(Serialize, Deserialize)]
pub(crate) struct Request {
    printer: Option<String>,
    copies: u32,
    collate: bool,
    duplex: Option<Duplex>,
    grayscale: bool,
    grey_pages: bool,
    shrink: bool,
    title: String,
    options: Vec<(String, String)>,
    finishing: Finishing,
    /// The printer the driver's settings were chosen for, and their DEVMODE as hex.
    driver_settings: Option<(String, String)>,
    /// [`crate::WindowsRoute::GdiRaster`] rather than the XPS route.
    gdi_raster: bool,
}

impl Request {
    /// Preserve all spooler options in a platform-independent wire representation.
    pub(crate) fn from_job(job: &crate::Job) -> Self {
        Self {
            printer: job.printer.clone(),
            copies: job.copies,
            collate: job.collate,
            duplex: job.duplex.map(|d| match d {
                crate::Duplex::Off => Duplex::Off,
                crate::Duplex::LongEdge => Duplex::LongEdge,
                crate::Duplex::ShortEdge => Duplex::ShortEdge,
            }),
            grayscale: job.grayscale,
            grey_pages: job.grey_pages,
            shrink: job.scaling == crate::Scaling::ShrinkToFit,
            title: job.title.clone(),
            options: job.options.clone(),
            finishing: Finishing::from_job(&job.finishing),
            driver_settings: job.driver_settings.as_ref().map(|settings| (settings.printer().to_owned(), settings.dev_mode().to_hex())),
            gdi_raster: job.windows_route == crate::WindowsRoute::GdiRaster,
        }
    }

    /// Restore the job without substituting printer defaults or changing copy semantics.
    pub(crate) fn job(self) -> Result<crate::Job, String> {
        let driver_settings = match self.driver_settings {
            Some((printer, hex)) => Some(crate::DriverSettings::new(printer, crate::rgb::DevMode::from_hex(&hex).map_err(error)?)),
            None => None,
        };
        Ok(crate::Job {
            printer: self.printer,
            copies: self.copies,
            collate: self.collate,
            duplex: self.duplex.map(|d| match d {
                Duplex::Off => crate::Duplex::Off,
                Duplex::LongEdge => crate::Duplex::LongEdge,
                Duplex::ShortEdge => crate::Duplex::ShortEdge,
            }),
            grayscale: self.grayscale,
            grey_pages: self.grey_pages,
            scaling: if self.shrink { crate::Scaling::ShrinkToFit } else { crate::Scaling::Exact },
            title: self.title,
            options: self.options,
            finishing: self.finishing.job(),
            driver_settings,
            windows_route: if self.gdi_raster { crate::WindowsRoute::GdiRaster } else { crate::WindowsRoute::Xps },
        })
    }
}

#[derive(Serialize, Deserialize)]
enum Event {
    Ready,
    Cancelled,
    Sending,
    Observed(Receipt),
    Sheets(usize, usize),
    Done(Outcome),
}

enum State {
    Starting,
    Waking(Arc<Mutex<Child>>),
    Running(ChildStdin),
    Sending(ChildStdin),
    Cancelled,
    Finished,
}

/// The parent side of one helper process: its lifecycle, shared between the job that runs it
/// and whoever cancels it.
#[derive(Clone)]
pub(crate) struct Submission(Arc<(Mutex<State>, Condvar)>);

impl Submission {
    /// Create one submission whose driver cannot run until the parent grants startup.
    pub(crate) fn new() -> Self {
        Self(Arc::new((Mutex::new(State::Starting), Condvar::new())))
    }

    /// Recover the lifecycle state after poisoning without invoking another driver call.
    fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.0.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn sending(&self) {
        let mut state = self.state();
        let previous = std::mem::replace(&mut *state, State::Finished);
        *state = match previous {
            State::Running(input) | State::Sending(input) => State::Sending(input),
            other => other,
        };
        self.0.1.notify_all();
    }

    /// Only an acknowledgement of the child's token can cancel a running helper. A timeout
    /// is a refusal, never permission to kill a process that may already be sending.
    pub(crate) fn cancel(&self) -> bool {
        let mut state = self.state();
        match &mut *state {
            State::Starting => {
                *state = State::Cancelled;
                return true;
            }
            State::Waking(child) => {
                let _ = child.lock().unwrap_or_else(std::sync::PoisonError::into_inner).kill();
                *state = State::Cancelled;
                return true;
            }
            State::Cancelled => return true,
            State::Finished | State::Sending(_) => return false,
            State::Running(input) => {
                if input.write_all(b"cancel\n").and_then(|_| input.flush()).is_err() {
                    return false;
                }
            }
        }
        let (state, _) = self
            .0
            .1
            .wait_timeout_while(state, Duration::from_secs(1), |s| matches!(s, State::Running(_)))
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        matches!(*state, State::Cancelled)
    }

    /// Submit through this executable's private helper mode and await its final receipt.
    #[cfg(windows)]
    pub(crate) fn submit(&self, pdf: &[u8], job: &crate::Job, progress: Option<super::SheetObserver>) -> Outcome {
        let report_sheets = progress.is_some();
        self.submit_tracking(pdf, job, progress, |directory| {
            let mut command = Command::new(std::env::current_exe()?);
            command.arg(FLAG).arg(directory);
            if report_sheets {
                command.arg("--sheet-progress");
            }
            Ok(command)
        })
    }

    #[cfg(test)]
    pub(crate) fn submit_with(
        &self,
        pdf: &[u8],
        job: &crate::Job,
        command: impl FnOnce(&Path) -> std::io::Result<Command>,
    ) -> Result<String, String> {
        self.submit_tracking(pdf, job, None, command).map(|receipt| receipt.message).map_err(|error| error.to_string())
    }

    /// Publish a terminal state on every result, waking a cancellation caller awaiting an ack.
    pub(crate) fn submit_tracking(
        &self,
        pdf: &[u8],
        job: &crate::Job,
        progress: Option<super::SheetObserver>,
        command: impl FnOnce(&Path) -> std::io::Result<Command>,
    ) -> Outcome {
        let result = self.run(pdf, job, progress, command);
        let mut state = self.state();
        if !matches!(*state, State::Cancelled) {
            *state = State::Finished;
        }
        self.0.1.notify_all();
        if matches!(*state, State::Cancelled) { Err(Failure::not_submitted(CANCELLED)) } else { result }
    }

    /// Own the private inputs and child until receipt, acknowledged cancellation or failure.
    fn run(
        &self,
        pdf: &[u8],
        job: &crate::Job,
        mut progress: Option<super::SheetObserver>,
        command: impl FnOnce(&Path) -> std::io::Result<Command>,
    ) -> Outcome {
        if matches!(*self.state(), State::Cancelled) {
            return Err(Failure::not_submitted(CANCELLED));
        }
        if pdf.len() as u64 > MAX_PDF {
            return Err(Failure::not_submitted("the print PDF exceeds the 512 MiB helper limit"));
        }
        let request = serde_json::to_vec(&Request::from_job(job)).map_err(before_start)?;
        if request.len() as u64 > MAX_REQUEST {
            return Err(Failure::not_submitted("the print settings exceed the helper message limit"));
        }
        let directory = tempfile::tempdir().map_err(before_start)?;
        std::fs::write(directory.path().join("job.json"), request).map_err(before_start)?;
        std::fs::write(directory.path().join("input.pdf"), pdf).map_err(before_start)?;
        let child = command(directory.path())
            .map_err(before_start)?
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(before_start)?;
        let child = Arc::new(Mutex::new(child));
        let mut granted = false;
        let mut observed: Option<Receipt> = None;
        let outcome: Result<Option<Outcome>, String> = (|| {
            let (input, output) = {
                let mut process = child.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
                (process.stdin.take().ok_or("print helper has no input pipe")?, process.stdout.take().ok_or("print helper has no output pipe")?)
            };
            {
                let mut state = self.state();
                if matches!(*state, State::Cancelled) {
                    return Err(CANCELLED.into());
                }
                *state = State::Waking(child.clone());
            }
            let mut output = BufReader::new(output);
            loop {
                let message = line(&mut output)?.ok_or("the print helper stopped before it was ready")?;
                let Some((_, json)) = message.split_once(PREFIX) else { continue };
                if !matches!(serde_json::from_str::<Event>(json).map_err(error)?, Event::Ready) {
                    return Err("the print helper did not acknowledge startup".into());
                }
                break;
            }
            {
                let mut state = self.state();
                if matches!(*state, State::Cancelled) {
                    return Err(CANCELLED.into());
                }
                *state = State::Running(input);
                if let State::Running(input) = &mut *state {
                    // A broken pipe here does not prove that the grant went unread.
                    granted = true;
                    input.write_all(b"start\n").and_then(|_| input.flush()).map_err(error)?;
                }
            }
            while let Some(line) = line(&mut output)? {
                let Some((_, json)) = line.split_once(PREFIX) else { continue };
                match serde_json::from_str::<Event>(json).map_err(error)? {
                    Event::Ready => return Err("the print helper repeated its startup acknowledgement".into()),
                    Event::Cancelled => {
                        *self.state() = State::Cancelled;
                        self.0.1.notify_all();
                        return Ok(Some(Err(Failure::not_submitted(CANCELLED))));
                    }
                    Event::Sending => self.sending(),
                    Event::Observed(receipt) => {
                        if receipt.job_id.is_some() {
                            match &mut observed {
                                Some(previous) if previous.job_id == receipt.job_id => previous.status = receipt.status.or(previous.status),
                                None => observed = Some(receipt),
                                _ => {}
                            }
                            self.sending();
                        }
                    }
                    Event::Sheets(sent, total) => {
                        if let Some(report) = &mut progress {
                            report(sent, total);
                        }
                    }
                    Event::Done(result) => return Ok(Some(result)),
                }
            }
            Ok(None)
        })();
        // After a protocol error there may still be a live child. Ordinary EOF means the helper
        // already closed stdout; waiting preserves an access-violation or other native exit code.
        if outcome.is_err() {
            let _ = child.lock().unwrap_or_else(std::sync::PoisonError::into_inner).kill();
        }
        let status = child.lock().unwrap_or_else(std::sync::PoisonError::into_inner).wait();
        let exit = status.as_ref().ok().and_then(|status| NativeStatus::from_exit(*status));
        let result = match outcome {
            Ok(Some(Ok(receipt))) if status.is_ok_and(|status| status.success()) => Ok(receipt),
            Ok(Some(Ok(receipt))) => {
                Err(Failure::OutcomeUnknown { message: "the print helper failed after its receipt".into(), status: exit, receipt: Some(receipt) })
            }
            Ok(Some(Err(failure))) => Err(failure),
            outcome => {
                let message = outcome.err().unwrap_or_else(|| "the print helper stopped without a receipt".into());
                Err(if granted { Failure::unknown(message) } else { Failure::not_submitted(message) }.with_status(exit))
            }
        };
        retain_observation(result, observed)
    }
}

/// A helper can lose its final reply after forwarding a native job ID. That earlier evidence
/// survives the transport failure and also fills an absent ID in a normal reply.
fn retain_observation(outcome: Outcome, observed: Option<Receipt>) -> Outcome {
    let Some(observed) = observed else { return outcome };
    let add_id = |mut receipt: Receipt| {
        if receipt.job_id.is_none() {
            receipt.job_id.clone_from(&observed.job_id);
        }
        receipt.status = receipt.status.or(observed.status);
        receipt
    };
    match outcome {
        Ok(receipt) => Ok(add_id(receipt)),
        Err(Failure::NotSubmitted { message, status }) => Err(Failure::OutcomeUnknown { message, status, receipt: Some(observed) }),
        Err(Failure::OutcomeUnknown { message, status, receipt }) => {
            let receipt = match receipt {
                Some(receipt) => add_id(receipt),
                None => observed,
            };
            Err(Failure::OutcomeUnknown { message, status, receipt: Some(receipt) })
        }
    }
}

/// Keep helper transport failures distinct from a printer's own error message.
fn error(error: impl std::fmt::Display) -> String {
    format!("print helper: {error}")
}

fn before_start(cause: impl std::fmt::Display) -> Failure {
    Failure::not_submitted(error(cause))
}

/// Read at most one byte beyond the cap so oversized files fail without unbounded allocation.
pub(crate) fn bounded(mut input: impl Read, limit: u64) -> Result<Vec<u8>, String> {
    let mut bytes = Vec::new();
    input.by_ref().take(limit.saturating_add(1)).read_to_end(&mut bytes).map_err(error)?;
    if bytes.len() as u64 > limit { Err("print helper input exceeds its limit".into()) } else { Ok(bytes) }
}

/// Read one bounded UTF-8 protocol record, distinguishing EOF from an oversized message.
pub(crate) fn line(input: &mut impl BufRead) -> Result<Option<String>, String> {
    let mut bytes = Vec::new();
    input.take(MAX_MESSAGE + 1).read_until(b'\n', &mut bytes).map_err(error)?;
    if bytes.len() as u64 > MAX_MESSAGE {
        return Err("print helper message exceeds its limit".into());
    }
    if bytes.is_empty() { Ok(None) } else { String::from_utf8(bytes).map(|s| Some(s.trim_end().to_owned())).map_err(error) }
}

/// Serialize complete events under stdout's lock so the driver and listener cannot interleave.
fn emit(event: &Event) -> Result<(), String> {
    let mut output = std::io::stdout().lock();
    write!(output, "{PREFIX}").map_err(error)?;
    serde_json::to_writer(&mut output, event).map_err(error)?;
    writeln!(output).and_then(|_| output.flush()).map_err(error)
}

/// Send a sheet count over the same locked protocol stream as the job receipt.
#[cfg(any(windows, test))]
pub(crate) fn report_sheets(sent: usize, total: usize) {
    let _ = emit(&Event::Sheets(sent, total));
}

/// Remove both plaintext inputs even when one fails; already-removed inputs count as success.
pub(crate) fn remove_inputs(directory: &Path) -> Result<(), String> {
    let mut first_error = None;
    for name in ["job.json", "input.pdf"] {
        if let Err(failure) = std::fs::remove_file(directory.join(name))
            && failure.kind() != std::io::ErrorKind::NotFound
        {
            first_error.get_or_insert_with(|| error(format!("could not remove {name}: {failure}")));
        }
    }
    first_error.map_or(Ok(()), Err)
}

/// The child side: load and erase the private inputs before driver work, while an independent
/// listener can cancel. `cancel_request` cancels the token and answers whether it was still
/// cancellable; `submit` is the driver.
pub(crate) fn helper(
    directory: &Path,
    cancel_request: impl Fn(&crate::Cancel) -> bool + Send + 'static,
    submit: impl FnOnce(&[u8], &crate::Job, &crate::Cancel, fn(Receipt)) -> Outcome,
) -> Result<(), Failure> {
    let mut input = BufReader::new(std::io::stdin());
    emit(&Event::Ready).map_err(Failure::not_submitted)?;
    if line(&mut input).map_err(Failure::not_submitted)?.as_deref() != Some("start") {
        return Err(Failure::not_submitted("print helper requires a start acknowledgement"));
    }
    let cancel = crate::Cancel::new();
    let listener = cancel.clone();
    std::thread::Builder::new()
        .name("print-cancel".into())
        .spawn(move || {
            loop {
                match line(&mut input) {
                    Ok(Some(command)) if command == "cancel" => {
                        if cancel_request(&listener) {
                            let _ = emit(&Event::Cancelled);
                            std::process::exit(0);
                        }
                        if emit(&Event::Sending).is_err() {
                            break;
                        }
                    }
                    _ => break,
                }
            }
            // If the parent disappears, never leave a waiting driver process behind. Sending
            // jobs finish normally so the OS gets their pages even if the UI has gone away.
            if cancel_request(&listener) {
                std::process::exit(0);
            }
        })
        .map_err(before_start)?;
    let request = std::fs::File::open(directory.join("job.json")).map_err(before_start)?;
    let request: Request = serde_json::from_slice(&bounded(request, MAX_REQUEST).map_err(Failure::not_submitted)?).map_err(before_start)?;
    let pdf = std::fs::File::open(directory.join("input.pdf")).map_err(before_start)?;
    let pdf = bounded(pdf, MAX_PDF).map_err(Failure::not_submitted)?;
    remove_inputs(directory).map_err(Failure::not_submitted)?;
    let result = submit(&pdf, &request.job().map_err(Failure::not_submitted)?, &cancel, |receipt| {
        let _ = emit(&Event::Observed(receipt));
    });
    emit(&Event::Done(result)).map_err(Failure::unknown)
}

/// Runs the print helper when the process was started with `--craft-print-helper`: the app's
/// `main` calls it first and exits with the code when it answers `Some`. The helper's reply lines
/// start `CRAFT_PRINT:`. It reads only its first argument, so it runs before logging or GUI
/// initialization.
#[cfg(windows)]
pub fn helper_main() -> Option<i32> {
    let mut args = std::env::args_os().skip(1);
    if args.next().as_deref() != Some(std::ffi::OsStr::new(FLAG)) {
        return None;
    }
    let result = args.next().ok_or_else(|| Failure::not_submitted("print helper directory missing")).and_then(|dir| {
        let progress = args.next().as_deref() == Some(std::ffi::OsStr::new("--sheet-progress"));
        helper(Path::new(&dir), crate::Cancel::cancel, |pdf, job, cancel, observe| {
            let mut report: fn(usize, usize) = if progress { report_sheets } else { |_, _| {} };
            crate::windows::submit_observing(pdf, job, None, &mut report, cancel, observe)
        })
    });
    if let Err(message) = &result {
        let _ = emit(&Event::Done(Err(message.clone())));
    }
    Some(i32::from(result.is_err()))
}
