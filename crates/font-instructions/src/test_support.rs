//! TrueType fonts built in memory, for tests of code that draws glyphs.

use write_fonts::FontBuilder;
use write_fonts::types::Tag;

/// The family name of a font that skrifa draws with its instructions.
pub const INSTRUCTED_FAMILY: &str = "DFKai-SB";
/// The glyph of [`stroke_font`] whose program moves its second square.
pub const MOVED_GLYPH: u32 = 2;
/// How far right that program moves it, in font units.
pub const MOVED_BY: i16 = 300;

/// A font of 1,000 units per em with three glyphs: an empty one, a 100-unit square at the origin, and
/// [`MOVED_GLYPH`], two of these squares in the same place, the second of which its program moves by [`MOVED_BY`].
pub fn stroke_font(family: &str) -> Vec<u8> {
    font(family, &[], &[Vec::new(), square(), composite(&[1, 1], &move_second_square())])
}

/// A font of 1,000 units per em with the given control value program and `glyf` entries.
pub fn font(family: &str, prep: &[u8], glyphs: &[Vec<u8>]) -> Vec<u8> {
    let count = glyphs.len() as u16;
    let mut head = vec![0u8; 54];
    head[18..20].copy_from_slice(&1000u16.to_be_bytes());
    // Long `loca` offsets.
    head[50..52].copy_from_slice(&1u16.to_be_bytes());
    let mut hhea = vec![0u8; 36];
    hhea[34..36].copy_from_slice(&count.to_be_bytes());
    // Version 1.0. The other limits stay 0; the interpreter allows a stack of 32 more than the table states.
    let mut maxp = vec![0u8; 32];
    maxp[1] = 1;
    maxp[4..6].copy_from_slice(&count.to_be_bytes());

    let (mut glyf, mut loca) = (Vec::new(), 0u32.to_be_bytes().to_vec());
    for glyph in glyphs {
        glyf.extend_from_slice(glyph);
        glyf.resize(glyf.len().next_multiple_of(4), 0);
        loca.extend_from_slice(&(glyf.len() as u32).to_be_bytes());
    }

    // One record: the family name (1) for Windows (3), Unicode (1), American English (0x409).
    let text: Vec<u8> = family.encode_utf16().flat_map(u16::to_be_bytes).collect();
    let mut name = words(&[0, 1, 18, 3, 1, 0x409, 1, text.len() as u16, 0]);
    name.extend_from_slice(&text);

    let mut builder = FontBuilder::new();
    let tables = [
        (b"head", head),
        (b"hhea", hhea),
        (b"hmtx", words(&[500, 0]).repeat(glyphs.len())),
        (b"maxp", maxp),
        (b"glyf", glyf),
        (b"loca", loca),
        (b"name", name),
        (b"prep", prep.to_vec()),
    ];
    for (tag, data) in tables {
        builder.add_raw(Tag::new(tag), data);
    }
    builder.build()
}

/// The `glyf` entry of a 100-unit square at the origin, without a program.
pub fn square() -> Vec<u8> {
    let mut glyph = words(&[1, 0, 0, 100, 100, 3, 0]);
    // Four points on the curve, each coordinate a two-byte step from the point before.
    glyph.extend_from_slice(&[1; 4]);
    glyph.extend(words(&[0, 100, 0, 100u16.wrapping_neg(), 0, 0, 100, 0]));
    glyph
}

/// The `glyf` entry of a composite glyph: `parts` at the origin, then its program.
pub fn composite(parts: &[u16], program: &[u8]) -> Vec<u8> {
    let mut glyph = words(&[1u16.wrapping_neg(), 0, 0, 100, 100]);
    for (at, part) in parts.iter().enumerate() {
        let more = if at + 1 < parts.len() { 0x20 } else { 0 };
        // Word offsets, an instruction count after the last part, and whether another part follows.
        glyph.extend(words(&[0x0103 | more, *part, 0, 0]));
    }
    glyph.extend(words(&[program.len() as u16]));
    glyph.extend_from_slice(program);
    glyph
}

/// A program that moves points 4 to 7, the second square of a composite glyph, right by [`MOVED_BY`] pixels.
pub fn move_second_square() -> Vec<u8> {
    let [high, low] = (MOVED_BY * 64).to_be_bytes();
    // SVTCA[x], PUSHB[0] 4, SLOOP, PUSHB[3] 4 5 6 7, PUSHW[0] distance in 1/64 pixel, SHPIX.
    vec![0x01, 0xB0, 4, 0x17, 0xB3, 4, 5, 6, 7, 0xB8, high, low, 0x38]
}

/// A program that never ends by itself: it jumps back to its first instruction.
pub fn endless() -> Vec<u8> {
    let [high, low] = (-3i16).to_be_bytes();
    // PUSHW[0] -3, JMPR.
    vec![0xB8, high, low, 0x1C]
}

fn words(values: &[u16]) -> Vec<u8> {
    values.iter().flat_map(|value| value.to_be_bytes()).collect()
}
