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
use crate::read::interp::Interp;
use crate::read::obj::{Key, Obj, PDict, PStr, name};
use crate::read::type1::Glyph;

/// The strings that hold the TrueType data of a Type 42 font. Each one is a step of work.
fn sfnts(ip: &mut Interp, font: &PDict) -> Option<Vec<PStr>> {
    let Some(Obj::Array(a, _)) = font.get_name(b"sfnts") else { return None };
    ip.charge(a.len as u64).ok()?;
    a.items().into_iter().map(|s| if let Obj::Str(s, _) = s { Some(s) } else { None }).collect()
}

/// The strings joined (an odd string's last byte is padding).
fn joined(strings: &[PStr]) -> Vec<u8> {
    let mut out = Vec::new();
    for s in strings {
        let mut b = s.bytes();
        if b.len() % 2 == 1 {
            b.pop();
        }
        out.extend_from_slice(&b);
    }
    out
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
    /// The glyphs that programs have drawn, so that another size of the font does not run them again.
    placed: RefCell<HashMap<GlyphId, Rc<Glyph>>>,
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
/// Bytes of font data joined or compared per step of work, rounded up. Both are plain copies of memory, and a CIDFont
/// of many megabytes takes them for each character.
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
    warn_once(ip, "some characters were drawn without their font's instructions, which took too long");
    false
}

fn warn_once(ip: &mut Interp, warning: &str) {
    if !ip.warnings.iter().any(|w| w == warning) {
        ip.warnings.push(warning.into());
    }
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
    let strings = sfnts(ip, font)?;
    // One string can be in the array many times, so the data is charged before it is joined.
    let len = strings.iter().fold(0usize, |len, s| len.saturating_add(s.len & !1));
    let steps = len.div_ceil(DATA_BYTES_PER_STEP) as u64;
    ip.charge(steps).ok()?;
    // Data as long as a kept font's may be that font again, which takes no more memory than was charged for it.
    let may_be_kept = ip.faces.read.iter().any(|face| face.data.len() == len);
    if !may_be_kept {
        ip.alloc(len).ok()?;
    }
    let data = joined(&strings);
    for at in (0..ip.faces.read.len()).rev() {
        let Some(face) = ip.faces.read.get(at).filter(|face| face.data.len() == data.len()).cloned() else { continue };
        ip.charge(steps).ok()?;
        if face.data == data {
            return Some(face);
        }
    }
    if may_be_kept {
        ip.alloc(len).ok()?;
    }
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

/// Glyph `gid` of `face` in em units, with its advance. The caller charges the memory of its path.
pub fn glyph(ip: &mut Interp, face: &Face, gid: u32) -> Option<Rc<Glyph>> {
    let gid = GlyphId::new(gid);
    if let Some(glyph) = face.placed.borrow().get(&gid) {
        return Some(glyph.clone());
    }
    let f = skrifa::FontRef::new(&face.data).ok()?;
    let upem = f64::from(f.head().ok()?.units_per_em()).max(1.0);
    let adv = f.glyph_metrics(Size::unscaled(), LocationRef::default()).advance_width(gid).map_or(0.0, f64::from) / upem;
    let mut outlines = FaceOutlines::with_programs(f.clone(), Location::default(), face.programs.clone());
    let points = outlines.program_points(gid).unwrap_or(0);
    if outlines.is_over_limit(gid) {
        warn_once(ip, "some characters were drawn without their font's instructions, because they have too many parts or points");
    }
    let placed = points > 0 && pay(ip, points);
    if points > 0 && !placed {
        outlines = FaceOutlines::with_programs(f, Location::default(), FontPrograms::default());
    }
    let mut pen = Pen { path: Vec::new(), scale: 1.0 / upem, cur: (0.0, 0.0) };
    let _ = outlines.draw(gid, &mut pen);
    let glyph = Rc::new(Glyph { cost: pen.path.len() * 4 + 16, path: pen.path, width: (adv, 0.0) });
    if placed {
        face.placed.borrow_mut().insert(gid, glyph.clone());
    }
    Some(glyph)
}

#[cfg(test)]
mod tests {
    use craft_font_instructions::test_support::{self, INSTRUCTED_FAMILY, MOVED_BY, MOVED_GLYPH, composite, move_second_square, square, stroke_font};

    use super::*;
    use crate::read::font::add_fid;
    use crate::read::interp::PsErr;
    use crate::read::obj::PArr;

    fn interp() -> Interp {
        Interp::new(Vec::new(), (0.0, 0.0), crate::read::Limits::default())
    }

    /// A font dictionary with this TrueType data and no FID.
    fn with_data(data: Vec<u8>) -> PDict {
        let font = PDict::new(1);
        font.put_name(b"sfnts", Obj::Array(PArr::new(vec![Obj::Str(PStr::new(data), false)]), false));
        font
    }

    /// A font dictionary with [`stroke_font`] of this family.
    fn font(ip: &mut Interp, family: &str) -> PDict {
        let font = PDict::new(2);
        font.put_name(b"sfnts", Obj::Array(PArr::new(vec![Obj::Str(PStr::new(stroke_font(family)), false)]), false));
        add_fid(ip, &font);
        font
    }

    fn moved_glyph(ip: &mut Interp, font: &PDict) -> Rc<Glyph> {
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
    fn the_strings_of_a_font_are_charged_before_they_are_copied() {
        let thousand = |key: &[u8], obj: Obj| {
            let font = PDict::new(2);
            font.put_name(b"CIDFontType", Obj::Int(2));
            font.put_name(key, Obj::Array(PArr::new(vec![obj; 1000]), false));
            font
        };
        let empty = || Obj::Str(PStr::new(Vec::new()), false);
        for (font, drawn) in [(thousand(b"sfnts", empty()), true), (thousand(b"sfnts", Obj::Null), false)] {
            let mut ip = interp();
            assert_eq!(face(&mut ip, &font).is_some(), drawn);
            assert_eq!(ip.steps, 1000, "a step for each object");
        }
        let mut ip = interp();
        assert!(crate::read::composite::cid_glyph(&mut ip, &thousand(b"CIDMap", empty()), 1).is_none());
        assert_eq!(ip.steps, 1000, "the strings of a CIDMap are copied for each character too");

        // The storage of this string is gone, so that joining it a thousand times would make nothing.
        let long = PStr { len: ip.limits.memory / 1000 + 2, ..PStr::new(Vec::new()) };
        assert!(face(&mut ip, &thousand(b"sfnts", Obj::Str(long, false))).is_none());
        assert!(matches!(ip.alloc(0), Err(PsErr::Fatal(why)) if why == "out of memory"));
    }

    #[test]
    fn a_glyph_kept_for_another_size_takes_no_memory_of_its_own() {
        let mut ip = interp();
        let (first, scaled) = (font(&mut ip, INSTRUCTED_FAMILY), font(&mut ip, INSTRUCTED_FAMILY));
        face(&mut ip, &first);
        let memory = ip.memory;
        let drawn = moved_glyph(&mut ip, &first);
        assert_ne!(starts(&drawn), STORED);
        assert!(Rc::ptr_eq(&drawn, &moved_glyph(&mut ip, &scaled)), "both sizes hold one glyph");
        assert_eq!(ip.memory, memory, "all the memory left is there for drawing");
    }

    #[test]
    fn a_glyph_over_the_limit_of_one_glyph_gives_a_warning() {
        // From glyph 2 on, each glyph runs one more program over the same hundred squares.
        let mut glyphs = vec![Vec::new(), square(), composite(&[1; 100], &move_second_square())];
        glyphs.extend((2..6).map(|inner| composite(&[inner], &move_second_square())));
        let mut ip = interp();
        let font = with_data(test_support::font(INSTRUCTED_FAMILY, &[], &glyphs));
        let face = face(&mut ip, &font).expect("the font has TrueType data");
        for (gid, warnings, why) in [(5, 0, "four programs"), (6, 1, "five programs"), (6, 1, "the same warning")] {
            let glyph = glyph(&mut ip, &face, gid).expect("the font has the glyph");
            assert_eq!(starts(&glyph).iter().any(|x| *x != 0.0), warnings == 0, "{why}");
            assert_eq!(ip.warnings.len(), warnings, "{why}");
        }
        assert!(ip.faces.points > 0, "the file may still run programs");
    }

    #[test]
    fn reading_font_data_again_counts_as_work() {
        let mut ip = interp();
        let ten_steps = 10 * DATA_BYTES_PER_STEP;
        let read = [
            (0, ten_steps, 10, "one copy"),
            (0, ten_steps, 20, "a copy and a comparison"),
            (1, ten_steps, 20, "a copy and a comparison with other data"),
            (1, ten_steps, 20, "a copy and one comparison, with the font read last"),
            (0, ten_steps, 30, "a copy and a comparison with each font"),
            (0, 100, 1, "a copy of a short font"),
            (0, 100, 2, "a copy and a comparison of a short font"),
        ];
        for (byte, len, steps, why) in read {
            let before = ip.steps;
            assert!(face(&mut ip, &with_data(vec![byte; len])).is_some());
            assert_eq!(ip.steps - before, steps + 1, "{why}, of one string");
        }
        ip.limits.steps = ip.steps;
        assert!(face(&mut ip, &with_data(vec![0; 100])).is_none());
    }
}
