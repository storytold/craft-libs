#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

//! Glyph outlines in font units, for every font format skrifa reads.
//!
//! Some older TrueType fonts, most of them Chinese and Japanese, store a character as strokes that the
//! [TrueType instructions](https://learn.microsoft.com/en-us/typography/opentype/spec/tt_instructions) of its glyph
//! move into place. Drawn without the instructions, the strokes are scattered. [`FaceOutlines`] runs the instructions
//! of these fonts, which skrifa recognizes by family name or by the checksums of their instruction tables, at a size of
//! one pixel per font unit, so the outline stays in font units. Every other font is drawn from its stored points.
//!
//! Advance widths are not part of an outline. Take them from the font's `hmtx` table, as for any other font.

use std::cell::Cell;
use std::collections::HashSet;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

// The instructions run in craft-skrifa, which limits the work of one instruction. The rest, and every type in this crate's
// interface, is skrifa's.
use craft_skrifa::instance::{LocationRef, Size as InterpreterSize};
use craft_skrifa::outline::{DrawError as InterpreterError, DrawSettings as InterpreterSettings, Engine, HintingInstance, HintingOptions, Target};
use skrifa::instance::{Location, NormalizedCoord, Size};
use skrifa::outline::{DrawError, DrawSettings, OutlineGlyphFormat, OutlinePen};
use skrifa::raw::TableProvider;
use skrifa::raw::tables::glyf::{Glyf, Glyph};
use skrifa::raw::tables::loca::Loca;
use skrifa::{FontRef, GlyphId, MetadataProvider, Tag};

#[cfg(test)]
mod interpreter_tests;
#[cfg(any(test, feature = "test-support"))]
pub mod test_support;
#[cfg(test)]
mod tests;

/// The outlines of one face at one variation location, in font units with y up.
///
/// The font's own programs run once for each set of instruction tables and location, and the result is shared by every
/// `FaceOutlines` of that font in the process. Finding out whether a font needs its programs reads its instruction
/// tables, so keep one `FaceOutlines` for several glyphs, or its [`FontPrograms`] when it cannot be kept.
pub struct FaceOutlines<'a> {
    font: FontRef<'a>,
    location: Location,
    programs: OnceLock<FontPrograms>,
}

/// The programs of one font at one variation location, for [`FaceOutlines::with_programs`]. The default is a font that
/// is drawn from its stored points.
#[derive(Clone, Default)]
pub struct FontPrograms(Option<Shared>);

impl FontPrograms {
    /// Whether the font is one whose glyphs are drawn with their instructions.
    pub fn are_needed(&self) -> bool {
        self.0.is_some()
    }
}

/// Equal programs have run once for both. Two fonts that need no programs are equal.
impl PartialEq for FontPrograms {
    fn eq(&self, other: &Self) -> bool {
        match (&self.0, &other.0) {
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        }
    }
}

impl<'a> FaceOutlines<'a> {
    /// The outlines of `font` at `location`. Nothing is read until a glyph is drawn.
    pub fn new(font: FontRef<'a>, location: Location) -> Self {
        Self { font, location, programs: OnceLock::new() }
    }

    /// The outlines of `font` at `location` with the `programs` that an earlier `FaceOutlines` of the same font and
    /// location gave. The default programs draw every glyph from its stored points.
    pub fn with_programs(font: FontRef<'a>, location: Location, programs: FontPrograms) -> Self {
        Self { font, location, programs: programs.into() }
    }

    /// The font's programs. They have not run before the first glyph is drawn or measured.
    pub fn programs(&self) -> &FontPrograms {
        self.programs.get_or_init(|| {
            let outlines = self.font.outline_glyphs();
            // The size limit comes first: recognizing a font adds up the bytes of these tables.
            let key = (outlines.format() == Some(OutlineGlyphFormat::Glyf)).then(|| Key::new(&self.font, &self.location)).flatten();
            FontPrograms(key.filter(|_| outlines.require_interpreter()).map(|key| INTERPRETERS.get(&key)))
        })
    }

    /// How many bytes the font's programs take once they have run, for a caller that limits the memory of a document: the
    /// functions, values and points that the font reserves for them. 0 for a font that is drawn from its stored points.
    pub fn program_bytes(&self) -> usize {
        let Some(maxp) = self.font.maxp().ok().filter(|_| self.programs().are_needed()) else { return 0 };
        let count = |limit: Option<u16>| usize::from(limit.unwrap_or_default());
        let definitions = count(maxp.max_function_defs()) + count(maxp.max_instruction_defs());
        let values = count(maxp.max_storage()) + self.font.cvt().map_or(0, |values| values.len());
        // A point is kept twice, with a byte of flags.
        definitions * 16 + values * 4 + count(maxp.max_twilight_points()) * 17
    }

    /// The face these outlines belong to.
    pub fn font(&self) -> &FontRef<'a> {
        &self.font
    }

    /// The variation location the glyphs are drawn at.
    pub fn location(&self) -> &Location {
        &self.location
    }

    /// Draw `glyph` into `pen`, or return `None` when the face has no outline for it. On an error, commands already
    /// sent remain in the pen.
    ///
    /// The stored points are drawn when the font's own programs fail or turn instructions off, and when the glyph has
    /// more than 128 parts or more than 2,048 [program points](Self::program_points). An error in a glyph's program ends
    /// that program and keeps the points it has already moved.
    pub fn draw(&self, glyph: GlyphId, pen: &mut impl OutlinePen) -> Option<Result<(), DrawError>> {
        self.draw_if(glyph, |_| true, pen)
    }

    /// Draw `glyph` as [`Self::draw`] does and take its [program points](Self::program_points) from `left`. When fewer
    /// are left, `left` becomes 0 and the stored points are drawn.
    pub fn draw_within(&self, glyph: GlyphId, left: &Cell<usize>, pen: &mut impl OutlinePen) -> Option<Result<(), DrawError>> {
        let pay = |points| {
            let after = left.get().checked_sub(points);
            left.set(after.unwrap_or(0));
            after.is_some()
        };
        self.draw_if(glyph, pay, pen)
    }

    /// Draw `glyph`, with its instructions if `run` allows its number of program points.
    fn draw_if(&self, glyph: GlyphId, run: impl FnOnce(usize) -> bool, pen: &mut impl OutlinePen) -> Option<Result<(), DrawError>> {
        let outline = self.font.outline_glyphs().get(glyph)?;
        Some(match self.interpreter().filter(|_| self.count(glyph).is_some_and(run)) {
            Some(instance) => draw_instructed(&self.font, instance, glyph, pen),
            None => outline.draw(DrawSettings::unhinted(Size::unscaled(), &self.location), pen).map(|_| ()),
        })
    }

    fn interpreter(&self) -> Option<&HintingInstance> {
        self.started()?.as_ref().ok()
    }

    /// The font's programs once they have run. `None` when the font does not need them.
    fn started(&self) -> Option<&Result<HintingInstance, NotInstructed>> {
        Some(self.programs().0.as_ref()?.get_or_init(|| start(&self.font, &self.location)))
    }

    /// Whether the font needs its instructions but every glyph is drawn without them, because the font's own programs
    /// fail or go over a limit. False for a font whose programs turn the instructions off.
    pub fn programs_failed(&self) -> bool {
        matches!(self.started(), Some(Err(NotInstructed::Failed)))
    }

    /// How long drawing `glyph` may take, for a caller that limits what a document may cost: the points that each of
    /// the glyph's programs can reach, added up, with 16 more for each program. Every program may run a million
    /// instructions, and one instruction can visit all the points. `None` when the glyph is drawn from its stored
    /// points.
    pub fn program_points(&self, glyph: GlyphId) -> Option<usize> {
        self.interpreter()?;
        self.count(glyph)
    }

    /// Whether the font's glyphs are drawn with their instructions but `glyph` is not, because it has more parts or
    /// more [program points](Self::program_points) than [`Self::draw`] allows. A glyph with too many parts counts only
    /// when it or a part of it has instructions, or when none are found in the first 512 references to parts.
    pub fn is_over_limit(&self, glyph: GlyphId) -> bool {
        self.is_instructed() && self.walk(glyph).is_some_and(|walk| walk.over_limit && walk.may_have_program(glyph))
    }

    /// Whether the font's glyphs are drawn with their instructions: it needs them, and its own programs neither fail
    /// nor turn them off.
    pub fn is_instructed(&self) -> bool {
        self.interpreter().is_some()
    }

    /// The program points of `glyph`; `None` when it is over a limit.
    fn count(&self, glyph: GlyphId) -> Option<usize> {
        self.walk(glyph).filter(|walk| !walk.over_limit).map(|walk| walk.program_points)
    }

    fn walk(&self, glyph: GlyphId) -> Option<Walk<'a>> {
        let mut walk = Walk {
            loca: self.font.loca(None).ok()?,
            glyf: self.font.glyf().ok()?,
            each_program: PROGRAM_POINTS + usize::from(self.font.maxp().ok()?.max_twilight_points().unwrap_or_default()),
            parts: 0,
            program_points: 0,
            over_limit: false,
        };
        walk.over_limit = walk.visit(glyph).is_none();
        Some(walk)
    }
}

/// Adds up the program points of a glyph.
struct Walk<'a> {
    loca: Loca<'a>,
    glyf: Glyf<'a>,
    /// What each program adds beside the points of its glyph.
    each_program: usize,
    parts: usize,
    program_points: usize,
    /// Whether the glyph ended past a limit.
    over_limit: bool,
}

impl Walk<'_> {
    /// Whether `glyph` or a part of it has a program. Each glyph is read once. True also when none is found in the
    /// first [`MAX_SEARCHED_PARTS`] references to parts.
    fn may_have_program(&self, glyph: GlyphId) -> bool {
        let (mut seen, mut unread) = (HashSet::from([glyph]), vec![glyph]);
        let mut left = MAX_SEARCHED_PARTS;
        while let Some(glyph) = unread.pop() {
            let has_program = match self.loca.get(glyph, &self.glyf).and_then(|glyph| glyph.into_glyph()) {
                Some(Glyph::Simple(simple)) => simple.instruction_length() != 0,
                Some(Glyph::Composite(composite)) => {
                    for (part, _) in composite.component_glyphs_and_flags() {
                        if left == 0 {
                            return true;
                        }
                        left -= 1;
                        let part = GlyphId::from(part);
                        if seen.insert(part) {
                            unread.push(part);
                        }
                    }
                    // This reads the parts again, which are within the limit here.
                    composite.instructions().is_some_and(|program| !program.is_empty())
                }
                None => false,
            };
            if has_program {
                return true;
            }
        }
        false
    }

    /// The number of points of `glyph`, with its parts. `None` past a limit, which also ends a glyph that contains
    /// itself.
    fn visit(&mut self, glyph: GlyphId) -> Option<usize> {
        self.parts += 1;
        if self.parts > MAX_GLYPH_PARTS {
            return None;
        }
        let (points, has_program) = match self.loca.get(glyph, &self.glyf).and_then(|glyph| glyph.into_glyph()) {
            Some(Glyph::Simple(simple)) => (simple.num_points(), simple.instruction_length() != 0),
            Some(Glyph::Composite(composite)) => {
                let parts = composite.component_glyphs_and_flags();
                // Finding the instructions reads the whole list of parts, so a list that is too long ends here.
                if parts.clone().nth(MAX_GLYPH_PARTS - self.parts).is_some() {
                    return None;
                }
                let has_program = composite.instructions().is_some_and(|program| !program.is_empty());
                let mut points = 0;
                for (part, _) in parts {
                    points += self.visit(part.into())?;
                }
                (points, has_program)
            }
            None => (0, false),
        };
        if has_program {
            self.program_points += self.each_program + points;
        }
        (self.program_points <= MAX_PROGRAM_POINTS).then_some(points)
    }
}

/// Glyphs in one outline, the composite ones included.
const MAX_GLYPH_PARTS: usize = 128;
/// References to parts that the search for a program in a glyph over the limit reads.
const MAX_SEARCHED_PARTS: usize = 512;
/// The most program points of one outline.
const MAX_PROGRAM_POINTS: usize = 2048;
/// The points that the instructions of a program which visit no points count as.
const PROGRAM_POINTS: usize = 16;
/// The points a font may keep for its programs besides those of a glyph. One instruction can visit them all too.
const MAX_TWILIGHT_POINTS: u16 = 256;
/// Bytes of instruction tables in one font.
const MAX_TABLE_BYTES: usize = 1 << 20;
/// Fonts whose interpreter state is kept.
const MAX_INTERPRETERS: usize = 16;

/// Why a font that needs its instructions is drawn without them.
enum NotInstructed {
    /// Its own programs turn them off.
    TurnedOff,
    /// Its own programs fail or go over a limit.
    Failed,
}

/// Run the font program and the control value program of `font` at one pixel per font unit.
fn start(font: &FontRef<'_>, location: &Location) -> Result<HintingInstance, NotInstructed> {
    let units_per_em = font.head().map_err(|_| NotInstructed::Failed)?.units_per_em();
    let twilight_points = font.maxp().map_err(|_| NotInstructed::Failed)?.max_twilight_points().unwrap_or_default();
    if units_per_em == 0 || twilight_points > MAX_TWILIGHT_POINTS {
        return Err(NotInstructed::Failed);
    }
    // The engine and target skrifa's `require_interpreter` asks for.
    let options = HintingOptions { engine: Engine::Interpreter, target: Target::Mono };
    let outlines = craft_skrifa::MetadataProvider::outline_glyphs(font);
    let instance = HintingInstance::new(&outlines, InterpreterSize::new(f32::from(units_per_em)), LocationRef::new(location.coords()), options)
        .map_err(|_| NotInstructed::Failed)?;
    if instance.is_enabled() { Ok(instance) } else { Err(NotInstructed::TurnedOff) }
}

/// Draw `glyph` with its instructions. An error in them ends them and is not an error here.
fn draw_instructed(font: &FontRef<'_>, instance: &HintingInstance, glyph: GlyphId, pen: &mut impl OutlinePen) -> Result<(), DrawError> {
    let outline = craft_skrifa::MetadataProvider::outline_glyphs(font).get(glyph).ok_or(DrawError::GlyphNotFound(glyph))?;
    match outline.draw(InterpreterSettings::hinted(instance, false), pen) {
        Ok(_) => Ok(()),
        Err(error) => Err(match error {
            InterpreterError::GlyphNotFound(glyph) => DrawError::GlyphNotFound(glyph),
            InterpreterError::InsufficientMemory => DrawError::InsufficientMemory,
            InterpreterError::RecursionLimitExceeded(glyph) => DrawError::RecursionLimitExceeded(glyph),
            InterpreterError::TooManyPoints(glyph) => DrawError::TooManyPoints(glyph),
            InterpreterError::InvalidAnchorPoint(glyph, point) => DrawError::InvalidAnchorPoint(glyph, point),
            _ => DrawError::Malformed,
        }),
    }
}

/// What the interpreter state of a font is made from: the tables its programs read, and the variation location.
struct Key<'a> {
    tables: [&'a [u8]; 7],
    coords: &'a [NormalizedCoord],
}

impl<'a> Key<'a> {
    /// `None` when the tables are longer than [`MAX_TABLE_BYTES`].
    fn new(font: &FontRef<'a>, location: &'a Location) -> Option<Self> {
        let tables = [b"head", b"maxp", b"fpgm", b"prep", b"cvt ", b"cvar", b"gvar"].map(|tag| {
            let bytes = font.table_data(Tag::new(tag)).map(|data| data.as_bytes()).unwrap_or_default();
            // Of `head`, the programs depend on the flags and the em size, not on the checksum and the date, which differ in
            // each subset of a font. Of `gvar`, they depend on the axis count in its 20-byte header.
            let used = match tag {
                b"head" => bytes.get(16..20),
                b"gvar" => bytes.get(..20),
                _ => None,
            };
            used.unwrap_or(bytes)
        });
        (tables.iter().map(|table| table.len()).sum::<usize>() <= MAX_TABLE_BYTES).then(|| Self { tables, coords: location.coords() })
    }
}

/// The interpreter state of one font, started by the first caller that draws with it.
type Shared = Arc<OnceLock<Result<HintingInstance, NotInstructed>>>;

struct Entry {
    tables: [Box<[u8]>; 7],
    coords: Box<[NormalizedCoord]>,
    shared: Shared,
}

/// The interpreter state of the fonts drawn last, the most recent one at the end.
struct Interpreters(Mutex<Vec<Entry>>);

static INTERPRETERS: Interpreters = Interpreters(Mutex::new(Vec::new()));

impl Interpreters {
    fn get(&self, key: &Key<'_>) -> Shared {
        let mut entries = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let found = entries.iter().position(|entry| *entry.coords == *key.coords && entry.tables.iter().zip(key.tables).all(|(a, b)| **a == *b));
        let entry = match found {
            Some(at) => entries.remove(at),
            None => Entry { tables: key.tables.map(Box::from), coords: key.coords.into(), shared: Shared::default() },
        };
        let shared = Arc::clone(&entry.shared);
        if entries.len() >= MAX_INTERPRETERS {
            entries.remove(0);
        }
        entries.push(entry);
        shared
    }
}
