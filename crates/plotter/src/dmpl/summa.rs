//! DM/PL as Summa's cutters take it.
//!
//! Source: the Summa Cutters programmer's guide, rev 0122/1, section 2 (media orientation) and
//! 2.1 (`;:`, `ECN`, `A`, `U`, `D`, `e`):
//! <https://support.summa.eu/helpdesk/attachments/43536422444>.
//!
//! The stream selects the cutter with `;:`, sets 0.025 mm steps with `ECN` and absolute addressing
//! with `A`. Each path is `Ux,y` to its start and one `D` with the further points; after the last
//! path `U` raises the tool and `e` ends the job and moves the media past the cut. The commands go
//! out on one line, separated by spaces, as in the guide's examples.
//!
//! Unlike [`super::encode`], x is the feed axis and y the head axis, with the origin at the front
//! right of the media: a point goes out as (down, right). Tool, force and speed are not addressed:
//! they are set on the panel. The tool fitted there cuts everything, so a job with both pen and blade
//! operations is refused. No machine has confirmed this stream yet.

use crate::{Command, Error, Framing, Job, Program, units};

/// Device units per mm under `ECN`: 0.025 mm.
pub const UNITS_PER_MM: f64 = 40.0;

/// Encodes `job` as Summa DM/PL. A job with no geometry gives an empty program, and one that needs
/// both a pen and a blade gives [`Error::MixedTools`].
pub fn encode(job: &Job) -> Result<Program, Error> {
    let Some(prepared) = job.prepare()? else {
        return Ok(Program::default());
    };
    // A `bbox_only` job traces with its first operation's tool alone.
    let mut pens = job.operations.iter().filter(|op| op.paths.iter().any(|p| p.len() >= 2)).map(|op| op.pen);
    if !job.bbox_only
        && let Some(first) = pens.next()
        && pens.any(|pen| pen != first)
    {
        return Err(Error::MixedTools);
    }
    let (dm, rm) = (job.origin_down_mm, job.origin_right_mm);
    let point = |&(x, y): &(f64, f64)| format!("{},{}", units(y + dm, UNITS_PER_MM), units(x + rm, UNITS_PER_MM));
    let mut c = vec![";:".to_string(), "ECN".to_string(), "A".to_string()];
    for path in prepared.operations.iter().flatten() {
        let Some((first, rest)) = path.split_first() else {
            continue;
        };
        c.push(format!("U{}", point(first)));
        let pts: Vec<String> = rest.iter().map(point).collect();
        c.push(format!("D{}", pts.join(" ")));
    }
    c.push("U".to_string());
    c.push("e".to_string());
    // One line: the guide does not say that a newline separates commands.
    let commands = vec![Command::Raw(c.join(" "))];
    Ok(Program { commands, bbox_mm: Some(prepared.bbox_mm), framing: Framing::Newline, registration_wait: None })
}
