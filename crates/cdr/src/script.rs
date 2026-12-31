//! Which of the three fonts of a style sets each character of text (R84 for versions 7 to 15, R110
//! from version 16): the Latin one, the East Asian one or the one for right-to-left scripts.

use crate::text::{Unit, byte_char};

/// The scripts a style names a font for.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Script {
    Latin,
    EastAsian,
    RightToLeft,
}

impl Script {
    /// In the order of [`crate::text16::Look::faces`] and of a style table's fonts (R84).
    pub(crate) const ALL: [Script; 3] = [Script::Latin, Script::EastAsian, Script::RightToLeft];

    /// The member of a style's `character` that holds the font (R110).
    pub(crate) fn member(self) -> &'static str {
        match self {
            Script::Latin => "latin",
            Script::EastAsian => "farEast",
            Script::RightToLeft => "RTL",
        }
    }
}

/// How a character gets its script.
enum Says {
    /// Sets its own script and settles any pending stretch.
    Is(Script),
    /// Shares the preceding character's script, including when it is still pending.
    Same,
    /// Waits for the next letter. Uses the script on both sides if they match, or Latin otherwise.
    Nothing,
}

fn says(c: u32) -> Says {
    match c {
        0x0300..=0x036f
        | 0x1ab0..=0x1aff
        | 0x1dc0..=0x1dff
        | 0x200c
        | 0x200d
        | 0x20d0..=0x20ff
        // Tone and voicing marks beside ideographs and kana.
        | 0x302a..=0x302f
        | 0x3099
        | 0x309a
        | 0x16fe4
        | 0x16ff0
        | 0x16ff1
        // Hebrew points and accents.
        | 0x0591..=0x05bd
        | 0x05bf
        | 0x05c1
        | 0x05c2
        | 0x05c4
        | 0x05c5
        | 0x05c7
        | 0xfb1e
        // Arabic vowel marks and signs.
        | 0x0610..=0x061a
        | 0x064b..=0x065f
        | 0x0670
        | 0x06d6..=0x06dc
        | 0x06df..=0x06e4
        | 0x06e7
        | 0x06e8
        | 0x06ea..=0x06ed
        | 0x0897..=0x089f
        | 0x08ca..=0x08e1
        | 0x08e3..=0x08ff
        | 0x10efa..=0x10eff
        // The marks of Syriac, Thaana, NKo, Samaritan and Mandaic.
        | 0x0711
        | 0x0730..=0x074a
        | 0x07a6..=0x07b0
        | 0x07eb..=0x07f3
        | 0x07fd
        | 0x0816..=0x0819
        | 0x081b..=0x0823
        | 0x0825..=0x0827
        | 0x0829..=0x082d
        | 0x0859..=0x085b
        // Those of the right-to-left scripts past 0xffff.
        | 0x10a01..=0x10a03
        | 0x10a05
        | 0x10a06
        | 0x10a0c..=0x10a0f
        | 0x10a38..=0x10a3a
        | 0x10a3f
        | 0x10ae5
        | 0x10ae6
        | 0x10d24..=0x10d27
        | 0x10d69..=0x10d6d
        | 0x10eab
        | 0x10eac
        | 0x10f46..=0x10f50
        | 0x10f82..=0x10f85
        | 0x1e8d0..=0x1e8d6
        | 0x1e944..=0x1e94a
        | 0xdc00..=0xdfff
        | 0xfe00..=0xfe0f
        | 0xfe20..=0xfe2f
        | 0xe0100..=0xe01ef => Says::Same,
        // Neutral spaces, direction marks and other invisible marks.
        0x20 | 0xa0 | 0x2000..=0x200f | 0x202a..=0x202f | 0x205f..=0x2069 => Says::Nothing,
        // Hangul, ideographs, kana, bopomofo, their punctuation and full-width forms.
        0x1100..=0x11ff
        | 0x2e80..=0xa4cf
        | 0xa960..=0xa97f
        | 0xac00..=0xd7ff
        | 0xf900..=0xfaff
        | 0xfe30..=0xfe4f
        | 0xff00..=0xffef
        | 0x16fe0..=0x18dff
        | 0x1aff0..=0x1b2ff
        | 0x1f200..=0x1f2ff
        | 0x20000..=0x3ffff => Says::Is(Script::EastAsian),
        // Hebrew, Arabic and the scripts beside them, with their presentation forms.
        0x0590..=0x08ff | 0xfb1d..=0xfdff | 0xfe70..=0xfefc | 0x10800..=0x10fff | 0x1e800..=0x1efff => Says::Is(Script::RightToLeft),
        _ => Says::Is(Script::Latin),
    }
}

/// The character that the UTF-16 unit `unit` starts, given what follows it: the whole one when the
/// two are a surrogate pair, else the unit.
fn starts(unit: u16, next: Option<&(usize, Unit)>) -> u32 {
    match next {
        Some(&(_, Unit::Wide(low))) => char::decode_utf16([unit, low]).next().and_then(Result::ok).map_or(u32::from(unit), u32::from),
        _ => u32::from(unit),
    }
}

/// Whether every one of `chars` is below U+0300 in any character set, so that all take the Latin font.
pub(crate) fn all_latin(chars: &[(usize, Unit)]) -> bool {
    chars.iter().all(|&(_, unit)| match unit {
        Unit::Byte(b) => b < 0x80,
        Unit::Wide(u) => u < 0x300,
    })
}

/// Maps the numbers of `count` character styles to faces in [`Script::ALL`] order. An invalid style
/// number uses entry 0's face for the character's script. `charset` gives the character set that
/// reads the bytes of a style, and `in_set` whether the font a style has for a script takes letters
/// and marks stored as bytes of that set; the Latin font sets those it does not take.
pub(crate) fn by_face(
    chars: &[(usize, Unit)],
    count: usize,
    charset: impl Fn(usize) -> u16,
    in_set: impl Fn(usize, Script) -> bool,
) -> Vec<(usize, Unit)> {
    let faces = Script::ALL.len();
    // Any font sets the spaces of any character set.
    let takes = |at: usize, unit: Unit, script: Script| match unit {
        Unit::Byte(b @ 0x80..) if !matches!(says(u32::from(byte_char(charset(at), b))), Says::Nothing) => in_set(at, script),
        _ => true,
    };
    let mut last = Script::Latin;
    // Where the marks after the last letter start.
    let mut open: Option<usize> = None;
    let mut out: Vec<(usize, Unit)> = Vec::with_capacity(chars.len());
    for (i, &(at, unit)) in chars.iter().enumerate() {
        let at = if at < count { at } else { 0 };
        let said = says(match unit {
            Unit::Wide(u) => starts(u, chars.get(i + 1)),
            // A byte below 0x80 is the same character in every set.
            Unit::Byte(b) if b < 0x80 => u32::from(b),
            Unit::Byte(b) => u32::from(byte_char(charset(at), b)),
        });
        let script = match said {
            Says::Is(script) if takes(at, unit, script) => script,
            Says::Same if open.is_none() && takes(at, unit, last) => last,
            Says::Is(_) => Script::Latin,
            Says::Same if open.is_none() => Script::Latin,
            Says::Same | Says::Nothing => {
                open.get_or_insert(out.len());
                out.push((at.saturating_mul(faces), unit));
                continue;
            }
        };
        if let Some(marks) = open.take().filter(|_| script == last).and_then(|from| out.get_mut(from..)) {
            for (face, mark) in marks {
                if takes(*face / faces, *mark, script) {
                    *face = face.saturating_add(script as usize);
                }
            }
        }
        // The next mark goes by the letter, whatever font this one takes.
        if !matches!(said, Says::Same) {
            last = script;
        }
        out.push((at.saturating_mul(faces).saturating_add(script as usize), unit));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The script of each unit of `text`, all in one style entry.
    fn scripts(text: &str) -> Vec<usize> {
        let chars: Vec<_> = text.encode_utf16().map(|u| (0, Unit::Wide(u))).collect();
        by_face(&chars, 1, |_| 0, |_, _| true).iter().map(|c| c.0).collect()
    }

    /// Text that may hold a letter or mark of another script is not all Latin, whatever its set.
    #[test]
    fn only_characters_of_no_other_script_are_all_latin() {
        let all = |unit| all_latin(&[(0, Unit::Byte(b'a')), (0, unit)]);
        assert!(all(Unit::Byte(b' ')) && all(Unit::Wide(0xe9)));
        assert!(!all(Unit::Byte(0xe0)) && !all(Unit::Wide(0x5d0)) && !all(Unit::Wide(0x4e2d)));
    }

    /// Hebrew letters stored as bytes of set 177 take the right-to-left font when it takes that set,
    /// and the Latin font otherwise; letters stored as UTF-16 take it either way.
    #[test]
    fn bytes_take_the_font_of_their_script_when_it_takes_their_set() {
        let faces = |unit, right: bool| by_face(&[(1, unit)], 2, |_| 177, |_, script| script == Script::Latin || right)[0].0;
        let hebrew = Unit::Byte(0xe0);
        assert_eq!((faces(hebrew, true), faces(hebrew, false)), (5, 3));
        assert_eq!(faces(Unit::Wide(0x5d0), false), 5);
    }

    /// An Arabic vowel mark stored as a byte of set 178 after a Hebrew letter, in a style whose
    /// right-to-left font takes set 177 alone.
    #[test]
    fn a_byte_mark_takes_the_font_of_its_letter_only_when_that_takes_its_set() {
        let faces = |chars: &[(usize, Unit)]| {
            let mapped = by_face(chars, 2, |at| [177, 178][at], |at, script| script == Script::Latin || at == 0);
            mapped.iter().map(|c| c.0).collect::<Vec<_>>()
        };
        let (letter, mark) = ((0, Unit::Byte(0xe0)), (1, Unit::Byte(0xf3)));
        assert_eq!(faces(&[letter, mark, (0, Unit::Wide(0x5bc))]), [2, 3, 2]);
        assert_eq!(faces(&[letter, (0, Unit::Byte(b' ')), mark, letter]), [2, 2, 3, 2]);
        assert_eq!(faces(&[letter, (1, Unit::Wide(0x64e))]), [2, 5]);
        // The space that does not break a line is no letter or mark.
        assert_eq!(faces(&[letter, (1, Unit::Byte(0xa0)), letter]), [2, 5, 2]);
        assert_eq!(faces(&[letter, (1, Unit::Wide(0xa0)), letter]), [2, 5, 2]);
    }

    #[test]
    fn letters_take_the_face_of_their_script() {
        assert_eq!(scripts("a1\u{4e2d}\u{304b}\u{d55c}\u{ff01}\u{645}\u{5d0}z"), [0, 0, 1, 1, 1, 1, 2, 2, 0]);
        // The full-width space is East Asian between letters of any script.
        assert_eq!(scripts("a\u{3000}b"), [0, 1, 0]);
        // Both halves of a pair, by the character they make: an ideograph, a kana, an emoji.
        assert_eq!(scripts("\u{20000}\u{1b001}\u{1f600}"), [1, 1, 1, 1, 0, 0]);
    }

    #[test]
    fn marks_stay_with_the_character_before_them() {
        // A combining accent, a joiner and variation selectors of one unit and of two.
        assert_eq!(scripts("e\u{301}\u{645}\u{200d} \u{845b}\u{fe00}\u{845b}\u{e0100}z"), [0, 0, 2, 2, 0, 1, 1, 1, 1, 1, 0]);
        // A Hebrew point, an Arabic vowel mark and a kana voicing mark, after a letter of their own
        // script and after a Latin one.
        assert_eq!(scripts("\u{5d1}\u{5bc}b\u{5bc} \u{628}\u{64e}b\u{64e}"), [2, 2, 0, 0, 0, 2, 2, 0, 0]);
        assert_eq!(scripts("\u{304b}\u{3099}k\u{3099}\u{309a}"), [1, 1, 0, 0, 0]);
        // A mark of two units, and marks after a space.
        assert_eq!(scripts("\u{10a10}\u{10a01}a\u{10a01}"), [2, 2, 2, 2, 0, 0, 0]);
        assert_eq!(scripts("\u{5d1} \u{5bc}\u{5d1}a \u{64e}b"), [2, 2, 2, 2, 0, 0, 0, 0]);
    }

    #[test]
    fn spaces_follow_the_letters_on_both_sides_of_one_script() {
        assert_eq!(scripts("\u{645} \u{200c}\u{645} a \u{645} "), [2, 2, 2, 2, 0, 0, 0, 2, 0]);
        assert_eq!(scripts(" \u{4e2d} \u{645}\u{202f}\u{645}"), [0, 1, 0, 2, 2, 2]);
    }

    #[test]
    fn a_joiner_after_a_space_waits_for_the_next_letter() {
        assert_eq!(scripts("\u{645} \u{200c}a"), [2, 0, 0, 0]);
        assert_eq!(scripts("\u{645} \u{200c}\u{645}"), [2, 2, 2, 2]);
    }
}
