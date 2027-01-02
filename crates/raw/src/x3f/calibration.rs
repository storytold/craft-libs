//! CAMF 4 stores pairs of 12-bit values. CAMF 5 stores byte deltas.
//! After unpacking, both are sequences of self-contained CMb records.
use super::{bad, entropy, short, word};
use crate::{Matrix3, RawError, Result};

const MAX_BYTES: usize = 8 << 20;

fn unpack(s: &[u8]) -> Result<Vec<u8>> {
    let kind = word(s, 8)?;
    if kind == 2 {
        return Ok(Vec::new());
    } // opaque legacy calibration
    let n = word(s, 12)?;
    if !(1..=MAX_BYTES).contains(&n) {
        return Err(RawError::Limit("X3F calibration size"));
    }
    let huff = entropy::table(s.get(28..56).ok_or_else(bad)?)?;
    let len = word(s, 56)?;
    if len > MAX_BYTES * 2 {
        return Err(bad());
    }
    let src = s.get(60..60 + len).ok_or_else(bad)?;
    match kind {
        4 => {
            let (w, h) = (word(s, 20)?, word(s, 24)?);
            let count = w.checked_mul(h).filter(|&m| m > 0 && m <= MAX_BYTES && m <= len * 8).ok_or_else(bad)?;
            if !w.is_multiple_of(2) || count / 2 * 3 < n {
                return Err(bad());
            }
            let vals = entropy::predict(src, &huff, short(s, 16)?, w, h)?;
            let mut data = Vec::with_capacity(count / 2 * 3);
            for &[a, b] in vals.as_chunks::<2>().0 {
                if a > 4095 || b > 4095 {
                    return Err(bad());
                }
                data.extend([(a >> 4) as u8, ((a << 4) | (b >> 8)) as u8, b as u8]);
            }
            data.truncate(n);
            Ok(data)
        }
        5 if n <= len * 8 => entropy::byte_deltas(src, &huff, n),
        _ => Err(bad()),
    }
}

#[derive(Default)]
pub(super) struct Calibration {
    pub active: Option<[usize; 4]>,
    pub black: Option<u16>,
    pub white: Option<[u16; 3]>,
    pub depth: Option<u16>,
    pub digital: Option<[f32; 3]>,
    pub gains: Option<[f32; 3]>,
    pub matrix: Option<Matrix3>,
    pub shield: Option<[usize; 4]>,
}

struct Record<'a> {
    name: &'a str,
    kind: usize,
    data: &'a [u8],
    size: usize,
}
impl Record<'_> {
    fn floats<const N: usize>(&self) -> Result<[f32; N]> {
        if self.kind != 3 || self.size != N {
            return Err(bad());
        }
        let mut out = [0.; N];
        for (j, v) in out.iter_mut().enumerate() {
            *v = f32::from_bits(word(self.data, j * 4)? as u32);
            if !v.is_finite() || v.abs() > 128. {
                return Err(bad());
            }
        }
        Ok(out)
    }
    fn rect(&self) -> Result<[usize; 4]> {
        if self.kind != 1 || self.size != 4 {
            return Err(bad());
        }
        Ok([word(self.data, 0)?, word(self.data, 4)?, word(self.data, 8)?, word(self.data, 12)?])
    }
}

pub(super) fn read(s: &[u8], preset: &str) -> Result<Calibration> {
    let mut cal = Calibration::default();
    let data = unpack(s)?;
    let mut rest = data.as_slice();
    let mut records = Vec::new();
    let mut count = 0;
    while !rest.is_empty() {
        let size = word(rest, 8)?;
        if size < 20 || !rest.starts_with(b"CMb") || count >= 8192 {
            return Err(bad());
        }
        count += 1;
        let block = rest.get(..size).ok_or_else(bad)?;
        rest = &rest[size..];
        if block[3] != b'M' {
            continue;
        }
        // All pointers are block-relative. Confine the name, dimension
        // descriptors and array to their own regions of this record.
        let name_at = word(block, 12)?;
        let desc_at = word(block, 16)?;
        if name_at < 20 {
            return Err(bad());
        }
        let text = block.get(name_at..desc_at).ok_or_else(bad)?;
        let end = text.iter().take(128).position(|&v| v == 0).ok_or_else(bad)?;
        let name = std::str::from_utf8(&text[..end]).map_err(|_| bad())?;
        let desc = &block[desc_at..];
        let kind = word(desc, 0)?;
        let dims = word(desc, 4)?;
        let data_at = word(desc, 8)?;
        if !(1..=4).contains(&dims) || data_at < desc_at + 12 + 12 * dims {
            return Err(bad());
        }
        let mut size = 1usize;
        for j in 0..dims {
            size = size.checked_mul(word(desc, 12 + 12 * j)?).ok_or_else(bad)?
        }
        // Exclude alignment padding. In particular WhiteBalance is a
        // single byte, even when its storage occupies a whole word.
        let stride = match kind {
            5 => 1,
            0 | 6 => 2,
            1..=3 => 4,
            _ => continue,
        };
        let bytes = size.checked_mul(stride).filter(|&n| n != 0).ok_or_else(bad)?;
        let data = block.get(data_at..).and_then(|s| s.get(..bytes)).ok_or_else(bad)?;
        let record = Record { name, kind, data, size };
        match name {
            "ActiveImageArea" => cal.active = Some(record.rect()?),
            "DarkShieldTop" => cal.shield = Some(record.rect()?),
            "DigitalISOGain" => cal.digital = Some(record.floats::<3>()?),
            "RawOffset" if record.kind == 6 && size == 1 => cal.black = Some(short(record.data, 0)?),
            "ImageDepth" if record.kind == 6 && size == 1 => cal.depth = Some(short(record.data, 0)?),
            "RawSaturationLevel" if record.kind == 0 && size == 3 => {
                cal.white = Some([short(record.data, 0)?, short(record.data, 2)?, short(record.data, 4)?])
            }
            _ => {}
        }
        records.push(record);
    }
    // The WB selector in CAMF 5 is numeric. Only the automatic setting
    // has been verified. Older files name the preset in the header.
    let auto = records.iter().any(|r| r.name == "WhiteBalance" && r.kind == 5 && r.data == [1]);
    let key = match preset {
        "Daylight" => "Sunlight",
        "" if auto => "Auto",
        other => other,
    };
    if !key.is_empty() {
        let gains = format!("{key}WBGain");
        let matrix = format!("{key}CCMatrix");
        for r in records {
            let name = r.name.rsplit('_').next().unwrap_or_default();
            if name == gains {
                let v = r.floats::<3>()?;
                let digital = cal.digital.unwrap_or([1.; 3]);
                let gains: [f32; 3] = std::array::from_fn(|i| v[i] * digital[i]);
                if gains.iter().all(|&x| (0.001..=256.).contains(&x)) {
                    cal.gains = Some(gains.map(|x| x / gains[1]));
                }
            } else if name == matrix {
                let v = r.floats::<9>()?;
                cal.matrix = Some(std::array::from_fn(|i| std::array::from_fn(|j| f64::from(v[3 * i + j]))));
            }
        }
    }
    Ok(cal)
}
