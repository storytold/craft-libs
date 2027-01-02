//! What a driver's private part of a DEVMODE is, and how two of them compare. The tests are in `src/tests/driver_settings.rs`.

/// What became of the private settings of the DEVMODE `input` in the DEVMODE `output`.
pub(super) fn compare(input: &[u8], output: &[u8]) -> Result<&'static str, &'static str> {
    let before = private_part(input).ok_or("invalid input DEVMODE")?;
    let after = private_part(output).ok_or("invalid returned DEVMODE")?;
    Ok(match (before, after) {
        ([], _) => "no-input-private-settings",
        (_, []) => "removed",
        _ if before == after => "unchanged",
        _ => "changed",
    })
}

fn private_part(bytes: &[u8]) -> Option<&[u8]> {
    // DEVMODEW.dmSize and dmDriverExtra follow the device name and version fields.
    let [a, b, c, d] = *bytes.get(68..72)? else { return None };
    let public = usize::from(u16::from_le_bytes([a, b]));
    let extra = usize::from(u16::from_le_bytes([c, d]));
    // rgb::DevMode accepts public layouts of at least 76 bytes.
    if public < 76 {
        return None;
    }
    bytes.get(public..public.checked_add(extra)?)
}
