//! The local changes to the interpreter in `vendor/craft-skrifa`.

use skrifa::outline::pen::SvgPen;
use skrifa::raw::ReadError;
use write_fonts::FontBuilder;
use write_fonts::types::Tag;

use super::test_support::{INSTRUCTED_FAMILY, composite, font, move_second_square, square};
use super::*;

const ADD: u8 = 0x60;
const CALL: u8 = 0x2B;
const CLEAR: u8 = 0x22;
const DUP: u8 = 0x20;
const ENDF: u8 = 0x2D;
const FDEF: u8 = 0x2C;
const GETVARIATION: u8 = 0x91;
const IUP_X: u8 = 0x31;
const JROT: u8 = 0x78;
const LT: u8 = 0x50;
const MINDEX: u8 = 0x26;
const NPUSHB: u8 = 0x40;
const PUSHB: u8 = 0xB0;
const PUSHW: u8 = 0xB8;
const SHPIX: u8 = 0x38;
const SLOOP: u8 = 0x17;
const SRP0: u8 = 0x10;
const SRP1: u8 = 0x11;
const SRP2: u8 = 0x12;
const SUB: u8 = 0x61;
const SVTCA_X: u8 = 0x01;
const SWAP: u8 = 0x23;

/// Offsets of limits in the `maxp` table.
const MAX_TWILIGHT: usize = 16;
const MAX_STORAGE: usize = 18;
const MAX_FUNCTIONS: usize = 20;
const MAX_INSTRUCTIONS: usize = 22;
const MAX_STACK: usize = 24;

/// The instructions that pop a point for every count of the loop counter, after the value that SHPIX pops first.
const LOOPED: [(&str, &[u8]); 6] = [
    ("FLIPPT", &[0x80]),
    ("SHP[0]", &[0x32]),
    ("SHP[1]", &[0x33]),
    // Half a pixel.
    ("SHPIX", &[PUSHB, 32, SHPIX]),
    ("IP", &[0x39]),
    ("ALIGNRP", &[0x3C]),
];

/// Push `value`, which the interpreter reads as a signed number.
fn push(value: u16) -> [u8; 3] {
    let [high, low] = value.to_be_bytes();
    [PUSHW, high, low]
}

/// Set the loop counter to 65,535, its largest value: 32,767 + 32,767 + 1.
fn largest_loop_count() -> Vec<u8> {
    [&push(32_767)[..], &push(32_767), &[ADD, PUSHB, 1, ADD, SLOOP]].concat()
}

/// Move points 1 and 2 by different distances and make them the reference points, so that each of [`LOOPED`] changes any
/// point of the glyph's second square, and point 0.
fn references() -> Vec<u8> {
    vec![SVTCA_X, PUSHB, 1, PUSHB, 64, SHPIX, PUSHB, 2, PUSHB, 192, SHPIX, PUSHB, 2, SRP0, PUSHB, 1, SRP1, PUSHB, 2, SRP2]
}

/// A font whose glyph 2, two squares, has the program `glyph`.
#[derive(Clone, Copy, Default)]
struct Programs<'a> {
    font: &'a [u8],
    /// The control value program, which runs after the font program.
    control: &'a [u8],
    glyph: &'a [u8],
    /// Limits in the `maxp` table.
    limits: &'a [(usize, u16)],
    /// How many control values the font has. The interpreter lets the font program jump back 22 times for each.
    control_values: usize,
    /// How many variation axes the font has.
    axes: u16,
    /// How many contours without points follow the second square. They end the drawing with an error after the squares.
    empty_contours: u16,
}

impl Programs<'_> {
    fn build(&self) -> Result<Vec<u8>, ReadError> {
        // A glyph starts with its number of contours. The last point of each one follows its box, here the square's.
        let mut part = square();
        part[..2].copy_from_slice(&(1 + self.empty_contours).to_be_bytes());
        part.splice(12..12, [0, 3].repeat(usize::from(self.empty_contours)));
        let base = font(INSTRUCTED_FAMILY, self.control, &[Vec::new(), square(), composite(&[1, 3], self.glyph), part]);
        let base = FontRef::new(&base)?;
        let maxp_tag = Tag::new(b"maxp");
        let mut maxp = base.table_data(maxp_tag).ok_or(ReadError::TableIsMissing(maxp_tag))?.as_bytes().to_vec();
        for (at, limit) in self.limits {
            maxp[*at..at + 2].copy_from_slice(&limit.to_be_bytes());
        }
        let mut builder = FontBuilder::new();
        for record in base.table_directory().table_records() {
            builder.add_raw(record.tag(), base.table_data(record.tag()).unwrap_or_default().as_bytes());
        }
        builder.add_raw(maxp_tag, maxp);
        builder.add_raw(Tag::new(b"fpgm"), self.font.to_vec());
        builder.add_raw(Tag::new(b"cvt "), vec![0; self.control_values * 2]);
        if self.axes > 0 {
            // Version 1.0, the axis count, no shared tuples, and four glyphs without variation data.
            let mut gvar = vec![0u8; 30];
            gvar[1] = 1;
            gvar[4..6].copy_from_slice(&self.axes.to_be_bytes());
            gvar[11] = 30;
            gvar[13] = 4;
            gvar[19] = 30;
            builder.add_raw(Tag::new(b"gvar"), gvar);
        }
        Ok(builder.build())
    }

    fn draw(&self) -> Result<String, ReadError> {
        let bytes = self.build()?;
        let mut pen = SvgPen::new();
        let drawn = FaceOutlines::new(FontRef::new(&bytes)?, Location::default()).draw(GlyphId::new(2), &mut pen);
        assert_eq!(drawn.is_some_and(|drawn| drawn.is_ok()), self.empty_contours == 0, "the glyph draws");
        Ok(pen.to_string())
    }

    /// Whether the font's own program ends without an error.
    fn starts(&self) -> Result<bool, ReadError> {
        Ok(FaceOutlines::new(FontRef::new(&self.build()?)?, Location::default()).is_instructed())
    }

    /// Assert that a glyph program gets past `few` copies of `code` and not past `many`, with `before` ahead of them. The
    /// interpreter runs up to 1,000,000 instructions, and `many` copies are far fewer.
    fn assert_ends(self, before: &[u8], code: &[u8], few: usize, many: usize) -> Result<(), ReadError> {
        let moved = draw(&move_second_square())?;
        for (count, gets_past) in [(few, true), (many, false)] {
            let program = [before, &code.repeat(count), &[CLEAR], &move_second_square()].concat();
            assert_eq!(Programs { glyph: &program, ..self }.draw()? == moved, gets_past, "{count} times");
        }
        Ok(())
    }
}

fn draw(program: &[u8]) -> Result<String, ReadError> {
    Programs { glyph: program, ..Programs::default() }.draw()
}

#[test]
fn an_instruction_whose_loop_count_is_over_the_stack_does_nothing() -> Result<(), ReadError> {
    for (name, instruction) in LOOPED {
        let once = draw(&[&references()[..], &[PUSHB, 5], instruction].concat())?;
        assert_ne!(once, draw(&references())?, "{name} changes point 5");

        // The first instruction has no points for its count, then two for a count of three. The second one's count is 1 again.
        let empty = [&references()[..], &largest_loop_count(), instruction, &[PUSHB, 5], instruction].concat();
        assert_eq!(draw(&empty)?, once, "{name} without points");
        let two = [&references()[..], &[PUSHB, 4, PUSHB, 5, PUSHB, 3, SLOOP], instruction, instruction].concat();
        assert_eq!(draw(&two)?, once, "{name} with two points for a count of three");
    }
    Ok(())
}

/// What skrifa itself, without the changes in `vendor/craft-skrifa`, draws for a glyph with this program.
fn draw_with_skrifa(program: &[u8]) -> Result<String, ReadError> {
    let bytes = Programs { glyph: program, ..Programs::default() }.build()?;
    let font = FontRef::new(&bytes)?;
    let outlines = font.outline_glyphs();
    let options = skrifa::outline::HintingOptions { engine: skrifa::outline::Engine::Interpreter, target: skrifa::outline::Target::Mono };
    let instance = skrifa::outline::HintingInstance::new(&outlines, Size::new(1000.0), &Location::default(), options);
    let (Some(outline), Ok(instance)) = (outlines.get(GlyphId::new(2)), instance) else { panic!("the font has a glyph and instructions") };
    let mut pen = SvgPen::new();
    assert!(outline.draw(DrawSettings::hinted(&instance, false), &mut pen).is_ok(), "the glyph draws");
    Ok(pen.to_string())
}

#[test]
fn an_instruction_takes_as_many_points_as_its_loop_count() -> Result<(), ReadError> {
    for (name, instruction) in LOOPED {
        // Three points on the stack, the first of which a count of 2 leaves there.
        for count in [2, 3] {
            let program = [&references()[..], &[PUSHB, 4, PUSHB, 5, PUSHB, 6, PUSHB, count, SLOOP], instruction].concat();
            let drawn = draw(&program)?;
            assert_ne!(drawn, draw(&references())?, "{name} changes its points");
            assert_eq!(drawn, draw_with_skrifa(&program)?, "{name}, a count of {count}");
        }
    }
    Ok(())
}

#[test]
fn a_loop_count_over_the_stack_is_an_error_in_pedantic_mode() -> Result<(), ReadError> {
    for (name, instruction) in LOOPED {
        for (count, fails) in [(2, false), (3, true)] {
            let program = [&references()[..], &[PUSHB, 4, PUSHB, 5, PUSHB, count, SLOOP], instruction].concat();
            let bytes = Programs { glyph: &program, ..Programs::default() }.build()?;
            let font = FontRef::new(&bytes)?;
            let outline = craft_skrifa::MetadataProvider::outline_glyphs(&font).get(GlyphId::new(2));
            let (Some(outline), Ok(instance)) = (outline, start(&font, &Location::default(), u64::MAX).instance) else {
                panic!("the font has a glyph and instructions")
            };
            let drawn = outline.draw(InterpreterSettings::hinted(&instance, true), &mut SvgPen::new());
            assert_eq!(matches!(drawn, Err(InterpreterError::HintingFailed(_))), fails, "{name}, a count of {count} for two points");
        }
    }
    Ok(())
}

#[test]
fn mirp_places_a_twilight_point_at_the_whole_distance() -> Result<(), ReadError> {
    const MIRP: u8 = 0xE0;
    const MDRP: u8 = 0xC0;
    const SZP0: u8 = 0x13;
    const SZP1: u8 = 0x14;
    const WCVTP: u8 = 0x44;
    // MIRP puts twilight point 0 one pixel from point 0 of the glyph, and MDRP keeps point 5 at its distance from it.
    let program = [
        &[SVTCA_X, PUSHB, 0, PUSHB, 64, WCVTP, PUSHB, 0, SRP0, PUSHB, 0, SZP1, PUSHB, 0, PUSHB, 0, MIRP][..],
        &[PUSHB, 0, SZP0, PUSHB, 1, SZP1, PUSHB, 0, SRP0, PUSHB, 5, MDRP],
        // Move point 6, which shows that the program came this far.
        &[PUSHB, 6, PUSHB, 64, SHPIX],
    ]
    .concat();
    let drawn = Programs { glyph: &program, control_values: 1, limits: &[(MAX_TWILIGHT, 1)], ..Programs::default() }.draw()?;
    assert_eq!(drawn, draw(&[SVTCA_X, PUSHB, 6, PUSHB, 64, SHPIX])?);
    Ok(())
}

#[test]
fn isect_takes_the_largest_difference_of_two_points() -> Result<(), ReadError> {
    const ISECT: u8 = 0x0F;
    const SVTCA_Y: u8 = 0x00;
    // Point 4 moves by -2^31, which is 2^14 doubled 17 times, away from point 0.
    let far = [&[SVTCA_Y, PUSHB, 4][..], &push(16_384), &[DUP, ADD].repeat(17), &[SHPIX]].concat();
    // Point 5 goes to where the line through points 1 and 2 meets the line through points 0 and 4.
    let program = [&far[..], &[PUSHB, 5, PUSHB, 1, PUSHB, 2, PUSHB, 0, PUSHB, 4, ISECT, PUSHB, 6, PUSHB, 64, SHPIX]].concat();
    assert_ne!(draw(&program)?, draw(&far)?, "the instructions after ISECT run");
    Ok(())
}

#[test]
fn msirp_moves_the_original_of_a_twilight_point() -> Result<(), ReadError> {
    const MDRP: u8 = 0xC0;
    const MSIRP: u8 = 0x3A;
    const SZP0: u8 = 0x13;
    const SZP1: u8 = 0x14;
    // MSIRP puts twilight point 0 one pixel from point 5 of the glyph, and MDRP keeps point 5 at its distance from it.
    let program = [
        &[SVTCA_X, PUSHB, 5, SRP0, PUSHB, 0, SZP1, PUSHB, 0, PUSHB, 64, MSIRP][..],
        &[PUSHB, 0, SZP0, PUSHB, 1, SZP1, PUSHB, 0, SRP0, PUSHB, 5, MDRP],
        // Move point 6, which shows that the program came this far.
        &[PUSHB, 6, PUSHB, 64, SHPIX],
    ]
    .concat();
    let drawn = Programs { glyph: &program, limits: &[(MAX_TWILIGHT, 1)], ..Programs::default() }.draw()?;
    assert_eq!(drawn, draw(&[SVTCA_X, PUSHB, 6, PUSHB, 64, SHPIX])?);
    Ok(())
}

#[test]
fn the_points_of_a_part_can_be_any_distance_apart() -> Result<(), ReadError> {
    const IUP_Y: u8 = 0x30;
    const MD: u8 = 0x4A;
    const SFVTPV: u8 = 0x0E;
    const SPVFS: u8 = 0x0A;
    const SVTCA_Y: u8 = 0x00;
    // The part moves point 0 by -2^30 and points 1 and 2 by 2^30, which is 2^14 doubled 16 times, on both axes.
    let double = [DUP, ADD].repeat(16);
    let mut part = Vec::new();
    for axis in [SVTCA_X, SVTCA_Y] {
        for (point, by) in [(0, 16_384u16.wrapping_neg()), (1, 16_384), (2, 16_384)] {
            part.extend([&[axis, PUSHB, point][..], &push(by), &double, &[SHPIX]].concat());
        }
        // Point 1 goes past point 2, so that IUP places point 2 between points 0 and 1.
        part.extend([&[PUSHB, 1][..], &push(16_384), &[SHPIX]].concat());
    }
    let draw = |program: &[u8]| {
        let glyphs = [Vec::new(), square(), composite(&[1], &part), composite(&[2], program)];
        let bytes = font(INSTRUCTED_FAMILY, &[], &glyphs);
        let mut pen = SvgPen::new();
        let drawn = FaceOutlines::new(FontRef::new(&bytes)?, Location::default()).draw(GlyphId::new(3), &mut pen);
        assert!(drawn.is_some_and(|drawn| drawn.is_ok()), "the glyph draws");
        Ok::<_, ReadError>(pen.to_string())
    };
    // Move points 0 and 1 by different distances for IUP to follow.
    let touch = [PUSHB, 0, PUSHB, 64, SHPIX, PUSHB, 1, PUSHB, 128, SHPIX];
    let diagonal = [&push(0x2D41)[..], &push(0x2D41), &[SPVFS, SFVTPV]].concat();
    for (name, code) in [
        ("IUP on x", [&[SVTCA_X][..], &touch, &[IUP_X]].concat()),
        ("IUP on y", [&[SVTCA_Y][..], &touch, &[IUP_Y]].concat()),
        ("MD on x", vec![SVTCA_X, PUSHB, 1, PUSHB, 0, MD]),
        ("MD on y", vec![SVTCA_Y, PUSHB, 1, PUSHB, 0, MD]),
        ("MD on a diagonal", [&diagonal[..], &[PUSHB, 1, PUSHB, 0, MD]].concat()),
    ] {
        let after = [&code[..], &[SVTCA_X, PUSHB, 3, PUSHB, 64, SHPIX]].concat();
        assert_ne!(draw(&after)?, draw(&code)?, "the instructions after {name} run");
    }
    Ok(())
}

#[test]
fn a_jump_to_before_the_program_is_an_error() -> Result<(), ReadError> {
    const JMPR: u8 = 0x1C;
    const JROF: u8 = 0x79;
    // The jump counts from its own instruction, which the instructions that push its values precede.
    for (name, condition, jump) in [("JMPR", None, JMPR), ("JROT", Some(1), JROT), ("JROF", Some(0), JROF)] {
        let program = |distance: u16| {
            let mut program = push(distance).to_vec();
            program.extend(condition.map(|condition| [PUSHB, condition]).into_iter().flatten());
            program.push(jump);
            program
        };
        let at = program(0).len() as u16 - 1;
        assert!(!Programs { font: &program((at + 1).wrapping_neg()), ..Programs::default() }.starts()?, "{name} to before the program");
        assert!(Programs { font: &program(1), ..Programs::default() }.starts()?, "{name} to the end of the program");
    }
    Ok(())
}

#[test]
fn each_program_starts_with_an_empty_stack() -> Result<(), ReadError> {
    // Both programs leave 20 values, and the stack has room for 32.
    let values = [&[NPUSHB, 20][..], &[0; 20]].concat();
    assert!(Programs { font: &values, control: &values, ..Programs::default() }.starts()?);
    let twice = values.repeat(2);
    assert!(!Programs { font: &twice, ..Programs::default() }.starts()?, "one program with 40 values");
    Ok(())
}

#[test]
fn values_moved_on_the_stack_count_as_work() -> Result<(), ReadError> {
    // 30,000 values, of which each MINDEX moves 29,000.
    let mut fill = Vec::new();
    for _ in 0..120 {
        fill.extend([NPUSHB, 250]);
        fill.extend([0; 250]);
    }
    let move_index = [&push(29_000)[..], &[MINDEX]].concat();
    Programs { limits: &[(MAX_STACK, 30_000)], ..Programs::default() }.assert_ends(&fill, &move_index, 100, 5_000)
}

#[test]
fn contours_that_iup_walks_count_as_work() -> Result<(), ReadError> {
    Programs { empty_contours: 30_000, ..Programs::default() }.assert_ends(&[], &[IUP_X], 100, 1_000)
}

/// What an instruction does beyond a fixed amount is taken from the limit of the caller, too.
#[test]
fn work_counts_the_points_and_values_that_an_instruction_visits() -> Result<(), ReadError> {
    const TWILIGHT: u16 = 200;
    let work = |squares: usize, program: &[u8]| -> Result<u64, ReadError> {
        let base = font(INSTRUCTED_FAMILY, &[], &[Vec::new(), square(), composite(&vec![1; squares], program)]);
        let base = FontRef::new(&base)?;
        let maxp_tag = Tag::new(b"maxp");
        let mut maxp = base.table_data(maxp_tag).ok_or(ReadError::TableIsMissing(maxp_tag))?.as_bytes().to_vec();
        for (at, limit) in [(MAX_TWILIGHT, TWILIGHT), (MAX_STACK, 300)] {
            maxp[at..at + 2].copy_from_slice(&limit.to_be_bytes());
        }
        let mut builder = FontBuilder::new();
        builder.add_raw(maxp_tag, maxp);
        for record in base.table_directory().table_records().iter().filter(|record| record.tag() != maxp_tag) {
            builder.add_raw(record.tag(), base.table_data(record.tag()).unwrap_or_default().as_bytes());
        }
        let bytes = builder.build();
        let limit = WorkLimit::new(1_000_000);
        let drawn = FaceOutlines::new(FontRef::new(&bytes)?, Location::default()).draw_within(GlyphId::new(2), &limit, &mut SvgPen::new());
        assert!(matches!(drawn, Some(Ok(()))) && !limit.is_reached());
        Ok(1_000_000 - limit.left())
    };

    // Instructions that visit every point of the glyph: 400 points against 8.
    let added = |squares, code: &[u8]| Ok::<_, ReadError>(work(squares, &code.repeat(10))? - work(squares, &[SVTCA_X])?);
    let every_point = |last: u16| {
        let flip_to_last = |flip_range: u8| [&push(0)[..], &push(last), &[flip_range]].concat();
        [("IUP", vec![IUP_X]), ("SHZ", vec![PUSHB, 1, 0x36]), ("FLIPRGON", flip_to_last(0x81)), ("FLIPRGOFF", flip_to_last(0x82))]
    };
    for ((name, in_few), (_, in_many)) in every_point(7).into_iter().zip(every_point(399)) {
        let (few, many) = (added(2, &in_few)?, added(100, &in_many)?);
        assert!(many >= few + 10 * 50, "{name}: {few} and {many}");
    }
    for flip_range in [0x81, 0x82] {
        let code = [PUSHB + 1, 0, 3, flip_range];
        assert_eq!(added(2, &code)?, added(100, &code)?, "a range of four points");
    }

    // SZP2 chooses the font's own points, which are one contour that SHC shifts.
    let contour = |zone| work(2, &[&[PUSHB, zone, 0x15][..], &[PUSHB, 0, 0x34].repeat(10)].concat());
    let (own, glyph) = (contour(0)?, contour(1)?);
    assert!(own >= glyph + 10 * u64::from(TWILIGHT) / 8, "SHC: {glyph} and {own}");

    // Instructions that take 200 values from the stack, against CLEAR.
    let values = [&[NPUSHB, 200][..], &[0; 200]].concat();
    let cleared = work(2, &[&values[..], &[CLEAR]].concat())?;
    let taken: [(&str, &[u8]); 3] = [("FLIPPT", &[PUSHB, 200, SLOOP, 0x80]), ("DELTAP1", &[PUSHB, 100, 0x5D]), ("DELTAC1", &[PUSHB, 100, 0x73])];
    for (name, code) in taken {
        let used = work(2, &[&values[..], code].concat())?;
        assert!(used >= cleared + 100, "{name}: {cleared} and {used}");
    }
    Ok(())
}

#[test]
fn a_font_reserves_memory_for_its_programs() -> Result<(), ReadError> {
    let bytes = |limits: &[(usize, u16)], control_values| {
        let font = Programs { limits, control_values, ..Programs::default() }.build()?;
        Ok::<_, ReadError>(FaceOutlines::new(FontRef::new(&font)?, Location::default()).program_bytes())
    };
    assert_eq!(bytes(&[], 0)?, 0);
    assert_eq!(bytes(&[(MAX_FUNCTIONS, 3)], 0)?, 3 * 16);
    assert_eq!(bytes(&[(MAX_INSTRUCTIONS, 3)], 0)?, 3 * 16);
    assert_eq!(bytes(&[(MAX_STORAGE, 3)], 0)?, 3 * 4);
    assert_eq!(bytes(&[(MAX_TWILIGHT, 3)], 0)?, 3 * 17);
    assert_eq!(bytes(&[], 3)?, 3 * 4);

    let ordinary = font("Ordinary", &[0; 8], &[square()]);
    assert_eq!(FaceOutlines::new(FontRef::new(&ordinary)?, Location::default()).program_bytes(), 0);
    Ok(())
}

#[test]
fn values_pushed_by_one_instruction_count_as_work() -> Result<(), ReadError> {
    let axes = Programs { limits: &[(MAX_STACK, 16_000)], axes: 16_000, ..Programs::default() };
    axes.assert_ends(&[], &[GETVARIATION, CLEAR], 100, 2_000)?;

    // A function of 30 instructions that each push 255 values.
    let mut pushes = Vec::new();
    for _ in 0..30 {
        pushes.extend([NPUSHB, 255]);
        pushes.extend([0; 255]);
    }
    let function = [&[PUSHB, 0, FDEF][..], &pushes, &[CLEAR, ENDF]].concat();
    let inline = Programs { font: &function, limits: &[(MAX_STACK, 8_000), (MAX_FUNCTIONS, 1)], ..Programs::default() };
    inline.assert_ends(&[], &[PUSHB, 0, CALL], 100, 4_000)
}

/// A font program that defines `count` functions with the numbers from 20,000, which are over the fonts' limits here, so
/// that the interpreter looks for each number.
fn define(count: u16) -> Vec<u8> {
    let body = [DUP, FDEF, ENDF, PUSHB, 1, ADD, DUP];
    // From JROT back over LT, the last number, SWAP and the distance itself to the body.
    let back = (body.len() as u16 + 8).wrapping_neg();
    [&push(20_000), &body[..], &push(back), &[SWAP], &push(20_000 + count), &[LT, JROT]].concat()
}

#[test]
fn a_search_for_a_function_counts_as_work() -> Result<(), ReadError> {
    let functions = define(2_000);
    let calls = Programs { font: &functions, limits: &[(MAX_FUNCTIONS, 2_000)], control_values: 1_000, ..Programs::default() };
    calls.assert_ends(&[], &[&push(20_000)[..], &[CALL]].concat(), 100, 10_000)?;

    let functions = define(6_000);
    let definitions = Programs { font: &functions, limits: &[(MAX_FUNCTIONS, 6_000)], control_values: 1_000, ..Programs::default() };
    assert!(!definitions.starts()?, "6,000 definitions look through 6,000 entries each");
    Ok(())
}

#[test]
fn the_instructions_of_a_definition_count_as_work() -> Result<(), ReadError> {
    for (times, starts) in [(10, true), (40, false)] {
        // Define a function of 30,000 instructions again and again, with the times left on the stack.
        let definition = [&[PUSHB, 0, FDEF][..], &[SVTCA_X; 30_000], &[ENDF, PUSHB, 1, SUB, DUP]].concat();
        // From JROT back over SWAP and the distance itself to the definition.
        let back = (definition.len() as u16 + 4).wrapping_neg();
        let program = [&[PUSHB, times][..], &definition, &push(back), &[SWAP, JROT]].concat();
        let programs = Programs { font: &program, limits: &[(MAX_FUNCTIONS, 1)], ..Programs::default() };
        assert_eq!(programs.starts()?, starts, "{times} times");
    }
    Ok(())
}
