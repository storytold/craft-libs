//! Brother PES stitch files, written: a version 1 file whose PES part is the documented empty
//! header and whose PEC part holds what the machine sews.
//!
//! A PES file has two parts. The PES part is design data for the vendor's own editor; the PEC
//! part is the needle moves, a colour list and small preview pictures, and it is the part
//! embroidery machines read. This writer emits the shortest PES part the format description
//! gives as a valid empty version 1 document, followed by a full PEC part.
//!
//! Written from the public prose description of the two parts, not from any implementation:
//! <https://edutechwiki.unige.ch/en/Embroidery_format_PES> (sections "Header", "Version 1
//! header section", "Write Truncated PES v.1") and
//! <https://edutechwiki.unige.ch/en/Embroidery_format_PEC> (sections "PEC Header", "PEC stitch
//! list subsection", "Commands", "PEC thumbnail image subsection", "Writing PEC"), both as
//! retrieved on 2026-12-08. That description is community documentation, not a vendor
//! specification; several header fields are recorded there only as "typical" values and are
//! written as such here.
//!
//! No thread table is included. The PEC colour list holds indices into the machine's built-in
//! palette; the caller supplies them, or gets a different index for each colour block.
//!
//! A [`Design`] is written as it is read: stitch [`Run`](crate::Run)s in millimetres with y down. A run of
//! one point is a single needle penetration. [`crate::read`] gives a written file back with the
//! same runs, colour blocks and positions, counted from the design's top-left corner; because
//! each run starts with a stitch on the spot, its first position comes back twice.

use crate::preview::{self, Bounds, Grid};
use crate::{Design, MAX_EXTENT_MM, MAX_STITCHES};

/// The most colour blocks one file may hold (the count is stored as one byte, minus one).
pub const MAX_COLOURS: usize = 255;
/// The largest design width or height the header can state, in millimetres.
pub const MAX_SIZE_MM: f64 = 3_276.7;
/// The longest single stitch the format can encode on one axis, in millimetres.
pub const MAX_STEP_MM: f64 = 204.7;
/// Entries in the machine's built-in thread palette; valid indices are `1..=PALETTE_ENTRIES`.
pub const PALETTE_ENTRIES: u8 = 64;
/// Characters of the design name kept in the file.
pub const LABEL_CHARS: usize = 8;

/// The file stores 0.1 mm steps.
const UNITS_PER_MM: f64 = 10.0;
/// Largest step a two-byte coordinate holds.
const LONG_MAX: i64 = 2047;
/// Largest step written as a one-byte coordinate.
const SHORT_MAX: i64 = 63;
/// Marks a two-byte coordinate.
const LONG_FORM: u8 = 0x80;
/// A move without sewing.
const FLAG_JUMP: u8 = 0x10;
/// A move without sewing, after cutting the thread.
const FLAG_TRIM: u8 = 0x20;
/// Bytes of the PES part: signature, version, PEC offset and an empty version 1 header.
const PES_PART: usize = 22;
/// Bytes of the first PEC header section.
const PEC_FIRST: usize = 512;
/// Bytes of the second PEC header section, up to the first stitch.
const PEC_SECOND: usize = 20;
/// Bytes the design name field holds, after the `LA:` prefix.
const LABEL_FIELD: usize = 16;

/// How the needle gets from the end of one run to the start of the next in the same colour.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Travel {
    /// Cut the thread, then move.
    #[default]
    Trim,
    /// Move with the thread attached; the float is cut by hand afterwards.
    Jump,
}

/// What to write besides the stitches.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct WriteOptions {
    /// The design name; its ASCII letters, digits, spaces, `-` and `_` are kept, up to
    /// [`LABEL_CHARS`].
    pub label: String,
    /// The machine palette index of each colour block, `1..=PALETTE_ENTRIES`. Empty gives
    /// the blocks rising indices from 1, starting over after [`PALETTE_ENTRIES`] blocks.
    pub palette: Vec<u8>,
    pub travel: Travel,
}

/// A written file and what it holds.
#[derive(Debug, Clone, PartialEq)]
pub struct Written {
    pub bytes: Vec<u8>,
    /// Needle penetrations in the whole file.
    pub stitches: usize,
    /// Needle penetrations in each colour block.
    pub stitches_per_colour: Vec<usize>,
    /// The palette index written for each colour block.
    pub palette: Vec<u8>,
    pub width_mm: f64,
    pub height_mm: f64,
}

#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum WriteError {
    #[error("the design has no stitches")]
    Empty,
    #[error("a stitch run has no points")]
    EmptyRun,
    #[error("a needle position is not a finite number")]
    NotFinite,
    #[error("a needle position lies more than {MAX_EXTENT_MM} mm from the origin")]
    TooFar,
    #[error("the design is {width_mm:.1} × {height_mm:.1} mm; a PES file holds at most {MAX_SIZE_MM} mm each way")]
    TooLarge { width_mm: f64, height_mm: f64 },
    #[error("a stitch is {length_mm:.1} mm long; a PES file holds at most {MAX_STEP_MM} mm per stitch")]
    StitchTooLong { length_mm: f64 },
    /// The file would hold more stitch, jump and colour-change records than [`crate::read`]
    /// accepts.
    #[error("more than {MAX_STITCHES} stitch, jump and colour-change records")]
    TooManyStitches,
    #[error("{0} colour blocks; a PES file holds 1 to {MAX_COLOURS}")]
    ColourCount(usize),
    #[error("stitch runs must be grouped by colour block in rising order, with no block empty")]
    ColourOrder,
    #[error("{given} palette indices for {colours} colour blocks")]
    PaletteLength { given: usize, colours: usize },
    #[error("palette index {0} is outside 1 to {PALETTE_ENTRIES}")]
    PaletteIndex(u8),
}

/// Writes `design` as a PES version 1 file. Its runs must be grouped by colour block in rising
/// order, with no block left empty.
///
/// ```
/// use craft_embroidery::pes::{self, WriteOptions};
/// use craft_embroidery::{Design, Run};
/// use kurbo::Point;
///
/// let line = |y: f64| (0..=10).map(|i| Point::new(f64::from(i) * 2.5, y)).collect::<Vec<_>>();
/// let design = Design::new(vec![Run::new(0, line(0.0)), Run::new(1, line(10.0))], 2);
/// let written = pes::write(&design, &WriteOptions::default()).unwrap();
/// assert_eq!(written.stitches_per_colour, [11, 11]);
/// ```
pub fn write(design: &Design, options: &WriteOptions) -> Result<Written, WriteError> {
    let runs = grid_runs(design)?;
    let colours = check_colours(design, &runs)?;
    let palette = palette(options, colours)?;
    let bounds = bounds(&runs).ok_or(WriteError::Empty)?;
    let width = bounds.max.0 - bounds.min.0;
    let height = bounds.max.1 - bounds.min.1;
    let (Ok(width_units), Ok(height_units)) = (i16::try_from(width), i16::try_from(height)) else {
        return Err(WriteError::TooLarge { width_mm: width as f64 / UNITS_PER_MM, height_mm: height as f64 / UNITS_PER_MM });
    };

    // The stitch list is relative, and the description disagrees with itself about what it is
    // relative to: one passage has the header state where the list starts, measured from the
    // design's top-left corner; another says the first move is measured from that corner
    // whatever the header states. Starting the list at the corner, stating a start of zero and
    // jumping to the first needle position is right under both.
    // The header's jump to the corner is the first record.
    let mut stream = Stream { bytes: Vec::new(), at: bounds.min, records: 1, stitches: 0, per_colour: vec![0; colours], changes: 0 };
    let mut colour = 0usize;
    for (index, (run_colour, points)) in runs.iter().enumerate() {
        let changed = *run_colour != colour;
        if changed {
            stream.colour_change()?;
            colour = *run_colour;
        }
        let Some(start) = points.first().copied() else {
            return Err(WriteError::EmptyRun);
        };
        // After a colour change the thread is already cut, and before the first run there is
        // none, so only a move between runs of one colour asks for a trim.
        let between = index > 0 && !changed;
        let flag = match options.travel {
            Travel::Trim if between => FLAG_TRIM,
            _ => FLAG_JUMP,
        };
        stream.travel(start, flag, between)?;
        for &point in points {
            stream.stitch(point, colour)?;
        }
    }
    stream.bytes.push(0xFF);

    let mut pec = Vec::with_capacity(PEC_FIRST + PEC_SECOND + stream.bytes.len() + (colours + 1) * preview::BYTES);
    pec.extend_from_slice(b"LA:");
    pec.extend_from_slice(&label_field(&options.label));
    pec.push(b'\r');
    pec.extend_from_slice(&[0x20; 12]);
    pec.extend_from_slice(&[0xFF, 0x00]);
    pec.extend_from_slice(&[preview::ROW_BYTES as u8, preview::HEIGHT as u8]);
    pec.extend_from_slice(&[0x20; 12]);
    // The colour count is stored minus one; `colours` is 1..=255.
    pec.push(u8::try_from(colours - 1).map_err(|_| WriteError::ColourCount(colours))?);
    pec.extend_from_slice(&palette);
    pec.resize(PEC_FIRST, 0x20);

    // The offset from the end of the first section to the pictures, in three bytes.
    let pictures = u32::try_from(PEC_SECOND + stream.bytes.len()).ok().filter(|offset| *offset < 1 << 24).ok_or(WriteError::TooManyStitches)?;
    pec.extend_from_slice(&[0x00, 0x00]);
    pec.extend(pictures.to_le_bytes().into_iter().take(3));
    pec.extend_from_slice(&[0x31, 0xFF, 0xF0]);
    pec.extend_from_slice(&width_units.to_le_bytes());
    pec.extend_from_slice(&height_units.to_le_bytes());
    pec.extend_from_slice(&0x01E0u16.to_le_bytes());
    pec.extend_from_slice(&0x01B0u16.to_le_bytes());
    pec.extend_from_slice(&long_form(0, FLAG_JUMP));
    pec.extend_from_slice(&long_form(0, FLAG_JUMP));
    pec.extend_from_slice(&stream.bytes);

    pec.extend_from_slice(&preview::bitmap(runs.iter().map(|(_, points)| points.as_slice()), bounds));
    // The runs are grouped by colour block in rising order with none left empty, so each group
    // is one block's picture.
    for block in runs.chunk_by(|a, b| a.0 == b.0) {
        pec.extend_from_slice(&preview::bitmap(block.iter().map(|(_, points)| points.as_slice()), bounds));
    }

    let mut bytes = Vec::with_capacity(PES_PART + pec.len());
    bytes.extend_from_slice(b"#PES0001");
    bytes.extend_from_slice(&(PES_PART as u32).to_le_bytes());
    bytes.resize(PES_PART, 0x00);
    bytes.extend_from_slice(&pec);

    Ok(Written {
        bytes,
        stitches: stream.stitches,
        stitches_per_colour: stream.per_colour,
        palette,
        width_mm: width as f64 / UNITS_PER_MM,
        height_mm: height as f64 / UNITS_PER_MM,
    })
}

/// The stitch list being built.
struct Stream {
    bytes: Vec<u8>,
    /// Where the needle is.
    at: Grid,
    /// Stitch, jump and colour-change records so far, counted as [`crate::read`] counts them.
    /// The count is checked before each record is added, so the list never grows past what a
    /// file can hold (at most four bytes a record).
    records: usize,
    stitches: usize,
    per_colour: Vec<usize>,
    /// Colour changes written so far.
    changes: usize,
}

impl Stream {
    /// Sews to `to`: one needle penetration there.
    fn stitch(&mut self, to: Grid, colour: usize) -> Result<(), WriteError> {
        let (dx, dy) = (to.0 - self.at.0, to.1 - self.at.1);
        if dx.abs() > LONG_MAX || dy.abs() > LONG_MAX {
            return Err(WriteError::StitchTooLong { length_mm: dx.abs().max(dy.abs()) as f64 / UNITS_PER_MM });
        }
        self.record()?;
        self.stitches += 1;
        if let Some(count) = self.per_colour.get_mut(colour) {
            *count += 1;
        }
        if dx.abs() <= SHORT_MAX && dy.abs() <= SHORT_MAX {
            self.bytes.push(short_form(dx));
            self.bytes.push(short_form(dy));
        } else {
            // When one coordinate needs two bytes, both are written that way.
            self.bytes.extend_from_slice(&long_form(dx, 0));
            self.bytes.extend_from_slice(&long_form(dy, 0));
        }
        self.at = to;
        Ok(())
    }

    /// Moves to `to` without sewing, in as many steps as the distance needs. The first step
    /// carries `flag`, the rest are jumps. When the needle is already there, a move on the spot
    /// is written only if `mark` is set: between two runs of one colour it is what keeps them
    /// two runs, and what cuts the thread when `flag` is a trim.
    fn travel(&mut self, to: Grid, flag: u8, mark: bool) -> Result<(), WriteError> {
        let from = self.at;
        let (dx, dy) = (to.0 - from.0, to.1 - from.1);
        if (dx, dy) == (0, 0) {
            if mark {
                self.record()?;
                self.bytes.extend_from_slice(&long_form(0, flag));
                self.bytes.extend_from_slice(&long_form(0, flag));
            }
            return Ok(());
        }
        let longest = dx.unsigned_abs().max(dy.unsigned_abs());
        let steps = i64::try_from(longest.div_ceil(LONG_MAX.unsigned_abs())).unwrap_or(i64::MAX).max(1);
        let mut at = from;
        for step in 1..=steps {
            let next = (from.0 + dx * step / steps, from.1 + dy * step / steps);
            let flags = if step == 1 { flag } else { FLAG_JUMP };
            self.record()?;
            self.bytes.extend_from_slice(&long_form(next.0 - at.0, flags));
            self.bytes.extend_from_slice(&long_form(next.1 - at.1, flags));
            at = next;
        }
        self.at = to;
        Ok(())
    }

    /// Stops the machine for the next thread.
    fn colour_change(&mut self) -> Result<(), WriteError> {
        self.record()?;
        let toggle = if self.changes.is_multiple_of(2) { 2 } else { 1 };
        self.bytes.extend_from_slice(&[0xFE, 0xB0, toggle]);
        self.changes += 1;
        Ok(())
    }

    /// Counts one more record, or refuses it when the file would hold too many to read back.
    fn record(&mut self) -> Result<(), WriteError> {
        if self.records >= MAX_STITCHES {
            return Err(WriteError::TooManyStitches);
        }
        self.records += 1;
        Ok(())
    }
}

/// A step of −63..=63 as one byte: the top bit clear, then 7 bits of two's complement.
fn short_form(step: i64) -> u8 {
    (step & 0x7F) as u8
}

/// A step of −2047..=2047 as two bytes, most significant first: the long-form bit, the command
/// `flags`, then 12 bits of two's complement.
fn long_form(step: i64, flags: u8) -> [u8; 2] {
    let bits = (step & 0x0FFF) as u16;
    [LONG_FORM | flags | (bits >> 8) as u8, (bits & 0xFF) as u8]
}

/// The design name as the file holds it: ASCII, padded with spaces.
fn label_field(label: &str) -> [u8; LABEL_FIELD] {
    let mut field = [b' '; LABEL_FIELD];
    let kept = label.chars().filter(|c| c.is_ascii_alphanumeric() || matches!(c, ' ' | '-' | '_')).take(LABEL_CHARS);
    for (slot, c) in field.iter_mut().zip(kept) {
        *slot = u8::try_from(c).unwrap_or(b'_');
    }
    field
}

/// Every run on the 0.1 mm grid, without the repeats rounding makes. Rounding positions, not
/// steps, keeps the rounding error from adding up along a run.
fn grid_runs(design: &Design) -> Result<Vec<(usize, Vec<Grid>)>, WriteError> {
    let mut runs = Vec::with_capacity(design.runs.len());
    for run in &design.runs {
        if run.points.is_empty() {
            return Err(WriteError::EmptyRun);
        }
        let mut points: Vec<Grid> = Vec::with_capacity(run.points.len());
        for point in &run.points {
            if !(point.x.is_finite() && point.y.is_finite()) {
                return Err(WriteError::NotFinite);
            }
            if point.x.abs() > MAX_EXTENT_MM || point.y.abs() > MAX_EXTENT_MM {
                return Err(WriteError::TooFar);
            }
            let grid = ((point.x * UNITS_PER_MM).round() as i64, (point.y * UNITS_PER_MM).round() as i64);
            if points.last() != Some(&grid) {
                points.push(grid);
            }
        }
        runs.push((run.colour, points));
    }
    Ok(runs)
}

/// The number of colour blocks, once the runs are known to use them in order.
fn check_colours(design: &Design, runs: &[(usize, Vec<Grid>)]) -> Result<usize, WriteError> {
    if runs.is_empty() {
        return Err(WriteError::Empty);
    }
    if design.colours == 0 || design.colours > MAX_COLOURS {
        return Err(WriteError::ColourCount(design.colours));
    }
    // The first run is in block 0; every later run stays in its predecessor's block or opens
    // the next one.
    let mut expected = 0usize;
    for (index, (colour, _)) in runs.iter().enumerate() {
        if index > 0 && *colour == expected + 1 {
            expected = *colour;
        } else if *colour != expected {
            return Err(WriteError::ColourOrder);
        }
    }
    if expected + 1 != design.colours {
        return Err(WriteError::ColourOrder);
    }
    Ok(design.colours)
}

/// The palette index of each colour block.
fn palette(options: &WriteOptions, colours: usize) -> Result<Vec<u8>, WriteError> {
    if options.palette.is_empty() {
        let entries = usize::from(PALETTE_ENTRIES);
        return Ok((0..colours).map(|block| u8::try_from(block % entries + 1).unwrap_or(1)).collect());
    }
    if options.palette.len() != colours {
        return Err(WriteError::PaletteLength { given: options.palette.len(), colours });
    }
    if let Some(bad) = options.palette.iter().find(|index| **index == 0 || **index > PALETTE_ENTRIES) {
        return Err(WriteError::PaletteIndex(*bad));
    }
    Ok(options.palette.clone())
}

fn bounds(runs: &[(usize, Vec<Grid>)]) -> Option<Bounds> {
    let mut points = runs.iter().flat_map(|(_, points)| points.iter().copied());
    let first = points.next()?;
    let mut bounds = Bounds { min: first, max: first };
    for (x, y) in points {
        bounds.min = (bounds.min.0.min(x), bounds.min.1.min(y));
        bounds.max = (bounds.max.0.max(x), bounds.max.1.max(y));
    }
    Some(bounds)
}

/// A reader for this writer's own files, for tests: it follows the same public description
/// and reports what a machine would be told to do.
#[cfg(test)]
mod testing {
    use super::{FLAG_JUMP, FLAG_TRIM, Grid, LONG_FORM, PEC_FIRST, PEC_SECOND};
    use crate::preview;

    /// One instruction of the stitch list. Positions count from the design's top-left corner.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub(crate) enum Event {
        Stitch(Grid),
        Jump(Grid),
        Trim(Grid),
        ColourChange(u8),
    }

    #[derive(Debug, Clone, PartialEq)]
    pub(crate) struct Decoded {
        /// Where the PEC part starts.
        pub pec: usize,
        pub label: String,
        pub palette: Vec<u8>,
        pub width: i64,
        pub height: i64,
        /// The first needle position the header states.
        pub origin: Grid,
        /// Where the header says the pictures start.
        pub pictures: usize,
        /// The byte after the stitch list's end marker.
        pub stream_end: usize,
        pub events: Vec<Event>,
        pub file_len: usize,
    }

    impl Decoded {
        /// The sewn positions, split wherever the needle moved without sewing or the colour
        /// changed.
        pub(crate) fn sewn_runs(&self) -> Vec<Vec<Grid>> {
            let mut runs = vec![Vec::new()];
            for event in &self.events {
                match event {
                    Event::Stitch(at) => runs.last_mut().unwrap().push(*at),
                    _ if runs.last().is_some_and(|run| !run.is_empty()) => runs.push(Vec::new()),
                    _ => {}
                }
            }
            runs.retain(|run| !run.is_empty());
            runs
        }

        /// The picture at `index`: 0 is the whole design, then one per colour block.
        pub(crate) fn picture<'a>(&self, bytes: &'a [u8], index: usize) -> &'a [u8] {
            let start = self.pictures + index * preview::BYTES;
            &bytes[start..start + preview::BYTES]
        }
    }

    fn coordinate(bytes: &[u8], at: &mut usize) -> (i64, u8) {
        let first = bytes[*at];
        *at += 1;
        if first & LONG_FORM == 0 {
            let value = i64::from(first);
            return (if value >= 0x40 { value - 0x80 } else { value }, 0);
        }
        let second = bytes[*at];
        *at += 1;
        let value = (i64::from(first & 0x0F) << 8) | i64::from(second);
        (if value >= 0x800 { value - 0x1000 } else { value }, first & 0x70)
    }

    pub(crate) fn decode(bytes: &[u8]) -> Decoded {
        assert_eq!(&bytes[..8], b"#PES0001");
        let pec = u32::from_le_bytes(bytes[8..12].try_into().unwrap()) as usize;
        assert_eq!(&bytes[pec..pec + 3], b"LA:");
        let label = String::from_utf8(bytes[pec + 3..pec + 19].to_vec()).unwrap();
        let colours = usize::from(bytes[pec + 48]) + 1;
        let palette = bytes[pec + 49..pec + 49 + colours].to_vec();
        let second = pec + PEC_FIRST;
        let pictures = second + usize::from(bytes[second + 2]) + (usize::from(bytes[second + 3]) << 8) + (usize::from(bytes[second + 4]) << 16);
        let width = i64::from(i16::from_le_bytes([bytes[second + 8], bytes[second + 9]]));
        let height = i64::from(i16::from_le_bytes([bytes[second + 10], bytes[second + 11]]));
        let mut at = second + 16;
        let (origin_x, flags_x) = coordinate(bytes, &mut at);
        let (origin_y, flags_y) = coordinate(bytes, &mut at);
        assert_eq!((flags_x, flags_y), (FLAG_JUMP, FLAG_JUMP));
        assert_eq!(at, second + PEC_SECOND);
        let mut position = (origin_x, origin_y);
        let mut events = Vec::new();
        loop {
            match bytes[at] {
                0xFF => {
                    at += 1;
                    break;
                }
                0xFE => {
                    assert_eq!(bytes[at + 1], 0xB0);
                    events.push(Event::ColourChange(bytes[at + 2]));
                    at += 3;
                }
                _ => {
                    let (dx, flags_x) = coordinate(bytes, &mut at);
                    let (dy, flags_y) = coordinate(bytes, &mut at);
                    assert_eq!(flags_x, flags_y, "both coordinates carry the same command");
                    position = (position.0 + dx, position.1 + dy);
                    events.push(match flags_x {
                        0 => Event::Stitch(position),
                        FLAG_JUMP => Event::Jump(position),
                        FLAG_TRIM => Event::Trim(position),
                        other => panic!("unknown command bits {other:#x}"),
                    });
                }
            }
        }
        Decoded { pec, label, palette, width, height, origin: (origin_x, origin_y), pictures, stream_end: at, events, file_len: bytes.len() }
    }
}

#[cfg(test)]
mod tests {
    use super::testing::{Decoded, Event, decode};
    use super::*;
    use crate::Run;
    use kurbo::Point;

    fn run(colour: usize, points: &[(f64, f64)]) -> Run {
        Run { colour, points: points.iter().map(|&(x, y)| Point::new(x, y)).collect() }
    }

    fn written(design: &Design) -> (Written, Decoded) {
        let written = write(design, &WriteOptions::default()).unwrap();
        let decoded = decode(&written.bytes);
        (written, decoded)
    }

    /// The grid positions a run should come back at, counted from the design's corner.
    fn expected(design: &Design) -> Vec<Vec<Grid>> {
        let all: Vec<Grid> =
            design.runs.iter().flat_map(|r| r.points.iter()).map(|p| ((p.x * 10.0).round() as i64, (p.y * 10.0).round() as i64)).collect();
        let min_x = all.iter().map(|p| p.0).min().unwrap();
        let min_y = all.iter().map(|p| p.1).min().unwrap();
        design
            .runs
            .iter()
            .map(|r| {
                let mut points: Vec<Grid> =
                    r.points.iter().map(|p| ((p.x * 10.0).round() as i64 - min_x, (p.y * 10.0).round() as i64 - min_y)).collect();
                points.dedup();
                points
            })
            .collect()
    }

    fn two_colours() -> Design {
        Design {
            runs: vec![
                run(0, &[(10.0, 10.0), (12.5, 10.0), (15.0, 10.0), (15.0, 12.5)]),
                run(0, &[(40.0, 30.0), (37.5, 30.0), (35.0, 27.5)]),
                run(1, &[(20.0, 50.0), (22.0, 52.0), (24.0, 50.0)]),
            ],
            colours: 2,
        }
    }

    /// What [`crate::read`] gives for a written file, without the repeat at each run's start.
    fn read_back(bytes: &[u8]) -> Design {
        let format = crate::Format::detect("design.pes", bytes).unwrap();
        let mut design = crate::read(format, bytes).unwrap();
        for run in &mut design.runs {
            run.points.dedup();
        }
        design
    }

    /// `n` stitches back and forth between two neighbouring grid positions at height `y`.
    fn zigzag(colour: usize, n: usize, y: f64) -> Run {
        Run::new(colour, (0..n).map(|i| Point::new(if i % 2 == 0 { 0.0 } else { 0.1 }, y)).collect())
    }

    #[test]
    fn a_file_at_the_record_limit_reads_back_and_one_record_more_is_refused() {
        let options = WriteOptions::default();
        let readable = |design: &Design| {
            let written = write(design, &options).unwrap();
            assert!(crate::read(crate::Format::Pes, &written.bytes).is_ok());
        };
        // One run from the corner: the header's jump, then one record per stitch.
        readable(&Design::new(vec![zigzag(0, MAX_STITCHES - 1, 0.0)], 1));
        assert_eq!(write(&Design::new(vec![zigzag(0, MAX_STITCHES, 0.0)], 1), &options), Err(WriteError::TooManyStitches));
        // A colour change and a jump between the runs count too.
        let first = 1_000;
        let second = MAX_STITCHES - 3 - first;
        readable(&Design::new(vec![zigzag(0, first, 0.0), zigzag(1, second, 5.0)], 2));
        assert_eq!(write(&Design::new(vec![zigzag(0, first, 0.0), zigzag(1, second + 1, 5.0)], 2), &options), Err(WriteError::TooManyStitches));
    }

    #[test]
    fn runs_that_meet_stay_separate_runs() {
        // The second run starts where the first ends, the third where the second ends once both
        // are on the grid, and the fourth is the next colour, starting where the third ends.
        let design = Design::new(
            vec![
                run(0, &[(0.0, 0.0), (2.0, 0.0), (4.0, 0.0)]),
                run(0, &[(4.0, 0.0), (4.0, 2.0), (4.0, 4.0)]),
                run(0, &[(4.02, 4.01), (6.0, 4.0)]),
                run(1, &[(6.0, 4.0), (6.0, 6.0)]),
            ],
            2,
        );
        for travel in [Travel::Trim, Travel::Jump] {
            let written = write(&design, &WriteOptions { travel, ..WriteOptions::default() }).unwrap();
            let decoded = decode(&written.bytes);
            assert_eq!(decoded.sewn_runs(), expected(&design));
            let read = read_back(&written.bytes);
            assert_eq!(read.runs.iter().map(|r| r.colour).collect::<Vec<_>>(), [0, 0, 0, 1]);
            // The two boundaries inside the first colour are marked on the spot, with the
            // travel asked for; the colour change needs no mark of its own.
            let on_the_spot: Vec<Event> =
                decoded.events.windows(2).filter(|pair| !matches!(pair[1], Event::Stitch(_) | Event::ColourChange(_))).map(|pair| pair[1]).collect();
            let expected_marks = match travel {
                Travel::Trim => vec![Event::Trim((40, 0)), Event::Trim((40, 40))],
                Travel::Jump => vec![Event::Jump((40, 0)), Event::Jump((40, 40))],
            };
            assert_eq!(on_the_spot, expected_marks);
        }
    }

    #[test]
    fn the_reader_gives_a_written_file_back() {
        let design = two_colours();
        let (written, _) = written(&design);
        let read = read_back(&written.bytes);
        assert_eq!(read.colours, design.colours);
        assert_eq!(read.runs.iter().map(|r| r.colour).collect::<Vec<_>>(), design.runs.iter().map(|r| r.colour).collect::<Vec<_>>());
        // The reader counts from where the stitch list starts, which is the design's corner.
        let on_grid: Vec<Vec<Grid>> =
            read.runs.iter().map(|r| r.points.iter().map(|p| ((p.x * 10.0).round() as i64, (p.y * 10.0).round() as i64)).collect()).collect();
        assert_eq!(on_grid, expected(&design));
    }

    #[test]
    fn a_file_read_and_written_again_is_the_same_file() {
        for travel in [Travel::Trim, Travel::Jump] {
            let options = WriteOptions { label: "again".into(), palette: vec![7, 3], travel };
            let first = write(&two_colours(), &options).unwrap();
            let format = crate::Format::detect("design.pes", &first.bytes).unwrap();
            let read = crate::read(format, &first.bytes).unwrap();
            let second = write(&read, &options).unwrap();
            assert_eq!(second.bytes, first.bytes);
        }
    }

    #[test]
    fn stitches_come_back_where_the_design_put_them() {
        let design = two_colours();
        let (written, decoded) = written(&design);
        assert_eq!(decoded.sewn_runs(), expected(&design));
        assert_eq!(written.stitches, 10);
        assert_eq!(written.stitches_per_colour, [7, 3]);
        assert_eq!(written.stitches, decoded.events.iter().filter(|e| matches!(e, Event::Stitch(_))).count());
    }

    #[test]
    fn steps_of_every_size_and_sign_survive() {
        // Steps across the one-byte limit, the two-byte limit and both signs, in 0.1 mm.
        let steps: [(i64, i64); 9] = [(63, -63), (64, 0), (-64, 1), (0, -64), (2047, -2047), (-2047, 2047), (1, 1), (-1, -1), (300, -5)];
        let mut at = (0i64, 0i64);
        let mut points = vec![(0.0, 0.0)];
        for (dx, dy) in steps {
            at = (at.0 + dx, at.1 + dy);
            points.push((at.0 as f64 / 10.0, at.1 as f64 / 10.0));
        }
        let design = Design { runs: vec![run(0, &points)], colours: 1 };
        let (_, decoded) = written(&design);
        assert_eq!(decoded.sewn_runs(), expected(&design));
    }

    #[test]
    fn the_header_agrees_with_the_bytes_that_follow() {
        let design = two_colours();
        let (written, decoded) = written(&design);
        assert_eq!(decoded.pec, 22);
        assert_eq!(decoded.palette, written.palette);
        assert_eq!(decoded.palette.len(), 2);
        assert_ne!(decoded.palette[0], decoded.palette[1]);
        // The pictures start right after the stitch list, and nothing follows them.
        assert_eq!(decoded.pictures, decoded.stream_end);
        assert_eq!(decoded.file_len, decoded.pictures + 3 * preview::BYTES);
        // The stated size is the stitches' extent, and the list is stated to start at the
        // design's corner.
        let sewn = decoded.sewn_runs();
        let xs = sewn.iter().flatten().map(|p| p.0);
        let ys = sewn.iter().flatten().map(|p| p.1);
        assert_eq!(decoded.width, xs.clone().max().unwrap());
        assert_eq!(decoded.height, ys.clone().max().unwrap());
        assert_eq!((xs.min().unwrap(), ys.min().unwrap()), (0, 0));
        assert_eq!(decoded.origin, (0, 0));
        assert!((written.width_mm - 30.0).abs() < 1e-9);
        assert!((written.height_mm - 42.0).abs() < 1e-9);
    }

    #[test]
    fn colour_blocks_stop_the_machine_and_runs_are_trimmed_apart() {
        let design = two_colours();
        let (_, decoded) = written(&design);
        let changes: Vec<u8> = decoded
            .events
            .iter()
            .filter_map(|e| match e {
                Event::ColourChange(toggle) => Some(*toggle),
                _ => None,
            })
            .collect();
        assert_eq!(changes, [2]);
        // Between the two runs of the first colour the thread is cut; after the colour change
        // the move is a plain jump.
        let moves: Vec<&Event> = decoded.events.iter().filter(|e| matches!(e, Event::Jump(_) | Event::Trim(_))).collect();
        assert!(matches!(moves[0], Event::Trim(_)), "{moves:?}");
        assert!(matches!(moves[1], Event::Jump(_)), "{moves:?}");

        let jumping = write(&design, &WriteOptions { travel: Travel::Jump, ..WriteOptions::default() }).unwrap();
        assert!(decode(&jumping.bytes).events.iter().all(|e| !matches!(e, Event::Trim(_))));
    }

    #[test]
    fn colour_change_markers_alternate() {
        let design = Design { runs: (0..4).map(|c| run(c, &[(c as f64 * 5.0, 0.0), (c as f64 * 5.0, 3.0)])).collect(), colours: 4 };
        let (_, decoded) = written(&design);
        let changes: Vec<u8> = decoded
            .events
            .iter()
            .filter_map(|e| match e {
                Event::ColourChange(toggle) => Some(*toggle),
                _ => None,
            })
            .collect();
        assert_eq!(changes, [2, 1, 2]);
    }

    #[test]
    fn a_long_move_is_split_and_a_long_stitch_is_refused() {
        let far = Design { runs: vec![run(0, &[(0.0, 0.0), (2.0, 0.0)]), run(0, &[(900.0, 700.0), (902.0, 700.0)])], colours: 1 };
        let (_, decoded) = written(&far);
        assert_eq!(decoded.sewn_runs(), expected(&far));
        let mut at = (20, 0);
        let mut moves = 0;
        for event in &decoded.events {
            if let Event::Jump(to) | Event::Trim(to) = event {
                assert!((to.0 - at.0).abs() <= 2047 && (to.1 - at.1).abs() <= 2047);
                at = *to;
                moves += 1;
            }
        }
        assert!(moves > 1, "one step cannot span 900 mm");

        let long = Design { runs: vec![run(0, &[(0.0, 0.0), (300.0, 0.0)])], colours: 1 };
        assert!(matches!(write(&long, &WriteOptions::default()), Err(WriteError::StitchTooLong { .. })));
    }

    #[test]
    fn a_first_stitch_far_from_the_corner_is_still_reached() {
        // The first needle position is 600 mm right of the design's left edge: further than
        // one move can go.
        let design = Design { runs: vec![run(0, &[(600.0, 250.0), (598.0, 250.0), (0.0, 0.0)])], colours: 1 };
        let far = Design { runs: vec![run(0, &[(600.0, 250.0), (598.0, 250.0)]), run(0, &[(0.0, 0.0), (2.0, 0.0)])], colours: 1 };
        assert!(write(&design, &WriteOptions::default()).is_err());
        let (_, decoded) = written(&far);
        assert_eq!(decoded.sewn_runs(), expected(&far));
        let leading = decoded.events.iter().take_while(|event| matches!(event, Event::Jump(_))).count();
        assert!(leading > 1, "{leading} jumps lead to the first stitch");
    }

    #[test]
    fn the_label_is_plain_ascii_of_limited_length() {
        let design = two_colours();
        let named = write(&design, &WriteOptions { label: "Füße/Blüte motif 2026".into(), ..WriteOptions::default() }).unwrap();
        let label = decode(&named.bytes).label;
        assert_eq!(label.len(), 16);
        assert!(label.is_ascii());
        assert_eq!(label.trim_end(), "FeBlte m");
    }

    #[test]
    fn pictures_show_the_whole_design_and_each_colour() {
        let design = two_colours();
        let (written, decoded) = written(&design);
        let ink = |index: usize| -> u32 { decoded.picture(&written.bytes, index).iter().map(|b| b.count_ones()).sum() };
        assert!(ink(1) > 0 && ink(2) > 0);
        assert!(ink(0) >= ink(1).max(ink(2)));
        assert_ne!(decoded.picture(&written.bytes, 1), decoded.picture(&written.bytes, 2));
    }

    #[test]
    fn a_chosen_palette_is_written_and_a_bad_one_refused() {
        let design = two_colours();
        let chosen = write(&design, &WriteOptions { palette: vec![20, 5], ..WriteOptions::default() }).unwrap();
        assert_eq!(decode(&chosen.bytes).palette, [20, 5]);
        for palette in [vec![20], vec![0, 5], vec![20, 65]] {
            assert!(write(&design, &WriteOptions { palette: palette.clone(), ..WriteOptions::default() }).is_err(), "{palette:?}");
        }
    }

    #[test]
    fn designs_that_cannot_be_written_are_errors() {
        let options = WriteOptions::default();
        let cases: Vec<(Design, WriteError)> = vec![
            (Design::default(), WriteError::Empty),
            (Design { runs: vec![run(0, &[])], colours: 1 }, WriteError::EmptyRun),
            (Design { runs: vec![run(0, &[(0.0, f64::NAN), (1.0, 1.0)])], colours: 1 }, WriteError::NotFinite),
            (Design { runs: vec![run(0, &[(0.0, f64::INFINITY), (1.0, 1.0)])], colours: 1 }, WriteError::NotFinite),
            (Design { runs: vec![run(0, &[(0.0, 1e9), (1.0, 1.0)])], colours: 1 }, WriteError::TooFar),
            (Design { runs: vec![run(1, &[(0.0, 0.0), (1.0, 1.0)])], colours: 2 }, WriteError::ColourOrder),
            (Design { runs: vec![run(0, &[(0.0, 0.0), (1.0, 1.0)]), run(2, &[(0.0, 0.0), (1.0, 1.0)])], colours: 3 }, WriteError::ColourOrder),
            (Design { runs: vec![run(1, &[(0.0, 0.0), (1.0, 1.0)]), run(0, &[(0.0, 0.0), (1.0, 1.0)])], colours: 2 }, WriteError::ColourOrder),
            (Design { runs: vec![run(0, &[(0.0, 0.0), (1.0, 1.0)])], colours: 2 }, WriteError::ColourOrder),
            (Design { runs: vec![run(0, &[(0.0, 0.0), (1.0, 1.0)])], colours: 0 }, WriteError::ColourCount(0)),
            (Design { runs: vec![run(0, &[(0.0, 0.0), (1.0, 1.0)])], colours: 256 }, WriteError::ColourCount(256)),
        ];
        for (design, error) in cases {
            assert_eq!(write(&design, &options), Err(error), "{design:?}");
        }
        // Wider than the header's size field can state.
        let wide = Design { runs: vec![run(0, &[(0.0, 0.0), (1.0, 0.0)]), run(0, &[(4000.0, 0.0), (4001.0, 0.0)])], colours: 1 };
        assert!(matches!(write(&wide, &options), Err(WriteError::TooLarge { .. })));
    }

    #[test]
    fn positions_closer_than_the_grid_become_one_stitch() {
        let design = Design { runs: vec![run(0, &[(0.0, 0.0), (0.01, 0.02), (0.03, 0.0), (5.0, 0.0)])], colours: 1 };
        let (written, decoded) = written(&design);
        assert_eq!(written.stitches, 2);
        assert_eq!(decoded.sewn_runs(), [vec![(0, 0), (50, 0)]]);
    }
}
