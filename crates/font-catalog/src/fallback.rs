//! Face choice for a grapheme cluster.

use std::cell::RefCell;
use std::collections::BTreeSet;

use unicode_segmentation::UnicodeSegmentation;

use crate::composition::{composed, compositions};
use crate::shaper_rules::ShaperRules;

/// Characters after caller-supplied mapping, excluding controls, U+200C, U+200D, U+2028,
/// U+FE00 to U+FE0F, and U+E0100 to U+E01EF. The rest includes U+2060 and the Mongolian selectors,
/// some of which need a glyph only in some fonts ([`is_hidden`]).
pub fn drawable_characters<'a>(cluster: &'a str, map: impl Fn(char) -> char + Copy + 'a) -> impl Iterator<Item = char> + 'a {
    cluster.chars().map(map).filter(|&c| is_drawable(c))
}

/// Does `c` belong in [`drawable_characters`]?
fn is_drawable(c: char) -> bool {
    !(c.is_control() || matches!(c, '\u{200C}' | '\u{200D}' | '\u{2028}' | '\u{FE00}'..='\u{FE0F}' | '\u{E0100}'..='\u{E01EF}'))
}

/// Does the shaper hide `c` in a font with a space and no glyph for `c`? It hides the soft hyphen,
/// the zero-width space, joiners, direction marks, variation selectors and most other characters
/// that Unicode lists as default ignorable. It does not hide the shorthand format controls.
/// The result is also false for the tags of an emoji flag. The shaper hides them, but they tell which
/// flag it is, so they need a font that has them.
pub fn is_hidden(c: char) -> bool {
    matches!(
        c,
        '\u{00AD}'
            | '\u{034F}'
            | '\u{061C}'
            | '\u{17B4}'..='\u{17B5}'
            | '\u{180B}'..='\u{180F}'
            | '\u{200B}'..='\u{200F}'
            | '\u{202A}'..='\u{202E}'
            | '\u{2060}'..='\u{206F}'
            | '\u{FE00}'..='\u{FE0F}'
            | '\u{FEFF}'
            | '\u{FFF0}'..='\u{FFF8}'
            | '\u{1D173}'..='\u{1D17A}'
            | '\u{E0000}'..='\u{E001F}'
            | '\u{E0080}'..='\u{E0FFF}'
    )
}

/// Does a cluster with `c` and a character that shows something need a glyph for `c`?
fn needs_glyph(c: char) -> bool {
    is_drawable(c) && !is_hidden(c)
}

/// The characters whose glyphs a font with the characters `has` and `rules` draws the grapheme
/// cluster `cluster` with: its letters composed with their marks where the font has the composed
/// letter, or else as typed. `None` when the font lacks a glyph the cluster needs.
/// The result may include a letter taken apart and marks in a different order from `cluster`.
/// It keeps the characters that need no glyph.
///
/// A cluster of only controls, joiners, and the variation selectors excluded by [`drawable_characters`] needs no glyph.
/// Other characters that [`is_hidden`] need no glyph beside a letter. In a cluster that shows nothing,
/// each needs a glyph of its own or a font with a space.
pub fn cluster_characters(cluster: &str, rules: ShaperRules, has: impl Fn(char) -> bool) -> Option<Vec<char>> {
    if !cluster.chars().any(needs_glyph) {
        let drawn = cluster.chars().all(|c| !is_drawable(c) || has(c) || has(' '));
        return drawn.then(|| cluster.chars().collect());
    }
    let draws = |characters: &[char]| characters.iter().all(|&c| !needs_glyph(c) || has(c));
    let composed = composed(cluster, rules, &has);
    if draws(&composed) {
        return Some(composed);
    }
    let typed: Vec<char> = cluster.chars().collect();
    draws(&typed).then_some(typed)
}

/// The final composition of the grapheme cluster `cluster` in a font with every character, then the
/// parts and letters on the way there.
fn full_composition(cluster: &str) -> Vec<char> {
    let steps = RefCell::new(Vec::new());
    let mut letters = composed(cluster, ShaperRules::ANY_FONT, |c| {
        steps.borrow_mut().push(c);
        true
    });
    letters.extend(steps.into_inner());
    letters
}

/// The characters that some font draws `text` with where it composes letters with their marks or
/// takes them apart. A font cut to the characters of `text` needs these too, where it has them:
/// the cut then draws `e` followed by U+0301 with `é`, as the whole font does.
/// The result can include characters already in `text`.
pub fn composition_characters(text: &str) -> BTreeSet<char> {
    let clusters = text.graphemes(true).filter(|cluster| cluster.chars().nth(1).is_some());
    clusters.flat_map(|cluster| full_composition(cluster).into_iter().chain(compositions(cluster))).filter(|&c| needs_glyph(c)).collect()
}

/// Use the primary face if it draws the whole grapheme cluster ([`cluster_characters`]). Otherwise,
/// try fallbacks for the characters mapped by `map`, then for their final composition, then for their
/// intermediate characters, then for the letters composed with only some of their marks.
/// Look up only characters that need a glyph at each step. In a cluster that shows nothing, look up
/// the [`drawable_characters`], then a space.
/// Use the first fallback that draws the whole cluster.
/// If none does, use the fallback for the first character looked up, if that fallback exists and the
/// primary lacks that character. Otherwise, keep the primary.
/// `fallback` is called at most once for a character.
/// A face draws the cluster when it covers every character that needs a glyph or covers the letters
/// composed with their marks. For example, a face with `é` and no U+0301 draws `e` followed by U+0301.
/// Each face is taken to have the default [`ShaperRules`]. [`cluster_face_with_rules`] takes the
/// rules of each face, which a few Bengali, Devanagari, Hebrew and Tamil letters depend on.
/// The caller controls the font catalog, ordering and style matching.
pub fn cluster_face<F: Clone>(
    cluster: &str,
    primary: &F,
    map: impl Fn(char) -> char + Copy,
    primary_covers: impl Fn(char) -> bool,
    fallback: impl FnMut(char) -> Option<F>,
    covers: impl Fn(&F, char) -> bool,
) -> F {
    cluster_face_with_rules(cluster, primary, map, primary_covers, fallback, covers, |_, _| ShaperRules::default())
}

/// [`cluster_face`] with the [`ShaperRules`] of each face. `rules` gives those of a face for the
/// mapped cluster, for example from [`ShaperRules::in_face`]. It is called only when a face lacks a
/// character of the cluster.
pub fn cluster_face_with_rules<F: Clone>(
    cluster: &str,
    primary: &F,
    map: impl Fn(char) -> char + Copy,
    primary_covers: impl Fn(char) -> bool,
    mut fallback: impl FnMut(char) -> Option<F>,
    covers: impl Fn(&F, char) -> bool,
    rules: impl Fn(&F, &str) -> ShaperRules,
) -> F {
    if drawable_characters(cluster, map).all(&primary_covers) {
        return primary.clone();
    }
    let mapped: String = cluster.chars().map(map).collect();
    let draws = |face: &F, has: &dyn Fn(char) -> bool| {
        drawable_characters(&mapped, |c| c).all(has) || cluster_characters(&mapped, rules(face, &mapped), has).is_some()
    };
    if draws(primary, &primary_covers) {
        return primary.clone();
    }
    let shows_nothing = !mapped.chars().any(needs_glyph);
    let typed = drawable_characters(&mapped, |c| c).filter(|&c| shows_nothing || needs_glyph(c));
    let letters = full_composition(&mapped).into_iter().filter(|&c| needs_glyph(c));
    // A face without one of these letters can have another that composes with a later mark. They are
    // worked out only when no earlier character leads to a face.
    let partial = std::iter::once_with(|| compositions(&mapped)).flatten();
    let mut tried = BTreeSet::new();
    let mut first_fallback = None;
    // A face with a space draws a cluster that shows nothing.
    let space = shows_nothing.then_some(' ');
    for c in typed.chain(space).chain(letters).chain(partial) {
        let first = tried.is_empty();
        if !tried.insert(c) {
            continue;
        }
        let face = fallback(c);
        if let Some(face) = &face
            && draws(face, &|ch| covers(face, ch))
        {
            return face.clone();
        }
        if first && !primary_covers(c) {
            first_fallback = face;
        }
    }
    first_fallback.unwrap_or_else(|| primary.clone())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn chooses_one_face_for_a_base_and_mark() {
        let fallback = |c| match c {
            'a' => Some(1),
            '\u{301}' => Some(2),
            _ => None,
        };
        let covers = |face: &u8, c| *face == 2 || (*face == 1 && c == 'a');
        assert_eq!(cluster_face("a\u{301}\u{200d}", &0, |c| c, |_| false, fallback, covers), 2);
        assert_eq!(drawable_characters("a\u{200d}\u{fe0f}", |c| c).collect::<String>(), "a");
    }
    /// The face, of a primary and one fallback face with these characters, that draws `cluster` with `@` drawn as `e`.
    fn chosen<'a>(primary: &'a str, other: &'a str, cluster: &str) -> &'a str {
        let map = |c| if c == '@' { 'e' } else { c };
        cluster_face(cluster, &primary, map, |c| primary.contains(c), |c| other.contains(c).then_some(other), |face, c| face.contains(c))
    }
    #[test]
    fn a_face_with_the_composed_letter_draws_the_letter_and_its_mark() {
        let marks = "aeo\u{301}\u{302}\u{323}";
        assert_eq!(chosen("eé", marks, "e\u{301}"), "eé");
        assert_eq!(chosen("eé", marks, "e\u{301}\u{200D}"), "eé", "a joiner needs no glyph");
        assert_eq!(chosen("eẹệ", marks, "e\u{302}\u{323}"), "eẹệ");
        assert_eq!(chosen("e", marks, "e\u{301}"), marks, "the primary has no composed letter");
        assert_eq!(chosen("abc", "eé", "e\u{301}"), "eé", "the fallback face has the composed letter and no mark");
        assert_eq!(chosen("eé", marks, "@\u{301}"), "eé", "the mapped character composes");
        assert_eq!(chosen("abc", "é", "e\u{301}"), "é", "only the composed letter leads to the fallback face");
    }
    #[test]
    fn a_character_the_shaper_hides_does_not_decide_the_face() {
        let other = "az \u{34F}\u{180B}\u{180F}\u{200B}\u{200E}\u{2060}\u{1BCA0}\u{E0067}";
        for hidden in ['\u{34F}', '\u{180B}', '\u{180F}', '\u{200B}', '\u{200E}', '\u{2060}'] {
            assert_eq!(chosen("a", other, &format!("a{hidden}")), "a", "{hidden:?} beside a letter");
            assert_eq!(chosen("a ", other, &hidden.to_string()), "a ", "{hidden:?} alone in a face with a space");
            assert_eq!(chosen("a", other, &hidden.to_string()), other, "{hidden:?} alone in a face without a space");
            assert_eq!(chosen("a", "z ", &hidden.to_string()), "z ", "{hidden:?} finds a face with a space");
        }
        assert_eq!(chosen("a", "z\u{180B}", "z\u{180B}"), "z\u{180B}", "the letter leads to the fallback");
        assert_eq!(chosen("a", "z", "\u{34F}z"), "z", "a hidden character is not looked up beside a letter");
        assert_eq!(chosen("a ", other, "a\u{1BCA0}"), other, "the shaper shows U+1BCA0");
        assert_eq!(chosen("a ", other, "a\u{E0067}"), other, "a tag tells which flag it is");
    }
    /// A shin and its dot are drawn with a presentation form in a font whose rules compose the two.
    #[test]
    fn the_rules_of_a_face_decide_the_letters_it_composes() {
        let (forms, points) = ("\u{5E9}\u{FB2A}", "\u{5E9}\u{5C1}");
        let choose = |rules: ShaperRules| {
            let fallback = |c| points.contains(c).then_some(points);
            cluster_face_with_rules(points, &forms, |c| c, |c| forms.contains(c), fallback, |face, c| face.contains(c), |_, _| rules)
        };
        assert_eq!(choose(ShaperRules::ANY_FONT), forms);
        assert_eq!(choose(ShaperRules::default()), points);
        assert_eq!(cluster_characters(points, ShaperRules::ANY_FONT, |c| forms.contains(c)), Some(vec!['\u{FB2A}']));
    }
    #[test]
    fn a_cut_font_needs_the_letters_that_compose_and_the_parts_of_a_letter() {
        let has = |text: &str, wanted: &str| wanted.chars().all(|c| composition_characters(text).contains(&c));
        assert!(has("cafe\u{301}", "é"));
        assert!(has("e\u{323}\u{302}", "ẹêệ"));
        assert!(has("ê\u{323}", "e\u{302}ẹệ"));
        assert!(has("\u{1112}\u{1161}\u{11AB}", "한"));
        assert_eq!(composition_characters("café ẹ"), BTreeSet::new(), "single characters are drawn as themselves");
    }
    #[test]
    fn finds_the_fallback_for_a_partially_composed_letter() {
        let fallback = |c| match c {
            '\u{302}' => Some("\u{302}"),
            'ẹ' => Some("ẹ\u{302}"),
            _ => None,
        };
        assert_eq!(cluster_face("e\u{323}\u{302}", &"e", |c| c, |c| c == 'e', fallback, |face, c| face.contains(c)), "ẹ\u{302}");
    }
    #[test]
    fn finds_the_fallback_for_a_letter_composed_with_a_later_mark() {
        let mut asked = vec![];
        let fallback = |c| {
            asked.push(c);
            (c == 'é').then_some("é\u{323}")
        };
        assert_eq!(cluster_face("e\u{323}\u{301}", &"e", |c| c, |c| c == 'e', fallback, |face, c| face.contains(c)), "é\u{323}");
        assert_eq!(asked, ['e', '\u{323}', '\u{301}', 'ẹ', 'é']);
    }
    #[test]
    fn asks_once_for_the_fallback_of_each_character() {
        let cluster = format!("e{}", "\u{301}".repeat(5));
        for (primary_covers_letter, expected) in [(true, 0), (false, 1)] {
            let mut asked = vec![];
            let fallback = |c| {
                asked.push(c);
                Some(asked.len())
            };
            let face = cluster_face(&cluster, &0, |c| c, |c| primary_covers_letter && c == 'e', fallback, |_, _| false);
            assert_eq!((face, asked), (expected, vec!['e', '\u{301}', 'é']));
        }
    }
    #[test]
    fn uses_first_character_fallback_when_no_face_covers_cluster() {
        assert_eq!(cluster_face("ab", &0, |c| c, |_| false, |c| if c == 'a' { Some(1) } else { Some(2) }, |face, c| (*face, c) == (1, 'a')), 1);
    }
}
