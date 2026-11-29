//! Zero-dependency Unicode NFC composition for Vietnamese text and Windows-1258 sequences.
//!
//! Described from Microsoft code page 1258 (`CP1258.TXT`), Unicode canonical composition
//! (UAX #15), and TCVN 6909:2001. No third-party implementation source is copied.

use std::borrow::Cow;

/// Map a combining mark in the Vietnamese / Windows-1258 repertoire to its
/// `(bucket_index, canonical_combining_class)` pair (`[202, 216, 220, 230]`).
#[inline]
const fn ccc_bucket(c: char) -> Option<(usize, u8)> {
    match c {
        '\u{0327}' => Some((0, 202)), // cedilla
        '\u{031B}' => Some((1, 216)), // horn
        '\u{0323}' => Some((2, 220)), // dot below
        '\u{0300}' | '\u{0301}' | '\u{0302}' | '\u{0303}' | '\u{0306}' | '\u{0308}' | '\u{0309}' | '\u{030A}' | '\u{030C}' => Some((3, 230)),
        _ => None,
    }
}

/// Canonical pair composition for Vietnamese vowels and combining diacritics.
///
/// Covers all 132 precomposed Vietnamese vowel+diacritic combinations (structural marks
/// `\u{0302}`, `\u{0306}`, `\u{031B}` and tone marks `\u{0300}`, `\u{0301}`, `\u{0309}`,
/// `\u{0303}`, `\u{0323}`), including both CP1258 sequences and NFD canonical ordering
/// (where `U+0323` dot-below precedes circumflex/breve/horn).
#[inline]
const fn compose_vietnamese_pair(base: char, mark: char) -> Option<char> {
    Some(match (base, mark) {
        // Structural marks (circumflex, breve, horn)
        ('a', '\u{0302}') => 'â',
        ('A', '\u{0302}') => 'Â',
        ('a', '\u{0306}') => 'ă',
        ('A', '\u{0306}') => 'Ă',
        ('e', '\u{0302}') => 'ê',
        ('E', '\u{0302}') => 'Ê',
        ('o', '\u{0302}') => 'ô',
        ('O', '\u{0302}') => 'Ô',
        ('o', '\u{031B}') => 'ơ',
        ('O', '\u{031B}') => 'Ơ',
        ('u', '\u{031B}') => 'ư',
        ('U', '\u{031B}') => 'Ư',
        // NFD canonical order: dot-below (ccc=220) before circumflex/breve/horn (ccc=230)
        ('ạ', '\u{0302}') => 'ậ',
        ('Ạ', '\u{0302}') => 'Ậ',
        ('ạ', '\u{0306}') => 'ặ',
        ('Ạ', '\u{0306}') => 'Ặ',
        ('ẹ', '\u{0302}') => 'ệ',
        ('Ẹ', '\u{0302}') => 'Ệ',
        ('ọ', '\u{0302}') => 'ộ',
        ('Ọ', '\u{0302}') => 'Ộ',
        ('ọ', '\u{031B}') => 'ợ',
        ('Ọ', '\u{031B}') => 'Ợ',
        ('ụ', '\u{031B}') => 'ự',
        ('Ụ', '\u{031B}') => 'Ự',
        // a / A
        ('a', '\u{0300}') => 'à',
        ('a', '\u{0301}') => 'á',
        ('a', '\u{0309}') => 'ả',
        ('a', '\u{0303}') => 'ã',
        ('a', '\u{0323}') => 'ạ',
        ('A', '\u{0300}') => 'À',
        ('A', '\u{0301}') => 'Á',
        ('A', '\u{0309}') => 'Ả',
        ('A', '\u{0303}') => 'Ã',
        ('A', '\u{0323}') => 'Ạ',
        // ă / Ă
        ('ă', '\u{0300}') => 'ằ',
        ('ă', '\u{0301}') => 'ắ',
        ('ă', '\u{0309}') => 'ẳ',
        ('ă', '\u{0303}') => 'ẵ',
        ('ă', '\u{0323}') => 'ặ',
        ('Ă', '\u{0300}') => 'Ằ',
        ('Ă', '\u{0301}') => 'Ắ',
        ('Ă', '\u{0309}') => 'Ẳ',
        ('Ă', '\u{0303}') => 'Ẵ',
        ('Ă', '\u{0323}') => 'Ặ',
        // â / Â
        ('â', '\u{0300}') => 'ầ',
        ('â', '\u{0301}') => 'ấ',
        ('â', '\u{0309}') => 'ẩ',
        ('â', '\u{0303}') => 'ẫ',
        ('â', '\u{0323}') => 'ậ',
        ('Â', '\u{0300}') => 'Ầ',
        ('Â', '\u{0301}') => 'Ấ',
        ('Â', '\u{0309}') => 'Ẩ',
        ('Â', '\u{0303}') => 'Ẫ',
        ('Â', '\u{0323}') => 'Ậ',
        // e / E
        ('e', '\u{0300}') => 'è',
        ('e', '\u{0301}') => 'é',
        ('e', '\u{0309}') => 'ẻ',
        ('e', '\u{0303}') => 'ẽ',
        ('e', '\u{0323}') => 'ẹ',
        ('E', '\u{0300}') => 'È',
        ('E', '\u{0301}') => 'É',
        ('E', '\u{0309}') => 'Ẻ',
        ('E', '\u{0303}') => 'Ẽ',
        ('E', '\u{0323}') => 'Ẹ',
        // ê / Ê
        ('ê', '\u{0300}') => 'ề',
        ('ê', '\u{0301}') => 'ế',
        ('ê', '\u{0309}') => 'ể',
        ('ê', '\u{0303}') => 'ễ',
        ('ê', '\u{0323}') => 'ệ',
        ('Ê', '\u{0300}') => 'Ề',
        ('Ê', '\u{0301}') => 'Ế',
        ('Ê', '\u{0309}') => 'Ể',
        ('Ê', '\u{0303}') => 'Ễ',
        ('Ê', '\u{0323}') => 'Ệ',
        // i / I
        ('i', '\u{0300}') => 'ì',
        ('i', '\u{0301}') => 'í',
        ('i', '\u{0309}') => 'ỉ',
        ('i', '\u{0303}') => 'ĩ',
        ('i', '\u{0323}') => 'ị',
        ('I', '\u{0300}') => 'Ì',
        ('I', '\u{0301}') => 'Í',
        ('I', '\u{0309}') => 'Ỉ',
        ('I', '\u{0303}') => 'Ĩ',
        ('I', '\u{0323}') => 'Ị',
        // o / O
        ('o', '\u{0300}') => 'ò',
        ('o', '\u{0301}') => 'ó',
        ('o', '\u{0309}') => 'ỏ',
        ('o', '\u{0303}') => 'õ',
        ('o', '\u{0323}') => 'ọ',
        ('O', '\u{0300}') => 'Ò',
        ('O', '\u{0301}') => 'Ó',
        ('O', '\u{0309}') => 'Ỏ',
        ('O', '\u{0303}') => 'Õ',
        ('O', '\u{0323}') => 'Ọ',
        // ô / Ô
        ('ô', '\u{0300}') => 'ồ',
        ('ô', '\u{0301}') => 'ố',
        ('ô', '\u{0309}') => 'ổ',
        ('ô', '\u{0303}') => 'ỗ',
        ('ô', '\u{0323}') => 'ộ',
        ('Ô', '\u{0300}') => 'Ồ',
        ('Ô', '\u{0301}') => 'Ố',
        ('Ô', '\u{0309}') => 'Ổ',
        ('Ô', '\u{0303}') => 'Ỗ',
        ('Ô', '\u{0323}') => 'Ộ',
        // ơ / Ơ
        ('ơ', '\u{0300}') => 'ờ',
        ('ơ', '\u{0301}') => 'ớ',
        ('ơ', '\u{0309}') => 'ở',
        ('ơ', '\u{0303}') => 'ỡ',
        ('ơ', '\u{0323}') => 'ợ',
        ('Ơ', '\u{0300}') => 'Ờ',
        ('Ơ', '\u{0301}') => 'Ớ',
        ('Ơ', '\u{0309}') => 'Ở',
        ('Ơ', '\u{0303}') => 'Ỡ',
        ('Ơ', '\u{0323}') => 'Ợ',
        // u / U
        ('u', '\u{0300}') => 'ù',
        ('u', '\u{0301}') => 'ú',
        ('u', '\u{0309}') => 'ủ',
        ('u', '\u{0303}') => 'ũ',
        ('u', '\u{0323}') => 'ụ',
        ('U', '\u{0300}') => 'Ù',
        ('U', '\u{0301}') => 'Ú',
        ('U', '\u{0309}') => 'Ủ',
        ('U', '\u{0303}') => 'Ũ',
        ('U', '\u{0323}') => 'Ụ',
        // ư / Ư
        ('ư', '\u{0300}') => 'ừ',
        ('ư', '\u{0301}') => 'ứ',
        ('ư', '\u{0309}') => 'ử',
        ('ư', '\u{0303}') => 'ữ',
        ('ư', '\u{0323}') => 'ự',
        ('Ư', '\u{0300}') => 'Ừ',
        ('Ư', '\u{0301}') => 'Ứ',
        ('Ư', '\u{0309}') => 'Ử',
        ('Ư', '\u{0303}') => 'Ữ',
        ('Ư', '\u{0323}') => 'Ự',
        // y / Y
        ('y', '\u{0300}') => 'ỳ',
        ('y', '\u{0301}') => 'ý',
        ('y', '\u{0309}') => 'ỷ',
        ('y', '\u{0303}') => 'ỹ',
        ('y', '\u{0323}') => 'ỵ',
        ('Y', '\u{0300}') => 'Ỳ',
        ('Y', '\u{0301}') => 'Ý',
        ('Y', '\u{0309}') => 'Ỷ',
        ('Y', '\u{0303}') => 'Ỹ',
        ('Y', '\u{0323}') => 'Ỵ',
        _ => return None,
    })
}

/// Canonical pair composition for the full Windows-1258 and Vietnamese repertoire.
#[inline]
const fn compose_cp1258_pair(base: char, mark: char) -> Option<char> {
    if let Some(ch) = compose_vietnamese_pair(base, mark) {
        return Some(ch);
    }
    Some(match (base, mark) {
        // U+0300 COMBINING GRAVE ACCENT
        ('N', '\u{0300}') => '\u{01F8}',        // Ǹ
        ('n', '\u{0300}') => '\u{01F9}',        // ǹ
        ('W', '\u{0300}') => '\u{1E80}',        // Ẁ
        ('w', '\u{0300}') => '\u{1E81}',        // ẁ
        ('\u{00A8}', '\u{0300}') => '\u{1FED}', // ῭ (Greek dialytika and varia)
        ('\u{00DC}', '\u{0300}') => '\u{01DB}', // Ǜ
        ('\u{00FC}', '\u{0300}') => '\u{01DC}', // ǜ
        // U+0301 COMBINING ACUTE ACCENT
        ('C', '\u{0301}') => '\u{0106}',        // Ć
        ('c', '\u{0301}') => '\u{0107}',        // ć
        ('\u{00C7}', '\u{0301}') => '\u{1E08}', // Ḉ
        ('\u{00E7}', '\u{0301}') => '\u{1E09}', // ḉ
        ('\u{00DC}', '\u{0301}') => '\u{01D7}', // Ǘ (Ü + U+0301)
        ('\u{00FC}', '\u{0301}') => '\u{01D8}', // ǘ (ü + U+0301, e.g. 0xFC 0xEC)
        ('\u{00A8}', '\u{0301}') => '\u{0385}', // ΅ (Greek dialytika tonos)
        ('\u{00C5}', '\u{0301}') => '\u{01FA}', // Ǻ
        ('\u{00E5}', '\u{0301}') => '\u{01FB}', // ǻ
        ('\u{00C6}', '\u{0301}') => '\u{01FC}', // Ǽ
        ('\u{00E6}', '\u{0301}') => '\u{01FD}', // ǽ
        ('\u{00CF}', '\u{0301}') => '\u{1E2E}', // Ḯ
        ('\u{00EF}', '\u{0301}') => '\u{1E2F}', // ḯ
        ('\u{00D5}', '\u{0301}') => '\u{1E4C}', // Ṍ
        ('\u{00F5}', '\u{0301}') => '\u{1E4D}', // ṍ
        ('\u{00D8}', '\u{0301}') => '\u{01FE}', // Ǿ
        ('\u{00F8}', '\u{0301}') => '\u{01FF}', // ǿ
        ('\u{0168}', '\u{0301}') => '\u{1E78}', // Ṹ
        ('\u{0169}', '\u{0301}') => '\u{1E79}', // ṹ
        ('G', '\u{0301}') => '\u{01F4}',        // Ǵ
        ('g', '\u{0301}') => '\u{01F5}',        // ǵ
        ('K', '\u{0301}') => '\u{1E30}',        // Ḱ
        ('k', '\u{0301}') => '\u{1E31}',        // ḱ
        ('L', '\u{0301}') => '\u{0139}',        // Ĺ
        ('l', '\u{0301}') => '\u{013A}',        // ĺ
        ('M', '\u{0301}') => '\u{1E3E}',        // Ḿ
        ('m', '\u{0301}') => '\u{1E3F}',        // ḿ
        ('N', '\u{0301}') => '\u{0143}',        // Ń
        ('n', '\u{0301}') => '\u{0144}',        // ń
        ('P', '\u{0301}') => '\u{1E54}',        // Ṕ
        ('p', '\u{0301}') => '\u{1E55}',        // ṕ
        ('R', '\u{0301}') => '\u{0154}',        // Ŕ
        ('r', '\u{0301}') => '\u{0155}',        // ŕ
        ('S', '\u{0301}') => '\u{015A}',        // Ś
        ('s', '\u{0301}') => '\u{015B}',        // ś
        ('W', '\u{0301}') => '\u{1E82}',        // Ẃ
        ('w', '\u{0301}') => '\u{1E83}',        // ẃ
        ('Z', '\u{0301}') => '\u{0179}',        // Ź
        ('z', '\u{0301}') => '\u{017A}',        // ź
        // U+0303 COMBINING TILDE
        ('N', '\u{0303}') => '\u{00D1}', // Ñ
        ('n', '\u{0303}') => '\u{00F1}', // ñ
        ('V', '\u{0303}') => '\u{1E7C}', // Ṽ
        ('v', '\u{0303}') => '\u{1E7D}', // ṽ
        // U+0323 COMBINING DOT BELOW
        ('B', '\u{0323}') => '\u{1E04}', // Ḅ
        ('b', '\u{0323}') => '\u{1E05}', // ḅ
        ('D', '\u{0323}') => '\u{1E0C}', // Ḍ
        ('d', '\u{0323}') => '\u{1E0D}', // ḍ
        ('H', '\u{0323}') => '\u{1E24}', // Ḥ
        ('h', '\u{0323}') => '\u{1E25}', // ḥ
        ('K', '\u{0323}') => '\u{1E32}', // Ḳ
        ('k', '\u{0323}') => '\u{1E33}', // ḳ
        ('L', '\u{0323}') => '\u{1E36}', // Ḷ
        ('l', '\u{0323}') => '\u{1E37}', // ḷ
        ('M', '\u{0323}') => '\u{1E42}', // Ṃ
        ('m', '\u{0323}') => '\u{1E43}', // ṃ
        ('N', '\u{0323}') => '\u{1E46}', // Ṇ
        ('n', '\u{0323}') => '\u{1E47}', // ṇ
        ('R', '\u{0323}') => '\u{1E5A}', // Ṛ
        ('r', '\u{0323}') => '\u{1E5B}', // ṛ
        ('S', '\u{0323}') => '\u{1E62}', // Ṣ
        ('s', '\u{0323}') => '\u{1E63}', // ṣ
        ('T', '\u{0323}') => '\u{1E6C}', // Ṭ
        ('t', '\u{0323}') => '\u{1E6D}', // ṭ
        ('V', '\u{0323}') => '\u{1E7E}', // Ṿ
        ('v', '\u{0323}') => '\u{1E7F}', // ṿ
        ('W', '\u{0323}') => '\u{1E88}', // Ẉ
        ('w', '\u{0323}') => '\u{1E89}', // ẉ
        ('Z', '\u{0323}') => '\u{1E92}', // Ẓ
        ('z', '\u{0323}') => '\u{1E93}', // ẓ
        // U+0302 COMBINING CIRCUMFLEX ACCENT (Latin-1 Î/Û; Vietnamese only uses â/ê/ô)
        ('I', '\u{0302}') => '\u{00CE}', // Î
        ('i', '\u{0302}') => '\u{00EE}', // î
        ('U', '\u{0302}') => '\u{00DB}', // Û
        ('u', '\u{0302}') => '\u{00FB}', // û
        // U+0308 COMBINING DIAERESIS
        ('A', '\u{0308}') => '\u{00C4}', // Ä
        ('a', '\u{0308}') => '\u{00E4}', // ä
        ('E', '\u{0308}') => '\u{00CB}', // Ë
        ('e', '\u{0308}') => '\u{00EB}', // ë
        ('I', '\u{0308}') => '\u{00CF}', // Ï
        ('i', '\u{0308}') => '\u{00EF}', // ï
        ('O', '\u{0308}') => '\u{00D6}', // Ö
        ('o', '\u{0308}') => '\u{00F6}', // ö
        ('U', '\u{0308}') => '\u{00DC}', // Ü
        ('u', '\u{0308}') => '\u{00FC}', // ü
        ('Y', '\u{0308}') => '\u{0178}', // Ÿ
        ('y', '\u{0308}') => '\u{00FF}', // ÿ
        // U+030A COMBINING RING ABOVE
        ('A', '\u{030A}') => '\u{00C5}', // Å
        ('a', '\u{030A}') => '\u{00E5}', // å
        // U+030C COMBINING CARON
        ('S', '\u{030C}') => '\u{0160}', // Š
        ('s', '\u{030C}') => '\u{0161}', // š
        ('Z', '\u{030C}') => '\u{017D}', // Ž
        ('z', '\u{030C}') => '\u{017E}', // ž
        // U+0327 COMBINING CEDILLA
        ('C', '\u{0327}') => '\u{00C7}', // Ç
        ('c', '\u{0327}') => '\u{00E7}', // ç
        _ => return None,
    })
}

/// Primary canonical decomposition (UAX #15) of one Windows-1258 repertoire character.
///
/// Every entry is a single-step decomposition into a starter and one combining mark, so
/// the normalizer never needs to recurse. Characters without a canonical decomposition
/// (`Đ`, `đ`, `Ø`, `Æ`, `ß`, ...) return `None`. Decomposing first is what makes
/// `É` + `U+0323` normalize like its canonically equivalent `E` + `U+0323` + `U+0301`.
const fn decompose_cp1258_char(c: char) -> Option<(char, char)> {
    Some(match c {
        'À' => ('A', '\u{0300}'),
        'Á' => ('A', '\u{0301}'),
        'Â' => ('A', '\u{0302}'),
        'Ã' => ('A', '\u{0303}'),
        'Ä' => ('A', '\u{0308}'),
        'Å' => ('A', '\u{030A}'),
        'Ă' => ('A', '\u{0306}'),
        'Ç' => ('C', '\u{0327}'),
        'È' => ('E', '\u{0300}'),
        'É' => ('E', '\u{0301}'),
        'Ê' => ('E', '\u{0302}'),
        'Ë' => ('E', '\u{0308}'),
        'Ì' => ('I', '\u{0300}'),
        'Í' => ('I', '\u{0301}'),
        'Î' => ('I', '\u{0302}'),
        'Ï' => ('I', '\u{0308}'),
        'Ñ' => ('N', '\u{0303}'),
        'Ò' => ('O', '\u{0300}'),
        'Ó' => ('O', '\u{0301}'),
        'Ô' => ('O', '\u{0302}'),
        'Õ' => ('O', '\u{0303}'),
        'Ö' => ('O', '\u{0308}'),
        'Ơ' => ('O', '\u{031B}'),
        'Ù' => ('U', '\u{0300}'),
        'Ú' => ('U', '\u{0301}'),
        'Û' => ('U', '\u{0302}'),
        'Ü' => ('U', '\u{0308}'),
        'Ư' => ('U', '\u{031B}'),
        'Ý' => ('Y', '\u{0301}'),
        'à' => ('a', '\u{0300}'),
        'á' => ('a', '\u{0301}'),
        'â' => ('a', '\u{0302}'),
        'ã' => ('a', '\u{0303}'),
        'ä' => ('a', '\u{0308}'),
        'å' => ('a', '\u{030A}'),
        'ă' => ('a', '\u{0306}'),
        'ç' => ('c', '\u{0327}'),
        'è' => ('e', '\u{0300}'),
        'é' => ('e', '\u{0301}'),
        'ê' => ('e', '\u{0302}'),
        'ë' => ('e', '\u{0308}'),
        'ì' => ('i', '\u{0300}'),
        'í' => ('i', '\u{0301}'),
        'î' => ('i', '\u{0302}'),
        'ï' => ('i', '\u{0308}'),
        'ñ' => ('n', '\u{0303}'),
        'ò' => ('o', '\u{0300}'),
        'ó' => ('o', '\u{0301}'),
        'ô' => ('o', '\u{0302}'),
        'õ' => ('o', '\u{0303}'),
        'ö' => ('o', '\u{0308}'),
        'ơ' => ('o', '\u{031B}'),
        'ù' => ('u', '\u{0300}'),
        'ú' => ('u', '\u{0301}'),
        'û' => ('u', '\u{0302}'),
        'ü' => ('u', '\u{0308}'),
        'ư' => ('u', '\u{031B}'),
        'ý' => ('y', '\u{0301}'),
        'ÿ' => ('y', '\u{0308}'),
        'Š' => ('S', '\u{030C}'),
        'š' => ('s', '\u{030C}'),
        'Ž' => ('Z', '\u{030C}'),
        'ž' => ('z', '\u{030C}'),
        'Ÿ' => ('Y', '\u{0308}'),
        _ => return None,
    })
}

/// Flush one combining-mark cluster (4 fixed CCC buckets `[202, 216, 220, 230]`) in strictly O(k) time.
fn flush_cluster(starter: &mut Option<char>, buckets: &mut [Vec<char>; 4], remaining: &mut Vec<char>, out: &mut String) {
    const CLASSES: [u8; 4] = [202, 216, 220, 230];
    let mut last_class = 0_u8;
    remaining.clear();

    for (bucket, class) in buckets.iter_mut().zip(CLASSES) {
        for mark in bucket.drain(..) {
            if let Some(st) = *starter
                && last_class < class
                && let Some(composed) = compose_cp1258_pair(st, mark)
            {
                *starter = Some(composed);
            } else {
                last_class = class;
                remaining.push(mark);
            }
        }
    }

    if let Some(st) = starter.take() {
        out.push(st);
    }
    for mark in remaining.drain(..) {
        out.push(mark);
    }
}

/// Compose decomposed Vietnamese text and Windows-1258 combining sequences into Unicode NFC
/// with zero runtime dependencies.
///
/// Covers all 132 precomposed Vietnamese vowel+diacritic combinations (both NFD structural+tone
/// marks and Windows-1258 sequences) as well as the non-Vietnamese combining pairs in the
/// Windows-1258 repertoire, in strictly *O*(*n*) time and *O*(*n*) worst-case space.
///
/// Returns `Cow::Borrowed(s)` with zero allocations when `s` is pure ASCII or contains no
/// combining marks from the Vietnamese / Windows-1258 repertoire.
///
/// # Scope
/// This targets Vietnamese text and Windows-1258 combining sequences; it is not a
/// general-purpose Unicode NFC normalizer for arbitrary scripts (use `icu_normalizer` for full
/// Unicode normalization).
pub fn compose_vietnamese_nfc<'a>(s: &'a str) -> Cow<'a, str> {
    // Why: every precomposed character in the repertoire already has NFC_QC=Yes, so only an
    // explicit combining mark can force reordering or recomposition. `É` alone normalizes to
    // itself, while `É` + `U+0323` still takes the full pipeline below.
    if s.is_ascii() || !s.chars().any(|c| ccc_bucket(c).is_some()) {
        return Cow::Borrowed(s);
    }

    let mut out = String::with_capacity(s.len());
    let mut buckets: [Vec<char>; 4] = [Vec::new(), Vec::new(), Vec::new(), Vec::new()];
    let mut remaining: Vec<char> = Vec::new();
    let mut starter: Option<char> = None;
    let mut has_marks = false;

    for c in s.chars() {
        if let Some((bucket_idx, _)) = ccc_bucket(c) {
            if !has_marks {
                if let Some(st) = starter
                    && let Some((base, mark0)) = decompose_cp1258_char(st)
                {
                    starter = Some(base);
                    if let Some((b0, _)) = ccc_bucket(mark0) {
                        buckets[b0].push(mark0);
                    }
                }
                has_marks = true;
            }
            buckets[bucket_idx].push(c);
        } else {
            if has_marks {
                flush_cluster(&mut starter, &mut buckets, &mut remaining, &mut out);
                has_marks = false;
            } else if let Some(st) = starter.take() {
                out.push(st);
            }
            starter = Some(c);
        }
    }

    if has_marks {
        flush_cluster(&mut starter, &mut buckets, &mut remaining, &mut out);
    } else if let Some(st) = starter {
        out.push(st);
    }

    if out == s { Cow::Borrowed(s) } else { Cow::Owned(out) }
}

#[cfg(test)]
mod tests {
    use std::borrow::Cow;

    use unicode_normalization::UnicodeNormalization;

    use super::*;

    fn combining_class(c: char) -> u8 {
        match ccc_bucket(c) {
            Some((_, cls)) => cls,
            None => 0,
        }
    }

    #[test]
    fn cp1258_nfc_matches_unicode_oracle_exhaustively() {
        const MARKS: [u8; 5] = [0xCC, 0xEC, 0xD2, 0xDE, 0xF2];
        let mut defined = Vec::new();
        for b in 0_u8..=0xFF {
            let ch = crate::windows_byte(1258, b);
            if ch != '\u{FFFD}' {
                defined.push((b, ch));
            }
        }
        assert_eq!(defined.len(), 247);

        let mut buf = String::with_capacity(12);
        for &(b1, c1) in &defined {
            buf.clear();
            buf.push(c1);
            let oracle: String = buf.nfc().collect();
            assert_eq!(compose_vietnamese_nfc(&buf).as_ref(), oracle, "byte {b1:#04X}");

            for &m1 in &MARKS {
                let mc1 = crate::windows_byte(1258, m1);
                buf.clear();
                buf.push(c1);
                buf.push(mc1);
                let oracle: String = buf.nfc().collect();
                assert_eq!(compose_vietnamese_nfc(&buf).as_ref(), oracle, "bytes [{b1:#04X}, {m1:#04X}]");

                for &m2 in &MARKS {
                    let mc2 = crate::windows_byte(1258, m2);
                    buf.clear();
                    buf.push(c1);
                    buf.push(mc1);
                    buf.push(mc2);
                    let oracle: String = buf.nfc().collect();
                    assert_eq!(compose_vietnamese_nfc(&buf).as_ref(), oracle, "bytes [{b1:#04X}, {m1:#04X}, {m2:#04X}]");
                }
            }
        }
    }

    #[test]
    fn vietnamese_nfd_vowels_compose_to_nfc() {
        const VIETNAMESE_PRECOMPOSED: &str = "\
            àáảãạÀÁẢÃẠ\
            ăằắẳẵặĂẰẮẲẴẶ\
            âầấẩẫậÂẦẤẨẪẬ\
            èéẻẽẹÈÉẺẼẸ\
            êềếểễệÊỀẾỂỄỆ\
            ìíỉĩịÌÍỈĨỊ\
            òóỏõọÒÓỎÕỌ\
            ôồốổỗộÔỒỐỔỖỘ\
            ơờớởỡợƠỜỚỞỠỢ\
            ùúủũụÙÚỦŨỤ\
            ưừứửữựƯỪỨỬỮỰ\
            ỳýỷỹỵỲÝỶỸỴ";

        assert_eq!(VIETNAMESE_PRECOMPOSED.chars().count(), 132);
        for ch in VIETNAMESE_PRECOMPOSED.chars() {
            let mut single = [0_u8; 4];
            let expected = ch.encode_utf8(&mut single);
            let nfd: String = expected.nfd().collect();
            let composed = compose_vietnamese_nfc(&nfd);
            assert_eq!(composed.as_ref(), expected, "NFD for {expected:?}");
            assert!(matches!(composed, Cow::Owned(_)), "NFD for {expected:?} must allocate");
        }

        // Non-canonical orderings where structural mark precedes dot-below.
        assert_eq!(compose_vietnamese_nfc("a\u{0302}\u{0323}").as_ref(), "ậ");
        assert_eq!(compose_vietnamese_nfc("o\u{0323}\u{031B}").as_ref(), "ợ");
        assert_eq!(compose_vietnamese_nfc("u\u{0323}\u{031B}").as_ref(), "ự");
    }

    #[test]
    fn composed_text_and_ascii_stay_borrowed() {
        for text in ["hello", "\u{00C9}", "\u{1EC7}", "Ti\u{1EBF}ng Vi\u{1EC7}t"] {
            assert!(matches!(compose_vietnamese_nfc(text), Cow::Borrowed(_)), "{text:?} must stay borrowed");
        }
        let reordered = compose_vietnamese_nfc("\u{00C9}\u{0323}");
        assert_eq!(reordered.as_ref(), "\u{1EB8}\u{0301}");
        assert!(matches!(reordered, Cow::Owned(_)));
    }

    #[test]
    fn long_mark_runs_order_linearly() {
        let mut text = String::from("#");
        for _ in 0..50_000 {
            text.push('\u{0301}');
            text.push('\u{0323}');
        }
        let normalized = compose_vietnamese_nfc(&text);
        let classes: Vec<u8> = normalized.chars().skip(1).map(combining_class).collect();
        assert_eq!(classes.len(), 100_000);
        assert_eq!(classes[0], 220);
        assert_eq!(classes[49_999], 220);
        assert_eq!(classes[50_000], 230);
        assert_eq!(classes[99_999], 230);
        assert!(classes.windows(2).all(|w| w[0] <= w[1]), "marks must be in canonical order");

        let mut hostile = String::with_capacity(1 + 25_000 * 4);
        hostile.push('C');
        for _ in 0..25_000 {
            hostile.push_str("\u{0301}\u{0323}");
        }
        let composed = compose_vietnamese_nfc(&hostile);
        let mut expected = String::with_capacity(hostile.len());
        expected.push('Ć');
        for _ in 0..25_000 {
            expected.push('\u{0323}');
        }
        for _ in 0..24_999 {
            expected.push('\u{0301}');
        }
        assert_eq!(composed.as_ref(), expected);
    }

    #[test]
    fn standalone_marks_and_mixed_clusters() {
        assert_eq!(compose_vietnamese_nfc("\u{0301}\u{0323}A").as_ref(), "\u{0323}\u{0301}A");
        assert_eq!(compose_vietnamese_nfc("Éa\u{0301}C\u{0301}\u{0323}Ç\u{0301}Ä\u{0301}").as_ref(), "ÉáĆ\u{0323}ḈÄ\u{0301}");
    }
}
