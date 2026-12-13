//! Installed WIA scanners, including USB devices, through Windows.Devices.Scanners.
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
use windows::Storage::StorageFolder;
use windows::core::{HSTRING, Interface};
use windows_future::{AsyncOperationProgressHandler, AsyncStatus};

use crate::capabilities::Profile;
use crate::{Capabilities, Colour, Deskew, ErrorKind, ScanError, ScanEvent, Settings, Source, guard};

/// How long an operation may stay unstarted before it counts as refused.
const START_WAIT: Duration = Duration::from_secs(10);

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

/// Wait while a startup operation is pending. When `stop` gives a reason to give up, `cancel` cancels the operation
/// and the reason is the answer; any other failure of its status is returned at once.
fn await_start(
    mut status: impl FnMut() -> windows::core::Result<AsyncStatus>,
    mut stop: impl FnMut() -> Option<ScanError>,
    cancel: impl FnOnce(),
    pause: Duration,
) -> Result<(), ScanError> {
    while pending(status()).map_err(|e| ScanError::from(e.to_string()))? == AsyncStatus::Started {
        if let Some(reason) = stop() {
            cancel();
            return Err(reason);
        }
        std::thread::sleep(pause);
    }
    Ok(())
}

pub fn installed() -> windows::core::Result<Vec<(String, String)>> {
    installed_until(|| false)
}

pub fn installed_until(cancelled: impl Fn() -> bool) -> windows::core::Result<Vec<(String, String)>> {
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
fn scan_region(paper: (u32, u32), maximum: Size) -> Option<(f32, f32)> {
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

fn refused(message: &str) -> windows::core::Error {
    windows::core::Error::new(windows::core::HRESULT(0x80070057u32 as i32), message)
}

fn format_for(colour: Colour, supported: impl Fn(ImageScannerFormat) -> bool) -> Option<ImageScannerFormat> {
    [
        ImageScannerFormat::Png,
        ImageScannerFormat::Jpeg,
        ImageScannerFormat::Tiff,
        ImageScannerFormat::Pdf,
        ImageScannerFormat::DeviceIndependentBitmap,
    ]
    .into_iter()
    .find(|&f| (colour != Colour::Mono || f != ImageScannerFormat::Jpeg) && supported(f))
}

fn set_format_and_colour(cfg: &IImageScannerSourceConfiguration, colour: Colour) -> Option<ImageScannerFormat> {
    format_for(colour, |fmt| {
        cfg.IsFormatSupported(fmt).unwrap_or(false)
            && cfg.SetFormat(fmt).is_ok()
            && cfg.IsColorModeSupported(color(colour)).unwrap_or(false)
            && cfg.SetColorMode(color(colour)).is_ok()
    })
}

#[derive(Clone, Debug)]
pub struct WindowsScanner {
    device: ImageScanner,
    key: String,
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
    /// The kind of the first failure, which a scan with no file reports.
    failure: Option<ErrorKind>,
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
    pub fn open(id: &str, name: &str) -> Result<(Self, Capabilities), ScanError> {
        Self::open_until(id, name, || false)
    }

    pub fn open_until(id: &str, name: &str, cancelled: impl Fn() -> bool) -> Result<(Self, Capabilities), ScanError> {
        let op = ImageScanner::FromIdAsync(&HSTRING::from(id)).map_err(|e| e.to_string())?;
        let requested = Instant::now();
        let deadline = requested + Duration::from_secs(10);
        await_start(
            || op.Status(),
            || opening_stop(cancelled(), Instant::now(), deadline),
            || {
                let _ = op.Cancel();
            },
            Duration::from_millis(40),
        )?;
        let device = op.GetResults().map_err(|e| e.to_string())?;
        let scanner = Self { device, key: format!("windows:{id}") };
        let mut caps = Capabilities { model: name.to_owned(), profiles: Vec::new() };
        for mode in [Source::Glass, Source::Feeder, Source::Duplex] {
            if cancelled() {
                break;
            }
            if let Ok(profiles) = scanner.profiles(mode, &cancelled) {
                caps.profiles.extend(profiles);
            }
        }
        // A cancel while the sources are read is the caller's, not a driver that offers nothing.
        if cancelled() {
            return Err(ScanError::cancelled());
        }
        if caps.profiles.is_empty() {
            return Err(ScanError::new(ErrorKind::Unsupported, "The Windows scanner driver did not offer a supported image format and scan area."));
        }
        Ok((scanner, caps))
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
        let max = extent(cfg.MaxScanArea()?);
        let mut profiles = Vec::new();
        if max.0 == 0 || max.1 == 0 {
            return Ok(profiles);
        }
        let original_format = cfg.Format()?;
        let original_colour = cfg.ColorMode()?;
        for colour in [Colour::Colour, Colour::Gray, Colour::Mono] {
            if set_format_and_colour(&cfg, colour).is_none() {
                continue;
            }
            let resolutions = confirmed_resolutions(candidates.iter().copied().take_while(|_| !cancelled()), |dpi| {
                cfg.SetDesiredResolution(ImageScannerResolution { DpiX: dpi as f32, DpiY: dpi as f32 }).and_then(|()| cfg.ActualResolution()).ok()
            });
            if !resolutions.is_empty() {
                profiles.push(Profile { mode, min, max, colours: vec![colour], resolutions: resolutions.into(), ranges: Arc::default(), escl: None });
            }
        }
        cfg.SetFormat(original_format)?;
        cfg.SetColorMode(original_colour)?;
        cfg.SetDesiredResolution(desired)?;
        Ok(profiles)
    }

    fn configure(&self, s: Settings) -> Result<(ImageScannerScanSource, ImageScannerFormat, f64), ScanError> {
        let cfg = self.config(s.source).map_err(|e| describe(&e))?;

        let configure = || -> windows::core::Result<_> {
            let source = if s.source == Source::Glass {
                ImageScannerScanSource::Flatbed
            } else {
                let feeder = self.device.FeederConfiguration()?;
                if feeder.CanScanDuplex()? {
                    feeder.SetDuplex(s.source == Source::Duplex)?;
                } else if s.source == Source::Duplex {
                    return Err(refused("The Windows driver cannot scan both sides of the page."));
                }
                feeder.SetMaxNumberOfPages(0)?;
                ImageScannerScanSource::Feeder
            };
            let fmt =
                set_format_and_colour(&cfg, s.colour).ok_or_else(|| refused("No compatible Windows scan format for the selected colour mode."))?;
            cfg.SetDesiredResolution(ImageScannerResolution { DpiX: s.dpi as f32, DpiY: s.dpi as f32 })?;
            if cfg.IsAutoCroppingModeSupported(ImageScannerAutoCroppingMode::Disabled)? {
                cfg.SetAutoCroppingMode(ImageScannerAutoCroppingMode::Disabled)?;
            }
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

    /// Configure before submitting, so another transport can safely supply a setting the driver refuses.
    /// Name the physical device this driver belongs to, such as a [`crate::discovery::Device`]'s `id`, so that it
    /// runs one job at a time and rests after a failed job together with the device's other routes. Without it the
    /// driver's device id names the device.
    pub fn with_device_id(mut self, id: &str) -> Self {
        self.key = id.to_owned();
        self
    }

    pub fn prepare(&self, settings: Settings) -> Result<WindowsJob, ScanError> {
        // A job configures and submits under the device's lease; trying these settings changes the same driver
        // object, so it is refused while a job holds the device. The hold ends here, not with the job returned.
        let _hold = hold_for_settings(&self.key)?;
        // Either source may scan an automatic job, so the driver must take these settings on both.
        let sources = match settings.source.feeder_part() {
            Some(feeder) => vec![feeder, Source::Glass],
            None => vec![settings.source],
        };
        for source in sources {
            self.configure(settings.with_source(source))?;
        }
        Ok(WindowsJob { scanner: self.clone(), settings })
    }
}

fn confirmed_resolutions(candidates: impl Iterator<Item = u32>, set: impl Fn(u32) -> Option<ImageScannerResolution>) -> Vec<u32> {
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

/// A prepared job. The driver keeps one configuration per scanner, so `acquire` applies this job's settings
/// again just before it scans: a later `prepare` on the same scanner cannot change what this job scans.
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

fn spool_measurement(folder: &Path, files: &AtomicU32, previous_bytes: u64) -> (u32, u64) {
    let bytes = fs::read_dir(folder)
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .filter_map(|f| f.metadata().ok())
        .filter(|m| m.is_file())
        .fold(0u64, |n, m| n.saturating_add(m.len()));
    (files.load(Ordering::Acquire), bytes.max(previous_bytes))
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
fn completed_paths(folder: &Path, count: u32) -> Result<Vec<std::path::PathBuf>, String> {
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
    let mut keep = (count.min(512) as usize).min(entries.len());
    if keep > 0 && keep < entries.len() && entries[keep - 1].0 == entries[keep].0 {
        let moment = entries[keep].0;
        keep = entries.iter().position(|(created, ..)| *created == moment).unwrap_or(0);
    }
    Ok(entries.into_iter().take(keep).map(|(.., p)| p).collect())
}

/// The completed spool files, held by hard links in a folder of their own beside the spool: making a link reads no
/// bytes, so a stop is not kept waiting, and the bytes stay reachable if the driver removes its file once cancelled.
struct HeldFiles {
    _dir: tempfile::TempDir,
    root: std::path::PathBuf,
    names: Vec<std::ffi::OsString>,
}

fn hold_completed(root: &Path, completed: u32) -> Result<HeldFiles, String> {
    let paths = completed_paths(root, completed)?;
    let parent = root.parent().ok_or("The scan folder has no parent folder.")?;
    let dir = tempfile::Builder::new().prefix("craft-scan-held-").tempdir_in(parent).map_err(|e| e.to_string())?;
    let held = dir.path().canonicalize().map_err(|e| e.to_string())?;
    let mut names = Vec::new();
    for path in paths {
        let name = path.file_name().ok_or("A completed scan file has no name.")?.to_owned();
        fs::hard_link(&path, held.join(&name)).map_err(|e| e.to_string())?;
        names.push(name);
    }
    Ok(HeldFiles { _dir: dir, root: held, names })
}

impl HeldFiles {
    /// Read the held files into `scan`, in the spool's order, under their spool names.
    fn read(self, scan: &mut WindowsScan) -> Result<(), ScanError> {
        read_files(self.names.iter().map(|name| Ok(self.root.join(name))), &self.root, scan)
    }
}

fn read_files(paths: impl IntoIterator<Item = Result<std::path::PathBuf, String>>, root: &Path, scan: &mut WindowsScan) -> Result<(), ScanError> {
    let order: Vec<_> = scan.files.iter().map(|(name, _)| name.clone()).collect();
    let mut remaining = 512u64 * 1024 * 1024 - scan.files.iter().map(|(_, data)| data.len() as u64).sum::<u64>();
    let mut saved: std::collections::BTreeMap<_, _> = std::mem::take(&mut scan.files).into_iter().collect();
    let result = (|| {
        for path in paths {
            let path = path?;
            // The driver can remove a completed spool file after Cancel. Its bytes are already safe.
            if !saved.is_empty()
                && path.parent().and_then(|p| p.canonicalize().ok()).as_deref() == Some(root)
                && let Some((name, data)) = path.file_name().and_then(|n| n.to_str()).and_then(|n| saved.remove_entry(n))
            {
                scan.files.push((name, data));
                continue;
            }
            let path = path.canonicalize().map_err(|e| e.to_string())?;
            if path.parent() != Some(root) {
                return Err("Windows returned a scan outside its job folder.".into());
            }
            let limit = remaining.min(128 * 1024 * 1024);
            let mut data = Vec::new();
            fs::File::open(&path).map_err(|e| e.to_string())?.take(limit + 1).read_to_end(&mut data).map_err(|e| e.to_string())?;
            if data.len() as u64 > limit {
                return Err(ScanError::new(ErrorKind::Limit, "The scan reached the data limit."));
            }
            remaining -= data.len() as u64;
            scan.files.push((path.file_name().unwrap_or_default().to_string_lossy().into_owned(), data));
        }
        Ok(())
    })();
    if result.is_err() && !order.is_empty() {
        // A partially readable list cannot supersede the original completed prefix.
        for (name, data) in std::mem::take(&mut scan.files) {
            saved.entry(name).or_insert(data);
        }
        scan.files = order.into_iter().filter_map(|name| saved.remove(&name).map(|data| (name, data))).collect();
    }
    result
}

impl WindowsScan {
    /// The driver's file list could not be read in full. A file over the limit with nothing read before it is the
    /// scan's error, so the caller learns it hit the limit; otherwise the pages already read are kept, with the reason
    /// as a warning.
    fn listing_failed(&mut self, error: &ScanError) {
        if error.kind() == ErrorKind::Limit && self.files.is_empty() {
            self.fail(error);
        } else {
            self.warn(error.message());
        }
    }

    fn fail(&mut self, error: &ScanError) {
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
    /// or one that already failed (a cancellation included), keeps its own error.
    fn nothing_delivered(&mut self) {
        if self.failure.is_none() && matches!(self.source, Source::Feeder | Source::Duplex) {
            self.failure = Some(ErrorKind::FeederEmpty);
            self.warning.get_or_insert_with(|| "The feeder is empty. Load the pages and scan again.".into());
        }
    }

    /// Keep the `completed` pages already in the spool at `root`, with `error` as the scan's reason and warning.
    fn keep_completed(&mut self, root: &Path, completed: u32, error: &ScanError) {
        let recovery = completed_paths(root, completed).map_err(ScanError::from).and_then(|paths| read_files(paths.into_iter().map(Ok), root, self));
        self.failure = Some(error.kind());
        self.warning = Some(match recovery {
            Ok(()) => error.to_string(),
            Err(detail) => format!("{error}. {detail}"),
        });
    }

    fn finish(self) -> Result<Self, ScanError> {
        if self.files.is_empty() {
            let message = self.warning.unwrap_or_else(|| "Windows returned no scanned files. Check the selected source and the feeder.".into());
            Err(ScanError::new(self.failure.unwrap_or(ErrorKind::Other), message))
        } else {
            Ok(self)
        }
    }
}

/// Windows lost track of a running job (its status call failed). `stop` stops the device first, so it does not go on
/// scanning for nobody; the pages it completed are then kept, with the reason as the warning, as after any other
/// failure once pages have arrived. `completed` is read after the stop, so a file the device finished meanwhile is kept.
/// `stop` says whether Windows confirmed the stop; if not, the scan says so and `unconfirmed` hands the spool and the
/// device to the job's completion, as after a cancel whose stop was not confirmed.
fn lost(
    mut scan: WindowsScan,
    root: &Path,
    completed: impl FnOnce() -> u32,
    error: &windows::core::Error,
    stop: impl FnOnce() -> bool,
    unconfirmed: impl FnOnce(&mut WindowsScan),
) -> Result<WindowsScan, ScanError> {
    let confirmed = stop();
    let reason = describe(error);
    scan.keep_completed(root, completed(), &ScanError::new(reason.kind(), format!("Windows could not start or follow the scan: {reason}")));
    if !confirmed {
        scan.warn("Windows did not confirm that the scanner stopped in time.");
        unconfirmed(&mut scan);
    }
    scan.finish()
}

fn wait_for_stop(deadline: Instant, mut status: impl FnMut() -> windows::core::Result<AsyncStatus>) -> Option<AsyncStatus> {
    loop {
        if let Ok(state) = status()
            && state != AsyncStatus::Started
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
        _ => return ScanError::from(error.to_string()),
    };
    ScanError::new(kind, text)
}

/// A job Windows did not confirm as stopped: its spool folder and the device's lease, held until Windows reports the
/// job finished, so the folder outlives the driver's writes and no other job reaches the device while this one may
/// still be running. The device's rest starts when they are released.
struct Outstanding {
    folder: Option<tempfile::TempDir>,
    lease: Option<guard::Lease>,
}

impl Outstanding {
    /// End the job: remove its spool folder and end the device's lease, which goes whether or not the folder does.
    fn release(&mut self) {
        if let Some(dir) = self.folder.take() {
            remove_spool(dir);
        }
        if let Some(lease) = self.lease.take() {
            lease.finished(false);
        }
    }
}

/// Spool folders a job's cleanup could not remove, such as one whose file the driver still held open when Windows
/// reported the job done. Each later scan tries them again first.
static LEFTOVER: std::sync::Mutex<Vec<std::path::PathBuf>> = std::sync::Mutex::new(Vec::new());
/// The most folders remembered; past it one is left where it is, in the system's temporary folder.
const MOST_LEFTOVER: usize = 64;

/// Remove a spool folder, and remember it if it cannot be removed now: dropping the `TempDir` would not say.
fn remove_spool(dir: tempfile::TempDir) {
    let path = dir.keep();
    if fs::remove_dir_all(&path).is_err() && path.exists() {
        let mut left = LEFTOVER.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if left.len() < MOST_LEFTOVER && !left.contains(&path) {
            left.push(path);
        }
    }
}

/// Try again to remove the spool folders earlier cleanups left.
fn retry_leftovers() {
    let mut left = LEFTOVER.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    left.retain(|path| fs::remove_dir_all(path).is_err() && path.exists());
}

/// Give a job Windows did not confirm as stopped its spool folder and the device's lease. `schedule` arranges for
/// the job's completion to release them and says whether it could; if not, `watch` takes them instead, to release
/// once it sees the job end. Either way the device is not offered another job, and its rest does not start, while
/// this one may still run.
fn hand_over(
    scan: &mut WindowsScan,
    folder: tempfile::TempDir,
    lease: &mut Option<guard::Lease>,
    schedule: impl FnOnce(Arc<std::sync::Mutex<Outstanding>>) -> bool,
    watch: impl FnOnce(Arc<std::sync::Mutex<Outstanding>>) -> std::io::Result<()>,
) {
    let pending = Arc::new(std::sync::Mutex::new(Outstanding { folder: Some(folder), lease: lease.take() }));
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
/// device's lease until a later scan sees it end, or its watch limit passes.
struct Unwatched {
    pending: Arc<std::sync::Mutex<Outstanding>>,
    status: JobStatus,
    deadline: Instant,
}

static UNWATCHED: std::sync::Mutex<Vec<Unwatched>> = std::sync::Mutex::new(Vec::new());

/// Watch `pending`'s job on a thread `builder` makes, releasing it once `status` reports the job ended. If the system
/// will not start the thread, the job is kept for [`look_in_on_unwatched`] instead, and the error says why.
fn watch_on(
    builder: std::thread::Builder,
    pending: Arc<std::sync::Mutex<Outstanding>>,
    status: JobStatus,
    interval: Duration,
) -> std::io::Result<()> {
    let deadline = Instant::now() + WATCH_LIMIT;
    let (watched, read) = (pending.clone(), status.clone());
    // The thread reads the job's status, so it initializes the Windows Runtime first, for as long as it watches.
    match builder.spawn(move || {
        let _runtime = crate::winrt::WinRtThread::enter();
        watch_until_done(watched, || read(), interval);
    }) {
        Ok(_) => Ok(()),
        Err(e) => {
            UNWATCHED.lock().unwrap_or_else(std::sync::PoisonError::into_inner).push(Unwatched { pending, status, deadline });
            Err(e)
        }
    }
}

/// Hold the device named `key` while changing its settings. An unwatched job that has ended is released first: an
/// app prepares before it acquires, so waiting for `acquire` to look in would leave the device refused for good.
fn hold_for_settings(key: &str) -> Result<guard::Hold, ScanError> {
    look_in_on_unwatched();
    guard::hold(key)
}

/// Release each unwatched job that has ended or passed its watch limit; the rest keep the device.
fn look_in_on_unwatched() {
    let mut jobs = UNWATCHED.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    jobs.retain(|job| {
        let ended = Instant::now() >= job.deadline || matches!((job.status)(), Ok(s) if s != AsyncStatus::Started);
        if ended {
            job.pending.lock().unwrap_or_else(std::sync::PoisonError::into_inner).release();
        }
        !ended
    });
}

/// How long a watch waits for a job Windows could not report on: past it, the job is taken as lost, and the device is
/// released to rest.
const WATCH_LIMIT: Duration = Duration::from_secs(600);

/// Release `pending` once `status` reports the job ended, or at [`WATCH_LIMIT`]; a status that cannot be read is
/// waited out like a running one.
fn watch_until_done(pending: Arc<std::sync::Mutex<Outstanding>>, status: impl Fn() -> windows::core::Result<AsyncStatus>, interval: Duration) {
    let deadline = Instant::now() + WATCH_LIMIT;
    while Instant::now() < deadline && !matches!(status(), Ok(s) if s != AsyncStatus::Started) {
        std::thread::sleep(interval);
    }
    pending.lock().unwrap_or_else(std::sync::PoisonError::into_inner).release();
}

impl WindowsJob {
    pub fn acquire(self, cancelled: impl Fn() -> bool, report: impl Fn(ScanEvent)) -> Result<WindowsScan, ScanError> {
        retry_leftovers();
        look_in_on_unwatched();
        let mut lease = Some(guard::lease(&self.scanner.key)?);
        // Windows says the feeder is empty only once asked to scan it.
        let result = crate::capabilities::feeder_then_glass(self.settings.source, |source| {
            self.scan(self.settings.with_source(source), &cancelled, &report, &mut lease)
        });
        // A job Windows did not confirm as stopped took the lease with it, to end when Windows reports it done.
        if let Some(lease) = lease {
            lease.finished(result.as_ref().is_ok_and(|scan| scan.warning.is_none()));
        }
        result
    }

    fn scan(
        &self,
        settings: Settings,
        cancelled: &impl Fn() -> bool,
        report: &impl Fn(ScanEvent),
        lease: &mut Option<guard::Lease>,
    ) -> Result<WindowsScan, ScanError> {
        let folder = tempfile::Builder::new().prefix("craft-scan-").tempdir().map_err(|e| e.to_string())?;
        let storage =
            StorageFolder::GetFolderFromPathAsync(&HSTRING::from(folder.path().as_os_str())).and_then(|op| op.join()).map_err(|e| e.to_string())?;
        if cancelled() {
            return Err(ScanError::cancelled());
        }
        let root = folder.path().canonicalize().map_err(|e| e.to_string())?;
        let (source, format, dpi) = self.scanner.configure(settings)?;
        let deskew = Deskew::unavailable_for(source == ImageScannerScanSource::Feeder);
        let mut scan = WindowsScan {
            files: Vec::new(),
            pdf: format == ImageScannerFormat::Pdf,
            dpi,
            deskew,
            source: settings.source,
            warning: None,
            failure: None,
        };
        let job = self.scanner.device.ScanFilesToFolderAsync(source, &storage).map_err(|e| e.to_string())?;
        let requested = Instant::now();
        // This callback counts completed files, not percent. Some drivers only produce one multipage file.
        let files = Arc::new(AtomicU32::new(0));
        let handler = file_counter(files.clone());
        let _ = job.SetProgress(&handler);
        report(ScanEvent::Scanning);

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
        let mut arrived_before_cancel = None;
        let mut last = (0, 0);
        let mut over_limit = false;
        let mut checked = Instant::now();
        let status = loop {
            let status = match progress(job.Status(), requested.elapsed()) {
                Ok(status) => status,
                Err(e) => {
                    return lost(
                        scan,
                        &root,
                        || files.load(Ordering::Acquire),
                        &e,
                        || {
                            let _ = job.Cancel();
                            wait_for_stop(Instant::now() + Duration::from_secs(3), || job.Status()).is_some()
                        },
                        |scan| hand_over(scan, folder, lease, release_on_completion, watch),
                    );
                }
            };
            if status != AsyncStatus::Started {
                break status;
            }
            if cancelled() || over_limit {
                let completed = files.load(Ordering::Acquire);
                // Equal creation timestamps can make the provisional order ambiguous.
                // The final list supplies that order; retain the filenames for comparison.
                let names = (!over_limit && completed > 0)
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
                let (cancel, saved) = match hold_completed(&root, completed) {
                    Ok(held) => (job.Cancel(), held.read(&mut scan)),
                    Err(_) => {
                        let saved = completed_paths(&root, completed)
                            .map_err(ScanError::from)
                            .and_then(|paths| read_files(paths.into_iter().map(Ok), &root, &mut scan));
                        (job.Cancel(), saved)
                    }
                };
                scan.fail(&if over_limit {
                    ScanError::new(ErrorKind::Limit, "The scan reached the file or data limit.")
                } else {
                    ScanError::cancelled()
                });
                if let Err(e) = saved {
                    scan.warn(e.message());
                } else {
                    arrived_before_cancel = names;
                }
                if let Err(e) = cancel {
                    arrived_before_cancel = None;
                    scan.warn(&format!("Windows could not cancel the job: {e}"));
                }
                if let Some(status) = wait_for_stop(Instant::now() + Duration::from_secs(3), || job.Status()) {
                    break status;
                }
                scan.warn("Windows did not confirm that the scanner stopped in time.");
                // The driver may still be writing, and the device may still be scanning. Completion releases the
                // spool and the device, though the caller can already open the saved pages.
                hand_over(&mut scan, folder, lease, release_on_completion, watch);
                return scan.finish();
            }
            if checked.elapsed() >= Duration::from_millis(250) {
                // Windows does not promise a final length for a file still being spooled.
                let now = spool_measurement(folder.path(), &files, last.1);
                over_limit |= now.0 > 512 || now.1 > 512 * 1024 * 1024;
                if now != last {
                    report(ScanEvent::WindowsTransfer { files: now.0, bytes: now.1 });
                    last = now;
                }
                checked = Instant::now();
            }
            std::thread::sleep(Duration::from_millis(60));
        };
        match job.GetResults().and_then(|r| r.ScannedFiles()).and_then(|list| Ok((list.Size()?, list))) {
            Ok((count, ordered)) => {
                report(ScanEvent::WindowsTransfer { files: count, bytes: last.1 });
                if count == 0 && status == AsyncStatus::Completed {
                    scan.nothing_delivered();
                }
                if count > 0 {
                    if count > 512 {
                        scan.warn("The scan reached the file limit.");
                    }
                    let paths = (0..count.min(512))
                        .map(|i| ordered.GetAt(i).and_then(|f| f.Path()).map(|p| p.to_os_string().into()).map_err(|e| e.to_string()));
                    if let Err(error) = read_files(paths, &root, &mut scan) {
                        scan.listing_failed(&error);
                    } else if count <= 512
                        && status == AsyncStatus::Completed
                        && arrived_before_cancel.as_ref().is_some_and(|names| scan.all_files_arrived(names))
                    {
                        // The complete driver list contains only files already delivered before Cancel.
                        scan.warning = None;
                        scan.failure = None;
                    }
                }
            }
            Err(error) if scan.warning.is_none() => scan.keep_completed(&root, files.load(Ordering::Acquire), &describe(&error)),
            Err(_) => {}
        }
        scan.finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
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
        let result = await_start(not_started, stop, || cancelled = true, Duration::ZERO);
        assert_eq!(result.err().map(|e| e.kind()), Some(ErrorKind::Offline));
        assert!(cancelled, "the operation was left running");
        // Another failure of its status is returned at once, uncancelled.
        let busy = || Err(windows::core::Error::from(windows::core::HRESULT(0x8021_0006u32 as i32)));
        let mut cancelled = false;
        assert!(await_start(busy, || None, || cancelled = true, Duration::ZERO).is_err());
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
        let supported = |f| f == ImageScannerFormat::Jpeg || f == ImageScannerFormat::Tiff;
        assert_eq!(format_for(Colour::Mono, supported), Some(ImageScannerFormat::Tiff));
        assert_eq!(format_for(Colour::Gray, supported), Some(ImageScannerFormat::Jpeg));
        assert_eq!(format_for(Colour::Mono, |f| f == ImageScannerFormat::Jpeg), None);
    }
    #[test]
    fn a_feeder_job_that_completes_with_no_file_is_an_empty_feeder() {
        let scan = |source| WindowsScan { files: Vec::new(), pdf: false, dpi: 300.0, deskew: Deskew::NotAsked, source, warning: None, failure: None };
        let mut feeder = scan(Source::Feeder);
        feeder.nothing_delivered();
        assert_eq!(feeder.finish().err().map(|e| e.kind()), Some(ErrorKind::FeederEmpty));
        // So an automatic scan turns to the glass.
        let mut tried = Vec::new();
        let _ = crate::capabilities::feeder_then_glass(Source::Auto, |source| {
            tried.push(source);
            let mut job = scan(source);
            job.nothing_delivered();
            job.finish()
        });
        assert_eq!(tried, [Source::Feeder, Source::Glass]);
        // A glass job with no file, and a cancelled feeder job, keep their own errors.
        let mut glass = scan(Source::Glass);
        glass.nothing_delivered();
        assert_eq!(glass.finish().err().map(|e| e.kind()), Some(ErrorKind::Other));
        let mut cancelled = scan(Source::Feeder);
        cancelled.fail(&ScanError::cancelled());
        cancelled.nothing_delivered();
        assert_eq!(cancelled.finish().err().map(|e| e.kind()), Some(ErrorKind::Cancelled));
    }

    #[test]
    fn a_spool_folder_still_in_use_when_the_job_ends_is_remembered_and_removed_by_a_later_try() {
        use std::os::windows::fs::OpenOptionsExt;
        let key = format!("windows-test-{}", line!());
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().to_owned();
        // The driver still holds a page open, without letting it be deleted, when Windows reports the job done.
        let held = fs::OpenOptions::new().write(true).create_new(true).share_mode(0).open(path.join("page.jpg")).unwrap();
        let mut outstanding = Outstanding { folder: Some(dir), lease: Some(guard::lease(&key).unwrap()) };
        outstanding.release();
        assert!(path.exists());
        let remembered = || LEFTOVER.lock().unwrap().contains(&path);
        assert!(remembered(), "the folder left behind is remembered for a later try");
        assert!(guard::lease(&key).is_err_and(|e| e.kind() == ErrorKind::Resting), "the device was released all the same");
        // Once the file is let go, the next try removes the folder.
        drop(held);
        retry_leftovers();
        assert!(!path.exists() && !remembered());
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
            failure: None,
        };
        let key = format!("windows-test-{}", line!());
        let mut lease = Some(guard::lease(&key).unwrap());
        let mut completion = None;
        hand_over(
            &mut scan(),
            tempfile::tempdir().unwrap(),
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
        let mut lease = Some(guard::lease(&other).unwrap());
        let mut unscheduled = scan();
        let folder = tempfile::tempdir().unwrap();
        let spool = folder.path().to_owned();
        let mut watched = None;
        hand_over(
            &mut unscheduled,
            folder,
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
        );
        assert_eq!(states.get(), 3, "released only once the job was seen to end");
        assert!(!spool.exists());
        assert!(guard::lease(&other).is_err_and(|e| e.kind() == ErrorKind::Resting));
    }

    #[test]
    fn the_watch_reads_the_job_status_on_a_thread_that_initialized_the_windows_runtime() {
        let key = format!("windows-test-{}", line!());
        let pending = Arc::new(std::sync::Mutex::new(Outstanding { folder: None, lease: Some(guard::lease(&key).unwrap()) }));
        let (seen, reads) = std::sync::mpsc::channel();
        let status: JobStatus = Arc::new(move || {
            let _ = seen.send(crate::winrt::joined_the_multithreaded_apartment());
            Ok(AsyncStatus::Completed)
        });
        watch_on(std::thread::Builder::new(), pending, status, Duration::ZERO).unwrap();
        let initialized = reads.recv_timeout(Duration::from_secs(10)).expect("the watch read the status");
        assert!(initialized, "the watcher called the Windows Runtime without initializing it");
    }

    #[test]
    fn preparing_a_scan_releases_an_unwatched_job_that_has_ended() {
        // A job no watcher could take holds the device. The app's next step is `prepare`, before any `acquire`.
        let key = format!("windows-test-{}", line!());
        let pending = Arc::new(std::sync::Mutex::new(Outstanding { folder: None, lease: Some(guard::lease(&key).unwrap()) }));
        let done = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let status: JobStatus = {
            let done = done.clone();
            Arc::new(move || Ok(if done.load(Ordering::Acquire) { AsyncStatus::Completed } else { AsyncStatus::Started }))
        };
        let refused = std::thread::Builder::new().stack_size(usize::MAX / 2);
        assert!(watch_on(refused, pending, status, Duration::ZERO).is_err(), "the watcher's thread was refused");
        // While the job runs, its settings are not changed beside it.
        assert!(hold_for_settings(&key).is_err_and(|e| e.kind() == ErrorKind::Busy));
        // Once it has ended, preparing the next scan releases it and may change the settings.
        done.store(true, Ordering::Release);
        assert!(hold_for_settings(&key).is_ok(), "an ended job kept the device from being prepared");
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
            failure: None,
        };
        let key = format!("windows-test-{}", line!());
        let mut lease = Some(guard::lease(&key).unwrap());
        let folder = tempfile::tempdir().unwrap();
        let spool = folder.path().to_owned();
        // The job runs until `done` is set. A stack no system can reserve makes the watcher's thread fail to start.
        let done = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let status: JobStatus = {
            let done = done.clone();
            Arc::new(move || Ok(if done.load(Ordering::Acquire) { AsyncStatus::Completed } else { AsyncStatus::Started }))
        };
        let refused = std::thread::Builder::new().stack_size(usize::MAX / 2);
        hand_over(&mut scan, folder, &mut lease, |_| false, |pending| watch_on(refused, pending, status, Duration::ZERO));
        // The scan still returns its page, and says the job was not watched; the job is not taken as stopped.
        assert_eq!(scan.files.len(), 1);
        assert!(scan.warning.as_deref().is_some_and(|w| w.contains("Could not start watching")), "{:?}", scan.warning);
        assert!(guard::lease(&key).is_err_and(|e| e.kind() == ErrorKind::Busy), "the job may still run");
        look_in_on_unwatched();
        assert!(guard::lease(&key).is_err_and(|e| e.kind() == ErrorKind::Busy) && spool.is_dir(), "a running job keeps the device");
        // A later scan sees the job ended, and releases the device and the spool.
        done.store(true, Ordering::Release);
        look_in_on_unwatched();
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
            failure: None,
        };
        let offline = windows::core::Error::from(windows::Win32::Devices::ImageAcquisition::WIA_ERROR_OFFLINE);
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        fs::write(root.join("page-1.png"), [1, 2, 3]).unwrap();
        let mut stopped = false;
        let kept = lost(
            scan(),
            &root,
            || 1,
            &offline,
            || {
                stopped = true;
                true
            },
            |_| panic!("the stop was confirmed"),
        )
        .expect("the completed page is kept");
        assert!(stopped, "the device is stopped first");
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
            true
        };
        let kept = lost(scan(), &root, || completed.get(), &offline, finishing, |_| {}).expect("the completed pages are kept");
        assert_eq!(kept.files.len(), 2, "the page finished during the stop was dropped");
        // With no page completed, the reason is the scan's error.
        let empty = tempfile::tempdir().unwrap();
        let error = lost(scan(), &empty.path().canonicalize().unwrap(), || 0, &offline, || true, |_| {}).err().expect("no page");
        assert_eq!(error.kind(), ErrorKind::Offline);
        // A stop Windows does not confirm is said, and the spool goes to the job's completion instead of being removed.
        let mut handed_over = false;
        let kept = lost(scan(), &root, || 1, &offline, || false, |_| handed_over = true).expect("the completed page is kept");
        assert!(handed_over, "the spool would be removed while the driver may still write to it");
        assert!(kept.warning.is_some_and(|w| w.contains("did not confirm")));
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
            failure: None,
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
        assert_eq!(scan.files, [("back.png".to_owned(), vec![2]), ("front.png".to_owned(), vec![1])]);
    }

    #[test]
    fn completed_files_held_before_a_cancel_survive_the_driver_removing_them() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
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
            failure: None,
        };
        held.read(&mut scan).expect("the held bytes are read");
        assert_eq!(scan.files, [("page-1.png".to_owned(), vec![1, 2, 3])]);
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
            failure: None,
        };
        let mut only = scan(Vec::new());
        let error = read_files([Ok(big.clone())], &root, &mut only).expect_err("the file is over the limit");
        only.listing_failed(&error);
        assert_eq!(only.finish().err().map(|e| e.kind()), Some(ErrorKind::Limit));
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
        assert_eq!(spool_measurement(dir.path(), &count, 0), (0, 2048));
        callback.Invoke(None, 1).unwrap();
        let second = dir.path().join("second.tmp");
        fs::write(&second, vec![0; 512]).unwrap();
        assert_eq!(spool_measurement(dir.path(), &count, 2048), (1, 2560));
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
        assert_eq!(spool_measurement(dir.path(), &count, 2560), (1, 2560));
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
}
