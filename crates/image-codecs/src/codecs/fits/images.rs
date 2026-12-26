//! Read individual images without converting measurements to display pixels.
//! FITS Standard 4.0 §§3–5, 7.1 (HDU layout, array keywords and IMAGE).
//! <https://fits.gsfc.nasa.gov/standard40/fits_standard40aa.pdf>

use super::{BLOCK, F, Header, MAX_HDUS, Value, axes, data_len, err, holds_pixels, is_naxis, parse_header, physical_sample};
use crate::{CodecError, Limits};

/// Images in file order. An HDU (header and data unit) number counts *all* units,
/// including the primary header at zero and any intervening tables.
pub struct FitsImages<'a> {
    images: Vec<FitsImage<'a>>,
}

impl<'a> FitsImages<'a> {
    /// Every nonempty image with at least two axes, including ancillary arrays.
    pub fn images(&self) -> &[FitsImage<'a>] {
        &self.images
    }

    /// Look up an unambiguous EXTNAME and EXTVER pair, ignoring ASCII case.
    /// Use [`Self::images`] and the HDU number if the pair occurs more than once.
    pub fn named(&self, name: &str, version: i64) -> Option<&FitsImage<'a>> {
        let mut matches = self.images.iter().filter(|i| i.name.as_deref().is_some_and(|s| s.eq_ignore_ascii_case(name)) && i.version == version);
        let first = matches.next()?;
        matches.next().is_none().then_some(first)
    }

    /// For the SCI/ERR/DQ convention used by Hubble and Webb, find a companion
    /// of a unique SCI image. Require matching version, level and dimensions.
    /// This checks structure only. It does not interpret quality bits or coordinates.
    pub fn companion(&self, version: i64, name: &str) -> Option<&FitsImage<'a>> {
        let science = self.named("SCI", version)?;
        let other = self.named(name, version)?;
        (science.hdu != other.hdu && science.level == other.level && science.axes == other.axes).then_some(other)
    }
}

/// One uncompressed image array. Consult the original cards for exact numeric
/// literals, units and coordinate systems. No primary header cards are inherited.
pub struct FitsImage<'a> {
    /// Zero-based index in the file.
    pub hdu: usize,
    /// EXTNAME, when present.
    pub name: Option<String>,
    /// EXTVER, defaulting to one.
    pub version: i64,
    /// EXTLEVEL, defaulting to one.
    pub level: i64,
    /// Padded FITS header, including END.
    pub header: &'a [u8],
    /// Physical units (BUNIT) if specified.
    pub unit: Option<String>,
    /// Storage type (BITPIX). Negative values indicate IEEE floating point.
    pub bitpix: i64,
    /// Physical multiplier and offset (BSCALE and BZERO).
    pub scaling: (f64, f64),
    /// Integer missing value before scaling.
    pub blank: Option<i64>,
    axes: Vec<u64>,
    data: &'a [u8],
}

impl<'a> FitsImage<'a> {
    /// Axis lengths in FITS order, fastest axis first.
    pub fn axes(&self) -> &[u64] {
        &self.axes
    }

    /// Select a full XY plane with zero-based coordinates for axes 3, 4, …
    /// in that order. Pass an empty slice for a two-dimensional image.
    pub fn plane(&self, coordinates: &[u64]) -> Option<FitsPlane<'a>> {
        let higher = &self.axes[2..];
        if higher.len() != coordinates.len() {
            return None;
        }
        let mut index = 0u64;
        for (&length, &position) in higher.iter().zip(coordinates).rev() {
            if position >= length {
                return None;
            }
            index = index.checked_mul(length)?.checked_add(position)?;
        }
        let len = self.axes[0].checked_mul(self.axes[1])?.checked_mul(self.bitpix.unsigned_abs() / 8)?;
        let start = usize::try_from(index.checked_mul(len)?).ok()?;
        let bytes = self.data.get(start..start.checked_add(usize::try_from(len).ok()?)?)?;
        Some(FitsPlane { bytes, bitpix: self.bitpix, scaling: self.scaling, blank: self.blank })
    }
}

/// A borrowed plane in original file order, with no display stretch or row flip.
pub struct FitsPlane<'a> {
    bytes: &'a [u8],
    bitpix: i64,
    scaling: (f64, f64),
    blank: Option<i64>,
}

impl<'a> FitsPlane<'a> {
    /// Exact big-endian samples, including any blank values and NaN payloads.
    pub fn stored(&self) -> &'a [u8] {
        self.bytes
    }

    /// Scaled measurements in storage order. Integer BLANK and non-finite results
    /// yield None. For integers beyond f64 precision use [`Self::stored`].
    pub fn physical(&self) -> impl ExactSizeIterator<Item = Option<f64>> + '_ {
        self.bytes
            .chunks_exact((self.bitpix.unsigned_abs() / 8) as usize)
            .map(|s| physical_sample(s, self.bitpix, self.scaling.0, self.scaling.1, self.blank).filter(|x| x.is_finite()))
    }
}

fn validate(h: &Header, primary: bool) -> Result<(), CodecError> {
    let first = if primary { "SIMPLE" } else { "XTENSION" };
    if h.index.get(first) != Some(&0) || (primary && !h.logical("SIMPLE")) || (!primary && h.string_value("XTENSION").is_none_or(str::is_empty)) {
        return Err(err(format!("expected {first} at start of HDU")));
    }
    for (i, card) in h.cards.iter().enumerate() {
        if card.hierarch {
            continue;
        }
        let key = card.key.as_str();
        // The flat reader accepts integral-looking floats. Never round a
        // version number or a byte count while indexing scientific arrays.
        let valid = match key {
            "BITPIX" | "PCOUNT" | "GCOUNT" | "BLANK" | "EXTVER" | "EXTLEVEL" => {
                matches!(&card.value, Some(Value::Raw(v)) if v.parse::<i64>().is_ok())
            }
            k if is_naxis(k) => matches!(&card.value, Some(Value::Raw(v)) if v.parse::<u64>().is_ok()),
            "SIMPLE" | "ZIMAGE" | "GROUPS" => matches!(&card.value, Some(Value::Raw(v)) if v == "T" || v == "F"),
            "XTENSION" | "EXTNAME" => {
                // An undefined optional name is absent, unlike a quoted empty name.
                let undefined = key == "EXTNAME" && matches!(&card.value, Some(Value::Raw(v)) if v.is_empty());
                undefined || (!card.malformed_string && matches!(&card.value, Some(Value::Str(_))))
            }
            "BUNIT" => !card.malformed_string,
            "BSCALE" | "BZERO" => h.float(key).is_some(),
            _ => continue,
        };
        if !valid {
            return Err(err(format!("invalid {key}")));
        }
        if h.index.get(key) != Some(&i) {
            return Err(err(format!("duplicate {key}")));
        }
    }
    if h.logical("GROUPS") || h.logical("ZIMAGE") {
        return Err(CodecError::unsupported(F, "random groups and tile-compressed images are not supported"));
    }
    Ok(())
}

/// Index a complete FITS file, retaining borrowed image bytes. For example,
/// `fits_images(bytes, &limits)?.named("SCI", 2)` selects the second science
/// version even when tables separate the two detectors.
///
/// Walk at most 1000 units with at most 1 MiB per header and 16 MiB of headers in total. Apply the supplied
/// limits per stored XY plane. Skip non-image extensions by their declared sizes.
/// Reject incomplete units, random groups and tile compression rather than
/// returning a partial index. A tables-only file yields an empty index.
pub fn fits_images<'a>(bytes: &'a [u8], limits: &Limits) -> Result<FitsImages<'a>, CodecError> {
    let mut images = Vec::new();
    let mut start = 0usize;
    let mut budget = 16usize << 20;
    for hdu in 0..MAX_HDUS {
        let end = bytes.len().min(start.saturating_add(budget.min(1 << 20)));
        let h = parse_header(&bytes[..end], start)?;
        budget = budget.checked_sub(h.data_start - start).ok_or_else(|| CodecError::LimitExceeded("FITS header budget exceeded".into()))?;
        validate(&h, hdu == 0)?;
        let bitpix = h.int("BITPIX").ok_or_else(|| err("missing BITPIX"))?;
        if !matches!(bitpix, 8 | 16 | 32 | 64 | -32 | -64) {
            return Err(err("invalid BITPIX"));
        }
        let image = hdu == 0 || h.string_value("XTENSION") == Some("IMAGE");
        let p = h.int("PCOUNT").unwrap_or(if hdu == 0 { 0 } else { -1 });
        let g = h.int("GCOUNT").unwrap_or(if hdu == 0 { 1 } else { -1 });
        if p < 0 || g < 1 || (image && (p != 0 || g != 1)) {
            return Err(err("invalid or missing PCOUNT/GCOUNT"));
        }
        let ax = axes(&h)?;
        // FITS 4.0 §4.4.1.1: any zero axis makes the image empty, even
        // when a prefix of its dimensions would overflow. Tables may have a heap.
        let bytes_in_unit = if image && ax.contains(&0) { 0 } else { data_len(&h, bitpix)? };
        let size = usize::try_from(bytes_in_unit).map_err(|_| err("data size overflows"))?;
        let padded = size.div_ceil(BLOCK).checked_mul(BLOCK).ok_or_else(|| err("padding overflows"))?;
        let next = h.data_start.checked_add(padded).filter(|&n| n <= bytes.len()).ok_or_else(|| err("truncated HDU"))?;
        if image && holds_pixels(&ax) {
            let width = u32::try_from(ax[0]).map_err(|_| err("width too large"))?;
            let height = u32::try_from(ax[1]).map_err(|_| err("height too large"))?;
            limits.check_bytes(width, height, bitpix.unsigned_abs() / 8)?;
            let blank = h.int("BLANK");
            if let Some(value) = blank
                && (bitpix < 0
                    || (bitpix == 8 && u8::try_from(value).is_err())
                    || (bitpix == 16 && i16::try_from(value).is_err())
                    || (bitpix == 32 && i32::try_from(value).is_err()))
            {
                return Err(err("invalid BLANK for BITPIX"));
            }
            images.push(FitsImage {
                hdu,
                bitpix,
                axes: ax,
                blank,
                header: &bytes[start..h.data_start],
                data: &bytes[h.data_start..h.data_start + size],
                name: h.string_value("EXTNAME").map(str::to_owned),
                version: h.int("EXTVER").unwrap_or(1),
                level: h.int("EXTLEVEL").unwrap_or(1),
                unit: h.string_value("BUNIT").map(str::to_owned),
                scaling: (h.float("BSCALE").unwrap_or(1.0), h.float("BZERO").unwrap_or(0.0)),
            });
        }
        if next == bytes.len() {
            return Ok(FitsImages { images });
        }
        start = next;
    }
    Err(err("too many HDUs"))
}

#[cfg(test)]
mod tests;
