//! Windows device input and CADCraft's Linux fallback both receive HID reports.
//! Report layout from the CADCraft SpaceMouse reader (MIT OR Apache-2.0).

/// A decoded multi-axis controller packet, before normalization.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Report {
    /// Mask 1 = translation, 2 = rotation, 3 = a combined six-axis report.
    Axes { values: [i16; 6], mask: u8 },
    /// The pressed buttons, bit 0 being button 1.
    Buttons(u32),
}

/// Buttons a device can report: four payload bytes of the button report.
const BUTTON_BYTES: usize = 4;

/// hidapi includes the report ID. A legacy motion report has six payload bytes; combined
/// report 1 has twelve. Windows may pad the short button report to the input-report size.
/// The button report is a little-endian bit field of one byte (SpaceNavigator) or more (the
/// SpaceMouse Pro has 15 buttons); the first four payload bytes are read, so at most 32 buttons.
pub fn decode(bytes: &[u8]) -> Option<Report> {
    let (&id, payload) = bytes.split_first()?;
    if id == 3 {
        if payload.is_empty() {
            return None;
        }
        let mut mask = 0_u32;
        for (shift, byte) in payload.iter().take(BUTTON_BYTES).enumerate() {
            mask |= u32::from(*byte) << (8 * shift);
        }
        return Some(Report::Buttons(mask));
    }
    let (mask, offset, count) = match id {
        1 if payload.len() >= 12 => (3, 0, 6),
        1 if payload.len() >= 6 => (1, 0, 3),
        2 if payload.len() >= 6 => (2, 3, 3),
        _ => return None,
    };
    let mut values = [0; 6];
    for (out, pair) in values.iter_mut().skip(offset).take(count).zip(payload.as_chunks::<2>().0.iter()) {
        *out = i16::from_le_bytes([*pair.first()?, *pair.get(1)?]);
    }
    Some(Report::Axes { values, mask })
}
