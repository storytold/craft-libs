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
