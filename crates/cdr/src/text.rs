//! Artistic and paragraph text of versions 7 to 15: the `txsm` chunk a text object's list holds
//! (R81), its paragraphs and character styles (R82), the characters (R83) and the `font` records
//! that name the fonts (R85). Fonts, sizes and alignments that a paragraph's style gives come from
//! the style table (`styles.rs`, R84). The text of versions 16 and later is in `text16.rs`.

use crate::bytes::Rd;

/// Object types (R6).
pub(crate) const ARTISTIC: u32 = 4;
pub(crate) const PARAGRAPH: u32 = 6;
/// The first version whose text is read (R81): 7. From version 16 (R108) it is read by `text16.rs`.
pub(crate) const FIRST: u16 = 700;
/// The first version whose text styles are JSON (R108).
pub(crate) const AFTER: u16 = crate::text16::FIRST;

/// What one character style sets (R82); the rest comes from the paragraph's style.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct CharStyle {
    /// The `font` record id and character set.
    pub(crate) font: Option<(u16, u16)>,
    /// The style flags.
    pub(crate) style: Option<u32>,
    /// The size in points.
    pub(crate) size: Option<f64>,
    /// The `fild` record id.
    pub(crate) fill: Option<u32>,
    /// The `outl` record id.
    pub(crate) outline: Option<u32>,
    /// It turns the character or shifts it across or up, which is not read.
    pub(crate) moved: bool,
}

/// One character as stored (R83): a byte in its style's character set, or a UTF-16 unit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Unit {
    Byte(u8),
    Wide(u16),
}

/// A paragraph: the style table id of its style, its character styles, and each character with
/// the number of the character style it takes.
#[derive(Debug, PartialEq)]
pub(crate) struct Para {
    pub(crate) style: u32,
    pub(crate) styles: Vec<CharStyle>,
    pub(crate) chars: Vec<(usize, Unit)>,
}

/// Where text lies along its path (R114).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Along {
    /// How far along the path the text is placed, in points.
    pub(crate) offset: f64,
    /// How far the baseline lies from the path, in points, to the left of its direction when
    /// above 0.
    pub(crate) distance: f64,
    /// Whether the fields whose meaning is not known hold what they hold in the sample files.
    pub(crate) plain: bool,
}

/// Points in one unit of a coordinate from version 6 (R5): 1/254000 inch.
const POINTS_PER_UNIT: f64 = 72.0 / 254_000.0;

/// The record that follows a set on-path flag in the header or a frame (R114), of a drawing of
/// `version` (7 and later).
pub(crate) fn along(r: &mut Rd, version: u16) -> Option<Along> {
    let words = match version {
        1500.. => 12,
        1300.. => 10,
        _ => 8,
    };
    let mut plain = true;
    let (mut offset, mut distance) = (0.0, 0.0);
    for n in 0..words {
        let word = r.i32()?;
        match n {
            // It differs in every sample, and nothing in their pictures follows it.
            3 => {}
            4 => offset = f64::from(word) * POINTS_PER_UNIT,
            6 => distance = f64::from(word) * POINTS_PER_UNIT,
            1 | 5 => plain &= matches!(word, 0 | 4),
            7 => plain &= word == 1,
            _ => plain &= word == 0,
        }
    }
    Some(Along { offset, distance, plain })
}

/// A `txsm` chunk: its paragraphs, whether the text is set along a path, how many paragraphs,
/// characters and character styles it holds, and how many frames it passes over before them.
#[derive(Debug, PartialEq)]
pub(crate) struct Txsm {
    pub(crate) paras: Vec<Para>,
    /// The paragraphs of version 16 and later text, which `paras` does not hold (R108).
    pub(crate) styled: Vec<crate::text16::Para>,
    /// The frame sets what is not read: several columns in version 7 to 15 text (R81), columns or a
    /// vertical alignment in later text (R118).
    pub(crate) frame_unread: bool,
    pub(crate) on_path: bool,
    /// Where it lies along the path; `None` for text whose header and frame name no path.
    pub(crate) along: Option<Along>,
    pub(crate) taken: usize,
    pub(crate) frames: usize,
}

/// Why a `txsm` chunk is not read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Refused {
    /// No layout of R81 reads it to its end.
    Damaged,
    /// It holds more paragraphs, characters and character styles than the read may still take.
    Limit,
    /// It holds something whose layout is not known: version 16 or later text in other than one
    /// frame, or with a value other than 0 after its paragraphs.
    Unsupported,
}

/// What a parse found so far, and what it may still take.
struct Walk {
    on_path: bool,
    along: Option<Along>,
    /// The frames passed over.
    frames: usize,
    /// A frame counts more columns than one.
    several: bool,
    /// Paragraphs, characters and character styles the read may still take.
    left: usize,
    /// A count went past `left`.
    over: bool,
}

impl Walk {
    /// Takes `n` paragraphs, characters or character styles, or marks the walk over the limit.
    fn take(&mut self, n: usize) -> Option<()> {
        match self.left.checked_sub(n) {
            Some(left) => {
                self.left = left;
                Some(())
            }
            None => {
                self.over = true;
                None
            }
        }
    }
}

/// The layouts R81 leaves open, tried in turn until one reads the chunk to its end.
#[derive(Clone, Copy)]
struct Variant {
    /// A version 8 paragraph frame holds 34 bytes after its fields, not 32.
    frame_34: bool,
    /// From version 13, in artistic text, the second byte after a paragraph's style id (the one
    /// after the byte every paragraph has there), when it is 1, has 64 bytes after it.
    extra_64: bool,
    /// A paragraph frame is as long as one of one column, whatever it counts. Tried last, so that
    /// a chunk with another value in the place of the count reads.
    one_size: bool,
}

const VARIANTS: [Variant; 3] = [
    Variant { frame_34: false, extra_64: false, one_size: false },
    Variant { frame_34: true, extra_64: false, one_size: false },
    Variant { frame_34: false, extra_64: true, one_size: false },
];

/// The `txsm` chunk `b` of a drawing of `version` (7 and later), as [`txsm`] or, from version 16,
/// `text16.rs` reads it, and what a refused chunk takes of `left`: from version 16 what was read of
/// it before the refusal, so that many such chunks cannot each read as much as one may.
pub(crate) fn read(b: &[u8], version: u16, left: usize) -> (Result<Txsm, Refused>, usize) {
    if version < AFTER {
        return (txsm(b, version, left), 0);
    }
    let (read, taken) = crate::text16::txsm(b, left);
    match read {
        // A chunk with any other count of frames is refused.
        Ok(t) => {
            let (on_path, along, frame_unread) = (t.on_path, t.along, t.frame_unread);
            (Ok(Txsm { paras: Vec::new(), styled: t.paras, frame_unread, on_path, along, taken, frames: 1 }), 0)
        }
        Err(e) => (Err(e), taken),
    }
}

/// The `txsm` chunk `b` of a drawing of `version` (7 to 15). Its paragraphs, characters and
/// character styles are counted before they are read, against the `left` the read may still take; a layout whose
/// counts go past it is refused at the limit when no other layout reads the chunk.
pub(crate) fn txsm(b: &[u8], version: u16, left: usize) -> Result<Txsm, Refused> {
    let mut refused = Refused::Damaged;
    for one_size in [false, true] {
        let mut several = false;
        for var in VARIANTS {
            let mut walk = Walk { on_path: false, along: None, frames: 0, several: false, left, over: false };
            let read = parse(b, version, Variant { one_size, ..var }, &mut walk);
            several |= walk.several;
            if walk.over {
                refused = Refused::Limit;
                continue;
            }
            if let Some((paras, end)) = read
                && end == b.len()
            {
                let (on_path, along, frames, frame_unread) = (walk.on_path, walk.along, walk.frames, walk.several);
                return Ok(Txsm { paras, styled: Vec::new(), frame_unread, on_path, along, taken: left - walk.left, frames });
            }
        }
        // Without several columns both sizes of a frame are the same.
        if !several {
            break;
        }
    }
    Err(refused)
}

fn parse(b: &[u8], version: u16, var: Variant, walk: &mut Walk) -> Option<(Vec<Para>, usize)> {
    let mut r = Rd::new(b);
    // A frame flag that is set marks artistic text.
    let frame_flag = r.u32()? != 0;
    let (along, count) = frames(&mut r, version, var, frame_flag, walk)?;
    walk.on_path = along.is_some();
    walk.along = along;
    walk.frames = count;
    // Each paragraph takes at least 14 bytes.
    let count = r.u32()? as usize;
    if count > r.left() / 14 {
        return None;
    }
    walk.take(count)?;
    let mut paras = Vec::with_capacity(count);
    for _ in 0..count {
        paras.push(paragraph(&mut r, version, var, frame_flag, walk)?);
    }
    Some((paras, r.pos()))
}

/// The header and frames before the paragraphs (R81), passed over: where the first of them that
/// puts the text on a path places it there (R114), and how many frames there are. The frame of
/// paragraph text counts its columns and holds 8 more bytes for each after the first; `walk` keeps
/// whether one has several.
fn frames(r: &mut Rd, version: u16, var: Variant, frame_flag: bool, walk: &mut Walk) -> Option<(Option<Along>, usize)> {
    r.skip(32)?;
    if version >= 1500 {
        r.skip(1)?;
    }
    let mut first = None;
    if version < 800 && r.u32()? != 0 {
        first = Some(along(r, version)?);
    }
    // Each frame takes at least 52 bytes.
    let frames = r.u32()? as usize;
    if frames > r.left() / 52 {
        return None;
    }
    for _ in 0..frames {
        r.skip(4 + 48)?;
        if version >= 800 {
            if r.u32()? != 0 {
                let placed = along(r, version)?;
                first = first.or(Some(placed));
            } else if version >= 1500 {
                r.skip(8)?;
            }
        }
        if !frame_flag {
            let block = r.bytes(match version {
                1500.. => 40,
                1400.. => 36,
                801.. => 34,
                800 if var.frame_34 => 34,
                800 => 32,
                _ => 36,
            })?;
            let columns = Rd::new(block.get(if version >= 1500 { 8 } else { 4 }..)?).u32()?;
            if columns > 1 {
                walk.several = true;
                if !var.one_size {
                    let further = columns as usize - 1;
                    if further > r.left() / 8 {
                        return None;
                    }
                    r.skip(further * 8)?;
                }
            }
        } else if version >= 1500 {
            r.skip(4)?;
        }
    }
    Some((first, frames))
}

/// One paragraph (R81): its style id, a byte (and from version 13 in artistic text one more), its
/// character styles, its character descriptions (4 bytes each, 8 from version 12: flags u16, then
/// the character style's number in the top 7 bits of a byte), from version 12 the count of bytes
/// of text, the text, and a byte that, when set, puts the text on a path, with 24 bytes a
/// character after it.
fn paragraph(r: &mut Rd, version: u16, var: Variant, frame_flag: bool, walk: &mut Walk) -> Option<Para> {
    let style = r.u32()?;
    r.skip(1)?;
    if version >= 1300 && frame_flag && r.u8()? == 1 && var.extra_64 {
        r.skip(64)?;
    }
    // Each character style takes at least 3 bytes (4 from version 8).
    let n = r.u32()? as usize;
    if n > r.left() / 3 {
        return None;
    }
    walk.take(n)?;
    let mut styles = Vec::with_capacity(n);
    for _ in 0..n {
        styles.push(char_style(r, version)?);
    }
    let n = r.u32()? as usize;
    let size = if version >= 1200 { 8 } else { 4 };
    if n > r.left() / size {
        return None;
    }
    walk.take(n)?;
    let mut descs = Vec::with_capacity(n);
    for _ in 0..n {
        let d = r.bytes(size)?;
        let flags = u16::from_le_bytes([*d.first()?, *d.get(1)?]);
        descs.push((flags, usize::from(*d.get(2)? >> 1)));
    }
    let bytes = if version >= 1200 { r.u32()? as usize } else { n };
    let text = r.bytes(bytes)?;
    if r.u8()? != 0 {
        walk.on_path = true;
        r.skip(n.checked_mul(24)?)?;
    }
    Some(Para { style, styles, chars: units(&descs, text, version)? })
}

/// A character style (R82): the count of characters, the flags of the fields it sets, from
/// version 8 a second flags byte, then the fields.
fn char_style(r: &mut Rd, version: u16) -> Option<CharStyle> {
    r.skip(2)?;
    let flags = r.u8()?;
    let more = if version >= 800 { r.u8()? } else { 0 };
    let mut s = CharStyle::default();
    if flags & 0x01 != 0 {
        s.font = Some((r.u16()?, r.u16()?));
    }
    if flags & 0x02 != 0 {
        s.style = Some(r.u32()?);
    }
    if flags & 0x04 != 0 {
        // Coordinates from version 6 are i32 in 1/254000 inch (R5).
        s.size = Some(f64::from(r.i32()?) * 72.0 / 254_000.0);
    }
    // The character's angle and its shifts across and up, which are not read.
    for bit in [0x08, 0x10, 0x20] {
        if flags & bit != 0 {
            s.moved |= r.i32()? != 0;
        }
    }
    if flags & 0x40 != 0 {
        s.fill = Some(r.u32()?);
        if version >= 1300 {
            r.skip(48)?;
        }
    }
    if flags & 0x80 != 0 {
        s.outline = Some(r.u32()?);
    }
    // A link: a length, then that many UTF-16 units.
    if more & 0x02 != 0 {
        let n = r.u32()? as usize;
        r.skip(n.checked_mul(2)?)?;
    }
    // A locale: 4 bytes, from version 13 a length and that many UTF-16 units.
    if more & 0x08 != 0 {
        if version >= 1300 {
            let n = r.u32()? as usize;
            r.skip(n.checked_mul(2)?)?;
        } else {
            r.skip(4)?;
        }
    }
    // A flag byte; when it is set, a block follows: from version 15 52 bytes after the byte,
    // before it 4 bytes starting at the byte. Before version 15 a flag of 0 is looked at and not
    // taken, so the next field starts at it (R82).
    if more & 0x20 != 0 {
        if version >= 1500 {
            if r.u8()? != 0 {
                r.skip(52)?;
            }
        } else if Rd::clone(r).u8()? != 0 {
            r.skip(4)?;
        }
    }
    Some(s)
}

/// The characters of a paragraph (R83), each with its character style's number. Before version 12
/// each is one byte. From 12 a character whose flags have bit 0 set is a UTF-16 unit of two bytes,
/// and any other one byte; text whose bytes don't add up so, but are twice the characters, is
/// UTF-16 throughout (R83, unconfirmed by any sample).
fn units(descs: &[(u16, usize)], text: &[u8], version: u16) -> Option<Vec<(usize, Unit)>> {
    if version < 1200 {
        return (text.len() == descs.len()).then(|| descs.iter().zip(text).map(|(d, b)| (d.1, Unit::Byte(*b))).collect());
    }
    let flagged = descs.iter().try_fold(0usize, |n, d| n.checked_add(if d.0 & 1 != 0 { 2 } else { 1 }))?;
    let all_wide = flagged != text.len();
    if all_wide && Some(text.len()) != descs.len().checked_mul(2) {
        return None;
    }
    let mut r = Rd::new(text);
    descs
        .iter()
        .map(|&(flags, style)| {
            let unit = if all_wide || flags & 1 != 0 { Unit::Wide(r.u16()?) } else { Unit::Byte(r.u8()?) };
            Some((style, unit))
        })
        .collect()
}

/// The family name in a `font` record (R85), with its id and character set: the id (u16), the
/// character set (u16), the style flags (u32), 10 bytes, then the name up to a NUL, in UTF-16LE from
/// version 12 and in the record's character set before. A name keeps its first `max` bytes or
/// UTF-16 units, without half of a surrogate pair.
pub(crate) fn font_name(b: &[u8], version: u16, max: usize) -> Option<(u16, u16, String)> {
    let mut r = Rd::new(b);
    let (id, charset) = (r.u16()?, r.u16()?);
    r.skip(14)?;
    let name = r.bytes(r.left())?;
    let name = if version >= 1200 {
        let mut units: Vec<u16> =
            name.as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes(*c)).take_while(|u| *u != 0).take(max.saturating_add(1)).collect();
        if units.len() > max {
            units.truncate(max);
            if units.last().is_some_and(|u| (0xD800..0xDC00).contains(u)) {
                units.pop();
            }
        }
        String::from_utf16_lossy(&units)
    } else {
        name.iter().take_while(|c| **c != 0).take(max).map(|c| byte_char(charset, *c)).collect()
    };
    Some((id, charset, name))
}

/// A byte of text in character set `charset` (R85): the Windows character set numbers of fonts,
/// such as 0 Latin, 204 Cyrillic and 238 Central European. The symbol set (2) reads its bytes from
/// 0x80 as the private-use characters U+F080 to U+F0FF. A set of a multibyte code page (128
/// Japanese, 129 Korean, 134 and 136 Chinese, see [`multibyte`]) and a set with no code page read
/// as Windows-1252.
pub(crate) fn byte_char(charset: u16, b: u8) -> char {
    let page = craft_codepage::charset_code_page(i32::from(charset)).unwrap_or(1252);
    craft_codepage::code_page_byte(page, b)
}

/// Whether character set `charset` (R85) stores text in a multibyte code page, whose bytes from
/// 0x80 [`byte_char`] does not decode: those bytes read as Windows-1252, with the
/// unsupported-objects warning.
pub(crate) fn multibyte(charset: u16) -> bool {
    craft_codepage::charset_code_page(i32::from(charset)).is_some_and(craft_codepage::is_multibyte_code_page)
}

/// The weight (100 to 900) and italic of style flags (R85): the highest of the low 18 bits set
/// names thin, extra light, light, normal, medium, semibold, bold, extra bold or heavy, the even
/// bits upright and the odd bits italic. No bit set is normal.
pub(crate) fn weight(style: u32) -> (u16, bool) {
    let bits = style & 0x3_FFFF;
    if bits == 0 {
        return (400, false);
    }
    let top = 31 - bits.leading_zeros();
    (100 * (top as u16 / 2 + 1), top % 2 == 1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    proptest! {
        /// Any bytes, and any edit of a chunk that reads, end in a result or `None` without a panic.
        #[test]
        fn never_panics(bytes in proptest::collection::vec(any::<u8>(), 0..600), version in 700u16..1600, edits in proptest::collection::vec((any::<usize>(), any::<u8>()), 0..8)) {
            let _ = txsm(&bytes, version, usize::MAX);
            let t = crate::synth::TxText { frame: 1, artistic: version % 2 == 0, on_path: false, frame_34: false, paras: vec![crate::synth::TxPara::plain(1, "text")] };
            let mut b = crate::synth::txsm(crate::synth::V(version), &t);
            prop_assert!(txsm(&b, version, usize::MAX).is_ok());
            let n = b.len();
            for (at, v) in edits {
                b[at % n] = v;
            }
            let _ = txsm(&b, version, usize::MAX);
        }
    }

    /// Paragraphs, characters and character styles are counted against the read's limit before
    /// they are read; a turned or shifted character is marked.
    #[test]
    fn counts_past_the_limit_are_refused_before_reading() {
        let v = crate::synth::V(1100);
        let mut para = crate::synth::TxPara::plain(1, "abc");
        para.styles.push(crate::synth::CharStyle { shift: Some((0, 30)), ..Default::default() });
        let t = crate::synth::TxText { frame: 1, artistic: true, on_path: false, frame_34: false, paras: vec![para] };
        let b = crate::synth::txsm(v, &t);
        // One paragraph, two character styles and three characters.
        assert_eq!(txsm(&b, 1100, 5).err(), Some(Refused::Limit));
        let read = txsm(&b, 1100, 6).unwrap();
        assert_eq!(read.taken, 6);
        let mut cut = b.clone();
        cut.pop();
        assert_eq!(txsm(&cut, 1100, 6).err(), Some(Refused::Damaged));
    }

    /// A count of columns that the chunk is too short for, and a frame of several columns cut short,
    /// are damaged. A frame as long as one of one column reads whatever it counts, and tells it.
    #[test]
    fn a_frame_shorter_than_its_columns_is_damaged() {
        let t =
            crate::synth::TxText { frame: 1, artistic: false, on_path: false, frame_34: false, paras: vec![crate::synth::TxPara::plain(1, "abc")] };
        for (version, start) in [(700, 96), (801, 96), (1500, 105)] {
            let v = crate::synth::V(version);
            let count = start + if version >= 1500 { 8 } else { 4 };
            let two = crate::synth::txsm_columns(v, &t, &[(400, 100), (300, 0)]);
            assert_eq!(two[count..count + 4], [2, 0, 0, 0], "{version}");
            assert_eq!(txsm(&two, version, usize::MAX).map(|t| (t.paras.len(), t.frame_unread)), Ok((1, true)), "{version}");
            let mut cut = two.clone();
            cut.pop();
            assert_eq!(txsm(&cut, version, usize::MAX).err(), Some(Refused::Damaged), "{version}");
            let mut many = two;
            many[count..count + 4].copy_from_slice(&[0xff; 4]);
            assert_eq!(txsm(&many, version, usize::MAX).err(), Some(Refused::Damaged), "{version}");

            let mut one = crate::synth::txsm(v, &t);
            assert_eq!(txsm(&one, version, usize::MAX).map(|t| t.frame_unread), Ok(false), "{version}");
            one[count..count + 4].copy_from_slice(&[0xff; 4]);
            assert_eq!(txsm(&one, version, usize::MAX).map(|t| (t.paras.len(), t.frame_unread)), Ok((1, true)), "{version}");
        }
    }

    /// Paragraphs without character styles or characters count toward the limit too.
    #[test]
    fn empty_paragraphs_count_toward_the_limit() {
        let empty = crate::synth::TxPara { style: 1, styles: Vec::new(), chars: Vec::new() };
        let t = crate::synth::TxText { frame: 1, artistic: true, on_path: false, frame_34: false, paras: vec![empty; 10] };
        let b = crate::synth::txsm(crate::synth::V(1100), &t);
        assert_eq!(txsm(&b, 1100, 9).err(), Some(Refused::Limit));
        let read = txsm(&b, 1100, 10).unwrap();
        assert_eq!((read.paras.len(), read.taken), (10, 10));
    }

    /// A layout tried first that reads a count past the limit does not stop the layout that reads
    /// the chunk: here the 64 bytes after a version 13 paragraph's extra byte start with a 3, which
    /// the first layout reads as the count of character styles.
    #[test]
    fn a_count_past_the_limit_in_a_wrong_layout_does_not_refuse_the_chunk() {
        let t = crate::synth::TxText { frame: 1, artistic: true, on_path: false, frame_34: false, paras: vec![crate::synth::TxPara::plain(1, "a")] };
        let mut b = crate::synth::txsm(crate::synth::V(1300), &t);
        // The flag, 32 bytes, the frame count, one frame of 56 bytes, the paragraph count, the
        // style id and a byte: the extra byte is at 105.
        assert_eq!(b[105], 0);
        b[105] = 1;
        let mut extension = vec![0; 64];
        extension[0] = 3;
        b.splice(106..106, extension);
        assert_eq!(txsm(&b, 1300, 3).map(|t| t.taken), Ok(3));
        assert_eq!(txsm(&b, 1300, 2).err(), Some(Refused::Limit));
    }

    #[test]
    fn style_flags_name_weights() {
        assert_eq!(weight(0x40), (400, false));
        assert_eq!(weight(0x1000), (700, false));
        assert_eq!(weight(0x2000), (700, true));
        assert_eq!(weight(0x80), (400, true));
        assert_eq!(weight(0x1), (100, false));
        assert_eq!(weight(0x2_0000), (900, true));
        // Underline and other bits above the style are not a weight.
        assert_eq!(weight(0x4_0040), (400, false));
        assert_eq!(weight(0), (400, false));
    }

    #[test]
    fn wide_characters_take_two_bytes_from_version_12() {
        let descs = [(0, 0), (1, 1), (0, 0)];
        assert_eq!(units(&descs, b"a\x16\x04b", 1200), Some(vec![(0, Unit::Byte(b'a')), (1, Unit::Wide(0x416)), (0, Unit::Byte(b'b'))]));
        // Twice the characters and no flag: UTF-16 throughout.
        assert_eq!(units(&[(0, 0), (0, 0)], b"a\0b\0", 1300), Some(vec![(0, Unit::Wide(0x61)), (0, Unit::Wide(0x62))]));
        // Neither: damaged.
        assert_eq!(units(&[(0, 0), (0, 0)], b"abc", 1300), None);
        // Before 12 every character is a byte, whatever its flags.
        assert_eq!(units(&[(1, 0)], b"z", 1100), Some(vec![(0, Unit::Byte(b'z'))]));
        assert_eq!(units(&[(1, 0)], b"zz", 1100), None);
    }

    /// A `font` record before version 12 holds its name in its character set's code page.
    #[test]
    fn legacy_font_names_read_in_their_character_set() {
        for (charset, name) in [(0, "Café"), (204, "Тест"), (238, "Łódź")] {
            let crate::synth::Node::Chunk(_, b) = crate::synth::font_record(crate::synth::V(1100), 2, charset, name) else {
                panic!("not a chunk");
            };
            assert_eq!(font_name(&b, 1100, 64), Some((2, charset, name.to_string())));
        }
    }

    /// A name of version 12 or later keeps its first `max` UTF-16 units, without half a surrogate
    /// pair when the cut falls inside one.
    #[test]
    fn a_font_name_is_cut_without_half_a_surrogate_pair() {
        let record = |name: &str| {
            let crate::synth::Node::Chunk(_, b) = crate::synth::font_record(crate::synth::V(1200), 2, 0, name) else {
                panic!("not a chunk");
            };
            b
        };
        let name = |b: &[u8], max| font_name(b, 1200, max).map(|(_, _, n)| n);
        let b = record("ab😀c");
        assert_eq!(name(&b, 3).as_deref(), Some("ab"));
        assert_eq!(name(&b, 4).as_deref(), Some("ab😀"));
        assert_eq!(name(&b, 64).as_deref(), Some("ab😀c"));
        // A pair that ends the name is whole.
        assert_eq!(name(&record("ab😀"), 4).as_deref(), Some("ab😀"));
    }

    #[test]
    fn bytes_read_in_their_character_set() {
        assert_eq!(byte_char(204, 0xD2), 'Т');
        assert_eq!(byte_char(0, 0xE9), 'é');
        assert_eq!(byte_char(238, 0xA3), 'Ł');
        // A set with no single-byte page reads as Windows-1252.
        assert_eq!(byte_char(1, 0x80), '€');
    }
}
