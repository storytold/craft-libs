//! Nikon Picture Control, read from the MakerNote (tag `0x0023`, PictureControlData).
//!
//! Tag number and field offsets follow the public [ExifTool Nikon table](https://exiftool.org/TagNames/Nikon.html)
//! (its PictureControl and PictureControl3 layouts). How the values are stored was read from sample files (CC0 raws
//! from raw.pixls.us, Z 5 to Z 9): each adjustment is a byte `0x80 + n` followed by a divisor byte (4 in every sample,
//! so quarter steps), `0xff` when the control doesn't offer it. No third-party metadata code was consulted. This
//! names the control and its adjustments; it does not reproduce the camera's rendering.

use craft_tiff::Tiff;
use craft_tiff::makernote::{MakerNoteKind, parse_makernote};
use serde::{Deserialize, Serialize};

use crate::strip_exif_header;

const PICTURE_CONTROL: u16 = 0x0023;

/// The Picture Control a Nikon photo was taken with.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct PictureControl {
    /// The record's version (`"0300"` on Z bodies).
    pub version: String,
    /// As the camera names it: `"STANDARD"`, `"VIVID"`, `"AUTO"`, or a custom control's name (`"VIVID-KR"`).
    pub name: String,
    /// The Nikon control a custom one was made from (`"VIVID"`); the same as `name` for Nikon's own.
    pub base: String,
    /// The adjustments, each `None` where the control doesn't offer it (Auto leaves them to the camera). Steps as
    /// the camera shows them: Sharpening −3..9, Mid-range sharpening and Clarity −5..5, the others −3..3.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sharpening: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mid_range_sharpening: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub clarity: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub contrast: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub brightness: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub saturation: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hue: Option<f64>,
}

impl PictureControl {
    /// Labelled rows in the camera's menu order, for display: the control, then each adjustment it has.
    pub fn rows(&self) -> Vec<(&'static str, String)> {
        let mut rows = vec![("Picture Control", self.title())];
        let values = [
            ("Sharpening", self.sharpening),
            ("Mid-range sharpening", self.mid_range_sharpening),
            ("Clarity", self.clarity),
            ("Contrast", self.contrast),
            ("Brightness", self.brightness),
            ("Saturation", self.saturation),
            ("Hue", self.hue),
        ];
        rows.extend(values.into_iter().filter_map(|(label, v)| Some((label, step(v?)))));
        rows
    }

    /// The control's name, with the one it was made from when it is a custom control: `VIVID-KR (VIVID)`.
    pub fn title(&self) -> String {
        if self.base.is_empty() || self.base.eq_ignore_ascii_case(&self.name) { self.name.clone() } else { format!("{} ({})", self.name, self.base) }
    }
}

/// A step as the camera shows it: `+2`, `-0.25`, `0`.
fn step(v: f64) -> String {
    let s = format!("{v:.2}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    match s {
        "-0" | "0" => "0".to_string(),
        _ if v > 0.0 => format!("+{s}"),
        _ => s.to_string(),
    }
}

/// Picture Control in a TIFF-structured EXIF block (with or without an `Exif\0\0` prefix), or in a NEF's own TIFF.
pub fn picture_control_from_exif(bytes: &[u8]) -> Option<PictureControl> {
    let bytes = strip_exif_header(bytes);
    let tiff = Tiff::parse(bytes).ok()?;
    let ifd0 = tiff.ifds.first()?;
    let exif = ifd0.exif.as_ref()?;
    let entry = exif.get(0x927c)?;
    let make = ifd0.string(0x010f).unwrap_or_default();
    let note = parse_makernote(bytes, entry.offset, entry.count() as u64, tiff.order, &make)?;
    if !matches!(note.kind, MakerNoteKind::NikonV3 | MakerNoteKind::NikonV1) {
        return None;
    }
    decode(note.ifd.bytes(PICTURE_CONTROL)?)
}

/// A NUL-padded name of `len` bytes at `at`.
fn name(b: &[u8], at: usize, len: usize) -> Option<String> {
    let raw = b.get(at..at + len)?;
    let end = raw.iter().position(|&c| c == 0).unwrap_or(len);
    let s = std::str::from_utf8(&raw[..end]).ok()?.trim();
    (!s.is_empty() && s.bytes().all(|c| c.is_ascii_graphic() || c == b' ')).then(|| s.to_string())
}

/// The adjustment stored at `at`: `0x80 + n` over the divisor in the byte after it; `None` for `0xff` (not offered),
/// a zero divisor, or a value past every range the camera allows.
fn adjustment(b: &[u8], at: usize) -> Option<f64> {
    let (&v, &div) = (b.get(at)?, b.get(at + 1)?);
    if v == 0xff || div == 0 {
        return None;
    }
    let n = (f64::from(v) - 128.0) / f64::from(div);
    (n.abs() <= 10.0).then_some(n)
}

/// The record: version at 0. Version 1 (`01xx`) keeps the name at 4 and the base at 24; the 108-byte record of Z
/// bodies (`03xx`: 0300, 0301, 0302, 0310 seen) keeps them at 8 and 28, and the adjustments every second byte from
/// 57. Other versions give their name alone.
fn decode(b: &[u8]) -> Option<PictureControl> {
    let version = name(b, 0, 4)?;
    if !version.bytes().all(|c| c.is_ascii_digit()) {
        return None;
    }
    if version.starts_with("03") {
        let mut pc = PictureControl { version, name: name(b, 8, 20)?, base: name(b, 28, 20).unwrap_or_default(), ..Default::default() };
        pc.sharpening = adjustment(b, 57);
        pc.mid_range_sharpening = adjustment(b, 59);
        pc.clarity = adjustment(b, 61);
        pc.contrast = adjustment(b, 63);
        pc.brightness = adjustment(b, 65);
        pc.saturation = adjustment(b, 67);
        pc.hue = adjustment(b, 69);
        return Some(pc);
    }
    Some(PictureControl { name: name(b, 4, 20)?, base: name(b, 24, 20).unwrap_or_default(), version, ..Default::default() })
}

#[cfg(test)]
mod tests {
    use super::*;
    use craft_tiff::tags;
    use craft_tiff::{ByteOrder, IfdBuilder, TiffWriter, Value};

    /// A Z-body record as the samples hold it: `version` twice, name at 8, base at 28, adjustments from 57 each
    /// followed by its divisor 4.
    fn record(version: &str, name: &str, base: &str, values: [u8; 7]) -> Vec<u8> {
        let mut r = vec![0u8; 108];
        r[0..4].copy_from_slice(version.as_bytes());
        r[4..8].copy_from_slice(version.as_bytes());
        r[8..8 + name.len()].copy_from_slice(name.as_bytes());
        r[28..28 + base.len()].copy_from_slice(base.as_bytes());
        r[48] = 1;
        for (i, v) in values.into_iter().enumerate() {
            r[57 + 2 * i] = v;
            r[58 + 2 * i] = 4;
        }
        r
    }

    /// A Nikon type-3 note (its own little-endian TIFF header at 10) holding `record` as tag 0x0023, in a file's Exif.
    fn exif_with(record: Vec<u8>, make: &str) -> Vec<u8> {
        let mut inner = IfdBuilder::new();
        inner.set(PICTURE_CONTROL, Value::Undefined(record));
        let embedded = TiffWriter::new(ByteOrder::Little, false).write(&[inner]).unwrap();
        let mut note = b"Nikon\0\x02\x10\0\0".to_vec();
        note.extend_from_slice(&embedded);
        let mut exif = IfdBuilder::new();
        exif.set(tags::MAKER_NOTE, Value::Undefined(note));
        let mut ifd0 = IfdBuilder::new();
        ifd0.set(tags::MAKE, Value::Ascii(make.into()));
        ifd0.set_child(tags::EXIF_IFD, exif);
        TiffWriter::new(ByteOrder::Big, false).write(&[ifd0]).unwrap()
    }

    #[test]
    fn a_custom_control_gives_its_name_base_and_adjustments() {
        // Sharpening 9, Mid-range 2, Clarity 1, Saturation +3, Hue -0.25
        let rec = record("0300", "VIVID-KR", "VIVID", [0xa4, 0x88, 0x84, 0x80, 0x80, 0x8c, 0x7f]);
        let pc = picture_control_from_exif(&exif_with(rec, "NIKON CORPORATION")).unwrap();
        assert_eq!((pc.name.as_str(), pc.base.as_str(), pc.title().as_str()), ("VIVID-KR", "VIVID", "VIVID-KR (VIVID)"));
        assert!(pc.sharpening > pc.mid_range_sharpening && pc.mid_range_sharpening > pc.clarity && pc.clarity > Some(0.0));
        assert!(pc.saturation > Some(0.0) && pc.hue < Some(0.0) && pc.hue > Some(-1.0), "{pc:?}");
        let rows = pc.rows();
        assert_eq!(rows.first().map(|r| r.0), Some("Picture Control"));
        assert!(rows.iter().any(|(l, v)| *l == "Hue" && v.starts_with("-0.")) && rows.iter().any(|(l, v)| *l == "Sharpening" && v.starts_with('+')));
    }

    #[test]
    fn auto_leaves_its_adjustments_to_the_camera() {
        let pc = picture_control_from_exif(&exif_with(record("0310", "AUTO", "AUTO", [0xff; 7]), "NIKON CORPORATION")).unwrap();
        assert_eq!((pc.name.as_str(), pc.title().as_str()), ("AUTO", "AUTO"));
        assert_eq!((pc.sharpening, pc.clarity, pc.saturation), (None, None, None));
        assert_eq!(pc.rows().len(), 1, "only the control's name");
    }

    #[test]
    fn other_records_and_notes_give_no_values() {
        let mut short = record("0300", "STANDARD", "STANDARD", [0x8c; 7]);
        short.truncate(40);
        let cut = picture_control_from_exif(&exif_with(short, "NIKON CORPORATION")).unwrap();
        assert_eq!((cut.name.as_str(), cut.sharpening, cut.hue), ("STANDARD", None, None), "cut short: its name, no adjustments");
        let mut garbage = record("0300", "STANDARD", "STANDARD", [0x8c; 7]);
        garbage[0..4].copy_from_slice(b"\xff\xfe\0\x01");
        assert_eq!(picture_control_from_exif(&exif_with(garbage, "NIKON CORPORATION")), None);
        let mut v1 = vec![0u8; 58];
        v1[0..4].copy_from_slice(b"0100");
        v1[4..12].copy_from_slice(b"STANDARD");
        let pc = picture_control_from_exif(&exif_with(v1, "NIKON CORPORATION")).unwrap();
        assert_eq!((pc.name.as_str(), pc.sharpening), ("STANDARD", None), "an older record: its name only");
        assert_eq!(picture_control_from_exif(b"not a tiff"), None);
    }
}
