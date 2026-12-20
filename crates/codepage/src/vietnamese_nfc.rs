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
/// (where horn `U+031B` (ccc 216) and `U+0323` dot-below (ccc 220) precede circumflex/breve
/// `U+0302`/`U+0306` (ccc 230)).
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
        // NFD canonical order: horn (ccc=216) and dot-below (ccc=220) before circumflex/breve (ccc=230)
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

/// Single-step primary canonical decomposition (UAX #15) for Vietnamese and Windows-1258
/// characters.
///
/// Precomposed double-mark Vietnamese vowels (such as `ế` or `ở`) decompose in two steps
/// (`'ế' -> ('ê', '\u{0301}') -> ('e', '\u{0302}')`), so the normalizer unpacks at most two
/// steps without recursion. Characters without a canonical decomposition (`Đ`, `đ`, `Ø`, `Æ`,
/// `ß`, ...) return `None`. Decomposing the starter before CCC ordering ensures partially
/// decomposed sequences like `"ỏ\u{031B}"` normalize to `"ở"`, matching full UAX #15.
const fn decompose_one_step(c: char) -> Option<(char, char)> {
    Some(match c {
        // Structural Vietnamese vowels (1-mark)
        'Ă' => ('A', '\u{0306}'),
        'ă' => ('a', '\u{0306}'),
        'Â' => ('A', '\u{0302}'),
        'â' => ('a', '\u{0302}'),
        'Ê' => ('E', '\u{0302}'),
        'ê' => ('e', '\u{0302}'),
        'Ô' => ('O', '\u{0302}'),
        'ô' => ('o', '\u{0302}'),
        'Ơ' => ('O', '\u{031B}'),
        'ơ' => ('o', '\u{031B}'),
        'Ư' => ('U', '\u{031B}'),
        'ư' => ('u', '\u{031B}'),
        // Tone-only Vietnamese vowels on ASCII bases (a/e/i/o/u/y, upper & lower)
        'À' => ('A', '\u{0300}'),
        'Á' => ('A', '\u{0301}'),
        'Ả' => ('A', '\u{0309}'),
        'Ã' => ('A', '\u{0303}'),
        'Ạ' => ('A', '\u{0323}'),
        'à' => ('a', '\u{0300}'),
        'á' => ('a', '\u{0301}'),
        'ả' => ('a', '\u{0309}'),
        'ã' => ('a', '\u{0303}'),
        'ạ' => ('a', '\u{0323}'),
        'È' => ('E', '\u{0300}'),
        'É' => ('E', '\u{0301}'),
        'Ẻ' => ('E', '\u{0309}'),
        'Ẽ' => ('E', '\u{0303}'),
        'Ẹ' => ('E', '\u{0323}'),
        'è' => ('e', '\u{0300}'),
        'é' => ('e', '\u{0301}'),
        'ẻ' => ('e', '\u{0309}'),
        'ẽ' => ('e', '\u{0303}'),
        'ẹ' => ('e', '\u{0323}'),
        'Ì' => ('I', '\u{0300}'),
        'Í' => ('I', '\u{0301}'),
        'Ỉ' => ('I', '\u{0309}'),
        'Ĩ' => ('I', '\u{0303}'),
        'Ị' => ('I', '\u{0323}'),
        'ì' => ('i', '\u{0300}'),
        'í' => ('i', '\u{0301}'),
        'ỉ' => ('i', '\u{0309}'),
        'ĩ' => ('i', '\u{0303}'),
        'ị' => ('i', '\u{0323}'),
        'Ò' => ('O', '\u{0300}'),
        'Ó' => ('O', '\u{0301}'),
        'Ỏ' => ('O', '\u{0309}'),
        'Õ' => ('O', '\u{0303}'),
        'Ọ' => ('O', '\u{0323}'),
        'ò' => ('o', '\u{0300}'),
        'ó' => ('o', '\u{0301}'),
        'ỏ' => ('o', '\u{0309}'),
        'õ' => ('o', '\u{0303}'),
        'ọ' => ('o', '\u{0323}'),
        'Ù' => ('U', '\u{0300}'),
        'Ú' => ('U', '\u{0301}'),
        'Ủ' => ('U', '\u{0309}'),
        'Ũ' => ('U', '\u{0303}'),
        'Ụ' => ('U', '\u{0323}'),
        'ù' => ('u', '\u{0300}'),
        'ú' => ('u', '\u{0301}'),
        'ủ' => ('u', '\u{0309}'),
        'ũ' => ('u', '\u{0303}'),
        'ụ' => ('u', '\u{0323}'),
        'Ỳ' => ('Y', '\u{0300}'),
        'Ý' => ('Y', '\u{0301}'),
        'Ỷ' => ('Y', '\u{0309}'),
        'Ỹ' => ('Y', '\u{0303}'),
        'Ỵ' => ('Y', '\u{0323}'),
        'ỳ' => ('y', '\u{0300}'),
        'ý' => ('y', '\u{0301}'),
        'ỷ' => ('y', '\u{0309}'),
        'ỹ' => ('y', '\u{0303}'),
        'ỵ' => ('y', '\u{0323}'),
        // Double-mark Vietnamese vowels -> (structural vowel, tone mark)
        'Ằ' => ('Ă', '\u{0300}'),
        'Ắ' => ('Ă', '\u{0301}'),
        'Ẳ' => ('Ă', '\u{0309}'),
        'Ẵ' => ('Ă', '\u{0303}'),
        'Ặ' => ('Ă', '\u{0323}'),
        'ằ' => ('ă', '\u{0300}'),
        'ắ' => ('ă', '\u{0301}'),
        'ẳ' => ('ă', '\u{0309}'),
        'ẵ' => ('ă', '\u{0303}'),
        'ặ' => ('ă', '\u{0323}'),
        'Ầ' => ('Â', '\u{0300}'),
        'Ấ' => ('Â', '\u{0301}'),
        'Ẩ' => ('Â', '\u{0309}'),
        'Ẫ' => ('Â', '\u{0303}'),
        'Ậ' => ('Â', '\u{0323}'),
        'ầ' => ('â', '\u{0300}'),
        'ấ' => ('â', '\u{0301}'),
        'ẩ' => ('â', '\u{0309}'),
        'ẫ' => ('â', '\u{0303}'),
        'ậ' => ('â', '\u{0323}'),
        'Ề' => ('Ê', '\u{0300}'),
        'Ế' => ('Ê', '\u{0301}'),
        'Ể' => ('Ê', '\u{0309}'),
        'Ễ' => ('Ê', '\u{0303}'),
        'Ệ' => ('Ê', '\u{0323}'),
        'ề' => ('ê', '\u{0300}'),
        'ế' => ('ê', '\u{0301}'),
        'ể' => ('ê', '\u{0309}'),
        'ễ' => ('ê', '\u{0303}'),
        'ệ' => ('ê', '\u{0323}'),
        'Ồ' => ('Ô', '\u{0300}'),
        'Ố' => ('Ô', '\u{0301}'),
        'Ổ' => ('Ô', '\u{0309}'),
        'Ỗ' => ('Ô', '\u{0303}'),
        'Ộ' => ('Ô', '\u{0323}'),
        'ồ' => ('ô', '\u{0300}'),
        'ố' => ('ô', '\u{0301}'),
        'ổ' => ('ô', '\u{0309}'),
        'ỗ' => ('ô', '\u{0303}'),
        'ộ' => ('ô', '\u{0323}'),
        'Ờ' => ('Ơ', '\u{0300}'),
        'Ớ' => ('Ơ', '\u{0301}'),
        'Ở' => ('Ơ', '\u{0309}'),
        'Ỡ' => ('Ơ', '\u{0303}'),
        'Ợ' => ('Ơ', '\u{0323}'),
        'ờ' => ('ơ', '\u{0300}'),
        'ớ' => ('ơ', '\u{0301}'),
        'ở' => ('ơ', '\u{0309}'),
        'ỡ' => ('ơ', '\u{0303}'),
        'ợ' => ('ơ', '\u{0323}'),
        'Ừ' => ('Ư', '\u{0300}'),
        'Ứ' => ('Ư', '\u{0301}'),
        'Ử' => ('Ư', '\u{0309}'),
        'Ữ' => ('Ư', '\u{0303}'),
        'Ự' => ('Ư', '\u{0323}'),
        'ừ' => ('ư', '\u{0300}'),
        'ứ' => ('ư', '\u{0301}'),
        'ử' => ('ư', '\u{0309}'),
        'ữ' => ('ư', '\u{0303}'),
        'ự' => ('ư', '\u{0323}'),
        // Non-Vietnamese CP1258 decomposable characters
        'Ä' => ('A', '\u{0308}'),
        'ä' => ('a', '\u{0308}'),
        'Å' => ('A', '\u{030A}'),
        'å' => ('a', '\u{030A}'),
        'Ç' => ('C', '\u{0327}'),
        'ç' => ('c', '\u{0327}'),
        'Ë' => ('E', '\u{0308}'),
        'ë' => ('e', '\u{0308}'),
        'Î' => ('I', '\u{0302}'),
        'î' => ('i', '\u{0302}'),
        'Ï' => ('I', '\u{0308}'),
        'ï' => ('i', '\u{0308}'),
        'Ñ' => ('N', '\u{0303}'),
        'ñ' => ('n', '\u{0303}'),
        'Ö' => ('O', '\u{0308}'),
        'ö' => ('o', '\u{0308}'),
        'Û' => ('U', '\u{0302}'),
        'û' => ('u', '\u{0302}'),
        'Ü' => ('U', '\u{0308}'),
        'ü' => ('u', '\u{0308}'),
        'Ÿ' => ('Y', '\u{0308}'),
        'ÿ' => ('y', '\u{0308}'),
        'Š' => ('S', '\u{030C}'),
        'š' => ('s', '\u{030C}'),
        'Ž' => ('Z', '\u{030C}'),
        'ž' => ('z', '\u{030C}'),
        // Remaining inverse entries for `compose_cp1258_pair` outputs, grouped by mark.
        // `every_compose_output_has_a_decompose_inverse` fails if a compose pair lacks one.
        // U+0300 COMBINING GRAVE ACCENT
        'Ǹ' => ('N', '\u{0300}'),
        'ǹ' => ('n', '\u{0300}'),
        'Ẁ' => ('W', '\u{0300}'),
        'ẁ' => ('w', '\u{0300}'),
        '῭' => ('\u{00A8}', '\u{0300}'),
        'Ǜ' => ('Ü', '\u{0300}'),
        'ǜ' => ('ü', '\u{0300}'),
        // U+0301 COMBINING ACUTE ACCENT
        'Ć' => ('C', '\u{0301}'),
        'ć' => ('c', '\u{0301}'),
        'Ḉ' => ('Ç', '\u{0301}'),
        'ḉ' => ('ç', '\u{0301}'),
        'Ǘ' => ('Ü', '\u{0301}'),
        'ǘ' => ('ü', '\u{0301}'),
        '΅' => ('\u{00A8}', '\u{0301}'),
        'Ǻ' => ('Å', '\u{0301}'),
        'ǻ' => ('å', '\u{0301}'),
        'Ǽ' => ('Æ', '\u{0301}'),
        'ǽ' => ('æ', '\u{0301}'),
        'Ḯ' => ('Ï', '\u{0301}'),
        'ḯ' => ('ï', '\u{0301}'),
        'Ṍ' => ('Õ', '\u{0301}'),
        'ṍ' => ('õ', '\u{0301}'),
        'Ǿ' => ('Ø', '\u{0301}'),
        'ǿ' => ('ø', '\u{0301}'),
        'Ṹ' => ('Ũ', '\u{0301}'),
        'ṹ' => ('ũ', '\u{0301}'),
        'Ǵ' => ('G', '\u{0301}'),
        'ǵ' => ('g', '\u{0301}'),
        'Ḱ' => ('K', '\u{0301}'),
        'ḱ' => ('k', '\u{0301}'),
        'Ĺ' => ('L', '\u{0301}'),
        'ĺ' => ('l', '\u{0301}'),
        'Ḿ' => ('M', '\u{0301}'),
        'ḿ' => ('m', '\u{0301}'),
        'Ń' => ('N', '\u{0301}'),
        'ń' => ('n', '\u{0301}'),
        'Ṕ' => ('P', '\u{0301}'),
        'ṕ' => ('p', '\u{0301}'),
        'Ŕ' => ('R', '\u{0301}'),
        'ŕ' => ('r', '\u{0301}'),
        'Ś' => ('S', '\u{0301}'),
        'ś' => ('s', '\u{0301}'),
        'Ẃ' => ('W', '\u{0301}'),
        'ẃ' => ('w', '\u{0301}'),
        'Ź' => ('Z', '\u{0301}'),
        'ź' => ('z', '\u{0301}'),
        // U+0303 COMBINING TILDE
        'Ṽ' => ('V', '\u{0303}'),
        'ṽ' => ('v', '\u{0303}'),
        // U+0323 COMBINING DOT BELOW
        'Ḅ' => ('B', '\u{0323}'),
        'ḅ' => ('b', '\u{0323}'),
        'Ḍ' => ('D', '\u{0323}'),
        'ḍ' => ('d', '\u{0323}'),
        'Ḥ' => ('H', '\u{0323}'),
        'ḥ' => ('h', '\u{0323}'),
        'Ḳ' => ('K', '\u{0323}'),
        'ḳ' => ('k', '\u{0323}'),
        'Ḷ' => ('L', '\u{0323}'),
        'ḷ' => ('l', '\u{0323}'),
        'Ṃ' => ('M', '\u{0323}'),
        'ṃ' => ('m', '\u{0323}'),
        'Ṇ' => ('N', '\u{0323}'),
        'ṇ' => ('n', '\u{0323}'),
        'Ṛ' => ('R', '\u{0323}'),
        'ṛ' => ('r', '\u{0323}'),
        'Ṣ' => ('S', '\u{0323}'),
        'ṣ' => ('s', '\u{0323}'),
        'Ṭ' => ('T', '\u{0323}'),
        'ṭ' => ('t', '\u{0323}'),
        'Ṿ' => ('V', '\u{0323}'),
        'ṿ' => ('v', '\u{0323}'),
        'Ẉ' => ('W', '\u{0323}'),
        'ẉ' => ('w', '\u{0323}'),
        'Ẓ' => ('Z', '\u{0323}'),
        'ẓ' => ('z', '\u{0323}'),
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
/// Covers all 132 precomposed Vietnamese vowel+diacritic combinations across fully decomposed
/// (NFD), partially decomposed (such as `"ỏ\u{031B}"` -> `"ở"`), and Windows-1258 sequences,
/// as well as the non-Vietnamese combining pairs in the Windows-1258 repertoire, in strictly
/// *O*(*n*) time and *O*(*n*) worst-case space.
///
/// Returns `Cow::Borrowed(s)` with zero allocations when `s` is pure ASCII or contains no
/// combining marks from the Vietnamese / Windows-1258 repertoire. `U+0302` and `U+0306` are
/// both in the CCC buckets, but a borrowed result does not mean the string is NFC for pairs
/// outside the composition table: for example `c` + `U+0302` or Cyrillic `и` + `U+0306` remain
/// decomposed because their `(base, mark)` pairs are not in `compose_cp1258_pair`, not because
/// those marks are outside the buckets.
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
                    && let Some((s1, m_outer)) = decompose_one_step(st)
                {
                    if let Some((s0, m_inner)) = decompose_one_step(s1) {
                        starter = Some(s0);
                        if let Some((b_inner, _)) = ccc_bucket(m_inner) {
                            buckets[b_inner].push(m_inner);
                        }
                    } else {
                        starter = Some(s1);
                    }
                    if let Some((b_outer, _)) = ccc_bucket(m_outer) {
                        buckets[b_outer].push(m_outer);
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

    #[test]
    fn partially_decomposed_vietnamese_and_cp1258_match_unicode_oracle() {
        const STARTERS: &str = "\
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
            ỳýỷỹỵỲÝỶỸỴ\
            đĐaAeEiIoOuUyYÜü";
        const MARKS: [char; 8] = ['\u{0300}', '\u{0301}', '\u{0302}', '\u{0303}', '\u{0306}', '\u{0309}', '\u{031B}', '\u{0323}'];

        assert_eq!(STARTERS.chars().count(), 148);
        let mut buf = String::with_capacity(8);
        let mut checked = 0_usize;
        for starter in STARTERS.chars() {
            for mark in MARKS {
                // Skip non-Vietnamese/non-CP1258 Latin precomposed targets (e.g. `ĕ`, `ĭ`, `ŏ`, `ŭ`, `ŷ`).
                if matches!((starter, mark), ('e' | 'E' | 'i' | 'I' | 'o' | 'O' | 'u' | 'U', '\u{0306}') | ('y' | 'Y', '\u{0302}')) {
                    continue;
                }
                buf.clear();
                buf.push(starter);
                buf.push(mark);
                let oracle: String = buf.nfc().collect();
                assert_eq!(compose_vietnamese_nfc(&buf).as_ref(), oracle, "partially decomposed starter={starter:?} mark={mark:?}");
                checked += 1;
            }
        }
        assert!(checked > 1100);

        assert_eq!(compose_vietnamese_nfc("ỏ\u{031B}").as_ref(), "ở");
        assert_eq!(compose_vietnamese_nfc("ủ\u{031B}").as_ref(), "ử");
        assert_eq!(compose_vietnamese_nfc("Ỏ\u{031B}").as_ref(), "Ở");
        assert_eq!(compose_vietnamese_nfc("Ủ\u{031B}").as_ref(), "Ử");
        assert_eq!(compose_vietnamese_nfc("ọ\u{031B}").as_ref(), "ợ");
        assert_eq!(compose_vietnamese_nfc("ụ\u{031B}").as_ref(), "ự");
        assert_eq!(compose_vietnamese_nfc("á\u{0323}").as_ref(), "ạ\u{0301}");
        assert_eq!(compose_vietnamese_nfc("à\u{0302}").as_ref(), "à\u{0302}");
        assert_eq!(compose_vietnamese_nfc("Ü\u{0301}").as_ref(), "Ǘ");
        assert_eq!(compose_vietnamese_nfc("Ü\u{0323}").as_ref(), "Ụ\u{0308}");
    }

    /// Every combining mark the normalizer can bucket, for the compose/decompose symmetry sweep.
    const ALL_MARKS: [char; 12] = [
        '\u{0300}', '\u{0301}', '\u{0302}', '\u{0303}', '\u{0306}', '\u{0308}', '\u{0309}', '\u{030A}', '\u{030C}', '\u{031B}', '\u{0323}',
        '\u{0327}',
    ];

    /// The eight Vietnamese / Windows-1258 combining marks, for the Unicode oracle sweep.
    const VIETNAMESE_MARKS: [char; 8] = ['\u{0300}', '\u{0301}', '\u{0302}', '\u{0303}', '\u{0306}', '\u{0309}', '\u{031B}', '\u{0323}'];

    /// Every `(base, mark, composed)` triple a compose path can produce, found by scanning all
    /// scalar values as bases, so no compose pair can hide from the sweeps below.
    fn compose_pairs() -> Vec<(char, char, char)> {
        let mut pairs = Vec::new();
        for value in 0..=0x10FFFF_u32 {
            let Some(base) = char::from_u32(value) else { continue };
            for mark in ALL_MARKS {
                if let Some(composed) = compose_cp1258_pair(base, mark) {
                    pairs.push((base, mark, composed));
                }
            }
        }
        pairs
    }

    #[test]
    fn every_compose_output_has_a_decompose_inverse() {
        let pairs = compose_pairs();
        assert!(pairs.len() > 200, "sweep found only {} compose pairs", pairs.len());
        for (base, mark, composed) in pairs {
            let (decomposed_base, decomposed_mark) = decompose_one_step(composed)
                .unwrap_or_else(|| panic!("no decompose entry for {composed:?} (U+{:04X} = {base:?} + {mark:?})", composed as u32));
            assert_eq!(
                compose_cp1258_pair(decomposed_base, decomposed_mark),
                Some(composed),
                "decompose({composed:?}) = ({decomposed_base:?}, {decomposed_mark:?}) must recompose"
            );
            // The normalizer drops a mark with no CCC bucket, so every emitted mark needs one,
            // and it unrolls at most two decompose steps on the starter.
            let mut current = composed;
            let mut depth = 0;
            while let Some((next, emitted)) = decompose_one_step(current) {
                assert!(ccc_bucket(emitted).is_some(), "mark {emitted:?} from {composed:?} has no CCC bucket");
                current = next;
                depth += 1;
            }
            assert!(depth <= 2, "{composed:?} needs {depth} decompose steps");
        }
    }

    #[test]
    fn every_compose_output_with_every_mark_matches_unicode_oracle() {
        let mut outputs = std::collections::BTreeSet::new();
        for (_, _, composed) in compose_pairs() {
            outputs.insert(composed);
        }

        let mut buf = String::with_capacity(8);
        let mut checked = 0_usize;
        for composed in outputs {
            for mark in VIETNAMESE_MARKS {
                buf.clear();
                buf.push(composed);
                buf.push(mark);
                let oracle: String = buf.nfc().collect();
                assert_eq!(compose_vietnamese_nfc(&buf).as_ref(), oracle, "composed={composed:?} mark={mark:?}");
                checked += 1;
            }
        }
        assert!(checked > 1800, "swept only {checked} pairs");

        // A low-CCC mark must reorder under the inner marks of the starter and recompose.
        assert_eq!(compose_vietnamese_nfc("\u{1E30}\u{0323}").as_ref(), "\u{1E32}\u{0301}");
        assert_eq!(compose_vietnamese_nfc("\u{01D7}\u{0323}").as_ref(), "\u{1EE4}\u{0308}\u{0301}");
        assert_eq!(compose_vietnamese_nfc("\u{1E7C}\u{0323}").as_ref(), "\u{1E7E}\u{0303}");
    }
}
