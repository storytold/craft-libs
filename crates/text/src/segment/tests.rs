use super::*;
use craft_ui::testing::trial;

fn opts(kinsoku: Kinsoku) -> Options {
    Options { kinsoku, ..Options::default() }
}

/// Byte offsets of the breaks before the end of the text.
fn offsets(text: &str, options: &Options) -> Vec<usize> {
    line_breaks(text, options).iter().map(|b| b.offset).filter(|&o| o < text.len()).collect()
}

/// The text from each break before the end to the next break.
fn pieces(text: &str, options: &Options) -> Vec<String> {
    let mut from = 0;
    let mut out = Vec::new();
    for b in line_breaks(text, options) {
        out.push(text.get(from..b.offset).unwrap_or_default().to_string());
        from = b.offset;
    }
    out
}

/// The character each line after the first could start with.
fn starts(text: &str, options: &Options) -> Vec<char> {
    offsets(text, options).iter().filter_map(|&o| text.get(o..).and_then(|t| t.chars().next())).collect()
}

/// あカッ breaks before ッ with Soft and None (a small kana may start a line) and not with Hard; a
/// full stop never starts a line, Soft or not.
#[trial]
fn feature_config_kinsoku_mode_decides_whether_a_small_kana_may_start_a_line() {
    assert_eq!(starts("あカッ", &opts(Kinsoku::Hard)), ['カ']);
    assert_eq!(starts("あカッ", &opts(Kinsoku::Soft)), ['カ', 'ッ']);
    assert_eq!(starts("あカッ", &opts(Kinsoku::None)), ['カ', 'ッ']);
    assert_eq!(starts("あカ。", &opts(Kinsoku::Soft)), ['カ']);
    assert_eq!(starts("あカ。", &opts(Kinsoku::None)), ['カ', '。']);
}

/// The East Asian breaks that None and Soft add to UAX #14 never split a cluster: not after a
/// joiner, not before a combining mark or variation selector.
#[trial]
fn feature_config_no_kinsoku_mode_breaks_inside_a_cluster() {
    for k in [Kinsoku::None, Kinsoku::Soft, Kinsoku::Hard] {
        let o = opts(k);
        assert_eq!(pieces("日本\u{200D}語", &o), ["日", "本\u{200D}語"], "{k:?}");
        assert_eq!(pieces("あカ\u{200D}ッ", &o), ["あ", "カ\u{200D}ッ"], "{k:?}");
        assert_eq!(pieces("葛\u{E0100}城", &o), ["葛\u{E0100}", "城"], "{k:?}");
        assert_eq!(pieces("字\u{3099}\u{FE00}字", &o), ["字\u{3099}\u{FE00}", "字"], "{k:?}");
    }
}

/// Indic and related Brahmic text may break between orthographic syllables, never inside a
/// grapheme cluster.
#[trial]
fn feature_config_indic_breaks_between_aksharas_across_scripts() {
    let samples = [
        ("Devanagari", "नमस्ते"),
        ("Gujarati", "ગુજરાતી"),
        ("Bengali", "বাংলা"),
        ("Gurmukhi", "ਪੰਜਾਬੀ"),
        ("Tamil", "தமிழ்"),
        ("Telugu", "తెలుగు"),
        ("Odia", "ଓଡ଼ିଆ"),
        ("Kannada", "ಕನ್ನಡ"),
        ("Malayalam", "മലയാളം"),
        ("Sinhala", "සිංහල"),
        ("Brahmi", "\u{11013}\u{11014}"),
        ("Nag Mundari", "\u{1E4D0}\u{1E4D1}"),
    ];
    for (script, text) in samples {
        let breaks = offsets(text, &Options::default());
        assert!(!breaks.is_empty(), "{script} should have opportunities between aksharas");
        assert!(
            breaks.iter().all(|offset| text.grapheme_indices(true).any(|(at, _)| at == *offset)),
            "{script} breaks must remain on grapheme boundaries"
        );
    }

    assert_eq!(offsets("ಕನ್ನಡ", &Options::default()), [3, 12], "Kannada conjunct stays whole");
    assert!(offsets("ශ්‍රී", &Options::default()).is_empty(), "Sinhala conjunct stays whole");
    assert_eq!(offsets("क्\u{200D}षम", &Options::default()), [12], "Devanagari conjunct stays whole");
    assert!(!offsets("अ\u{200D}आ", &Options::default()).contains(&6), "no break immediately after ZWJ");
    assert_eq!(offsets("काअ", &Options::default()), [6], "vowel-mark boundaries remain available");
    assert!(offsets("క్日本", &Options::default()).contains(&6), "a virama must not suppress a break into another script");
}

/// Script ranges that are not Indic must not introduce breaks, especially inside dictionary
/// controlled Myanmar runs.
#[trial]
fn feature_config_indic_does_not_segment_unrelated_alphabetic_scripts() {
    let myanmar = "\u{A9E0}\u{A9E1}";
    #[cfg(feature = "burmese")]
    assert_eq!(
        offsets(myanmar, &Options::default()),
        super::complex::word_breaks(myanmar, super::complex::MODEL),
        "Myanmar breaks come from the enabled dictionary model"
    );
    #[cfg(not(feature = "burmese"))]
    assert!(offsets(myanmar, &Options::default()).is_empty(), "Myanmar stays dictionary-controlled");
    #[cfg(all(feature = "burmese", feature = "lstm"))]
    {
        let text = "မြန်မာဘာသာစကား";
        let breaks = offsets(text, &Options::default());
        assert!(
            breaks.contains(&12),
            "the word model's break after Burmese ASAT must be preserved; got {breaks:?}, model {:?}, graphemes {:?}",
            super::complex::word_breaks(text, super::complex::MODEL),
            text.grapheme_indices(true).map(|(at, _)| at).collect::<Vec<_>>()
        );
    }

    for (script, text) in [
        ("Cherokee", "\u{AB70}\u{AB71}"),
        ("Latin Extended-E", "\u{AB30}\u{AB31}"),
        ("Ethiopic Extended-A", "\u{AB01}\u{AB02}"),
        ("Wancho", "\u{1E2C0}\u{1E2C1}"),
    ] {
        assert!(offsets(text, &Options::default()).is_empty(), "{script}");
    }
}

/// WHY: Baseline sanity check. Single-byte ASCII strings must exhibit identical 1-byte stepping behavior.
/// DANGER: Naive underflow on cursor 0 or overflow on cursor text.len() causes panic in unchecked dec/inc.
/// CONTRACT:
/// - prev_grapheme_offset(text, 0) == 0
/// - next_grapheme_offset(text, text.len()) == text.len()
/// - For all 0 < i <= len: prev_grapheme_offset(text, i) == i - 1
/// - For all 0 <= i < len: next_grapheme_offset(text, i) == i + 1
#[trial]
fn grapheme_offsets_empty_and_ascii() {
    assert_eq!(prev_grapheme_offset("", 0), 0);
    assert_eq!(next_grapheme_offset("", 0), 0);

    let text = "hello";
    // Moving backwards from any offset
    assert_eq!(prev_grapheme_offset(text, 0), 0);
    assert_eq!(prev_grapheme_offset(text, 1), 0);
    assert_eq!(prev_grapheme_offset(text, 2), 1);
    assert_eq!(prev_grapheme_offset(text, 3), 2);
    assert_eq!(prev_grapheme_offset(text, 4), 3);
    assert_eq!(prev_grapheme_offset(text, 5), 4);

    // Moving forwards from any offset
    assert_eq!(next_grapheme_offset(text, 0), 1);
    assert_eq!(next_grapheme_offset(text, 1), 2);
    assert_eq!(next_grapheme_offset(text, 2), 3);
    assert_eq!(next_grapheme_offset(text, 3), 4);
    assert_eq!(next_grapheme_offset(text, 4), 5);
    assert_eq!(next_grapheme_offset(text, 5), 5);
}

/// WHY: Precomposed Vietnamese text (NFC) contains multibyte codepoints (e.g. 'ệ' = U+1EC7, 3 bytes).
/// DANGER: Naive byte stepping splits a 3-byte sequence into invalid UTF-8 chunks, panicking downstream code.
/// CONTRACT: Cursor leaps across the entire 3-byte glyph in a single step (range 2..5).
#[trial]
fn grapheme_offsets_vietnamese_nfc() {
    // NFC string: 'v' (1B, 0..1), 'i' (1B, 1..2), 'ệ' (3B, 2..5), 'n' (1B, 5..6)
    let nfc = "viện";
    assert_eq!(nfc.len(), 6);
    assert_eq!(prev_grapheme_offset(nfc, 0), 0);
    assert_eq!(prev_grapheme_offset(nfc, 1), 0);
    assert_eq!(prev_grapheme_offset(nfc, 2), 1);
    assert_eq!(prev_grapheme_offset(nfc, 5), 2); // After 'ệ', backspace removes 'ệ' (range 2..5)
    assert_eq!(prev_grapheme_offset(nfc, 6), 5); // After 'n'

    assert_eq!(next_grapheme_offset(nfc, 0), 1);
    assert_eq!(next_grapheme_offset(nfc, 1), 2);
    assert_eq!(next_grapheme_offset(nfc, 2), 5); // Forward past 'ệ'
    assert_eq!(next_grapheme_offset(nfc, 5), 6); // Forward past 'n'
    assert_eq!(next_grapheme_offset(nfc, 6), 6);
}

/// WHY: Canonical decomposed Vietnamese (NFD) stacks multiple combining marks in Canonical Combining Class order:
///      Base vowel + ccc 220 (combining dot below `\u{0323}`) + ccc 230 (combining circumflex `\u{0302}`).
/// DANGER: Backspacing on 'e\u{0323}\u{0302}' with char-by-char deletion peels `\u{0302}`, leaving an invalid orphan tone.
/// CONTRACT:
/// - Backspacing from after the cluster (offset 7) returns cluster start (offset 2).
/// - Deleting from before the cluster (offset 2) returns cluster end (offset 7).
/// - Cursors landing inside the cluster (offsets 3 and 5) snap defensively to bounds (2 and 7).
#[trial]
fn grapheme_offsets_vietnamese_nfd_canonical_ordering() {
    // NFD string: 'v' (1B, 0..1), 'i' (1B, 1..2), 'e' (1B, 2..3)
    // + Combining Dot Below (2B, U+0323, ccc 220, 3..5)
    // + Combining Circumflex (2B, U+0302, ccc 230, 5..7)
    // + 'n' (1B, 7..8)
    let nfd = "vie\u{0323}\u{0302}n";
    assert_eq!(nfd.len(), 8);

    // Backward from cluster boundaries
    assert_eq!(prev_grapheme_offset(nfd, 0), 0);
    assert_eq!(prev_grapheme_offset(nfd, 1), 0);
    assert_eq!(prev_grapheme_offset(nfd, 2), 1);
    assert_eq!(prev_grapheme_offset(nfd, 7), 2); // Backspace removes the entire decomposed vowel cluster
    assert_eq!(prev_grapheme_offset(nfd, 8), 7);

    // Forward from cluster boundaries
    assert_eq!(next_grapheme_offset(nfd, 0), 1);
    assert_eq!(next_grapheme_offset(nfd, 1), 2);
    assert_eq!(next_grapheme_offset(nfd, 2), 7); // Delete removes the entire decomposed vowel cluster
    assert_eq!(next_grapheme_offset(nfd, 7), 8);
    assert_eq!(next_grapheme_offset(nfd, 8), 8);

    // Snap-to-boundary recovery for cursors landed inside the decomposed cluster:
    // Offset 3: between base 'e' and dot below '\u{0323}'
    assert_eq!(prev_grapheme_offset(nfd, 3), 2);
    assert_eq!(next_grapheme_offset(nfd, 3), 7);
    // Offset 5: between dot below '\u{0323}' and circumflex '\u{0302}'
    assert_eq!(prev_grapheme_offset(nfd, 5), 2);
    assert_eq!(next_grapheme_offset(nfd, 5), 7);
}

/// WHY: Verifies arbitrary combining mark sequences as specified in docs/vietnamese-text-reliability.md.
/// DANGER: Synthetic or unusual mark combinations must not disrupt extended grapheme cluster boundaries.
/// CONTRACT: In-cluster cursors (offsets 2, 4) snap to cluster start (1) and cluster end (6).
#[trial]
fn grapheme_offsets_synthetic_compound_cluster() {
    // Synthetic decomposed cluster: "vi\u{0323}\u{0302}n" (3 clusters: 'v' [0..1], 'i\u{0323}\u{0302}' [1..6], 'n' [6..7])
    let synth = "vi\u{0323}\u{0302}n";
    assert_eq!(synth.len(), 7);
    assert_eq!(prev_grapheme_offset(synth, 6), 1);
    assert_eq!(next_grapheme_offset(synth, 1), 6);
    assert_eq!(prev_grapheme_offset(synth, 2), 1);
    assert_eq!(next_grapheme_offset(synth, 2), 6);
    assert_eq!(prev_grapheme_offset(synth, 4), 1);
    assert_eq!(next_grapheme_offset(synth, 4), 6);
}

/// WHY: Core invariant of Tier 2: Backspace/Delete mutation must be isomorphic between NFC and NFD strings.
/// DANGER: Asymmetric deletion causes desynchronized document models and ghost undo history.
/// CONTRACT: Step-by-step backward deletion produces identical visual letters at every stage without leaving orphan marks.
#[trial]
fn grapheme_offsets_isomorphic_atomic_deletion() {
    let nfc = "viện";
    let nfd = "vie\u{0323}\u{0302}n";

    fn delete_backwards(text: &str) -> Vec<String> {
        let mut cur_text = text.to_string();
        let mut steps = Vec::new();
        while !cur_text.is_empty() {
            let cursor = cur_text.len();
            let prev = prev_grapheme_offset(&cur_text, cursor);
            cur_text.drain(prev..cursor);
            steps.push(cur_text.clone());
        }
        steps
    }

    let nfc_steps = delete_backwards(nfc);
    let nfd_steps = delete_backwards(nfd);

    assert_eq!(nfc_steps.len(), 4);
    assert_eq!(nfd_steps.len(), 4);

    // Step 1: removes 'n'
    assert_eq!(nfc_steps[0], "việ");
    assert_eq!(nfd_steps[0], "vie\u{0323}\u{0302}");

    // Step 2: removes the vowel letter atomically (never leaves orphan combining marks)
    assert_eq!(nfc_steps[1], "vi");
    assert_eq!(nfd_steps[1], "vi");

    // Step 3: removes 'i'
    assert_eq!(nfc_steps[2], "v");
    assert_eq!(nfd_steps[2], "v");

    // Step 4: removes 'v'
    assert_eq!(nfc_steps[3], "");
    assert_eq!(nfd_steps[3], "");
}

/// WHY: UAX #29 specifies that CRLF (\r\n) is a single indivisible grapheme cluster.
/// DANGER: Splitting \r and \n corrupts newline handling and text rendering.
/// CONTRACT: Cursor inside CRLF (between \r and \n) snaps to cluster start or end.
#[trial]
fn grapheme_offsets_crlf_and_newlines() {
    let text = "a\r\nb";
    assert_eq!(text.len(), 4);
    // CRLF is a single cluster: [1..3]
    assert_eq!(prev_grapheme_offset(text, 3), 1);
    assert_eq!(next_grapheme_offset(text, 1), 3);

    // Cursor inside CRLF (offset 2, between \r and \n) snaps to boundaries
    assert_eq!(prev_grapheme_offset(text, 2), 1);
    assert_eq!(next_grapheme_offset(text, 2), 3);
}

/// WHY: Extended grapheme clusters encompass emoji ZWJ sequences, skin-tone modifiers, and Regional Indicator flag pairs.
/// DANGER: Peeling a ZWJ modifier renders disjoint raw emojis or missing-glyph fallback boxes.
/// CONTRACT: Entire sequences remain atomic; any interior cursor snaps to the full sequence bounds.
#[trial]
fn grapheme_offsets_emoji_zwj_modifiers_and_flags() {
    // Emoji ZWJ family sequence
    let family = "👨\u{200D}👩\u{200D}👧\u{200D}👦";
    let len = family.len();
    assert_eq!(prev_grapheme_offset(family, len), 0);
    assert_eq!(next_grapheme_offset(family, 0), len);

    // Inside the ZWJ sequence, cursor snaps to cluster bounds
    for (offset, _) in family.char_indices().skip(1) {
        assert_eq!(prev_grapheme_offset(family, offset), 0);
        assert_eq!(next_grapheme_offset(family, offset), len);
    }

    // Flag (Regional Indicator pair)
    let flag = "🇻🇳";
    let flag_len = flag.len();
    assert_eq!(prev_grapheme_offset(flag, flag_len), 0);
    assert_eq!(next_grapheme_offset(flag, 0), flag_len);
    // Between regional indicators
    let mid = flag.chars().next().map_or(0, |c| c.len_utf8());
    assert_eq!(prev_grapheme_offset(flag, mid), 0);
    assert_eq!(next_grapheme_offset(flag, mid), flag_len);
}

/// WHY: Emoji with Fitzpatrick skin-tone modifier (e.g. U+1F44D + U+1F3FD) forms a single
///      extended grapheme cluster according to UAX #29 rules (\p{Extended_Pictographic} Extend*).
/// DANGER: Treating base emoji and modifier as separate clusters allows backspace to peel
///         off the skin tone, leaving an unstyled default yellow glyph.
/// CONTRACT:
/// - prev_grapheme_offset from end returns cluster start (0).
/// - next_grapheme_offset from start returns cluster end (8).
/// - Interior cursor (e.g. offset 4) snaps to 0 on prev and 8 on next.
/// - grapheme_bounds from any interior cursor returns (0, 8).
#[trial]
fn grapheme_navigation_through_skin_tone_modifier() {
    let text = "👍🏽"; // U+1F44D (4 bytes) + U+1F3FD (4 bytes) = 8 bytes
    assert_eq!(text.len(), 8);
    assert_eq!(prev_grapheme_offset(text, 8), 0);
    assert_eq!(next_grapheme_offset(text, 0), 8);
    assert_eq!(prev_grapheme_offset(text, 4), 0);
    assert_eq!(next_grapheme_offset(text, 4), 8);
    assert_eq!(grapheme_bounds(text, 4), (0, 8));
}

/// WHY: Exhaustive verification of memory safety and boundary invariants across mixed-script text.
/// DANGER: Untrusted documents or hostile user input must never trigger panics or invalid slices.
/// CONTRACT: Every returned offset is guaranteed to be a valid char boundary bounded within [0, text.len()].
#[trial]
fn grapheme_offsets_defensive_invariants_and_metamorphic_sweep() {
    let text = "vi\u{0323}\u{0302}n 🇻🇳 👍🏽 \r\n 漢字";
    let len = text.len();

    // Out-of-bounds cursors clamp safely without panicking
    assert!(prev_grapheme_offset(text, len + 100) <= len);
    assert_eq!(next_grapheme_offset(text, len + 100), len);

    // Non-char boundary cursors snap safely without panicking
    let multi_byte = "ệ"; // 3 bytes
    assert_eq!(prev_grapheme_offset(multi_byte, 1), 0);
    assert_eq!(prev_grapheme_offset(multi_byte, 2), 0);
    assert_eq!(next_grapheme_offset(multi_byte, 1), 3);
    assert_eq!(next_grapheme_offset(multi_byte, 2), 3);

    // Metamorphic sweep: verify invariants across all valid char boundaries
    for (offset, _) in text.char_indices().chain(std::iter::once((len, ' '))) {
        let prev = prev_grapheme_offset(text, offset);
        let next = next_grapheme_offset(text, offset);
        let (start, end) = grapheme_bounds(text, offset);

        assert!(prev <= offset, "prev ({prev}) must be <= offset ({offset})");
        assert!(next >= offset, "next ({next}) must be >= offset ({offset})");
        assert!(next <= len, "next ({next}) must be <= len ({len})");
        assert!(start <= offset, "start ({start}) must be <= offset ({offset})");
        assert!(offset <= end, "offset ({offset}) must be <= end ({end})");
        assert!(end <= len, "end ({end}) must be <= len ({len})");
        assert!(text.is_char_boundary(prev), "prev ({prev}) must be char boundary");
        assert!(text.is_char_boundary(next), "next ({next}) must be char boundary");
        assert!(text.is_char_boundary(start), "start ({start}) must be char boundary");
        assert!(text.is_char_boundary(end), "end ({end}) must be char boundary");
    }
}

/// WHY: Double-click word/character selection and block cursor rendering require the exact
///      enclosing extended grapheme cluster bounds (start, end) around a cursor position.
/// DANGER: Computing bounds naively via prev/next causes off-by-one errors when cursor is exactly
///         at cluster start (where prev moves to the preceding cluster).
/// CONTRACT:
/// - For empty text: returns (0, 0).
/// - For cursor inside or at start of cluster i: returns (s_i, e_i).
/// - For cursor at text.len(): returns bounds of the last cluster (or (0, 0) if empty).
/// - Invariant: 0 <= start <= cursor <= end <= text.len() holds for all valid cursors.
#[trial]
fn grapheme_offsets_bounds_enclosing_cluster() {
    assert_eq!(grapheme_bounds("", 0), (0, 0));
    assert_eq!(grapheme_bounds("", 5), (0, 0));

    let text = "hello";
    assert_eq!(grapheme_bounds(text, 0), (0, 1));
    assert_eq!(grapheme_bounds(text, 1), (1, 2));
    assert_eq!(grapheme_bounds(text, 2), (2, 3));
    assert_eq!(grapheme_bounds(text, 3), (3, 4));
    assert_eq!(grapheme_bounds(text, 4), (4, 5));
    assert_eq!(grapheme_bounds(text, 5), (4, 5));

    // Vietnamese NFD: 'v' (0..1), 'i' (1..2), 'e\u{0323}\u{0302}' (2..7), 'n' (7..8)
    let nfd = "vie\u{0323}\u{0302}n";
    assert_eq!(grapheme_bounds(nfd, 0), (0, 1));
    assert_eq!(grapheme_bounds(nfd, 1), (1, 2));
    assert_eq!(grapheme_bounds(nfd, 2), (2, 7));
    assert_eq!(grapheme_bounds(nfd, 3), (2, 7));
    assert_eq!(grapheme_bounds(nfd, 5), (2, 7));
    assert_eq!(grapheme_bounds(nfd, 6), (2, 7));
    assert_eq!(grapheme_bounds(nfd, 7), (7, 8));
    assert_eq!(grapheme_bounds(nfd, 8), (7, 8));

    // Emoji ZWJ sequence
    let family = "👨\u{200D}👩\u{200D}👧\u{200D}👦";
    let flen = family.len();
    for (offset, _) in family.char_indices() {
        assert_eq!(grapheme_bounds(family, offset), (0, flen));
    }
    assert_eq!(grapheme_bounds(family, flen), (0, flen));
}

/// Cluster starts of `text`, plus `text.len()`, ascending: `0` alone for empty text.
fn oracle_boundaries(text: &str) -> Vec<usize> {
    let mut bounds: Vec<usize> = text.grapheme_indices(true).map(|(offset, _)| offset).collect();
    bounds.push(text.len());
    bounds
}

/// Asserts that [`prev_grapheme_offset`], [`next_grapheme_offset`] and [`grapheme_bounds`] agree
/// with the reference segmenter on `text` at every byte index in `0..=len + 2`, and that `prev`
/// and `next` are inverses on every adjacent pair of cluster boundaries.
fn assert_navigation_matches_oracle(text: &str, label: &str) {
    let bounds = oracle_boundaries(text);
    assert_eq!(bounds[0], 0, "{label}: first boundary");
    assert_eq!(*bounds.last().unwrap(), text.len(), "{label}: last boundary");

    // Duality: every adjacent pair is reached by `next` forwards and `prev` backwards.
    for pair in bounds.windows(2) {
        let (left, right) = (pair[0], pair[1]);
        assert_eq!(next_grapheme_offset(text, left), right, "{label}: next({left})");
        assert_eq!(prev_grapheme_offset(text, right), left, "{label}: prev({right})");
    }
    // End points return themselves rather than running off either end.
    assert_eq!(prev_grapheme_offset(text, 0), 0, "{label}: prev(0)");
    assert_eq!(next_grapheme_offset(text, text.len()), text.len(), "{label}: next(len)");

    for offset in 0..=text.len() + 2 {
        // An offset inside a codepoint snaps back to that codepoint's start first.
        let mut snapped = offset.min(text.len());
        while !text.is_char_boundary(snapped) {
            snapped -= 1;
        }
        let before = *bounds.iter().rev().find(|&&b| b < snapped).unwrap_or(&0);
        let after = *bounds.iter().find(|&&b| b > snapped).unwrap_or(&text.len());
        // At a boundary the enclosing cluster is the one that starts there; at the end of the text
        // it is the last cluster, and inside a cluster it is the one around the cursor.
        let start = if bounds.contains(&snapped) && snapped < text.len() { snapped } else { before };
        // A byte index inside a codepoint is inside the cluster holding it, so `prev` there is that
        // cluster's start; everywhere else it is the preceding boundary.
        let inside_codepoint = offset <= text.len() && !text.is_char_boundary(offset);
        let prev = if inside_codepoint { start } else { before };

        let got_prev = prev_grapheme_offset(text, offset);
        let got_next = next_grapheme_offset(text, offset);
        assert_eq!(got_prev, prev, "{label}: prev({offset})");
        assert_eq!(got_next, after, "{label}: next({offset})");
        assert_eq!(grapheme_bounds(text, offset), (start, after), "{label}: bounds({offset})");
        assert!(text.is_char_boundary(got_prev), "{label}: prev({offset}) not a boundary");
        assert!(text.is_char_boundary(got_next), "{label}: next({offset}) not a boundary");
    }
}

/// Why: UAX #29 is a closed specification, so navigation must agree with an independent
/// implementation at *every* byte index, not only at well-formed char boundaries and not only on
/// hand-picked samples. Comparing against `UnicodeSegmentation::grapheme_indices` catches a model
/// that segments `&text[offset..]` (losing left context) or that steps by `char` on an ASCII
/// shortcut. DANGER: hostile or damaged documents hand editors arbitrary `usize`s: any offset in
/// `0..=len + 2`, including bytes inside a UTF-8 codepoint and offsets past the end, must clamp
/// instead of slicing. CONTRACT, with `snapped` the char boundary at or before `offset.min(len)`:
/// - `prev` is the preceding cluster boundary, except inside a codepoint, where it is the start of
///   the enclosing cluster (the same cluster `next` and `grapheme_bounds` report),
/// - `next` is the least cluster boundary above `snapped` (len at the end),
/// - `grapheme_bounds` is `(snapped, next)` at a boundary before the end, `(prev, next)`
///   everywhere else (inside a cluster, at `0` of an empty text, or at the end),
/// - `next(left)` and `prev(right)` are inverses on every adjacent boundary pair.
#[trial]
fn uax29_exhaustive_boundary_oracle_across_all_byte_offsets() {
    let samples = [
        // Empty and single ASCII: the two endpoints of the domain.
        ("", ""),
        ("a", ""),
        // GB3: CRLF is one cluster although both bytes are ASCII.
        ("a\r\nb\r\n", "CRLF inside text"),
        ("\r\n", "CRLF alone"),
        // GB9: Vietnamese NFD `ệ` = e + dot below + circumflex, five bytes in one cluster.
        ("vie\u{0323}\u{0302}n", "NFD Vietnamese"),
        // GB1/GB9: a mark with no base before it is its own cluster and must not join `a`.
        ("\u{0301}a", "orphan leading mark"),
        // GB12/GB13: six regional indicators pair up by parity into three flags.
        ("\u{1F1FB}\u{1F1F3}\u{1F1FA}\u{1F1F8}\u{1F1EF}\u{1F1F5}", "three flags"),
        // GB11: one 25-byte ZWJ family, then its own `!`.
        ("👨\u{200D}👩\u{200D}👧\u{200D}👦!", "ZWJ family"),
        // Emoji keycap: `1` + VS16 + enclosing keycap, then `a`.
        ("1\u{FE0F}\u{20E3}a", "keycap"),
    ];
    for (text, label) in samples {
        assert_navigation_matches_oracle(text, label);
    }

    // The rules above, spelled out so a future rewrite of the sample list cannot drop them silently.

    // Why: GB3 — between the CR and the LF is not a boundary, and one `next` spans both.
    let crlf = "a\r\nb";
    assert_eq!(next_grapheme_offset(crlf, 1), 3);
    assert_eq!(prev_grapheme_offset(crlf, 3), 1);
    assert_eq!(grapheme_bounds(crlf, 2), (1, 3));

    // Why: GB12/GB13 — flags are pairs by parity, so offset 4 (between the two indicators of the
    // first flag) is inside `🇻🇳`, while offsets 8 and 16 are real boundaries between flags.
    let flags = "\u{1F1FB}\u{1F1F3}\u{1F1FA}\u{1F1F8}\u{1F1EF}\u{1F1F5}";
    assert_eq!(flags.len(), 24);
    assert_eq!(next_grapheme_offset(flags, 0), 8);
    assert_eq!(grapheme_bounds(flags, 4), (0, 8));
    assert_eq!(grapheme_bounds(flags, 8), (8, 16));
    assert_eq!(grapheme_bounds(flags, 20), (16, 24));
    assert_eq!(prev_grapheme_offset(flags, 24), 16);

    // Why: GB1/GB9 — the leading mark is its own cluster; it must not merge forwards into `a`.
    assert_eq!(grapheme_bounds("\u{0301}a", 0), (0, 2));
    assert_eq!(grapheme_bounds("\u{0301}a", 2), (2, 3));

    // Why: GB9 — the whole NFD `ệ` (five bytes) is atomic, including cursors inside its marks.
    let nfd = "vie\u{0323}\u{0302}n";
    for offset in 2..7 {
        assert_eq!(grapheme_bounds(nfd, offset), (2, 7), "NFD offset {offset}");
    }

    // Why: a byte index inside a multi-byte codepoint is not a char boundary; navigation clamps to
    // the containing cluster instead of slicing `'ệ'` apart, and `prev` does not skip that cluster.
    let nfc = "viện";
    assert_eq!(next_grapheme_offset(nfc, 3), 5);
    assert_eq!(prev_grapheme_offset(nfc, 3), 2);
    assert_eq!(grapheme_bounds(nfc, 3), (2, 5));
}
