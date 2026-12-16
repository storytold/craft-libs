//! Text: the fonts a page names, and the grouping of glyphs into runs and lines.

use super::{Item, Paint, TextLine, TextRun};
use hayro_interpret::CacheKey;
use hayro_interpret::font::Glyph;
use hayro_interpret::hayro_cmap::BfString;
use hayro_syntax::object::{Array, Dict, Name, Stream};
use hayro_syntax::page::Resources;
use kurbo::{Affine, Point, Rect, Vec2};
use std::collections::{HashMap, HashSet};

/// How deep form XObjects are searched for fonts, and how many are searched per document.
const MAX_FORM_DEPTH: usize = 16;
const MAX_FORMS: usize = 4096;

/// How many equal wide gaps in a row make letter spacing rather than word spaces.
const TRACKING_GAPS: usize = 3;

/// Font facts for a run, keyed by the interpreter's font cache key (a hash of the font
/// dictionary), so a glyph finds the dictionary it was drawn with.
#[derive(Default)]
pub(super) struct FontTable {
    fonts: HashMap<u128, FontInfo>,
    forms_seen: HashSet<u128>,
    /// Resource dictionaries already scanned, by the cache keys of their font and XObject
    /// dictionaries: pages often share them.
    resources_seen: HashSet<(u128, u128)>,
}

#[derive(Clone, Default)]
pub(super) struct FontInfo {
    name: String,
    bold: bool,
    italic: bool,
}

impl FontTable {
    /// Record the fonts of a page's resources and of the forms they draw.
    pub(super) fn scan(&mut self, resources: &Resources<'_>) {
        if !self.resources_seen.insert((resources.fonts.cache_key(), resources.x_objects.cache_key())) {
            return;
        }
        self.scan_dicts(&resources.fonts, &resources.x_objects, 0);
    }

    fn scan_dicts(&mut self, fonts: &Dict<'_>, x_objects: &Dict<'_>, depth: usize) {
        for name in fonts.keys() {
            if let Some(font) = fonts.get::<Dict<'_>>(&name) {
                self.fonts.entry(font.cache_key()).or_insert_with(|| FontInfo::of(&font));
            }
        }
        if depth >= MAX_FORM_DEPTH {
            return;
        }
        for name in x_objects.keys() {
            let Some(stream) = x_objects.get::<Stream<'_>>(&name) else { continue };
            let dict = stream.dict();
            if !dict.get::<Name<'_>>(b"Subtype").is_some_and(|subtype| subtype.as_ref() == b"Form") {
                continue;
            }
            if self.forms_seen.len() >= MAX_FORMS || !self.forms_seen.insert(dict.cache_key()) {
                continue;
            }
            let Some(resources) = dict.get::<Dict<'_>>(b"Resources") else { continue };
            let fonts = resources.get::<Dict<'_>>(b"Font").unwrap_or_default();
            let x_objects = resources.get::<Dict<'_>>(b"XObject").unwrap_or_default();
            self.scan_dicts(&fonts, &x_objects, depth + 1);
        }
    }

    /// The facts for `glyph`'s font: from its dictionary when a scanned resource names it, else
    /// from the font program.
    fn info(&mut self, glyph: &Glyph<'_>) -> FontInfo {
        let outline = match glyph {
            Glyph::Outline(outline) => outline,
            // A Type 3 font has no font program: only a dictionary a scanned resource names.
            Glyph::Type3(type3) => return self.fonts.get(&type3.font_cache_key()).cloned().unwrap_or_default(),
        };
        self.fonts
            .entry(outline.font_cache_key())
            .or_insert_with(|| {
                let data = outline.font_data();
                let name = data.as_ref().and_then(|data| data.postscript_name.as_deref()).map(strip_subset).unwrap_or_default();
                let (bold, italic) = name_style(name);
                FontInfo {
                    name: name.to_owned(),
                    bold: bold || data.as_ref().and_then(|data| data.weight).is_some_and(|weight| weight >= 600),
                    italic: italic || data.as_ref().is_some_and(|data| data.is_italic),
                }
            })
            .clone()
    }
}

impl FontInfo {
    fn of(font: &Dict<'_>) -> Self {
        let base_font = |dict: &Dict<'_>| dict.get::<Name<'_>>(b"BaseFont").map(|name| String::from_utf8_lossy(name.as_ref()).into_owned());
        // A Type 0 font's own `BaseFont` ends in its CMap's name (`MinionPro-Bold-Identity-H`),
        // which its descendant's doesn't.
        let descendant = font.get::<Array<'_>>(b"DescendantFonts").and_then(|fonts| fonts.iter::<Dict<'_>>().next());
        let name = descendant.as_ref().and_then(base_font).or_else(|| base_font(font)).unwrap_or_default();
        let name = strip_subset(&name).to_owned();
        let descriptor = font.get::<Dict<'_>>(b"FontDescriptor").or_else(|| descendant.as_ref()?.get::<Dict<'_>>(b"FontDescriptor"));
        let descriptor = descriptor.unwrap_or_default();
        let flags = descriptor.get::<i64>(b"Flags").unwrap_or(0);
        let weight = descriptor.get::<f64>(b"FontWeight").unwrap_or(0.0);
        let angle = descriptor.get::<f64>(b"ItalicAngle").unwrap_or(0.0);
        let (bold, italic) = name_style(&name);
        // Flags bit 19 is ForceBold, bit 7 Italic (ISO 32000-2 Table 121).
        Self { bold: bold || flags & (1 << 18) != 0 || weight >= 600.0, italic: italic || flags & (1 << 6) != 0 || angle != 0.0, name }
    }
}

/// `ABCDEF+Name` names a subset of `Name`.
fn strip_subset(name: &str) -> &str {
    match name.split_once('+') {
        Some((prefix, rest)) if prefix.len() == 6 && prefix.bytes().all(|byte| byte.is_ascii_uppercase()) => rest,
        _ => name,
    }
}

/// Bold and italic hints from a font name's style part (`Arial-BoldItalicMT`, `Arial,Bold`,
/// `MinionPro-It`). A name with no separator (`ArialBold`) has its style at its end: the style
/// words are taken off the end one by one, so `BlackadderITC` isn't read as black.
fn name_style(name: &str) -> (bool, bool) {
    const BOLD: [&str; 4] = ["bold", "black", "heavy", "demi"];
    const ITALIC: [&str; 2] = ["italic", "oblique"];
    let lower = name.to_ascii_lowercase();
    if let Some((_, style)) = lower.rsplit_once(['-', ',']) {
        let style = style.strip_suffix("mt").unwrap_or(style);
        let bold = BOLD.iter().any(|word| style.contains(word));
        let italic = ITALIC.iter().any(|word| style.contains(word)) || style.ends_with("it");
        return (bold, italic);
    }
    let mut rest = lower.strip_suffix("mt").unwrap_or(&lower);
    let (mut bold, mut italic) = (false, false);
    loop {
        if let Some(shorter) = ITALIC.iter().find_map(|word| rest.strip_suffix(word)) {
            (rest, italic) = (shorter, true);
        } else if let Some(shorter) = BOLD.iter().find_map(|word| rest.strip_suffix(word)) {
            (rest, bold) = (shorter, true);
        } else {
            return (bold, italic);
        }
    }
}

/// One glyph as text, in page space.
pub(super) struct TextGlyph {
    key: u128,
    pub(super) text: String,
    pub(super) unmapped: bool,
    font: FontInfo,
    origin: Point,
    /// Unit vector along the baseline.
    dir: Vec2,
    size: f64,
    /// End of the glyph's advance on the baseline.
    end: Point,
    bounds: Rect,
    fill: Paint,
    invisible: bool,
}

impl TextGlyph {
    /// The font key used for grouping glyphs into runs.
    fn font_key(glyph: &Glyph<'_>) -> u128 {
        match glyph {
            Glyph::Outline(outline) => outline.font_cache_key(),
            Glyph::Type3(type3) => type3.font_cache_key(),
        }
    }

    /// `full` maps glyph space (1000 units per em, y up) to page space.
    pub(super) fn new(glyph: &Glyph<'_>, full: Affine, fill: Paint, invisible: bool, fonts: &mut FontTable) -> Option<Self> {
        let (unicode, advance) = match glyph {
            Glyph::Outline(outline) => (outline.as_unicode(), outline.advance_width()),
            Glyph::Type3(type3) => (type3.as_unicode(), type3.advance_width()),
        };
        let (text, unmapped) = match unicode {
            Some(BfString::Char(c)) => (c.to_string(), false),
            Some(BfString::String(text)) => (text, false),
            None => ('\u{FFFD}'.to_string(), true),
        };
        let [a, b, c, d, _, _] = full.as_coeffs();
        let x_len = a.hypot(b);
        // The em measured across the baseline, so a horizontal scale or a skew doesn't change it.
        let size = (a * d - b * c).abs() / x_len * 1000.0;
        let origin = full * Point::ZERO;
        if !(x_len > 0.0 && size.is_finite() && size > 0.0 && origin.is_finite()) {
            return None;
        }
        let advance = advance.map(f64::from).filter(|advance| advance.is_finite() && *advance >= 0.0).unwrap_or(500.0);
        let dir = Vec2::new(a / x_len, b / x_len);
        Some(Self {
            key: Self::font_key(glyph),
            text,
            unmapped,
            font: fonts.info(glyph),
            origin,
            dir,
            size,
            end: origin + dir * (advance * x_len),
            bounds: full.transform_rect_bbox(Rect::new(0.0, -200.0, advance, 800.0)),
            fill,
            invisible,
        })
    }

    pub(super) fn bounds(&self) -> Rect {
        self.bounds
    }

    fn run(&self, rise: f64) -> TextRun {
        TextRun {
            text: self.text.clone(),
            font_name: self.font.name.clone(),
            bold: self.font.bold,
            italic: self.font.italic,
            size: self.size,
            fill: self.fill,
            invisible: self.invisible,
            rise,
        }
    }

    fn joins(&self, run: &TextRun, run_key: u128, rise: f64) -> bool {
        let em = run.size.max(self.size);
        run_key == self.key
            && (run.size - self.size).abs() <= 1e-3 * em
            && (run.rise - rise).abs() <= 0.05 * em
            && run.fill == self.fill
            && run.invisible == self.invisible
    }
}

/// The line glyphs are being added to.
struct OpenLine {
    /// Index of the line in the page's items.
    index: usize,
    origin: Point,
    dir: Vec2,
    end: Point,
    size: f64,
    run_key: u128,
    ends_with_space: bool,
    /// The spaces inserted for a chain of equal wide gaps, while the glyphs since had no narrow
    /// gap.
    spaces: Vec<InsertedSpace>,
    /// The gap that letter spacing (`Tc`) leaves between the glyphs of this line, in points.
    tracking: Option<f64>,
}

/// A space inserted for a gap of `gap` points, at byte `at` of the text of run `run`.
struct InsertedSpace {
    run: usize,
    at: usize,
    gap: f64,
}

impl OpenLine {
    /// Whether `glyph` continues the line: same direction, a baseline within half an em (a
    /// superscript or subscript stays on its line), and a gap under an em.
    fn continues(&self, glyph: &TextGlyph) -> bool {
        let em = self.size.max(glyph.size);
        let gap = (glyph.origin - self.end).dot(self.dir);
        self.dir.dot(glyph.dir) > 0.9994 && self.rise(glyph).abs() <= 0.5 * em && (-0.5 * em..=em).contains(&gap)
    }

    /// How far `glyph`'s baseline lies above the line's, in points.
    fn rise(&self, glyph: &TextGlyph) -> f64 {
        // Page space has y down, so a baseline above the line's is a negative cross product.
        let rise = -self.dir.cross(glyph.origin - self.origin);
        if rise.abs() < 1e-3 * glyph.size { 0.0 } else { rise }
    }
}

/// Groups a page's glyphs into lines, in paint order.
#[derive(Default)]
pub(super) struct Lines {
    open: Option<OpenLine>,
}

impl Lines {
    /// Add `glyph` to the open line in `items`, or return the new line it starts, and how many
    /// bytes of text the glyph adds: its text, a space inserted before it, and the font name of
    /// each run it starts. The caller pushes a new line and reports its index with
    /// [`Lines::opened`].
    pub(super) fn append(&mut self, glyph: &TextGlyph, items: &mut [Item]) -> (Option<TextLine>, usize) {
        if let Some(open) = &mut self.open
            && open.continues(glyph)
            && let Some(Item::Text(line)) = items.get_mut(open.index)
        {
            let em = open.size.max(glyph.size);
            let rise = open.rise(glyph);
            let gap = (glyph.origin - open.end).dot(open.dir);
            let mut bytes = glyph.text.len();
            // Letter spacing leaves the same gap between glyphs, which isn't a word space. Equal
            // word gaps also come from justified `TJ` text, where a one-letter word makes two
            // equal gaps in a row, so only three equal wide gaps in a row (and later gaps like
            // them) count as letter spacing.
            let alike = |other: f64| (gap - other).abs() <= 0.05 * em;
            let mut wide = gap > 0.2 * em;
            if wide && open.tracking.is_some_and(alike) {
                wide = false;
            } else if wide && !open.spaces.last().is_none_or(|previous| alike(previous.gap)) {
                // A different gap starts a new chain.
                open.spaces.clear();
            } else if wide && open.spaces.len() + 1 >= TRACKING_GAPS {
                for space in open.spaces.drain(..).rev() {
                    if let Some(run) = line.runs.get_mut(space.run)
                        && run.text.get(space.at..).is_some_and(|rest| rest.starts_with(' '))
                    {
                        run.text.remove(space.at);
                    }
                }
                open.tracking = Some(gap);
                wide = false;
            }
            if !wide {
                open.spaces.clear();
            }
            let last_run = line.runs.len().saturating_sub(1);
            if wide
                && !open.ends_with_space
                && !glyph.text.starts_with(char::is_whitespace)
                && let Some(run) = line.runs.last_mut()
            {
                open.spaces.push(InsertedSpace { run: last_run, at: run.text.len(), gap });
                run.text.push(' ');
                bytes += 1;
            }
            match line.runs.last_mut() {
                Some(run) if glyph.joins(run, open.run_key, rise) => run.text.push_str(&glyph.text),
                _ => {
                    bytes = bytes.saturating_add(glyph.font.name.len());
                    line.runs.push(glyph.run(rise));
                }
            }
            line.bounds = line.bounds.union(glyph.bounds);
            open.end = glyph.end;
            open.size = glyph.size;
            open.run_key = glyph.key;
            open.ends_with_space = glyph.text.ends_with(char::is_whitespace);
            return (None, bytes);
        }
        self.open = None;
        let line = TextLine { runs: vec![glyph.run(0.0)], origin: glyph.origin, rotation: glyph.dir.atan2(), bounds: glyph.bounds };
        (Some(line), glyph.text.len().saturating_add(glyph.font.name.len()))
    }

    /// End the open line: what is drawn next goes in front of it.
    pub(super) fn close(&mut self) {
        self.open = None;
    }

    /// The line `glyph` started is at `index` in the page's items.
    pub(super) fn opened(&mut self, index: usize, glyph: &TextGlyph) {
        self.open = Some(OpenLine {
            index,
            origin: glyph.origin,
            dir: glyph.dir,
            end: glyph.end,
            size: glyph.size,
            run_key: glyph.key,
            ends_with_space: glyph.text.ends_with(char::is_whitespace),
            spaces: Vec::new(),
            tracking: None,
        });
    }

    /// Where the open line's last run is, as (item index, run index).
    pub(super) fn position(&self, items: &[Item]) -> Option<(usize, usize)> {
        let open = self.open.as_ref()?;
        let Some(Item::Text(line)) = items.get(open.index) else { return None };
        Some((open.index, line.runs.len().checked_sub(1)?))
    }
}
