//! HDR toning settings: the Color Mode Data of 32-bit-per-channel documents.
//!
//! Adobe's specification only documents the Color Mode Data section for
//! indexed and duotone images, but every 32-bit file Photoshop saves carries
//! an `hdrt` record there (the defaults of Image › Mode › 8/16 Bits/Channel ›
//! HDR Toning), and current versions append an `hdra` record. Photoshop 2026
//! refuses to open a 32-bit file whose Color Mode Data is empty or not in this
//! form ("the open options are incorrect", photocraft#291), so writers must emit it.
//!
//! The layout below was established by observing Photoshop-saved files (the
//! PhotoCraft corpus oracles); fields whose meaning is not known are written
//! with the values Photoshop writes for a new document.
//!
//! ## The view settings
//!
//! The last 12 bytes of `hdrt`, directly before `hdra`, say how the document is shown on screen:
//! the method, Exposure and Gamma of its 32-bit view options ([`ViewSettings`]). They were
//! measured in one file (storytold/photocraft#27411), a version 3 `hdrt` followed by a version 6
//! `hdra` of 38 bytes that ends the data:
//!
//! | bytes | meaning |
//! |---|---|
//! | `u32` | method: 1 Exposure and Gamma, 0 Highlight Compression |
//! | `f32` | Exposure |
//! | `f32` | Gamma |
//!
//! [`view_settings`] and [`toning_data_with_view`] find them from the `hdra` record at the end.
//! Their offset differs between files: the 32-bit files of the psd-tools and ag-psd test sets
//! name the preset "Default", which moves them by two bytes, and it is not known how the toning
//! curve grows with its points. A record whose two curve counts are both 2, as in each of those
//! files, must have 22 bytes between the counts and the settings, as the default record has.
//! With other counts nothing between them is checked, so damage there cannot be told from
//! another curve. Data in any other form has no settings to read and is written as the default
//! record: another version of either record, a record cut at its end, and `hdrt` without `hdra`,
//! which 6 of those 18 files have and which was not measured.

use std::ops::Range;

use crate::io::{Reader, WriteExt};

/// Key of the HDR toning record.
pub const TONING_KEY: &[u8; 4] = b"hdrt";
/// Key of the record current Photoshop versions append after the toning record.
pub const EXTRA_KEY: &[u8; 4] = b"hdra";

/// `true` if `data` (a file's Color Mode Data) starts with an HDR toning record.
pub fn is_toning_data(data: &[u8]) -> bool {
    data.starts_with(TONING_KEY)
}

/// The Color Mode Data Photoshop writes for a new 32-bit document: a version 3
/// `hdrt` record (method 2, preset "Linear", an identity toning curve) followed
/// by a version 6 `hdra` record. 110 bytes.
pub fn default_toning_data() -> Vec<u8> {
    let mut out = Vec::with_capacity(110);
    // `hdrt`, version 3.
    out.put(TONING_KEY);
    out.put_u32(3);
    out.put(&0.23f32.to_be_bytes());
    out.put_u32(2); // toning method
    // Preset name: Unicode string (UTF-16 code units including the terminator).
    let name: Vec<u16> = "Linear".encode_utf16().chain(std::iter::once(0)).collect();
    out.put_u32(name.len() as u32);
    for u in name {
        out.put_u16(u);
    }
    // Toning curve: two points, (0, 0) and (255, 255), both corners.
    out.put_u16(2);
    out.put_u16(2);
    for (input, output) in [(0u16, 0u16), (255, 255)] {
        out.put_u16(output);
        out.put_u16(input);
    }
    out.put(&[1, 1]);
    out.put(&[0; 8]);
    out.put(&16.0f32.to_be_bytes());
    // The view settings, as `ViewSettings::default` has them: Exposure and Gamma, 0 and 1.
    out.put_u32(1);
    out.put_u32(0);
    out.put(&1.0f32.to_be_bytes());
    // `hdra`, version 6.
    out.put(EXTRA_KEY);
    out.put_u32(6);
    out.put_u32(0);
    out.put(&20.0f32.to_be_bytes());
    out.put(&30.0f32.to_be_bytes());
    out.put_u32(0);
    out.put_u32(0);
    out.put(&1.0f32.to_be_bytes());
    out.put(&[0; 6]);
    out
}

/// The Color Mode Data a writer should emit for a file of `depth` bits per
/// channel when it has nothing of its own to keep: the default HDR toning
/// records for 32-bit files, nothing otherwise (indexed and duotone data come
/// from the document).
pub fn color_mode_data_for_depth(depth: u16) -> Vec<u8> {
    if depth == 32 { default_toning_data() } else { Vec::new() }
}

/// The version of the `hdrt` record whose layout this module knows.
const TONING_VERSION: u32 = 3;
/// The version of the `hdra` record this module knows.
const EXTRA_VERSION: u32 = 6;
/// The length of that `hdra` record, with its key and version.
const EXTRA_LEN: usize = 38;
/// The length of the view settings: the method and two floats.
const VIEW_LEN: usize = 12;
/// The bytes between the curve's two counts and the view settings in every record seen, where
/// both counts are 2: two points of 4 bytes, 2 bytes and 12 further bytes.
const DEFAULT_CURVE_LEN: usize = 22;

/// The method of a 32-bit document's view options: how the document is shown on screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[non_exhaustive]
pub enum ViewMethod {
    /// Exposure and Gamma: the document is shown with [`ViewSettings::exposure`] and
    /// [`ViewSettings::gamma`].
    #[default]
    ExposureAndGamma,
    /// Highlight Compression. Exposure and Gamma stay stored with it.
    HighlightCompression,
}

/// The view settings of a 32-bit document: the three values at the end of its `hdrt` record.
///
/// They are the numbers as the file holds them; an app brings them into the range of its own
/// controls.
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub struct ViewSettings {
    /// The method the document is shown with.
    pub method: ViewMethod,
    /// Exposure: 0 in a new document.
    pub exposure: f32,
    /// Gamma: 1 in a new document.
    pub gamma: f32,
}

impl ViewSettings {
    /// The settings with this method, Exposure and Gamma.
    pub const fn new(method: ViewMethod, exposure: f32, gamma: f32) -> Self {
        ViewSettings { method, exposure, gamma }
    }
}

impl Default for ViewSettings {
    /// The settings of a new document, which [`default_toning_data`] holds: Exposure and Gamma,
    /// 0 and 1.
    fn default() -> Self {
        ViewSettings::new(ViewMethod::ExposureAndGamma, 0.0, 1.0)
    }
}

/// Where the view settings are in `data`, when it is in the form this module knows: a version 3
/// `hdrt` with its name and the two counts of its curve, then the settings, then a version 6
/// `hdra` that ends the data. With both counts 2, the curve must be as long as the one measured.
fn view_range(data: &[u8]) -> Option<Range<usize>> {
    let mut r = Reader::new(data);
    if r.array::<4>().ok()? != *TONING_KEY || r.u32().ok()? != TONING_VERSION {
        return None;
    }
    // A float and the toning method, then the preset's name: its length in UTF-16 code units,
    // then the units.
    r.skip(8).ok()?;
    let units = r.u32().ok()?;
    r.bytes_u64(u64::from(units) * 2).ok()?;
    // The curve starts with two counts. Both are 2 in every record seen, and 22 bytes then lie
    // between them and the settings. How a curve with another number of points is stored is not
    // known, so the curve is not walked: the settings are the 12 bytes in front of the record
    // at the end.
    let counts = [r.u16().ok()?, r.u16().ok()?];
    let extra = data.len().checked_sub(EXTRA_LEN)?;
    let start = extra.checked_sub(VIEW_LEN)?;
    let curve_len = start.checked_sub(r.pos())?;
    if counts == [2, 2] && curve_len != DEFAULT_CURVE_LEN {
        return None;
    }
    let mut r = Reader::new(data.get(extra..)?);
    (r.array::<4>().ok()? == *EXTRA_KEY && r.u32().ok()? == EXTRA_VERSION).then_some(start..extra)
}

/// The view settings in `data`, a file's Color Mode Data.
///
/// `None` when `data` is not in the form this module knows (see the module docs), when its
/// method is neither of the two in [`ViewMethod`], or when Exposure or Gamma is not a finite
/// number. An app then shows the document with [`ViewSettings::default`].
pub fn view_settings(data: &[u8]) -> Option<ViewSettings> {
    let mut r = Reader::new(data.get(view_range(data)?)?);
    let method = match r.u32().ok()? {
        0 => ViewMethod::HighlightCompression,
        1 => ViewMethod::ExposureAndGamma,
        _ => return None,
    };
    let exposure = f32::from_bits(r.u32().ok()?);
    let gamma = f32::from_bits(r.u32().ok()?);
    (exposure.is_finite() && gamma.is_finite()).then_some(ViewSettings::new(method, exposure, gamma))
}

/// The Color Mode Data to write for a 32-bit document that is shown with `view`.
///
/// `record` is the Color Mode Data the document was read with, or empty for a document that was
/// not read from a file. When it is in the form this module knows, the result is `record` with
/// only the three values replaced, so the fields whose meaning is not known are written as they
/// were read. Otherwise the result is [`default_toning_data`] with the three values in it, which
/// for [`ViewSettings::default`] is that record itself.
///
/// A value that is not a finite number is written as its default, so [`view_settings`] always
/// reads the result.
pub fn toning_data_with_view(record: &[u8], view: ViewSettings) -> Vec<u8> {
    let kept = view_range(record);
    let mut out = if kept.is_some() { record.to_vec() } else { default_toning_data() };
    let defaults = ViewSettings::default();
    let exposure = if view.exposure.is_finite() { view.exposure } else { defaults.exposure };
    let gamma = if view.gamma.is_finite() { view.gamma } else { defaults.gamma };
    let mut stored = Vec::with_capacity(VIEW_LEN);
    stored.put_u32(match view.method {
        ViewMethod::ExposureAndGamma => 1,
        ViewMethod::HighlightCompression => 0,
    });
    stored.put(&exposure.to_be_bytes());
    stored.put(&gamma.to_be_bytes());
    let range = kept.or_else(|| view_range(&out));
    if let Some(slot) = range.and_then(|range| out.get_mut(range)) {
        slot.copy_from_slice(&stored);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Method, Exposure and Gamma as measured in a file saved with Exposure 2 and Gamma 1.5
    /// (storytold/photocraft#27411).
    const MEASURED: [u8; 12] = [0, 0, 0, 1, 0x40, 0, 0, 0, 0x3F, 0xC0, 0, 0];

    /// The three values as a record holds them.
    fn stored(method: u32, exposure: f32, gamma: f32) -> [u8; 12] {
        let mut bytes = [0; 12];
        bytes[..4].copy_from_slice(&method.to_be_bytes());
        bytes[4..8].copy_from_slice(&exposure.to_be_bytes());
        bytes[8..].copy_from_slice(&gamma.to_be_bytes());
        bytes
    }

    /// The default record with `stored` as its view settings.
    fn default_with(stored: [u8; 12]) -> Vec<u8> {
        let mut record = default_toning_data();
        record[60..72].copy_from_slice(&stored);
        record
    }

    /// A record in the form of the default one with another preset name, and with `curve` between
    /// the name and the view settings: the curve's two counts, its points and the fields after them.
    fn record(name: &str, curve: &[u8], stored: [u8; 12]) -> Vec<u8> {
        let default = default_toning_data();
        let mut out = default[..16].to_vec();
        let name: Vec<u16> = name.encode_utf16().chain([0]).collect();
        out.put_u32(name.len() as u32);
        for unit in name {
            out.put_u16(unit);
        }
        out.put(curve);
        out.put(&stored);
        out.put(&default[72..]);
        out
    }

    #[test]
    fn default_record_layout() {
        let d = default_toning_data();
        assert_eq!(d.len(), 110);
        assert!(is_toning_data(&d));
        assert_eq!(&d[72..76], EXTRA_KEY);
        // Version fields.
        assert_eq!(&d[4..8], &3u32.to_be_bytes());
        assert_eq!(&d[76..80], &6u32.to_be_bytes());
        assert!(color_mode_data_for_depth(8).is_empty());
        assert!(color_mode_data_for_depth(16).is_empty());
        assert_eq!(color_mode_data_for_depth(32), d);
    }

    #[test]
    fn the_three_values_are_read_and_written_as_they_were_measured() {
        let measured = ViewSettings::new(ViewMethod::ExposureAndGamma, 2.0, 1.5);
        assert_eq!(view_settings(&default_with(MEASURED)), Some(measured));
        assert_eq!(toning_data_with_view(&[], measured), default_with(MEASURED));
        // Saving with Highlight Compression changed the last byte of the method only.
        let mut compressed = MEASURED;
        compressed[3] = 0;
        let compression = ViewSettings::new(ViewMethod::HighlightCompression, 2.0, 1.5);
        assert_eq!(view_settings(&default_with(compressed)), Some(compression));
        assert_eq!(toning_data_with_view(&[], compression), default_with(compressed));
        // A document that never had other settings reads as the defaults and is written as before.
        assert_eq!(view_settings(&default_toning_data()), Some(ViewSettings::default()));
        assert_eq!(toning_data_with_view(&[], ViewSettings::default()), default_toning_data());
    }

    /// The place of the values differs between files. The 32-bit files of the psd-tools and ag-psd
    /// test sets name the preset "Default". With the counts 2 and 2 the reader asks for the length
    /// of the default curve, not for what it holds. No record with another number of curve points
    /// was measured, so the reader must not depend on how such a curve is stored: here it has
    /// other counts, and grows by a flag with each point, and then by its points alone.
    #[test]
    fn the_values_are_found_and_replaced_in_records_with_another_name_or_curve() {
        let default = default_toning_data();
        assert_eq!(record("Linear", &default[34..60], MEASURED), default_with(MEASURED), "the form of the default record");
        let mut another_point = default[34..60].to_vec();
        another_point[9] = 200;
        let points = [0, 0, 0, 0, 0, 128, 0, 128, 0, 255, 0, 255];
        let a_flag_with_each_point = [&[0, 3, 0, 3][..], &points, &[1, 1, 1], &default[48..60]].concat();
        let the_points_alone = [&[0, 2, 0, 3][..], &points, &[1, 1], &default[48..60]].concat();
        // The UTF-16 code units of the second name are the bytes of the key `hdra`.
        let others = [("Default", another_point), ("\u{6864}\u{7261}", a_flag_with_each_point), ("\u{6864}\u{7261}", the_points_alone)];
        for (name, curve) in others {
            let read = record(name, &curve, MEASURED);
            assert_eq!(view_settings(&read), Some(ViewSettings::new(ViewMethod::ExposureAndGamma, 2.0, 1.5)), "{name}");
            let wanted = ViewSettings::new(ViewMethod::HighlightCompression, -1.5, 2.25);
            let written = toning_data_with_view(&read, wanted);
            assert_eq!(view_settings(&written), Some(wanted), "{name}");
            let at = read.len() - EXTRA_LEN - VIEW_LEN;
            assert_eq!((&written[..at], &written[at + VIEW_LEN..]), (&read[..at], &read[at + VIEW_LEN..]), "{name}: the other fields");
        }
    }

    /// Data in another form keeps the behaviour from before there were view settings: nothing is
    /// read from it, and the default record is written for it.
    #[test]
    fn data_in_another_form_has_no_settings_and_is_written_as_the_default_record() {
        let whole = default_with(MEASURED);
        let with_byte = |at: usize, byte: u8| {
            let mut record = whole.clone();
            record[at] = byte;
            record
        };
        // Every cut record, `hdrt` without `hdra` among them.
        let mut others: Vec<Vec<u8>> = (0..whole.len()).map(|len| whole[..len].to_vec()).collect();
        others.push([&whole[..], &[0]].concat()); // a byte after `hdra`
        others.push(with_byte(0, b'H')); // not a toning record
        others.push(with_byte(7, 4)); // another version of `hdrt`
        others.push(with_byte(16, 0xFF)); // a name longer than any data
        others.push(with_byte(19, 40)); // a name that runs into the settings
        others.push([&whole[..38], &whole[46..]].concat()); // both counts 2, and the curve without its points
        others.push([&whole[..46], &[0, 0], &whole[46..]].concat()); // both counts 2, and the curve two bytes longer
        others.push(with_byte(72, b'H')); // no `hdra` where it would start
        others.push(with_byte(79, 7)); // another version of `hdra`
        let wanted = ViewSettings::new(ViewMethod::HighlightCompression, -1.5, 2.25);
        for other in others {
            assert_eq!(view_settings(&other), None, "{other:02x?}");
            assert_eq!(toning_data_with_view(&other, wanted), toning_data_with_view(&[], wanted), "{other:02x?}");
        }
    }

    #[test]
    fn values_that_cannot_be_used_are_neither_read_nor_written() {
        let default = default_toning_data();
        let measured = ViewSettings::new(ViewMethod::ExposureAndGamma, 2.0, 1.5);
        for unusable in [stored(2, 2.0, 1.5), stored(1, f32::NAN, 1.5), stored(1, 2.0, f32::INFINITY)] {
            // With another name, so that the record as read is not the default one.
            let read = record("Default", &default[34..60], unusable);
            assert_eq!(view_settings(&read), None, "{unusable:02x?}");
            // The record is in the known form, so it is kept, with usable values.
            assert_eq!(toning_data_with_view(&read, measured), record("Default", &default[34..60], MEASURED), "{unusable:02x?}");
        }
        let not_finite = ViewSettings::new(ViewMethod::ExposureAndGamma, f32::NEG_INFINITY, f32::NAN);
        assert_eq!(toning_data_with_view(&[], not_finite), default);
    }

    #[test]
    fn a_damaged_record_never_panics_and_what_is_written_for_it_reads_back() {
        let wanted = ViewSettings::new(ViewMethod::HighlightCompression, -1.5, 2.25);
        craft_testkit::hostile::hammer(
            &craft_testkit::hostile::HammerConfig::new("hdr toning record", 2_000),
            &default_with(MEASURED),
            move |data| {
                if let Some(read) = view_settings(data) {
                    assert!(read.exposure.is_finite() && read.gamma.is_finite(), "{read:?}");
                }
                assert_eq!(view_settings(&toning_data_with_view(data, wanted)), Some(wanted));
            },
        );
    }
}
