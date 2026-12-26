//! Russian word division, from the rules of Russian spelling (no pattern file):
//!
//! - every part keeps a vowel, and at least two letters stay on each side;
//! - `ь`, `ъ` and `й` stay with the letter before them (`паль-то`, `вой-на`), and a syllable
//!   ends after `ъ` (`объ-ём`, `подъ-езд`);
//! - between two vowels with one consonant between them the consonant starts the next syllable
//!   (`ма-ма`, `ро-ди-на`);
//! - a cluster of consonants is divided after its first consonant (`сес-тра`, `кар-ман`,
//!   `кас-са`, `под-ход`), which also keeps the common prefixes `под-`, `раз-`, `без-` whole;
//! - two vowels side by side may be divided (`по-эт`, `ма-як`).

use super::is_cyrillic;
use crate::work::Counted;

/// Russian vowels.
fn is_vowel(c: char) -> bool {
    matches!(c, 'а' | 'е' | 'ё' | 'и' | 'о' | 'у' | 'ы' | 'э' | 'ю' | 'я')
}

/// Letters that never begin a line: the soft and hard signs and `й`.
fn sticks_left(c: char) -> bool {
    matches!(c, 'ь' | 'ъ' | 'й')
}

/// Break points of a lowercase Russian word (letters only): each is the index of the letter that
/// starts a new line. Empty for words with letters outside the Russian alphabet.
pub fn points(c: &[char]) -> Vec<usize> {
    let c = Counted::new(c);
    let n = c.len();
    if n < 4 || !c.iter().all(|&x| is_cyrillic(x) && x.is_alphabetic()) {
        return vec![];
    }
    let vowels = Counted::new((0..n).filter(|&i| c.get(i).is_some_and(|&x| is_vowel(x))).collect::<Vec<usize>>());
    let mut out = Counted::new(vec![]);
    for (a, b) in vowels.iter().zip(vowels.iter().skip(1)) {
        let (start, end) = (a + 1, *b);
        // The letters that must stay on the left: signs and `й` right after the vowel or after a
        // consonant of the cluster.
        let mut cut = if start == end {
            // Two vowels side by side.
            end
        } else if c.get(end - 1) == Some(&'ъ') {
            // The hard sign closes its syllable (`объ-ём`, `подъ-езд`).
            end
        } else {
            // The cluster's consonants, skipping signs that stick to the letter before.
            let consonants: Vec<usize> = (start..end).filter(|&i| c.get(i).is_some_and(|&x| !sticks_left(x))).collect();
            match consonants.as_slice() {
                // Only `й` (`май-онез`): after it.
                [] => end,
                // One consonant: it starts the next syllable (`ма-ма`, `паль-то`).
                [only] => *only,
                // Several: after the first one (`сес-тра`, `кар-ман`).
                [_, second, ..] => *second,
            }
        };
        // A sign or `й` never starts a line.
        while c.get(cut).is_some_and(|&x| sticks_left(x)) && cut < end {
            cut += 1;
        }
        // Cuts come in increasing order (each lies after the previous pair's vowel), so a repeat
        // can only be the last one: no scan of the whole list per syllable (#3657).
        if cut >= 2 && n - cut >= 2 && out.last().is_none_or(|&l| l < cut) {
            out.push(cut);
        }
    }
    out.into_inner()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn h(w: &str) -> String {
        let c: Vec<char> = w.chars().collect();
        let p = points(&c);
        c.iter().enumerate().map(|(i, ch)| if p.contains(&i) { format!("-{ch}") } else { ch.to_string() }).collect()
    }

    #[test]
    fn russian_words_divide_by_the_rules() {
        assert_eq!(h("мама"), "ма-ма");
        assert_eq!(h("родина"), "ро-ди-на");
        assert_eq!(h("сестра"), "сес-тра");
        assert_eq!(h("карман"), "кар-ман");
        assert_eq!(h("касса"), "кас-са");
        assert_eq!(h("подход"), "под-ход");
        assert_eq!(h("пальто"), "паль-то");
        assert_eq!(h("объём"), "объ-ём");
        assert_eq!(h("подъезд"), "подъ-езд");
        assert_eq!(h("семья"), "се-мья");
        assert_eq!(h("вьюга"), "вью-га");
        assert_eq!(h("объявление"), "объ-яв-ле-ние");
        assert_eq!(h("война"), "вой-на");
        assert_eq!(h("чайник"), "чай-ник");
        assert_eq!(h("поэзия"), "по-э-зия");
        assert_eq!(h("маяк"), "ма-як");
        assert_eq!(h("жидкие"), "жид-кие");
        assert_eq!(h("обои"), "обои");
        assert_eq!(h("декоративная"), "де-ко-ра-тив-ная");
        assert_eq!(h("штукатурка"), "шту-ка-тур-ка");
    }
}
