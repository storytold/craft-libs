//! Type 42 fonts: a TrueType font in the `sfnts` strings, glyphs found through CharStrings
//! (glyph name → glyph index), drawn in em units (Adobe Technical Note 5012).

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use craft_font_instructions::{FaceOutlines, FontPrograms};
use skrifa::instance::{Location, LocationRef, Size};
use skrifa::outline::OutlinePen;
use skrifa::raw::TableProvider;
use skrifa::{GlyphId, MetadataProvider};

use crate::read::gstate::Seg;
use crate::read::interp::{Interp, SEG_BYTES};
use crate::read::obj::{Key, Obj, PDict, name};
use crate::read::type1::Glyph;

/// The TrueType data of a Type 42 font: its `sfnts` strings joined (an odd string's last byte
/// is padding).
fn sfnts(font: &PDict) -> Option<Vec<u8>> {
    let Some(Obj::Array(a, _)) = font.get_name(b"sfnts") else { return None };
    let mut out = Vec::new();
    for s in a.items() {
        let Obj::Str(s, _) = s else { return None };
        let mut b = s.bytes();
        if b.len() % 2 == 1 {
            b.pop();
        }
        out.extend_from_slice(&b);
    }
    Some(out)
}

struct Pen {
    path: Vec<Seg>,
    scale: f64,
    cur: (f64, f64),
}

impl OutlinePen for Pen {
    fn move_to(&mut self, x: f32, y: f32) {
        let p = (f64::from(x) * self.scale, f64::from(y) * self.scale);
        self.path.push(Seg::Move(p.0, p.1));
        self.cur = p;
    }
    fn line_to(&mut self, x: f32, y: f32) {
        let p = (f64::from(x) * self.scale, f64::from(y) * self.scale);
        self.path.push(Seg::Line(p.0, p.1));
        self.cur = p;
    }
    fn quad_to(&mut self, cx: f32, cy: f32, x: f32, y: f32) {
        // A quadratic as the cubic with the same shape.
        let (c, p) = ((f64::from(cx) * self.scale, f64::from(cy) * self.scale), (f64::from(x) * self.scale, f64::from(y) * self.scale));
        let a = (self.cur.0 + 2.0 / 3.0 * (c.0 - self.cur.0), self.cur.1 + 2.0 / 3.0 * (c.1 - self.cur.1));
        let b = (p.0 + 2.0 / 3.0 * (c.0 - p.0), p.1 + 2.0 / 3.0 * (c.1 - p.1));
        self.path.push(Seg::Curve(a.0, a.1, b.0, b.1, p.0, p.1));
        self.cur = p;
    }
    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        let s = self.scale;
        let p = (f64::from(x) * s, f64::from(y) * s);
        self.path.push(Seg::Curve(f64::from(x1) * s, f64::from(y1) * s, f64::from(x2) * s, f64::from(y2) * s, p.0, p.1));
        self.cur = p;
    }
    fn close(&mut self) {
        self.path.push(Seg::Close);
    }
}

/// The glyph index for a glyph name (CharStrings maps names to indices).
pub fn glyph_index(font: &PDict, glyph: &[u8]) -> u32 {
    let Some(Obj::Dict(cs)) = font.get_name(b"CharStrings") else { return 0 };
    cs.get(&Key::Name(name(glyph))).and_then(|o| o.num()).and_then(|v| u32::try_from(v as i64).ok()).unwrap_or(0)
}

/// A Type 42 font's TrueType data, and the programs that its glyphs are drawn with.
pub struct Face {
    data: Vec<u8>,
    programs: FontPrograms,
    /// The outlines that programs have drawn, so that another size of the font does not run them again.
    placed: RefCell<HashMap<GlyphId, Vec<Seg>>>,
}

/// The TrueType data one conversion has read, and what it may still spend on TrueType programs.
pub struct Faces {
    /// The fonts read, each once.
    read: Vec<Rc<Face>>,
    /// The Type 42 fonts among them by FID.
    by_fid: HashMap<usize, Rc<Face>>,
    /// The program points left ([`FaceOutlines::program_points`]). One takes about a millisecond at most, which its
    /// steps can't show: a glyph of a few points may run a million instructions.
    points: usize,
    /// The fonts whose own programs have been paid for.
    started: Vec<FontPrograms>,
}

impl Faces {
    /// 200,000 program points at the default step limit, and in proportion at another.
    pub fn new(steps: u64) -> Self {
        let points = usize::try_from(steps / 250).unwrap_or(usize::MAX);
        Self { read: Vec::new(), by_fid: HashMap::new(), points, started: Vec::new() }
    }
}

/// Fonts whose data is kept.
const MAX_FACES: usize = 256;
/// Bytes of font data joined or compared per step of work. Both are plain copies of memory, and a CIDFont of many
/// megabytes takes them for each character.
const DATA_BYTES_PER_STEP: usize = 4096;

/// The program points of a font's own two programs, which can reach 256 points and count as 16 more each.
const START_POINTS: usize = 2 * (256 + 16);

/// Pay for programs that can reach `points`. False when they are over the budget, which ends it for the file.
fn pay(ip: &mut Interp, points: usize) -> bool {
    if let Some(left) = ip.faces.points.checked_sub(points) {
        ip.faces.points = left;
        return true;
    }
    ip.faces.points = 0;
    let warning = "some characters were drawn without their font's instructions, which took too long";
    if !ip.warnings.iter().any(|w| w == warning) {
        ip.warnings.push(warning.into());
    }
    false
}

/// The TrueType data of the Type 42 font `font` with this FID, read once.
pub fn face_by_fid(ip: &mut Interp, font: &PDict, fid: usize) -> Option<Rc<Face>> {
    if let Some(face) = ip.faces.by_fid.get(&fid) {
        return Some(face.clone());
    }
    let face = face(ip, font)?;
    if ip.faces.by_fid.len() < MAX_FACES {
        ip.faces.by_fid.insert(fid, face.clone());
    }
    Some(face)
}

/// The TrueType data that `font`, a Type 42 font or a CIDFont, holds now. Fonts with the same data share it: a scaled
/// copy of a font has an FID of its own.
pub fn face(ip: &mut Interp, font: &PDict) -> Option<Rc<Face>> {
    let data = sfnts(font)?;
    let same_length = ip.faces.read.iter().filter(|face| face.data.len() == data.len()).count();
    ip.charge((data.len() / DATA_BYTES_PER_STEP * (1 + same_length)) as u64).ok()?;
    if let Some(face) = ip.faces.read.iter().rev().find(|face| face.data == data) {
        return Some(face.clone());
    }
    ip.alloc(data.len()).ok()?;
    let mut programs = skrifa::FontRef::new(&data).map(|f| FaceOutlines::new(f, Location::default()).programs().clone()).unwrap_or_default();
    // Subsets of one font share its own programs.
    if programs.are_needed() && !ip.faces.started.contains(&programs) {
        if pay(ip, START_POINTS) {
            ip.faces.started.push(programs.clone());
        } else {
            programs = FontPrograms::default();
        }
    }
    let face = Rc::new(Face { data, programs, placed: RefCell::default() });
    if ip.faces.read.len() < MAX_FACES {
        ip.faces.read.push(face.clone());
    }
    Some(face)
}

/// Glyph `gid` of `face` in em units, with its advance.
pub fn glyph(ip: &mut Interp, face: &Face, gid: u32) -> Option<Glyph> {
    let f = skrifa::FontRef::new(&face.data).ok()?;
    let gid = GlyphId::new(gid);
    let upem = f64::from(f.head().ok()?.units_per_em()).max(1.0);
    let adv = f.glyph_metrics(Size::unscaled(), LocationRef::default()).advance_width(gid).map_or(0.0, f64::from) / upem;
    let glyph = |path: Vec<Seg>| Some(Glyph { cost: path.len() * 4 + 16, path, width: (adv, 0.0) });
    if let Some(path) = face.placed.borrow().get(&gid) {
        return glyph(path.clone());
    }
    let mut outlines = FaceOutlines::with_programs(f.clone(), Location::default(), face.programs.clone());
    let points = outlines.program_points(gid).unwrap_or(0);
    let placed = points > 0 && pay(ip, points);
    if points > 0 && !placed {
        outlines = FaceOutlines::with_programs(f, Location::default(), FontPrograms::default());
    }
    let mut pen = Pen { path: Vec::new(), scale: 1.0 / upem, cur: (0.0, 0.0) };
    let _ = outlines.draw(gid, &mut pen);
    let bytes = pen.path.len().saturating_mul(SEG_BYTES);
    // Without room for the copy, the memory that is left stays for the glyph itself.
    if placed && ip.memory.saturating_add(bytes) <= ip.limits.memory && ip.alloc(bytes).is_ok() {
        face.placed.borrow_mut().insert(gid, pen.path.clone());
    }
    glyph(pen.path)
}

#[cfg(test)]
mod tests {
    use craft_font_instructions::test_support::{INSTRUCTED_FAMILY, MOVED_BY, MOVED_GLYPH, stroke_font};

    use super::*;
    use crate::read::font::add_fid;
    use crate::read::interp::PsErr;
    use crate::read::obj::{PArr, PStr};

    fn interp() -> Interp {
        Interp::new(Vec::new(), (0.0, 0.0), crate::read::Limits::default())
    }

    /// A font dictionary with [`stroke_font`] of this family.
    fn font(ip: &mut Interp, family: &str) -> PDict {
        let font = PDict::new(2);
        font.put_name(b"sfnts", Obj::Array(PArr::new(vec![Obj::Str(PStr::new(stroke_font(family)), false)]), false));
        add_fid(ip, &font);
        font
    }

    fn moved_glyph(ip: &mut Interp, font: &PDict) -> Glyph {
        let face = face(ip, font).expect("the font has TrueType data");
        glyph(ip, &face, MOVED_GLYPH).expect("the font has the glyph")
    }

    /// The x of each contour's first point, in thousandths of an em.
    fn starts(glyph: &Glyph) -> Vec<f64> {
        glyph.path.iter().filter_map(|seg| if let Seg::Move(x, _) = seg { Some((x * 1000.0).round()) } else { None }).collect()
    }

    const STORED: [f64; 2] = [0.0, 0.0];

    #[test]
    fn strokes_that_instructions_place_are_drawn_in_place() {
        let mut ip = interp();
        let (instructed, ordinary) = (font(&mut ip, INSTRUCTED_FAMILY), font(&mut ip, "Ordinary"));
        let (instructed, ordinary) = (moved_glyph(&mut ip, &instructed), moved_glyph(&mut ip, &ordinary));
        assert_eq!(starts(&instructed), [0.0, f64::from(MOVED_BY)]);
        assert_eq!(starts(&ordinary), STORED);
        assert_eq!(instructed.width, ordinary.width);
        assert!(ip.warnings.is_empty());
    }

    #[test]
    fn programs_over_the_budget_do_not_run() {
        let font = font(&mut interp(), INSTRUCTED_FAMILY);
        let mut ip = interp();
        let all = ip.faces.points;
        moved_glyph(&mut ip, &font);
        let used = all - ip.faces.points;
        assert!(used > START_POINTS);

        for (points, moves, why) in [(used, true, "enough"), (used - 1, false, "no glyph program"), (START_POINTS - 1, false, "no font program")] {
            let mut ip = interp();
            ip.faces.points = points;
            for _ in 0..2 {
                assert_eq!(starts(&moved_glyph(&mut ip, &font)) != STORED, moves, "{why}");
            }
            assert_eq!(ip.warnings.len(), usize::from(!moves), "{why}");
        }
    }

    /// `scalefont` and `makefont` give each copy of a font its own FID.
    #[test]
    fn another_size_of_a_font_runs_nothing_again() {
        let mut ip = interp();
        let (first, scaled) = (font(&mut ip, INSTRUCTED_FAMILY), font(&mut ip, INSTRUCTED_FAMILY));
        let drawn = starts(&moved_glyph(&mut ip, &first));
        ip.faces.points = 0;
        assert_eq!(starts(&moved_glyph(&mut ip, &scaled)), drawn);
        assert!(ip.warnings.is_empty());
    }

    #[test]
    fn a_font_whose_data_changes_is_read_again() {
        let mut ip = interp();
        let font = font(&mut ip, "Ordinary");
        assert_eq!(starts(&moved_glyph(&mut ip, &font)), STORED);
        let memory = ip.memory;
        moved_glyph(&mut ip, &font);
        assert_eq!(ip.memory, memory, "unchanged data is kept once");
        font.put_name(b"sfnts", Obj::Array(PArr::new(vec![Obj::Str(PStr::new(stroke_font(INSTRUCTED_FAMILY)), false)]), false));
        assert_ne!(starts(&moved_glyph(&mut ip, &font)), STORED);
        assert!(ip.memory > memory);
    }

    #[test]
    fn font_data_over_the_memory_limit_ends_the_text() {
        let mut ip = interp();
        let font = font(&mut ip, "Ordinary");
        font.put_name(b"FontType", Obj::Int(42));
        ip.gs.font = Some(font);
        let width = |ip: &mut Interp| {
            ip.push(Obj::Str(PStr::new(b"A".to_vec()), false))?;
            crate::read::font::stringwidth(ip)
        };
        let limit = ip.limits.memory;
        // Room for the list of glyphs, not for the font.
        ip.limits.memory = ip.memory + 200;
        assert!(matches!(width(&mut ip), Err(PsErr::Fatal(why)) if why == "out of memory"));
        ip.limits.memory = limit;
        assert!(width(&mut ip).is_ok());
    }

    #[test]
    fn an_outline_without_room_to_be_kept_uses_no_memory() {
        let mut ip = interp();
        let font = font(&mut ip, INSTRUCTED_FAMILY);
        face(&mut ip, &font);
        let memory = ip.memory;
        ip.limits.memory = memory + 1;
        assert_ne!(starts(&moved_glyph(&mut ip, &font)), STORED);
        assert_eq!(ip.memory, memory);
    }

    #[test]
    fn reading_font_data_again_counts_as_work() {
        let mut ip = interp();
        let font = PDict::new(1);
        font.put_name(b"sfnts", Obj::Array(PArr::new(vec![Obj::Str(PStr::new(vec![0; 10 * DATA_BYTES_PER_STEP]), false)]), false));
        for (steps, why) in [(10, "one copy"), (30, "a copy and a comparison more")] {
            assert!(face(&mut ip, &font).is_some());
            assert_eq!(ip.steps, steps, "{why}");
        }
        ip.limits.steps = ip.steps;
        assert!(face(&mut ip, &font).is_none());
    }
}
