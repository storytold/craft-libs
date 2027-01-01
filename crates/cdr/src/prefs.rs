//! The document's preferences, the `pref` chunk (R119): pairs of a key and its value.

/// The key of the setting that shows the fills of open curves.
const OPEN_CURVES: &str = "Display Settings/FillOpenCurve";

/// The setting's value is neither 0 nor 1.
pub(crate) struct UnknownValue;

/// Whether the document shows the fills of open curves; `None` without the setting.
pub(crate) fn open_curves_filled(pref: &[u8]) -> Result<Option<bool>, UnknownValue> {
    let (units, _) = pref.as_chunks::<2>();
    let mut texts = units.split(|unit| *unit == [0, 0]);
    while let (Some(key), Some(value)) = (texts.next(), texts.next()) {
        if is(key, OPEN_CURVES) {
            return if is(value, "1") {
                Ok(Some(true))
            } else if is(value, "0") {
                Ok(Some(false))
            } else {
                Err(UnknownValue)
            };
        }
    }
    Ok(None)
}

/// The `pref` chunk that holds the setting alone.
pub(crate) fn with_open_curves_filled(filled: bool) -> Vec<u8> {
    let value = if filled { "1" } else { "0" };
    [OPEN_CURVES, "\0", value, "\0"].iter().flat_map(|text| text.encode_utf16()).flat_map(u16::to_le_bytes).collect()
}

fn is(units: &[[u8; 2]], text: &str) -> bool {
    units.iter().map(|unit| u16::from_le_bytes(*unit)).eq(text.encode_utf16())
}
