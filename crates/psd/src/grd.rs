//! Photoshop gradient files (`.grd`, version 5: Photoshop 6 and later).
//!
//! Layout from public descriptions of the format: `8BGR`, version u16 (5), then a versioned
//! ActionDescriptor whose `GrdL` list holds `Grdn` objects, each with a `Grad` object:
//! `Nm  ` name, `GrdF` form (`CstS` custom stops or `ClNs` noise), `Clrs` colour stops
//! (`Clr ` colour, `Type` user/foreground/background, `Lctn` 0..4096, `Mdpn` midpoint %) and
//! `Trns` transparency stops (`Opct` %, `Lctn`, `Mdpn`). Older (version 3) files are rejected.
//! Colours are returned in the model they were stored in; converting them is the caller's job.

use crate::abr::{MAX_FOLDER_BYTES, MAX_FOLDER_DEPTH, MAX_FOLDER_NAME, hierarchy_descriptor, read_phry_bounded};
use crate::descriptor::{Descriptor, Value, VersionedDescriptor};
use crate::error::{PsdError, Result};

/// Most gradients read from one file.
pub const MAX_GRADIENTS: usize = 10_000;
/// GRD charges the same per-name overhead on every target, matching a 64-bit String.
const FOLDER_NAME_OVERHEAD: usize = 24;
/// Most stops read per gradient.
pub const MAX_STOPS: usize = 1_000;

/// A stop colour as stored.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum GrdColor {
    /// 0..1 RGB (from 0..255 components).
    Rgb([f32; 3]),
    /// Hue degrees, saturation and brightness 0..1.
    Hsb([f32; 3]),
    /// 0..1 C, M, Y, K ink.
    Cmyk([f32; 4]),
    /// L 0..100, a, b.
    Lab([f32; 3]),
    /// 0..1 ink (0 = white).
    Gray(f32),
    /// The live foreground colour.
    Foreground,
    /// The live background colour.
    Background,
}

/// One colour stop.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GrdStop {
    /// 0..1.
    pub location: f32,
    /// 0..1 (0.5 = centred).
    pub midpoint: f32,
    /// Colour.
    pub color: GrdColor,
}

/// One gradient.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct GrdGradient {
    /// Name.
    pub name: String,
    /// Noise gradient (`ClNs`): stops are absent; callers usually skip or approximate it.
    pub noise: bool,
    /// Colour stops, in file order.
    pub stops: Vec<GrdStop>,
    /// Transparency stops: (location 0..1, opacity 0..1, midpoint 0..1).
    pub opacity: Vec<(f32, f32, f32)>,
}

/// The single guard every number passes through on its way to an `f32`. Only a NaN is truly
/// without a value, so only a NaN returns `None`; the caller then falls back to the default its
/// own field documents (opacity opaque, a midpoint centred, a channel zero).
///
/// Everything else — including `±inf` and a value finite as `f64` but larger than `f32::MAX`
/// (`1e300`, which would otherwise overflow the cast to an infinity) — is *saturated* to the
/// representable range before the cast. That keeps the mapping monotonic: a bigger input never
/// yields a smaller output, so "too large" lands at the top of the range rather than snapping to a
/// field default and inverting the result.
fn finite(v: f64) -> Option<f32> {
    if v.is_nan() {
        return None;
    }
    Some(v.clamp(f64::from(f32::MIN), f64::from(f32::MAX)) as f32)
}
/// The finite `f32` at `k`, or 0.
fn f(d: &Descriptor, k: &str) -> f32 {
    finite(d.get_number(k).unwrap_or(0.0)).unwrap_or(0.0)
}
/// `v` clamped to 0..=1.
fn clamp01(v: f32) -> f32 {
    v.clamp(0.0, 1.0)
}
/// A hue in degrees. An in-range value (0..=360, including exactly 360) is kept verbatim; only an
/// out-of-range value wraps with `rem_euclid`, so 370 -> 10 and -10 -> 350. Wrapping every value
/// would alter a legal 360 to 0 (and f32 round-off on a tiny negative can itself land on 360),
/// changing the colour at the boundary. The input is already finite, so the result stays finite.
fn hue(h: f32) -> f32 {
    if (0.0..=360.0).contains(&h) { h } else { h.rem_euclid(360.0) }
}

/// The list at `k`, empty when absent.
fn list<'a>(d: &'a Descriptor, k: &str) -> &'a [Value] {
    match d.get(k) {
        Some(Value::List(v)) => v,
        _ => &[],
    }
}
fn enum_is(d: &Descriptor, k: &str, v: &str) -> bool {
    matches!(d.get(k), Some(Value::Enumerated { value, .. }) if value.is(v))
}

/// A gradient stop colour in its recorded colour model.
fn color(c: &Descriptor) -> Option<GrdColor> {
    let id = c.class_id.as_bytes();
    Some(match id {
        // Every component documented as 0..=1 is clamped here, like every other range in this
        // module: a hostile file can store any integer at all, and dividing by 100 or 255 does not
        // bring it back into range on its own.
        b"RGBC" => {
            let channel = |key| clamp01(finite(c.get_number(key).unwrap_or(0.0) / 255.0).unwrap_or(0.0));
            GrdColor::Rgb(["Rd  ", "Grn ", "Bl  "].map(channel))
        }
        // Hue is a circular degree value in 0..=360; see `hue`. An in-range value (including
        // exactly 360) is kept, only an out-of-range one wraps, so a hostile hue cannot become a
        // different, wrong colour at the boundary.
        b"HSBC" => GrdColor::Hsb([hue(f(c, "H   ")), (f(c, "Strt") / 100.0).clamp(0.0, 1.0), (f(c, "Brgh") / 100.0).clamp(0.0, 1.0)]),
        b"CMYC" => GrdColor::Cmyk([f(c, "Cyn ") / 100.0, f(c, "Mgnt") / 100.0, f(c, "Ylw ") / 100.0, f(c, "Blck") / 100.0].map(clamp01)),
        // L* is 0..=100; a*/b* are signed and bounded to the CIELAB gamut (-128..=127) so a hostile
        // value cannot hand a downstream colour converter an out-of-gamut number to overflow on.
        b"LbCl" => GrdColor::Lab([f(c, "Lmnc").clamp(0.0, 100.0), f(c, "A   ").clamp(-128.0, 127.0), f(c, "B   ").clamp(-128.0, 127.0)]),
        b"Grsc" => GrdColor::Gray(clamp01(f(c, "Gry ") / 100.0)),
        _ => return None,
    })
}

/// A stop's location as a 0..1 fraction.
fn location(d: &Descriptor) -> f32 {
    (f(d, "Lctn") / 4096.0).clamp(0.0, 1.0)
}
/// A stop's midpoint as a 0..1 fraction, 0.5 when absent.
fn midpoint(d: &Descriptor) -> f32 {
    finite(d.get_number("Mdpn").unwrap_or(50.0) / 100.0).unwrap_or(0.5).clamp(0.0, 1.0)
}

/// One gradient from its descriptor.
fn gradient(g: &Descriptor) -> GrdGradient {
    let name = match g.get("Nm  ") {
        Some(Value::Text(t)) => t.to_string_lossy(),
        _ => String::new(),
    };
    let mut out = GrdGradient { name, noise: enum_is(g, "GrdF", "ClNs"), ..Default::default() };
    for v in list(g, "Clrs").iter().take(MAX_STOPS) {
        let Value::Descriptor(s) = v else { continue };
        let c = if enum_is(s, "Type", "FrgC") {
            Some(GrdColor::Foreground)
        } else if enum_is(s, "Type", "BckC") {
            Some(GrdColor::Background)
        } else {
            s.get_object("Clr ").and_then(color)
        };
        if let Some(color) = c {
            out.stops.push(GrdStop { location: location(s), midpoint: midpoint(s), color });
        }
    }
    for v in list(g, "Trns").iter().take(MAX_STOPS) {
        let Value::Descriptor(s) = v else { continue };
        out.opacity.push((location(s), finite(s.get_number("Opct").unwrap_or(100.0) / 100.0).unwrap_or(1.0).clamp(0.0, 1.0), midpoint(s)));
    }
    out
}

/// Gradients and their parallel folder paths (outermost first).
#[derive(Debug, Clone, PartialEq)]
pub struct GrdFile {
    /// Gradients in file order.
    pub gradients: Vec<GrdGradient>,
    /// Empty for an ungrouped file, otherwise one path per gradient. An empty path is a top-level preset.
    pub folders: Vec<Vec<String>>,
}

fn envelope(data: &[u8]) -> Result<(VersionedDescriptor, &[u8])> {
    let sig = data.get(0..4).ok_or(PsdError::UnexpectedEof { offset: 0, needed: 4 })?;
    if sig != b"8BGR" {
        let mut found = [0u8; 4];
        found.copy_from_slice(sig);
        return Err(PsdError::InvalidSignature { expected: "8BGR", found });
    }
    let version = data.get(4..6).map(|b| u16::from_be_bytes([b[0], b[1]])).ok_or(PsdError::UnexpectedEof { offset: 4, needed: 2 })?;
    if version != 5 {
        return Err(PsdError::Unsupported(format!("gradient file version {version} (only version 5, Photoshop 6 and later)")));
    }
    let body = data.get(6..).unwrap_or_default();
    let (descriptor, used) = VersionedDescriptor::parse_prefix(body)?;
    Ok((descriptor, &body[used..]))
}

fn preset_item(value: &Value) -> Option<GrdGradient> {
    let Value::Descriptor(item) = value else { return None };
    item.get_object("Grad").map(gradient)
}

fn require_gradients(gradients: &[GrdGradient]) -> Result<()> {
    if gradients.is_empty() {
        return Err(PsdError::invalid("the gradient file holds no gradients"));
    }
    Ok(())
}

/// Parses a `.grd` file, reading the flat preset list.
pub fn parse(data: &[u8]) -> Result<Vec<GrdGradient>> {
    let (descriptor, _) = envelope(data)?;
    let gradients: Vec<_> = list(&descriptor.descriptor, "GrdL").iter().take(MAX_GRADIENTS).filter_map(preset_item).collect();
    require_gradients(&gradients)?;
    Ok(gradients)
}

/// Parses the flat preset list and its trailing preset hierarchy when present.
/// A declared hierarchy must pair with the original preset slots. Unknown slots are skipped as in [`parse`].
pub fn parse_with_folders(data: &[u8]) -> Result<GrdFile> {
    let (descriptor, tail) = envelope(data)?;
    let items = list(&descriptor.descriptor, "GrdL");
    let slots = items.len().min(MAX_GRADIENTS);
    let mut contents = GrdFile { gradients: Vec::new(), folders: Vec::new() };
    if let Some(section) = tail.strip_prefix(b"8BIMphry") {
        let (size, body) = section.split_first_chunk::<4>().ok_or_else(|| PsdError::invalid("missing gradient folder section length"))?;
        let size = u32::from_be_bytes(*size) as usize;
        let body = body.get(..size).ok_or_else(|| PsdError::invalid("truncated gradient folder section"))?;
        let mut warnings = Vec::new();
        let paths = read_phry_bounded(body, items.len(), slots, FOLDER_NAME_OVERHEAD, &mut warnings)
            .filter(|_| warnings.is_empty())
            .ok_or_else(|| PsdError::invalid("invalid gradient preset hierarchy"))?;
        for (item, path) in items.iter().zip(paths) {
            if let Some(gradient) = preset_item(item) {
                contents.gradients.push(gradient);
                contents.folders.push(path);
            }
        }
    } else {
        contents.gradients.extend(items.iter().take(slots).filter_map(preset_item));
    }
    require_gradients(&contents.gradients)?;
    Ok(contents)
}

/// Encodes the recorded color model without converting its channels through preview RGB.
fn encode_stop_color(color: GrdColor) -> (&'static str, Option<Descriptor>) {
    let percent = |value| Value::Double(f64::from(value) * 100.0);
    let byte_range = |value| Value::Double(f64::from(value) * 255.0);
    let object = match color {
        GrdColor::Foreground => return ("FrgC", None),
        GrdColor::Background => return ("BckC", None),
        GrdColor::Rgb([r, g, b]) => Descriptor::new("RGBC").with("Rd  ", byte_range(r)).with("Grn ", byte_range(g)).with("Bl  ", byte_range(b)),
        GrdColor::Hsb([h, s, b]) => Descriptor::new("HSBC")
            .with("H   ", Value::UnitFloat { unit: *b"#Ang", value: f64::from(h) })
            .with("Strt", percent(s))
            .with("Brgh", percent(b)),
        GrdColor::Cmyk([c, m, y, k]) => {
            Descriptor::new("CMYC").with("Cyn ", percent(c)).with("Mgnt", percent(m)).with("Ylw ", percent(y)).with("Blck", percent(k))
        }
        GrdColor::Lab([l, a, b]) => Descriptor::new("LbCl")
            .with("Lmnc", Value::Double(f64::from(l)))
            .with("A   ", Value::Double(f64::from(a)))
            .with("B   ", Value::Double(f64::from(b))),
        GrdColor::Gray(ink) => Descriptor::new("Grsc").with("Gry ", percent(ink)),
    };
    ("UsrS", Some(object))
}

/// Writes a version 5 `.grd` file with the recorded stop color models.
pub fn write(gradients: &[GrdGradient]) -> Vec<u8> {
    use crate::descriptor::{Id, UnicodeString};
    let en = |t: &str, v: &str| Value::Enumerated { type_id: Id::new(t), value: Id::new(v) };
    let items = gradients
        .iter()
        .map(|g| {
            let stops = g
                .stops
                .iter()
                .map(|s| {
                    let (ty, color) = encode_stop_color(s.color);
                    let mut d = Descriptor::new("Clrt");
                    if let Some(color) = color {
                        d = d.with("Clr ", Value::Descriptor(color));
                    }
                    Value::Descriptor(
                        d.with("Type", en("Clry", ty))
                            .with("Lctn", Value::Integer((s.location * 4096.0).round() as i32))
                            .with("Mdpn", Value::Integer((s.midpoint * 100.0).round() as i32)),
                    )
                })
                .collect();
            // An opaque gradient still needs two transparency stops on the wire.
            let opacity: &[_] = if g.opacity.is_empty() { &[(0.0, 1.0, 0.5), (1.0, 1.0, 0.5)] } else { &g.opacity };
            let trns = opacity
                .iter()
                .map(|&(l, o, m)| {
                    Value::Descriptor(
                        Descriptor::new("TrnS")
                            .with("Opct", Value::UnitFloat { unit: *b"#Prc", value: f64::from(o) * 100.0 })
                            .with("Lctn", Value::Integer((l * 4096.0).round() as i32))
                            .with("Mdpn", Value::Integer((m * 100.0).round() as i32)),
                    )
                })
                .collect();
            let grad = Descriptor::new("Grdn")
                .with("Nm  ", Value::Text(UnicodeString::new_nul(&g.name)))
                .with("GrdF", en("GrdF", if g.noise { "ClNs" } else { "CstS" }))
                .with("Intr", Value::Double(4096.0))
                .with("Clrs", Value::List(stops))
                .with("Trns", Value::List(trns));
            Value::Descriptor(Descriptor::new("Grdn").with("Grad", Value::Descriptor(grad)))
        })
        .collect();
    let mut out = b"8BGR".to_vec();
    out.extend_from_slice(&5u16.to_be_bytes());
    out.extend_from_slice(&VersionedDescriptor::new(Descriptor::new("null").with("GrdL", Value::List(items))).to_bytes());
    out
}

/// Writes a version 5 gradient list and its preset hierarchy. Folder paths are parallel to the
/// gradients, with an empty path for a top-level preset.
pub fn write_with_folders(gradients: &[GrdGradient], folders: &[Vec<String>]) -> Result<Vec<u8>> {
    require_gradients(gradients)?;
    if gradients.len() > MAX_GRADIENTS || gradients.iter().any(|g| g.stops.len() > MAX_STOPS || g.opacity.len() > MAX_STOPS) {
        return Err(PsdError::invalid("too many gradients or stops"));
    }
    if !folders.is_empty() && folders.len() != gradients.len() {
        return Err(PsdError::invalid("gradient folder paths must match the gradient count"));
    }
    let mut folder_bytes = 0;
    for path in folders {
        if path.len() > MAX_FOLDER_DEPTH {
            return Err(PsdError::invalid("gradient folders are nested too deeply"));
        }
        for name in path {
            if name.trim().is_empty() || name.trim() != name.as_str() || name.ends_with('\0') || name.chars().count() > MAX_FOLDER_NAME {
                return Err(PsdError::invalid("invalid gradient folder name"));
            }
            folder_bytes += name.len() + FOLDER_NAME_OVERHEAD;
            if folder_bytes > MAX_FOLDER_BYTES {
                return Err(PsdError::invalid("gradient folder paths are too large"));
            }
        }
    }
    let mut out = write(gradients);
    if folder_bytes > 0 {
        let hierarchy = VersionedDescriptor::new(hierarchy_descriptor(folders)).to_bytes();
        let size = u32::try_from(hierarchy.len()).map_err(|_| PsdError::invalid("gradient folder section is too large"))?;
        // GRD stores the descriptor length directly, without the four-byte alignment used by ABR.
        out.extend_from_slice(b"8BIMphry");
        out.extend_from_slice(&size.to_be_bytes());
        out.extend_from_slice(&hierarchy);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn written_gradient_preserves_non_rgb_stops_and_opacity() {
        let stops = [
            GrdColor::Foreground,
            GrdColor::Hsb([217.5, 0.75, 0.5]),
            GrdColor::Cmyk([0.125, 0.25, 0.75, 0.5]),
            GrdColor::Lab([61.0, -18.25, 45.75]),
            GrdColor::Gray(0.625),
            GrdColor::Background,
        ]
        .into_iter()
        .enumerate()
        .map(|(index, color)| GrdStop { location: index as f32 / 8.0, midpoint: 0.75, color })
        .collect();
        let source =
            [GrdGradient { name: "Mixed color stops".into(), stops, opacity: vec![(0.0, 0.25, 0.5), (1.0, 0.875, 0.75)], ..Default::default() }];
        let reopened = parse(&write(&source)).unwrap();
        assert_eq!(reopened, source);
    }

    #[test]
    fn rgb_round_trip_retains_the_blue_12_channel_bits() {
        let mut gradient = sample().remove(0);
        gradient.stops[1].color = GrdColor::Rgb([0.70659995, 0.7651291, 0.93340003]);
        let source = [gradient];
        assert_eq!(parse(&write(&source)).unwrap(), source);
    }

    fn sample() -> Vec<GrdGradient> {
        vec![
            GrdGradient {
                name: "Sunset ✓".into(),
                noise: false,
                stops: vec![
                    GrdStop { location: 0.0, midpoint: 0.5, color: GrdColor::Foreground },
                    GrdStop { location: 0.25, midpoint: 0.3, color: GrdColor::Rgb([1.0, 0.5, 0.0]) },
                    GrdStop { location: 1.0, midpoint: 0.5, color: GrdColor::Background },
                ],
                opacity: vec![(0.0, 1.0, 0.5), (1.0, 0.25, 0.5)],
            },
            GrdGradient { name: "Noise".into(), noise: true, opacity: vec![(0.0, 1.0, 0.5), (1.0, 1.0, 0.5)], ..Default::default() },
        ]
    }

    #[test]
    fn round_trip() {
        let b = write(&sample());
        assert_eq!(parse(&b).unwrap(), sample());
    }

    #[test]
    fn writer_adds_opaque_endpoints_only_when_no_opacity_stops_are_supplied() {
        let mut implicit = sample().remove(0);
        implicit.opacity.clear();
        let explicit = GrdGradient { opacity: vec![(0.25, 0.875, 0.75)], ..implicit.clone() };
        let mut source = [implicit, explicit];
        let bytes = write(&source);
        let (descriptor, _) = VersionedDescriptor::parse_prefix(&bytes[6..]).unwrap();
        let [Value::Descriptor(implicit), Value::Descriptor(explicit)] = list(&descriptor.descriptor, "GrdL") else {
            panic!("the writer emits both gradients");
        };
        let expected = [(implicit, &[(0, 100.0, 50), (4096, 100.0, 50)][..]), (explicit, &[(1024, 87.5, 75)][..])];
        for (preset, expected) in expected {
            let stops = list(preset.get_object("Grad").unwrap(), "Trns");
            assert_eq!(stops.len(), expected.len());
            for (stop, &(location, opacity, midpoint)) in stops.iter().zip(expected) {
                let Value::Descriptor(stop) = stop else { panic!("a transparency stop is a descriptor") };
                assert_eq!(stop.get("Opct"), Some(&Value::UnitFloat { unit: *b"#Prc", value: opacity }));
                assert_eq!(stop.get("Lctn"), Some(&Value::Integer(location)));
                assert_eq!(stop.get("Mdpn"), Some(&Value::Integer(midpoint)));
            }
        }
        source[0].opacity = vec![(0.0, 1.0, 0.5), (1.0, 1.0, 0.5)];
        assert_eq!(parse(&bytes).unwrap(), source);
    }

    #[test]
    fn hostile_input_errors() {
        assert!(parse(b"").is_err());
        assert!(parse(b"8BGR\0\x03").is_err());
        assert!(parse(b"8BPS\0\x05").is_err());
        let b = write(&sample());
        for cut in 0..b.len() {
            let _ = parse(&b[..cut]);
        }
        for i in 0..b.len() {
            let mut c = b.clone();
            c[i] ^= 0x5a;
            let _ = parse(&c);
        }
        assert!(parse(&write(&[])).is_err());
    }

    #[test]
    fn grouped_gradients_reopen_in_order_and_keep_their_folder_paths() {
        let first = sample().remove(0);
        let mut second = first.clone();
        second.stops[1].color = GrdColor::Rgb([0.0, 0.5, 1.0]);
        let gradients = vec![first.clone(), second, first];
        let folders = vec![vec!["Warm".into(), "Clouds".into()], vec![], vec!["Cool".into()]];
        let encoded = write_with_folders(&gradients, &folders).unwrap();
        let (_, tail) = envelope(&encoded).unwrap();
        assert!(tail.starts_with(b"8BIMphry"), "older readers still see the flat list first");
        assert_eq!(parse(&encoded).unwrap(), gradients);
        assert_eq!(parse_with_folders(&encoded).unwrap(), GrdFile { gradients, folders });
    }

    #[test]
    fn grouped_read_counts_every_slot_but_keeps_only_the_import_limit() {
        let item = Value::Descriptor(Descriptor::new("Grdn").with("Grad", Value::Descriptor(Descriptor::new("Grdn"))));
        let items = vec![item; MAX_GRADIENTS + 1];
        let descriptor = VersionedDescriptor::new(Descriptor::new("null").with("GrdL", Value::List(items))).to_bytes();
        let files = |count| {
            let folders = vec![vec!["Warm".into()]; count];
            let hierarchy = VersionedDescriptor::new(hierarchy_descriptor(&folders)).to_bytes();
            let mut encoded = b"8BGR\0\x05".to_vec();
            encoded.extend_from_slice(&descriptor);
            encoded.extend_from_slice(b"8BIMphry");
            encoded.extend_from_slice(&u32::try_from(hierarchy.len()).unwrap().to_be_bytes());
            encoded.extend_from_slice(&hierarchy);
            encoded
        };

        let grouped = parse_with_folders(&files(MAX_GRADIENTS + 1)).unwrap();
        assert_eq!(grouped.gradients.len(), MAX_GRADIENTS);
        assert_eq!(grouped.folders.len(), grouped.gradients.len());
        assert!(grouped.folders.iter().all(|path| path == &["Warm"]));
        assert!(parse_with_folders(&files(MAX_GRADIENTS)).is_err());
    }

    #[test]
    fn a_folder_name_that_would_lose_its_trailing_nul_is_rejected() {
        let gradients = sample();
        for name in ["\0", "Warm\0"] {
            let folders = vec![vec![name.into()]; gradients.len()];
            assert!(write_with_folders(&gradients, &folders).is_err());
        }
    }

    #[test]
    fn grouped_grd_declares_only_the_descriptor_bytes() {
        let gradients = sample();
        let mut tested_unaligned_length = false;
        for name in ["A", "AB"] {
            let mut folders = vec![Vec::new(); gradients.len()];
            folders[0] = vec![name.into()];
            let encoded = write_with_folders(&gradients, &folders).unwrap();
            let (_, tail) = envelope(&encoded).unwrap();
            let section = tail.strip_prefix(b"8BIMphry").unwrap();
            let (length, body) = section.split_first_chunk::<4>().unwrap();
            let length = u32::from_be_bytes(*length) as usize;
            let (_, descriptor_length) = VersionedDescriptor::parse_prefix(body).unwrap();
            assert_eq!(body.len(), descriptor_length);
            assert_eq!(length, descriptor_length);
            tested_unaligned_length |= !length.is_multiple_of(4);
        }
        assert!(tested_unaligned_length);
    }

    #[test]
    fn a_truncated_folder_section_does_not_change_flat_gradient_reading() {
        let gradients = sample();
        let folders = vec![vec!["Warm".into()]; gradients.len()];
        let mut encoded = write_with_folders(&gradients, &folders).unwrap();
        encoded.pop();
        assert!(parse_with_folders(&encoded).is_err());
        assert_eq!(parse(&encoded).unwrap(), gradients);
        let flat = write_with_folders(&gradients, &[]).unwrap();
        assert!(parse_with_folders(&flat).unwrap().folders.is_empty());
        assert!(write_with_folders(&gradients, &[vec!["A".into()]]).is_err());
    }
}
