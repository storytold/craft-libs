//! The Voyager Saturn VGISS raw products have one main label, two binary
//! records, 800 prefixed rows and a continuation label. The detached IMAGE
//! pointer on some volumes counts only the main label. Accept that particular
//! discrepancy only when the independent header, product, extents and all
//! row counters agree. See VGISS_0004 DOCUMENT/VICAR.ASC.TXT (NLB and EOL).

use super::{CodecError, Fields, invalid, number, required};

pub(super) fn range(first: usize, last: usize) -> Result<std::ops::Range<usize>, CodecError> {
    match (first, last) {
        (0, 0) => Ok(0..0),
        (1..=800, 1..=800) if first <= last => Ok(first - 1..last),
        _ => Err(invalid("invalid Voyager sample range")),
    }
}

pub(super) fn check(fields: &Fields<'_>, name: &str, file: &[u8], declared: u64) -> Result<Vec<std::ops::Range<usize>>, CodecError> {
    let bad = || invalid("inconsistent Voyager ISS raw image");
    let id = required(fields, "IMAGE_NUMBER")?;
    let (clock, frac) = id.split_once('.').ok_or_else(bad)?;
    let camera = match required(fields, "SPACECRAFT_ID")? {
        "VG1" => 1,
        "VG2" => 2,
        _ => return Err(bad()),
    };
    let product = |key: &str| -> Result<&str, CodecError> {
        let s = required(fields, key)?.trim_matches('"');
        Ok(s.strip_suffix(".V1").unwrap_or(s))
    };
    if clock.len() != 5
        || frac.len() != 2
        || !clock.bytes().chain(frac.bytes()).all(|c| c.is_ascii_digit())
        || name != format!("C{clock}{frac}_RAW.IMG")
        || product("PRODUCT_ID")? != name
        || product("SOURCE_PRODUCT_ID")? != format!("C{clock}{frac}.IMQ")
        || required(fields, "DATA_SET_ID")?.trim_matches('"') != "VG1/VG2-S-ISS-2/3/4/6-PROCESSED-V1.0"
        || required(fields, "PRODUCT_TYPE")? != "DECOMPRESSED_RAW_IMAGE"
        || required(fields, "SAMPLE_TYPE")? != "UNSIGNED_INTEGER"
        || required(fields, "SAMPLE_BIT_MASK")? != "11111111"
        || required(fields, "VICAR_TYPE")? != "VICAR"
        || required(fields, "EXTENSION_TYPE")? != "VICAR"
        || !matches!(declared, 1024 | 3072)
        || file.len() != 804 * 1024
    {
        return Err(bad());
    }
    for (key, n) in [
        ("RECORD_BYTES", 1024),
        ("FILE_RECORDS", 804),
        ("LINES", 800),
        ("LINE_SAMPLES", 800),
        ("LINE_PREFIX_BYTES", 224),
        ("SAMPLE_BITS", 8),
        ("VICAR_BYTES", 1024),
        ("EXTENSION_BYTES", 1024),
        ("VICAR_RECORDS", 1),
        ("EXTENSION_RECORDS", 1),
    ] {
        if number(fields, key)? != n {
            return Err(bad());
        }
    }
    crate::pds_vicar::check(&file[..1024], 800, 800, 1, None, None, (224, 2))?;
    let first = std::str::from_utf8(&file[..1024]).map_err(|_| bad())?;
    let system = first.split_once("TASK=").ok_or_else(bad)?.0;
    if !system.split_ascii_whitespace().any(|s| s == "EOL=1")
        || !first.contains(&format!("LAB02='VGR-{camera}   FDS {id} "))
        || !file[803 * 1024..].starts_with(b"LBLSIZE=1024 ")
    {
        return Err(bad());
    }
    let mut ranges = Vec::with_capacity(800);
    for (i, row) in file[3072..803 * 1024].as_chunks::<1024>().0.iter().enumerate() {
        if usize::from(u16::from_le_bytes([row[120], row[121]])) != i + 1 {
            return Err(bad());
        }
        let word = |i: usize| usize::from(u16::from_le_bytes([row[i], row[i + 1]]));
        ranges.push(range(word(220), word(222))?);
    }
    Ok(ranges)
}
