//! What a camera or phone wrote about its own picture: the log curve, the gamut, and the rate it
//! captured at. Stream tags cannot say this (they have no log curves), so cameras keep it beside
//! them: a `meta` box with XML after `moov`, named keys in `moov/meta`, or an XML file next to the
//! clip. [`read`] looks in the first two, [`from_xml`] reads such a side file.
//!
//! The input is untrusted. Only box headers and the `meta` boxes are read, each box at most
//! [`MAX_META_BYTES`] long, and the named keys of one file are kept up to that many bytes in all.
//! What cannot be read is left out: a damaged file gives what could still be read of it, or an
//! empty [`CameraData`].

use crate::isobmff::boxes::BoxHeader;
use crate::isobmff::{ByteSource, Metadata};

/// Largest `meta` box (and side file) read.
pub const MAX_META_BYTES: u64 = 1 << 20;
/// Boxes looked at before giving up: a fragmented recording has one pair per fragment.
const MAX_BOXES: usize = 100_000;
/// Longest name kept from a file, in characters.
const MAX_NAME_CHARS: usize = 40;

/// The curve and gamut the camera says it recorded with, under the names people know them by.
/// A gamut the file names without a curve is not reported.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct CameraColor {
    pub curve: String,
    /// Empty when the file names none.
    pub gamut: String,
    /// The curve is a log curve: the picture looks flat until it is converted.
    pub log: bool,
    /// Curves other fields of the same file name, when they are not this one.
    pub others: Vec<String>,
}

/// The rate the camera captured at and the rate the file plays at. They differ in footage
/// recorded as slow or quick motion. Both are pictures per second: an interlaced rate, which
/// cameras give in fields, is halved.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct CameraRate {
    pub captured: f64,
    pub stored: f64,
}

/// Everything read; each part is `None` when the file does not say.
#[derive(Clone, Debug, Default, PartialEq)]
#[non_exhaustive]
pub struct CameraData {
    pub color: Option<CameraColor>,
    pub rate: Option<CameraRate>,
}

/// Reads an MP4 / MOV file's own camera data: the top-level `meta` box's XML, else the named keys
/// of `moov/meta` or `moov/udta/meta`.
pub fn read<S: ByteSource + ?Sized>(src: &S) -> CameraData {
    let mut data = CameraData::default();
    let mut keys = Metadata::default();
    let mut left = MAX_BOXES;
    let mut budget = MAX_META_BYTES as usize;
    for_boxes(src, 0, src.len(), &mut left, |kind, start, len, left| match kind {
        b"meta" => {
            if let Some(body) = bounded(src, start, len)
                && let Some(xml) = child(meta_children(&body), b"xml ")
            {
                // `xml ` is a full box: version and flags before the text
                data = from_xml(xml.get(4..).unwrap_or_default());
            }
        }
        b"moov" => for_boxes(src, start, start.saturating_add(len), left, |kind, start, len, left| match kind {
            b"meta" => read_keys(src, start, len, &mut keys, &mut budget),
            b"udta" => for_boxes(src, start, start.saturating_add(len), left, |kind, start, len, _| {
                if kind == b"meta" {
                    read_keys(src, start, len, &mut keys, &mut budget);
                }
            }),
            _ => {}
        }),
        _ => {}
    });
    if data.color.is_none() {
        data.color = from_keys(&keys);
    }
    data
}

/// Adds the named entries of the `meta` box at `start` to `keys`, as far as `budget` reaches.
fn read_keys<S: ByteSource + ?Sized>(src: &S, start: u64, len: u64, keys: &mut Metadata, budget: &mut usize) {
    if let Some(body) = bounded(src, start, len) {
        crate::isobmff::parse_meta(&body, keys, budget);
    }
}

/// Reads the XML a camera writes, as the file holds it or as a side file beside the clip.
pub fn from_xml(bytes: &[u8]) -> CameraData {
    let mut data = CameraData::default();
    if bytes.len() as u64 > MAX_META_BYTES {
        return data;
    }
    // the box's text may end in NULs
    let end = bytes.iter().rposition(|&b| b != 0).map_or(0, |i| i + 1);
    let Ok(root) = craft_xml::parse(bytes.get(..end).unwrap_or_default()) else { return data };
    let (mut gamma, mut gamut) = (None, None);
    for el in root.descendants() {
        match el.local() {
            "Item" => match el.attr("name") {
                Some("CaptureGammaEquation") => gamma = el.attr("value").and_then(clean),
                Some("CaptureColorPrimaries") => gamut = el.attr("value").and_then(clean),
                _ => {}
            },
            "VideoFrame" => {
                let fps = |name| el.attr(name).and_then(parse_fps);
                if let (Some(captured), Some(stored)) = (fps("captureFps"), fps("formatFps")) {
                    data.rate = Some(CameraRate { captured, stored });
                }
            }
            _ => {}
        }
    }
    data.color = gamma.map(|gamma| {
        let (curve, log) = curve_name(&gamma);
        CameraColor { curve, gamut: gamut.map(|g| gamut_name(&g)).unwrap_or_default(), log, others: Vec::new() }
    });
    data
}

/// Calls `each` with the type, payload start and payload length of every box of `start..end`.
fn for_boxes<S: ByteSource + ?Sized>(src: &S, start: u64, end: u64, left: &mut usize, mut each: impl FnMut(&[u8; 4], u64, u64, &mut usize)) {
    let end = end.min(src.len());
    let mut offset = start;
    while offset.saturating_add(8) <= end && *left > 0 {
        *left -= 1;
        let mut head = [0u8; 32];
        let n = (end - offset).min(32) as usize;
        let Some(head) = head.get_mut(..n) else { return };
        if src.read_at(offset, head).is_err() {
            return;
        }
        let Ok(h) = BoxHeader::parse(head) else { return };
        let size = h.size.unwrap_or(end - offset);
        let next = offset.saturating_add(size);
        if size < h.header_len || next > end {
            return;
        }
        each(&h.kind.0, offset + h.header_len, size - h.header_len, left);
        offset = next;
    }
}

fn bounded<S: ByteSource + ?Sized>(src: &S, start: u64, len: u64) -> Option<Vec<u8>> {
    let mut body = vec![0; usize::try_from((len <= MAX_META_BYTES).then_some(len)?).ok()?];
    src.read_at(start, &mut body).ok()?;
    Some(body)
}

/// The children of a `meta` payload: an ISO `meta` is a full box, a QuickTime one is plain.
fn meta_children(body: &[u8]) -> &[u8] {
    if body.get(4..8) == Some(b"hdlr") { body } else { body.get(4..).unwrap_or_default() }
}

fn child<'a>(mut boxes: &'a [u8], kind: &[u8; 4]) -> Option<&'a [u8]> {
    while boxes.len() >= 8 {
        let h = BoxHeader::parse(boxes).ok()?;
        let size = usize::try_from(h.size.unwrap_or(boxes.len() as u64)).ok()?;
        let header = usize::try_from(h.header_len).ok()?;
        let body = boxes.get(header..size)?;
        if &h.kind.0 == kind {
            return Some(body);
        }
        boxes = boxes.get(size..)?;
    }
    None
}

/// The phone makers' and recording apps' own keys.
fn from_keys(keys: &Metadata) -> Option<CameraColor> {
    // a recording app's own statement of the curve
    let stated = keys.get("com.blackmagic-design.camera.video.colorTransfer").and_then(clean).map(|curve| curve_name(&curve));
    let Some(mark) = keys.get("com.samsung.android.logvideo") else {
        let (curve, log) = stated?;
        return Some(CameraColor { curve, gamut: String::new(), log, others: Vec::new() });
    };
    let gamut = mark.split(',').find_map(|part| part.trim().strip_prefix("gamut=")).and_then(clean).map(|g| gamut_name(&g)).unwrap_or_default();
    let mut color = CameraColor { curve: "Samsung Log".into(), gamut, log: true, others: Vec::new() };
    if let Some((other, _)) = stated
        && !other.eq_ignore_ascii_case(&color.curve)
    {
        color.others.push(other);
    }
    Some(color)
}

/// A name from the file made safe to show: no control characters, not too long, not empty.
fn clean(raw: &str) -> Option<String> {
    let name: String = raw.trim().chars().filter(|c| !c.is_control()).take(MAX_NAME_CHARS).collect();
    (!name.is_empty()).then_some(name)
}

/// The curve's shown name, and whether it is a log curve.
fn curve_name(raw: &str) -> (String, bool) {
    let key = raw.to_ascii_lowercase();
    let (name, log) = match key.as_str() {
        "s-log3" | "s-log3-cine" => ("S-Log3", true),
        "s-log2" => ("S-Log2", true),
        "s-cinetone" => ("S-Cinetone", false),
        "rec709" | "itu709" => ("Rec.709", false),
        "bt709" => ("BT.709", false),
        _ if key.starts_with("hlg") => return (raw.to_ascii_uppercase(), false),
        _ => return (raw.to_owned(), key.contains("log")),
    };
    (name.to_owned(), log)
}

fn gamut_name(raw: &str) -> String {
    match raw.to_ascii_lowercase().as_str() {
        "s-gamut3" => "S-Gamut3",
        "s-gamut3-cine" | "s-gamut3.cine" => "S-Gamut3.Cine",
        "s-gamut" => "S-Gamut",
        "rec709" | "bt.709" => "Rec.709",
        "rec2020" | "bt2020" | "bt.2020" => "BT.2020",
        _ => return raw.to_owned(),
    }
    .to_owned()
}

/// "100.00p", "25p", "59.94i".
fn parse_fps(raw: &str) -> Option<f64> {
    let raw = raw.trim();
    let fields = raw.ends_with('i');
    let mut fps: f64 = raw.trim_end_matches(['p', 'i']).parse().ok()?;
    if fields {
        fps /= 2.0;
    }
    (fps > 0.0 && fps <= 100_000.0).then_some(fps)
}
