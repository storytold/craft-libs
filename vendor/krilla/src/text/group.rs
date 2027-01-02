use skrifa::raw::TableProvider;
use std::cell::{RefCell, RefMut};
use std::ops::Range;
use std::rc::Rc;

use crate::color::rgb;
use crate::text::type3::ColoredGlyph;
use crate::text::Glyph;
use crate::text::{FontContainer, FontIdentifier};

pub(crate) enum GlyphSpan<'a, T>
where
    T: Glyph,
{
    Unspanned(&'a [T]),
    Spanned {
        text: &'a str,
        // Consecutive runs of the span's glyphs. Each run is drawn by its own operation.
        runs: Vec<&'a [T]>,
    },
}

impl<'a, T> GlyphSpan<'a, T>
where
    T: Glyph,
{
    pub(crate) fn glyph_runs(&self) -> impl Iterator<Item = &'a [T]> {
        let (unspanned, runs): (Option<&'a [T]>, Vec<&'a [T]>) = match self {
            GlyphSpan::Unspanned(glyphs) => (Some(*glyphs), Vec::new()),
            GlyphSpan::Spanned { runs, .. } => (None, runs.clone()),
        };
        unspanned.into_iter().chain(runs)
    }

    pub(crate) fn actual_text(&self) -> Option<&str> {
        match self {
            GlyphSpan::Unspanned(_) => None,
            GlyphSpan::Spanned { text, .. } => Some(text),
        }
    }
}

/// In PDF, correspondences between glyphs and Unicode codepoints are expressed
/// via a CMAP. In a CMAP, you can assign a sequence of Unicode codepoints to each
/// glyph. There are two issues with this approach:
/// - How to deal with the fact that the same glyph might be assigned two different codepoints
///   in different contexts (i.e. space and NZWJ).
/// - How to deal with complex shaping scenarios, where there is not a one-to-one or
///   one-to-many correspondence between glyphs and codepoints, but instead a many-to-one
///   or many-to-many mapping.
///
/// The answer to this is the `ActualText` feature of PDF, which allows to define some custom
/// actual text for a number of glyphs, which overrides anything else. Unfortunately, this
/// is seemingly only supported in Acrobat and Chrome, but it's the only proper way of addressing
/// this issue.
///
/// This is the task of the `TextSpanner`. Given a sequence of glyphs, it segments the
/// sequence into subruns of glyphs that either do need to be wrapped in an actual text
/// attribute, or not.
pub(crate) struct GlyphSpanner<'a, T>
where
    T: Glyph,
{
    slice: &'a [T],
    context_color: rgb::Color,
    reversed: bool,
    forbid_invalid_codepoints: bool,
    font_container: Rc<RefCell<FontContainer>>,
    text: &'a str,
}

impl<'a, T> GlyphSpanner<'a, T>
where
    T: Glyph,
{
    pub(crate) fn new(
        slice: &'a [T],
        text: &'a str,
        reversed: bool,
        forbid_invalid_codepoints: bool,
        context_color: rgb::Color,
        font_container: Rc<RefCell<FontContainer>>,
    ) -> Self {
        Self {
            slice,
            context_color,
            reversed,
            forbid_invalid_codepoints,
            text,
            font_container,
        }
    }

    /// Whether the two glyphs of the cluster at `index` are a Latin letter and a combining mark, and
    /// the glyph after them is an ASCII letter with a positive advance that continues the word.
    fn continues_latin_word(&self, index: usize) -> bool {
        let (Some(cluster), Some(mark), Some(next)) =
            (self.slice.get(index), self.slice.get(index + 1), self.slice.get(index + 2))
        else {
            return false;
        };
        let mut chars = self.text_of(cluster.text_range()).chars();
        let Some(letter) = chars.next() else { return false };
        let [next_letter] = self.text_of(next.text_range()).as_bytes() else { return false };
        if !matches!(letter, '\u{00C0}'..='\u{024F}')
            || !letter.is_alphabetic()
            || chars.next().is_some()
            || !next_letter.is_ascii_alphabetic()
        {
            return false;
        }

        // Check actual font properties: positioned advances include offsets from shaping.
        let fonts = self.font_container.borrow();
        let font = &fonts.font;
        let Some(classes) = font.font_ref().gdef().ok().and_then(|gdef| gdef.glyph_class_def()?.ok()) else {
            return false;
        };
        let mark = mark.glyph_id();
        let base = next.glyph_id();
        classes.get(cluster.glyph_id().to_skrifa()) == 1
            && classes.get(mark.to_skrifa()) == 3
            && font.advance_width(mark) == Some(0.0)
            && classes.get(base.to_skrifa()) == 1
            && font.advance_width(base).is_some_and(|width| width > 0.0)
    }

    /// The text of `range`, or nothing when it is not a valid part of the text.
    fn text_of(&self, range: Range<usize>) -> &'a str {
        self.text.get(range).unwrap_or_default()
    }

    /// The text of the glyph at `index`, if there is such a glyph.
    fn glyph_text(&self, index: usize) -> Option<&'a str> {
        self.text.get(self.slice.get(index)?.text_range())
    }

    /// Whether the glyph at `index` is one alphabetic character.
    fn is_letter(&self, index: usize) -> bool {
        let mut chars = self.glyph_text(index).unwrap_or_default().chars();
        matches!((chars.next(), chars.next()), (Some(letter), None) if letter.is_alphabetic())
    }

    /// Whether the glyph at `index` is a letter that continues the word of the glyph before it: it
    /// either follows that glyph's text directly, or shares it as a second glyph of one cluster.
    fn joins_word(&self, index: usize) -> bool {
        let (Some(before), Some(glyph)) = (index.checked_sub(1).and_then(|i| self.slice.get(i)), self.slice.get(index))
        else {
            return false;
        };
        let (before, range) = (before.text_range(), glyph.text_range());
        (before == range || before.end == range.start) && self.is_letter(index - 1) && self.is_letter(index)
    }

    /// The index after the last glyph of the word that starts at `start`, a letter.
    fn word_end(&self, start: usize) -> usize {
        let mut end = start + 1;
        while self.joins_word(end) {
            end += 1;
        }
        end
    }

    /// The index of the first glyph of the word that the glyph at `index` belongs to.
    fn word_start(&self, index: usize) -> usize {
        let mut start = index;
        while self.joins_word(start) {
            start -= 1;
        }
        start
    }

    /// Whether the cluster at `index` is a Latin letter with a combining mark that is followed by a
    /// letter inside the word ending at `end`. The cluster has exactly two glyphs and starts its own range.
    fn is_latin_cluster(&self, index: usize, end: usize) -> bool {
        let range = |i: usize| self.slice.get(i).map(|glyph| glyph.text_range());
        index + 2 < end
            && range(index) == range(index + 1)
            && range(index + 2) != range(index)
            && (index == 0 || range(index - 1) != range(index))
            && self.continues_latin_word(index)
    }

    /// Whether the word that starts at `start` contains a Latin cluster that the whole-word span covers.
    fn word_has_latin_cluster(&self, start: usize) -> bool {
        self.is_letter(start) && {
            let end = self.word_end(start);
            (start..end).any(|index| self.is_latin_cluster(index, end))
        }
    }

    /// Whether the glyph at `index` directly follows the glyph before it, with no gap in the text.
    fn follows_directly(&self, index: usize) -> bool {
        match (index.checked_sub(1).and_then(|i| self.slice.get(i)), self.slice.get(index)) {
            (Some(before), Some(glyph)) => before.text_range().end == glyph.text_range().start,
            _ => false,
        }
    }

    /// Whether the glyph at `index` is a single glyph, not sharing its text with a neighbour.
    fn is_alone(&self, index: usize) -> bool {
        let range = |i: Option<usize>| i.and_then(|i| self.slice.get(i)).map(|glyph| glyph.text_range());
        let own = range(Some(index));
        own.is_some() && own != range(index.checked_sub(1)) && own != range(Some(index + 1))
    }

    /// Whether the glyph at `index` has no codepoint mapping that differs from its text.
    fn is_compatible(&self, index: usize) -> bool {
        let (Some(glyph), Some(text)) = (self.slice.get(index), self.glyph_text(index)) else {
            return false;
        };
        let mut font_container = self.font_container.borrow_mut();
        let (identifier, pdf_glyph) = font_container.add_glyph(ColoredGlyph::new(glyph.glyph_id(), self.context_color));
        let Some(pdf_font) = font_container.get_from_identifier_mut(identifier) else {
            return false;
        };
        pdf_font.get_codepoints(pdf_glyph).is_none_or(|codepoints| codepoints == text)
    }

    /// The whole word at the start of the slice, when it contains a Latin cluster. Returns the number
    /// of glyphs the span covers and the runs they are drawn in, or `None` when the span must fall back
    /// to the narrower logic.
    ///
    /// The span starts at the slice start, so a word that begins before the slice is covered from
    /// its cluster on. It covers the word, then any directly adjacent closing punctuation, then one
    /// space when the next word is itself spanned or starts with a multi-glyph cluster.
    fn whole_word_span(&self) -> Option<(usize, Vec<Range<usize>>)> {
        if self.reversed || !self.word_has_latin_cluster(0) {
            return None;
        }

        let end = self.word_end(0);
        // The prefix, each cluster, the letter after it and the letters up to the next cluster each
        // get their own run.
        let mut breaks = vec![0, end];
        for index in (0..end).filter(|&index| self.is_latin_cluster(index, end)) {
            breaks.extend([index, index + 2, index + 3]);
        }
        breaks.sort_unstable();
        breaks.dedup();
        let mut runs: Vec<Range<usize>> = breaks.windows(2).map(|pair| pair[0]..pair[1]).collect();

        let mut count = end;
        while count < self.slice.len()
            && self.follows_directly(count)
            && self.is_alone(count)
            && self.glyph_text(count).is_some_and(|text| text.len() == 1 && ",.;:!?)]}".contains(text))
        {
            runs.push(count..count + 1);
            count += 1;
        }

        // The space belongs to this span when the next word is spanned too, or starts with a cluster.
        let before = count.checked_sub(1).and_then(|index| self.slice.get(index)).map(|glyph| glyph.text_range());
        let space = self.slice.get(count).map(|glyph| glyph.text_range());
        let is_space = self.follows_directly(count) && self.is_alone(count) && self.glyph_text(count) == Some(" ");
        let next_continues = matches!((&before, &space), (Some(before), Some(space))
            if self.space_before_cluster(before, space, count + 1))
            || self.word_has_latin_cluster(count + 1);
        if is_space && next_continues {
            runs.push(count..count + 1);
            count += 1;
        }

        // Any glyph that would carry an incompatible codepoint falls back to the narrower logic.
        if (0..count).any(|index| !self.is_compatible(index)) {
            return None;
        }
        Some((count, runs))
    }

    /// Whether `space` is a space glyph that starts right where the span ending at `before` stops,
    /// and whether the glyph at `index` starts a cluster of several glyphs directly after it.
    fn space_before_cluster(&self, before: &Range<usize>, space: &Range<usize>, index: usize) -> bool {
        before.end == space.start
            && self.text.get(space.clone()) == Some(" ")
            && matches!(self.slice.get(index..), Some([first, second, ..])
                if first.text_range().start == space.end && first.text_range() == second.text_range())
    }
}

impl<'a, T> Iterator for GlyphSpanner<'a, T>
where
    T: Glyph,
{
    type Item = GlyphSpan<'a, T>;

    #[inline]
    fn next(&mut self) -> Option<Self::Item> {
        fn func<U>(
            g: &U,
            context_color: rgb::Color,
            previous_range: Option<Range<usize>>,
            forbid_invalid_codepoints: bool,
            mut font_container: RefMut<FontContainer>,
            text: &str,
        ) -> (Range<usize>, bool)
        where
            U: Glyph,
        {
            let (identifier, pdf_glyph) =
                font_container.add_glyph(ColoredGlyph::new(g.glyph_id(), context_color));
            let pdf_font = font_container
                .get_from_identifier_mut(identifier.clone())
                .unwrap();

            let range = g.text_range().clone();
            let text = &text[range.clone()];
            let codepoints = pdf_font.get_codepoints(pdf_glyph);
            // Check if the glyph has already been assigned codepoints that don't match the
            // one we are seeing right now.
            let incompatible_codepoint = codepoints.is_some_and(|c| c != text);

            // Only set the codepoint if there isn't a previous, different mapping.
            //
            // If we could set it, we only want to insert a codepoint if we are not already
            // building a spanned run (which is the case if the previous range is the same).
            // If we are building a spanned run, it means that the glyphs are part of the same
            // cluster, in which case only the first glyph should be assigned the codepoint,
            // while all other glyphs in the same cluster should not be assigned anything.
            // Otherwise, when copying text from the PDF, we will get the same codepoint multiple
            // times in viewers that don't support `ActualText`.
            //
            // However, in case we are for example exporting to PDF/UA, every glyph is required
            // to have a valid codepoint mapping. So in this case, we still add the codepoints
            // to each glyph in the cluster, this will result in worse copy-pasting in viewers
            // that don't support `ActualText`.
            if !incompatible_codepoint
                && (previous_range != Some(range.clone()) || forbid_invalid_codepoints)
                && codepoints != Some(text)
            {
                pdf_font.set_codepoints(pdf_glyph, text.to_string(), g.location());
            }

            (range, incompatible_codepoint)
        }

        if let Some((count, runs)) = self.whole_word_span() {
            let (head, tail) = self.slice.split_at(count);
            // The span is never empty; if it were, the narrower logic below still runs on the untouched slice.
            if let (Some(first), Some(last)) = (head.first(), head.last()) {
                let text: &'a str = &self.text[first.text_range().start..last.text_range().end];
                let runs = runs.into_iter().map(|run| &head[run]).collect();
                // Map every glyph of the span in order, as the loop below would.
                let mut previous_range = None;
                for glyph in head {
                    let (range, _) = func(
                        glyph,
                        self.context_color,
                        previous_range.take(),
                        self.forbid_invalid_codepoints,
                        self.font_container.borrow_mut(),
                        self.text,
                    );
                    previous_range = Some(range);
                }
                self.slice = tail;
                return Some(GlyphSpan::Spanned { text, runs });
            }
        }

        let mut use_span = None;
        let mut count = 1;
        // Glyphs after the span: a letter, a space, or both.
        let mut trailing = 0;

        let mut iter = self.slice.iter();

        // Get the range of the first glyph, as well as whether it's
        // incompatible.
        let (first_range, first_incompatible) = func(
            iter.next()?,
            self.context_color,
            None,
            self.forbid_invalid_codepoints,
            self.font_container.borrow_mut(),
            self.text,
        );

        let mut prev_range = first_range.clone();

        for next in iter {
            // An unspanned run stops before a word that the whole-word span covers. This is checked before
            // the next glyph is mapped, so that only the glyphs the run keeps are mapped here.
            if use_span == Some(false) && !self.reversed {
                let word_start = self.word_start(count);
                if 0 < word_start && word_start < count && self.word_has_latin_cluster(word_start) {
                    count = word_start;
                    break;
                }
            }

            let (next_range, next_incompatible) = func(
                next,
                self.context_color,
                Some(prev_range.clone()),
                self.forbid_invalid_codepoints,
                self.font_container.borrow_mut(),
                self.text,
            );

            match use_span {
                // In this case, we just started and we are looking at the first two glyphs.
                // This decides whether the current run will be spanned, or not.
                None => {
                    if prev_range == next_range {
                        // The two glyphs are in the same range, so we definitely want this run
                        // to be spanned, and also want to include both glyphs in that run.
                        use_span = Some(true);
                    } else {
                        // Else, whether we use a span depends on whether the first glyph
                        // is incompatible.
                        use_span = Some(first_incompatible);

                        // If either the first glyph or the second glyph are incompatible, they
                        // need to be in separate runs, since they are not part of the same cluster.
                        if first_incompatible || next_incompatible {
                            break;
                        }

                        // If none are incompatible, then `use_span` is false, and we can also
                        // include the next glyph in that unspanned run.
                    }
                }
                // We are currently building a spanned range, and all glyphs
                // are part of the same cluster.
                Some(true) => {
                    if prev_range != next_range {
                        // A narrow ActualText span around a base and its combining mark can
                        // look like a word break to positional extractors. Include one adjacent
                        // standalone letter while keeping its separate drawing operation.
                        let letter_continues = count == 2
                            && !self.reversed
                            && !next_incompatible
                            && prev_range.end == next_range.start
                            && self.slice.get(count + 1).is_none_or(|glyph| glyph.text_range() != next_range)
                            && self.continues_latin_word(0);

                        // PDFium can discard a space between two replacement spans. Include a
                        // directly adjacent space before another multi-glyph cluster in this
                        // span's text, while keeping the space's original drawing operation.
                        let space_continues = !letter_continues
                            && !self.reversed
                            && !next_incompatible
                            && self.space_before_cluster(&prev_range, &next_range, count + 1);

                        if letter_continues {
                            prev_range = next_range;
                            count += 1;
                            trailing += 1;

                            // The letter ends the span, so the space after it would fall between
                            // two spans and PDFium can drop it there. Include that space too when it
                            // precedes another multi-glyph cluster. The loop does not reach this glyph
                            // before the span ends, so map it here as the loop would. An incompatible
                            // space stays outside the span.
                            if let Some(space) = self.slice.get(count) {
                                let space_range = space.text_range();
                                if self.space_before_cluster(&prev_range, &space_range, count + 1) {
                                    let (_, space_incompatible) = func(
                                        space,
                                        self.context_color,
                                        Some(prev_range.clone()),
                                        self.forbid_invalid_codepoints,
                                        self.font_container.borrow_mut(),
                                        self.text,
                                    );
                                    if !space_incompatible {
                                        prev_range = space_range;
                                        count += 1;
                                        trailing += 1;
                                    }
                                }
                            }
                        } else if space_continues {
                            prev_range = next_range;
                            count += 1;
                            trailing += 1;
                        }
                        break;
                    }
                }
                // We are currently building an unspanned range, meaning the
                // glyphs are not part of the same cluster.
                Some(false) => {
                    // If the previous and next glyph are part of the same range this means
                    // that they are part of the same cluster. This means that the previous
                    // AND the next glyph should be part of the upcoming spanned range, not
                    // the current one. To exclude the next glyph, we need to do
                    // `count -= 1` before terminating.
                    if prev_range == next_range {
                        count -= 1;
                        break;
                    }

                    // If the next one is incompatible, terminate the
                    // current run, since the next one needs to be spanned.
                    if next_incompatible {
                        break;
                    }
                }
            }

            prev_range = next_range;
            count += 1;

            // PDF 1.7 § 14.8.2.3.3 says that `/ReversedChars` show strings shall not contain
            // interior space glyphs. Thus, we check whether we have a glyph that is not the first
            // one and which has a space as its text mapping, and if so, stop after it. That a space
            // is in the same cluster as another codepoint should be exceedingly rare, so we do a
            // literal comparison against `" "` instead of a containment check and prefer to
            // continue otherwise.
            if self.reversed && count > 1 && &self.text[prev_range.clone()] == " " {
                break;
            }
        }

        // If we only had one glyph to begin with (and never entered the for loop), then
        // it should be spanned if its codepoint is incompatible.
        if count == 1 {
            use_span = Some(first_incompatible);
        }

        let (head, tail) = self.slice.split_at(count);
        self.slice = tail;

        let fragment = match use_span.unwrap_or(false) {
            true => {
                let (glyphs, tail) = head.split_at(count - trailing);
                GlyphSpan::Spanned {
                    text: &self.text[first_range.start..prev_range.end],
                    // Each trailing glyph keeps its own drawing operation.
                    runs: std::iter::once(glyphs).chain(tail.chunks(1)).collect(),
                }
            }
            false => GlyphSpan::Unspanned(head),
        };

        Some(fragment)
    }
}

pub(crate) struct GlyphGroup<'a, T>
where
    T: Glyph,
{
    pub(crate) font_identifier: FontIdentifier,
    pub(crate) glyphs: &'a [T],
    // This will be stored in normalized form (i.e. at a font size of 1).
    pub(crate) y_offset: f32,
    // This will be stored in normalized form (i.e. at a font size of 1).
    pub(crate) y_advance: f32,
}

impl<'a, T> GlyphGroup<'a, T>
where
    T: Glyph,
{
    pub fn from_props(glyphs: &'a [T], props: GlyphProps) -> Self {
        GlyphGroup {
            font_identifier: props.font_identifier,
            glyphs,
            y_offset: props.y_offset,
            y_advance: props.y_advance,
        }
    }
}

// The GlyphGrouper further segments glyph runs (that already have been segmented
// by `TextSpanner` into subruns that can be encoded as one consecutive run in PDF.
// This is necessary because:
// - The user provides a font for the whole glyph run, but in PDF, the font might
// have to be switched if the glyph maps to a different Type3 font.
// - The glyph contains a y_offset/y_advance, which cannot be expressed as an adjustment
// and requires us to start a new run with a transformation matrix that takes this
// adjustment into account.
pub(crate) struct GlyphGrouper<'a, T>
where
    T: Glyph,
{
    font_container: Rc<RefCell<FontContainer>>,
    context_color: rgb::Color,
    slice: &'a [T],
}

impl<'a, T> GlyphGrouper<'a, T>
where
    T: Glyph,
{
    pub fn new(
        font_container: Rc<RefCell<FontContainer>>,
        context_color: rgb::Color,
        slice: &'a [T],
    ) -> Self {
        Self {
            font_container,
            context_color,
            slice,
        }
    }
}

impl<'a, T> Iterator for GlyphGrouper<'a, T>
where
    T: Glyph,
{
    type Item = GlyphGroup<'a, T>;

    #[inline]
    fn next(&mut self) -> Option<Self::Item> {
        // Guarantees: All glyphs in `head` have the font identifier that is given in
        // `props`, the same size and the same y offset.
        let (head, tail, props) = {
            let mut count = 1;

            let mut iter = self.slice.iter();
            let first = get_glyph_props(
                iter.next()?,
                self.context_color,
                &mut self.font_container.borrow_mut(),
            );

            for next in iter {
                let temp_glyph = get_glyph_props(
                    next,
                    self.context_color,
                    &mut self.font_container.borrow_mut(),
                );

                // If either of those is different, we need to start a new subrun.
                if first.font_identifier != temp_glyph.font_identifier
                    || first.y_offset != temp_glyph.y_offset
                    || first.y_advance != 0.0
                    || temp_glyph.y_advance != 0.0
                {
                    break;
                }

                count += 1;
            }

            let (head, tail) = self.slice.split_at(count);
            (head, tail, first)
        };

        self.slice = tail;

        let glyph_group = GlyphGroup::from_props(head, props);

        Some(glyph_group)
    }
}

pub(crate) struct GlyphProps {
    font_identifier: FontIdentifier,
    y_offset: f32,
    y_advance: f32,
}

pub(crate) fn get_glyph_props<U>(
    g: &U,
    context_color: rgb::Color,
    font_container: &mut FontContainer,
) -> GlyphProps
where
    U: Glyph,
{
    // Safe because we've already added all glyphs in the text spanner.
    let font_identifier = font_container
        .font_identifier(ColoredGlyph::new(g.glyph_id(), context_color))
        .unwrap();

    GlyphProps {
        font_identifier,
        y_offset: g.y_offset(1.0),
        y_advance: g.y_advance(1.0),
    }
}

pub fn use_text_spanner(
    glyphs: &[impl Glyph],
    text: &str,
    context_color: rgb::Color,
    font_container: &mut FontContainer,
) -> bool {
    if glyphs.is_empty() {
        return false;
    }

    let mut do_text_span = false;
    // We _might_ need to group glyphs either if they are mapped to different PDF fonts (which
    // can only happen for Type3 fonts, not CID fonts), or if a glyph has a different y/x offset.
    // Note that it's of course possible that we always use the same Type3 font, but we need to
    // be conservative here.

    let mut check_single = |glyph, do_text_span: &mut bool| {
        // As soon as we know that the glyph run requires a text span, we do not insert any codepoints
        // anymore, because otherwise we might unnecessarily pollute the cmap with entries that
        // wouldn't be necessary. The text spanner will then iterate over the all glyphs again
        // and thus take care of inserting cmap entries for any remaining glyphs we ignore now.
        // The only reason we keep going and don't early abort is in order to fully
        // check the `do_glyph_grouping` property.
        if !*do_text_span {
            check_text_span_prop(glyph, text, context_color, font_container, do_text_span);
        }
    };

    for glyphs in glyphs.windows(2) {
        let prev = &glyphs[0];
        let next = &glyphs[1];

        // If two glyphs are part of the same cluster, we definitely need a text span.
        do_text_span |= prev.text_range() == next.text_range();

        check_single(prev, &mut do_text_span);
    }

    // Since windows checks groups of two, we need to manually check the last glyph
    check_single(glyphs.last().unwrap(), &mut do_text_span);

    do_text_span
}

fn check_text_span_prop(
    glyph: &impl Glyph,
    text: &str,
    context_color: rgb::Color,
    font_container: &mut FontContainer,
    do_text_span: &mut bool,
) {
    let (identifier, pdf_glyph) =
        font_container.add_glyph(ColoredGlyph::new(glyph.glyph_id(), context_color));
    let pdf_font = font_container
        .get_from_identifier_mut(identifier.clone())
        .unwrap();

    let range = glyph.text_range().clone();
    let text = &text[range.clone()];
    let codepoints = pdf_font.get_codepoints(pdf_glyph);

    if codepoints.is_some_and(|t| t != text) {
        // If there already exists an entry, then the codepoints are invalid, and we will have to
        // use a text span.
        *do_text_span = true;
    } else if codepoints.is_none() {
        pdf_font.set_codepoints(pdf_glyph, text.to_string(), glyph.location());
    }
}

/// Add the glyphs of a run inside a replacement text to the font, and map those that have no
/// codepoints yet to their own text, for readers that ignore the replacement.
///
/// The first glyph of a cluster gets the mapping, and the others only with
/// `requires_codepoints`, as in [`GlyphSpanner`]. A glyph with an empty range is left without
/// one, so that a use of it outside the replacement can still set it.
pub(crate) fn map_replaced_glyphs(
    glyphs: &[impl Glyph],
    text: &str,
    requires_codepoints: bool,
    context_color: rgb::Color,
    font_container: &mut FontContainer,
) {
    let mut previous_range = None;
    for glyph in glyphs {
        let (identifier, pdf_glyph) =
            font_container.add_glyph(ColoredGlyph::new(glyph.glyph_id(), context_color));
        let pdf_font = font_container.get_from_identifier_mut(identifier).unwrap();

        let range = glyph.text_range();
        let first = previous_range.as_ref() != Some(&range);
        if !range.is_empty()
            && (first || requires_codepoints)
            && pdf_font.get_codepoints(pdf_glyph).is_none()
        {
            let codepoints = text[range.clone()].to_string();
            pdf_font.set_codepoints(pdf_glyph, codepoints, glyph.location());
        }
        previous_range = Some(range);
    }
}
