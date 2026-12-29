//! Markup one caption format has and another lacks is left out, not written as visible text.
use craft_captions::{Document, Format, WriteOptions, parse, plain_text, write};

/// The first cue `doc` has after writing it as `format` and reading that file back.
fn written(doc: &Document, format: Format) -> String {
    parse(&write(doc, format, WriteOptions::default()), format).unwrap().cues.remove(0).text
}

#[test]
fn webvtt_tags_do_not_show_in_other_formats() {
    let vtt = "WEBVTT\n\n00:01.000 --> 00:03.000\none<00:00:01.500><c> two</c><00:00:02.000><c.red> three</c>\n\
               <b.loud>four</b> <lang fr>cinq</lang> <v Ann Lee>six</v>\n";
    let doc = parse(vtt.as_bytes(), Format::WebVtt).unwrap();
    for format in Format::ALL {
        let text = written(&doc, format);
        assert_eq!(plain_text(&text), "one two three\nfour cinq six", "{format:?}: {text}");
        if matches!(format, Format::Srt | Format::Ttml | Format::Dfxp | Format::Ass) {
            assert!(text.contains("<b>four</b>"), "{format:?} keeps the style: {text}");
        }
        if format != Format::WebVtt {
            assert!(!text.contains("<c") && !text.contains("<0") && !text.contains("<v"), "{format:?} keeps a tag: {text}");
        }
    }
}

/// `{\an8}` puts a SubRip caption at the top in many players; ASS has the same code.
#[test]
fn a_subrip_position_code_is_kept_for_ass_and_left_out_elsewhere() {
    let doc = parse(b"1\n00:00:01,000 --> 00:00:03,000\n{\\an8}Top\n", Format::Srt).unwrap();
    for format in Format::ALL {
        let text = written(&doc, format);
        assert_eq!(plain_text(&text), "Top", "{format:?}");
        if matches!(format, Format::WebVtt | Format::Ttml | Format::Dfxp | Format::Stl) {
            assert!(!text.contains("an8"), "{format:?} keeps the code: {text}");
        }
    }
    let ass = String::from_utf8(write(&doc, Format::Ass, WriteOptions::default())).unwrap();
    assert!(ass.contains(r"{\an8}Top"), "{ass}");
}

/// A SubRip block can't make an ASS line a drawing, or break it with a carriage return.
#[test]
fn only_position_and_style_codes_reach_an_ass_file() {
    let mut doc = parse(b"1\n00:00:01,000 --> 00:00:03,000\n{\\p1}{\\an8\\p1\\i1}Top\n", Format::Srt).unwrap();
    let ass = String::from_utf8(write(&doc, Format::Ass, WriteOptions::default())).unwrap();
    assert!(ass.contains(r"{\an8\i1}Top") && !ass.contains(r"\p1"), "{ass}");
    assert_eq!(written(&doc, Format::Ass), "<i>Top</i>");
    doc.cues[0].text = "{\\an8\r}Top".into();
    assert!(!write(&doc, Format::Ass, WriteOptions::default()).contains(&b'\r'));
}

/// Text that only looks like another format's markup stays in the file.
#[test]
fn text_like_foreign_markup_is_kept() {
    let ttml = r#"<tt xmlns="http://www.w3.org/ns/ttml"><body><div><p begin="1s" end="2s">{\alpha} at &lt;1:2&gt;</p></div></body></tt>"#;
    let doc = parse(ttml.as_bytes(), Format::Ttml).unwrap();
    assert_eq!(written(&doc, Format::Ttml), doc.cues[0].text);
    let doc = parse(b"1\n00:00:01,000 --> 00:00:03,000\nat <1:2>, a <b and c> d\n", Format::Srt).unwrap();
    assert!(written(&doc, Format::Srt).contains("<1:2>"));
    assert_eq!(plain_text(&written(&doc, Format::WebVtt)), "at <1:2>, a <b and c> d");
}

/// A WebVTT player takes everything after a `<` for a tag, so the rest of the caption was gone.
#[test]
fn a_subrip_bracket_that_is_no_tag_does_not_swallow_the_webvtt_caption() {
    let doc = parse(b"1\n00:00:01,000 --> 00:00:03,000\nI <3 <i>you</i> & 1 < 2, a <b\n", Format::Srt).unwrap();
    let vtt = String::from_utf8(write(&doc, Format::WebVtt, WriteOptions::default())).unwrap();
    assert!(vtt.contains("I &lt;3 <i>you</i> & 1 &lt; 2, a &lt;b\n"), "{vtt}");
}

#[test]
fn ass_keeps_literal_brackets_and_entities_as_text() {
    let doc = parse(b"WEBVTT\n\n00:01.000 --> 00:03.000\n1 &lt; 2 &amp;amp; <i>3</i>\n", Format::WebVtt).unwrap();
    let ass = String::from_utf8(write(&doc, Format::Ass, WriteOptions::default())).unwrap();
    assert!(ass.contains(r"1 < 2 &amp; {\i1}3{\i0}"), "{ass}");
    let text = written(&doc, Format::Ass);
    assert_eq!(plain_text(&text), "1 < 2 &amp; 3");
    assert!(text.contains("<i>3</i>"), "{text}");
    // Angle brackets in an ASS file are text there, and so is an entity that a dropped override splits.
    let ass = "[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
               Dialogue: 0,0:00:01.00,0:00:03.00,Default,,0,0,0,,press <Enter> &{\\c&HFF&}lt;\n";
    assert_eq!(plain_text(&parse(ass.as_bytes(), Format::Ass).unwrap().cues[0].text), "press <Enter> &lt;");
}
