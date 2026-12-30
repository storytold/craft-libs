//! Installed WIA scanners, including USB devices, through Windows.Devices.Scanners.
use std::cell::Cell;
use std::fs;
use std::io::Read;
use std::path::Path;
use std::sync::{
    Arc,
    atomic::{AtomicU32, Ordering},
};
use std::time::{Duration, Instant};

use windows::Devices::Enumeration::DeviceInformation;
use windows::Devices::Scanners::{
    IImageScannerSourceConfiguration, ImageScanner, ImageScannerAutoCroppingMode, ImageScannerColorMode, ImageScannerFormat, ImageScannerResolution,
    ImageScannerScanSource,
};
use windows::Foundation::{Rect, Size};
use windows::Graphics::Printing::{PrintMediaSize, PrintOrientation};
use windows::Storage::StorageFolder;
use windows::core::{HSTRING, Interface};
use windows_future::{AsyncOperationProgressHandler, AsyncStatus};

use crate::capabilities::Profile;
use crate::guard::Attempt;
use crate::{Capabilities, Colour, Deskew, ErrorKind, ScanError, ScanEvent, Settings, Source, StopOutcome, guard};

/// How long an operation may stay unstarted before it counts as refused.
const START_WAIT: Duration = Duration::from_secs(10);
/// How long one attempt to open a scanner may wait for Windows, when the budget of the open leaves that much.
const OPEN_LIMIT: Duration = Duration::from_secs(10);
/// How long a scanner is waited for to open again when its busy or locked refusal is retried, unless a caller says
/// otherwise with [`WindowsScanner::with_open_busy_wait`] or [`WindowsScanner::open_with_busy_wait`].
const DEFAULT_OPEN_BUSY_WAIT: Duration = Duration::from_secs(30);

/// The steps a busy refusal can come from, named in its message ([`ScanError::at_stage`]).
const OPENING: &str = "while opening the scanner";
const PROBING: &str = "while reading the scanner's capabilities";
const CONFIGURING: &str = "while configuring the scanner";
const SUBMITTING: &str = "while submitting the scan job";

/// Make the Windows Runtime ready on this thread, or say why Windows would not. A thread already in an apartment,
/// the caller's own included, stays in it. A thread in none joins the process's multithreaded apartment, which
/// `windows-core` keeps for the rest of the process when an activation factory is asked for from such a thread. This
/// asks for the scanner's factory outright, since a factory an earlier call cached is handed back without asking Windows.
fn runtime() -> windows::core::Result<()> {
    windows::core::factory::<ImageScanner, windows::core::IInspectable>().map(drop)
}

/// An operation's status `since` it was requested. Windows can return an operation before starting it; until it
/// starts, `Status` fails with E_ASYNC_OPERATION_NOT_STARTED. That operation is pending, not failed: the device
/// may already be scanning for it, so giving it up makes the scan fail for its absent client and leaves the
/// scanner busy.
fn progress(status: windows::core::Result<AsyncStatus>, since: Duration) -> windows::core::Result<AsyncStatus> {
    const NOT_STARTED: windows::core::HRESULT = windows::core::HRESULT(0x8000_0019u32 as i32);
    match status {
        Err(e) if e.code() == NOT_STARTED && since < START_WAIT => Ok(AsyncStatus::Started),
        other => other,
    }
}

/// A startup operation's status (an enumeration, opening a scanner) for a caller with its own deadline: one Windows
/// has not started yet is pending, however long, so the caller's deadline and cancel checks decide, and cancel it.
fn pending(status: windows::core::Result<AsyncStatus>) -> windows::core::Result<AsyncStatus> {
    progress(status, Duration::ZERO)
}

/// How long to sleep before reading a pending operation's status again: at most 40 ms, and never past `deadline`, so
/// a millisecond left sleeps a millisecond, not a whole poll.
fn poll_pause(deadline: Instant, now: Instant) -> Duration {
    deadline.saturating_duration_since(now).min(Duration::from_millis(40))
}

/// Wait while a startup operation is pending. When `stop` gives a reason to give up, `cancel` cancels the operation
/// and the reason is the answer; any other failure of its status is returned at once. The status is read before each
/// stop check, so an operation that has just ended is taken as ended. `pause` is asked again before each sleep, so
/// the sleep can be cut to the time left before a deadline.
fn await_start(
    mut status: impl FnMut() -> windows::core::Result<AsyncStatus>,
    mut stop: impl FnMut() -> Option<ScanError>,
    cancel: impl FnOnce(),
    mut pause: impl FnMut() -> Duration,
) -> Result<(), ScanError> {
    while pending(status()).map_err(|e| describe(&e))? == AsyncStatus::Started {
        if let Some(reason) = stop() {
            cancel();
            return Err(reason);
        }
        std::thread::sleep(pause());
    }
    Ok(())
}

/// The spool folder `path` as a Windows storage folder. Its lookup is a Windows operation that can stay pending, so a
/// cancel, checked before it starts and while it waits, ends it, as does the startup deadline; the device's lease is
/// not kept waiting on it.
fn storage_folder(path: &Path, cancelled: &dyn Fn() -> bool) -> Result<StorageFolder, ScanError> {
    if cancelled() {
        return Err(ScanError::cancelled());
    }
    let op = StorageFolder::GetFolderFromPathAsync(&HSTRING::from(path.as_os_str())).map_err(|e| describe(&e))?;
    let deadline = Instant::now() + START_WAIT;
    await_start(
        || op.Status(),
        || match (cancelled(), Instant::now() >= deadline) {
            (true, _) => Some(ScanError::cancelled()),
            (false, true) => Some(ScanError::new(ErrorKind::Other, "Windows timed out preparing the scan's folder.")),
            (false, false) => None,
        },
        || {
            let _ = op.Cancel();
        },
        || poll_pause(deadline, Instant::now()),
    )?;
    op.GetResults().map_err(|e| describe(&e))
}

pub fn installed() -> windows::core::Result<Vec<(String, String)>> {
    installed_until(|| false)
}

pub fn installed_until(cancelled: impl Fn() -> bool) -> windows::core::Result<Vec<(String, String)>> {
    runtime()?;
    let query = DeviceInformation::FindAllAsyncAqsFilter(&ImageScanner::GetDeviceSelector()?)?;
    let requested = Instant::now();
    let deadline = requested + Duration::from_secs(10);
    while pending(query.Status())? == AsyncStatus::Started {
        if cancelled() {
            let _ = query.Cancel();
            return Ok(Vec::new());
        }
        if Instant::now() >= deadline {
            let _ = query.Cancel();
            return Err(windows::core::Error::new(windows::core::HRESULT(0x800705B4u32 as i32), "Windows scanner enumeration timed out."));
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let list = query.GetResults()?;
    let mut devices = Vec::new();
    for i in 0..list.Size()? {
        let item = list.GetAt(i)?;
        if item.IsEnabled()? {
            devices.push((item.Id()?.to_string(), item.Name()?.to_string()));
        }
    }
    Ok(devices)
}

fn color(value: Colour) -> ImageScannerColorMode {
    match value {
        Colour::Colour => ImageScannerColorMode::Color,
        Colour::Gray => ImageScannerColorMode::Grayscale,
        Colour::Mono => ImageScannerColorMode::Monochrome,
    }
}

fn extent(size: Size) -> (u32, u32) {
    ((300.0 * size.Width).round() as u32, (300.0 * size.Height).round() as u32)
}

/// The scan region in inches for a paper of `paper` three-hundredths of an inch, or `None` when it does not
/// fit the driver's maximum area. A paper within one three-hundredth of an inch of the maximum (the rounding of
/// `extent`) is taken at the maximum; anything larger would be cut off, not scanned.
pub(crate) fn scan_region(paper: (u32, u32), maximum: Size) -> Option<(f32, f32)> {
    const ROUNDING: f32 = 1.0 / 300.0;
    let (w, h) = (paper.0 as f32 / 300.0, paper.1 as f32 / 300.0);
    (w <= maximum.Width + ROUNDING && h <= maximum.Height + ROUNDING).then(|| (w.min(maximum.Width), h.min(maximum.Height)))
}

/// The scan region in inches for `paper`: the driver's whole area, unrounded, for [`crate::Paper::Full`]; a fixed
/// size only when it fits ([`scan_region`]).
fn region_for(paper: crate::Paper, maximum: Size) -> Option<(f32, f32)> {
    match paper {
        crate::Paper::Full => Some((maximum.Width, maximum.Height)),
        paper => scan_region(paper.dimensions(extent(maximum)), maximum),
    }
}

/// The feeder page size for a fixed `paper`; the whole scan area has none.
fn page_size_for(paper: crate::Paper) -> Option<PrintMediaSize> {
    match paper {
        crate::Paper::Letter => Some(PrintMediaSize::NorthAmericaLetter),
        crate::Paper::Legal => Some(PrintMediaSize::NorthAmericaLegal),
        crate::Paper::A4 => Some(PrintMediaSize::IsoA4),
        crate::Paper::Full => None,
    }
}

/// Select on the feeder the page size of a fixed `paper` (`select`) when the driver says it is `supported`, so the
/// scan area the feeder reports next is that size's, not the size selected before. A size the driver cannot answer for
/// or take leaves the selection as it was: the scan area check that follows still decides. Whether it was selected.
fn select_page_size<E>(
    paper: crate::Paper,
    supported: impl FnOnce(PrintMediaSize) -> Result<bool, E>,
    select: impl FnOnce(PrintMediaSize) -> Result<(), E>,
) -> bool {
    page_size_for(paper).is_some_and(|size| supported(size).unwrap_or(false) && select(size).is_ok())
}

/// Each fixed paper must fit a real area. The size with the greatest
/// surface area need not be the widest one.
fn area_profiles(mode: Source, min: (u32, u32), areas: &[Size], colour: Colour, resolutions: Vec<u32>) -> Vec<Profile> {
    let mut profiles = Vec::new();
    let resolutions: Arc<[u32]> = resolutions.into();
    for &area in areas {
        let max = extent(area);
        if max.0 == 0 || max.1 == 0 {
            continue;
        }
        profiles.push(Profile {
            mode,
            min,
            max,
            colours: vec![colour],
            resolutions: resolutions.clone(),
            ranges: Arc::default(),
            escl: None,
            native_route: 0,
            wia_area: Some(area),
            twain: false,
        });
    }
    profiles
}

/// The page sizes a feeder is asked about for its scan areas: the fixed papers this crate offers, then larger sizes a
/// wide feeder can take, so its whole area is found whichever size is selected when it is opened.
const FEEDER_SIZES: [PrintMediaSize; 7] = [
    PrintMediaSize::NorthAmericaLetter,
    PrintMediaSize::NorthAmericaLegal,
    PrintMediaSize::IsoA4,
    PrintMediaSize::IsoB4,
    PrintMediaSize::JisB4,
    PrintMediaSize::IsoA3,
    PrintMediaSize::NorthAmericaTabloid,
];

/// The largest scan area a feeder offers. With page-size detection off, a feeder reports the area of the page size
/// selected, so each size and orientation the driver says it `supported` is selected in turn (`select`) and its area
/// read (`area`), after the area of the size selected now (`current`). A size the driver cannot answer for or take is
/// passed over.
fn largest_area<E>(
    current: Size,
    supported: impl Fn(PrintMediaSize, PrintOrientation) -> Result<bool, E>,
    select: impl Fn(PrintMediaSize, PrintOrientation) -> Result<(), E>,
    area: impl Fn() -> Result<Size, E>,
) -> (Size, Option<(PrintMediaSize, PrintOrientation)>, Vec<Size>) {
    FEEDER_SIZES.into_iter().flat_map(|size| [(size, PrintOrientation::Portrait), (size, PrintOrientation::Landscape)]).fold(
        (current, None, vec![current]),
        |mut largest, (size, orientation)| {
            if supported(size, orientation).unwrap_or(false)
                && let Ok(other) = select(size, orientation).and_then(|()| area())
            {
                if other.Width * other.Height > largest.0.Width * largest.0.Height {
                    largest.0 = other;
                    largest.1 = Some((size, orientation));
                }
                if !largest.2.contains(&other) {
                    largest.2.push(other);
                }
            }
            largest
        },
    )
}

/// Select a page size (`size`) and orientation (`orientation`) in whichever order the driver takes them: a driver may
/// refuse a size that does not go with the orientation selected now, as Legal while Landscape is, or the reverse.
fn select_page<E>(size: impl Fn() -> Result<(), E>, orientation: impl Fn() -> Result<(), E>) -> Result<(), E> {
    size().and_then(|()| orientation()).or_else(|_| orientation().and_then(|()| size()))
}

fn refused(message: &str) -> windows::core::Error {
    windows::core::Error::new(windows::core::HRESULT(0x80070057u32 as i32), message)
}

/// The first format, in order of preference, that `attempt` sets: `Ok(true)` when it took, `Ok(false)` when the
/// format or colour does not go with these settings, so the next is tried. An `Err` is a driver fault: the next format
/// is still tried, and the first fault is the answer when none takes. `Ok(None)` means no format fits at all.
fn format_for<E>(colour: Colour, mut attempt: impl FnMut(ImageScannerFormat) -> Result<bool, E>) -> Result<Option<ImageScannerFormat>, E> {
    let mut fault = None;
    let formats = [
        ImageScannerFormat::Png,
        ImageScannerFormat::Jpeg,
        ImageScannerFormat::Tiff,
        ImageScannerFormat::Pdf,
        ImageScannerFormat::DeviceIndependentBitmap,
    ];
    for format in formats.into_iter().filter(|&f| colour != Colour::Mono || f != ImageScannerFormat::Jpeg) {
        match attempt(format) {
            Ok(true) => return Ok(Some(format)),
            Ok(false) => {}
            Err(error) => {
                fault.get_or_insert(error);
            }
        }
    }
    fault.map_or(Ok(None), Err)
}

/// One format's attempt for [`format_for`]: the format, if the source supports it (`supports`), then the colour, if
/// it goes with that format (`colours`), each set as it is found supported (`set`, `set_colour`). A support query
/// that fails is a driver fault, such as a busy scanner, kept as the attempt's error, not taken for a format or colour
/// the source lacks.
fn attempt_format<E>(
    format: ImageScannerFormat,
    supports: impl FnOnce(ImageScannerFormat) -> Result<bool, E>,
    set: impl FnOnce(ImageScannerFormat) -> Result<(), E>,
    colours: impl FnOnce() -> Result<bool, E>,
    set_colour: impl FnOnce() -> Result<(), E>,
) -> Result<bool, E> {
    if !supports(format)? {
        return Ok(false);
    }
    set(format)?;
    if !colours()? {
        return Ok(false);
    }
    set_colour()?;
    Ok(true)
}

fn set_format_and_colour(cfg: &IImageScannerSourceConfiguration, colour: Colour) -> windows::core::Result<Option<ImageScannerFormat>> {
    format_for(colour, |fmt| {
        attempt_format(
            fmt,
            |fmt| cfg.IsFormatSupported(fmt),
            |fmt| cfg.SetFormat(fmt),
            || cfg.IsColorModeSupported(color(colour)),
            || cfg.SetColorMode(color(colour)),
        )
    })
}

#[derive(Clone, Debug)]
pub struct WindowsScanner {
    id: String,
    /// The device a job leases, optionally shared with eSCL through `with_device_id`.
    key: String,
    /// The stable WIA device key, shared by every open of this ID even after `with_device_id`.
    handle: String,
    /// How long opening the scanner again may wait for a busy or locked refusal to clear: see [`Self::open_with_busy_wait`].
    open_wait: Duration,
}

/// Only the scanner id crosses threads between inspection, preparation and acquisition.
struct OpenDevice {
    device: ImageScanner,
}

#[non_exhaustive]
pub struct WindowsScan {
    pub files: Vec<(String, Vec<u8>)>,
    pub warning: Option<String>,
    pub pdf: bool,
    pub dpi: f64,
    /// Windows.Devices.Scanners has no deskew setting, so a feeder scan reports [`Deskew::Unavailable`]; a
    /// scanner's TWAIN driver may offer it ([`crate::twain`]).
    pub deskew: Deskew,
    /// The source the pages came from: for an automatic source, the feeder (one side or both) or the glass it
    /// turned to.
    pub source: Source,
    /// The outcome of a stop requested during acquisition, even when pages survived.
    pub stop: Option<StopOutcome>,
    /// Windows' error code (an HRESULT) for the failure the warning reports, when Windows gave one, even when pages
    /// survived. See [`ScanError::windows_code`].
    pub windows_code: Option<i32>,
    /// The kind of the first failure, which a scan with no file reports.
    failure: Option<ErrorKind>,
    /// Whether a page is kept on Windows' count of completed files alone, with no list naming it: see [`COUNTED`].
    counted: bool,
    /// The completed files a stop held that no read had given by the end of the stop, under the names the scan
    /// keeps files by. A later read may still give one: see [`UNREAD`].
    unread: Vec<String>,
}

/// Every profile the probes of a scanner's sources gave. With none, the first probe's fault, if one failed, is the
/// answer (`Some`), so a fault is not taken for a scanner that supports nothing (`None`).
fn surviving<T, E>(probes: impl IntoIterator<Item = Result<Vec<T>, E>>) -> Result<Vec<T>, Option<E>> {
    let mut profiles = Vec::new();
    let mut fault = None;
    for probe in probes {
        match probe {
            Ok(found) => profiles.extend(found),
            Err(error) => {
                fault.get_or_insert(error);
            }
        }
    }
    if profiles.is_empty() { Err(fault) } else { Ok(profiles) }
}

/// Why waiting for Windows to open a scanner stops, if it does: the caller's cancel, or the deadline passing.
fn opening_stop(cancelled: bool, now: Instant, deadline: Instant) -> Option<ScanError> {
    if cancelled {
        Some(ScanError::cancelled())
    } else if now >= deadline {
        Some(ScanError::new(ErrorKind::Offline, "Windows timed out opening the selected scanner."))
    } else {
        None
    }
}

impl WindowsScanner {
    /// Open the scanner `id`, which [`Self::open_with_busy_wait`] opens with the default wait of 30 seconds.
    pub fn open(id: &str, name: &str) -> Result<(Self, Capabilities), ScanError> {
        Self::open_until(id, name, || false)
    }

    /// Open the scanner `id`, as [`Self::open`] does, but stop with `Cancelled` once `cancelled` returns true. The
    /// open waits as [`Self::open_with_busy_wait`] does, with its default wait.
    pub fn open_until(id: &str, name: &str, cancelled: impl Fn() -> bool) -> Result<(Self, Capabilities), ScanError> {
        Self::open_with_busy_wait(id, name, DEFAULT_OPEN_BUSY_WAIT, cancelled)
    }

    /// Open the scanner `id` and read its capabilities, waiting up to `wait` for a refusal that Windows says is busy
    /// or locked to clear: a device still finishing a cancelled job refuses that way for a few seconds. Such a refusal
    /// is tried again after a pause that grows from 250 ms to 2 s. The wait is one budget, counted from before the
    /// first attempt; each attempt's own opening limit of 10 seconds is cut to the budget left, and no attempt starts
    /// once the budget is spent. A zero `wait` makes one ordinary attempt and no retry, and a `wait` over
    /// 10 minutes is taken as 10 minutes. The scanner returned keeps
    /// `wait` for [`Self::prepare`] and acquisition, which reopen it.
    ///
    /// Only the opening is retried, and only for WIA's busy and device-locked codes, and only when the open operation
    /// had not started or had already ended. These are final, with no second attempt: a failure while Windows' status
    /// is read, since the operation may still run; a scanner warming up (WIA's warming-up code); any other refusal.
    /// A refusal of the scanner's settings held in this process is final too, as it is before any open. The capability
    /// probes are not retried: they write settings and put them back, so an interrupted probe may leave one changed. A
    /// probe's busy refusal names the stage it came from.
    ///
    /// `cancelled` is checked before each attempt, during each pause (at least every 50 ms) and after an open that
    /// just succeeded, so the call returns `Cancelled` promptly. Cancellation and the timeout are cooperative: a
    /// driver call that cannot be interrupted is not a hard wall-clock limit. When the budget runs out while an attempt
    /// is pending, that attempt is cancelled, and the answer is the last busy refusal with the time waited, or the
    /// opening timeout when no busy refusal came first. An exhausted busy wait is never reported as `Resting` or
    /// `Offline`, and it does not touch the device's rest: a rest protects jobs, and this open sends none.
    pub fn open_with_busy_wait(id: &str, name: &str, wait: Duration, cancelled: impl Fn() -> bool) -> Result<(Self, Capabilities), ScanError> {
        let wait = wait.min(guard::MAX_BUSY_WAIT);
        let scanner = Self { id: id.to_owned(), key: format!("windows:{id}"), handle: format!("windows:{id}"), open_wait: wait };
        let _hold = settings_hold(&scanner.key, &scanner.handle)?;
        let device = OpenDevice::open_within(id, wait, &cancelled)?;
        let mut probes = Vec::new();
        for mode in [Source::Glass, Source::Feeder, Source::Duplex] {
            if cancelled() {
                break;
            }
            probes.push(device.profiles(mode, &cancelled));
        }
        if cancelled() {
            return Err(ScanError::cancelled());
        }
        let profiles = surviving(probes).map_err(|fault| match fault {
            // A driver fault, such as the device being busy with another program's job, is no proof it supports nothing.
            Some(fault) => describe(&fault).at_stage(PROBING),
            None => ScanError::new(ErrorKind::Unsupported, "The Windows scanner driver did not offer a supported image format and scan area."),
        })?;
        Ok((scanner, Capabilities { model: name.to_owned(), profiles }))
    }

    /// Give the scanner the wait that [`Self::prepare`] and acquisition use to reopen it when it is busy or locked:
    /// see [`Self::open_with_busy_wait`]. Zero makes those reopens one attempt each, with no retry.
    pub fn with_open_busy_wait(mut self, wait: Duration) -> Self {
        self.open_wait = wait.min(guard::MAX_BUSY_WAIT);
        self
    }
}

/// The longest one open attempt may wait: the opening limit, cut to the budget left when that is shorter.
fn attempt_limit(budget: Option<Duration>) -> Duration {
    budget.map_or(OPEN_LIMIT, |left| left.min(OPEN_LIMIT))
}

/// Whether `error` is a refusal to open that another try may get past: WIA's busy and device-locked codes only. A
/// scanner warming up, and every other code, is final.
fn busy_refusal(error: &windows::core::Error) -> bool {
    use windows::Win32::Devices::ImageAcquisition::{WIA_ERROR_BUSY, WIA_ERROR_DEVICE_LOCKED};
    matches!(error.code(), WIA_ERROR_BUSY | WIA_ERROR_DEVICE_LOCKED)
}

/// An open attempt's refusal, named as an opening one, and retried only when [`busy_refusal`] says so.
fn refused_opening<T>(error: &windows::core::Error) -> Attempt<T> {
    let described = describe(error).at_stage(OPENING);
    if busy_refusal(error) { Attempt::Busy(described) } else { Attempt::Final(described) }
}

/// How an open attempt that [`await_start`] stopped is classed. `stopped_by` is the kind of the reason it stopped
/// with, or `None` when reading the operation's status failed, so the operation may still be running and no second
/// attempt is made. A timeout that the budget imposed (the budget left when the attempt began was no more than one
/// attempt's limit, so the attempt's deadline was the shared deadline) is [`Attempt::Expired`], so the last busy
/// refusal stands; a timeout at the attempt's own limit with budget still left, and a cancel, are final.
fn stopped_attempt<T>(stopped_by: Option<ErrorKind>, budget: Option<Duration>, error: ScanError) -> Attempt<T> {
    match stopped_by {
        Some(ErrorKind::Offline) if budget.is_some_and(|left| left <= OPEN_LIMIT) => Attempt::Expired(error),
        Some(_) => Attempt::Final(error),
        None => Attempt::Final(error.at_stage(OPENING)),
    }
}

/// Whether an open operation may still be started at `now`, rechecked immediately before it is started, after the
/// setup that precedes it: setup can spend the time the guard checked. At or after the shared deadline the attempt
/// is [`Attempt::Expired`] and the operation is not started; at or after the attempt's own `deadline` with budget
/// left it is final, as a timeout at that limit is. `None` means start it.
fn start_gate<T>(now: Instant, shared: Option<Instant>, deadline: Instant, budget: Option<Duration>) -> Option<Attempt<T>> {
    if now < deadline {
        return None;
    }
    let timeout = ScanError::new(ErrorKind::Offline, "Windows timed out opening the selected scanner.");
    Some(if shared.is_some_and(|shared| now >= shared) {
        Attempt::Expired(timeout)
    } else {
        stopped_attempt(Some(ErrorKind::Offline), budget, timeout)
    })
}

impl OpenDevice {
    /// Open the device `id`, trying again for a busy or locked refusal within `wait`: see [`WindowsScanner::open_with_busy_wait`].
    fn open_within(id: &str, wait: Duration, cancelled: &dyn Fn() -> bool) -> Result<Self, ScanError> {
        let expired = ScanError::new(ErrorKind::Offline, "Windows timed out opening the selected scanner.");
        guard::retry_busy(wait, expired, cancelled, &Instant::now, &std::thread::sleep, |deadline| Self::open_attempt(id, cancelled, deadline))
    }

    /// One attempt at opening the device, given the wait's shared deadline when there is one. Its operation is
    /// cancelled if it is still pending at that deadline, which makes the attempt [`Attempt::Expired`].
    fn open_attempt(id: &str, cancelled: &dyn Fn() -> bool, shared: Option<Instant>) -> Attempt<Self> {
        // The attempt's deadline is taken first, so the calls that start the operation count against the budget too:
        // the earlier of the shared deadline and one attempt's own limit from now.
        let began = Instant::now();
        let budget = shared.map(|deadline| deadline.saturating_duration_since(began));
        let deadline = began + attempt_limit(budget);
        if let Err(error) = runtime() {
            return Attempt::Final(describe(&error).at_stage(OPENING));
        }
        // Setup may have spent the budget the guard checked: never start the operation at or after its deadline.
        if let Some(stopped) = start_gate(Instant::now(), shared, deadline, budget) {
            return stopped;
        }
        // A refusal to start the operation means it never started, so another try cannot open the device twice.
        let op = match ImageScanner::FromIdAsync(&HSTRING::from(id)) {
            Ok(op) => op,
            Err(error) => return refused_opening(&error),
        };
        let stopped_by = Cell::new(None);
        let started = await_start(
            || op.Status(),
            || {
                let stop = opening_stop(cancelled(), Instant::now(), deadline);
                stopped_by.set(stop.as_ref().map(ScanError::kind));
                stop
            },
            || {
                let _ = op.Cancel();
            },
            || poll_pause(deadline, Instant::now()),
        );
        if let Err(error) = started {
            return stopped_attempt(stopped_by.get(), budget, error);
        }
        // The operation has ended, so a busy refusal to get its result is final for this operation and may be tried again.
        match op.GetResults() {
            Ok(device) => Attempt::Done(Self { device }),
            Err(error) => refused_opening(&error),
        }
    }

    fn config(&self, source: Source) -> windows::core::Result<IImageScannerSourceConfiguration> {
        match source {
            Source::Glass => self.device.FlatbedConfiguration()?.cast(),
            Source::Feeder | Source::Duplex => self.device.FeederConfiguration()?.cast(),
            Source::Auto | Source::AutoDuplex => Err(refused("Choose the glass or the feeder before configuring the Windows driver.")),
        }
    }

    fn profiles(&self, mode: Source, cancelled: &impl Fn() -> bool) -> windows::core::Result<Vec<Profile>> {
        let source = if mode == Source::Glass { ImageScannerScanSource::Flatbed } else { ImageScannerScanSource::Feeder };
        if !self.device.IsScanSourceSupported(source)? || (mode == Source::Duplex && !self.device.FeederConfiguration()?.CanScanDuplex()?) {
            return Ok(Vec::new());
        }
        if mode != Source::Glass {
            let feeder = self.device.FeederConfiguration()?;
            if feeder.CanScanDuplex()? && feeder.Duplex()? != (mode == Source::Duplex) {
                feeder.SetDuplex(mode == Source::Duplex)?;
                let result = self.source_profiles(mode, cancelled);
                feeder.SetDuplex(mode != Source::Duplex)?;
                return result;
            }
        }
        self.source_profiles(mode, cancelled)
    }

    fn source_profiles(&self, mode: Source, cancelled: &impl Fn() -> bool) -> windows::core::Result<Vec<Profile>> {
        let cfg = self.config(mode)?;
        let low = cfg.MinResolution()?;
        let high = cfg.MaxResolution()?;
        let min_dpi = low.DpiX.max(low.DpiY).ceil() as u32;
        let max_dpi = high.DpiX.min(high.DpiY).floor() as u32;
        let desired = cfg.DesiredResolution()?;
        let mut candidates = vec![min_dpi, 75, 100, 150, 200, 300, 400, 450, 600, 1200, max_dpi];
        for dpi in [Ok(desired), cfg.ActualResolution(), cfg.OpticalResolution()].into_iter().flatten() {
            candidates.extend([dpi.DpiX.round() as u32, dpi.DpiY.round() as u32]);
        }
        candidates.retain(|&dpi| dpi > 0 && dpi >= min_dpi && dpi <= max_dpi);
        candidates.sort_unstable();
        candidates.dedup();
        let min = extent(cfg.MinScanArea()?);
        let areas = if mode == Source::Glass { vec![cfg.MaxScanArea()?] } else { self.feeder_area(&cfg, false)? };
        let mut profiles = Vec::new();

        let original_format = cfg.Format()?;
        let original_colour = cfg.ColorMode()?;
        // The original format and colour go back in whichever order the driver takes: a format may not go with the
        // colour a probe left, nor that colour's format with the original colour.
        let restore_format_and_colour = || {
            cfg.SetFormat(original_format)
                .and_then(|()| cfg.SetColorMode(original_colour))
                .or_else(|_| cfg.SetColorMode(original_colour).and_then(|()| cfg.SetFormat(original_format)))
        };
        // The first driver fault setting a colour or probing a resolution, the answer if no profile is offered.
        let mut fault = None;
        for colour in [Colour::Colour, Colour::Gray, Colour::Mono] {
            // A colour the driver cannot set, for either reason, is not offered.
            match set_format_and_colour(&cfg, colour) {
                Ok(Some(_)) => {}
                Ok(None) => continue,
                Err(error) => {
                    fault.get_or_insert(error);
                    continue;
                }
            }
            let mut restore_error = None;
            let resolutions = confirmed_resolutions(candidates.iter().copied().take_while(|_| !cancelled()), |dpi| {
                if restore_error.is_some() {
                    return None;
                }
                if let Err(error) = cfg.SetDesiredResolution(ImageScannerResolution { DpiX: dpi as f32, DpiY: dpi as f32 }) {
                    fault.get_or_insert(error);
                    return None;
                }
                match probe_crop(
                    || cfg.AutoCroppingMode(),
                    || cfg.IsAutoCroppingModeSupported(ImageScannerAutoCroppingMode::Disabled),
                    |mode| cfg.SetAutoCroppingMode(mode),
                ) {
                    Ok(Ok(true)) => cfg.ActualResolution().map_err(|error| fault.get_or_insert(error)).ok(),
                    Ok(Ok(false)) => None,
                    // A fault while it was asked is the answer if no setting survives, as any other fault here.
                    Ok(Err(error)) => {
                        fault.get_or_insert(error);
                        None
                    }
                    Err(error) => {
                        restore_error = Some(error);
                        None
                    }
                }
            });
            if let Some(error) = restore_error {
                restore_format_and_colour()?;
                cfg.SetDesiredResolution(desired)?;
                return Err(error);
            }
            if !resolutions.is_empty() {
                profiles.extend(area_profiles(mode, min, &areas, colour, resolutions));
            }
        }
        restore_format_and_colour()?;
        cfg.SetDesiredResolution(desired)?;
        match fault {
            Some(fault) if profiles.is_empty() => Err(fault),
            _ => Ok(profiles),
        }
    }

    /// The feeder's scan areas across supported page sizes ([`largest_area`]), with the page size and
    /// orientation restored when probing, or the largest supported size selected for a Full job.
    /// A driver that cannot report the selection supplies its current area.
    fn feeder_area(&self, cfg: &IImageScannerSourceConfiguration, apply: bool) -> windows::core::Result<Vec<Size>> {
        let feeder = self.device.FeederConfiguration()?;
        let current = cfg.MaxScanArea()?;
        let Ok((size, orientation)) = feeder.PageSize().and_then(|size| Ok((size, feeder.PageOrientation()?))) else { return Ok(vec![current]) };
        let select = |size, orientation| select_page(|| feeder.SetPageSize(size), || feeder.SetPageOrientation(orientation));
        let largest = largest_area(current, |size, orientation| feeder.IsPageSizeSupported(size, orientation), select, || cfg.MaxScanArea());
        match largest.1 {
            Some((best, orientation)) if apply => select(best, orientation)?,
            _ => select(size, orientation)?,
        }
        Ok(largest.2)
    }

    fn configure(&self, s: Settings) -> Result<(ImageScannerScanSource, ImageScannerFormat, f64), ScanError> {
        let cfg = self.config(s.source).map_err(|e| describe(&e))?;

        let configure = || -> windows::core::Result<_> {
            let source = if s.source == Source::Glass {
                ImageScannerScanSource::Flatbed
            } else {
                let feeder = self.device.FeederConfiguration()?;
                feeder_sides(s.source, || feeder.CanScanDuplex(), |both| feeder.SetDuplex(both))?;
                // Scan until the feeder is empty. A fixed sheet count could truncate a job.
                feeder.SetMaxNumberOfPages(0)?;
                // The scan area read below is the selected page size's, so a fixed paper's size is selected first.
                if s.paper == crate::Paper::Full {
                    self.feeder_area(&cfg, true)?;
                } else {
                    select_page_size(
                        s.paper,
                        |size| feeder.IsPageSizeSupported(size, PrintOrientation::Portrait),
                        |size| select_page(|| feeder.SetPageSize(size), || feeder.SetPageOrientation(PrintOrientation::Portrait)),
                    );
                }
                ImageScannerScanSource::Feeder
            };
            // A driver fault keeps its own reason; only a colour no format goes with is refused as unsupported.
            let fmt =
                set_format_and_colour(&cfg, s.colour)?.ok_or_else(|| refused("No compatible Windows scan format for the selected colour mode."))?;
            cfg.SetDesiredResolution(ImageScannerResolution { DpiX: s.dpi as f32, DpiY: s.dpi as f32 })?;
            cropping_off(
                || cfg.AutoCroppingMode(),
                || cfg.IsAutoCroppingModeSupported(ImageScannerAutoCroppingMode::Disabled),
                |mode| cfg.SetAutoCroppingMode(mode),
            )?;
            let maximum = cfg.MaxScanArea()?;
            let (width, height) =
                region_for(s.paper, maximum).ok_or_else(|| refused("The selected paper size is larger than the Windows driver's scan area."))?;
            cfg.SetSelectedScanRegion(Rect { X: 0.0, Y: 0.0, Width: width, Height: height })?;
            Ok((source, fmt, cfg.ActualResolution()?))
        };
        // A setting the driver refuses is unsupported; any other failure keeps the reason Windows gave.
        let (source, fmt, actual) = configure()
            .map_err(|e| if e.code() == refused("").code() { ScanError::new(ErrorKind::Unsupported, e.message()) } else { describe(&e) })?;
        if !matches_dpi(actual, s.dpi) {
            let message = format!("The Windows driver selected {} by {} dpi for the requested {} dpi.", actual.DpiX, actual.DpiY, s.dpi);
            return Err(ScanError::new(ErrorKind::Unsupported, message));
        }
        Ok((source, fmt, actual.DpiX as f64))
    }
}

impl WindowsScanner {
    /// Name the physical device this driver belongs to, such as a [`crate::discovery::Device`]'s `id`, so that it
    /// shares a lease and cooldown with the device's other routes in this process only. Without it the
    /// driver's device id names the device.
    pub fn with_device_id(mut self, id: &str) -> Self {
        self.key = id.to_owned();
        self
    }

    /// Configure before submitting, so another transport can supply a setting the driver refuses. This is
    /// [`Self::prepare_until`] that is never cancelled.
    pub fn prepare(&self, settings: Settings) -> Result<WindowsJob, ScanError> {
        self.prepare_until(settings, || false)
    }

    /// Reopen the scanner and configure it for `settings`, as [`Self::prepare`] does, but stop with `Cancelled` once
    /// `cancelled` returns true. The reopen waits for a busy or locked refusal as [`Self::open_with_busy_wait`] does,
    /// with this scanner's wait. The configuration is not retried: it is a set of writes, and one interrupted part way
    /// is not known to be safe to repeat. A busy refusal while configuring names that stage. `cancelled` is checked
    /// before each part of the configuration.
    ///
    /// Success means the scanner's settings are in place, not that a job may be submitted now: a later acquisition may
    /// still refuse with `Resting` or `CheckRequired`. The settings are changed under the device's hold, which an
    /// open or prepare takes even while the device rests, so it neither starts nor clears a rest.
    pub fn prepare_until(&self, settings: Settings, cancelled: impl Fn() -> bool) -> Result<WindowsJob, ScanError> {
        // Settings can affect the same physical scanner through a new handle. Exclude running jobs
        // while probing the driver. The hold ends here, not with the job returned.
        let _hold = settings_hold(&self.key, &self.handle)?;
        let device = OpenDevice::open_within(&self.id, self.open_wait, &cancelled)?;
        // Either source may scan an automatic job, so the driver must take these settings on both.
        let sources = match settings.source.feeder_part() {
            Some(feeder) => vec![feeder, Source::Glass],
            None => vec![settings.source],
        };
        for source in sources {
            if cancelled() {
                return Err(ScanError::cancelled());
            }
            device.configure(settings.with_source(source)).map_err(|e| e.at_stage(CONFIGURING))?;
        }
        Ok(WindowsJob { scanner: self.clone(), settings })
    }
}

/// Set the feeder to scan one side or both, as `source` asks: `can_duplex` says whether it can scan both and `set`
/// sets it. A feeder that cannot scan both sides is refused for a two-sided scan, rather than left to scan the fronts
/// alone with nothing said; a one-sided scan needs no switch it lacks.
fn feeder_sides(
    source: Source,
    can_duplex: impl FnOnce() -> windows::core::Result<bool>,
    set: impl FnOnce(bool) -> windows::core::Result<()>,
) -> windows::core::Result<()> {
    if can_duplex()? {
        set(source == Source::Duplex)
    } else if source == Source::Duplex {
        Err(refused("The Windows driver cannot scan both sides of the page."))
    } else {
        Ok(())
    }
}

/// Turn the driver's automatic cropping off, as the selected paper size needs: Windows ignores the selected scan
/// region while cropping is on. `mode` reads the driver's cropping, `can_disable` says whether it can be turned off and
/// `set` sets it. A driver that crops and cannot stop, or keeps cropping when told to stop, is refused rather than left
/// to scan a size nobody chose; one whose setting cannot be read back after it is turned off is taken at its word.
fn cropping_off(
    mode: impl Fn() -> windows::core::Result<ImageScannerAutoCroppingMode>,
    can_disable: impl FnOnce() -> windows::core::Result<bool>,
    set: impl FnOnce(ImageScannerAutoCroppingMode) -> windows::core::Result<()>,
) -> windows::core::Result<()> {
    const CROPS: &str = "The Windows driver crops pages automatically and cannot be told to scan the selected paper size.";
    if matches!(mode(), Ok(ImageScannerAutoCroppingMode::Disabled)) {
        return Ok(());
    }
    if !can_disable()? {
        return Err(refused(CROPS));
    }
    set(ImageScannerAutoCroppingMode::Disabled)?;
    match mode() {
        Ok(kept) if kept != ImageScannerAutoCroppingMode::Disabled => Err(refused(CROPS)),
        _ => Ok(()),
    }
}

/// Whether the driver's cropping can be turned off at the settings selected now: tried, then put back as it was.
/// `Ok(Ok(false))` is a driver that crops and cannot be told to stop. `Ok(Err(fault))` is a driver that failed while it
/// was asked, as a busy device does, which says nothing of what it supports. `Err` means its cropping could not be read
/// at first, or could not be put back.
fn probe_crop(
    read: impl Fn() -> windows::core::Result<ImageScannerAutoCroppingMode>,
    supported: impl FnOnce() -> windows::core::Result<bool>,
    set: impl Fn(ImageScannerAutoCroppingMode) -> windows::core::Result<()>,
) -> windows::core::Result<windows::core::Result<bool>> {
    let original = read()?;
    if original == ImageScannerAutoCroppingMode::Disabled {
        return Ok(Ok(true));
    }
    let changed = std::cell::Cell::new(false);
    let tried = cropping_off(read, supported, |mode| {
        set(mode)?;
        changed.set(true);
        Ok(())
    });
    if changed.get() {
        set(original)?;
    }
    Ok(match tried {
        Ok(()) => Ok(true),
        // `cropping_off`'s own refusal: the driver crops and cannot be told to stop.
        Err(error) if error.code() == refused("").code() => Ok(false),
        Err(fault) => Err(fault),
    })
}

fn confirmed_resolutions(candidates: impl Iterator<Item = u32>, mut set: impl FnMut(u32) -> Option<ImageScannerResolution>) -> Vec<u32> {
    let mut values = std::collections::BTreeSet::new();
    for dpi in candidates {
        let Some(actual) = set(dpi) else { continue };
        let delivered = actual.DpiX.round() as u32;
        if delivered > 0
            && matches_dpi(actual, delivered)
            && !values.contains(&delivered)
            && (delivered == dpi || set(delivered).is_some_and(|v| matches_dpi(v, delivered)))
        {
            values.insert(delivered);
        }
    }
    values.into_iter().collect()
}

fn matches_dpi(actual: ImageScannerResolution, dpi: u32) -> bool {
    (actual.DpiX - dpi as f32).abs() <= 0.5 && (actual.DpiY - dpi as f32).abs() <= 0.5
}

/// A prepared job. Acquisition reopens the scanner by ID and applies the validated settings
/// under the lease before submitting the job.
pub struct WindowsJob {
    scanner: WindowsScanner,
    settings: Settings,
}

fn file_counter(count: Arc<AtomicU32>) -> AsyncOperationProgressHandler<windows::Devices::Scanners::ImageScannerScanResult, u32> {
    AsyncOperationProgressHandler::new(move |_, n| {
        count.fetch_max(*n, Ordering::Release);
        Ok(())
    })
}

struct SpoolSample {
    progress: (u32, u64),
    limited: bool,
}

// Files still being written use space before Windows reports them as completed.
// Never count those files as delivered pages or read them during recovery.
fn measure_files(lengths: impl Iterator<Item = u64>, completed: u32, previous_bytes: u64) -> SpoolSample {
    let mut bytes = 0u64;
    let mut limited = completed > MOST_FILES as u32;
    for (index, length) in lengths.take(MOST_FILES + 1).enumerate() {
        bytes = bytes.saturating_add(length);
        limited |= index >= MOST_FILES || length > MOST_FILE_BYTES;
    }
    let bytes = bytes.max(previous_bytes);
    SpoolSample { progress: (completed, bytes), limited: limited || bytes > MOST_BYTES }
}

fn spool_measurement(folder: &Path, files: &AtomicU32, previous_bytes: u64) -> SpoolSample {
    let lengths =
        fs::read_dir(folder).into_iter().flatten().filter_map(Result::ok).filter_map(|f| f.metadata().ok()).filter(|m| m.is_file()).map(|m| m.len());
    measure_files(lengths, files.load(Ordering::Acquire), previous_bytes)
}

/// A job can finish before the first sample. Report the final driver count and
/// check both that count and the progress reported during transfer.
fn final_transfer(count: u32, folder: &Path, files: &AtomicU32, last_bytes: u64) -> (ScanEvent, bool) {
    let sample = spool_measurement(folder, files, last_bytes);
    (ScanEvent::WindowsTransfer { files: count, bytes: sample.progress.1 }, sample.limited || count > MOST_FILES as u32)
}

/// One part of a file name for [`completed_paths`]' order: digits compare as a number, so `Scan (2)` comes before
/// `Scan (10)`.
#[derive(Debug, PartialEq, Eq, PartialOrd, Ord)]
enum NamePart {
    Number { digits: usize, value: String },
    Text(String),
}

fn name_order(path: &Path) -> Vec<NamePart> {
    let name = path.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
    let mut parts = Vec::new();
    let mut rest = name.as_str();
    while let Some(first) = rest.chars().next() {
        let digit = first.is_ascii_digit();
        let end = rest.find(|c: char| c.is_ascii_digit() != digit).unwrap_or(rest.len());
        let (part, after) = rest.split_at(end);
        parts.push(if digit {
            let value = part.trim_start_matches('0');
            NamePart::Number { digits: value.len(), value: value.to_owned() }
        } else {
            NamePart::Text(part.to_owned())
        });
        rest = after;
    }
    parts
}

// WinRT exposes only a completed-file count before GetResults. Keep the completed files: the first `count` in
// creation order, files created at the same moment in name order. An unfinished file can already have bytes, so
// when files created at one moment straddle the count, which of them are complete is unknown, and none is kept.
// That a driver completes its files in the order it creates them is assumed, as a feeder scans one sheet after
// another: Microsoft's page for `ScanFilesToFolderAsync` does not say so, and the README says what follows if not.
fn completed_paths(folder: &Path, count: u32) -> Result<Vec<std::path::PathBuf>, String> {
    Ok(first_completed(spool_listing(folder)?, count))
}

/// A spool's files, each with the moment it was created, in the order the driver completed them.
type Listing = Vec<(std::time::SystemTime, std::path::PathBuf)>;

/// The files in the spool at `folder`, in the order the driver completed them: by creation, then by name.
fn spool_listing(folder: &Path) -> Result<Listing, String> {
    let mut entries = Vec::new();
    for entry in fs::read_dir(folder).map_err(|e| e.to_string())? {
        let entry = entry.map_err(|e| e.to_string())?;
        let meta = entry.metadata().map_err(|e| e.to_string())?;
        if meta.is_file() {
            let path = entry.path();
            entries.push((meta.created().map_err(|e| e.to_string())?, name_order(&path), path));
        }
    }
    entries.sort_unstable();
    Ok(entries.into_iter().map(|(created, _, path)| (created, path)).collect())
}

/// The first `count` files of `listing`, at most 512: the ones the driver completed. A file created at the same moment
/// as the first one not counted may be that one, so neither is taken. The limit is applied after that: it cuts files
/// that are all complete, so the ones created at the moment it falls in are kept up to it.
fn first_completed(listing: Listing, count: u32) -> Vec<std::path::PathBuf> {
    let mut keep = (count as usize).min(listing.len());
    if keep > 0 && keep < listing.len() && listing[keep - 1].0 == listing[keep].0 {
        let moment = listing[keep].0;
        keep = listing.iter().position(|(created, _)| *created == moment).unwrap_or(0);
    }
    listing.into_iter().take(keep.min(MOST_FILES)).map(|(_, path)| path).collect()
}

/// The most files a scan returns.
const MOST_FILES: usize = 512;
/// The most bytes a scan returns, and the most one of its files may hold.
const MOST_BYTES: u64 = 512 * 1024 * 1024;
const MOST_FILE_BYTES: u64 = 128 * 1024 * 1024;

/// Completed spool candidates, held by links so cancellation need not wait for a read and the files remain
/// reachable if the driver removes its names. A separate sibling folder lets an unconfirmed stop retain only
/// these links, without keeping the driver's spool or adding it to the normal cleanup queue.
struct HeldFiles {
    dir: Option<tempfile::TempDir>,
    root: std::path::PathBuf,
    identified: bool,
    names: Vec<std::ffi::OsString>,
    cleanup: Option<HeldCleanup>,
}

type HeldCleanup = Arc<std::sync::Mutex<Option<String>>>;

impl Drop for HeldFiles {
    fn drop(&mut self) {
        if let Some(dir) = self.dir.take() {
            let name = dir.path().file_name().map(|name| name.to_string_lossy().into_owned());
            if !remove_spool(dir)
                && let Some(cleanup) = &self.cleanup
            {
                *cleanup.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = name;
            }
        }
    }
}

fn hold_completed(root: &Path, completed: u32, parent: &Path, cleanup: Option<HeldCleanup>) -> Result<HeldFiles, String> {
    let paths = completed_paths(root, completed)?;
    let dir = tempfile::Builder::new().prefix("craft-recovery-").tempdir_in(parent).map_err(|e| e.to_string())?;
    let mut held = HeldFiles { root: dir.path().to_owned(), dir: Some(dir), identified: false, names: Vec::new(), cleanup };
    held.root = held.root.canonicalize().map_err(|e| e.to_string())?;
    for path in paths {
        let name = path.file_name().ok_or("A completed scan file has no name.")?.to_owned();
        fs::hard_link(&path, held.root.join(&name)).map_err(|e| e.to_string())?;
        held.names.push(name);
    }
    held.identified = held.names.len() == completed as usize;
    Ok(held)
}

fn recover_during_stop(
    root: &Path,
    before: u32,
    listed: &[std::ffi::OsString],
    total: u32,
    scan: &mut WindowsScan,
    hold_unread: Option<&mut HeldFiles>,
) -> Result<(), ScanError> {
    // A file identified before the stop counts even if it disappeared. Only bytes already
    // saved are excluded from the retry, including when the count did not advance.
    let saved: Vec<std::ffi::OsString> = scan.files.iter().map(|(name, _)| name.into()).collect();
    let more = identified_after(root, before, listed, &saved, total)?;
    let order: Vec<std::ffi::OsString> =
        listed.iter().cloned().chain(more.iter().filter_map(|path| path.file_name().map(std::ffi::OsStr::to_os_string))).collect();
    if let Some(held) = hold_unread {
        // Reuse the exact candidates the retry already selected; do not list the spool again
        // or infer which other file completed if one of these is gone.
        let _ = held.link_paths(&more);
    }
    let result = read_each(more, root, scan);
    scan.files.sort_by_key(|(name, _)| order.iter().position(|known| known.as_os_str() == std::ffi::OsStr::new(name)));
    result
}

/// Stop the job (`stop`) with its `completed` files kept in `scan`: held by `hold`'s links before the stop and read
/// after it, which keeps the stop from waiting on the reads; where links cannot be made, as on a volume without
/// hard links, read first, as the driver may remove its files once cancelled. Links whose read failed, as while the
/// driver still has a file open, can be read again once the job has stopped: they outlive the driver's own files.
/// The links are kept through the stop grace even after a successful read, so newly completed candidates can be
/// linked before handing an unconfirmed job over to its watcher.
fn stop_keeping_completed<T>(
    root: &Path,
    completed: u32,
    scan: &mut WindowsScan,
    hold: impl FnOnce(&Path, u32) -> Result<HeldFiles, String>,
    stop: impl FnOnce() -> T,
) -> (T, Result<(), ScanError>, Vec<std::ffi::OsString>, Option<HeldFiles>) {
    match hold(root, completed) {
        Ok(held) => {
            let stopped = stop();
            let names = held.names.clone();
            let read = held.read(scan);
            (stopped, read, names, Some(held))
        }
        Err(_) => {
            let mut names = Vec::new();
            let saved = completed_paths(root, completed).map_err(ScanError::from).and_then(|paths| {
                names = paths.iter().filter_map(|path| path.file_name().map(std::ffi::OsStr::to_os_string)).collect();
                read_each(paths, root, scan)
            });
            (stop(), saved, names, None)
        }
    }
}

impl HeldFiles {
    /// Hold too the completed files not held yet: those the device finished while it was being stopped. `completed`
    /// counts every completed file, held ones the driver has since removed from the spool included, so only the rest
    /// of the total is looked for among the files still there.
    fn hold_more(&mut self, spool: &Path, completed: u32) -> Result<(), String> {
        if !self.identified {
            return Err("The files completed before the stop could not all be identified.".into());
        }
        if completed as usize <= self.names.len() {
            return Ok(());
        }
        let more = completed_after(|| spool_listing(spool), &self.names, &self.names, completed)?;
        self.link_paths(&more)
    }

    fn link_paths(&mut self, paths: &[std::path::PathBuf]) -> Result<(), String> {
        let mut first = Ok(());
        for path in paths {
            if self.names.len() >= MOST_FILES {
                break;
            }
            let name = path.file_name().ok_or("A completed scan file has no name.")?.to_owned();
            if !self.names.contains(&name) {
                match fs::hard_link(path, self.root.join(&name)) {
                    Ok(()) => self.names.push(name),
                    Err(error) => first = first.and(Err(error.to_string())),
                }
            }
        }
        first
    }

    /// Read the held files into `scan`, in the spool's order, under their spool names, each on its own: see [`read_each`].
    fn read(&self, scan: &mut WindowsScan) -> Result<(), ScanError> {
        read_each(self.names.iter().map(|name| self.root.join(name)).collect(), &self.root, scan)
    }

    fn note_unread(&self, scan: &mut WindowsScan) {
        scan.unread = self.names.iter().map(|name| name.to_string_lossy().into_owned()).collect();
    }

    /// Keep the already-created links, not the spool. Count each candidate against the
    /// remaining file budget and its known bytes against the remaining data budget.
    fn retain_unread(mut self, scan: &WindowsScan) -> Option<PendingRecovery> {
        let mut candidates = 0;
        let mut pruning_failed = false;
        let used = scan.files.iter().map(|(_, data)| data.len() as u64).sum();
        let mut bytes_left = MOST_BYTES.saturating_sub(used);
        let files_left = MOST_FILES.saturating_sub(scan.files.len());
        for name in &self.names {
            let path = self.root.join(name);
            let saved = name.to_str().is_some_and(|name| scan.files.iter().any(|(kept, _)| kept == name));
            if !saved
                && candidates < files_left
                && let Some(known_bytes) = recovery_link_size(fs::symlink_metadata(&path), bytes_left.min(MOST_FILE_BYTES))
            {
                candidates += 1;
                bytes_left -= known_bytes;
            } else if let Err(error) = fs::remove_file(&path)
                && error.kind() != std::io::ErrorKind::NotFound
            {
                pruning_failed = true;
            }
        }
        if candidates == 0 {
            return None;
        }
        // Do not register these links with the failed-cleanup retry list. They outlive this
        // process and are removed only after the caller has dealt with the recovery.
        self.dir.take().map(|dir| PendingRecovery { path: dir.keep(), candidates, pruning_failed })
    }
}

struct PendingRecovery {
    path: std::path::PathBuf,
    candidates: usize,
    pruning_failed: bool,
}

fn recovery_link_size(metadata: std::io::Result<fs::Metadata>, limit: u64) -> Option<u64> {
    match metadata {
        Ok(meta) => (meta.is_file() && meta.len() <= limit).then_some(meta.len()),
        // An I/O error does not prove a link was lost, and tells us nothing about its size.
        Err(error) => (error.kind() != std::io::ErrorKind::NotFound).then_some(0),
    }
}

fn report_pending_recovery(scan: &mut WindowsScan, held: Option<HeldFiles>, total: u32, spool: &Path) {
    if let Some(held) = held {
        held.note_unread(scan);
        if let Some(pending) = held.retain_unread(scan)
            && let (Some(recovery), Some(spool)) = (pending.path.file_name(), spool.file_name())
        {
            scan.warn(&format!(
                "Unread scan candidates may remain in {} under the selected scan directory. Once windows_scan::scan_folder_in_use says {} is no longer in use, check those files and delete the recovery folder when done. It may contain scanned documents.",
                recovery.to_string_lossy(),
                spool.to_string_lossy(),
            ));
            if pending.pruning_failed {
                scan.warn(
                    "Some unwanted links could not be removed. The recovery folder can include pages already returned or over the scan limits.",
                );
            }
            if total as usize > scan.files.len() + pending.candidates {
                scan.warn("Not every unread page could be retained within the scan limits.");
            }
            return;
        }
    }
    if (total as usize) > scan.files.len() {
        scan.warn("No recoverable link was retained for the scan pages that could not be read.");
    }
}

fn identified_after(
    root: &Path,
    before: u32,
    listed: &[std::ffi::OsString],
    saved: &[std::ffi::OsString],
    total: u32,
) -> Result<Vec<std::path::PathBuf>, String> {
    if listed.len() != before as usize {
        return Err("The files completed before the stop could not all be identified.".into());
    }
    if total <= before {
        // With no new completions only those exact names are candidates. A later file can
        // have the same timestamp as one of them and cannot take its place.
        let mut retry = Vec::new();
        for name in listed.iter().filter(|name| !saved.contains(name)) {
            let path = root.join(name);
            if path.try_exists().map_err(|e| e.to_string())? {
                retry.push(path);
            }
        }
        return Ok(retry);
    }
    completed_after(|| spool_listing(root), listed, saved, total)
}

/// The completed files in the spool beyond those already kept (`kept`, saved or held): `completed` counts every
/// completed file, ones the driver has since removed from the spool included, so only the rest of the total is looked
/// for among the files still there. `counted` names the files already known to be completed, kept or not: each takes
/// its share of the total whether or not it is still there, and stays completed whatever else was created at its
/// moment, so only the other files are told apart by the count, among themselves. The spool is listed once (`list`),
/// so a file the driver removes meanwhile is either counted as gone or still listed, never both.
fn completed_after(
    mut list: impl FnMut() -> Result<Listing, String>,
    counted: &[std::ffi::OsString],
    kept: &[std::ffi::OsString],
    completed: u32,
) -> Result<Vec<std::path::PathBuf>, String> {
    let listing = list()?;
    let named = |path: &Path, names: &[std::ffi::OsString]| path.file_name().is_some_and(|name| names.iter().any(|known| known == name));
    let others: Listing = listing.iter().filter(|(_, path)| !named(path, counted)).cloned().collect();
    let more = first_completed(others, completed.saturating_sub(u32::try_from(counted.len()).unwrap_or(u32::MAX)));
    let paths = listing.into_iter().map(|(_, path)| path).filter(|path| named(path, counted) || more.contains(path));
    Ok(paths.filter(|path| path.file_name().is_none() || !named(path, kept)).collect())
}

/// Read `paths` one at a time after the files already kept: a file that cannot be read is left out, so the files after
/// it are still read, within the same limits. A file already kept is not read again and takes no other place; once
/// [`MOST_FILES`] are kept, no other is. The first failure is returned once every file was tried.
fn read_each(paths: Vec<std::path::PathBuf>, root: &Path, scan: &mut WindowsScan) -> Result<(), ScanError> {
    let mut names: std::collections::HashSet<String> = scan.files.iter().map(|(name, _)| name.clone()).collect();
    let mut used: u64 = scan.files.iter().map(|(_, data)| data.len() as u64).sum();
    let mut first = Ok(());
    for path in paths {
        let read = (|| {
            if path.file_name().and_then(|name| name.to_str()).is_some_and(|name| names.contains(name)) {
                return Ok(());
            }
            if scan.files.len() >= MOST_FILES {
                return Err(ScanError::new(ErrorKind::Limit, "The scan reached the file limit."));
            }
            let path = path.canonicalize().map_err(|e| e.to_string())?;
            if path.parent() != Some(root) {
                return Err("Windows returned a scan outside its job folder.".into());
            }
            let limit = MOST_BYTES.saturating_sub(used).min(MOST_FILE_BYTES);
            let data = read_bounded(&path, limit)?;
            used += data.len() as u64;
            let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
            names.insert(name.clone());
            scan.files.push((name, data));
            scan.counted = true;
            Ok(())
        })();
        if let Err(error) = read {
            first = first.and(Err(error));
        }
    }
    first
}

/// Read the file at `path`, at most `limit` bytes. It is opened as itself: a link put in its place since its path
/// was checked is refused, not followed, so a scan folder another program can write into cannot hand the scan a
/// file from elsewhere.
fn read_bounded(path: &Path, limit: u64) -> Result<Vec<u8>, ScanError> {
    use std::os::windows::fs::OpenOptionsExt;
    let file = fs::OpenOptions::new().read(true).custom_flags(FILE_FLAG_OPEN_REPARSE_POINT).open(path).map_err(|e| e.to_string())?;
    let meta = file.metadata().map_err(|e| e.to_string())?;
    if meta.file_type().is_symlink() {
        return Err("Windows returned a scan outside its job folder.".into());
    }
    read_limited(Some(meta.len()), file, limit)
}

fn read_limited(length: Option<u64>, file: impl Read, limit: u64) -> Result<Vec<u8>, ScanError> {
    if length.is_some_and(|size| size > limit) {
        return Err(ScanError::new(ErrorKind::Limit, "The scan reached the data limit."));
    }
    let mut data = Vec::new();
    file.take(limit + 1).read_to_end(&mut data).map_err(|e| e.to_string())?;
    if data.len() as u64 > limit {
        return Err(ScanError::new(ErrorKind::Limit, "The scan reached the data limit."));
    }
    Ok(data)
}

fn read_files(paths: impl IntoIterator<Item = Result<std::path::PathBuf, ScanError>>, root: &Path, scan: &mut WindowsScan) -> Result<(), ScanError> {
    let order: Vec<_> = scan.files.iter().map(|(name, _)| name.clone()).collect();
    let mut remaining = MOST_BYTES - scan.files.iter().map(|(_, data)| data.len() as u64).sum::<u64>();
    let mut saved: std::collections::BTreeMap<_, _> = std::mem::take(&mut scan.files).into_iter().collect();
    let mut result: Result<(), ScanError> = Ok(());
    // A saved page the list named could not be read again, so its bytes are still those saved at the stop.
    let mut unread = false;
    // The saved pages whose file could not be read again, each with where it is kept and why: they are tried once
    // more after the list, with the room the other pages left.
    let mut again = Vec::new();
    let mut seen_names = std::collections::HashSet::new();
    for path in paths {
        let read = (|| -> Result<(), ScanError> {
            let path = path?;
            if !seen_names.insert(path.clone()) {
                return Ok(());
            }
            // The list names a page saved before the stop, so its file is complete now: it is read again where the
            // driver left it, as the bytes saved at the stop may be of a file the driver had not finished. They take
            // the saved bytes' place whatever becomes of the rest of the list: the spool is removed afterwards, and
            // the complete file with it. The driver can remove a completed spool file after Cancel: the saved bytes
            // are then all there is, and the list has not confirmed them.
            if !saved.is_empty()
                && path.parent().and_then(|p| p.canonicalize().ok()).as_deref() == Some(root)
                && let Some((name, data)) = path.file_name().and_then(|n| n.to_str()).and_then(|n| saved.remove_entry(n))
            {
                let room = remaining + data.len() as u64;
                match read_bounded(&path, room.min(MOST_FILE_BYTES)) {
                    Ok(fresh) => {
                        remaining = room - fresh.len() as u64;
                        scan.files.push((name, fresh));
                    }
                    Err(error) => {
                        again.push((scan.files.len(), path, error));
                        scan.files.push((name, data));
                    }
                }
                return Ok(());
            }
            if scan.files.len() + saved.len() >= MOST_FILES {
                return Err(ScanError::new(ErrorKind::Limit, "The scan reached the file limit."));
            }
            let path = path.canonicalize().map_err(|e| e.to_string())?;
            if path.parent() != Some(root) {
                return Err("Windows returned a scan outside its job folder.".into());
            }
            let limit = remaining.min(MOST_FILE_BYTES);
            let data = read_bounded(&path, limit)?;
            remaining -= data.len() as u64;
            scan.files.push((path.file_name().unwrap_or_default().to_string_lossy().into_owned(), data));
            Ok(())
        })();
        result = result.and(read);
    }
    for (index, path, error) in again {
        let Some((_, data)) = scan.files.get_mut(index) else { continue };
        let room = remaining + data.len() as u64;
        match read_bounded(&path, room.min(MOST_FILE_BYTES)) {
            Ok(fresh) => {
                remaining = room - fresh.len() as u64;
                *data = fresh;
            }
            Err(_) => {
                unread = true;
                // Only a file the driver removed leaves the saved bytes as all there is. One still there that could
                // not be read, or that cannot be looked at, is the list's failure: the saved bytes stay, and the
                // list clears no stop.
                if !fs::symlink_metadata(&path).is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound) {
                    result = result.and(Err(error));
                }
            }
        }
    }
    if result.is_err() {
        // A partially readable list keeps everything already safe. The files it reached were each read in full within
        // the limits, and the list sets their order, each once.
        let mut seen = std::collections::HashSet::new();
        scan.files.retain(|(name, _)| seen.insert(name.clone()));
    }
    let left_out = !saved.is_empty();
    // A list that leaves out a page saved before the stop, read in full or only in part, does not take the page away
    // or move it: each goes back after the last kept page the snapshot had before it, or first.
    for (index, name) in order.iter().enumerate() {
        if let Some(data) = saved.remove(name) {
            let earlier = &order[..index];
            let at = scan.files.iter().rposition(|(other, _)| earlier.contains(other)).map_or(0, |last| last + 1);
            scan.files.insert(at, (name.clone(), data));
        }
    }
    if result.is_ok() && left_out {
        // The list is then not the whole scan, which the caller is told, so it clears no stop on the list's word.
        return Err("Windows' list of the scan's files left out a page saved before the scan stopped.".into());
    }
    if result.is_ok() && !unread {
        // The list named every page kept so far and each was read from the file it names, so none rests on the
        // count alone any more.
        scan.counted = false;
    }
    result
}

/// Said of a scan that keeps a page on Windows' count of completed files alone. The count names no file, so the pages
/// kept are the first ones created, and that those are the completed ones is assumed (see `completed_paths`).
const COUNTED: &str = "Windows counted the completed pages without naming them, so the pages kept are the first files the scanner created: check that each page is whole.";

/// Said of a stopped scan when a page Windows counted as completed could not be read by the time the scan returned
/// ([`WindowsScan::finish`]).
const UNREAD: &str = "A page the scanner completed could not be read before the scan returned, and is not among its pages.";

/// How many of the scan folder's files are taken as completed when the final list could not be read in full: the
/// larger of the list's count (`listed`) and the count Windows reported during the scan (`reported`), as a job can
/// end before the first report, and a list can leave out a file the driver removed. An entry Windows could not name
/// (`unnamed`) is one of them only for a job that completed: every file in its folder is then a finished one. After a
/// stop or a failure the folder may hold a file the driver had not finished, which would take the place of an
/// unnamed entry whose own file is gone, so those entries are given no place.
///
/// That a completed job leaves only finished files is what completing means here, but Windows documents no promise
/// of it. So a file taken for an unnamed entry is never returned as a confirmed page: like every file kept on the
/// count alone, it makes the scan say [`COUNTED`], which tells the caller to check that each page is whole.
fn recoverable(listed: u32, reported: u32, unnamed: u32, completed: bool) -> u32 {
    let total = listed.max(reported);
    if completed { total } else { total.saturating_sub(unnamed) }
}

impl WindowsScan {
    /// The driver's file list could not be read in full. With nothing read before it, that is the scan's error, so
    /// the caller learns its kind (the limit it hit, a busy device) unless an earlier failure is the scan's own;
    /// otherwise the pages already read are kept, with the reason as a warning, and Windows' code for it unless an
    /// earlier failure is the scan's own.
    fn listing_failed(&mut self, error: &ScanError) {
        if self.files.is_empty() {
            self.fail(error);
        } else {
            if self.failure.is_none() && self.windows_code.is_none() {
                self.windows_code = error.windows_code();
            }
            self.warn(error.message());
        }
    }

    /// The final list could not name one of its files (`error`), which may still be complete in the spool at `root`:
    /// the spool's `completed` files not kept yet are read too, as when the whole list is unavailable. `completed`
    /// counts every completed file, so the kept ones the driver has since removed are taken off before the rest are
    /// looked for. The pages the list named keep the list's order: each recovered file goes before the first of them
    /// that the spool lists after it, or last. The list's failure is the warning, and a recovery that failed is said
    /// too. `named` are the files the list did name: each is a completed one whether or not it could be read, so one
    /// of them that is gone leaves no place among the completed files for a file the driver had not finished.
    fn keep_unlisted(&mut self, root: &Path, completed: u32, error: &ScanError, named: &[std::ffi::OsString]) {
        let recovery = self.read_unkept(root, completed, named);
        self.listing_failed(error);
        if let Err(detail) = recovery {
            self.warn(detail.message());
        }
    }

    /// Read the spool's `completed` files not kept yet, each put before the first kept file the spool lists after it,
    /// or last.
    fn read_unkept(&mut self, root: &Path, completed: u32, named: &[std::ffi::OsString]) -> Result<(), ScanError> {
        let kept: Vec<std::ffi::OsString> = self.files.iter().map(|(name, _)| name.into()).collect();
        let mut counted = kept.clone();
        counted.extend(named.iter().filter(|name| !kept.contains(name)).cloned());
        let listing = spool_listing(root)?;
        let order: Vec<_> = listing.iter().filter_map(|(_, path)| path.file_name().map(std::ffi::OsStr::to_os_string)).collect();
        let place = |name: &str| order.iter().position(|known| known.as_os_str() == std::ffi::OsStr::new(name));
        let more = completed_after(|| Ok(listing.clone()), &counted, &kept, completed)?;
        let read = read_each(more, root, self);
        for (name, data) in self.files.split_off(kept.len()) {
            let position = place(&name);
            let after = |(other, _): &(String, Vec<u8>)| position.is_some() && place(other) > position;
            let at = self.files.iter().position(after).unwrap_or(self.files.len());
            self.files.insert(at, (name, data));
        }
        read
    }

    fn fail(&mut self, error: &ScanError) {
        if self.failure.is_none() {
            self.windows_code = error.windows_code();
        }
        self.failure.get_or_insert(error.kind());
        self.warn(error.message());
    }

    fn warn(&mut self, message: &str) {
        if let Some(warning) = &mut self.warning {
            warning.push(' ');
            warning.push_str(message);
        } else {
            self.warning = Some(message.to_owned());
        }
    }

    fn all_files_arrived(&self, names: &[String]) -> bool {
        let mut pending: std::collections::BTreeSet<_> = names.iter().collect();
        self.files.len() == names.len() && self.files.iter().all(|(name, _)| pending.remove(name))
    }

    /// A job that completed without a file. Windows reports an empty feeder this way, not as an error, so a clean
    /// feeder job with nothing delivered is `FeederEmpty`, which lets an automatic scan turn to the glass. A glass job,
    /// or one that already failed (a cancellation included), keeps its own error. A job whose progress reported
    /// `transferred` files lost them: it found paper, so that is the error, and no glass scan follows.
    fn nothing_delivered(&mut self, transferred: u32) {
        if transferred > 0 {
            let plural = if transferred == 1 { "" } else { "s" };
            self.fail(&ScanError::new(ErrorKind::Other, format!("Windows reported {transferred} transferred file{plural}, but returned none.")));
        } else if self.failure.is_none() && matches!(self.source, Source::Feeder | Source::Duplex) {
            self.failure = Some(ErrorKind::FeederEmpty);
            self.warning.get_or_insert_with(|| "The feeder is empty. Load the pages and scan again.".into());
        }
    }

    /// The final list, read in full, named fewer files than the `transferred` ones Windows counted as completed, or
    /// none: those still in the spool at `root` and not kept yet are read before the spool is removed, as when the
    /// list cannot be read, each in its place among the pages the list named. A counted file the driver has removed
    /// is not there to read, and that alone is said of no scan. Returns whether anything was said: the warning says
    /// where the pages came from, and a recovery that failed is said too.
    fn keep_unreturned(&mut self, root: &Path, transferred: u32) -> bool {
        let kept = self.files.len();
        if transferred as usize <= kept {
            return false;
        }
        let recovery = self.read_unkept(root, transferred, &[]);
        let read = self.files.len() > kept;
        if read {
            self.warn("Windows' list of the scan's files left out completed pages: they were read from the scan folder.");
        }
        if let Err(detail) = &recovery {
            self.warn(detail.message());
        }
        read || recovery.is_err()
    }

    /// Keep the `completed` pages already in the spool at `root`, with `error` as the scan's reason and warning.
    fn keep_completed(&mut self, root: &Path, completed: u32, error: &ScanError) {
        let recovery = completed_paths(root, completed).map_err(ScanError::from).and_then(|paths| read_each(paths, root, self));
        self.failed_with(error, recovery);
    }

    /// The scan failed with `error`, keeping what `recovery` saved; a recovery that failed is said too.
    fn failed_with(&mut self, error: &ScanError, recovery: Result<(), ScanError>) {
        self.failure = Some(error.kind());
        self.windows_code = error.windows_code();
        self.warning = Some(match recovery {
            Ok(()) => error.to_string(),
            Err(detail) => crate::error::joined(error.message(), detail.message()),
        });
    }

    /// Windows could not give the job's final file list (`error`). A scan nothing has explained yet keeps the completed
    /// pages still in the spool (`keep`), with that error as its reason. One a stop already explains keeps that; if the
    /// job ended in Windows' own error (`status`), its reason and code are kept too, so a jam during a stop is still
    /// reported as a jam. A stop Windows confirmed as cancelled stays a cancel.
    fn results_unavailable(&mut self, status: AsyncStatus, error: &ScanError, keep: impl FnOnce(&mut Self, &ScanError)) {
        if self.warning.is_none() {
            keep(self, error);
            return;
        }
        if status != AsyncStatus::Error {
            return;
        }
        if self.windows_code.is_none() {
            self.windows_code = error.windows_code();
        }
        // The stop's failure stands in for a cancel Windows did not confirm: its own reason is the better answer.
        if self.stop == Some(StopOutcome::Failed) && self.failure == Some(ErrorKind::Other) {
            self.failure = Some(error.kind());
        }
        self.warn(error.message());
    }

    fn record_stop(&mut self, status: Option<AsyncStatus>) {
        let outcome = match status {
            Some(AsyncStatus::Canceled) => StopOutcome::Cancelled,
            Some(AsyncStatus::Completed) => StopOutcome::Completed,
            Some(AsyncStatus::Error) => StopOutcome::Failed,
            _ => StopOutcome::Unconfirmed,
        };
        self.stop = Some(outcome);
        if outcome != StopOutcome::Cancelled && self.failure == Some(ErrorKind::Cancelled) {
            self.failure = Some(if outcome == StopOutcome::Unconfirmed { ErrorKind::Busy } else { ErrorKind::Other });
        }
        match outcome {
            StopOutcome::Unconfirmed => self.warn("Windows did not confirm that the scanner stopped in time."),
            StopOutcome::Failed => self.warn("Windows reported an error instead of confirming cancellation."),
            StopOutcome::Completed => self.warn("Windows finished the scan despite the stop request."),
            StopOutcome::Cancelled => self.warn("Windows reported the scan cancelled."),
        }
    }

    fn finish(mut self) -> Result<Self, ScanError> {
        if self.unread.iter().any(|name| !self.files.iter().any(|(kept, _)| kept == name)) {
            self.warn(UNREAD);
        }
        if self.files.is_empty() {
            let message = self.warning.unwrap_or_else(|| "Windows returned no scanned files. Check the selected source and the feeder.".into());
            Err(ScanError::new(self.failure.unwrap_or(ErrorKind::Other), message)
                .with_stop(self.source, self.stop)
                .with_windows_code(self.windows_code))
        } else {
            if self.counted {
                self.warn(COUNTED);
            }
            Ok(self)
        }
    }
}

/// Windows lost track of a running job (its status call failed). `stop` stops the device first, so it does not go on
/// scanning for nobody; the pages it completed are then kept, with the reason as the warning, as after any other
/// failure once pages have arrived. The completed files are held before the stop (`hold`), or read before it where
/// links cannot be made, and `completed` is read again after it, so a file the device finished meanwhile is kept too.
/// `stop` returns the terminal Windows status. If it is unavailable, `unconfirmed` hands the spool and the
/// device to the job's completion, as after a cancel whose stop was not confirmed.
fn recover_lost(
    mut scan: WindowsScan,
    root: &Path,
    hold: impl FnOnce(&Path, u32) -> Result<HeldFiles, String>,
    completed: impl Fn() -> u32,
    error: &windows::core::Error,
    stop: impl FnOnce() -> Option<AsyncStatus>,
    unconfirmed: impl FnOnce(&mut WindowsScan, Option<HeldFiles>, u32),
) -> WindowsScan {
    // The completed files are held before the stop, as the driver may remove its files once cancelled; where links
    // cannot be made, they are read before it, as on the ordinary stop (`stop_keeping_completed`).
    // The names of the files listed as completed before the stop, whether or not they could be read: they count
    // toward the completed total when the files the stop completed are chosen.
    let before = completed();
    let (mut held, read_first, listed) = match hold(root, before) {
        Ok(held) => (Some(held), Ok(()), Vec::new()),
        Err(_) => match completed_paths(root, before) {
            Ok(paths) => {
                let listed = paths.iter().filter_map(|path| path.file_name().map(std::ffi::OsStr::to_os_string)).collect();
                (None, read_each(paths, root, &mut scan), listed)
            }
            Err(error) => (None, Err(ScanError::from(error)), Vec::new()),
        },
    };
    let stopped = stop();
    let reason = describe(error);
    let error =
        ScanError::new(reason.kind(), format!("Windows could not start or follow the scan: {reason}")).with_windows_code(reason.windows_code());
    let total = completed();
    match &mut held {
        Some(held) => {
            let more = held.hold_more(root, total);
            let recovery = held.read(&mut scan).and_then(|()| more.map_err(ScanError::from));
            scan.failed_with(&error, recovery);
        }
        None => {
            // The pages read before the stop keep their place; those the device finished during it follow, even when
            // the read before the stop failed. Its reason is kept, and a different one from the later read is added.
            // Every file listed before the stop counts toward the completed total, but only those saved are left out
            // of the files read after it: one that could not be read then, as the driver still held it, is tried again.
            let after = recover_during_stop(root, before, &listed, total, &mut scan, None);
            let recovery = match (read_first, after) {
                (Ok(()), after) => after,
                (Err(first), Ok(())) => Err(first),
                (Err(first), Err(later)) if later.message() == first.message() => Err(first),
                (Err(first), Err(later)) => Err(ScanError::new(first.kind(), crate::error::joined(first.message(), later.message()))),
            };
            scan.failed_with(&error, recovery);
        }
    }
    scan.record_stop(stopped);
    if scan.stop == Some(StopOutcome::Unconfirmed) {
        unconfirmed(&mut scan, held, total);
    }
    scan
}

// GetResults may list files the progress callback never reported. Keep
// the status diagnostic even when all of those files can be recovered.
fn after_status_loss(scan: WindowsScan, last: (u32, u64)) -> Followed {
    if scan.stop == Some(StopOutcome::Completed) {
        Followed::Ended { status: AsyncStatus::Completed, scan, arrived_before_cancel: None, last }
    } else {
        Followed::Concluded(scan.finish())
    }
}

/// Why a running job is being stopped: the file or data limit (`over_limit`), two minutes without progress
/// (`stalled`) unless the caller also cancelled, else the caller's cancel. With it, whether a final list holding only
/// the files already delivered may still clear it (the job finished on its own as it was stopped): only a cancel may.
/// A limit or an inactivity stop is the library's own, and the caller is told of it whatever the list says.
fn stop_reason(over_limit: bool, stalled: bool, cancelled: bool) -> (ScanError, bool) {
    if over_limit {
        (ScanError::new(ErrorKind::Limit, "The scan reached the file or data limit."), false)
    } else if stalled && !cancelled {
        (ScanError::new(ErrorKind::Other, "The scanner sent nothing for two minutes. A stop was requested."), false)
    } else {
        (ScanError::new(ErrorKind::Cancelled, "Cancellation requested."), true)
    }
}

fn wait_for_stop(deadline: Instant, mut status: impl FnMut() -> windows::core::Result<AsyncStatus>) -> Option<AsyncStatus> {
    loop {
        if let Ok(state) = status()
            && job_ended(Ok(state))
        {
            return Some(state);
        }
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return None;
        }
        std::thread::sleep(remaining.min(Duration::from_millis(60)));
    }
}

/// Windows' reason for a failed scan, with the cases a user can act on said plainly. The codes are WIA's
/// (Windows Image Acquisition error codes), which the WinRT scanner API passes through.
fn describe(error: &windows::core::Error) -> ScanError {
    use windows::Win32::Devices::ImageAcquisition::{
        WIA_ERROR_BUSY, WIA_ERROR_COVER_OPEN, WIA_ERROR_DEVICE_LOCKED, WIA_ERROR_MULTI_FEED, WIA_ERROR_OFFLINE, WIA_ERROR_PAPER_EMPTY,
        WIA_ERROR_PAPER_JAM, WIA_ERROR_WARMING_UP,
    };
    let (kind, text) = match error.code() {
        WIA_ERROR_BUSY | WIA_ERROR_DEVICE_LOCKED => (ErrorKind::Busy, "The scanner is busy with another job. Let it finish before scanning again."),
        WIA_ERROR_WARMING_UP => (ErrorKind::Busy, "The scanner is warming up. Try again in a moment."),
        WIA_ERROR_PAPER_EMPTY => (ErrorKind::FeederEmpty, "The feeder is empty. Load the pages and scan again."),
        WIA_ERROR_PAPER_JAM => (ErrorKind::PaperJam, "The paper jammed. Clear the jam and scan again."),
        WIA_ERROR_MULTI_FEED => (ErrorKind::DoubleFeed, "Two sheets fed at once. Load the pages again and scan."),
        WIA_ERROR_COVER_OPEN => (ErrorKind::CoverOpen, "A cover or door on the scanner is open. Close it and scan again."),
        WIA_ERROR_OFFLINE => (ErrorKind::Offline, "The scanner is not connected or is turned off."),
        _ => return ScanError::from(error.to_string()).with_windows_code(Some(error.code().0)),
    };
    ScanError::new(kind, text).with_windows_code(Some(error.code().0))
}

/// A job Windows did not confirm as stopped: its spool folder and the device's lease, held until Windows reports the
/// job finished, so the folder outlives the driver's writes and no other job reaches the device while this one may
/// still be running. The device's rest starts when they are released.
struct Outstanding {
    folder: Option<tempfile::TempDir>,
    lease: Option<JobHold>,
}

impl Outstanding {
    /// End the job: remove its spool folder and end the device's lease, which goes whether or not the folder does.
    fn release(&mut self) {
        if let Some(dir) = self.folder.take() {
            remove_spool(dir);
        }
        if let Some(hold) = self.lease.take() {
            hold_ended(hold, false);
        }
    }
}

/// Spool folders a job's cleanup could not remove, such as one whose file the driver still held open when Windows
/// reported the job done. Each later scan tries them again first.
static LEFTOVER: std::sync::Mutex<Vec<std::path::PathBuf>> = std::sync::Mutex::new(Vec::new());
/// The most folders remembered; past it one is left where it is, under the chosen spool directory.
const MOST_LEFTOVER: usize = 64;

/// Win32 file access and sharing flags (`winnt.h`, `fileapi.h`), as `std::os::windows::fs::OpenOptionsExt` takes them.
const DELETE: u32 = 0x0001_0000;
/// Listing a directory's contents: read access, which takes part in Windows' sharing checks as reading attributes alone does not.
const FILE_LIST_DIRECTORY: u32 = 0x0001;
const FILE_SHARE_READ: u32 = 0x0001;
const FILE_SHARE_WRITE: u32 = 0x0002;
const FILE_SHARE_DELETE: u32 = 0x0004;
/// Needed to open a directory.
const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;

/// A handle on each scan folder of this process that the scan still uses, opened without letting another process
/// delete the folder: Windows closes it when this process ends, however it ends, so [`scan_folder_in_use`] can tell
/// a folder an ended process left from one a running scan still writes into.
static OWNED: std::sync::Mutex<Vec<(std::path::PathBuf, fs::File)>> = std::sync::Mutex::new(Vec::new());

/// Open the handle that marks `folder` as used by this process.
fn own(folder: &Path) -> std::io::Result<()> {
    use std::os::windows::fs::OpenOptionsExt;
    let handle = fs::OpenOptions::new()
        .access_mode(FILE_LIST_DIRECTORY)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
        .open(folder)?;
    OWNED.lock().unwrap_or_else(std::sync::PoisonError::into_inner).push((folder.to_owned(), handle));
    Ok(())
}

/// Remove `folder` and its contents, once no job can still write into it. Its handle is closed first, as it keeps the
/// folder itself from being deleted, and stays closed when the folder remains: no scan uses it any more. Only a
/// removal, or a lookup that finds the folder gone, counts as removed; a folder that cannot be looked up remains.
fn remove_owned(folder: &Path) -> bool {
    OWNED.lock().unwrap_or_else(std::sync::PoisonError::into_inner).retain(|(path, _)| path != folder);
    fs::remove_dir_all(folder).is_ok() || fs::symlink_metadata(folder).is_err_and(|error| error.kind() == std::io::ErrorKind::NotFound)
}

/// Whether a `craft-scan-` folder under the chosen directory may still be in use: a scan, in this process or another,
/// still writes into it or still holds it for a job Windows has not confirmed as stopped. The scanning process keeps a
/// handle on its folder that does not let another process delete it, and Windows closes that handle when the process
/// ends, however it ends. This asks Windows whether the folder can be opened for deletion: a folder that is gone is
/// not in use, and any other answer than yes, another program's handle or a folder this user may not delete included,
/// counts as in use. Delete a left folder only once this says no, also after a restart. A warning may name a separate
/// `craft-recovery-` folder: check the original `craft-scan-` folder with this function before using the recovery.
///
/// A no says that no process holds the folder now. It does not show that Windows will write nothing more into it.
/// WIA's own transfer interface has the scanner service write only into streams the scanning process supplies
/// ([`IWiaTransferCallback::GetNextStream`](https://learn.microsoft.com/en-us/windows/win32/wia/-wia-iwiatransfercallback-getnextstream)),
/// but Microsoft documents no such thing for `ScanFilesToFolderAsync`, which this crate uses: a folder deleted then
/// can appear again, and is deleted the same way.
pub fn scan_folder_in_use(folder: &Path) -> bool {
    use std::os::windows::fs::OpenOptionsExt;
    match fs::OpenOptions::new()
        .access_mode(DELETE)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
        .open(folder)
    {
        Ok(_) => false,
        Err(error) => error.kind() != std::io::ErrorKind::NotFound,
    }
}

/// Remove a spool folder, and remember it if it cannot be removed now: dropping the `TempDir` would not say.
fn remove_spool(dir: tempfile::TempDir) -> bool {
    let path = dir.keep();
    if !remove_owned(&path) {
        let mut left = LEFTOVER.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if left.len() < MOST_LEFTOVER && !left.contains(&path) {
            left.push(path);
        }
        return false;
    }
    true
}

/// A scan's spool folder. However the scan ends, it is removed with [`remove_spool`], so one that cannot be removed
/// is remembered for a later try instead of left without a word; a job Windows did not confirm as stopped takes it
/// instead ([`Spool::hand_over`]).
struct Spool {
    dir: Option<tempfile::TempDir>,
    path: std::path::PathBuf,
    held_cleanup: HeldCleanup,
}

impl Spool {
    fn create(parent: &Path) -> Result<Self, ScanError> {
        let dir = tempfile::Builder::new().prefix("craft-scan-").tempdir_in(parent).map_err(|e| e.to_string())?;
        // A folder this process cannot mark as its own would count as free to another instance while the scan still
        // writes into it, so the scan does not start.
        own(dir.path()).map_err(|e| format!("Could not mark the scan folder as in use ({e}), so the scan did not start."))?;
        Ok(Self::new(dir))
    }

    fn new(dir: tempfile::TempDir) -> Self {
        Self { path: dir.path().to_owned(), dir: Some(dir), held_cleanup: Arc::default() }
    }

    fn path(&self) -> &Path {
        &self.path
    }

    /// Report cleanup to the caller even if the retry list is full or a job still
    /// owns the folder. Name only the generated folder, never the user's profile.
    fn cleanup(mut self) -> Option<String> {
        let spool = (|| {
            let reason = if let Some(dir) = self.dir.take() {
                if remove_spool(dir) {
                    return None;
                }
                "Windows could not remove the scan folder."
            } else {
                "Windows may still be writing scan files. The scan data limits cannot stop those writes."
            };
            let name = self.path.file_name()?.to_string_lossy();
            Some(format!(
                "{reason} Once windows_scan::scan_folder_in_use says {name} is no longer in use, check the selected scan folder and delete {name} if it remains. It may contain scanned documents."
            ))
        })();
        let links = self.held_cleanup.lock().unwrap_or_else(std::sync::PoisonError::into_inner).take();
        let links = links.map(|name| {
            let spool = self.path.file_name().unwrap_or_default().to_string_lossy();
            format!(
                "Windows could not remove the temporary scan links in {name}. Once windows_scan::scan_folder_in_use says {spool} is no longer in use, delete {name} under the selected scan directory if it remains. It may contain scanned documents."
            )
        });
        match (spool, links) {
            (Some(spool), Some(links)) => Some(crate::error::joined(&spool, &links)),
            (spool, links) => spool.or(links),
        }
    }

    /// The folder, for a job whose end will remove it.
    fn hand_over(&mut self) -> Option<tempfile::TempDir> {
        self.dir.take()
    }
}

impl Drop for Spool {
    fn drop(&mut self) {
        if let Some(dir) = self.dir.take() {
            remove_spool(dir);
        }
    }
}

/// Try again to remove the spool folders earlier cleanups left.
fn retry_leftovers() {
    let mut left = LEFTOVER.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    left.retain(|path| !remove_owned(path));
}

/// Give a job Windows did not confirm as stopped its spool folder and the device's lease. `schedule` arranges for
/// the job's completion to release them and says whether it could; if not, `watch` takes them instead, to release
/// once it sees the job end. Either way the device is not offered another job, and its rest does not start, while
/// this one may still run.
fn hand_over(
    scan: &mut WindowsScan,
    folder: Option<tempfile::TempDir>,
    lease: &mut Option<JobHold>,
    schedule: impl FnOnce(Arc<std::sync::Mutex<Outstanding>>) -> bool,
    watch: impl FnOnce(Arc<std::sync::Mutex<Outstanding>>) -> std::io::Result<()>,
) {
    // Once the unfinished job owns the reservation, an empty tray cannot authorize
    // a glass scan. Keep the stop warning and prevent fallback before configuration.
    if scan.failure == Some(ErrorKind::FeederEmpty) {
        scan.failure = Some(ErrorKind::Busy);
    }
    let pending = Arc::new(std::sync::Mutex::new(Outstanding { folder, lease: lease.take() }));
    if !schedule(pending.clone()) {
        scan.warn("Windows could not report when the job ends, so the scanner stays reserved until it is seen to stop.");
        if let Err(e) = watch(pending) {
            scan.warn(&format!("Could not start watching the job ({e}); the next scan checks whether it has stopped."));
        }
    }
}

/// How a job's status is read, from whichever thread looks in on it.
type JobStatus = Arc<dyn Fn() -> windows::core::Result<AsyncStatus> + Send + Sync>;

/// A job Windows did not confirm as stopped and no thread could be started to watch: it keeps its spool folder and the
/// device's lease until a later scan sees it end ([`job_ended`]).
struct Unwatched {
    pending: Arc<std::sync::Mutex<Outstanding>>,
    status: JobStatus,
    keys: Vec<String>,
}

static UNWATCHED: std::sync::Mutex<Vec<Unwatched>> = std::sync::Mutex::new(Vec::new());

/// Watch `pending`'s job on a thread `builder` makes, releasing it once `status` reports the job ended. If the system
/// will not start the thread, the job is kept for [`look_in_on_unwatched`] instead, and the error says why.
/// A watch thread's work. The thread reads the job's status, so `init` makes the Windows Runtime ready first. If it
/// cannot, the job is not polled from this thread at all: it joins the unwatched jobs, for a
/// later scan to look in on from its own thread.
fn watch_with_runtime<G>(
    init: impl FnOnce() -> windows::core::Result<G>,
    pending: Arc<std::sync::Mutex<Outstanding>>,
    status: JobStatus,
    deadline: Instant,
    interval: Duration,
) {
    match init() {
        Ok(runtime) => {
            watch_until_done(pending, move || status(), interval, deadline);
            drop(runtime);
        }
        Err(_) => remember_unwatched(pending, status),
    }
}

fn watch_on(
    builder: std::thread::Builder,
    pending: Arc<std::sync::Mutex<Outstanding>>,
    status: JobStatus,
    interval: Duration,
) -> std::io::Result<()> {
    let deadline = Instant::now() + WATCH_LIMIT;
    let (watched, read) = (pending.clone(), status.clone());
    match builder.spawn(move || watch_with_runtime(runtime, watched, read, deadline, interval)) {
        Ok(_) => Ok(()),
        Err(e) => {
            remember_unwatched(pending, status);
            Err(e)
        }
    }
}

/// A job holds the physical device and, if different, its stable WIA key.
type JobHold = (guard::Lease, Option<guard::Lease>);

/// Jobs prepared before and after `with_device_id` must exclude one another, including during
/// cooldown. Take the WIA key first. Both leases start unsent so a refused lease starts no rest.
fn job_hold(key: &str, handle: &str) -> Result<JobHold, ScanError> {
    let handle = (key != handle).then(|| guard::lease(handle).map(guard::Lease::before_sending)).transpose()?;
    Ok((guard::lease(key)?.before_sending(), handle))
}

/// A job is being sent through `hold`: from here every lease in it ends as a job does.
fn hold_sent(hold: &mut JobHold) {
    hold.0.sent();
    if let Some(handle) = hold.1.as_mut() {
        handle.sent();
    }
}

/// End `hold` as its job went (`clean`), under every key it leases.
fn hold_ended(hold: JobHold, clean: bool) {
    let (lease, handle) = hold;
    lease.ended(clean);
    if let Some(handle) = handle {
        handle.ended(clean);
    }
}

/// Hold the device `key` and, when it differs, the WIA handle `handle`, while changing the handle's settings.
fn settings_hold(key: &str, handle: &str) -> Result<(guard::Hold, Option<guard::Hold>), ScanError> {
    // Match job_hold: never occupy the physical key while competing for the WIA handle.
    let handle = (key != handle).then(|| guard::hold(handle)).transpose()?;
    Ok((guard::hold(key)?, handle))
}

fn remember_unwatched(pending: Arc<std::sync::Mutex<Outstanding>>, status: JobStatus) {
    let mut keys = Vec::new();
    if let Some((device, handle)) = &pending.lock().unwrap_or_else(std::sync::PoisonError::into_inner).lease {
        keys.push(device.key().to_owned());
        if let Some(handle) = handle {
            keys.push(handle.key().to_owned());
        }
    }
    UNWATCHED.lock().unwrap_or_else(std::sync::PoisonError::into_inner).push(Unwatched { pending, status, keys });
}

/// A retry on either leased key can check this job. While it is out of the list the
/// local owner still holds both leases, so concurrent admissions continue to see Busy.
pub(crate) fn look_in_on_unwatched(key: &str) {
    let job = {
        let mut jobs = UNWATCHED.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let Some(index) = jobs.iter().position(|job| job.keys.iter().any(|k| k == key)) else { return };
        jobs.swap_remove(index)
    };
    if runtime().is_ok() && job_ended((job.status)()) {
        job.pending.lock().unwrap_or_else(std::sync::PoisonError::into_inner).release();
    } else {
        UNWATCHED.lock().unwrap_or_else(std::sync::PoisonError::into_inner).push(job);
    }
}

/// Only a terminal status confirms that the device and spool can be released.
fn job_ended(status: windows::core::Result<AsyncStatus>) -> bool {
    matches!(status, Ok(AsyncStatus::Completed | AsyncStatus::Canceled | AsyncStatus::Error))
}

/// After this interval the watcher polls less often, still owning the job.
const WATCH_LIMIT: Duration = Duration::from_secs(600);

/// How long a started scan may go without its spool growing (a new file, or more bytes in one) before it is stopped
/// as stalled. A feeder that keeps transferring keeps resetting it, so a long job can still finish.
const STALL_LIMIT: Duration = Duration::from_secs(120);

/// When a started scan last made progress, judged from its spool measurements (files, bytes).
struct Activity {
    last: (u32, u64),
    since: Instant,
}

impl Activity {
    fn new(now: Instant) -> Self {
        Self { last: (0, 0), since: now }
    }

    /// Record `measured` at `now`; whether the scan has now gone [`STALL_LIMIT`] without progress.
    fn stalled(&mut self, measured: (u32, u64), now: Instant) -> bool {
        if measured != self.last {
            self.last = measured;
            self.since = now;
        }
        now.saturating_duration_since(self.since) >= STALL_LIMIT
    }
}

/// Follow a submitted job until Windows reports it ended (`active`), with `held` (its spool and the device's lease)
/// lent to it. If anything in it panics, the caller's callbacks included, `abandon` gets `held` before the panic goes
/// on: it stops the job and hands the spool and the lease to the job's end, which unwinding would otherwise release,
/// starting the device's rest while the job may still run. Once `active` returns, the job has ended or was handed over.
fn while_active<S, R>(held: &mut S, active: impl FnOnce(&mut S) -> R, abandon: impl FnOnce(&mut S)) -> R {
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| active(&mut *held))) {
        Ok(ended) => ended,
        Err(panic) => {
            abandon(held);
            std::panic::resume_unwind(panic);
        }
    }
}

/// How [`while_active`] left a job: ended by Windows, with what the scan still needs, or already concluded.
enum Followed {
    Ended { status: AsyncStatus, scan: WindowsScan, arrived_before_cancel: Option<Vec<String>>, last: (u32, u64) },
    Concluded(Result<WindowsScan, ScanError>),
}

/// Submit a configured job with `send`, unless the caller cancelled while the driver was being configured: then
/// nothing reaches the device, and the lease ends without starting its rest. From the first attempt to submit a job,
/// the lease ends as a job does.
fn submit<T>(cancelled: &impl Fn() -> bool, lease: &mut Option<JobHold>, send: impl FnOnce() -> Result<T, ScanError>) -> Result<T, ScanError> {
    if cancelled() {
        return Err(ScanError::cancelled());
    }
    let hold = lease.as_mut().ok_or_else(|| ScanError::new(ErrorKind::Busy, "The previous scan still holds the scanner."))?;
    hold_sent(hold);
    send()
}

/// Keep the spool and leases through running or unreadable status, even past `deadline`.
fn watch_until_done(
    pending: Arc<std::sync::Mutex<Outstanding>>,
    status: impl Fn() -> windows::core::Result<AsyncStatus>,
    interval: Duration,
    deadline: Instant,
) {
    loop {
        let past_limit = Instant::now() >= deadline;
        if job_ended(status()) {
            break;
        }
        // A job still running past the limit keeps its device, and is looked at less often.
        std::thread::sleep(if past_limit { interval.saturating_mul(10) } else { interval });
    }
    pending.lock().unwrap_or_else(std::sync::PoisonError::into_inner).release();
}

impl WindowsJob {
    /// Use a unique folder under the process temporary directory. See [`Self::acquire_in`]
    /// for applications that manage spool storage separately.
    pub fn acquire(self, cancelled: impl Fn() -> bool, report: impl Fn(ScanEvent)) -> Result<WindowsScan, ScanError> {
        self.acquire_in(&std::env::temp_dir(), cancelled, report)
    }

    /// Create a unique scan folder under an existing directory chosen by the caller.
    /// Windows writes directly into it and can keep writing after cancellation.
    /// The returned data limits do not enforce a disk quota. Keep the directory
    /// available until Windows confirms the job ended.
    ///
    /// The reopen before the job waits for a busy or locked refusal within the scanner's open wait, as
    /// [`WindowsScanner::with_open_busy_wait`] describes. Configuration and submission are never retried: a busy
    /// refusal there ends the scan and names its stage, and a job is never submitted twice. `cancelled` is checked
    /// before the reopen, during its waits, and before the job is submitted.
    pub fn acquire_in(self, spool_root: &Path, cancelled: impl Fn() -> bool, report: impl Fn(ScanEvent)) -> Result<WindowsScan, ScanError> {
        if cancelled() {
            return Err(ScanError::cancelled());
        }
        // WinRT receives an absolute path even when the caller supplied a relative directory.
        let spool_root = std::path::absolute(spool_root).map_err(|e| e.to_string())?;
        retry_leftovers();
        // Until a job is submitted, the lease ends without starting the device's rest. A feeder job's submission is
        // kept when an automatic scan goes on to the glass.
        let mut lease = Some(job_hold(&self.scanner.key, &self.scanner.handle)?);
        // The lease is held through the reopen and its waits, so no other job reaches the device meanwhile.
        let device = OpenDevice::open_within(&self.scanner.id, self.scanner.open_wait, &cancelled)?;
        // Windows says the feeder is empty only once asked to scan it.
        let mut cleanup = Vec::new();
        let mut result = crate::capabilities::feeder_then_glass(self.settings.source, |source| {
            let mut folder = Spool::create(&spool_root)?;
            let result = device.scan(self.settings.with_source(source), &cancelled, &report, &mut lease, &mut folder);
            if let Some(message) = folder.cleanup() {
                cleanup.push(message);
            }
            result
        });
        // Keep the handoff even when an empty feeder led to a successful glass scan.
        for note in cleanup {
            match &mut result {
                Ok(scan) => scan.warn(&note),
                Err(error) => error.append_detail(&note),
            }
        }
        // A job Windows did not confirm as stopped took the lease with it, to end when Windows reports it done.
        if let Some(hold) = lease {
            hold_ended(hold, result.as_ref().is_ok_and(|scan| scan.warning.is_none()));
        }
        result
    }
}

impl OpenDevice {
    fn scan(
        &self,
        settings: Settings,
        cancelled: &impl Fn() -> bool,
        report: &impl Fn(ScanEvent),
        lease: &mut Option<JobHold>,
        folder: &mut Spool,
    ) -> Result<WindowsScan, ScanError> {
        let pages = folder.path().join("pages");
        let spool = folder.path().to_owned();
        let spool_parent = spool.parent().ok_or("The scan folder has no parent folder.")?;
        let held_cleanup = folder.held_cleanup.clone();
        let hold = |root: &Path, completed| hold_completed(root, completed, spool_parent, Some(held_cleanup.clone()));
        fs::create_dir(&pages).map_err(|e| e.to_string())?;
        let storage = storage_folder(&pages, cancelled)?;
        if cancelled() {
            return Err(ScanError::cancelled());
        }
        let root = pages.canonicalize().map_err(|e| e.to_string())?;
        let (source, format, dpi) = self.configure(settings).map_err(|e| e.at_stage(CONFIGURING))?;
        let deskew = Deskew::unavailable_for(source == ImageScannerScanSource::Feeder);
        let mut scan = WindowsScan {
            files: Vec::new(),
            pdf: format == ImageScannerFormat::Pdf,
            dpi,
            deskew,
            source: settings.source,
            warning: None,
            stop: None,
            windows_code: None,
            failure: None,
            counted: false,
            unread: Vec::new(),
        };
        let job = submit(cancelled, lease, || self.device.ScanFilesToFolderAsync(source, &storage).map_err(|e| describe(&e).at_stage(SUBMITTING)))?;
        let requested = Instant::now();
        // This callback counts completed files, not percent. Some drivers only produce one multipage file.
        let files = Arc::new(AtomicU32::new(0));
        let handler = file_counter(files.clone());
        let _ = job.SetProgress(&handler);

        // For a job whose stop Windows did not confirm: its completion releases the spool and the device.
        let release_on_completion = |pending: Arc<std::sync::Mutex<Outstanding>>| {
            let handler = windows_future::AsyncOperationWithProgressCompletedHandler::new(move |_, _| {
                pending.lock().unwrap_or_else(std::sync::PoisonError::into_inner).release();
                Ok(())
            });
            job.SetCompleted(&handler).is_ok()
        };
        // When completion cannot be arranged: a thread of its own watches the job and releases them once it ends.
        let watch = |pending: Arc<std::sync::Mutex<Outstanding>>| {
            let job = job.clone();
            let builder = std::thread::Builder::new().name("craft-scanner-watch".into());
            watch_on(builder, pending, Arc::new(move || job.Status()), Duration::from_millis(500))
        };
        // From here until Windows reports the job ended, a panic stops the job and hands it the spool and the device.
        let mut held = (folder, lease);
        let followed = while_active(
            &mut held,
            |(folder, lease)| {
                report(ScanEvent::Scanning);
                let mut arrived_before_cancel = None;
                let mut last = (0, 0);
                let mut over_limit = false;
                let mut activity = Activity::new(Instant::now());
                let mut stalled = false;
                let mut checked = Instant::now();
                let status = loop {
                    let status = match progress(job.Status(), requested.elapsed()) {
                        Ok(status) => status,
                        Err(e) => {
                            scan = recover_lost(
                                scan,
                                &root,
                                hold,
                                || files.load(Ordering::Acquire),
                                &e,
                                || {
                                    let _ = job.Cancel();
                                    wait_for_stop(Instant::now() + Duration::from_secs(3), || job.Status())
                                },
                                |scan, held, total| {
                                    report_pending_recovery(scan, held, total, &spool);
                                    hand_over(scan, folder.hand_over(), lease, release_on_completion, watch);
                                },
                            );
                            return after_status_loss(scan, last);
                        }
                    };
                    if job_ended(Ok(status)) {
                        break status;
                    }
                    // Read once, so a one-shot or resettable cancel decides both whether to stop and why.
                    let asked = cancelled();
                    if asked || over_limit || stalled {
                        let completed = files.load(Ordering::Acquire);
                        let (reason, undoable) = stop_reason(over_limit, stalled, asked);
                        // Equal creation timestamps can make the provisional order ambiguous.
                        // The final list supplies that order; retain the filenames for comparison.
                        let names = (undoable && completed > 0)
                            .then(|| {
                                fs::read_dir(&root)
                                    .ok()
                                    .and_then(|entries| entries.map(|entry| entry.ok()?.file_name().into_string().ok()).collect::<Option<Vec<_>>>())
                            })
                            .flatten()
                            .filter(|names| names.len() == completed as usize);
                        // The stop is asked for before the completed files are read: holding them by links reads nothing,
                        // and keeps their bytes if the driver removes its files once cancelled. Where links cannot be made,
                        // the files are read first, as the driver may remove them.
                        let (cancel, saved, listed, mut held) = stop_keeping_completed(&root, completed, &mut scan, hold, || job.Cancel());
                        scan.fail(&reason);
                        if let Err(e) = saved {
                            scan.warn(e.message());
                        } else {
                            arrived_before_cancel = names;
                        }
                        if let Err(e) = cancel {
                            arrived_before_cancel = None;
                            scan.warn(&format!("Windows could not cancel the job: {e}"));
                        }
                        let stopped = wait_for_stop(Instant::now() + Duration::from_secs(3), || job.Status());
                        // A held file that could not be read as the stop was asked for is read again through its
                        // link, which is there even if the driver has removed its own file since. Its first failure
                        // is already in the warning.
                        if let Some(held) = &held {
                            let _ = held.read(&mut scan);
                        }
                        let total = files.load(Ordering::Acquire);
                        let hold_unread = if stopped.is_none() { held.as_mut() } else { None };
                        if let Err(e) = recover_during_stop(&root, completed, &listed, total, &mut scan, hold_unread) {
                            arrived_before_cancel = None;
                            scan.warn(e.message());
                        }
                        scan.record_stop(stopped);
                        if let Some(status) = stopped {
                            if let Some(held) = held {
                                held.note_unread(&mut scan);
                            }
                            break status;
                        }
                        // The driver may still be writing or holding completed files open. Keep only the eligible
                        // completed candidates outside the original spool before its watcher can clean it.
                        report_pending_recovery(&mut scan, held, total, &spool);
                        hand_over(&mut scan, folder.hand_over(), lease, release_on_completion, watch);
                        return Followed::Concluded(scan.finish());
                    }
                    if checked.elapsed() >= Duration::from_millis(250) {
                        // Windows does not promise a final length for a file still being spooled.
                        let sample = spool_measurement(&pages, &files, last.1);
                        over_limit |= sample.limited;
                        let now = sample.progress;
                        stalled = activity.stalled(now, Instant::now());
                        if now != last {
                            report(ScanEvent::WindowsTransfer { files: now.0, bytes: now.1 });
                            last = now;
                        }
                        checked = Instant::now();
                    }
                    std::thread::sleep(Duration::from_millis(60));
                };
                Followed::Ended { status, scan, arrived_before_cancel, last }
            },
            |(folder, lease)| {
                // The job is asked to stop, which Windows does not promise to do at once, and keeps the spool and the
                // device until it reports its end.
                let _ = job.Cancel();
                let mut abandoned = WindowsScan {
                    files: Vec::new(),
                    pdf: false,
                    dpi,
                    deskew: Deskew::Unavailable,
                    source: settings.source,
                    warning: None,
                    stop: None,
                    windows_code: None,
                    failure: None,
                    counted: false,
                    unread: Vec::new(),
                };
                hand_over(&mut abandoned, folder.hand_over(), lease, release_on_completion, watch);
            },
        );
        let (status, mut scan, arrived_before_cancel, last) = match followed {
            Followed::Ended { status, scan, arrived_before_cancel, last } => (status, scan, arrived_before_cancel, last),
            Followed::Concluded(result) => return result,
        };
        match job.GetResults().and_then(|r| r.ScannedFiles()).and_then(|list| Ok((list.Size()?, list))) {
            Ok((count, ordered)) => {
                let (final_event, limited) = final_transfer(count, &pages, &files, last.1);
                report(final_event);
                if limited {
                    scan.fail(&stop_reason(true, false, false).0);
                }
                if count == 0 {
                    let transferred = files.load(Ordering::Acquire);
                    if status == AsyncStatus::Completed {
                        scan.nothing_delivered(transferred);
                    }
                    // An empty list is not the last word on files Windows counted as completed and left in the spool.
                    scan.keep_unreturned(&root, transferred);
                }
                if count > 0 {
                    let mut named = Vec::new();
                    let mut unnamed = 0;
                    let paths = (0..count.min(MOST_FILES as u32)).map(|i| {
                        let path: Result<std::path::PathBuf, _> = ordered.GetAt(i).and_then(|f| f.Path()).map(|p| p.to_os_string().into());
                        named.extend(path.iter().filter_map(|path| path.file_name().map(std::ffi::OsStr::to_os_string)));
                        unnamed += u32::from(path.is_err());
                        path.map_err(|e| describe(&e))
                    });
                    if let Err(error) = read_files(paths, &root, &mut scan) {
                        // Windows could not give an entry of the list, or a file it named could not be read: another
                        // completed file may still be whole in the spool, so those are read before the spool goes.
                        let completed = recoverable(count, files.load(Ordering::Acquire), unnamed, status == AsyncStatus::Completed);
                        scan.keep_unlisted(&root, completed, &error, &named);
                    } else if scan.keep_unreturned(&root, files.load(Ordering::Acquire)) {
                        // A list read in full is not the last word either on the files Windows counted as completed
                        // and left in the spool: it named fewer, and they are kept with a warning.
                    } else if !limited
                        && status == AsyncStatus::Completed
                        && arrived_before_cancel.as_ref().is_some_and(|names| scan.all_files_arrived(names))
                    {
                        // The complete driver list contains only files already delivered before Cancel.
                        scan.warning = None;
                        scan.failure = None;
                    }
                }
            }
            Err(error) => scan.results_unavailable(status, &describe(&error), |scan, error| {
                scan.keep_completed(&root, files.load(Ordering::Acquire), error);
            }),
        }
        scan.finish()
    }
}

#[cfg(test)]
mod tests {
    fn lost(
        scan: WindowsScan,
        root: &Path,
        hold: impl FnOnce(&Path, u32) -> Result<HeldFiles, String>,
        completed: impl Fn() -> u32,
        error: &windows::core::Error,
        stop: impl FnOnce() -> Option<AsyncStatus>,
        unconfirmed: impl FnOnce(&mut WindowsScan),
    ) -> Result<WindowsScan, ScanError> {
        recover_lost(scan, root, hold, completed, error, stop, |scan, _, _| unconfirmed(scan)).finish()
    }

    use super::*;

    fn hold_completed(root: &Path, completed: u32) -> Result<HeldFiles, String> {
        let parent = root.parent().ok_or("The scan folder has no parent folder.")?;
        super::hold_completed(root, completed, parent, None)
    }

    #[test]
    fn only_a_cancel_can_be_cleared_by_a_final_list_of_the_files_already_delivered() {
        let (cancel, undoable) = stop_reason(false, false, true);
        assert!(cancel.kind() == ErrorKind::Cancelled && undoable);
        // The caller cancelled during a stall: still the caller's cancel.
        assert!(stop_reason(false, true, true).1);
        let (stall, undoable) = stop_reason(false, true, false);
        assert!(stall.message().contains("two minutes"), "{stall}");
        assert!(!undoable, "an inactivity stop was cleared by the final list");
        let (limit, undoable) = stop_reason(true, false, true);
        assert!(limit.kind() == ErrorKind::Limit && !undoable);
    }

    #[test]
    fn a_probe_fault_is_the_answer_when_no_source_offers_a_profile() {
        use windows::Win32::Devices::ImageAcquisition::WIA_ERROR_BUSY;
        let busy = || windows::core::Error::from(WIA_ERROR_BUSY);
        // The glass has nothing to offer, and the feeder's probe finds the device busy with another program's job.
        let fault = surviving::<u32, _>([Ok(Vec::new()), Err(busy()), Ok(Vec::new())]).err().flatten().expect("the fault was dropped");
        assert_eq!(describe(&fault).kind(), ErrorKind::Busy);
        // A source that did offer profiles is the answer, whatever another's probe met.
        assert_eq!(surviving([Err(busy()), Ok(vec![1u32])]).ok(), Some(vec![1]));
        assert!(surviving::<u32, windows::core::Error>([Ok(Vec::new())]).is_err_and(|fault| fault.is_none()));
    }

    #[test]
    fn a_support_query_that_fails_is_the_drivers_fault_not_a_format_it_lacks() {
        // The scanner is busy when asked whether it takes PNG and takes nothing else: the answer is its fault.
        let busy_on_png = |fmt| if fmt == ImageScannerFormat::Png { Err("busy") } else { Ok(false) };
        let answer = format_for(Colour::Gray, |fmt| attempt_format(fmt, busy_on_png, |_| Ok(()), || Ok(true), || Ok(())));
        assert_eq!(answer, Err("busy"), "a failed query was taken for an unsupported format");
        // A format that then takes still wins.
        let jpeg_takes = |fmt| if fmt == ImageScannerFormat::Png { Err("busy") } else { Ok(fmt == ImageScannerFormat::Jpeg) };
        let answer = format_for(Colour::Gray, |fmt| attempt_format(fmt, jpeg_takes, |_| Ok(()), || Ok(true), || Ok(())));
        assert_eq!(answer, Ok(Some(ImageScannerFormat::Jpeg)));
        // The colour query too.
        let answer = format_for(Colour::Gray, |fmt| attempt_format(fmt, |_| Ok(true), |_| Ok(()), || Err("busy"), || Ok(())));
        assert_eq!(answer, Err("busy"), "a failed colour query was taken for an unsupported colour");
    }

    #[test]
    fn a_cancel_while_the_scanner_opens_is_a_cancellation_not_a_timeout() {
        let now = Instant::now();
        let later = now + Duration::from_secs(10);
        assert_eq!(opening_stop(true, now, later).map(|e| e.kind()), Some(ErrorKind::Cancelled));
        assert_eq!(opening_stop(false, later, now).map(|e| e.kind()), Some(ErrorKind::Offline));
        assert!(opening_stop(false, now, later).is_none(), "still within its time and not cancelled");
    }

    #[test]
    fn a_driver_that_ignores_cancel_cannot_keep_the_result_waiting() {
        let deadline = Instant::now();
        assert_eq!(wait_for_stop(deadline, || Ok(AsyncStatus::Started)), None);
        assert_eq!(wait_for_stop(deadline, || Ok(AsyncStatus::Completed)), Some(AsyncStatus::Completed));
    }
    #[test]
    fn an_operation_windows_has_not_started_yet_is_pending_until_it_takes_too_long() {
        let not_started = || Err(windows::core::Error::from(windows::core::HRESULT(0x8000_0019u32 as i32)));
        assert_eq!(progress(not_started(), Duration::ZERO), Ok(AsyncStatus::Started));
        assert!(progress(not_started(), START_WAIT).is_err());
        let busy = windows::core::Error::from(windows::core::HRESULT(0x8021_0006u32 as i32));
        assert!(progress(Err(busy), Duration::ZERO).is_err());
    }
    #[test]
    fn an_opening_windows_never_starts_is_cancelled_at_the_deadline_and_said_to_be_offline() {
        let not_started = || Err(windows::core::Error::from(windows::core::HRESULT(0x8000_0019u32 as i32)));
        // Long past the start wait, the deadline passes: the operation is cancelled and the reason is the timeout.
        let mut checks = 0;
        let mut cancelled = false;
        let stop = || {
            checks += 1;
            (checks > 1).then(|| ScanError::new(ErrorKind::Offline, "Windows timed out opening the selected scanner."))
        };
        let result = await_start(not_started, stop, || cancelled = true, || Duration::ZERO);
        assert_eq!(result.err().map(|e| e.kind()), Some(ErrorKind::Offline));
        assert!(cancelled, "the operation was left running");
        // Another failure of its status is returned at once, uncancelled.
        let busy = || Err(windows::core::Error::from(windows::core::HRESULT(0x8021_0006u32 as i32)));
        let mut cancelled = false;
        assert!(await_start(busy, || None, || cancelled = true, || Duration::ZERO).is_err());
        assert!(!cancelled);
    }
    #[test]
    fn resolution_choices_follow_what_the_driver_delivers_on_both_axes() {
        let offered = confirmed_resolutions([200, 300, 400, 500].into_iter(), |dpi| {
            let (x, y) = match dpi {
                200 | 150 => (150., 150.),
                300 => (300., 300.),
                400 | 450 => (450., 450.),
                _ => (600., 300.),
            };
            Some(ImageScannerResolution { DpiX: x, DpiY: y })
        });
        assert_eq!(offered, [150, 300, 450]);
    }
    #[test]
    fn the_final_transfer_report_counts_the_bytes_of_a_job_that_finished_before_its_first_sample() {
        let spool = tempfile::tempdir().unwrap();
        fs::write(spool.path().join("Scan.png"), vec![7u8; 1000]).unwrap();
        let files = AtomicU32::new(1);
        // No sample was taken before the job finished: nothing was reported yet.
        let ScanEvent::WindowsTransfer { files: count, bytes } = final_transfer(1, spool.path(), &files, 0).0 else { panic!("no transfer report") };
        assert_eq!(count, 1);
        assert!(bytes >= 1000, "a finished one-file job was reported with {bytes} bytes");
        // A count already reported is never taken back.
        let ScanEvent::WindowsTransfer { bytes, .. } = final_transfer(1, spool.path(), &files, 5000).0 else { panic!("no transfer report") };
        assert_eq!(bytes, 5000);
    }

    #[test]
    fn a_driver_that_crops_and_cannot_stop_is_refused_rather_than_scanning_another_size() {
        use ImageScannerAutoCroppingMode as Crop;
        let refused_as_unsupported = |result: windows::core::Result<()>| result.is_err_and(|e| e.code() == refused("").code());
        // Cropping on, and the driver cannot turn it off: the selected region would be ignored.
        assert!(refused_as_unsupported(cropping_off(|| Ok(Crop::SingleRegion), || Ok(false), |_| Ok(()))));
        // Its mode cannot be read, nor turned off: nothing says the region counts.
        assert!(refused_as_unsupported(cropping_off(|| Err(windows::core::Error::empty()), || Ok(false), |_| Ok(()))));
        // Told to stop, it keeps cropping.
        assert!(refused_as_unsupported(cropping_off(|| Ok(Crop::MultipleRegion), || Ok(true), |_| Ok(()))));
        // Turned off as asked, or off already: the region is scanned.
        let mode = std::cell::Cell::new(Crop::SingleRegion);
        let set = |to| {
            mode.set(to);
            Ok(())
        };
        assert!(cropping_off(|| Ok(mode.get()), || Ok(true), set).is_ok());
        assert_eq!(mode.get(), Crop::Disabled);
        assert!(cropping_off(|| Ok(Crop::Disabled), || Ok(false), |_| Ok(())).is_ok());
    }

    #[test]
    fn a_paper_larger_than_the_scan_area_is_refused_not_cut_off() {
        let letter_area = Size { Width: 8.5, Height: 11.0 };
        let legal = crate::Paper::Legal.dimensions(extent(letter_area));
        assert_eq!(scan_region(legal, letter_area), None, "the bottom three inches would be lost");
        let letter = crate::Paper::Letter.dimensions(extent(letter_area));
        assert_eq!(scan_region(letter, letter_area), Some((8.5, 11.0)));
        // An area that is not a whole number of three-hundredths of an inch.
        let odd = Size { Width: 8.501, Height: 11.699 };
        // The whole area is asked for exactly as the driver gives it, not rounded down to three-hundredths.
        assert_eq!(region_for(crate::Paper::Full, odd), Some((odd.Width, odd.Height)));
        assert_eq!(region_for(crate::Paper::Legal, letter_area), None);
    }

    #[test]
    fn monochrome_uses_a_lossless_format_when_jpeg_is_also_available() {
        let supported = |f| Ok::<_, ()>(f == ImageScannerFormat::Jpeg || f == ImageScannerFormat::Tiff);
        assert_eq!(format_for(Colour::Mono, supported), Ok(Some(ImageScannerFormat::Tiff)));
        assert_eq!(format_for(Colour::Gray, supported), Ok(Some(ImageScannerFormat::Jpeg)));
        assert_eq!(format_for(Colour::Mono, |f| Ok::<_, ()>(f == ImageScannerFormat::Jpeg)), Ok(None));
    }

    #[test]
    fn a_watch_thread_that_cannot_start_the_runtime_never_polls_and_leaves_the_job_to_a_later_scan() {
        let key = format!("windows-test-{}", line!());
        let pending = Arc::new(std::sync::Mutex::new(Outstanding { folder: None, lease: Some((guard::lease(&key).unwrap(), None)) }));
        // Who read the job's status: a later scan may look in from its own thread, but the watcher must not.
        let readers = Arc::new(std::sync::Mutex::new(Vec::new()));
        let seen = readers.clone();
        let status: JobStatus = Arc::new(move || {
            seen.lock().unwrap().push(std::thread::current().id());
            Ok(AsyncStatus::Started)
        });
        let (job, read) = (pending.clone(), status.clone());
        let watcher = std::thread::spawn(move || {
            let refused = || Err::<(), _>(windows::core::Error::from(windows::Win32::Foundation::E_OUTOFMEMORY));
            watch_with_runtime(refused, job, read, Instant::now() + WATCH_LIMIT, Duration::ZERO);
            std::thread::current().id()
        });
        let watcher = watcher.join().unwrap();
        assert!(!readers.lock().unwrap().contains(&watcher), "the job was polled from a thread without the runtime");
        // The job is kept for a later scan, which takes it out here so it is released.
        let kept = {
            let mut jobs = UNWATCHED.lock().unwrap();
            let at = jobs.iter().position(|job| Arc::ptr_eq(&job.pending, &pending));
            at.map(|at| jobs.remove(at))
        };
        assert!(kept.is_some(), "the job was dropped instead of kept for a later scan");
        assert!(guard::lease(&key).is_err(), "the device was let go while its job may still run");
        pending.lock().unwrap().release();
    }

    #[test]
    fn a_driver_fault_while_choosing_a_format_is_kept_unless_another_format_takes() {
        // The driver fails setting PNG; JPEG does not go with the colour; TIFF takes.
        let tiff_takes = |f| match f {
            ImageScannerFormat::Png => Err("the driver failed"),
            ImageScannerFormat::Tiff => Ok(true),
            _ => Ok(false),
        };
        assert_eq!(format_for(Colour::Gray, tiff_takes), Ok(Some(ImageScannerFormat::Tiff)));
        // No format takes: the fault is the answer, not "no compatible format".
        let none_takes = |f| if f == ImageScannerFormat::Png { Err("the driver failed") } else { Ok(false) };
        assert_eq!(format_for(Colour::Gray, none_takes), Err("the driver failed"));
        // Only incompatibilities: no format fits.
        assert_eq!(format_for(Colour::Gray, |_| Ok::<_, &str>(false)), Ok(None));
    }
    #[test]
    fn a_feeder_job_that_completes_with_no_file_is_an_empty_feeder() {
        let scan = |source| WindowsScan {
            files: Vec::new(),
            pdf: false,
            dpi: 300.0,
            deskew: Deskew::NotAsked,
            source,
            warning: None,
            stop: None,
            windows_code: None,
            failure: None,
            counted: false,
            unread: Vec::new(),
        };
        let mut feeder = scan(Source::Feeder);
        feeder.nothing_delivered(0);
        assert_eq!(feeder.finish().err().map(|e| e.kind()), Some(ErrorKind::FeederEmpty));
        // So an automatic scan turns to the glass.
        let mut tried = Vec::new();
        let _ = crate::capabilities::feeder_then_glass(Source::Auto, |source| {
            tried.push(source);
            let mut job = scan(source);
            job.nothing_delivered(0);
            job.finish()
        });
        assert_eq!(tried, [Source::Feeder, Source::Glass]);
        // A glass job with no file, and a cancelled feeder job, keep their own errors.
        let mut glass = scan(Source::Glass);
        glass.nothing_delivered(0);
        assert_eq!(glass.finish().err().map(|e| e.kind()), Some(ErrorKind::Other));
        let mut cancelled = scan(Source::Feeder);
        cancelled.fail(&ScanError::cancelled());
        cancelled.nothing_delivered(0);
        assert_eq!(cancelled.finish().err().map(|e| e.kind()), Some(ErrorKind::Cancelled));
        // A feeder job whose progress reported a file but whose final list is empty lost it: no glass scan.
        let mut tried = Vec::new();
        let lost = crate::capabilities::feeder_then_glass(Source::Auto, |source| {
            tried.push(source);
            let mut job = scan(source);
            job.nothing_delivered(1);
            job.finish()
        });
        assert_eq!(tried, [Source::Feeder], "a lost feeder transfer was followed by a glass scan");
        assert!(lost.is_err_and(|e| e.kind() != ErrorKind::FeederEmpty && e.message().contains("1 transferred file")));
    }

    #[test]
    fn spool_limit_checks_fast_jobs_before_accepting_the_result() {
        let folder = tempfile::tempdir().unwrap();
        let progress = AtomicU32::new(0);
        assert!(final_transfer(1, folder.path(), &progress, MOST_BYTES + 1).1);
        assert!(!final_transfer(1, folder.path(), &progress, MOST_BYTES).1);
        assert!(final_transfer(MOST_FILES as u32 + 1, folder.path(), &progress, 0).1);
        progress.store(MOST_FILES as u32 + 1, Ordering::Release);
        assert!(final_transfer(1, folder.path(), &progress, MOST_BYTES).1);
    }

    #[test]
    fn spool_limit_counts_pending_writes_without_claiming_completed_pages() {
        let pending = measure_files(std::iter::once(MOST_FILE_BYTES + 1), 0, 0);
        assert!(pending.limited);
        assert_eq!(pending.progress, (0, MOST_FILE_BYTES + 1));
        assert!(!measure_files(std::iter::once(MOST_FILE_BYTES), 0, 0).limited);
        assert!(measure_files(std::iter::repeat_n(1, MOST_FILES + 1), 0, 0).limited);
        assert!(!measure_files(std::iter::repeat_n(1, MOST_FILES), 0, 0).limited);
    }

    #[test]
    fn a_scan_folder_is_in_use_while_its_scan_holds_it() {
        let parent = tempfile::tempdir().unwrap();
        let plain = tempfile::tempdir_in(parent.path()).unwrap();
        assert!(!scan_folder_in_use(plain.path()), "a folder no scan holds counted as in use");
        let spool = Spool::create(parent.path()).unwrap();
        let path = spool.path().to_owned();
        let held = scan_folder_in_use(&path);
        assert!(spool.cleanup().is_none(), "the scan could not remove its own folder");
        assert!(held, "a folder its scan still held counted as free");
        assert!(!scan_folder_in_use(&path), "a removed folder counted as in use");
    }

    #[test]
    fn a_folder_whose_handle_was_closed_is_free_though_it_remains() {
        // Windows closes a process's handles when it ends, however it ends: closing the handle here leaves the folder
        // as an ended scan's process does.
        let folder = tempfile::tempdir().unwrap();
        own(folder.path()).unwrap();
        let held = scan_folder_in_use(folder.path());
        OWNED.lock().unwrap().retain(|(path, _)| path != folder.path());
        assert!(held, "a folder this process held counted as free");
        assert!(folder.path().exists() && !scan_folder_in_use(folder.path()), "a folder whose handle was closed counted as in use");
    }

    #[test]
    fn spool_uses_the_selected_temporary_folder_and_cleans_only_its_own_files() {
        let parent = tempfile::tempdir().unwrap();
        let first = Spool::create(parent.path()).unwrap();
        let second = Spool::create(parent.path()).unwrap();
        assert_eq!(first.path().parent(), Some(parent.path()));
        let path = first.path().to_owned();
        fs::write(path.join("page"), b"scan").unwrap();
        assert!(first.cleanup().is_none());
        assert!(!path.exists());
        assert!(second.path().is_dir());
        assert!(second.cleanup().is_none());
    }

    #[test]
    fn a_spool_folder_still_in_use_when_the_job_ends_is_remembered_and_removed_by_a_later_try() {
        use std::os::windows::fs::OpenOptionsExt;
        let key = format!("windows-test-{}", line!());
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().to_owned();
        // The driver still holds a page open, without letting it be deleted, when Windows reports the job done.
        let held = fs::OpenOptions::new().write(true).create_new(true).share_mode(0).open(path.join("page.jpg")).unwrap();
        own(&path).unwrap();
        let mut outstanding = Outstanding { folder: Some(dir), lease: Some((guard::lease(&key).unwrap(), None)) };
        outstanding.release();
        assert!(path.exists());
        assert!(!scan_folder_in_use(&path), "a folder whose job had ended still counted as in use");
        let remembered = || LEFTOVER.lock().unwrap().contains(&path);
        assert!(remembered(), "the folder left behind is remembered for a later try");
        assert!(guard::lease(&key).is_err_and(|e| e.kind() == ErrorKind::Resting), "the device was released all the same");
        // Once the file is let go, the next try removes the folder.
        drop(held);
        retry_leftovers();
        assert!(!path.exists() && !remembered());
    }

    #[test]
    fn cleanup_handoff_names_locked_and_pending_scan_folders() {
        use std::os::windows::fs::OpenOptionsExt;
        for pending in [false, true] {
            let mut spool = Spool::new(tempfile::Builder::new().prefix("craft-scan-").tempdir().unwrap());
            let path = spool.path().to_owned();
            let held = fs::OpenOptions::new().write(true).create_new(true).share_mode(0).open(path.join("page.jpg")).unwrap();
            let job = pending.then(|| spool.hand_over());
            let note = spool.cleanup().expect("the operator needs a cleanup handoff");
            assert!(note.contains(path.file_name().unwrap().to_str().unwrap()) && note.contains("delete"));
            assert!(!note.contains(path.parent().unwrap().to_str().unwrap()));
            assert!(path.exists());
            drop(held);
            drop(job);
            retry_leftovers();
            assert!(!path.exists());
        }
        assert!(Spool::new(tempfile::tempdir().unwrap()).cleanup().is_none());
    }

    #[test]
    fn a_folder_of_kept_page_links_that_cannot_be_removed_is_named_with_its_scan_folder() {
        use std::os::windows::fs::OpenOptionsExt;
        let spool = Spool::new(tempfile::Builder::new().prefix("craft-scan-").tempdir().unwrap());
        let path = spool.path().to_owned();
        // As a scan lays them out: the driver's files in a folder of the scan folder, with one completed page.
        let pages = path.join("pages");
        fs::create_dir(&pages).unwrap();
        fs::write(pages.join("page.jpg"), [1]).unwrap();
        let held = hold_completed(&pages.canonicalize().unwrap(), 1).expect("the completed page is held by a link");
        assert!(held.root.starts_with(path.canonicalize().unwrap()), "the links are kept outside the scan folder: {:?}", held.root);
        // Another program keeps the link open without letting it be deleted, so the links' own removal fails unseen.
        let link = fs::OpenOptions::new().read(true).share_mode(0).open(held.root.join("page.jpg")).unwrap();
        drop(held);
        let note = spool.cleanup().expect("the app is told of the folder left behind");
        assert!(note.contains(path.file_name().unwrap().to_str().unwrap()) && note.contains("delete"), "{note}");
        drop(link);
        retry_leftovers();
        assert!(!path.exists());
    }

    #[test]
    fn a_finished_scans_spool_folder_still_in_use_is_remembered_and_a_handed_over_one_is_left_to_its_job() {
        use std::os::windows::fs::OpenOptionsExt;
        let spool = Spool::new(tempfile::tempdir().unwrap());
        let path = spool.path().to_owned();
        // The driver let the page be read but still holds it, without letting it be deleted, as the scan ends.
        let held = fs::OpenOptions::new().write(true).create_new(true).share_mode(0).open(path.join("page.jpg")).unwrap();
        drop(spool);
        let remembered = || LEFTOVER.lock().unwrap().contains(&path);
        assert!(path.exists() && remembered(), "the folder left behind is not remembered for a later try");
        drop(held);
        retry_leftovers();
        assert!(!path.exists() && !remembered());
        // A folder handed to its job is not removed when the scan ends: the job's end removes it.
        let mut spool = Spool::new(tempfile::tempdir().unwrap());
        let handed = spool.hand_over().expect("the folder is handed over");
        drop(spool);
        assert!(handed.path().exists(), "the folder was removed while its job may still write to it");
    }

    #[test]
    fn a_job_not_confirmed_stopped_keeps_the_device_until_windows_reports_it_done() {
        let scan = || WindowsScan {
            files: Vec::new(),
            pdf: false,
            dpi: 300.0,
            deskew: Deskew::Unavailable,
            source: Source::Feeder,
            warning: None,
            stop: None,
            windows_code: None,
            failure: None,
            counted: false,
            unread: Vec::new(),
        };
        let key = format!("windows-test-{}", line!());
        let mut lease = Some((guard::lease(&key).unwrap(), None));
        let mut completion = None;
        hand_over(
            &mut scan(),
            Some(tempfile::tempdir().unwrap()),
            &mut lease,
            |pending| {
                completion = Some(pending);
                true
            },
            |_| panic!("completion was arranged, so nothing needs watching"),
        );
        assert!(lease.is_none(), "the lease went with the job");
        let busy = guard::lease(&key);
        assert!(busy.as_ref().is_err_and(|e| e.kind() == ErrorKind::Busy), "another job reached the device while this one may still run");
        // Windows reports the job done: the device is released, and its rest starts only now.
        completion.expect("the release was scheduled").lock().unwrap().release();
        assert!(guard::lease(&key).is_err_and(|e| e.kind() == ErrorKind::Resting));
        // When completion cannot be arranged, a watch keeps the device and the folder until the job is seen to end.
        let other = format!("windows-test-{}", line!());
        let mut lease = Some((guard::lease(&other).unwrap(), None));
        let mut unscheduled = scan();
        let folder = tempfile::tempdir().unwrap();
        let spool = folder.path().to_owned();
        let mut watched = None;
        hand_over(
            &mut unscheduled,
            Some(folder),
            &mut lease,
            |_| false,
            |pending| {
                watched = Some(pending);
                Ok(())
            },
        );
        assert!(unscheduled.warning.is_some_and(|w| w.contains("reserved")));
        assert!(guard::lease(&other).is_err_and(|e| e.kind() == ErrorKind::Busy), "the job may still run");
        assert!(spool.is_dir());
        // The watch sees the job end, and only then releases them.
        let states = std::cell::Cell::new(0);
        watch_until_done(
            watched.expect("the job is watched"),
            || {
                states.set(states.get() + 1);
                // Running, unreadable, then done.
                Ok(match states.get() {
                    1 => AsyncStatus::Started,
                    2 => return Err(windows::core::Error::empty()),
                    _ => AsyncStatus::Completed,
                })
            },
            Duration::ZERO,
            Instant::now() + WATCH_LIMIT,
        );
        assert_eq!(states.get(), 3, "released only once the job was seen to end");
        assert!(!spool.exists());
        assert!(guard::lease(&other).is_err_and(|e| e.kind() == ErrorKind::Resting));
    }

    #[test]
    fn the_scan_folder_lookup_does_not_start_after_a_cancel_and_finds_the_folder_otherwise() {
        runtime().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let refused = storage_folder(dir.path(), &|| true).expect_err("a cancelled scan looked up its folder");
        assert_eq!(refused.kind(), ErrorKind::Cancelled);
        assert!(storage_folder(dir.path(), &|| false).is_ok(), "the folder of a scan going ahead is found");
    }

    #[test]
    fn a_started_scan_is_stalled_only_after_the_limit_without_its_spool_growing() {
        let start = Instant::now();
        let mut activity = Activity::new(start);
        let just_short = STALL_LIMIT - Duration::from_secs(1);
        assert!(!activity.stalled((0, 0), start + just_short));
        assert!(activity.stalled((0, 0), start + STALL_LIMIT), "a scan that sent nothing for the limit runs on");
        // Any growth, a new file or more bytes, restarts the limit, so a long job that keeps transferring finishes.
        let mut activity = Activity::new(start);
        assert!(!activity.stalled((0, 4096), start + just_short));
        assert!(!activity.stalled((0, 4096), start + just_short + just_short), "growth did not restart the limit");
        assert!(!activity.stalled((1, 4096), start + STALL_LIMIT + just_short));
        assert!(activity.stalled((1, 4096), start + STALL_LIMIT + just_short + STALL_LIMIT));
    }

    #[test]
    fn jobs_prepared_before_and_after_a_device_id_never_use_the_handle_at_once() {
        let handle = format!("windows-test-{}-handle", line!());
        let device = format!("windows-test-{}-device", line!());
        let busy = |held: Result<_, ScanError>| held.is_err_and(|e| e.kind() == ErrorKind::Busy);
        // A job prepared before with_device_id leases the handle's own key; one prepared after leases the device.
        let (lease, held) = job_hold(&handle, &handle).unwrap();
        assert!(busy(job_hold(&device, &handle).map(drop)), "a job on the device ran beside one on the same handle");
        assert!(busy(settings_hold(&device, &handle).map(drop)), "the handle's settings changed beside its job");
        lease.finished(true);
        drop(held);
        // The other way round.
        let (lease, held) = job_hold(&device, &handle).unwrap();
        assert!(busy(job_hold(&handle, &handle).map(drop)), "a job on the handle ran beside one on its device");
        assert!(busy(settings_hold(&handle, &handle).map(drop)), "the handle's settings changed beside its job");
        lease.finished(true);
        drop(held);
        // Both ended cleanly, so either may scan again at once.
        let (lease, held) = job_hold(&handle, &handle).unwrap();
        lease.finished(true);
        drop(held);
    }

    #[test]
    fn a_rest_after_a_failed_job_holds_a_retry_whether_or_not_it_names_the_device() {
        let resting = |held: Result<JobHold, ScanError>| held.is_err_and(|e| e.kind() == ErrorKind::Resting);
        let failed = |key: &str, handle: &str| {
            let mut hold = job_hold(key, handle).unwrap();
            hold_sent(&mut hold);
            hold_ended(hold, false);
        };
        // A job on the handle's own key fails; the retry names the device.
        let handle = format!("windows-test-{}-handle", line!());
        let device = format!("windows-test-{}-device", line!());
        failed(&handle, &handle);
        assert!(resting(job_hold(&device, &handle)), "naming the device skipped the handle's rest");
        // Its settings may still be prepared.
        assert!(settings_hold(&device, &handle).is_ok());
        // A job that names the device fails; the retry does not.
        let handle = format!("windows-test-{}-handle", line!());
        let device = format!("windows-test-{}-device", line!());
        failed(&device, &handle);
        assert!(resting(job_hold(&handle, &handle)), "leaving the device unnamed skipped its rest");
    }

    #[test]
    fn preparing_a_scan_releases_an_unwatched_job_that_has_ended() {
        // A job no watcher could take holds the device. The app's next step is `prepare`, before any `acquire`.
        let key = format!("windows-test-{}", line!());
        let pending = Arc::new(std::sync::Mutex::new(Outstanding { folder: None, lease: Some((guard::lease(&key).unwrap(), None)) }));
        let done = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let status: JobStatus = {
            let done = done.clone();
            Arc::new(move || Ok(if done.load(Ordering::Acquire) { AsyncStatus::Completed } else { AsyncStatus::Started }))
        };
        let refused = std::thread::Builder::new().stack_size(usize::MAX / 2);
        assert!(watch_on(refused, pending, status, Duration::ZERO).is_err(), "the watcher's thread was refused");
        // While the job runs, its settings are not changed beside it.
        assert!(guard::hold(&key).is_err_and(|e| e.kind() == ErrorKind::Busy));
        // Once it has ended, preparing the next scan releases it and may change the settings.
        done.store(true, Ordering::Release);
        assert!(guard::hold(&key).is_ok(), "an ended job kept the device from being prepared");
    }

    #[test]
    fn a_panic_while_the_job_runs_stops_it_and_keeps_the_device_until_it_ends() {
        let key = format!("windows-test-{}", line!());
        let stopped = std::cell::Cell::new(false);
        let ending = std::cell::RefCell::new(None);
        let unwound = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            // The job was submitted under the lease. The host's callback takes the scanning report, then fails on a
            // later transfer report, while the job still runs.
            let mut lease = Some((guard::lease(&key).unwrap(), None));
            let mut scan = WindowsScan {
                files: Vec::new(),
                pdf: false,
                dpi: 300.0,
                deskew: Deskew::Unavailable,
                source: Source::Feeder,
                warning: None,
                stop: None,
                windows_code: None,
                failure: None,
                counted: false,
                unread: Vec::new(),
            };
            let report = |event: ScanEvent| assert!(matches!(event, ScanEvent::Scanning), "the host's progress callback failed");
            while_active(
                &mut lease,
                |_| {
                    report(ScanEvent::Scanning);
                    report(ScanEvent::WindowsTransfer { files: 1, bytes: 1 });
                },
                |lease| {
                    stopped.set(true);
                    let schedule = |pending| {
                        *ending.borrow_mut() = Some(pending);
                        true
                    };
                    hand_over(&mut scan, None, lease, schedule, |_| Ok(()));
                },
            );
        }));
        assert!(unwound.is_err(), "the caller's panic goes on");
        assert!(stopped.get(), "the job was left running");
        assert!(guard::lease(&key).is_err_and(|e| e.kind() == ErrorKind::Busy), "the device was let go while its job may still run");
        // The job's end releases the device, which then rests.
        let ending: Arc<std::sync::Mutex<Outstanding>> = ending.take().expect("the job's end holds the device");
        ending.lock().unwrap_or_else(std::sync::PoisonError::into_inner).release();
        assert!(guard::lease(&key).is_err_and(|e| e.kind() == ErrorKind::Resting));
        // A job followed to its end is not stopped.
        let mut abandoned = false;
        assert_eq!(while_active(&mut (), |_| 7, |_| abandoned = true), 7);
        assert!(!abandoned, "a job that ended was stopped");
    }

    #[test]
    fn busy_wia_handle_prevents_probing_a_second_device_key() {
        let key = "prepare-order-device";
        let handle = "prepare-order-handle";
        let lock = guard::hold(handle).unwrap();
        let pending = Arc::new(std::sync::Mutex::new(Outstanding { folder: None, lease: Some((guard::lease(key).unwrap(), None)) }));
        let reads = Arc::new(AtomicU32::new(0));
        let polls = reads.clone();
        remember_unwatched(
            pending,
            Arc::new(move || {
                polls.fetch_add(1, Ordering::AcqRel);
                Ok(AsyncStatus::Completed)
            }),
        );
        let refused = settings_hold(key, handle);
        let while_held = reads.load(Ordering::Acquire);
        drop(lock);
        look_in_on_unwatched(key);
        assert!(refused.is_err_and(|e| e.kind() == ErrorKind::Busy));
        assert_eq!(while_held, 0, "the second key was probed before taking the WIA handle");
        assert_eq!(reads.load(Ordering::Acquire), 1);
        assert!(settings_hold(handle, handle).is_ok());
    }

    #[test]
    fn unwatched_status_is_polled_only_for_a_held_key_outside_the_list_lock() {
        let device = "unwatched-device";
        let handle = "unwatched-handle";
        let mut hold = job_hold(device, handle).unwrap();
        hold_sent(&mut hold);
        let pending = Arc::new(std::sync::Mutex::new(Outstanding { folder: None, lease: Some(hold) }));
        let reads = Arc::new(AtomicU32::new(0));
        let observed = reads.clone();
        remember_unwatched(
            pending,
            Arc::new(move || {
                // Admission can re-enter while the status read is in progress.
                assert!(guard::lease(device).is_err_and(|e| e.kind() == ErrorKind::Busy));
                Ok(if observed.fetch_add(1, Ordering::AcqRel) == 0 { AsyncStatus::Started } else { AsyncStatus::Canceled })
            }),
        );
        drop(guard::hold("unrelated-unwatched").unwrap());
        assert_eq!(reads.load(Ordering::Acquire), 0);
        assert!(guard::hold(handle).is_err_and(|e| e.kind() == ErrorKind::Busy));
        assert!(guard::lease(device).is_err_and(|e| e.kind() == ErrorKind::Resting));
        assert_eq!(reads.load(Ordering::Acquire), 2);
    }

    #[test]
    fn unreadable_status_after_the_watch_limit_keeps_the_spool_and_device() {
        let key = "watch-unreadable-past-limit";
        let folder = tempfile::tempdir().unwrap();
        let spool = folder.path().to_owned();
        let pending = Arc::new(std::sync::Mutex::new(Outstanding { folder: Some(folder), lease: Some((guard::lease(key).unwrap(), None)) }));
        let reads = std::cell::Cell::new(0);
        watch_until_done(
            pending,
            || {
                assert!(spool.is_dir());
                assert!(guard::lease(key).is_err_and(|e| e.kind() == ErrorKind::Busy));
                reads.set(reads.get() + 1);
                match reads.get() {
                    1 | 3 => Err(windows::core::Error::empty()),
                    2 => Ok(AsyncStatus::Started),
                    _ => Ok(AsyncStatus::Error),
                }
            },
            Duration::ZERO,
            Instant::now(),
        );
        assert_eq!(reads.get(), 4, "the watcher released an unconfirmed job");
        assert!(!spool.exists());
        assert!(guard::lease(key).is_err_and(|e| e.kind() == ErrorKind::Resting));
    }

    #[test]
    fn a_job_windows_still_reports_running_keeps_its_device_past_the_watch_limit() {
        // Watched, with its limit already past: the device is let go only once the job ends.
        let key = format!("windows-test-{}", line!());
        let pending = Arc::new(std::sync::Mutex::new(Outstanding { folder: None, lease: Some((guard::lease(&key).unwrap(), None)) }));
        let reads = std::cell::Cell::new(0);
        let status = || {
            reads.set(reads.get() + 1);
            if reads.get() < 3 {
                assert!(guard::lease(&key).is_err_and(|e| e.kind() == ErrorKind::Busy), "a running job's device was let go");
                return Ok(AsyncStatus::Started);
            }
            Ok(AsyncStatus::Completed)
        };
        watch_until_done(pending, status, Duration::ZERO, Instant::now());
        assert_eq!(reads.get(), 3, "the device was let go before the job ended");
        assert!(guard::lease(&key).is_err_and(|e| e.kind() == ErrorKind::Resting));
        // An unwatched job can be checked later. Neither a running nor an unreadable status confirms its end.
        let key = format!("windows-test-{}", line!());
        let pending = Arc::new(std::sync::Mutex::new(Outstanding { folder: None, lease: Some((guard::lease(&key).unwrap(), None)) }));
        let reads = Arc::new(AtomicU32::new(0));
        let status: JobStatus = {
            let reads = reads.clone();
            Arc::new(move || match reads.fetch_add(1, Ordering::AcqRel) {
                0 => Ok(AsyncStatus::Started),
                1 => Err(windows::core::Error::empty()),
                _ => Ok(AsyncStatus::Completed),
            })
        };
        remember_unwatched(pending, status);
        assert!(guard::lease(&key).is_err_and(|e| e.kind() == ErrorKind::Busy), "a running job's device was let go");
        assert!(guard::lease(&key).is_err_and(|e| e.kind() == ErrorKind::Busy), "an unreadable job's device was let go");
        assert!(guard::lease(&key).is_err_and(|e| e.kind() == ErrorKind::Resting), "a completed job kept its device");
    }

    #[test]
    fn an_unconfirmed_stop_preserves_source_and_pages_through_cleanup() {
        for source in [Source::Glass, Source::Feeder, Source::Duplex] {
            let mut scan = feeder_scan();
            scan.source = source;
            scan.fail(&stop_reason(false, false, true).0);
            scan.record_stop(None);
            let mut error = scan.finish().err().unwrap();
            error.append_detail("A folder remains.");
            assert_eq!(error.stop_outcome(), Some((source, StopOutcome::Unconfirmed)));
            assert_ne!(error.kind(), ErrorKind::Cancelled);
            assert!(error.message().contains("folder remains"));
        }
        let mut scan = feeder_scan();
        scan.files.push(("page.png".into(), vec![42]));
        scan.fail(&stop_reason(false, false, true).0);
        scan.record_stop(Some(AsyncStatus::Started));
        let kept = scan.finish().unwrap();
        assert_eq!(kept.stop, Some(StopOutcome::Unconfirmed));
        assert_eq!(kept.files[0].1, [42]);
    }

    #[test]
    fn a_stop_that_ends_in_a_jam_keeps_the_jam_with_the_stop() {
        let jam = describe(&windows::core::Error::from(windows::Win32::Devices::ImageAcquisition::WIA_ERROR_PAPER_JAM));
        for pages in [0, 1] {
            let mut scan = feeder_scan();
            scan.files.extend((0..pages).map(|n| (format!("page-{n}.png"), vec![42])));
            scan.fail(&stop_reason(false, false, true).0);
            scan.record_stop(Some(AsyncStatus::Error));
            scan.results_unavailable(AsyncStatus::Error, &jam, |_, _| panic!("a stopped scan was explained again"));
            let (code, warning, kind, stop) = match scan.finish() {
                Ok(kept) => (kept.windows_code, kept.warning.unwrap_or_default(), None, kept.stop),
                Err(error) => (error.windows_code(), error.message().to_owned(), Some(error.kind()), error.stop_outcome().map(|(_, s)| s)),
            };
            assert_eq!(code, jam.windows_code(), "the jam's code was dropped ({pages} pages)");
            assert!(warning.contains(jam.message()), "the jam went unsaid ({pages} pages): {warning}");
            assert_eq!(stop, Some(StopOutcome::Failed));
            assert!(kind.is_none_or(|kind| kind == ErrorKind::PaperJam), "{kind:?}");
        }
        // A cancel Windows confirmed stays a cancel, whatever the final list query met.
        let mut scan = feeder_scan();
        scan.fail(&stop_reason(false, false, true).0);
        scan.record_stop(Some(AsyncStatus::Canceled));
        scan.results_unavailable(AsyncStatus::Canceled, &jam, |_, _| panic!("a stopped scan was explained again"));
        assert_eq!(scan.finish().err().map(|e| e.kind()), Some(ErrorKind::Cancelled));
    }

    #[test]
    fn a_terminal_job_only_confirms_cancellation_when_windows_says_cancelled() {
        for (status, outcome) in [
            (AsyncStatus::Completed, StopOutcome::Completed),
            (AsyncStatus::Error, StopOutcome::Failed),
            (AsyncStatus::Canceled, StopOutcome::Cancelled),
        ] {
            let mut scan = feeder_scan();
            scan.fail(&stop_reason(false, false, true).0);
            scan.record_stop(Some(status));
            let error = scan.finish().err().unwrap();
            assert_eq!(error.stop_outcome(), Some((Source::Feeder, outcome)));
            assert_eq!(error.kind() == ErrorKind::Cancelled, outcome == StopOutcome::Cancelled);
        }
    }

    #[test]
    fn recovery_rejects_known_oversize_before_a_read() {
        let mut input = &b"123"[..];
        assert!(read_limited(Some(3), &mut input, 2).is_err_and(|e| e.kind() == ErrorKind::Limit));
        assert_eq!(input, b"123");
        assert!(read_limited(None, input, 2).is_err_and(|e| e.kind() == ErrorKind::Limit));
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("page");
        fs::write(&path, [1, 2, 3]).unwrap();
        assert!(read_bounded(&path, 2).is_err_and(|e| e.kind() == ErrorKind::Limit));
        assert_eq!(read_bounded(&path, 3).unwrap(), [1, 2, 3]);
    }

    #[test]
    fn probing_cropping_restores_the_original_mode() {
        use ImageScannerAutoCroppingMode as Crop;
        let mode = std::cell::Cell::new(Crop::SingleRegion);
        assert!(!probe_crop(|| Ok(mode.get()), || Ok(false), |_| panic!()).unwrap().unwrap());
        assert!(
            probe_crop(
                || Ok(mode.get()),
                || Ok(true),
                |v| {
                    mode.set(v);
                    Ok(())
                }
            )
            .unwrap()
            .unwrap()
        );
        assert_eq!(mode.get(), Crop::SingleRegion);
        assert!(probe_crop(|| Ok(Crop::Disabled), || panic!(), |_| panic!()).unwrap().unwrap());
    }

    #[test]
    fn a_fault_while_probing_cropping_is_not_read_as_a_driver_that_cannot_stop_cropping() {
        use ImageScannerAutoCroppingMode as Crop;
        let busy = || windows::core::Error::from(windows::Win32::Devices::ImageAcquisition::WIA_ERROR_BUSY);
        // The driver fails when asked whether it can stop cropping, or when told to stop: nothing was learned of what
        // it supports, and its fault is kept.
        let asked = probe_crop(|| Ok(Crop::SingleRegion), || Err(busy()), |_| panic!()).unwrap();
        assert_eq!(asked.err().map(|fault| fault.code()), Some(busy().code()), "a busy driver read as one that cannot stop cropping");
        let told = probe_crop(|| Ok(Crop::SingleRegion), || Ok(true), |_| Err(busy())).unwrap();
        assert_eq!(told.err().map(|fault| fault.code()), Some(busy().code()));
    }

    #[test]
    fn status_loss_can_recover_a_final_file_without_progress() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let path = root.join("page.png");
        fs::write(&path, [42]).unwrap();
        let error = windows::core::Error::from(windows::Win32::Devices::ImageAcquisition::WIA_ERROR_OFFLINE);
        let recovered = recover_lost(feeder_scan(), &root, hold_completed, || 0, &error, || Some(AsyncStatus::Completed), |_, _, _| panic!());
        let Followed::Ended { status: AsyncStatus::Completed, mut scan, arrived_before_cancel: None, .. } = after_status_loss(recovered, (0, 0))
        else {
            panic!("the driver list was skipped after completion");
        };
        assert!(scan.files.is_empty());
        read_files([Ok(path)], &root, &mut scan).unwrap();
        let result = scan.finish().unwrap();
        assert_eq!(result.files[0].1, [42]);
        assert!(result.warning.unwrap().contains("could not start or follow"));
    }

    #[test]
    fn opening_a_busy_scanner_skips_device_access() {
        let id = "reserved-open";
        let _held = guard::lease(&format!("windows:{id}")).unwrap().before_sending();
        assert!(WindowsScanner::open(id, "test").is_err_and(|e| e.kind() == ErrorKind::Busy));
    }

    #[test]
    fn status_loss_preserves_the_terminal_stop_without_handoff() {
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path().canonicalize().unwrap();
        let error = windows::core::Error::from(windows::Win32::Devices::ImageAcquisition::WIA_ERROR_OFFLINE);
        for (status, outcome) in [
            (AsyncStatus::Completed, StopOutcome::Completed),
            (AsyncStatus::Canceled, StopOutcome::Cancelled),
            (AsyncStatus::Error, StopOutcome::Failed),
        ] {
            let result = lost(feeder_scan(), &root, hold_completed, || 0, &error, || Some(status), |_| panic!("terminal job handed off"));
            let failure = result.err().unwrap();
            assert_eq!(failure.kind(), ErrorKind::Offline);
            assert_eq!(failure.windows_code(), Some(error.code().0));
            assert_eq!(failure.stop_outcome(), Some((Source::Feeder, outcome)));
        }
    }

    #[test]
    fn automatic_glass_requires_the_feeder_reservation_to_stay_with_the_caller() {
        let key = "unconfirmed-empty-feeder";
        let mut lease = Some(job_hold(key, key).unwrap());
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path().canonicalize().unwrap();
        let empty = windows::core::Error::from(windows::Win32::Devices::ImageAcquisition::WIA_ERROR_PAPER_EMPTY);
        let mut pending = None;
        let mut tried = Vec::new();
        let result = crate::capabilities::feeder_then_glass(Source::Auto, |source| {
            tried.push(source);
            submit(&|| false, &mut lease, || Ok(()))?;
            if source == Source::Glass {
                return Ok(feeder_scan());
            }
            lost(
                feeder_scan(),
                &root,
                hold_completed,
                || 0,
                &empty,
                || None,
                |scan| {
                    hand_over(
                        scan,
                        None,
                        &mut lease,
                        |job| {
                            pending = Some(job);
                            true
                        },
                        |_| unreachable!(),
                    );
                },
            )
        });
        assert_eq!(tried, [Source::Feeder]);
        assert_eq!(result.as_ref().err().and_then(ScanError::stop_outcome), Some((Source::Feeder, StopOutcome::Unconfirmed)));
        assert!(result.is_err_and(|e| e.kind() == ErrorKind::Busy && e.message().contains("did not confirm")));
        assert!(lease.is_none());
        assert!(guard::lease(key).is_err_and(|e| e.kind() == ErrorKind::Busy));
        pending.unwrap().lock().unwrap().release();
    }

    #[test]
    fn automatic_glass_requires_a_lease_at_submission() {
        let mut sent = false;
        let result = submit(&|| false, &mut None, || {
            sent = true;
            Ok(())
        });
        assert!(!sent);
        assert!(result.is_err_and(|e| e.kind() == ErrorKind::Busy));
    }

    #[test]
    fn a_cancel_during_configuration_submits_nothing_and_starts_no_rest() {
        let key = format!("windows-test-{}", line!());
        let mut lease = Some((guard::lease(&key).unwrap().before_sending(), None));
        let mut sent = false;
        let refused = submit(&|| true, &mut lease, || {
            sent = true;
            Ok(())
        });
        assert!(refused.is_err_and(|e| e.kind() == ErrorKind::Cancelled) && !sent, "a cancelled job reached the device");
        drop(lease);
        let next = guard::lease(&key);
        assert!(next.is_ok(), "a job never sent started the device's rest");
        if let Ok(next) = next {
            next.finished(true);
        }
        // A job not cancelled is sent.
        let mut lease = Some((guard::lease(&key).unwrap().before_sending(), None));
        assert!(submit(&|| false, &mut lease, || Ok(true)).is_ok_and(|sent| sent));
        if let Some((lease, _)) = lease {
            lease.finished(true);
        }
    }

    #[test]
    fn a_retry_through_another_route_releases_an_unwatched_job_that_has_ended() {
        // A WIA job no watcher could take holds the device; the retry comes through eSCL, which takes only the lease.
        let key = format!("windows-test-{}", line!());
        let pending = Arc::new(std::sync::Mutex::new(Outstanding { folder: None, lease: Some((guard::lease(&key).unwrap(), None)) }));
        let done = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let status: JobStatus = {
            let done = done.clone();
            Arc::new(move || Ok(if done.load(Ordering::Acquire) { AsyncStatus::Completed } else { AsyncStatus::Started }))
        };
        let refused = std::thread::Builder::new().stack_size(usize::MAX / 2);
        assert!(watch_on(refused, pending, status, Duration::ZERO).is_err(), "the watcher's thread was refused");
        assert!(guard::lease(&key).is_err_and(|e| e.kind() == ErrorKind::Busy), "the job may still run");
        // Once it has ended, the retry releases it: the device rests after a job that did not end cleanly, and is no
        // longer busy for ever.
        done.store(true, Ordering::Release);
        assert!(guard::lease(&key).is_err_and(|e| e.kind() == ErrorKind::Resting), "an ended job kept the device busy");
    }

    #[test]
    fn a_watch_that_cannot_start_keeps_the_job_for_a_later_scan_to_release() {
        let mut scan = WindowsScan {
            files: vec![("page-1.png".into(), b"page".to_vec())],
            pdf: false,
            dpi: 300.0,
            deskew: Deskew::Unavailable,
            source: Source::Feeder,
            warning: None,
            stop: None,
            windows_code: None,
            failure: None,
            counted: false,
            unread: Vec::new(),
        };
        let key = format!("windows-test-{}", line!());
        let mut lease = Some((guard::lease(&key).unwrap(), None));
        let folder = tempfile::tempdir().unwrap();
        let spool = folder.path().to_owned();
        // The job runs until `done` is set. A stack no system can reserve makes the watcher's thread fail to start.
        let done = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let status: JobStatus = {
            let done = done.clone();
            Arc::new(move || Ok(if done.load(Ordering::Acquire) { AsyncStatus::Completed } else { AsyncStatus::Started }))
        };
        let refused = std::thread::Builder::new().stack_size(usize::MAX / 2);
        hand_over(&mut scan, Some(folder), &mut lease, |_| false, |pending| watch_on(refused, pending, status, Duration::ZERO));
        // The scan still returns its page, and says the job was not watched; the job is not taken as stopped.
        assert_eq!(scan.files.len(), 1);
        assert!(scan.warning.as_deref().is_some_and(|w| w.contains("Could not start watching")), "{:?}", scan.warning);
        assert!(guard::lease(&key).is_err_and(|e| e.kind() == ErrorKind::Busy), "the job may still run");
        look_in_on_unwatched(&key);
        assert!(guard::lease(&key).is_err_and(|e| e.kind() == ErrorKind::Busy) && spool.is_dir(), "a running job keeps the device");
        // A later scan sees the job ended, and releases the device and the spool.
        done.store(true, Ordering::Release);
        look_in_on_unwatched(&key);
        assert!(!spool.exists());
        assert!(guard::lease(&key).is_err_and(|e| e.kind() == ErrorKind::Resting));
    }

    #[test]
    fn a_job_windows_loses_track_of_keeps_the_pages_it_completed() {
        let scan = || WindowsScan {
            files: Vec::new(),
            pdf: false,
            dpi: 300.0,
            deskew: Deskew::Unavailable,
            source: Source::Feeder,
            warning: None,
            stop: None,
            windows_code: None,
            failure: None,
            counted: false,
            unread: Vec::new(),
        };
        let offline = windows::core::Error::from(windows::Win32::Devices::ImageAcquisition::WIA_ERROR_OFFLINE);
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        fs::write(root.join("page-1.png"), [1, 2, 3]).unwrap();
        let mut stopped = false;
        let kept = lost(
            scan(),
            &root,
            hold_completed,
            || 1,
            &offline,
            || {
                stopped = true;
                Some(AsyncStatus::Canceled)
            },
            |_| panic!("the stop was confirmed"),
        )
        .expect("the completed page is kept");
        assert!(stopped, "the device is stopped first");
        assert_eq!(kept.stop, Some(StopOutcome::Cancelled));
        assert_eq!(kept.files.len(), 1);
        assert!(kept.warning.is_some_and(|w| w.contains("could not start or follow")));
        // A file the device completes while it is being stopped is kept too.
        let completed = std::cell::Cell::new(1);
        let finishing = || {
            // Recovery orders files by creation time and stops at a tie, so the second file is made until its time
            // differs from the first's (a new name each try: Windows can give a recreated name its old time).
            let first = fs::metadata(root.join("page-1.png")).and_then(|m| m.created()).unwrap();
            for attempt in 0..1000 {
                let path = root.join(format!("page-2-{attempt}.png"));
                fs::write(&path, [4, 5, 6]).unwrap();
                if fs::metadata(&path).and_then(|m| m.created()).unwrap() != first {
                    break;
                }
                fs::remove_file(&path).unwrap();
                std::thread::sleep(Duration::from_millis(1));
            }
            completed.set(2);
            Some(AsyncStatus::Canceled)
        };
        let kept = lost(scan(), &root, hold_completed, || completed.get(), &offline, finishing, |_| {}).expect("the completed pages are kept");
        assert_eq!(kept.files.len(), 2, "the page finished during the stop was dropped");
        // With no page completed, the reason is the scan's error.
        let empty = tempfile::tempdir().unwrap();
        let error = lost(scan(), &empty.path().canonicalize().unwrap(), hold_completed, || 0, &offline, || Some(AsyncStatus::Error), |_| {})
            .err()
            .expect("no page");
        assert_eq!(error.kind(), ErrorKind::Offline);
        assert_eq!(error.stop_outcome().map(|(_, outcome)| outcome), Some(StopOutcome::Failed));
        // A stop Windows does not confirm is said, and the spool goes to the job's completion instead of being removed.
        let mut handed_over = false;
        let kept = lost(scan(), &root, hold_completed, || 1, &offline, || None, |_| handed_over = true).expect("the completed page is kept");
        assert!(handed_over, "the spool would be removed while the driver may still write to it");
        assert!(kept.warning.is_some_and(|w| w.contains("did not confirm")));
    }

    /// Whether the volume holding `root` makes hard links, as holding completed files needs; one that does not (exFAT,
    /// FAT32) is said, and the test that needs them is not run there. The fallback has a test of its own.
    fn hard_links_supported(root: &Path) -> bool {
        let probe = root.join("hard-link-probe");
        fs::write(&probe, [0]).unwrap();
        let linked = fs::hard_link(&probe, root.join("hard-link-probe-2")).is_ok();
        let _ = fs::remove_file(root.join("hard-link-probe-2"));
        fs::remove_file(&probe).unwrap();
        linked || craft_testkit::skip::skip("the temporary folder's volume makes no hard links", craft_testkit::skip::REQUIRED_VAR)
    }

    #[test]
    fn normal_stop_retries_an_identified_file_without_another_completion() {
        use std::os::windows::fs::OpenOptionsExt;
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        spool_file(&root, "page-1.png", &[1], 0, 0);
        spool_file(&root, "page-2.png", &[2], 0, 1);
        let held = fs::OpenOptions::new().read(true).share_mode(0).open(root.join("page-1.png")).unwrap();
        let mut scan = feeder_scan();
        let ((), saved, listed, _) = stop_keeping_completed(&root, 2, &mut scan, |_, _| Err("no links".into()), || drop(held));
        assert!(saved.is_err());
        scan.fail(&ScanError::cancelled());
        fs::remove_file(root.join("page-2.png")).unwrap();
        spool_file(&root, "unfinished.png", &[3], 0, 0);
        recover_during_stop(&root, 2, &listed, 2, &mut scan, None).unwrap();
        let kept = scan.finish().unwrap();
        assert_eq!(kept.files, [("page-1.png".into(), vec![1]), ("page-2.png".into(), vec![2])]);
        assert!(kept.warning.unwrap().contains("cancelled"));
    }

    #[test]
    fn a_stop_where_links_cannot_be_made_reads_the_completed_files_first() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        fs::write(root.join("page-1.png"), [1, 2, 3]).unwrap();
        let mut scan = WindowsScan {
            files: Vec::new(),
            pdf: false,
            dpi: 300.0,
            deskew: Deskew::Unavailable,
            source: Source::Feeder,
            warning: None,
            stop: None,
            windows_code: None,
            failure: None,
            counted: false,
            unread: Vec::new(),
        };
        // A volume without hard links, and a driver that removes its file once cancelled.
        let no_links = |_: &Path, _: u32| Err::<HeldFiles, _>("hard links are not supported".to_owned());
        let stop = || fs::remove_file(root.join("page-1.png")).is_ok();
        let (stopped, saved, listed, _) = stop_keeping_completed(&root, 1, &mut scan, no_links, stop);
        assert!(stopped && saved.is_ok(), "{saved:?}");
        assert_eq!(scan.files, [("page-1.png".to_owned(), vec![1, 2, 3])], "the page went with the driver's file");
        fs::write(root.join("second.png"), [4]).unwrap();
        assert!(identified_after(&root, 1, &[], &[], 1).is_err());
        recover_during_stop(&root, 1, &listed, 2, &mut scan, None).unwrap();
        assert_eq!(scan.files[1].1, [4]);
    }

    #[test]
    fn a_lost_job_keeps_a_completed_page_the_driver_removes_when_stopped() {
        let offline = windows::core::Error::from(windows::Win32::Devices::ImageAcquisition::WIA_ERROR_OFFLINE);
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        if !hard_links_supported(&root) {
            return;
        }
        fs::write(root.join("page-1.png"), [1, 2, 3]).unwrap();
        let scan = WindowsScan {
            files: Vec::new(),
            pdf: false,
            dpi: 300.0,
            deskew: Deskew::Unavailable,
            source: Source::Feeder,
            warning: None,
            stop: None,
            windows_code: None,
            failure: None,
            counted: false,
            unread: Vec::new(),
        };
        // As a driver may once cancelled: its completed file goes.
        let removing = || {
            fs::remove_file(root.join("page-1.png")).unwrap();
            Some(AsyncStatus::Canceled)
        };
        let kept = lost(scan, &root, hold_completed, || 1, &offline, removing, |_| {}).expect("the page completed before the stop is kept");
        assert_eq!(kept.files, [("page-1.png".to_owned(), vec![1, 2, 3])]);
    }

    #[test]
    fn a_lost_job_where_links_cannot_be_made_reads_its_pages_before_the_stop_removes_them() {
        let offline = windows::core::Error::from(windows::Win32::Devices::ImageAcquisition::WIA_ERROR_OFFLINE);
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        fs::write(root.join("page-1.png"), [1, 2, 3]).unwrap();
        let scan = WindowsScan {
            files: Vec::new(),
            pdf: false,
            dpi: 300.0,
            deskew: Deskew::Unavailable,
            source: Source::Feeder,
            warning: None,
            stop: None,
            windows_code: None,
            failure: None,
            counted: false,
            unread: Vec::new(),
        };
        // A volume without hard links, and a driver that removes its completed file once stopped while the device
        // completes a second page.
        let no_links = |_: &Path, _: u32| Err::<HeldFiles, _>("hard links are not supported".to_owned());
        let completed = std::cell::Cell::new(1);
        let stop = || {
            fs::remove_file(root.join("page-1.png")).unwrap();
            fs::write(root.join("page-2.png"), [4, 5, 6]).unwrap();
            completed.set(2);
            Some(AsyncStatus::Canceled)
        };
        let kept = lost(scan, &root, no_links, || completed.get(), &offline, stop, |_| {}).expect("the completed pages are kept");
        let names: Vec<_> = kept.files.iter().map(|(name, _)| name.as_str()).collect();
        assert_eq!(names, ["page-1.png", "page-2.png"], "a page went with the driver's file, or the later one was dropped");
        assert_eq!(kept.files[0].1, [1, 2, 3]);
    }

    #[test]
    fn a_lost_job_whose_first_page_cannot_be_read_still_keeps_the_page_completed_during_the_stop() {
        let offline = windows::core::Error::from(windows::Win32::Devices::ImageAcquisition::WIA_ERROR_OFFLINE);
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        // A first page over the per-file limit, sized without writing its bytes.
        fs::File::create(root.join("page-1.png")).unwrap().set_len(129 * 1024 * 1024).unwrap();
        let scan = WindowsScan {
            files: Vec::new(),
            pdf: false,
            dpi: 300.0,
            deskew: Deskew::Unavailable,
            source: Source::Feeder,
            warning: None,
            stop: None,
            windows_code: None,
            failure: None,
            counted: false,
            unread: Vec::new(),
        };
        // A volume without hard links, and a driver that removes its completed file once stopped while the device
        // completes a second page.
        let no_links = |_: &Path, _: u32| Err::<HeldFiles, _>("hard links are not supported".to_owned());
        let completed = std::cell::Cell::new(1);
        let stop = || {
            fs::remove_file(root.join("page-1.png")).unwrap();
            fs::write(root.join("page-2.png"), [4, 5, 6]).unwrap();
            completed.set(2);
            Some(AsyncStatus::Canceled)
        };
        let kept = lost(scan, &root, no_links, || completed.get(), &offline, stop, |_| {}).expect("the page completed during the stop is kept");
        assert_eq!(kept.files, [("page-2.png".to_owned(), vec![4, 5, 6])]);
        let warning = kept.warning.unwrap_or_default();
        assert!(warning.contains("data limit"), "the first page's failure is not said: {warning}");
    }

    /// A spool file holding `bytes`, or `len` zero bytes when `bytes` is empty, created `second` seconds into the
    /// scan, so the order the driver completed the files in does not rest on how fast the test wrote them.
    fn spool_file(root: &Path, name: &str, bytes: &[u8], len: u64, second: u64) {
        use std::os::windows::fs::FileTimesExt;
        let path = root.join(name);
        fs::write(&path, bytes).unwrap();
        let file = fs::File::options().write(true).open(&path).unwrap();
        if bytes.is_empty() {
            file.set_len(len).unwrap();
        }
        let start = std::time::SystemTime::now() - Duration::from_secs(600);
        file.set_times(fs::FileTimes::new().set_created(start + Duration::from_secs(second))).unwrap();
    }

    fn feeder_scan() -> WindowsScan {
        WindowsScan {
            files: Vec::new(),
            pdf: false,
            dpi: 300.0,
            deskew: Deskew::Unavailable,
            source: Source::Feeder,
            warning: None,
            stop: None,
            windows_code: None,
            failure: None,
            counted: false,
            unread: Vec::new(),
        }
    }

    #[test]
    fn the_windows_code_comes_from_the_failure_whose_kind_the_scan_reports() {
        // The first failure decides the scan's kind; a later one only adds to the warning. Its code must come with it,
        // so kind and code describe one failure.
        let first = describe(&windows::core::Error::from(windows::Win32::Foundation::E_FAIL));
        let later = describe(&windows::core::Error::from(windows::Win32::Devices::ImageAcquisition::WIA_ERROR_BUSY));
        let mut scan = feeder_scan();
        scan.fail(&first);
        scan.fail(&later);
        let Err(failed) = scan.finish() else { panic!("a scan with no page succeeded") };
        assert_eq!((failed.kind(), failed.windows_code()), (first.kind(), first.windows_code()));
    }

    #[test]
    fn a_completed_file_that_could_not_be_read_still_counts_when_the_stops_files_are_chosen() {
        let offline = windows::core::Error::from(windows::Win32::Devices::ImageAcquisition::WIA_ERROR_OFFLINE);
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        // A first page over the per-file limit. The stop removes it and the device completes a second page; a third,
        // still being written, is in the spool too.
        spool_file(&root, "page-1.png", &[], 129 * 1024 * 1024, 0);
        let no_links = |_: &Path, _: u32| Err::<HeldFiles, _>("hard links are not supported".to_owned());
        let completed = std::cell::Cell::new(1);
        let stop = || {
            fs::remove_file(root.join("page-1.png")).unwrap();
            spool_file(&root, "page-2.png", &[4, 5, 6], 0, 1);
            spool_file(&root, "page-3.png", &[7], 0, 2);
            completed.set(2);
            Some(AsyncStatus::Canceled)
        };
        let kept = lost(feeder_scan(), &root, no_links, || completed.get(), &offline, stop, |_| {}).expect("the completed page is kept");
        assert_eq!(kept.files, [("page-2.png".to_owned(), vec![4, 5, 6])], "an unfinished file was taken for a completed one");
    }

    #[test]
    fn a_completed_file_the_stop_lets_go_of_is_read_after_it_in_its_place() {
        use std::os::windows::fs::OpenOptionsExt;
        let offline = windows::core::Error::from(windows::Win32::Devices::ImageAcquisition::WIA_ERROR_OFFLINE);
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        // The driver still holds the first completed page open, shared with nobody, so it cannot be read before the
        // stop; the second reads. The stop lets go of the first and the device completes a third page.
        spool_file(&root, "page-1.png", &[1, 2, 3], 0, 0);
        spool_file(&root, "page-2.png", &[4, 5, 6], 0, 1);
        let held = fs::OpenOptions::new().read(true).share_mode(0).open(root.join("page-1.png")).unwrap();
        let no_links = |_: &Path, _: u32| Err::<HeldFiles, _>("hard links are not supported".to_owned());
        let completed = std::cell::Cell::new(2);
        let (spool, total) = (&root, &completed);
        let stop = move || {
            drop(held);
            spool_file(spool, "page-3.png", &[7, 8, 9], 0, 2);
            total.set(3);
            Some(AsyncStatus::Canceled)
        };
        let kept = lost(feeder_scan(), &root, no_links, || completed.get(), &offline, stop, |_| {}).expect("the completed pages are kept");
        let names: Vec<_> = kept.files.iter().map(|(name, _)| name.as_str()).collect();
        assert_eq!(names, ["page-1.png", "page-2.png", "page-3.png"], "a page that became readable after the stop was dropped, or is out of place");
    }

    #[test]
    fn a_completed_file_that_cannot_be_read_does_not_keep_the_files_after_it_from_being_recovered() {
        let offline = windows::core::Error::from(windows::Win32::Devices::ImageAcquisition::WIA_ERROR_OFFLINE);
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        // A first page over the per-file limit and a second one that reads, both completed before the stop; the stop
        // leaves both in the spool, and the device completes a third page.
        spool_file(&root, "page-1.png", &[], 129 * 1024 * 1024, 0);
        spool_file(&root, "page-2.png", &[1, 2, 3], 0, 1);
        let no_links = |_: &Path, _: u32| Err::<HeldFiles, _>("hard links are not supported".to_owned());
        let completed = std::cell::Cell::new(2);
        let stop = || {
            spool_file(&root, "page-3.png", &[4, 5, 6], 0, 2);
            completed.set(3);
            Some(AsyncStatus::Canceled)
        };
        let kept = lost(feeder_scan(), &root, no_links, || completed.get(), &offline, stop, |_| {}).expect("the readable pages are kept");
        let names: Vec<_> = kept.files.iter().map(|(name, _)| name.as_str()).collect();
        assert_eq!(names, ["page-2.png", "page-3.png"], "a page after the unreadable one was dropped");
        let warning = kept.warning.unwrap_or_default();
        assert!(warning.contains("data limit"), "the unreadable page's failure is not said: {warning}");
    }

    #[test]
    fn a_held_file_that_cannot_be_read_does_not_keep_the_held_files_after_it_from_being_recovered() {
        let offline = windows::core::Error::from(windows::Win32::Devices::ImageAcquisition::WIA_ERROR_OFFLINE);
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        if !hard_links_supported(&root) {
            return;
        }
        // As above, with the completed pages held by links: a first page over the per-file limit, a second that reads,
        // and a third the device completes during the stop.
        spool_file(&root, "page-1.png", &[], 129 * 1024 * 1024, 0);
        spool_file(&root, "page-2.png", &[1, 2, 3], 0, 1);
        let completed = std::cell::Cell::new(2);
        let stop = || {
            spool_file(&root, "page-3.png", &[4, 5, 6], 0, 2);
            completed.set(3);
            Some(AsyncStatus::Canceled)
        };
        let kept = lost(feeder_scan(), &root, hold_completed, || completed.get(), &offline, stop, |_| {}).expect("the readable pages are kept");
        let names: Vec<_> = kept.files.iter().map(|(name, _)| name.as_str()).collect();
        assert_eq!(names, ["page-2.png", "page-3.png"], "a held page after the unreadable one was dropped");
        let warning = kept.warning.unwrap_or_default();
        assert!(warning.contains("data limit"), "the unreadable page's failure is not said: {warning}");
    }

    #[test]
    fn recovery_keeps_no_more_than_the_file_limit_and_a_kept_file_takes_no_other_place() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        // A pass before the stop kept the most files a scan returns; the stop completed one more.
        let mut scan = feeder_scan();
        scan.files = (1..=MOST_FILES).map(|n| (format!("page-{n}.png"), vec![1])).collect();
        fs::write(root.join("page-1.png"), [1]).unwrap();
        fs::write(root.join("page-513.png"), [2]).unwrap();
        let result = read_each(vec![root.join("page-1.png"), root.join("page-513.png")], &root, &mut scan);
        assert!(result.is_err_and(|e| e.kind() == ErrorKind::Limit), "a file past the limit went unsaid");
        assert_eq!(scan.files.len(), MOST_FILES, "more files than the limit were kept");
        // Below the limit, a file read again is not kept twice.
        let mut scan = feeder_scan();
        scan.files = vec![("page-1.png".to_owned(), vec![1])];
        read_each(vec![root.join("page-1.png"), root.join("page-513.png")], &root, &mut scan).unwrap();
        let names: Vec<_> = scan.files.iter().map(|(name, _)| name.as_str()).collect();
        assert_eq!(names, ["page-1.png", "page-513.png"]);
    }

    #[test]
    fn a_file_known_to_be_completed_is_tried_again_when_later_files_were_created_at_its_moment() {
        let at = |second| std::time::UNIX_EPOCH + Duration::from_secs(second);
        let [a, b, c] = ["a.png", "b.png", "c.png"].map(|name| Path::new("spool").join(name));
        // a was listed as completed before the stop and could not be read then; b completed during the stop and c is
        // still being written.
        let known = [std::ffi::OsString::from("a.png")];
        let one_moment = vec![(at(0), a.clone()), (at(0), b.clone()), (at(0), c.clone())];
        let more = completed_after(|| Ok(one_moment.clone()), &known, &[], 2).unwrap();
        assert_eq!(more, std::slice::from_ref(&a), "only the file already known is certain: b and c cannot be told apart");
        let told_apart = vec![(at(0), a.clone()), (at(0), b.clone()), (at(1), c)];
        assert_eq!(completed_after(|| Ok(told_apart.clone()), &known, &[], 2).unwrap(), [a, b]);
    }

    #[test]
    fn a_held_file_the_driver_still_has_open_at_the_stop_is_read_through_its_link_once_the_driver_lets_go() {
        use std::os::windows::fs::OpenOptionsExt;
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        if !hard_links_supported(&root) {
            return;
        }
        fs::write(root.join("page-1.png"), [1, 2, 3]).unwrap();
        // As the stop is asked for, the driver still has its completed file open and shares it with no one.
        let busy = fs::OpenOptions::new().read(true).share_mode(0).open(root.join("page-1.png")).unwrap();
        let mut scan = feeder_scan();
        let ((), saved, _, unread) = stop_keeping_completed(&root, 1, &mut scan, hold_completed, || ());
        assert!(saved.is_err() && scan.files.is_empty(), "{saved:?}");
        // Once stopped, the driver closes its file and removes it.
        drop(busy);
        fs::remove_file(root.join("page-1.png")).unwrap();
        unread.expect("the link is kept").read(&mut scan).expect("the held bytes are read");
        assert_eq!(scan.files, [("page-1.png".to_owned(), vec![1, 2, 3])]);
    }

    #[test]
    fn a_held_file_removed_after_the_spool_is_listed_does_not_let_an_unfinished_one_in() {
        let at = |second| std::time::UNIX_EPOCH + Duration::from_secs(second);
        let spool = Path::new("spool");
        // a was held; b completed during the stop; c is still being written. The driver removes a just after the spool
        // is listed, so any later listing would no longer show it.
        let mut listings = vec![
            vec![(at(1), spool.join("b.png")), (at(2), spool.join("c.png"))],
            vec![(at(0), spool.join("a.png")), (at(1), spool.join("b.png")), (at(2), spool.join("c.png"))],
        ];
        let list = || Ok(listings.pop().unwrap_or_default());
        let held = [std::ffi::OsString::from("a.png")];
        let more = completed_after(list, &held, &held, 2).unwrap();
        assert_eq!(more, [spool.join("b.png")], "a file still being written was taken for a completed one");
    }

    #[test]
    fn a_feeder_offers_the_largest_page_size_it_takes_not_the_one_selected() {
        let (letter, legal) = (Size { Width: 8.5, Height: 11.0 }, Size { Width: 8.5, Height: 14.0 });
        let a3 = Size { Width: 297.0 / 25.4, Height: 420.0 / 25.4 };
        // Letter is selected and page-size detection is off, so the feeder reports Letter's area until another size is
        // chosen. It takes Legal and A3, a size no fixed paper names, and cannot say whether it takes A4.
        let selected = std::cell::Cell::new(PrintMediaSize::NorthAmericaLetter);
        let (full, best, areas) = largest_area(
            letter,
            |size, _| if size == PrintMediaSize::IsoA4 { Err("busy") } else { Ok(true) },
            |size, _| {
                selected.set(size);
                Ok(())
            },
            || {
                Ok(match selected.get() {
                    PrintMediaSize::NorthAmericaLegal => legal,
                    PrintMediaSize::IsoA3 => a3,
                    _ => letter,
                })
            },
        );
        assert_eq!(best.map(|(size, _)| size), Some(PrintMediaSize::IsoA3));
        assert!(full.Height >= a3.Height && full.Width >= a3.Width, "the feeder's A3 area was left out: {full:?}");
        assert!(areas.contains(&legal), "the feeder's Legal area was left out: {areas:?}");
    }

    #[test]
    fn fixed_paper_offers_use_the_unrounded_driver_limit() {
        for width in [8.498, 8.496] {
            let area = Size { Width: width, Height: 11.0 };
            let caps = Capabilities { model: String::new(), profiles: area_profiles(Source::Glass, (1, 1), &[area], Colour::Gray, vec![300]) };
            let offered = caps.papers(Source::Glass, Colour::Gray, 300);
            assert_eq!(offered.contains(&crate::Paper::Letter), region_for(crate::Paper::Letter, area).is_some());
            assert!(offered.contains(&crate::Paper::Full));
            assert_eq!(caps.profiles[0].region(Settings::new(Source::Glass, 300, Colour::Gray, crate::Paper::Full)), Some(extent(area)));
        }
    }

    #[test]
    fn letter_and_a4_are_both_available_without_legal() {
        let letter = Size { Width: 8.5, Height: 11.0 };
        let a4 = Size { Width: 210.0 / 25.4, Height: 297.0 / 25.4 };
        let selected = std::cell::Cell::new(letter);
        let (full, _, areas) = largest_area(
            letter,
            |size, _| Ok::<_, ()>(size != PrintMediaSize::NorthAmericaLegal),
            |size, _| {
                selected.set(if size == PrintMediaSize::IsoA4 { a4 } else { letter });
                Ok(())
            },
            || Ok(selected.get()),
        );
        assert_eq!(full, a4);
        let caps = crate::Capabilities { model: String::new(), profiles: area_profiles(Source::Feeder, (1, 1), &areas, Colour::Gray, vec![300]) };
        let offered = caps.papers(Source::Feeder, Colour::Gray, 300);
        for paper in [crate::Paper::Letter, crate::Paper::A4] {
            assert!(offered.contains(&paper) && caps.supports(Settings::new(Source::Feeder, 300, Colour::Gray, paper)));
        }
        assert!(!offered.contains(&crate::Paper::Legal));
    }

    #[test]
    fn a_fixed_paper_selects_its_feeder_page_size_before_the_area_is_read() {
        let selected = std::cell::Cell::new(None);
        let select = |size| {
            selected.set(Some(size));
            Ok::<_, &str>(())
        };
        assert!(select_page_size(crate::Paper::Legal, |_| Ok(true), select));
        assert_eq!(selected.get(), Some(PrintMediaSize::NorthAmericaLegal), "Legal was checked against another size's area");
        // The whole scan area has no page size, and a size the driver does not take keeps the selection.
        selected.set(None);
        assert!(!select_page_size(crate::Paper::Full, |_| Ok(true), select));
        assert!(!select_page_size(crate::Paper::A4, |_| Ok(false), select));
        assert_eq!(selected.get(), None);
    }

    #[test]
    fn a_two_sided_scan_is_refused_on_a_feeder_that_scans_one_side() {
        let sides = |source: Source, can: bool| {
            let set = std::cell::Cell::new(None);
            let result = feeder_sides(
                source,
                || Ok(can),
                |both| {
                    set.set(Some(both));
                    Ok(())
                },
            );
            (result, set.get())
        };
        let (refused_both, set) = sides(Source::Duplex, false);
        assert!(refused_both.is_err() && set.is_none(), "a one-sided feeder was left to scan the fronts alone");
        assert_eq!(sides(Source::Feeder, false), (Ok(()), None), "a one-sided scan needs no switch");
        assert_eq!(sides(Source::Duplex, true), (Ok(()), Some(true)));
        assert_eq!(sides(Source::Feeder, true), (Ok(()), Some(false)));
    }

    #[test]
    fn a_failed_scans_warning_joins_its_reason_and_the_recovery_detail_as_two_sentences() {
        let scan = || WindowsScan {
            files: Vec::new(),
            pdf: false,
            dpi: 300.0,
            deskew: Deskew::Unavailable,
            source: Source::Feeder,
            warning: None,
            stop: None,
            windows_code: None,
            failure: None,
            counted: false,
            unread: Vec::new(),
        };
        let detail = || Err(ScanError::new(ErrorKind::Limit, "The scan reached the data limit."));
        for reason in ["The scanner is not connected or is turned off.", "The scanner is not connected or is turned off"] {
            let mut failed = scan();
            failed.failed_with(&ScanError::new(ErrorKind::Offline, reason), detail());
            let warning = failed.warning.unwrap_or_default();
            assert!(warning.contains("turned off. The scan reached"), "the two sentences are not joined by one period: {warning}");
        }
    }

    #[test]
    fn final_list_reuses_saved_bytes_and_a_partial_list_preserves_the_snapshot() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let mut scan = WindowsScan {
            files: vec![("front.png".into(), vec![1])],
            pdf: false,
            dpi: 300.0,
            deskew: Deskew::NotAsked,
            source: Source::Glass,
            warning: None,
            stop: None,
            windows_code: None,
            failure: None,
            counted: false,
            unread: Vec::new(),
        };
        assert!(read_files([Err("final list unavailable".into())], &root, &mut scan).is_err());
        assert_eq!(scan.files, [("front.png".to_owned(), vec![1])]);
        fs::write(root.join("back.png"), [2]).unwrap();
        read_files([Ok(root.join("back.png")), Ok(root.join("front.png"))], &root, &mut scan).unwrap();
        assert_eq!(scan.files, [("back.png".to_owned(), vec![2]), ("front.png".to_owned(), vec![1])]);
        assert!(scan.all_files_arrived(&["front.png".into(), "back.png".into()]));
        assert!(!scan.all_files_arrived(&["front.png".into()]));
        fs::write(root.join("front.png"), [9]).unwrap();
        let failed = [Ok(root.join("front.png")), Ok(root.join("back.png")), Ok(root.join("front.png")), Err("last file unavailable".into())];
        assert!(read_files(failed, &root, &mut scan).is_err());
        // The list's order for the files it reached, each once. The list named the front page, so its file is complete
        // and was read again: those bytes are kept though a later entry failed.
        assert_eq!(scan.files, [("front.png".to_owned(), vec![9]), ("back.png".to_owned(), vec![2])]);
    }

    #[test]
    fn a_saved_page_whose_file_is_there_but_cannot_be_read_fails_the_list_and_keeps_its_bytes() {
        use std::os::windows::fs::OpenOptionsExt;
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let front = root.join("front.png");
        fs::write(&front, [9]).unwrap();
        let mut scan = WindowsScan { files: vec![("front.png".into(), vec![1])], counted: true, ..feeder_scan() };
        // Another program holds the file and shares it with no one.
        let held = fs::OpenOptions::new().read(true).share_mode(0).open(&front).unwrap();
        assert!(read_files([Ok(front.clone())], &root, &mut scan).is_err(), "a list whose page could not be read again was taken as read in full");
        assert_eq!(scan.files, [("front.png".to_owned(), vec![1])]);
        drop(held);
        // A file the driver removed is another matter: the saved bytes are all there is, and the list stands.
        fs::remove_file(&front).unwrap();
        read_files([Ok(front)], &root, &mut scan).unwrap();
        assert_eq!(scan.files, [("front.png".to_owned(), vec![1])]);
        assert!(scan.counted, "a page the list could not confirm no longer rests on the count");
        // A file that cannot even be looked at is not known to be removed: Windows refuses this name outright, which
        // is no word that the file is gone. The saved bytes stay and the list fails, as for the held file.
        let unknown = "pa?ge.png";
        let mut scan = WindowsScan { files: vec![(unknown.into(), vec![1])], counted: true, ..feeder_scan() };
        let looked = fs::symlink_metadata(root.join(unknown)).expect_err("Windows takes no such name");
        assert_ne!(looked.kind(), std::io::ErrorKind::NotFound, "the lookup's failure reads as a removed file");
        assert!(read_files([Ok(root.join(unknown))], &root, &mut scan).is_err(), "a page that could not be looked at was taken as removed");
        assert_eq!(scan.files, [(unknown.to_owned(), vec![1])]);
    }

    #[test]
    fn an_empty_final_list_does_not_cost_the_completed_files_still_in_the_scan_folder() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let page = |number: u8| (format!("page-{number}.png"), vec![number]);
        for number in [1, 2] {
            fs::write(root.join(page(number).0), [number]).unwrap();
        }
        // Windows counted two completed files, then listed none.
        let mut listed_none = feeder_scan();
        listed_none.nothing_delivered(2);
        listed_none.keep_unreturned(&root, 2);
        let kept = listed_none.finish().expect("the completed pages are kept");
        assert_eq!(kept.files, [page(1), page(2)]);
        assert!(kept.warning.is_some_and(|w| w.contains(COUNTED)), "pages kept on the count alone were returned as confirmed");
        // A page saved before a stop, which the driver has since removed, is counted and not looked for again.
        fs::remove_file(root.join(page(1).0)).unwrap();
        let mut stopped = WindowsScan { files: vec![page(1)], ..feeder_scan() };
        stopped.keep_unreturned(&root, 2);
        assert_eq!(stopped.files, [page(1), page(2)]);
        // Nothing counted, nothing read: an empty feeder stays one.
        let mut empty = feeder_scan();
        empty.nothing_delivered(0);
        empty.keep_unreturned(&root, 0);
        assert_eq!(empty.finish().err().map(|e| e.kind()), Some(ErrorKind::FeederEmpty));
    }

    #[test]
    fn a_link_put_in_a_scan_files_place_is_refused_not_followed() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let elsewhere = tempfile::tempdir().unwrap();
        fs::write(elsewhere.path().join("other.txt"), [9]).unwrap();
        fs::write(root.join("page-1.png"), [1]).unwrap();
        assert_eq!(read_bounded(&root.join("page-1.png"), 16).ok(), Some(vec![1]));
        // Another program swaps the file, whose path was checked, for a link to a file elsewhere.
        fs::remove_file(root.join("page-1.png")).unwrap();
        if std::os::windows::fs::symlink_file(elsewhere.path().join("other.txt"), root.join("page-1.png")).is_err()
            && !craft_testkit::skip::skip("this user may not make symbolic links", craft_testkit::skip::REQUIRED_VAR)
        {
            return;
        }
        assert!(read_bounded(&root.join("page-1.png"), 16).is_err(), "a link was followed out of the scan folder");
    }

    #[test]
    fn a_final_list_that_names_only_some_completed_files_does_not_cost_the_others_still_in_the_scan_folder() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let page = |number: u8| (format!("page-{number}.png"), vec![number]);
        for number in [1, 2, 3] {
            spool_file(&root, &page(number).0, &[number], 0, u64::from(number));
        }
        // Windows counted three completed files, and its list, read in full, names only the second.
        let mut scan = feeder_scan();
        read_files([Ok(root.join(page(2).0))], &root, &mut scan).unwrap();
        assert!(scan.keep_unreturned(&root, 3));
        assert_eq!(scan.files, [page(1), page(2), page(3)], "the pages the list left out are not in their places");
        assert!(scan.warning.is_some(), "pages the list did not name were returned as a clean scan");
        // A counted file the driver removed is not there to read: the list is the whole scan, and nothing is said.
        fs::remove_file(root.join(page(3).0)).unwrap();
        let mut whole = feeder_scan();
        read_files([Ok(root.join(page(1).0)), Ok(root.join(page(2).0))], &root, &mut whole).unwrap();
        assert!(!whole.keep_unreturned(&root, 3));
        assert_eq!((whole.files, whole.warning), (vec![page(1), page(2)], None));
    }

    #[test]
    fn a_final_list_that_leaves_out_a_saved_page_keeps_the_page_in_its_place_and_is_not_the_whole_scan() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let page = |number: u8| (format!("page-{number}.png"), vec![number]);
        let saved = || WindowsScan { files: vec![page(1), page(2), page(3)], ..feeder_scan() };
        let listed = |numbers: &[u8]| numbers.iter().map(|number| Ok(root.join(page(*number).0))).collect::<Vec<_>>();
        fs::write(root.join("page-4.png"), [4]).unwrap();
        // The driver removed the first two saved pages once stopped, and lists the third with one finished since.
        let mut removed = saved();
        read_files(listed(&[3, 4]), &root, &mut removed).expect_err("a list without two saved pages was taken as the whole scan");
        assert_eq!(removed.files, [page(1), page(2), page(3), page(4)]);
        // A saved page the list leaves out between two it names goes back between them.
        let mut between = saved();
        assert!(read_files(listed(&[1, 3]), &root, &mut between).is_err());
        assert_eq!(between.files, [page(1), page(2), page(3)]);
        // A list that names every saved page is the whole scan, in the list's order. The driver removed the files, so
        // the bytes are those saved at the stop, which the list does not confirm.
        let mut whole = WindowsScan { counted: true, ..saved() };
        read_files(listed(&[3, 1, 2]), &root, &mut whole).expect("every saved page is listed");
        assert_eq!(whole.files, [page(3), page(1), page(2)]);
        assert!(
            whole.finish().is_ok_and(|scan| scan.warning.is_some_and(|w| w.contains(COUNTED))),
            "saved bytes no file confirmed were returned as confirmed"
        );
        // A file the driver finished after the stop is read again where the list names it: the bytes saved while it was
        // still being written are not returned, and the pages read this way no longer rest on the count.
        for number in [1, 2, 3] {
            fs::write(root.join(page(number).0), [number, number]).unwrap();
        }
        let mut finished = WindowsScan { counted: true, ..saved() };
        read_files(listed(&[1, 2, 3]), &root, &mut finished).expect("every saved page is listed");
        assert_eq!(finished.files[0], ("page-1.png".to_owned(), vec![1, 1]), "the bytes saved before the file was finished were returned");
        assert!(
            finished.finish().is_ok_and(|scan| scan.warning.is_none()),
            "pages read from the files the list named were still said to rest on the count"
        );
    }

    #[test]
    fn a_file_the_final_list_named_that_is_gone_leaves_no_place_for_an_unfinished_one() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        // Windows completed two files and its list names both. The second is gone when it is read, and the file of
        // a third page, which the driver had not finished, is still in the spool.
        fs::write(root.join("page-1.png"), [1]).unwrap();
        fs::write(root.join("page-3.png"), [3]).unwrap();
        let mut scan = feeder_scan();
        let listed = ["page-1.png", "page-2.png"];
        let error = read_files(listed.map(|name| Ok(root.join(name))), &root, &mut scan).expect_err("the second file is gone");
        scan.keep_unlisted(&root, 2, &error, &listed.map(Into::into));
        assert_eq!(scan.files, [("page-1.png".to_owned(), vec![1])], "an unfinished file took the place of a completed one that was gone");
    }

    #[test]
    fn an_entry_the_final_list_cannot_name_gets_no_place_after_a_stop() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        // Windows completed two files. The driver removed the first, whose entry the list cannot give; the second is
        // read, and the file of a third page, which the driver had not finished, is still in the spool.
        fs::write(root.join("page-2.png"), [2]).unwrap();
        fs::write(root.join("page-3.png"), [3]).unwrap();
        let kept = |completed: bool| {
            let mut scan = feeder_scan();
            let listed = [Err("the entry is unavailable".into()), Ok(root.join("page-2.png"))];
            let error = read_files(listed, &root, &mut scan).expect_err("an entry failed");
            scan.keep_unlisted(&root, recoverable(2, 2, 1, completed), &error, &["page-2.png".into()]);
            scan.files.into_iter().map(|(name, _)| name).collect::<Vec<_>>()
        };
        assert_eq!(kept(false), ["page-2.png"], "an unfinished file took the place of an entry the list could not name");
        // A job that completed left no unfinished file: the entry's place goes to the file still in its folder.
        assert_eq!(kept(true), ["page-2.png", "page-3.png"]);
        // That file is kept on the count alone, which the scan says: nothing named it.
        let mut scan = feeder_scan();
        let error = read_files([Err("the entry is unavailable".into()), Ok(root.join("page-2.png"))], &root, &mut scan).expect_err("an entry failed");
        scan.keep_unlisted(&root, recoverable(2, 2, 1, true), &error, &["page-2.png".into()]);
        let warning = scan.finish().expect("both files are kept").warning;
        assert!(warning.is_some_and(|w| w.contains(COUNTED)), "a file taken for an entry the list could not name was returned as confirmed");
    }

    #[test]
    fn unconfirmed_stop_leaves_unread_links_after_the_job_and_retry_cleanup() {
        use std::os::windows::fs::OpenOptionsExt;

        for status_lost in [false, true] {
            let parent = tempfile::tempdir().unwrap();
            if !hard_links_supported(parent.path()) {
                return;
            }
            let mut spool = Spool::create(parent.path()).unwrap();
            let spool_path = spool.path().to_owned();
            let pages = spool_path.join("pages");
            fs::create_dir(&pages).unwrap();
            let root = pages.canonicalize().unwrap();
            let original = root.join("page-1.png");
            fs::write(&original, [1, 2, 3]).unwrap();
            let mut busy = None;
            let mut pending = None;
            let key = if status_lost { "recover-lost-held-pages" } else { "recover-stopped-held-pages" };
            let mut lease = Some((guard::lease(key).unwrap(), None));
            let mut handoff = |scan: &mut WindowsScan, held, total| {
                report_pending_recovery(scan, held, total, &spool_path);
                hand_over(
                    scan,
                    spool.hand_over(),
                    &mut lease,
                    |job| {
                        pending = Some(job);
                        true
                    },
                    |_| unreachable!("the completion handler was installed"),
                );
            };
            let lock_page = || fs::OpenOptions::new().read(true).share_mode(0).open(&original).unwrap();
            let result = if status_lost {
                let error = windows::core::Error::empty();
                recover_lost(
                    feeder_scan(),
                    &root,
                    |root, count| super::hold_completed(root, count, parent.path(), None),
                    || 1,
                    &error,
                    || {
                        busy = Some(lock_page());
                        None
                    },
                    handoff,
                )
                .finish()
            } else {
                let mut scan = feeder_scan();
                let (_, saved, _, held) = stop_keeping_completed(
                    &root,
                    1,
                    &mut scan,
                    |root, count| super::hold_completed(root, count, parent.path(), None),
                    || busy = Some(lock_page()),
                );
                assert!(saved.is_err());
                let held = held.expect("the completed candidate was linked before cancel");
                assert!(held.read(&mut scan).is_err(), "the driver still had the page open after the grace");
                scan.record_stop(None);
                handoff(&mut scan, Some(held), 1);
                scan.finish()
            };
            let error = result.err().expect("no readable pages were returned");
            assert_eq!(error.stop_outcome(), Some((Source::Feeder, StopOutcome::Unconfirmed)));
            assert!(error.message().contains("craft-recovery-"), "{error}");
            let recovery = fs::read_dir(parent.path())
                .unwrap()
                .map(|entry| entry.unwrap())
                .find(|entry| entry.file_name().to_string_lossy().starts_with("craft-recovery-"))
                .expect("the warning has a durable recovery folder")
                .path();
            assert!(error.message().contains(recovery.file_name().unwrap().to_str().unwrap()));
            assert!(guard::lease(key).is_err_and(|e| e.kind() == ErrorKind::Busy));
            assert!(scan_folder_in_use(&spool_path));
            let cleanup = spool.cleanup().expect("the original job is still pending");
            assert!(cleanup.contains(spool_path.file_name().unwrap().to_str().unwrap()));

            drop(busy.take());
            fs::remove_file(&original).unwrap();
            pending.unwrap().lock().unwrap().release();
            assert!(!spool_path.exists());
            assert!(guard::lease(key).is_err_and(|e| e.kind() == ErrorKind::Resting));
            assert_eq!(read_bounded(&recovery.join("page-1.png"), MOST_FILE_BYTES).unwrap(), [1, 2, 3]);

            retry_leftovers();
            let retry = Spool::create(parent.path()).unwrap();
            let path = retry.path().to_owned();
            assert!(retry.cleanup().is_none());
            assert!(!path.exists());
            assert!(recovery.join("page-1.png").exists(), "the next scan deleted a pending recovery");
        }
    }

    /// How the job is stopped in the late-completion tests: Windows lost track of it (`recover_lost`), or the caller
    /// cancelled it and Windows did not confirm the stop (`stop_keeping_completed`, then `recover_during_stop`).
    #[derive(Clone, Copy)]
    enum Stopping {
        StatusLost,
        Cancelled,
    }

    /// Fail the test, with the reason, when the volume holding `root` makes no hard links: holding completed pages needs
    /// them, so the test cannot run there and must not pass as if it had.
    fn require_hard_links(root: &Path) {
        let probe = root.join("hard-link-probe");
        fs::write(&probe, [0]).unwrap();
        let linked = fs::hard_link(&probe, root.join("hard-link-probe-2"));
        let _ = fs::remove_file(root.join("hard-link-probe-2"));
        fs::remove_file(&probe).unwrap();
        if let Err(error) = linked {
            panic!("this test needs hard links (NTFS), and the temporary folder's volume made none: {error}");
        }
    }

    /// A page the driver completes during the cancel grace is kept after the spool goes, and a page still being written
    /// is not. Only the first page is delivered before the stop, and the stop is not confirmed, so the spool and the
    /// device are handed to the job's completion. The grace is the same whichever path stops the job.
    fn late_completed_page_is_kept(how: Stopping, key: &str) {
        use std::os::windows::fs::OpenOptionsExt;

        let offline = windows::core::Error::from(windows::Win32::Devices::ImageAcquisition::WIA_ERROR_OFFLINE);
        let parent = tempfile::tempdir().unwrap();
        require_hard_links(parent.path());
        let mut spool = Spool::create(parent.path()).unwrap();
        let spool_path = spool.path().to_owned();
        let pages = spool_path.join("pages");
        fs::create_dir(&pages).unwrap();
        let root = pages.canonicalize().unwrap();
        // The first page is completed before the cancel and is delivered from its link.
        spool_file(&root, "page-1.png", &[1, 2, 3], 0, 0);
        let completed = std::cell::Cell::new(1);
        let mut busy = None;
        let mut pending = None;
        let mut lease = Some((guard::lease(key).unwrap(), None));
        let mut handoff = |scan: &mut WindowsScan, held: Option<HeldFiles>, total| {
            report_pending_recovery(scan, held, total, &spool_path);
            // Only the completed pages are offered: the second page, and not the third that is still being written.
            assert_eq!(scan.unread, ["page-1.png", "page-2.png"]);
            hand_over(
                scan,
                spool.hand_over(),
                &mut lease,
                |job| {
                    pending = Some(job);
                    true
                },
                |_| unreachable!("the completion handler was installed"),
            );
        };
        let mut during_grace = || {
            // The driver completes a second page and still holds it open, and a third is being written.
            spool_file(&root, "page-2.png", &[4, 5, 6], 0, 1);
            busy = Some(fs::OpenOptions::new().read(true).share_mode(0).open(root.join("page-2.png")).unwrap());
            // The retry links a page while the driver holds it open, so the link is checked under that same share mode.
            let probe = parent.path().join("link-under-exclusive-open");
            fs::hard_link(root.join("page-2.png"), &probe).expect("a page the driver holds open can still be linked");
            fs::remove_file(&probe).unwrap();
            spool_file(&root, "page-3.png", &[7, 8, 9], 0, 2);
            completed.set(2);
        };
        let hold = |root: &Path, count| super::hold_completed(root, count, parent.path(), None);
        let result = match how {
            Stopping::StatusLost => recover_lost(
                feeder_scan(),
                &root,
                hold,
                || completed.get(),
                &offline,
                || {
                    during_grace();
                    None
                },
                handoff,
            ),
            Stopping::Cancelled => {
                let mut scan = feeder_scan();
                let before = completed.get();
                let (_, saved, listed, mut held) = stop_keeping_completed(&root, before, &mut scan, hold, || ());
                saved.expect("the completed page is read before the stop");
                scan.fail(&ScanError::new(ErrorKind::Cancelled, "Cancellation requested."));
                during_grace();
                // The stop is not confirmed in time, so the completed files are gathered without it and handed over.
                let total = completed.get();
                // As in production, a late page the driver still holds open is warned about, not fatal: its link stays for recovery.
                if let Err(e) = recover_during_stop(&root, before, &listed, total, &mut scan, held.as_mut()) {
                    scan.warn(e.message());
                }
                scan.record_stop(None);
                handoff(&mut scan, held, total);
                scan
            }
        }
        .finish()
        .expect("the delivered page is kept");
        assert_eq!(result.stop, Some(StopOutcome::Unconfirmed));
        assert_eq!(result.files, [("page-1.png".to_owned(), vec![1, 2, 3])]);

        // Until Windows confirms the job ended, the folder is in use and the device is held.
        assert!(scan_folder_in_use(&spool_path));
        assert!(guard::lease(key).is_err_and(|e| e.kind() == ErrorKind::Busy));
        let recovery = fs::read_dir(parent.path())
            .unwrap()
            .map(|entry| entry.unwrap())
            .find(|entry| entry.file_name().to_string_lossy().starts_with("craft-recovery-"))
            .expect("the completed page is kept in a recovery folder")
            .path();
        let names: Vec<String> = fs::read_dir(&recovery).unwrap().map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned()).collect();
        assert_eq!(names, ["page-2.png"], "only the page completed during the grace is kept, and the delivered page is not kept twice");

        // The job ends: the spool goes, and the retained page is still the driver's bytes.
        drop(busy.take());
        pending.unwrap().lock().unwrap().release();
        assert!(!spool_path.exists());
        assert!(!scan_folder_in_use(&spool_path));
        assert!(guard::lease(key).is_err_and(|e| e.kind() == ErrorKind::Resting));
        assert_eq!(read_bounded(&recovery.join("page-2.png"), MOST_FILE_BYTES).unwrap(), [4, 5, 6]);
        assert!(!recovery.join("page-3.png").exists());
    }

    #[test]
    fn a_page_completed_during_the_cancel_grace_is_kept_after_the_spool_goes_and_an_incomplete_page_is_not() {
        late_completed_page_is_kept(Stopping::StatusLost, "retain-late-completed-page");
    }

    #[test]
    fn an_ordinary_cancel_keeps_a_page_completed_during_the_grace_and_an_incomplete_page_is_not() {
        late_completed_page_is_kept(Stopping::Cancelled, "retain-late-completed-page-cancelled");
    }

    #[test]
    fn pending_recovery_does_not_offer_a_gone_or_over_limit_link() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("pages");
        fs::create_dir(&root).unwrap();
        if !hard_links_supported(&root) {
            return;
        }
        let original = root.join("page-1.png");
        fs::write(&original, [1, 2, 3]).unwrap();
        let held = super::hold_completed(&root, 1, dir.path(), None).unwrap();
        let recovery = held.root.clone();
        let gone = held.root.join("page-1.png");
        fs::remove_file(gone).unwrap();
        let mut scan = feeder_scan();
        scan.record_stop(None);
        report_pending_recovery(&mut scan, Some(held), 1, &root);
        let error = scan.finish().err().unwrap();
        assert!(error.message().contains("No recoverable link was retained"), "{error}");
        assert!(!error.message().contains("craft-recovery-") && !recovery.exists(), "{error}");

        assert_eq!(recovery_link_size(Err(std::io::ErrorKind::PermissionDenied.into()), 3), Some(0));
        assert_eq!(recovery_link_size(Err(std::io::ErrorKind::NotFound.into()), 3), None);
        assert_eq!(recovery_link_size(fs::symlink_metadata(original), 2), None);
    }

    #[test]
    fn recovery_prunes_already_returned_pages_but_names_a_locked_duplicate() {
        use std::os::windows::fs::OpenOptionsExt;

        for locked in [false, true] {
            let parent = tempfile::tempdir().unwrap();
            let root = parent.path().join("pages");
            fs::create_dir(&root).unwrap();
            if !hard_links_supported(&root) {
                return;
            }
            fs::write(root.join("saved.png"), [1]).unwrap();
            fs::write(root.join("unread.png"), [2]).unwrap();
            let held = super::hold_completed(&root, 2, parent.path(), None).unwrap();
            let recovery = held.root.clone();
            let duplicate = recovery.join("saved.png");
            let lock = locked.then(|| fs::OpenOptions::new().read(true).share_mode(0).open(&duplicate).unwrap());
            let mut scan = feeder_scan();
            scan.files.push(("saved.png".into(), vec![1]));
            scan.record_stop(None);
            report_pending_recovery(&mut scan, Some(held), 2, &root);
            drop(lock);
            let warning = scan.finish().unwrap().warning.unwrap();
            assert_eq!(warning.contains("unwanted links could not be removed"), locked, "{warning}");
            assert_eq!(duplicate.exists(), locked);
            assert_eq!(fs::read(recovery.join("unread.png")).unwrap(), [2]);
        }
    }

    #[test]
    fn normal_stop_cleans_the_separate_held_links() {
        let parent = tempfile::tempdir().unwrap();
        let spool = Spool::create(parent.path()).unwrap();
        let root = spool.path().join("pages");
        fs::create_dir(&root).unwrap();
        let root = root.canonicalize().unwrap();
        if !hard_links_supported(&root) {
            return;
        }
        fs::write(root.join("page-1.png"), [1]).unwrap();
        let mut scan = feeder_scan();
        let (status, saved, _, held) = stop_keeping_completed(
            &root,
            1,
            &mut scan,
            |root, count| super::hold_completed(root, count, parent.path(), Some(spool.held_cleanup.clone())),
            || Some(AsyncStatus::Canceled),
        );
        assert!(saved.is_ok());
        let held = held.unwrap();
        let recovery = held.root.clone();
        held.note_unread(&mut scan);
        drop(held);
        scan.record_stop(status);
        let scan = scan.finish().unwrap();
        assert_eq!(scan.stop, Some(StopOutcome::Cancelled));
        assert!(scan.warning.is_none_or(|warning| !warning.contains(UNREAD)));
        assert!(spool.cleanup().is_none());
        assert!(!recovery.exists());
    }

    #[test]
    fn a_held_page_is_said_to_be_missing_only_when_no_later_read_gives_it() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        fs::write(root.join("page-1.png"), [1]).unwrap();
        fs::write(root.join("page-2.png"), [2]).unwrap();
        // The stop could not read the second page it held.
        let stopped = || WindowsScan { files: vec![("page-1.png".into(), vec![1])], unread: vec!["page-2.png".into()], ..feeder_scan() };
        let said = |scan: WindowsScan| scan.finish().expect("a page is kept").warning.is_some_and(|w| w.contains(UNREAD));
        assert!(said(stopped()), "a page the stop could not read was not said to be missing");
        // The job then completed and its final list named both pages, which could be read by then.
        let mut listed = stopped();
        read_files(["page-1.png", "page-2.png"].map(|name| Ok(root.join(name))), &root, &mut listed).expect("both pages are read");
        assert!(!said(listed), "a page the final list gave was still said to be missing");
    }

    #[test]
    fn a_file_the_final_list_cannot_name_is_read_from_the_spool_and_the_failure_keeps_its_code() {
        use windows::Win32::Devices::ImageAcquisition::WIA_ERROR_BUSY;
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let scan = || WindowsScan {
            files: Vec::new(),
            pdf: false,
            dpi: 300.0,
            deskew: Deskew::NotAsked,
            source: Source::Feeder,
            warning: None,
            stop: None,
            windows_code: None,
            failure: None,
            counted: false,
            unread: Vec::new(),
        };
        // Windows completed two files, both still in the spool, and its list cannot give the entry of the first.
        fs::write(root.join("page-1.png"), [1]).unwrap();
        fs::write(root.join("page-2.png"), [2]).unwrap();
        let entry_failed = describe(&windows::core::Error::from(WIA_ERROR_BUSY));
        let mut partial = scan();
        let error = read_files([Err(entry_failed.clone()), Ok(root.join("page-2.png"))], &root, &mut partial).expect_err("an entry failed");
        partial.keep_unlisted(&root, 2, &error, &["page-2.png".into()]);
        let kept = partial.finish().expect("both files are kept");
        assert_eq!(
            kept.files,
            [("page-1.png".to_owned(), vec![1]), ("page-2.png".to_owned(), vec![2])],
            "the unlisted file was not recovered in its place"
        );
        assert!(kept.warning.is_some_and(|w| w.contains(entry_failed.message())), "the list's failure is not reported");
        assert_eq!(kept.windows_code, entry_failed.windows_code(), "Windows' code for the entry's failure was lost");
        // The list named the later files in an order of its own, which they keep: the recovered one goes before them.
        fs::write(root.join("page-3.png"), [3]).unwrap();
        let mut reordered = scan();
        let listed = [Err(entry_failed.clone()), Ok(root.join("page-3.png")), Ok(root.join("page-2.png"))];
        let error = read_files(listed, &root, &mut reordered).expect_err("an entry failed");
        reordered.keep_unlisted(&root, 3, &error, &["page-3.png".into(), "page-2.png".into()]);
        let names: Vec<_> = reordered.finish().expect("all three files are kept").files.into_iter().map(|(name, _)| name).collect();
        assert_eq!(names, ["page-1.png", "page-3.png", "page-2.png"], "the pages the list named lost its order");
        // With no file at all, the error carries the code too, and the kind Windows' code stands for.
        let mut none = scan();
        none.listing_failed(&entry_failed);
        let error = none.finish().err().expect("no file was kept");
        assert_eq!((error.kind(), error.windows_code()), (entry_failed.kind(), entry_failed.windows_code()));
        // An earlier failure of the scan keeps its own code.
        let mut jammed = scan();
        let jam = describe(&windows::core::Error::from(windows::Win32::Devices::ImageAcquisition::WIA_ERROR_PAPER_JAM));
        jammed.fail(&jam);
        jammed.listing_failed(&entry_failed);
        assert_eq!(jammed.windows_code, jam.windows_code());
    }

    #[test]
    fn a_partial_final_list_keeps_the_complete_files_it_read_along_with_the_snapshot() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let mut scan = WindowsScan {
            files: vec![("page-1.png".into(), vec![1])],
            pdf: false,
            dpi: 300.0,
            deskew: Deskew::NotAsked,
            source: Source::Feeder,
            warning: None,
            stop: None,
            windows_code: None,
            failure: None,
            counted: false,
            unread: Vec::new(),
        };
        fs::write(root.join("page-2.png"), [2]).unwrap();
        let partial = [Err("one entry is unavailable".into()), Ok(root.join("page-2.png")), Err("the rest of the list is unavailable".into())];
        assert!(read_files(partial, &root, &mut scan).is_err());
        let names: Vec<_> = scan.files.iter().map(|(name, _)| name.as_str()).collect();
        assert!(names.contains(&"page-1.png"), "the snapshot is kept: {names:?}");
        assert!(names.contains(&"page-2.png"), "the complete file read before the failure is kept: {names:?}");
        assert_eq!(names.len(), 2, "each file once: {names:?}");
        assert_eq!(names, ["page-1.png", "page-2.png"], "the saved page lost its place before the page listed after it");
    }

    #[test]
    fn completed_files_held_before_a_cancel_survive_the_driver_removing_them() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        if !hard_links_supported(&root) {
            return;
        }
        fs::write(root.join("page-1.png"), [1, 2, 3]).unwrap();
        let held = hold_completed(&root, 1).expect("the completed file is held");
        // As a driver may once cancelled: its spool file goes.
        fs::remove_file(root.join("page-1.png")).unwrap();
        let mut scan = WindowsScan {
            files: Vec::new(),
            pdf: false,
            dpi: 300.0,
            deskew: Deskew::Unavailable,
            source: Source::Feeder,
            warning: None,
            stop: None,
            windows_code: None,
            failure: None,
            counted: false,
            unread: Vec::new(),
        };
        held.read(&mut scan).expect("the held bytes are read");
        assert_eq!(scan.files, [("page-1.png".to_owned(), vec![1, 2, 3])]);
    }

    #[test]
    fn files_held_after_a_stop_count_toward_its_completed_total_whether_or_not_the_driver_removed_them() {
        use std::os::windows::fs::FileTimesExt;

        for removed in [true, false] {
            let dir = tempfile::tempdir().unwrap();
            let root = dir.path().canonicalize().unwrap();
            if !hard_links_supported(&root) {
                return;
            }
            fs::write(root.join("a.png"), [1]).unwrap();
            let mut held = hold_completed(&root, 1).expect("the completed file is held");
            if removed {
                fs::remove_file(root.join("a.png")).unwrap();
            }
            // While the device stops, b completes and c is still being written: two files completed in all.
            fs::write(root.join("b.png"), [2]).unwrap();
            fs::write(root.join("c.png"), [3]).unwrap();
            let b = fs::metadata(root.join("b.png")).unwrap().created().unwrap();
            fs::File::options()
                .write(true)
                .open(root.join("c.png"))
                .unwrap()
                .set_times(fs::FileTimes::new().set_created(b + Duration::from_secs(5)))
                .unwrap();
            held.hold_more(&root, 2).expect("the file completed during the stop is held");
            let mut scan = WindowsScan {
                files: Vec::new(),
                pdf: false,
                dpi: 300.0,
                deskew: Deskew::Unavailable,
                source: Source::Feeder,
                warning: None,
                stop: None,
                windows_code: None,
                failure: None,
                counted: false,
                unread: Vec::new(),
            };
            held.read(&mut scan).expect("the held bytes are read");
            let names: Vec<_> = scan.files.iter().map(|(name, _)| name.as_str()).collect();
            assert_eq!(names, ["a.png", "b.png"], "a removed from the spool: {removed}");
        }
    }

    #[test]
    fn a_first_file_over_the_limit_is_a_limit_error_and_a_later_one_a_warning() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        // One file past the per-file limit (128 MiB), made without writing its bytes.
        let big = root.join("big.pdf");
        fs::File::create(&big).unwrap().set_len(129 * 1024 * 1024).unwrap();
        let scan = |files: Vec<(String, Vec<u8>)>| WindowsScan {
            files,
            pdf: true,
            dpi: 300.0,
            deskew: Deskew::NotAsked,
            source: Source::Glass,
            warning: None,
            stop: None,
            windows_code: None,
            failure: None,
            counted: false,
            unread: Vec::new(),
        };
        let mut only = scan(Vec::new());
        let error = read_files([Ok(big.clone())], &root, &mut only).expect_err("the file is over the limit");
        only.listing_failed(&error);
        assert_eq!(only.finish().err().map(|e| e.kind()), Some(ErrorKind::Limit));
        fs::write(root.join("after.pdf"), [3]).unwrap();
        let mut partial = scan(Vec::new());
        assert!(read_files([Ok(big.clone()), Ok(root.join("after.pdf"))], &root, &mut partial).is_err());
        assert_eq!(partial.files[0].1, [3]);
        let mut full = scan((0..MOST_FILES).map(|n| (n.to_string(), vec![1])).collect());
        assert!(read_files([Ok(root.join("after.pdf")), Err("missing".into())], &root, &mut full).is_err());
        assert_eq!(full.files.len(), MOST_FILES);
        // A file read before it is kept, with the limit as a warning.
        fs::write(root.join("first.pdf"), [1]).unwrap();
        let mut later = scan(Vec::new());
        let error = read_files([Ok(root.join("first.pdf")), Ok(big)], &root, &mut later).expect_err("the second file is over the limit");
        later.listing_failed(&error);
        let kept = later.finish().expect("the first file is kept");
        assert_eq!(kept.files.len(), 1);
        assert!(kept.warning.is_some_and(|w| w.contains("limit")));
    }
    #[test]
    fn windows_callback_counts_files_while_an_incomplete_file_reports_bytes() {
        use std::os::windows::fs::FileTimesExt;

        let dir = tempfile::tempdir().unwrap();
        let count = Arc::new(AtomicU32::new(0));
        let callback = file_counter(count.clone());
        let path = dir.path().join("first.tmp");
        fs::write(&path, vec![0; 2048]).unwrap();
        assert_eq!(spool_measurement(dir.path(), &count, 0).progress, (0, 2048));
        callback.Invoke(None, 1).unwrap();
        let second = dir.path().join("second.tmp");
        fs::write(&second, vec![0; 512]).unwrap();
        assert_eq!(spool_measurement(dir.path(), &count, 2048).progress, (1, 2560));
        let created = fs::metadata(&second).unwrap().created().unwrap();
        let set_first_created = |time| {
            fs::File::options().write(true).open(&path).unwrap().set_times(fs::FileTimes::new().set_created(time)).unwrap();
        };
        set_first_created(created);
        assert!(completed_paths(dir.path(), count.load(Ordering::Acquire)).unwrap().is_empty());
        set_first_created(created - Duration::from_secs(60));
        let completed = completed_paths(dir.path(), count.load(Ordering::Acquire)).unwrap();
        assert_eq!(completed.as_slice(), std::slice::from_ref(&path));
        callback.Invoke(None, 0).unwrap();
        fs::remove_file(path).unwrap();
        assert_eq!(spool_measurement(dir.path(), &count, 2560).progress, (1, 2560));
    }

    #[test]
    fn completed_files_created_at_the_same_moment_are_all_kept_in_name_order() {
        use std::os::windows::fs::FileTimesExt;

        let dir = tempfile::tempdir().unwrap();
        let names = ["Scan (10).jpg", "Scan (2).jpg", "Scan (3).jpg"];
        for name in names {
            fs::write(dir.path().join(name), [0; 16]).unwrap();
        }
        let moment = fs::metadata(dir.path().join(names[0])).unwrap().created().unwrap();
        let created = |name: &str, time| {
            fs::File::options().write(true).open(dir.path().join(name)).unwrap().set_times(fs::FileTimes::new().set_created(time)).unwrap();
        };
        // Two finished at the same moment, then a third still being written.
        created(names[1], moment);
        created(names[2], moment);
        created(names[0], moment + Duration::from_secs(5));
        let kept = completed_paths(dir.path(), 2).unwrap();
        let kept: Vec<_> = kept.iter().map(|p| p.file_name().unwrap().to_str().unwrap()).collect();
        assert_eq!(kept, ["Scan (2).jpg", "Scan (3).jpg"], "both completed files, in order");
        // All three at one moment, all completed: kept, with 10 after 2 and 3.
        created(names[0], moment);
        let kept = completed_paths(dir.path(), 3).unwrap();
        let kept: Vec<_> = kept.iter().map(|p| p.file_name().unwrap().to_str().unwrap()).collect();
        assert_eq!(kept, ["Scan (2).jpg", "Scan (3).jpg", "Scan (10).jpg"]);
        // Two of three complete, all from one moment: which two is unknown, so none is kept.
        assert!(completed_paths(dir.path(), 2).unwrap().is_empty());
    }

    #[test]
    fn the_file_limit_cuts_files_created_at_one_moment_when_all_of_them_are_complete() {
        let listing = |files: usize| -> Listing { (0..files).map(|n| (std::time::UNIX_EPOCH, format!("page-{n:04}.png").into())).collect() };
        let over = MOST_FILES as u32 + 1;
        // One more complete file than the limit, all from one moment: the limit cuts files known to be complete.
        assert_eq!(first_completed(listing(MOST_FILES + 1), over).len(), MOST_FILES);
        // The same count with one more file, unfinished, from that moment: which is unknown, so none is kept.
        assert!(first_completed(listing(MOST_FILES + 2), over).is_empty());
    }

    #[test]
    fn only_the_busy_and_locked_codes_are_tried_again_when_opening() {
        use windows::Win32::Devices::ImageAcquisition::{WIA_ERROR_BUSY, WIA_ERROR_DEVICE_LOCKED, WIA_ERROR_OFFLINE, WIA_ERROR_WARMING_UP};
        assert!(busy_refusal(&windows::core::Error::from(WIA_ERROR_BUSY)));
        assert!(busy_refusal(&windows::core::Error::from(WIA_ERROR_DEVICE_LOCKED)));
        assert!(!busy_refusal(&windows::core::Error::from(WIA_ERROR_WARMING_UP)), "a scanner warming up was tried again");
        assert!(!busy_refusal(&windows::core::Error::from(WIA_ERROR_OFFLINE)));
        assert!(!busy_refusal(&refused("Another refusal.")));
    }

    #[test]
    fn an_opening_refusal_is_retried_only_when_busy_and_names_its_stage() {
        use windows::Win32::Devices::ImageAcquisition::{WIA_ERROR_BUSY, WIA_ERROR_WARMING_UP};
        let busy = refused_opening::<()>(&windows::core::Error::from(WIA_ERROR_BUSY));
        let Attempt::Busy(busy) = busy else { panic!("a busy opening was not retried") };
        assert_eq!((busy.kind(), busy.windows_code()), (ErrorKind::Busy, Some(WIA_ERROR_BUSY.0)));
        assert!(busy.message().contains(OPENING), "{}", busy.message());
        let warming = refused_opening::<()>(&windows::core::Error::from(WIA_ERROR_WARMING_UP));
        let Attempt::Final(warming) = warming else { panic!("a warming-up scanner was tried again") };
        assert_eq!(warming.windows_code(), Some(WIA_ERROR_WARMING_UP.0));
        assert!(warming.message().contains(OPENING));
    }

    #[test]
    fn a_busy_refusal_at_a_later_stage_keeps_its_code_and_names_the_stage() {
        use windows::Win32::Devices::ImageAcquisition::WIA_ERROR_BUSY;
        for stage in [PROBING, CONFIGURING, SUBMITTING] {
            let staged = describe(&windows::core::Error::from(WIA_ERROR_BUSY)).at_stage(stage);
            assert_eq!((staged.kind(), staged.windows_code()), (ErrorKind::Busy, Some(WIA_ERROR_BUSY.0)));
            assert!(staged.message().contains(stage), "{}", staged.message());
        }
    }

    #[test]
    fn the_open_attempt_is_cut_to_the_budget_left_and_never_longer_than_its_limit() {
        assert!(attempt_limit(None) <= OPEN_LIMIT, "an unbudgeted attempt waits longer than the opening limit");
        let short = Duration::from_millis(400);
        assert!(attempt_limit(Some(short)) <= short, "an attempt waited past the budget left");
        assert!(attempt_limit(Some(Duration::from_secs(3600))) <= OPEN_LIMIT);
    }

    #[test]
    fn a_status_poll_never_sleeps_past_the_deadline() {
        let now = Instant::now();
        assert!(poll_pause(now + Duration::from_millis(1), now) <= Duration::from_millis(1), "a millisecond left slept a whole poll");
        assert_eq!(poll_pause(now, now), Duration::ZERO, "a spent deadline still slept");
        assert!(poll_pause(now + Duration::from_secs(30), now) <= Duration::from_millis(40), "a poll slept longer than its interval");
    }

    #[test]
    fn an_open_operation_is_not_started_at_or_after_its_deadline() {
        let began = Instant::now();
        let shared = began + Duration::from_secs(3);
        // Before the deadline the operation may start.
        assert!(start_gate::<()>(began, Some(shared), shared, Some(Duration::from_secs(3))).is_none());
        // Setup spent the shared budget: expired, and the operation is not started.
        let spent = start_gate::<()>(shared, Some(shared), shared, Some(Duration::from_secs(3)));
        assert!(matches!(spent, Some(Attempt::Expired(_))), "expired work was started");
        // Setup spent one attempt's limit with budget left: final, as that timeout is.
        let limited = start_gate::<()>(began + OPEN_LIMIT, Some(began + Duration::from_secs(30)), began + OPEN_LIMIT, Some(Duration::from_secs(30)));
        assert!(matches!(limited, Some(Attempt::Final(_))), "an attempt-limit timeout was treated as budget expiry");
        // A zero configured wait has no shared deadline: its one ordinary attempt still stops at its own limit.
        let ordinary = start_gate::<()>(began + OPEN_LIMIT, None, began + OPEN_LIMIT, None);
        assert!(matches!(ordinary, Some(Attempt::Final(_))));
        assert!(start_gate::<()>(began, None, began + OPEN_LIMIT, None).is_none());
    }

    #[test]
    fn a_stopped_open_attempt_is_classed_by_why_it_stopped() {
        use windows::Win32::Devices::ImageAcquisition::WIA_ERROR_BUSY;
        let timeout = || ScanError::new(ErrorKind::Offline, "Windows timed out opening the selected scanner.");
        // The budget imposed the timeout: the last busy refusal stands in for it.
        let expired = stopped_attempt::<()>(Some(ErrorKind::Offline), Some(Duration::from_secs(3)), timeout());
        assert!(matches!(expired, Attempt::Expired(_)), "a budget timeout replaced the busy refusal");
        // The attempt's own limit fired with budget left: the operation may still run, so nothing is retried.
        let limited = stopped_attempt::<()>(Some(ErrorKind::Offline), Some(Duration::from_secs(30)), timeout());
        assert!(matches!(limited, Attempt::Final(_)), "an attempt-limit timeout was treated as budget expiry");
        // A cancel is final, and a failed status read is final with its stage named when it is a busy refusal.
        let cancelled = stopped_attempt::<()>(Some(ErrorKind::Cancelled), Some(Duration::from_secs(3)), ScanError::cancelled());
        assert!(matches!(cancelled, Attempt::Final(_)));
        let status = stopped_attempt::<()>(None, Some(Duration::from_secs(3)), describe(&windows::core::Error::from(WIA_ERROR_BUSY)));
        let Attempt::Final(status) = status else { panic!("a failed status read was retried") };
        assert_eq!(status.windows_code(), Some(WIA_ERROR_BUSY.0));
        assert!(status.message().contains(OPENING), "{}", status.message());
    }
}
