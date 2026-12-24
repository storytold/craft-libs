// Portions adapted from pdfcer (https://github.com/KenM76/pdfcer).
// Copyright (c) 2026 Ken Mantle (KenM76). MIT License; the permission notice is in LICENSE-MIT.
//! The printer's resolution and the resolution a job is drawn at.
//!
//! [`printer_resolution`](crate::resolution::printer_resolution) reads what the queue's driver
//! says it prints at; [`job_resolution`](crate::resolution::job_resolution) takes the finer axis
//! down to the coarser one and caps it, so an app can show a preview, or draw a raster, no finer
//! than the paper gets. Both are claims of the driver, not measurements of the
//! printer's dot size.

/// A printer's resolution in dots per inch across (`x`) and down (`y`) the paper.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DeviceResolution {
    x: u32,
    y: u32,
}

impl DeviceResolution {
    /// `x` × `y` dots per inch; `None` when either is zero.
    pub fn new(x: u32, y: u32) -> Option<Self> {
        (x > 0 && y > 0).then_some(DeviceResolution { x, y })
    }

    /// Dots per inch across the paper.
    pub fn x(self) -> u32 {
        self.x
    }

    /// Dots per inch down the paper.
    pub fn y(self) -> u32 {
        self.y
    }
}

/// The resolution a job is drawn at, and whether a cap lowered it below the printer's.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct JobResolution {
    /// Dots per inch the job is drawn at.
    pub dpi: u32,
    /// The printer's own, before the cap: the coarser of its two axes.
    pub device_dpi: u32,
}

impl JobResolution {
    /// Whether the cap lowered the resolution below the printer's.
    pub fn capped(self) -> bool {
        self.dpi < self.device_dpi
    }
}

/// The resolution to draw a job at on `device`: its coarser axis, so a 600 × 300 dpi printer is
/// not drawn for at 600 across, and at most `cap` dots per inch (a cap of 0 counts as 1).
pub fn job_resolution(device: DeviceResolution, cap: u32) -> JobResolution {
    let device_dpi = device.x.min(device.y);
    JobResolution { dpi: device_dpi.min(cap.max(1)), device_dpi }
}

/// How much finer a detail must be than what is shown to be worth drawing.
const WORTH_IT: f32 = 1.15;

/// Detail scales step this many times per doubling, so a small zoom does not ask for a new drawing.
const STEPS_PER_OCTAVE: f32 = 4.0;

/// The pixels per point to draw a preview's detail at, or `None` when the picture shown already
/// does: the finer the screen shows the paper (`screen`, pixels per point) the finer the detail,
/// rounded up to a step so a small zoom reuses it, and never finer than the print (`print`). It is
/// `None` unless it is clearly finer than the picture already shown (`shown`).
pub fn detail_scale(screen: f32, shown: f32, print: f32) -> Option<f32> {
    if !(screen.is_finite() && screen > 0.0 && shown > 0.0 && print.is_finite() && print > 0.0) {
        return None;
    }
    let need = screen.min(print);
    let stepped = ((need.log2() * STEPS_PER_OCTAVE).ceil() / STEPS_PER_OCTAVE).exp2().min(print);
    (need > shown * WORTH_IT).then_some(stepped)
}

/// The resolution the queue `printer`'s driver prints at by default: on Windows the user's
/// default PrintTicket's page resolution, on CUPS the default of the driver's resolution option.
/// `None` when the driver names none, no queue has that name, or on other platforms.
///
/// It opens the queue's driver, which can wait on a network printer: call it off the UI thread.
pub fn printer_resolution(printer: &str) -> Option<DeviceResolution> {
    #[cfg(windows)]
    {
        crate::windows::resolution_named(printer)
    }
    #[cfg(all(unix, not(target_arch = "wasm32")))]
    {
        cups_resolution(&crate::printer_options(printer))
    }
    #[cfg(not(any(windows, all(unix, not(target_arch = "wasm32")))))]
    {
        let _ = printer;
        None
    }
}

/// The default of the CUPS driver's resolution option (PPD `Resolution`, or IPP Everywhere's
/// `printer-resolution`), when it reads as a resolution.
#[cfg(any(test, all(unix, not(target_arch = "wasm32"))))]
pub(crate) fn cups_resolution(options: &[crate::PrinterOption]) -> Option<DeviceResolution> {
    options
        .iter()
        .filter(|option| matches!(option.key.as_str(), "Resolution" | "printer-resolution"))
        .find_map(|option| parse_cups_resolution(&option.default))
}

/// A CUPS resolution choice: `600dpi`, `1200x600dpi`, `600x600` or `236dpcm`.
#[cfg(any(test, all(unix, not(target_arch = "wasm32"))))]
fn parse_cups_resolution(choice: &str) -> Option<DeviceResolution> {
    let choice = choice.trim().to_ascii_lowercase();
    let (numbers, per_cm) = match choice.strip_suffix("dpcm") {
        Some(numbers) => (numbers, true),
        None => (choice.strip_suffix("dpi").unwrap_or(&choice), false),
    };
    let (x, y) = numbers.split_once('x').unwrap_or((numbers, numbers));
    let dpi = |text: &str| -> Option<u32> {
        let n = text.trim().parse::<u32>().ok()?;
        // 2.54 cm to the inch, rounded to the nearest dot.
        if per_cm { u32::try_from((u64::from(n) * 254 + 50) / 100).ok() } else { Some(n) }
    };
    DeviceResolution::new(dpi(x)?, dpi(y)?)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    fn option(key: &str, default: &str) -> crate::PrinterOption {
        crate::PrinterOption { key: key.into(), label: key.into(), group: String::new(), choices: Vec::new(), default: default.into() }
    }

    #[craft_ui::testing::trial]
    fn the_job_follows_the_coarser_axis_and_the_cap() {
        let plotter = DeviceResolution::new(600, 300).expect("both axes are positive");
        let job = job_resolution(plotter, 1200);
        assert!(job.dpi <= plotter.x().min(plotter.y()), "the finer axis is not drawn for: {job:?}");
        assert!(!job.capped(), "a cap above the printer leaves it alone");
        let capped = job_resolution(DeviceResolution::new(1200, 1200).expect("positive"), 300);
        assert!(capped.capped() && capped.dpi < capped.device_dpi, "a lower cap binds and says so: {capped:?}");
        assert!(job_resolution(plotter, 0).dpi > 0, "a zero cap still draws");
        assert_eq!(DeviceResolution::new(0, 600), None, "a zero axis is no resolution");
    }

    #[craft_ui::testing::trial]
    fn the_detail_is_finer_than_the_shown_and_no_finer_than_the_print() {
        let print = 600.0 / 72.0;
        let detail = detail_scale(4.0, 1.0, print).expect("a zoomed preview wants detail");
        assert!(detail >= 4.0 && detail <= print, "it covers the screen and stays under the print: {detail}");
        assert_eq!(detail_scale(1.05, 1.0, print), None, "barely finer is not worth drawing");
        assert_eq!(detail_scale(40.0, 1.0, print), Some(print), "a deep zoom stops at the print");
        assert_eq!(detail_scale(40.0, print, print), None, "a picture already at the print needs none");
        let near = detail_scale(3.0, 1.0, print).expect("detail");
        assert_eq!(detail_scale(3.05, 1.0, print), Some(near), "a small zoom reuses the step");
        assert_eq!(detail_scale(f32::NAN, 1.0, print), None);
    }

    #[craft_ui::testing::trial]
    fn cups_resolution_choices_read_in_each_spelling() {
        let read = |key: &str, default: &str| cups_resolution(&[option("InputSlot", "Tray2"), option(key, default)]);
        let square = read("Resolution", "600dpi").expect("a plain dpi choice");
        assert_eq!(square.x(), square.y());
        let wide = read("Resolution", "1200x600dpi").expect("two axes");
        assert!(wide.x() > wide.y(), "the first number is across: {wide:?}");
        assert!(read("printer-resolution", "600x600dpi").is_some(), "IPP Everywhere's option counts too");
        let metric = read("Resolution", "236dpcm").expect("dots per centimetre");
        assert!(metric.x() > 236, "dots per centimetre become more dots per inch: {metric:?}");
        assert_eq!(read("Resolution", "Draft"), None, "a named quality is no resolution");
        assert_eq!(read("Resolution", "0dpi"), None);
        assert_eq!(read("OutputMode", "600dpi"), None, "another option is not read");
    }
}
