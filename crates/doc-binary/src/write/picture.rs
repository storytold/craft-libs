//! Inline pictures in the Data stream: a `PICF` header ([MS-DOC] §2.9.193) followed by an
//! `OfficeArtInlineSpContainer` ([MS-ODRAW]): the picture-frame shape, its properties (the
//! picture's place in the BLIP store, crop, alt text) and the `OfficeArtFBSE` with the BLIP
//! embedded in it. The character 0x01 in the text points here through `sprmCPicLocation`.
//! Floating pictures ([`super::drawing`]) share the BLIPs and the shape records.

use crate::media::{MAX_SHOWN, MIN_SHOWN};
use md4::Digest;

/// `PICF.cbHeader`.
const CB_HEADER: u16 = 0x44;
/// `MM_SHAPE`: the picture is the OfficeArt shape that follows the header.
const MM_SHAPE: u16 = 0x0064;
/// Largest picture written (bytes of its BLIP): Word's own limit for one picture is far above
/// what the Data stream's 32-bit offsets allow many of.
pub(super) const MAX_PICTURE: usize = 64 << 20;
/// All pictures of a stream together: offsets to them are 32-bit, keep well inside them.
pub(super) const MAX_DATA: usize = 1 << 30;

/// OfficeArt record types and BLIP instances ([MS-ODRAW] §2.2).
pub(super) const SP_CONTAINER: u16 = 0xF004;
pub(super) const FSP: u16 = 0xF00A;
pub(super) const FOPT: u16 = 0xF00B;
pub(super) const FBSE: u16 = 0xF007;
const BLIP_EMF: (u16, u16) = (0xF01A, 0x3D4);
const BLIP_WMF: (u16, u16) = (0xF01B, 0x216);
const BLIP_JPEG: (u16, u16) = (0xF01D, 0x46A);
const BLIP_PNG: (u16, u16) = (0xF01E, 0x6E0);
/// `msosptPictureFrame`.
pub(super) const SPT_PICTURE_FRAME: u16 = 75;

/// The Group Shape Boolean Properties ([MS-ODRAW] §2.3.4.44), and `fHidden` with its use bit.
pub(super) const GROUP_BOOLS: u16 = 0x03BF;
pub(super) const HIDDEN: u32 = 0x0002_0002;

/// The Data stream being built.
#[derive(Default)]
pub(crate) struct Pictures {
    pub(crate) data: Vec<u8>,
}

/// A picture in a form the BLIP store holds, with its `btWin32` type.
pub(super) enum Blip {
    Png(Vec<u8>),
    Jpeg(Vec<u8>),
    /// EMF (true) or WMF metafile bytes.
    Metafile(Vec<u8>, bool),
}

impl Blip {
    /// Sniff `bytes`: PNG and JPEG go in as they are, metafiles compressed, other raster
    /// formats (GIF, BMP, TIFF, WebP) re-encoded as PNG.
    pub(super) fn of(bytes: &[u8]) -> Option<Blip> {
        if bytes.starts_with(b"\x89PNG") {
            return Some(Blip::Png(bytes.to_vec()));
        }
        if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
            return Some(Blip::Jpeg(bytes.to_vec()));
        }
        // EMF: an EMR_HEADER record (type 1) with " EMF" at offset 40.
        if bytes.get(0..4) == Some(&[1, 0, 0, 0]) && bytes.get(40..44) == Some(b" EMF") {
            return Some(Blip::Metafile(bytes.to_vec(), true));
        }
        // WMF: the placeable header's key, or a plain header (type 1 or 2, header size 9).
        if bytes.starts_with(&[0xD7, 0xCD, 0xC6, 0x9A]) || (matches!(bytes.get(0..4), Some([1 | 2, 0, 9, 0]))) {
            // The BLIP holds the metafile without the placeable header.
            let body = if bytes.starts_with(&[0xD7, 0xCD, 0xC6, 0x9A]) { bytes.get(22..)? } else { bytes };
            return Some(Blip::Metafile(body.to_vec(), false));
        }
        // An icon can hold a PNG.
        craft_png::check_palette(bytes).ok()?;
        let img = image::load_from_memory(bytes).ok()?;
        let mut png = Vec::new();
        img.write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).ok()?;
        Some(Blip::Png(png))
    }

    /// `btWin32` ([MS-ODRAW] §2.4.1 MSOBLIPTYPE).
    fn bt(&self) -> u8 {
        match self {
            Blip::Png(_) => 6,
            Blip::Jpeg(_) => 5,
            Blip::Metafile(_, true) => 2,
            Blip::Metafile(_, false) => 3,
        }
    }

    /// The `OfficeArtBlip*` record and its format-defined identifier.
    fn record(&self, w_emu: i32, h_emu: i32) -> (Vec<u8>, [u8; 16]) {
        let (raw, (typ, inst)) = match self {
            Blip::Png(b) => (b, BLIP_PNG),
            Blip::Jpeg(b) => (b, BLIP_JPEG),
            Blip::Metafile(b, emf) => (b, if *emf { BLIP_EMF } else { BLIP_WMF }),
        };
        let id = uid(raw);
        let mut body = id.to_vec();
        match self {
            Blip::Png(b) | Blip::Jpeg(b) => {
                body.push(0xFF); // tag
                body.extend_from_slice(b);
            }
            Blip::Metafile(b, _) => {
                let packed = miniz_oxide::deflate::compress_to_vec_zlib(b, 6);
                // OfficeArtMetafileHeader: cbSize, rcBounds, ptSize (EMUs), cbSave, compression
                // (0 = deflate), filter (0xFE = none).
                body.extend_from_slice(&(b.len() as u32).to_le_bytes());
                for v in [0i32, 0, w_emu / 12_700, h_emu / 12_700] {
                    body.extend_from_slice(&v.to_le_bytes());
                }
                body.extend_from_slice(&w_emu.to_le_bytes());
                body.extend_from_slice(&h_emu.to_le_bytes());
                body.extend_from_slice(&(packed.len() as u32).to_le_bytes());
                body.push(0);
                body.push(0xFE);
                body.extend_from_slice(&packed);
            }
        }
        (rec(0, inst, typ, &body), id)
    }
}

/// MS-ODRAW requires MD4 of the uncompressed BLIP payload, not the original import file.
/// This legacy-format identifier is not authentication or a security integrity check.
fn uid(bytes: &[u8]) -> [u8; 16] {
    md4::Md4::digest(bytes).into() // NOSONAR: MS-ODRAW spec-mandated BLIP UID (non-security format identifier)
}

/// An OfficeArt record: header (version, instance, type, length) then the body.
pub(super) fn rec(ver: u16, inst: u16, typ: u16, body: &[u8]) -> Vec<u8> {
    let mut v = Vec::with_capacity(8 + body.len());
    v.extend_from_slice(&((ver & 0xF) | (inst << 4)).to_le_bytes());
    v.extend_from_slice(&typ.to_le_bytes());
    v.extend_from_slice(&(body.len() as u32).to_le_bytes());
    v.extend_from_slice(body);
    v
}

/// A 16.16 fixed-point number.
pub(super) fn fixed(f: f32) -> u32 {
    ((f * 65_536.0).round() as i32) as u32
}

/// Points as EMUs.
pub(super) fn emu(pt: f32) -> i32 {
    (pt * 12_700.0).round() as i32
}

/// A BLIP ready for the file, with what its `OfficeArtFBSE` says of it.
pub(super) struct StoredBlip {
    bt: u8,
    id: [u8; 16],
    pub(super) record: Vec<u8>,
}

impl StoredBlip {
    /// `goal` is the uncropped picture's size (points).
    pub(super) fn new(blip: &Blip, goal: (f32, f32)) -> StoredBlip {
        let (record, id) = blip.record(emu(goal.0), emu(goal.1));
        StoredBlip { bt: blip.bt(), id, record }
    }

    /// The `OfficeArtFBSE`, with the BLIP in it, or (`delay`) at that offset of the delay stream.
    pub(super) fn fbse(&self, refs: u32, delay: Option<u32>) -> Vec<u8> {
        let mut fbse = vec![self.bt, self.bt];
        // Reuse the BLIP's identifier after PNG conversion/placeable-header removal.
        fbse.extend_from_slice(&self.id);
        fbse.extend_from_slice(&0x00FFu16.to_le_bytes()); // tag
        fbse.extend_from_slice(&(self.record.len() as u32).to_le_bytes());
        fbse.extend_from_slice(&refs.to_le_bytes()); // cRef
        fbse.extend_from_slice(&delay.unwrap_or(0).to_le_bytes()); // foDelay
        fbse.extend_from_slice(&[0, 0, 0, 0]); // unused1, cbName, unused2, unused3
        if delay.is_none() {
            fbse.extend_from_slice(&self.record);
        }
        rec(2, u16::from(self.bt), FBSE, &fbse)
    }
}

/// `crop` (left, top, right, bottom fractions) as the file can hold it.
pub(super) fn crop_fractions(crop: [f32; 4]) -> [f32; 4] {
    crop.map(|c| if c.is_finite() { c.clamp(0.0, 0.99) } else { 0.0 })
}

/// The properties every picture shape has: its crop and its place in the BLIP store (`pib`).
pub(super) fn picture_props([cl, ct, cr, cb]: [f32; 4], pib: u32) -> Vec<(u16, u32)> {
    let crops = [(0x0100u16, ct), (0x0101, cb), (0x0102, cl), (0x0103, cr)];
    let mut props: Vec<(u16, u32)> = crops.iter().filter(|(_, f)| *f > 0.0).map(|&(pid, f)| (pid, fixed(f))).collect();
    props.push((0x4104, pib)); // pib, fBid: an index into the store
    props
}

/// An `OfficeArtFOPT` of `props` and the alternative text, in ascending property order.
pub(super) fn fopt(mut props: Vec<(u16, u32)>, alt: &str) -> Vec<u8> {
    let mut alt_text: Vec<u8> = Vec::new();
    if !alt.is_empty() {
        alt_text = alt.encode_utf16().take(4095).chain(std::iter::once(0)).flat_map(u16::to_le_bytes).collect();
        props.push((0x8381, alt_text.len() as u32)); // wzDescription, complex
    }
    props.sort_by_key(|(opid, _)| opid & 0x3FFF);
    let mut body = property_table(&props);
    body.extend_from_slice(&alt_text);
    rec(3, props.len() as u16, FOPT, &body)
}

/// The fixed entries of an OfficeArt property table.
pub(super) fn property_table(props: &[(u16, u32)]) -> Vec<u8> {
    props.iter().flat_map(|(opid, v)| opid.to_le_bytes().into_iter().chain(v.to_le_bytes())).collect()
}

/// An `OfficeArtFSP`: the shape's type, id and flags.
pub(super) fn fsp(shape_type: u16, spid: u32, flags: u32) -> Vec<u8> {
    let mut body = spid.to_le_bytes().to_vec();
    body.extend_from_slice(&flags.to_le_bytes());
    rec(2, shape_type, FSP, &body)
}

/// One dimension of a picture shown `shown` points long after `cropped` (a fraction of the whole)
/// is cut off: the uncropped goal size in points, and the ratio of the shown size to it in tenths
/// of a percent, which counts the crop ([MS-DOC] §2.9.193 PICMID, `dxaGoal` and `mx`). The goal is
/// worked out from the rounded ratio, so the two multiply back to `shown`; it is at most 22 inches.
fn goal_and_ratio(shown: f32, cropped: f32) -> (f32, u16) {
    let shown = if shown.is_nan() { MIN_SHOWN } else { shown.clamp(MIN_SHOWN, MAX_SHOWN) };
    // The file holds whole twips, and the ratio is taken from those. At the least size the goal and
    // the ratio round up, so the final size is not under it and less than a twip over it. A goal
    // over 22 inches takes the next ratio that brings it under.
    let twips = |pt: f32| (pt * 20.0).round() as u32;
    let shown = twips(shown);
    let kept = ((1.0 - cropped) * 1000.0).round().max(1.0) as u32;
    let kept = kept.max((shown * 1000).div_ceil(twips(MAX_SHOWN)));
    let at_least = shown == twips(MIN_SHOWN);
    let goal = if at_least { (shown * 1000).div_ceil(kept) } else { (shown * 1000 + kept / 2) / kept };
    let least = (twips(MIN_SHOWN) * 1000).div_ceil(goal);
    let ratio = ((shown * 1000 + goal / 2) / goal).max(least);
    (goal as f32 / 20.0, ratio as u16)
}

/// [`goal_and_ratio`] of the width and the height of a picture shown `w` × `h` with `crop`.
pub(super) fn goals_and_ratios(w: f32, h: f32, [cl, ct, cr, cb]: [f32; 4]) -> [(f32, u16); 2] {
    [goal_and_ratio(w, cl + cr), goal_and_ratio(h, ct + cb)]
}

impl Pictures {
    /// Add a picture shown `w` × `h` points with `crop` (left, top, right, bottom fractions):
    /// the offset of its `PICF` in the Data stream, `None` when the picture can't be stored.
    pub(crate) fn add(&mut self, bytes: &[u8], w: f32, h: f32, crop: [f32; 4], alt: &str, hidden: bool) -> Option<u32> {
        if bytes.len() > MAX_PICTURE {
            return None;
        }
        let blip = Blip::of(bytes)?;
        let crop = crop_fractions(crop);
        let [(gw, mx), (gh, my)] = goals_and_ratios(w, h, crop);
        let fbse = StoredBlip::new(&blip, (gw, gh)).fbse(1, None);

        // The shape: an FSP (spid, fHaveAnchor | fHaveSpt) and its properties.
        let mut sp = fsp(SPT_PICTURE_FRAME, 1025, 0x0A00);
        let mut props = picture_props(crop, 1);
        if hidden {
            props.push((GROUP_BOOLS, HIDDEN));
        }
        sp.extend_from_slice(&fopt(props, alt));
        let sp = rec(0xF, 0, SP_CONTAINER, &sp);

        let lcb = usize::from(CB_HEADER) + sp.len() + fbse.len();
        let at = self.data.len();
        if at.checked_add(lcb)? > MAX_DATA {
            return None;
        }
        let mut picf = vec![0u8; usize::from(CB_HEADER)];
        picf[0..4].copy_from_slice(&(lcb as u32).to_le_bytes());
        picf[4..6].copy_from_slice(&CB_HEADER.to_le_bytes());
        picf[6..8].copy_from_slice(&MM_SHAPE.to_le_bytes());
        // PICMID: dxaGoal, dyaGoal, mx, my (1000 = 100 %).
        picf[28..30].copy_from_slice(&super::grpprl::twips(gw).to_le_bytes());
        picf[30..32].copy_from_slice(&super::grpprl::twips(gh).to_le_bytes());
        picf[32..34].copy_from_slice(&mx.to_le_bytes());
        picf[34..36].copy_from_slice(&my.to_le_bytes());
        self.data.extend_from_slice(&picf);
        self.data.extend_from_slice(&sp);
        self.data.extend_from_slice(&fbse);
        u32::try_from(at).ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blip_uid_matches_rfc1320_vectors() {
        assert_eq!(uid(b""), [0x31, 0xd6, 0xcf, 0xe0, 0xd1, 0x6a, 0xe9, 0x31, 0xb7, 0x3c, 0x59, 0xd7, 0xe0, 0xc0, 0x89, 0xc0]);
        assert_eq!(uid(b"abc"), [0xa4, 0x48, 0x01, 0x7a, 0xaf, 0x21, 0xd8, 0x52, 0x5f, 0xc1, 0x0a, 0xe8, 0x7a, 0xa6, 0x72, 0x9d]);
    }

    /// `dxaGoal`, `dyaGoal`, `mx` and `my` of the `PICF` written for a picture.
    fn picmid(w: f32, h: f32, crop: [f32; 4]) -> [i32; 4] {
        let mut pictures = Pictures::default();
        assert_eq!(pictures.add(b"\x89PNGsmall", w, h, crop, "", false), Some(0));
        let word = |at: usize| i32::from(u16::from_le_bytes([pictures.data[at], pictures.data[at + 1]]));
        [word(28), word(30), word(32), word(34)]
    }

    /// [MS-DOC] §2.9.193: `mx` is the final display width over `dxaGoal`, the width before cropping
    /// and scaling. A crop that leaves the picture unscaled has the `mx`
    /// `(dxaGoal - (left-crop + right-crop)) / dxaGoal`.
    #[test]
    fn a_cropped_picture_stores_the_ratio_of_its_final_size() {
        assert_eq!(picmid(144.0, 72.0, [0.0; 4]), [2880, 1440, 1000, 1000]);
        // A quarter off the left and a quarter off the right; a fifth off the bottom.
        assert_eq!(picmid(72.0, 144.0, [0.25, 0.0, 0.25, 0.2]), [2880, 3600, 500, 800]);
        // Two crops that leave 0.5 % of the width.
        assert_eq!(picmid(3.0, 72.0, [0.5, 0.0, 0.495, 0.0]), [12_000, 1440, 5, 1000]);
    }

    /// A final size is 15 to 31680 twips. An infinite size is stored as the greatest, and one that
    /// is not a number as the least.
    #[test]
    fn a_picture_size_is_stored_within_the_limits() {
        assert_eq!(picmid(f32::INFINITY, f32::NAN, [0.0; 4]), [31_680, 15, 1000, 1000]);
        assert_eq!(picmid(f32::NEG_INFINITY, f32::INFINITY, [0.0; 4]), [15, 31_680, 1000, 1000]);
        assert_eq!(picmid(0.8, 0.1, [0.0; 4]), [16, 15, 1000, 1000]);
        for crop in [0.01, 0.333, 0.348, 0.5, 0.9, 0.986] {
            let [goal, _, mx, _] = picmid(0.75, 20.0, [crop, 0.0, 0.0, 0.0]);
            assert!((15_000..15_100).contains(&(goal * mx)), "{crop} cropped: {goal} twips at {mx}");
        }
    }

    /// The final size a file stores is the size shown, also where the ratio has to be rounded and
    /// where the uncropped picture is larger than the 22 inches a goal size goes up to.
    #[test]
    fn the_ratio_and_goal_of_a_cropped_picture_multiply_to_the_size_shown() {
        for (w, crop) in [(500.0, 0.333), (1000.0, 0.125), (500.0, 0.8), (1584.0, 0.5), (3.0, 0.99), (16.6, 0.98951)] {
            let [goal, _, mx, _] = picmid(w, 20.0, [crop, 0.0, 0.0, 0.0]);
            assert!((1..=31_680).contains(&goal), "goal {goal}");
            let shown = goal as f32 * mx as f32 / 1000.0 / 20.0;
            assert!((shown - w).abs() < 0.05, "{w} pt with {crop} cropped shows {shown} pt wide");
        }
    }

    fn check_record_ids(input: &[u8], payload: &[u8]) {
        let mut pictures = Pictures::default();
        assert_eq!(pictures.add(input, 1.0, 1.0, [0.0; 4], "", false), Some(0));
        let bytes = &pictures.data;
        let shape = usize::from(CB_HEADER);
        let shape_len = u32::from_le_bytes(bytes[shape + 4..shape + 8].try_into().unwrap()) as usize;
        let fbse = shape + 8 + shape_len;
        assert_eq!(&bytes[fbse + 2..fbse + 4], &FBSE.to_le_bytes());
        let embedded = fbse + 8 + 36;
        let typ = u16::from_le_bytes(bytes[embedded + 2..embedded + 4].try_into().unwrap());
        let emitted = if typ == BLIP_WMF.0 || typ == BLIP_EMF.0 {
            // Controlled tiny fixtures: skip the UID and 34-byte metafile header.
            miniz_oxide::inflate::decompress_to_vec_zlib(&bytes[embedded + 58..]).unwrap()
        } else {
            assert!(typ == BLIP_PNG.0 || typ == BLIP_JPEG.0);
            bytes[embedded + 25..].to_vec()
        };
        assert_eq!(emitted, payload, "stored image bytes must retain the expected conversion");
        let expected = uid(&emitted);
        assert_eq!(&bytes[fbse + 10..fbse + 26], &expected, "FBSE must identify stored data");
        assert_eq!(&bytes[embedded + 8..embedded + 24], &expected, "BLIP must share the same identifier");
    }

    #[test]
    fn blip_ids_identify_unmodified_payloads() {
        // Tiny format-dispatch fixtures exercise identifier bytes, not image validation.
        let png = b"\x89PNGsmall";
        check_record_ids(png, png);
        let jpeg = b"\xff\xd8\xffsmall";
        check_record_ids(jpeg, jpeg);
        let wmf = [1, 0, 9, 0, 0, 3, 9, 0, 0, 0, 0, 0, 3, 0, 0, 0, 0, 0];
        check_record_ids(&wmf, &wmf);
        let mut emf = vec![0; 44];
        emf[..4].copy_from_slice(&1u32.to_le_bytes());
        emf[40..44].copy_from_slice(b" EMF");
        check_record_ids(&emf, &emf);
    }

    #[test]
    fn blip_ids_exclude_placeable_wmf_header() {
        let wmf = [1, 0, 9, 0, 0, 3, 9, 0, 0, 0, 0, 0, 3, 0, 0, 0, 0, 0];
        let mut placeable = vec![0; 22];
        placeable[..4].copy_from_slice(&[0xd7, 0xcd, 0xc6, 0x9a]);
        placeable.extend_from_slice(&wmf);
        check_record_ids(&placeable, &wmf);
    }

    #[test]
    fn an_icon_holding_a_png_with_a_cut_palette_is_left_out() {
        use craft_png::test_support::{cut_palette_png, ico, indexed_png};
        assert!(matches!(Blip::of(&ico(1, &indexed_png(1, 1, &[10, 20, 30]).unwrap())), Some(Blip::Png(_))));
        assert!(Blip::of(&ico(1, &cut_palette_png(1, 1).unwrap())).is_none());
    }

    #[test]
    fn blip_ids_identify_converted_bmp_payload() {
        let mut bmp = std::io::Cursor::new(Vec::new());
        image::DynamicImage::new_rgb8(1, 1).write_to(&mut bmp, image::ImageFormat::Bmp).unwrap();
        let Blip::Png(encoded) = Blip::of(bmp.get_ref()).unwrap() else { panic!("BMP must become PNG") };
        assert_ne!(bmp.get_ref(), &encoded);
        check_record_ids(bmp.get_ref(), &encoded);
    }
}
