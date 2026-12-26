//! Bounded RGB export writers. CUBE's existing writers and all readers remain independent.
//!
//! CSP follows Open RV's public CineSpace format appendix; 3DL uses a 10-bit shaper,
//! 12-bit output and blue-fastest rows. Metadata and product branding belong to the caller.
//!
//! Format reference: [Open RV, CineSpace format appendix](https://openrv.readthedocs.io/en/latest/rv-manuals/rv-user-manual/rv-user-manual-chapter-g.html).
//! The 3DL export variant is specified by [PhotoCraft #13747](https://github.com/storytold/photocraft/issues/13747),
//! independently of the existing reader's legacy depth-inference policies.

use std::fmt::Write;

use crate::lutfile::{LutError, LutFile, MAX_SIZE, THREE_DL_12_BIT};

/// Single-line metadata for exported text tables. Copyright is already formatted by the caller.
#[non_exhaustive]
pub struct Metadata<'a> {
    /// Product creating the file, for example `PhotoCraft`.
    pub creator: &'a str,
    /// Description/title of the transform.
    pub description: &'a str,
    /// Optional copyright comment, without the `#Copyright:` prefix.
    pub copyright: &'a str,
}

impl<'a> Metadata<'a> {
    /// Create metadata without a copyright comment.
    pub fn new(creator: &'a str, description: &'a str) -> Self {
        Self { creator, description, copyright: "" }
    }
}

fn error(message: &str) -> LutError {
    LutError(message.into())
}

fn prepare(lut: &LutFile, metadata: &Metadata<'_>) -> Result<String, LutError> {
    // Public fields are not trusted: validate before indexing or reserving a row buffer.
    if !(2..=MAX_SIZE).contains(&lut.size)
        || lut.size.checked_pow(3).and_then(|n| n.checked_mul(3)) != Some(lut.data.len())
        || !lut.domain_is_default()
        || lut.data.iter().any(|v| !v.is_finite() || !(0.0..=1.0).contains(v))
    {
        return Err(error("export requires a complete, normalized RGB cube with an identity input domain"));
    }
    if [metadata.creator, metadata.description, metadata.copyright].iter().any(|s| s.len() > 1024 || s.chars().any(char::is_control)) {
        return Err(error("LUT export metadata must be a single line of at most 1024 bytes"));
    }
    // A normalized six-decimal RGB row occupies 27 bytes; 32 also bounds integer rows.
    let capacity = (lut.data.len() / 3).checked_mul(32).and_then(|n| n.checked_add(8192)).ok_or_else(|| error("LUT export is too large"))?;
    let mut output = String::new();
    output.try_reserve_exact(capacity).map_err(|_| error("not enough memory for LUT export"))?;
    Ok(output)
}

fn copyright(output: &mut String, metadata: &Metadata<'_>) -> Result<(), LutError> {
    if !metadata.copyright.is_empty() {
        writeln!(output, "#Copyright: {}", metadata.copyright).map_err(|_| error("could not format LUT copyright"))?;
    }
    Ok(())
}

/// Write a 3DL table with rounded 10-bit shaper and 12-bit samples, blue varying fastest.
///
/// Rejects incomplete, nonfinite, out-of-range or non-identity-domain tables.
/// For tables with only zero and one codes, a `Mesh` header declares the depth where possible.
/// Other grid sizes use a `#Craft-3DL-Output-Bits: 12` comment. Readers that ignore that
/// comment need explicit 12-bit scaling for these tables.
pub fn write_3dl(lut: &LutFile, metadata: &Metadata<'_>) -> Result<String, LutError> {
    let mut output = prepare(lut, metadata)?;
    writeln!(output, "#Created by: {}\n#Description: {}", metadata.creator, metadata.description)
        .map_err(|_| error("could not format LUT header"))?;
    copyright(&mut output, metadata)?;
    let quantize = |v: f32| (v * 4095.0).round() as u16;
    // A three-value shaper is ambiguous with a node, and a peak code of one with normalized floats.
    if lut.size == 3 || lut.data.iter().all(|&v| quantize(v) <= 1) {
        let intervals = lut.size - 1;
        if intervals >= 2 && intervals.is_power_of_two() {
            writeln!(output, "3DMESH\nMesh {} 12", intervals.ilog2()).map_err(|_| error("could not format LUT mesh"))?;
        } else {
            output.push_str(THREE_DL_12_BIT);
            output.push('\n');
        }
    }
    for i in 0..lut.size {
        if i != 0 {
            output.push(' ');
        }
        let value = (i as f64 * 1023.0 / (lut.size - 1) as f64).round() as u16;
        write!(output, "{value}").map_err(|_| error("could not format LUT shaper"))?;
    }
    output.push('\n');
    for r in 0..lut.size {
        for g in 0..lut.size {
            for b in 0..lut.size {
                let at = ((b * lut.size + g) * lut.size + r) * 3;
                let row = lut.data.get(at..at + 3).ok_or_else(|| error("incomplete LUT row"))?;
                let [r, g, b] = row else { return Err(error("incomplete LUT row")) };
                writeln!(output, "{} {} {}", quantize(*r), quantize(*g), quantize(*b)).map_err(|_| error("could not format LUT row"))?;
            }
        }
    }
    Ok(output)
}

/// Write a CineSpace 3D table with identity pre-LUTs and red-fastest, six-decimal RGB rows.
/// The title escapes quotes using apostrophes, as the existing CUBE writer does.
pub fn write_csp(lut: &LutFile, metadata: &Metadata<'_>) -> Result<String, LutError> {
    let mut output = prepare(lut, metadata)?;
    writeln!(output, "CSPLUTV100\n3D\n\nBEGIN METADATA\n#Created by: {}", metadata.creator).map_err(|_| error("could not format CSP header"))?;
    copyright(&mut output, metadata)?;
    writeln!(output, "TITLE \"{}\"\nEND METADATA\n", metadata.description.replace('"', "'")).map_err(|_| error("could not format CSP title"))?;
    for _ in 0..3 {
        output.push_str("2\n0.0 1.0\n0.0 1.0\n");
    }
    writeln!(output, "\n{} {} {}", lut.size, lut.size, lut.size).map_err(|_| error("could not format CSP dimensions"))?;
    for [r, g, b] in lut.data.as_chunks::<3>().0 {
        writeln!(output, "{r:.6} {g:.6} {b:.6}").map_err(|_| error("could not format CSP row"))?;
    }
    Ok(output)
}
