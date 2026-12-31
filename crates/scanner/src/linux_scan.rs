//! SANE acquisition through the system's scanimage frontend.
mod options;
mod process;
mod transfer;

use crate::{Capabilities, Colour, Deskew, ErrorKind, ScanError, Settings, Source, guard};
use options::{Mode, Options};
pub use process::take_unremoved_scan_folders;
use std::cell::{Cell, RefCell};
use std::time::Instant;
use transfer::Hardware;
pub use transfer::{SaneJob, SaneScan, scan_folder_from_another_boot, scan_folder_in_use};

pub fn installed_until(cancelled: impl Fn() -> bool) -> Result<Vec<(String, String)>, ScanError> {
    let text = process::query(&["--formatted-device-list=%d\t%v\t%m%n".into()], &cancelled)?;
    let mut devices: Vec<(String, String)> = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for line in text.lines() {
        let mut fields = line.split('\t');
        let (Some(id), Some(vendor), Some(model)) = (fields.next(), fields.next(), fields.next()) else { continue };
        // The first row for an id wins; `seen` records it only once the row is accepted.
        if fields.next().is_some() || id.is_empty() || id.len() > 2048 || !seen.insert(id) {
            continue;
        }
        let (vendor, model) = (vendor.trim(), model.trim());
        let name = if vendor.is_empty()
            || ["escl", "wsd", "noname"].contains(&vendor.to_ascii_lowercase().as_str())
            || model.to_lowercase().starts_with(&vendor.to_lowercase())
        {
            model.to_string()
        } else {
            format!("{vendor} {model}").trim().to_owned()
        };
        devices.push((id.to_owned(), if name.is_empty() { id.into() } else { name }));
    }
    let mut names = std::collections::HashMap::new();
    for (_, name) in &devices {
        *names.entry(name.to_lowercase()).or_insert(0usize) += 1;
    }
    for (id, name) in &mut devices {
        if names[&name.to_lowercase()] > 1 {
            *name = format!("{name} ({id})");
        }
    }
    Ok(devices)
}

pub struct SaneScanner {
    device: Option<String>,
    id: String,
    modes: Vec<Mode>,
}

// Once a running query sees cancellation, later variants must not resume the operation.
fn latched_cancel(cancelled: impl Fn() -> bool) -> impl Fn() -> bool {
    let seen = Cell::new(false);
    move || {
        seen.set(seen.get() || cancelled());
        seen.get()
    }
}

fn options(id: &str, args: &[String], cancelled: &dyn Fn() -> bool, probes: &Probes) -> Result<String, ScanError> {
    let mut read = vec![format!("--device-name={id}"), "--all-options".into(), "--format=png".into()];
    read.extend_from_slice(args);
    probes.query(&read, cancelled)
}

/// The device's slot for the settings probes of one open or one prepare. Each probe starts a driver that opens the
/// scanner and sets options on it, so none runs beside a job of the device, or while a job that may still be running
/// waits for its check: the slot is the one jobs take, under the driver's own name and the device ID the scanner was
/// given. It is taken before the first probe, and again before a later one when a driver still stopping kept it.
struct Probes {
    key: String,
    also: Option<String>,
    held: RefCell<Option<guard::Lease>>,
}

impl Probes {
    fn hold(id: &str, device: Option<&str>) -> Result<Self, ScanError> {
        let key = format!("sane:{id}");
        let held = guard::settings_lease(&key, device)?;
        Ok(Self { key, also: device.map(str::to_owned), held: RefCell::new(Some(held)) })
    }

    fn query(&self, args: &[String], cancelled: &dyn Fn() -> bool) -> Result<String, ScanError> {
        let mut held = self.held.borrow_mut();
        if held.is_none() {
            *held = Some(guard::settings_lease(&self.key, self.also.as_deref())?);
        }
        process::query_holding(args, cancelled, &mut held)
    }
}

impl SaneScanner {
    /// Name the physical device this driver belongs to, such as a [`crate::discovery::Device`]'s `id`, so that it
    /// shares a lease and cooldown with the device's other routes in this process only. Without it the
    /// SANE device name names the device.
    pub fn with_device_id(mut self, id: &str) -> Self {
        self.device = Some(id.to_owned());
        self
    }

    pub fn open(id: &str, name: &str) -> Result<(Self, Capabilities), ScanError> {
        Self::open_until(id, name, || false)
    }

    pub fn open_until(id: &str, name: &str, cancelled: impl Fn() -> bool) -> Result<(Self, Capabilities), ScanError> {
        Self::open_under(id, name, None, cancelled)
    }

    /// [`SaneScanner::open`] for a driver whose physical device is already known, such as a
    /// [`crate::discovery::Device`]'s `id`. Opening starts the driver to read and try the scanner's settings, and
    /// under the driver's own name alone that could run beside a job another route has on the device: with the ID
    /// it is also refused while such a job runs, or waits for its check, in this process. The scanner it returns is
    /// the one [`SaneScanner::with_device_id`] gives.
    pub fn open_with_device_id(id: &str, name: &str, device: &str) -> Result<(Self, Capabilities), ScanError> {
        Self::open_with_device_id_until(id, name, device, || false)
    }

    pub fn open_with_device_id_until(id: &str, name: &str, device: &str, cancelled: impl Fn() -> bool) -> Result<(Self, Capabilities), ScanError> {
        Self::open_under(id, name, Some(device), cancelled)
    }

    fn open_under(id: &str, name: &str, device: Option<&str>, cancelled: impl Fn() -> bool) -> Result<(Self, Capabilities), ScanError> {
        let probes = Probes::hold(id, device)?;
        let (scanner, capabilities) = Self::open_with(id, name, cancelled, |args, stop| options(id, args, stop, &probes))?;
        Ok((Self { device: device.map(str::to_owned), ..scanner }, capabilities))
    }

    fn open_with(
        id: &str,
        name: &str,
        cancelled: impl Fn() -> bool,
        query: impl Fn(&[String], &dyn Fn() -> bool) -> Result<String, ScanError>,
    ) -> Result<(Self, Capabilities), ScanError> {
        let stopped = latched_cancel(cancelled);
        let inspect = |args: &[String]| {
            if stopped() {
                return Err(ScanError::new(ErrorKind::Cancelled, "Scanner inspection stopped."));
            }
            query(args, &stopped)
        };
        let listing = inspect(&[])?;
        let first = Options(&listing);
        let mut sources = Vec::new();
        for n in first.choices("--source") {
            if let Some(source) = options::source(n)
                && !sources.iter().any(|(s, _)| *s == source)
            {
                sources.push((source, Some(n)));
            }
        }
        if sources.is_empty() {
            sources.push((Source::DeviceDefault, None));
        }
        // The umax_pp Astra 610 uses the sensor grid, even when output is downsampled.
        // Unknown pixel scales leave the full bed available without guessing a paper size.
        let model = name.to_ascii_lowercase();
        let scale = (id.starts_with("umax_pp:") && model.split_whitespace().any(|word| matches!(word, "610" | "610p"))).then_some(300);
        let mut modes = Vec::new();
        let mut last_error = None;
        let explicit_duplex = sources.iter().any(|(s, _)| *s == Source::Duplex);
        // The feeder's own duplex switch, tried only if the explicit duplex source gives no usable mode.
        let mut deferred_duplex = None;
        for (source, token) in sources {
            let args: Vec<String> = token.filter(|_| first.writable("--source")).into_iter().map(|v| format!("--source={v}")).collect();
            let source_listing = if token == first.current("--source") || token.is_none() {
                listing.clone()
            } else {
                match inspect(&args) {
                    Ok(s) => s,
                    Err(e) => {
                        last_error = Some(e);
                        continue;
                    }
                }
            };
            let src = Options(&source_listing);
            let fixed_duplex = (!src.writable("--duplex") && src.current("--duplex").is_some_and(|v| v.eq_ignore_ascii_case("yes")))
                || (!src.writable("--adf-mode") && src.current("--adf-mode").is_some_and(|v| v.eq_ignore_ascii_case("duplex")));
            let mode = if source == Source::Feeder && fixed_duplex { Source::Duplex } else { source };
            let mut variants = vec![(mode, args.clone(), source_listing.clone())];
            if source == Source::Feeder
                && let Some((off, on)) = duplex_args(&src)
            {
                let mut simplex = args.clone();
                simplex.push(off);
                variants.clear();
                match inspect(&simplex) {
                    Ok(text) => variants.push((source, simplex, text)),
                    Err(error) => last_error = Some(error),
                }
                let mut both = args;
                both.push(on);
                if explicit_duplex {
                    deferred_duplex = Some(both);
                } else if let Ok(text) = inspect(&both) {
                    variants.push((Source::Duplex, both, text));
                }
            }
            for (mode, base, description) in variants {
                add_colour_modes(mode, base, &description, &inspect, &mut modes, &mut last_error, scale);
            }
        }
        if let Some(both) = deferred_duplex
            && !modes.iter().any(|m| m.profile.mode == Source::Duplex)
            && let Ok(text) = inspect(&both)
        {
            add_colour_modes(Source::Duplex, both, &text, &inspect, &mut modes, &mut last_error, scale);
        }
        if stopped() {
            return Err(ScanError::new(ErrorKind::Cancelled, "Scanner inspection stopped."));
        }
        if modes.is_empty() {
            return Err(last_error.unwrap_or_else(|| ScanError::new(ErrorKind::Unsupported, "SANE did not report a usable scan configuration.")));
        }
        let caps = Capabilities { model: name.into(), profiles: modes.iter().map(|p| p.profile.clone()).collect() };
        Ok((Self { id: id.into(), modes, device: None }, caps))
    }

    pub fn prepare(&self, settings: Settings) -> Result<SaneJob, ScanError> {
        self.prepare_until(settings, || false)
    }

    pub fn prepare_until(&self, settings: Settings, cancelled: impl Fn() -> bool) -> Result<SaneJob, ScanError> {
        let cancelled = latched_cancel(cancelled);
        let probes = Probes::hold(&self.id, self.device.as_deref())?;
        let query = |args: &[String], stop: &dyn Fn() -> bool| probes.query(args, stop);
        if let Some(feeder) = settings.source.feeder_part() {
            // The driver checks both sources now; the scan runs the glass's only if the feeder has no documents.
            let mut job = self.prepare_with(settings.with_source(feeder), &cancelled, Instant::now, query)?;
            let glass = self.prepare_with(settings.with_source(Source::Glass), &cancelled, Instant::now, query)?;
            job.glass = Some((glass.args, glass.deskew, glass.hardware));
            job.source = settings.source;
            return Ok(job);
        }
        self.prepare_with(settings, cancelled, Instant::now, query)
    }

    fn prepare_with(
        &self,
        settings: Settings,
        cancelled: impl Fn() -> bool,
        now: impl Fn() -> Instant,
        validate: impl Fn(&[String], &dyn Fn() -> bool) -> Result<String, ScanError>,
    ) -> Result<SaneJob, ScanError> {
        let deadline = now() + process::QUERY_TIMEOUT;
        let cancelled = latched_cancel(cancelled);
        let check_stop = || {
            if cancelled() {
                Err(ScanError::cancelled())
            } else if now() >= deadline {
                Err(ScanError::new(ErrorKind::Offline, "The Linux scanner driver timed out validating the scan settings."))
            } else {
                Ok(())
            }
        };
        check_stop()?;
        let m = self
            .modes
            .iter()
            .find(|m| m.profile.region(settings).is_some())
            .ok_or_else(|| ScanError::new(ErrorKind::Unsupported, "The Linux scanner driver does not support these settings."))?;
        let mut args = vec![format!("--device-name={}", self.id)];
        args.extend_from_slice(&m.args);
        for flag in &m.dpi_flags {
            args.push(format!("{flag}={}", settings.dpi));
        }
        let mut integer_alternatives = Vec::new();
        // Each size read back: its flag, where its operand is in `args` (none for one the device sets itself), the size
        // the paper needs, and the most the driver allows.
        let mut sizes = Vec::new();
        if let Some([x, y]) = m.area {
            let (w, h) = settings.paper.dimensions(m.profile.max);
            let mm = |n: u32, range: (f64, f64)| (f64::from(n) * 25.4 / 300.).clamp(range.0, range.1);
            for (flag, size, range) in [("-x", w, x), ("-y", h, y)] {
                if range.0 == range.1 {
                    // A size the device sets itself is never set, but it may have changed since it was listed: its
                    // readback must still cover the paper.
                    let needed = match m.pixels_per_inch {
                        Some(scale) => (f64::from(size) * f64::from(scale) / 300.).floor(),
                        None => f64::from(size) * 25.4 / 300.,
                    };
                    sizes.push((flag, None, needed, f64::INFINITY));
                } else {
                    if let Some(scale) = m.pixels_per_inch {
                        let pixels = (f64::from(size) * f64::from(scale) / 300.).ceil().clamp(range.0, range.1);
                        args.extend([flag.into(), pixels.to_string()]);
                        sizes.push((flag, Some(args.len() - 1), pixels, range.1));
                        continue;
                    }
                    let value = mm(size, range);
                    let operand = millimetres(value);
                    args.extend([flag.into(), operand.clone()]);
                    sizes.push((flag, Some(args.len() - 1), value, range.1));
                    if operand.contains('.') && range.0.ceil() <= range.1.floor() {
                        integer_alternatives.push((args.len() - 1, value.round().clamp(range.0.ceil(), range.1.floor()).to_string()));
                    }
                }
            }
        }
        let feeder = matches!(settings.source, Source::Feeder | Source::Duplex);
        // A feeder's pages are straightened where the driver offers it, unless the settings say not to; otherwise a
        // remembered setting is turned off. A driver that refuses the option with these settings scans without it.
        let asked = feeder && settings.straighten;
        // Only a settable option is sent; a read-only one is still read back below.
        let straighten = match m.deskew.as_ref().filter(|_| m.deskew_settable) {
            Some(option) => vec![Some(format!("{option}={}", if asked { "yes" } else { "no" })), None],
            None => vec![None],
        };
        // A driver can accept a size and round it down to its own step without failing. Read the sizes back with the
        // job's own operands; where one falls short of the paper, try the driver's next step up once. A driver whose
        // listing does not say keeps the validated operands.
        let covering = |mut job: Vec<String>| -> Result<Covered, ScanError> {
            let short = || ScanError::new(ErrorKind::Unsupported, "The Linux scanner driver would scan less than the selected paper.");
            for attempt in 0..2 {
                let mut read = job.clone();
                read.extend(["--all-options".into(), "--format=png".into()]);
                check_stop()?;
                let listing = validate(&read, &|| check_stop().is_err());
                check_stop()?;
                // Without the readback the resolution the driver keeps is unconfirmed, so the job is not prepared.
                let listing = match listing {
                    Ok(listing) => listing,
                    Err(error) => return Ok(Err(error)),
                };
                // A resolution from a range printed inexactly is a candidate: the driver must keep it as asked. One the
                // device sets itself is read back too: it may have changed since it was listed.
                for flag in &m.dpi_readback {
                    // A tracked resolution the listing does not give as a number (one listed inactive, say) is not
                    // confirmed either.
                    let Some(got) = options::effective_dpi(&listing, flag) else {
                        return Ok(Err(ScanError::new(
                            ErrorKind::Unsupported,
                            "The Linux scanner driver did not say which resolution it would scan at.",
                        )));
                    };
                    if (got - f64::from(settings.dpi)).abs() > options::printed_error(got) {
                        return Ok(Err(ScanError::new(
                            ErrorKind::Unsupported,
                            format!("The Linux scanner driver would scan at {got} dpi, not the chosen {} dpi.", settings.dpi),
                        )));
                    }
                }
                for (option, listed) in &m.expected {
                    if Options(&listing).current(option) != Some(listed.as_str()) {
                        return Ok(Err(ScanError::new(
                            ErrorKind::Unsupported,
                            "The scanner changed its own source or colour setting since it was listed, so it would not scan as chosen.",
                        )));
                    }
                }
                // What the job sets is read back too: a driver may move one selection when a later option is set. Only
                // a value the listing gives counts against it. An option the readback lists as inactive says nothing
                // of what the driver will use, and some drivers mark a selection inactive while they keep it: the
                // scan then reports that setting as unconfirmed, as it does every hardware setting.
                let unread = |options: &[&str]| {
                    job.iter()
                        .filter_map(|operand| operand.split_once('='))
                        .any(|(option, _)| options.contains(&option) && Options(&listing).inactive(option))
                };
                let unread = (unread(&["--source", "--duplex", "--adf-mode"]), unread(&["--mode"]));
                for (option, sent) in job.iter().filter_map(|operand| operand.split_once('=')) {
                    if ["--source", "--mode", "--duplex", "--adf-mode"].contains(&option)
                        && Options(&listing).current(option).is_some_and(|kept| !kept.eq_ignore_ascii_case(sent))
                    {
                        return Ok(Err(ScanError::new(
                            ErrorKind::Unsupported,
                            "The Linux scanner driver did not keep the chosen source, colour or sides, so it would not scan as chosen.",
                        )));
                    }
                }
                let mut moved = false;
                for &(flag, index, wanted, most) in &sizes {
                    if m.pixels_per_inch.is_some() {
                        let opts = Options(&listing);
                        let actual = opts.current(flag).and_then(|v| v.trim_end_matches("pel").parse::<u32>().ok());
                        if !opts.value(flag).is_some_and(|v| v.contains("pel"))
                            || !actual.is_some_and(|v| f64::from(v) >= wanted && f64::from(v) <= most)
                        {
                            return Ok(Err(short()));
                        }
                        continue;
                    }
                    // A size the listing does not give as a number (one a later setting made inactive, say) does not
                    // show that the paper is covered, as with the resolution.
                    let Some(got) = options::effective_mm(&listing, flag) else {
                        return Ok(Err(ScanError::new(
                            ErrorKind::Unsupported,
                            "The Linux scanner driver did not say how much of the selected paper it would scan.",
                        )));
                    };
                    if got + SIZE_TOLERANCE_MM >= wanted {
                        continue;
                    }
                    let next = options::step_mm(&listing, flag).map(|step| got + step * ((wanted - got) / step).ceil());
                    match (next, index) {
                        (Some(next), Some(index)) if attempt == 0 && next <= most + SIZE_TOLERANCE_MM => {
                            job[index] = millimetres(next.min(most));
                            moved = true;
                        }
                        _ => return Ok(Err(short())),
                    }
                }
                if !moved {
                    let straightening =
                        m.deskew.as_deref().and_then(|option| Options(&listing).current(option)).map(|v| v.eq_ignore_ascii_case("yes"));
                    return Ok(Ok((job, straightening, unread)));
                }
            }
            Ok(Err(short()))
        };
        // scanimage prints integer and fixed millimetre ranges alike. Validate the exact
        // operands first, then try integer operands only on the axes that need them.
        let mut first_error = None;
        for deskew in straighten {
            first_error = None;
            let mut base = args.clone();
            base.extend(deskew.clone());
            for mask in 0..1 << integer_alternatives.len() {
                let mut check = base.clone();
                for (bit, (index, integer)) in integer_alternatives.iter().enumerate() {
                    if mask & (1 << bit) != 0 {
                        check[*index].clone_from(integer);
                    }
                }
                check.extend(["--dont-scan".into(), "--format=png".into()]);
                check_stop()?;
                let result = validate(&check, &|| check_stop().is_err());
                check_stop()?;
                let covered = match result {
                    Ok(_) => {
                        check.truncate(base.len());
                        covering(check)?
                    }
                    Err(error) => Err(error),
                };
                match covered {
                    Ok((check, straightening, unread)) => {
                        return Ok(SaneJob {
                            args: check,
                            glass: None,
                            feeder,
                            source: settings.source,
                            deskew: match (asked, &deskew) {
                                // Not wanted, but the driver kept its own straightening on: it refused the opt-out, or
                                // remembered the setting where the option could not be sent.
                                (false, _) if straightening == Some(true) => Deskew::StillOn,
                                (false, _) => Deskew::NotAsked,
                                // Sent, but the driver reads its straightening back off: it did not take it.
                                (true, Some(_)) if straightening == Some(false) => Deskew::Unavailable,
                                (true, Some(_)) => Deskew::Accepted,
                                // Nothing could be sent, but the driver's own straightening reads on: the pages are
                                // straightened as asked.
                                (true, None) if straightening == Some(true) => Deskew::Accepted,
                                (true, None) => Deskew::Unavailable,
                            },
                            dpi: settings.dpi,
                            // The options no setting was sent for may change before the scan; the result confirms
                            // what the pages show and reports the rest as unconfirmed.
                            hardware: Hardware {
                                // A driver with an option for one axis only says nothing of the other axis, so the
                                // pages' own density is read for it too.
                                dpi: if m.dpi_readback.iter().any(|key| !m.dpi_flags.contains(key))
                                    || matches!(m.dpi_readback.as_slice(), ["--x-resolution"] | ["--y-resolution"])
                                {
                                    m.dpi_readback.clone()
                                } else {
                                    Vec::new()
                                },
                                deskew: m.deskew.clone().filter(|_| deskew.is_none()),
                                // Its duplex switch included: that decides whether a feeder scans one side or two.
                                source: unread.0 || m.expected.iter().any(|(option, _)| matches!(*option, "--source" | "--duplex" | "--adf-mode")),
                                colour: unread.1 || m.expected.iter().any(|(option, _)| *option == "--mode"),
                                size: sizes.iter().any(|&(_, index, ..)| index.is_none()),
                            },
                            device: self.device.clone().unwrap_or_else(|| format!("sane:{}", self.id)),
                        });
                    }
                    Err(error) => {
                        first_error.get_or_insert(error);
                    }
                }
            }
        }
        Err(first_error.unwrap_or_else(|| ScanError::new(ErrorKind::Unsupported, "Invalid scan geometry.")))
    }
}

/// How much a read-back size may fall short of the paper: half a millimetre, about six pixels at 300 dpi, covers
/// fixed-point rounding without accepting a driver's step.
const SIZE_TOLERANCE_MM: f64 = 0.5;

/// A job's operands once its read-back covers the paper, with whether the driver's own straightening reads on
/// (`None` when its listing does not say); or why it cannot.
type Covered = Result<(Vec<String>, Option<bool>, (bool, bool)), ScanError>;

/// A size in millimetres as a scanimage operand: three decimals at most, without trailing zeros.
fn millimetres(value: f64) -> String {
    let decimal = format!("{value:.3}");
    decimal.trim_end_matches('0').trim_end_matches('.').to_owned()
}

/// One scan mode per colour mode the driver lists for `base`, inspected again where the colour changes them.
fn add_colour_modes(
    mode: Source,
    base: Vec<String>,
    description: &str,
    inspect: &dyn Fn(&[String]) -> Result<String, ScanError>,
    modes: &mut Vec<Mode>,
    last_error: &mut Option<ScanError>,
    scale: Option<u32>,
) {
    let opts = Options(description);
    let mut colours = Vec::new();
    for v in opts.choices("--mode") {
        if let Some(colour) = options::colour(v)
            && !colours.iter().any(|(c, _)| *c == colour)
        {
            colours.push((colour, Some(v)));
        }
    }
    if colours.is_empty() {
        colours.push((Colour::DeviceDefault, None));
    }
    for (colour, token) in colours {
        let mut args = base.clone();
        if let Some(t) = token
            && opts.writable("--mode")
        {
            args.push(format!("--mode={t}"));
        }
        let other;
        let details = if token.is_none() || token == opts.current("--mode") {
            description
        } else {
            match inspect(&args) {
                Ok(s) => {
                    other = s;
                    &other
                }
                Err(e) => {
                    *last_error = Some(e);
                    continue;
                }
            }
        };
        if let Some(mut profile) = Mode::with_scale(mode, colour, args, &Options(details), scale) {
            // What the device sets itself is never sent, so the job is prepared only while it still reads this way.
            let fixed = |option: &str| opts.current(option).filter(|_| !opts.writable(option));
            let fixed_colour = token.filter(|_| !opts.writable("--mode"));
            // A feeder's sides are the device's own too where its duplex switch is: one-sided or two-sided as listed.
            let sides = |option: &str| fixed(option).filter(|_| matches!(mode, Source::Feeder | Source::Duplex));
            profile.expected =
                [("--source", fixed("--source")), ("--mode", fixed_colour), ("--duplex", sides("--duplex")), ("--adf-mode", sides("--adf-mode"))]
                    .into_iter()
                    .filter_map(|(o, v)| Some((o, v?.to_owned())))
                    .collect();
            modes.push(profile);
        }
    }
}

fn duplex_args(opts: &Options<'_>) -> Option<(String, String)> {
    if opts.writable("--duplex") && opts.value("--duplex").is_some_and(|v| v.contains("yes|no")) {
        return Some(("--duplex=no".into(), "--duplex=yes".into()));
    }
    if !opts.writable("--adf-mode") {
        return None;
    }
    let modes = opts.choices("--adf-mode");
    let off = modes.iter().find(|s| s.eq_ignore_ascii_case("simplex"))?;
    let on = modes.iter().find(|s| s.eq_ignore_ascii_case("duplex"))?;
    Some((format!("--adf-mode={off}"), format!("--adf-mode={on}")))
}

#[cfg(test)]
mod geometry_tests {
    use super::*;
    #[test]
    fn normal_and_adf_front_offer_both_glass_and_feeder() {
        // Synthetic source listing with the driver's glass and feeder labels.
        let (_, caps) = SaneScanner::open_with(
            "test",
            "Test scanner",
            || false,
            |_, _| Ok("--source Normal|ADF Front|Transparency [Normal]\n--mode Gray [Gray]\n--resolution 300dpi [300]".into()),
        )
        .unwrap();
        assert!(caps.sources().contains(&Source::Glass));
        assert!(caps.sources().contains(&Source::Feeder));
        assert_eq!(options::source("Transparency"), None);
    }

    fn geometry_fixture() -> (SaneScanner, Settings) {
        let opts = Options("--source FB|ADF [FB]\n-x 0..216mm [210]\n-y 0..350.5mm [297.5]");
        let fb = opts.choices("--source")[0];
        assert_eq!(options::source(fb), Some(Source::Glass));
        assert_eq!(options::source("FB2"), None);
        let mode = Mode::from_options(Source::Glass, Colour::DeviceDefault, vec![format!("--source={fb}")], &opts).unwrap();
        let scanner = SaneScanner { id: "test".into(), modes: vec![mode], device: None };
        let settings = Settings::new(Source::Glass, 0, Colour::DeviceDefault, crate::Paper::Letter);
        (scanner, settings)
    }

    #[test]
    fn pixel_geometry_uses_the_sensor_grid_and_checks_readback() {
        let listing = "--resolution 75|150|300dpi [150]\n-x 0..2550pel [2550]\n-y 0..3500pel [3300]";
        let (scanner, caps) = SaneScanner::open_with("umax_pp:test", "UMAX Astra 610P", || false, |_, _| Ok(listing.to_owned())).unwrap();
        let settings = Settings::new(Source::DeviceDefault, 150, Colour::DeviceDefault, crate::Paper::Letter);
        assert!(caps.supports(settings));
        let prepare = |text: &str| scanner.prepare_with(settings, || false, Instant::now, |_, _| Ok(text.to_owned()));
        let job = prepare(listing).unwrap();
        assert!(job.args.windows(2).any(|v| v == ["-x", "2550"]));
        assert!(job.args.windows(2).any(|v| v == ["-y", "3300"]));
        assert!(prepare(&listing.replace("[3300]", "[3200]")).is_err());
        let (_, unknown) = SaneScanner::open_with("other:test", "Unknown", || false, |_, _| Ok(listing.to_owned())).unwrap();
        assert!(!unknown.supports(settings));
    }

    #[test]
    fn integer_width_and_fractional_height_survive_driver_validation() {
        let (scanner, settings) = geometry_fixture();
        let job = scanner
            .prepare_with(
                settings,
                || false,
                Instant::now,
                |args, _| {
                    let value = |flag| &args[args.iter().position(|a| a == flag).unwrap() + 1];
                    value("-x").parse::<u32>().map_err(|_| "width requires an integer".to_owned())?;
                    assert_eq!(value("-y"), "279.4");
                    // The driver reads back the sizes it took.
                    Ok(if args.iter().any(|a| a == "--all-options") {
                        format!("-x 0..216mm [{}]\n-y 0..350.5mm [{}]\n", value("-x"), value("-y"))
                    } else {
                        String::new()
                    })
                },
            )
            .unwrap();
        assert!(job.args.iter().any(|arg| arg == "--source=FB"));
        assert!(job.args.windows(2).any(|args| args == ["-x", "216"]));
        assert!(job.args.windows(2).any(|args| args == ["-y", "279.4"]));
    }

    #[test]
    fn settings_are_not_probed_beside_a_job_of_the_device_or_before_its_check() {
        let (mut scanner, settings) = geometry_fixture();
        scanner.id = format!("probe-test-{}", line!());
        let own = format!("sane:{}", scanner.id);
        let device = format!("probe-test-device-{}", line!());
        let scanner = scanner.with_device_id(&device);
        // A job has the device, under the driver's own name or the ID the scanner was given: no driver is started to
        // try settings on it.
        for taken in [&own, &device] {
            let job = guard::lease(taken).unwrap();
            assert_eq!(scanner.prepare(settings).err().map(|e| e.kind()), Some(ErrorKind::Busy), "{taken}");
            job.unused();
        }
        // Opening holds the driver's own name, which every job of the driver has, and a device ID given with it.
        let job = guard::lease(&own).unwrap();
        assert_eq!(SaneScanner::open(&scanner.id, "desk").err().map(|e| e.kind()), Some(ErrorKind::Busy));
        job.unused();
        for taken in [&own, &device] {
            let job = guard::lease(taken).unwrap();
            let opened = SaneScanner::open_with_device_id(&scanner.id, "desk", &device);
            assert_eq!(opened.err().map(|e| e.kind()), Some(ErrorKind::Busy), "{taken}");
            job.unused();
        }
        // A job that may still be running waits for its check: the refusal names it.
        let check = crate::DeviceCheck::pending();
        let mut job = guard::lease(&device).unwrap();
        job.submitting(&check);
        drop(job);
        let refused = scanner.prepare(settings).err();
        assert_eq!(refused.as_ref().and_then(ScanError::check_before_retry), Some(&check));
        check.confirm_idle();
    }

    #[test]
    fn a_stopped_geometry_probe_does_not_retry_or_return_a_job() {
        let (scanner, settings) = geometry_fixture();
        let cancel = Cell::new(false);
        let calls = Cell::new(0);
        let result = scanner.prepare_with(
            settings,
            || cancel.get(),
            Instant::now,
            |_, stopped| {
                calls.set(calls.get() + 1);
                cancel.set(true);
                assert!(stopped());
                cancel.set(false);
                Err("interrupted query".into())
            },
        );
        assert_eq!(result.err().map(|e| e.kind()), Some(ErrorKind::Cancelled));
        assert_eq!(calls.get(), 1);
    }

    #[test]
    fn geometry_alternatives_share_one_deadline() {
        let (scanner, settings) = geometry_fixture();
        let now = Cell::new(Instant::now());
        let first_probe_time = process::QUERY_TIMEOUT / 2;
        let calls = Cell::new(0);
        let result = scanner.prepare_with(
            settings,
            || false,
            || now.get(),
            |_, stopped| {
                assert!(!stopped());
                calls.set(calls.get() + 1);
                if calls.get() == 1 {
                    now.set(now.get() + first_probe_time);
                    return Err("width requires an integer".into());
                }
                now.set(now.get() + (process::QUERY_TIMEOUT - first_probe_time));
                assert!(stopped());
                Ok(String::new())
            },
        );
        assert!(result.err().unwrap().message().contains("timed out"));
        assert_eq!(calls.get(), 2);
    }

    #[test]
    fn a_failed_duplex_source_falls_back_to_the_feeders_duplex_switch() {
        let base = "--mode Gray [Gray]\n--resolution 300dpi [300]";
        let probed_switch = Cell::new(false);
        let (_, caps) = SaneScanner::open_with(
            "test",
            "Test scanner",
            || false,
            |args, _| {
                if args.is_empty() {
                    return Ok(format!("--source Flatbed|ADF|ADF Duplex [Flatbed]\n{base}"));
                }
                if args.iter().any(|a| a == "--source=ADF Duplex") {
                    return Err("duplex source unavailable".into());
                }
                probed_switch.set(probed_switch.get() || args.iter().any(|a| a == "--duplex=yes"));
                Ok(format!("--source Flatbed|ADF|ADF Duplex [ADF]\n--duplex[=(yes|no)] [no]\n{base}"))
            },
        )
        .unwrap();
        assert!(probed_switch.get(), "the feeder's duplex switch was never tried");
        assert_eq!(caps.sources(), [Source::Glass, Source::Feeder, Source::Duplex, Source::Auto, Source::AutoDuplex]);
    }

    /// A scanner with a glass and a feeder whose listing carries `extra`, such as a deskew option.
    fn desk_with(extra: &'static str) -> SaneScanner {
        let (scanner, _) = SaneScanner::open_with(
            "test",
            "Test scanner",
            || false,
            |args, _| {
                let source = if args.iter().any(|a| a == "--source=ADF") { "ADF" } else { "Flatbed" };
                Ok(format!("--source Flatbed|ADF [{source}]\n--mode Gray [Gray]\n--resolution 300dpi [300]\n{extra}"))
            },
        )
        .expect("a glass and a feeder");
        scanner
    }

    fn prepared(scanner: &SaneScanner, source: Source, refuse: &str) -> SaneJob {
        prepared_with(scanner, Settings::new(source, 300, Colour::Gray, crate::Paper::Full), refuse)
    }

    fn prepared_with(scanner: &SaneScanner, settings: Settings, refuse: &str) -> SaneJob {
        // The readback lists the resolution the driver was opened with, as a real one does.
        let validate = |args: &[String], _: &dyn Fn() -> bool| match args.iter().any(|a| !refuse.is_empty() && a.starts_with(refuse)) {
            true => Err(ScanError::new(ErrorKind::Unsupported, "Invalid argument")),
            false => Ok(if args.iter().any(|a| a == "--all-options") { "--resolution 300dpi [300]\n".to_owned() } else { String::new() }),
        };
        scanner.prepare_with(settings, || false, Instant::now, validate).expect("a job")
    }

    #[test]
    fn a_width_the_driver_rounds_down_moves_up_a_step_or_is_refused() {
        // The fake driver accepts any width but keeps whole 20 mm steps, rounding down, and lists what it kept.
        let prepare = |scanner: &SaneScanner, most: u32| {
            let validate = |args: &[String], _: &dyn Fn() -> bool| {
                let operand = |flag: &str| args.iter().position(|a| a == flag).and_then(|i| args.get(i + 1)?.parse::<f64>().ok());
                Ok(match args.iter().any(|a| a == "--all-options") {
                    true => format!(
                        "--resolution 300dpi [300]\n-x 0..{most}mm (in steps of 20) [{}]\n-y 0..400mm [{}]\n",
                        operand("-x").map_or(0.0, |x| (x / 20.0).floor() * 20.0),
                        operand("-y").unwrap_or(0.0)
                    ),
                    false => String::new(),
                })
            };
            scanner.prepare_with(Settings::new(Source::Glass, 300, Colour::Gray, crate::Paper::A4), || false, Instant::now, validate)
        };
        let wide = desk_with("-x 0..320mm (in steps of 20) [320]\n-y 0..400mm [400]");
        let job = prepare(&wide, 320).expect("a job");
        let width = job.args.iter().position(|a| a == "-x").map(|i| job.args[i + 1].parse::<f64>().unwrap()).unwrap();
        let kept = (width / 20.0).floor() * 20.0;
        assert!(kept >= 209.9, "A4 is 210 mm wide; the driver keeps {kept} mm of the {width} mm asked: {:?}", job.args);
        // A driver whose next step is beyond its widest scan cannot cover the page.
        let narrow = desk_with("-x 0..215mm (in steps of 20) [215]\n-y 0..400mm [400]");
        let refused = prepare(&narrow, 215).err().expect("a page the driver would cut is refused");
        assert_eq!(refused.kind(), ErrorKind::Unsupported, "{refused}");
    }

    #[test]
    fn a_size_the_device_sets_itself_is_never_set_but_must_still_cover_the_paper() {
        let scanner = desk_with("-x 215.9mm [215.9] [hardware]\n-y 0..355.6mm [355.6]");
        // By the time the job is prepared, the device's own width reads `now`.
        let prepare = |now: &'static str| {
            let validate = move |args: &[String], _: &dyn Fn() -> bool| {
                assert!(!args.iter().any(|a| a == "-x"), "a hardware width was set: {args:?}");
                let height = args.iter().position(|a| a == "-y").map_or("0", |i| args[i + 1].as_str());
                Ok(match args.iter().any(|a| a == "--all-options") {
                    true => format!("--resolution 300dpi [300]\n-x {now}mm [{now}] [hardware]\n-y 0..355.6mm [{height}]\n"),
                    false => String::new(),
                })
            };
            scanner.prepare_with(Settings::new(Source::Glass, 300, Colour::Gray, crate::Paper::Letter), || false, Instant::now, validate)
        };
        assert!(prepare("215.9").is_ok(), "the width the device kept covers Letter");
        let refused = prepare("100").err().expect("a width the device narrowed would crop the paper");
        assert_eq!(refused.kind(), ErrorKind::Unsupported, "{refused}");
    }

    #[test]
    fn a_source_or_colour_the_device_sets_itself_is_never_set_but_a_change_since_listing_is_refused() {
        let (scanner, _) = SaneScanner::open_with(
            "test",
            "Test scanner",
            || false,
            |_, _| Ok("--source Flatbed|ADF [Flatbed] [hardware]\n--mode Gray|Color [Gray] [hardware]\n--resolution 300dpi [300]\n".into()),
        )
        .expect("a glass");
        // By the time the job is prepared, the device reads `source` and `mode`.
        let prepare = |source: &'static str, mode: &'static str| {
            let validate = move |args: &[String], _: &dyn Fn() -> bool| {
                assert!(!args.iter().any(|a| a.starts_with("--source") || a.starts_with("--mode")), "a hardware setting was set: {args:?}");
                Ok(if args.iter().any(|a| a == "--all-options") {
                    format!("--source Flatbed|ADF [{source}] [hardware]\n--mode Gray|Color [{mode}] [hardware]\n--resolution 300dpi [300]\n")
                } else {
                    String::new()
                })
            };
            scanner.prepare_with(Settings::new(Source::Glass, 300, Colour::Gray, crate::Paper::Full), || false, Instant::now, validate)
        };
        assert!(prepare("Flatbed", "Gray").is_ok(), "the device still reads as listed");
        for (source, mode) in [("ADF", "Gray"), ("Flatbed", "Color")] {
            let refused = prepare(source, mode).err().expect("a setting the device changed was taken as listed");
            assert_eq!(refused.kind(), ErrorKind::Unsupported, "{source} {mode}: {refused}");
        }
    }

    #[test]
    fn a_feeders_own_duplex_switch_is_checked_when_the_job_is_prepared_and_leaves_the_source_unconfirmed() {
        for (switch, both, one) in [("--duplex[=(yes|no)]", "yes", "no"), ("--adf-mode Simplex|Duplex", "Duplex", "Simplex")] {
            let listing =
                move |now: &str| format!("--source ADF [ADF]\n{switch} [{now}] [hardware]\n--mode Gray [Gray]\n--resolution 300dpi [300]\n");
            let (scanner, caps) = SaneScanner::open_with("test", "Test scanner", || false, |_, _| Ok(listing(both))).expect("a feeder");
            assert!(caps.sources().contains(&Source::Duplex), "{switch}: {:?}", caps.sources());
            // By the time the job is prepared, the device's switch reads `now`.
            let prepare = |now: &'static str| {
                let validate = move |args: &[String], _: &dyn Fn() -> bool| {
                    assert!(!args.iter().any(|a| a.starts_with("--duplex") || a.starts_with("--adf-mode")), "a hardware setting was set: {args:?}");
                    Ok(if args.iter().any(|a| a == "--all-options") { listing(now) } else { String::new() })
                };
                scanner.prepare_with(Settings::new(Source::Duplex, 300, Colour::Gray, crate::Paper::Full), || false, Instant::now, validate)
            };
            let job = prepare(both).expect("the switch still reads two-sided");
            assert!(job.hardware.source, "{switch}: a switch that can change before the scan left the source confirmed");
            let refused = prepare(one).err().expect("a feeder switched to one side was prepared as two-sided");
            assert_eq!(refused.kind(), ErrorKind::Unsupported, "{switch}: {refused}");
        }
    }

    #[test]
    fn a_resolution_the_driver_does_not_keep_is_refused() {
        // The fake driver reads 300 dpi back as `kept`.
        let prepare = |kept: &'static str| {
            let scanner = desk_with("");
            let validate = move |args: &[String], _: &dyn Fn() -> bool| {
                Ok(if args.iter().any(|a| a == "--all-options") {
                    format!("--resolution 299.9..600dpi (in steps of 0.0999908) [{kept}]\n")
                } else {
                    String::new()
                })
            };
            scanner.prepare_with(Settings::new(Source::Glass, 300, Colour::Gray, crate::Paper::Full), || false, Instant::now, validate)
        };
        assert!(prepare("300").is_ok());
        let refused = prepare("299.9").err().expect("a resolution the driver changed is refused");
        assert_eq!(refused.kind(), ErrorKind::Unsupported, "{refused}");
    }

    #[test]
    fn a_source_the_driver_does_not_keep_is_refused() {
        // The fake driver reads the feeder the job sets back as `kept`, as one whose later option moved it would.
        let prepare = |kept: &'static str| {
            let scanner = desk_with("");
            let validate = move |args: &[String], _: &dyn Fn() -> bool| {
                Ok(if args.iter().any(|a| a == "--all-options") {
                    format!("--source Flatbed|ADF [{kept}]\n--resolution 300dpi [300]\n")
                } else {
                    String::new()
                })
            };
            scanner.prepare_with(Settings::new(Source::Feeder, 300, Colour::Gray, crate::Paper::Full), || false, Instant::now, validate)
        };
        assert!(!prepare("ADF").expect("a source the driver keeps").hardware.source, "a source read back as sent was left unconfirmed");
        let refused = prepare("Flatbed").err().expect("a source the driver changed is refused");
        assert_eq!(refused.kind(), ErrorKind::Unsupported, "{refused}");
        // Read back as inactive, the source is neither refused nor confirmed.
        let unread = prepare("inactive").expect("a source the driver lists as inactive is still scanned");
        assert!(unread.hardware.source, "a source the driver did not read back was taken as confirmed");
    }

    #[test]
    fn a_resolution_option_for_one_axis_leaves_the_pages_to_show_the_resolution() {
        let (scanner, _) = SaneScanner::open_with(
            "test",
            "Test scanner",
            || false,
            |_, _| Ok("--source Flatbed [Flatbed]\n--mode Gray [Gray]\n--x-resolution 100|300|600dpi [300]\n".into()),
        )
        .expect("a glass");
        let validate = |args: &[String], _: &dyn Fn() -> bool| {
            Ok(if args.iter().any(|a| a == "--all-options") { "--x-resolution 100|300|600dpi [300]\n".to_owned() } else { String::new() })
        };
        let job = scanner.prepare_with(Settings::new(Source::Glass, 300, Colour::Gray, crate::Paper::Full), || false, Instant::now, validate);
        let job = job.expect("a driver with one resolution option scans");
        assert!(!job.hardware.dpi.is_empty(), "the axis the driver has no option for was taken as scanned at the chosen resolution");
    }

    #[test]
    fn a_resolution_the_device_sets_itself_is_never_set_but_a_change_since_listing_is_refused() {
        let (scanner, _) = SaneScanner::open_with(
            "test",
            "Test scanner",
            || false,
            |_, _| Ok("--source Flatbed [Flatbed]\n--mode Gray [Gray]\n--resolution 100|300|600dpi [300] [hardware]\n".into()),
        )
        .expect("a glass");
        // By the time the job is prepared, the device reads `now`.
        let prepare = |now: &'static str| {
            let validate = move |args: &[String], _: &dyn Fn() -> bool| {
                assert!(!args.iter().any(|a| a.starts_with("--resolution")), "a hardware resolution was set: {args:?}");
                Ok(if args.iter().any(|a| a == "--all-options") {
                    format!("--resolution 100|300|600dpi [{now}] [hardware]\n")
                } else {
                    String::new()
                })
            };
            scanner.prepare_with(Settings::new(Source::Glass, 300, Colour::Gray, crate::Paper::Full), || false, Instant::now, validate)
        };
        let job = prepare("300").expect("the device keeps 300 dpi");
        assert_eq!(job.hardware.dpi, ["--resolution"], "the scan would not read the device's own resolution again");
        let refused = prepare("600").err().expect("a resolution the device changed was kept as 300 dpi");
        assert_eq!(refused.kind(), ErrorKind::Unsupported, "{refused}");
        // Listed without a value (inactive), it is not confirmed either.
        let validate = |args: &[String], _: &dyn Fn() -> bool| {
            Ok(if args.iter().any(|a| a == "--all-options") { "--resolution 100|300|600dpi [inactive]\n".to_owned() } else { String::new() })
        };
        let unread = scanner.prepare_with(Settings::new(Source::Glass, 300, Colour::Gray, crate::Paper::Full), || false, Instant::now, validate);
        assert!(unread.is_err_and(|e| e.kind() == ErrorKind::Unsupported), "a resolution the driver did not read back was taken as confirmed");
    }

    #[test]
    fn a_job_whose_settings_cannot_be_read_back_is_not_prepared() {
        // The driver takes the settings in the check run, but cannot be opened again to read them back.
        let scanner = desk_with("");
        let validate = |args: &[String], _: &dyn Fn() -> bool| match args.iter().any(|a| a == "--all-options") {
            true => Err(ScanError::new(ErrorKind::Offline, "scanimage: open of device failed")),
            false => Ok(String::new()),
        };
        let prepared = scanner.prepare_with(Settings::new(Source::Glass, 300, Colour::Gray, crate::Paper::Full), || false, Instant::now, validate);
        let error = prepared.err().expect("a job whose resolution the driver never confirmed was prepared");
        assert_eq!(error.kind(), ErrorKind::Offline, "{error}");
    }

    #[test]
    fn a_feeder_job_turns_on_the_drivers_own_deskew_option_and_a_glass_job_turns_it_off() {
        let scanner = desk_with("--auto-deskew[=(yes|no)] [no]");
        let feeder = prepared(&scanner, Source::Feeder, "");
        assert!(feeder.args.iter().any(|a| a == "--auto-deskew=yes"), "{:?}", feeder.args);
        assert_eq!(feeder.deskew, Deskew::Accepted);
        let glass = prepared(&scanner, Source::Glass, "");
        assert!(glass.args.iter().any(|a| a == "--auto-deskew=no"), "{:?}", glass.args);
        assert_eq!(glass.deskew, Deskew::NotAsked);
        // Asked not to straighten, a feeder job turns the option off too, and its pages arrive as fed.
        let as_fed = prepared_with(&scanner, Settings::new(Source::Feeder, 300, Colour::Gray, crate::Paper::Full).with_straightening(false), "");
        assert!(as_fed.args.iter().any(|a| a == "--auto-deskew=no"), "{:?}", as_fed.args);
        assert_eq!(as_fed.deskew, Deskew::NotAsked);
    }

    #[test]
    fn a_driver_that_will_not_turn_its_straightening_off_says_so() {
        // The driver remembers straightening on and refuses `--auto-deskew=no`; its read-back says `kept`.
        let prepare = |kept: &'static str, settings: Settings| {
            let scanner = desk_with("--auto-deskew[=(yes|no)] [yes]");
            let validate = move |args: &[String], _: &dyn Fn() -> bool| {
                if args.iter().any(|a| a == "--auto-deskew=no") {
                    return Err(ScanError::new(ErrorKind::Unsupported, "Invalid argument"));
                }
                Ok(if args.iter().any(|a| a == "--all-options") {
                    format!("--resolution 300dpi [300]\n--auto-deskew[=(yes|no)] [{kept}]\n")
                } else {
                    String::new()
                })
            };
            scanner.prepare_with(settings, || false, Instant::now, validate).expect("a job")
        };
        let glass = Settings::new(Source::Glass, 300, Colour::Gray, crate::Paper::Full);
        let as_fed = Settings::new(Source::Feeder, 300, Colour::Gray, crate::Paper::Full).with_straightening(false);
        for settings in [glass, as_fed] {
            assert_eq!(prepare("yes", settings).deskew, Deskew::StillOn, "{:?}", settings.source);
            assert_eq!(prepare("no", settings).hardware.deskew.as_deref(), Some("--auto-deskew"));
            assert_eq!(prepare("no", settings).deskew, Deskew::NotAsked, "{:?}", settings.source);
            // A flag printed after the value, as for an advanced option, does not hide it.
            assert_eq!(prepare("yes] [advanced", settings).deskew, Deskew::StillOn, "{:?}", settings.source);
        }
    }

    #[test]
    fn a_read_only_deskew_option_is_never_sent_but_its_straightening_is_still_read_back() {
        let prepare = |kept: &'static str, settings: Settings| {
            let scanner = desk_with("--swdeskew[=(yes|no)] [yes] [read-only]");
            let validate = move |args: &[String], _: &dyn Fn() -> bool| {
                Ok(if args.iter().any(|a| a == "--all-options") {
                    format!("--resolution 300dpi [300]\n--swdeskew[=(yes|no)] [{kept}] [read-only]\n")
                } else {
                    String::new()
                })
            };
            scanner.prepare_with(settings, || false, Instant::now, validate).expect("a job")
        };
        let as_fed = Settings::new(Source::Feeder, 300, Colour::Gray, crate::Paper::Full).with_straightening(false);
        let job = prepare("yes", as_fed);
        assert!(!job.args.iter().any(|a| a.contains("deskew")), "a read-only option was sent: {:?}", job.args);
        assert_eq!(job.deskew, Deskew::StillOn, "the driver keeps straightening on and the caller is not told");
        assert_eq!(prepare("no", as_fed).deskew, Deskew::NotAsked);
        // Straightening asked: a read-only option that reads on straightens the pages; one that reads off does not.
        let straightened = Settings::new(Source::Feeder, 300, Colour::Gray, crate::Paper::Full).with_straightening(true);
        assert_eq!(prepare("yes", straightened).deskew, Deskew::Accepted, "pages the driver straightens were said to arrive as fed");
        assert_eq!(prepare("no", straightened).deskew, Deskew::Unavailable);
    }

    #[test]
    fn a_driver_that_takes_the_deskew_flag_but_reads_it_back_off_is_not_straightening() {
        // The driver accepts `--auto-deskew=yes`, and its read-back then says `kept`.
        let prepare = |kept: &'static str| {
            let scanner = desk_with("--auto-deskew[=(yes|no)] [no]");
            let validate = move |args: &[String], _: &dyn Fn() -> bool| {
                Ok(if args.iter().any(|a| a == "--all-options") {
                    format!("--resolution 300dpi [300]\n--auto-deskew[=(yes|no)] [{kept}]\n")
                } else {
                    String::new()
                })
            };
            let feeder = Settings::new(Source::Feeder, 300, Colour::Gray, crate::Paper::Full);
            scanner.prepare_with(feeder, || false, Instant::now, validate).expect("a job")
        };
        assert_eq!(prepare("no").deskew, Deskew::Unavailable, "the pages would be reported as straightened");
        assert_eq!(prepare("yes").deskew, Deskew::Accepted);
    }

    #[test]
    fn a_feeder_job_without_a_usable_deskew_option_still_scans_and_says_so() {
        for (listing, refuse) in [
            ("--auto-deskew[=(yes|no)] [inactive]", ""),
            ("", ""),
            ("--auto-deskew 0..5 [0]", ""),
            ("--auto-deskew[=(yes|no)] [no]", "--auto-deskew"),
        ] {
            let job = prepared(&desk_with(listing), Source::Feeder, refuse);
            assert!(!job.args.iter().any(|a| a.contains("deskew")), "{listing:?}: {:?}", job.args);
            assert_eq!(job.deskew, Deskew::Unavailable, "{listing:?}, refused: {refuse:?}");
        }
    }

    #[test]
    fn cancellation_after_a_usable_profile_discards_incomplete_capabilities() {
        for interrupt in [false, true] {
            let cancel = Cell::new(false);
            let result = SaneScanner::open_with(
                "test",
                "Test scanner",
                || cancel.get(),
                |args, stopped| {
                    if args.is_empty() {
                        return Ok("--source FB|ADF [FB]".into());
                    }
                    if interrupt {
                        cancel.set(true);
                        assert!(stopped());
                        cancel.set(false);
                    }
                    Err("unsupported feeder".into())
                },
            );
            if interrupt {
                assert_eq!(result.err().map(|e| e.kind()), Some(ErrorKind::Cancelled));
            } else {
                assert_eq!(result.unwrap().1.sources(), [Source::Glass]);
            }
        }
    }
}
