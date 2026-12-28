//! Face choice for a grapheme cluster.

use std::cell::RefCell;
use std::collections::BTreeSet;

use crate::composition::{composed, compositions};

/// Characters requiring their own glyph, after numeral or other caller-supplied mapping.
/// Controls, joiners and variation selectors affect shaping but do not need a separate glyph.
pub fn drawable_characters<'a>(cluster: &'a str, map: impl Fn(char) -> char + Copy + 'a) -> impl Iterator<Item = char> + 'a {
    cluster
        .chars()
        .map(map)
        .filter(|&c| !(c.is_control() || matches!(c, '\u{200C}' | '\u{200D}' | '\u{2028}' | '\u{FE00}'..='\u{FE0F}' | '\u{E0100}'..='\u{E01EF}')))
}

/// Does a face with the characters `has` draw the whole of `cluster`, with a glyph for each drawable
/// character or for the letters composed with their marks?
fn draws_cluster(cluster: &str, has: impl Fn(char) -> bool) -> bool {
    drawable_characters(cluster, |c| c).all(&has)
        || composed(cluster, &has).into_iter().all(|c| has(c) || drawable_characters(c.encode_utf8(&mut [0; 4]), |c| c).next().is_none())
}

/// Use the primary face if it draws the whole grapheme cluster. Otherwise, try fallbacks for the
/// characters mapped by `map`, then for their final composition, then for their intermediate
/// characters, then for the letters composed with only some of their marks.
/// Use `drawable_characters` to look up only drawable characters at each step.
/// Use the first fallback that draws the whole cluster.
/// If none does, use the fallback for the first drawable character after mapping, if that fallback
/// exists and the primary lacks that character. Otherwise, keep the primary.
/// `fallback` is called at most once for a character.
/// A face draws the cluster when it covers every drawable character or covers the letters
/// composed with their marks. For example, a face with `é` and no U+0301 draws `e` followed by U+0301.
/// The caller controls the font catalog, ordering and style matching.
pub fn cluster_face<F: Clone>(
    cluster: &str,
    primary: &F,
    map: impl Fn(char) -> char + Copy,
    primary_covers: impl Fn(char) -> bool,
    mut fallback: impl FnMut(char) -> Option<F>,
    covers: impl Fn(&F, char) -> bool,
) -> F {
    let characters = || drawable_characters(cluster, map);
    if characters().all(&primary_covers) {
        return primary.clone();
    }
    let mapped: String = cluster.chars().map(map).collect();
    if draws_cluster(&mapped, &primary_covers) {
        return primary.clone();
    }
    let intermediate = RefCell::new(Vec::new());
    let mut letters: String = composed(&mapped, |c| {
        intermediate.borrow_mut().push(c);
        true
    })
    .into_iter()
    .collect();
    letters.extend(intermediate.into_inner());
    // A face without one of these letters can have another that composes with a later mark. They are
    // worked out only when no earlier character leads to a face.
    let partial = std::iter::once_with(|| compositions(&mapped)).flatten();
    let mut tried = BTreeSet::new();
    let mut first_fallback = None;
    for c in characters().chain(drawable_characters(&letters, |c| c)).chain(partial) {
        let first = tried.is_empty();
        if !tried.insert(c) {
            continue;
        }
        let face = fallback(c);
        if let Some(face) = &face
            && draws_cluster(&mapped, |ch| covers(face, ch))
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
