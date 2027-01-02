//! Binary Computer Graphics Metafiles (CGM, the binary encoding of ISO/IEC 8632-3, as WebCGM 2.1
//! profiles it: <https://www.w3.org/TR/webcgm21/>). The elements of the first picture are played
//! into a [`Picture`] in points, y down.
//!
//! - The picture's frame is its VDC extent: at its metric scale when the picture has one, else
//!   scaled so its longer side is the caller's `abstract_side` points. The first corner of the
//!   extent is the bottom-left corner of the picture.
//! - Polylines, disjoint polylines, circular and elliptical arcs and polybeziers are stroked with
//!   the line attributes. Polygons, polygon sets, rectangles, circles, ellipses and closed arcs are
//!   filled by the interior style (odd-even rule) and outlined with the edge attributes when edges
//!   are visible. Figures fill everything drawn between BEGIN FIGURE and END FIGURE as one shape.
//! - Markers are drawn as small paths. Text, restricted text and appended text become [`Text`]
//!   items in the font the font list names, at the character height (the cap height, 0.7 of the
//!   type size), along the character orientation's base vector.
//! - Cell arrays become bitmaps, packed or run-length encoded, in indexed or direct color.
//! - The clip rectangle clips what follows it while the clip indicator is on.
//!
//! Where the file leaves a value to the device, the reader uses its own: a nominal line or edge is
//! 1/1000 of the picture's longer side, a nominal marker and the character height 1/100 of it,
//! colors 0 to 7 of the default table are white (the background color when the file sets one),
//! black, red, green, blue, yellow, cyan and magenta, and line types 2 to 5 repeat at multiples of
//! the line's width or of the nominal width, whichever is larger.
//!
//! A figure is outlined where its boundary has edges:
//!
//! - Its lines and closed shapes, with the edge attributes at END FIGURE.
//! - The edges a polygon set flags visible, with the edge attributes at the polygon set.
//! - The straight line over the gap between two lines, or back to the start of the region, when
//!   CONNECTING EDGE comes before it, with the edge attributes at that element.
//!
//! The other gaps, closing lines and hidden edges only bound the fill. A hollow figure shows them as
//! part of its interior.

mod outline;

use std::borrow::Cow;
use std::collections::HashMap;
use std::f64::consts::{FRAC_PI_2, TAU};
use std::io;
use std::sync::Arc;

use self::outline::{Edge, Outline, Stroke, dash_bytes, end_point};
use crate::parts::{Body, Input};
use crate::text::{Font, HAlign, Text, VAlign};
use crate::{Cap, Item, Join, Limits, LineStyle, MAX_BITMAP_SIDE, MAX_BYTES, Picture, Seg, TruncationReason, limits};

/// Why a file is not read.
#[derive(Debug, thiserror::Error, Clone, PartialEq, Eq)]
pub enum CgmError {
    #[error("not a CGM file")]
    NotCgm,
    #[error("only binary CGM files can be read: this one uses the clear text or character encoding")]
    NotBinary,
    #[error("the CGM file holds no picture")]
    NoPicture,
}

/// What the reader drew differently from the file, besides what [`Picture`] reports.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct CgmNotes {
    /// Hatch, pattern and interpolated interiors were filled with their fill color.
    pub fills_approximated: bool,
    /// The file holds more than one picture; only the first was read.
    pub more_pictures: bool,
    /// Colors in a CIE color model were read as RGB.
    pub cie_colors: bool,
    /// Text set to run left, up or down was set to run right.
    pub text_path: bool,
    /// Restricted text was set at its character height, without fitting it to its box.
    pub restricted_text: bool,
    /// Character spacing other than 0 was not applied.
    pub character_spacing: bool,
    /// Text past 16,384 characters in one string was cut.
    pub text_cut: bool,
    /// Font names past the first 256 of the font list were not read; text in those fonts uses
    /// the default font.
    pub fonts_cut: bool,
    /// APPEND TEXT that followed a change to the text's color, font, height, expansion, spacing,
    /// path, alignment or orientation was set in the attributes its text began with.
    pub append_attributes: bool,
    /// Text with continuous horizontal or vertical alignment was aligned left or on its baseline.
    pub text_alignment: bool,
    /// Markers of a type other than dot, plus, asterisk, circle and cross were drawn as plus
    /// signs.
    pub marker_types: bool,
    /// Text in a selected or alternate character set other than ASCII, Latin-1, UTF-8 and UTF-16,
    /// or text with SHIFT OUT or an escape sequence, was read as Latin-1.
    pub unsupported_char_set: bool,
    /// The first picture or the metafile's defaults have elements of the bundled attributes model
    /// (ASPECT SOURCE FLAGS, a bundle index or a bundle's representation), which WebCGM prohibits.
    /// They were not applied: everything is drawn in its individual attributes, also where the file
    /// asks for a bundle's.
    pub bundled_attributes: bool,
    /// Drawing elements left out because their parameters are cut short, describe no shape or overflow a stroke width or dash length,
    /// and descriptor, control and attribute elements whose parameters are cut short or out of range.
    pub damaged_elements: u32,
}

/// A CGM's first picture.
#[derive(Debug, Clone, PartialEq)]
pub struct Cgm {
    /// In points, y down. `skipped_records` counts the drawing elements not played (connecting
    /// edges that follow no line of a figure, B-splines, hyperbolic and parabolic arcs, symbols,
    /// tiles, GDPs and segment copies).
    pub picture: Picture,
    pub notes: CgmNotes,
}

/// Most items a picture gets for each chunk of its file ([`Limits`]).
const MAX_ITEMS: usize = 1 << 20;
/// Most path segments a picture keeps for each chunk of its file.
const MAX_SEGS: usize = 1 << 23;
/// The farthest offset in an element's parameters at which a left-out pad byte is recorded: past
/// the most bytes a cell array's parameters before its rows take (three points of two 64-bit
/// coordinates, three 32-bit integers and an enumeration).
const MAX_PAD_AT: usize = 64;
/// Most cells one cell array may hold.
const MAX_CELLS: u64 = 1 << 24;
/// Bytes of run-length cell arrays a file may decode whatever its size, and the bytes more for
/// each byte of the file: a small file can't make the reader write hundreds of megabytes.
const RUN_LENGTH_BASE: usize = 16 << 20;
const RUN_LENGTH_PER_INPUT_BYTE: usize = 4096;
/// What the items one primitive makes cost beside their segments, pixels and text, held back
/// when counting the segments that still fit: two items (a fill and its edges), each with the
/// item itself and one clip rectangle.
const ITEM_RESERVE: usize = 2 * (std::mem::size_of::<Item>() + std::mem::size_of::<[f32; 4]>());
/// Most bytes one element's parameters may take once its partitions are joined.
const MAX_ELEMENT: usize = 1 << 28;
/// Most no-ops skipped between BEGIN METAFILE and METAFILE VERSION when checking a file.
const MAX_HEADER_NO_OPS: usize = 64;
/// Most partitions of long elements read when checking a file.
const MAX_HEADER_PARTITIONS: usize = 1 << 16;
/// Most font names one font list keeps (WebCGM's limit).
const MAX_FONTS: usize = 256;
/// Most characters kept from one string of text.
const MAX_CHARS: usize = 16_384;
/// Most elements each chunk of a file may hold (a small file can't keep the reader busy for minutes).
const MAX_ELEMENTS: usize = 1 << 24;
/// Most colors one picture's color table holds.
const MAX_TABLE: usize = 1 << 16;
/// Most line types one picture defines, and most dash lengths in one.
const MAX_LINE_TYPES: usize = 256;
const MAX_DASHES: usize = 64;
/// The shortest length a defined line type may repeat at, as a fraction of the picture's longer
/// side: a shorter one draws solid.
const MIN_DASH_PERIOD: f64 = 1e-5;
/// How far apart two ends of a figure's lines may be and still meet, as a fraction of the picture's
/// longer side: about two steps of an `f32` there, which is as far as rounding moves an arc's ends.
const MEETS: f64 = 2.5e-7;
/// Points a millimeter.
const PT_PER_MM: f64 = 72.0 / 25.4;
/// The cap height as a fraction of the type size.
const CAP_HEIGHT: f64 = 0.7;

/// Is `bytes` a binary CGM: BEGIN METAFILE first, METAFILE VERSION the next element other than
/// a no-op?
pub fn is_cgm(bytes: &[u8]) -> bool {
    // Only the elements' headers are read: their parameters are skipped, not copied.
    let (mut at, mut partitions) = (0usize, 0usize);
    if element_id(bytes, &mut at, &mut partitions) != Some((0, 1)) {
        return false;
    }
    // No-ops may sit between the two; a bounded number of them is skipped.
    for _ in 0..=MAX_HEADER_NO_OPS {
        match element_id(bytes, &mut at, &mut partitions) {
            Some((0, 0)) => {}
            id => return id == Some((1, 1)),
        }
    }
    false
}

/// Does `file` begin like a clear text CGM: BEGMF (or BEG_MF) after any white space and
/// `%`-delimited comments, in either case?
fn is_clear_text(file: &mut Body<'_>) -> bool {
    let mut bytes = (0..file.len()).map_while(|at| file.slice(at, 1)?.first().copied());
    let first = loop {
        match bytes.next() {
            Some(b'%') => {
                if !bytes.any(|b| b == b'%') {
                    return false;
                }
            }
            Some(b) if b.is_ascii_whitespace() => {}
            other => break other,
        }
    };
    first.into_iter().chain(bytes).filter(|b| *b != b'_').take(5).map(|b| b.to_ascii_uppercase()).eq(*b"BEGMF")
}

/// The class and id of the element at `at`, moving `at` past it without reading its
/// parameters. `None` when it runs past the end of `b`, or past [`MAX_HEADER_PARTITIONS`]
/// partitions counted in `partitions`.
fn element_id(b: &[u8], at: &mut usize, partitions: &mut usize) -> Option<(u8, u8)> {
    let word = |at: &mut usize| -> Option<u16> {
        let w = b.get(*at..at.checked_add(2)?)?;
        *at += 2;
        Some(u16::from_be_bytes([*w.first()?, *w.get(1)?]))
    };
    let skip = |at: &mut usize, n: usize| -> Option<()> {
        let end = at.checked_add(n)?;
        if end > b.len() {
            return None;
        }
        *at = end + (n & 1);
        Some(())
    };
    let h = word(at)?;
    let (class, id, len) = ((h >> 12) as u8, ((h >> 5) & 0x7F) as u8, usize::from(h & 0x1F));
    if len < 31 {
        skip(at, len)?;
        return Some((class, id));
    }
    // A joined element past MAX_ELEMENT is refused, as the parser refuses it.
    let mut joined = 0usize;
    loop {
        *partitions += 1;
        if *partitions > MAX_HEADER_PARTITIONS {
            return None;
        }
        let w = word(at)?;
        joined += usize::from(w & 0x7FFF);
        if joined > MAX_ELEMENT {
            return None;
        }
        skip(at, usize::from(w & 0x7FFF))?;
        if w & 0x8000 == 0 {
            return Some((class, id));
        }
    }
}

/// Read the first picture of a binary CGM. A picture without a metric scale is scaled so its
/// longer side is `abstract_side` points (72 when that is not a positive number).
pub fn parse(bytes: &[u8], abstract_side: f64) -> Result<Cgm, CgmError> {
    // Memory is refused only by `Limits::with_room`.
    Limits::default().parse_cgm(bytes, abstract_side).unwrap_or(Err(CgmError::NoPicture))
}

/// [`Limits::parse_cgm`] for a file in memory or read in parts.
pub(crate) fn parse_input(input: Input<'_>, abstract_side: f64, limits: Limits) -> io::Result<Result<Cgm, CgmError>> {
    limits.run(|| parse_with(input, abstract_side, MAX_ELEMENT))
}

/// [`parse`] with `max_element` as the most bytes one element's joined parameters may take.
pub(crate) fn parse_with(input: Input<'_>, abstract_side: f64, max_element: usize) -> Result<Cgm, CgmError> {
    let head = input.head;
    let input_len = input.body.len();
    let mut els = Elements { file: input.body, at: 0, done: false, max: max_element };
    let strings = match els.next() {
        Some(Ok(e)) if (e.class, e.id) == (0, 1) => string_encoding(&e.params),
        _ => {
            // The character encoding's BEGIN METAFILE is the bytes 3/0 2/0.
            return Err(if is_clear_text(&mut els.file) || head.starts_with(&[0x30, 0x20]) { CgmError::NotBinary } else { CgmError::NotCgm });
        }
    };
    let side = if abstract_side.is_finite() && abstract_side > 0.0 { abstract_side } else { 72.0 };
    let mut p = Player::new(side);
    p.input_len = input_len;
    p.strings = strings;
    let mut count = 0usize;
    for e in els.by_ref() {
        count += 1;
        // Damage after a picture's END PICTURE leaves the picture complete.
        let e = match e {
            Ok(e) if count <= limits::count(MAX_ELEMENTS) => e,
            Ok(_) | Err(Broken::TooLong) => {
                if !p.ended {
                    p.cut(TruncationReason::OpcodeLimitExceeded);
                }
                break;
            }
            Err(Broken::Eof) => {
                if !p.ended {
                    p.cut(TruncationReason::PrematureEof);
                }
                break;
            }
        };
        if p.element(&e) == Flow::Stop {
            break;
        }
    }
    if !p.seen_picture {
        return Err(CgmError::NoPicture);
    }
    if !p.ended {
        p.cut(TruncationReason::PrematureEof);
    }
    Ok(p.finish())
}

// ---------- elements ----------

/// One element: its class, its id and its parameters (partitions joined).
struct Element<'a> {
    class: u8,
    id: u8,
    params: Cow<'a, [u8]>,
    /// Offsets in `params`, up to [`MAX_PAD_AT`], where an odd-length partition ended and its pad
    /// byte was left out.
    pads: Vec<usize>,
}

/// Why the walk over a file's elements ended early.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Broken {
    /// An element runs past the end of the file.
    Eof,
    /// An element's parameters grow past [`MAX_ELEMENT`].
    TooLong,
}

/// The elements of a binary CGM in order. An element that runs past the end of the file, or
/// whose parameters grow past [`MAX_ELEMENT`], ends the walk with an error.
struct Elements<'a> {
    file: Body<'a>,
    at: usize,
    done: bool,
    /// Most bytes one element's joined parameters may take.
    max: usize,
}

impl<'a> Elements<'a> {
    fn new(b: &'a [u8]) -> Self {
        Self { file: Body::Memory(b), at: 0, done: false, max: MAX_ELEMENT }
    }

    fn word(&mut self) -> Option<u16> {
        let w = self.file.slice(self.at, 2)?;
        self.at += 2;
        Some(u16::from_be_bytes([*w.first()?, *w.get(1)?]))
    }

    /// `n` bytes of data and, after an odd count, the pad byte.
    fn data(&mut self, n: usize) -> Option<Cow<'a, [u8]>> {
        let d = self.file.kept(self.at, n)?;
        self.at = self.at.checked_add(n + (n & 1))?;
        Some(d)
    }

    fn read(&mut self) -> Result<Element<'a>, Broken> {
        let h = self.word().ok_or(Broken::Eof)?;
        let (class, id, len) = ((h >> 12) as u8, ((h >> 5) & 0x7F) as u8, usize::from(h & 0x1F));
        if len < 31 {
            let d = self.data(len).ok_or(Broken::Eof)?;
            return Ok(Element { class, id, params: d, pads: Vec::new() });
        }
        // The long form: partitions of up to 32767 bytes, each but the last flagged.
        let mut joined: Vec<u8> = Vec::new();
        let mut pads = Vec::new();
        let mut first = true;
        loop {
            let w = self.word().ok_or(Broken::Eof)?;
            let d = self.data(usize::from(w & 0x7FFF)).ok_or(Broken::Eof)?;
            if w & 0x8000 == 0 && first {
                if d.len() > self.max {
                    return Err(Broken::TooLong);
                }
                return Ok(Element { class, id, params: d, pads });
            }
            first = false;
            if joined.len() + d.len() > self.max {
                return Err(Broken::TooLong);
            }
            joined.extend_from_slice(&d);
            if w & 0x8000 == 0 {
                return Ok(Element { class, id, params: Cow::Owned(joined), pads });
            }
            // Only the offsets a cell array's parameters can reach are kept.
            if d.len() % 2 == 1 && joined.len() <= MAX_PAD_AT {
                pads.push(joined.len());
            }
        }
    }
}

impl<'a> Iterator for Elements<'a> {
    type Item = Result<Element<'a>, Broken>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.done || self.at >= self.file.len() {
            return None;
        }
        let r = self.read();
        if r.is_err() {
            self.done = true;
        }
        Some(r)
    }
}

// ---------- precisions and parameters ----------

/// How reals are written: fixed point (a signed whole part and an unsigned fraction) or IEEE
/// floating point, 32 or 64 bits.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Real {
    Fixed32,
    Fixed64,
    Float32,
    Float64,
}

impl Real {
    /// The precision a REAL PRECISION element gives: its form (0 floating, 1 fixed) and its two
    /// field widths.
    fn from(form: i64, a: i64, b: i64) -> Option<Real> {
        match (form, a, b) {
            (0, 9, 23) => Some(Real::Float32),
            (0, 12, 52) => Some(Real::Float64),
            (1, 16, 16) => Some(Real::Fixed32),
            (1, 32, 32) => Some(Real::Fixed64),
            _ => None,
        }
    }
}

/// How a width or a size is given (LINE WIDTH, EDGE WIDTH and MARKER SIZE SPECIFICATION MODE).
#[derive(Clone, Copy, Debug, PartialEq)]
enum Spec {
    /// VDC units.
    Abstract,
    /// A multiple of the nominal width or size.
    Scaled,
    /// A fraction of the picture's longer side.
    Fractional,
    Mm,
}

impl Spec {
    fn from(e: i64) -> Option<Spec> {
        Some(match e {
            0 => Spec::Abstract,
            1 => Spec::Scaled,
            2 => Spec::Fractional,
            3 => Spec::Mm,
            _ => return None,
        })
    }
}

/// How the bytes of a string of text are decoded.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Encoding {
    /// ISO 8859-1, the default, and Latin-1's 96-character set (4/1).
    Latin1,
    /// ASCII's 94-character set (4/2): read as ISO 8859-1; as the alternate set it is noted.
    Ascii,
    /// The complete code designated by 2/15 4/9.
    Utf8,
    /// The complete code designated by 2/15 4/12, big-endian.
    Utf16,
    /// Any other set, read as ISO 8859-1 and noted.
    Unsupported,
}

impl State {
    /// Direct color components: four for CMYK and the alpha models, three otherwise.
    fn comps(&self) -> usize {
        if self.cmyk || self.alpha { 4 } else { 3 }
    }

    /// The encodings of the selected character set and the alternate one. Set 1 is Latin-1 when
    /// no list was read; any other index the list does not hold is unsupported.
    fn encoding(&self) -> (Encoding, Encoding) {
        let set = |n: i64| match usize::try_from(n - 1).ok().and_then(|i| self.char_sets.get(i)) {
            Some(e) => *e,
            None if n == 1 && self.char_sets.is_empty() => Encoding::Latin1,
            None => Encoding::Unsupported,
        };
        (set(self.char_set), set(self.alt_char_set))
    }
}

/// A defined line type: its repeat length, the width mode it was read in, and its dash and gap
/// lengths.
#[derive(Clone, Debug)]
struct Dashes {
    repeat: f64,
    spec: Spec,
    parts: Vec<f64>,
}

/// A color as the file gives it.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Color {
    Index(u32),
    Rgba([u8; 4]),
}

/// The color of the cells that are clear, as the file gives it: a cell array's cells can have
/// another precision.
#[derive(Clone, Copy, Debug)]
enum TransparentCell {
    Index(u32),
    /// Components and the bits of each.
    Direct([f64; 4], u8),
}

impl TransparentCell {
    /// Whether a cell of `v` (an index, or components of `bits` each) has this color.
    fn matches(self, st: &State, v: [f64; 4], bits: u32) -> bool {
        match self {
            TransparentCell::Index(i) => !st.direct && v[0] as u32 == i,
            TransparentCell::Direct(key, key_bits) => {
                // Two components are the same share of their full values.
                let top = |bits: u32| (1u64 << bits.min(32)) - 1;
                let (cell_top, key_top) = (top(bits), top(u32::from(key_bits)));
                st.direct && key.iter().zip(&v).all(|(k, c)| *k as u64 * cell_top == *c as u64 * key_top)
            }
        }
    }
}

/// What the elements of a metafile's descriptor, a picture's descriptor and its control and
/// attribute elements set. The metafile's defaults are one of these; each picture starts from a
/// copy.
#[derive(Clone, Debug)]
struct State {
    int: u8,
    index: u8,
    color: u8,
    color_index: u8,
    real: Real,
    vdc_real_type: bool,
    vdc_int: u8,
    vdc_real: Real,
    cmyk: bool,
    /// The color model is RGB-alpha or sRGB-alpha (6 or 8): direct colors have a fourth, alpha
    /// component, which every color keeps.
    alpha: bool,
    /// CHARACTER SET LIST: how text in each listed set is decoded.
    char_sets: Arc<Vec<Encoding>>,
    /// CHARACTER SET INDEX: the set text is in, from 1.
    char_set: i64,
    /// ALTERNATE CHARACTER SET INDEX: the set that bytes from 0x80 and shifted-out bytes are in,
    /// from 1.
    alt_char_set: i64,
    /// COLOUR VALUE EXTENT: the components' black and white (each four for CMYK and the alpha
    /// models, RGB's three).
    extent: Option<([f64; 4], [f64; 4])>,
    fonts: Arc<Vec<String>>,
    // Picture descriptor.
    metric: Option<f64>,
    direct: bool,
    line_spec: Spec,
    marker_spec: Spec,
    edge_spec: Spec,
    vdc_extent: Option<[f64; 4]>,
    background: Option<[u8; 4]>,
    // Control.
    clip: Option<[f64; 4]>,
    clip_on: bool,
    mitre: f64,
    /// TRANSPARENT CELL COLOUR, while it is on.
    transparent_cell: Option<TransparentCell>,
    // Attributes.
    line_type: i64,
    line_width: Option<f64>,
    line_color: Color,
    line_cap: Cap,
    line_join: Join,
    marker_type: i64,
    marker_size: Option<f64>,
    marker_color: Color,
    font: i64,
    expansion: f64,
    spacing: f64,
    text_color: Color,
    char_height: Option<f64>,
    up: [f64; 2],
    base: [f64; 2],
    text_path: i64,
    align: (i64, i64),
    interior: i64,
    fill_color: Color,
    edge_type: i64,
    edge_width: Option<f64>,
    edge_color: Color,
    edge_visible: bool,
    edge_cap: Cap,
    edge_join: Join,
    // The collections are shared between copies of the state until one of them changes.
    table: Arc<HashMap<u32, [u8; 4]>>,
    /// LINE AND EDGE TYPE DEFINITION: each line type's repeat length, the mode in which it was
    /// read (the line width specification mode then in force), and its dash and gap lengths,
    /// relative to their sum.
    dashes: Arc<HashMap<i64, Dashes>>,
}

impl State {
    fn new() -> Self {
        Self {
            int: 16,
            index: 16,
            color: 8,
            color_index: 8,
            real: Real::Fixed32,
            vdc_real_type: false,
            vdc_int: 16,
            vdc_real: Real::Fixed32,
            cmyk: false,
            alpha: false,
            char_sets: Arc::default(),
            char_set: 1,
            alt_char_set: 1,
            extent: None,
            fonts: Arc::default(),
            metric: None,
            direct: false,
            line_spec: Spec::Scaled,
            marker_spec: Spec::Scaled,
            edge_spec: Spec::Scaled,
            vdc_extent: None,
            background: None,
            clip: None,
            clip_on: true,
            mitre: 10.0,
            transparent_cell: None,
            line_type: 1,
            line_width: None,
            line_color: Color::Index(1),
            line_cap: Cap::Round,
            line_join: Join::Round,
            marker_type: 3,
            marker_size: None,
            marker_color: Color::Index(1),
            font: 1,
            expansion: 1.0,
            spacing: 0.0,
            text_color: Color::Index(1),
            char_height: None,
            up: [0.0, 1.0],
            base: [1.0, 0.0],
            text_path: 0,
            align: (0, 0),
            interior: 0,
            fill_color: Color::Index(1),
            edge_type: 1,
            edge_width: None,
            edge_color: Color::Index(1),
            edge_visible: false,
            edge_cap: Cap::Round,
            edge_join: Join::Round,
            table: Arc::default(),
            dashes: Arc::default(),
        }
    }

    /// The VDC extent: the file's, else the default one of its VDC type.
    fn extent(&self) -> [f64; 4] {
        self.vdc_extent.unwrap_or(if self.vdc_real_type { [0.0, 0.0, 1.0, 1.0] } else { [0.0, 0.0, 32767.0, 32767.0] })
    }

    /// The RGBA of `c`. The default table's colors are opaque.
    fn rgba(&self, c: Color) -> [u8; 4] {
        match c {
            Color::Rgba(rgba) => rgba,
            Color::Index(i) => self.table.get(&i).copied().unwrap_or(match i {
                0 => self.background.unwrap_or([255, 255, 255, 255]),
                2 => [255, 0, 0, 255],
                3 => [0, 255, 0, 255],
                4 => [0, 0, 255, 255],
                5 => [255, 255, 0, 255],
                6 => [0, 255, 255, 255],
                7 => [255, 0, 255, 255],
                _ => [0, 0, 0, 255],
            }),
        }
    }
}

/// A reader of one element's parameters at the precisions of `st`. Every read is `None` past
/// the end of the parameters.
struct Params<'a> {
    b: &'a [u8],
    at: usize,
}

impl<'a> Params<'a> {
    fn new(b: &'a [u8]) -> Self {
        Self { b, at: 0 }
    }

    fn left(&self) -> usize {
        self.b.len().saturating_sub(self.at)
    }

    /// The parameters not read yet.
    fn rest(&self) -> &'a [u8] {
        self.b.get(self.at..).unwrap_or_default()
    }

    fn bytes(&mut self, n: usize) -> Option<&'a [u8]> {
        let d = self.b.get(self.at..self.at.checked_add(n)?)?;
        self.at += n;
        Some(d)
    }

    /// An unsigned whole number of `bits` (8, 16, 24 or 32).
    fn uint(&mut self, bits: u8) -> Option<u64> {
        if !matches!(bits, 8 | 16 | 24 | 32) {
            return None;
        }
        Some(self.bytes(usize::from(bits / 8))?.iter().fold(0u64, |v, b| (v << 8) | u64::from(*b)))
    }

    /// A signed whole number of `bits`.
    fn int(&mut self, bits: u8) -> Option<i64> {
        let v = self.uint(bits)?;
        let shift = 64 - u32::from(bits);
        Some(((v << shift) as i64) >> shift)
    }

    fn real(&mut self, r: Real) -> Option<f64> {
        let v = match r {
            Real::Fixed32 => self.int(16)? as f64 + self.uint(16)? as f64 / 65536.0,
            Real::Fixed64 => self.int(32)? as f64 + self.uint(32)? as f64 / 4_294_967_296.0,
            Real::Float32 => f64::from(f32::from_bits(self.uint(32)? as u32)),
            Real::Float64 => f64::from_bits(u64::from_be_bytes(self.bytes(8)?.try_into().ok()?)),
        };
        v.is_finite().then_some(v)
    }

    fn e(&mut self) -> Option<i64> {
        self.int(16)
    }

    fn i(&mut self, st: &State) -> Option<i64> {
        self.int(st.int)
    }

    fn ix(&mut self, st: &State) -> Option<i64> {
        self.int(st.index)
    }

    fn r(&mut self, st: &State) -> Option<f64> {
        self.real(st.real)
    }

    fn vdc(&mut self, st: &State) -> Option<f64> {
        if st.vdc_real_type { self.real(st.vdc_real) } else { Some(self.int(st.vdc_int)? as f64) }
    }

    fn point(&mut self, st: &State) -> Option<[f64; 2]> {
        Some([self.vdc(st)?, self.vdc(st)?])
    }

    /// A direct color's components, at `bits` each.
    fn components(&mut self, st: &State, bits: u8) -> Option<[f64; 4]> {
        let mut v = [0.0; 4];
        for c in v.iter_mut().take(st.comps()) {
            *c = self.uint(bits)? as f64;
        }
        Some(v)
    }

    /// A direct color's components, at `bits` each, as RGBA.
    fn cd(&mut self, st: &State, bits: u8) -> Option<[u8; 4]> {
        Some(to_rgba(st, self.components(st, bits)?, bits))
    }

    fn co(&mut self, st: &State) -> Option<Color> {
        if st.direct { Some(Color::Rgba(self.cd(st, st.color)?)) } else { Some(Color::Index(self.uint(st.color_index)? as u32)) }
    }

    /// A string: a length byte, or 255 and partitions of up to 32767 bytes, each but the last
    /// flagged. `encoding` is the one BEGIN METAFILE gives (see [`string_encoding`]).
    fn string(&mut self, notes: &mut CgmNotes, encoding: Encoding) -> Option<String> {
        self.text(notes, (encoding, Encoding::Latin1))
    }

    /// A string of text in the selected and alternate encodings, cut to the character limit.
    /// Bytes from 0x80 of a single-byte set are in the alternate set. SHIFT OUT and escape
    /// sequences are not decoded and are noted.
    fn text(&mut self, notes: &mut CgmNotes, (encoding, alternate): (Encoding, Encoding)) -> Option<String> {
        // Only the bytes of one character past the limit are decoded: four at most in UTF-8, and
        // a surrogate pair in UTF-16.
        let latin1 = matches!(encoding, Encoding::Latin1 | Encoding::Ascii | Encoding::Unsupported);
        let room = (MAX_CHARS + 1) * if latin1 { 1 } else { 4 };
        let raw = self.raw_string(room)?;
        let raw = raw.as_slice();
        notes.unsupported_char_set |= latin1
            && raw.iter().any(|b| match b {
                // SHIFT OUT, ESCAPE and the single shifts SS2 and SS3.
                0x0E | 0x1B | 0x8E | 0x8F => true,
                0x21..=0x7E => encoding == Encoding::Unsupported,
                0x80.. => alternate != Encoding::Latin1,
                _ => false,
            });
        let decoded: String = match encoding {
            Encoding::Latin1 | Encoding::Ascii | Encoding::Unsupported => raw.iter().map(|b| char::from(*b)).collect(),
            Encoding::Utf8 => String::from_utf8_lossy(raw).into_owned(),
            Encoding::Utf16 => {
                let (pairs, rest) = raw.as_chunks::<2>();
                // A last odd byte is no code unit.
                let odd = !rest.is_empty();
                let units: Vec<u16> = pairs.iter().map(|c| u16::from_be_bytes(*c)).collect();
                let mut s = String::from_utf16_lossy(&units);
                if odd {
                    s.push(char::REPLACEMENT_CHARACTER);
                }
                s
            }
        };
        let mut chars = decoded.chars();
        let kept: String = chars.by_ref().take(MAX_CHARS).filter(|c| !c.is_control()).collect();
        notes.text_cut |= chars.next().is_some();
        Some(kept)
    }

    /// A string's first `keep` bytes. Every partition is still read.
    fn raw_string(&mut self, keep: usize) -> Option<Vec<u8>> {
        let n = *self.bytes(1)?.first()?;
        let mut raw: Vec<u8> = Vec::new();
        if n < 255 {
            let part = self.bytes(usize::from(n))?;
            raw.extend_from_slice(part.get(..keep).unwrap_or(part));
        } else {
            loop {
                let w = self.uint(16)?;
                let part = self.bytes((w & 0x7FFF) as usize)?;
                let room = keep.saturating_sub(raw.len());
                raw.extend_from_slice(part.get(..room).unwrap_or(part));
                if w & 0x8000 == 0 {
                    break;
                }
            }
        }
        Some(raw)
    }

    /// A width or a size as `spec` gives it: VDC units in the abstract mode, a real otherwise.
    fn size(&mut self, st: &State, spec: Spec) -> Option<f64> {
        if spec == Spec::Abstract { self.vdc(st) } else { self.r(st) }
    }
}

/// Components `v` (RGB, or CMYK when the color model is) of `bits` each as RGB, through the
/// color value extent, with the alpha component of the alpha models, opaque otherwise.
fn to_rgba(st: &State, v: [f64; 4], bits: u8) -> [u8; 4] {
    let top = ((1u64 << bits.min(32)) - 1) as f64;
    let (lo, hi, v) = match st.extent {
        // The extent is given at the color precision; a cell array's local precision scales
        // to it.
        Some((lo, hi)) if bits == st.color => (lo, hi, v),
        Some((lo, hi)) => {
            let full = ((1u64 << st.color.min(32)) - 1) as f64;
            (lo, hi, v.map(|c| c / top * full))
        }
        None => ([0.0; 4], [top; 4], v),
    };
    let unit = |i: usize| {
        let span = hi[i] - lo[i];
        if span == 0.0 { 0.0 } else { ((v[i] - lo[i]) / span).clamp(0.0, 1.0) }
    };
    let byte = |x: f64| (x * 255.0).round() as u8;
    if st.cmyk {
        let k = unit(3);
        [byte((1.0 - unit(0)) * (1.0 - k)), byte((1.0 - unit(1)) * (1.0 - k)), byte((1.0 - unit(2)) * (1.0 - k)), 255]
    } else {
        [byte(unit(0)), byte(unit(1)), byte(unit(2)), if st.alpha { byte(unit(3)) } else { 255 }]
    }
}

// ---------- the picture ----------

/// VDC to points: the extent's first corner at the bottom left.
#[derive(Clone, Copy, Debug)]
struct Map {
    x1: f64,
    y2: f64,
    sx: f64,
    sy: f64,
    /// Points a VDC unit.
    k: f64,
    /// The picture's longer side, points.
    side: f64,
}

impl Map {
    fn new(st: &State, abstract_side: f64) -> Option<(Map, f64, f64)> {
        let [x1, y1, x2, y2] = st.extent();
        let (dx, dy) = ((x2 - x1).abs(), (y2 - y1).abs());
        if !(dx > 0.0 && dy > 0.0 && dx.is_finite() && dy.is_finite()) {
            return None;
        }
        let k = match st.metric {
            Some(mm) if mm > 0.0 && (mm * PT_PER_MM * dx.max(dy)).is_finite() => mm * PT_PER_MM,
            _ => abstract_side / dx.max(dy),
        };
        let (w, h) = (dx * k, dy * k);
        Some((Map { x1, y2, sx: k * (x2 - x1).signum(), sy: -k * (y2 - y1).signum(), k, side: w.max(h) }, w, h))
    }

    fn pt(&self, p: [f64; 2]) -> [f64; 2] {
        [(p[0] - self.x1) * self.sx, (p[1] - self.y2) * self.sy]
    }

    /// A direction in VDC as one in points.
    fn dir(&self, v: [f64; 2]) -> [f64; 2] {
        [v[0] * self.sx, v[1] * self.sy]
    }
}

/// A point as the picture keeps it, if finite.
fn pt32(p: [f64; 2]) -> Option<(f32, f32)> {
    let (x, y) = (p[0] as f32, p[1] as f32);
    (x.is_finite() && y.is_finite()).then_some((x, y))
}

/// Segments being built, in points.
#[derive(Default)]
struct Path {
    segs: Vec<Seg>,
    bad: bool,
}

impl Path {
    fn push(&mut self, s: Option<Seg>) {
        match s {
            Some(s) => self.segs.push(s),
            None => self.bad = true,
        }
    }

    fn move_to(&mut self, p: [f64; 2]) {
        self.push(pt32(p).map(|(x, y)| Seg::Move(x, y)));
    }

    fn line_to(&mut self, p: [f64; 2]) {
        self.push(pt32(p).map(|(x, y)| Seg::Line(x, y)));
    }

    fn cubic(&mut self, a: [f64; 2], b: [f64; 2], c: [f64; 2]) {
        self.push(match (pt32(a), pt32(b), pt32(c)) {
            (Some(a), Some(b), Some(c)) => Some(Seg::Cubic(a.0, a.1, b.0, b.1, c.0, c.1)),
            _ => None,
        });
    }

    fn close(&mut self) {
        self.segs.push(Seg::Close);
    }

    /// The segments, or an empty path; an error means a coordinate did not fit in f32.
    fn done(mut self) -> Result<Option<Vec<Seg>>, ()> {
        if self.bad {
            return Err(());
        }
        // An item counts the segments it has, so it does not keep room for more.
        self.segs.shrink_to_fit();
        Ok((self.segs.len() > 1).then_some(self.segs))
    }
}

/// The arc `c + u·cos t + v·sin t` (points) for `t` from `t0` to `t1`, as cubic Béziers after a
/// move to its start.
fn arc(path: &mut Path, c: [f64; 2], u: [f64; 2], v: [f64; 2], t0: f64, t1: f64) {
    let at = |t: f64| [c[0] + u[0] * t.cos() + v[0] * t.sin(), c[1] + u[1] * t.cos() + v[1] * t.sin()];
    let tangent = |t: f64| [-u[0] * t.sin() + v[0] * t.cos(), -u[1] * t.sin() + v[1] * t.cos()];
    path.move_to(at(t0));
    let sweep = t1 - t0;
    if !sweep.is_finite() {
        path.bad = true;
        return;
    }
    let n = (sweep.abs() / FRAC_PI_2).ceil().clamp(1.0, 8.0) as usize;
    let step = sweep / n as f64;
    let h = 4.0 / 3.0 * (step / 4.0).tan();
    for i in 0..n {
        let (a, b) = (t0 + step * i as f64, t0 + step * (i + 1) as f64);
        let (pa, pb, ta, tb) = (at(a), at(b), tangent(a), tangent(b));
        path.cubic([pa[0] + h * ta[0], pa[1] + h * ta[1]], [pb[0] - h * tb[0], pb[1] - h * tb[1]], pb);
    }
}

/// A polygon's visible edges that ended back at its first point, joined to the run that left
/// it: the run at `edges.segs[at..end]` (a move to the first point and its lines) is moved to
/// the end without its move, so the first point is a join and not two ends.
fn join_first_run(edges: &mut Path, at: usize, end: Option<usize>) {
    let Some(end) = end else { return };
    if at >= end || end > edges.segs.len() || !matches!(edges.segs.get(at), Some(Seg::Move(..))) {
        return;
    }
    let len = end - at;
    edges.segs[at..].rotate_left(len);
    edges.segs.remove(edges.segs.len() - len);
}

/// Text waiting for its APPEND TEXT elements: its string and what [`Player::flush_text`] reads of
/// the state it began under (the color, font, height, expansion, spacing, path, alignment,
/// orientation and clip). It keeps no copy of the state, so a COLOUR TABLE or another element
/// arriving while text is pending changes the state's shared tables in place instead of copying
/// them.
struct PendingText {
    at: [f64; 2],
    text: String,
    /// The characters in `text`, so an APPEND TEXT does not count them again.
    chars: usize,
    color: Color,
    rgba: [u8; 4],
    /// The font's index in the font list, and the name it had there.
    font: i64,
    name: String,
    char_height: Option<f64>,
    expansion: f64,
    spacing: f64,
    path: i64,
    align: (i64, i64),
    up: [f64; 2],
    base: [f64; 2],
    region: Option<Vec<[f32; 4]>>,
}

#[derive(PartialEq)]
enum Flow {
    Go,
    Stop,
}

struct Player {
    abstract_side: f64,
    defaults: State,
    st: State,
    map: Option<Map>,
    pic: Picture,
    notes: CgmNotes,
    in_picture: bool,
    seen_picture: bool,
    ended: bool,
    /// The boundary of the figure being built, and which of it is outlined.
    figure: Option<Path>,
    outline: Outline,
    text: Option<PendingText>,
    /// Path segments kept, and bytes of the items kept: their segments, pixels and text, the
    /// items themselves, their dashes and their clip regions.
    segs: usize,
    kept: usize,
    /// The length of the file being read, and the bytes its run-length cell arrays have been
    /// allowed to decode so far.
    input_len: usize,
    run_length: usize,
    /// The encoding of the strings that are not drawn, such as font names.
    strings: Encoding,
    /// The last font name read and what it gave, so that a long name is scanned once, not for
    /// every text run that uses it.
    last_font: Option<(String, Font)>,
}

impl Player {
    fn new(abstract_side: f64) -> Self {
        Self {
            abstract_side,
            defaults: State::new(),
            st: State::new(),
            map: None,
            pic: Picture::default(),
            notes: CgmNotes::default(),
            in_picture: false,
            seen_picture: false,
            ended: false,
            figure: None,
            outline: Outline::default(),
            text: None,
            segs: 0,
            kept: 0,
            input_len: 0,
            run_length: 0,
            strings: Encoding::Latin1,
            last_font: None,
        }
    }

    fn font(&mut self, name: &str, size: f64) -> Font {
        match &self.last_font {
            Some((last, font)) if last == name => Font { height: -(size as f32), ..font.clone() },
            _ => {
                let font = font(name, size);
                self.last_font = Some((name.to_string(), font.clone()));
                font
            }
        }
    }

    /// Text at `at` in the attributes of `st`.
    fn pending_text(&self, at: [f64; 2], text: String, st: &State) -> PendingText {
        PendingText {
            at,
            chars: text.chars().count(),
            text,
            color: st.text_color,
            rgba: st.rgba(st.text_color),
            font: st.font,
            name: usize::try_from(st.font - 1).ok().and_then(|i| st.fonts.get(i)).cloned().unwrap_or_default(),
            char_height: st.char_height,
            expansion: st.expansion,
            spacing: st.spacing,
            path: st.text_path,
            align: st.align,
            up: st.up,
            base: st.base,
            region: self.region_of(st),
        }
    }

    fn cut(&mut self, why: TruncationReason) {
        self.pic.truncated = true;
        self.pic.truncation_reason.get_or_insert(why);
    }

    fn damaged(&mut self) {
        self.notes.damaged_elements = self.notes.damaged_elements.saturating_add(1);
    }

    fn finish(mut self) -> Cgm {
        // A figure still open where the walk stopped keeps the segments read before the stop. It
        // ends before the pending text is drawn, as at END FIGURE, so the text stays over its fill.
        self.end_figure();
        self.flush_text();
        Cgm { picture: self.pic, notes: self.notes }
    }

    fn element(&mut self, e: &Element) -> Flow {
        let params = &e.params[..];
        match (e.class, e.id) {
            (0, 2) => {
                // A picture counts as complete only after its END PICTURE.
                self.end_figure();
                self.flush_text();
                return Flow::Stop;
            }
            (0, 3) => {
                if self.seen_picture {
                    self.notes.more_pictures = true;
                    return Flow::Stop;
                }
                self.seen_picture = true;
                self.st = self.defaults.clone();
            }
            // BEGIN PICTURE BODY opens the picture's body once, after BEGIN PICTURE.
            (0, 4) if self.seen_picture && !self.in_picture && !self.ended => self.begin_body(),
            (0, 5) if self.seen_picture => {
                // Another BEGIN PICTURE after this one is noted.
                self.end_figure();
                self.flush_text();
                self.ended = true;
                self.in_picture = false;
            }
            (0, 8) if self.in_picture => {
                self.end_figure();
                self.figure = Some(Path::default());
            }
            (0, 9) if self.in_picture => self.end_figure(),
            // Descriptors after END PICTURE cannot change the picture.
            (1, _) if self.ended => {}
            (1, 12) => {
                // METAFILE DEFAULTS REPLACEMENT holds elements that set the defaults.
                // An inner element that runs past the end ends the list, as nothing after it can
                // be found.
                for inner in Elements::new(params) {
                    let Ok(inner) = inner else {
                        self.damaged();
                        break;
                    };
                    let mut st = std::mem::replace(&mut self.defaults, State::new());
                    let set = self.set(&mut st, inner.class, inner.id, &inner.params);
                    self.defaults = st;
                    if set.is_none() {
                        self.damaged();
                    }
                }
            }
            (1, _) => {
                // Metafile descriptor elements set every picture's defaults.
                let mut st = std::mem::replace(&mut self.defaults, State::new());
                let set = self.set(&mut st, e.class, e.id, params);
                self.defaults = st;
                if set.is_none() {
                    self.damaged();
                }
            }
            (4, id) if self.in_picture => self.primitive(id, params, &e.pads),
            (8, 1) if self.in_picture => self.pic.skipped_records += 1,
            // Settings after END PICTURE cannot change the picture.
            (2 | 3 | 5, _) if self.seen_picture && !self.ended => {
                if (e.class, e.id) == (3, 10) {
                    self.new_region();
                }
                let mut st = std::mem::replace(&mut self.st, State::new());
                let set = self.set(&mut st, e.class, e.id, params);
                self.st = st;
                if set.is_none() {
                    self.damaged();
                }
            }
            _ => {}
        }
        // A picture past one of its limits keeps what came before it.
        if self.pic.truncated { Flow::Stop } else { Flow::Go }
    }

    fn begin_body(&mut self) {
        // An extent that maps to no frame is replaced by the default one, for the clip too.
        let mapped = Map::new(&self.st, self.abstract_side).or_else(|| {
            let fallback = Map::new(&State { vdc_extent: None, ..self.st.clone() }, self.abstract_side);
            if fallback.is_some() {
                self.st.vdc_extent = None;
            }
            fallback
        });
        let Some((map, w, h)) = mapped else {
            self.cut(TruncationReason::OpcodeLimitExceeded);
            return;
        };
        let (w, h) = (w as f32, h as f32);
        if !(w.is_finite() && h.is_finite() && w > 0.0 && h > 0.0) {
            self.cut(TruncationReason::OpcodeLimitExceeded);
            return;
        }
        self.map = Some(map);
        self.pic.width = w;
        self.pic.height = h;
        self.in_picture = true;
        // BACKGROUND COLOUR fills the picture. In the alpha models, which translucent colors are
        // drawn over, the default opaque white does too. TRANSPARENCY applies to auxiliary colors
        // only.
        if let Some(bg) = self.st.background.or(self.st.alpha.then_some([255, 255, 255, 255])) {
            let segs = vec![Seg::Move(0.0, 0.0), Seg::Line(w, 0.0), Seg::Line(w, h), Seg::Line(0.0, h), Seg::Close];
            self.push(Item::Path { segs, fill: Some(bg), stroke: None, line: LineStyle::default(), even_odd: true, region: None, clips: Vec::new() });
        }
    }

    /// Apply one descriptor, control or attribute element to `st`, or return `None` when its
    /// parameters are cut short or out of range. Such an element sets nothing, except that a
    /// color table, a font list, a character set list and a line type definition keep the
    /// entries before the cut.
    fn set(&mut self, st: &mut State, class: u8, id: u8, params: &[u8]) -> Option<()> {
        let p = &mut Params::new(params);
        // The representations of the line, marker, text, fill and edge bundles, their indexes and
        // ASPECT SOURCE FLAGS (WebCGM 2.1, T.17.11 to T.17.15, T.20.1, .5, .9, .21, .26 and .35).
        self.notes.bundled_attributes |= matches!((class, id), (2, 11..=15) | (5, 1 | 5 | 9 | 21 | 26 | 35));
        match (class, id) {
            (5, id) => return attribute(st, id, p),
            (1, 3) => st.vdc_real_type = p.e()? == 1,
            (1, 4) => st.int = precision(p.i(st)?)?,
            (1, 5) => st.real = Real::from(p.e()?, p.i(st)?, p.i(st)?)?,
            (1, 6) => st.index = precision(p.i(st)?)?,
            (1, 7) => st.color = precision(p.i(st)?)?,
            (1, 8) => st.color_index = precision(p.i(st)?)?,
            (1, 10) => st.extent = Some(color_extent(st, p)?),
            (1, 13) => {
                let (fonts, whole) = font_list(p, &mut self.notes, self.strings);
                if whole || !fonts.is_empty() {
                    st.fonts = Arc::new(fonts);
                }
                whole.then_some(())?;
            }
            (1, 14) => {
                let (sets, whole) = char_set_list(p);
                if whole || !sets.is_empty() {
                    st.char_sets = Arc::new(sets);
                }
                whole.then_some(())?;
            }
            (1, 19) => {
                let model = p.ix(st)?;
                // 6 is RGB-alpha, 7 sRGB and 8 sRGB-alpha (WebCGM 2.1).
                st.cmyk = model == 4;
                st.alpha = model == 6 || model == 8;
                if !matches!(model, 1 | 4 | 6..=8) {
                    self.notes.cie_colors = true;
                }
            }
            (2, 1) => {
                let metric = p.e()? == 1;
                // The scale factor is always a floating point real.
                let k = if p.left() == 8 { p.real(Real::Float64) } else { p.real(Real::Float32) };
                st.metric = k.filter(|_| metric);
                // A metric scale without a positive factor is read as abstract and counted.
                if metric && !k.is_some_and(|k| k.is_finite() && k > 0.0) {
                    return None;
                }
            }
            (2, 2) => st.direct = p.e()? == 1,
            (2, 3) => st.line_spec = Spec::from(p.e()?)?,
            (2, 4) => st.marker_spec = Spec::from(p.e()?)?,
            (2, 5) => st.edge_spec = Spec::from(p.e()?)?,
            (2, 6) => st.vdc_extent = Some(rect(st, p)?),
            (2, 7) => st.background = Some(p.cd(st, st.color)?),
            (2, 17) => return define_line_type(st, p),
            (3, 1) => st.vdc_int = precision(p.i(st)?)?,
            (3, 2) => st.vdc_real = Real::from(p.e()?, p.i(st)?, p.i(st)?)?,
            (3, 5) => st.clip = Some(rect(st, p)?),
            (3, 6) => st.clip_on = p.e()? == 1,
            (3, 19) => st.mitre = p.r(st)?,
            (3, 20) => st.transparent_cell = transparent_cell(st, p)?,
            _ => {}
        }
        Some(())
    }

    // ---------- drawing ----------

    /// Keep `item`. `false` when it is not kept: its stroke width or a dash length overflows, or
    /// the picture's limits stop it.
    fn push(&mut self, item: Item) -> bool {
        if let Item::Path { stroke: Some((_, width)), line, .. } = &item
            && (!width.is_finite() || line.dash.iter().any(|v| !v.is_finite()))
        {
            self.notes.damaged_elements = self.notes.damaged_elements.saturating_add(1);
            return false;
        }
        let region_bytes = |r: &Option<Vec<[f32; 4]>>| r.as_ref().map_or(0, |r| r.len().saturating_mul(std::mem::size_of::<[f32; 4]>()));
        let held = std::mem::size_of::<Item>();
        let (n, bytes) = match &item {
            Item::Path { segs, line, region, .. } => {
                let dash = line.dash.len().saturating_mul(std::mem::size_of::<f32>());
                (
                    segs.len(),
                    segs.len()
                        .saturating_mul(std::mem::size_of::<Seg>())
                        .saturating_add(held)
                        .saturating_add(dash)
                        .saturating_add(region_bytes(region)),
                )
            }
            Item::Pattern { segs, region, .. } => {
                (segs.len(), segs.len().saturating_mul(std::mem::size_of::<Seg>()).saturating_add(held).saturating_add(region_bytes(region)))
            }
            Item::Bitmap { rgba, region, .. } => (1, rgba.len().saturating_add(held).saturating_add(region_bytes(region))),
            Item::Text(t) => {
                let boxed = std::mem::size_of::<Text>().saturating_add(t.text.len()).saturating_add(t.font.family.len());
                (1, boxed.saturating_add(held).saturating_add(region_bytes(&t.region)))
            }
        };
        let over = self.pic.items.len() >= limits::count(MAX_ITEMS)
            || self.segs.saturating_add(n) > limits::count(MAX_SEGS)
            || self.kept.saturating_add(bytes) > limits::count(MAX_BYTES);
        // The item itself goes into the list, which can have to grow for it.
        let taken = bytes.saturating_sub(held).saturating_add(limits::growth(&self.pic.items, 1));
        if over || !self.has_room_for_bytes(taken) {
            self.cut(TruncationReason::OpcodeLimitExceeded);
            return false;
        }
        self.segs += n;
        self.kept += bytes;
        self.pic.items.push(item);
        true
    }

    /// Segments still available, including the bytes they take (and the items that hold them) and
    /// the figure being built.
    fn remaining_segs(&self) -> usize {
        let held = self.figure.as_ref().map_or(0, |f| f.segs.len());
        let by_bytes = self.bytes_left() / std::mem::size_of::<Seg>();
        limits::count(MAX_SEGS).saturating_sub(self.segs).min(by_bytes).saturating_sub(held)
    }

    /// Bytes still available for the figure being built and the items it becomes.
    fn bytes_left(&self) -> usize {
        limits::count(MAX_BYTES).saturating_sub(self.kept).saturating_sub(self.outline.bytes()).saturating_sub(ITEM_RESERVE)
    }

    /// Whether `bytes` more for the outline of the figure being built are within the picture's limit,
    /// and the caller has room for them.
    fn outline_fits(&self, bytes: usize) -> bool {
        let held = self.figure.as_ref().map_or(0, |f| limits::bytes_of::<Seg>(f.segs.len()));
        held.saturating_add(bytes) <= self.bytes_left() && self.has_room_for_bytes(bytes)
    }

    /// Whether `segs` segments more for the figure being built, and `runs` bytes more for the runs
    /// of its outline, are together within the bytes a picture may keep.
    fn figure_fits(&self, segs: usize, runs: usize) -> bool {
        let held = self.figure.as_ref().map_or(0, |f| f.segs.len()).saturating_add(segs);
        limits::bytes_of::<Seg>(held).saturating_add(runs) <= self.bytes_left()
    }

    /// Whether the caller has room for `segs` segments more, beside the items kept and the figure
    /// being built.
    fn has_room(&self, segs: usize) -> bool {
        self.has_room_for_bytes(limits::bytes_of::<Seg>(segs))
    }

    /// [`Player::has_room`] for `bytes` more. The figure and the list of items count with the room they
    /// have allocated, also where nothing is in it yet.
    fn has_room_for_bytes(&self, bytes: usize) -> bool {
        let figure = self.figure.as_ref().map_or(0, |f| limits::bytes_of::<Seg>(f.segs.capacity())).saturating_add(self.outline.bytes());
        let unused = limits::bytes_of::<Item>(self.pic.items.capacity().saturating_sub(self.pic.items.len()));
        limits::may_hold(self.kept.saturating_add(unused).saturating_add(figure).saturating_add(bytes))
    }

    /// Stop before expanding a point list past the picture's remaining budget.
    fn segment_limit(&mut self) {
        self.figure = None;
        self.outline = Outline::default();
        self.cut(TruncationReason::OpcodeLimitExceeded);
    }

    /// The clip rectangle in points, while clipping is on.
    fn region(&self) -> Option<Vec<[f32; 4]>> {
        self.region_of(&self.st)
    }

    /// The clip rectangle of `st` in points, while its clipping is on.
    fn region_of(&self, st: &State) -> Option<Vec<[f32; 4]>> {
        let map = self.map?;
        if !st.clip_on {
            return None;
        }
        let [x1, y1, x2, y2] = st.clip.unwrap_or(st.extent());
        let (a, b) = (map.pt([x1, y1]), map.pt([x2, y2]));
        // The clip rectangle is intersected with the picture's frame; one outside it clips
        // everything away.
        let (w, h) = (f64::from(self.pic.width), f64::from(self.pic.height));
        let r = [a[0].min(b[0]).max(0.0), a[1].min(b[1]).max(0.0), a[0].max(b[0]).min(w), a[1].max(b[1]).min(h)];
        if r.iter().any(|v| v.is_nan()) {
            return None;
        }
        if r[0] >= r[2] || r[1] >= r[3] {
            return Some(Vec::new());
        }
        Some(vec![r.map(|v| v as f32)])
    }

    /// A width or a size as `spec` gives it, in points (`None`: `nominal`).
    fn size(&self, w: Option<f64>, spec: Spec, nominal: f64) -> f64 {
        let Some(map) = self.map else { return 0.0 };
        let w = match (w, spec) {
            (None, _) => nominal,
            (Some(w), Spec::Abstract) => w * map.k,
            (Some(w), Spec::Scaled) => w * nominal,
            (Some(w), Spec::Fractional) => w * map.side,
            (Some(w), Spec::Mm) => w * PT_PER_MM,
        };
        w.abs()
    }

    /// The nominal line or edge width, points.
    fn nominal(&self) -> f64 {
        self.map.map_or(0.0, |m| m.side / 1000.0)
    }

    /// The stroke of a line or an edge of `width` points in line type `kind`.
    fn style(&self, kind: i64, width: f64, cap: Cap, join: Join) -> LineStyle {
        let u = width.max(self.nominal()) as f32;
        let dash = match (kind, self.st.dashes.get(&kind)) {
            (_, Some(d)) => self.defined_dash(d.repeat, d.spec, &d.parts, width),
            (2, _) => vec![6.0 * u, 3.0 * u],
            (3, _) => vec![u, 3.0 * u],
            (4, _) => vec![6.0 * u, 3.0 * u, u, 3.0 * u],
            (5, _) => vec![6.0 * u, 3.0 * u, u, 3.0 * u, u, 3.0 * u],
            _ => Vec::new(),
        };
        let mitre = self.st.mitre as f32;
        LineStyle { cap, join, miter_limit: if mitre.is_finite() && mitre >= 1.0 { mitre } else { 10.0 }, dash }
    }

    /// The dashes of a line type the file defines: `parts` share `repeat`, which was read in the
    /// width mode `spec` (VDC units when that mode is abstract, else a multiple of the line's
    /// `width` points). Solid when they don't add up to a length, or to one so short that it
    /// would cut a line into more dashes than any picture shows. A length that overflows `f32`
    /// is left in for [`Player::push`] to count.
    fn defined_dash(&self, repeat: f64, spec: Spec, parts: &[f64], width: f64) -> Vec<f32> {
        let Some(map) = self.map else { return Vec::new() };
        let total: f64 = parts.iter().map(|v| v.abs()).sum();
        let length = if spec == Spec::Abstract { repeat * map.k } else { repeat * width };
        if !(total > 0.0 && length.is_finite() && length > 0.0) || parts.len() < 2 {
            return Vec::new();
        }
        let dash: Vec<f32> = parts.iter().map(|v| (v.abs() / total * length) as f32).collect();
        if dash.iter().any(|d| !d.is_finite()) {
            return dash;
        }
        // The pattern is judged as stored: its lengths after the cast to f32.
        let period: f64 = dash.iter().map(|d| f64::from(*d)).sum();
        if period >= map.side * MIN_DASH_PERIOD { dash } else { Vec::new() }
    }

    /// Stroke `segs` with the line attributes.
    fn line(&mut self, segs: Vec<Seg>) {
        let w = self.size(self.st.line_width, self.st.line_spec, self.nominal());
        let line = self.style(self.st.line_type, w, self.st.line_cap, self.st.line_join);
        let c = self.st.rgba(self.st.line_color);
        let region = self.region();
        self.push(Item::Path { segs, fill: None, stroke: Some((c, w as f32)), line, even_odd: true, region, clips: Vec::new() });
    }

    /// The color that the interior style fills with, if it fills.
    fn fill(&mut self) -> Option<[u8; 4]> {
        self.notes.fills_approximated |= matches!(self.st.interior, 2 | 3 | 5 | 6);
        (!matches!(self.st.interior, 0 | 4)).then(|| self.st.rgba(self.st.fill_color))
    }

    /// The stroke of the edge attributes, while edges are visible.
    fn edge_stroke(&self) -> Option<Stroke> {
        let st = &self.st;
        st.edge_visible.then(|| {
            let w = self.size(st.edge_width, st.edge_spec, self.nominal());
            Stroke { paint: (st.rgba(st.edge_color), w as f32), line: self.style(st.edge_type, w, st.edge_cap, st.edge_join) }
        })
    }

    /// The stroke of a hollow interior, which draws its boundary in the fill color.
    fn hollow_stroke(&self) -> Option<Stroke> {
        (self.st.interior == 0).then(|| {
            let w = self.nominal();
            Stroke { paint: (self.st.rgba(self.st.fill_color), w as f32), line: self.style(1, w, Cap::Round, Join::Round) }
        })
    }

    /// Keep `segs` with a fill, a stroke or both.
    fn push_path(&mut self, segs: Vec<Seg>, fill: Option<[u8; 4]>, stroke: Option<Stroke>) {
        if fill.is_none() && stroke.is_none() {
            return;
        }
        let (stroke, line) = stroke.map_or_else(|| (None, LineStyle::default()), |s| (Some(s.paint), s.line));
        let region = self.region();
        self.push(Item::Path { segs, fill, stroke, line, even_odd: true, region, clips: Vec::new() });
    }

    /// Fill `segs` by the interior style and outline `edges` (or `segs`) with the edge
    /// attributes while edges are visible.
    fn area(&mut self, segs: Vec<Seg>, edges: Option<Vec<Seg>>) {
        let fill = self.fill();
        let stroke = self.edge_stroke().or_else(|| self.hollow_stroke());
        match edges {
            Some(edges) if stroke.is_some() => {
                self.push_path(segs, fill, None);
                if edges.len() > 1 {
                    self.push_path(edges, None, stroke);
                }
            }
            _ => self.push_path(segs, fill, stroke),
        }
    }

    /// How far apart two ends of a figure's lines may be and still meet, points.
    fn near(&self) -> f32 {
        self.map.map_or(0.0, |m| (m.side * MEETS) as f32)
    }

    /// The edge that the edge attributes in effect now give to the figure being built. `None` when
    /// their stroke is past the picture's limits, which stops the parse and drops the figure.
    fn own_edge(&mut self) -> Option<Edge> {
        let Some(stroke) = self.edge_stroke() else { return Some(Edge::Hidden) };
        if self.outline.strokes.last() == Some(&stroke) {
            return Some(Edge::Own(self.outline.strokes.len() - 1));
        }
        let bytes = limits::growth(&self.outline.strokes, 1).saturating_add(dash_bytes(&stroke));
        if !self.outline_fits(bytes) {
            self.segment_limit();
            return None;
        }
        Some(self.outline.own(stroke))
    }

    /// Outline the last shape added to the figure, whose boundary starts at `at`, with `edge` where
    /// `flags` say so. Each flag holds from its segment, counted from `at`, up to the next flag's.
    fn flag_edges(&mut self, at: usize, flags: &[(usize, bool)], edge: Edge) {
        if self.figure.is_none() {
            return;
        }
        let growth = limits::growth(&self.outline.runs, flags.len());
        // The flags are still held while the runs are made from them.
        if growth > 0 && !self.outline_fits(growth.saturating_add(std::mem::size_of_val(flags))) {
            self.segment_limit();
            return;
        }
        self.outline.runs.reserve(flags.len());
        for &(from, visible) in flags {
            self.outline.mark(at + from, if visible { edge } else { Edge::Hidden });
        }
    }

    /// Add `segs` to the figure being built (a line going on from where its boundary is with
    /// `join`; a closed shape, with none, after the boundary open before it is closed). The
    /// straight line over a gap has the edge of the CONNECTING EDGE before it, or none. The
    /// figure counts against the segments a picture may keep: past them the parse
    /// stops and the figure is dropped. Does nothing when no figure is being built.
    fn add_to_figure(&mut self, segs: Vec<Seg>, join: bool) {
        if self.figure.is_none() {
            return;
        }
        // A closed shape is a region of its own: the boundary open before it is closed, as
        // NEW REGION closes it.
        let closes = !join && self.figure.as_ref().is_some_and(|f| f.segs.last().is_some_and(|s| !matches!(s, Seg::Close)));
        let more = segs.len() + usize::from(closes);
        // The edge can change at the closing line, after it, and on both sides of each gap.
        let gaps = if join { segs.iter().filter(|s| matches!(s, Seg::Move(..))).count() } else { 0 };
        let runs = 2 * gaps + usize::from(closes) + usize::from(closes || self.outline.last() != Edge::AtEnd);
        let runs_growth = limits::growth(&self.outline.runs, runs);
        let growth = self.figure.as_ref().map_or(0, |f| limits::growth(&f.segs, more)).saturating_add(runs_growth);
        if more > self.remaining_segs() || !self.figure_fits(more, runs_growth) || !self.has_room_for_bytes(growth) {
            self.segment_limit();
            return;
        }
        self.outline.runs.reserve(runs);
        if let Some(fig) = self.figure.as_mut() {
            fig.segs.reserve(more);
        }
        if closes {
            self.new_region();
        }
        let near = self.near();
        let Some(fig) = self.figure.as_mut() else { return };
        let mut joined = join && fig.segs.last().is_some_and(|s| !matches!(s, Seg::Close));
        self.outline.mark(fig.segs.len(), Edge::AtEnd);
        for s in segs {
            match s {
                Seg::Move(x, y) if joined => {
                    let edge = self.outline.gap(fig.segs.last().and_then(end_point), Some((x, y)), near);
                    self.outline.mark(fig.segs.len(), edge);
                    fig.segs.push(Seg::Line(x, y));
                    self.outline.mark(fig.segs.len(), Edge::AtEnd);
                }
                s => fig.segs.push(s),
            }
            // The lines of one element are joined like those of several.
            joined = join;
        }
    }

    /// A closed shape: added to the figure being built, else filled and outlined.
    fn closed(&mut self, path: Path) -> Option<()> {
        let Some(segs) = path.done().ok()? else { return Some(()) };
        if self.figure.is_some() {
            self.add_to_figure(segs, false);
            return Some(());
        }
        self.area(segs, None);
        Some(())
    }

    /// An open line: joined to the figure's boundary being built, else stroked.
    fn open(&mut self, path: Path) -> Option<()> {
        let Some(segs) = path.done().ok()? else { return Some(()) };
        if self.figure.is_some() {
            self.add_to_figure(segs, true);
            return Some(());
        }
        self.line(segs);
        Some(())
    }

    /// Close the region that is open in the figure being built, if one is. The closing line has the
    /// edge of the CONNECTING EDGE before it, or none.
    fn new_region(&mut self) {
        let near = self.near();
        let Some(fig) = self.figure.as_ref().filter(|f| f.segs.last().is_some_and(|s| !matches!(s, Seg::Close))) else { return };
        let start = fig.segs.iter().rev().find(|s| matches!(s, Seg::Move(..))).and_then(end_point);
        let edge = self.outline.gap(fig.segs.last().and_then(end_point), start, near);
        let runs = usize::from(self.outline.last() != edge);
        let runs_growth = limits::growth(&self.outline.runs, runs);
        let growth = limits::growth(&fig.segs, 1).saturating_add(runs_growth);
        // Without a run more, the closing line is counted when the figure becomes an item.
        if (runs_growth > 0 && !self.figure_fits(1, runs_growth)) || (growth > 0 && !self.has_room_for_bytes(growth)) {
            self.segment_limit();
        }
        if let Some(fig) = &mut self.figure {
            self.outline.mark(fig.segs.len(), edge);
            fig.close();
        }
    }

    fn end_figure(&mut self) {
        self.new_region();
        if self.outline.runs.is_empty() {
            // Every segment has the same edge.
            if let Some(fig) = self.figure.take() {
                match fig.done() {
                    Ok(Some(segs)) => self.area(segs, None),
                    Ok(None) => {}
                    Err(()) => self.damaged(),
                }
            }
        } else {
            self.end_outlined_figure();
        }
        self.outline = Outline::default();
    }

    /// Fill the figure being built, and outline the segments that have edges. Consecutive edges that
    /// look the same are one item. The outline counts against the picture's limits beside the
    /// boundary, and past them the parse stops and the figure is dropped.
    fn end_outlined_figure(&mut self) {
        // Edges of polygon sets and connecting edges already have their strokes: one more takes room
        // only when a segment is drawn with it.
        let ends = self.figure.as_ref().is_some_and(|f| self.outline.ends(&f.segs));
        let Some(end) = (if ends { self.own_edge() } else { Some(Edge::Hidden) }) else { return };
        let Some(fig) = self.figure.as_ref() else { return };
        let (mut last, mut items, mut count, mut dashes) = (None, 0usize, 0usize, 0usize);
        let hidden = self.outline.walk(&fig.segs, end, |stroke, _| {
            if last.is_none() || !self.outline.same(last, Some(stroke)) {
                items += 1;
                dashes = dashes.saturating_add(self.outline.strokes.get(stroke).map_or(0, dash_bytes));
            }
            count += 1;
            last = Some(stroke);
        });
        let whole = !hidden && items <= 1;
        let mut edges = Vec::new();
        if !whole {
            // The item with the fill or the hollow boundary comes first.
            let first = match self.st.interior {
                0 => hidden,
                interior => interior != 4,
            };
            // Each item has a clip rectangle, a copy of its dashes and, until it is kept, an entry in `edges`.
            // The item that comes first is within `ITEM_RESERVE`. The dashes of a hollow boundary, at
            // most `MAX_DASHES`, are within the rest of it and the lists of the outline, which end here.
            let item = std::mem::size_of::<Item>() + std::mem::size_of::<[f32; 4]>() + std::mem::size_of::<(usize, Vec<Seg>)>();
            let bytes = limits::bytes_of::<Seg>(count).saturating_add(items.saturating_mul(item)).saturating_add(dashes);
            let kept = self.pic.items.len().saturating_add(items).saturating_add(usize::from(first));
            if count > self.remaining_segs() || kept > limits::count(MAX_ITEMS) || !self.outline_fits(bytes) {
                self.segment_limit();
                return;
            }
            edges = self.outline.edges(&fig.segs, end, items);
        }
        let Some(Ok(Some(segs))) = self.figure.take().map(Path::done) else { return };
        let strokes = std::mem::take(&mut self.outline).strokes;
        let fill = self.fill();
        if whole {
            // The boundary is its own outline.
            return self.push_path(segs, fill, last.and_then(|at| strokes.get(at)).cloned());
        }
        let interior = if hidden { self.hollow_stroke() } else { None };
        self.push_path(segs, fill, interior);
        for (at, segs) in edges {
            self.push_path(segs, None, strokes.get(at).cloned());
        }
    }

    /// Play one primitive. One whose parameters are cut short or don't describe a shape is left
    /// out and counted in [`CgmNotes::damaged_elements`]. `pads` are the element's
    /// [`Element::pads`].
    fn primitive(&mut self, id: u8, params: &[u8], pads: &[usize]) {
        if self.map.is_none() {
            return;
        }
        if id != 6 {
            self.flush_text();
            // Text past a limit ends the picture before this primitive.
            if self.pic.truncated {
                return;
            }
        }
        // A primitive stopped by a limit is reported by the truncation, not as damage.
        if self.draw(id, params, pads).is_none() && !self.pic.truncated {
            self.damaged();
        }
    }

    fn draw(&mut self, id: u8, params: &[u8], pads: &[usize]) -> Option<()> {
        let map = self.map?;
        // The state's collections are shared, so the copy is cheap.
        let st = self.st.clone();
        let mut p = Params::new(params);
        let budget = self.remaining_segs();
        // Decode at most the points whose segments fit, before allocating paths. Curves use
        // three control points per cubic; polygons also need their closing segment.
        let points = |player: &mut Self, p: &mut Params, min: usize, limit: usize| {
            let mut v = Vec::new();
            while p.left() > 0 {
                // The path made of the points grows as this list does. A polygon's has one segment more,
                // and that of curves takes less than their points.
                let grown = limits::grown(&v, 1 + usize::from(id == 7));
                let room = if id == 26 { limits::bytes_of::<[f64; 2]>(grown) } else { limits::bytes_of::<Seg>(grown) };
                if v.len() >= limit || !player.has_room_for_bytes(room) {
                    player.segment_limit();
                    return None;
                }
                v.push(map.pt(p.point(&st)?));
            }
            (v.len() >= min).then_some(v)
        };
        match id {
            // POLYLINE, POLYGON
            1 | 7 => {
                let mut path = Path::default();
                // A polygon also keeps its closing segment.
                let (min, limit) = if id == 7 { (3, budget.saturating_sub(1)) } else { (2, budget) };
                for (i, q) in points(self, &mut p, min, limit)?.into_iter().enumerate() {
                    if i == 0 { path.move_to(q) } else { path.line_to(q) }
                }
                if id == 7 {
                    path.close();
                    self.closed(path)?;
                } else {
                    self.open(path)?;
                }
            }
            // DISJOINT POLYLINE
            2 => {
                let pts = points(self, &mut p, 2, budget)?;
                if pts.len() % 2 != 0 {
                    return None;
                }
                let mut path = Path::default();
                for [a, b] in pts.as_chunks::<2>().0 {
                    path.move_to(*a);
                    path.line_to(*b);
                }
                self.open(path)?;
            }
            // POLYMARKER
            3 => {
                let mut damaged = false;
                for q in points(self, &mut p, 1, budget)? {
                    damaged |= self.marker(q).is_none();
                    if self.pic.truncated {
                        break;
                    }
                }
                if damaged {
                    return None;
                }
            }
            // TEXT, RESTRICTED TEXT, APPEND TEXT
            4..=6 => self.text(id, &mut p, &st)?,
            8 => self.polygon_set(&mut p, &st, map)?,
            9 => self.cell_array(&mut p, &st, map, pads)?,
            // RECTANGLE
            11 => {
                let (a, b) = (p.point(&st)?, p.point(&st)?);
                let mut path = Path::default();
                path.move_to(map.pt(a));
                path.line_to(map.pt([b[0], a[1]]));
                path.line_to(map.pt(b));
                path.line_to(map.pt([a[0], b[1]]));
                path.close();
                self.closed(path)?;
            }
            // CIRCLE
            12 => {
                let (c, r) = (p.point(&st)?, p.vdc(&st)?);
                let mut path = Path::default();
                ellipse(&mut path, map, c, [r, 0.0], [0.0, r], 0.0, TAU);
                path.close();
                self.closed(path)?;
            }
            13..=20 => self.arc(id, &mut p, &st, map)?,
            // POLYBEZIER
            26 => {
                let continuous = p.ix(&st)? == 2;
                let limit = if continuous { budget.saturating_sub(1) * 3 + usize::from(budget > 0) } else { budget / 2 * 4 };
                let pts = points(self, &mut p, 4, limit)?;
                // Continuous: a start and 3 points a curve; otherwise 4 points a curve.
                if (if continuous { (pts.len() - 1) % 3 } else { pts.len() % 4 }) != 0 {
                    return None;
                }
                let mut path = Path::default();
                if continuous {
                    if let Some(first) = pts.first() {
                        path.move_to(*first);
                    }
                    for [a, b, c] in pts.get(1..).unwrap_or_default().as_chunks::<3>().0 {
                        path.cubic(*a, *b, *c);
                    }
                } else {
                    for [s, a, b, c] in pts.as_chunks::<4>().0 {
                        path.move_to(*s);
                        path.cubic(*a, *b, *c);
                    }
                }
                self.open(path)?;
            }
            // CONNECTING EDGE, after a line of a figure
            21 if self.figure.as_ref().is_some_and(|f| f.segs.last().is_some_and(|s| !matches!(s, Seg::Close))) => {
                self.outline.link = Some(self.own_edge()?);
            }
            // GDP, other connecting edges, hyperbolic and parabolic arcs, B-splines, symbols and tiles.
            10 | 21..=25 | 27..=29 => self.pic.skipped_records += 1,
            _ => {}
        }
        Some(())
    }

    /// The circular and elliptical arcs and the ellipse (elements 13 to 20).
    fn arc(&mut self, id: u8, p: &mut Params, st: &State, map: Map) -> Option<()> {
        match id {
            // CIRCULAR ARC 3 POINT (CLOSE)
            13 | 14 => {
                let (a, m, b) = (p.point(st)?, p.point(st)?, p.point(st)?);
                let close = if id == 14 { Some(p.e()?) } else { None };
                let mut path = Path::default();
                let center = match through(a, m, b) {
                    Some((c, r, t0, t1)) => {
                        ellipse(&mut path, map, c, [r, 0.0], [0.0, r], t0, t1);
                        Some(c)
                    }
                    None => {
                        path.move_to(map.pt(a));
                        path.line_to(map.pt(b));
                        None
                    }
                };
                self.arc_done(path, close, map, center, a == b)?;
            }
            // CIRCULAR ARC CENTRE (CLOSE), CIRCULAR ARC CENTRE REVERSED
            15 | 16 | 20 => {
                let (c, d0, d1, r) = (p.point(st)?, p.point(st)?, p.point(st)?, p.vdc(st)?);
                let close = if id == 16 { Some(p.e()?) } else { None };
                let (t0, t1) = (d0[1].atan2(d0[0]), d1[1].atan2(d1[0]));
                // Counterclockwise from the start vector to the end vector (clockwise when
                // reversed); the same vector twice is the whole circle.
                let t1 = if id == 20 { t0 - (t0 - t1).rem_euclid(TAU) } else { t0 + (t1 - t0).rem_euclid(TAU) };
                let whole = t1 == t0;
                let t1 = if whole { t0 + if id == 20 { -TAU } else { TAU } } else { t1 };
                let mut path = Path::default();
                ellipse(&mut path, map, c, [r, 0.0], [0.0, r], t0, t1);
                self.arc_done(path, close, map, Some(c), whole)?;
            }
            // ELLIPSE
            17 => {
                let (c, a, b) = (p.point(st)?, p.point(st)?, p.point(st)?);
                let mut path = Path::default();
                ellipse(&mut path, map, c, sub(a, c), sub(b, c), 0.0, TAU);
                path.close();
                self.closed(path)?;
            }
            // ELLIPTICAL ARC (CLOSE)
            _ => {
                let (c, a, b) = (p.point(st)?, p.point(st)?, p.point(st)?);
                let (d0, d1) = (p.point(st)?, p.point(st)?);
                let close = if id == 19 { Some(p.e()?) } else { None };
                let (u, v) = (sub(a, c), sub(b, c));
                let (t0, t1) = (param(u, v, d0)?, param(u, v, d1)?);
                let t1 = t0 + (t1 - t0).rem_euclid(TAU);
                let whole = t1 == t0;
                let t1 = if whole { t0 + TAU } else { t1 };
                let mut path = Path::default();
                ellipse(&mut path, map, c, u, v, t0, t1);
                self.arc_done(path, close, map, Some(c), whole)?;
            }
        }
        Some(())
    }

    /// POLYGON SET: points with edge flags. A flag gives the edge from its point: to the next
    /// point (0 hidden, 1 visible), or back to the first point of its polygon, which then ends (2
    /// hidden, 3 visible).
    fn polygon_set(&mut self, p: &mut Params, st: &State, map: Map) -> Option<()> {
        let budget = self.remaining_segs();
        let draw_edges = (self.st.edge_visible || self.st.interior == 0) && self.figure.is_none();
        let mut fill = Path::default();
        let mut edges = Path::default();
        let mut start: Option<[f64; 2]> = None;
        let mut prev: Option<([f64; 2], i64)> = None;
        let mut edge_open = false;
        let mut all_visible = true;
        // Where this polygon's edges start in `edges`, and where its first run of visible edges
        // ends when that run starts at its first point.
        let mut contour_at = 0usize;
        let mut first_run: Option<usize> = None;
        let mut starts_visible = false;
        // In a figure, where the edges change between visible and hidden: the segment that follows
        // each point has the point's flag.
        let flagged = self.st.edge_visible && self.figure.is_some();
        let mut flags: Vec<(usize, bool)> = Vec::new();
        while p.left() > 0 {
            // Reserve this point, any preceding closure, and the final closing edge before
            // decoding the next record, even if its coordinates or flag are damaged.
            let closing = usize::from(matches!(prev, Some((_, 2 | 3))));
            let edge = if draw_edges && matches!(prev, Some((_, 1 | 3))) { 1 + usize::from(!edge_open) } else { 0 };
            let needed = fill.segs.len() + edges.segs.len() + 2 + closing + edge;
            if needed > budget {
                self.segment_limit();
                return None;
            }
            let (pt, flag) = (p.point(st)?, p.e()?);
            let connected = matches!(prev, Some((_, 1))) && draw_edges;
            let last_edge = if draw_edges && matches!(flag, 1 | 3) { 1 + usize::from(!connected) } else { 0 };
            let room = limits::grown(&fill.segs, 2 + closing).saturating_add(limits::grown(&edges.segs, edge + last_edge));
            let turns = flagged && flags.last().is_none_or(|f| f.1 != matches!(flag, 1 | 3));
            let flag_room = limits::bytes_of::<(usize, bool)>(limits::grown(&flags, usize::from(turns))).div_ceil(std::mem::size_of::<Seg>());
            if needed + last_edge > budget || !self.has_room(room.saturating_add(flag_room)) {
                self.segment_limit();
                return None;
            }
            let q = map.pt(pt);
            match prev {
                Some((a, f @ (2 | 3))) => {
                    if draw_edges && f == 3 {
                        if !edge_open {
                            edges.move_to(a);
                        }
                        if all_visible {
                            edges.close();
                        } else {
                            edges.line_to(start.unwrap_or(a));
                            join_first_run(&mut edges, contour_at, first_run.filter(|_| starts_visible));
                        }
                    }
                    fill.close();
                    start = None;
                    edge_open = false;
                    all_visible = true;
                }
                Some((a, 1)) if draw_edges => {
                    if !edge_open {
                        edges.move_to(a);
                    }
                    edges.line_to(q);
                    edge_open = true;
                }
                Some(_) => {
                    if starts_visible && first_run.is_none() {
                        first_run = Some(edges.segs.len());
                    }
                    edge_open = false;
                    all_visible = false;
                }
                _ => {}
            }
            if start.is_none() {
                fill.move_to(q);
                start = Some(q);
                contour_at = edges.segs.len();
                first_run = None;
                starts_visible = draw_edges && flag == 1;
            } else {
                fill.line_to(q);
            }
            if turns {
                flags.push((fill.segs.len(), matches!(flag, 1 | 3)));
            }
            prev = Some((q, flag));
        }
        if let (Some((a, flag)), Some(s)) = (prev, start) {
            if draw_edges && (flag == 1 || flag == 3) {
                if !edge_open {
                    edges.move_to(a);
                }
                if all_visible {
                    edges.close();
                } else {
                    edges.line_to(s);
                    join_first_run(&mut edges, contour_at, first_run.filter(|_| starts_visible));
                }
            }
            fill.close();
        }
        let Some(segs) = fill.done().ok()? else { return Some(()) };
        let edges = edges.done().ok()?.unwrap_or_default();
        if self.figure.is_none() {
            self.area(segs, Some(edges));
            return Some(());
        }
        // Without a visible edge the set needs no stroke.
        let edge = if flags.iter().any(|f| f.1) { self.own_edge()? } else { Edge::Hidden };
        let len = segs.len();
        self.add_to_figure(segs, false);
        let at = self.figure.as_ref().map_or(0, |f| f.segs.len().saturating_sub(len));
        self.flag_edges(at, if flagged { &flags } else { &[(0, false)] }, edge);
        Some(())
    }

    /// An arc drawn, `whole` when it ends where it starts: closed as a pie (`0`, through `center`)
    /// or a chord (any other), or left open.
    fn arc_done(&mut self, mut path: Path, close: Option<i64>, map: Map, center: Option<[f64; 2]>, whole: bool) -> Option<()> {
        let Some(close) = close else { return self.open(path) };
        if let (0, Some(c)) = (close, center) {
            match path.segs.first() {
                // A whole circle's pie has one radius: a line of its own, so that it is not
                // outlined on the way in and again on the way out.
                Some(&Seg::Move(x, y)) if whole => {
                    let mut pie = Path { bad: path.bad, ..Path::default() };
                    pie.move_to(map.pt(c));
                    pie.push(Some(Seg::Line(x, y)));
                    pie.segs.append(&mut path.segs);
                    path = pie;
                }
                _ => path.line_to(map.pt(c)),
            }
        }
        path.close();
        self.closed(path)
    }

    fn marker(&mut self, q: [f64; 2]) -> Option<()> {
        let map = self.map?;
        let r = self.size(self.st.marker_size, self.st.marker_spec, map.side / 100.0) / 2.0;
        let c = self.st.rgba(self.st.marker_color);
        let w = self.nominal() as f32;
        let mut path = Path::default();
        let kind = self.st.marker_type;
        let circle = |path: &mut Path, r: f64| {
            arc(path, q, [r, 0.0], [0.0, r], 0.0, TAU);
            path.close();
        };
        let (fill, stroke) = match kind {
            // A dot.
            1 => {
                circle(&mut path, r / 4.0);
                (Some(c), None)
            }
            // A circle.
            4 => {
                circle(&mut path, r);
                (None, Some((c, w)))
            }
            // A plus (2 and types the reader doesn't know, which are noted), an asterisk (3) or a
            // cross (5).
            _ => {
                self.notes.marker_types |= !matches!(kind, 2 | 3 | 5);
                if kind != 5 {
                    path.move_to([q[0] - r, q[1]]);
                    path.line_to([q[0] + r, q[1]]);
                    path.move_to([q[0], q[1] - r]);
                    path.line_to([q[0], q[1] + r]);
                }
                if matches!(kind, 3 | 5) {
                    let d = r * std::f64::consts::FRAC_1_SQRT_2;
                    path.move_to([q[0] - d, q[1] - d]);
                    path.line_to([q[0] + d, q[1] + d]);
                    path.move_to([q[0] - d, q[1] + d]);
                    path.line_to([q[0] + d, q[1] - d]);
                }
                (None, Some((c, w)))
            }
        };
        let region = self.region();
        if let Some(segs) = path.done().ok()? {
            self.push(Item::Path { segs, fill, stroke, line: LineStyle::default(), even_odd: true, region, clips: Vec::new() });
        }
        Some(())
    }

    /// TEXT (4), RESTRICTED TEXT (5) or APPEND TEXT (6). Appended text without text before it
    /// is left out.
    fn text(&mut self, id: u8, p: &mut Params, st: &State) -> Option<()> {
        let at = match id {
            4 => Some(p.point(st)?),
            5 => {
                // The restricting box is not applied.
                let _ = (p.vdc(st)?, p.vdc(st)?);
                self.notes.restricted_text = true;
                Some(p.point(st)?)
            }
            _ => None,
        };
        let last = p.e()?;
        // Its string is not decoded, and so adds no note, when there is no text to append it to.
        if id == 6 && self.text.is_none() {
            return None;
        }
        let s = p.text(&mut self.notes, st.encoding())?;
        match at {
            Some(at) => {
                self.flush_text();
                self.text = Some(self.pending_text(at, s, st));
            }
            None => {
                let t = self.text.as_mut()?;
                // The text is one run in the attributes it began with.
                self.notes.append_attributes |= t.color != st.text_color
                    || t.font != st.font
                    || t.char_height != st.char_height
                    || t.expansion != st.expansion
                    || t.spacing != st.spacing
                    || t.path != st.text_path
                    || t.align != st.align
                    || t.up != st.up
                    || t.base != st.base;
                let room = MAX_CHARS.saturating_sub(t.chars);
                let mut added = s.chars();
                for c in added.by_ref().take(room) {
                    t.text.push(c);
                    t.chars += 1;
                }
                self.notes.text_cut |= added.next().is_some();
            }
        }
        if last == 1 {
            self.flush_text();
        }
        Some(())
    }

    fn flush_text(&mut self) {
        let Some(t) = self.text.take() else { return };
        let Some(map) = self.map else { return };
        if t.text.trim().is_empty() {
            return;
        }
        if t.path != 0 {
            self.notes.text_path = true;
        }
        if t.spacing != 0.0 {
            self.notes.character_spacing = true;
        }
        let len = |v: [f64; 2]| v[0].hypot(v[1]);
        // An expansion of 0, or a width too small for a number, maps the text to a line, and a width
        // too large for one cannot be drawn.
        let width = char_width(t.base, t.up, t.expansion);
        if !width.is_finite() || width == 0.0 {
            self.damaged();
            return;
        }
        // The lengths of the vectors are in the width, and both axes have the scale `k`. So a
        // direction in points takes only the signs of the axes, which no length or extent puts out
        // of range.
        let direction = |v: [f64; 2]| {
            let ([x, y], _) = unit(v);
            [x * map.sx.signum(), y * map.sy.signum()]
        };
        let (base, up) = (direction(t.base), direction(t.up));
        let (bl, ul) = (len(base), len(up));
        let height = t.char_height.map_or(map.side / 100.0, |h| h.abs() * map.k);
        // Text space: x along the base vector, y down against the up vector, in points.
        let (bx, by) = (base[0] / bl * width, base[1] / bl * width);
        let (dx, dy) = (-up[0] / ul, -up[1] / ul);
        // Continuous alignment (4 horizontally, 6 vertically) is drawn as left and baseline.
        self.notes.text_alignment |= t.align.0 == 4 || t.align.1 == 6;
        let h_align = match t.align.0 {
            2 => HAlign::Center,
            3 => HAlign::Right,
            _ => HAlign::Left,
        };
        // Cap and half are put on the baseline, that far below the reference point.
        let (v_align, drop) = match t.align.1 {
            1 => (VAlign::Top, 0.0),
            2 => (VAlign::Baseline, height),
            3 => (VAlign::Baseline, height / 2.0),
            5 => (VAlign::Bottom, 0.0),
            _ => (VAlign::Baseline, 0.0),
        };
        let at = map.pt(t.at);
        let transform = [bx, by, dx, dy, at[0] + dx * drop, at[1] + dy * drop];
        // Parallel up and base vectors map the text to a line. A run dropped for that is decided
        // before `font` scans its name, which costs time a dropped run would otherwise spend
        // without touching any budget.
        let parallel = parallel(t.base, t.up);
        let finite = transform.iter().all(|v| v.is_finite()) && height.is_finite();
        if !finite || height <= 0.0 || parallel {
            self.damaged();
            return;
        }
        let font = self.font(&t.name, height / CAP_HEIGHT);
        if !font.height.is_finite() {
            self.damaged();
            return;
        }
        let color = t.rgba;
        self.push(Item::Text(Box::new(Text {
            transform,
            text: t.text,
            dx: Vec::new(),
            font,
            color,
            background: None,
            h_align,
            v_align,
            clip: None,
            region: t.region,
            clips: Vec::new(),
        })));
    }

    /// CELL ARRAY. One past the item, cell, side or byte limits, with a representation mode or a
    /// local precision the reader doesn't know, a run-length one that decodes to more than its
    /// share of the file, or whose cells can't be read, is counted in `dropped_images`;
    /// one without its parameters is `None`. The first row starts on a word of the file: `pads`
    /// (the element's [`Element::pads`]) turn an offset in the joined parameters into one there.
    fn cell_array(&mut self, p: &mut Params, st: &State, map: Map, pads: &[usize]) -> Option<()> {
        let (pp, qq, rr) = (p.point(st)?, p.point(st)?, p.point(st)?);
        let (nx, ny, local, mode) = (p.i(st)?, p.i(st)?, p.i(st)?, p.e()?);
        let (nx, ny) = (u32::try_from(nx).ok()?, u32::try_from(ny).ok()?);
        if nx == 0 || ny == 0 {
            return None;
        }
        let n = u64::from(nx) * u64::from(ny);
        // A side past the one renderers draw is left out before it is decoded.
        if n > MAX_CELLS || nx > MAX_BITMAP_SIDE || ny > MAX_BITMAP_SIDE || self.kept.saturating_add(n as usize * 4) > limits::count(MAX_BYTES) {
            self.pic.dropped_images += 1;
            return Some(());
        }
        // A picture already at its item limit keeps no more bitmaps: the array is not decoded.
        if self.pic.items.len() >= limits::count(MAX_ITEMS) {
            self.pic.dropped_images += 1;
            self.cut(TruncationReason::OpcodeLimitExceeded);
            return Some(());
        }
        let comps: usize = if st.direct { st.comps() } else { 1 };
        let bits = match local {
            0 if st.direct => u32::from(st.color),
            0 => u32::from(st.color_index),
            b @ (1 | 2 | 4 | 8 | 16 | 24 | 32) => b as u32,
            _ => {
                self.pic.dropped_images += 1;
                return Some(());
            }
        };
        // Mode 0 is run-length and 1 packed; any other is no encoding the reader knows.
        if !matches!(mode, 0 | 1) {
            self.pic.dropped_images += 1;
            return Some(());
        }
        // Run-length rows can decode to far more than their bytes. Past a share of the file's
        // size the array is dropped, and every array that is decoded counts, so a file of many
        // small arrays that end early can't keep the reader writing either.
        if mode != 1 {
            let allowed = RUN_LENGTH_BASE.saturating_add(RUN_LENGTH_PER_INPUT_BYTE.saturating_mul(self.input_len));
            let total = self.run_length.saturating_add(n as usize * 4);
            if total > allowed {
                self.pic.dropped_images += 1;
                return Some(());
            }
            self.run_length = total;
        }
        // The pad bytes left out before the rows count toward the word boundary.
        let in_file = p.at + pads.iter().filter(|&&o| o <= p.at).count();
        if in_file % 2 == 1 {
            p.at += 1;
        }
        let data = p.rest();
        if mode == 1 {
            // Rows start on words. The last row only needs its cell bytes.
            let row = nx as usize * comps * bits as usize;
            let need = (ny as usize - 1) * row.div_ceil(16) * 2 + row.div_ceil(8);
            if data.len() < need {
                self.pic.dropped_images += 1;
                return Some(());
            }
        }
        if !self.has_room_for_bytes(n as usize * 4) {
            self.cut(TruncationReason::OpcodeLimitExceeded);
            return Some(());
        }
        let Some(rgba_px) = cells(data, st, nx, ny, comps, bits, mode == 1) else {
            self.pic.dropped_images += 1;
            return Some(());
        };
        // P is the corner of the first cell, Q the opposite one and R the end of the first row.
        let (a, q, r) = (map.pt(pp), map.pt(qq), map.pt(rr));
        let transform = [r[0] - a[0], r[1] - a[1], q[0] - r[0], q[1] - r[1], a[0], a[1]];
        let xs = [a[0], q[0], r[0], a[0] + q[0] - r[0]];
        let ys = [a[1], q[1], r[1], a[1] + q[1] - r[1]];
        let (x0, x1) = (xs.iter().copied().fold(f64::INFINITY, f64::min), xs.iter().copied().fold(f64::NEG_INFINITY, f64::max));
        let (y0, y1) = (ys.iter().copied().fold(f64::INFINITY, f64::min), ys.iter().copied().fold(f64::NEG_INFINITY, f64::max));
        let rect = [x0 as f32, y0 as f32, (x1 - x0) as f32, (y1 - y0) as f32];
        if !transform.iter().all(|v| v.is_finite()) || !rect.iter().all(|v| v.is_finite()) {
            return None;
        }
        let region = self.region();
        // A bitmap the picture's limits refuse is not read either.
        if !self.push(Item::Bitmap { rect, transform, width: nx, height: ny, rgba: rgba_px, region, clips: Vec::new() }) {
            self.pic.dropped_images += 1;
        }
        Some(())
    }
}

/// A cell array's cells as RGBA rows: `nx` × `ny` cells of `comps` components of `bits` each,
/// packed or run-length encoded (each run a count at the integer precision and one cell), each
/// row starting on a 16-bit word. Cells of the transparent cell color are transparent
/// black. `None` when the data ends early.
fn cells(data: &[u8], st: &State, nx: u32, ny: u32, comps: usize, bits: u32, packed: bool) -> Option<Vec<u8>> {
    let mut b = Bits { b: data, at: 0 };
    // Run-length rows can hold far more cells than their bytes: the vector grows as they are read.
    let mut out = Vec::with_capacity(((nx as usize) * (ny as usize) * 4).min(data.len().saturating_mul(32)));
    let cell = |b: &mut Bits| -> Option<[u8; 4]> {
        let mut v = [0.0; 4];
        for c in v.iter_mut().take(comps) {
            *c = b.take(bits)? as f64;
        }
        if st.transparent_cell.is_some_and(|t| t.matches(st, v, bits)) {
            return Some([0; 4]);
        }
        Some(if st.direct { to_rgba(st, v, bits as u8) } else { st.rgba(Color::Index(v[0] as u32)) })
    };
    for _ in 0..ny {
        let mut x = 0u32;
        while x < nx {
            let count = if packed { 1 } else { b.take(u32::from(st.int))?.clamp(1, u64::from(nx - x)) as u32 };
            let c = cell(&mut b)?;
            for _ in 0..count {
                out.extend_from_slice(&c);
            }
            x += count;
        }
        b.align(16);
    }
    Some(out)
}

/// Bits read from the most significant one down.
struct Bits<'a> {
    b: &'a [u8],
    at: usize,
}

impl Bits<'_> {
    fn take(&mut self, n: u32) -> Option<u64> {
        let mut v = 0u64;
        for _ in 0..n {
            let byte = *self.b.get(self.at / 8)?;
            v = (v << 1) | u64::from((byte >> (7 - self.at % 8)) & 1);
            self.at += 1;
        }
        Some(v)
    }

    fn align(&mut self, n: usize) {
        self.at = self.at.div_ceil(n) * n;
    }
}

/// An ellipse `c + u·cos t + v·sin t` (VDC) for `t` from `t0` to `t1`, drawn in points.
fn ellipse(path: &mut Path, map: Map, c: [f64; 2], u: [f64; 2], v: [f64; 2], t0: f64, t1: f64) {
    arc(path, map.pt(c), map.dir(u), map.dir(v), t0, t1);
}

fn sub(a: [f64; 2], b: [f64; 2]) -> [f64; 2] {
    [a[0] - b[0], a[1] - b[1]]
}

/// The angle `t` at which the ellipse `u·cos t + v·sin t` points along `d`.
fn param(u: [f64; 2], v: [f64; 2], d: [f64; 2]) -> Option<f64> {
    let det = u[0] * v[1] - u[1] * v[0];
    if det == 0.0 || !det.is_finite() {
        return None;
    }
    let a = (d[0] * v[1] - d[1] * v[0]) / det;
    let b = (u[0] * d[1] - u[1] * d[0]) / det;
    let t = b.atan2(a);
    t.is_finite().then_some(t)
}

/// The circle from `a` through `m` to `b`: its center, radius and the angles from `a` to `b`
/// going through `m`. An arc that ends where it starts is the whole circle whose diameter runs
/// from there to `m`. `None` when the points lie on a line.
fn through(a: [f64; 2], m: [f64; 2], b: [f64; 2]) -> Option<([f64; 2], f64, f64, f64)> {
    if a == b && a != m {
        let half = [a[0] / 2.0 - m[0] / 2.0, a[1] / 2.0 - m[1] / 2.0];
        let (r, t0) = (half[0].hypot(half[1]), half[1].atan2(half[0]));
        return r.is_finite().then_some(([m[0] + half[0], m[1] + half[1]], r, t0, t0 + TAU));
    }
    let d = 2.0 * (a[0] * (m[1] - b[1]) + m[0] * (b[1] - a[1]) + b[0] * (a[1] - m[1]));
    if d == 0.0 || !d.is_finite() {
        return None;
    }
    let sq = |p: [f64; 2]| p[0] * p[0] + p[1] * p[1];
    let cx = (sq(a) * (m[1] - b[1]) + sq(m) * (b[1] - a[1]) + sq(b) * (a[1] - m[1])) / d;
    let cy = (sq(a) * (b[0] - m[0]) + sq(m) * (a[0] - b[0]) + sq(b) * (m[0] - a[0])) / d;
    let r = (a[0] - cx).hypot(a[1] - cy);
    let angle = |p: [f64; 2]| (p[1] - cy).atan2(p[0] - cx);
    let (t0, tm, tb) = (angle(a), angle(m), angle(b));
    let ccw = |t: f64| (t - t0).rem_euclid(TAU);
    let t1 = if ccw(tm) <= ccw(tb) { t0 + ccw(tb) } else { t0 - (TAU - ccw(tb)) };
    (r.is_finite() && t1.is_finite()).then_some(([cx, cy], r, t0, t1))
}

/// Two points: `[x1, y1, x2, y2]`.
fn rect(st: &State, p: &mut Params) -> Option<[f64; 4]> {
    let (a, b) = (p.point(st)?, p.point(st)?);
    Some([a[0], a[1], b[0], b[1]])
}

/// The encoding of the strings that are not drawn. The first one, BEGIN METAFILE's, starts with
/// ESC 2/5 2/15 4/9 when they are UTF-8 and ESC 2/5 2/15 4/12 when they are UTF-16; they are ISO
/// 8859-1 otherwise.
fn string_encoding(begin_metafile: &[u8]) -> Encoding {
    match Params::new(begin_metafile).raw_string(4).as_deref() {
        Some([0x1B, 0x25, 0x2F, 0x49]) => Encoding::Utf8,
        Some([0x1B, 0x25, 0x2F, 0x4C]) => Encoding::Utf16,
        _ => Encoding::Latin1,
    }
}

/// FONT LIST: its first 256 names. The flag is false when a name is cut short; the names before
/// it are kept.
fn font_list(p: &mut Params, notes: &mut CgmNotes, encoding: Encoding) -> (Vec<String>, bool) {
    let mut fonts = Vec::new();
    while p.left() > 0 {
        if fonts.len() == MAX_FONTS {
            notes.fonts_cut = true;
            break;
        }
        let Some(name) = p.string(notes, encoding) else {
            return (fonts, false);
        };
        fonts.push(name);
    }
    (fonts, true)
}

/// CHARACTER SET LIST: each entry is a set type and its designation, type 4 a complete code.
/// The list keeps its first 256 entries. The flag is false when an entry is cut short; the
/// entries before it are kept.
fn char_set_list(p: &mut Params) -> (Vec<Encoding>, bool) {
    let mut sets = Vec::new();
    while p.left() > 0 && sets.len() < MAX_FONTS {
        let Some((kind, designation)) = p.e().zip(p.raw_string(usize::MAX)) else {
            return (sets, false);
        };
        sets.push(match (kind, designation.as_slice()) {
            (0, [0x42]) => Encoding::Ascii,
            (1, [0x41]) => Encoding::Latin1,
            (4, [.., 0x2F, 0x49]) => Encoding::Utf8,
            (4, [.., 0x2F, 0x4C]) => Encoding::Utf16,
            _ => Encoding::Unsupported,
        });
    }
    (sets, true)
}

/// COLOUR VALUE EXTENT: the black and the white of each component.
fn color_extent(st: &State, p: &mut Params) -> Option<([f64; 4], [f64; 4])> {
    let n = st.comps();
    let (mut lo, mut hi) = ([0.0; 4], [0.0; 4]);
    for c in lo.iter_mut().take(n) {
        *c = p.uint(st.color)? as f64;
    }
    for c in hi.iter_mut().take(n) {
        *c = p.uint(st.color)? as f64;
    }
    Some((lo, hi))
}

/// Read a LINE AND EDGE TYPE DEFINITION into `st`. `None` when it is cut short.
fn define_line_type(st: &mut State, p: &mut Params) -> Option<()> {
    let kind = p.ix(st)?;
    let repeat = p.size(st, st.line_spec)?;
    let mut parts = Vec::new();
    let mut whole = true;
    while p.left() > 0 && parts.len() < MAX_DASHES {
        let Some(part) = p.i(st) else {
            whole = false;
            break;
        };
        parts.push(part as f64);
    }
    // A cut-short definition replaces the old one only when what it keeps makes a pattern.
    let usable = parts.len() >= 2 && parts.iter().any(|v| *v != 0.0) && repeat > 0.0;
    if (whole || usable) && (st.dashes.len() < MAX_LINE_TYPES || st.dashes.contains_key(&kind)) {
        Arc::make_mut(&mut st.dashes).insert(kind, Dashes { repeat, spec: st.line_spec, parts });
    }
    whole.then_some(())
}

/// The color a TRANSPARENT CELL COLOUR element makes clear, or `Some(None)` when it turns that off.
/// `None` when its parameters are cut short or out of range.
fn transparent_cell(st: &State, p: &mut Params) -> Option<Option<TransparentCell>> {
    let on = match p.e()? {
        0 => false,
        1 => true,
        _ => return None,
    };
    let color = if st.direct {
        TransparentCell::Direct(p.components(st, st.color)?, st.color)
    } else {
        TransparentCell::Index(p.uint(st.color_index)? as u32)
    };
    Some(on.then_some(color))
}

/// Apply one attribute element (class 5) to `st`.
fn attribute(st: &mut State, id: u8, p: &mut Params) -> Option<()> {
    match id {
        2 => st.line_type = p.ix(st)?,
        3 => st.line_width = Some(p.size(st, st.line_spec)?),
        4 => st.line_color = p.co(st)?,
        6 => st.marker_type = p.ix(st)?,
        7 => st.marker_size = Some(p.size(st, st.marker_spec)?),
        8 => st.marker_color = p.co(st)?,
        10 => st.font = p.ix(st)?,
        12 => st.expansion = p.r(st)?,
        13 => st.spacing = p.r(st)?,
        14 => st.text_color = p.co(st)?,
        15 => st.char_height = Some(p.vdc(st)?),
        19 => st.char_set = p.ix(st)?,
        20 => st.alt_char_set = p.ix(st)?,
        16 => (st.up, st.base) = (p.point(st)?, p.point(st)?),
        17 => st.text_path = p.e()?,
        18 => st.align = (p.e()?, p.e()?),
        22 => st.interior = p.e()?,
        23 => st.fill_color = p.co(st)?,
        27 => st.edge_type = p.ix(st)?,
        28 => st.edge_width = Some(p.size(st, st.edge_spec)?),
        29 => st.edge_color = p.co(st)?,
        30 => st.edge_visible = p.e()? == 1,
        34 => {
            let mut i = p.uint(st.color_index)? as u32;
            while p.left() > 0 && (st.table.len() < MAX_TABLE || st.table.contains_key(&i)) {
                // The colors before a cut-short entry are kept.
                let c = p.cd(st, st.color)?;
                Arc::make_mut(&mut st.table).insert(i, c);
                match i.checked_add(1) {
                    Some(next) => i = next,
                    // The colors past the last index are out of range.
                    None if p.left() > 0 => return None,
                    None => {}
                }
            }
        }
        37 => st.line_cap = cap(p.ix(st)?),
        38 => st.line_join = join(p.ix(st)?),
        44 => st.edge_cap = cap(p.ix(st)?),
        45 => st.edge_join = join(p.ix(st)?),
        _ => {}
    }
    Some(())
}

fn precision(bits: i64) -> Option<u8> {
    matches!(bits, 8 | 16 | 24 | 32).then_some(bits as u8)
}

fn cap(i: i64) -> Cap {
    match i {
        2 => Cap::Flat,
        4 => Cap::Square,
        _ => Cap::Round,
    }
}

fn join(i: i64) -> Join {
    match i {
        2 => Join::Miter,
        4 => Join::Bevel,
        _ => Join::Round,
    }
}

/// `v` times 2^`e`, in two steps, as 2^1074 for the smallest subnormal does not fit in one.
fn scaled(v: f64, e: i32) -> f64 {
    v * 2f64.powi(e / 2) * 2f64.powi(e - e / 2)
}

/// A nonzero, finite vector as one whose larger component lies in [1, 2), and the power of two
/// that scales it back. A component too small beside the larger one to keep its digits loses them.
fn unit(v: [f64; 2]) -> ([f64; 2], i32) {
    let e = v[0].abs().max(v[1].abs()).log2().floor() as i32;
    (v.map(|c| scaled(c, -e)), e)
}

/// How many times wider than drawn upright the characters are: the length of `base` over the
/// length of `up`, two VDC vectors, times `expansion`. The powers of two are added apart, so only
/// a width out of the range of a number overflows to infinity or underflows to 0. Not a number for
/// a vector of no length.
fn char_width(base: [f64; 2], up: [f64; 2], expansion: f64) -> f64 {
    let measurable = |v: [f64; 2]| v != [0.0; 2] && v.iter().all(|c| c.is_finite());
    if !measurable(base) || !measurable(up) || !expansion.is_finite() {
        return f64::NAN;
    }
    if expansion == 0.0 {
        return 0.0;
    }
    let (([bx, by], b), ([ux, uy], u), ([k, _], e)) = (unit(base), unit(up), unit([expansion, 0.0]));
    scaled(bx.hypot(by) / ux.hypot(uy) * k, b - u + e)
}

/// Whether two nonzero, finite VDC directions are parallel. Each vector is first scaled by a
/// power of two, which is exact, so its larger component lies in [1, 2) and the products neither
/// overflow nor underflow.
fn parallel(a: [f64; 2], b: [f64; 2]) -> bool {
    let ((a, _), (b, _)) = (unit(a), unit(b));
    // Kahan's determinant: the rounding error of one product is carried by a fused multiply-add,
    // so the result is zero only when the determinant is.
    let w = a[1] * b[0];
    let e = a[1].mul_add(b[0], -w);
    a[0].mul_add(b[1], -w) - e == 0.0
}

/// Words that name a font's style rather than its family.
const STYLE_WORDS: [&str; 11] = ["bold", "italic", "oblique", "roman", "regular", "medium", "light", "book", "demi", "demibold", "semi"];

/// Words that name a width or weight in a style suffix after a hyphen, as in
/// `HelveticaNeue-CondensedBold`. After a space they stay in the family, as in Arial Narrow.
/// Weights the font has no field for, such as Black and Thin, are among them: alone, as in
/// `Arial-Black`, they stay in the family name. `It` is the italic of names such as
/// `MinionPro-BoldIt`.
const SUFFIX_WORDS: [&str; 12] =
    ["condensed", "cond", "narrow", "compressed", "extended", "expanded", "extra", "ultra", "black", "heavy", "thin", "it"];

/// The font a font list name asks for at `size` points: `Helvetica-BoldOblique` and
/// `Helvetica Bold Oblique` are Helvetica, bold and italic.
fn font(name: &str, size: f64) -> Font {
    // A suffix after a hyphen is a style when it is made of style words only, run together or
    // split by hyphens or spaces, as `BoldOblique` and `Bold Italic` are; `Schoolbook` is not.
    // `styled[i]` says so for the suffix at byte `i`, and `word[i]` that it holds a style word.
    let lower = name.to_ascii_lowercase().into_bytes();
    let n = lower.len();
    let (mut styled, mut word) = (vec![false; n + 1], vec![false; n + 1]);
    styled[n] = true;
    for i in (0..n).rev() {
        if matches!(lower[i], b'-' | b' ') {
            (styled[i], word[i]) = (styled[i + 1], word[i + 1]);
        } else if let Some(has_style) = STYLE_WORDS
            .iter()
            .map(|w| (w, true))
            .chain(SUFFIX_WORDS.iter().map(|w| (w, false)))
            .filter(|(w, _)| lower[i..].starts_with(w.as_bytes()) && styled[i + w.len()])
            .map(|(w, style)| style || word[i + w.len()])
            .reduce(|a, b| a || b)
        {
            // A width word alone, as in `Helvetica-Narrow`, stays in the family.
            (styled[i], word[i]) = (true, has_style);
        } else if &lower[i..] == b"mt" {
            // The vendor suffix of PostScript names such as `Arial-BoldMT`.
            styled[i] = true;
        }
    }
    // The style starts after the first hyphen whose rest is all style words.
    let hyphen = (0..n).find(|&i| lower[i] == b'-' && styled[i + 1] && word[i + 1]);
    let (family, style) = match hyphen.map(|i| (&name[..i], &name[i + 1..])) {
        Some((family, style)) => (family.to_string(), style.to_ascii_lowercase()),
        _ => {
            // Style words at the end, after spaces; a name of style words only keeps its first.
            // Roman after a space is part of the family, as in Times New Roman.
            let words: Vec<&str> = name.split_whitespace().collect();
            let style_word = |w: &str| {
                let w = w.to_ascii_lowercase();
                w != "roman" && STYLE_WORDS.contains(&w.as_str())
            };
            let keep = words.iter().rposition(|w| !style_word(w)).map_or(1, |i| i + 1);
            let (family, style) = words.split_at(keep.min(words.len()));
            (family.join(" "), style.join(" ").to_ascii_lowercase())
        }
    };
    Font {
        family: family.trim().to_string(),
        height: -(size as f32),
        width: 0.0,
        weight: if style.contains("black") || style.contains("heavy") {
            900
        } else if style.contains("bold") || style.contains("demi") {
            700
        } else if style.contains("thin") {
            100
        } else {
            400
        },
        italic: style.contains("italic") || style.contains("oblique") || style.trim_end_matches(['-', ' ']).ends_with("it"),
        underline: false,
        strike: false,
        charset: 0,
    }
}

#[cfg(test)]
mod tests {
    use std::f64::consts::PI;

    use super::*;

    #[test]
    fn text_its_font_family_and_its_item_share_the_retained_byte_budget() {
        let family = "Example Family";
        let text = "é";
        let run = |kept: usize| {
            let mut player = Player::new(576.0);
            player.st.fonts = Arc::new(vec![family.to_string()]);
            player.begin_body();
            player.kept = kept;
            player.text = Some(player.pending_text([0.0, 0.0], text.to_string(), &player.st));
            player.flush_text();
            player
        };
        // What the text costs: its string and its family, the item that holds them and its clip.
        let cost = run(0).kept;
        assert!(cost >= text.len() + family.len() + std::mem::size_of::<Item>() + std::mem::size_of::<[f32; 4]>(), "{cost}");
        for room in [cost, cost - 1] {
            let player = run(MAX_BYTES - room);
            if room == cost {
                assert!(!player.pic.truncated);
                assert_eq!(player.pic.items.len(), 1);
                assert_eq!(player.kept, MAX_BYTES);
            } else {
                assert!(player.pic.truncated);
                assert_eq!(player.pic.truncation_reason, Some(TruncationReason::OpcodeLimitExceeded));
                assert!(player.pic.items.is_empty());
                assert_eq!(player.kept, MAX_BYTES - room);
            }
        }
    }

    #[test]
    fn a_primitive_after_text_past_the_byte_budget_is_not_drawn() {
        let line: Vec<u8> = [0i16, 0, 10, 10].iter().flat_map(|w| w.to_be_bytes()).collect();
        let player = |kept: usize, text: bool| {
            let mut player = Player::new(576.0);
            player.st.fonts = Arc::new(vec!["F".repeat(4096)]);
            player.begin_body();
            player.kept = kept;
            if text {
                player.text = Some(player.pending_text([0.0, 0.0], "a".to_string(), &player.st));
            }
            player.primitive(1, &line, &[]);
            player
        };
        let room = player(0, false).kept + ITEM_RESERVE;
        assert_eq!(player(MAX_BYTES - room, false).pic.items.len(), 1, "room for the line alone");
        // Room for the line but not for the text before it.
        let p = player(MAX_BYTES - room, true);
        assert!(p.pic.truncated);
        assert!(p.pic.items.is_empty(), "{:?}", p.pic.items);
    }

    #[test]
    fn a_dashed_clipped_path_counts_its_item_dashes_and_clip_region() {
        let segs = vec![Seg::Move(0.0, 0.0), Seg::Line(1.0, 1.0)];
        let item = |dash: usize, region: usize| Item::Path {
            segs: segs.clone(),
            fill: None,
            stroke: Some(([0, 0, 0, 255], 1.0)),
            line: LineStyle { dash: vec![1.0; dash], ..LineStyle::default() },
            even_odd: true,
            region: (region > 0).then(|| vec![[0.0; 4]; region]),
            clips: Vec::new(),
        };
        let cost = |item: Item| {
            let mut player = Player::new(576.0);
            player.push(item);
            assert!(!player.pic.truncated);
            player.kept
        };
        let bare = cost(item(0, 0));
        assert_eq!(bare, 2 * std::mem::size_of::<Seg>() + std::mem::size_of::<Item>());
        assert_eq!(cost(item(6, 0)) - bare, 6 * std::mem::size_of::<f32>());
        assert_eq!(cost(item(0, 3)) - bare, 3 * std::mem::size_of::<[f32; 4]>());
    }

    fn element(class: u8, id: u8, params: Vec<u8>) -> Element<'static> {
        Element { class, id, params: params.into(), pads: Vec::new() }
    }

    /// TEXT (4) or APPEND TEXT (6) parameters: a point for the first, the final flag and a string.
    fn text_params(first: bool, last: bool, text: &str) -> Vec<u8> {
        let mut words: Vec<i16> = if first { vec![10, 10] } else { Vec::new() };
        words.push(i16::from(last));
        let mut params: Vec<u8> = words.iter().flat_map(|w| w.to_be_bytes()).collect();
        params.push(text.len() as u8);
        params.extend(text.bytes());
        params
    }

    /// A long font name is not scanned for a run that is dropped, and is scanned once for the runs
    /// that are kept (#5711).
    #[test]
    fn a_long_font_name_is_scanned_once_and_not_for_a_dropped_run() {
        let mut player = Player::new(576.0);
        player.seen_picture = true;
        player.begin_body();
        let name = "Helvetica-".repeat(1600) + "Bold";
        player.st.fonts = Arc::new(vec![name.clone()]);
        player.st.up = [1.0, 0.0];
        player.st.base = [2.0, 0.0];
        player.element(&element(4, 4, text_params(true, true, "ab")));
        assert_eq!(player.notes.damaged_elements, 1);
        assert!(player.last_font.is_none(), "the dropped run's font name was scanned");

        player.st.up = [0.0, 1.0];
        player.element(&element(4, 4, text_params(true, true, "ab")));
        let first = player.last_font.clone().expect("the kept run's font");
        assert_eq!(first.0, name);
        player.last_font.as_mut().unwrap().1.family = "cached".into();
        player.element(&element(4, 4, text_params(true, true, "cd")));
        let families: Vec<_> =
            player.pic.items.iter().filter_map(|i| if let Item::Text(t) = i { Some(t.font.family.as_str()) } else { None }).collect();
        assert_eq!(families, [first.1.family.as_str(), "cached"], "the second run scanned the name again");
    }

    #[test]
    fn pending_text_shares_no_color_table_so_a_table_element_does_not_copy_it() {
        let mut player = Player::new(576.0);
        player.seen_picture = true;
        player.begin_body();
        player.st.table = Arc::new((0..MAX_TABLE as u32).map(|i| (i, [1, 2, 3, 255])).collect());
        let table = Arc::as_ptr(&player.st.table);

        player.element(&element(4, 4, text_params(true, false, "ab")));
        assert!(player.text.is_some());
        assert_eq!(Arc::strong_count(&player.st.table), 1, "the pending text holds no share of the table");

        // A COLOUR TABLE element while text waits changes the table where it is, every time.
        for i in 1..=8u8 {
            player.element(&element(5, 34, vec![i, 9, 9, 9]));
            player.element(&element(4, 4, text_params(true, false, "ab")));
            assert_eq!(Arc::strong_count(&player.st.table), 1);
            assert!(Arc::as_ptr(&player.st.table) == table, "the table was copied");
        }
        assert_eq!(player.st.table.get(&8), Some(&[9, 9, 9, 255]));
    }

    #[test]
    fn text_keeps_the_color_it_began_with_when_the_table_changes_before_its_end() {
        let mut player = Player::new(576.0);
        player.seen_picture = true;
        player.begin_body();
        // Text color 1 is index 1 of the table.
        player.element(&element(5, 34, vec![1, 1, 2, 3]));
        player.element(&element(4, 4, text_params(true, false, "ab")));
        player.element(&element(5, 34, vec![1, 9, 9, 9]));
        player.element(&element(4, 6, text_params(false, true, "c")));
        let [Item::Text(t)] = &player.pic.items[..] else { panic!("one text: {:?}", player.pic.items) };
        assert_eq!(t.text, "abc");
        assert_eq!(t.color, [1, 2, 3, 255]);
        // The color the table gave later is the one for text that begins after it.
        player.element(&element(4, 4, text_params(true, true, "d")));
        let Some(Item::Text(t)) = player.pic.items.last() else { panic!("a second text") };
        assert_eq!(t.color, [9, 9, 9, 255]);
    }

    #[test]
    fn a_full_color_table_leaves_excess_entries_unread() {
        let mut st = State::new();
        st.color_index = 32;
        st.table = Arc::new((0..MAX_TABLE as u32 - 1).map(|i| (i, [0, 0, 0, 255])).collect());
        let mut bytes = (MAX_TABLE as u32 - 1).to_be_bytes().to_vec();
        bytes.extend_from_slice(&[255, 0, 0, 0, 255, 0]);
        let mut p = Params::new(&bytes);
        assert_eq!(attribute(&mut st, 34, &mut p), Some(()));
        assert_eq!(st.table.len(), MAX_TABLE);
        assert_eq!(st.table.get(&(MAX_TABLE as u32 - 1)), Some(&[255, 0, 0, 255]));
        assert_eq!(p.rest(), &[0, 255, 0]);

        // Existing indexes can still be replaced when the table is full.
        bytes[4..7].copy_from_slice(&[0, 0, 255]);
        let mut p = Params::new(&bytes);
        assert_eq!(attribute(&mut st, 34, &mut p), Some(()));
        assert_eq!(st.table.len(), MAX_TABLE);
        assert_eq!(st.table.get(&(MAX_TABLE as u32 - 1)), Some(&[0, 0, 255, 255]));
        assert_eq!(p.rest(), &[0, 255, 0]);
    }

    #[test]
    fn a_string_keeps_only_the_bytes_asked_for_and_reads_every_partition() {
        // Two partitions of 3 and 2 bytes, the first flagged, then one byte past the string.
        let bytes = [255, 0x80, 3, b'a', b'b', b'c', 0, 2, b'd', b'e', 9];
        let mut p = Params::new(&bytes);
        assert_eq!(p.raw_string(4), Some(b"abcd".to_vec()));
        assert_eq!(p.rest(), &[9]);
        let mut p = Params::new(&bytes[..9]);
        assert_eq!(p.raw_string(1), None, "a cut-short partition still fails");
        let bytes = [5, b'a', b'b', b'c', b'd', b'e', 9];
        let mut p = Params::new(&bytes);
        assert_eq!(p.raw_string(2), Some(b"ab".to_vec()));
        assert_eq!(p.rest(), &[9]);
    }

    #[test]
    fn a_point_list_past_the_remaining_segment_or_byte_budget_stops_there() {
        // A damaged tail must not hide a limit reached before it. Set counters directly so
        // the test doesn't need a picture holding millions of segments or pixels.
        for (id, words, budget) in [
            (1, vec![0i16, 0, 10, 0, 10, 10, 0, 10], 4),
            (2, vec![0, 0, 10, 0, 10, 10, 0, 10], 4),
            (7, vec![0, 0, 10, 0, 10, 10, 0, 10], 5),
            (8, vec![0, 0, 1, 10, 0, 1, 10, 10, 3], 8),
            (26, vec![1, 0, 0, 10, 0, 10, 10, 0, 10], 2),
            (26, vec![2, 0, 0, 10, 0, 10, 10, 0, 10], 2),
        ] {
            for counter in 0..3 {
                let mut player = Player::new(576.0);
                player.seen_picture = true;
                player.st.edge_visible = true;
                player.begin_body();
                match counter {
                    0 => player.segs = MAX_SEGS - budget,
                    1 => player.kept = MAX_BYTES - budget * std::mem::size_of::<Seg>() - ITEM_RESERVE,
                    _ => {
                        // A closed region, so that a closed shape added to the figure does not
                        // close it first.
                        player.segs = MAX_SEGS - budget - 2;
                        let mut figure = Path::default();
                        figure.move_to([0.0, 0.0]);
                        figure.close();
                        player.figure = Some(figure);
                    }
                }
                // In a figure the polygon set only keeps the fill, four segments.
                if id == 8 && counter == 2 {
                    player.segs = MAX_SEGS - 6;
                }
                let mut params: Vec<u8> = words.iter().flat_map(|v| v.to_be_bytes()).collect();
                // The complete list fits, including closing segments and visible edges.
                player.primitive(id, &params, &[]);
                assert!(!player.pic.truncated, "element {id}, counter {counter}");
                assert_eq!(player.notes.damaged_elements, 0);

                // Reset the budget, then append half a coordinate. Without the bound this
                // returns as a damaged element and allows playback to continue.
                match counter {
                    0 => player.segs = MAX_SEGS - budget,
                    1 => player.kept = MAX_BYTES - budget * std::mem::size_of::<Seg>() - ITEM_RESERVE,
                    _ => {
                        player.segs = MAX_SEGS - budget - 2;
                        player.figure.as_mut().unwrap().segs.truncate(2);
                        if id == 8 {
                            player.segs = MAX_SEGS - 6;
                        }
                    }
                }
                params.push(0);
                let e = Element { class: 4, id, params: params.into(), pads: Vec::new() };
                assert!(player.element(&e) == Flow::Stop, "element {id}, counter {counter}");
                assert_eq!(player.pic.truncation_reason, Some(TruncationReason::OpcodeLimitExceeded));
            }
        }
    }

    #[test]
    fn a_primitive_stopped_by_a_limit_is_not_counted_as_damaged() {
        let mut player = Player::new(576.0);
        player.seen_picture = true;
        player.begin_body();
        player.segs = MAX_SEGS - 4;
        let params: Vec<u8> = [0i16, 0, 10, 0, 10, 10, 0, 10, 5, 5].iter().flat_map(|v| v.to_be_bytes()).collect();
        player.primitive(1, &params, &[]);
        assert_eq!(player.pic.truncation_reason, Some(TruncationReason::OpcodeLimitExceeded));
        assert_eq!(player.notes.damaged_elements, 0);
    }

    /// `count` 16-bit integers.
    fn ints(values: &[i16]) -> Vec<u8> {
        values.iter().flat_map(|v| v.to_be_bytes()).collect()
    }

    #[test]
    fn each_chunk_gets_the_segments_and_the_bytes_of_a_picture() {
        let player = || {
            let mut player = Player::new(576.0);
            player.begin_body();
            (player.segs, player.kept) = (MAX_SEGS, MAX_BYTES);
            player.primitive(1, &ints(&[0, 0, 10, 0]), &[]);
            player.primitive(9, &ints(&[0, 0, 10, 10, 10, 0, 1, 1, 8, 1, 0x0100]), &[]);
            (player.pic.items.len(), player.pic.truncated)
        };
        assert_eq!(player(), (0, true));
        assert_eq!(Limits::for_chunks(2usize.try_into().unwrap()).run(player).unwrap(), (2, false));
    }

    #[test]
    fn each_chunk_gets_the_items_of_a_picture() {
        let mut player = Player::new(576.0);
        player.begin_body();
        let item =
            || Item::Path { segs: Vec::new(), fill: None, stroke: None, line: LineStyle::default(), even_odd: true, region: None, clips: Vec::new() };
        player.pic.items.reserve_exact(MAX_ITEMS + 2);
        player.pic.items.resize_with(MAX_ITEMS, item);
        Limits::for_chunks(2usize.try_into().unwrap())
            .run(|| {
                assert!(player.push(item()));
                player.primitive(9, &ints(&[0, 0, 10, 10, 10, 0, 1, 1, 8, 1, 0x0100]), &[]);
                assert_eq!((player.pic.items.len(), player.pic.dropped_images, player.pic.truncated), (MAX_ITEMS + 2, 0, false));
            })
            .unwrap();
    }

    #[test]
    fn an_open_figure_shares_room_with_a_marker() {
        let setup = || {
            let mut player = Player::new(576.0);
            player.begin_body();
            player.st.clip_on = false;
            player.st.interior = 1;
            let mut figure = Path::default();
            figure.move_to([0.0, 0.0]);
            figure.line_to([10.0, 0.0]);
            figure.line_to([10.0, 10.0]);
            figure.close();
            player.figure = Some(figure);
            // The list of items does not grow, so an item takes the bytes that `kept` counts.
            player.pic.items.reserve_exact(1);
            player
        };
        let mut marker = setup();
        marker.marker([0.0, 0.0]).unwrap();
        let mut closed = setup();
        closed.end_figure();
        assert_eq!(closed.pic.items.len(), 1);

        let limits = Limits::for_chunks(2usize.try_into().unwrap()).with_room(|_| false);
        let refused = limits.run(|| {
            let mut player = setup();
            player.kept = MAX_BYTES - marker.kept;
            player.marker([0.0, 0.0]).unwrap();
            assert!(player.pic.items.is_empty());
        });
        assert_eq!(refused.unwrap_err().kind(), io::ErrorKind::OutOfMemory);
        limits
            .run(|| {
                let mut player = setup();
                player.kept = MAX_BYTES - closed.kept;
                player.end_figure();
                assert_eq!(player.pic.items.len(), 1);
            })
            .unwrap();
    }

    #[test]
    fn a_picture_without_room_stops_before_a_primitive_is_built() {
        let limits = Limits::for_chunks(2usize.try_into().unwrap()).with_room(|_| false);
        // A polyline, a polygon set and a rectangle in a figure.
        let set = [0, 0, 1, 10, 0, 1, 10, 10, 3];
        for (id, params, figure) in [(1, ints(&[0, 0, 10, 0, 20, 0]), false), (8, ints(&set), false), (11, ints(&[0, 0, 10, 10]), true)] {
            let out = limits.run(|| {
                let mut player = Player::new(576.0);
                player.begin_body();
                player.figure = figure.then(Path::default);
                player.kept = MAX_BYTES;
                player.primitive(id, &params, &[]);
                assert!(player.pic.truncated && player.pic.items.is_empty() && player.figure.is_none(), "{id}");
            });
            assert_eq!(out.unwrap_err().kind(), io::ErrorKind::OutOfMemory, "{id}");
        }
    }

    /// Whether `read` is refused memory when a picture has room for `room` bytes and the caller gives
    /// no more. The figure being built has one segment and an allocated list for `allocated` of them.
    fn refused(room: usize, allocated: usize, read: impl Fn(&mut Player)) -> bool {
        let limits = Limits::for_chunks(2usize.try_into().unwrap()).with_room(|_| false);
        let out = limits.run(|| {
            let mut player = Player::new(576.0);
            player.begin_body();
            player.kept = MAX_BYTES - room;
            let mut figure = Path { segs: Vec::with_capacity(allocated), bad: false };
            figure.move_to([0.0, 0.0]);
            player.figure = Some(figure);
            read(&mut player);
        });
        out.is_err_and(|e| e.kind() == io::ErrorKind::OutOfMemory)
    }

    #[test]
    fn an_open_figure_counts_the_segments_it_has_room_for() {
        let seg = std::mem::size_of::<Seg>();
        let ask = |player: &mut Player| assert_eq!(player.has_room(1), !limits::refused());
        assert!(!refused(65 * seg, 64, ask));
        assert!(refused(65 * seg - 1, 64, ask));
    }

    #[test]
    fn a_figure_counts_the_growth_of_its_segments() {
        let seg = std::mem::size_of::<Seg>();
        // The list of four segments doubles for the fifth one.
        let add = |player: &mut Player| player.add_to_figure(vec![Seg::Line(1.0, 1.0); 4], true);
        assert!(!refused(8 * seg, 4, add));
        assert!(refused(8 * seg - 1, 4, add));
        // It has room for all of them at once.
        let add = |player: &mut Player| player.add_to_figure(vec![Seg::Line(1.0, 1.0); 99], true);
        assert!(!refused(100 * seg, 4, add));
        assert!(refused(100 * seg - 1, 4, add));
    }

    #[test]
    fn a_primitive_being_read_counts_the_growth_of_its_path() {
        let seg = std::mem::size_of::<Seg>();
        // Five points of a polyline, and a polygon and a polygon set of four points and a closing
        // segment. The list of each grows from four segments to eight, and the figure has room for them.
        // Three joined curves have ten points, in a list that grows to sixteen.
        let points = 16 * std::mem::size_of::<[f64; 2]>();
        let curves = [2, 0, 0, 1, 1, 2, 1, 3, 0, 4, 1, 5, 1, 6, 0, 7, 1, 8, 1, 9, 0];
        for (id, params, room) in [
            (1, ints(&[0, 0, 10, 0, 20, 0, 30, 0, 40, 0]), 8 * seg),
            (7, ints(&[0, 0, 10, 0, 10, 10, 0, 10]), 8 * seg),
            (8, ints(&[0, 0, 1, 10, 0, 1, 10, 10, 1, 0, 10, 3]), 8 * seg),
            (26, ints(&curves), points),
        ] {
            let play = |player: &mut Player| player.primitive(id, &params, &[]);
            assert!(!refused(64 * seg + room, 64, play), "{id}");
            assert!(refused(64 * seg + room - 1, 64, play), "{id}");
        }
    }

    #[test]
    fn the_visible_edges_of_a_polygon_set_count_the_growth_of_their_path() {
        // Four points: the fill takes five segments, in a list that grows to eight. So do the edges,
        // which take four when the one back to the first point is hidden.
        for (last, segs) in [(3, 8 + 8), (2, 8 + 4)] {
            let set = ints(&[0, 0, 1, 10, 0, 1, 10, 10, 1, 0, 10, last]);
            let play = |player: &mut Player| {
                player.figure = None;
                player.st.edge_visible = true;
                player.pic.items.reserve_exact(1);
                player.primitive(8, &set, &[]);
            };
            let room = std::mem::size_of::<Item>() + segs * std::mem::size_of::<Seg>();
            assert!(!refused(room, 1, play), "{last}");
            assert!(refused(room - 1, 1, play), "{last}");
        }
    }

    #[test]
    fn closing_a_figure_asks_for_room_before_its_list_grows() {
        let close = |player: &mut Player| {
            player.add_to_figure(vec![Seg::Line(1.0, 1.0); 3], true);
            player.new_region();
            assert_eq!(player.figure.is_some(), !limits::refused());
        };
        // The closing line is no edge, which starts the list of the outline's runs.
        let room = 8 * std::mem::size_of::<Seg>() + 4 * std::mem::size_of::<(usize, Edge)>();
        assert!(!refused(room, 4, close));
        assert!(refused(room - 1, 4, close));
    }

    /// A player whose picture can still take `room` bytes, with an empty figure.
    fn figure_with_room(room: usize) -> Player {
        let mut player = Player::new(576.0);
        player.begin_body();
        player.kept = MAX_BYTES - ITEM_RESERVE - room;
        player.figure = Some(Path::default());
        player
    }

    #[test]
    fn the_segments_of_a_disjoint_polyline_count_beside_the_runs_of_their_edges() {
        let segs: Vec<Seg> = (0..200u8).map(f32::from).flat_map(|x| [Seg::Move(x, 0.0), Seg::Line(x, 1.0)]).collect();
        let mut player = figure_with_room(MAX_BYTES / 2);
        player.add_to_figure(segs.clone(), true);
        assert_eq!(player.figure.as_ref().map(|f| f.segs.len()), Some(segs.len()));
        let runs = player.outline.bytes();
        assert_eq!(runs, 2 * 200 * std::mem::size_of::<(usize, Edge)>());
        let room = std::mem::size_of_val(segs.as_slice()) + runs;
        for (room, fits) in [(room, true), (room - 1, false)] {
            let mut player = figure_with_room(room);
            player.add_to_figure(segs.clone(), true);
            assert_eq!((player.figure.is_some(), player.pic.truncated), (fits, !fits), "{room}");
        }
    }

    #[test]
    fn the_line_that_closes_a_region_counts_beside_the_run_of_its_edge() {
        // The closing line is a fourth segment, and it starts the list of runs with room for four.
        let room = 4 * std::mem::size_of::<Seg>() + 4 * std::mem::size_of::<(usize, Edge)>();
        for (room, fits) in [(room, true), (room - 1, false)] {
            let mut player = figure_with_room(room);
            player.figure.as_mut().expect("the figure").move_to([0.0, 0.0]);
            player.add_to_figure(vec![Seg::Line(9.0, 0.0), Seg::Line(9.0, 9.0)], true);
            assert_eq!(player.figure.as_ref().map(|f| f.segs.len()), Some(3), "{room}");
            assert_eq!(player.outline.bytes(), 0, "{room}");
            player.new_region();
            assert_eq!((player.figure.is_some(), player.pic.truncated), (fits, !fits), "{room}");
        }
    }

    #[test]
    fn a_figure_whose_last_line_returns_to_its_start_is_kept_while_its_item_fits() {
        // The boundary meets its start, so the closing line starts no run. The figure is one item, and the
        // room kept for a second one takes the closing line.
        let mut player = figure_with_room(4 * std::mem::size_of::<Seg>());
        player.st.interior = 1;
        player.figure.as_mut().expect("the figure").move_to([0.0, 0.0]);
        player.add_to_figure(vec![Seg::Line(9.0, 0.0), Seg::Line(9.0, 9.0), Seg::Line(0.0, 0.0)], true);
        player.end_figure();
        assert_eq!((player.pic.items.len(), player.pic.truncated), (1, false));
    }

    /// A player in the body of a picture with visible edges, and an open figure of one line.
    fn figure_of_a_line() -> Player {
        let mut player = Player::new(576.0);
        player.begin_body();
        player.st.interior = 1;
        player.st.edge_visible = true;
        player.figure = Some(Path::default());
        player.primitive(1, &ints(&[0, 0, 10, 0, 10, 10]), &[]);
        player
    }

    #[test]
    fn the_outline_of_a_figure_counts_against_the_segments_beside_its_boundary() {
        // The boundary takes four segments with its closing line, and the outline three.
        for (budget, items) in [(7, 2), (6, 0)] {
            let mut player = figure_of_a_line();
            player.segs = MAX_SEGS - budget;
            player.end_figure();
            assert_eq!((player.pic.items.len(), player.pic.truncated), (items, items == 0), "{budget}");
            assert!(player.figure.is_none() && player.outline.runs.is_empty(), "{budget}");
        }
    }

    #[test]
    fn a_figure_is_kept_with_its_outline_or_not_at_all() {
        let item =
            || Item::Path { segs: Vec::new(), fill: None, stroke: None, line: LineStyle::default(), even_odd: true, region: None, clips: Vec::new() };
        // The fill and the outline are two items.
        for (left, kept) in [(2, 2), (1, 0)] {
            let mut player = figure_of_a_line();
            player.pic.items.resize_with(MAX_ITEMS - left, item);
            player.end_figure();
            assert_eq!((player.pic.items.len(), player.pic.truncated), (MAX_ITEMS - left + kept, kept == 0), "{left}");
        }
        let mut player = figure_of_a_line();
        player.end_figure();
        let [_, Item::Path { segs, .. }] = player.pic.items.as_slice() else { panic!("a fill and its outline") };
        assert_eq!((segs.len(), segs.capacity()), (3, 3));
    }

    #[test]
    fn the_flags_of_a_polygon_set_count_beside_the_runs_made_from_them() {
        let flags: Vec<(usize, bool)> = (0..100).map(|i| (i, i % 2 == 0)).collect();
        let flag = |player: &mut Player| player.flag_edges(0, &flags, Edge::AtEnd);
        // The figure has one segment allocated, and each flag is kept twice for a while.
        let room = std::mem::size_of::<Seg>() + 100 * (std::mem::size_of::<(usize, bool)>() + std::mem::size_of::<(usize, Edge)>());
        assert!(!refused(room, 1, flag));
        assert!(refused(room - 1, 1, flag));
    }

    #[test]
    fn the_strokes_of_a_figure_count_against_its_bytes() {
        let connect = |player: &mut Player| {
            player.st.edge_type = 2;
            player.primitive(21, &[], &[]);
            player.pic.truncated
        };
        let mut player = figure_of_a_line();
        // The list of strokes starts with room for four, and a dash has two lengths. The figure's
        // three segments and the runs reserved for the line count too.
        let stroke = 4 * std::mem::size_of::<Stroke>() + 2 * std::mem::size_of::<f32>();
        let room = stroke + 3 * std::mem::size_of::<Seg>() + player.outline.bytes() + ITEM_RESERVE;
        player.kept = MAX_BYTES - room;
        assert!(!connect(&mut player));
        assert_eq!(player.outline.link, Some(Edge::Own(0)));
        // The same attributes keep one stroke.
        assert!(!connect(&mut player));
        assert_eq!(player.outline.strokes.len(), 1);
        let mut player = figure_of_a_line();
        player.kept = MAX_BYTES - room + 1;
        assert!(connect(&mut player));
        assert!(player.figure.is_none() && player.outline.strokes.is_empty());
        assert_eq!(player.notes.damaged_elements, 0);
    }

    #[test]
    fn the_attributes_at_end_figure_take_room_only_when_an_edge_has_them() {
        // The visible edges of the polygon set have the attributes in effect at it. A line after it has
        // those at END FIGURE, whose dashes are past the room that is left.
        for (line, kept) in [(false, (1, false)), (true, (0, true))] {
            let mut player = figure_with_room(MAX_BYTES / 2);
            player.st.interior = 1;
            player.st.edge_visible = true;
            player.primitive(8, &ints(&[0, 0, 1, 10, 0, 1, 10, 10, 3]), &[]);
            if line {
                player.primitive(1, &ints(&[0, 0, 10, 0, 10, 10]), &[]);
                player.new_region();
            }
            player.st.edge_type = 2;
            let held = player.figure.as_ref().map_or(0, |f| std::mem::size_of_val(f.segs.as_slice()));
            player.kept = MAX_BYTES - ITEM_RESERVE - player.outline.bytes() - held;
            player.end_figure();
            assert_eq!((player.pic.items.len(), player.pic.truncated), kept, "{line}");
        }
    }

    #[test]
    fn a_polygon_set_without_a_visible_edge_keeps_no_stroke() {
        // Four segments, and the flag that hides them beside the list of runs made from it.
        let runs = 4 * std::mem::size_of::<(usize, Edge)>();
        let mut player = figure_with_room(4 * std::mem::size_of::<Seg>() + runs + std::mem::size_of::<(usize, bool)>());
        player.st.edge_visible = true;
        player.st.edge_type = 2;
        player.primitive(8, &ints(&[0, 0, 0, 10, 0, 0, 10, 10, 2]), &[]);
        assert_eq!((player.figure.as_ref().map(|f| f.segs.len()), player.pic.truncated), (Some(4), false));
        assert_eq!((player.outline.strokes.len(), player.outline.last()), (0, Edge::Hidden));
    }

    #[test]
    fn a_hollow_figure_with_a_long_dash_pattern_is_kept_whole_or_not_at_all() {
        // Line type 1 has the longest pattern there is, which the hollow boundary takes. The figure gives
        // that boundary and its edges, or nothing, however much room is left.
        let mut seen = [false; 2];
        for room in (0..4096).step_by(4) {
            let mut player = figure_of_a_line();
            player.st.interior = 0;
            Arc::make_mut(&mut player.st.dashes).insert(1, Dashes { repeat: 64.0, spec: Spec::Scaled, parts: vec![1.0; MAX_DASHES] });
            player.st.edge_type = 2;
            player.kept = MAX_BYTES - room;
            player.end_figure();
            let whole = player.pic.items.len() == 2;
            assert_eq!((player.pic.items.len(), player.pic.truncated), if whole { (2, false) } else { (0, true) }, "{room}");
            seen[usize::from(whole)] = true;
        }
        assert_eq!(seen, [true; 2]);
    }

    #[test]
    fn the_list_of_items_counts_with_its_unused_room() {
        let item = std::mem::size_of::<Item>();
        let ask = |player: &mut Player| {
            player.figure = None;
            player.pic.items.reserve_exact(3);
            assert_eq!(player.has_room(0), !limits::refused());
        };
        assert!(!refused(3 * item, 1, ask));
        assert!(refused(3 * item - 1, 1, ask));
    }

    #[test]
    fn a_kept_path_has_no_room_for_more_segments() {
        let mut player = Player::new(576.0);
        player.begin_body();
        player.primitive(1, &ints(&[0, 0, 10, 0, 20, 0, 30, 0, 40, 0]), &[]);
        let [Item::Path { segs, .. }] = player.pic.items.as_slice() else { panic!("expected one path") };
        assert_eq!((segs.len(), segs.capacity()), (5, 5));
    }

    #[test]
    fn a_cell_array_asks_for_room_only_when_it_can_decode() {
        thread_local! {
            static ASKED: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
        }
        let limits = Limits::for_chunks(2usize.try_into().unwrap()).with_room(|bytes| {
            ASKED.set(ASKED.get() + bytes);
            false
        });
        // The packed array has no second row. Its first row takes a full word.
        for (rows, precision, mode) in [(1, 3, 1), (1, 8, 2), (1, 8, 0), (2, 8, 1)] {
            limits
                .run(|| {
                    let mut player = Player::new(576.0);
                    player.begin_body();
                    player.kept = MAX_BYTES;
                    player.run_length = RUN_LENGTH_BASE;
                    player.primitive(9, &ints(&[0, 0, 10, 10, 10, 0, 1, rows, precision, mode, 0x0100]), &[]);
                    assert_eq!(player.pic.dropped_images, 1);
                })
                .unwrap();
        }
        assert_eq!(ASKED.get(), 0);

        let out = limits.run(|| {
            let mut player = Player::new(576.0);
            player.begin_body();
            player.kept = MAX_BYTES - 4;
            let mut figure = Path::default();
            figure.move_to([0.0, 0.0]);
            player.figure = Some(figure);
            // There is one padded row and one last row without a pad byte.
            let mut params = ints(&[0, 0, 10, 10, 10, 0, 1, 2, 8, 1, 0x0100]);
            params.push(1);
            player.primitive(9, &params, &[]);
            assert_eq!(player.pic.dropped_images, 0);
        });
        assert_eq!(ASKED.get(), 2 * MAX_BYTES as u64);
        assert_eq!(out.unwrap_err().kind(), io::ErrorKind::OutOfMemory);
    }

    #[test]
    fn a_cell_array_the_byte_budget_refuses_is_counted_as_dropped() {
        // One 1 × 1 packed indexed cell. Its four pixel bytes fit before the array is decoded, but
        // the item that holds them does not.
        let params: Vec<u8> = [0i16, 0, 10, 10, 10, 0, 1, 1, 8, 1, 0x0100].iter().flat_map(|v| v.to_be_bytes()).collect();
        let run = |kept: usize| {
            let mut player = Player::new(576.0);
            player.seen_picture = true;
            player.begin_body();
            player.kept = kept;
            player.primitive(9, &params, &[]);
            player
        };
        let room = run(0).kept;
        let player = run(MAX_BYTES - room);
        assert_eq!((player.pic.items.len(), player.pic.dropped_images, player.pic.truncated), (1, 0, false));
        let player = run(MAX_BYTES - room + 1);
        assert_eq!((player.pic.items.len(), player.pic.dropped_images, player.pic.truncated), (0, 1, true));
    }

    #[test]
    fn parallel_directions_are_found_at_any_scale() {
        assert!(parallel([3.0, 4.0], [21.0, 28.0]));
        assert!(parallel([3.0, 4.0], [-3.0, -4.0]));
        assert!(parallel([5e-324, 0.0], [1e300, 0.0]));
        assert!(!parallel([1e-200, 0.0], [0.0, 1e-200]));
        assert!(!parallel([1e300, 1e300], [1e300, -1e300]));
        assert!(!parallel([1.0, 0.0], [0.0, 1.0]));
        // The determinant is -1, and both products round to the same f64.
        assert!(!parallel([2147483647.0, 2147483646.0], [2147483646.0, 2147483645.0]));
        assert!(parallel([2147483647.0, 2147483646.0], [-2147483647.0, -2147483646.0]));
    }

    #[test]
    fn font_names_keep_their_family_and_split_off_only_style_words() {
        let parts = |name: &str| {
            let f = font(name, 12.0);
            (f.family, f.weight, f.italic)
        };
        assert_eq!(parts("Times New Roman"), ("Times New Roman".to_string(), 400, false));
        assert_eq!(parts("Century-Schoolbook"), ("Century-Schoolbook".to_string(), 400, false));
        assert_eq!(parts("ITC-Bookman"), ("ITC-Bookman".to_string(), 400, false));
        assert_eq!(parts("New-Century-Schoolbook-Roman"), ("New-Century-Schoolbook".to_string(), 400, false));
        assert_eq!(parts("Times-Roman"), ("Times".to_string(), 400, false));
        assert_eq!(parts("Helvetica-BoldOblique"), ("Helvetica".to_string(), 700, true));
        assert_eq!(parts("Helvetica-Bold-Oblique"), ("Helvetica".to_string(), 700, true));
        assert_eq!(parts("Helvetica-DemiBold"), ("Helvetica".to_string(), 700, false));
        assert_eq!(parts("Helvetica Bold Oblique"), ("Helvetica".to_string(), 700, true));
        assert_eq!(parts("Helvetica-Bold Italic"), ("Helvetica".to_string(), 700, true));
        assert_eq!(parts("Foo-Bar Bold"), ("Foo-Bar".to_string(), 700, false));
        assert_eq!(parts("Bold-"), ("Bold-".to_string(), 400, false));
        assert_eq!(parts("Arial-BoldMT"), ("Arial".to_string(), 700, false));
        assert_eq!(parts("Arial-MT"), ("Arial-MT".to_string(), 400, false));
        assert_eq!(parts("Roboto-SemiBold"), ("Roboto".to_string(), 700, false));
        assert_eq!(parts("HelveticaNeue-CondensedBold"), ("HelveticaNeue".to_string(), 700, false));
        assert_eq!(parts("Arial Black"), ("Arial Black".to_string(), 400, false));
        assert_eq!(parts("MyriadPro-BoldCond"), ("MyriadPro".to_string(), 700, false));
        assert_eq!(parts("Arial-Black"), ("Arial-Black".to_string(), 400, false));
        assert_eq!(parts("Helvetica-Narrow"), ("Helvetica-Narrow".to_string(), 400, false));
        assert_eq!(parts("Helvetica-Narrow-Bold"), ("Helvetica".to_string(), 700, false));
        assert_eq!(parts("MinionPro-BoldIt"), ("MinionPro".to_string(), 700, true));
        assert_eq!(parts("Avenir-BlackOblique"), ("Avenir".to_string(), 900, true));
        assert_eq!(parts("Arial-Black Italic"), ("Arial".to_string(), 900, true));
        assert_eq!(parts("Roboto-ThinItalic"), ("Roboto".to_string(), 100, true));
        assert_eq!(parts("MinionPro-BoldIt "), ("MinionPro".to_string(), 700, true));
        assert_eq!(parts("MinionPro-It"), ("MinionPro-It".to_string(), 400, false));
        assert_eq!(parts("Arial Narrow"), ("Arial Narrow".to_string(), 400, false));
    }

    #[test]
    fn three_points_pick_the_way_through_the_middle() {
        // Counterclockwise from (1, 0) through (0, 1) to (-1, 0).
        let (c, r, t0, t1) = through([1.0, 0.0], [0.0, 1.0], [-1.0, 0.0]).unwrap();
        assert!(c[0].abs() < 1e-12 && c[1].abs() < 1e-12 && (r - 1.0).abs() < 1e-12);
        assert!(t0.abs() < 1e-12 && (t1 - PI).abs() < 1e-12, "{t0} {t1}");
        // Clockwise through (0, -1).
        let (_, _, t0, t1) = through([1.0, 0.0], [0.0, -1.0], [-1.0, 0.0]).unwrap();
        assert!((t1 - t0 + PI).abs() < 1e-12, "{t0} {t1}");
        assert!(through([0.0, 0.0], [1.0, 1.0], [2.0, 2.0]).is_none());
        // Back to where it starts: once around the circle on the diameter to the middle point.
        let (c, r, t0, t1) = through([1.0, 0.0], [-1.0, 0.0], [1.0, 0.0]).unwrap();
        assert!(c[0].abs() < 1e-12 && c[1].abs() < 1e-12 && (r - 1.0).abs() < 1e-12);
        assert!(t0.abs() < 1e-12 && (t1 - TAU).abs() < 1e-12, "{t0} {t1}");
        assert!(through([1.0, 0.0], [1.0, 0.0], [1.0, 0.0]).is_none());
        // Points whose distance is past the range of a number.
        assert_eq!(through([1e308, 0.0], [-1e308, 0.0], [1e308, 0.0]), Some(([0.0, 0.0], 1e308, 0.0, TAU)));
    }

    #[test]
    fn font_list_names_give_a_family_and_a_style() {
        let f = |name| {
            let f = font(name, 10.0);
            (f.family, f.weight, f.italic)
        };
        assert_eq!(f("Helvetica-BoldOblique"), ("Helvetica".to_string(), 700, true));
        assert_eq!(f("Times Bold Italic"), ("Times".to_string(), 700, true));
        assert_eq!(f("Courier New"), ("Courier New".to_string(), 400, false));
        assert_eq!(f("Hershey/Cartographic_Roman"), ("Hershey/Cartographic_Roman".to_string(), 400, false));
        // A name that is only a style word keeps it as the family.
        assert_eq!(f("Bold"), ("Bold".to_string(), 400, false));
        assert_eq!(f(""), (String::new(), 400, false));
    }
}
