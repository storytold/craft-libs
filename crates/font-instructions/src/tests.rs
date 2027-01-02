use skrifa::FontRef;
use skrifa::raw::ReadError;

use super::test_support::{INSTRUCTED_FAMILY, MOVED_BY, MOVED_GLYPH, composite, endless, font, move_second_square, square, stroke_font};
use super::*;

/// The left edge of each contour, in drawing order.
#[derive(Default)]
struct LeftEdges(Vec<f32>);

impl LeftEdges {
    fn add(&mut self, x: f32) {
        if let Some(edge) = self.0.last_mut() {
            *edge = edge.min(x);
        }
    }
}

impl OutlinePen for LeftEdges {
    fn move_to(&mut self, x: f32, _: f32) {
        self.0.push(x);
    }
    fn line_to(&mut self, x: f32, _: f32) {
        self.add(x);
    }
    fn quad_to(&mut self, _: f32, _: f32, x: f32, _: f32) {
        self.add(x);
    }
    fn curve_to(&mut self, _: f32, _: f32, _: f32, _: f32, x: f32, _: f32) {
        self.add(x);
    }
    fn close(&mut self) {}
}

fn left_edges(bytes: &[u8], glyph: u32) -> Result<Vec<f32>, ReadError> {
    let face = FaceOutlines::new(FontRef::new(bytes)?, Location::default());
    let mut pen = LeftEdges::default();
    assert!(matches!(face.draw(GlyphId::new(glyph), &mut pen), Some(Ok(()))), "the glyph draws");
    Ok(pen.0)
}

fn program_points(bytes: &[u8], glyph: u32) -> Result<Option<usize>, ReadError> {
    Ok(FaceOutlines::new(FontRef::new(bytes)?, Location::default()).program_points(GlyphId::new(glyph)))
}

/// A font for the interpreter whose glyph 2 is drawn by `program`, after the control value program `prep`.
fn instructed(prep: &[u8], program: &[u8]) -> Vec<u8> {
    font(INSTRUCTED_FAMILY, prep, &[Vec::new(), square(), composite(&[1, 1], program)])
}

const STORED: [f32; 2] = [0.0, 0.0];

fn moved() -> [f32; 2] {
    [0.0, f32::from(MOVED_BY)]
}

#[test]
fn only_a_font_that_needs_its_instructions_is_drawn_with_them() -> Result<(), ReadError> {
    assert_eq!(left_edges(&stroke_font(INSTRUCTED_FAMILY), MOVED_GLYPH)?, moved(), "the program's distance is in font units");
    assert_eq!(left_edges(&stroke_font("Ordinary"), MOVED_GLYPH)?, STORED);
    Ok(())
}

#[test]
fn a_glyph_the_font_lacks_has_no_outline() -> Result<(), ReadError> {
    let bytes = stroke_font(INSTRUCTED_FAMILY);
    let face = FaceOutlines::new(FontRef::new(&bytes)?, Location::default());
    assert!(face.draw(GlyphId::new(99), &mut LeftEdges::default()).is_none());
    Ok(())
}

#[test]
fn stored_points_are_drawn_when_the_font_programs_fail_or_turn_instructions_off() -> Result<(), ReadError> {
    assert_eq!(left_edges(&instructed(&endless(), &move_second_square()), MOVED_GLYPH)?, STORED);
    // PUSHB[1] 1 1, INSTCTRL.
    let turned_off = instructed(&[0xB1, 1, 1, 0x8E], &move_second_square());
    assert_eq!(left_edges(&turned_off, MOVED_GLYPH)?, STORED);
    assert_eq!(program_points(&turned_off, MOVED_GLYPH)?, None, "nothing to pay for");
    let is_instructed = |bytes: &[u8]| Ok::<_, ReadError>(FaceOutlines::new(FontRef::new(bytes)?, Location::default()).is_instructed());
    assert!(!is_instructed(&turned_off)?);
    assert!(!is_instructed(&stroke_font("Ordinary"))?);
    assert!(is_instructed(&stroke_font(INSTRUCTED_FAMILY))?);

    let failed = |bytes: &[u8]| Ok::<_, ReadError>(FaceOutlines::new(FontRef::new(bytes)?, Location::default()).programs_failed());
    assert!(failed(&instructed(&endless(), &move_second_square()))?);
    assert!(failed(&with_value(b"maxp", 16, MAX_TWILIGHT_POINTS + 1)?)?);
    assert!(!failed(&turned_off)?, "the font asks for its stored points");
    assert!(!failed(&stroke_font("Ordinary"))?);
    assert!(!failed(&stroke_font(INSTRUCTED_FAMILY))?);
    Ok(())
}

#[test]
fn a_glyph_program_that_fails_keeps_the_points_it_moved() -> Result<(), ReadError> {
    let mut program = move_second_square();
    program.extend(endless());
    assert_eq!(left_edges(&instructed(&[], &program), MOVED_GLYPH)?, moved());
    Ok(())
}

/// [`stroke_font`] for the interpreter with `value` written `at` bytes into the table `tag`.
fn with_value(tag: &[u8; 4], at: usize, value: u16) -> Result<Vec<u8>, ReadError> {
    let mut bytes = stroke_font(INSTRUCTED_FAMILY);
    let start = FontRef::new(&bytes)?.table_directory().table_records().iter().find(|r| r.tag() == Tag::new(tag)).map(|r| r.offset() as usize);
    let at = start.ok_or(ReadError::OutOfBounds)? + at;
    bytes[at..at + 2].copy_from_slice(&value.to_be_bytes());
    Ok(bytes)
}

#[test]
fn a_font_without_an_em_size_draws_its_stored_points() -> Result<(), ReadError> {
    let bytes = with_value(b"head", 18, 0)?;
    assert_eq!(left_edges(&bytes, MOVED_GLYPH)?, STORED);
    assert_eq!(program_points(&bytes, MOVED_GLYPH)?, None);
    Ok(())
}

#[test]
fn a_font_that_keeps_too_many_points_of_its_own_draws_its_stored_points() -> Result<(), ReadError> {
    let twilight_points = |count| with_value(b"maxp", 16, count);
    assert_eq!(left_edges(&twilight_points(MAX_TWILIGHT_POINTS)?, MOVED_GLYPH)?, moved());
    assert_eq!(left_edges(&twilight_points(MAX_TWILIGHT_POINTS + 1)?, MOVED_GLYPH)?, STORED);
    Ok(())
}

/// One instruction can visit every point of its program, and each composite glyph around another has a program that
/// reaches the same points again.
#[test]
fn programs_that_reach_too_many_points_are_not_run() -> Result<(), ReadError> {
    const SQUARES: usize = 100;
    let nested = |programs: usize| {
        let mut glyphs = vec![Vec::new(), square(), composite(&[1; SQUARES], &move_second_square())];
        glyphs.extend((3..programs + 2).map(|glyph| composite(&[glyph as u16 - 1], &move_second_square())));
        font(INSTRUCTED_FAMILY, &[], &glyphs)
    };
    let most = MAX_PROGRAM_POINTS / (SQUARES * 4 + PROGRAM_POINTS);
    let last_glyph = |programs: usize| programs as u32 + 1;
    assert_eq!(left_edges(&nested(most), last_glyph(most))?[1], f32::from(MOVED_BY) * most as f32, "every program moves the square");
    let bytes = nested(most + 1);
    assert_eq!(left_edges(&bytes, last_glyph(most + 1))?[..2], STORED);
    let face = FaceOutlines::new(FontRef::new(&bytes)?, Location::default());
    assert!(face.is_over_limit(GlyphId::new(last_glyph(most + 1))));
    assert!(!face.is_over_limit(GlyphId::new(last_glyph(most))), "the glyph with one program less");
    Ok(())
}

#[test]
fn a_glyph_that_has_no_instructions_to_run_is_not_over_a_limit() -> Result<(), ReadError> {
    // Glyph 3 has too many parts, the first of which is glyph 2.
    let mut parts = [1; MAX_GLYPH_PARTS];
    parts[0] = 2;
    let is_over_limit = |family, prep: &[u8], of_part: &[u8], of_glyph: &[u8]| -> Result<bool, ReadError> {
        let bytes = font(family, prep, &[Vec::new(), square(), composite(&[1, 1], of_part), composite(&parts, of_glyph)]);
        Ok(FaceOutlines::new(FontRef::new(&bytes)?, Location::default()).is_over_limit(GlyphId::new(3)))
    };
    let program = move_second_square();
    assert!(is_over_limit(INSTRUCTED_FAMILY, &[], &[], &program)?, "the glyph has a program");
    assert!(is_over_limit(INSTRUCTED_FAMILY, &[], &program, &[])?, "a part has a program");
    assert!(!is_over_limit(INSTRUCTED_FAMILY, &[], &[], &[])?, "no program");
    assert!(!is_over_limit("Ordinary", &[], &[], &program)?, "a font drawn from its stored points");
    assert!(!is_over_limit(INSTRUCTED_FAMILY, &endless(), &[], &program)?, "the font's own program fails");
    Ok(())
}

#[test]
fn a_program_in_a_part_past_the_limit_counts() -> Result<(), ReadError> {
    let is_over_limit = |glyphs: &[Vec<u8>]| -> Result<bool, ReadError> {
        let bytes = font(INSTRUCTED_FAMILY, &[], glyphs);
        Ok(FaceOutlines::new(FontRef::new(&bytes)?, Location::default()).is_over_limit(GlyphId::new(glyphs.len() as u32 - 1)))
    };
    let mut parts = [1; MAX_GLYPH_PARTS];
    parts[MAX_GLYPH_PARTS - 1] = 2;
    let last_part = |program: &[u8]| [Vec::new(), square(), composite(&[1, 1], program), composite(&parts, &[])];
    assert!(is_over_limit(&last_part(&move_second_square()))?, "the last part has a program");
    assert!(!is_over_limit(&last_part(&[]))?, "no part has one");

    // Each glyph is the one before it twice, so the last one is a million squares.
    let mut doubled = vec![Vec::new(), square()];
    doubled.extend((1..=20).map(|glyph| composite(&[glyph, glyph], &[])));
    assert!(!is_over_limit(&doubled)?, "each glyph is read once");

    assert!(!is_over_limit(&[Vec::new(), square(), composite(&[1; MAX_SEARCHED_PARTS], &[])])?, "every part is read");
    assert!(is_over_limit(&[Vec::new(), square(), composite(&[1; MAX_SEARCHED_PARTS + 1], &[])])?, "not every part is read");
    Ok(())
}

/// Finding a composite glyph's instructions reads its whole list of parts.
#[test]
fn a_list_of_too_many_parts_is_not_read_for_each_part() -> Result<(), ReadError> {
    // The first part of glyph 2 is glyph 2, so each part visited would lead back to the same list.
    let mut parts = vec![1; 10_000];
    parts[0] = 2;
    let bytes = font(INSTRUCTED_FAMILY, &[], &[Vec::new(), square(), composite(&parts, &move_second_square())]);
    let face = FaceOutlines::new(FontRef::new(&bytes)?, Location::default());
    let walk = face.walk(GlyphId::new(2)).ok_or(ReadError::OutOfBounds)?;
    assert!(walk.over_limit);
    assert_eq!(walk.parts, 1, "the glyph itself, and no part of it");
    Ok(())
}

#[test]
fn program_points_count_what_each_program_can_reach() -> Result<(), ReadError> {
    let instructed = stroke_font(INSTRUCTED_FAMILY);
    assert_eq!(program_points(&instructed, MOVED_GLYPH)?, Some(PROGRAM_POINTS + 8));
    assert_eq!(program_points(&with_value(b"maxp", 16, 5)?, MOVED_GLYPH)?, Some(PROGRAM_POINTS + 8 + 5), "the font's own points");
    assert_eq!(program_points(&instructed, 1)?, Some(0), "the square alone has no program");
    assert_eq!(program_points(&stroke_font("Ordinary"), MOVED_GLYPH)?, None);
    Ok(())
}

#[test]
fn a_caller_can_limit_the_work_of_many_glyphs() -> Result<(), ReadError> {
    // The program goes on after it has moved the square.
    let bytes = instructed(&[], &[move_second_square(), vec![0x01; 100]].concat());
    let face = FaceOutlines::new(FontRef::new(&bytes)?, Location::default());
    let draw = |glyph, limit: &WorkLimit| {
        let mut pen = LeftEdges::default();
        assert!(matches!(face.draw_within(GlyphId::new(glyph), limit, &mut pen), Some(Ok(()))));
        pen.0
    };
    let limit = WorkLimit::new(1_000_000);
    assert_eq!(draw(MOVED_GLYPH, &limit), moved());
    let work = 1_000_000 - limit.left();
    assert!((100..1_000).contains(&work), "the instructions that ran, and not those that may run: {work}");

    for (units, first, second, why) in [
        (2 * work, moved(), moved(), "enough for two"),
        (2 * work - 1, moved(), STORED, "the second is stopped at its last instruction"),
        (work + work / 2, moved(), STORED, "the second is stopped in the middle"),
        (work, moved(), STORED, "nothing for the second"),
        (1, STORED, STORED, "the first is stopped"),
    ] {
        let limit = WorkLimit::new(units);
        assert_eq!([draw(MOVED_GLYPH, &limit), draw(MOVED_GLYPH, &limit)], [first, second], "{why}");
        assert_eq!(limit.left(), 0, "{why}");
        assert_eq!(limit.is_reached(), second == STORED, "{why}");
    }

    let nothing = WorkLimit::new(0);
    assert_eq!(draw(1, &nothing), [0.0], "the square has no program");
    assert!(!nothing.is_reached());
    Ok(())
}

#[test]
fn the_work_of_the_font_programs_is_taken_from_the_limit() -> Result<(), ReadError> {
    let start =
        |bytes: &[u8], limit: &WorkLimit| Ok::<_, ReadError>(FaceOutlines::new(FontRef::new(bytes)?, Location::default()).start_within(limit));
    let long = instructed(&[0x01; 500], &move_second_square());
    for (bytes, why) in [(&long, "the programs end"), (&instructed(&endless(), &move_second_square()), "they fail")] {
        let limit = WorkLimit::new(1_000_000);
        assert!(start(bytes, &limit)?, "{why}");
        let work = 1_000_000 - limit.left();
        assert!(work >= 100, "{why}: {work}");
        for (units, starts) in [(work, true), (work - 1, false), (0, false)] {
            let limit = WorkLimit::new(units);
            assert_eq!(start(bytes, &limit)?, starts, "{why}, {units} of {work} units");
            assert_eq!((limit.left(), limit.is_reached()), (0, !starts), "{why}, {units} of {work} units");
        }
    }
    // The limit of one caller does not keep another from drawing with the programs.
    assert_eq!(left_edges(&long, MOVED_GLYPH)?, moved());
    let limit = WorkLimit::new(1_000_000);
    assert!(FaceOutlines::new_within(FontRef::new(&long)?, Location::default(), &limit).is_instructed());
    assert!(limit.left() <= 999_500, "the work is taken: {} units are left", limit.left());

    // No other test draws these fonts, so their programs have not run before.
    let endless = [&[0x01; 333][..], &endless()].concat();
    for (prep, draws, why) in [(&[0x01; 444][..], moved(), "the programs end"), (&endless[..], STORED, "they fail")] {
        let bytes = instructed(prep, &move_second_square());
        let face = FaceOutlines::new(FontRef::new(&bytes)?, Location::default());
        let limit = WorkLimit::new(100);
        assert!(!face.start_within(&limit), "{why}");
        assert_eq!((limit.left(), limit.is_reached()), (0, true), "{why}");
        let shared = face.programs().0.as_ref().ok_or(ReadError::OutOfBounds)?;
        assert!(shared.get().is_none(), "{why}: the limit stopped them, and that is not kept");
        let stopped = FaceOutlines::new_within(FontRef::new(&bytes)?, Location::default(), &WorkLimit::new(100));
        assert!(!stopped.programs().are_needed(), "{why}: the glyphs are drawn from their stored points");
        assert_eq!(left_edges(&bytes, MOVED_GLYPH)?, draws, "{why}");
        assert!(face.start_within(&WorkLimit::new(u64::MAX)) && shared.get().is_some(), "{why}");
    }

    let nothing = WorkLimit::new(0);
    assert!(start(&stroke_font("Ordinary"), &nothing)?, "no programs");
    assert!(!nothing.is_reached());
    Ok(())
}

#[test]
fn references_to_parts_are_counted_up_to_a_limit() -> Result<(), ReadError> {
    // Glyph 0 is empty. Glyph 4 leads to glyph 3 twice, and that to three parts each time.
    let glyphs = [Vec::new(), square(), composite(&[2], &[]), composite(&[0, 0, 1], &[]), composite(&[3, 3], &[])];
    let bytes = font("Ordinary", &[], &glyphs);
    let face = FaceOutlines::new(FontRef::new(&bytes)?, Location::default());
    for (glyph, most, parts, why) in [
        (0, 0, Some(0), "an empty glyph"),
        (1, 0, Some(0), "a simple glyph"),
        (9, 0, Some(0), "a glyph that the font lacks"),
        (3, 3, Some(3), "empty parts count"),
        (4, 8, Some(8), "a list counts for each reference to it"),
        (4, 7, None, "one part over the limit"),
        (2, 1_000, None, "a glyph that contains itself"),
    ] {
        assert_eq!(face.parts_within(GlyphId::new(glyph), most), parts, "{why}");
    }
    Ok(())
}

#[test]
fn kept_programs_draw_what_the_font_draws() -> Result<(), ReadError> {
    let bytes = stroke_font(INSTRUCTED_FAMILY);
    let font = FontRef::new(&bytes)?;
    let programs = FaceOutlines::new(font.clone(), Location::default()).programs().clone();
    assert!(programs.are_needed());
    let edges = |programs| {
        let mut pen = LeftEdges::default();
        let drawn = FaceOutlines::with_programs(font.clone(), Location::default(), programs).draw(GlyphId::new(MOVED_GLYPH), &mut pen);
        assert!(matches!(drawn, Some(Ok(()))));
        pen.0
    };
    assert_eq!(edges(programs), moved());
    assert_eq!(edges(FontPrograms::default()), STORED);

    let ordinary = stroke_font("Ordinary");
    assert!(FaceOutlines::new(FontRef::new(&ordinary)?, Location::default()).programs() == &FontPrograms::default());
    Ok(())
}

/// Each part of an outline has a program with a limit of its own, so the number of parts is limited too.
#[test]
fn a_glyph_with_too_many_parts_draws_its_stored_points() -> Result<(), ReadError> {
    let glyphs = |parts: usize| [Vec::new(), square(), composite(&vec![1; parts], &move_second_square())];
    // The composite glyph counts as a part.
    let most = left_edges(&font(INSTRUCTED_FAMILY, &[], &glyphs(MAX_GLYPH_PARTS - 1)), MOVED_GLYPH)?;
    assert_eq!(most[..2], moved());
    let over = left_edges(&font(INSTRUCTED_FAMILY, &[], &glyphs(MAX_GLYPH_PARTS)), MOVED_GLYPH)?;
    assert_eq!(over[..2], STORED);
    Ok(())
}

#[test]
fn a_glyph_that_contains_itself_is_an_error() -> Result<(), ReadError> {
    let bytes = font(INSTRUCTED_FAMILY, &[], &[Vec::new(), square(), composite(&[2, 2], &[])]);
    let face = FaceOutlines::new(FontRef::new(&bytes)?, Location::default());
    assert!(!matches!(face.draw(GlyphId::new(2), &mut LeftEdges::default()), Some(Ok(()))));
    Ok(())
}

#[test]
fn instruction_tables_over_the_limit_are_not_run() -> Result<(), ReadError> {
    let bytes = stroke_font(INSTRUCTED_FAMILY);
    let with_control_values = |len: usize| -> Result<Vec<u8>, ReadError> {
        let mut builder = write_fonts::FontBuilder::new();
        builder.add_raw(write_fonts::types::Tag::new(b"cvt "), vec![0; len]);
        builder.copy_missing_tables(write_fonts::read::FontRef::new(&bytes).map_err(|_| ReadError::OutOfBounds)?);
        Ok(builder.build())
    };
    assert_eq!(left_edges(&with_control_values(MAX_TABLE_BYTES / 2)?, MOVED_GLYPH)?, moved());
    assert_eq!(left_edges(&with_control_values(MAX_TABLE_BYTES)?, MOVED_GLYPH)?, STORED);
    Ok(())
}

/// A caller can make one `FaceOutlines` for each glyph: the font's programs still run once.
#[test]
fn a_font_shares_its_interpreter_and_another_font_does_not() -> Result<(), ReadError> {
    let (first, second) = (stroke_font(INSTRUCTED_FAMILY), instructed(&[0x01], &[]));
    let (copy, subset, large) = (first.clone(), with_value(b"head", 8, 0x1234)?, with_value(b"head", 18, 2000)?);
    let (first, copy, second) = (FontRef::new(&first)?, FontRef::new(&copy)?, FontRef::new(&second)?);
    let (subset, large) = (FontRef::new(&subset)?, FontRef::new(&large)?);
    let (default, bold) = (Location::default(), Location::new(1));
    let cache = Interpreters(Mutex::new(Vec::new()));
    let shared = |font: &FontRef<'_>, location: &Location| Key::new(font, location).map(|key| cache.get(&key)).ok_or(ReadError::OutOfBounds);

    let state = shared(&first, &default)?;
    assert!(Arc::ptr_eq(&state, &shared(&copy, &default)?));
    assert!(Arc::ptr_eq(&state, &shared(&subset, &default)?), "another checksum");
    assert!(!Arc::ptr_eq(&state, &shared(&large, &default)?), "another em size");
    assert!(!Arc::ptr_eq(&state, &shared(&second, &default)?), "another control value program");
    assert!(!Arc::ptr_eq(&state, &shared(&first, &bold)?), "another variation location");
    Ok(())
}

#[test]
fn the_font_drawn_longest_ago_is_dropped_first() -> Result<(), ReadError> {
    let bytes = stroke_font(INSTRUCTED_FAMILY);
    let font = FontRef::new(&bytes)?;
    let cache = Interpreters(Mutex::new(Vec::new()));
    let shared = |axes: usize| {
        let location = Location::new(axes);
        Key::new(&font, &location).map(|key| cache.get(&key)).ok_or(ReadError::OutOfBounds)
    };
    let (kept, dropped) = (shared(0)?, shared(1)?);
    for axes in 2..MAX_INTERPRETERS {
        shared(axes)?;
    }
    assert!(Arc::ptr_eq(&kept, &shared(0)?), "a full cache keeps every font");
    shared(MAX_INTERPRETERS)?;
    assert!(Arc::ptr_eq(&kept, &shared(0)?), "the font drawn again stays");
    assert!(!Arc::ptr_eq(&dropped, &shared(1)?));
    Ok(())
}
