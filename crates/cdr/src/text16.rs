//! Artistic and paragraph text of versions 16 and later: a `txsm` chunk whose paragraph and
//! character styles are JSON texts (R108 to R112). The chunk's header, paragraphs, style entries and
//! characters are read as R108 and R109 say, the styles' members as R110 to R112 say.
//!
//! Each paragraph holds its own style (`character` and `paragraph` members), a list of character
//! style entries whose `character` members replace the paragraph's, and its characters, each with
//! the number of the entry it takes. An entry's value for a member is looked up first in the entry,
//! then in the paragraph's style.

use crate::bytes::Rd;
use crate::json::{self, Value};
use crate::model::{Cap, Color, Join, Outline};
use crate::records::MAX_NAME;
use crate::script::Script;
use crate::text::{self, Along, Refused, Unit};

/// The first version whose text is read here (R108).
pub(crate) const FIRST: u16 = 1600;
/// The byte of the chunk where the frame's matrix ends (R108).
const AFTER_MATRIX: usize = 0x61;
/// The format word's offset (R108), and the first format that ends its chunk with a u32.
const FORMAT_AT: usize = 0x14;
const FORMAT_WITH_TAIL: u32 = 14;
/// Where the count of the text's frames lies (R108).
const FRAMES_AT: usize = 0x29;
/// Most bytes (or UTF-16 units, in version 16) of one JSON text, and most values it may hold.
const MAX_JSON: usize = 1 << 20;
const MAX_NODES: usize = 1 << 16;
/// Most bytes read from a style's number or color text.
const MAX_STYLE_TEXT: usize = 256;
/// The smallest paragraph (R108): a style of `{}`, three counts, the path byte.
const MIN_PARAGRAPH: usize = 4 + 2 + 4 + 4 + 4 + 1;
/// The smallest style entry (R109): the u16 count, two u16 flags, a JSON length and `{}`.
const MIN_ENTRY: usize = 6 + 4 + 2;
/// The units of the file's lengths in an inch (R5).
const UNITS_PER_INCH: f64 = 254_000.0;

/// What a style says about the fill or outline.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Paint<T> {
    /// It says nothing: the object's own paint applies.
    Inherit,
    /// None.
    Clear,
    Set(T),
    /// A kind of paint that is not read.
    Unread,
}

/// The font a character style sets the letters of one script in (R110).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Face {
    pub(crate) font: Option<String>,
    /// In points.
    pub(crate) size: Option<f64>,
    pub(crate) weight: u16,
    pub(crate) italic: bool,
    /// An underline, overline, strikethrough or script position, which are not read.
    pub(crate) decorated: bool,
    /// The style gives another size too, and it is not certain which one the letters take.
    pub(crate) unsure: bool,
}

/// What one character style entry gives its characters, over its paragraph's style (R110).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Look {
    /// The font of each script, in the order of [`Script::ALL`].
    pub(crate) faces: [Face; 3],
    /// The Windows character set of the Latin script (R110), which reads the characters stored as
    /// bytes.
    pub(crate) charset: u16,
    pub(crate) fill: Paint<Color>,
    pub(crate) outline: Paint<Outline>,
    /// Turned or shifted characters, which are not read.
    pub(crate) moved: bool,
    /// A dashed outline, whose dashes are not read.
    pub(crate) dashed: bool,
    /// A color in a model that is not read (shown black), and one whose palette or tint is not
    /// read (shown at full strength).
    pub(crate) unknown_color: bool,
    pub(crate) inexact_color: bool,
}

/// A paragraph of version 16 or later text.
#[derive(Debug, PartialEq)]
pub(crate) struct Para {
    /// The paragraph style's `justify` (R112).
    pub(crate) align: Option<u32>,
    /// The paragraph style's line spacing as a fraction of the font's line height (R112).
    pub(crate) line_spacing: Option<f64>,
    /// Spacing, indents, bullets, drop caps or hyphenation that are not read.
    pub(crate) unread: bool,
    /// One for each style entry; a paragraph without entries has its style's own.
    pub(crate) looks: Vec<Look>,
    pub(crate) chars: Vec<(usize, Unit)>,
}

/// What a chunk holds: its paragraphs, whether the text is set along a path, and where it lies
/// there when its frame says so.
#[derive(Debug, PartialEq)]
pub(crate) struct Chunk16 {
    pub(crate) paras: Vec<Para>,
    /// The frame sets several columns or a vertical alignment, which are not read (R118).
    pub(crate) frame_unread: bool,
    pub(crate) on_path: bool,
    pub(crate) along: Option<Along>,
}

/// What a parse may still take of the text limit, counted before the data is read.
struct Count {
    left: usize,
    over: bool,
}

impl Count {
    fn take(&mut self, n: usize) -> Result<(), Refused> {
        match self.left.checked_sub(n) {
            Some(left) => {
                self.left = left;
                Ok(())
            }
            None => {
                self.over = true;
                Err(Refused::Limit)
            }
        }
    }
}

fn num(v: Option<&Value>) -> Option<f64> {
    let text = v?.as_str()?;
    if text.len() > MAX_STYLE_TEXT {
        return None;
    }
    text.trim().parse::<f64>().ok().filter(|n| n.is_finite())
}

fn nonzero(v: Option<&Value>) -> bool {
    num(v).is_some_and(|n| n != 0.0)
}

/// A length of the file in points. The factor is below 1, so a finite length stays finite.
fn points(units: f64) -> f64 {
    units * (72.0 / UNITS_PER_INCH)
}

/// A JSON object: a u32 length, in bytes or in UTF-16 units (version 16), then the text up to a
/// NUL (R110).
fn document(r: &mut Rd, count: &mut Count) -> Result<Value, Refused> {
    let n = r.u32().ok_or(Refused::Damaged)? as usize;
    if !(2..=MAX_JSON).contains(&n) {
        return Err(Refused::Damaged);
    }
    // Each text takes one unit of the limit, and one more for every KiB.
    count.take(1 + n / 1024)?;
    let mut ahead = *r;
    let wide = ahead.bytes(2).is_some_and(|b| b[1] == 0);
    let raw = r.bytes(if wide { n * 2 } else { n }).ok_or(Refused::Damaged)?;
    let text = if wide {
        let units: Vec<u16> = raw.as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes(*c)).take_while(|u| *u != 0).collect();
        String::from_utf16(&units).map_err(|_| Refused::Damaged)?
    } else {
        let end = raw.iter().position(|b| *b == 0).unwrap_or(raw.len());
        std::str::from_utf8(raw.get(..end).ok_or(Refused::Damaged)?).map_err(|_| Refused::Damaged)?.to_string()
    };
    json::parse(&text, MAX_NODES).filter(|value| matches!(value, Value::Obj(_))).ok_or(Refused::Damaged)
}

/// The `chars` bytes of a paragraph (R109): a byte for each character, two for one whose flags have
/// bit 0 set, which is a UTF-16LE unit. The sum must be the text's length.
fn units(descs: &[u8], text: &[u8]) -> Option<Vec<(usize, Unit)>> {
    let descs = descs.as_chunks::<8>().0;
    let size = descs.iter().try_fold(0usize, |n, d| n.checked_add(if d[0] & 1 != 0 { 2 } else { 1 }))?;
    if size != text.len() {
        return None;
    }
    let mut r = Rd::new(text);
    descs
        .iter()
        .map(|d| {
            let unit = if d[0] & 1 != 0 { Unit::Wide(r.u16()?) } else { Unit::Byte(r.u8()?) };
            Some((usize::from(d[2] >> 1), unit))
        })
        .collect()
}

/// The chunk `b` (R108), against the `left` paragraphs, style entries, JSON texts and characters
/// the read may still take: what it holds or why it is refused, and what the reading took, which a
/// refused chunk takes too, since its styles were read.
pub(crate) fn txsm(b: &[u8], left: usize) -> (Result<Chunk16, Refused>, usize) {
    let mut count = Count { left, over: false };
    let read = parse(b, &mut count).map_err(|e| if count.over { Refused::Limit } else { e });
    (read, left - count.left)
}

fn parse(b: &[u8], count: &mut Count) -> Result<Chunk16, Refused> {
    let damaged = Refused::Damaged;
    let mut r = Rd::new(b);
    let artistic = r.u32().ok_or(damaged)? != 0;
    let format = Rd::at(b, FORMAT_AT).u32().ok_or(damaged)?;
    if Rd::at(b, FRAMES_AT).u32().ok_or(damaged)? != 1 {
        return Err(Refused::Unsupported);
    }
    r.skip(AFTER_MATRIX - 4).ok_or(damaged)?;
    // The frame's on-path flag, then where the text lies on the path (R114) or 8 bytes.
    let along = if r.u32().ok_or(damaged)? != 0 {
        Some(text::along(&mut r, FIRST).ok_or(damaged)?)
    } else {
        r.skip(8).ok_or(damaged)?;
        None
    };
    let mut on_path = along.is_some();
    let mut frame_unread = false;
    if !artistic {
        r.skip(16).ok_or(damaged)?;
        // The frame's own JSON (R108).
        frame_unread = is_frame_unread(&document(&mut r, count)?);
    }
    let paragraphs = r.u32().ok_or(damaged)? as usize;
    // A paragraph number, then a byte, or in artistic text two.
    r.skip(if artistic { 6 } else { 5 }).ok_or(damaged)?;
    if paragraphs > r.left() / MIN_PARAGRAPH {
        return Err(damaged);
    }
    count.take(paragraphs)?;
    let mut paras = Vec::with_capacity(paragraphs);
    for n in 0..paragraphs {
        let style = document(&mut r, count)?;
        let entries = r.u32().ok_or(damaged)? as usize;
        if entries > r.left() / MIN_ENTRY {
            return Err(damaged);
        }
        count.take(entries)?;
        let mut looks = Vec::with_capacity(entries.max(1));
        // Whether the first entry, the paragraph's own, is in an East Asian language: an entry
        // without a locale is taken to share its.
        let mut own = None;
        for _ in 0..entries {
            // The count of characters, the flags of the members the entry sets, and flags of which
            // bit 2 says a locale follows: a u32 length and that many UTF-16 units.
            let flags = r.skip(4).and_then(|()| r.u16()).ok_or(damaged)?;
            let mut east_asian = None;
            if flags & 4 != 0 {
                let units = r.u32().ok_or(damaged)? as usize;
                let locale = r.bytes(units.checked_mul(2).ok_or(damaged)?).ok_or(damaged)?;
                east_asian = Some(is_east_asian(locale));
            }
            let first = *own.get_or_insert(east_asian.unwrap_or(false));
            let entry = document(&mut r, count)?;
            looks.push(look(&style, &entry, east_asian.unwrap_or(first)));
        }
        if looks.is_empty() {
            looks.push(look(&style, &style, false));
        }
        let chars = r.u32().ok_or(damaged)? as usize;
        if chars > r.left() / 8 {
            return Err(damaged);
        }
        count.take(chars)?;
        let descs = r.bytes(chars * 8).ok_or(damaged)?;
        let size = r.u32().ok_or(damaged)? as usize;
        let text = r.bytes(size).ok_or(damaged)?;
        let chars = units(descs, text).ok_or(damaged)?;
        // The byte that puts text on a path has 24 bytes for each character after it (R114).
        if r.u8().ok_or(damaged)? != 0 {
            on_path = true;
            r.skip(chars.len().checked_mul(24).ok_or(damaged)?).ok_or(damaged)?;
        }
        if n + 1 < paragraphs {
            r.skip(5).ok_or(damaged)?;
        }
        let paragraph = style.get("paragraph");
        let align = num(paragraph.and_then(|p| p.get("justify"))).filter(|a| (0.0..64.0).contains(a)).map(|a| a as u32);
        let by_percent = !nonzero(paragraph.and_then(|p| p.get("spacingMethod")));
        let line_spacing = num(paragraph.and_then(|p| p.get("interLineSpacing"))).map(|s| s / 1e6).filter(|s| *s > 0.0 && by_percent);
        paras.push(Para { align, line_spacing, unread: unread(paragraph, by_percent), looks, chars });
    }
    if format >= FORMAT_WITH_TAIL && r.u32().ok_or(damaged)? != 0 {
        return Err(Refused::Unsupported);
    }
    if r.left() != 0 {
        return Err(damaged);
    }
    Ok(Chunk16 { paras, frame_unread, on_path, along })
}

/// Whether the frame's own style text asks for what the reader does not read (R118): more columns
/// than one, each a width and the gap after it, or a vertical alignment other than 0. A member that
/// is not there asks for nothing, and one that is not of its kind is told.
fn is_frame_unread(style: &Value) -> bool {
    let at = |key: &str| style.get("frame").and_then(|frame| frame.get(key));
    let columns = at("columns").is_some_and(|c| c.as_str().is_none_or(|c| c.split(',').count() > 2));
    columns || at("v_justify").is_some_and(|v| num(Some(v)) != Some(0.0))
}

/// Whether a paragraph's style asks for what the reader does not read (R112): a spacing in other
/// than percent, spacing between characters or words, indents, a bullet, a drop cap or hyphenation.
fn unread(p: Option<&Value>, by_percent: bool) -> bool {
    let Some(p) = p else { return false };
    let word = num(p.get("interWordSpacing")).is_some_and(|w| w != 1e6);
    !by_percent
        || word
        || [
            "interCharSpacing",
            "bulletOn",
            "dropCapOn",
            "autoHyphenate",
            "leftMargin",
            "rightMargin",
            "firstLineIndent",
            "hangingIndent",
            "restOfLinesIndent",
        ]
        .iter()
        .any(|k| nonzero(p.get(k)))
}

/// A member of a style's `character`: the entry's, else the paragraph style's.
fn pick<'a>(entry: &'a Value, base: &'a Value, path: &[&str]) -> Option<&'a Value> {
    let find = |root: &'a Value| path.iter().try_fold(root.get("character")?, |v, k| v.get(k));
    find(entry).or_else(|| find(base))
}

/// Whether `locale`, a language's three-letter name in UTF-16LE that a NUL may end, is Chinese,
/// Japanese or Korean (R110).
fn is_east_asian(locale: &[u8]) -> bool {
    let units = locale.as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes(*c)).take_while(|u| *u != 0);
    ["CHC", "CHS", "CHT", "JPN", "KOR"].iter().any(|name| units.clone().eq(name.encode_utf16()))
}

/// The fonts of an entry for the three scripts. What a script's own member does not give comes from
/// the Latin one. In an East Asian language Latin letters take the East Asian size, and in any other
/// one East Asian letters take the Latin size, which is not certain when the two differ (R110).
fn faces(base: &Value, entry: &Value, east_asian: bool) -> [Face; 3] {
    let [mut latin, mut asian, right] = Script::ALL.map(|script| {
        let at = |key: &str| pick(entry, base, &[script.member(), key]).or_else(|| pick(entry, base, &[Script::Latin.member(), key]));
        Face {
            font: at("font").and_then(Value::as_str).map(|f| f.chars().take(MAX_NAME).collect()),
            size: num(at("size")).map(points).filter(|s| *s > 0.0),
            weight: css_weight(num(at("weight")).unwrap_or(64.0)),
            italic: nonzero(at("italic")),
            decorated: ["underline", "overline", "strikeout", "script"].iter().any(|k| nonzero(at(k))),
            unsure: false,
        }
    });
    if east_asian {
        latin.size = asian.size.or(latin.size);
    } else {
        asian.unsure = asian.size != latin.size;
        asian.size = latin.size;
    }
    [latin, asian, right]
}

/// The file's weight (powers of four, 64 regular) as 100 to 900.
fn css_weight(w: f64) -> u16 {
    if !(w.is_finite() && w >= 1.0) {
        return 400;
    }
    100 + 100 * (w.log2() / 2.0).round().clamp(0.0, 8.0) as u16
}

/// A color written `MODEL,PALETTE,values...,tint,id` (R111), with whether its palette is the user's
/// and its tint 100.
fn color(text: &str) -> Option<(Color, bool)> {
    if text.len() > MAX_STYLE_TEXT {
        return None;
    }
    let mut parts = text.split(',');
    let model = parts.next()?;
    let palette = parts.next()?;
    let (count, max) = match model {
        "RGB255" => (3, 255.0),
        "CMYK" => (4, 100.0),
        "CMYK255" => (4, 255.0),
        _ => return None,
    };
    let mut values = [0f32; 4];
    for v in values.iter_mut().take(count) {
        *v = (parts.next()?.trim().parse::<f32>().ok().filter(|v| v.is_finite())? / max).clamp(0.0, 1.0);
    }
    let tint = parts.next().and_then(|t| t.trim().parse::<f64>().ok());
    let color = match model {
        "RGB255" => Color::Rgb([values[0], values[1], values[2]]),
        _ => Color::Cmyk(values),
    };
    Some((color, palette == "USER" && tint == Some(100.0)))
}

fn look(base: &Value, entry: &Value, east_asian: bool) -> Look {
    let at = |path: &[&str]| pick(entry, base, path);
    let text = |path: &[&str]| at(path).and_then(Value::as_str);
    let mut out = Look {
        faces: faces(base, entry, east_asian),
        charset: num(at(&["latin", "charset"])).filter(|c| (0.0..=65535.0).contains(c)).map_or(0, |c| c as u16),
        fill: Paint::Inherit,
        outline: Paint::Inherit,
        moved: ["h_shift", "v_shift", "angle"].iter().any(|k| nonzero(at(&[*k]))),
        dashed: false,
        unknown_color: false,
        inexact_color: false,
    };
    let (mut unknown, mut inexact) = (false, false);
    let mut paint = |text: Option<&str>| match text.and_then(color) {
        Some((c, exact)) => {
            inexact |= !exact;
            c
        }
        None => {
            unknown = true;
            Color::Rgb([0.0; 3])
        }
    };
    match text(&["fill", "type"]) {
        Some("0") => out.fill = Paint::Clear,
        Some("1") => out.fill = Paint::Set(paint(text(&["fill", "primaryColor"]))),
        Some(_) => out.fill = Paint::Unread,
        None => {}
    }
    if let Some(width) = num(at(&["outline", "width"])) {
        out.outline = if width <= 0.0 {
            Paint::Clear
        } else {
            let color = paint(text(&["outline", "color"]));
            Paint::Set(Outline {
                width: points(width),
                color,
                cap: match num(at(&["outline", "endCaps"])) {
                    Some(1.0) => Cap::Round,
                    Some(2.0) => Cap::Square,
                    _ => Cap::Butt,
                },
                join: match num(at(&["outline", "joinType"])) {
                    Some(1.0) => Join::Round,
                    Some(2.0) => Join::Bevel,
                    _ => Join::Miter,
                },
                dashes: Vec::new(),
                behind_fill: nonzero(at(&["outline", "behindFill"])),
                scale_with: nonzero(at(&["outline", "scaleWithObject"])),
            })
        };
    }
    // A dash pattern is not read.
    if nonzero(at(&["outline", "dashDotSpec"])) && matches!(out.outline, Paint::Set(_)) {
        out.dashed = true;
    }
    out.unknown_color = unknown;
    out.inexact_color = inexact;
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    #[test]
    fn a_style_document_must_be_an_object() {
        let mut count = Count { left: 1, over: false };
        assert_eq!(document(&mut Rd::new(b"\x02\0\0\0[]"), &mut count).err(), Some(Refused::Damaged));
    }

    #[test]
    fn weights_are_powers_of_four() {
        assert_eq!([1.0, 16.0, 64.0, 256.0, 1024.0, 4096.0, 65536.0].map(css_weight), [100, 300, 400, 500, 600, 700, 900]);
        assert_eq!(css_weight(f64::NAN), 400);
        assert_eq!(css_weight(1e300), 900);
    }

    #[test]
    fn colors_read_by_model() {
        assert_eq!(color("RGB255,USER,255,0,51,100,x"), Some((Color::Rgb([1.0, 0.0, 0.2]), true)));
        assert_eq!(color("CMYK,USER,0,50,100,10,100,x"), Some((Color::Cmyk([0.0, 0.5, 1.0, 0.1]), true)));
        assert_eq!(color("CMYK255,USER,255,0,0,0,100,x").map(|c| c.1), Some(true));
        // Another palette or a tint is read but not exactly.
        assert_eq!(color("CMYK,LIB,0,0,0,100,100,x").map(|c| c.1), Some(false));
        assert_eq!(color("CMYK,USER,0,0,0,100,50,x").map(|c| c.1), Some(false));
        for bad in ["", "RGB255", "LAB,USER,1,2,3,100", "RGB255,USER,1,2", "RGB255,USER,a,2,3,100"] {
            assert_eq!(color(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn paragraph_style_limits_number_and_color_text() {
        let entry = Value::Obj(Vec::new());
        for (padding, reads) in [(" ".repeat(MAX_STYLE_TEXT), false), (String::new(), true)] {
            let style = format!(
                r#"{{"character":{{"latin":{{"size":"{padding}1000"}},"fill":{{"type":"1","primaryColor":"RGB255,USER,{padding}255,0,0,100,x"}}}}}}"#
            );
            let style = json::parse(&style, MAX_NODES).unwrap();
            let look = look(&style, &entry, false);
            assert_eq!(look.faces[0].size.is_some(), reads);
            assert_eq!(look.unknown_color, !reads);
        }
    }

    /// Sizes and outline widths near the most an f64 holds stay finite.
    #[test]
    fn huge_lengths_stay_finite() {
        let style = r#"{"character":{"latin":{"size":"1e308"},"outline":{"width":"1e308","color":"RGB255,USER,0,0,0,100,x"}}}"#;
        let style = json::parse(style, MAX_NODES).unwrap();
        let look = look(&style, &Value::Obj(Vec::new()), false);
        assert!(look.faces[0].size.is_some_and(f64::is_finite), "{:?}", look.faces[0].size);
        assert!(matches!(&look.outline, Paint::Set(o) if o.width.is_finite()), "{:?}", look.outline);
    }

    /// A name with quotes, backslashes and control characters reads as it was written.
    #[test]
    fn escaped_names_round_trip() {
        let name = "A \"b\" \\ c\td\u{1}";
        for version in [1600, 2400] {
            let mut t = crate::synth::Tx16Text::plain("a", true);
            t.paras[0].base.font = Some(name.into());
            let read = txsm(&crate::synth::txsm16(crate::synth::V(version), &t), usize::MAX).0.unwrap();
            assert_eq!(read.paras[0].looks[0].faces[0].font.as_deref(), Some(name), "{version}");
        }
    }

    proptest! {
        /// Any bytes, and any edit of a chunk that reads, end in a result without a panic.
        #[test]
        fn never_panics(bytes in proptest::collection::vec(any::<u8>(), 0..800), version in 1600u16..2800, edits in proptest::collection::vec((any::<usize>(), any::<u8>()), 0..8)) {
            let _ = txsm(&bytes, usize::MAX);
            let t = crate::synth::Tx16Text::plain("text", true);
            let mut b = crate::synth::txsm16(crate::synth::V(version), &t);
            prop_assert!(txsm(&b, usize::MAX).0.is_ok());
            let n = b.len();
            for (at, v) in edits {
                b[at % n] = v;
            }
            let _ = txsm(&b, usize::MAX);
        }
    }
}
