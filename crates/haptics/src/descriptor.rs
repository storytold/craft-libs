//! The platform-independent half: reading a HID report descriptor for a Simple Haptic
//! Controller (Haptics page 0x0E), decoding its Waveform List feature report and building the
//! output report that plays a waveform.
//!
//! References:
//!  - HID Usage Tables, Haptics page (0x0E)
//!  - <https://learn.microsoft.com/en-us/windows-hardware/design/component-guidelines/input-haptics-implementation-guide>
//!
//! The descriptor comes from a device, so it is treated as hostile: every read is
//! bounds checked and every field size is capped.

use std::collections::HashMap;

pub const HAPTICS_USAGE_PAGE: u16 = 0x0E;
pub const SIMPLE_HAPTIC_CONTROLLER_USAGE: u16 = 0x01;
/// The page whose usages number a list's entries.
const ORDINAL_USAGE_PAGE: u16 = 0x0A;

const USAGE_WAVEFORM_LIST: u16 = 0x10;
const USAGE_DURATION_LIST: u16 = 0x11;
const USAGE_MANUAL_TRIGGER: u16 = 0x21;
const USAGE_INTENSITY: u16 = 0x23;
const USAGE_REPEAT_COUNT: u16 = 0x24;
const USAGE_RETRIGGER_PERIOD: u16 = 0x25;
const USAGE_WAVEFORM_CUTOFF_TIME: u16 = 0x28;

/// Ordinals 1 and 2 are implicitly None and Stop, so a list starts at 3 unless its usages say otherwise.
const FIRST_WAVEFORM_ORDINAL: u32 = 3;
/// The implicit ordinal that stops whatever the device is playing.
const STOP_ORDINAL: u32 = 2;
/// Waveform usages below this are None (0x1001) and Stop (0x1002).
const FIRST_REAL_WAVEFORM: u32 = 0x1003;
/// Upper end of the standard and vendor waveform range on the Haptics page.
const LAST_REAL_WAVEFORM: u32 = 0x2FFF;

/// Fields wider than this are not something we know how to fill.
const MAX_FIELD_BITS: u32 = 32;
/// HID reports over full-speed USB and Bluetooth are far below this.
const MAX_REPORT_BITS: u32 = 8 * 512;
/// Stops pathological descriptors from growing our state.
const MAX_COLLECTION_DEPTH: usize = 32;
/// The deepest Push nesting honoured before the descriptor is rejected.
const MAX_GLOBAL_STACK: usize = 32;
const MAX_LOCAL_USAGES: usize = 256;

/// Where a value lives inside a report, in bits after the report ID byte.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct BitField {
    pub offset: u32,
    pub size: u32,
}

/// Everything needed to fire a waveform on one Simple Haptic Controller.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct HapticsLayout {
    /// Output report that carries Manual Trigger.
    pub trigger_report_id: u8,
    /// Total size of that output report, in bits, without the report ID.
    pub trigger_report_bits: u32,
    pub trigger: BitField,
    pub intensity: Option<BitField>,
    pub intensity_max: i64,
    /// Repeats after the first playback, up to `repeat_max`.
    pub repeat: Option<BitField>,
    pub repeat_max: i64,
    /// Milliseconds from one trigger's start to the next, up to `retrigger_max`.
    pub retrigger: Option<BitField>,
    pub retrigger_max: i64,
    /// Milliseconds a trigger may play in all, repeats included, from `cutoff_min` to `cutoff_max`.
    pub cutoff: Option<BitField>,
    pub cutoff_min: i64,
    pub cutoff_max: i64,
    /// Feature report that carries the Waveform List.
    pub waveform_report_id: u8,
    /// The ordinal of the first Waveform List field, usually 3.
    pub waveform_first: u32,
    /// One field per ordinal, starting at `waveform_first`.
    pub waveform_fields: Vec<BitField>,
    /// Feature report that carries the Duration List, when the device has one.
    pub duration_report_id: u8,
    /// The ordinal of the first Duration List field, usually 3.
    pub duration_first: u32,
    /// Each waveform's length in milliseconds, one field per ordinal, like the Waveform List.
    pub duration_fields: Vec<BitField>,
    /// Bytes a feature report read needs: the longest feature report, plus its report ID.
    pub feature_report_bytes: usize,
}

/// One trigger of a waveform, as the output report carries it.
#[derive(Copy, Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct Trigger {
    pub ordinal: u32,
    /// 0..=1 of the device's maximum intensity.
    pub strength: f64,
    /// Repeats after the first playback, for a device that repeats by itself.
    pub repeats: u32,
    /// Milliseconds from one playback's start to the next; zero means the waveform's own length.
    pub period_ms: u32,
    /// The waveform's own length in milliseconds, as the device reports it; zero when unknown.
    pub length_ms: u32,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
struct Usage {
    page: u16,
    id: u16,
}

#[derive(Clone, Default)]
struct GlobalState {
    usage_page: u16,
    logical_min: i64,
    /// The Logical Maximum as the item's bytes read signed and unsigned; see [`GlobalState::logical_max`].
    signed_max: i64,
    unsigned_max: i64,
    report_size: u32,
    report_count: u32,
    report_id: u8,
}

impl GlobalState {
    /// The Logical Maximum is a signed value only when the Logical Minimum is negative, so `15 00 25 FF`
    /// is 0..=255.
    fn logical_max(&self) -> i64 {
        if self.logical_min < 0 { self.signed_max } else { self.unsigned_max }
    }
}

/// The usages declared for the next main item, in order, with ranges spelled out.
#[derive(Default)]
struct LocalUsages {
    list: Vec<Usage>,
    min: Option<Usage>,
    max: Option<Usage>,
}

impl LocalUsages {
    fn push(&mut self, usage: Usage) {
        if self.list.len() < MAX_LOCAL_USAGES {
            self.list.push(usage);
        }
    }

    /// Adds the range once both of its ends are known.
    fn close_range(&mut self) {
        if let (Some(min), Some(max)) = (self.min, self.max) {
            for id in (min.id..=max.id).take(MAX_LOCAL_USAGES) {
                self.push(Usage { page: min.page, id });
            }
            (self.min, self.max) = (None, None);
        }
    }

    fn clear(&mut self) {
        *self = Self::default();
    }
}

/// A list's report, the ordinal of its first field, and its fields.
type ListFields = (u8, u32, Vec<BitField>);

/// An output field: its report, where it lives, and its logical range.
type RangedField = (u8, BitField, i64, i64);

#[derive(Default)]
struct PartialLayout {
    trigger: Option<(u8, BitField)>,
    intensity: Option<RangedField>,
    repeat: Option<RangedField>,
    retrigger: Option<RangedField>,
    cutoff: Option<RangedField>,
    waveforms: Option<ListFields>,
    durations: Option<ListFields>,
}

/// Reads the layout of a Simple Haptic Controller out of its report descriptor.
/// Returns `None` when the device can't be driven this way.
pub fn parse_haptics_descriptor(descriptor: &[u8]) -> Option<HapticsLayout> {
    let mut global = GlobalState::default();
    let mut global_stack: Vec<GlobalState> = Vec::new();
    let mut local_usages = LocalUsages::default();
    let mut collections: Vec<Usage> = Vec::new();
    let mut output_bits: HashMap<u8, u32> = HashMap::new();
    let mut feature_bits: HashMap<u8, u32> = HashMap::new();
    let mut found = PartialLayout::default();

    let mut i = 0usize;
    while i < descriptor.len() {
        let prefix = descriptor[i];
        i += 1;

        if prefix == 0xFE {
            // Long item: data size, long tag, then data. Nothing we need lives in one.
            let data_size = *descriptor.get(i)? as usize;
            i = i.checked_add(2)?.checked_add(data_size)?;
            continue;
        }

        let size = match prefix & 0x03 {
            0 => 0,
            1 => 1,
            2 => 2,
            _ => 4,
        };
        let bytes = descriptor.get(i..i.checked_add(size)?)?;
        i += size;
        let unsigned = read_unsigned(bytes);
        let signed = read_signed(bytes);

        match prefix & 0xFC {
            // Global items
            0x04 => global.usage_page = unsigned as u16,
            0x14 => global.logical_min = signed,
            0x24 => (global.signed_max, global.unsigned_max) = (signed, i64::from(unsigned)),
            0x74 => global.report_size = unsigned,
            0x94 => global.report_count = unsigned,
            0x84 => global.report_id = unsigned as u8,
            // Push saves the global state, Pop restores the last saved one.
            0xA4 => {
                if global_stack.len() >= MAX_GLOBAL_STACK {
                    return None;
                }
                global_stack.push(global.clone());
            }
            0xB4 => global = global_stack.pop()?,
            // Local items
            tag @ (0x08 | 0x18 | 0x28) => {
                // A four byte usage carries its own page in the high half.
                let usage = if size == 4 {
                    Usage { page: (unsigned >> 16) as u16, id: unsigned as u16 }
                } else {
                    Usage { page: global.usage_page, id: unsigned as u16 }
                };
                match tag {
                    0x08 => local_usages.push(usage),
                    0x18 => local_usages.min = Some(usage),
                    _ => local_usages.max = Some(usage),
                }
                local_usages.close_range();
            }
            // Main items
            0xA0 => {
                if collections.len() >= MAX_COLLECTION_DEPTH {
                    return None;
                }
                let usage = local_usages.list.last().copied().unwrap_or(Usage { page: global.usage_page, id: 0 });
                collections.push(usage);
                local_usages.clear();
            }
            0xC0 => {
                collections.pop();
                local_usages.clear();
            }
            0x90 => {
                let offset = output_bits.get(&global.report_id).copied().unwrap_or(0);
                record_output(&mut found, &global, &local_usages.list, offset);
                let end = advance(offset, &global)?;
                output_bits.insert(global.report_id, end);
                local_usages.clear();
            }
            0xB0 => {
                let offset = feature_bits.get(&global.report_id).copied().unwrap_or(0);
                let inside = |id: u16| collections.iter().any(|c| c.page == HAPTICS_USAGE_PAGE && c.id == id);
                if inside(USAGE_WAVEFORM_LIST) {
                    record_list(&mut found.waveforms, &global, &local_usages.list, offset);
                } else if inside(USAGE_DURATION_LIST) {
                    record_list(&mut found.durations, &global, &local_usages.list, offset);
                }
                let end = advance(offset, &global)?;
                feature_bits.insert(global.report_id, end);
                local_usages.clear();
            }
            0x80 => local_usages.clear(),
            _ => {}
        }
    }

    let (trigger_report_id, trigger) = found.trigger?;
    let (waveform_report_id, waveform_first, waveform_fields) = found.waveforms?;
    if waveform_fields.is_empty() {
        return None;
    }
    let trigger_report_bits = output_bits.get(&trigger_report_id).copied()?;

    // The other output fields only count when they travel in the trigger's report.
    let in_trigger_report = |field: Option<RangedField>| field.filter(|(id, ..)| *id == trigger_report_id);
    let intensity = in_trigger_report(found.intensity);
    let repeat = in_trigger_report(found.repeat);
    let retrigger = in_trigger_report(found.retrigger);
    let cutoff = in_trigger_report(found.cutoff);
    let (duration_report_id, duration_first, duration_fields) = found.durations.unwrap_or((waveform_report_id, waveform_first, Vec::new()));
    let longest_feature = feature_bits.values().max().map_or(0, |bits| bits.div_ceil(8));
    let feature_report_bytes = usize::try_from(longest_feature).ok()?.checked_add(1)?;

    Some(HapticsLayout {
        trigger_report_id,
        trigger_report_bits,
        trigger,
        intensity: intensity.map(|(_, field, ..)| field),
        intensity_max: intensity.map(|(.., max)| max).unwrap_or(0),
        repeat: repeat.map(|(_, field, ..)| field),
        repeat_max: repeat.map(|(.., max)| max).unwrap_or(0),
        retrigger: retrigger.map(|(_, field, ..)| field),
        retrigger_max: retrigger.map(|(.., max)| max).unwrap_or(0),
        cutoff: cutoff.map(|(_, field, ..)| field),
        cutoff_min: cutoff.map(|(_, _, min, _)| min).unwrap_or(0),
        cutoff_max: cutoff.map(|(.., max)| max).unwrap_or(0),
        waveform_report_id,
        waveform_first,
        waveform_fields,
        duration_report_id,
        duration_first,
        duration_fields,
        feature_report_bytes,
    })
}

/// Each waveform's length in milliseconds, by ordinal, from the Duration List feature report.
/// `report` starts with the report ID byte; a device without a Duration List gives none.
pub fn parse_durations(layout: &HapticsLayout, report: &[u8]) -> HashMap<u32, u32> {
    let mut durations = HashMap::new();
    let body = report.get(1..).unwrap_or(&[]);
    for (index, field) in layout.duration_fields.iter().enumerate() {
        let (Some(ms), Ok(index)) = (read_bits(body, *field), u32::try_from(index)) else {
            break; // a short report
        };
        if ms > 0 {
            durations.insert(layout.duration_first.saturating_add(index), ms);
        }
    }
    durations
}

/// Maps each discrete waveform the device lists to its ordinal, from the Waveform List
/// feature report. `report` starts with the report ID byte, as hidapi returns it. Continuous
/// waveforms are left out: they play until stopped, and a mouse must not list them.
pub fn parse_waveform_list(layout: &HapticsLayout, report: &[u8]) -> HashMap<u16, u32> {
    let mut ordinals = HashMap::new();
    let body = report.get(1..).unwrap_or(&[]);
    for (index, field) in layout.waveform_fields.iter().enumerate() {
        let Some(value) = read_bits(body, *field) else {
            break; // the device sent a short report
        };
        let Ok(index) = u32::try_from(index) else {
            break;
        };
        let ordinal = layout.waveform_first.saturating_add(index);
        if (FIRST_REAL_WAVEFORM..=LAST_REAL_WAVEFORM).contains(&value) && !is_continuous(value) {
            ordinals.entry(value as u16).or_insert(ordinal);
        }
    }
    ordinals
}

/// Buzz, Rumble and the pen inking textures, which play until the host stops them.
fn is_continuous(usage: u32) -> bool {
    matches!(usage, 0x1004 | 0x1005 | 0x100B..=0x1011)
}

/// The waveform list for the log, in the device's order: each usage (with its name when it is
/// one of the HID Usage Tables' haptic waveforms, `vendor` for 0x2001 and up) and its ordinal.
pub fn describe_waveforms(ordinals: &HashMap<u16, u32>) -> String {
    let mut list: Vec<(u32, u16)> = ordinals.iter().map(|(usage, ordinal)| (*ordinal, *usage)).collect();
    list.sort_unstable();
    let parts: Vec<String> = list.iter().map(|(ordinal, usage)| format!("{usage:#06x} {} = {ordinal}", waveform_name(*usage))).collect();
    parts.join(", ")
}

pub(crate) fn waveform_name(usage: u16) -> &'static str {
    match usage {
        0x1003 => "click",
        0x1004 => "buzz",
        0x1005 => "rumble",
        0x1006 => "press",
        0x1007 => "release",
        0x1008 => "hover",
        0x1009 => "success",
        0x100A => "error",
        0x100B => "ink",
        0x100C => "pencil",
        0x100D => "marker",
        0x100E => "chisel marker",
        0x100F => "brush",
        0x1010 => "eraser",
        0x1011 => "sparkle",
        0x1012 => "collide",
        0x1013 => "align",
        0x1014 => "step",
        0x1015 => "grow",
        0x2001.. => "vendor",
        _ => "other",
    }
}

/// The output report (report ID first) that plays `trigger`: its strength scaled to the device's
/// own intensity range, its repeats and period clamped to what the device accepts. Repeats and
/// period are left out on a device whose report has no room for them.
pub fn build_trigger_report(layout: &HapticsLayout, trigger: &Trigger) -> Option<Vec<u8>> {
    let mut report = empty_trigger_report(layout)?;
    let body = report.get_mut(1..)?;

    write_bits(body, layout.trigger, u32_value(i64::from(trigger.ordinal))?)?;

    if let Some(field) = layout.intensity {
        let strength = if trigger.strength.is_finite() { trigger.strength.clamp(0.0, 1.0) } else { 1.0 };
        let max = layout.intensity_max.max(1) as f64;
        // Zero intensity means Stop to a device, so a played waveform gets at least one step.
        let intensity = (strength * max).round().max(1.0) as i64;
        write_bits(body, field, u32_value(intensity)?)?;
    }

    let repeats = match layout.repeat {
        Some(field) => {
            let repeats = i64::from(trigger.repeats).min(layout.repeat_max.max(0));
            write_bits(body, field, u32_value(repeats)?)?;
            repeats
        }
        None => 0,
    };

    if let Some(field) = layout.retrigger {
        let period = i64::from(trigger.period_ms).min(layout.retrigger_max.max(0));
        write_bits(body, field, u32_value(period)?)?;
    }

    if let Some(field) = layout.cutoff {
        // One playback needs the waveform's own length, which the minimum covers on a device
        // that follows the guide; repeats need room for all of them, and the repeat count itself
        // already bounds how long the device plays.
        let wanted = if repeats > 0 { layout.cutoff_max } else { i64::from(trigger.length_ms) };
        let cutoff = wanted.min(layout.cutoff_max).max(layout.cutoff_min).max(0);
        write_bits(body, field, u32_value(cutoff)?)?;
    }

    Some(report)
}

/// The output report that stops whatever the device is playing: the Stop ordinal at zero
/// intensity, the one time a zero intensity is sent.
pub fn build_stop_report(layout: &HapticsLayout) -> Option<Vec<u8>> {
    let mut report = empty_trigger_report(layout)?;
    let body = report.get_mut(1..)?;
    write_bits(body, layout.trigger, STOP_ORDINAL)?;
    if let Some(field) = layout.cutoff {
        write_bits(body, field, u32_value(layout.cutoff_min.max(0))?)?;
    }
    Some(report)
}

fn empty_trigger_report(layout: &HapticsLayout) -> Option<Vec<u8>> {
    let body_len = usize::try_from(layout.trigger_report_bits.div_ceil(8)).ok()?;
    let mut report = vec![0u8; body_len.checked_add(1)?];
    *report.first_mut()? = layout.trigger_report_id;
    Some(report)
}

fn record_output(found: &mut PartialLayout, global: &GlobalState, usages: &[Usage], offset: u32) {
    if global.report_size == 0 || global.report_size > MAX_FIELD_BITS {
        return;
    }
    for (index, usage) in usages.iter().enumerate() {
        if usage.page != HAPTICS_USAGE_PAGE {
            continue;
        }
        let Ok(index) = u32::try_from(index) else {
            return;
        };
        if index >= global.report_count {
            return;
        }
        let Some(field_offset) = index.checked_mul(global.report_size).and_then(|bits| bits.checked_add(offset)) else {
            return;
        };
        let field = BitField { offset: field_offset, size: global.report_size };
        let ranged = Some((global.report_id, field, global.logical_min, global.logical_max()));
        match usage.id {
            USAGE_MANUAL_TRIGGER => found.trigger = Some((global.report_id, field)),
            USAGE_INTENSITY => found.intensity = ranged,
            USAGE_REPEAT_COUNT => found.repeat = ranged,
            USAGE_RETRIGGER_PERIOD => found.retrigger = ranged,
            USAGE_WAVEFORM_CUTOFF_TIME => found.cutoff = ranged,
            _ => {}
        }
    }
}

/// Adds a feature main item's fields to a per-ordinal list (the Waveform or the Duration List). The list's first
/// usage numbers its first field; the fields after it count up from there.
fn record_list(list: &mut Option<ListFields>, global: &GlobalState, usages: &[Usage], offset: u32) {
    if global.report_size == 0 || global.report_size > MAX_FIELD_BITS {
        return;
    }
    let first = usages.first().filter(|usage| usage.page == ORDINAL_USAGE_PAGE).map_or(FIRST_WAVEFORM_ORDINAL, |usage| u32::from(usage.id));
    let (_, _, fields) = list.get_or_insert_with(|| (global.report_id, first, Vec::new()));
    for index in 0..global.report_count {
        let Some(field_offset) = index.checked_mul(global.report_size).and_then(|bits| bits.checked_add(offset)) else {
            return;
        };
        if field_offset >= MAX_REPORT_BITS {
            return;
        }
        fields.push(BitField { offset: field_offset, size: global.report_size });
    }
}

/// Bit offset just past a main item, or `None` for a report too large to be real.
fn advance(offset: u32, global: &GlobalState) -> Option<u32> {
    let end = global.report_size.checked_mul(global.report_count)?.checked_add(offset)?;
    (end <= MAX_REPORT_BITS).then_some(end)
}

fn read_unsigned(bytes: &[u8]) -> u32 {
    bytes.iter().rev().fold(0u32, |acc, b| (acc << 8) | u32::from(*b))
}

/// Logical Minimum/Maximum are signed, sized by the item.
fn read_signed(bytes: &[u8]) -> i64 {
    let value = i64::from(read_unsigned(bytes));
    match bytes.len() {
        1 if value & 0x80 != 0 => value - 0x100,
        2 if value & 0x8000 != 0 => value - 0x1_0000,
        4 if value & 0x8000_0000 != 0 => value - 0x1_0000_0000,
        _ => value,
    }
}

fn u32_value(value: i64) -> Option<u32> {
    u32::try_from(value).ok()
}

fn read_bits(bytes: &[u8], field: BitField) -> Option<u32> {
    if field.size == 0 || field.size > MAX_FIELD_BITS {
        return None;
    }
    let mut value = 0u32;
    for bit in 0..field.size {
        let position = field.offset.checked_add(bit)?;
        let byte = *bytes.get(usize::try_from(position / 8).ok()?)?;
        if byte & (1 << (position % 8)) != 0 {
            value |= 1 << bit;
        }
    }
    Some(value)
}

/// Writes `value` into `field`, or `None` if it doesn't fit.
fn write_bits(bytes: &mut [u8], field: BitField, value: u32) -> Option<()> {
    if field.size == 0 || field.size > MAX_FIELD_BITS {
        return None;
    }
    if field.size < 32 && value >> field.size != 0 {
        return None;
    }
    for bit in 0..field.size {
        let position = field.offset.checked_add(bit)?;
        let byte = bytes.get_mut(usize::try_from(position / 8).ok()?)?;
        let mask = 1u8 << (position % 8);
        if value & (1 << bit) != 0 {
            *byte |= mask;
        } else {
            *byte &= !mask;
        }
    }
    Some(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_log_lists_waveforms_in_device_order() {
        let ordinals: HashMap<u16, u32> = [(0x1013, 5), (0x2005, 6), (0x1003, 3), (0x1012, 4)].into_iter().collect();
        assert_eq!(describe_waveforms(&ordinals), "0x1003 click = 3, 0x1012 collide = 4, 0x1013 align = 5, 0x2005 vendor = 6");
        assert_eq!(describe_waveforms(&HashMap::new()), "");
    }

    use super::*;

    /// A trimmed Simple Haptic Controller in the shape of Microsoft's sample:
    /// feature report 0x11 with a four entry Waveform List (16 bit ordinals),
    /// output report 0x12 with Manual Trigger, Intensity (0..=100) and a
    /// Waveform Cutoff Time (5..=100).
    const SAMPLE_DESCRIPTOR: &[u8] = &[
        0x05, 0x0E, // Usage Page (Haptics)
        0x09, 0x01, // Usage (Simple Haptic Controller)
        0xA1, 0x01, // Collection (Application)
        0x85, 0x11, //   Report ID (0x11)
        0x09, 0x10, //   Usage (Waveform List)
        0xA1, 0x02, //   Collection (Logical)
        0x05, 0x0A, //     Usage Page (Ordinal)
        0x19, 0x03, //     Usage Minimum (3)
        0x29, 0x06, //     Usage Maximum (6)
        0x15, 0x03, //     Logical Minimum (3)
        0x27, 0xFF, 0xFF, 0x00, 0x00, // Logical Maximum (65535)
        0x75, 0x10, //     Report Size (16)
        0x95, 0x04, //     Report Count (4)
        0xB1, 0x02, //     Feature (Data, Var, Abs)
        0xC0, //   End Collection
        0x05, 0x0E, //   Usage Page (Haptics)
        0x09, 0x11, //   Usage (Duration List)
        0xA1, 0x02, //   Collection (Logical)
        0x05, 0x0A, //     Usage Page (Ordinal)
        0x19, 0x03, //     Usage Minimum (3)
        0x29, 0x06, //     Usage Maximum (6)
        0x75, 0x08, //     Report Size (8)
        0x95, 0x04, //     Report Count (4)
        0xB1, 0x02, //     Feature (Data, Var, Abs)
        0xC0, //   End Collection
        0x05, 0x0E, //   Usage Page (Haptics)
        0x85, 0x12, //   Report ID (0x12)
        0x09, 0x21, //   Usage (Manual Trigger)
        0x15, 0x01, //   Logical Minimum (1)
        0x25, 0x06, //   Logical Maximum (6)
        0x75, 0x08, //   Report Size (8)
        0x95, 0x01, //   Report Count (1)
        0x91, 0x02, //   Output (Data, Var, Abs)
        0x09, 0x23, //   Usage (Intensity)
        0x15, 0x00, //   Logical Minimum (0)
        0x25, 0x64, //   Logical Maximum (100)
        0x91, 0x02, //   Output (Data, Var, Abs)
        0x09, 0x28, //   Usage (Waveform Cutoff Time)
        0x15, 0x05, //   Logical Minimum (5)
        0x25, 0x64, //   Logical Maximum (100)
        0x91, 0x02, //   Output (Data, Var, Abs)
        0xC0, // End Collection
    ];

    /// Waveform List for the sample: Click, Align, Step, then an unused slot.
    const SAMPLE_WAVEFORM_REPORT: &[u8] = &[0x11, 0x03, 0x10, 0x13, 0x10, 0x14, 0x10, 0x01, 0x10];

    mod descriptor {
        use super::*;

        #[test]
        fn finds_trigger_intensity_cutoff_and_waveform_list() {
            let layout = parse_haptics_descriptor(SAMPLE_DESCRIPTOR).expect("layout");
            assert_eq!(layout.trigger_report_id, 0x12);
            assert_eq!(layout.trigger_report_bits, 24);
            assert_eq!(layout.trigger, BitField { offset: 0, size: 8 });
            assert_eq!(layout.intensity, Some(BitField { offset: 8, size: 8 }));
            assert_eq!(layout.intensity_max, 100);
            assert_eq!(layout.cutoff, Some(BitField { offset: 16, size: 8 }));
            assert_eq!(layout.cutoff_min, 5);
            assert_eq!(layout.waveform_report_id, 0x11);
            assert_eq!(layout.waveform_fields.len(), 4);
            assert_eq!(layout.waveform_fields[1], BitField { offset: 16, size: 16 });
        }

        #[test]
        fn rejects_a_descriptor_without_haptics() {
            let mouse = [0x05, 0x01, 0x09, 0x02, 0xA1, 0x01, 0xC0];
            assert_eq!(parse_haptics_descriptor(&mouse), None);
        }

        #[test]
        fn survives_truncated_and_hostile_input() {
            for len in 0..SAMPLE_DESCRIPTOR.len() {
                let _ = parse_haptics_descriptor(&SAMPLE_DESCRIPTOR[..len]);
            }
            let deep = [0xA1, 0x01].repeat(100);
            assert_eq!(parse_haptics_descriptor(&deep), None);
            let huge = [0x75, 0xFF, 0x97, 0xFF, 0xFF, 0xFF, 0xFF, 0xB1, 0x02];
            assert_eq!(parse_haptics_descriptor(&huge), None);
            // The widest usage range, and one that runs backwards.
            for range in [[0x1A, 0x00, 0x00, 0x2A, 0xFF, 0xFF], [0x1A, 0xFF, 0xFF, 0x2A, 0x00, 0x00]] {
                assert_eq!(parse_haptics_descriptor(&range.repeat(50)), None);
            }
            let long_item_past_end = [0xFE, 0xFF, 0x00];
            assert_eq!(parse_haptics_descriptor(&long_item_past_end), None);
        }
    }

    /// The sample with the first `from` replaced by `to`.
    fn sample_with(from: &[u8], to: &[u8]) -> HapticsLayout {
        let at = SAMPLE_DESCRIPTOR.windows(from.len()).position(|bytes| bytes == from).expect("the bytes to replace");
        let descriptor = [&SAMPLE_DESCRIPTOR[..at], to, &SAMPLE_DESCRIPTOR[at + from.len()..]].concat();
        parse_haptics_descriptor(&descriptor).expect("layout")
    }

    mod item_forms {
        use super::*;

        #[test]
        fn a_one_byte_maximum_is_unsigned_when_the_minimum_is_not_negative() {
            let layout = sample_with(&[0x15, 0x00, 0x25, 0x64], &[0x15, 0x00, 0x25, 0xFF]);
            assert_eq!(layout.intensity_max, 255);
        }

        #[test]
        fn output_fields_declared_as_a_usage_range_are_found() {
            // Intensity, Repeat Count and Retrigger Period in one output item.
            let single = [0x09, 0x23, 0x15, 0x00, 0x25, 0x64, 0x91, 0x02];
            for range in [[0x19, 0x23, 0x29, 0x25], [0x29, 0x25, 0x19, 0x23]] {
                let ranged = [&range[..], &[0x15, 0x00, 0x25, 0x64, 0x95, 0x03, 0x91, 0x02, 0x95, 0x01]].concat();
                let layout = sample_with(&single, &ranged);
                let after = |bits: u32| Some(BitField { offset: layout.trigger.offset + layout.trigger.size + bits, size: 8 });
                assert_eq!((layout.intensity, layout.repeat, layout.retrigger), (after(0), after(8), after(16)));
            }
        }

        #[test]
        fn a_list_counts_from_its_own_first_ordinal() {
            // The Waveform List lists None and Stop itself: ordinals 1 to 4.
            let layout = sample_with(&[0x19, 0x03, 0x29, 0x06], &[0x19, 0x01, 0x29, 0x04]);
            let ordinals = parse_waveform_list(&layout, &[0x11, 0x01, 0x10, 0x02, 0x10, 0x14, 0x10, 0x03, 0x10]);
            assert_eq!(ordinals.get(&0x1014), Some(&3));
            assert_eq!(ordinals.get(&0x1003), Some(&4));
            assert_eq!(parse_durations(&layout, &[0x11, 0, 0, 0, 0, 0, 0, 0, 0, 9]).get(&3), Some(&9), "the Duration List keeps its own start");
        }
        #[test]
        fn push_and_pop_restore_the_global_state() {
            // Push, change the report size, Pop: Intensity keeps the sample's 8-bit field.
            let layout = sample_with(&[0x09, 0x23], &[0xA4, 0x75, 0x20, 0xB4, 0x09, 0x23]);
            assert_eq!(layout.intensity, Some(BitField { offset: 8, size: 8 }));
            assert_eq!(layout.cutoff, Some(BitField { offset: 16, size: 8 }));
            assert_eq!(layout.trigger_report_bits, 24);
            // A Pop with nothing pushed is malformed.
            assert_eq!(parse_haptics_descriptor(&[&[0xB4], SAMPLE_DESCRIPTOR].concat()), None);
        }
    }

    mod waveform_list {
        use super::*;

        #[test]
        fn maps_waveforms_to_positional_ordinals() {
            let layout = parse_haptics_descriptor(SAMPLE_DESCRIPTOR).expect("layout");
            let ordinals = parse_waveform_list(&layout, SAMPLE_WAVEFORM_REPORT);
            assert_eq!(ordinals.get(&0x1003), Some(&3));
            assert_eq!(ordinals.get(&0x1013), Some(&4));
            assert_eq!(ordinals.get(&0x1014), Some(&5));
            assert_eq!(ordinals.get(&0x1001), None);
        }

        #[test]
        fn keeps_what_it_can_read_from_a_short_report() {
            let layout = parse_haptics_descriptor(SAMPLE_DESCRIPTOR).expect("layout");
            let ordinals = parse_waveform_list(&layout, &SAMPLE_WAVEFORM_REPORT[..4]);
            assert_eq!(ordinals.len(), 1);
            assert!(parse_waveform_list(&layout, &[]).is_empty());
        }

        #[test]
        fn never_offers_a_continuous_waveform() {
            let layout = parse_haptics_descriptor(SAMPLE_DESCRIPTOR).expect("layout");
            // Click, Buzz Continuous, Ink Continuous, Step.
            let report = [0x11, 0x03, 0x10, 0x04, 0x10, 0x0B, 0x10, 0x14, 0x10];
            let mut listed: Vec<u16> = parse_waveform_list(&layout, &report).into_keys().collect();
            listed.sort_unstable();
            assert_eq!(listed, vec![0x1003, 0x1014]);
        }

        #[test]
        fn the_feature_buffer_holds_a_list_longer_than_64_bytes() {
            // The sample's Waveform List with 40 entries instead of 4.
            let mut long = SAMPLE_DESCRIPTOR.to_vec();
            let count = long.windows(2).position(|item| item == [0x95, 0x04]).expect("report count");
            long[count + 1] = 40;
            let layout = parse_haptics_descriptor(&long).expect("layout");
            let last = layout.waveform_fields.last().expect("fields");
            let needed = usize::try_from((last.offset + last.size).div_ceil(8)).expect("size") + 1;
            assert!(needed > 64 && layout.feature_report_bytes >= needed);
        }
    }

    fn once(ordinal: u32, strength: f64) -> Trigger {
        Trigger { ordinal, strength, repeats: 0, period_ms: 0, length_ms: 0 }
    }

    mod trigger_report {
        use super::*;

        #[test]
        fn packs_ordinal_scaled_intensity_and_minimum_cutoff() {
            let layout = parse_haptics_descriptor(SAMPLE_DESCRIPTOR).expect("layout");
            assert_eq!(build_trigger_report(&layout, &once(4, 0.5)), Some(vec![0x12, 4, 50, 5]));
        }

        #[test]
        fn never_sends_zero_intensity_or_out_of_range_strength() {
            let layout = parse_haptics_descriptor(SAMPLE_DESCRIPTOR).expect("layout");
            assert_eq!(build_trigger_report(&layout, &once(4, 0.0)), Some(vec![0x12, 4, 1, 5]));
            assert_eq!(build_trigger_report(&layout, &once(4, 7.0)), Some(vec![0x12, 4, 100, 5]));
            assert_eq!(build_trigger_report(&layout, &once(4, f64::NAN)), Some(vec![0x12, 4, 100, 5]));
        }

        #[test]
        fn one_playback_is_not_cut_short_of_its_length() {
            let layout = parse_haptics_descriptor(SAMPLE_DESCRIPTOR).expect("layout");
            let cutoff = |length_ms| {
                let report = build_trigger_report(&layout, &Trigger { length_ms, ..once(4, 1.0) }).expect("report");
                layout.cutoff.and_then(|field| read_bits(&report[1..], field)).map(i64::from).expect("cutoff")
            };
            assert!(cutoff(40) >= 40);
            assert!(cutoff(1000) <= layout.cutoff_max);
        }

        #[test]
        fn refuses_an_ordinal_wider_than_its_field() {
            let layout = parse_haptics_descriptor(SAMPLE_DESCRIPTOR).expect("layout");
            assert_eq!(build_trigger_report(&layout, &once(300, 1.0)), None);
        }

        #[test]
        fn leaves_repeats_out_of_a_report_without_room_for_them() {
            let layout = parse_haptics_descriptor(SAMPLE_DESCRIPTOR).expect("layout");
            let repeated = Trigger { repeats: 3, period_ms: 200, ..once(4, 0.5) };
            assert_eq!(build_trigger_report(&layout, &repeated), build_trigger_report(&layout, &once(4, 0.5)));
        }

        #[test]
        fn stop_sends_the_stop_ordinal_at_zero_intensity() {
            let layout = parse_haptics_descriptor(SAMPLE_DESCRIPTOR).expect("layout");
            let stop = build_stop_report(&layout).expect("stop");
            let body = &stop[1..];
            assert_eq!(read_bits(body, layout.trigger), Some(STOP_ORDINAL));
            assert_eq!(layout.intensity.and_then(|field| read_bits(body, field)), Some(0));
        }
    }

    /// A mouse-shaped controller whose output report 0x21 packs every optional field into odd bit
    /// widths: Manual Trigger (4 bits, 1..=10), Intensity (3 bits, 0..=4), Repeat Count (3 bits,
    /// 0..=5), Retrigger Period (10 bits, 0..=1000 ms) and Waveform Cutoff Time (13 bits,
    /// 1000..=5000 ms), then padding. Feature report 0x20 has a two-entry Waveform List and a
    /// Duration List of 8-bit milliseconds.
    const REPEATING_DESCRIPTOR: &[u8] = &[
        0x05, 0x0E, // Usage Page (Haptics)
        0x09, 0x01, // Usage (Simple Haptic Controller)
        0xA1, 0x01, // Collection (Application)
        0x85, 0x20, //   Report ID (0x20)
        0x09, 0x10, //   Usage (Waveform List)
        0xA1, 0x02, //   Collection (Logical)
        0x05, 0x0A, //     Usage Page (Ordinal)
        0x19, 0x03, //     Usage Minimum (3)
        0x29, 0x04, //     Usage Maximum (4)
        0x15, 0x00, //     Logical Minimum (0)
        0x26, 0xFF, 0x2F, //     Logical Maximum (0x2FFF)
        0x75, 0x10, //     Report Size (16)
        0x95, 0x02, //     Report Count (2)
        0xB1, 0x02, //     Feature (Data, Var, Abs)
        0xC0, //   End Collection
        0x05, 0x0E, //   Usage Page (Haptics)
        0x09, 0x11, //   Usage (Duration List)
        0xA1, 0x02, //   Collection (Logical)
        0x05, 0x0A, //     Usage Page (Ordinal)
        0x19, 0x03, //     Usage Minimum (3)
        0x29, 0x04, //     Usage Maximum (4)
        0x26, 0xFF, 0x00, //     Logical Maximum (255)
        0x75, 0x08, //     Report Size (8)
        0x95, 0x02, //     Report Count (2)
        0xB1, 0x02, //     Feature (Data, Var, Abs)
        0xC0, //   End Collection
        0x05, 0x0E, //   Usage Page (Haptics)
        0x85, 0x21, //   Report ID (0x21)
        0x95, 0x01, //   Report Count (1)
        0x09, 0x21, //   Usage (Manual Trigger)
        0x15, 0x01, //   Logical Minimum (1)
        0x25, 0x0A, //   Logical Maximum (10)
        0x75, 0x04, //   Report Size (4)
        0x91, 0x02, //   Output (Data, Var, Abs)
        0x09, 0x23, //   Usage (Intensity)
        0x15, 0x00, //   Logical Minimum (0)
        0x25, 0x04, //   Logical Maximum (4)
        0x75, 0x03, //   Report Size (3)
        0x91, 0x02, //   Output (Data, Var, Abs)
        0x09, 0x24, //   Usage (Repeat Count)
        0x25, 0x05, //   Logical Maximum (5)
        0x91, 0x02, //   Output (Data, Var, Abs)
        0x09, 0x25, //   Usage (Retrigger Period)
        0x26, 0xE8, 0x03, //   Logical Maximum (1000)
        0x75, 0x0A, //   Report Size (10)
        0x91, 0x02, //   Output (Data, Var, Abs)
        0x09, 0x28, //   Usage (Waveform Cutoff Time)
        0x16, 0xE8, 0x03, //   Logical Minimum (1000)
        0x26, 0x88, 0x13, //   Logical Maximum (5000)
        0x75, 0x0D, //   Report Size (13)
        0x91, 0x02, //   Output (Data, Var, Abs)
        0x75, 0x07, //   Report Size (7)
        0x91, 0x03, //   Output (Const) padding
        0xC0, // End Collection
    ];

    /// Waveform information for the repeating sample: Step at 30 ms, Error at 120 ms.
    const REPEATING_INFO_REPORT: &[u8] = &[0x20, 0x14, 0x10, 0x0A, 0x10, 30, 120];

    mod repeats {
        use super::*;

        fn layout() -> HapticsLayout {
            parse_haptics_descriptor(REPEATING_DESCRIPTOR).expect("layout")
        }

        fn field(report: &[u8], field: Option<BitField>) -> Option<u32> {
            read_bits(&report[1..], field?)
        }

        #[test]
        fn finds_repeat_retrigger_and_both_ends_of_the_cutoff() {
            let layout = layout();
            assert!(layout.repeat.is_some() && layout.retrigger.is_some());
            assert!(layout.cutoff_min < layout.cutoff_max);
            assert_eq!(layout.duration_fields.len(), layout.waveform_fields.len());
        }

        #[test]
        fn reads_each_waveform_length_by_ordinal() {
            let layout = layout();
            let ordinals = parse_waveform_list(&layout, REPEATING_INFO_REPORT);
            let durations = parse_durations(&layout, REPEATING_INFO_REPORT);
            let step = ordinals.get(&0x1014).and_then(|ordinal| durations.get(ordinal));
            let error = ordinals.get(&0x100A).and_then(|ordinal| durations.get(ordinal));
            assert!(step.is_some() && step < error, "Step {step:?} should be shorter than Error {error:?}");
        }

        #[test]
        fn a_short_duration_report_keeps_what_it_can_read() {
            let layout = layout();
            assert_eq!(parse_durations(&layout, &REPEATING_INFO_REPORT[..6]).len(), 1);
            assert!(parse_durations(&layout, &[]).is_empty());
        }

        #[test]
        fn repeats_and_period_survive_the_bit_packing() {
            let layout = layout();
            let report = build_trigger_report(&layout, &Trigger { repeats: 2, period_ms: 300, ..once(3, 1.0) }).expect("report");
            assert_eq!(field(&report, Some(layout.trigger)), Some(3));
            assert_eq!(field(&report, layout.repeat), Some(2));
            assert_eq!(field(&report, layout.retrigger), Some(300));
        }

        #[test]
        fn clamps_repeats_and_period_to_what_the_device_accepts() {
            let layout = layout();
            let report = build_trigger_report(&layout, &Trigger { repeats: 200, period_ms: 60_000, ..once(3, 1.0) }).expect("report");
            assert!(field(&report, layout.repeat).is_some_and(|r| i64::from(r) <= layout.repeat_max));
            assert!(field(&report, layout.retrigger).is_some_and(|p| i64::from(p) <= layout.retrigger_max));
        }

        #[test]
        fn repeating_allows_a_longer_cutoff_than_one_playback() {
            let layout = layout();
            let single = build_trigger_report(&layout, &once(3, 1.0)).expect("single");
            let repeated = build_trigger_report(&layout, &Trigger { repeats: 4, period_ms: 500, ..once(3, 1.0) }).expect("repeated");
            assert!(field(&repeated, layout.cutoff) > field(&single, layout.cutoff));
        }
    }
}
