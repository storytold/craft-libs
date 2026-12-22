//! What the proofing of a language written in Devanagari (Hindi now) needs to know about the
//! script, for the shared checks ([`crate::script_checks`]): its letters (as the akshara rules
//! classify them, [`crate::indic::Script::Devanagari`]), its digits and the other spellings of
//! its nukta letters.

use crate::indic;
use crate::script_checks::Script;

/// Devanagari for the shared checks.
pub(crate) const SCRIPT: Script = Script {
    in_words: is_letter,
    is_letter,
    is_digit: is_devanagari_digit,
    variants: nukta_spellings,
    same_spelling: nukta_forms,
    is_slip: doubled_loan_nukta,
};

fn is_letter(c: char) -> bool {
    indic::Script::Devanagari.is_letter(c)
}

/// Is `c` a Devanagari digit (`०`..=`९`, U+0966..=U+096F)?
fn is_devanagari_digit(c: char) -> bool {
    ('\u{0966}'..='\u{096F}').contains(&c)
}

/// The consonants with a precomposed nukta letter (U+0958..=U+095F): the base consonant, then
/// the precomposed letter.
const NUKTA_LETTERS: [(char, char); 8] = [
    ('\u{0915}', '\u{0958}'),
    ('\u{0916}', '\u{0959}'),
    ('\u{0917}', '\u{095A}'),
    ('\u{091C}', '\u{095B}'),
    ('\u{0921}', '\u{095C}'),
    ('\u{0922}', '\u{095D}'),
    ('\u{092B}', '\u{095E}'),
    ('\u{092F}', '\u{095F}'),
];

/// The nukta sign (U+093C).
const NUKTA: char = '\u{093C}';

/// The consonants whose nukta marks a sound of a loanword (`क़ ख़ ग़ ज़ फ़`, from Persian, Arabic
/// or English). Hindi writes these words with or without the nukta, and a dictionary lists some
/// one way and some the other. `ड़` and `ढ़` are not among them: they are sounds of their own, and
/// `पढना` for `पढ़ना` is a misspelling.
const LOAN_LETTERS: [char; 5] = ['\u{0915}', '\u{0916}', '\u{0917}', '\u{091C}', '\u{092B}'];

/// Most loan letters in a word whose nukta is tried on and off: each one doubles the lookups.
const MAX_LOAN_LETTERS: usize = 4;

/// Most nukta letters in a word whose two forms are mixed in every way ([`nukta_forms`]): each
/// one doubles the forms. A word with more is matched only all one way or all the other, so a
/// dictionary entry with more nukta letters, in mixed forms, is found only as listed. Hindi words
/// have far fewer.
const MAX_MIXED_NUKTA_LETTERS: usize = 4;

/// `w` in the other characters a dictionary may list it in: each of its nukta letters
/// precomposed (`ज़`, U+095B) or as consonant and nukta, in every mix, for a word with at most
/// [`MAX_MIXED_NUKTA_LETTERS`] of them; for more, only all one way or all the other
/// ([`nukta_variant`]). Not `w` itself.
pub(crate) fn nukta_forms(w: &str) -> Vec<String> {
    // The word with every nukta letter as consonant and nukta, and where those letters are.
    let mut split: Vec<char> = Vec::with_capacity(w.len());
    for c in w.chars() {
        match NUKTA_LETTERS.iter().find(|&&(_, p)| p == c) {
            Some(&(base, _)) => split.extend([base, NUKTA]),
            None => split.push(c),
        }
    }
    let at: Vec<usize> =
        (0..split.len()).filter(|&i| split.get(i + 1) == Some(&NUKTA) && NUKTA_LETTERS.iter().any(|&(b, _)| Some(&b) == split.get(i))).collect();
    if at.len() > MAX_MIXED_NUKTA_LETTERS {
        return nukta_variant(w).into_iter().chain(nukta_variant(&split.iter().collect::<String>())).filter(|s| s != w).collect();
    }
    let mut out: Vec<String> = Vec::new();
    for precomposed in 0..1u32 << at.len() {
        let mut s = String::with_capacity(w.len() + at.len() * NUKTA.len_utf8());
        let mut i = 0;
        while let Some(&c) = split.get(i) {
            let n = at.iter().position(|&a| a == i);
            match (n, NUKTA_LETTERS.iter().find(|&&(b, _)| b == c)) {
                (Some(n), Some(&(_, p))) if precomposed & (1 << n) != 0 => {
                    s.push(p);
                    i += 2;
                }
                _ => {
                    s.push(c);
                    i += 1;
                }
            }
        }
        if s != w && !out.contains(&s) {
            out.push(s);
        }
    }
    out
}

/// The other spellings of `w` a dictionary may list: its nukta letters in the other characters
/// ([`nukta_forms`]), then, for a word with at most [`MAX_LOAN_LETTERS`] of `क ख ग ज फ`, each
/// way of writing those with and without the nukta (`ज़मीन` for `जमीन` and the other way round),
/// each also in those other characters. A word with a loan letter that has two nuktas, or with
/// more than [`MAX_MIXED_NUKTA_LETTERS`] nukta letters (whose forbidden mixes [`nukta_forms`]
/// does not all reach), has only the other characters; a spelling that would have more than those
/// is left out.
pub(crate) fn nukta_spellings(w: &str) -> Vec<String> {
    let mut out: Vec<String> = nukta_forms(w);
    let nukta_letters = |w: &str| w.chars().filter(|&c| c == NUKTA || NUKTA_LETTERS.iter().any(|&(_, p)| p == c)).count();
    if nukta_letters(w) > MAX_MIXED_NUKTA_LETTERS || doubled_loan_nukta(w) {
        return out;
    }
    let plain: Vec<char> = without_loan_nukta(w).as_deref().unwrap_or(w).chars().collect();
    let loan = plain.iter().filter(|c| LOAN_LETTERS.contains(c)).count();
    if loan == 0 || loan > MAX_LOAN_LETTERS {
        return out;
    }
    for with_nukta in 0..1u32 << loan {
        let mut s = String::with_capacity(w.len() + loan * NUKTA.len_utf8());
        let mut i = 0;
        for &c in &plain {
            s.push(c);
            if LOAN_LETTERS.contains(&c) {
                if with_nukta & (1 << i) != 0 {
                    s.push(NUKTA);
                }
                i += 1;
            }
        }
        if nukta_letters(&s) > MAX_MIXED_NUKTA_LETTERS {
            continue;
        }
        for s in nukta_forms(&s).into_iter().chain([s]) {
            if s != w && !out.contains(&s) {
                out.push(s);
            }
        }
    }
    out
}

/// Does `w` have a loan letter with two nuktas (two signs, or a precomposed letter and a sign)?
/// That is a slip, not a loanword spelling.
fn doubled_loan_nukta(w: &str) -> bool {
    let mut chars = w.chars().peekable();
    while let Some(c) = chars.next() {
        let base = NUKTA_LETTERS.iter().find(|&&(_, p)| p == c).map_or(c, |&(base, _)| base);
        if !LOAN_LETTERS.contains(&base) {
            continue;
        }
        let mut nuktas = usize::from(base != c);
        while chars.peek() == Some(&NUKTA) {
            chars.next();
            nuktas += 1;
        }
        if nuktas > 1 {
            return true;
        }
    }
    false
}

/// `w` with the nukta taken off `क ख ग ज फ` (spelled either way), if it has one there: the
/// spelling of a loanword without its nukta. None for a loan letter with two nuktas
/// ([`doubled_loan_nukta`]).
pub(crate) fn without_loan_nukta(w: &str) -> Option<String> {
    if doubled_loan_nukta(w) {
        return None;
    }
    let mut out = String::with_capacity(w.len());
    let mut changed = false;
    let mut chars = w.chars().peekable();
    while let Some(c) = chars.next() {
        let base = NUKTA_LETTERS.iter().find(|&&(_, p)| p == c).map_or(c, |&(base, _)| base);
        if !LOAN_LETTERS.contains(&base) {
            out.push(c);
            continue;
        }
        out.push(base);
        changed |= base != c;
        if chars.peek() == Some(&NUKTA) {
            chars.next();
            changed = true;
        }
    }
    changed.then_some(out)
}

/// `w` with its nukta letters spelled the other way, if it has any: precomposed ones (`क़`,
/// U+0958) as consonant and nukta (`क` + `़`), else consonant-and-nukta pairs precomposed.
/// Composition (NFC) always gives the pair, since the precomposed letters are excluded from it,
/// but a dictionary may list either spelling.
pub(crate) fn nukta_variant(w: &str) -> Option<String> {
    let precomposed = |c: char| NUKTA_LETTERS.iter().find(|&&(_, p)| p == c).map(|&(base, _)| base);
    if w.chars().any(|c| precomposed(c).is_some()) {
        let mut out = String::with_capacity(w.len() + 4);
        for c in w.chars() {
            match precomposed(c) {
                Some(base) => {
                    out.push(base);
                    out.push(NUKTA);
                }
                None => out.push(c),
            }
        }
        return Some(out);
    }
    let mut out = String::with_capacity(w.len());
    let mut changed = false;
    let mut chars = w.chars().peekable();
    while let Some(c) = chars.next() {
        if let Some(&(_, p)) = NUKTA_LETTERS.iter().find(|&&(base, _)| base == c)
            && chars.peek() == Some(&NUKTA)
        {
            chars.next();
            out.push(p);
            changed = true;
        } else {
            out.push(c);
        }
    }
    changed.then_some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nukta_letters_have_two_spellings() {
        // ज़मीन precomposed and as ज + nukta; सड़क the same.
        assert_eq!(nukta_variant("\u{095B}मीन").as_deref(), Some("ज\u{093C}मीन"));
        assert_eq!(nukta_variant("ज\u{093C}मीन").as_deref(), Some("\u{095B}मीन"));
        assert_eq!(nukta_variant("सड\u{093C}क").as_deref(), Some("स\u{095C}क"));
        // A nukta on a consonant with no precomposed letter, and no nukta at all: one spelling.
        assert_eq!(nukta_variant("स\u{093C}"), None);
        assert_eq!(nukta_variant("किताब"), None);
    }
}
