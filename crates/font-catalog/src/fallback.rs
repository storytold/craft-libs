//! Face choice for a grapheme cluster.

use std::collections::BTreeSet;

use crate::composition::composed;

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

/// Select one face for a grapheme cluster: prefer the primary if it draws the whole cluster;
/// otherwise try each character's fallback until a face does. If none does, use the first
/// character's fallback when the primary lacks it, or keep the primary.
/// A face draws the cluster when it covers every drawable character, or when it covers the letters
/// composed with their marks: a face with `é` and no U+0301 draws `e` followed by U+0301.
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
    let mut tried = BTreeSet::new();
    for c in characters().filter(|&c| tried.insert(c)) {
        if let Some(face) = fallback(c)
            && draws_cluster(&mapped, |ch| covers(&face, ch))
        {
            return face;
        }
    }
    if let Some(c) = characters().next()
        && !primary_covers(c)
        && let Some(face) = fallback(c)
    {
        return face;
    }
    primary.clone()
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
    /// The face, of a primary and one fallback face with these characters, that draws `cluster` with `१` drawn as `1`.
    fn chosen<'a>(primary: &'a str, other: &'a str, cluster: &str) -> &'a str {
        let map = |c| if c == '१' { '1' } else { c };
        cluster_face(cluster, &primary, map, |c| primary.contains(c), |c| other.contains(c).then_some(other), |face, c| face.contains(c))
    }
    #[test]
    fn a_face_with_the_composed_letter_draws_the_letter_and_its_mark() {
        let marks = "aeo1\u{301}\u{302}\u{323}";
        assert_eq!(chosen("eé", marks, "e\u{301}"), "eé");
        assert_eq!(chosen("eé", marks, "e\u{301}\u{200D}"), "eé", "a joiner needs no glyph");
        assert_eq!(chosen("eẹệ", marks, "e\u{302}\u{323}"), "eẹệ");
        assert_eq!(chosen("e", marks, "e\u{301}"), marks, "the primary has no composed letter");
        assert_eq!(chosen("abc", "eé", "e\u{301}"), "eé", "the fallback face has the composed letter and no mark");
        assert_eq!(chosen("1", marks, "१\u{301}"), marks, "the mapped character has no composed form");
    }
    #[test]
    fn asks_once_for_the_fallback_of_a_repeated_mark() {
        let mut asked = vec![];
        let cluster = format!("e{}", "\u{301}".repeat(5));
        let face = cluster_face(
            &cluster,
            &0,
            |c| c,
            |c| c == 'e',
            |c| {
                asked.push(c);
                Some(1)
            },
            |_, _| false,
        );
        assert_eq!((face, asked), (0, vec!['e', '\u{301}']));
    }
    #[test]
    fn uses_first_character_fallback_when_no_face_covers_cluster() {
        assert_eq!(cluster_face("ab", &0, |c| c, |_| false, |c| if c == 'a' { Some(1) } else { Some(2) }, |face, c| (*face, c) == (1, 'a')), 1);
    }
}
