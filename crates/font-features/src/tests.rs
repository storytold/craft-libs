use super::{Feature, Location, MAX_BYTES, Name, Rule, Tag, read, write};

fn meanings(features: Vec<Feature>) -> Vec<(Tag, Vec<Rule>)> {
    features.into_iter().map(|feature| (feature.tag, feature.statements.into_iter().map(|statement| statement.rule).collect())).collect()
}

#[test]
fn editable_rules_survive_writing_and_reading() {
    // Synthetic glyph names and rules, using the public feature-file grammar.
    let source = r#"# Sample layout for three authored glyphs and their variants.
languagesystem DFLT dflt;
feature liga {
    substitute uni0066 uni0069
        by uniFB01; # fi
} liga;
feature salt {
    sub uni0041 from [uniE001 uniE002];
} salt;
feature ss01 {
    sub uni0041 by \table;
} ss01;
feature calt {
    reversesub uni0041 uni0042' uni0043 by uniE002;
} calt;
feature kern {
    position uni0041 uni0056 -80;
    pos uni0041 uni004D 0;
} kern;"#;
    let blocks = read(source).unwrap();
    let (first, second) = (&blocks[0], &blocks[1]);
    assert_eq!(first.statements[0].location, Some(Location { line: 4, column: 5 }));
    assert!(matches!(&first.statements[0].rule, Rule::Substitute { input, output } if input.len() == 2 && output.as_str() == "uniFB01"));
    assert!(matches!(&second.statements[0].rule, Rule::Alternates { outputs, .. } if outputs.iter().map(Name::as_str).eq(["uniE001", "uniE002"])));
    let text = write(&blocks).unwrap();
    assert_eq!(meanings(read(&text).unwrap()), meanings(blocks));
}

#[test]
fn unsupported_constructs_and_invalid_rules_name_their_source_positions() {
    let cases = [
        ("\u{feff}# private\r\nfeature kern {\r\n    pos @LEFT V -20;\r\n} kern;", (3, 9), "glyph name"),
        ("# macro\r  include(local.fea);", (2, 3), "top-level"),
        ("   markClass acute <anchor 200 450> @TOP;", (1, 4), "top-level"),
        ("feature liga {\n  sub f i by fi;\n  lookup off;\n} liga;", (3, 3), "Unsupported"),
        ("feature kern { pos A V 40000; } kern;", (1, 24), "16-bit"),
        ("feature salt { sub A from [A-Z]; } salt;", (1, 28), "ranges"),
        ("feature salt { sub A from []; } salt;", (1, 28), "one glyph"),
        ("feature liga { sub f i by fi; } salt;", (1, 33), "closing"),
    ];
    for (source, (line, column), message) in cases {
        let error = read(source).unwrap_err();
        assert_eq!(error.location, Some(Location { line, column }), "{source:?}: {error}");
        assert!(error.message.contains(message), "{source:?}: {error}");
    }
}

#[test]
fn accepts_comments_after_tokens_and_remains_bounded() {
    let blocks = read("feature kern {# one\rpos A V -2;# two\n} kern; feature kern { pos V A 5; } kern;").unwrap();
    assert_eq!(blocks.len(), 2, "blocks with the same tag stay ordered");
    assert_eq!(blocks[0].statements[0].location, Some(Location { line: 2, column: 1 }));
    assert!(matches!(&blocks[0].statements[0].rule, Rule::Pair { adjustment: -2, .. }));
    assert!(read(&" ".repeat(MAX_BYTES + 1)).unwrap_err().location.is_none());
}

#[test]
fn reserved_glyph_names_require_escaping() {
    let error = read("feature liga { sub A by lookup; } liga;").unwrap_err();
    assert_eq!(error.location, Some(Location { line: 1, column: 25 }));
    let explicit = read(r"feature liga { sub A by \lookup; } liga;").unwrap();
    assert!(matches!(&explicit[0].statements[0].rule, Rule::Substitute { output, .. } if output.as_str() == "lookup"));
    assert_eq!(meanings(read(&write(&explicit).unwrap()).unwrap()), meanings(explicit));
}

#[test]
fn attachment_selectors_are_rejected_at_the_first_operand() {
    for verb in ["pos", "position"] {
        for selector in ["base", "ligature"] {
            for operands in ["A -20", "A <anchor 0 0> mark @TOP"] {
                let source = format!("feature kern {{\n    {verb} {selector} {operands};\n}} kern;");
                let error = read(&source).unwrap_err();
                assert_eq!(error.location, Some(Location { line: 2, column: 6 + verb.len() }));
                assert!(error.message.contains("Attachment"), "{error}");
            }
        }
    }
}

#[test]
fn attachment_selector_names_survive_pair_and_substitution_round_trips() {
    let blocks = read(
        r"feature kern {
    pos \base ligature -20;
    position \ligature base -10;
} kern;
feature liga { sub base by ligature; } liga;",
    )
    .unwrap();
    assert!(matches!(&blocks[0].statements[0].rule, Rule::Pair { left, right, .. }
        if left.as_str() == "base" && right.as_str() == "ligature"));
    assert!(matches!(&blocks[0].statements[1].rule, Rule::Pair { left, right, .. }
        if left.as_str() == "ligature" && right.as_str() == "base"));
    assert!(matches!(&blocks[1].statements[0].rule, Rule::Substitute { input, output }
        if input[0].as_str() == "base" && output.as_str() == "ligature"));
    assert_eq!(meanings(read(&write(&blocks).unwrap()).unwrap()), meanings(blocks));
}

#[test]
fn only_one_default_language_declaration_can_precede_the_features() {
    let feature = "feature kern { pos A V -20; } kern;";
    let declared = read(&format!("\u{feff}languagesystem DFLT dflt;\n{feature}")).unwrap();
    assert_eq!(meanings(declared), meanings(read(feature).unwrap()));

    for prefix in ["languagesystem DFLT dflt;", feature] {
        let duplicate_or_late = format!("{prefix}\n  languagesystem DFLT dflt;");
        let error = read(&duplicate_or_late).unwrap_err();
        assert_eq!(error.location, Some(Location { line: 2, column: 3 }));
    }
    let unsupported = read("languagesystem latn dflt;").unwrap_err();
    assert_eq!(unsupported.location, Some(Location { line: 1, column: 16 }));
}

#[test]
fn pair_metrics_require_signed_decimal_without_leading_zeros() {
    for ambiguous in ["010", "-010", "+010", "0x10"] {
        let error = read(&format!("feature kern {{ pos A V {ambiguous}; }} kern;")).unwrap_err();
        assert_eq!(error.location, Some(Location { line: 1, column: 24 }));
    }
    for (number, expected) in [("0", 0), ("+5", 5), ("-32768", -32768), ("32767", 32767)] {
        let blocks = read(&format!("feature kern {{ pos A V {number}; }} kern;")).unwrap();
        assert!(matches!(blocks[0].statements[0].rule, Rule::Pair { adjustment, .. } if adjustment == expected));
    }
}

#[test]
fn bare_tags_cannot_start_with_a_digit_or_be_reserved_keywords() {
    for invalid in ["1234", "from", "rsub", "DFLT", "dflt"] {
        assert!(Tag::new(invalid).is_none(), "{invalid} must not be emitted as a bare tag");
        let error = read(&format!("feature {invalid} {{}} {invalid};")).unwrap_err();
        assert_eq!(error.location, Some(Location { line: 1, column: 9 }));
    }
    for valid in ["liga", "ss01", "mark", "flag"] {
        let features = read(&format!("feature {valid} {{}} {valid};")).unwrap();
        assert_eq!(read(&write(&features).unwrap()).unwrap(), features);
    }
}

#[test]
fn default_script_and_language_keywords_remain_valid_glyph_names() {
    let blocks = read("feature liga { sub DFLT by dflt; } liga;").unwrap();
    assert!(matches!(&blocks[0].statements[0].rule, Rule::Substitute { input, output }
        if input.iter().map(Name::as_str).eq(["DFLT"]) && output.as_str() == "dflt"));
    assert_eq!(meanings(read(&write(&blocks).unwrap()).unwrap()), meanings(blocks));
    assert!(read("languagesystem DFLT dflt;").unwrap().is_empty());
}

#[test]
fn reading_size_blocks_requires_support_for_parameters() {
    for statements in ["pos A V -20;", "", "parameters 12.0 0;"] {
        let source = format!("feature size {{ {statements} }} size;");
        let error = read(&source).unwrap_err();
        assert_eq!(error.location, Some(Location { line: 1, column: 9 }));
        assert!(error.message.contains("size"), "{error}");
    }
}

#[test]
fn writing_size_blocks_requires_support_for_parameters() {
    let mut ordinary = read("feature kern { pos A V -20; } kern;").unwrap();
    assert_eq!(meanings(read(&write(&ordinary).unwrap()).unwrap()), meanings(ordinary.clone()));
    ordinary[0].tag = Tag::new("size").unwrap();
    for keep_rule in [true, false] {
        if !keep_rule {
            ordinary[0].statements.clear();
        }
        let error = write(&ordinary).unwrap_err();
        assert_eq!(error.location, None);
        assert!(error.message.contains("size"), "{error}");
    }
}

#[test]
fn reading_aalt_blocks_restricts_rules_to_single_substitutions_and_alternates() {
    for statements in ["sub f i by fi;", "rsub A B' C by D;", "pos A V -20;"] {
        let source = format!("feature aalt {{ {statements} }} aalt;");
        let error = read(&source).unwrap_err();
        assert_eq!(error.location, Some(Location { line: 1, column: 16 }));
        assert!(error.message.contains("aalt"), "{error}");
    }
}

#[test]
fn writing_aalt_blocks_restricts_rules_to_single_substitutions_and_alternates() {
    for statements in ["sub f i by fi;", "rsub A B' C by D;", "pos A V -20;"] {
        let source = format!("feature calt {{ {statements} }} calt;");
        let mut blocks = read(&source).unwrap();
        blocks[0].tag = Tag::new("aalt").unwrap();
        let error = write(&blocks).unwrap_err();
        let location = blocks[0].statements.first().and_then(|statement| statement.location);
        assert_eq!(error.location, location);
        assert!(error.message.contains("aalt"), "{error}");
    }
}

#[test]
fn explicit_aalt_substitutions_survive_writing_and_reading() {
    let blocks = read("feature aalt { sub A by A.alt; sub B from [B.alt B.alt2]; } aalt;").unwrap();
    assert_eq!(meanings(read(&write(&blocks).unwrap()).unwrap()), meanings(blocks));
}

#[test]
fn reading_empty_aalt_preserves_other_feature_blocks() {
    let blocks = read("feature aalt {} aalt; feature kern { pos A V -20; } kern;").unwrap();
    let [aalt, kern] = blocks.as_slice() else { panic!("expected both feature blocks") };
    assert_eq!(aalt.tag, Tag::new("aalt").unwrap());
    assert!(aalt.statements.is_empty());
    assert_eq!(kern.tag, Tag::new("kern").unwrap());
    assert!(matches!(kern.statements.as_slice(), [statement] if matches!(statement.rule, Rule::Pair { .. })));
}

#[test]
fn writing_empty_aalt_after_removing_the_last_rule_round_trips() {
    let mut blocks = read("feature aalt { sub A from [A.alt]; } aalt;").unwrap();
    blocks[0].statements.clear();
    let encoded = write(&blocks).unwrap();
    assert_eq!(read(&encoded).unwrap(), blocks);
}
