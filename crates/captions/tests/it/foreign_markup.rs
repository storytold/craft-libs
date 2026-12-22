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
    }
}

/// `{\an8}` puts a SubRip caption at the top in many players; ASS has the same code.
#[test]
fn a_subrip_position_code_is_kept_for_ass_and_left_out_elsewhere() {
    let doc = parse(b"1\n00:00:01,000 --> 00:00:03,000\n{\\an8}Top\n", Format::Srt).unwrap();
    for format in Format::ALL {
        let bytes = write(&doc, format, WriteOptions::default());
        assert_eq!(plain_text(&parse(&bytes, format).unwrap().cues[0].text), "Top", "{format:?}");
    }
    let ass = String::from_utf8(write(&doc, Format::Ass, WriteOptions::default())).unwrap();
    assert!(ass.contains(r"{\an8}Top"), "{ass}");
    let vtt = String::from_utf8(write(&doc, Format::WebVtt, WriteOptions::default())).unwrap();
    assert!(!vtt.contains("an8"), "{vtt}");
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
    // Angle brackets in an ASS file are text there.
    let ass = "[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
               Dialogue: 0,0:00:01.00,0:00:03.00,Default,,0,0,0,,press <Enter>\n";
    assert_eq!(plain_text(&parse(ass.as_bytes(), Format::Ass).unwrap().cues[0].text), "press <Enter>");
}
