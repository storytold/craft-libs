use super::{BARE_NAMES, NAMED, REFERENCE_READS, decode_entity, decode_entity_text, escape, escape_dq, named, reference, unescape, unescape_attr};

#[test]
fn escapes_the_five() {
    assert_eq!(escape(r#"<a href="x">Tom & 'Jerry'</a>"#), "&lt;a href=&quot;x&quot;&gt;Tom &amp; &#39;Jerry&#39;&lt;/a&gt;");
    assert_eq!(escape_dq(r#"<a href="x">Tom & 'Jerry'</a>"#), "&lt;a href=&quot;x&quot;&gt;Tom &amp; 'Jerry'&lt;/a&gt;");
    assert_eq!(escape("plain ünïcode"), "plain ünïcode");
    assert_eq!(escape(""), "");
}

#[test]
fn bare_names_are_sorted_and_known() {
    assert_eq!(BARE_NAMES.len(), 106);
    assert!(BARE_NAMES.windows(2).all(|w| w[0] < w[1]));
    assert!(BARE_NAMES.iter().all(|n| (2..=6).contains(&n.len()) && named(n).is_some()));
}

#[test]
fn all_standard_names_decode_to_their_code_points() {
    assert_eq!(NAMED.len(), 2125);
    assert!(NAMED.windows(2).all(|w| w[0].0 < w[1].0));
    // The expected FNV-1a checksum comes from https://html.spec.whatwg.org/entities.json.
    // In ASCII name order, hash each name and a zero byte, the two little-endian u32
    // code points (second zero when absent), then 1 if the bare name exists and 0 otherwise.
    let mut checksum = 0xcbf2_9ce4_8422_2325u64;
    for &(name, first, second) in NAMED {
        let expected: String = std::iter::once(first).chain(second).collect();
        assert_eq!(unescape(&format!("&{name};")), expected, "{name}");
        assert_eq!(unescape_attr(&format!("&{name};")), expected, "{name}");
        let code_points = u32::from(first).to_le_bytes().into_iter().chain(second.map_or(0, u32::from).to_le_bytes());
        let bare = u8::from(BARE_NAMES.binary_search(&name).is_ok());
        for byte in name.bytes().chain([0]).chain(code_points).chain([bare]) {
            checksum = (checksum ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3);
        }
    }
    assert_eq!(checksum, 0xf571_7828_f017_622a);
}

#[test]
fn named_references() {
    assert_eq!(unescape("&lt;b&gt; &amp; &quot;x&quot; &apos;y&apos;"), "<b> & \"x\" 'y'");
    assert_eq!(unescape("a&nbsp;b"), "a\u{a0}b");
    assert_eq!(unescape("&copy; &reg; &trade; &hellip; &mdash; &ndash;"), "© ® ™ … — –");
    assert_eq!(unescape("&lsquo;a&rsquo; &ldquo;b&rdquo; &euro;5"), "‘a’ “b” €5");
    assert_eq!(unescape("caf&eacute; na&iuml;ve &Uuml;ber &szlig; &yuml;"), "café naïve Über ß ÿ");
    assert_eq!(unescape("&alpha;&beta;&Omega;&sigmaf; &rarr; &le; &ne;"), "αβΩς → ≤ ≠");
    assert_eq!(unescape("&zwnj;&brvbar;&ETH;&thorn;&Alpha;&omicron;&cross;&check;&diams;"), "\u{200c}¦Ðþ\u{391}ο✗✓♦");
    assert_eq!(unescape("&frac13;&there4;&hArr;&loz;"), "⅓∴⇔◊");
}

#[test]
fn longer_and_two_character_names_decode_without_truncation() {
    assert_eq!(unescape("&lsaquo;&OElig;&rsaquo;&CounterClockwiseContourIntegral;"), "‹Œ›∳");
    assert_eq!(unescape("&NotEqualTilde;&fjlig;"), "\u{2242}\u{338}fj");
    assert_eq!(unescape_attr("&NotEqualTilde;=&fjlig;"), "\u{2242}\u{338}=fj");
    assert_eq!(decode_entity_text("NotEqualTilde").as_deref(), Some("\u{2242}\u{338}"));
    assert_eq!(decode_entity("NotEqualTilde"), None);
    assert_eq!(reference("NotEqualTilde;", false), None);
    assert_eq!(unescape("&APOS;&CENT;&EURO;&NBSP;&POUND;&YEN;"), "'¢€\u{a0}£¥");
}

#[test]
fn names_are_case_sensitive() {
    assert_eq!(unescape("&Eacute;&eacute;"), "Éé");
    assert_eq!(unescape("&EACUTE;"), "&EACUTE;");
    assert_eq!(unescape("&AMP;&LT;"), "&<");
}

#[test]
fn numeric_references() {
    assert_eq!(unescape("&#233;&#xE9;&#Xe9;"), "ééé");
    assert_eq!(unescape("&#128512;"), "😀");
    assert_eq!(unescape("&#x1F600;"), "😀");
    // Without the semicolon.
    assert_eq!(unescape("&#65 &#x42."), "A B.");
    // Windows-1252 for the C1 range.
    assert_eq!(unescape("&#147;hi&#148; &#128; &#x99;"), "“hi” € ™");
}

#[test]
fn bad_numbers_become_the_replacement_character() {
    assert_eq!(unescape("&#0;"), "\u{fffd}");
    assert_eq!(unescape("&#xD800;"), "\u{fffd}");
    assert_eq!(unescape("&#x110000;"), "\u{fffd}");
    assert_eq!(unescape("&#99999999999999999999999999;"), "\u{fffd}");
    assert_eq!(unescape("&#xFFFFFFFFFFFFFFFFFFFF;"), "\u{fffd}");
}

#[test]
fn invalid_references_are_left_alone() {
    for s in ["&", "&&", "& ", "&;", "&#;", "&#x;", "&#xZZ;", "&bogus;", "AT&T", "a & b", "x&y=z", "&#", "&#x", "&eacut", "ünï&", "&Alpha", "&hellip"]
    {
        assert_eq!(unescape(s), s, "{s}");
        assert_eq!(unescape_attr(s), s, "{s}");
    }
}

#[test]
fn legacy_names_work_without_a_semicolon() {
    assert_eq!(unescape("a &lt b &gt c"), "a < b > c");
    assert_eq!(unescape("x&nbsp"), "x\u{a0}");
    assert_eq!(unescape("&amp"), "&");
    assert_eq!(unescape("&copy 2024 caf&eacute!"), "© 2024 café!");
    // The longest name wins: `&notin;` is one reference; `&yenx;` is `&yen` and `x;`.
    assert_eq!(unescape("&notin; &yenx;"), "∉ ¥x;");
    assert_eq!(unescape("&notin &shy &brvbar"), "¬in \u{ad} ¦");
    assert_eq!(unescape_attr("&notin &shy &brvbar"), "&notin \u{ad} ¦");
    // In text even inside a word, as browsers read it.
    assert_eq!(unescape("&amplify ?a=1&amp=2"), "&lify ?a=1&=2");
}

#[test]
fn in_an_attribute_a_bare_name_before_a_letter_digit_or_equals_is_text() {
    assert_eq!(unescape_attr("?a=1&amp=2&lt=3&copy=4&reg1"), "?a=1&amp=2&lt=3&copy=4&reg1");
    assert_eq!(unescape_attr("&amplify"), "&amplify");
    assert_eq!(unescape_attr("?a=1&amp;b=2"), "?a=1&b=2");
    assert_eq!(unescape_attr("a &lt b&copy"), "a < b©");
    // Numeric references need no `;` anywhere.
    assert_eq!(unescape_attr("&#65=1"), "A=1");
}

#[test]
fn an_entity_body_decodes_whole_or_not_at_all() {
    assert_eq!(decode_entity("amp"), Some('&'));
    assert_eq!(decode_entity("#38"), Some('&'));
    assert_eq!(decode_entity("#x26"), Some('&'));
    assert_eq!(decode_entity("#150"), Some('–'));
    for none in ["", "#", "#x", "#38x", "#3 8", "bogus", "amp;"] {
        assert_eq!(decode_entity(none), None, "{none}");
    }
    assert_eq!(reference("amp;rest", false), Some(('&', 4)));
    assert_eq!(reference("#x41;", true), Some(('A', 5)));
}

#[test]
fn a_long_run_of_ampersands_is_quick() {
    let s = "&".repeat(200_000);
    assert_eq!(unescape(&s), s);
    let s = "&#".repeat(100_000);
    assert_eq!(unescape(&s), s);
    let s = "&aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".repeat(20_000);
    assert_eq!(unescape(&s), s);
}

#[test]
fn a_run_of_references_is_read_in_linear_time() {
    // No `&` in these runs starts a reference, so a reader that scans past a reference's first
    // bytes reads the rest of the run again for every `&`.
    for unit in ["&#", "&#x", "&aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"] {
        for n in [1_000, 4_000] {
            let text = unit.repeat(n);
            REFERENCE_READS.with(|reads| reads.set(0));
            assert_eq!(unescape(&text), text);
            let reads = REFERENCE_READS.with(std::cell::Cell::get);
            assert!(reads <= 2 * text.len(), "{n} of {unit}: {reads} bytes read for {} bytes", text.len());
        }
    }
}

proptest::proptest! {
    #[test]
    fn unescape_undoes_escape(s in proptest::prelude::any::<String>()) {
        proptest::prop_assert_eq!(unescape(&escape(&s)), s.clone());
        proptest::prop_assert_eq!(unescape_attr(&escape_dq(&s)), s);
    }

    #[test]
    fn unescape_never_panics(s in "[&#xX0-9a-zA-Z;= é]{0,60}") {
        let _ = unescape(&s);
        let _ = unescape_attr(&s);
    }
}
