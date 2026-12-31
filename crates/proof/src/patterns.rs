//! Liang hyphenation patterns (TeX notation, e.g. `.ab1c`, `4t1ion`): parsing and application.
//!
//! The bundled English set is *ours*: trained from the public-domain Moby Hyphenator word list by
//! DesignCraft's patgen (see `examples/hyphgen.rs`). The Polish set is the TeX one by Hanna
//! Kołodziejska, Bogusław Jackowski and Marek Ryćko (hyph-utf8 `hyph-pl.tex`, used under its MIT
//! licence option), bundled unmodified: [`Patterns::parse`] reads TeX's `\patterns{…}` and
//! `\hyphenation{…}` blocks directly. Patterns are stored in a hash map keyed by the packed letter
//! string, so applying them to a word costs `O(len × max_pattern_len)` lookups.

use std::collections::HashMap;
use unicode_normalization::UnicodeNormalization;
use unicode_normalization::char::{decompose_canonical, is_combining_mark};

mod nonstandard;
pub use nonstandard::Opportunity;
use std::hash::{BuildHasherDefault, Hasher};

/// Word-boundary marker in patterns.
pub const DOT: char = '.';
/// Longest pattern the packed key supports (6 bits a letter in a `u128`; the Polish set's longest
/// is 14 including the dots).
pub const MAX_PATTERN_LEN: usize = 20;
/// Maximum input characters processed by one pattern match. Longer inputs return None.
pub const MAX_WORD_CHARS: usize = 4096;

/// Small, fast multiplicative hasher for packed integer keys and short strings (FxHash-style).
#[derive(Default, Clone, Copy)]
pub struct FxHasher(u64);

impl Hasher for FxHasher {
    fn finish(&self) -> u64 {
        self.0
    }
    fn write(&mut self, bytes: &[u8]) {
        let (chunks, rest) = bytes.as_chunks::<8>();
        for c in chunks {
            self.write_u64(u64::from_le_bytes(*c));
        }
        for &b in rest {
            self.write_u64(b as u64);
        }
    }
    fn write_u8(&mut self, i: u8) {
        self.write_u64(i as u64);
    }
    fn write_usize(&mut self, i: usize) {
        self.write_u64(i as u64);
    }
    fn write_u64(&mut self, i: u64) {
        self.0 = (self.0.rotate_left(5) ^ i).wrapping_mul(0x51_7c_c1_b7_27_22_0a_95);
    }
    fn write_u128(&mut self, i: u128) {
        self.write_u64(i as u64);
        self.write_u64((i >> 64) as u64);
    }
}

/// A hash map keyed with the fast non-cryptographic [`FxHasher`].
pub type FxMap<K, V> = HashMap<K, V, BuildHasherDefault<FxHasher>>;

/// Maps characters to 6-bit codes (1 = word boundary, 2.. = letters); 0 = not in the alphabet.
#[derive(Clone, Debug)]
pub struct Alphabet {
    ascii: [u8; 128],
    other: Vec<(char, u8)>,
    next: u8,
}

impl Default for Alphabet {
    fn default() -> Self {
        let mut a = Alphabet { ascii: [0; 128], other: Vec::new(), next: 2 };
        a.ascii[DOT as usize] = 1;
        a
    }
}

impl Alphabet {
    /// The code of `c`, or 0 when `c` is not in the alphabet.
    pub fn code(&self, c: char) -> u8 {
        if (c as u32) < 128 { self.ascii[c as usize] } else { self.other.iter().find(|x| x.0 == c).map_or(0, |x| x.1) }
    }
    /// Code for `c`, adding it if new (None when the 6-bit alphabet is full).
    pub fn intern(&mut self, c: char) -> Option<u8> {
        let k = self.code(c);
        if k != 0 {
            return Some(k);
        }
        if self.next >= 63 {
            return None;
        }
        let k = self.next;
        self.next += 1;
        if (c as u32) < 128 {
            self.ascii[c as usize] = k;
        } else {
            self.other.push((c, k));
        }
        Some(k)
    }
}

/// Packed key of a code string (≤ [`MAX_PATTERN_LEN`] codes): 6 bits a code, the length on top.
#[inline]
pub fn pack(codes: &[u8]) -> u128 {
    let mut k = 0u128;
    for &c in codes {
        k = (k << 6) | c as u128;
    }
    k | ((codes.len() as u128) << 120)
}

/// A compiled pattern set, with its exception words (TeX's `\hyphenation{…}`).
#[derive(Clone, Debug, Default)]
pub struct Patterns {
    alpha: Alphabet,
    /// Packed letters → inter-letter values (`len + 1` entries).
    map: FxMap<u128, Box<[u8]>>,
    max_len: usize,
    /// Unusually long Huhyphn patterns do not fit the packed integer key.
    long: FxMap<Box<[u8]>, Box<[u8]>>,
    changes: FxMap<Box<[u8]>, nonstandard::Change>,
    /// Lowercase word → its break points (char indices), overriding the patterns.
    exceptions: HashMap<String, Box<[usize]>>,
    /// Alternate keys for exception words whose written spelling was outside NFC.
    normalized_exceptions: HashMap<String, Box<[usize]>>,
}

/// Which TeX block [`Patterns::parse`] is reading.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Block {
    Patterns,
    Exceptions,
    /// Another command's argument (`\message{…}`), ignored.
    Skip,
}

impl Patterns {
    /// Parse patterns: whitespace-separated, `%` comments to the end of the line (`#` too at the
    /// start of a line). A whole TeX pattern file works as is: `\patterns{…}` holds patterns and
    /// `\hyphenation{…}` exception words written with their hyphens (`ni-gdy`), and other
    /// commands' arguments (`\message{…}`) are skipped; outside any block, a token with a hyphen
    /// is an exception and anything else a pattern. A file is always read this way, even when its
    /// first line is a `UTF-8` charset line; Libhyphen replacement rules are read only by
    /// [`Patterns::from_huhyphn`].
    pub fn parse(text: &str) -> Patterns {
        let mut p = Patterns::default();
        let mut block = Block::Patterns;
        for line in text.lines() {
            let line = line.trim();
            if line.starts_with('#') {
                continue;
            }
            let line = line.split('%').next().unwrap_or("");
            for tok in line.split_whitespace() {
                let mut tok = tok;
                if let Some(cmd) = tok.strip_prefix('\\') {
                    let (name, rest) = cmd.split_once('{').unwrap_or((cmd, ""));
                    block = match name {
                        "hyphenation" => Block::Exceptions,
                        "patterns" => Block::Patterns,
                        // shortcut: the argument ends at the first `}`, so nested braces would leak; no bundled file has them.
                        _ if cmd.contains('{') => Block::Skip,
                        _ => Block::Patterns,
                    };
                    tok = rest;
                }
                let closes = tok.ends_with('}');
                let tok = tok.trim_end_matches('}');
                if !tok.is_empty() && block != Block::Skip {
                    if block == Block::Exceptions || tok.contains('-') {
                        p.insert_exception(tok);
                    } else {
                        p.insert(tok);
                    }
                }
                if closes {
                    block = Block::Patterns;
                }
            }
        }
        p
    }

    /// Add one pattern like `a1b`; returns false if it can't be represented.
    pub fn insert(&mut self, pat: &str) -> bool {
        let mut codes = Vec::with_capacity(pat.len());
        let mut vals = vec![0u8];
        for c in pat.chars() {
            if let Some(d) = c.to_digit(10) {
                *vals.last_mut().unwrap_or(&mut 0) = d as u8;
            } else {
                let Some(k) = self.alpha.intern(c) else { return false };
                codes.push(k);
                vals.push(0);
            }
        }
        if codes.is_empty() || codes.len() > 64 {
            return false;
        }
        self.max_len = self.max_len.max(codes.len());
        self.changes.remove(codes.as_slice());
        if codes.len() <= MAX_PATTERN_LEN {
            self.map.insert(pack(&codes), vals.into_boxed_slice());
        } else {
            self.long.insert(codes.into_boxed_slice(), vals.into_boxed_slice());
        }
        true
    }

    /// Add an exception word written with its hyphens (`ni-gdy`; no hyphen: never broken).
    pub fn insert_exception(&mut self, word: &str) {
        let mut plain = String::with_capacity(word.len());
        let mut points = Vec::new();
        let mut n = 0usize;
        for c in word.chars() {
            if c == '-' {
                if n > 0 && points.last() != Some(&n) {
                    points.push(n);
                }
            } else {
                for letter in c.to_lowercase() {
                    plain.push(letter);
                    n += 1;
                }
            }
        }
        points.retain(|&i| i < n);
        if n > 0 {
            if unicode_normalization::is_nfc(&plain) {
                self.normalized_exceptions.remove(&plain);
            } else {
                let (normalized, starts) = normalized_chars(&plain.chars().collect::<Vec<_>>());
                let mapped =
                    starts.into_iter().enumerate().filter_map(|(i, at)| at.filter(|at| points.binary_search(at).is_ok()).map(|_| i)).collect();
                self.normalized_exceptions.insert(normalized.into_iter().collect(), mapped);
            }
            self.exceptions.insert(plain, points.into_boxed_slice());
        }
    }

    /// Break points of an exception word (lowercase), if it is one.
    pub fn exception(&self, word: &str) -> Option<&[usize]> {
        self.exceptions.get(word).map(|b| &b[..])
    }

    /// Break points of a lowercase, NFC word, regardless of how the pack spelled it.
    fn normalized_exception(&self, word: &str) -> Option<&[usize]> {
        self.exception(word).or_else(|| self.normalized_exceptions.get(word).map(|p| &p[..]))
    }

    /// Match an exception regardless of canonical spelling. Points count the input's characters.
    pub(crate) fn exception_points_for(&self, word: &[char]) -> Option<Vec<usize>> {
        if self.exceptions.is_empty() {
            return None;
        }
        let spelling: String = word.iter().collect();
        if let Some(points) = self.normalized_exception(&spelling) {
            return Some(points.iter().copied().filter(|&i| word.get(i).is_some_and(|&c| !is_combining_mark(c))).collect());
        }
        if unicode_normalization::is_nfc(&spelling) {
            return None;
        }
        let (normalized, starts) = normalized_chars(word);
        let key: String = normalized.into_iter().collect();
        Some(self.normalized_exception(&key)?.iter().filter_map(|&point| starts.get(point).copied().flatten()).collect())
    }

    /// Break points of the exception word that `source` spells, counted in its characters: its full lowercase
    /// spelling, else that spelling with a final sigma ([`with_final_sigma`]), else the one with the special
    /// lowercase I ([`special_lowercase`]). `lower` is the one-character-per-source spelling for patterns.
    pub(crate) fn source_exception_points(&self, source: &[char], lower: &[char]) -> Option<Vec<usize>> {
        if self.exceptions.is_empty() {
            return None;
        }
        if let Some(points) = self.full_lowercase_exception(source, lower) {
            return Some(points);
        }
        // A word with a final sigma is Greek and keeps the ordinary `i`.
        let greek = with_final_sigma(source, lower);
        let (lower, dotless) = match &greek {
            Some(greek) => (greek.as_slice(), 'i'),
            None => (lower, 'ı'),
        };
        if greek.is_some()
            && let Some(points) = self.full_lowercase_exception(source, lower)
        {
            return Some(points);
        }
        let (special, starts) = special_lowercase(source, lower, dotless)?;
        Some(self.preferred_exception(&special)?.into_iter().filter_map(|i| starts.get(i).copied().flatten()).collect())
    }

    /// Match the source word's full lowercase spelling, retaining source-character offsets when
    /// lowering expands a character.
    fn full_lowercase_exception(&self, source: &[char], lower: &[char]) -> Option<Vec<usize>> {
        if source.iter().all(|c| c.to_lowercase().nth(1).is_none()) {
            return self.preferred_exception(lower);
        }
        let mut expanded = Vec::with_capacity(lower.len());
        let mut starts = Vec::with_capacity(lower.len());
        for (i, (&source, &first)) in source.iter().zip(lower).enumerate() {
            expanded.push(first);
            starts.push(Some(i));
            for c in source.to_lowercase().skip(1) {
                expanded.push(c);
                starts.push(None);
            }
        }
        Some(self.preferred_exception(&expanded)?.into_iter().filter_map(|i| starts.get(i).copied().flatten()).collect())
    }

    /// Composition that shortens the spelling keeps the established preference for the composed entry.
    fn preferred_exception(&self, word: &[char]) -> Option<Vec<usize>> {
        use unicode_normalization::{IsNormalized, is_nfc_quick};

        if is_nfc_quick(word.iter().copied()) != IsNormalized::Yes {
            let (normalized, starts) = normalized_chars(word);
            if normalized.len() < word.len() {
                let key: String = normalized.into_iter().collect();
                if let Some(points) = self.normalized_exception(&key) {
                    return Some(points.iter().filter_map(|&i| starts.get(i).copied().flatten()).collect());
                }
            }
        }
        self.exception_points_for(word)
    }

    /// Number of exception words.
    pub fn exception_count(&self) -> usize {
        self.exceptions.len()
    }

    /// Make `letters` part of the alphabet even if no pattern mentions them.
    pub fn add_letters(&mut self, letters: impl IntoIterator<Item = char>) {
        for c in letters {
            let _ = self.alpha.intern(c);
        }
    }

    /// Number of patterns.
    pub fn len(&self) -> usize {
        self.map.len() + self.long.len()
    }

    /// Whether there are no patterns.
    pub fn is_empty(&self) -> bool {
        self.map.is_empty() && self.long.is_empty()
    }

    /// Inter-letter values for a lowercase word: `out[i]` is the value *before* char `i`
    /// (`out.len() == word.len() + 1`). None if a char is outside the pattern alphabet.
    pub fn values(&self, word: &[char]) -> Option<Vec<u8>> {
        if word.len() > MAX_WORD_CHARS {
            return None;
        }
        let mut codes = Vec::with_capacity(word.len() + 2);
        codes.push(1);
        for &c in word {
            let k = self.alpha.code(c);
            if k == 0 {
                return None;
            }
            codes.push(k);
        }
        codes.push(1);
        let mut vals = vec![0u8; codes.len() + 1];
        apply(&self.map, self.max_len, &codes, &mut vals);
        for start in 0..codes.len() {
            for len in MAX_PATTERN_LEN + 1..=self.max_len.min(codes.len() - start) {
                crate::work::steps(1);
                if let Some(values) = self.long.get(&codes[start..start + len]) {
                    for (j, &value) in values.iter().enumerate() {
                        if let Some(slot) = vals.get_mut(start + j) {
                            *slot = (*slot).max(value);
                        }
                    }
                }
            }
        }
        // Padded position p sits before padded char p; word char i is padded char i + 1.
        vals.get(1..codes.len()).map(<[u8]>::to_vec)
    }

    /// Break points (char indices, a hyphen goes before that char) of a lowercase word.
    pub fn points(&self, word: &[char]) -> Option<Vec<usize>> {
        if self.changes.is_empty() {
            let v = self.values(word)?;
            return Some((1..word.len()).filter(|&i| v.get(i).is_some_and(|x| x % 2 == 1)).collect());
        }
        // A point-only consumer cannot render inserted letters. Leave those words
        // unbroken rather than returning a misspelled division such as as-szony.
        self.opportunities(word).map(|p| p.into_iter().filter(|p| p.suffix.is_empty()).map(|p| p.at).collect())
    }

    /// The patterns in TeX notation (sorted by letters), e.g. for writing a pattern file.
    pub fn to_tex(&self) -> Vec<String> {
        // Plain TeX cannot express insertions. Never export them as misspelled breaks.
        if self.has_nonstandard() {
            log::warn!("nonstandard patterns cannot be exported as plain TeX");
            return Vec::new();
        }
        let mut rev: Vec<(u8, char)> =
            (0u8..128).filter(|&c| self.alpha.ascii[c as usize] != 0).map(|c| (self.alpha.ascii[c as usize], c as char)).collect();
        rev.extend(self.alpha.other.iter().map(|&(c, k)| (k, c)));
        let ch = |k: u8| rev.iter().find(|x| x.0 == k).map_or('?', |x| x.1);
        let packed = self.map.iter().map(|(&key, vals)| {
            let n = ((key >> 120) as usize).min(MAX_PATTERN_LEN);
            let codes: Vec<u8> = (0..n).map(|i| ((key >> (6 * (n - 1 - i))) & 63) as u8).collect();
            (codes, vals.as_ref())
        });
        let long = self.long.iter().map(|(codes, vals)| (codes.to_vec(), vals.as_ref()));
        let mut out: Vec<(String, String)> = packed
            .chain(long)
            .map(|(codes, vals)| {
                let letters: Vec<char> = codes.into_iter().map(ch).collect();
                let mut s = String::new();
                for (i, &letter) in letters.iter().enumerate() {
                    if let Some(&v) = vals.get(i).filter(|v| **v > 0) {
                        s.push(char::from(b'0' + v.min(9)));
                    }
                    s.push(letter);
                }
                if let Some(&v) = vals.get(letters.len()).filter(|v| **v > 0) {
                    s.push(char::from(b'0' + v.min(9)));
                }
                (letters.into_iter().collect(), s)
            })
            .collect();
        out.sort();
        out.into_iter().map(|x| x.1).collect()
    }
}

/// `lower`, the one-character-per-source lowercase spelling of `source`, as Greek spells the capital sigma at the end of
/// a word (`ς`). `None` for a word that doesn't end in one. See
/// <https://www.unicode.org/Public/UNIDATA/SpecialCasing.txt>.
fn with_final_sigma(source: &[char], lower: &[char]) -> Option<Vec<char>> {
    let last = source.iter().rposition(|&c| !is_combining_mark(c))?;
    if last == 0 || source.get(last) != Some(&'Σ') {
        return None;
    }
    let mut lower = lower.to_vec();
    *lower.get_mut(last)? = 'ς';
    Some(lower)
}

/// `source` in lowercase with `i` for each capital I that has a dot above, which is part of that `i`, and `dotless` for
/// each other one. With `ı` this is how Turkish and Azerbaijani spell them. Each character comes with its source index,
/// or `None` for a mark that the source holds in one character with its I (`Ị`). `None` for a word without a capital I.
/// `lower` is the one-character-per-source lowercase spelling, which holds the other characters. Only a language that
/// spells `I` this way has exception words with `ı`, so the word needs no language here. See
/// <https://www.unicode.org/Public/UNIDATA/SpecialCasing.txt>.
fn special_lowercase(source: &[char], lower: &[char], dotless: char) -> Option<(Vec<char>, Vec<Option<usize>>)> {
    if !source.iter().any(|&c| is_capital_i(c)) {
        return None;
    }
    // Every capital I and every mark stands alone here, so each spelling of the same letter reads the same.
    let mut letters: Vec<(char, Option<usize>)> = Vec::with_capacity(source.len());
    for (i, (&c, &first)) in source.iter().zip(lower).enumerate() {
        let mut start = Some(i);
        if is_capital_i(c) || is_combining_mark(c) {
            decompose_canonical(c, |part| letters.push((part, start.take())));
        } else {
            letters.push((first, start));
        }
    }
    let (mut special, mut starts) = (Vec::with_capacity(letters.len()), Vec::with_capacity(letters.len()));
    // The dot above of an I, which is part of its `i`.
    let mut dot = None;
    for (at, &(c, start)) in letters.iter().enumerate() {
        if dot == Some(at) {
            continue;
        }
        special.push(if c == 'I' {
            dot = dot_above(&letters, at);
            if dot.is_some() { 'i' } else { dotless }
        } else {
            c
        });
        starts.push(start);
    }
    Some((special, starts))
}

/// Whether `c` is a capital I, alone or in one character with its marks (`İ`, `Ị`, `Î`).
fn is_capital_i(c: char) -> bool {
    let mut base = None;
    if !c.is_ascii() {
        decompose_canonical(c, |part| {
            base.get_or_insert(part);
        });
    }
    base.unwrap_or(c) == 'I'
}

/// Where the combining dot above of the letter at `at` is: after it or after marks that sit elsewhere on the letter, as
/// in the canonical order of a letter with a mark below it.
fn dot_above(letters: &[(char, Option<usize>)], at: usize) -> Option<usize> {
    use unicode_normalization::char::canonical_combining_class;
    let above = canonical_combining_class('\u{0307}');
    let mut marks = letters.iter().enumerate().skip(at + 1);
    let (i, &(mark, _)) = marks.find(|&(_, &(c, _))| matches!(canonical_combining_class(c), class if class == 0 || class == above))?;
    (mark == '\u{0307}').then_some(i)
}

/// Compose a word with a map from each normalized character start to its original character
/// index. A start within one source character or on a combining mark cannot hold a break.
fn normalized_chars(core: &[char]) -> (Vec<char>, Vec<Option<usize>>) {
    let normalized: Vec<char> = core.iter().copied().nfc().collect();
    // Canonical composition and reordering preserve the number of decomposed scalars. Match
    // those offsets at character starts so a point moves in either direction as the spelling
    // expands (Devanagari QA) or contracts (a letter plus an accent).
    let mut source = core.iter().copied().enumerate().peekable();
    let mut source_offset = 0;
    let mut normalized_offset = 0;
    let starts = normalized
        .iter()
        .map(|&c| {
            while source_offset < normalized_offset {
                let (_, source_char) = source.next()?;
                source_offset += decomposition_len(source_char);
            }
            let at = source.peek().filter(|(_, source_char)| !is_combining_mark(*source_char));
            let mapped = at.filter(|_| source_offset == normalized_offset && !is_combining_mark(c)).map(|(i, _)| *i);
            normalized_offset += decomposition_len(c);
            mapped
        })
        .collect();
    (normalized, starts)
}

fn decomposition_len(c: char) -> usize {
    let mut len = 0;
    decompose_canonical(c, |_| len += 1);
    len
}

/// Apply `map` to padded `codes`, raising `vals` (len = codes.len() + 1; shorter is tolerated).
#[inline]
pub fn apply(map: &FxMap<u128, Box<[u8]>>, max_len: usize, codes: &[u8], vals: &mut [u8]) {
    let n = codes.len();
    for s in 0..n {
        let mut k = 0u128;
        for (len, &c) in codes.iter().skip(s).take(max_len.min(MAX_PATTERN_LEN)).enumerate() {
            crate::work::steps(1);
            k = (k << 6) | c as u128;
            if let Some(v) = map.get(&(k | (((len + 1) as u128) << 120))) {
                for (j, &x) in v.iter().enumerate() {
                    if let Some(slot) = vals.get_mut(s + j)
                        && x > *slot
                    {
                        *slot = x;
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tex_files_parse_with_blocks_comments_and_exceptions() {
        let p = Patterns::parse(
            "% a comment\n\\patterns{\n1na n2at % trailing comment\n.ab4cdefghijklm5n\n}\n\\hyphenation{\nni-gdy\nna-dal\nzawsze\n}\nhy-phen-ation\n",
        );
        assert_eq!(p.len(), 3);
        assert_eq!(p.exception("nigdy"), Some(&[2][..]));
        assert_eq!(p.exception("nadal"), Some(&[2][..]));
        assert_eq!(p.exception("zawsze"), Some(&[][..]));
        assert_eq!(p.exception("hyphenation"), Some(&[2, 6][..]));
        assert_eq!(p.exception_count(), 4);
        // A pattern longer than the old 9-letter limit applies.
        let w: Vec<char> = "abcdefghijklmn".chars().collect();
        assert_eq!(p.values(&w).unwrap()[13], 5);
        assert!(p.to_tex().contains(&".ab4cdefghijklm5n".to_string()));
    }

    /// A TeX file with a `UTF-8` charset line keeps the TeX reader: several patterns on a line,
    /// exception blocks, and no replacement rules.
    #[test]
    fn utf8_headed_tex_files_keep_the_tex_reader() {
        let p = Patterns::parse("UTF-8\n% written before nonstandard patterns\nba1na 1na\n\\hyphenation{\nna-na\n}\n");
        assert!(!p.has_nonstandard());
        assert_eq!(p.points(&"banana".chars().collect::<Vec<_>>()), Some(vec![2, 4]));
        assert_eq!(p.exception("nana"), Some(&[2][..]));
    }
}
