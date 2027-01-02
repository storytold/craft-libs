//! Which grapheme clusters a font draws with composed letters. A letter with combining marks (`e`
//! and U+0301) is drawn with the glyph of the composed letter (`é`) in a font that has one, so the
//! font needs no glyph for the mark.

use std::collections::BTreeMap;

use icu_normalizer::properties::{CanonicalDecomposition, Decomposed};
use icu_properties::CodePointMapData;
use icu_properties::props::{GeneralCategory, GeneralCategoryGroup};

use crate::shaper_rules::{ShaperRules, mark_class, move_meteg};

/// The most marks after one letter that the shaper puts in its order.
const MAX_ORDERED_MARKS: usize = 32;

/// Is `c`, with `next` after it, a jamo vowel or trailing consonant that composes with the jamo or
/// syllable before it? A syllable with an old trailing consonant stays in jamo.
fn is_joining_jamo(c: char, next: Option<char>) -> bool {
    let old_trailing = next.is_some_and(|next| matches!(next, '\u{11C3}'..='\u{11FF}' | '\u{D7CB}'..='\u{D7FB}'));
    matches!(c, '\u{1161}'..='\u{1175}' if !old_trailing) || matches!(c, '\u{11A8}'..='\u{11C2}')
}

fn is_mark(c: char) -> bool {
    GeneralCategoryGroup::Mark.contains(CodePointMapData::<GeneralCategory>::new().get(c))
}

/// Appends the parts of `c`'s canonical decomposition that the font can draw, splitting the first
/// part further where the font has those parts too. Returns false and appends nothing when the font
/// cannot draw `c` in parts, and for the Indic letters that the font's `rules` keep whole.
fn decompose_in_font(c: char, rules: ShaperRules, has: &impl Fn(char) -> bool, parts: &mut Vec<char>) -> bool {
    if !rules.splits_indic && matches!(c, '\u{0931}' | '\u{09DC}' | '\u{09DD}' | '\u{0B94}') {
        return false;
    }
    let (first, last) = match CanonicalDecomposition::new().decompose(c) {
        Decomposed::Default => return false,
        Decomposed::Singleton(first) => (first, None),
        Decomposed::Expansion(first, last) => (first, Some(last)),
    };
    if last.is_some_and(|last| !has(last)) {
        return false;
    }
    if !decompose_in_font(first, rules, has, parts) {
        if !has(first) {
            return false;
        }
        parts.push(first);
    }
    parts.extend(last);
    true
}

/// The characters of `cluster`, each taken apart where a font with the characters `has` and `rules`
/// can draw the parts, with the marks in the shaper's order. A run of more than `MAX_ORDERED_MARKS`
/// marks stays in typed order, and a single character stays whole.
fn ordered_parts(cluster: &str, rules: ShaperRules, has: &impl Fn(char) -> bool) -> Vec<char> {
    let characters: Vec<char> = cluster.chars().collect();
    if characters.len() < 2 {
        return characters;
    }
    let mut parts: Vec<char> = vec![];
    // A letter and its marks. The shaper takes none of them apart when a variation selector is among them.
    for letter in characters.chunk_by(|_, &next| is_mark(next)) {
        let has_selector = letter.iter().any(|c| matches!(c, '\u{FE00}'..='\u{FE0F}' | '\u{E0100}'..='\u{E01EF}'));
        for &c in letter {
            if has_selector || !decompose_in_font(c, rules, has, &mut parts) {
                parts.push(c);
            }
        }
    }
    // Only the shaper of Hebrew text moves a meteg.
    let is_hebrew = parts.iter().any(|&c| is_hebrew_letter(c));
    for marks in parts.split_mut(|&c| mark_class(c) == 0) {
        if marks.len() <= MAX_ORDERED_MARKS {
            marks.sort_by_key(|&c| mark_class(c));
            if is_hebrew {
                move_meteg(marks);
            }
        }
    }
    parts
}

/// Whether `c` is a letter of the Hebrew script, a ligature or a presentation form included.
fn is_hebrew_letter(c: char) -> bool {
    matches!(c, '\u{05D0}'..='\u{05EA}' | '\u{05EF}'..='\u{05F2}' | '\u{FB1D}' | '\u{FB1F}'..='\u{FB28}' | '\u{FB2A}'..='\u{FB4F}')
}

/// The letters that some font could compose from a letter of `cluster` and any of its marks, each
/// once. A font without `ẹ` leaves U+0323 out of `e`, U+0323 and U+0301, and can still compose `é`.
/// Syllables composed from jamo are not among them, because every font composes those.
pub(crate) fn compositions(cluster: &str) -> Vec<char> {
    let mut found = vec![];
    // The letters the next mark could compose with. Each has the class of the last mark left out
    // after it, the lowest one where there are several ways to the letter.
    let mut letters: BTreeMap<char, Option<u8>> = BTreeMap::new();
    for c in ordered_parts(cluster, ShaperRules::ANY_FONT, &|_| true) {
        let class = mark_class(c);
        let mut next: BTreeMap<char, Option<u8>> = BTreeMap::new();
        let mut keep = |letter: char, left_out: Option<u8>| {
            next.entry(letter).and_modify(|lowest| *lowest = left_out.min(*lowest)).or_insert(left_out);
        };
        for (letter, left_out) in letters {
            // A mark left out before this one, of the same class or a higher one, keeps them apart.
            if left_out < Some(class)
                && is_mark(c)
                && !is_mark(letter)
                && let Some(whole) = ShaperRules::ANY_FONT.compose(letter, c)
            {
                keep(whole, left_out);
                if !found.contains(&whole) {
                    found.push(whole);
                }
            }
            if class != 0 {
                keep(letter, Some(class));
            }
        }
        // The next marks belong to this character.
        if class == 0 {
            keep(c, None);
        }
        letters = next;
    }
    found
}

/// Return the characters a font with the characters `has` and `rules` uses to draw the grapheme cluster `cluster`.
/// Compose letters with their marks one mark at a time when the font has the composed letter.
/// Process marks in the shaper's order. A run of more than `MAX_ORDERED_MARKS` marks stays in typed order.
/// The result may contain characters the font lacks. A caller can check for missing characters to
/// tell whether the font can draw the cluster. Return a single character unchanged.
pub(crate) fn composed(cluster: &str, rules: ShaperRules, has: impl Fn(char) -> bool) -> Vec<char> {
    let mut drawn: Vec<char> = vec![];
    // The place in `drawn` of the character the next marks compose with.
    let mut base = 0;
    let mut parts = ordered_parts(cluster, rules, &has).into_iter().peekable();
    while let Some(c) = parts.next() {
        let class = mark_class(c);
        // A mark that stays between the two, of the same class or a higher one, keeps them apart.
        let adjacent = drawn.len() == base + 1 || drawn.last().is_some_and(|&last| mark_class(last) < class);
        if adjacent
            && let Some(letter) = drawn.get_mut(base)
            && let Some(whole) = rules.compose(*letter, c)
            // Jamo compose into the whole syllable, also when the font lacks it.
            && (is_joining_jamo(c, parts.peek().copied()) || (is_mark(c) && !is_mark(*letter) && has(whole)))
        {
            *letter = whole;
            continue;
        }
        drawn.push(c);
        if class == 0 {
            base = drawn.len() - 1;
        }
    }
    drawn
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::fallback::cluster_characters;
    use harfrust::{Buffer, Font, ShapeOptions, ShaperFont, shape};

    /// A font whose glyphs 1, 2 and so on are the characters `characters`, with the tables `tables`.
    pub(crate) fn font_with(characters: &str, tables: Vec<(&[u8; 4], Vec<u8>)>) -> Vec<u8> {
        let mut characters: Vec<u32> = characters.chars().map(u32::from).collect();
        characters.sort_unstable();
        let count = characters.len() as u32;
        let mut cmap = [0u16, 1, 3, 10, 0, 12, 12, 0].map(u16::to_be_bytes).concat();
        cmap.extend([16 + 12 * count, 0, count].map(u32::to_be_bytes).concat());
        for (c, glyph) in characters.into_iter().zip(1u32..) {
            cmap.extend([c, c, glyph].map(u32::to_be_bytes).concat());
        }
        let glyphs = (count as u16 + 1).to_be_bytes();
        let mut head = vec![0; 54];
        head[18..20].copy_from_slice(&1000u16.to_be_bytes());
        let mut hhea = vec![0; 36];
        hhea[35] = 1;
        let mut hmtx = vec![0, 100, 0, 0];
        hmtx.resize(4 + 2 * count as usize, 0);
        let mut builder = write_fonts::FontBuilder::new();
        let maxp = vec![0, 0, 0x50, 0, glyphs[0], glyphs[1]];
        let required: [(&[u8; 4], Vec<u8>); 5] = [(b"cmap", cmap), (b"head", head), (b"hhea", hhea), (b"hmtx", hmtx), (b"maxp", maxp)];
        for (tag, bytes) in required.into_iter().chain(tables) {
            builder.add_raw(write_fonts::types::Tag::new(tag), bytes);
        }
        builder.build()
    }

    /// Does the shaper draw `cluster` in a font with the characters `characters` without a missing glyph?
    fn shapes(characters: &str, cluster: &str) -> bool {
        draws(&font_with(characters, vec![]), cluster)
    }

    /// Does the shaper draw `cluster` in the font `bytes` without a missing glyph?
    fn draws(bytes: &[u8], cluster: &str) -> bool {
        let glyphs = glyphs(bytes, cluster);
        assert!(!glyphs.is_empty());
        glyphs.iter().all(|&glyph| glyph != 0)
    }

    /// The glyphs the shaper draws `cluster` with in the font `bytes`.
    fn glyphs(bytes: &[u8], cluster: &str) -> Vec<u32> {
        let font = Font::new(bytes.to_vec(), 0).unwrap();
        let mut buffer = Buffer::new();
        buffer.push_str(cluster);
        buffer.guess_segment_properties();
        shape(&ShaperFont::new(&font), &mut buffer, ShapeOptions::new()).unwrap();
        buffer.glyph_infos().iter().map(|glyph| glyph.glyph_id).collect()
    }

    /// A letter that the font has only in parts is taken apart, and its marks compose again with the
    /// letter as far as the font has the composed letters.
    #[test]
    fn a_letter_taken_apart_beside_a_joiner_composes_with_the_marks_the_font_has() {
        let characters = " eê\u{302}\u{323}";
        let cluster = "ệ\u{200D}";
        assert_eq!(composed(cluster, ShaperRules::default(), |c| characters.contains(c)), ['ê', '\u{323}', '\u{200D}']);
        // The glyphs of ê and U+0323, and the space's for the joiner.
        assert_eq!(glyphs(&font_with(characters, vec![]), cluster), [3, 5, 1]);
    }

    #[test]
    fn marks_compose_as_in_the_shaper() {
        let long = |accents: usize| format!("e{}\u{323}", "\u{301}".repeat(accents));
        let (ordered, unordered) = (long(31), long(32));
        for (characters, cluster, drawable) in [
            ("eé", "e\u{301}", true),
            ("e", "e\u{301}", false),
            // The mark below comes first: ẹ, then ệ.
            ("eẹệ", "e\u{302}\u{323}", true),
            // The shaper never gets to ệ without ẹ.
            ("eệ", "e\u{302}\u{323}", false),
            ("eê\u{323}", "e\u{323}\u{302}", true),
            ("eê\u{302}ế", "ê\u{301}", true),
            ("ỚƠỢ\u{301}", "Ớ\u{323}", true),
            // A mark of the same class before it keeps the second mark from the letter.
            ("eē\u{301}", "e\u{301}\u{304}", false),
            // Hangul jamo, with and without the syllable that lacks its last consonant.
            ("한", "\u{1112}\u{1161}\u{11AB}", true),
            ("하", "\u{1112}\u{1161}\u{11AB}", false),
            ("하\u{11AB}", "\u{1112}\u{1161}\u{11AB}", false),
            ("하\u{11C3}", "\u{1112}\u{1161}\u{11C3}", false),
            // The angstrom sign is drawn as Å, which composes with the accent.
            ("ÅǺ", "\u{212B}\u{301}", true),
            // A Mongolian selector, unlike the others, lets the shaper take the letter apart.
            ("eẹệ\u{302}\u{180B}", "ê\u{323}\u{180B}", true),
            // The shaper keeps the letter rra whole.
            ("र\u{93C}\u{93F}", "\u{931}\u{93F}", false),
            // The shaper moves U+0331 before the hiriq after a Hebrew letter alone. Here it stays, and keeps U+0323 from the e.
            ("eẹ\u{5B7}\u{5B4}\u{331}", "e\u{5B7}\u{5B4}\u{331}\u{323}", false),
            // The shaper leaves a longer run of marks in the order it was typed.
            ("eẹ\u{301}", &ordered, true),
            ("eẹ\u{301}", &unordered, false),
        ] {
            let has = |c| characters.contains(c);
            assert_eq!(shapes(characters, cluster), drawable, "the shaper, {cluster:?} in a font with {characters:?}");
            assert_eq!(composed(cluster, ShaperRules::default(), has).into_iter().all(has), drawable, "{cluster:?} in a font with {characters:?}");
        }
    }

    /// The shaper hides a character that shows nothing in a font with a space, but not U+1BCA0.
    #[test]
    fn a_font_draws_the_clusters_with_hidden_characters_that_the_shaper_draws_in_it() {
        for (cluster, drawable) in [
            ("a\u{AD}", true),
            ("a\u{34F}", true),
            ("a\u{61C}", true),
            ("a\u{17B4}", true),
            ("a\u{180B}", true),
            ("a\u{180E}", true),
            ("a\u{180F}", true),
            ("a\u{200B}", true),
            ("a\u{200E}", true),
            ("a\u{202A}", true),
            ("a\u{2060}", true),
            ("a\u{FE0F}", true),
            ("a\u{FEFF}", true),
            ("a\u{FFF0}", true),
            ("a\u{1BCA0}", false),
            ("a\u{1D173}", true),
            ("a\u{E0001}", true),
            ("a\u{E0100}", true),
            ("a\u{3164}", false),
            ("\u{200B}", true),
        ] {
            assert_eq!(shapes("a ", cluster), drawable, "the shaper, {cluster:?}");
            assert_eq!(cluster_characters(cluster, ShaperRules::default(), |c| "a ".contains(c)).is_some(), drawable, "{cluster:?}");
        }
    }

    /// A GSUB or GPOS table whose only script is `script`, with the feature `feature` or none, and no
    /// lookups.
    fn layout_table(script: &[u8; 4], feature: Option<&[u8; 4]>) -> Vec<u8> {
        let count = u8::from(feature.is_some());
        let features = 28 + 2 * count;
        let mut table = vec![0, 1, 0, 0, 0, 10, 0, features, 0, features + 2 + 10 * count];
        // The script list with one record, and the script with its default language.
        table.extend([0, 1]);
        table.extend(script);
        table.extend([0, 8, 0, 4, 0, 0]);
        table.extend([0, 0, 0xFF, 0xFF, 0, count]);
        table.extend(feature.iter().flat_map(|_| [0, 0]));
        // The feature list, and the feature without lookups.
        table.extend([0, count]);
        table.extend(feature.iter().flat_map(|tag| [tag[0], tag[1], tag[2], tag[3], 0, 8, 0, 0, 0, 0]));
        table.extend([0, 0]);
        table
    }

    /// The scripts and features in a font's tables decide how the shaper composes some letters.
    #[test]
    fn a_font_composes_letters_as_its_tables_select() {
        type Tables = Vec<(&'static [u8; 4], Vec<u8>)>;
        let gsub = |script| -> Tables { vec![(b"GSUB", layout_table(script, None))] };
        let gpos = |feature| -> Tables { vec![(b"GPOS", layout_table(b"hebr", feature))] };
        let morx = || -> Tables { vec![(b"morx", vec![0, 2, 0, 0, 0, 0, 0, 0])] };
        let (rra, rra_parts) = ("\u{931}\u{93F}", "\u{930}\u{93C}\u{93F}");
        let (yya, yya_parts) = ("\u{9DF}\u{9BF}", "\u{9AF}\u{9BC}\u{9BF}");
        let (bengali_rra, bengali_rra_parts) = ("\u{9DC}\u{9BF}", "\u{9A1}\u{9BC}\u{9BF}");
        let (tamil_au, tamil_au_parts) = ("\u{B94}\u{B82}", "\u{B92}\u{BD7}\u{B82}");
        // The shin dot composes before the dagesh.
        let (shin, shin_parts) = ("\u{FB2A}\u{FB2C}", "\u{5E9}\u{5BC}\u{5C1}");
        let kerx = || (b"kerx", vec![0, 2, 0, 0, 0, 0, 0, 0]);
        let hebrew_gsub = |feature| (b"GSUB", layout_table(b"hebr", feature));
        let hebrew_marks = || (b"GPOS", layout_table(b"hebr", Some(b"mark")));
        // Chains that declare these numbers of subtables and have none.
        let morx_chains = |counts: &[u32]| {
            let chains = counts.iter().flat_map(|&count| [1, 16, 0, count]);
            [2 << 16, counts.len() as u32].into_iter().chain(chains).flat_map(u32::to_be_bytes).collect::<Vec<u8>>()
        };
        let cases: [(Tables, &str, &str, bool); 31] = [
            (vec![], rra_parts, rra, false),
            (gsub(b"dev2"), rra_parts, rra, false),
            (gsub(b"DFLT"), rra_parts, rra, true),
            (gsub(b"latn"), rra_parts, rra, true),
            (gsub(b"dev3"), rra_parts, rra, true),
            (morx(), rra_parts, rra, true),
            (vec![(b"morx", vec![0])], rra_parts, rra, false),
            (vec![], yya, yya_parts, true),
            (gsub(b"beng"), yya, yya_parts, true),
            (gsub(b"DFLT"), yya, yya_parts, false),
            (morx(), yya, yya_parts, false),
            (vec![], bengali_rra_parts, bengali_rra, false),
            (gsub(b"DFLT"), bengali_rra_parts, bengali_rra, true),
            (vec![], tamil_au_parts, tamil_au, false),
            (gsub(b"DFLT"), tamil_au_parts, tamil_au, true),
            (vec![], shin, shin_parts, true),
            (vec![], "\u{FB49}\u{FB2C}", shin_parts, false),
            // Yod with hiriq has a form, but not with a meteg between them.
            (vec![], "\u{5B7}\u{FB1D}", "\u{5D9}\u{5B7}\u{5B4}", true),
            (vec![], "\u{5B7}\u{5BD}\u{FB1D}", "\u{5D9}\u{5B7}\u{5B4}\u{5BD}", false),
            (gpos(None), shin, shin_parts, true),
            (vec![(b"GPOS", vec![0, 1, 0, 0, 0, 20, 0, 20, 0, 20])], shin, shin_parts, true),
            (gpos(Some(b"mark")), shin, shin_parts, false),
            // Only a GPOS table for Hebrew places marks, and not beside a kerx table without a GSUB table.
            (vec![hebrew_gsub(Some(b"mark"))], shin, shin_parts, true),
            (vec![hebrew_gsub(Some(b"mark")), (b"GPOS", layout_table(b"hebr", None))], shin, shin_parts, false),
            (vec![(b"GPOS", layout_table(b"DFLT", Some(b"mark")))], shin, shin_parts, true),
            (vec![hebrew_marks(), kerx()], shin, shin_parts, true),
            (vec![hebrew_gsub(None), hebrew_marks(), kerx()], shin, shin_parts, false),
            // The shaper ignores a table with more than 1024 subtables.
            (vec![hebrew_marks(), (b"kerx", vec![0, 2, 0, 0, 0, 0, 4, 0])], shin, shin_parts, true),
            (vec![hebrew_marks(), (b"kerx", vec![0, 2, 0, 0, 0, 0, 4, 1])], shin, shin_parts, false),
            (vec![(b"morx", morx_chains(&[1024]))], rra_parts, rra, true),
            (vec![(b"morx", morx_chains(&[1024, 1]))], rra_parts, rra, false),
        ];
        for (tables, characters, cluster, drawable) in cases {
            let names: Vec<_> = tables.iter().map(|(tag, _)| String::from_utf8_lossy(*tag).into_owned()).collect();
            let bytes = font_with(characters, tables);
            let rules = ShaperRules::in_face(&bytes, 0, cluster);
            assert_eq!(draws(&bytes, cluster), drawable, "the shaper, {cluster:?} in {characters:?} with {names:?}");
            let drawn = cluster_characters(cluster, rules, |c| characters.contains(c));
            assert_eq!(drawn.is_some(), drawable, "{cluster:?} in {characters:?} with {names:?}");
        }
        assert_eq!(ShaperRules::in_face(b"not a font", 0, rra), ShaperRules::default());
        let bytes = font_with(rra_parts, gsub(b"DFLT"));
        assert_eq!(ShaperRules::in_face(&bytes, 1, rra), ShaperRules::default());
    }

    /// A Telugu length mark stays in place, a shadda goes before a vowel sign, a Thai sara u goes
    /// before a phinthu, and a Tibetan vowel sign u goes before a vowel sign i.
    #[test]
    fn marks_are_ordered_by_the_classes_of_the_shaper() {
        let ordered = |cluster: &str| ordered_parts(cluster, ShaperRules::default(), &|_| false).into_iter().collect::<String>();
        assert_eq!(ordered("\u{C46}\u{C56}\u{C4D}"), "\u{C46}\u{C56}\u{C4D}");
        assert_eq!(ordered("\u{628}\u{64E}\u{651}"), "\u{628}\u{651}\u{64E}");
        assert_eq!(ordered("\u{E01}\u{E3A}\u{E38}"), "\u{E01}\u{E38}\u{E3A}");
        assert_eq!(ordered("\u{F40}\u{F72}\u{F74}"), "\u{F40}\u{F74}\u{F72}");
    }

    #[test]
    fn compositions_leave_out_any_of_the_marks() {
        let found = |cluster: &str| compositions(cluster).into_iter().collect::<String>();
        assert_eq!(found("e\u{323}\u{301}"), "ẹé");
        // é is missing: U+0302, which stays between the two, keeps U+0301 from the letter.
        assert_eq!(found("e\u{323}\u{302}\u{301}"), "ẹêệế");
        assert_eq!(found("ệ\u{301}"), "ẹêệế", "a composed letter is taken apart");
        assert_eq!(found("e\u{301}\u{304}"), "é", "marks of the same class compose in order");
        assert_eq!(found("e\u{301}\u{200D}a\u{323}"), "éạ", "each letter has its own marks");
        assert_eq!(found("é"), "", "one character is drawn as itself");
        assert_eq!(found("\u{1112}\u{1161}\u{11AB}"), "", "every font composes jamo");
    }

    #[test]
    fn joiners_and_variation_selectors_stay_in_the_cluster() {
        let drawn =
            |characters: &str, cluster: &str| composed(cluster, ShaperRules::default(), |c| characters.contains(c)).into_iter().collect::<String>();
        assert_eq!(drawn("eé", "e\u{200D}\u{301}"), "e\u{200D}\u{301}", "a joiner keeps the letter and the mark apart");
        assert_eq!(drawn("eé", "e\u{301}\u{200D}"), "é\u{200D}");
        assert_eq!(drawn("eêẹệ\u{302}", "ê\u{323}\u{FE0F}"), "ê\u{323}\u{FE0F}", "a letter before a selector is not taken apart");
        assert_eq!(drawn("eêẹ\u{302}", "ê\u{323}\u{200D}\u{FE0F}"), "ẹ\u{302}\u{200D}\u{FE0F}", "the selector follows a joiner");
        assert_eq!(drawn("e\u{301}", "é"), "é", "one character is drawn as itself");
    }
}
