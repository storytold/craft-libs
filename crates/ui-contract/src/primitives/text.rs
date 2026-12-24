//! `TextRun`, the one description of UI text for measure, layout and paint, and `TextLayout`, its laid-out form.

use crate::fonts::{FontRef, StackFacts};
use crate::runtime::egui::fonts as egui_fonts;
use crate::runtime::egui::memory::{self, FastMap};
use crate::runtime::egui::text_layout;
pub use crate::style::Span;
use crate::style::text_measure::{paragraph_job, span_format};
use crate::style::{DataColor, LetterCase, StyleColor, TextWeight, TypeRole, UiTokens};
use craft_behavior::layout_memory::measure_tolerance;
use craft_i18n::Direction;
use craft_theme::variant::Tone;
use egui::epaint::text::FontCacheRevision;
use egui::text::{LayoutJob, TextWrapping};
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
    /// The styled stretches, in reading order.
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
    /// Each span's text as it is written, where the look set capitals that its role does not: what a tooltip and assistive
    /// technology get of a run that is cut, and what a selection copies.
    pub(super) written: Option<Vec<String>>,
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
            written: None,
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
        if role.letter_case() == LetterCase::Upper {
            self.capitalize();
        }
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
        if self.written.is_some() || look.letter_case() == LetterCase::Upper {
            self.set_case(look.letter_case());
        }
        self
    }

    // Apart from `look`, as `set_case` is.
    #[cold]
    fn strike(&mut self) {
        for span in &mut self.spans {
            span.strikethrough = true;
        }
    }

    // Apart from `look`, which every text passes through and few set in capitals.
    #[cold]
    fn set_case(&mut self, case: LetterCase) {
        self.uncapitalize();
        if case == LetterCase::Upper {
            let written = (self.role.letter_case() != LetterCase::Upper).then(|| self.spans.iter().map(|span| span.text.to_string()).collect());
            self.capitalize();
            self.written = written;
        }
    }

    fn capitalize(&mut self) {
        for span in &mut self.spans {
            span.text = Cow::Owned(craft_i18n::to_display_upper(&span.text));
        }
    }

    /// This run without the capitals its look set: a text the user selects and copies is its letters. The capitals of its
    /// role stay.
    pub(crate) fn as_written(&self) -> Cow<'_, TextRun<'a>> {
        if self.written.is_none() {
            return Cow::Borrowed(self);
        }
        let mut run = self.clone();
        run.uncapitalize();
        Cow::Owned(run)
    }

    fn uncapitalize(&mut self) {
        for (span, written) in self.spans.iter_mut().zip(self.written.take().into_iter().flatten()) {
            span.text = Cow::Owned(written);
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

    /// The text of every span, joined.
    pub fn full_text(&self) -> String {
        self.spans.iter().map(|s| s.text.as_ref()).collect()
    }

    /// Borrows the common single-span case; only a multi-span run needs joining.
    fn full_text_cow(&self) -> Cow<'_, str> {
        match self.spans.as_slice() {
            [span] => Cow::Borrowed(&span.text),
            _ => Cow::Owned(self.full_text()),
        }
    }
}

/// The galley moved so its rect starts at x = 0: egui anchors a centred or right-aligned galley at its centre or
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
/// by direction. The rect of the galley already spans its widest row, which stays where it is.
pub(super) fn aligned_rows(mut galley: Arc<Galley>, align: HAlign, rtl: bool, pixels_per_point: f32) -> Arc<Galley> {
    let share = free_room_before(align, rtl);
    let width = galley.rect.width();
    if share == 0.0 || galley.rows.iter().all(|placed| placed.size.x >= width) {
        return galley;
    }
    let galley_mut = Arc::make_mut(&mut galley);
    for placed in &mut galley_mut.rows {
        let free = (width - placed.size.x).max(0.0);
        placed.pos.x = (free * share * pixels_per_point).round() / pixels_per_point;
    }
    galley
}

/// `galley` laid out again at `scale` times its sizes, for a layer that shows its points `scale` times larger (a zoomed
/// canvas body): egui rasterises glyphs at the layout's size and the layer transform only stretches the mesh, so the
/// text is drawn at the size it shows at and the caller shrinks it back by `1 / scale`. The rows keep the places the
/// first layout gave them (its alignment), scaled. `None` when the two layouts break into different rows, so the caller
/// paints `galley` itself.
pub(crate) fn galley_at_scale(ctx: &Context, galley: &Galley, scale: f32) -> Option<Arc<Galley>> {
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
        let laid = text_layout::layout(ctx, tried);
        if same_rows(&laid) {
            scaled = Some(laid);
            break;
        }
    }
    let mut scaled = scaled?;
    let rows = &mut Arc::make_mut(&mut scaled).rows;
    for (row, first) in rows.iter_mut().zip(&galley.rows) {
        row.pos = egui::pos2(first.pos.x * scale, first.pos.y * scale);
    }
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
    /// The pass that last read or wrote the entry.
    used: u64,
    /// What the entry retains, as [`retained_bytes`] estimates it.
    bytes: usize,
}

/// Passes an entry stays without being read: egui's galley cache drops a galley unused for one pass; the memo keeps
/// an entry longer, so text whose body replays its kept measurement for a few passes still finds its layout when the
/// body runs again.
const UNUSED_PASSES: u64 = 60;
/// The most the memo retains in all, as [`retained_bytes`] estimates it: the per-entry caps in `put` bound one
/// entry, this bounds many wide paragraphs at many widths.
const BUDGET_BYTES: usize = 32 * 1024 * 1024;
/// Where an eviction over the budget stops, below the budget so that one eviction covers many new entries.
const EVICT_TO_BYTES: usize = BUDGET_BYTES / 4 * 3;

#[derive(Default)]
struct TextMemo {
    /// Keyed by [`LayoutQuery::content_hash`], which is a hash already.
    entries: FastMap<u64, Vec<CachedText>>,
    /// The sum of the entries' `bytes`.
    bytes: usize,
    /// The current pass, as of the last access.
    pass: u64,
    generation: u64,
    font_revision: Option<FontCacheRevision>,
}

fn with_memo<R>(ctx: &Context, f: impl FnOnce(&mut TextMemo) -> R) -> R {
    // Mark the viewport as using fonts so same-pass changes wait, just as a fresh layout would.
    let font_revision = ctx.fonts_mut(|fonts| fonts.cache_revision_and_mark_used());
    let pass = ctx.cumulative_pass_nr();
    memory::with::<TextMemo, _>(ctx, |memo| {
        if memo.font_revision.as_ref() != Some(&font_revision) {
            memo.entries.clear();
            memo.bytes = 0;
            memo.generation = memo.generation.wrapping_add(1);
            memo.font_revision = Some(font_revision);
        }
        if memo.pass != pass {
            memo.pass = pass;
            memo.retain(|entry| pass.saturating_sub(entry.used) < UNUSED_PASSES);
        }
        f(memo)
    })
}

/// What a memo entry keeps alive: its key's text, and its galley's text, glyphs and mesh.
fn retained_bytes(key: &LayoutKey, layout: Option<&TextLayout>) -> usize {
    use egui::epaint::Vertex;
    use egui::epaint::text::{Glyph, LayoutSection};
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
    });
    size_of::<CachedText>() + text + galley
}

impl LayoutQuery<'_> {
    // Hash the text and the common discriminators. Equality checks the remaining fields and resolves collisions.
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
        self.width.hash(&mut hash);
        self.scale.hash(&mut hash);
        hash.finish()
    }

    fn matches(&self, key: &LayoutKey) -> bool {
        key.run == *self.run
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
                written: self.run.written.clone(),
                font: self.run.font.clone(),
                line_spacing: self.run.line_spacing,
            },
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
    /// The entry for `key`, marked as used in this pass.
    fn get(&mut self, key: &LayoutQuery<'_>) -> Option<&CachedText> {
        let pass = self.pass;
        let entry = self.entries.get_mut(&key.hash)?.iter_mut().find(|entry| key.matches(&entry.key))?;
        entry.used = pass;
        Some(entry)
    }

    fn put(&mut self, key: &LayoutQuery<'_>, layout: Option<Arc<TextLayout>>, least: Option<f32>) {
        // Large document text should not pin galleys in a UI-label cache.
        if key.run.spans.len() > 1024 || key.run.spans.iter().fold(0usize, |len, span| len.saturating_add(span.text.len())) > 16 * 1024 {
            return;
        }
        let hash = key.hash;
        let pass = self.pass;
        if let Some(entry) = self.entries.get_mut(&hash).and_then(|bucket| bucket.iter_mut().find(|entry| key.matches(&entry.key))) {
            if layout.is_some() {
                entry.layout = layout;
            }
            if least.is_some() {
                entry.least = least;
            }
            entry.used = pass;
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
        self.entries.entry(hash).or_default().push(CachedText { key, layout, least, used: pass, bytes });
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
        self.entries.retain(|_, bucket| {
            bucket.retain(|entry| keep(entry));
            bytes += bucket.iter().map(|entry| entry.bytes).sum::<usize>();
            !bucket.is_empty()
        });
        self.bytes = bytes;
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
            tokens: env.tokens.key(),
            token_values: env.tokens,
            direction: env.direction,
            ink: env.ink,
            fonts: env.fonts,
            // A `Line` run lays out at infinite width whatever the room (`job`), so every room shares one entry.
            width: if self.wrap == Wrap::Line { f32::INFINITY } else { max_width }.to_bits(),
            scale: ctx.pixels_per_point().to_bits(),
            #[cfg(all(feature = "testing", any(test, feature = "suite")))]
            hashes: std::cell::Cell::new(0),
        };
        query.hash = query.content_hash();
        query
    }

    /// The one text layout behind `MeasureCx::layout`, `PartsCx::layout`, `TextParts::layout` and `Draw::text`: the
    /// paragraph direction comes from the caller's env, so measure and paint agree. `max_width` is the room; a
    /// `Line` run ignores it.
    pub(crate) fn layout(&self, ctx: &Context, env: &TextEnv<'_>, max_width: f32) -> TextLayout {
        if let Some(run) = self.with_usable_type(ctx) {
            return run.layout(ctx, env, max_width);
        }
        let key = self.layout_key(ctx, env, max_width);
        let (cached, generation) = with_memo(ctx, |memo| (memo.get(&key).and_then(|entry| entry.layout.clone()), memo.generation));
        if let Some(layout) = cached {
            return (*layout).clone();
        }
        let layout = self.layout_uncached(ctx, env, max_width);
        with_memo(ctx, |memo| {
            if memo.generation == generation {
                memo.put(&key, Some(Arc::new(layout.clone())), None);
            }
        });
        layout
    }

    /// Builds a layout without consulting or writing the framework memo.
    fn layout_uncached(&self, ctx: &Context, env: &TextEnv<'_>, max_width: f32) -> TextLayout {
        // Only a custom cut needs the joined text: other jobs already own the full text.
        let full = self.wrap.cuts().then(|| self.full_text_cow());
        // Every cut goes through the one cut that `least` measures, so a run shown at its least keeps its
        // readable characters.
        let (galley, flags) = match &full {
            Some(full) => self.layout_cut(ctx, env, full, max_width),
            None => {
                let (mut job, flags) = self.job(ctx, env, self.spans.iter().map(|s| (s, s.text.as_ref(), true)), max_width);
                let mut galley = text_layout::layout(ctx, job.clone());
                if let Wrap::Clamp(_) = self.wrap
                    && let Some(row) = word_cut_row(&galley)
                {
                    // A word wider than the room ends its row with the ellipsis instead of going on to the next row.
                    job.wrap.max_rows = row + 1;
                    galley = text_layout::layout(ctx, job.clone());
                }
                if matches!(self.wrap, Wrap::Wrap | Wrap::Clamp(_)) && galley.size().x > max_width {
                    // A single unbroken word can be wider than the room even after word wrapping.
                    job.wrap.break_anywhere = true;
                    galley = text_layout::layout(ctx, job);
                }
                (galley, flags)
            }
        };
        let changed = full.as_ref().is_some_and(|full| galley.job.text != *full);
        let elided = galley.elided || changed;
        let original = match &self.written {
            Some(written) => Some(Arc::from(written.concat())),
            None => full.filter(|_| changed).map(|full| Arc::<str>::from(full.as_ref())),
        };
        let mut layout = TextLayout::from_job(aligned_rows(galley, self.align, self.is_rtl(env), ctx.pixels_per_point()), elided, original);
        layout.rotation = self.rotation;
        layout.flags = flags;
        layout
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
        let whole = cached_layout.map_or_else(|| self.layout_uncached(ctx, env, f32::INFINITY), |layout| (*layout).clone());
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
        let full = self.full_text_cow();
        let ends: Vec<usize> = full.char_indices().map(|(at, _)| at).chain([full.len()]).collect();
        if ends.len() - 1 <= Self::READABLE_CHARACTERS + 1 {
            return whole;
        }
        let rtl_text = !self.is_rtl(env) && craft_i18n::base_direction(&full) == Some(Direction::Rtl);
        let width = |pieces: &[Piece]| text_layout::layout(ctx, self.job_cut(ctx, env, &full, pieces, rtl_text).0).size().x;
        // The least is measured on the cut `layout_cut` shows at that width: for a path, its last name cut, or the
        // name whole after the ellipsis when the name is too short to cut.
        let least = if self.wrap == Wrap::ElidePath {
            let (name, separator) = path_name(&full);
            let name_ends: Vec<usize> = full[name.clone()].char_indices().map(|(at, _)| name.start + at).chain([name.end]).collect();
            match separator {
                _ if name_ends.len() - 1 > Self::READABLE_CHARACTERS + 1 => {
                    width(&cut_pieces(&full, &name_ends, name, Wrap::Elide, Self::READABLE_CHARACTERS))
                }
                Some(at) => width(&[Piece::Ellipsis, Piece::Keep(at..full.len())]),
                None => whole,
            }
        } else {
            width(&cut_pieces(&full, &ends, 0..full.len(), self.wrap, Self::READABLE_CHARACTERS))
        };
        least.min(whole)
    }

    /// Whether the paragraph runs right to left: the env's direction, unless the run is fixed left to right.
    fn is_rtl(&self, env: &TextEnv<'_>) -> bool {
        !self.ltr && env.direction == Direction::Rtl
    }

    fn job<'s>(
        &self,
        ctx: &Context,
        env: &TextEnv<'_>,
        parts: impl Iterator<Item = (&'s Span<'s>, &'s str, bool)>,
        max_width: f32,
    ) -> (LayoutJob, Vec<(Range<usize>, Tone)>) {
        let mut job = paragraph_job(env.direction, self.ltr, line_wrapping(self.wrap, max_width));
        let base = self.color.map_or(env.ink, StyleColor::egui);
        let text = &env.tokens.color.text;
        let to_color = |c: craft_theme::Rgba| Color32::from_rgba_unmultiplied(c.0[0], c.0[1], c.0[2], c.0[3]);
        let mut flags = Vec::new();
        let mut char_at = 0;
        let track_flags = self.spans.iter().any(|span| span.flag.is_some());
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
            job.append(text_part, 0.0, format);
            char_at = char_end;
        }
        (job, flags)
    }

    /// The run on one row, cut where its wrap says (the end for `Elide`) with one ellipsis, keeping the most characters
    /// that fit `max_width`; whole when it fits. A run wider than `max_width` by no more than the measuring tolerance
    /// fits: the layout counts such widths as equal, so a room handed on from a kept measure of a text a hair narrower
    /// (a status message whose count changed from 3 to 8) does not cut it.
    fn layout_cut(&self, ctx: &Context, env: &TextEnv<'_>, full: &str, max_width: f32) -> Cut {
        let (job, flags) = self.job(ctx, env, self.spans.iter().map(|s| (s, s.text.as_ref(), true)), f32::INFINITY);
        let whole = text_layout::layout(ctx, job);
        if whole.size().x <= max_width + measure_tolerance(ctx.pixels_per_point()) {
            return (whole, flags);
        }
        // Right-to-left text in a left-to-right paragraph keeps its ellipsis at its own end, the left.
        let rtl_text = !self.is_rtl(env) && craft_i18n::base_direction(full) == Some(Direction::Rtl);
        let layout = |pieces: &[Piece]| {
            let (job, flags) = self.job_cut(ctx, env, full, pieces, rtl_text);
            (text_layout::layout(ctx, job), flags)
        };
        Self::cut_to(&layout, full, self.wrap, max_width)
    }

    /// The cut of `full`, too wide for `max_width`, at `wrap`'s place, laid out by `layout` from its pieces.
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
    /// by bisection over the character count; at least the ellipsis alone.
    fn fit(layout: &dyn Fn(&[Piece]) -> Cut, full: &str, kept: Range<usize>, wrap: Wrap, max_width: f32) -> Cut {
        let text = full.get(kept.clone()).unwrap_or_default();
        let ends: Vec<usize> = text.char_indices().map(|(at, _)| kept.start + at).chain([kept.end]).collect();
        let total = ends.len() - 1;
        let cut = |count: usize| cut_pieces(full, &ends, kept.clone(), wrap, count);
        let (mut lo, mut hi) = (0, total.saturating_sub(1));
        while lo < hi {
            let mid = (lo + hi).div_ceil(2);
            if layout(&cut(mid)).0.size().x <= max_width { lo = mid } else { hi = mid - 1 }
        }
        layout(&cut(lo))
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
                        parts.push((span, Cow::Borrowed(if rtl_text { RTL_ELLIPSIS } else { ELLIPSIS }), false));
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

/// The pieces of `kept` (bytes of `full`; `ends` holds where each of its characters starts, then its end) cut at
/// `wrap`'s place to keep `count` characters and one ellipsis, less the white space before the ellipsis.
fn cut_pieces(full: &str, ends: &[usize], kept: Range<usize>, wrap: Wrap, count: usize) -> Vec<Piece> {
    let total = ends.len() - 1;
    let (head, tail) = match wrap {
        Wrap::ElideStart => (0, count),
        Wrap::ElideMiddle => (count - count / 4, count / 4),
        _ => (count, 0),
    };
    let head_end = kept.start + full.get(kept.start..ends[head]).unwrap_or_default().trim_end().len();
    let mut pieces = vec![Piece::Keep(kept.start..head_end), Piece::Ellipsis, Piece::Keep(ends[total - tail]..kept.end)];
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

/// Records that the galley of `layout` was painted on `layer`, and its full text when the layout cut text.
pub(crate) fn note_painted(ctx: &Context, layer: crate::runtime::egui::LayerId, layout: &TextLayout) {
    if layout.elided {
        crate::runtime::egui::painted::note_elided(ctx, layer, &layout.galley, layout.full());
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
        TextLayout { galley, elided, full, first_baseline, runs: Arc::default(), rotation: 0.0, flags: Default::default() }
    }

    /// The layout with `galley` in place of its own, the same text placed elsewhere.
    pub(super) fn with_galley(self, galley: Arc<Galley>) -> TextLayout {
        TextLayout { galley, runs: Arc::default(), ..self }
    }

    /// The full text as it is written, whatever letters it is painted in: the tooltip and accessible name of an elided run.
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
        Arc, BUDGET_BYTES, Context, Cow, Direction, HAlign, Span, StackFacts, StyleColor, TextEnv, TextRun, TypeRole, UNUSED_PASSES, UiTokens, Wrap,
        with_memo,
    };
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
        let ctx = Context::default();
        let run = TextRun::new("cached layout");
        let mut first = None;
        pass(&ctx, |ctx| first = Some(run.layout(ctx, &env, 100.0).galley));
        // Let egui evict its own galleys while our external memo retains the layout.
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
    fn a_used_label_stays_while_a_changing_label_churns() {
        let tokens = tokens();
        let env = env(&tokens);
        let ctx = Context::default();
        let label = TextRun::new("a static label");
        let mut first = None;
        let passes = 3 * UNUSED_PASSES;
        for at in 0..passes {
            pass(&ctx, |ctx| {
                let shown = label.layout(ctx, &env, 100.0).galley;
                assert!(Arc::ptr_eq(first.get_or_insert_with(|| shown.clone()), &shown), "the static label hits in pass {at}");
                let _ = TextRun::new(format!("frame {at}")).layout(ctx, &env, 100.0);
            });
        }
        // Each pass leaves one entry for the changing label; only the passes still kept hold theirs.
        let kept = entries(&ctx);
        assert!(kept > 1 && (kept as u64) <= UNUSED_PASSES + 1, "{kept} entries after {passes} passes");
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
                let scaled = super::galley_at_scale(ctx, &first, zoom);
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
