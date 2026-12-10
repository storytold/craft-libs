//! Serbian, written in Cyrillic and in Latin script, letter for letter: what hyphenation needs to
//! treat both alike ([`crate::hyphen`]).
//!
//! - **Latin through Cyrillic.** The TeX Serbian patterns (by Dejan Muhamedagić) are Cyrillic.
//!   A Latin word is hyphenated through its Cyrillic spelling ([`cyrillic`]) and the breaks are
//!   mapped back, so `uni-ver-zi-tet` and `уни-вер-зи-тет` break at the same letters and `lj`,
//!   `nj` and `dž` are never split where they are one letter.
//! - **Two letters.** Where `nj` or `dž` is two letters, the Latin spelling doesn't show it, the
//!   Cyrillic does (конјугација, not коњугација; надживети, not наџивети): a short list of roots
//!   ([`two_letters`]) says so, so `konjugacija` breaks as `kon-ju-ga-ci-ja` while `kanjon` and
//!   `odžak` keep one letter.
//! - **Word limits.** `lj`, `nj` and `dž` count as one letter (Pravopis srpskoga jezika, §186г),
//!   so `njive` stays whole as `њиве` does ([`second_letters`]).
//! - **Compounds** break at the join (§186е): `пред-услов`, never `преду-слов`
//!   ([`compound_breaks`]).

use std::sync::LazyLock;

use crate::lang::ProofLang;

/// Is `lang` Serbian, in either script (`sr`, `sr-latn`, `sr-me`, and ISO 639-2 `srp`, which
/// [`ProofLang::from_tag`] reads as `sr`; `sh`, the code Hunspell's Serbian Latin files use)?
pub(crate) fn is_serbian(lang: ProofLang) -> bool {
    lang.pack_locale().is_some_and(|l| matches!(l.primary(), "sr" | "sh"))
}

static CYRILLIC: LazyLock<ProofLang> = LazyLock::new(|| ProofLang::from_tag(Some("sr")));
static LATIN: LazyLock<ProofLang> = LazyLock::new(|| ProofLang::from_tag(Some("sr-Latn")));

/// The Cyrillic Serbian language, whose pack holds the Cyrillic patterns. The tag is read once.
pub(crate) fn cyrillic_lang() -> ProofLang {
    *CYRILLIC
}

/// The Latin Serbian language, whose pack holds the Latin patterns. The tag is read once.
pub(crate) fn latin_lang() -> ProofLang {
    *LATIN
}

/// Roots of Serbian Latin words where `nj` or `dž` is two letters, not one. `|` marks the pair.
/// These only start a word: `an|jon` is not in `kanjon`, nor `od|žal` in `odžak`. The roots are
/// our own list; dictionaries were used only to check it, never as a source of entries. Checked
/// against the ~190,000 stems of the Serbian Hunspell dictionaries: they touch no word with one
/// letter but the variants коњугација and коњунктив, which break as the words they vary. A list,
/// not a dictionary lookup, so that a text breaks the same on every machine. The headwords of the
/// Rečnik srpskoga jezika (Matica srpska, 2011) raise no other case. A root stays long enough to
/// leave foreign names alone (Поџи).
const TWO_LETTERS_AT_START: &[&str] = &[
    "an|jon",
    "and|žej",
    "feld|žandarm",
    "man|jogan",
    "nad|žet",
    "nad|živ",
    "nad|žnj",
    "nad|žup",
    "od|žali",
    "od|žalj",
    "od|žar",
    "od|živ",
    "pan|jug",
    "pod|žanr",
    "pod|žar",
    "pod|ždrel",
    "pod|žel",
    "pod|žup",
    "pred|žalb",
    "pred|žel",
    "pred|žet",
    "pred|živ",
    "šen|jan",
    "šen|jeng",
    "tan|jug",
    "van|jed",
    "van|jez",
    "van|jugo",
];

/// The same, anywhere in a word (`mikroin|jekcija`, `hiperkon|jugacija`).
const TWO_LETTERS_ANYWHERE: &[&str] = &["in|jek", "in|junk", "kon|jekt", "kon|jug", "kon|juk", "kon|junk", "kon|junt"];

/// For each char of a lowercase Serbian Latin word: is it the second letter of such a pair?
pub(crate) fn two_letters(word: &[char]) -> Vec<bool> {
    let is_at = |root: &str, at: usize| root.chars().filter(|&c| c != '|').enumerate().all(|(i, c)| word.get(at + i) == Some(&c));
    let mark = |root: &str| root.chars().position(|c| c == '|').unwrap_or(0);
    let mut out = vec![false; word.len()];
    let mut set = |i: usize| {
        if let Some(two) = out.get_mut(i) {
            *two = true;
        }
    };
    TWO_LETTERS_AT_START.iter().filter(|r| is_at(r, 0)).for_each(|r| set(mark(r)));
    for at in 0..word.len() {
        TWO_LETTERS_ANYWHERE.iter().filter(|r| is_at(r, at)).for_each(|r| set(at + mark(r)));
    }
    out
}

/// Is `core` written in Serbian Latin (any Latin letter)?
pub(crate) fn is_latin(core: &[char]) -> bool {
    core.iter().any(|c| c.is_ascii_alphabetic() || "čćđšž".contains(*c))
}

/// A lowercase Serbian Latin word in Cyrillic, letter for letter (`lj`, `nj`, `dž` are one letter
/// each: љ, њ, џ, unless [`two_letters`] says otherwise), with the Latin index each Cyrillic letter
/// starts at. None when the word has a letter outside the Serbian Latin alphabet (`q`, `w`, `x`,
/// `y`, an apostrophe).
pub(crate) fn cyrillic(word: &[char]) -> Option<(Vec<char>, Vec<usize>)> {
    let two = two_letters(word);
    let mut out = Vec::with_capacity(word.len());
    let mut at = Vec::with_capacity(word.len());
    let mut i = 0;
    while let Some(&c) = word.get(i) {
        let next = word.get(i + 1).copied();
        let one_letter = !two.get(i + 1).copied().unwrap_or(false);
        let (cyr, len) = match (c, next) {
            ('l', Some('j')) if one_letter => ('љ', 2),
            ('n', Some('j')) if one_letter => ('њ', 2),
            ('d', Some('ž')) if one_letter => ('џ', 2),
            _ => (
                match c {
                    'a' => 'а',
                    'b' => 'б',
                    'c' => 'ц',
                    'č' => 'ч',
                    'ć' => 'ћ',
                    'd' => 'д',
                    'đ' => 'ђ',
                    'e' => 'е',
                    'f' => 'ф',
                    'g' => 'г',
                    'h' => 'х',
                    'i' => 'и',
                    'j' => 'ј',
                    'k' => 'к',
                    'l' => 'л',
                    'm' => 'м',
                    'n' => 'н',
                    'o' => 'о',
                    'p' => 'п',
                    'r' => 'р',
                    's' => 'с',
                    'š' => 'ш',
                    't' => 'т',
                    'u' => 'у',
                    'v' => 'в',
                    'z' => 'з',
                    'ž' => 'ж',
                    _ => return None,
                },
                1,
            ),
        };
        out.push(cyr);
        at.push(i);
        i += len;
    }
    Some((out, at))
}

/// A lowercase Serbian Cyrillic word in Latin, letter for letter (љ, њ, џ are `lj`, `nj`, `dž`),
/// with, for each Latin char, the Cyrillic letter it starts (None for the second char of a
/// digraph). None when the word has a letter outside the Serbian Cyrillic alphabet.
pub(crate) fn latin(word: &[char]) -> Option<(Vec<char>, Vec<Option<usize>>)> {
    let mut out = Vec::with_capacity(word.len() + 2);
    let mut from = Vec::with_capacity(word.len() + 2);
    for (k, &c) in word.iter().enumerate() {
        let lat: &[char] = match c {
            'а' => &['a'],
            'б' => &['b'],
            'в' => &['v'],
            'г' => &['g'],
            'д' => &['d'],
            'ђ' => &['đ'],
            'е' => &['e'],
            'ж' => &['ž'],
            'з' => &['z'],
            'и' => &['i'],
            'ј' => &['j'],
            'к' => &['k'],
            'л' => &['l'],
            'љ' => &['l', 'j'],
            'м' => &['m'],
            'н' => &['n'],
            'њ' => &['n', 'j'],
            'о' => &['o'],
            'п' => &['p'],
            'р' => &['r'],
            'с' => &['s'],
            'т' => &['t'],
            'ћ' => &['ć'],
            'у' => &['u'],
            'ф' => &['f'],
            'х' => &['h'],
            'ц' => &['c'],
            'ч' => &['č'],
            'џ' => &['d', 'ž'],
            'ш' => &['š'],
            _ => return None,
        };
        for (i, &l) in lat.iter().enumerate() {
            out.push(l);
            from.push((i == 0).then_some(k));
        }
    }
    Some((out, from))
}

/// For each char of a lowercase Serbian `core`: is it the second char of a one-letter `lj`, `nj`
/// or `dž`? Those aren't counted against the word limits. All false for a Cyrillic word.
pub(crate) fn second_letters(core: &[char]) -> Vec<bool> {
    let mut out = vec![false; core.len()];
    if let Some((_, at)) = cyrillic(core) {
        let mut starts = at.iter().peekable();
        for (i, second) in out.iter_mut().enumerate() {
            *second = starts.next_if(|&&s| s == i).is_none();
        }
    }
    out
}

/// Compounds the patterns don't see, in Cyrillic: `|` is where the prefix ends. Pravopis srpskoga
/// jezika, §186е: a transparent compound breaks at the join.
const COMPOUNDS: &[&str] = &["над|индивид", "над|истор", "под|одбор", "под|одељ", "под|одјељ", "под|оцењ", "под|оцен", "пред|инфаркт"];

/// Prefixes that keep their join before a vowel.
const PREFIXES: &[&str] = &["без", "из", "над", "об", "обез", "од", "под", "пред", "раз"];

/// `pts` of a lowercase Serbian `core`, with the join of a compound as §186е has it: `пред-услов`,
/// never `преду-слов`, though the patterns allow both. A vowel alone between two breaks after a
/// prefix belongs to the second word, so the break after it goes. In a Latin word, a break inside
/// a one-letter `lj`, `nj` or `dž` goes too. Without `joins` (breaks found by no Serbian data),
/// only that: nothing is added.
pub(crate) fn compound_breaks(core: &[char], pts: Vec<usize>, joins: bool) -> Vec<usize> {
    let (word, at) = if is_latin(core) {
        match cyrillic(core) {
            Some(x) => x,
            None => return pts,
        }
    } else {
        (core.to_vec(), (0..core.len()).collect())
    };
    // The letter starting at each char of `core`, so each break is looked up once.
    let mut letter = vec![None; core.len()];
    for (k, &a) in at.iter().enumerate() {
        if let Some(l) = letter.get_mut(a) {
            *l = Some(k);
        }
    }
    let mut marks: Vec<usize> = pts.iter().filter_map(|&p| letter.get(p).copied().flatten()).collect();
    let starts = |s: &str, from: usize| s.chars().enumerate().all(|(i, c)| word.get(from + i) == Some(&c));
    if joins {
        for root in COMPOUNDS {
            let (prefix, rest) = root.split_once('|').unwrap_or((root, ""));
            let n = prefix.chars().count();
            if starts(prefix, 0) && starts(rest, n) {
                marks.retain(|&p| p > n);
                marks.push(n);
            }
        }
        for prefix in PREFIXES {
            let n = prefix.chars().count();
            if starts(prefix, 0) && word.get(n).is_some_and(|c| "аеиоу".contains(*c)) && marks.contains(&n) {
                marks.retain(|&p| p != n + 1);
            }
        }
    }
    marks.sort_unstable();
    marks.dedup();
    marks.into_iter().filter_map(|p| at.get(p).copied()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chars(s: &str) -> Vec<char> {
        s.chars().collect()
    }

    #[test]
    fn latin_spells_in_cyrillic() {
        let (cyr, at) = cyrillic(&chars("džunglanja")).unwrap();
        assert_eq!(cyr.iter().collect::<String>(), "џунглања");
        assert_eq!(at, vec![0, 2, 3, 4, 5, 6, 7, 9]);
        assert!(cyrillic(&['w']).is_none());
        assert!(cyrillic(&chars("don't")).is_none());
    }

    /// Pairs the Latin spelling hides: Cyrillic has нј and дж, not њ and џ.
    #[test]
    fn a_pair_of_two_letters_spells_as_two() {
        for (latin, cyr) in [
            ("konjugacija", "конјугација"),
            ("nadživeti", "надживети"),
            ("injekcija", "инјекција"),
            ("mikroinjekcija", "микроинјекција"),
            ("vanjezički", "ванјезички"),
            ("panjugoslovenski", "панјугословенски"),
            ("podžanr", "поджанр"),
            ("tanjug", "танјуг"),
            ("podželudačni", "поджелудачни"),
            // A real digraph later in the word stays one letter.
            ("nadživljen", "надживљен"),
            ("odžaljen", "оджаљен"),
        ] {
            assert_eq!(cyrillic(&chars(latin)).unwrap().0.iter().collect::<String>(), cyr, "{latin}");
        }
    }

    /// Words that look like those roots, where the pair is one letter.
    #[test]
    fn a_pair_of_one_letter_spells_as_one() {
        for (latin, cyr) in [
            ("kanjon", "кањон"),
            ("konj", "коњ"),
            ("tanjur", "тањур"),
            ("odžak", "оџак"),
            ("nadžak", "наџак"),
            ("budžet", "буџет"),
            ("podži", "поџи"),
        ] {
            assert_eq!(cyrillic(&chars(latin)).unwrap().0.iter().collect::<String>(), cyr, "{latin}");
        }
    }

    #[test]
    fn cyrillic_spells_in_latin() {
        let (lat, from) = latin(&chars("коњџеп")).unwrap();
        assert_eq!(lat.iter().collect::<String>(), "konjdžep");
        assert_eq!(from, [Some(0), Some(1), Some(2), None, Some(3), None, Some(4), Some(5)]);
        assert!(latin(&chars("ы")).is_none());
    }

    /// A word that repeats a root is spelled whole, every repeat alike (the roots are matched in
    /// one pass, so a long word stays quick).
    #[test]
    fn a_long_word_of_roots_is_spelled_whole() {
        let word = chars(&"injek".repeat(8_000));
        let (cyr, at) = cyrillic(&word).unwrap();
        assert_eq!(cyr.len(), word.len(), "every nj is two letters here");
        assert_eq!(at.len(), cyr.len());
    }

    #[test]
    fn second_letters_of_digraphs() {
        assert_eq!(second_letters(&chars("njive")), [false, true, false, false, false]);
        assert_eq!(second_letters(&chars("konjugacija")), vec![false; 11]);
        assert_eq!(second_letters(&chars("њиве")), vec![false; 4]);
    }

    /// Pravopis, §186е: a transparent compound breaks at the join, in either script.
    #[test]
    fn compounds_break_at_the_join() {
        // Breaks after every letter but the last, as patterns that allow everything give them.
        let all = |w: &str| (1..w.chars().count()).collect::<Vec<_>>();
        assert!(!compound_breaks(&chars("предуслов"), all("предуслов"), true).contains(&5), "пред-у-слов loses у-");
        assert!(!compound_breaks(&chars("preduslov"), all("preduslov"), true).contains(&5));
        assert_eq!(
            compound_breaks(&chars("пододбор"), vec![2, 4, 5], true),
            [3, 5],
            "под-од-бор: the join replaces по-, and о alone goes with the second word"
        );
        // Not a prefix before a vowel: nothing changes.
        assert_eq!(compound_breaks(&chars("разорити"), vec![2, 4, 6], true), [2, 4, 6]);
        // A word that only starts like a prefix keeps its breaks: о-ба-ла, о-дар are no compounds.
        for (word, pts) in [("обала", vec![1, 3]), ("obala", vec![1, 3]), ("одар", vec![1]), ("odar", vec![1])] {
            assert_eq!(compound_breaks(&chars(word), pts.clone(), true), pts, "{word}");
        }
        // A break inside a one-letter digraph goes.
        assert_eq!(compound_breaks(&chars("konj"), vec![2, 3], true), [2]);
        // Without joins, only that.
        assert_eq!(compound_breaks(&chars("konj"), vec![2, 3], false), [2]);
        assert_eq!(compound_breaks(&chars("pododbor"), vec![2, 5], false), [2, 5]);
        assert_eq!(compound_breaks(&chars("пододбор"), vec![2, 4, 5], false), [2, 4, 5]);
    }
}
