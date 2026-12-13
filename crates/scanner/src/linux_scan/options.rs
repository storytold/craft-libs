use crate::capabilities::{DpiRange, Profile};
use crate::{Colour, Source};

/// An option's listing without the flags scanimage may print after its current value, as in
/// `--swdeskew[=(yes|no)] [yes] [advanced]`, so the last bracket left is the value.
fn without_flags(mut line: &str) -> &str {
    loop {
        let trimmed = line.trim_end();
        match ["[read-only]", "[advanced]", "[hardware]", "[inactive]"].iter().find_map(|flag| trimmed.strip_suffix(flag)) {
            Some(rest) => line = rest,
            None => return trimmed,
        }
    }
}

/// The active options that scanimage prints for a particular source and colour mode.
pub(super) struct Options<'a>(pub &'a str);

impl<'a> Options<'a> {
    pub fn value(&self, key: &str) -> Option<&'a str> {
        self.0.lines().find_map(|line| {
            let rest = line.trim_start().strip_prefix(key)?;
            if rest.ends_with("[inactive]") || !(rest.starts_with(' ') || rest.starts_with("[=")) {
                return None;
            }
            Some(rest.trim())
        })
    }

    pub fn choices(&self, key: &str) -> Vec<&'a str> {
        let Some(line) = self.value(key) else { return Vec::new() };
        if line.contains("[read-only]") {
            return self.current(key).into_iter().collect();
        }
        let choices = line.split(" [").next().unwrap_or(line).trim();
        choices.split('|').map(str::trim).filter(|s| !s.is_empty() && !s.starts_with('[')).collect()
    }

    pub fn current(&self, key: &str) -> Option<&'a str> {
        without_flags(self.value(key)?).rsplit_once(" [")?.1.strip_suffix(']')
    }

    pub fn writable(&self, key: &str) -> bool {
        self.value(key).is_some_and(|line| !line.contains("[read-only]"))
    }

    /// The driver's own on/off option for straightening pages: the first active, writable `yes|no` option whose
    /// name says deskew. Its name is the device's, read here at run time.
    pub fn deskew(&self) -> Option<&'a str> {
        self.0
            .lines()
            .filter_map(|line| line.trim_start().split([' ', '[']).next())
            .filter(|key| key.starts_with("--") && key.to_ascii_lowercase().contains("deskew"))
            .find(|key| self.writable(key) && self.value(key).is_some_and(|line| line.starts_with("[=(yes|no)]")))
    }

    /// The resolutions to offer, the full range they sample when the driver's range is too long to offer whole (so
    /// a value between the samples is still accepted), and the writable options that set the resolution. An
    /// explicit list of values has no range.
    pub fn resolutions(&self) -> (Vec<u32>, Option<DpiRange>, Vec<&'static str>) {
        // Some drivers bind `--resolution` to the X axis and keep an independent `--y-resolution`: set both,
        // so the scan is square at the chosen value instead of keeping the driver's Y default.
        let keys: &[&'static str] = match (self.value("--resolution").is_some(), self.value("--y-resolution").is_some()) {
            (true, true) => &["--resolution", "--y-resolution"],
            (true, false) => &["--resolution"],
            (false, _) => &["--x-resolution", "--y-resolution"],
        };
        let mut domain = Dpi::Range { first: 1, last: i32::MAX as i128, step: 1 };
        let mut flags = Vec::new();
        let mut preferred = COMMON_DPI.to_vec();
        if keys.iter().all(|key| self.value(key).is_none()) {
            return (vec![0], None, flags);
        }
        for &key in keys {
            let Some(line) = self.value(key) else {
                return (Vec::new(), None, Vec::new());
            };
            let current = self.current(key).unwrap_or("").trim_end_matches("dpi");
            if let Ok(v) = current.parse() {
                preferred.push(v);
            }
            let value = if self.writable(key) {
                flags.push(key);
                line
            } else {
                current
            };
            let Some(next) = Dpi::parse(value).and_then(|axis| domain.intersect(axis)) else {
                return (Vec::new(), None, Vec::new());
            };
            domain = next;
        }
        let range = match domain {
            Dpi::Range { first, last, step } if Dpi::long(first, last, step) => u32::try_from(first)
                .ok()
                .zip(u32::try_from(last).ok())
                .zip(u64::try_from(step).ok())
                .and_then(|((first, last), step)| DpiRange::new(first, last, step)),
            _ => None,
        };
        (domain.samples(preferred), range, flags)
    }

    pub fn geometry(&self) -> Option<[(f64, f64); 2]> {
        let span = |name| {
            let line = self.value(name)?;
            if !line.contains("mm") {
                return None;
            }
            if !self.writable(name) {
                let v = self.current(name)?.trim_end_matches("mm").parse::<f64>().ok()?;
                return (v.is_finite() && v > 0.0).then_some((v, v));
            }
            let (a, b) = line.trim_start_matches("auto|").split_whitespace().next()?.split_once("..")?;
            let low = a.parse::<f64>().ok()?;
            let high = b.strip_suffix("mm")?.parse::<f64>().ok()?;
            (low.is_finite() && high.is_finite() && low >= 0.0 && high > 0.0 && high >= low).then_some((low, high))
        };
        Some([span("-x")?, span("-y")?])
    }
}

/// The size in millimetres that a listing shows as the current value of `flag` (`-x`, `-y`).
pub(super) fn effective_mm(listing: &str, flag: &str) -> Option<f64> {
    let value = Options(listing).current(flag)?.trim_end_matches("mm").parse::<f64>().ok()?;
    value.is_finite().then_some(value)
}

/// The step a listing gives for `flag`, as in `-x 0..320mm (in steps of 20) [200]`.
pub(super) fn step_mm(listing: &str, flag: &str) -> Option<f64> {
    let (_, rest) = Options(listing).value(flag)?.split_once("(in steps of ")?;
    let step = rest.split(')').next()?.trim().trim_end_matches("mm").parse::<f64>().ok()?;
    (step.is_finite() && step > 0.0).then_some(step)
}

/// The resolution a listing shows as the current value of `flag` (`--resolution`, `--y-resolution`).
pub(super) fn effective_dpi(listing: &str, flag: &str) -> Option<f64> {
    let value = Options(listing).current(flag)?.trim_end_matches("dpi").parse::<f64>().ok()?;
    value.is_finite().then_some(value)
}

/// Half a unit in the sixth significant digit: how far a `%g` conversion can round a value scanimage prints.
fn rounding(value: f64) -> f64 {
    if value == 0.0 { 0.0 } else { 0.5 * 10f64.powi(value.abs().log10().floor() as i32 - 5) }
}

/// One step of SANE's 16.16 fixed-point values.
const FIXED_QUANTUM: f64 = 1.0 / 65536.0;

/// How far a value scanimage printed can be from the driver's own: its rounding plus one fixed-point step.
pub(super) fn printed_error(value: f64) -> f64 {
    rounding(value) + FIXED_QUANTUM
}

/// The resolutions offered from a long range, and the candidates tried on a range printed inexactly.
const COMMON_DPI: [u32; 8] = [75, 100, 150, 200, 300, 400, 600, 1200];

enum Dpi {
    List(Vec<u32>),
    Range { first: i128, last: i128, step: i128 },
}

// Intersect two arithmetic progressions. Extended Euclid gives the inverse
// needed to find the first shared value without enumerating either range.
fn shared_range(a: i128, b: i128, low: i128, high: i128, m: i128, n: i128) -> Option<(i128, i128, i128)> {
    let (mut g, mut rem) = (m, n);
    let (mut inv, mut next) = (1, 0);
    while rem != 0 {
        let q = g / rem;
        (g, rem) = (rem, g % rem);
        (inv, next) = (next, inv - q * next);
    }
    if (b - a) % g != 0 {
        return None;
    }
    let period = m * (n / g);
    let coincident = a + m * (((b - a) / g * inv).rem_euclid(n / g));
    let first = low + (coincident - low).rem_euclid(period);
    (first <= high).then(|| (first, high - (high - first) % period, period))
}

impl Dpi {
    fn parse(line: &str) -> Option<Self> {
        let token = line.trim_start_matches("auto|").split_whitespace().next()?.trim_end_matches("dpi");
        if let Some((low, high)) = token.split_once("..") {
            let step = line.split_once("(in steps of ").and_then(|(_, s)| s.split_once(')')).map(|(s, _)| s.trim().trim_end_matches("dpi"));
            // scanimage prints a fixed-point range rounded to six significant digits, so a stepped range with a
            // fraction may not show the driver's own grid. Whole numbers are exact.
            let whole = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
            if let Some(step) = step
                && !(whole(low) && whole(high) && whole(step))
            {
                return Self::plausible(low, high, step);
            }
            // scanimage prints SANE integer or 16.16 fixed-point values.
            const UNIT: i128 = 65536;
            let fixed = |s: &str| {
                let x = s.parse::<f64>().ok()?;
                (x.is_finite() && (0.0..=f64::from(i32::MAX)).contains(&x)).then(|| (x * UNIT as f64).round() as i128)
            };
            let low = fixed(low)?;
            let high = fixed(high)?;
            let step = match line.split_once("(in steps of ") {
                Some((_, s)) => fixed(s.split_once(')')?.0)?,
                None => 0,
            };
            let (first, last, step) = shared_range(0, low, low.max(UNIT), high, UNIT, step.max(1))?;
            Some(Self::Range { first: first / UNIT, last: last / UNIT, step: step / UNIT })
        } else {
            let mut vals: Vec<_> = token
                .split('|')
                .filter_map(|s| s.trim_end_matches("dpi").parse::<f64>().ok())
                .filter(|v| v.fract() == 0.0 && (1.0..=f64::from(i32::MAX)).contains(v))
                .map(|v| v as u32)
                .collect();
            vals.sort_unstable();
            vals.dedup();
            Some(Self::List(vals))
        }
    }

    /// The common resolutions and whole ends of a stepped range printed inexactly that lie on its printed grid,
    /// within what the printing can have rounded. They are candidates only: a job confirms the resolution the
    /// driver keeps by reading it back.
    fn plausible(low: &str, high: &str, step: &str) -> Option<Self> {
        let [low, high, step] = [low, high, step].map(|s| s.parse::<f64>().ok().filter(|v| v.is_finite() && *v >= 0.0));
        let (low, high, step) = (low?, high?, step.filter(|s| *s > 0.0)?);
        if high < low {
            return None;
        }
        let on_grid = |n: f64| {
            let k = ((n - low) / step).round().max(0.0);
            // The driver's step is an exact fixed-point value; only its printing is rounded, once per step taken.
            let tolerance = printed_error(low) + k * rounding(step);
            n >= low - printed_error(low) && n <= high + printed_error(high) && (n - (low + k * step)).abs() <= tolerance
        };
        let ends = [(low - printed_error(low)).ceil(), (high + printed_error(high)).floor()];
        let mut values: Vec<u32> = COMMON_DPI
            .iter()
            .map(|n| f64::from(*n))
            .chain(ends)
            .filter(|n| (1.0..=f64::from(i32::MAX)).contains(n) && on_grid(*n))
            .map(|n| n as u32)
            .collect();
        if values.is_empty() {
            // No common resolution or end lies on the grid (101.25..119.25 in steps of 1.25 holds 105, 110 and 115):
            // offer the first whole numbers that do, a bounded walk, so the mode is not lost.
            let first = ends[0].max(1.0);
            let last = ends[1].min(first + 65_535.0).min(f64::from(i32::MAX));
            let mut n = first;
            while n <= last && values.len() < 16 {
                if on_grid(n) {
                    values.push(n as u32);
                }
                n += 1.0;
            }
        }
        values.sort_unstable();
        values.dedup();
        Some(Self::List(values))
    }

    fn contains(&self, n: u32) -> bool {
        match self {
            Self::List(list) => list.binary_search(&n).is_ok(),
            Self::Range { first, last, step } => {
                let n = i128::from(n);
                n >= *first && n <= *last && (n - first) % step == 0
            }
        }
    }

    fn intersect(self, other: Self) -> Option<Self> {
        match (self, other) {
            (Self::List(mut list), axis) | (axis, Self::List(mut list)) => {
                list.retain(|n| axis.contains(*n));
                Some(Self::List(list))
            }
            (Self::Range { first: a, last: x, step: m }, Self::Range { first: b, last: y, step: n }) => {
                let (first, last, step) = shared_range(a, b, a.max(b), x.min(y), m, n)?;
                Some(Self::Range { first, last, step })
            }
        }
    }

    /// Whether `first, first + step, …, last` is offered as samples rather than whole.
    fn long(first: i128, last: i128, step: i128) -> bool {
        (last - first) / step > 32
    }

    fn samples(self, mut preferred: Vec<u32>) -> Vec<u32> {
        match self {
            Self::List(values) => values,
            Self::Range { first, last, step } => {
                if !Self::long(first, last, step) {
                    return (0..=(last - first) / step).map(|i| (first + i * step) as u32).collect();
                }
                preferred.extend([first as u32, last as u32]);
                preferred.retain(|n| self.contains(*n));
                preferred.sort_unstable();
                preferred.dedup();
                preferred
            }
        }
    }
}

pub(super) fn source(name: &str) -> Option<Source> {
    let n = name.to_ascii_lowercase();
    if n.contains("duplex") || n.contains("both sides") || n.contains("double-sided") {
        Some(Source::Duplex)
    } else if n.contains("flatbed") || n.contains("platen") || matches!(n.as_str(), "glass" | "fb") {
        Some(Source::Glass)
    } else if (n.contains("feeder") || n.contains("adf")) && !n.contains("back") && !n.contains("rear") {
        Some(Source::Feeder)
    } else {
        None
    }
}

pub(super) fn colour(name: &str) -> Option<Colour> {
    let n = name.to_ascii_lowercase();
    if n.contains("color") || n.contains("colour") || n == "rgb" {
        Some(Colour::Colour)
    } else if n.contains("gray") || n.contains("grey") {
        Some(Colour::Gray)
    } else if n.contains("lineart") || n.contains("line art") || n.contains("black") || n.contains("binary") || n.contains("monochrome") {
        Some(Colour::Mono)
    } else {
        None
    }
}

pub(super) struct Mode {
    pub profile: Profile,
    pub args: Vec<String>,
    pub dpi_flags: Vec<&'static str>,
    pub area: Option<[(f64, f64); 2]>,
    /// The driver's deskew option for these settings, if it has one.
    pub deskew: Option<String>,
}

impl Mode {
    pub fn from_options(source: Source, colour: Colour, args: Vec<String>, opts: &Options<'_>) -> Option<Self> {
        let (resolutions, range, dpi_flags) = opts.resolutions();
        if resolutions.is_empty() {
            return None;
        }
        let area = opts.geometry();
        let units = |mm: f64| (mm * 300.0 / 25.4).round() as u32;
        // A driver without cropping offers Full only. It receives no geometry arguments.
        let (min, max) = area.map_or(((0, 0), (0, 0)), |[w, h]| ((units(w.0), units(h.0)), (units(w.1), units(h.1))));
        Some(Self {
            profile: Profile {
                mode: source,
                min,
                max,
                colours: vec![colour],
                resolutions: resolutions.into(),
                ranges: range.into_iter().collect(),
                escl: None,
            },
            args,
            dpi_flags,
            area,
            deskew: opts.deskew().map(str::to_owned),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Paper, Settings};

    impl Options<'_> {
        /// The offered resolutions and the options that set them.
        fn dpi(&self) -> (Vec<u32>, Vec<&'static str>) {
            let (offered, _, flags) = self.resolutions();
            (offered, flags)
        }
    }

    #[test]
    fn a_range_printed_inexactly_keeps_its_plausible_whole_resolutions() {
        // The driver's fixed-point minimum is just under 299.9 and its step just under 0.1: the first step lands on
        // 300 dpi exactly, but the printed values miss it.
        let printed = Options("--resolution 299.9..600dpi (in steps of 0.0999908) [300]");
        assert_eq!(printed.dpi().0, [300]);
        // Whole numbers are exact, and keep their exact grid.
        assert_eq!(Options("--resolution 75..300dpi (in steps of 75) [75]").dpi().0, [75, 150, 225, 300]);
    }

    #[test]
    fn flags_printed_after_the_current_value_are_not_the_value() {
        let listing = Options("--swdeskew[=(yes|no)] [yes] [advanced]\n--source Flatbed|ADF [ADF]\n--lamp-switch[=(yes|no)] [no] [read-only]");
        assert_eq!(listing.current("--swdeskew"), Some("yes"));
        assert_eq!(listing.deskew(), Some("--swdeskew"), "an advanced option is still a usable one");
        assert_eq!(listing.current("--source"), Some("ADF"));
        assert_eq!(listing.current("--lamp-switch"), Some("no"));
    }

    #[test]
    fn a_fractional_grid_with_no_common_resolution_still_offers_its_whole_values() {
        // Neither a common resolution nor a whole end lies on this grid, but 105, 110 and 115 do.
        assert_eq!(Options("--resolution 101.25..119.25dpi (in steps of 1.25) [105]").dpi().0, [105, 110, 115]);
    }

    #[test]
    fn a_long_driver_range_accepts_values_between_its_offered_samples() {
        let opts = Options("    --mode Gray [Gray]\n    --resolution 100..1200dpi [300]\n    -x 0..215.9mm [210]\n    -y 0..355.6mm [297]");
        let mode = Mode::from_options(Source::Glass, Colour::Gray, vec![], &opts).unwrap();
        let at = |dpi| Settings::new(Source::Glass, dpi, Colour::Gray, Paper::Letter);
        assert!(!opts.dpi().0.contains(&500), "500 dpi is not one of the offered samples");
        assert!(mode.profile.region(at(500)).is_some(), "500 dpi is inside the driver's range");
        assert!(mode.profile.region(at(1201)).is_none() && mode.profile.region(at(99)).is_none());
        // A stepped range keeps its step, and an explicit list stays discrete.
        let stepped =
            Options("    --mode Gray [Gray]\n    --resolution 100..1200dpi (in steps of 10) [300]\n    -x 0..215.9mm [210]\n    -y 0..355.6mm [297]");
        let mode = Mode::from_options(Source::Glass, Colour::Gray, vec![], &stepped).unwrap();
        assert!(mode.profile.region(at(510)).is_some() && mode.profile.region(at(505)).is_none());
        let listed = Options("    --mode Gray [Gray]\n    --resolution 100|200|300|600dpi [300]\n    -x 0..215.9mm [210]\n    -y 0..355.6mm [297]");
        let mode = Mode::from_options(Source::Glass, Colour::Gray, vec![], &listed).unwrap();
        assert!(mode.profile.region(at(400)).is_none());
    }

    #[test]
    fn advertised_settings_exclude_inactive_options_and_unsupported_dpi() {
        assert_eq!(Options("--resolution 75..300dpi (in steps of 75) [75]").dpi().0, [75, 150, 225, 300]);
        let opts = Options(
            "    --source Flatbed|ADF|ADF Duplex [Flatbed]\n    --mode Color|Gray [Color]\n    --resolution 100|200|300|600dpi [300]\n    --duplex[=(yes|no)] [inactive]\n    -x 0..215.9mm [210]\n    -y 0..355.6mm [297]",
        );
        assert_eq!(opts.choices("--source").iter().filter_map(|s| source(s)).collect::<Vec<_>>(), [Source::Glass, Source::Feeder, Source::Duplex]);
        assert!(opts.value("--duplex").is_none());
        let mode = Mode::from_options(Source::Feeder, Colour::Gray, vec![], &opts).unwrap();
        let s = Settings::new(Source::Feeder, 300, Colour::Gray, Paper::Legal);
        assert!(mode.profile.region(s).is_some());
        assert!(mode.profile.region(Settings { dpi: 150, ..s }).is_none());
    }

    #[test]
    fn mixed_axes_and_automatic_options() {
        let opts = Options("--x-resolution 103..503dpi (in steps of 10) [103]\n--y-resolution 104..404dpi (in steps of 3) [104]");
        assert!(opts.dpi().0.contains(&113));
        let opts = Options("--resolution auto|75..600dpi (in steps of 75) [300]\n-x auto|0..216mm [210]\n-y 0..300mm [297]");
        assert!(opts.dpi().0.contains(&450));
        assert_eq!(opts.geometry().unwrap()[0].1, 216.);
        assert_eq!(Options("--resolution 300dpi [300] [read-only]").dpi(), (vec![300], vec![]));
    }

    #[test]
    fn a_separate_y_resolution_is_set_with_the_joint_resolution() {
        let opts = Options("--resolution 100|200|300dpi [300]\n--y-resolution 100|200|300|400dpi [400]");
        assert_eq!(opts.dpi(), (vec![100, 200, 300], vec!["--resolution", "--y-resolution"]));
        let fixed_y = Options("--resolution 100|200|300|400dpi [300]\n--y-resolution 400dpi [400] [read-only]");
        assert_eq!(fixed_y.dpi(), (vec![400], vec!["--resolution"]), "a fixed Y axis allows only its own value");
        assert_eq!(Options("--resolution 100|300dpi [300]\n--y-resolution 300dpi [inactive]").dpi(), (vec![100, 300], vec!["--resolution"]));
    }
    #[test]
    fn fixed_defaults_do_not_invent_paper_sizes_or_resolution_switches() {
        let mode = Mode::from_options(Source::DeviceDefault, Colour::DeviceDefault, vec![], &Options("")).unwrap();
        let s = Settings::new(Source::DeviceDefault, 0, Colour::DeviceDefault, Paper::Full);
        assert!(mode.profile.region(s).is_some());
        assert!(mode.profile.region(Settings { paper: Paper::Letter, ..s }).is_none());
        assert!(mode.dpi_flags.is_empty() && mode.area.is_none());
    }
}
