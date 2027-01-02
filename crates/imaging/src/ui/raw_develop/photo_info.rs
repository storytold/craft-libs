//! The photo info under the histogram: the shown photo's camera, ISO speed, lens, aperture and shutter speed, as a row
//! of captions and as the `photoInfo` automation field.

use craft_theme::TypeRole;
use craft_ui::contract::{Gap, Show as _, ShowContainer as _};
use craft_ui::display::Text;
use craft_ui::layout_components::Row;
use craft_ui::runtime::env::Env;
use egui::Ui;

use super::RawTarget;
use super::filmstrip::RawFilmItem;
use super::grid::RawFilmMeta;
use super::words::RawDevelopWords;

/// How far an exposure time may be from one second over a whole number, relative to it, and still read as that
/// fraction. It is the tolerance of craft-metadata's shutter speed text (which this crate does not depend on), so a
/// photo reads the same here and in an app's metadata: `3333/10000` is 1/3 s, and 0.3 s stays 0.3 s.
const FRACTION_TOLERANCE: f64 = 1e-3;

/// The digits a shutter speed in seconds is rounded to, as craft-metadata writes one.
const SECONDS_DIGITS: i32 = 4;

/// What the row and the automation field show of a photo. Both read it, so they leave out the same values. The field
/// names are the automation field's keys.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct PhotoInfo<'a> {
    /// The camera's name.
    #[serde(skip_serializing_if = "Option::is_none")]
    camera: Option<&'a str>,
    /// The ISO speed.
    #[serde(skip_serializing_if = "Option::is_none")]
    iso: Option<f64>,
    /// The focal length used, in millimetres.
    #[serde(skip_serializing_if = "Option::is_none")]
    focal_length: Option<f64>,
    /// The ends of the lens's focal range in millimetres. Only a zoom has one, and only beside the focal length used:
    /// the issue measured no range without it, so such a range is not shown.
    #[serde(skip_serializing_if = "Option::is_none")]
    focal_range: Option<[f64; 2]>,
    /// The f-number.
    #[serde(skip_serializing_if = "Option::is_none")]
    aperture: Option<f64>,
    /// The exposure time in seconds.
    #[serde(skip_serializing_if = "Option::is_none")]
    shutter_speed: Option<f64>,
}

impl<'a> PhotoInfo<'a> {
    /// The values of `meta` that show: a number above zero, a name that is not blank.
    fn of(meta: &'a RawFilmMeta) -> Self {
        let real = |value: Option<f64>| value.filter(|value| value.is_finite() && *value > 0.0);
        let focal_length = real(meta.focal_length);
        let zoom = |[short, long]: &[f64; 2]| short.is_finite() && long.is_finite() && *short > 0.0 && short < long;
        PhotoInfo {
            camera: meta.camera.as_deref().map(str::trim).filter(|name| !name.is_empty()),
            iso: real(meta.iso),
            focal_length,
            focal_range: meta.focal_range.filter(zoom).filter(|_| focal_length.is_some()),
            aperture: real(meta.aperture),
            shutter_speed: real(meta.shutter),
        }
    }

    /// The row's texts from the start edge: the camera, then the values in the order the issue measured them, with the
    /// numbers in the user's digits and decimal mark.
    fn texts(&self, env: &Env, words: &RawDevelopWords) -> Vec<String> {
        let units = env.units();
        // Numbers read left to right in every language.
        let number = |value: f64, decimals: usize| craft_i18n::ltr(&units.number_ungrouped(value, 0..=decimals));
        let lens = self.focal_length.map(|focal| match self.focal_range {
            Some([short, long]) => words.photo_lens.fill(&[("short", &number(short, 1)), ("long", &number(long, 1)), ("focal", &number(focal, 1))]),
            None => words.photo_focal_length.fill(&[("focal", &number(focal, 1))]),
        });
        let shutter = self.shutter_speed.map(|seconds| match fraction_of(seconds) {
            Some(n) => words.photo_shutter.fill(&[("n", &number(n, 0))]),
            None => words.photo_shutter_seconds.fill(&[("n", &number(seconds, seconds_decimals(seconds)))]),
        });
        [
            self.camera.map(str::to_owned),
            self.iso.map(|iso| words.photo_iso.fill(&[("n", &number(iso, 0))])),
            lens,
            self.aperture.map(|aperture| words.photo_aperture.fill(&[("n", &number(aperture, 2))])),
            shutter,
        ]
        .into_iter()
        .flatten()
        .collect()
    }
}

/// The whole number `n` when `seconds` is 1/`n` second within [`FRACTION_TOLERANCE`], as a camera gives its speeds;
/// `None` for a second or more and for a time between two such fractions (0.3 s, 0.4 s).
fn fraction_of(seconds: f64) -> Option<f64> {
    let n = (1.0 / seconds).round();
    (n >= 2.0 && n.is_finite() && (1.0 / (n * seconds) - 1.0).abs() <= FRACTION_TOLERANCE).then_some(n)
}

/// The most digits after the decimal mark that `seconds` shows with [`SECONDS_DIGITS`] digits in all: whole seconds
/// keep every digit.
fn seconds_decimals(seconds: f64) -> usize {
    let before = seconds.log10().floor() as i32 + 1;
    usize::try_from(SECONDS_DIGITS - before).unwrap_or(0)
}

/// What shows of `shown`, the tile of the raw shown. `None` for a filter, which has no photo, and for a raw that has
/// none of the values or no tile.
fn info_of(target: RawTarget, shown: Option<&RawFilmItem>) -> Option<PhotoInfo<'_>> {
    let info = PhotoInfo::of(&shown.filter(|_| target == RawTarget::OpenRaw)?.meta);
    (info != PhotoInfo::default()).then_some(info)
}

/// The row under the histogram: the camera, ISO speed, lens, aperture and shutter speed of `shown`, the tile of the raw
/// shown, each a caption whose text is its accessible name. A value the photo has none of is left out, and the row
/// with them when it has none. Nothing for a filter.
pub(super) fn row(ui: &mut Ui, target: RawTarget, shown: Option<&RawFilmItem>) {
    let Some(info) = info_of(target, shown) else { return };
    let env = Env::of(ui);
    let texts = info.texts(&env, &env.words::<RawDevelopWords>());
    // The gap between sections keeps the values apart: a camera's name may end in a number. A row longer than the
    // window's paragraph length goes on in a second line, so a long name does not widen the column.
    Row::new().wrap(true).gap(Gap::Section).show(ui, |ui, _| {
        for text in &texts {
            Text::new(text.clone()).role(TypeRole::Caption).show(ui);
        }
    });
}

/// The `photoInfo` automation field of raws being opened: the values the row shows, as numbers (`iso`, `focalLength`
/// and `focalRange` in millimetres, `aperture`, `shutterSpeed` in seconds) beside the `camera` name, a value the photo
/// has none of left out. Where there is no row there is no field: for a filter and for a photo without any value.
pub(super) fn field(target: RawTarget, shown: Option<&RawFilmItem>) -> Option<(String, serde_json::Value)> {
    let info = info_of(target, shown)?;
    Some(("photoInfo".to_owned(), serde_json::to_value(info).unwrap_or(serde_json::Value::Null)))
}
