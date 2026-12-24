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
use crate::read::obj::{Key, Obj, PArr, PDict, PStr, name};
use crate::read::type1::Glyph;

/// The array of a Type 42 font's TrueType data and the strings in it. Each one is a step of work.
fn sfnts(ip: &mut Interp, font: &PDict) -> Option<(PArr, Vec<PStr>)> {
    let Some(Obj::Array(array, _)) = font.get_name(b"sfnts") else { return None };
    ip.charge(array.len as u64).ok()?;
    let strings = array.items().into_iter().map(|s| if let Obj::Str(s, _) = s { Some(s) } else { None }).collect::<Option<_>>()?;
    Some((array, strings))
}

/// Give `read` the font data that each string holds, up to the first false. An odd string's last byte is padding.
fn each_part(strings: &[PStr], mut read: impl FnMut(&[u8]) -> bool) -> bool {
    strings.iter().all(|s| {
        let bytes = s.buf.borrow();
        let part = s.off.checked_add(s.len & !1).and_then(|end| bytes.get(s.off..end));
        read(part.unwrap_or_default())
    })
}

/// The strings joined.
fn joined(strings: &[PStr]) -> Vec<u8> {
    let mut out = Vec::new();
    each_part(strings, |part| {
        out.extend_from_slice(part);
        true
    });
    out
}

/// Whether `data` is the strings joined.
fn is_joined(data: &[u8], strings: &[PStr]) -> bool {
    let mut rest = data;
    each_part(strings, |part| {
        rest.strip_prefix(part).is_some_and(|after| {
            rest = after;
            true
        })
    }) && rest.is_empty()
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
    /// The `sfnts` arrays the data was read from, which the file can change afterwards.
    /// Fonts with the same data in different arrays share a face, and it is dropped
    /// only when the last of those arrays changes.
    arrays: RefCell<Vec<PArr>>,
    programs: FontPrograms,
    /// The glyphs drawn from this data, so that another size of the font, or a CIDFont
    /// whose strings still hold this data, draws nothing again. Keyed by the data, not
    /// the font: rewritten `sfnts` strings produce a new face with its own glyphs.
    glyphs: RefCell<HashMap<GlyphId, Rc<Glyph>>>,
}

/// The TrueType data one conversion has read, and what it may still spend on TrueType programs.
pub struct Faces {
    /// The fonts read, each once, by the length of their data. The memory limit bounds them.
    read: HashMap<usize, Vec<Rc<Face>>>,
    /// The Type 42 fonts among them by FID.
    by_fid: HashMap<usize, Rc<Face>>,
    /// The length of the data last read from an `sfnts` array, by the address of its storage and its start and length in
    /// it. The font read from it keeps the storage.
    by_array: HashMap<(usize, usize, usize), usize>,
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
        Self { read: HashMap::new(), by_fid: HashMap::new(), by_array: HashMap::new(), points, started: Vec::new() }
    }
}

/// Memory a kept font takes besides its data.
const KEPT_FACE_BYTES: usize = 256;
/// Memory a kept FID takes. A file can make any number of sizes of one font, each with its own.
pub(crate) const KEPT_FID_BYTES: usize = 64;
/// Memory a kept glyph takes besides its path.
const KEPT_GLYPH_BYTES: usize = 128;
/// Work of finding out whether a glyph is over the limits of one glyph, which reads some hundreds of its parts.
const OVER_LIMIT_STEPS: u64 = 512;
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
    ip.alloc(KEPT_FID_BYTES).ok()?;
    ip.faces.by_fid.insert(fid, face.clone());
    Some(face)
}

/// The TrueType data that `font`, a Type 42 font or a CIDFont, holds now. Fonts with the same data share it: a scaled
/// copy of a font has an FID of its own. A file can also write more glyphs into the strings of a CIDFont between runs of
/// text, and the data read before is then dropped.
pub fn face(ip: &mut Interp, font: &PDict) -> Option<Rc<Face>> {
    let (array, strings) = sfnts(ip, font)?;
    let len = strings.iter().fold(0usize, |len, s| len.saturating_add(s.len & !1));
    let steps = len.div_ceil(DATA_BYTES_PER_STEP) as u64;
    // A kept font is compared with the strings as they are, so finding it again takes no memory.
    for at in (0..ip.faces.read.get(&len).map_or(0, Vec::len)).rev() {
        let Some(face) = ip.faces.read.get(&len).and_then(|faces| faces.get(at)).cloned() else { continue };
        // Each comparison reads the list of strings again.
        ip.charge(steps + strings.len() as u64).ok()?;
        if is_joined(&face.data, &strings) {
            // This array holds the data now, whatever it held before, so a later
            // change to another array that shares the face must not drop it.
            drop_changed(ip, &array, len, Some(&face))?;
            // Searching the arrays that already share this face is work too, and
            // charging it bounds how many a file can register within the step limit.
            ip.charge(face.arrays.borrow().len() as u64 / 16).ok()?;
            if !face.arrays.borrow().iter().any(|held| array_key(held) == array_key(&array)) {
                face.arrays.borrow_mut().push(array);
            }
            return Some(face);
        }
    }
    drop_changed(ip, &array, len, None)?;
    // One string can be in the array many times, so the data is charged before it is joined.
    ip.alloc(len.saturating_add(KEPT_FACE_BYTES)).ok()?;
    ip.charge(steps).ok()?;
    let data = joined(&strings);
    let outlines = skrifa::FontRef::new(&data).map(|f| FaceOutlines::new(f, Location::default()));
    let (mut programs, bytes) = outlines.map(|outlines| (outlines.programs().clone(), outlines.program_bytes())).unwrap_or_default();
    // Subsets of one font share its own programs.
    if programs.are_needed() && !ip.faces.started.contains(&programs) {
        if pay(ip, START_POINTS) {
            ip.alloc(bytes).ok()?;
            ip.faces.started.push(programs.clone());
        } else {
            programs = FontPrograms::default();
        }
    }
    let face = Rc::new(Face { data, arrays: RefCell::new(vec![array]), programs, glyphs: RefCell::default() });
    ip.faces.read.entry(len).or_default().push(face.clone());
    Some(face)
}

/// An `sfnts` array by the address of its storage and its start and length in it.
fn array_key(array: &PArr) -> (usize, usize, usize) {
    (Rc::as_ptr(&array.buf).addr(), array.off, array.len)
}

/// Forget the data that was read from `array` before the file changed it, unless
/// another array still holds it or it is `keep`, the face `array` holds now.
/// `len` is the length of its data now. Another array can share the strings
/// `array` holds, so writing them changed that array too: each array the face
/// is held by is checked against the data before it keeps the face, and one
/// that no longer holds it is forgotten with `array`.
fn drop_changed(ip: &mut Interp, array: &PArr, len: usize, keep: Option<&Rc<Face>>) -> Option<()> {
    let Some(&old) = ip.faces.by_array.get(&array_key(array)) else {
        ip.faces.by_array.insert(array_key(array), len);
        return Some(());
    };
    // The search for the font is work too, including the arrays each face in
    // the bucket is held by, which are searched to find this one.
    let bucket = ip.faces.read.get(&old);
    let search = bucket.map_or(0, |faces| faces.iter().fold(faces.len(), |n, face| n.saturating_add(face.arrays.borrow().len())));
    let held = |face: &Rc<Face>| {
        keep.is_none_or(|keep| !Rc::ptr_eq(face, keep)) && face.arrays.borrow().iter().any(|held| array_key(held) == array_key(array))
    };
    let Some(at) = bucket.and_then(|faces| faces.iter().position(held)) else {
        ip.charge(search as u64 / 16).ok()?;
        ip.faces.by_array.insert(array_key(array), len);
        return Some(());
    };
    let checked = bucket.and_then(|faces| faces.get(at)).cloned()?;
    // Checking an array lists its strings and compares the data with them.
    let checking = checked
        .arrays
        .borrow()
        .iter()
        .filter(|held| array_key(held) != array_key(array))
        .fold(0u64, |n, other| n.saturating_add(2 * other.len as u64 + old.div_ceil(DATA_BYTES_PER_STEP) as u64));
    ip.charge(search as u64 / 16 + checking).ok()?;
    ip.faces.by_array.insert(array_key(array), len);
    let mut arrays = checked.arrays.borrow_mut();
    arrays.retain(|held| {
        if array_key(held) == array_key(array) {
            return false;
        }
        let strings = held.items().into_iter().map(|s| if let Obj::Str(s, _) = s { Some(s) } else { None }).collect::<Option<Vec<_>>>();
        let holds = strings.is_some_and(|strings| is_joined(&checked.data, &strings));
        if !holds && ip.faces.by_array.get(&array_key(held)) == Some(&old) {
            // It holds other data now, or none; reading it again starts from
            // what it holds then, not from this face.
            ip.faces.by_array.remove(&array_key(held));
        }
        holds
    });
    if !arrays.is_empty() {
        return Some(());
    }
    drop(arrays);
    let Some(faces) = ip.faces.read.get_mut(&old) else { return Some(()) };
    let face = faces.remove(at);
    drop(checked);
    if faces.is_empty() {
        ip.faces.read.remove(&old);
    }
    if Rc::into_inner(face).is_some() {
        // No font with an FID holds the old data, so its memory is free again.
        ip.memory = ip.memory.saturating_sub(old.saturating_add(KEPT_FACE_BYTES));
    }
    Some(())
}

/// Glyph `gid` of `face` in em units, with its advance.
pub fn glyph(ip: &mut Interp, face: &Face, gid: u32) -> Option<Rc<Glyph>> {
    let gid = GlyphId::new(gid);
    if let Some(glyph) = face.glyphs.borrow().get(&gid) {
        return Some(glyph.clone());
    }
    let f = skrifa::FontRef::new(&face.data).ok()?;
    let upem = f64::from(f.head().ok()?.units_per_em()).max(1.0);
    let adv = f.glyph_metrics(Size::unscaled(), LocationRef::default()).advance_width(gid).map_or(0.0, f64::from) / upem;
    let mut outlines = FaceOutlines::with_programs(f.clone(), Location::default(), face.programs.clone());
    let points = outlines.program_points(gid);
    if points.is_none() && outlines.is_instructed() {
        ip.charge(OVER_LIMIT_STEPS).ok()?;
        if outlines.is_over_limit(gid) {
            warn_once(ip, "some characters were drawn without their font's instructions, because they have too many parts or points");
        }
    } else if outlines.programs_failed() {
        warn_once(ip, "some characters were drawn without their font's instructions, which failed");
    }
    let points = points.unwrap_or(0);
    if points > 0 && !pay(ip, points) {
        outlines = FaceOutlines::with_programs(f, Location::default(), FontPrograms::default());
    }
    let mut pen = Pen { path: Vec::new(), scale: 1.0 / upem, cur: (0.0, 0.0) };
    let _ = outlines.draw(gid, &mut pen);
    let glyph = ip.made(Glyph { cost: pen.path.len() * 4 + 16, path: pen.path, width: (adv, 0.0) });
    // A file can ask for any number of glyphs that the font lacks, so an empty one takes memory too.
    if ip.alloc(KEPT_GLYPH_BYTES).is_ok() {
        face.glyphs.borrow_mut().insert(gid, glyph.clone());
    }
    Some(glyph)
}

#[cfg(test)]
mod tests {
    use craft_font_instructions::test_support::{self, INSTRUCTED_FAMILY, MOVED_BY, MOVED_GLYPH, composite, move_second_square, square, stroke_font};

    use super::*;
    use crate::read::font::add_fid;
    use crate::read::interp::PsErr;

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

    /// Two fonts can hold the same data in different strings; writing into one of
    /// them must not drop the face (and its glyphs) the other still holds.
    #[test]
    fn a_face_two_fonts_share_survives_one_of_them_changing() {
        let mut ip = interp();
        let strings = [PStr::new(stroke_font(INSTRUCTED_FAMILY)), PStr::new(stroke_font(INSTRUCTED_FAMILY))];
        let fonts = strings.each_ref().map(|string| {
            let font = PDict::new(1);
            font.put_name(b"sfnts", Obj::Array(PArr::new(vec![Obj::Str(string.clone(), false)]), false));
            font
        });
        let drawn = moved_glyph(&mut ip, &fonts[0]);
        assert_eq!(starts(&drawn), [0.0, f64::from(MOVED_BY)]);
        assert!(Rc::ptr_eq(&drawn, &moved_glyph(&mut ip, &fonts[1])), "the same data shares a face");
        ip.faces.points = 0;
        strings[0].buf.borrow_mut().copy_from_slice(&stroke_font("Ordinary"));
        assert_eq!(starts(&moved_glyph(&mut ip, &fonts[0])), STORED, "the written font is read again");
        assert!(Rc::ptr_eq(&drawn, &moved_glyph(&mut ip, &fonts[1])), "the unchanged font keeps its face and glyph");
        assert!(ip.warnings.is_empty());
    }

    /// Two arrays can hold the same string, so writing it changes both. The
    /// face neither holds any more is dropped, however many fresh arrays
    /// shared the string before each write, unless an FID still holds it.
    #[test]
    fn writing_a_string_two_arrays_share_drops_the_face_both_held() {
        let mut ip = interp();
        let string = PStr::new(vec![0; 1000]);
        let font = |string: &PStr| {
            let font = PDict::new(1);
            font.put_name(b"sfnts", Obj::Array(PArr::new(vec![Obj::Str(string.clone(), false)]), false));
            font
        };
        let held = font(&string);
        assert!(face(&mut ip, &held).is_some());
        let (memory, steps) = (ip.memory, ip.steps);
        for version in 1..=100u8 {
            assert!(face(&mut ip, &font(&string)).is_some(), "a fresh array sharing the string");
            string.buf.borrow_mut()[0] = version;
            assert_eq!(face(&mut ip, &held).expect("the font has data").data[0], version);
            assert_eq!(ip.memory, memory, "one version is kept");
        }
        assert_eq!(ip.faces.read.len(), 1, "no obsolete face is left");
        // Each round: the fresh array is listed and compared (3 steps), then
        // the held one is listed, compared, checked against the fresh array
        // that changed with it, and copied (7 steps).
        assert_eq!(ip.steps - steps, 100 * 10);

        // An FID holds the face it was first drawn with, shared string or not.
        let mut ip = interp();
        let string = PStr::new(vec![0; 1000]);
        let held = font(&string);
        let first = face_by_fid(&mut ip, &held, 1).expect("the font has data");
        assert!(face(&mut ip, &font(&string)).is_some());
        let memory = ip.memory;
        string.buf.borrow_mut()[0] = 1;
        assert_eq!(face(&mut ip, &held).expect("the font has data").data[0], 1);
        assert_eq!(first.data[0], 0);
        assert_eq!(ip.memory - memory, 1000 + KEPT_FACE_BYTES, "the FID keeps the old face");
    }

    /// Every array that shares a face is searched when another joins or one
    /// changes, so registering or dropping one must cost more as the list grows.
    #[test]
    fn sharing_a_face_charges_for_the_arrays_it_searches() {
        let mut ip = interp();
        let data = stroke_font("Ordinary");
        let sharing = |ip: &mut Interp| {
            let before = ip.steps;
            assert!(face(ip, &with_data(data.clone())).is_some());
            ip.steps - before
        };
        assert!(face(&mut ip, &with_data(data.clone())).is_some());
        let early = sharing(&mut ip);
        for _ in 0..512 {
            sharing(&mut ip);
        }
        let late = sharing(&mut ip);
        assert!(late > early + 16, "joining 514 arrays charged {late} steps, joining 1 charged {early}");
        // Changing one of the sharing fonts searches the same list to drop it.
        let string = PStr::new(data.clone());
        let font = PDict::new(1);
        font.put_name(b"sfnts", Obj::Array(PArr::new(vec![Obj::Str(string.clone(), false)]), false));
        assert!(face(&mut ip, &font).is_some());
        string.buf.borrow_mut().copy_from_slice(&stroke_font(INSTRUCTED_FAMILY));
        let before = ip.steps;
        assert!(face(&mut ip, &font).is_some());
        let dropped = ip.steps - before;
        assert!(dropped > early + 16, "dropping one of 515 arrays charged {dropped} steps, joining 1 charged {early}");
    }

    #[test]
    fn a_font_whose_data_changes_is_read_again() {
        let mut ip = interp();
        let font = font(&mut ip, "Ordinary");
        assert_eq!(starts(&moved_glyph(&mut ip, &font)), STORED);
        let memory = ip.memory;
        assert!(face(&mut ip, &font).is_some());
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
    fn a_glyph_over_the_memory_limit_ends_the_text() {
        let width = |limit: Option<usize>| {
            let mut ip = interp();
            let font = font(&mut ip, INSTRUCTED_FAMILY);
            font.put_name(b"FontType", Obj::Int(42));
            ip.limits.memory = limit.unwrap_or(ip.limits.memory);
            ip.gs.font = Some(font);
            ip.push(Obj::Str(PStr::new(b"A".to_vec()), false)).expect("the stack has room");
            (crate::read::font::stringwidth(&mut ip), ip.memory)
        };
        let (drawn, memory) = width(None);
        assert!(drawn.is_ok());
        assert!(width(Some(memory)).0.is_ok());
        // Keeping the glyph is the last thing that takes memory.
        assert!(matches!(width(Some(memory - 1)).0, Err(PsErr::Fatal(why)) if why == "out of memory"));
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
    fn a_glyph_over_the_limit_is_kept_for_another_size_too() {
        let glyphs = [Vec::new(), square(), composite(&[1; 200], &move_second_square())];
        let mut ip = interp();
        let font = with_data(test_support::font(INSTRUCTED_FAMILY, &[], &glyphs));
        let drawn = moved_glyph(&mut ip, &font);
        assert_eq!(ip.warnings.len(), 1);
        assert!(ip.steps > OVER_LIMIT_STEPS, "reading its parts is work");
        let steps = ip.steps;
        assert!(Rc::ptr_eq(&drawn, &moved_glyph(&mut ip, &font)), "its parts are not counted again");
        assert!(ip.steps - steps < OVER_LIMIT_STEPS);

        // The font's own program fails, so no glyph is over a limit.
        let mut ip = interp();
        moved_glyph(&mut ip, &with_data(test_support::font(INSTRUCTED_FAMILY, &test_support::endless(), &glyphs[..2])));
        assert!(ip.steps < OVER_LIMIT_STEPS);
        assert_eq!(ip.warnings, ["some characters were drawn without their font's instructions, which failed"]);
    }

    #[test]
    fn data_written_into_a_font_replaces_what_was_read_from_it() {
        let mut ip = interp();
        assert!(face(&mut ip, &with_data(vec![200; 1000])).is_some(), "another font of the same length");
        let string = PStr::new(vec![0; 1000]);
        let font = PDict::new(1);
        font.put_name(b"sfnts", Obj::Array(PArr::new(vec![Obj::Str(string.clone(), false)]), false));
        assert!(face(&mut ip, &font).is_some());
        let (memory, steps) = (ip.memory, ip.steps);
        for version in 1..=100 {
            string.buf.borrow_mut()[0] = version;
            assert_eq!(face(&mut ip, &font).expect("the font has data").data[0], version);
        }
        assert_eq!(ip.memory, memory, "one version is kept");
        assert_eq!(ip.steps - steps, 100 * 6, "the list, two comparisons and a copy");

        // A longer string in place of the first one.
        let Some(Obj::Array(array, _)) = font.get_name(b"sfnts") else { panic!("the font has the array") };
        assert!(array.set(0, Obj::Str(PStr::new(vec![7; 2000]), false)));
        assert!(face(&mut ip, &font).is_some());
        assert_eq!(ip.memory - memory, 1000, "the shorter version is dropped");
        assert_eq!(ip.faces.read.len(), 2, "the lengths 1000 and 2000");
        assert!(array.set(0, Obj::Str(string.clone(), false)));
        assert!(face(&mut ip, &font).is_some());
        assert_eq!(ip.memory, memory);
        assert_eq!(ip.faces.read.len(), 1, "no font of 2000 bytes is left");

        // A font with an FID keeps the data it was first drawn with.
        let first = face_by_fid(&mut ip, &font, 1).expect("the font has data");
        let memory = ip.memory;
        string.buf.borrow_mut()[0] = 101;
        assert_eq!(face(&mut ip, &font).expect("the font has data").data[0], 101);
        assert_eq!(first.data[0], 100);
        assert_eq!(ip.memory - memory, 1000 + KEPT_FACE_BYTES);
    }

    #[test]
    fn glyphs_that_the_font_lacks_take_memory_when_they_are_kept() {
        let mut ip = interp();
        let font = font(&mut ip, INSTRUCTED_FAMILY);
        let face = face(&mut ip, &font).expect("the font has TrueType data");
        let memory = ip.memory;
        for gid in 100..110 {
            assert!(glyph(&mut ip, &face, gid).is_some_and(|glyph| glyph.path.is_empty()));
        }
        assert_eq!(ip.memory - memory, 10 * KEPT_GLYPH_BYTES);
    }

    #[test]
    fn each_comparison_reads_the_list_of_strings_again() {
        let mut ip = interp();
        for byte in 0..3 {
            assert!(face(&mut ip, &with_data(vec![byte; 100])).is_some());
        }
        let mut strings = vec![Obj::Str(PStr::new(Vec::new()), false); 999];
        strings.push(Obj::Str(PStr::new(vec![9; 100]), false));
        let font = PDict::new(1);
        font.put_name(b"sfnts", Obj::Array(PArr::new(strings), false));
        let steps = ip.steps;
        assert!(face(&mut ip, &font).is_some());
        assert_eq!(ip.steps - steps, 1000 + 3 * 1001 + 1, "the list, three comparisons and a copy");
    }

    /// An EPS file can hold a subset of a font for each run of its text.
    #[test]
    fn a_file_with_many_fonts_joins_the_data_of_each_once() {
        let mut ip = interp();
        let fonts: Vec<PDict> = (1..=300).map(|len| with_data(vec![0; 2 * len])).collect();
        for font in &fonts {
            assert!(face(&mut ip, font).is_some());
        }
        let memory = ip.memory;
        for (fid, font) in fonts.iter().enumerate() {
            let first = face_by_fid(&mut ip, font, fid).expect("the font has data");
            // The FID alone finds it again.
            let again = face_by_fid(&mut ip, &PDict::new(1), fid).expect("the font has been read");
            assert!(Rc::ptr_eq(&first, &again));
        }
        assert_eq!(ip.memory - memory, 300 * KEPT_FID_BYTES);
    }

    /// `getinterval` gives a part of an array that shares its storage.
    #[test]
    fn fonts_whose_data_starts_in_one_array_are_both_kept() {
        let mut ip = interp();
        let string = |byte| Obj::Str(PStr::new(vec![byte; 100]), false);
        let whole = PArr::new(vec![string(1), string(2)]);
        let part = PArr { len: 1, ..whole.clone() };
        let fonts = [whole, part].map(|array| {
            let font = PDict::new(1);
            font.put_name(b"sfnts", Obj::Array(array, false));
            font
        });
        let mut read = || fonts.each_ref().map(|font| face(&mut ip, font).expect("the font has data"));
        let (first, again) = (read(), read());
        assert!(first.iter().zip(&again).all(|(first, again)| Rc::ptr_eq(first, again)));
    }

    #[test]
    fn a_kept_font_takes_memory_besides_its_data() {
        let mut ip = interp();
        let memory = ip.memory;
        assert!(face(&mut ip, &with_data(vec![0; 10])).is_some());
        assert_eq!(ip.memory - memory, 10 + KEPT_FACE_BYTES);
    }

    #[test]
    fn the_programs_of_a_font_take_the_memory_it_reserves() {
        let mut ip = interp();
        // Both fonts have the same programs, which the second one shares.
        for (glyph, programs) in [(square(), 512 * 16), (Vec::new(), 0)] {
            let mut data = test_support::font(INSTRUCTED_FAMILY, &[], &[glyph]);
            let maxp = skrifa::FontRef::new(&data)
                .ok()
                .and_then(|font| font.table_directory().table_records().iter().find(|table| table.tag() == "maxp").map(|table| table.offset()))
                .expect("the font has the table") as usize;
            // The number of functions is 512, and each takes 16 bytes.
            data[maxp + 20..maxp + 22].copy_from_slice(&512u16.to_be_bytes());
            let (memory, len) = (ip.memory, data.len());
            assert!(face(&mut ip, &with_data(data)).is_some());
            assert_eq!(ip.memory - memory, len + KEPT_FACE_BYTES + programs);
        }
    }

    #[test]
    fn data_that_does_not_fit_in_memory_is_compared_but_not_joined() {
        let mut ip = interp();
        let len = 10 * DATA_BYTES_PER_STEP;
        let parts = |parts: &[&[u8]]| {
            let font = PDict::new(1);
            let strings = parts.iter().map(|part| Obj::Str(PStr::new(part.to_vec()), false)).collect();
            font.put_name(b"sfnts", Obj::Array(PArr::new(strings), false));
            font
        };
        let (half, zeros) = (vec![0; len / 2], vec![0; len]);
        let kept = face(&mut ip, &parts(&[&zeros])).expect("the data fits");
        ip.limits.memory = ip.memory;
        let padded = [half.as_slice(), &[9]].concat();
        let again = face(&mut ip, &parts(&[&padded, &half])).expect("the kept font takes no memory");
        assert!(Rc::ptr_eq(&kept, &again), "the last byte of an odd string is padding");

        let steps = ip.steps;
        let other = [&half[1..], &[1]].concat();
        assert!(face(&mut ip, &parts(&[&half, &other])).is_none());
        assert_eq!(ip.steps - steps, 2 + 12, "the two strings and a comparison");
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
            (0, ten_steps, 11, "a comparison, which reads the string again"),
            (1, ten_steps, 21, "a comparison with other data and a copy"),
            (1, ten_steps, 11, "one comparison, with the font read last"),
            (0, ten_steps, 22, "a comparison with each font"),
            (0, 100, 1, "a copy of a short font"),
            (0, 100, 2, "a comparison of a short font"),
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
