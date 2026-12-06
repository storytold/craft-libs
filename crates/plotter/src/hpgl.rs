//! HP-GL, the subset every cutter that speaks it understands (`IN`, `SP`, `PU`, `PD`, which is
//! also valid HP-GL/2): Roland, USCutter and many unbranded sign cutters, and Graphtec machines in
//! HP-GL mode.
//!
//! The stream is `IN;`, then per operation `SP<holder>;` and per path `PUx,y;` to its start and
//! one `PDx,y,…;` through the rest, then `PU;` and `SP0;`. One command per line. The origin is
//! bottom-left and y points up, so the design is flipped about its bottom edge.
//!
//! After `SP`, an operation that sets them gets `VS<speed>;`, `FS<force>;` and `AS<acceleration>;`
//! in the device's own steps. An unset value is not sent, so the machine keeps the value it is
//! using: its panel's, or the one an earlier operation in the stream sent. A job cut in more than
//! one band is refused when an operation that leaves one of these values unset cuts in a later
//! band before another operation sets it. A [`Setup`] adds
//! the blade offset (`FC`), media feeds (`PG`) and band tiling, with `PU;` before each feed
//! between bands. The default [`Setup`] adds nothing, so
//! [`encode`] writes the plain stream.

/// Byte-oriented HP-GL/2 lexer, including PCL/PJL framing and encoded polylines.
pub mod lex;
/// HP-GL import: VectorCraft's reader, without its document types.
pub mod read;

use crate::{Command, Error, Framing, Job, MAX_POINTS, Operation, Path, Prepared, Program, clip_band, units, y_up};

pub mod plot;
pub mod write;

pub use read::{Drawing, ReadError, is_hpgl};

/// Instructions the reader knows and draws nothing for (their parameters are read and dropped).
const IGNORED: &[[u8; 2]] = &[
    *b"AC", *b"AD", *b"AF", *b"AH", *b"AP", *b"AS", *b"CA", *b"CF", *b"CM", *b"CP", *b"CS", *b"CT", *b"CV", *b"DC", *b"DI", *b"DL", *b"DP", *b"DR",
    *b"DS", *b"DV", *b"EC", *b"ES", *b"FI", *b"FN", *b"FS", *b"GM", *b"IM", *b"IV", *b"KY", *b"LM", *b"LO", *b"MC", *b"MG", *b"MT", *b"NR", *b"OA",
    *b"OC", *b"OD", *b"OE", *b"OF", *b"OG", *b"OH", *b"OI", *b"OL", *b"OP", *b"OS", *b"OT", *b"OW", *b"PB", *b"PP", *b"PS", *b"PT", *b"QL", *b"RF",
    *b"RP", *b"SA", *b"SB", *b"SD", *b"SG", *b"SI", *b"SL", *b"SR", *b"SS", *b"ST", *b"SV", *b"TD", *b"TL", *b"TR", *b"UC", *b"VA", *b"VN", *b"VS",
];

/// Instructions the reader plays.
const PLAYED: &[[u8; 2]] = &[
    *b"AA", *b"AR", *b"AT", *b"BL", *b"BP", *b"BR", *b"BZ", *b"CI", *b"CO", *b"CR", *b"DF", *b"DT", *b"EA", *b"EP", *b"ER", *b"EW", *b"FP", *b"FR",
    *b"FT", *b"IN", *b"IP", *b"IR", *b"IW", *b"LA", *b"LB", *b"LT", *b"NP", *b"PA", *b"PC", *b"PD", *b"PE", *b"PG", *b"PM", *b"PR", *b"PU", *b"PW",
    *b"RA", *b"RO", *b"RR", *b"RT", *b"SC", *b"SM", *b"SP", *b"UL", *b"WD", *b"WG", *b"WU", *b"XT", *b"YT",
];

/// Instructions a plot file starts with.
const FIRST: &[[u8; 2]] = &[
    *b"IN", *b"DF", *b"BP", *b"CO", *b"PS", *b"SP", *b"PU", *b"PD", *b"PA", *b"PR", *b"IP", *b"IR", *b"SC", *b"NP", *b"PC", *b"PW", *b"WU", *b"RO",
    *b"QL", *b"MC", *b"PP", *b"TR", *b"CR", *b"LT", *b"LA", *b"FT", *b"VS", *b"FS", *b"AC", *b"PG", *b"PE", *b"DT",
];

/// Plotter units per mm (1 plu = 0.025 mm).
pub const UNITS_PER_MM: f64 = 40.0;

/// Largest blade offset [`Setup::blade_offset`] sends, mm. This is the crate's own bound on input.
pub const MAX_BLADE_OFFSET_MM: f64 = 2.0;
/// Largest media feed and band length, mm. This is the crate's own bound on input.
pub const MAX_FEED_MM: f64 = 10_000.0;
/// Most bands a job may be split into.
pub const MAX_BANDS: usize = 256;

/// What an HP-GL program sends besides the job's paths and tool settings. All mm. The default
/// sends none of it.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Setup {
    /// Send each blade operation's [`ToolSettings::blade_offset_mm`](crate::ToolSettings) after its
    /// tool settings, as `FC<offset>,0;` in 0.025 mm units (0..=[`MAX_BLADE_OFFSET_MM`]). Pens get
    /// none.
    pub blade_offset: bool,
    /// Feed the media this far before the first cut (`PG`; 0 = no feed).
    pub feed_before_mm: f64,
    /// Feed the media this far after the last cut, after `SP0;` (`PG`; 0 = no feed).
    pub feed_after_mm: f64,
    /// Cut the design in bands this long, rounded to whole plotter units (a length that rounds to
    /// 0 is refused), along the feed (down) axis, from its top edge, with a
    /// feed of one band length between two bands (0 = one band). Each band is flipped about its
    /// own bottom edge, one band length below its top, so the origin moves by the feed from band
    /// to band. A design that fits in one band gives the program without bands.
    pub band_mm: f64,
}

impl Setup {
    fn check(&self) -> Result<(), Error> {
        let in_range = |v: f64| (0.0..=MAX_FEED_MM).contains(&v);
        if let Some(&v) = [self.feed_before_mm, self.feed_after_mm].iter().find(|v| !in_range(**v)) {
            return Err(Error::Feed(v));
        }
        if !in_range(self.band_mm) {
            return Err(Error::Band(self.band_mm));
        }
        Ok(())
    }
}

/// Encodes `job` as HP-GL with the default [`Setup`]. A job with no geometry gives an empty
/// program.
pub fn encode(job: &Job) -> Result<Program, Error> {
    encode_with(&Setup::default(), job)
}

/// Encodes `job` as HP-GL with `setup`'s blade offset, feeds and bands. A job with no geometry
/// gives an empty program. A setup value out of range refuses the job.
pub fn encode_with(setup: &Setup, job: &Job) -> Result<Program, Error> {
    job.check()?;
    setup.check()?;
    if setup.blade_offset {
        let mut offsets = job.operations.iter().filter(|op| !op.pen).map(|op| op.settings.blade_offset_mm);
        if let Some(v) = offsets.find(|v| !(0.0..=MAX_BLADE_OFFSET_MM).contains(v)) {
            return Err(Error::BladeOffset(v));
        }
    }
    // Bands are whole plotter units long, so the clipped bands and the feeds between them agree.
    let band_mm = units(setup.band_mm, UNITS_PER_MM) as f64 / UNITS_PER_MM;
    if setup.band_mm > 0.0 && band_mm == 0.0 {
        return Err(Error::Band(setup.band_mm));
    }
    let Some(prepared) = job.prepare()? else {
        return Ok(Program::default());
    };
    let bbox_mm = prepared.bbox_mm;
    let bands = bands(prepared, band_mm)?;
    mixed_settings(job, &bands)?;
    let mut c = vec![Command::Raw("IN;".to_string())];
    feed(&mut c, setup.feed_before_mm);
    for (k, (bottom, operations)) in bands.into_iter().enumerate() {
        if k > 0 {
            // Lift the blade so the feed between bands does not drag it across the media.
            c.push(Command::Raw("PU;".to_string()));
            feed(&mut c, band_mm);
        }
        let p = y_up(job, bottom, UNITS_PER_MM);
        for (op, paths) in job.operations.iter().zip(&operations) {
            c.push(Command::Raw(format!("SP{};", op.holder)));
            tool(setup, op, &mut c);
            for path in paths {
                let Some((first, rest)) = path.split_first() else {
                    continue;
                };
                let (x, y) = p(first);
                c.push(Command::Raw(format!("PU{x},{y};")));
                let pts: Vec<String> = rest
                    .iter()
                    .map(|q| {
                        let (x, y) = p(q);
                        format!("{x},{y}")
                    })
                    .collect();
                c.push(Command::Raw(format!("PD{};", pts.join(","))));
            }
        }
    }
    c.push(Command::Raw("PU;".to_string()));
    c.push(Command::Raw("SP0;".to_string()));
    feed(&mut c, setup.feed_after_mm);
    Ok(Program { commands: c, bbox_mm: Some(bbox_mm), framing: Framing::Newline, registration_wait: None })
}

/// Refuses a banded job where an operation that leaves a speed, force or acceleration unset cuts
/// in a band after the first, before any operation sets that value, while a later operation sets
/// it. The first band cuts it with the panel's value and the later band with the value the later
/// operation sent. An unset operation after one that sets the value gets that value in every band.
fn mixed_settings(job: &Job, bands: &[Band]) -> Result<(), Error> {
    let set = |op: &Operation| [op.settings.speed.is_some(), op.settings.force.is_some(), op.settings.acceleration.is_some()];
    for (i, name) in ["speed", "force", "acceleration"].into_iter().enumerate() {
        // The program sends only the operations each band holds (a bounding-box job, its first).
        for (_, operations) in bands.iter().skip(1) {
            let sent = job.operations.iter().zip(operations);
            let Some(setter) = sent.clone().position(|(op, _)| set(op)[i]) else {
                break;
            };
            if sent.take(setter).any(|(_, paths)| !paths.is_empty()) {
                return Err(Error::BandSettings(name));
            }
        }
    }
    Ok(())
}

/// `VS`, `FS` and `AS` for the values an operation sets, then `FC` when the setup asks for it.
fn tool(setup: &Setup, op: &Operation, c: &mut Vec<Command>) {
    let s = &op.settings;
    for (name, value) in [("VS", s.speed), ("FS", s.force), ("AS", s.acceleration)] {
        if let Some(v) = value {
            c.push(Command::Raw(format!("{name}{v};")));
        }
    }
    if setup.blade_offset && !op.pen {
        c.push(Command::Raw(format!("FC{},0;", units(s.blade_offset_mm, UNITS_PER_MM))));
    }
}

/// `PG<n>;` feeding the media `mm` in plotter units, when `mm` is not 0.
fn feed(c: &mut Vec<Command>, mm: f64) {
    if mm > 0.0 {
        c.push(Command::Raw(format!("PG{};", units(mm, UNITS_PER_MM))));
    }
}

/// A band's bottom edge (mm, down) and its operations' paths.
type Band = (f64, Vec<Vec<Path>>);

/// Each band, top band first. One band holding everything when `band_mm` is 0.
fn bands(prepared: Prepared, band_mm: f64) -> Result<Vec<Band>, Error> {
    let (top, bottom) = (prepared.bbox_mm.0, prepared.bbox_mm.2);
    if band_mm <= 0.0 {
        return Ok(vec![(bottom, prepared.operations)]);
    }
    // Counted in whole plotter units, so a height that is a whole number of bands is not pushed
    // into one more band by a rounding error in millimetres.
    let height = ((bottom - top) * UNITS_PER_MM).round();
    let count = (height / (band_mm * UNITS_PER_MM).round()).ceil().max(1.0);
    if count > MAX_BANDS as f64 {
        return Err(Error::TooManyBands(if count >= usize::MAX as f64 { usize::MAX } else { count as usize }));
    }
    let count = count as usize;
    let mut made = 0usize;
    let mut out = Vec::with_capacity(count);
    for k in 0..count {
        let last = k + 1 == count;
        let y0 = top + band_mm * k as f64;
        let edge = top + band_mm * (k + 1) as f64;
        // Every band, the last included, is placed by its full-length bottom edge, so each band's
        // origin moves by exactly the feed between bands. A single band keeps the design's own.
        let frame = if count == 1 { bottom } else { edge };
        let y1 = if last { bottom } else { edge };
        let mut operations = Vec::with_capacity(prepared.operations.len());
        for paths in &prepared.operations {
            let mut clipped = Vec::new();
            for path in paths {
                let (runs, n) = clip_band(path, y0, y1, last);
                made = made.saturating_add(n);
                if made > MAX_POINTS {
                    return Err(Error::TooManyBandPoints(made));
                }
                clipped.extend(runs);
            }
            operations.push(clipped);
        }
        out.push((frame, operations));
    }
    Ok(out)
}
