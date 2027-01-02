//! `TextRun`, the one description of UI text for measure, layout and paint, and `TextLayout`, its laid-out form.

use crate::fonts::{FontRef, StackFacts};
use crate::runtime::egui::fonts as egui_fonts;
use crate::runtime::egui::memory::{self, FastMap};
use crate::runtime::egui::{LayerId, text_layout};
use crate::runtime::env::Env;
use crate::runtime::frame;
pub use crate::style::Span;
use crate::style::text_measure::{ReadingOrder, paragraph_job, span_format};
use crate::style::{DataColor, LetterCase, StyleColor, TextWeight, TypeRole, UiTokens};
use craft_behavior::layout_memory::measure_tolerance;
use craft_i18n::{Direction, Folder};
use craft_theme::variant::Tone;
use egui::epaint::text::{FontCacheRevision, LineBreakKind, LineBreaker as _, PlacedRow, SimpleLineBreaker};
use egui::text::{ByteIndex, LayoutJob, LayoutSection, TextWrapping};
use egui::{Color32, Context, Galley};
use std::borrow::Cow;
use std::hash::{Hash, Hasher};
use std::ops::Range;
use std::sync::{Arc, OnceLock};
use unicode_bidi::{BidiClass, bidi_class};

pub use super::wrap::Wrap;
pub use crate::style::HAlign;

/// The one description of UI text.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct TextRun<'a> {
    /// The styled stretches, in reading order, as they are written: a layout sets the capitals.
    pub spans: Vec<Span<'a>>,
    /// The type role.
    pub role: TypeRole,
    /// The colour; `None` takes the surface's ink.
    pub color: Option<StyleColor>,
    /// How the run fits its room.
    pub wrap: Wrap,
    /// Laid out left to right whatever the env's direction (a chord).
    pub ltr: bool,
    /// Where the lines sit within the run's width.
    pub align: HAlign,
    /// The angle the run is painted at, in radians clockwise about the top-left corner of its layout. Layout and
    /// measure see the unrotated run.
    pub rotation: f32,
    /// The colour of the link spans; `None` takes the link look's.
    pub link_color: Option<Color32>,
    /// The factor on the role's size the run is set at: 1 but in a zoomed view that holds a text's size on screen. The
    /// factor of the run's look multiplies with it.
    pub size_scale: f32,
    /// The look's own factor on the role's size ([`look`](Self::look)).
    pub(super) look_scale: f32,
    /// The weight the look sets the run in, but for the spans that are semibold themselves.
    pub(super) weight: Option<TextWeight>,
    /// The letter case the look sets; `None` takes the role's.
    pub(super) case: Option<LetterCase>,
    /// The family every span is set in, in place of the role's face; `None` takes the role's.
    pub font: Option<FontRef>,
    /// The height of a line as a multiple of its font's row height, which counts as no taller than the role's line
    /// height; `None` is one row.
    pub line_spacing: Option<f32>,
}

impl<'a> TextRun<'a> {
    /// The characters a run that elides keeps before its ellipsis at its least, its readable least: a row narrows
    /// such a run no further, and scrolls or drops it instead. A run of no more than one character beyond them (5 or
    /// fewer) never elides. White space before the ellipsis is cut with it.
    pub const READABLE_CHARACTERS: usize = 4;

    /// A one-span run in the label role.
    pub fn new(text: impl Into<Cow<'a, str>>) -> Self {
        TextRun {
            spans: vec![Span::new(text)],
            role: TypeRole::Label,
            color: None,
            wrap: Wrap::Line,
            ltr: false,
            align: HAlign::Start,
            rotation: 0.0,
            link_color: None,
            size_scale: 1.0,
            look_scale: 1.0,
            weight: None,
            case: None,
            font: None,
            line_spacing: None,
        }
    }

    /// A run of `spans`.
    pub fn spans(spans: Vec<Span<'a>>) -> Self {
        TextRun { spans, ..TextRun::new("") }
    }

    /// `text` with its character `at` underlined, as a mnemonic shows while it is in use; all of `text` plain when
    /// `at` is `None` or past its end.
    pub fn mnemonic(text: &'a str, at: Option<usize>) -> Self {
        let Some((start, letter)) = at.and_then(|at| text.char_indices().nth(at)) else { return TextRun::new(text) };
        let end = start + letter.len_utf8();
        let spans = [Span::new(&text[..start]), Span::new(&text[start..end]).underline(), Span::new(&text[end..])];
        TextRun::spans(spans.into_iter().filter(|span| !span.text.is_empty()).collect())
    }

    /// Sets the type role.
    #[inline]
    pub fn role(mut self, role: TypeRole) -> Self {
        self.role = role;
        self
    }

    /// Sets everything a style says about a text but its colour, which depends on the state (`cx.resolve(&look.color)`):
    /// role, letter case, weight, size, strike, alignment, family and line spacing. The look's factor on the size
    /// multiplies with the run's own ([`size_scale`](Self::size_scale)), whichever is set first. An alignment, a family
    /// and a line spacing the look leaves unset stay the run's.
    #[inline]
    pub fn look(mut self, look: &crate::style::TextLook) -> Self {
        // design: allow[style/text-role](the one place a run takes a look apart)
        self.role = look.role;
        self.look_scale = look.factor();
        self.weight = look.weight;
        self.align = look.align.unwrap_or(self.align);
        self.line_spacing = look.line_spacing.or(self.line_spacing);
        if let Some(font) = &look.font {
            self.font = Some(font.clone());
        }
        if look.strike {
            self.strike();
        }
        self.case = look.case;
        self
    }

    // Apart from `look`, which every text passes through and few strike.
    #[cold]
    fn strike(&mut self) {
        for span in &mut self.spans {
            span.strikethrough = true;
        }
    }

    /// Whether the run shows in capitals: its look says so, or its role where the look names no case.
    fn in_capitals(&self) -> bool {
        self.case.unwrap_or(self.role.letter_case()) == LetterCase::Upper
    }

    /// This run with its capitals written out, by the rules of the interface's language.
    // Apart from the layout, which every text passes through and few in capitals.
    #[cold]
    fn capitalized(&self, folder: Folder) -> TextRun<'a> {
        let mut run = self.clone();
        for span in &mut run.spans {
            span.text = Cow::Owned(folder.to_upper(&span.text));
        }
        run.case = Some(LetterCase::AsWritten);
        run
    }

    /// This run without the capitals its look sets: a text the user selects and copies is its letters. The capitals of its
    /// role stay.
    pub(crate) fn as_written(&self) -> Cow<'_, TextRun<'a>> {
        match self.case {
            Some(LetterCase::Upper) => Cow::Owned(TextRun { case: None, ..self.clone() }),
            _ => Cow::Borrowed(self),
        }
    }

    /// Sets the colour of the run's link spans.
    pub fn link_color(mut self, color: Color32) -> Self {
        self.link_color = Some(color);
        self
    }

    /// Sets the colour.
    #[inline]
    pub fn color(mut self, color: StyleColor) -> Self {
        self.color = Some(color);
        self
    }

    /// Sets the colour from data, painted as given: text drawn over document content (a smart guide's label in the
    /// guide's colour), whose colour belongs to the document and not to a state. It fills the colour slot of
    /// [`color`](Self::color), as [`IconSpec::data_color`](super::IconSpec::data_color) does for an icon.
    pub fn data_color(mut self, color: DataColor) -> Self {
        self.color = Some(StyleColor(color.0));
        self
    }

    /// Sets how the run fits its room.
    #[inline]
    pub fn wrap(mut self, wrap: Wrap) -> Self {
        self.wrap = wrap;
        self
    }

    /// Sets where the lines sit within the run's width, and where `Draw::text` places the run in its rect.
    #[inline]
    pub fn align(mut self, align: HAlign) -> Self {
        self.align = align;
        self
    }

    /// Sets the angle the run is painted at, in radians clockwise about the top-left corner of its layout.
    pub fn rotated(mut self, radians: f32) -> Self {
        self.rotation = radians;
        self
    }

    /// Sets the run at `scale` times its role's size: a zoomed view's text that keeps a readable size on screen
    /// draws at the zoom's inverse within its bounds. It multiplies with the factor of the run's look
    /// ([`look`](Self::look)), whichever is set first; a second `size_scale` replaces the first.
    pub fn size_scale(mut self, scale: f32) -> Self {
        self.size_scale = scale;
        self
    }

    /// The factor on the role's size the run is laid out at: its own and its look's.
    pub(super) fn scale(&self) -> f32 {
        self.size_scale * self.look_scale
    }

    /// Sets every span, strong and monospace ones too, in the family `font` in place of the role's face, at the size it
    /// has without it: a component measures an edited text whose family is the caller's own
    /// ([`TextOptions::font`](super::TextOptions::font)). Its lines are no higher than the line height of the role that
    /// gives the size, at the run's scale. A family egui has no face for falls back to the role's face, as the text part
    /// does.
    pub fn font(mut self, font: FontRef) -> Self {
        self.font = Some(font);
        self
    }

    /// Sets the lines `spacing` times as tall as their font's row height, in whole points: a component measures an edited
    /// text whose line spacing is the caller's own ([`TextOptions::line_spacing`](super::TextOptions::line_spacing)). A
    /// row taller than the role's line height counts as that high. A spacing that is not finite or not above zero sets
    /// none.
    pub fn line_spacing(mut self, spacing: f32) -> Self {
        self.line_spacing = Some(spacing);
        self
    }

    /// Cuts the run with an ellipsis at the end.
    #[inline]
    pub fn elide(self) -> Self {
        self.wrap(Wrap::Elide)
    }

    /// The text of every span, joined: in capitals where the run shows in capitals, by the rules most languages share.
    /// [`text_shown`](Self::text_shown) follows the interface's language.
    pub fn full_text(&self) -> String {
        self.joined(craft_i18n::to_display_upper)
    }

    /// The words of the run, each a run of its own in the style of the spans it is in. A no-break space ends no word.
    pub(crate) fn words(&self) -> Vec<TextRun<'_>> {
        let words = words_of(self.spans.iter().map(|span| span.text.as_ref()));
        let part = |(at, range): (usize, Range<usize>)| {
            let span = self.spans.get(at)?;
            Some(span.with_text(span.text.get(range)?))
        };
        let word = |parts: Vec<(usize, Range<usize>)>| TextRun {
            spans: parts.into_iter().filter_map(part).collect(),
            role: self.role,
            color: self.color,
            wrap: self.wrap,
            ltr: self.ltr,
            align: self.align,
            rotation: self.rotation,
            link_color: self.link_color,
            size_scale: self.size_scale,
            look_scale: self.look_scale,
            weight: self.weight,
            case: self.case,
            font: self.font.clone(),
            line_spacing: self.line_spacing,
        };
        words.into_iter().map(word).collect()
    }

    /// The text of every span, joined, in the capitals a layout shows it in where the interface's language is `folder`'s.
    #[doc(hidden)]
    pub fn text_shown(&self, folder: Folder) -> String {
        self.joined(|text| folder.to_upper(text))
    }

    fn joined(&self, upper: impl FnOnce(&str) -> String) -> String {
        let text: String = self.spans.iter().map(|s| s.text.as_ref()).collect();
        if self.in_capitals() { upper(&text) } else { text }
    }

    /// The text of a run that is not in capitals. Borrows the common single-span case; only a multi-span run needs joining.
    fn full_text_cow(&self) -> Cow<'_, str> {
        debug_assert!(!self.in_capitals(), "a layout writes the capitals out first");
        match self.spans.as_slice() {
            [span] => Cow::Borrowed(&span.text),
            _ => Cow::Owned(self.full_text()),
        }
    }
}

impl Span<'_> {
    fn with_text<'a>(&self, text: &'a str) -> Span<'a> {
        Span {
            text: Cow::Borrowed(text),
            italic: self.italic,
            tabular: self.tabular,
            mono: self.mono,
            role_size: self.role_size,
            muted: self.muted,
            shortcut: self.shortcut,
            highlight: self.highlight,
            underline: self.underline,
            strikethrough: self.strikethrough,
            strong: self.strong,
            link: self.link,
            flag: self.flag,
            apart: self.apart,
        }
    }
}

/// The words of the text that `pieces` join to, each as the parts of the pieces it covers (a piece's index and the bytes
/// of it). A line breaks after white space other than a no-break space, so a word can go on into the next piece. Where it
/// also breaks between two characters (Chinese and Japanese), a word between such breaks has at least four characters.
/// The last word before white space or the end of the text can be shorter. A fallback break, as after a hyphen, ends
/// no word. The breaks are those of the default line breaker: a `Context` does not tell of another one set on it.
pub(super) fn words_of<'p>(pieces: impl Iterator<Item = &'p str>) -> Vec<Vec<(usize, Range<usize>)>> {
    let mut text = String::new();
    let starts: Vec<usize> = pieces
        .map(|piece| {
            let start = text.len();
            text.push_str(piece);
            start
        })
        .collect();
    let mut breaks = Vec::new();
    SimpleLineBreaker.line_breaks(&text, None, &mut breaks);
    let ends = breaks.iter().filter(|at| at.kind == LineBreakKind::Soft { penalty: 0 }).map(|at| at.offset).chain([text.len()]);
    let space = |c: char| c.is_whitespace() && c != '\u{a0}';
    let mut words = Vec::new();
    let mut start = 0;
    // The piece the next word starts in, or one before it.
    let mut first = 0;
    for end in ends {
        let Some(line) = text.get(start..end) else { continue };
        let word = line.trim_matches(space);
        let between = end < text.len() && !line.ends_with(space);
        if between && word.chars().count() < TextRun::READABLE_CHARACTERS {
            continue;
        }
        let from = start + (line.len() - line.trim_start_matches(space).len());
        start = end;
        if word.is_empty() {
            continue;
        }
        let to = from + word.len();
        while starts.get(first + 1).is_some_and(|next| *next <= from) {
            first += 1;
        }
        let covered = starts.iter().enumerate().skip(first).take_while(|(_, piece)| **piece < to);
        let parts = covered.filter_map(|(at, piece)| {
            let piece_end = starts.get(at + 1).copied().unwrap_or(text.len());
            let (part, part_end) = (from.max(*piece), to.min(piece_end));
            (part < part_end).then(|| (at, part - piece..part_end - piece))
        });
        words.push(parts.collect());
    }
    words
}

#[cfg(all(feature = "testing", any(test, feature = "suite")))]
pub(crate) mod word_trials {
    use super::words_of;
    use crate::testing::trial;

    #[trial]
    fn a_word_goes_on_across_pieces_and_no_break_spaces() {
        let words = |pieces: &[&str]| -> Vec<String> {
            words_of(pieces.iter().copied()).into_iter().map(|parts| parts.into_iter().map(|(at, range)| &pieces[at][range]).collect()).collect()
        };
        assert_eq!(words(&["see the ", "style\u{a0}guide", ". Then\n", "", " go"]), ["see", "the", "style\u{a0}guide.", "Then", "go"]);
        assert_eq!(words(&["a well-known/path"]), ["a", "well-known/path"]);
        // Characters a line breaks between: no word of fewer than four, and none that starts with a closing mark.
        assert_eq!(words(&["書類を", "保存する。次へ"]), ["書類を保", "存する。", "次へ"]);
        assert_eq!(words(&["", " "]), Vec::<String>::new());
    }
}

/// The galley moved so its rect starts at x = 0:egui anchors a centred or right-aligned galley at its centre or
/// right edge, while every caller places a layout by its top-left corner.
pub(super) fn anchored_at_start(mut galley: Arc<Galley>) -> Arc<Galley> {
    let shift = -galley.rect.min.x;
    if shift == 0.0 {
        return galley;
    }
    let galley_mut = Arc::make_mut(&mut galley);
    let by = egui::vec2(shift, 0.0);
    for placed in &mut galley_mut.rows {
        placed.pos.x += shift;
    }
    galley_mut.rect = galley_mut.rect.translate(by);
    galley_mut.mesh_bounds = galley_mut.mesh_bounds.translate(by);
    galley
}

/// The galley with each row placed within the widest one by `align`: at the left edge or the right, the centre, with
/// Start and End swapping sides in a right-to-left paragraph. One rule for both directions, so a run measures the same
/// by direction. The rect of the galley already spans its widest row. Rows that start at the right edge then
/// move left by what they draw past it ([`pixels_past_edge`]), where their first letter would be cut. A turned run's rows
/// move too: they move along the run, whose length is the room its caller gives it.
pub(super) fn aligned_rows(mut galley: Arc<Galley>, align: HAlign, rtl: bool, pixels_per_point: f32) -> Arc<Galley> {
    let share = free_room_before(align, rtl);
    let width = galley.rect.width();
    if share == 0.0 {
        return galley;
    }
    let starts_right = starts_right(align, rtl);
    let at = |placed: &PlacedRow| row_start(placed, width, share, starts_right, pixels_per_point);
    if galley.rows.iter().all(|placed| placed.pos.x == at(placed)) {
        return galley;
    }
    let galley_mut = Arc::make_mut(&mut galley);
    for placed in &mut galley_mut.rows {
        placed.pos.x = at(placed);
    }
    galley_mut.mesh_bounds = rows_bounds(&galley_mut.rows);
    galley
}

/// Whether rows aligned by `align` start at the right edge as right-to-left text does ([`aligned_rows`]).
pub(super) fn starts_right(align: HAlign, rtl: bool) -> bool {
    rtl && align == HAlign::Start
}

/// Where the row `placed` starts in a text `width` points wide, with `share` of the free room before it, on a whole pixel.
/// One that `starts_right` moves left by what it draws past the right edge.
fn row_start(placed: &PlacedRow, width: f32, share: f32, starts_right: bool, pixels_per_point: f32) -> f32 {
    let start = ((width - placed.size.x).max(0.0) * share * pixels_per_point).round();
    let past = if starts_right { pixels_past_edge(placed, start, width * pixels_per_point, pixels_per_point) } else { 0.0 };
    (start - past) / pixels_per_point
}

/// What `rows` draw at their places, which a galley whose rows have moved keeps as its `mesh_bounds`.
fn rows_bounds(rows: &[PlacedRow]) -> egui::Rect {
    let bounds = |placed: &PlacedRow| placed.visuals.mesh_bounds.translate(placed.pos.to_vec2());
    rows.iter().map(bounds).fold(egui::Rect::NOTHING, egui::Rect::union)
}

/// How many whole pixels a row of a right-to-left paragraph that starts at pixel `start` moves left so its first letter
/// is whole in a text `width` pixels wide. Glyphs are drawn on whole pixels, so a row can reach a pixel or two past the
/// width its advances add up to. A row without right-to-left letters reads from the left, so it moves only into the room
/// before it. The result does not depend on where the text is painted or on its clip, so the edge counts as the whole
/// pixels of `width`. The rest of a pixel shows only at some places. There `Draw` moves text that now starts before its
/// rect back into that pixel.
fn pixels_past_edge(placed: &PlacedRow, start: f32, width: f32, pixels_per_point: f32) -> f32 {
    let glyphs = drawn(placed) * pixels_per_point;
    let past = (start + glyphs.max - (width + PIXEL_ERROR).floor() - PIXEL_ERROR).ceil().max(0.0);
    if past == 0.0 || placed.glyphs.iter().any(|glyph| glyph.is_rtl() && glyph.chr.is_alphabetic()) {
        return past;
    }
    past.min((start + glyphs.min + PIXEL_ERROR).floor().max(0.0))
}

/// The width the glyphs of `galley` cover, from the galley's origin, without highlights and lines; `Rangef::NOTHING` for
/// a galley that draws none.
pub(super) fn drawn_range(galley: &Galley) -> egui::Rangef {
    galley.rows.iter().fold(egui::Rangef::NOTHING, |range, placed| {
        let row = drawn(placed);
        egui::Rangef::new(range.min.min(placed.pos.x + row.min), range.max.max(placed.pos.x + row.max))
    })
}

/// The width the glyphs of a row cover, from the row's left edge, without its highlights and lines; `Rangef::NOTHING`
/// for a row that draws none.
fn drawn(placed: &PlacedRow) -> egui::Rangef {
    let visuals = &placed.visuals;
    let glyphs = visuals.mesh.vertices.get(visuals.glyph_vertex_range.clone()).unwrap_or_default();
    glyphs.iter().fold(egui::Rangef::NOTHING, |range, vertex| egui::Rangef::new(range.min.min(vertex.pos.x), range.max.max(vertex.pos.x)))
}

/// How far float error may leave a count of pixels from the whole number it stands for.
const PIXEL_ERROR: f32 = 0.01;

/// `galley` laid out again at `scale` times its sizes, for a layer that shows its points `scale` times larger (a zoomed
/// canvas body): egui rasterises glyphs at the layout's size and the layer transform only stretches the mesh, so the
/// text is drawn at the size it shows at and the caller shrinks it back by `1 / scale`. The rows keep the places the
/// first layout gave them (its alignment), scaled. Rows that start at the right edge (`starts_right`) are placed there
/// again by their own glyphs, which can reach further past the edge than the first layout's do, or less far. `order` is
/// the layout's own ([`TextLayout::order`]). `None` when the two layouts break into different rows, so the caller paints
/// `galley` itself.
pub(crate) fn galley_at_scale(ctx: &Context, galley: &Galley, order: Option<&ReadingOrder>, scale: f32, starts_right: bool) -> Option<Arc<Galley>> {
    let mut job = (*galley.job).clone();
    for section in &mut job.sections {
        section.leading_space *= scale;
        let format = &mut section.format;
        format.font_id.size *= scale;
        format.extra_letter_spacing *= scale;
        format.line_height = format.line_height.map(|height| height * scale);
        format.expand_bg *= scale;
        format.underline.width *= scale;
        format.strikethrough.width *= scale;
    }
    job.first_row_min_height *= scale;
    // Glyph advances do not scale exactly (hinting snaps them), so the room scaled alone can break the text elsewhere:
    // the nearest room that keeps every row's glyph count is taken, and none keeps the unzoomed layout.
    let width = job.wrap.max_width * scale;
    let same_rows =
        |laid: &Galley| laid.rows.len() == galley.rows.len() && laid.rows.iter().zip(&galley.rows).all(|(a, b)| a.glyphs.len() == b.glyphs.len());
    let mut scaled = None;
    for slack in [1.0_f32, 1.02, 0.98, 1.05, 0.95, 1.1, 0.9] {
        let mut tried = job.clone();
        tried.wrap.max_width = width * slack;
        let laid = match order {
            Some(order) => text_layout::layout_paragraphs(ctx, tried, order),
            None => text_layout::layout(ctx, tried),
        };
        if same_rows(&laid) {
            scaled = Some(laid);
            break;
        }
    }
    let mut scaled = scaled?;
    let scaled_mut = Arc::make_mut(&mut scaled);
    let (room, pixels_per_point) = (galley.rect.width() * scale, ctx.pixels_per_point());
    for (row, first) in scaled_mut.rows.iter_mut().zip(&galley.rows) {
        let x = if starts_right { row_start(row, room, 1.0, true, pixels_per_point) } else { first.pos.x * scale };
        row.pos = egui::pos2(x, first.pos.y * scale);
    }
    scaled_mut.mesh_bounds = rows_bounds(&scaled_mut.rows);
    Some(scaled)
}

/// The share of the free room that sits before text aligned by `align`: 0 at the left edge, 1 at the right. The one
/// rule for rows within a run and for a laid-out block within its rect.
pub(super) fn free_room_before(align: HAlign, rtl: bool) -> f32 {
    match (align, rtl) {
        (HAlign::Center, _) => 0.5,
        (HAlign::Start, true) | (HAlign::End, false) => 1.0,
        _ => 0.0,
    }
}

/// The first row of `galley` that ends inside a word: a letter or digit of a spaced script on each side of the row's
/// end, and no line break between them. Word wrapping splits a word that way only when it is wider than the room. The
/// character before the end is the base of the row's last character cluster, before any combining marks on it.
/// The check reads the next character from the original text.
fn word_cut_row(galley: &Galley) -> Option<usize> {
    let mut text = galley.job.text.chars();
    galley.rows.windows(2).position(|pair| {
        for _ in 0..pair[0].row.glyphs.len() {
            let _ = text.next();
        }
        if pair[0].ends_with_newline {
            let _ = text.next();
            return false;
        }
        let before = pair[0].row.glyphs.iter().rev().map(|glyph| glyph.chr).find(|&c| bidi_class(c) != BidiClass::NSM);
        let (Some(before), Some(after)) = (before, text.clone().next()) else { return false };
        spaced_word_char(before) && spaced_word_char(after)
    })
}

/// A letter or digit of a script that separates its words with spaces. Chinese, Japanese, Korean, Yi, Thai, Lao,
/// Tibetan, Myanmar and Khmer text may wrap between any two of its characters, so those scripts are left out.
fn spaced_word_char(c: char) -> bool {
    c.is_alphanumeric()
        && !matches!(
            c,
            '\u{0E00}'..='\u{0FFF}'
                | '\u{1000}'..='\u{109F}'
                | '\u{1100}'..='\u{11FF}'
                | '\u{1780}'..='\u{17FF}'
                | '\u{2E80}'..='\u{A4CF}'
                | '\u{A960}'..='\u{A97F}'
                | '\u{A9E0}'..='\u{A9FF}'
                | '\u{AA60}'..='\u{AA7F}'
                | '\u{AC00}'..='\u{D7FF}'
                | '\u{F900}'..='\u{FAFF}'
                | '\u{FF66}'..='\u{FF9F}'
                | '\u{FFA0}'..='\u{FFDC}'
                | '\u{116D0}'..='\u{116FF}'
                | '\u{1AFF0}'..='\u{1B16F}'
                | '\u{20000}'..='\u{3FFFF}'
        )
}

/// What a layout reads from the env: the tokens, the direction and the ink colour.
#[derive(Clone, Copy)]
pub(crate) struct TextEnv<'a> {
    pub tokens: &'a UiTokens,
    pub direction: Direction,
    pub ink: Color32,
    /// The font stack of the context, read once for the layout.
    pub fonts: StackFacts,
}

/// The baseline of a control's line of `role` at `scale` times its size whose centre line lies at `centre`: where a
/// one-line text of `role` in its own face sits with its row centred on the centre line, as `Draw::text` centres a line
/// in a taller rect. Every text in the line sits on it, whatever its face or size: a select's face, a field's mono
/// digits and the smaller unit after them. A text part set at a size of the caller's own is the one text that centres
/// its own row on its part instead, since a row taller than the role's would carry the part's text out of it
/// (`TextOptions::size`).
pub(crate) fn line_baseline(ctx: &Context, env: &TextEnv<'_>, role: TypeRole, scale: f32, centre: f32) -> f32 {
    let line = TextRun::new("x").role(role).size_scale(scale).layout(ctx, env, f32::INFINITY);
    centre - line.size().y / 2.0 + line.first_baseline
}

/// A bounded per-context cache. Equality compares the complete input, rather than trusting a hash collision.
#[derive(Clone)]
struct LayoutKey {
    run: TextRun<'static>,
    host: Option<u64>,
    tokens: u64,
    token_values: UiTokens,
    direction: Direction,
    ink: Color32,
    fonts: StackFacts,
    width: u32,
    scale: u32,
}

/// A lookup borrows the spans; only a new cache entry copies their text.
struct LayoutQuery<'a> {
    /// [`LayoutQuery::content_hash`], computed once when the query is built.
    hash: u64,
    run: &'a TextRun<'a>,
    /// The generation of the host whose language a run in capitals follows; `None` for any other run and without a host.
    host: Option<u64>,
    tokens: u64,
    token_values: &'a UiTokens,
    direction: Direction,
    ink: Color32,
    fonts: StackFacts,
    width: u32,
    scale: u32,
    /// How many times [`LayoutQuery::content_hash`] has hashed this query.
    #[cfg(all(feature = "testing", any(test, feature = "suite")))]
    hashes: std::cell::Cell<u32>,
}

struct CachedText {
    key: LayoutKey,
    layout: Option<Arc<TextLayout>>,
    least: Option<f32>,
    /// The frame that last read or wrote the entry.
    used: u64,
    /// What the entry retains, as [`retained_bytes`] estimates it.
    bytes: usize,
}

/// Frames an unused layout survives so a replayed body can still reuse it after egui evicts its galley.
const UNUSED_FRAMES: u64 = 60;
/// The most the memo retains in all, as [`retained_bytes`] estimates it: the per-entry caps in `put` bound one
/// entry, this bounds many wide paragraphs at many widths.
const BUDGET_BYTES: usize = 32 * 1024 * 1024;
/// Where an eviction over the budget stops, below the budget so that one eviction covers many new entries.
const EVICT_TO_BYTES: usize = BUDGET_BYTES / 4 * 3;

#[derive(Default)]
struct TextMemo {
    /// Keyed by [`LayoutQuery::bucket`], which is a hash already.
    entries: FastMap<u64, Vec<CachedText>>,
    /// The sum of the entries' `bytes`.
    bytes: usize,
    /// The outermost frame of the last access, shared by all windows.
    frame: u64,
    /// Lower bound on the last use of every retained layout.
    oldest: u64,
    generation: u64,
    font_revision: Option<FontCacheRevision>,
}

fn with_memo<R>(ctx: &Context, f: impl FnOnce(&mut TextMemo) -> R) -> R {
    // A cache hit must defer same-pass font changes just like a fresh layout
    let font_revision = ctx.fonts_mut(|fonts| fonts.cache_revision_and_mark_used());

    // Child pass numbers start at zero, but the cache spans all viewports
    let frame = if frame::running(ctx).is_some() { frame::outermost_frames(ctx) } else { ctx.cumulative_frame_nr_for(egui::ViewportId::ROOT) };

    memory::with::<TextMemo, _>(ctx, |memo| {
        if memo.font_revision.as_ref() != Some(&font_revision) {
            memo.entries.clear();
            memo.bytes = 0;
            memo.generation = memo.generation.wrapping_add(1);
            memo.font_revision = Some(font_revision);
        }

        if memo.frame != frame {
            memo.frame = frame;
            memo.oldest = memo.oldest.min(frame);
            if frame.saturating_sub(memo.oldest) >= UNUSED_FRAMES {
                memo.retain(|entry| frame.saturating_sub(entry.used) < UNUSED_FRAMES);
            }
        }

        f(memo)
    })
}

/// What a memo entry keeps alive: its key's text, and its galley's text, glyphs and mesh.
fn retained_bytes(key: &LayoutKey, layout: Option<&TextLayout>) -> usize {
    use egui::epaint::Vertex;
    use egui::epaint::text::Glyph;
    use std::mem::size_of;
    let text: usize = key.run.spans.iter().map(|span| size_of::<Span<'_>>() + span.text.len()).sum();
    let galley = layout.map_or(0, |layout| {
        let galley = &layout.galley;
        let glyphs: usize = galley.rows.iter().map(|placed| placed.row.glyphs.len()).sum();
        galley.job.text.len()
            + galley.job.sections.len() * size_of::<LayoutSection>()
            + glyphs * size_of::<Glyph>()
            + galley.num_vertices * size_of::<Vertex>()
            + galley.num_indices * size_of::<u32>()
            + layout.full.as_ref().map_or(0, |full| full.len())
            + layout.flags.capacity() * size_of::<(Range<usize>, Tone)>()
            + match &layout.order {
                Some(ReadingOrder::Each(each)) => size_of_val::<[Direction]>(each),
                _ => 0,
            }
    });
    size_of::<CachedText>() + text + galley
}

impl LayoutQuery<'_> {
    // Equality checks the remaining fields and resolves collisions
    fn content_hash(&self) -> u64 {
        #[cfg(all(feature = "testing", any(test, feature = "suite")))]
        self.hashes.set(self.hashes.get() + 1);
        let mut hash = std::collections::hash_map::DefaultHasher::new();
        for span in &self.run.spans {
            span.text.hash(&mut hash);
        }
        self.run.role.hash(&mut hash);
        self.tokens.hash(&mut hash);
        self.direction.hash(&mut hash);
        self.scale.hash(&mut hash);
        hash.finish()
    }

    /// Fold in the room separately: looking up both the natural width and a cut need only hash the text once.
    fn bucket(&self) -> u64 {
        if self.width == f32::INFINITY.to_bits() {
            return self.hash;
        }

        let mut hash = std::collections::hash_map::DefaultHasher::new();
        (self.hash, self.width).hash(&mut hash);
        hash.finish()
    }

    fn matches(&self, key: &LayoutKey) -> bool {
        key.run == *self.run
            && key.host == self.host
            && key.tokens == self.tokens
            && key.token_values.same_source_tokens(self.token_values)
            && key.direction == self.direction
            && key.ink == self.ink
            && key.fonts == self.fonts
            && key.width == self.width
            && key.scale == self.scale
    }

    fn owned(&self) -> LayoutKey {
        let spans = self
            .run
            .spans
            .iter()
            .map(|span| Span {
                text: Cow::Owned(span.text.to_string()),
                italic: span.italic,
                tabular: span.tabular,
                mono: span.mono,
                role_size: span.role_size,
                muted: span.muted,
                shortcut: span.shortcut,
                highlight: span.highlight,
                underline: span.underline,
                strikethrough: span.strikethrough,
                strong: span.strong,
                link: span.link,
                flag: span.flag,
                apart: span.apart,
            })
            .collect();
        LayoutKey {
            run: TextRun {
                spans,
                role: self.run.role,
                color: self.run.color,
                wrap: self.run.wrap,
                ltr: self.run.ltr,
                align: self.run.align,
                rotation: self.run.rotation,
                link_color: self.run.link_color,
                size_scale: self.run.size_scale,
                look_scale: self.run.look_scale,
                weight: self.run.weight,
                case: self.run.case,
                font: self.run.font.clone(),
                line_spacing: self.run.line_spacing,
            },
            host: self.host,
            tokens: self.tokens,
            token_values: self.token_values.clone(),
            direction: self.direction,
            ink: self.ink,
            fonts: self.fonts,
            width: self.width,
            scale: self.scale,
        }
    }
}

impl TextMemo {
    /// The entry for `key`, marked as used in this frame.
    fn get(&mut self, key: &LayoutQuery<'_>) -> Option<&CachedText> {
        let frame = self.frame;
        let entry = self.entries.get_mut(&key.bucket())?.iter_mut().find(|entry| key.matches(&entry.key))?;
        entry.used = frame;
        Some(entry)
    }

    fn put(&mut self, key: &LayoutQuery<'_>, layout: Option<Arc<TextLayout>>, least: Option<f32>) {
        // Keep large document galleys out of the label cache
        if key.run.spans.len() > 1024 || key.run.spans.iter().fold(0usize, |len, span| len.saturating_add(span.text.len())) > 16 * 1024 {
            return;
        }

        let hash = key.bucket();
        let frame = self.frame;
        if let Some(entry) = self.entries.get_mut(&hash).and_then(|bucket| bucket.iter_mut().find(|entry| key.matches(&entry.key))) {
            if layout.is_some() {
                entry.layout = layout;
            }
            if least.is_some() {
                entry.least = least;
            }
            entry.used = frame;
            let bytes = retained_bytes(&entry.key, entry.layout.as_deref());
            self.bytes = self.bytes - entry.bytes + bytes;
            entry.bytes = bytes;
            return;
        }

        let key = key.owned();
        let bytes = retained_bytes(&key, layout.as_deref());
        if self.bytes + bytes > BUDGET_BYTES {
            self.evict_to(EVICT_TO_BYTES.saturating_sub(bytes));
        }
        self.bytes += bytes;
        self.entries.entry(hash).or_default().push(CachedText { key, layout, least, used: frame, bytes });
    }

    /// Drops the least recently used entries until the memo retains no more than `bytes`.
    fn evict_to(&mut self, bytes: usize) {
        let mut ages: Vec<(u64, usize)> = self.entries.values().flatten().map(|entry| (entry.used, entry.bytes)).collect();
        ages.sort_unstable_by_key(|&(used, _)| used);
        let mut left = self.bytes;
        let mut last = None;
        for (used, size) in ages {
            if left <= bytes {
                break;
            }
            left -= size;
            last = Some(used);
        }
        if let Some(last) = last {
            self.retain(|entry| entry.used > last);
        }
    }

    fn retain(&mut self, keep: impl Fn(&CachedText) -> bool) {
        let mut bytes = 0;
        let mut oldest = self.frame;

        self.entries.retain(|_, bucket| {
            bucket.retain(|entry| keep(entry));
            for entry in bucket.iter() {
                bytes += entry.bytes;
                oldest = oldest.min(entry.used);
            }
            !bucket.is_empty()
        });

        self.bytes = bytes;
        self.oldest = oldest;
    }

    #[cfg(all(feature = "testing", any(test, feature = "suite")))]
    fn len(&self) -> usize {
        self.entries.values().map(Vec::len).sum()
    }
}

impl TextRun<'_> {
    /// The run without the family egui has no face for in this pass and without the line spacing no text can take;
    /// `None` when it has neither. The memo keys a run by the font it is laid out in: a family served later changes no
    /// font revision, so an entry made while it was missing must not answer for it.
    #[inline]
    fn with_usable_type(&self, ctx: &Context) -> Option<Self> {
        if self.font.is_none() && self.line_spacing.is_none() { None } else { self.with_usable_own_type(ctx) }
    }

    // Apart from `with_usable_type`, which every layout passes through and few runs have a type of their own.
    #[cold]
    fn with_usable_own_type(&self, ctx: &Context) -> Option<Self> {
        let font = self.font.as_ref().filter(|font| egui_fonts::has_family(ctx, font));
        let line_spacing = self.line_spacing.and_then(text_layout::usable_spacing);
        if font.is_some() == self.font.is_some() && line_spacing.is_some() == self.line_spacing.is_some() {
            return None;
        }
        Some(TextRun { font: font.cloned(), line_spacing, ..self.clone() })
    }

    /// All inputs read by `job`, the cutting and row-alignment steps.
    fn layout_key<'a>(&'a self, ctx: &Context, env: &'a TextEnv<'_>, max_width: f32) -> LayoutQuery<'a> {
        let mut query = LayoutQuery {
            hash: 0,
            run: self,
            host: if self.in_capitals() { Env::host_of(ctx).map(|host| host.generation()) } else { None },
            tokens: env.tokens.key(),
            token_values: env.tokens,
            direction: env.direction,
            ink: env.ink,
            fonts: env.fonts,

            // A single line ignores the offered width
            width: if self.wrap == Wrap::Line { f32::INFINITY } else { max_width }.to_bits(),
            scale: ctx.pixels_per_point().to_bits(),
            #[cfg(all(feature = "testing", any(test, feature = "suite")))]
            hashes: std::cell::Cell::new(0),
        };
        query.hash = query.content_hash();
        query
    }

    /// The one text layout behind `MeasureCx::layout`, `PartsCx::layout`, `TextParts::layout` and `Draw::text`: the
    /// paragraph direction comes from the run and the caller's env, so measure and paint agree. `max_width` is the room; a
    /// `Line` run ignores it.
    pub(crate) fn layout(&self, ctx: &Context, env: &TextEnv<'_>, max_width: f32) -> TextLayout {
        if let Some(run) = self.with_usable_type(ctx) {
            return run.layout(ctx, env, max_width);
        }

        let mut key = self.layout_key(ctx, env, max_width);
        let (cached, generation) = with_memo(ctx, |memo| {
            // Fitting widths share the natural layout used by the least-width measurement
            if self.wrap.cuts() && max_width.is_finite() {
                key.width = f32::INFINITY.to_bits();
                let room = max_width + measure_tolerance(f32::from_bits(key.scale));
                if let Some(layout) = memo.get(&key).and_then(|entry| entry.layout.as_ref())
                    && !layout.elided
                    && layout.size().x <= room
                {
                    return (Some(layout.clone()), memo.generation);
                }

                key.width = max_width.to_bits();
            }
            (memo.get(&key).and_then(|entry| entry.layout.clone()), memo.generation)
        });
        if let Some(layout) = cached {
            return (*layout).clone();
        }

        let (layout, whole) = self.layout_uncached(ctx, env, max_width);

        // A one-line label can lose a paragraph even at infinite width
        if whole && !layout.elided {
            key.width = f32::INFINITY.to_bits();
        }
        with_memo(ctx, |memo| {
            if memo.generation == generation {
                memo.put(&key, Some(Arc::new(layout.clone())), None);
            }
        });
        layout
    }

    /// Builds a layout and reports whether an eliding label used its unbounded layout.
    fn layout_uncached(&self, ctx: &Context, env: &TextEnv<'_>, max_width: f32) -> (TextLayout, bool) {
        if self.in_capitals() {
            let (mut layout, whole) = self.capitalized(Env::folder_of(ctx)).layout_uncached(ctx, env, max_width);

            // Preserve the original text for assistive technology when only the look sets capitals
            if self.role.letter_case() != LetterCase::Upper {
                layout.full = Some(self.spans.iter().map(|span| span.text.as_ref()).collect::<String>().into());
            }
            return (layout, whole);
        }

        let order = self.reading_order(env);

        // Other jobs already own the full text
        let full = self.wrap.cuts().then(|| self.full_text_cow());

        // Use the same cut as the least-width measurement
        let ((galley, flags), whole) = match &full {
            Some(full) => self.layout_cut(ctx, env, &order, full, max_width),
            None => {
                let (mut job, flags) = self.job(ctx, env, self.spans.iter().map(|s| (s, s.text.as_ref(), true)), max_width);
                let mut galley = text_layout::layout_paragraphs(ctx, job.clone(), &order);
                if let Wrap::Clamp(_) = self.wrap
                    && let Some(row) = word_cut_row(&galley)
                {
                    // End an oversized word with an ellipsis on its first row
                    job.wrap.max_rows = row + 1;
                    galley = text_layout::layout_paragraphs(ctx, job.clone(), &order);
                }
                if matches!(self.wrap, Wrap::Wrap | Wrap::Clamp(_)) && galley.size().x > max_width {
                    // A single unbroken word can exceed the room even after wrapping
                    job.wrap.break_anywhere = true;
                    galley = text_layout::layout_paragraphs(ctx, job, &order);
                }
                ((galley, flags), false)
            }
        };

        let changed = full.as_ref().is_some_and(|full| galley.job.text != *full);
        let elided = galley.elided || changed;
        let original = full.filter(|_| changed).map(|full| Arc::<str>::from(full.as_ref()));
        let mut layout = TextLayout::from_job(aligned_rows(galley, self.align, self.is_rtl(env), ctx.pixels_per_point()), elided, original);
        layout.starts_right = starts_right(self.align, self.is_rtl(env));

        // A cut shows one row in the direction of its job
        layout.order = Some(order).filter(|order| !self.wrap.cuts() && matches!(order, ReadingOrder::Each(_)));
        layout.rotation = self.rotation;
        layout.flags = flags;
        (layout, whole)
    }

    /// The run's width on one line in the scope of `cx`: a host keeps the room for a text another component draws.
    pub fn width_in(&self, cx: &crate::style::StyleCx<'_>) -> f32 {
        let fonts = crate::fonts::stack_facts(cx.frame_ctx());
        let env = TextEnv { tokens: cx.tokens, direction: cx.direction, ink: Color32::PLACEHOLDER, fonts };
        self.layout(cx.frame_ctx(), &env, f32::INFINITY).size().x
    }

    /// The whole layout and the width at its readable least, sharing the cached unbounded layout.
    pub(crate) fn least(&self, ctx: &Context, env: &TextEnv<'_>) -> LeastLayout {
        if let Some(run) = self.with_usable_type(ctx) {
            return run.least(ctx, env);
        }

        let key = self.layout_key(ctx, env, f32::INFINITY);
        let (cached_layout, cached_least, generation) = with_memo(ctx, |memo| {
            let cached = memo.get(&key).map(|entry| (entry.layout.clone(), entry.least));
            let (layout, least) = cached.unwrap_or_default();
            (layout, least, memo.generation)
        });
        let missing_layout = cached_layout.is_none();
        let whole = cached_layout.map_or_else(|| self.layout_uncached(ctx, env, f32::INFINITY).0, |layout| (*layout).clone());
        let width = cached_least.unwrap_or_else(|| self.compute_least_width(ctx, env, whole.size().x));
        if missing_layout || cached_least.is_none() {
            with_memo(ctx, |memo| {
                if memo.generation == generation {
                    memo.put(&key, missing_layout.then(|| Arc::new(whole.clone())), cached_least.is_none().then_some(width));
                }
            });
        }
        LeastLayout { width, whole }
    }

    /// The width of the run at its readable least, using the whole layout already found by `least`.
    fn compute_least_width(&self, ctx: &Context, env: &TextEnv<'_>, whole: f32) -> f32 {
        if self.in_capitals() {
            return self.capitalized(Env::folder_of(ctx)).compute_least_width(ctx, env, whole);
        }
        let full = self.full_text_cow();
        let kept = without_last_breaks(&full, 0..full.len());
        let ends = shown_ends(&full, kept.clone());
        if ends.len() - 1 <= Self::READABLE_CHARACTERS + 1 {
            return whole;
        }
        let order = self.reading_order(env);
        let width = |pieces: &[Piece]| self.layout_pieces(ctx, env, &order, &full, pieces).0.size().x;
        // The least is measured on the cut `layout_cut` shows at that width: for a path, its last name cut, or the
        // name whole after the ellipsis when the name is too short to cut.
        let least = if self.wrap == Wrap::ElidePath {
            let (name, separator) = path_name(&full);
            let name_ends = shown_ends(&full, name.clone());
            match separator {
                _ if name_ends.len() - 1 > Self::READABLE_CHARACTERS + 1 => {
                    width(&cut_pieces(&full, &name_ends, name, Wrap::Elide, Self::READABLE_CHARACTERS))
                }
                Some(at) => width(&[Piece::Ellipsis, Piece::Keep(at..full.len())]),
                None => whole,
            }
        } else {
            let count = most_kept(&full, &ends, &kept, self.wrap).min(Self::READABLE_CHARACTERS);
            width(&cut_pieces(&full, &ends, kept, self.wrap, count))
        };
        least.min(whole)
    }

    /// Whether Start aligns at the right side, independently of the paragraph's reading order.
    fn is_rtl(&self, env: &TextEnv<'_>) -> bool {
        !self.ltr && env.direction == Direction::Rtl
    }

    /// The direction of each paragraph, read from the full run so its elisions keep the same reading order.
    fn reading_order(&self, env: &TextEnv<'_>) -> ReadingOrder {
        let interface = if self.ltr { Direction::Ltr } else { env.direction };
        ReadingOrder::of(interface, self.spans.iter().map(|span| span.text.as_ref()))
    }

    fn job<'s>(
        &self,
        ctx: &Context,
        env: &TextEnv<'_>,
        parts: impl Iterator<Item = (&'s Span<'s>, &'s str, bool)>,
        max_width: f32,
    ) -> (LayoutJob, Vec<(Range<usize>, Tone)>) {
        let mut job = paragraph_job(env.direction, line_wrapping(self.wrap, max_width));
        let base = self.color.map_or(env.ink, StyleColor::egui);
        let text = &env.tokens.color.text;
        let to_color = |c: craft_theme::Rgba| Color32::from_rgba_unmultiplied(c.0[0], c.0[1], c.0[2], c.0[3]);
        let mut flags = Vec::new();
        let mut char_at = 0;
        let track_flags = self.spans.iter().any(|span| span.flag.is_some());
        let mut after_apart = false;
        for (span, text_part, flag_text) in parts {
            let color = if span.muted {
                to_color(text.muted)
            } else if span.shortcut {
                to_color(text.faint)
            } else if span.link {
                self.link_color.unwrap_or(base)
            } else {
                base
            };
            let background = if span.highlight { to_color(env.tokens.color.state.r#match) } else { Color32::TRANSPARENT };
            let mut format = span_format(env.tokens, env.fonts, (self.role, self.weight), span, color, background);
            format.font_id.size *= self.scale();
            if let Some(font) = &self.font {
                // The optical size is the role face's; another family draws at its default, as in a text part.
                format.font_id.family = font.family();
                format.coords = Default::default();
            }
            if self.font.is_some() || self.line_spacing.is_some() {
                let sized = if span.mono && !span.role_size { env.tokens.typography.mono } else { env.tokens.typography.get(self.role) };
                let role_line = sized.line_height * self.scale();
                format.line_height = ctx.fonts_mut(|fonts| text_layout::spaced_line(fonts, &format.font_id, role_line, self.line_spacing));
            }
            if span.underline {
                format.underline = egui::Stroke::new(env.tokens.stroke.thin, color);
            }
            if span.strikethrough {
                format.strikethrough = egui::Stroke::new(env.tokens.stroke.thin, color);
            }
            let char_end = char_at + if track_flags { text_part.chars().count() } else { 0 };
            if flag_text
                && let Some(tone) = span.flag
                && char_at < char_end
            {
                flags.push((char_at..char_end, tone));
            }
            if (span.apart || after_apart) && !text_part.is_empty() {
                // `append` would join it to a section of the same format, and egui kerns the letters of a section.
                let start = ByteIndex(job.text.len());
                job.text.push_str(text_part);
                let byte_range = start..ByteIndex(job.text.len());
                job.sections.push(LayoutSection { leading_space: 0.0, byte_range, format });
            } else {
                job.append(text_part, 0.0, format);
            }
            after_apart = span.apart || (after_apart && text_part.is_empty());
            char_at = char_end;
        }
        (job, flags)
    }

    /// The run on one row, cut where its wrap says with one ellipsis. A whole run fits within `max_width` plus the
    /// measuring tolerance. Start and middle cuts with a line break before trailing breaks cut even when the first
    /// row fits, since that row shows only the first paragraph. These cuts also use the measuring tolerance.
    fn layout_cut(&self, ctx: &Context, env: &TextEnv<'_>, order: &ReadingOrder, full: &str, max_width: f32) -> (Cut, bool) {
        let width_with_tolerance = max_width + measure_tolerance(ctx.pixels_per_point());
        let cut_paragraphs = matches!(self.wrap, Wrap::ElideStart | Wrap::ElideMiddle | Wrap::ElideName)
            && full[without_last_breaks(full, 0..full.len())].contains('\n');
        if !cut_paragraphs {
            let (job, flags) = self.job(ctx, env, self.spans.iter().map(|s| (s, s.text.as_ref(), true)), f32::INFINITY);
            let whole = text_layout::layout_paragraphs(ctx, job, order);
            if whole.size().x <= width_with_tolerance {
                return ((whole, flags), true);
            }
        }

        let max_width = if cut_paragraphs { width_with_tolerance } else { max_width };
        (Self::cut_to(&|pieces: &[Piece]| self.layout_pieces(ctx, env, order, full, pieces), full, self.wrap, max_width), false)
    }

    /// Lays out `pieces` of `full` in the direction `order` gives the paragraph the first kept piece starts in, which
    /// is the one a cut's row shows.
    fn layout_pieces(&self, ctx: &Context, env: &TextEnv<'_>, order: &ReadingOrder, full: &str, pieces: &[Piece]) -> Cut {
        // Right-to-left text in a left-to-right paragraph keeps its ellipsis at its own end, the left.
        let rtl_text = !self.is_rtl(env) && craft_i18n::base_direction(full) == Some(Direction::Rtl);
        let (job, flags) = self.job_cut(ctx, env, full, pieces, rtl_text);
        let start = pieces.iter().find_map(|piece| match piece {
            Piece::Keep(range) => Some(range.start),
            Piece::Ellipsis => None,
        });
        let direction = match order {
            ReadingOrder::One(direction) => *direction,
            ReadingOrder::Each(_) => order.at(full.get(..start.unwrap_or(0)).unwrap_or_default().matches('\n').count()),
        };
        (text_layout::layout_paragraphs(ctx, job, &ReadingOrder::One(direction)), flags)
    }

    /// The cut of `full` to fit one row within `max_width`, at `wrap`'s place, laid out by `layout` from its pieces.
    fn cut_to(layout: &dyn Fn(&[Piece]) -> Cut, full: &str, wrap: Wrap, max_width: f32) -> Cut {
        if wrap == Wrap::ElidePath {
            // Leading folders go first, up to the separator before the last name, then the name itself is cut.
            let (name, separator) = path_name(full);
            for (at, _) in full.match_indices(['/', '\\']).filter(|(at, _)| *at > 0 && separator.is_some_and(|last| *at <= last)) {
                let galley = layout(&[Piece::Ellipsis, Piece::Keep(at..full.len())]);
                if galley.0.size().x <= max_width {
                    return galley;
                }
            }
            return Self::fit(layout, full, name, Wrap::Elide, max_width);
        }
        Self::fit(layout, full, 0..full.len(), wrap, max_width)
    }

    /// The cut of `kept` (bytes of `full`) at `wrap`'s place that keeps the most characters within `max_width`, found
    /// by bisection over the character count; at least the ellipsis alone. Line breaks that end `kept` are left out.
    ///
    /// A name cut keeps the extension whole from one count on. A narrow extension after wide letters is then narrower
    /// than the cut one character shorter, which gives the extension up for a wider letter of the name, so the counts
    /// that keep the extension are tried first and the shorter ones only when none of them fits.
    fn fit(layout: &dyn Fn(&[Piece]) -> Cut, full: &str, kept: Range<usize>, wrap: Wrap, max_width: f32) -> Cut {
        let kept = without_last_breaks(full, kept);
        let ends = shown_ends(full, kept.clone());
        let cut = |count: usize| cut_pieces(full, &ends, kept.clone(), wrap, count);
        let fits = |count: usize| layout(&cut(count)).0.size().x <= max_width;
        // The most characters of `lo..=hi` that fit, where the cut of `lo` does.
        let most = |mut lo: usize, mut hi: usize| {
            while lo < hi {
                let mid = (lo + hi).div_ceil(2);
                if fits(mid) { lo = mid } else { hi = mid - 1 }
            }
            lo
        };
        let longest = most_kept(full, &ends, &kept, wrap);
        // The least count that keeps a name's extension whole: the extension and one character before it.
        let whole_from = if wrap == Wrap::ElideName { extension_chars(full.get(kept.clone()).unwrap_or_default()) + 1 } else { 1 };
        let count = if (2..=longest).contains(&whole_from) {
            if fits(whole_from) { most(whole_from, longest) } else { most(0, whole_from - 1) }
        } else {
            most(0, longest)
        };
        layout(&cut(count))
    }

    /// The job of `pieces` of `full`: each kept range in the style of the spans it covers, each ellipsis in the style
    /// of the span the text resumes in (the last span at the end). With `rtl_text` each ellipsis is followed by a
    /// right-to-left mark, so it takes the text's direction instead of the paragraph's.
    fn job_cut(&self, ctx: &Context, env: &TextEnv<'_>, full: &str, pieces: &[Piece], rtl_text: bool) -> (LayoutJob, Vec<(Range<usize>, Tone)>) {
        let mut starts = Vec::with_capacity(self.spans.len());
        let mut at = 0;
        for span in &self.spans {
            starts.push(at..at + span.text.len());
            at += span.text.len();
        }
        let span_at = |byte: usize| starts.iter().position(|range| range.contains(&byte)).unwrap_or(starts.len().saturating_sub(1));
        let mut parts: Vec<(&Span<'_>, Cow<'_, str>, bool)> = Vec::new();
        for (index, piece) in pieces.iter().enumerate() {
            match piece {
                Piece::Keep(range) => {
                    for (span, bytes) in self.spans.iter().zip(&starts) {
                        let (from, to) = (range.start.max(bytes.start), range.end.min(bytes.end));
                        if from < to {
                            parts.push((span, Cow::Borrowed(full.get(from..to).unwrap_or_default()), true));
                        }
                    }
                }
                Piece::Ellipsis => {
                    let next = pieces.get(index + 1).and_then(|piece| match piece {
                        Piece::Keep(range) => Some(range.start),
                        Piece::Ellipsis => None,
                    });
                    if let Some(span) = self.spans.get(span_at(next.unwrap_or(full.len().saturating_sub(1)))) {
                        parts.push((span, ellipsis_between(full, pieces, index, rtl_text), false));
                    }
                }
            }
        }
        self.job(ctx, env, parts.iter().map(|(span, text, flag)| (*span, text.as_ref(), *flag)), f32::INFINITY)
    }
}

/// The ellipsis every cut shows.
const ELLIPSIS: &str = "\u{2026}";
/// The ellipsis followed by a right-to-left mark.
const RTL_ELLIPSIS: &str = "\u{2026}\u{200f}";

/// The ellipsis at `index` of `pieces` of `full`. One that stands for a line break first closes the direction marks left
/// open before it, because the end of a paragraph closes them.
fn ellipsis_between(full: &str, pieces: &[Piece], index: usize, rtl_text: bool) -> Cow<'static, str> {
    let ellipsis = if rtl_text { RTL_ELLIPSIS } else { ELLIPSIS };
    let kept = |at: Option<usize>| match pieces.get(at?)? {
        Piece::Keep(range) => Some(range.clone()),
        Piece::Ellipsis => None,
    };
    match (kept(index.checked_sub(1)), kept(index.checked_add(1))) {
        (Some(head), Some(tail)) if full.get(head.end..tail.start).is_some_and(|cut| cut.contains('\n')) => {
            Cow::Owned(closing_marks(full.get(head).unwrap_or_default()) + ellipsis)
        }
        _ => Cow::Borrowed(ellipsis),
    }
}

/// The marks that close the embeddings, overrides and isolates `text` leaves open, the innermost first.
fn closing_marks(text: &str) -> String {
    direction_scopes(text).into_iter().rev().map(|(_, close)| close).collect()
}

/// Byte ranges of still active direction controls and the marks that close them, outermost first.
fn direction_scopes(text: &str) -> Vec<(Range<usize>, char)> {
    let mut open = Vec::new();
    // Where in `open` each open isolate is, so a mark that ends no isolate costs no search.
    let mut isolates = Vec::new();
    for (at, c) in text.char_indices() {
        let mark = at..at + c.len_utf8();
        match c {
            '\u{202A}' | '\u{202B}' | '\u{202D}' | '\u{202E}' => open.push((mark, '\u{202C}')),
            '\u{2066}'..='\u{2068}' => {
                isolates.push(open.len());
                open.push((mark, '\u{2069}'));
            }
            // Ends the innermost embedding or override, but not one outside an open isolate.
            '\u{202C}' if open.last().is_some_and(|(_, close)| *close == c) => {
                open.pop();
            }
            // Ends the innermost isolate and what is open inside it. Without an open isolate it ends nothing.
            '\u{2069}' => {
                if let Some(at) = isolates.pop() {
                    open.truncate(at);
                }
            }
            _ => {}
        }
    }
    open
}

/// A laid-out cut of a text and the tone of each of its ranges.
type Cut = (Arc<Galley>, Vec<(Range<usize>, Tone)>);

/// The wrapping of a text laid out at `max_width` under `wrap`: a cut or clipped text keeps one row and breaks
/// anywhere, and only a clipped one shows no overflow mark. A run's job and a text field's line both take it, so the two
/// cut alike.
pub(crate) fn line_wrapping(wrap: Wrap, max_width: f32) -> TextWrapping {
    let one_line = cuts_line(wrap);
    TextWrapping {
        max_width: if wrap == Wrap::Line { f32::INFINITY } else { max_width },
        max_rows: match wrap {
            Wrap::Clamp(lines) => usize::from(lines.max(1)),
            _ if one_line => 1,
            _ => usize::MAX,
        },
        break_anywhere: one_line,
        overflow_character: if wrap == Wrap::Clip { None } else { TextWrapping::default().overflow_character },
    }
}

/// Whether `wrap` keeps one line and cuts it to its room, with an ellipsis or at the edge.
pub(crate) fn cuts_line(wrap: Wrap) -> bool {
    wrap.cuts() || wrap == Wrap::Clip
}

/// The single line `job`, laid out by `layout` and cut to `max_width` at `wrap`'s place as a run with that wrap is cut:
/// a `Clip` at the room's edge, a cutting wrap ([`Wrap::cuts`]) with one ellipsis that keeps the most characters that
/// fit, in the format of the text it stands before. `rtl_paragraph` is the line's paragraph direction. The flag is true
/// when the line was cut; a line that fits, or a `wrap` that does not cut, is laid out whole.
pub(crate) fn cut_line_job(
    job: &LayoutJob,
    wrap: Wrap,
    max_width: f32,
    rtl_paragraph: bool,
    layout: &dyn Fn(LayoutJob) -> Arc<Galley>,
) -> (Arc<Galley>, bool) {
    let whole = layout(job.clone());
    if !cuts_line(wrap) || !max_width.is_finite() || whole.size().x <= max_width {
        return (whole, false);
    }
    if wrap == Wrap::Clip {
        let mut clipped = job.clone();
        clipped.wrap = line_wrapping(wrap, max_width);
        return (layout(clipped), true);
    }
    let full = job.text.as_str();
    // Right-to-left text in a left-to-right paragraph keeps its ellipsis at its own end, as a run's cut does.
    let rtl_text = !rtl_paragraph && craft_i18n::base_direction(full) == Some(Direction::Rtl);
    let cut = |pieces: &[Piece]| -> Cut { (layout(job_of_pieces(job, pieces, rtl_text)), Vec::new()) };
    (TextRun::cut_to(&cut, full, wrap, max_width).0, true)
}

/// The job of `pieces` of `job`'s text: each kept range in the formats of the sections it covers, each ellipsis in the
/// format of the section the text resumes in (the last one at the end), followed by a right-to-left mark with
/// `rtl_text`.
fn job_of_pieces(job: &LayoutJob, pieces: &[Piece], rtl_text: bool) -> LayoutJob {
    let mut out = job.clone();
    out.text.clear();
    out.sections.clear();
    for (index, piece) in pieces.iter().enumerate() {
        match piece {
            Piece::Keep(range) => {
                for section in &job.sections {
                    let bytes = section.byte_range.start.0..section.byte_range.end.0;
                    let (from, to) = (range.start.max(bytes.start), range.end.min(bytes.end));
                    if let Some(text) = job.text.get(from..to).filter(|text| !text.is_empty()) {
                        out.append(text, 0.0, section.format.clone());
                    }
                }
            }
            Piece::Ellipsis => {
                let next = match pieces.get(index + 1) {
                    Some(Piece::Keep(range)) => range.start,
                    _ => job.text.len().saturating_sub(1),
                };
                let section = job
                    .sections
                    .iter()
                    .find(|section| (section.byte_range.start.0..section.byte_range.end.0).contains(&next))
                    .or(job.sections.last());
                if let Some(section) = section {
                    out.append(if rtl_text { RTL_ELLIPSIS } else { ELLIPSIS }, 0.0, section.format.clone());
                }
            }
        }
    }
    out
}

/// A piece of a cut run: a byte range of its text kept, or the ellipsis.
enum Piece {
    Keep(Range<usize>),
    Ellipsis,
}

/// The last name of the path `full` (bytes, trailing separators excluded, since a trailing separator starts no name)
/// and the separator before it, if any: where `Wrap::ElidePath` cuts last.
fn path_name(full: &str) -> (Range<usize>, Option<usize>) {
    let end = full.trim_end_matches(['/', '\\']).len();
    let separator = full.get(..end).and_then(|text| text.rfind(['/', '\\']));
    (separator.map_or(0, |at| at + 1)..end, separator)
}

fn is_direction_mark(c: char) -> bool {
    matches!(c, '\u{061C}' | '\u{200E}' | '\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}')
}

/// The characters of `text` that show: all but the marks that set its direction.
fn shown_chars(text: &str) -> impl DoubleEndedIterator<Item = char> {
    text.chars().filter(|c| !is_direction_mark(*c))
}

/// The start of each visible character in `kept`, followed by the end of `kept`.
pub(super) fn shown_ends(full: &str, kept: Range<usize>) -> Vec<usize> {
    let text = full.get(kept.clone()).unwrap_or_default();
    text.char_indices().filter(|(_, c)| !is_direction_mark(*c)).map(|(at, _)| kept.start + at).chain([kept.end]).collect()
}

/// `kept` (bytes of `full`) less the line breaks at its end, with the white space around them and the direction marks
/// after them.
fn without_last_breaks(full: &str, kept: Range<usize>) -> Range<usize> {
    let text = full.get(kept.clone()).unwrap_or_default();
    let visible = text.trim_end_matches(|c: char| c.is_whitespace() || is_direction_mark(c)).len();
    let Some(line_break) = text.get(visible..).and_then(|blank| blank.find('\n')) else { return kept };
    let shown = text.get(..visible + line_break).unwrap_or_default().trim_end().len();
    kept.start..kept.start + shown
}

/// The counts of shown characters before the first line break and after the last. With no break, both are the total.
fn row_caps(full: &str, ends: &[usize], kept: &Range<usize>) -> (usize, usize) {
    let total = ends.len().saturating_sub(1);
    let text = full.get(kept.clone()).unwrap_or_default();
    let (Some(first), Some(last)) = (text.find('\n'), text.rfind('\n')) else { return (total, total) };
    let head = ends.partition_point(|&at| at < kept.start + first);
    let tail = total.saturating_sub(ends.partition_point(|&at| at <= kept.start + last));
    (head, tail)
}

/// The characters a cut keeps before and after its ellipsis: `count` in all, `tail` of them after it, moved to the other
/// side where the first or the last paragraph (`caps`, from [`row_caps`]) has fewer.
fn within_rows(count: usize, tail: usize, (head_cap, tail_cap): (usize, usize)) -> (usize, usize) {
    let tail = tail.min(tail_cap);
    let head = (count - tail).min(head_cap);
    (head, (count - head).min(tail_cap))
}

/// The maximum candidate character count for a cut of `kept` at `wrap`'s place. `ends` is its [`shown_ends`], and
/// `kept` comes from [`without_last_breaks`]. A cut omits at least one character. Start cuts keep characters from the
/// last paragraph, and middle and name cuts keep characters from the first and last paragraphs.
fn most_kept(full: &str, ends: &[usize], kept: &Range<usize>, wrap: Wrap) -> usize {
    let most = ends.len().saturating_sub(2);
    match wrap {
        Wrap::ElideStart => most.min(row_caps(full, ends, kept).1),
        Wrap::ElideMiddle | Wrap::ElideName => {
            let (head_cap, tail_cap) = row_caps(full, ends, kept);
            most.min(head_cap + tail_cap)
        }
        _ => most,
    }
}

/// The longest extension [`Wrap::ElideName`] keeps whole, in letters or digits after the dot.
const EXTENSION_CHARACTERS: usize = 5;

/// The characters of the extension of the file name `name`, its dot included: the last dot, when it is not the first
/// character, and the one to [`EXTENSION_CHARACTERS`] letters or digits after it. 0 for a name without one. Marks that
/// set the direction do not count, as in [`shown_ends`].
fn extension_chars(name: &str) -> usize {
    let Some((stem, extension)) = name.rsplit_once('.') else { return 0 };
    let letters = shown_chars(extension).count();
    let plain = shown_chars(extension).all(char::is_alphanumeric);
    if shown_chars(stem).next().is_none() || letters == 0 || letters > EXTENSION_CHARACTERS || !plain { 0 } else { letters + 1 }
}

/// The digits that end the stem of the file name `name`, whose extension is its last `extension` characters: the
/// frame number that tells `DSC_0123.NEF` from `DSC_0124.NEF`. 0 for a name without an extension.
fn number_chars(name: &str, extension: usize) -> usize {
    if extension == 0 {
        return 0;
    }
    shown_chars(name).rev().skip(extension).take_while(|&c| craft_i18n::decimal_digit(c).is_some()).count()
}

/// The pieces of `kept` (bytes of `full`; `ends` holds where each of its characters starts, then its end) cut at
/// `wrap`'s place to keep `count` characters and one ellipsis, less the white space before the ellipsis.
fn cut_pieces(full: &str, ends: &[usize], kept: Range<usize>, wrap: Wrap, count: usize) -> Vec<Piece> {
    let total = ends.len() - 1;
    let (head, tail) = match wrap {
        Wrap::ElideStart => (0, count.min(row_caps(full, ends, &kept).1)),
        Wrap::ElideMiddle => within_rows(count, count / 4, row_caps(full, ends, &kept)),
        Wrap::ElideName => {
            // The extension whole while a character of the name fits before it, and the number that ends the name
            // with it: in less room the number's last digits stay before the extension and the name's start goes.
            // Never less than the middle cut's end.
            let name = full.get(kept.clone()).unwrap_or_default();
            let extension = extension_chars(name);
            let ending = extension + number_chars(name, extension);
            let tail = if extension >= count {
                count / 4
            } else if count <= ending {
                count
            } else {
                ending.max(count / 4)
            };
            within_rows(count, tail, row_caps(full, ends, &kept))
        }
        _ => (count, 0),
    };
    let head_end = if head == 0 {
        kept.start
    } else {
        let prefix = full.get(kept.start..ends[head]).unwrap_or_default();
        let prefix =
            if matches!(wrap, Wrap::ElideMiddle | Wrap::ElideName) { prefix.split_once('\n').map_or(prefix, |(first, _)| first) } else { prefix };
        let before_marks = prefix.trim_end_matches(|c| is_direction_mark(c) && !matches!(c, '\u{2069}' | '\u{202C}'));
        let trimmed = before_marks.trim_end();
        kept.start + if trimmed.len() < before_marks.len() { trimmed.len() } else { prefix.len() }
    };
    let tail_start = if tail == 0 {
        kept.end
    } else {
        let before_tail = full.get(kept.start..ends[total - tail]).unwrap_or_default();
        let last_row = before_tail.rsplit_once('\n').map_or(before_tail, |(_, last)| last);
        ends[total - tail] - (last_row.len() - last_row.trim_end_matches(is_direction_mark).len())
    };
    let mut pieces = vec![Piece::Keep(kept.start..head_end), Piece::Ellipsis];
    if matches!(wrap, Wrap::ElideName) && head == 0 && tail > 0 {
        // Keep the scopes active before the suffix, without repeating adjacent marks already in it.
        let before = full.get(kept.start..tail_start).unwrap_or_default();
        let row = before.rsplit_once('\n').map_or(before, |(_, last)| last);
        let offset = tail_start - row.len();
        for (mark, _) in direction_scopes(row) {
            pieces.push(Piece::Keep(offset + mark.start..offset + mark.end));
        }
    }
    pieces.push(Piece::Keep(tail_start..kept.end));
    pieces.retain(|piece| !matches!(piece, Piece::Keep(range) if range.is_empty()));
    pieces
}

/// One direction run of a single-row layout, owned.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct LayoutRun {
    /// The run's bytes in the text.
    pub bytes: Range<usize>,
    /// Whether the run reads right to left.
    pub rtl: bool,
    /// Each character's start offset in the row.
    pub positions: Vec<f32>,
    /// Each character's advance.
    pub widths: Vec<f32>,
}

/// The galley to paint `layout` with, given the one it would be painted with (`galley`: the layout's own, or the same
/// text laid out at a zoom). When the layout cut text, records the full text of the run the returned galley paints.
pub(crate) fn note_painted(ctx: &Context, galley: Arc<Galley>, layout: &TextLayout) -> Arc<Galley> {
    if !layout.elided {
        return galley;
    }
    let galley = crate::runtime::egui::painted::own_run(&galley);
    note_full_text(ctx, &galley, layout);
    galley
}

/// Records the full text of the run painted with `galley`, its own, when `layout` cut text.
pub(super) fn note_full_text(ctx: &Context, galley: &Arc<Galley>, layout: &TextLayout) {
    if layout.elided {
        crate::runtime::egui::painted::note_elided(ctx, galley, layout.full());
    }
}

/// A run laid out whole on its line, and its width at its readable least: what a text that elides measures at
/// `Proposal::Min`.
#[derive(Clone)]
#[non_exhaustive]
pub struct LeastLayout {
    /// The run laid out whole, as a layout in unbounded room lays it out.
    pub whole: TextLayout,
    /// The width at its readable least; never wider than `whole`.
    pub width: f32,
}

impl LeastLayout {
    /// The size the run takes at its least: its least width and its whole line's height.
    pub fn size(&self) -> egui::Vec2 {
        egui::Vec2::new(self.width, self.whole.size().y)
    }
}

/// A laid-out run.
#[derive(Clone)]
#[non_exhaustive]
pub struct TextLayout {
    /// The galley.
    pub galley: Arc<Galley>,
    /// The layout cut text.
    pub elided: bool,
    /// The full text when it differs from the galley's, which a cut shortened.
    full: Option<Arc<str>>,
    /// The first row's baseline, from the layout's top.
    pub first_baseline: f32,
    /// The bidi runs of a single-row layout, built on first read and shared by the layout's clones.
    runs: Arc<OnceLock<Vec<LayoutRun>>>,
    /// The run's paint angle, in radians clockwise about the layout's top-left corner.
    pub rotation: f32,
    /// Whether the rows start at the right edge ([`starts_right`]), so a layout at a layer's zoom places them there again.
    pub(super) starts_right: bool,
    /// The direction of each paragraph when they differ, for a layout of the same text at a layer's zoom. `None` for a
    /// text in one direction, which its galley's job holds.
    pub(super) order: Option<ReadingOrder>,
    /// Flagged spans as character ranges and their tones.
    pub(crate) flags: Vec<(Range<usize>, Tone)>,
}

impl TextLayout {
    pub(crate) fn new(galley: Arc<Galley>, elided: bool, full: String) -> TextLayout {
        let full = (galley.job.text != full).then(|| Arc::<str>::from(full));
        Self::from_job(galley, elided, full)
    }

    /// The layout of `galley`; `full` is the full text as it is written when it differs from the galley's.
    pub(super) fn from_job(galley: Arc<Galley>, elided: bool, full: Option<Arc<str>>) -> TextLayout {
        let first_baseline = galley.rows.first().map_or(0.0, |placed| match placed.row.glyphs.first() {
            Some(glyph) => placed.pos.y + glyph.pos.y,
            None => placed.pos.y + placed.row.size.y,
        });
        TextLayout {
            galley,
            elided,
            full,
            first_baseline,
            runs: Arc::default(),
            rotation: 0.0,
            starts_right: false,
            order: None,
            flags: Default::default(),
        }
    }

    /// The layout with `galley` in place of its own, the same text placed elsewhere.
    pub(super) fn with_galley(self, galley: Arc<Galley>) -> TextLayout {
        TextLayout { galley, runs: Arc::default(), ..self }
    }

    /// The full text without the capitals a look sets, those of a role stay: the tooltip and accessible name of an elided run.
    pub fn full(&self) -> &str {
        self.full.as_deref().unwrap_or(&self.galley.job.text)
    }

    /// The bidi runs of a single-row layout; empty for a wrapped one.
    pub fn runs(&self) -> &[LayoutRun] {
        self.runs.get_or_init(|| if self.galley.rows.len() <= 1 { Self::build_row_runs(&self.galley, 0) } else { Vec::new() })
    }

    /// One run per maximal stretch of glyphs with one direction; an empty row is one empty left-to-right run.
    fn build_row_runs(galley: &Galley, row: usize) -> Vec<LayoutRun> {
        let glyphs = galley.rows.get(row).map_or(&[][..], |placed| &placed.row.glyphs[..]);
        let mut runs: Vec<LayoutRun> = Vec::new();
        let mut at = 0;
        for glyph in glyphs {
            let len = glyph.chr.len_utf8();
            match runs.last_mut() {
                Some(run) if run.rtl == glyph.is_rtl() => {
                    run.bytes.end += len;
                    run.positions.push(glyph.pos.x);
                    run.widths.push(glyph.advance_width);
                }
                _ => {
                    runs.push(LayoutRun { bytes: at..at + len, rtl: glyph.is_rtl(), positions: vec![glyph.pos.x], widths: vec![glyph.advance_width] })
                }
            }
            at += len;
        }
        if runs.is_empty() {
            runs.push(LayoutRun { bytes: 0..0, rtl: false, positions: Vec::new(), widths: Vec::new() });
        }
        runs
    }

    /// Every row as its text, its rect from the galley's origin and its bidi runs: the one per-row geometry, read by
    /// the AccessKit run nodes and by a component that hits parts of a wrapped run, such as a link in a sentence.
    pub fn row_lines(&self) -> Vec<(String, egui::Rect, Vec<LayoutRun>)> {
        (0..self.galley.rows.len())
            .map(|at| {
                let placed = &self.galley.rows[at];
                let text = placed.row.glyphs.iter().map(|glyph| glyph.chr).collect();
                let runs = if self.galley.rows.len() == 1 { self.runs().to_vec() } else { Self::build_row_runs(&self.galley, at) };
                (text, egui::Rect::from_min_size(placed.pos, placed.row.size), runs)
            })
            .collect()
    }

    /// [`row_lines`](Self::row_lines) as `layer` paints them, in the layer's points: at a zoom, letters and rows can lie
    /// elsewhere than the layout has them ([`painted_on`](super::draw::painted_on)).
    pub(crate) fn painted_lines(&self, ctx: &Context, layer: LayerId) -> Vec<(String, egui::Rect, Vec<LayoutRun>)> {
        let (galley, scale) = super::draw::painted_on(ctx, layer, self);
        let mut lines = self.clone().with_galley(galley).row_lines();
        for (_, rect, runs) in &mut lines {
            *rect = *rect / scale;
            for at in runs.iter_mut().flat_map(|run| run.positions.iter_mut().chain(&mut run.widths)) {
                *at /= scale;
            }
        }
        lines
    }

    /// The galley size.
    pub fn size(&self) -> egui::Vec2 {
        self.galley.size()
    }

    /// Where a caret before character `chars` (counted from the start of the text) stands, from the layout's left edge:
    /// an input method's cursor inside its composition. Past the end, the end of the text.
    pub fn char_x(&self, chars: usize) -> f32 {
        self.galley.pos_from_cursor(egui::text::CCursor::new(chars)).min.x
    }
}

/// A chord formatted for the OS, as one text run laid out as its own left-to-right run.
#[derive(Clone, Debug, PartialEq)]
pub struct ChordText {
    text: String,
}

impl ChordText {
    /// A chord already formatted by craft-keymap's pure function over `craft_keymap::layout`.
    pub fn new(formatted: impl Into<String>) -> Self {
        ChordText { text: formatted.into() }
    }

    /// The chord as a run laid out left to right in any direction.
    pub fn run(&self) -> TextRun<'_> {
        let mut run = TextRun::new(self.text.as_str());
        run.ltr = true;
        run
    }

    /// The chord isolated as a left-to-right run (LRI ... PDI) for use inside a longer label.
    pub fn isolated(&self) -> String {
        format!("\u{2066}{}\u{2069}", self.text)
    }
}

/// The width of a reading column, from the text it holds: a count of characters of the role's average character
/// width, as a print measure is counted, so the column follows the text size.
///
/// - **Counts.** [`TARGET_CHARACTERS`](Self::TARGET_CHARACTERS) is the measure a reading column aims for and
///   [`LEAST_CHARACTERS`](Self::LEAST_CHARACTERS) the shortest it allows. Both are Bringhurst's (*The Elements of
///   Typographic Style*, 2.1.2): 66 characters is the ideal for a single-column page, and 45 to 75 is the range
///   that reads well.
/// - **Average character width.** The width of the lowercase Latin alphabet, a to z, set on one line in the role's
///   face and size, divided by 26. That is the typographer's usual way to count characters per line. It is measured
///   from the font that draws the text (the same layout `TextRun::layout` does), not a constant.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct ReadingMeasure {
    /// The width a reading column aims for, in points.
    pub target: f32,
    /// The least width a reading column keeps, in points.
    pub least: f32,
}

impl ReadingMeasure {
    /// The characters in the measure a reading column aims for.
    pub const TARGET_CHARACTERS: f32 = 66.0;
    /// The characters in the shortest measure a reading column allows.
    pub const LEAST_CHARACTERS: f32 = 45.0;

    const SAMPLE: &'static str = "abcdefghijklmnopqrstuvwxyz";
    const SAMPLE_CHARACTERS: f32 = 26.0;

    /// The widths for text of `role`. `layout` lays a run out the way the component lays out its text
    /// (`|run| cx.layout(run)` in a measure, `|run| draw.layout(run, f32::INFINITY)` in a painter).
    pub fn of(role: TypeRole, layout: impl FnOnce(&TextRun<'static>) -> TextLayout) -> Self {
        let sample = TextRun::new(Self::SAMPLE).role(role);
        let average = layout(&sample).size().x / Self::SAMPLE_CHARACTERS;
        ReadingMeasure { target: average * Self::TARGET_CHARACTERS, least: average * Self::LEAST_CHARACTERS }
    }
}

#[cfg(all(feature = "testing", any(test, feature = "suite")))]
pub(crate) mod memo_tests {
    use super::{
        Arc, BUDGET_BYTES, Context, Cow, Direction, HAlign, Piece, ReadingOrder, Span, StackFacts, StyleColor, TextEnv, TextRun, TypeRole,
        UNUSED_FRAMES, UiTokens, Wrap, cut_pieces, shown_ends, with_memo,
    };
    use crate::style::text_measure::line_width;
    use crate::testing::trial;
    use craft_theme::{Appearance, Contrast, Mode, Size, TextSize, builtins, resolve};

    fn tokens() -> UiTokens {
        let appearance =
            Appearance { mode: Mode::Dark, contrast: Contrast::Standard, size: Size::Compact, text_size: TextSize::Small, reduced_motion: false };
        UiTokens::new(Arc::new(resolve(&builtins()[0], appearance, None).tokens), Mode::Dark, Contrast::Standard, Size::Compact)
    }

    fn env(tokens: &UiTokens) -> TextEnv<'_> {
        TextEnv { tokens, direction: Direction::Ltr, ink: crate::style::rgba_color(tokens.tokens().color.text.normal), fonts: StackFacts::default() }
    }

    /// Runs one pass of `ctx` with `f`.
    fn pass(ctx: &Context, f: impl FnMut(&Context)) {
        let mut output = ctx.run_pass(Default::default(), f);
        output.textures_delta.clear();
    }

    fn entries(ctx: &Context) -> usize {
        with_memo(ctx, |memo| memo.len())
    }

    /// A look for body text in no colour of its own.
    fn body_look() -> crate::style::TextLook {
        crate::style::TextLook::new(TypeRole::Body, craft_theme::Stateful::new(StyleColor(egui::Color32::PLACEHOLDER)))
    }

    #[trial]
    fn a_runs_own_size_and_its_looks_multiply_in_either_order() {
        let tokens = tokens();
        let env = env(&tokens);
        let plain = || TextRun::new("a line of text").role(TypeRole::Body);
        let (mut larger, same) = (body_look(), body_look());
        larger.scale = 1.5;
        pass(&Context::default(), |ctx| {
            let width = |run: TextRun<'_>| run.layout(ctx, &env, f32::INFINITY).size().x;
            let (double, triple) = (width(plain().size_scale(2.0)), width(plain().size_scale(3.0)));
            let before = width(plain().size_scale(2.0).look(&larger));
            let after = width(plain().look(&larger).size_scale(2.0));
            // As in a run without a look, the last factor of its own stands.
            let last = width(plain().look(&same).size_scale(2.0).size_scale(3.0));
            assert!(triple > double);
            assert_eq!([before, after, last], [triple; 3]);
        });
    }

    #[trial]
    fn a_factor_no_text_can_be_set_at_counts_as_one() {
        let sizes = tokens().typography;
        let set = |look: &crate::style::TextLook| (look.line_height(&sizes), TextRun::new("a").look(look).scale(), look.set_in(look).scale);
        for scale in [0.0, -2.0, f32::NAN, f32::INFINITY] {
            let mut look = body_look();
            look.scale = scale;
            assert_eq!(set(&look), set(&body_look()), "{scale}");
        }
    }

    #[trial]
    fn a_selection_takes_the_capitals_of_a_role_and_not_those_of_a_look() {
        let texts = |run: TextRun<'_>| (run.full_text(), run.as_written().full_text());
        let mut capitals = body_look();
        capitals.case = Some(craft_theme::LetterCase::Upper);
        assert_eq!(texts(TextRun::new("Straße").look(&capitals)), ("STRASSE".to_owned(), "Straße".to_owned()));
        let caption = body_look().in_role(TypeRole::SectionCaption);
        for run in [TextRun::new("Layers").role(TypeRole::SectionCaption), TextRun::new("Layers").look(&caption)] {
            assert_eq!(texts(run), ("LAYERS".to_owned(), "LAYERS".to_owned()));
        }
    }

    #[trial]
    fn left_to_right_fallback_labels_keep_punctuation_in_a_right_to_left_ui() {
        let tokens = tokens();
        let env = TextEnv { direction: Direction::Rtl, ..env(&tokens) };
        pass(&Context::default(), |ctx| {
            for label in ["512 credits", "Sign Out...", "Show:", "10:42 AM"] {
                let layout = TextRun::new(label).layout(ctx, &env, f32::INFINITY);
                assert_eq!(on_screen(&layout.galley.rows[0]), label);
            }
            let (ltr, rtl) = (ReadingOrder::One(Direction::Ltr), ReadingOrder::One(Direction::Rtl));
            let english_then_rtl = ReadingOrder::Each([Direction::Ltr, Direction::Rtl].into());
            let isolated_name = TextRun::spans(vec![Span::new("Delete \u{2068}"), Span::new("שם\u{2069}?")]);
            assert_eq!(isolated_name.reading_order(&env), ltr);
            for (text, order) in [
                ("PDF בעברית", &rtl),
                ("\u{200e}12?", &rtl),
                ("Delete \u{2067}שם", &ltr),
                ("Delete \u{2067}שם\n", &ltr),
                ("Delete \u{2068}draft\nfile\u{2069}?", &ltr),
                ("Show:\n \nFile...", &ltr),
                ("Show:\u{2029}123", &rtl),
                ("Delete \u{2068}שם\nעברית\u{2069}?", &english_then_rtl),
                ("Show:\n\u{2066}PDF\u{2069} \u{2066}PNG\u{2069}", &english_then_rtl),
                ("Show:\n123?", &english_then_rtl),
            ] {
                assert_eq!(&TextRun::new(text).reading_order(&env), order, "{text:?}");
            }
        });
    }

    /// The characters of `row` from left to right on screen.
    fn on_screen(row: &super::PlacedRow) -> String {
        let mut glyphs: Vec<_> = row.glyphs.iter().collect();
        glyphs.sort_by(|left, right| left.pos.x.total_cmp(&right.pos.x));
        glyphs.iter().map(|glyph| glyph.chr).collect()
    }

    /// An English paragraph, a Hebrew one, a neutral one and another English one.
    const MIXED: &str = "Show:\nעברית\n123?\nSign out of this account...";

    #[trial]
    fn each_paragraph_of_a_mixed_run_has_its_own_direction() {
        let tokens = tokens();
        let env = TextEnv { direction: Direction::Rtl, ..env(&tokens) };
        let ctx = Context::default();
        ctx.set_fonts(crate::fonts::deflated_default_definitions());
        pass(&ctx, |ctx| {
            let layout = TextRun::new(MIXED).layout(ctx, &env, f32::INFINITY);
            let rows = &layout.galley.rows;
            assert_eq!(rows.iter().map(|row| row.rtl_paragraph).collect::<Vec<_>>(), [false, true, true, false]);
            assert_eq!([&rows[0], &rows[2], &rows[3]].map(on_screen), ["Show:", "?123", "Sign out of this account..."]);
            assert!(rows[0].pos.x > rows[3].pos.x, "a short English row starts at the right edge of the interface's text");
            assert_eq!(line_width(ctx, env.tokens, env.fonts, Direction::Rtl, TypeRole::Label, MIXED), layout.size().x);

            // A layer's zoom keeps the directions.
            let zoomed = super::galley_at_scale(ctx, &layout.galley, layout.order.as_ref(), 2.5, layout.starts_right);
            let shown = zoomed.map(|galley| [0, 2, 3].map(|at| on_screen(&galley.rows[at])));
            assert_eq!(shown, Some(["Show:", "?123", "Sign out of this account..."].map(String::from)));
        });
    }

    /// The rows of a mixed run hold the same characters, sections and heights as a layout in one direction.
    #[trial]
    fn mixed_paragraphs_keep_the_text_positions_of_one_layout() {
        let tokens = tokens();
        let env = TextEnv { direction: Direction::Rtl, ..env(&tokens) };
        let ctx = Context::default();
        ctx.set_fonts(crate::fonts::deflated_default_definitions());
        pass(&ctx, |ctx| {
            let flagged = |text: &'static str| {
                let mut span = Span::new(text);
                span.flag = Some(craft_theme::variant::Tone::Bad);
                span
            };
            let spans = [
                vec![Span::new("Show: "), flagged("PDF\nעב").underline(), Span::new("רית\nDone.")],
                vec![Span::new("Show:\n\n"), flagged("עברית\n")],
                vec![Span::new("Show:"), flagged("\n"), Span::new("עברית\n\n")],
            ];
            for spans in spans {
                let run = TextRun::spans(spans);
                let mut one_direction = run.clone();
                one_direction.ltr = true;
                let (mixed, plain) = (run.layout(ctx, &env, f32::INFINITY), one_direction.layout(ctx, &env, f32::INFINITY));
                assert!(mixed.order.is_some() && plain.order.is_none(), "only the first run has two directions");
                assert_eq!(mixed.galley.job.text, plain.galley.job.text);
                assert_eq!(mixed.galley.job.sections, plain.galley.job.sections);
                assert_eq!(mixed.flags, plain.flags);
                let row = |row: &super::PlacedRow| (row.glyphs.iter().map(|glyph| glyph.chr).collect::<String>(), row.pos.y, row.ends_with_newline);
                let rows = |galley: &egui::Galley| galley.rows.iter().map(row).collect::<Vec<_>>();
                assert_eq!(rows(&mixed.galley), rows(&plain.galley));
                assert_eq!(mixed.size().y, plain.size().y);
            }
        });
    }

    #[trial]
    fn mixed_paragraphs_wrap_and_cut_in_their_own_direction() {
        let tokens = tokens();
        let env = TextEnv { direction: Direction::Rtl, ..env(&tokens) };
        let ctx = Context::default();
        ctx.set_fonts(crate::fonts::deflated_default_definitions());
        pass(&ctx, |ctx| {
            let layout = |text: &'static str, wrap: Wrap, room: f32| TextRun::new(text).wrap(wrap).layout(ctx, &env, room);

            let wrapped = layout(MIXED, Wrap::Wrap, 60.0);
            let mut directions: Vec<bool> = wrapped.galley.rows.iter().map(|row| row.rtl_paragraph).collect();
            assert!(directions.len() > 4, "the last paragraph wraps");
            directions.dedup();
            assert_eq!(directions, [false, true, false]);

            // The last row kept ends with the ellipsis when paragraphs follow it, and the size of the whole text stays.
            let whole = layout(MIXED, Wrap::Wrap, 1000.0).galley.intrinsic_size();
            for (lines, cut) in [(1, true), (2, true), (3, true), (4, false)] {
                let clamped = layout(MIXED, Wrap::Clamp(lines), 1000.0);
                let rows = &clamped.galley.rows;
                assert_eq!((rows.len(), clamped.elided), (usize::from(lines), cut), "{lines} lines");
                assert_eq!(clamped.galley.intrinsic_size(), whole, "{lines} lines");
                let ellipses = rows.iter().map(|row| row.glyphs.iter().filter(|glyph| glyph.chr == '\u{2026}').count());
                let last = usize::from(cut);
                assert_eq!(ellipses.collect::<Vec<_>>(), [vec![0; rows.len() - 1], vec![last]].concat(), "{lines} lines");
                assert!(!rows[0].rtl_paragraph, "the English paragraph comes first");
            }

            // A cut row has the direction of the paragraph it shows.
            let end = layout("A long English name\n123", Wrap::Elide, 60.0);
            let shown = on_screen(&end.galley.rows[0]);
            assert!(end.elided && shown.starts_with('A') && shown.ends_with('\u{2026}'), "{shown:?}");
            for text in ["1234567890 1234567890 12\nA long English name", "A long English name\n", "A long English name\r\n\r\n"] {
                let start = layout(text, Wrap::ElideStart, 60.0);
                let shown = on_screen(&start.galley.rows[0]);
                assert!(start.elided && shown.starts_with('\u{2026}') && shown.ends_with("name"), "{shown:?}");
            }
            let middle = layout("A long English name\n7", Wrap::ElideMiddle, 80.0);
            let shown = on_screen(&middle.galley.rows[0]);
            assert!(shown.starts_with('A') && shown.ends_with("\u{2026}7"), "{shown:?}");

            let start = layout("Hi\nA long English name", Wrap::ElideStart, f32::INFINITY);
            assert!(start.elided);
            assert_eq!(on_screen(&start.galley.rows[0]), "\u{2026}A long English name");

            let middle = layout("Hi\nname", Wrap::ElideMiddle, f32::INFINITY);
            assert!(middle.elided);
            assert_eq!(on_screen(&middle.galley.rows[0]), "Hi\u{2026}name");

            let isolated = layout("Hi\n\u{2068}name\u{2069}", Wrap::ElideMiddle, f32::INFINITY);
            assert!(isolated.elided);
            let shown: String = on_screen(&isolated.galley.rows[0]).chars().filter(|&c| !super::is_direction_mark(c)).collect();
            assert_eq!(shown, "Hi\u{2026}name");

            // A direction override left open in the first paragraph does not reach the last one.
            let overridden = layout("Hi \u{202E}ab\nShow", Wrap::ElideMiddle, f32::INFINITY);
            let shown: String = on_screen(&overridden.galley.rows[0]).chars().filter(|&c| !super::is_direction_mark(c)).collect();
            assert!(shown.contains("Show") && shown.contains("ba"), "{shown:?}");
            let marks = ["\u{202E}a\u{2067}b", "\u{2068}\u{202A}a\u{2069}b", "\u{202D}a\u{202C}b"].map(super::closing_marks);
            assert_eq!(marks, ["\u{2069}\u{202C}", "", ""]);

            let room = layout("W\u{2026}i", Wrap::Line, f32::INFINITY).size().x + 0.5;
            let tabbed = TextRun::spans(vec![Span::new("W"), Span::new("\t").mono(), Span::new("\nabcdi")]);
            let whole = tabbed.clone().wrap(Wrap::Line).layout(ctx, &env, f32::INFINITY);
            assert!(whole.galley.rows[0].size.x > room);
            let middle = tabbed.wrap(Wrap::ElideMiddle).layout(ctx, &env, room);
            assert_eq!(on_screen(&middle.galley.rows[0]), "W\u{2026}i");

            // The least keeps characters of the last paragraph only.
            let least = TextRun::new("A long English name\n7").wrap(Wrap::ElideStart).least(ctx, &env).width;
            let digit = layout("\u{2026}7", Wrap::Line, f32::INFINITY).size().x;
            let pixel = ctx.pixels_per_point().recip();
            assert!((least - digit).abs() < pixel, "{least} for a digit after the ellipsis, {digit} wide");
        });
    }

    /// The closing marks of `text`, found by searching all open marks for each isolate closer.
    fn closing_marks_by_search(text: &str) -> String {
        let mut open: Vec<char> = Vec::new();
        for c in text.chars() {
            match c {
                '\u{202A}' | '\u{202B}' | '\u{202D}' | '\u{202E}' => open.push('\u{202C}'),
                '\u{2066}'..='\u{2068}' => open.push('\u{2069}'),
                '\u{202C}' if open.last() == Some(&c) => {
                    open.pop();
                }
                '\u{2069}' => {
                    if let Some(at) = open.iter().rposition(|&mark| mark == c) {
                        open.truncate(at);
                    }
                }
                _ => {}
            }
        }
        open.into_iter().rev().collect()
    }

    #[trial]
    fn closing_marks_match_a_search_for_every_short_mix_of_marks() {
        let marks = ['a', '\u{202A}', '\u{202E}', '\u{2067}', '\u{2068}', '\u{202C}', '\u{2069}'];
        let mut texts = vec![String::new()];
        for _ in 0..5 {
            for text in &texts {
                assert_eq!(super::closing_marks(text), closing_marks_by_search(text), "{}", text.escape_unicode());
            }
            texts = texts.iter().flat_map(|text| marks.map(|mark| format!("{text}{mark}"))).collect();
        }
        assert_eq!(texts.len(), 7_usize.pow(5));
        for text in &texts {
            assert_eq!(super::closing_marks(text), closing_marks_by_search(text), "{}", text.escape_unicode());
        }
    }

    /// Isolate closers without an isolate, after many open overrides, close none of them. A search of the open marks
    /// for each closer would compare 10^12 marks here and not end.
    #[trial]
    fn unmatched_isolate_closers_after_many_overrides_close_nothing() {
        let count = 1_000_000;
        let text = "\u{202E}".repeat(count) + &"\u{2069}".repeat(count);
        assert!(super::closing_marks(&text) == "\u{202C}".repeat(count), "every override stays open");
    }

    #[trial]
    fn an_uncached_least_lays_out_the_whole_run_once() {
        let tokens = tokens();
        let env = env(&tokens);
        let ctx = Context::default();
        // Over the per-entry text limit: the framework memo cannot hide a repeated whole request.
        let text = "x".repeat(16 * 1024 + 1);
        let run = TextRun::new(text.as_str());
        pass(&ctx, |ctx| {
            let least = run.least(ctx, &env);
            assert!(least.width > 0.0 && least.whole.size().x >= least.width);
            assert_eq!(entries(ctx), 0, "the oversized run bypasses the framework memo");
        });
        // This counter counts every text_layout::layout call, including an egui galley-cache hit.
        // One unbounded whole layout and one cut layout are required.
        assert_eq!(crate::runtime::measure::last_pass_text_layouts(&ctx), 2);
    }

    /// The marks that set a name's direction do not count as characters it keeps at its least.
    #[trial]
    fn direction_marks_do_not_narrow_the_readable_least() {
        let tokens = tokens();
        let env = env(&tokens);
        let ctx = Context::default();
        ctx.set_fonts(crate::fonts::deflated_default_definitions());
        pass(&ctx, |ctx| {
            // The run's least width and what it shows in it, without the marks.
            let least = |text: &str, wrap: Wrap| {
                let mut run = TextRun::new(text);
                run.wrap = wrap;
                let room = run.least(ctx, &env).width;
                (room, craft_i18n::strip_isolates(run.layout(ctx, &env, room).galley.text()))
            };
            let names =
                [("@mira", Wrap::Elide), ("@mirabelle", Wrap::Elide), ("pictures/mirabelle", Wrap::ElidePath), ("DSC_0123.NEF", Wrap::ElideName)];
            for (text, wrap) in names {
                let ((plain, shown), (marked, marked_shown)) = (least(text, wrap), least(&format!("\u{2068}{text}\u{2069}"), wrap));
                assert_eq!(marked_shown, shown, "{text}: with marks, and without");
                let rounding = f32::EPSILON * plain.max(marked);
                assert!((plain - marked).abs() <= rounding, "{text}: {marked} with marks, {plain} without");
            }
            let short = TextRun::new("\u{2068}@mira\u{2069}").elide().least(ctx, &env);
            assert!(short.width >= short.whole.size().x, "a short name is never cut");
            // The cut shown at that width counts the characters the same way: the narrow last one keeps its place.
            assert_eq!(least("\u{2068}abcWWWWWi\u{2069}", Wrap::ElideMiddle).1, "abc\u{2026}i");
            // A name keeps its extension and number inside the marks too.
            for count in 1..12 {
                let cut = |name: &str| {
                    let pieces = cut_pieces(name, &shown_ends(name, 0..name.len()), 0..name.len(), Wrap::ElideName, count);
                    craft_i18n::strip_isolates(&shown_pieces(name, &pieces).concat())
                };
                assert_eq!(cut("\u{2068}DSC_0123.NEF\u{2069}"), cut("DSC_0123.NEF"), "{count} characters kept");
            }
            // With a line break in it, the cut keeps characters of the first and the last line only, as the middle cut does.
            let broken = "holiday\nlong part\nDSC_0123.NEF";
            for count in 0..broken.len() {
                let pieces = cut_pieces(broken, &shown_ends(broken, 0..broken.len()), 0..broken.len(), Wrap::ElideName, count);
                let shown = shown_pieces(broken, &pieces).concat();
                assert!(!shown.contains('\n') && !shown.contains("part"), "{count} characters kept: {shown}");
            }
        });
    }

    fn name_tail(name: &str) -> String {
        let kept = 0..name.len();
        let pieces = cut_pieces(name, &shown_ends(name, kept.clone()), kept, Wrap::ElideName, 5);
        shown_pieces(name, &pieces).concat()
    }

    #[trial]
    fn name_tail_keeps_a_decimal_frame_digit_in_every_script() {
        for (number, last) in [("0123", '3'), ("٠١٢٣", '٣'), ("０１２３", '３'), ("०१२३", '३'), ("01٢۳", '۳')] {
            assert_eq!(name_tail(&format!("DSC_{number}.NEF")), format!("…{last}.NEF"));
        }
        assert_eq!(name_tail("DSC_Ⅳ.NEF"), "D….NEF");
    }

    #[trial]
    fn name_tail_carries_only_the_direction_scopes_still_open_at_the_cut() {
        for (name, expected) in [
            ("\u{202e}DSC_0123.NEF\u{202c}", "…\u{202e}3.NEF\u{202c}"),
            ("\u{2068}DSC_\u{202e}0123.NEF\u{202c}\u{2069}", "…\u{2068}\u{202e}3.NEF\u{202c}\u{2069}"),
            ("\u{202e}DSC\u{202c}_0123.NEF", "…3.NEF"),
            ("\u{2066}DSC\u{202e}_\u{2069}0123.NEF", "…3.NEF"),
            ("\u{202e}DSC\n_0123.NEF", "…3.NEF"),
        ] {
            assert_eq!(name_tail(name), expected);
        }
    }

    /// What each of `pieces`, cut from `full`, shows.
    fn shown_pieces<'a>(full: &'a str, pieces: &[Piece]) -> Vec<&'a str> {
        let shown = |piece: &Piece| match piece {
            Piece::Keep(range) => &full[range.clone()],
            Piece::Ellipsis => "\u{2026}",
        };
        pieces.iter().map(shown).collect()
    }

    #[trial]
    fn direction_marks_after_the_last_line_break_are_left_out_with_it() {
        for (full, expected) in [
            ("\u{2068}abc\n\u{2069}", "\u{2068}abc"),
            ("\u{2068}abc\u{2069}\n", "\u{2068}abc\u{2069}"),
            ("abc \r\n\u{200F}\r\n", "abc"),
            ("abc\u{2069}", "abc\u{2069}"),
            ("a\nb", "a\nb"),
        ] {
            assert_eq!(&full[super::without_last_breaks(full, 0..full.len())], expected, "{full:?}");
        }
    }

    #[trial]
    fn start_elision_keeps_the_direction_marks_before_the_suffix() {
        for (full, expected) in [("WWWW \u{2066}@abc\u{2069}", "\u{2066}@abc\u{2069}"), ("\u{202E}AAAA\u{202C} file", "file")] {
            let kept = 0..full.len();
            let ends = shown_ends(full, kept.clone());
            let pieces = cut_pieces(full, &ends, kept, Wrap::ElideStart, 4);
            assert_eq!(shown_pieces(full, &pieces), ["\u{2026}", expected]);
        }
    }

    #[trial]
    fn end_elision_trims_whitespace_before_direction_marks() {
        for (full, count, expected) in [
            ("abc \u{2068}filename\u{2069}", 4, "abc"),
            ("abc \u{2067}\u{05D0}\u{05D1} \u{2069}filename", 7, "abc \u{2067}\u{05D0}\u{05D1} \u{2069}"),
        ] {
            let kept = 0..full.len();
            let ends = shown_ends(full, kept.clone());
            let pieces = cut_pieces(full, &ends, kept, Wrap::Elide, count);
            assert_eq!(shown_pieces(full, &pieces), [expected, "\u{2026}"]);
        }
    }

    #[trial]
    fn a_tabular_run_gives_every_digit_the_same_advance() {
        let tokens = tokens();
        let env = env(&tokens);
        let ctx = Context::default();
        ctx.set_fonts(crate::fonts::deflated_default_definitions());
        pass(&ctx, |ctx| {
            let width = |text, tabular| {
                let span = Span::new(text);
                let span = if tabular { span.tabular() } else { span };
                TextRun::spans(vec![span]).layout(ctx, &env, f32::INFINITY).size().x
            };
            let plain = (width("11:11", false), width("88:08", false));
            let tabular = (width("11:11", true), width("88:08", true));
            assert!(plain.0 < plain.1, "the interface face has proportional digits: {plain:?}");
            let tolerance = f32::EPSILON * tabular.0.max(tabular.1).max(1.0);
            assert!((tabular.0 - tabular.1).abs() <= tolerance, "tabular digits have equal advances: {tabular:?}");
        });
    }

    #[trial]
    fn cached_layout_does_not_call_egui_layout_for_a_sentinel() {
        let tokens = tokens();
        let env = env(&tokens);
        for run in [TextRun::new("cached layout"), TextRun::new("title\nbody").elide()] {
            let ctx = Context::default();
            let mut first = None;
            pass(&ctx, |ctx| first = Some(run.layout(ctx, &env, 100.0).galley));

            // Let egui evict its galleys while the framework memo retains the layout
            for _ in 0..2 {
                pass(&ctx, |_| {});
            }
            pass(&ctx, |ctx| {
                assert_eq!(ctx.fonts(|fonts| fonts.num_galleys_in_cache()), 0);
                let cached = run.layout(ctx, &env, 100.0);
                assert!(first.as_ref().is_some_and(|first| Arc::ptr_eq(first, &cached.galley)));
                assert_eq!(ctx.fonts(|fonts| fonts.num_galleys_in_cache()), 0, "a memo hit must not call egui layout_job");
            });
        }
    }

    #[trial]
    fn a_query_hashes_its_text_once_for_a_miss_a_store_and_a_hit() {
        let tokens = tokens();
        let env = env(&tokens);
        let ctx = Context::default();
        let run = TextRun::new("a label hashed once per layout");
        pass(&ctx, |ctx| {
            let key = run.layout_key(ctx, &env, 100.0);
            assert_eq!(key.hashes.get(), 1, "building the query hashes its text");
            with_memo(ctx, |memo| {
                assert!(memo.get(&key).is_none(), "the memo starts without the run");
                memo.put(&key, None, Some(1.0));
                assert!(memo.get(&key).is_some_and(|entry| entry.least.is_some()), "the stored entry is found again");
            });
            assert_eq!(key.hashes.get(), 1, "the lookups and the store reuse the query's hash");
        });
    }

    #[trial]
    fn layouts_reuse_equal_inputs_and_font_updates_invalidate_them() {
        let tokens = tokens();
        let env = env(&tokens);
        let ctx = Context::default();
        pass(&ctx, |ctx| {
            let run = TextRun::new("a label long enough to elide").elide();
            let first = run.layout(ctx, &env, 80.0);
            let second = run.layout(ctx, &env, 80.0);
            assert!(Arc::ptr_eq(&first.galley, &second.galley));
            // The runs are built on first read, once for every copy of the memo's layout.
            assert!(first.runs.get().is_none());
            assert_eq!(first.full(), "a label long enough to elide");
            assert!(!first.runs().is_empty());
            assert!(second.runs.get().is_some());
            let again = run.layout(ctx, &env, 80.0);
            assert_eq!(again.full(), first.full());
            assert_eq!(again.runs(), first.runs());
            let before = entries(ctx);
            let _ = run.layout(ctx, &env, 120.0);
            let _ = run.least(ctx, &env).width;
            let least_key = run.layout_key(ctx, &env, f32::INFINITY);
            with_memo(ctx, |memo| {
                assert_eq!(memo.len(), before + 2, "a new room and the least width each add an entry");
                assert!(memo.get(&least_key).is_some_and(|entry| entry.least.is_some()));
            });
            let mut variants = Vec::new();
            let mut changed = run.clone();
            changed.spans[0].text = Cow::Borrowed("a different label");
            variants.push(changed);
            let mut changed = run.clone();
            changed.spans = vec![Span::new("a label "), Span::new("long enough to elide")];
            variants.push(changed);
            let mut changed = run.clone();
            changed.spans[0].italic = true;
            variants.push(changed);
            let mut changed = run.clone();
            changed.spans[0].tabular = true;
            variants.push(changed);
            let mut changed = run.clone();
            changed.spans[0].mono = true;
            variants.push(changed);
            let mut changed = run.clone();
            changed.spans[0].muted = true;
            variants.push(changed);
            let mut changed = run.clone();
            changed.spans[0].shortcut = true;
            variants.push(changed);
            let mut changed = run.clone();
            changed.spans[0].highlight = true;
            variants.push(changed);
            let mut changed = run.clone();
            changed.spans[0].underline = true;
            variants.push(changed);
            let mut changed = run.clone();
            changed.spans[0].strong = true;
            variants.push(changed);
            let mut changed = run.clone();
            changed.spans[0].flag = Some(craft_theme::variant::Tone::Bad);
            variants.push(changed);
            let mut changed = run.clone();
            changed.color = Some(StyleColor(crate::style::rgba_color(tokens.tokens().color.text.muted)));
            variants.push(changed);
            let mut changed = run.clone();
            changed.role = TypeRole::Body;
            variants.push(changed);
            let mut changed = run.clone();
            changed.wrap = Wrap::Clip;
            variants.push(changed);
            let mut changed = run.clone();
            changed.align = HAlign::Center;
            variants.push(changed);
            let mut changed = run.clone();
            changed.ltr = true;
            variants.push(changed);
            let mut changed = run.clone();
            changed.rotation = 0.5;
            variants.push(changed);
            for changed in variants {
                let before = entries(ctx);
                let _ = changed.layout(ctx, &env, 80.0);
                let _ = changed.layout(ctx, &env, 80.0);
                assert_eq!(entries(ctx), before + 1);
            }
            let rtl = TextEnv { direction: Direction::Rtl, ..env };
            let ink = TextEnv { ink: crate::style::rgba_color(tokens.tokens().color.text.muted), ..env };
            assert_ne!(ink.ink, env.ink);
            let semibold = TextEnv { fonts: StackFacts { semibold: true, ..env.fonts }, ..env };
            let system_ui = TextEnv { fonts: StackFacts { system_ui: true, ..env.fonts }, ..env };
            let line_ratio = TextEnv { fonts: StackFacts { line_ratio: 1.25, ..env.fonts }, ..env };
            let tab_title = TextEnv { fonts: StackFacts { tab_title: true, ..env.fonts }, ..env };
            for changed in [rtl, ink, semibold, system_ui, line_ratio, tab_title] {
                let before = entries(ctx);
                let _ = run.layout(ctx, &changed, 80.0);
                assert_eq!(entries(ctx), before + 1);
            }
            let mut changed_tokens = (**tokens.tokens()).clone();
            let equal_tokens = UiTokens::new(Arc::new(changed_tokens.clone()), Mode::Dark, Contrast::Standard, Size::Compact);
            let equal_env = TextEnv { tokens: &equal_tokens, ..env };
            let equal_key = run.layout_key(ctx, &equal_env, 80.0);
            with_memo(ctx, |memo| assert!(memo.get(&equal_key).is_some(), "equal token values from distinct Arcs may reuse the entry"));
            changed_tokens.color.text.muted = craft_theme::Rgba([12, 34, 56, 255]);
            let changed_tokens = UiTokens::new(Arc::new(changed_tokens), Mode::Dark, Contrast::Standard, Size::Compact);
            let styled = TextEnv { tokens: &changed_tokens, ..env };
            let mut collision = run.layout_key(ctx, &styled, 80.0);
            collision.tokens = tokens.key();
            collision.hash = collision.content_hash();
            with_memo(ctx, |memo| assert!(memo.get(&collision).is_none(), "a token-hash collision must not reuse a different token set"));
            let before = entries(ctx);
            let _ = run.layout(ctx, &styled, 80.0);
            assert_eq!(entries(ctx), before + 1);
        });
        // A direct egui font replacement bypasses framework hooks; the revision must detect it.
        let mut definitions = ctx.fonts(|fonts| fonts.definitions().clone());
        definitions.families.insert(egui::FontFamily::Name("memo trial".into()), Vec::new());
        ctx.set_fonts(definitions);
        pass(&ctx, |ctx| assert_eq!(entries(ctx), 0));
    }

    #[trial]
    fn idle_text_reuses_galleys_and_changed_text_lays_out_once_per_width() {
        let tokens = tokens();
        let env = env(&tokens);
        let ctx = Context::default();
        let run = TextRun::new("the initial label for the cache trial").wrap(Wrap::Wrap);
        pass(&ctx, |ctx| {
            let _ = run.layout(ctx, &env, 80.0);
            let _ = run.layout(ctx, &env, 120.0);
        });
        pass(&ctx, |ctx| {
            let before = ctx.fonts(|fonts| fonts.num_galleys_in_cache());
            let _ = run.layout(ctx, &env, 80.0);
            let _ = run.layout(ctx, &env, 120.0);
            assert_eq!(ctx.fonts(|fonts| fonts.num_galleys_in_cache()), before);
            let changed = TextRun::new("a different label for the cache trial").wrap(Wrap::Wrap);
            let _ = changed.layout(ctx, &env, 80.0);
            let _ = changed.layout(ctx, &env, 120.0);
            assert_eq!(ctx.fonts(|fonts| fonts.num_galleys_in_cache()), before + 2);
        });
        let scale = 2.0;
        ctx.set_pixels_per_point(scale);
        pass(&ctx, |ctx| {
            assert_eq!(ctx.pixels_per_point(), scale);
            let before = entries(ctx);
            let _ = run.layout(ctx, &env, 80.0);
            let after = entries(ctx);
            let _ = run.layout(ctx, &env, 80.0);
            assert_eq!(entries(ctx), after);
            assert_eq!(after, before + 1, "a new scale has its own cached layout");
        });
    }

    #[trial]
    fn a_line_label_keeps_one_entry_at_every_room() {
        let tokens = tokens();
        let env = env(&tokens);
        let ctx = Context::default();
        let line = TextRun::new("a one-line label");
        let wrapped = TextRun::new("a wrapping paragraph").wrap(Wrap::Wrap);
        pass(&ctx, |ctx| {
            let first = line.layout(ctx, &env, 100.0);
            let before = entries(ctx);
            // A window resize offers the label a new room every pass.
            for room in (101..150).map(|room| room as f32) {
                assert!(Arc::ptr_eq(&line.layout(ctx, &env, room).galley, &first.galley), "a Line run hits at room {room}");
            }
            let _ = line.least(ctx, &env).width;
            assert_eq!(entries(ctx), before, "the label's rooms and its least width share one entry");
            for room in [100.0, 120.0, 140.0] {
                let _ = wrapped.layout(ctx, &env, room);
            }
            assert_eq!(entries(ctx), before + 3, "a wrapping run keeps one entry per room");
        });
    }

    #[trial]
    fn resizing_an_eliding_label_reuses_only_a_whole_layout_that_fits() {
        let tokens = tokens();
        let env = env(&tokens);
        let ctx = Context::default();
        for wrap in [Wrap::Elide, Wrap::ElideStart, Wrap::ElideMiddle, Wrap::ElidePath] {
            let run = TextRun::new("workspace/header/inspector").wrap(wrap);
            pass(&ctx, |ctx| {
                let initial = run.layout(ctx, &env, 500.0);
                let full = initial.size().x;
                let before = entries(ctx);

                let pixel = ctx.pixels_per_point().recip();
                assert!(Arc::ptr_eq(&initial.galley, &run.layout(ctx, &env, full + pixel).galley));
                assert_eq!(entries(ctx), before, "fitting rooms share a single entry");

                let narrow = run.layout(ctx, &env, full * 0.5);
                assert!(narrow.elided && narrow.size().x < full);
                assert_eq!(narrow.full(), initial.full());
                assert!(!run.layout(ctx, &env, full).elided, "growing restores the full name");
            });
        }
    }

    #[trial]
    fn a_root_pass_keeps_recent_child_labels_until_they_age_out() {
        let tokens = tokens();
        let env = env(&tokens);
        let mut frames = crate::testing::Frames::new();
        let child = egui::ViewportId::from_hash_of("inspector");
        let labels: Vec<_> = (0..60).map(|item| TextRun::new(format!("Property {item}")).elide()).collect();
        let mut first = Vec::new();

        frames.idle(UNUSED_FRAMES as usize + 1, |_| {});
        frames.frame_in_viewport(child, vec![], |ui| {
            first.clear();
            for run in &labels {
                run.layout(ui.ctx(), &env, 300.0);

                // egui can keep a galley alive after the framework drops its layout
                let key = run.layout_key(ui.ctx(), &env, f32::INFINITY);
                first.extend(with_memo(ui.ctx(), |memo| memo.get(&key).and_then(|entry| entry.layout.as_ref()).map(Arc::downgrade)));
            }
        });
        assert_eq!(first.len(), labels.len(), "every fitting label has a cached layout");

        frames.frame(vec![], |ui| {
            TextRun::new("Workspace").layout(ui.ctx(), &env, 300.0);
        });
        frames.frame_in_viewport(child, vec![], |ui| {
            for run in &labels {
                run.layout(ui.ctx(), &env, 320.0);
            }
        });

        let reused = first.iter().filter(|layout| layout.upgrade().is_some()).count();
        assert_eq!(reused, labels.len(), "a root pass must not age out recent child labels");

        frames.idle(UNUSED_FRAMES as usize + 1, |_| {});
        frames.frame_in_viewport(child, vec![], |ui| {
            TextRun::new("Other properties").layout(ui.ctx(), &env, 300.0);
        });

        assert!(first.iter().all(|layout| layout.upgrade().is_none()), "inactive labels must age out");
    }

    #[trial]
    fn a_used_label_stays_while_a_changing_label_churns() {
        let tokens = tokens();
        let env = env(&tokens);
        let ctx = Context::default();
        let label = TextRun::new("a static label");
        let mut first = None;
        let frames = 3 * UNUSED_FRAMES;

        for at in 0..frames {
            pass(&ctx, |ctx| {
                let shown = label.layout(ctx, &env, 100.0).galley;
                assert!(Arc::ptr_eq(first.get_or_insert_with(|| shown.clone()), &shown), "the static label hits in pass {at}");
                let _ = TextRun::new(format!("frame {at}")).layout(ctx, &env, 100.0);
            });
        }

        // Only recent frames should keep their changing labels
        let kept = entries(&ctx);
        assert!(kept > 1 && (kept as u64) <= UNUSED_FRAMES + 1, "{kept} entries after {frames} frames");
    }

    #[trial]
    fn many_wide_paragraphs_at_many_widths_stay_within_the_budget() {
        let tokens = tokens();
        let env = env(&tokens);
        let ctx = Context::default();
        let paragraph = "A paragraph wide enough to wrap into many rows at every width the trial offers. ".repeat(150);
        let run = TextRun::new(&paragraph).wrap(Wrap::Wrap);
        pass(&ctx, |ctx| {
            let mut added = 0;
            let mut room = 200.0;
            // Lay out until the layouts would have retained twice the budget.
            while added <= 2 * BUDGET_BYTES {
                let layout = run.layout(ctx, &env, room);
                added += super::retained_bytes(&run.layout_key(ctx, &env, room).owned(), Some(&layout));
                with_memo(ctx, |memo| {
                    assert!(memo.bytes <= BUDGET_BYTES, "{} bytes retained", memo.bytes);
                    assert_eq!(memo.bytes, memo.entries.values().flatten().map(|entry| entry.bytes).sum::<usize>());
                });
                assert!(Arc::ptr_eq(&run.layout(ctx, &env, room).galley, &layout.galley), "the newest layout is kept");
                room += 7.0;
            }
        });
    }

    /// Guards sharp text on a zoomed layer (a canvas body): the text is laid out again at the zoomed size, so the glyphs
    /// are rasterised at the size they show at, and keeps its rows and their alignment at that size.
    #[trial]
    fn a_layout_at_a_zoom_draws_larger_glyphs_in_the_same_rows_and_places() {
        let tokens = tokens();
        let env = env(&tokens);
        let ctx = Context::default();
        pass(&ctx, |ctx| {
            let run = TextRun::new("a centred caption that wraps onto a second row").wrap(Wrap::Wrap).align(HAlign::Center);
            let first = run.layout(ctx, &env, 120.0).galley;
            assert!(first.rows.len() > 1, "the caption wraps");
            for zoom in [0.5_f32, 2.5] {
                let scaled = super::galley_at_scale(ctx, &first, None, zoom, false);
                assert!(scaled.is_some(), "the zoomed layout breaks into the same rows");
                let Some(scaled) = scaled else { return };
                let size = |galley: &egui::Galley| galley.job.sections.first().map_or(0.0, |section| section.format.font_id.size);
                assert_eq!(size(&scaled), size(&first) * zoom, "the glyphs are laid out at the zoomed size");
                let (larger, wider) = (size(&scaled) > size(&first), scaled.rect.width() > first.rect.width());
                assert_eq!(larger, wider, "the zoomed text grows or shrinks with its glyphs");
                for (row, unzoomed) in scaled.rows.iter().zip(&first.rows) {
                    assert!(row.pos.x == unzoomed.pos.x * zoom, "each row keeps its alignment");
                }
            }
        });
    }
}
