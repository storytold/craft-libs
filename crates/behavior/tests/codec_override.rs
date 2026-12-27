//! An opt-in primary numeric grammar never falls through to expression, relative or fallback parsing.

use craft_behavior::{Codec, NotAValue, NumberCodec, ParseNote, Reader};

#[test]
fn default_draft_filter_keeps_character_and_limit_semantics() {
    use craft_behavior::{EditRun, TypingRun};
    let codec = NumberCodec::default().numeric_only();
    for (text, expected, dropped) in [("a1234", "123", true), ("1234", "123", false), ("١٢", "١٢", false)] {
        let typing = TypingRun::new(&codec).limit(3);
        let mut run = EditRun::new(None);
        let (_, actual_dropped) = typing.edit(&mut run, &None, text);
        assert_eq!(run.draft.as_deref(), Some(expected));
        assert_eq!(actual_dropped, dropped, "only the character filter reports dropped input, not the length limit");
    }
}

#[test]
fn a_reference_codec_forwards_its_formatted_draft_filter() {
    use craft_behavior::{EditRun, Ended, Typed, TypingRun};
    struct Formatted;
    impl Codec for Formatted {
        type Value = String;
        fn format(&self, value: &String) -> String {
            value.clone()
        }
        fn parse(&self, text: &str, _: &String) -> Result<String, NotAValue> {
            Ok(text.to_owned())
        }
        fn filter(&self, c: char) -> bool {
            c.is_ascii_digit()
        }
        fn filter_draft(&self, text: &str) -> String {
            text.to_owned()
        }
    }
    let codec = Formatted;
    let typing = TypingRun::new(&codec);
    let mut run = EditRun::new("1 m2".to_owned());
    assert_eq!(typing.edit(&mut run, &"1 m2".to_owned(), "13 m2"), (Typed::Draft, false));
    assert!(!typing.codec().filter('m'), "the insertion alphabet remains separate from formatted draft text");
    assert_eq!(typing.commit(&mut run), Ended::Commit("13 m2".to_owned()));
}

fn absolute(text: &str) -> Option<f64> {
    text.parse().ok()
}

#[test]
fn codec_override_reads_complete_trimmed_values_absolutely() {
    let codec = NumberCodec::default().parse_with(|text| {
        assert_eq!(text, text.trim());
        absolute(text)
    });
    assert_eq!(codec.parse("  +12  ", &Some(50.0)), Ok(Some(12.0)));
    assert_eq!(codec.parse("-12", &Some(50.0)), Ok(Some(-12.0)));
    assert_eq!(codec.parse("  ", &Some(50.0)), Ok(None), "the existing empty-value convention stays intact");
    assert_eq!(codec.parse_tagged("12", &Some(50.0)), Ok((Some(12.0), ParseNote::default())));
    for text in ["1+2", "*2", "1.2.3", "12 widgets", "1 2", "1,2.3"] {
        assert_eq!(codec.parse(text, &Some(50.0)), Err(NotAValue), "reject the entire input {text:?}");
    }
}

#[test]
fn codec_override_rejection_never_falls_through_to_other_readers() {
    let codec = NumberCodec::new(Reader::new().unit("widgets", 2.0), 2).or_parse(|_| Some(999.0)).zoom_typing().parse_with(absolute);
    for text in ["1+2", "8/4", "2 widgets", "Auto", "1.2.3"] {
        assert_eq!(codec.parse(text, &Some(50.0)), Err(NotAValue), "no secondary reader may accept {text:?}");
    }
    assert_eq!(codec.parse("+12", &Some(50.0)), Ok(Some(12.0)));
    // Setter order does not silently replace the authoritative reader with the fallback reader.
    let codec = NumberCodec::default().parse_with(absolute).or_parse(|_| Some(999.0));
    assert_eq!(codec.parse("Auto", &None), Err(NotAValue));
}

#[test]
fn codec_override_rejects_nonfinite_callback_results() {
    let codec = NumberCodec::default().parse_with(absolute);
    for text in ["NaN", "inf", "-inf", "1e9999"] {
        assert_eq!(codec.parse(text, &None), Err(NotAValue), "non-finite {text:?}");
    }
    for value in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        let codec = NumberCodec::default().parse_with(move |_| Some(value));
        assert_eq!(codec.parse("anything", &None), Err(NotAValue));
    }
}

#[test]
fn codec_override_preserves_formatting_filter_equality_and_all_default_grammars() {
    let original = NumberCodec::new(Reader::new().decimal(','), 2).fixed().zoom_typing();
    let custom = original.clone().parse_with(absolute);
    assert_eq!(original.format(&Some(12.5)), custom.format(&Some(12.5)));
    assert_eq!(custom.format(&Some(12.5)), "12,50");
    for c in ['1', ',', '/', '+', '-', '*', 'w'] {
        assert_eq!(original.filter(c), custom.filter(c), "filter {c}");
    }
    assert_eq!(custom, custom.clone());
    assert_ne!(original, custom);
    let default = NumberCodec::default();
    assert_eq!(default.parse("+12", &Some(50.0)), Ok(Some(62.0)));
    assert_eq!(default.parse("1+2", &Some(50.0)), Ok(Some(3.0)));
    assert_eq!(default.clone().or_parse(|text| (text == "Auto").then_some(99.0)).parse("Auto", &None), Ok(Some(99.0)));
    assert_eq!(default.zoom_typing().parse("8/4", &None), Ok(Some(200.0)));
}

#[test]
fn strict_numeric_insertions_keep_locale_digits_but_leave_direct_parsing_unchanged() {
    for decimal in ['.', ',', '٫'] {
        let original = NumberCodec::new(Reader::new().decimal(decimal).unit("widgets", 2.0), 4);
        let strict = original.clone().numeric_only();
        for c in "0123456789٠١٢٣٤٥٦٧٨٩۰۱۲۳۴۵۶۷۸۹०१२३४५६७८९０１２３４５６７８９-".chars().chain([decimal])
        {
            assert!(strict.filter(c), "supported numeric character {c}");
        }
        for c in "eEabc+/ *()%".chars().chain(['.', ',', '٫'].into_iter().filter(|c| *c != decimal)) {
            assert!(!strict.filter(c), "not a strict numeric character {c}");
        }
        assert_eq!("1e3".chars().filter(|c| strict.filter(*c)).collect::<String>(), "13");
        assert!(original.filter('e'), "the default grammar is untouched");
        for text in ["1e3", "1+2", "2 widgets"] {
            assert_eq!(strict.parse(text, &None), original.parse(text, &None), "filtering must not alter direct parsing");
        }
        assert_ne!(strict, original);
        assert_eq!(strict, strict.clone());
    }
}

#[test]
fn filtered_decimal_reads_the_locale_separator_without_expressions_or_units() {
    let comma = NumberCodec::new(Reader::new().decimal(',').unit("%", 0.01), 3).filtered_decimal();
    for (text, want) in [(" a7% ", 7.0), ("-1,5%", -1.5), ("33.6", 336.0), ("1e2", 12.0), ("1+2", 12.0), ("+7", 7.0), ("٤7", 7.0)] {
        assert_eq!(comma.parse(text, &Some(50.0)), Ok(Some(want)), "{text:?}");
    }
    assert_eq!(comma.format(&Some(12.5)), "12,5");
    assert!(comma.filter('a'));
    let point = NumberCodec::default().filtered_decimal();
    assert_eq!(point.parse("33.6", &None), Ok(Some(33.6)));
    assert_eq!(point.parse("33,6", &None), Ok(Some(336.0)));
    assert_eq!(NumberCodec::default().parse("1+2", &None), Ok(Some(3.0)));
}

#[test]
fn filtered_decimal_rejects_missing_digits_and_malformed_or_infinite_results() {
    let codec = NumberCodec::default().or_parse(|_| Some(5.0)).filtered_decimal();
    assert_eq!(codec.parse("  ", &None), Ok(None));
    for text in ["abc", ".", "-", "-1-2", "1.2.3"] {
        assert_eq!(codec.parse(text, &None), Err(NotAValue), "{text:?}");
    }
    assert_eq!(codec.parse(&"9".repeat(400), &None), Err(NotAValue));
}

#[test]
fn refuse_letters_keeps_arithmetic_operators_and_leaves_numeric_only_strict() {
    use craft_behavior::{EditRun, TypingRun};
    for decimal in ['.', ','] {
        let original = NumberCodec::new(Reader::new().decimal(decimal), 4);
        let letters = original.clone().refuse_letters();
        assert!(letters.refuses_letters() && !original.refuses_letters());
        for c in "0123456789٠١٢٣+-*/".chars().chain([decimal]) {
            assert!(letters.filter(c), "kept {c:?}");
        }
        for c in "eEabcqZé ()%".chars() {
            assert!(!letters.filter(c), "refused {c:?}");
        }
        for (typed, kept, value) in [("100/2", "100/2", 50.0), ("10+5", "10+5", 15.0), ("3*4", "3*4", 12.0), ("1q0a0/x2", "100/2", 50.0)] {
            let typing = TypingRun::new(&letters);
            let mut run = EditRun::new(None);
            let (_, dropped) = typing.edit(&mut run, &None, typed);
            assert_eq!(run.draft.as_deref(), Some(kept), "{typed:?}");
            assert_eq!(dropped, typed != kept, "only letters are reported dropped: {typed:?}");
            assert_eq!(letters.parse(kept, &None), Ok(Some(value)), "{kept:?}");
        }
        for text in ["1e3", "1+2", "50%"] {
            assert_eq!(letters.parse(text, &None), original.parse(text, &None), "filtering must not alter direct parsing");
        }
        let strict = original.clone().numeric_only();
        assert!(!strict.filter('+') && !strict.filter('*') && !strict.filter('/'), "numeric_only stays strict");
        let both = strict.clone().refuse_letters();
        for c in ['+', '*', '/'] {
            assert_eq!(both.filter(c), strict.filter(c), "numeric_only wins over refuse_letters for {c:?}");
        }
        let zoom = original.clone().zoom_typing();
        let zoom_letters = zoom.clone().refuse_letters();
        for c in "0123456789+-*/:aq%".chars().chain([decimal]) {
            assert_eq!(zoom_letters.filter(c), zoom.filter(c), "zoom typing keeps its own alphabet for {c:?}");
        }
        assert_ne!(letters, original);
        assert_eq!(letters, letters.clone());
    }
}

/// photocraft#25895: a field that answers unreadable text keeps the decimal mark its locale does not write, so the
/// text reaches the reader, while letters still stay out.
#[test]
fn refuse_letters_but_marks_keeps_the_other_decimal_mark_and_refuses_letters() {
    for (decimal, other) in [('.', ','), (',', '.')] {
        let original = NumberCodec::new(Reader::new().decimal(decimal), 2);
        let (letters, marks) = (original.clone().refuse_letters(), original.clone().refuse_letters_but_marks());
        assert!(marks.refuses_letters(), "it is a letter-refusing codec");
        assert!(marks.filter(other) && !letters.filter(other), "only the marks codec keeps {other:?}");
        for c in "0123456789+-*/aq ".chars().chain([decimal]) {
            assert_eq!(marks.filter(c), letters.filter(c), "the rest of the alphabet is the letter-refusing one: {c:?}");
        }
        let typed = format!("4{other}6");
        assert_eq!(marks.parse(&typed, &None), original.parse(&typed, &None), "filtering must not alter parsing");
        assert_ne!(marks, letters);
    }
}

/// photocraft#19862: a field that reads unit text refuses only the letters no registered unit spells, so "12 cm"
/// still types and reads, while `q` never reaches the text.
#[test]
fn refuse_letters_but_units_keeps_unit_spellings_and_refuses_other_letters() {
    use craft_behavior::{EditRun, TypingRun};
    let reader = Reader::new().unit("cm", 10.0).unit("px", 1.0).unit("%", 2.0);
    let original = NumberCodec::new(reader, 2);
    let units = original.clone().refuse_letters_but_units();
    assert!(units.refuses_letters(), "it is a letter-refusing codec");
    for c in "0123456789.+-*/ cmCMpxPX%".chars() {
        assert!(units.filter(c), "kept {c:?}");
    }
    for c in "qQaz(".chars() {
        assert!(!units.filter(c), "refused {c:?}");
    }
    for (typed, kept, value) in [("12 cm", "12 cm", 120.0), ("1q2CM", "12CM", 120.0), ("50%", "50%", 100.0), ("q", "", f64::NAN)] {
        let typing = TypingRun::new(&units);
        let mut run = EditRun::new(None);
        typing.edit(&mut run, &None, typed);
        assert_eq!(run.draft.as_deref().unwrap_or(""), kept, "{typed:?}");
        if !value.is_nan() {
            assert_eq!(units.parse(kept, &None), Ok(Some(value)), "{kept:?}");
        }
    }
    let plain = original.clone().refuse_letters();
    assert!(!plain.filter('c') && !plain.filter(' '), "plain refuse_letters keeps refusing unit letters and spaces");
    assert_ne!(units, plain);
}

/// The second reader of `or_parse_from` gets the value the reader got, so it can read relative input.
#[test]
fn a_second_reader_gets_the_value_relative_input_applies_to() {
    let from = |text: &str, start: Option<f64>| (text.ends_with('!')).then(|| start.unwrap_or(-1.0));
    let codec = NumberCodec::default().or_parse_from(from);
    assert_eq!(codec.parse("+5!", &Some(10.0)), Ok(Some(10.0)));
    assert_eq!(codec.parse("+5!", &None), Ok(Some(-1.0)));
    for signed in [
        codec.clone().absolute_plus(),
        codec.clone().explicit_plus(),
        codec.clone().leading_plus_absolute(true),
        NumberCodec::new(Reader::new().leading_plus_absolute(true), 2).or_parse_from(from),
    ] {
        assert_eq!(signed.parse("+5!", &Some(10.0)), Ok(Some(-1.0)), "a sign is not relative input");
        assert_eq!(signed.parse("*2!", &Some(10.0)), Ok(Some(10.0)), "other operators stay relative");
    }
    assert_eq!(codec.clone().or_parse(|_| Some(1.0)).parse("+5!", &Some(10.0)), Ok(Some(1.0)), "one second reader");
}
