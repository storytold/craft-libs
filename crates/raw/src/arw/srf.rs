//! Four-colour Sony SRF. See docs/sony-srf.md for the file measurements.
//! The preview at the end of the maker note indexes the directory key.
//! The directory gives separate keys for the nested settings and mosaic.
use crate::sr2::xor_srf;
use crate::{BlackLevel, Camera, ColorData, Limits, Mode, OpcodeLists, Orientation, RawData, RawError, RawFormat, RawImage, Rect, Result};
use craft_tiff::ByteOrder::{Big, Little};
use craft_tiff::{
    Ifd, Tiff,
    tags::{self as t, photometric},
};
use rayon::prelude::*;

// This RGBE readout has masked columns 0..5 and 3293..3360. Other
// SRF sensors need their own filter layout and active bounds verified.
const W: usize = 3360;
const H: usize = 2460;
const BYTES: usize = W * H * 2;
const PREVIEW: usize = BYTES / 25;
const WHITE: u16 = 16368;

pub(super) fn matches(root: &Ifd) -> bool {
    root.u16(t::PHOTOMETRIC) == Some(photometric::RGB)
        && root.u16(t::COMPRESSION) == Some(1)
        && !root.contains(t::STRIP_OFFSETS)
        && root.u32(t::IMAGE_WIDTH) == Some(W as u32)
        && root.u32(t::IMAGE_LENGTH) == Some(H as u32)
        && root.u32(t::STRIP_BYTE_COUNTS) == Some(BYTES as u32)
        && root.u16(t::SAMPLES_PER_PIXEL) == Some(3)
        && root.u64s(t::BITS_PER_SAMPLE).as_deref() == Some(&[14; 3])
}

struct Settings {
    key: u32,
    black: [u16; 4],
    matrix: [[i32; 4]; 3],
    wb: [f32; 3],
}

// Classic little-endian IFD, including its trailing next-directory pointer.
fn entries(dir: &[u8]) -> Option<&[[u8; 12]]> {
    let count = usize::from(Little.read_u16(dir, 0)?);
    let end = 2 + count * 12;
    dir.get(..end + 4)?;
    Some(dir[2..end].as_chunks::<12>().0)
}

fn field(dir: &[u8], tag: u16) -> Option<&[u8; 12]> {
    let mut matches = entries(dir)?.iter().filter(|e| Little.read_u16(*e, 0) == Some(tag));
    let first = matches.next()?;
    matches.next().is_none().then_some(first)
}

fn long(dir: &[u8], tag: u16) -> Option<usize> {
    let entry = field(dir, tag)?;
    (Little.read_u16(entry, 2) == Some(4) && Little.read_u32(entry, 4) == Some(1)).then_some(())?;
    Some(Little.read_u32(entry, 8)? as usize)
}

// Tag 3 gives no length. In each measured directory the settings immediately
// follow its next-IFD pointer and end at the first out-of-line SHORT array.
// A shifted pointer can otherwise read plausible gains from the lookup tables.
fn settings_payload(dir: &[u8], origin: usize, preview: usize) -> Option<&[u8]> {
    let end = 2 + entries(dir)?.len() * 12;
    let start = long(dir, 3)?.checked_sub(origin)?;
    if start != end + 4 {
        return None;
    }
    let next = (Little.read_u32(dir, end)? as usize).checked_sub(origin)?;
    let table = field(dir, 0x20)?;
    let count = Little.read_u32(table, 4)? as usize;
    let offset = (Little.read_u32(table, 8)? as usize).checked_sub(origin)?;
    if Little.read_u16(table, 2)? != 3 || count <= 2 || offset.checked_add(count.checked_mul(2)?)? > next || next > preview {
        return None;
    }
    dir.get(start..offset)
}

fn settings(note: &[u8], base: usize) -> Option<Settings> {
    // All directory pointers are absolute. Only the metadata prefix needs
    // decrypting, regardless of the size of the raw image.
    let end = base.checked_add(note.len())?;
    let split = note.len().checked_sub(PREVIEW)?;
    let thumb = note.get(split..)?;
    let outer = (Little.read_u32(note, 14)? as usize).checked_sub(base)?;
    if Little.read_u16(note, 0)? != 1 || long(note, 3)? != 1 << 24 || !(18..=split).contains(&outer) || split > 65536 {
        return None;
    }
    let key = Big.read_u32(thumb, usize::from(*thumb.first()?) * 4)?;
    let mut header = note.get(outer..split)?.to_vec();
    xor_srf(&mut header, key);
    if Little.read_u16(&header, 0)? != 2 {
        return None;
    }
    let settings_key = long(&header, 0)? as u32;
    let key = long(&header, 1)? as u32;
    let inner = (Little.read_u32(&header, 26)? as usize).checked_sub(base + outer)?;
    if inner < 30 {
        return None;
    }
    let dir = header.get_mut(inner..)?;
    xor_srf(dir, settings_key);
    let origin = base + outer + inner;
    if long(dir, 4)? != end || long(dir, 5)? != BYTES {
        return None;
    }
    let preview = long(dir, 2)?.checked_sub(origin)?;
    let small = dir.get(preview..)?;
    if long(small, t::IMAGE_WIDTH)? != W / 5
        || long(small, t::IMAGE_LENGTH)? != H / 5
        || long(small, t::STRIP_OFFSETS)? != base + split
        || long(small, t::STRIP_BYTE_COUNTS)? != PREVIEW
    {
        return None;
    }
    // The settings payload, unlike the directory, uses big-endian words.
    let data = settings_payload(dir, origin, preview)?;
    let mut black = [0; 4];
    for (i, b) in black.iter_mut().enumerate() {
        *b = Big.read_u16(data, 520 + 2 * i)?;
        if *b >= WHITE / 4 {
            return None;
        }
    }
    let mut matrix = [[0; 4]; 3];
    for (i, v) in matrix.iter_mut().flatten().enumerate() {
        let word = Big.read_u16(data, 1588 + 2 * i)?;
        if word >= 32768 {
            return None;
        }
        *v = i32::from(((word << 1) as i16) >> 1);
    }
    let [r, g, b] = [Big.read_u16(data, 1612)?, Big.read_u16(data, 1614)?, Big.read_u16(data, 1616)?];
    let wb = [f32::from(r) / f32::from(g), 1.0, f32::from(b) / f32::from(g)];
    if matrix.iter().any(|row| row.iter().all(|v| *v == 0)) || !wb.iter().all(|v| (0.1..10.0).contains(v)) {
        return None;
    }
    Some(Settings { key, black, matrix, wb })
}

fn rgb(src: &[u8], settings: &Settings) -> Result<Vec<u16>> {
    let mut sensor = src.to_vec();
    xor_srf(&mut sensor, settings.key);
    let words = sensor.as_chunks::<2>().0;
    if words.iter().any(|b| b[0] >= 64) {
        return Err(RawError::Corrupt("Sony SRF samples exceed 14 bits".into()));
    }
    Ok(convert(words, W, H, settings))
}

// The caller checks the fixed, even readout dimensions and sensor byte count.
fn convert(words: &[[u8; 2]], w: usize, h: usize, settings: &Settings) -> Vec<u16> {
    let mut out = vec![0; w * h * 3];
    out.par_chunks_mut(w * 3).enumerate().for_each(|(y, row)| {
        for (x, pixel) in row.as_chunks_mut::<3>().0.iter_mut().enumerate() {
            // Bilinear taps on the source grid, reflecting at the edges.
            let taps = |p: usize, phase: usize, n: usize| {
                if p % 2 == phase { (p, p) } else { (p.abs_diff(1), (p + 1).min(n - 2 + phase)) }
            };
            // Stored E R / B G, matrix columns R G B E.
            let values = [1, 3, 2, 0].map(|phase| {
                let (left, right) = taps(x, phase % 2, w);
                let (top, bottom) = taps(y, phase / 2, h);
                let at = |i, j| i64::from(u16::from_be_bytes(words[j * w + i]));
                at(left, top) + at(right, top) + at(left, bottom) + at(right, bottom) - 4 * i64::from(settings.black[phase])
            });
            for (channel, coeff) in pixel.iter_mut().zip(settings.matrix) {
                let sum: i64 = values.iter().zip(coeff).map(|(s, c)| s * i64::from(c)).sum();
                *channel = ((sum + 2048) >> 12).clamp(0, 65535) as u16;
            }
        }
    });
    out
}

pub(super) fn decode(bytes: &[u8], tiff: &Tiff, root: &Ifd, mode: Mode, limits: &Limits) -> Result<RawImage> {
    if W * H * 3 > limits.samples() {
        return Err(RawError::Limit("Sony SRF image too large"));
    }
    let bad = || RawError::Corrupt("invalid Sony SRF directory or sample extent".into());
    let entry = tiff.exif().and_then(|e| e.get(t::MAKER_NOTE)).ok_or_else(bad)?;
    let note = entry.value.as_bytes().ok_or_else(bad)?;
    let base = usize::try_from(entry.offset).map_err(|_| bad())?;
    let settings = settings(note, base).ok_or_else(bad)?;
    let src = bytes.get(base..).and_then(|b| b.get(note.len()..)).and_then(|b| b.get(..BYTES)).ok_or_else(bad)?;
    let data = if mode == Mode::Header { Vec::new() } else { rgb(src, &settings)? };
    let img = RawImage {
        format: RawFormat::Arw,
        width: W,
        height: H,
        cpp: 3,
        data: RawData::U16(data),
        cfa: None,
        bits: 14,
        black: BlackLevel::uniform(0.0),
        white: vec![f32::from(WHITE) - settings.black.iter().map(|&x| f32::from(x)).sum::<f32>() / 4.0],
        active_area: Rect::new(6, 0, 3286, H),
        crop: Rect::new(10, 6, 3264, 2448),
        orientation: Orientation::from_exif(root.u16(t::ORIENTATION).unwrap_or(1)),
        color: ColorData::default(),
        wb_multipliers: Some(settings.wb),
        linearized: true,
        linearization_table: None,
        pixel_aspect: 1.0,
        opcodes: OpcodeLists::default(),
        camera: Camera::from_ifd0(root),
        cinema: Default::default(),
        lens_metadata: Default::default(),
        level_sources: crate::LevelSources { black: crate::LevelSource::Metadata, white: crate::LevelSource::Fallback },
        notices: Default::default(),
    };
    img.validate_for(mode)?;
    Ok(img)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn directory(bytes: &mut [u8], values: &[(u16, usize)], next: usize) {
        bytes[..2].copy_from_slice(&(values.len() as u16).to_le_bytes());
        let mut i = 2;
        for &(tag, value) in values {
            bytes[i..i + 2].copy_from_slice(&tag.to_le_bytes());
            bytes[i + 2..i + 6].copy_from_slice(&[4, 0, 1, 0]);
            bytes[i + 8..i + 12].copy_from_slice(&(value as u32).to_le_bytes());
            i += 12;
        }
        bytes[i..i + 4].copy_from_slice(&(next as u32).to_le_bytes());
    }

    fn fixture(base: usize, key: u32) -> Vec<u8> {
        let split = 4096;
        let mut note = vec![0; split + PREVIEW];
        directory(&mut note, &[(3, 1 << 24)], base + 32);
        directory(&mut note[32..], &[(0, 17), (1, 42)], base + 80);
        directory(&mut note[80..], &[(2, base + 3900), (3, base + 146), (4, base + split + PREVIEW), (5, BYTES), (32, base + 2380)], base + 3900);
        // The first array after the settings is a SHORT table.
        note[132..134].copy_from_slice(&3u16.to_le_bytes());
        note[134..138].copy_from_slice(&96u32.to_le_bytes());
        directory(&mut note[3900..], &[(256, W / 5), (257, H / 5), (273, base + split), (279, PREVIEW)], 0);
        let data = &mut note[146..];
        for (idx, word) in [1024u16, 0, 0, 0, 0, 1536, 0, 32256, 0, 0, 1024, 0, 512, 256, 384].into_iter().enumerate() {
            data[1588 + idx * 2..1590 + idx * 2].copy_from_slice(&word.to_be_bytes());
        }
        xor_srf(&mut note[80..split], 17);
        xor_srf(&mut note[32..split], key);
        note[split] = 7;
        note[split + 28..split + 32].copy_from_slice(&key.to_be_bytes());
        note
    }

    #[test]
    fn follows_nested_keys_and_absolute_pointers() {
        for (base, key) in [(512, 11), (0x18000, 0xaabbccdd)] {
            let note = fixture(base, key);
            let meta = settings(&note, base).unwrap();
            assert_eq!(meta.key, 42);
            assert_eq!(meta.matrix[1], [0, 1536, 0, -512]);
            assert_eq!(meta.wb, [2., 1., 1.5]);
            assert!(settings(&note, base + 4).is_none());
        }
    }

    #[test]
    fn malformed_directories_are_not_sensor_data() {
        let note = fixture(500, 20);
        for n in [0, 14, PREVIEW, PREVIEW + 1, note.len() - 1] {
            assert!(settings(&note[..n], 500).is_none());
        }
        // Entry count, outer pointer, inner key, inner pointer, length, WB and key selector.
        for at in [0, 14, 42, 58, 80 + 46, 146 + 1614, note.len() - PREVIEW] {
            let mut changed = note.clone();
            changed[at] ^= 0xff;
            assert!(settings(&changed, 500).is_none(), "{at}");
        }
        assert!(settings(&note, usize::MAX).is_none());
    }

    #[test]
    fn required_fields_must_be_unique_and_have_a_complete_ifd() {
        let mut dir = [0; 30];
        directory(&mut dir, &[(3, 17), (3, 42)], 0);
        assert_eq!(long(&dir, 3), None);
        directory(&mut dir, &[(3, 17), (4, 42)], 0);
        assert_eq!(long(&dir[..29], 3), None);
        assert_eq!(long(&dir, 3), Some(17));
    }

    #[test]
    fn settings_cannot_spill_into_the_following_table() {
        let mut note = fixture(512, 11);
        let split = note.len() - PREVIEW;
        xor_srf(&mut note[32..split], 11);
        xor_srf(&mut note[80..split], 17);
        // Move the pointer by 1024 bytes. Table entries at the shifted
        // matrix and gain positions also pass the numerical checks.
        note[80 + 23] ^= 4;
        for (i, word) in (66u16..81).enumerate() {
            let at = 146 + 1024 + 1588 + 2 * i;
            note[at..at + 2].copy_from_slice(&word.to_be_bytes());
        }
        xor_srf(&mut note[80..split], 17);
        xor_srf(&mut note[32..split], 11);
        assert!(settings(&note, 512).is_none());
    }

    #[test]
    fn truncated_records_and_conflicting_preview_geometry_are_rejected() {
        for (pos, original, value) in [
            (80 + 58, 512 + 2380, 512 + 146 + 1617), // table overlaps gains
            (80 + 62, 512 + 3900, 512 + 146 + 1617), // next IFD overlaps gains
            (80 + 54, 96, u32::MAX as usize),        // oversized table
            (3900 + 10, W / 5, W / 5 + 1),
            (3900 + 22, H / 5, H / 5 - 1),
        ] {
            let mut note = fixture(512, 11);
            // XOR a difference into a doubly encrypted field.
            for (v, delta) in note[pos..].iter_mut().zip(((original ^ value) as u32).to_le_bytes()) {
                *v ^= delta;
            }
            assert!(settings(&note, 512).is_none(), "offset {pos}");
        }
    }

    #[test]
    fn four_planes_are_interpolated_before_signed_colour_conversion() {
        let mut meta = settings(&fixture(512, 11), 512).unwrap();
        meta.black = [10; 4];
        let words = [110u16, 310, 110, 510, 610, 210, 610, 210, 110, 310, 110, 510, 610, 210, 610, 210].map(u16::to_be_bytes);
        let out = convert(&words, 4, 4, &meta);
        for row in out.chunks(12) {
            assert_eq!(row, [300, 250, 600, 300, 250, 600, 400, 250, 600, 500, 250, 600]);
        }
    }

    #[test]
    #[ignore = "requires CRAFT_RAW_SRF_FILE (raw.pixls.us 1351)"]
    fn paired_srf() {
        let file = std::fs::read(std::env::var_os("CRAFT_RAW_SRF_FILE").unwrap()).unwrap();
        let header = crate::probe_info(&file).unwrap();
        let frame = crate::decode(&file).unwrap();
        assert_eq!(header, frame.info());
        assert_eq!(header.developed_size(), (3264, 2448));
        assert_eq!(header.wb_multipliers, Some([539. / 256., 1., 528. / 256.]));
        assert_eq!(frame.white_at(0), 15876.);
        use sha2::{Digest, Sha256};
        let RawData::U16(rgb) = frame.data else { panic!("integer SRF") };
        let mut hash = Sha256::new();
        for row in rgb.chunks(W * 3) {
            hash.update(row.iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<_>>());
        }
        assert_eq!(format!("{:x}", hash.finalize()), "a724fc7f949e9e5160cb9a3bc891ee53519b2f3e3435e46310a0abf22da0db7a");
        let short = &file[..file.len() - 1];
        assert!(crate::probe_info(short).is_err());
        assert!(crate::decode(short).is_err());
        assert!(crate::decode_with(&file, &Limits { max_samples: W * H * 3 - 1, ..Default::default() }).is_err());
    }
}
