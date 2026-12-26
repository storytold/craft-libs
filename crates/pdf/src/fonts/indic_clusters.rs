//! Glyphs a shaping producer drew for Indic consonant clusters, found again by text.
//!
//! A shaped PDF has one glyph for a conjunct (क्ष), a half form (क्), a reph (र्) or a consonant with
//! a nukta (ड़), and its ToUnicode CMap maps that glyph's code to the whole text. New text written
//! one character per glyph would draw क्ष as क ् ष; [`IndicClusters`] gives the code of the font's own
//! glyph instead. The caller reads the font: it supplies the ToUnicode mappings and says which codes
//! it can draw.

use std::collections::HashMap;

/// Most codes [`IndicClusters::new`] reads from ranges of three units or more, however many a font
/// declares: 32 ranges of 128. Past it, [`IndicClusters::find`] looks a cluster up when needed.
const MAX_CANDIDATES: usize = 4096;

/// Longest destination read from a range, in UTF-16 units: the 512 bytes a ToUnicode CMap may give
/// one. Every code of a range builds its text from the whole of it.
const MAX_UNITS: usize = 256;

/// A sequential ToUnicode `bfrange`: code `lo + k` (up to `hi`) maps to `units` (UTF-16) with its
/// last unit moved on by `k`.
#[derive(Clone, Copy, Debug)]
pub struct BfRange<'a> {
    lo: u32,
    hi: u32,
    units: &'a [u16],
}

impl<'a> BfRange<'a> {
    pub fn new(lo: u32, hi: u32, units: &'a [u16]) -> Self {
        Self { lo, hi, units }
    }

    /// The text of the code `offset` past `lo`.
    fn text_at(&self, offset: u16) -> String {
        let last = self.units.len().saturating_sub(1);
        let units = self.units.iter().enumerate().map(|(i, &u)| if i == last { u.wrapping_add(offset) } else { u });
        char::decode_utf16(units).map(|r| r.unwrap_or(char::REPLACEMENT_CHARACTER)).collect()
    }

    /// The code `offset` past `lo`, if the range has it, and its text.
    fn entry(&self, offset: u16) -> Option<(u32, String)> {
        let code = self.lo.checked_add(u32::from(offset)).filter(|&code| code <= self.hi)?;
        Some((code, self.text_at(offset)))
    }

    /// Whether a range of three units or more, up to [`MAX_UNITS`], can map codes to Indic clusters:
    /// it starts with an Indic character, then a nukta or virama of an Indic block.
    fn is_long_cluster(&self) -> bool {
        let second = self.units.get(1).and_then(|&u| char::from_u32(u32::from(u)));
        (3..=MAX_UNITS).contains(&self.units.len()) && is_indic_unit(self.units.first()) && second.is_some_and(|c| is_nukta(c) || is_virama(c))
    }
}

fn is_indic_unit(unit: Option<&u16>) -> bool {
    unit.is_some_and(|u| (0x0900..=0x0D7F).contains(u))
}

/// The codes of a font's Indic cluster glyphs, by the text its ToUnicode CMap gives them.
///
/// ```
/// use craft_pdf::fonts::indic_clusters::{BfRange, IndicClusters};
///
/// // Code 7 draws क्ष as one glyph.
/// let clusters = IndicClusters::new([(7, "क्ष")], std::iter::empty(), |_, _| true);
/// let found = clusters.find("क्षमा", false, std::iter::empty::<BfRange>(), |_, _| true);
/// assert_eq!(found, Some((7, "क्ष".len())));
/// ```
#[derive(Clone, Debug, Default)]
pub struct IndicClusters {
    /// Longest cluster first.
    index: Vec<(String, u32)>,
    /// Whether the range codes read stopped at [`MAX_CANDIDATES`].
    truncated: bool,
}

impl IndicClusters {
    /// Whether a cluster can start with `c`: an Indic character. Text without one needs no index.
    pub fn may_start(c: char) -> bool {
        matches!(c, '\u{0900}'..='\u{0D7F}')
    }

    /// Reads the clusters of a ToUnicode CMap, from its explicit entries (code and text) and its
    /// sequential ranges. `draws` says whether a code shows exactly that text in the font: a later
    /// entry may have remapped it, or the font may have no glyph for it. Among equals the lowest
    /// code is kept.
    ///
    /// In a range only the last unit moves on. With two units, only the codes whose second unit is
    /// a nukta or virama can be a cluster; with more, the second must be one,
    /// and the up to 128 codes whose last unit is in the first character's block are read.
    /// A range whose text is longer than the 256 units a ToUnicode CMap may give it is skipped.
    pub fn new<'a>(
        explicit: impl IntoIterator<Item = (u32, &'a str)>,
        ranges: impl Iterator<Item = BfRange<'a>> + Clone,
        draws: impl Fn(u32, &str) -> bool,
    ) -> Self {
        let explicit = explicit.into_iter().filter(|(_, text)| is_cluster(text)).map(|(code, text)| (code, text.to_owned()));
        let pairs = ranges.clone().filter(|r| r.units.len() == 2 && is_indic_unit(r.units.first())).flat_map(|r| {
            let first = r.units.first().copied().unwrap_or_default();
            let last = r.units.get(1).copied().unwrap_or_default();
            // Where the first character's block has its nuktas and virama.
            [0x3C, 0x4D, 0x7D, 0x7E, 0x7F].into_iter().filter_map(move |offset| r.entry(((first & !0x7F) | offset).checked_sub(last)?))
        });
        let mut longer = ranges.filter(BfRange::is_long_cluster).flat_map(|r| {
            // The last unit can start below the first character's block and reach it later.
            let first = r.units.first().copied().unwrap_or_default();
            let last = r.units.last().copied().unwrap_or_default();
            let start = (first & !0x7F).saturating_sub(last);
            (0..=0x7F).map_while(move |k| r.entry(start.checked_add(k)?))
        });
        let longer_codes: Vec<(u32, String)> = longer.by_ref().take(MAX_CANDIDATES).collect();
        let truncated = longer.next().is_some();
        let mut clusters: HashMap<String, u32> = HashMap::new();
        for (code, text) in explicit.chain(pairs).chain(longer_codes) {
            if is_cluster(&text) && draws(code, &text) {
                clusters.entry(text).and_modify(|c| *c = (*c).min(code)).or_insert(code);
            }
        }
        let mut index: Vec<(String, u32)> = clusters.into_iter().collect();
        index.sort_by(|a, b| b.0.chars().count().cmp(&a.0.chars().count()).then_with(|| a.0.cmp(&b.0)));
        Self { index, truncated }
    }

    /// The code whose glyph draws the longest cluster `text` starts with, and that cluster's length
    /// in bytes. `None` when `text` starts with no cluster the font has, or only with one that does
    /// not belong before what follows it (a half form at the end of a word, say).
    ///
    /// `reph` allows the glyph of a RA + virama at the start of `text`. It is drawn after its
    /// syllable, so it belongs only in text in visual order, and not where the RA is dead rather
    /// than a reph (नर्), which only the caller knows.
    ///
    /// `ranges` and `draws` are those given to [`IndicClusters::new`]. They are read only when the
    /// font declares more range codes than the index holds and `text` starts with an Indic character,
    /// once through the ranges per call.
    pub fn find<'a>(
        &self,
        text: &str,
        reph: bool,
        ranges: impl IntoIterator<Item = BfRange<'a>>,
        draws: impl Fn(u32, &str) -> bool,
    ) -> Option<(u32, usize)> {
        if !text.starts_with(Self::may_start) {
            return None;
        }
        let fits = |cluster: &str| text.strip_prefix(cluster).is_some_and(|after| cluster_fits(cluster, after.chars().next(), reph));
        let found = self.index.iter().find(|(cluster, _)| fits(cluster)).map(|(cluster, code)| (*code, cluster.len()));
        // Past the index's limit, a range it did not read can have a longer cluster, or a lower code.
        let more = self.truncated.then(|| find_in_ranges(text, ranges, |code, cluster| fits(cluster) && draws(code, cluster))).flatten();
        match (found, more) {
            (Some(a), Some(b)) => Some(if (b.1, a.0) > (a.1, b.0) { b } else { a }),
            (a, b) => a.or(b),
        }
    }
}

/// The longest cluster at the start of `text` from a range of three units or more, at the lowest
/// code among equals.
fn find_in_ranges<'a>(text: &str, ranges: impl IntoIterator<Item = BfRange<'a>>, accepts: impl Fn(u32, &str) -> bool) -> Option<(u32, usize)> {
    let found = ranges.into_iter().filter(BfRange::is_long_cluster).filter_map(|r| {
        let (&last, fixed) = r.units.split_last()?;
        let prefix: String = char::decode_utf16(fixed.iter().copied()).collect::<Result<_, _>>().ok()?;
        let next = text.strip_prefix(prefix.as_str())?.chars().next()?;
        let offset = u32::from(next).checked_sub(u32::from(last))?;
        let (code, cluster) = r.entry(u16::try_from(offset).ok()?)?;
        (is_cluster(&cluster) && accepts(code, &cluster)).then_some((code, cluster.len()))
    });
    found.max_by(|a, b| a.1.cmp(&b.1).then(b.0.cmp(&a.0)))
}

/// Whether `text` is an Indic consonant cluster one glyph can stand for: two or more characters
/// of one Indic block (U+0900–U+0D7F), consonants each with an optional nukta, joined by viramas
/// (each optionally followed by ZWJ or ZWNJ), optionally ending in a virama: क्ष, त्र, श्र, क्
/// (half form), र् (reph), ड़ (with a nukta). Vowel signs are left out: a producer that maps a
/// glyph to a whole syllable (कि) gives that text to one of its glyphs, not to what it draws.
fn is_cluster(text: &str) -> bool {
    let mut chars = text.chars().peekable();
    let Some(first) = chars.peek().copied() else { return false };
    let block = u32::from(first) & !0x7F;
    if !(0x0900..=0x0D00).contains(&block) {
        return false;
    }
    let offset = |c: char| (u32::from(c) & !0x7F == block).then_some(u32::from(c) & 0x7F);
    let consonant = |c: char| offset(c).is_some() && is_consonant(c);
    let mut count = 0usize;
    loop {
        match chars.next() {
            Some(c) if consonant(c) => count += 1,
            _ => return false,
        }
        if chars.next_if(|&c| offset(c).is_some() && is_nukta(c)).is_some() {
            count += 1;
        }
        if chars.next_if(|&c| offset(c).is_some() && is_virama(c)).is_none() {
            return chars.next().is_none() && count >= 2;
        }
        count += 1;
        if chars.next_if(|&c| is_joiner(c)).is_some() {
            count += 1;
        }
        if chars.peek().is_none() {
            return count >= 2;
        }
    }
}

/// Whether `c` is a nukta: at offset 0x3C of an Indic block, except in Malayalam, which has a kind
/// of virama there; Gujarati has three more.
fn is_nukta(c: char) -> bool {
    (IndicClusters::may_start(c) && u32::from(c) & 0x7F == 0x3C && c != '\u{0D3C}') || matches!(c, '\u{0AFD}'..='\u{0AFF}')
}

/// Whether `c` is a virama, at offset 0x4D of every Indic block.
fn is_virama(c: char) -> bool {
    IndicClusters::may_start(c) && u32::from(c) & 0x7F == 0x4D
}

/// ZWNJ or ZWJ.
fn is_joiner(c: char) -> bool {
    matches!(c, '\u{200C}' | '\u{200D}')
}

/// Whether `c` is a RA that a virama turns into a reph: Devanagari, Bengali, Assamese, Gujarati,
/// Oriya and Kannada.
fn has_reph(c: char) -> bool {
    matches!(c, '\u{0930}' | '\u{09B0}' | '\u{09F0}' | '\u{0AB0}' | '\u{0B30}' | '\u{0CB0}')
}

/// Whether `c` is an Indic consonant: every block has its own at offsets 0x15–0x39, and most have
/// a few more elsewhere (Unicode's `Indic_Syllabic_Category=Consonant`).
fn is_consonant(c: char) -> bool {
    (IndicClusters::may_start(c) && (0x15..=0x39).contains(&(u32::from(c) & 0x7F)))
        || matches!(c,
            '\u{0958}'..='\u{095F}' | '\u{0978}'..='\u{097F}' // Devanagari
            | '\u{09DC}' | '\u{09DD}' | '\u{09DF}' | '\u{09F0}' | '\u{09F1}' // Bengali and Assamese
            | '\u{0A59}'..='\u{0A5C}' | '\u{0A5E}' // Gurmukhi
            | '\u{0AF9}' // Gujarati
            | '\u{0B5C}' | '\u{0B5D}' | '\u{0B5F}' | '\u{0B71}' // Oriya
            | '\u{0C58}'..='\u{0C5A}' // Telugu
            | '\u{0CDE}' // Kannada
            | '\u{0D3A}' // Malayalam
        )
}

/// Whether a cluster glyph ([`is_cluster`]) draws `cluster` where `next` follows it. A reph
/// (RA + virama, see [`has_reph`]) is drawn after its syllable, so its glyph belongs only
/// where `reph` allows it. That holds for a longer cluster that starts with one (र्क) too: a producer
/// can give that text to the plain क it draws beside the reph. A half form (a cluster ending in a virama) belongs only before a
/// consonant other than RA, or an explicit ZWJ: at the end of a word (पश्चात्) the halant shows,
/// and before RA (क्र) the font draws RA below. Neither belongs before a ZWJ or ZWNJ that makes
/// an eyelash RA or an explicit halant form; a glyph whose own text has the joiner is that form,
/// except in Telugu, where RA + virama + ZWJ is how a reph is written.
fn cluster_fits(cluster: &str, next: Option<char>, reph: bool) -> bool {
    let offset = |c: char| u32::from(c) & 0x7F;
    let same_block = |c: char, of: char| u32::from(c) & !0x7F == u32::from(of) & !0x7F;
    let mut chars = cluster.chars();
    let (Some(first), Some(last)) = (chars.next(), cluster.chars().last()) else { return false };
    let reph_start = has_reph(first) && chars.next().is_some_and(is_virama);
    let third = chars.next();
    if !reph && cluster.starts_with("\u{0C30}\u{0C4D}\u{200D}") {
        return false;
    }
    if reph_start && !third.is_some_and(is_joiner) {
        if !reph {
            return false;
        }
        if third.is_none() {
            return !next.is_some_and(is_joiner);
        }
    }
    if !is_virama(last) {
        return true;
    }
    next.is_some_and(|c| {
        let ra = offset(c) == 0x30 || c == '\u{09F0}';
        c == '\u{200D}' || (same_block(c, first) && is_consonant(c) && !ra)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn units(text: &str) -> Vec<u16> {
        text.encode_utf16().collect()
    }

    /// `text` split into the clusters found (code and text) and the characters left between them.
    fn split(clusters: &IndicClusters, ranges: &[BfRange<'_>], text: &str, reph: bool) -> Vec<(Option<u32>, String)> {
        let mut out = Vec::new();
        let mut rest = text;
        while let Some(c) = rest.chars().next() {
            let found = clusters.find(rest, reph, ranges.iter().copied(), |_, _| true);
            let len = found.map_or(c.len_utf8(), |(_, len)| len);
            out.push((found.map(|(code, _)| code), rest[..len].to_owned()));
            rest = &rest[len..];
        }
        out
    }

    fn parts(expected: &[(Option<u32>, &str)]) -> Vec<(Option<u32>, String)> {
        expected.iter().map(|(code, text)| (*code, (*text).to_owned())).collect()
    }

    /// The longest cluster wins, and a syllable's glyph, whose text has a vowel sign, is no cluster.
    #[test]
    fn conjuncts_and_nukta_forms_use_their_own_glyphs() {
        let clusters = IndicClusters::new([(1, "क्"), (2, "क्ष"), (3, "ड़"), (4, "कि"), (5, "ક્ષ")], std::iter::empty(), |_, _| true);
        assert_eq!(split(&clusters, &[], "क्षक्त", false), parts(&[(Some(2), "क्ष"), (Some(1), "क्"), (None, "त")]));
        assert_eq!(split(&clusters, &[], "ड़कि", false), parts(&[(Some(3), "ड़"), (None, "क"), (None, "ि")]));
        assert_eq!(split(&clusters, &[], "ક્ષ", false), parts(&[(Some(5), "ક્ષ")]));
    }

    /// The reph glyph only where the caller allows it, and a half form only before a consonant.
    #[test]
    fn reph_and_half_form_glyphs_only_where_they_belong() {
        let clusters = IndicClusters::new([(1, "र्"), (2, "त्")], std::iter::empty(), |_, _| true);
        assert_eq!(clusters.find("र्", true, [], |_, _| true).map(|f| f.0), Some(1));
        assert_eq!(clusters.find("र्", false, [], |_, _| true), None);
        // An eyelash RA is no reph.
        assert_eq!(clusters.find("र्\u{200D}य", true, [], |_, _| true), None);
        assert_eq!(clusters.find("त्म", false, [], |_, _| true).map(|f| f.0), Some(2));
        for text in ["त्", "त् म", "त्र", "त्\u{200C}म"] {
            assert_eq!(clusters.find(text, false, [], |_, _| true), None, "{text}");
        }
    }

    /// Where a reph is allowed, a longer cluster that starts with one still follows the half form rule.
    #[test]
    fn a_half_form_after_a_reph_only_before_a_consonant() {
        let clusters = IndicClusters::new([(7, "र्क्"), (8, "र्ग")], std::iter::empty(), |_, _| true);
        assert_eq!(clusters.find("र्क्", true, [], |_, _| true), None);
        assert_eq!(clusters.find("र्क्ष", true, [], |_, _| true).map(|f| f.0), Some(7));
        assert_eq!(clusters.find("र्ग", true, [], |_, _| true).map(|f| f.0), Some(8));
        assert_eq!(clusters.find("र्ग", false, [], |_, _| true), None);
    }

    /// The glyph of an eyelash RA, whose text has the joiner, is no reph.
    #[test]
    fn an_eyelash_ra_glyph_needs_no_reph() {
        let clusters = IndicClusters::new([(7, "र्\u{200D}"), (8, "र्")], std::iter::empty(), |_, _| true);
        for reph in [false, true] {
            assert_eq!(clusters.find("र्\u{200D}य", reph, [], |_, _| true), Some((7, "र्\u{200D}".len())));
        }
        assert_eq!(clusters.find("र्य", false, [], |_, _| true), None);
    }

    /// The reph glyph of every script that has one needs the caller's leave.
    #[test]
    fn each_scripts_reph_only_where_allowed() {
        for (reph, ka) in
            [("\u{09B0}\u{09CD}", '\u{0995}'), ("\u{09F0}\u{09CD}", '\u{0995}'), ("\u{0B30}\u{0B4D}", '\u{0B15}'), ("\u{0CB0}\u{0CCD}", '\u{0C95}')]
        {
            let clusters = IndicClusters::new([(7, reph)], std::iter::empty(), |_, _| true);
            assert_eq!(clusters.find(&format!("{reph}{ka}"), false, [], |_, _| true), None, "{reph}");
            assert_eq!(clusters.find(reph, true, [], |_, _| true), Some((7, reph.len())), "{reph}");
        }
    }

    /// Telugu writes its reph with a ZWJ; without one, RA joins a cluster like any consonant.
    #[test]
    fn telugus_reph_has_a_joiner() {
        let (reph, longer, ka) = ("\u{0C30}\u{0C4D}\u{200D}", "\u{0C30}\u{0C4D}\u{200D}\u{0C15}", "\u{0C30}\u{0C4D}\u{0C15}");
        for text in [reph, longer] {
            let clusters = IndicClusters::new([(7, text)], std::iter::empty(), |_, _| true);
            assert_eq!(clusters.find(longer, false, [], |_, _| true), None);
            assert_eq!(clusters.find(longer, true, [], |_, _| true), Some((7, text.len())));
        }
        let clusters = IndicClusters::new([(7, ka)], std::iter::empty(), |_, _| true);
        assert_eq!(clusters.find(ka, false, [], |_, _| true), Some((7, ka.len())));
    }

    /// Malayalam's sign at the usual place of a nukta is a virama, so it makes no nukta form.
    #[test]
    fn malayalams_circular_virama_is_no_nukta() {
        assert!(!is_cluster("\u{0D15}\u{0D3C}"));
        assert!(is_cluster("\u{0D15}\u{0D4D}\u{0D15}"));
    }

    /// Gujarati's extra nuktas join clusters, from an entry and from ranges of two and three units.
    #[test]
    fn gujaratis_other_nuktas_join_clusters() {
        let (jha, conjunct) = ("\u{0A9D}\u{0AFF}", "\u{0A9D}\u{0AFF}\u{0ACD}");
        let (pair, long) = (units("\u{0A9D}\u{0AFD}"), units(conjunct));
        let explicit = IndicClusters::new([(7, jha)], std::iter::empty(), |_, _| true);
        assert_eq!(explicit.find(jha, false, [], |_, _| true), Some((7, jha.len())));
        let ranges = [BfRange::new(1, 3, &pair), BfRange::new(9, 9, &long)];
        let from_ranges = IndicClusters::new([], ranges.iter().copied(), |_, _| true);
        assert_eq!(from_ranges.find(jha, false, ranges, |_, _| true), Some((3, jha.len())));
        assert_eq!(from_ranges.find(&format!("{conjunct}\u{0A95}"), false, ranges, |_, _| true), Some((9, conjunct.len())));
    }

    /// Consonants outside the places every block shares join clusters too, and a vowel there does not.
    #[test]
    fn each_scripts_own_consonants_join_clusters() {
        for text in [
            "\u{0915}\u{094D}\u{097B}",
            "\u{0A95}\u{0ACD}\u{0AF9}",
            "\u{0B15}\u{0B4D}\u{0B71}",
            "\u{0C15}\u{0C4D}\u{0C58}",
            "\u{0C95}\u{0CCD}\u{0CDE}",
        ] {
            let clusters = IndicClusters::new([(7, text)], std::iter::empty(), |_, _| true);
            assert_eq!(clusters.find(text, false, [], |_, _| true), Some((7, text.len())), "{text}");
        }
        assert!(!is_cluster("\u{0D15}\u{0D4D}\u{0D5F}"));
    }

    /// A range whose last unit starts below the cluster's block is read from where it reaches the
    /// block, by the index and by the lookup past its limit.
    #[test]
    fn a_range_that_reaches_its_block_late_is_read() {
        let (many, late) = (units("क्क"), units("\u{0995}\u{09CD}\u{0915}"));
        let kka = "\u{0995}\u{09CD}\u{0995}";
        let range = BfRange::new(0x100, 0x180, &late);
        let clusters = IndicClusters::new([], std::iter::once(range), |_, _| true);
        assert_eq!(clusters.find(kka, false, [], |_, _| true), Some((0x180, kka.len())));
        let mut ranges: Vec<BfRange<'_>> = (0..33).map(|i| BfRange::new(0x1000 + i * 0x80, 0x107F + i * 0x80, &many)).collect();
        ranges.push(range);
        let clusters = IndicClusters::new([], ranges.iter().copied(), |_, _| true);
        assert!(clusters.truncated);
        assert_eq!(clusters.find(kka, false, ranges, |_, _| true), Some((0x180, kka.len())));
    }

    /// A code the font does not draw is left out, and the lowest of the others is kept.
    #[test]
    fn only_codes_the_font_draws_are_used() {
        let clusters = IndicClusters::new([(9, "क्ष"), (3, "क्ष"), (5, "क्ष")], std::iter::empty(), |code, _| code != 3);
        assert_eq!(clusters.find("क्ष", false, [], |_, _| true).map(|f| f.0), Some(5));
    }

    /// A font with more cluster ranges than the index reads still finds a cluster from a range past
    /// that limit, and the longest one wins, also over a shorter one the index has. A two-unit
    /// range gives its nukta form in its own script.
    #[test]
    fn a_cluster_past_the_indexed_ranges_is_still_found() {
        // 33 ranges of 128 codes for क् + a consonant, more than the index reads; then ख्ष/ख्स and
        // ख्ष्क/ख्ष्ख past it; the half form ख् on its own; and Bengali क + a sign (ক় at 506F).
        let (many, short, long, bengali) = (units("क्क"), units("ख्ष"), units("ख्ष्क"), units("\u{0995}\u{094D}"));
        let mut ranges: Vec<BfRange<'_>> = (0..33).map(|i| BfRange::new(0x1000 + i * 0x80, 0x107F + i * 0x80, &many)).collect();
        ranges.push(BfRange::new(0x3000, 0x3001, &short));
        ranges.push(BfRange::new(0x4000, 0x4001, &long));
        ranges.push(BfRange::new(0x5000, 0x507F, &bengali));
        let clusters = IndicClusters::new([(0x41, "ख्")], ranges.iter().copied(), |_, _| true);
        assert!(clusters.truncated);
        for (text, code) in [("ख्ष", 0x3000), ("ख्स", 0x3001), ("ख्ष्क", 0x4000), ("ख्त", 0x41), ("\u{0995}\u{09BC}", 0x506F)]
        {
            let len = if code == 0x41 { "ख्".len() } else { text.len() };
            assert_eq!(clusters.find(text, false, ranges.iter().copied(), |_, _| true), Some((code, len)), "{text}");
        }
        // The caller's check also holds for a range the index did not read.
        assert_eq!(clusters.find("ख्ष", false, ranges.iter().copied(), |code, _| code != 0x3000), Some((0x41, "ख्".len())));
    }

    /// Between the index and a range it did not read, the lowest code wins for the same cluster.
    #[test]
    fn a_lower_code_past_the_indexed_ranges_wins() {
        let (many, one) = (units("क्क"), units("ख्ष"));
        let mut ranges: Vec<BfRange<'_>> = (0..33).map(|i| BfRange::new(0x1000 + i * 0x80, 0x107F + i * 0x80, &many)).collect();
        ranges.push(BfRange::new(7, 7, &one));
        for (indexed, expected) in [(1000, 7), (3, 3)] {
            let clusters = IndicClusters::new([(indexed, "ख्ष")], ranges.iter().copied(), |_, _| true);
            assert_eq!(clusters.find("ख्ष", false, ranges.iter().copied(), |_, _| true).map(|f| f.0), Some(expected));
        }
    }

    /// Assamese ৰ and ৱ join clusters; before ৰ, as before any RA, no half form is drawn.
    #[test]
    fn assamese_consonants_join_clusters() {
        let (kra, half, kwa) = ("\u{0995}\u{09CD}\u{09F0}", "\u{0995}\u{09CD}", "\u{0995}\u{09CD}\u{09F1}");
        let all = IndicClusters::new([(1, kra), (2, half)], std::iter::empty(), |_, _| true);
        assert_eq!(all.find(kra, false, [], |_, _| true), Some((1, kra.len())));
        assert_eq!(all.find(kwa, false, [], |_, _| true), Some((2, half.len())));
        let only_half = IndicClusters::new([(2, half)], std::iter::empty(), |_, _| true);
        assert_eq!(only_half.find(kra, false, [], |_, _| true), None);
    }

    /// Text that starts with no Indic character reads no range, however many the font has.
    #[test]
    fn other_text_reads_no_ranges() {
        let many = units("क्क");
        let ranges: Vec<BfRange<'_>> = (0..33).map(|i| BfRange::new(0x1000 + i * 0x80, 0x107F + i * 0x80, &many)).collect();
        let clusters = IndicClusters::new([], ranges.iter().copied(), |_, _| true);
        assert!(clusters.truncated);
        let read = std::cell::Cell::new(0);
        let counted = || ranges.iter().copied().inspect(|_| read.set(read.get() + 1));
        for text in ["", "a", "aक्क", "\u{200D}क"] {
            assert_eq!(clusters.find(text, true, counted(), |_, _| true), None, "{text}");
        }
        assert_eq!(read.get(), 0);
        assert!(clusters.find("क्क", false, counted(), |_, _| true).is_some());
        assert_eq!(read.get(), ranges.len());
    }

    /// A range whose text is longer than a CMap allows is skipped, not built for each of its codes.
    #[test]
    fn a_range_with_too_long_a_text_is_skipped() {
        for (count, expected) in [(127, true), (128, false)] {
            let text = format!("{}क", "क्".repeat(count));
            let long = units(&text);
            let drawn = std::cell::Cell::new(false);
            IndicClusters::new([], std::iter::once(BfRange::new(1, 1, &long)), |_, _| {
                drawn.set(true);
                true
            });
            assert_eq!(drawn.get(), expected, "{} units", long.len());
        }
    }

    /// Ranges at the end of the code space, or with units that are no text, give no cluster and no
    /// overflow.
    #[test]
    fn malformed_ranges_are_harmless() {
        let (pair, long, broken) = (units("क\u{0901}"), units("क्क"), [0x0915, 0x094D, 0xD800]);
        let ranges = [
            BfRange::new(u32::MAX, u32::MAX, &pair),
            BfRange::new(u32::MAX - 1, u32::MAX, &long),
            BfRange::new(9, 3, &long),
            BfRange::new(1, 2, &broken),
            BfRange::new(1, 2, &[]),
        ];
        let clusters = IndicClusters::new([], ranges.iter().copied(), |_, _| true);
        assert_eq!(clusters.find("क्क", false, ranges, |_, _| true).map(|f| f.0), Some(u32::MAX - 1));
        assert_eq!(clusters.find("क्घ", false, ranges, |_, _| true), None);
    }
}
