//! Print-and-cut on Summa cutters with OPOS marks: the sensor reads printed marks and the cutter
//! fits the contour to them. [`Marks`] is the printed layout, [`Marks::rects`] is what to print, and
//! [`encode`] writes the marker parameters in the cutter's encapsulated language followed by the
//! DM/PL contour. A [`Run`] says whether that is one sheet, sheet after sheet, or copies on a roll.
//!
//! The marks are black squares in two columns, with the same number of rows in each, equally
//! spaced. Page coordinates are the crate's (`x` right, `y` down, millimetres). The cutter's origin
//! is the lower right corner of the lower right mark ([`Marks::origin`]); its X runs up the page,
//! along the feed, and its Y runs left, across the media.
//!
//! What the printing side has to keep, and this module can't check: white around each mark for 3 to
//! 4 times its size, at least 10 mm (better 20 mm) from the marks to the media's edges, and on
//! sheets at least 80 mm past the last row. The user sets the sensor near the origin mark when the
//! cutter asks.
//!
//! From Summa's programmer's guide, sections 2.1, 3 and 4. Not tried on a cutter.

use std::fmt::Write;

use kurbo::Rect;

use crate::{Command, Framing, Job, Program, units};

/// Device units per mm: 0.025 mm, for the marker parameters and for DM/PL data under `ECN`.
pub const UNITS_PER_MM: f64 = 40.0;
/// Longest distance between two copies on a roll (`RECUT_OFFSET`), mm.
pub const MAX_RECUT_OFFSET_MM: u32 = 4000;

/// Start of the cutter's command interpreter; `END.` leaves it.
const ENCAPSULATION: &str = "\x1b;@:";

/// Why nothing was encoded.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    #[error(transparent)]
    Job(#[from] crate::Error),
    #[error("mark size {0} mm outside 2..=10")]
    MarkSize(f64),
    #[error("mark distance across the media {0} mm outside 30..=1600")]
    Across(f64),
    #[error("mark distance along the media {0} mm outside 30..=1300")]
    Along(f64),
    #[error("{0} mark rows outside 2..=64")]
    Rows(u32),
    #[error("the position of the origin mark is not finite")]
    Origin,
    #[error("roll offset {0} mm outside 0..={MAX_RECUT_OFFSET_MM}")]
    RecutOffset(u32),
    #[error("roll replay needs a contour under 14 MB, got {0} bytes")]
    RecutSize(usize),
}

/// The printed marks. Sizes and distances are rounded to 0.025 mm, both in the commands and in
/// [`Marks::rects`].
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub struct Marks {
    /// Page position of the lower right corner of the lower right mark.
    pub origin: (f64, f64),
    /// Distance between the two columns, from lower right corner to lower right corner, 30 to
    /// 1600 mm.
    pub across_mm: f64,
    /// Distance between neighbouring rows, measured the same way, 30 to 1300 mm. The guide advises
    /// 400 mm and at most 1000 mm.
    pub along_mm: f64,
    /// Marks in each column, 2 to 64.
    pub rows: u32,
    /// Side of each square mark, 2 to 10 mm. The guide advises 3 mm, the default.
    pub size_mm: f64,
}

/// [`Marks`] lengths in device units, all in range.
struct Checked {
    size: i64,
    across: i64,
    along: i64,
}

impl Marks {
    /// A layout of 3 mm marks.
    pub fn new(origin: (f64, f64), across_mm: f64, along_mm: f64, rows: u32) -> Self {
        Marks { origin, across_mm, along_mm, rows, size_mm: 3.0 }
    }

    fn checked(&self) -> Result<Checked, Error> {
        // A value that is not finite rounds to 0 or saturates, both outside every range.
        let within = |mm: f64, min: i64, max: i64, refused: fn(f64) -> Error| {
            let u = units(mm, UNITS_PER_MM);
            if (min..=max).contains(&u) { Ok(u) } else { Err(refused(mm)) }
        };
        let size = within(self.size_mm, 80, 400, Error::MarkSize)?;
        let across = within(self.across_mm, 1200, 64_000, Error::Across)?;
        let along = within(self.along_mm, 1200, 52_000, Error::Along)?;
        if !(2..=64).contains(&self.rows) {
            return Err(Error::Rows(self.rows));
        }
        if !(self.origin.0.is_finite() && self.origin.1.is_finite()) {
            return Err(Error::Origin);
        }
        Ok(Checked { size, across, along })
    }

    /// The black squares to print, in page millimetres: row by row from the origin mark's row up
    /// the page, the right mark first.
    pub fn rects(&self) -> Result<Vec<Rect>, Error> {
        let Checked { size, across, along } = self.checked()?;
        let mm = |u: i64| u as f64 / UNITS_PER_MM;
        let (size, across, along, (ox, oy)) = (mm(size), mm(across), mm(along), self.origin);
        Ok((0..self.rows)
            .flat_map(|row| {
                let bottom = oy - f64::from(row) * along;
                [ox, ox - across].map(|right| Rect::new(right - size, bottom - size, right, bottom))
            })
            .collect())
    }

    /// How far apart to print the copies of a [`Run::Roll`] job, origin mark to origin mark, mm:
    /// each copy lies this far further up the page than the one before. This reads `RECUT_OFFSET`
    /// as the distance from the last row of one copy to the first row of the next (section 4.6.2).
    /// Section 2.1.9 counts it from the last line cut instead, so try two copies on scrap.
    pub fn roll_pitch_mm(&self, offset_mm: u32) -> Result<f64, Error> {
        let along = self.checked()?.along;
        check_offset(offset_mm)?;
        Ok(f64::from(self.rows - 1) * (along as f64 / UNITS_PER_MM) + f64::from(offset_mm))
    }
}

fn check_offset(offset_mm: u32) -> Result<(), Error> {
    if offset_mm > MAX_RECUT_OFFSET_MM {
        return Err(Error::RecutOffset(offset_mm));
    }
    Ok(())
}

/// How often the cutter cuts the job it is sent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[non_exhaustive]
pub enum Run {
    /// One sheet.
    #[default]
    Once,
    /// The same job on following sheets, without sending it again: after each sheet the user loads
    /// the next one, and the cutter reads its marks and cuts. It goes on until the user presses
    /// RESET on the cutter.
    Sheets,
    /// The same job printed several times on a roll, cut without sending it again. The guide
    /// describes this for jobs under 14 MB.
    Roll {
        /// How often the cutter cuts the job again after the first time: one less than the number
        /// of printed copies.
        recuts: u32,
        /// `RECUT_OFFSET`, whole mm, at most [`MAX_RECUT_OFFSET_MM`]. See [`Marks::roll_pitch_mm`].
        offset_mm: u32,
    },
}

/// Encodes the marker parameters and the contour of `job`, whose paths are in page millimetres on
/// the page [`Marks::origin`] is on. Commands go out with newlines between them; the DM/PL data is
/// one line, its words separated by spaces as in the guide's samples. A job with no geometry gives
/// an empty program. Paths below or right of the origin mark give negative coordinates, sent as they
/// are; the guide does not say whether the cutter takes them.
///
/// Passes, overcut and `bbox_only` apply. Tool holders, force, speed and the job's media offsets and
/// [`Job::registration`] do not: the marks alone place the cut.
pub fn encode(marks: &Marks, job: &Job, run: Run) -> Result<Program, Error> {
    let Checked { size, across, along } = marks.checked()?;
    if let Run::Roll { offset_mm, .. } = run {
        check_offset(offset_mm)?;
    }
    // `prepare` would shift the paths to the origin of `Job::registration`, which has no say here.
    let unshifted = Job { registration: None, ..job.clone() };
    let Some(prepared) = unshifted.prepare()? else {
        return Ok(Program::default());
    };

    let (ox, oy) = marks.origin;
    let point = |&(x, y): &(f64, f64)| (units(oy - y, UNITS_PER_MM), units(ox - x, UNITS_PER_MM));

    let mut data = String::from(";:ECN A");
    let mut top = 0;
    for path in prepared.operations.iter().flatten() {
        let Some((first, rest)) = path.split_first() else {
            continue;
        };
        let (x, y) = point(first);
        top = top.max(x);
        // Writing to a `String` cannot fail.
        let _ = write!(data, " U {x} {y} D");
        for q in rest {
            let (x, y) = point(q);
            top = top.max(x);
            let _ = write!(data, " {x} {y}");
        }
    }
    // Park past the cut. On a roll `e` also moves the origin on to the next copy.
    let end = if matches!(run, Run::Roll { .. }) { "e @" } else { "@" };
    let _ = write!(data, " U {top} 0 {end}");

    if matches!(run, Run::Roll { recuts: 1.., .. }) && data.len() >= 14_000_000 {
        return Err(Error::RecutSize(data.len()));
    }

    let mut lines = vec![
        ENCAPSULATION.to_string(),
        "SET SPECIAL_LOAD=OPOS.".to_string(),
        format!("SET MARKER_X_SIZE {size}."),
        format!("SET MARKER_Y_SIZE {size}."),
        format!("SET MARKER_X_DIS {along}."),
        format!("SET MARKER_Y_DIS {across}."),
        format!("SET MARKER_X_N {}.", marks.rows),
    ];
    if let Run::Roll { offset_mm, .. } = run {
        lines.push(format!("SET RECUT_OFFSET {offset_mm}."));
    }
    // Always sent: the cutter keeps the setting, so an earlier sheet job would leave it on.
    let sheets = if run == Run::Sheets { "ON" } else { "OFF" };
    lines.extend([format!("SET OPOS_SHEET_MODE {sheets}."), "LOAD_MARKERS.".to_string(), "END.".to_string(), data]);
    if let Run::Roll { recuts: recuts @ 1.., .. } = run {
        lines.extend([ENCAPSULATION.to_string(), format!("RECUT {recuts}."), "END.".to_string()]);
    }

    Ok(Program {
        commands: lines.into_iter().map(Command::Raw).collect(),
        bbox_mm: Some(prepared.bbox_mm),
        framing: Framing::Newline,
        registration_wait: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Operation;

    #[test]
    fn only_a_roll_with_recuts_needs_the_encoded_contour_to_fit() {
        let marks = Marks::new((190.0, 280.0), 160.0, 100.0, 3);
        // Ten bytes per coordinate pair, plus the framing and park commands.
        let path = [(50.0, 200.0), (80.0, 200.0)].repeat(70_000);
        let mut op = Operation { paths: vec![path], ..Operation::default() };
        op.settings.passes = 10;
        let job = Job { operations: vec![op], ..Job::default() };
        assert!(encode(&marks, &job, Run::Roll { recuts: 1, offset_mm: 0 }).is_err());
        assert!(encode(&marks, &job, Run::Roll { recuts: 0, offset_mm: 0 }).is_ok());
    }

    #[test]
    fn a_small_job_gives_the_marks_and_commands_computed_by_hand() {
        let marks = Marks::new((190.0, 280.0), 160.0, 100.0, 3);
        let path = vec![(50.0, 200.0), (80.0, 200.0), (50.0, 180.0)];
        let job = Job { operations: vec![Operation { paths: vec![path], ..Operation::default() }], ..Job::default() };

        assert_eq!(
            marks.rects().unwrap(),
            [
                Rect::new(187.0, 277.0, 190.0, 280.0),
                Rect::new(27.0, 277.0, 30.0, 280.0),
                Rect::new(187.0, 177.0, 190.0, 180.0),
                Rect::new(27.0, 177.0, 30.0, 180.0),
                Rect::new(187.0, 77.0, 190.0, 80.0),
                Rect::new(27.0, 77.0, 30.0, 80.0),
            ]
        );
        assert_eq!(marks.roll_pitch_mm(40).unwrap(), 240.0);

        // X is 40 units per mm up from y = 280, Y the same leftwards from x = 190.
        let roll = encode(&marks, &job, Run::Roll { recuts: 2, offset_mm: 40 }).unwrap();
        assert_eq!(
            roll.transcript(),
            [
                "\x1b;@:",
                "SET SPECIAL_LOAD=OPOS.",
                "SET MARKER_X_SIZE 120.",
                "SET MARKER_Y_SIZE 120.",
                "SET MARKER_X_DIS 4000.",
                "SET MARKER_Y_DIS 6400.",
                "SET MARKER_X_N 3.",
                "SET RECUT_OFFSET 40.",
                "SET OPOS_SHEET_MODE OFF.",
                "LOAD_MARKERS.",
                "END.",
                ";:ECN A U 3200 5600 D 3200 4400 4000 5600 U 4000 0 e @",
                "\x1b;@:",
                "RECUT 2.",
                "END.",
            ]
        );

        let sheets = encode(&marks, &job, Run::Sheets).unwrap().transcript();
        assert_eq!(sheets[7..], ["SET OPOS_SHEET_MODE ON.", "LOAD_MARKERS.", "END.", ";:ECN A U 3200 5600 D 3200 4400 4000 5600 U 4000 0 @"]);
    }
}
