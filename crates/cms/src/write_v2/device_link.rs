//! ICC v2.1 DeviceLink output, using the existing typed, first-input-slowest CLUT.
//!
//! Implements [ICC Profile Format Specification 3.3 (profile version 2.1)](https://archive.color.org/files/icc33.pdf),
//! §§6.3.4.1, 6.5.5, 6.5.10 and 6.5.14. No profile bytes or vendor assets are embedded.

use crate::{Clut, CmsError, invalid_arg};

/// Parameters for a bounded ICC v2.1 RGB-to-RGB DeviceLink profile.
#[non_exhaustive]
pub struct RgbDeviceLink<'a> {
    /// Uniform three-input, three-output CLUT, with 2..=129 points per axis.
    pub table: &'a Clut,
    /// ASCII description, at most 1024 bytes, without NUL.
    pub description: &'a str,
    /// ASCII copyright text, at most 1024 bytes, without NUL; may be empty.
    /// The required `cprt` tag is emitted even when no wording is supplied.
    pub copyright: &'a str,
    /// UTC creation time in ICC field order (year, month, day, hour, minute, second).
    /// The year must be positive and seconds must be in 0..=59 (ICC 3.3 §5.2.1).
    pub date: [u16; 6],
}

impl<'a> RgbDeviceLink<'a> {
    /// Create parameters with empty copyright text and a reproducible timestamp of
    /// 1970-01-01 00:00:00 UTC. Set [`Self::date`] to record the actual creation time.
    pub fn new(table: &'a Clut, description: &'a str) -> Self {
        Self { table, description, copyright: "", date: [1970, 1, 1, 0, 0, 0] }
    }
}

fn reserve(bytes: usize) -> Result<Vec<u8>, CmsError> {
    let mut output = Vec::new();
    output.try_reserve_exact(bytes).map_err(|_| invalid_arg("not enough memory for RGB DeviceLink export"))?;
    Ok(output)
}

/// Encode a deterministic ICC v2.1 RGB DeviceLink with relative-colorimetric intent.
///
/// The `A2B0` tag is a `lut16Type` with identity matrix and two-point identity input/output
/// tables. Values must be finite and normalized; they are rounded to 16 bits. The profile
/// sequence is empty because this is a sampled transform, not a chain of ICC profiles.
/// Only the bounded ASCII metadata is copied; the caller's CLUT is borrowed throughout.
/// Existing matrix/TRC and generalized v4 encoders are unaffected.
pub fn rgb_device_link(params: &RgbDeviceLink<'_>) -> Result<Vec<u8>, CmsError> {
    let [year, month, day, hour, minute, second] = params.date;
    if year == 0
        || chrono::NaiveDate::from_ymd_opt(year.into(), month.into(), day.into())
            .and_then(|date| date.and_hms_opt(hour.into(), minute.into(), second.into()))
            .is_none()
    {
        return Err(invalid_arg("RGB DeviceLink requires a valid UTC creation date and time"));
    }
    let table = params.table;
    let grid = table.grid();
    let size = grid.first().copied().ok_or_else(|| invalid_arg("missing RGB DeviceLink grid"))?;
    let text_valid = |s: &str| s.len() <= 1024 && s.is_ascii() && !s.contains('\0');
    if table.inputs() != 3
        || table.outputs() != 3
        || !(2..=crate::lutfile::MAX_SIZE).contains(&size)
        || grid.iter().any(|n| *n != size)
        || table.data().iter().any(|v| !v.is_finite() || !(0.0..=1.0).contains(v))
        || !text_valid(params.description)
        || !text_valid(params.copyright)
    {
        return Err(invalid_arg("RGB DeviceLink requires a normalized uniform RGB cube and bounded ASCII metadata"));
    }
    let lut_bytes = table.data().len().checked_mul(2).and_then(|n| n.checked_add(76)).ok_or_else(|| invalid_arg("RGB DeviceLink size overflow"))?;
    let mut lut = reserve(lut_bytes)?;
    lut.extend_from_slice(b"mft2\0\0\0\0");
    lut.extend_from_slice(&[3, 3, size as u8, 0]);
    for value in [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0] {
        lut.extend_from_slice(&super::s15f16(value));
    }
    lut.extend_from_slice(&[0, 2, 0, 2]);
    for _ in 0..3 {
        lut.extend_from_slice(&[0, 0, 255, 255]);
    }
    for value in table.data() {
        lut.extend_from_slice(&((*value * 65535.0).round() as u16).to_be_bytes());
    }
    for _ in 0..3 {
        lut.extend_from_slice(&[0, 0, 255, 255]);
    }
    let tags = [
        Some((*b"desc", super::desc_tag(params.description))),
        // ICC 3.3 §6.3.4.1, Table 28 requires copyrightTag; wording remains caller-owned.
        Some((*b"cprt", super::text_tag(params.copyright))),
        Some((*b"pseq", b"pseq\0\0\0\0\0\0\0\0".to_vec())),
        Some((*b"A2B0", lut)),
    ];
    let count = tags.iter().flatten().count();
    let table_end = 132 + count * 12;
    let total = tags
        .iter()
        .flatten()
        .try_fold(table_end, |n, (_, bytes)| n.checked_add((bytes.len() + 3) & !3))
        .ok_or_else(|| invalid_arg("RGB DeviceLink size overflow"))?;
    let total_u32 = u32::try_from(total).map_err(|_| invalid_arg("RGB DeviceLink exceeds ICC size limit"))?;
    let mut output = reserve(total)?;
    output.resize(128, 0);
    let put = |output: &mut Vec<u8>, at: usize, bytes: &[u8]| -> Result<(), CmsError> {
        output.get_mut(at..at + bytes.len()).ok_or(CmsError::Truncated)?.copy_from_slice(bytes);
        Ok(())
    };
    put(&mut output, 0, &total_u32.to_be_bytes())?;
    put(&mut output, 4, b"Crft")?;
    put(&mut output, 8, &[2, 0x10, 0, 0])?;
    put(&mut output, 12, b"linkRGB RGB ")?;
    for (i, value) in params.date.iter().enumerate() {
        put(&mut output, 24 + 2 * i, &value.to_be_bytes())?;
    }
    put(&mut output, 36, b"acsp")?;
    put(&mut output, 64, &1u32.to_be_bytes())?;
    for (i, value) in super::D50_XYZ.iter().enumerate() {
        put(&mut output, 68 + i * 4, &super::s15f16(*value))?;
    }
    put(&mut output, 80, b"Crft")?;
    output.extend_from_slice(&(count as u32).to_be_bytes());
    let mut offset = table_end;
    for (signature, bytes) in tags.iter().flatten() {
        output.extend_from_slice(signature);
        output.extend_from_slice(&(offset as u32).to_be_bytes());
        output.extend_from_slice(&(bytes.len() as u32).to_be_bytes());
        offset += (bytes.len() + 3) & !3;
    }
    for (_, bytes) in tags.iter().flatten() {
        output.extend_from_slice(bytes);
        while !output.len().is_multiple_of(4) {
            output.push(0);
        }
    }
    Ok(output)
}
