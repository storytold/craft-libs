//! Text fields (ODF 1.3 §7): page number and count, dates and times, document information and
//! bookmark references open as WordCraft fields and are written back as ODF fields.

use crate::text::tests::{NS_T, package};
use crate::text::{export, export_flat, import, import_flat};
use craft_wordmodel::para::InlineObject;
use craft_wordmodel::props::CharProps;
use craft_wordmodel::{Document, Paragraph, Path, Pos, StoryRef, para_block};

/// Every field in the body: (code, cached result).
pub(super) fn fields(d: &Document) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for b in d.body.iter() {
        if let Some(p) = b.as_para() {
            for o in &p.objects {
                if let InlineObject::Field { instr, result, .. } = o {
                    out.push((instr.clone(), result.clone()));
                }
            }
        }
    }
    out
}

fn body(xml: &str) -> Vec<u8> {
    package(
        &format!(r#"<office:document-content {NS_T}><office:body><office:text>{xml}</office:text></office:body></office:document-content>"#),
        None,
    )
}

#[test]
fn hidden_text_uses_the_saved_state_only_for_its_own_result() {
    // Original ODF 1.3 §7.7.4 sample. Deliberately contradict the expressions: §19.821 is
    // the saved state until a consumer evaluates them. §19.877.3 gives the text to display.
    let d = import(&body(r#"<text:p xmlns:of="urn:oasis:names:tc:opendocument:xmlns:of:1.2">A<text:hidden-text text:condition="of:1=2" text:is-hidden="true">B</text:hidden-text>C<text:hidden-text text:condition="of:1=1" text:is-hidden="false" text:string-value="D"/>E<text:hidden-text text:condition="of:1=1">F</text:hidden-text></text:p>"#)).unwrap();
    let p = d.body[0].as_para().unwrap();
    assert_eq!(p.plain_text(), "ABCDEF");
    let hidden: String = p.text.char_indices().filter(|(i, _)| p.props_of_char(*i).hidden == Some(true)).map(|(_, c)| c).collect();
    assert_eq!(hidden, "B");
    assert_ne!(p.mark.hidden, Some(true));
}

/// Each hidden text in the body: its field code, and the text between the field's bounds.
fn hidden_texts(d: &Document) -> Vec<(String, String)> {
    let ranges = d.field_ranges(StoryRef::Body).into_iter();
    ranges.filter(|r| r.locked).map(|r| (r.instr.clone(), d.copy_range(&r.start, &r.end).plain_text())).collect()
}

/// Save from the model alone, without reusing any of the file's markup.
fn rebuilt(d: &Document) -> String {
    let mut d = d.clone();
    d.kept.clear();
    String::from_utf8(export_flat(&d).unwrap()).unwrap()
}

fn saved_states(xml: &str) -> Vec<bool> {
    let root = craft_xml::Options::default().strict().parse(xml.as_bytes()).unwrap();
    root.descendants()
        .filter(|e| matches!(e.name.as_str(), "text:hidden-text" | "text:hidden-paragraph"))
        .map(|e| e.attr("text:is-hidden").unwrap().parse().unwrap())
        .collect()
}

/// Reopen after another program found every condition false.
fn shown(xml: &str) -> Document {
    import_flat(xml.replace(r#"text:is-hidden="true""#, r#"text:is-hidden="false""#).as_bytes()).unwrap()
}

fn resaved(d: &Document) -> Document {
    import_flat(rebuilt(d).as_bytes()).unwrap()
}

/// The text (`T`), pictures (`P`), equations (`E`) and fields (`F`) of each paragraph in the
/// body, those not hidden.
fn in_sight(d: &Document) -> Vec<String> {
    let kind = |p: &Paragraph, (i, c): (usize, char)| match p.object_at(i) {
        Some(InlineObject::Image { .. }) => Some('P'),
        Some(InlineObject::Equation { .. }) => Some('E'),
        Some(InlineObject::Field { .. }) => Some('F'),
        Some(_) => None,
        None => (!c.is_whitespace()).then_some('T'),
    };
    let paras = d.body.iter().filter_map(|b| b.as_para());
    paras
        .map(|p| {
            let mut s: Vec<char> =
                p.text.char_indices().filter(|(i, _)| p.props_of_char(*i).hidden != Some(true)).filter_map(|c| kind(p, c)).collect();
            s.dedup();
            s.into_iter().collect()
        })
        .collect()
}

#[test]
fn hidden_text_keeps_spaces_next_to_other_words() {
    let d = import(&body(r#"<text:p>A<text:hidden-text text:condition="x" text:is-hidden="false"> B </text:hidden-text>C</text:p>"#)).unwrap();
    for d in [&d, &resaved(&d)] {
        assert_eq!(d.plain_text(StoryRef::Body), "A B C");
    }
}

#[test]
fn formatting_keeps_referenced_whitespace_in_values_and_conditions() {
    // A literal tab, LF or CR in an attribute would be normalised to a space on reopen.
    let field =
        |attr: &str, t: &str| format!(r#"<text:hidden-text text:condition="x&#9;=&#13;1" text:is-hidden="false"{attr}>{t}</text:hidden-text>"#);
    let mut d = import(&body(&format!(
        r#"<text:p>A{}B{}C<text:hidden-paragraph text:condition="y&#10;=&#13;2" text:is-hidden="false"/></text:p>"#,
        field(r#" text:string-value=" A&#9;B&#10;C&#13; &amp; &quot;D&quot; ""#, "fallback"),
        field("", " A&#9;B&#10;C&#13; &amp; &quot;D&quot; "),
    )))
    .unwrap();
    let value = " A\tB\nC\r & \"D\" ";
    for italic in [true, false] {
        let p = d.para_mut(StoryRef::Body, &Path::top(0)).unwrap();
        p.format(0, p.text.len(), &|c| c.italic = Some(italic)).unwrap();
        let bytes = export(&d).unwrap();
        let xml = crate::text::tests::content_of(&bytes);
        let root = craft_xml::Options::default().strict().parse(xml.as_bytes()).unwrap();
        let saved: Vec<_> = root.find_all("text:hidden-text").collect();
        assert_eq!(saved.len(), 2);
        for e in saved {
            assert_eq!(e.attr("text:string-value"), Some(value));
            assert_eq!(e.text(), value);
        }
        d = import(&bytes).unwrap();
        assert_eq!(hidden_texts(&d), vec![("ODFHIDDENTEXT false x\t=\r1".into(), value.into()); 2]);
        assert_eq!(fields(&d), [("ODFHIDDENPARAGRAPH false y\n=\r2".into(), String::new())]);
    }
}

#[test]
fn hidden_text_is_the_paragraphs_own_text_in_a_fields_bounds() {
    // Neither form collapses white space (§§6.1.2, 19.877.3) or cuts the text at the
    // limit for a cached field result. Ordinary fields still trim their display text.
    let long = "word ".repeat(20_000);
    let field = |attr: &str, t: &str| format!(r#"<text:hidden-text text:condition="x" text:is-hidden="false"{attr}>{t}</text:hidden-text>"#);
    let mut d = import(&body(&format!(
        "<text:p>A{}B{}C{}D{}<text:page-number> 7 </text:page-number></text:p>",
        field("", " Bring  a\n\tcard "),
        field("", ""),
        field("", &long),
        field(&format!(r#" text:string-value="{long}""#), "fallback"),
    )))
    .unwrap();
    let texts = [" Bring  a\n\tcard ", "", &long, &long];
    let check = |d: &Document| {
        let ranges = hidden_texts(d);
        assert!(ranges.iter().map(|(_, t)| t.as_str()).eq(texts));
        assert!(ranges.iter().all(|(code, _)| code == "ODFHIDDENTEXT false x"));
        assert_eq!(fields(d), [("PAGE".to_string(), "7".to_string())]);
    };
    check(&d);
    for _ in 0..2 {
        let xml = rebuilt(&d);
        let root = craft_xml::Options::default().strict().parse(xml.as_bytes()).unwrap();
        let saved = root.find_all("text:hidden-text").map(|e| {
            let value = e.attr("text:string-value").unwrap();
            assert_eq!(e.text(), value);
            value
        });
        assert!(saved.eq(texts));
        d = import_flat(xml.as_bytes()).unwrap();
        check(&d);
    }
}

#[test]
fn hidden_text_in_a_ruby_base_keeps_its_place_and_the_reading() {
    // ODF 1.3 §§6.4.2, 7.7.4. The fallback is part of neither the base nor the reading
    // when the field has a string value.
    let ruby = |value: &str, content: &str| {
        format!(
            r#"<text:p>Left<text:ruby><text:ruby-base>A<text:hidden-text text:condition="x" text:is-hidden="true"{value}>{content}</text:hidden-text>C<text:hidden-paragraph text:condition="y" text:is-hidden="false"/></text:ruby-base><text:ruby-text>guide</text:ruby-text></text:ruby>Right</text:p>"#
        )
    };
    let mut d = import(&body(&(ruby("", "B") + &ruby(r#" text:string-value="B""#, "fallback")))).unwrap();
    for _ in 0..2 {
        // A guide is one object over the displayed base, not one on the first run.
        assert_eq!(d.plain_text(StoryRef::Body), "LeftACRight\nLeftACRight");
        for b in d.body.iter() {
            let p = b.as_para().unwrap();
            assert!(p.objects.iter().any(|o| matches!(o, InlineObject::Ruby { base, ruby, .. } if base == "AC" && ruby == "guide")));
        }
        let xml = rebuilt(&d);
        let root = craft_xml::Options::default().strict().parse(xml.as_bytes()).unwrap();
        // Reopen the contents of each saved base as ordinary paragraph content as well:
        // the hidden letter still has its own position, range and condition there.
        let mut paragraphs = String::new();
        for b in root.find_all("text:ruby-base") {
            assert_eq!(b.find("text:hidden-paragraph").unwrap().attr("text:condition"), Some("y"));
            assert_eq!(b.find("text:hidden-text").unwrap().text(), "B");
            let mut para = b.clone();
            para.name = "text:p".into();
            paragraphs.push_str(&para.to_xml());
        }
        let bases = import(&body(&paragraphs)).unwrap();
        assert_eq!(bases.plain_text(StoryRef::Body), "ABC\nABC");
        assert_eq!(hidden_texts(&bases), vec![("ODFHIDDENTEXT true x".to_string(), "B".to_string()); 2]);
        assert_eq!(text_in_sight(&bases), ["AC", "AC"]);
        assert_eq!(shown(&xml).plain_text(StoryRef::Body), "LeftABCRight\nLeftABCRight");
        d = import_flat(xml.as_bytes()).unwrap();
    }
}

#[test]
fn a_field_that_is_the_whole_ruby_base_keeps_its_guide() {
    let d = import(&body(r#"<text:p><text:ruby><text:ruby-base><text:hidden-text text:is-hidden="false" text:condition="x">East</text:hidden-text></text:ruby-base><text:ruby-text>guide</text:ruby-text></text:ruby></text:p>"#)).unwrap();
    for d in [&d, &resaved(&d)] {
        let p = d.body[0].as_para().unwrap();
        assert!(p.objects.iter().any(|o| matches!(o, InlineObject::Ruby { base, ruby, .. } if base == "East" && ruby == "guide")));
        let xml = rebuilt(d);
        let root = craft_xml::Options::default().strict().parse(xml.as_bytes()).unwrap();
        let f = root.find("text:ruby-base").unwrap().find("text:hidden-text").unwrap();
        assert_eq!((f.attr("text:condition"), f.attr("text:is-hidden"), f.text().as_ref()), (Some("x"), Some("false"), "East"));
        let hidden = import_flat(xml.replace(r#"text:is-hidden="false""#, r#"text:is-hidden="true""#).as_bytes()).unwrap();
        let p = hidden.body[0].as_para().unwrap();
        assert!(p.objects_with_offsets().any(|(i, o)| matches!(o, InlineObject::Ruby { .. }) && p.props_of_char(i).hidden == Some(true)));
    }
}

#[test]
fn accepting_or_rejecting_a_format_change_keeps_the_field_and_its_hiding() {
    let content = format!(
        r#"<office:document-content {NS_T} xmlns:dc="http://purl.org/dc/elements/1.1/">
        <office:automatic-styles><style:style style:name="T1" style:family="text"><style:text-properties text:display="none" fo:font-weight="bold"/></style:style></office:automatic-styles>
        <office:body><office:text><text:tracked-changes><text:changed-region text:id="c1"><text:format-change><office:change-info><dc:creator>Ada</dc:creator><dc:date>2026-01-02T03:04:05</dc:date></office:change-info></text:format-change></text:changed-region></text:tracked-changes>
        <text:p>A<text:change-start text:change-id="c1"/><text:hidden-text text:condition="x" text:is-hidden="true">B</text:hidden-text><text:span text:style-name="T1"><text:hidden-text text:condition="y" text:is-hidden="true">C</text:hidden-text></text:span><text:change-end text:change-id="c1"/>D</text:p></office:text></office:body></office:document-content>"#
    );
    let original = import(&package(&content, None)).unwrap();
    for (mut d, reject) in [(original.clone(), true), (original.clone(), false), (resaved(&original), true)] {
        let p = d.para_mut(StoryRef::Body, &Path::top(0)).unwrap();
        for letter in ['B', 'C'] {
            assert!(p.props_of_char(p.text.find(letter).unwrap()).fmt_change.is_some());
        }
        // Reject restores the previous formatting. ODF §5.5.7 has no separate old look.
        p.format(0, p.text.len(), &|c| {
            if let Some(change) = c.fmt_change.take()
                && reject
            {
                *c = change.old.formatting();
            }
        })
        .unwrap();
        assert_eq!(text_in_sight(&d), ["AD"]);
        let xml = rebuilt(&d);
        let back = import_flat(xml.as_bytes()).unwrap();
        assert_eq!(hidden_texts(&back), [("ODFHIDDENTEXT true x".into(), "B".into()), ("ODFHIDDENTEXT true y".into(), "C".into())]);
        assert_eq!(text_in_sight(&back), ["AD"]);
        let p = back.body[0].as_para().unwrap();
        assert!(p.runs.iter().all(|r| r.props.fmt_change.is_none()));
        assert_eq!(p.props_of_char(p.text.find('C').unwrap()).bold, Some(true));
        assert_eq!(text_in_sight(&shown(&xml)), ["ABD"]);
    }
}

#[test]
fn hidden_text_edited_in_part_stays_hidden_text() {
    // A word made bold and the text parted in two: each piece an element with the condition.
    let mut d = import(&body(r#"<text:p>A<text:a xlink:href="https://example.org/" xmlns:xlink="http://www.w3.org/1999/xlink"><text:hidden-text text:condition="x" text:is-hidden="true" text:string-value="one two three"/></text:a>Z</text:p>"#)).unwrap();
    let p = d.para_mut(StoryRef::Body, &Path::top(0)).unwrap();
    let two = p.text.find("two").unwrap();
    p.format(two, two + 3, &|c| c.bold = Some(true)).unwrap();
    d.split_paragraph(&Pos::body(0, two + 4)).unwrap();
    let back = resaved(&d);
    let texts = ["one ", "two", " ", "three"].map(|t| ("ODFHIDDENTEXT true x".to_string(), t.to_string()));
    assert_eq!(hidden_texts(&back), texts);
    assert_eq!(in_sight(&back), ["T", "T"]);
    let p = back.body[0].as_para().unwrap();
    let two = p.props_of_char(p.text.find("two").unwrap());
    assert_eq!((two.bold, two.link.as_deref()), (Some(true), Some("https://example.org/")));
}

/// The text of each paragraph in the body, that not hidden.
fn text_in_sight(d: &Document) -> Vec<String> {
    let shown = |p: &Paragraph, i: usize| p.object_at(i).is_none() && p.props_of_char(i).hidden != Some(true);
    let paras = d.body.iter().filter_map(|b| b.as_para());
    paras.map(|p| p.text.char_indices().filter(|(i, _)| shown(p, *i)).map(|(_, c)| c).collect()).collect()
}

#[test]
fn hidden_text_is_one_with_the_text_and_the_change_around_it() {
    // An insertion over text shown and hidden by fields, and over one without any: words typed
    // beside a field's bounds are in the text's look and in sight, and the insertion stays one.
    let field = |hidden: bool, t: &str| format!(r#"<text:hidden-text text:condition="x" text:is-hidden="{hidden}" text:string-value="{t}"/>"#);
    let content = format!(
        r#"<office:document-content {NS_T} xmlns:dc="http://purl.org/dc/elements/1.1/"><office:automatic-styles><style:style style:name="T1" style:family="text"><style:text-properties fo:font-size="16pt"/></style:style></office:automatic-styles><office:body><office:text><text:tracked-changes><text:changed-region text:id="c1"><text:insertion><office:change-info><dc:creator>Ada</dc:creator><dc:date>2026-01-02T03:04:05</dc:date></office:change-info></text:insertion></text:changed-region></text:tracked-changes><text:p><text:change-start text:change-id="c1"/><text:span text:style-name="T1">{}one{} two{}</text:span><text:change-end text:change-id="c1"/></text:p></office:text></office:body></office:document-content>"#,
        field(false, "shown "),
        field(false, ""),
        field(true, "hidden"),
    );
    let d = import(&package(&content, None)).unwrap();
    for d in [&d, &resaved(&d)] {
        let p = d.body[0].as_para().unwrap();
        let look = &p.runs[0].props;
        assert!(look.size == Some(16.0) && look.ins.is_some());
        assert!(p.runs.iter().all(|r| CharProps { hidden: None, ..r.props.clone() } == *look));
        assert_eq!(text_in_sight(d), ["shown one two"]);
        assert!(p.object_offsets().iter().all(|i| p.props_of_char(*i).hidden.is_none()));
    }
}

#[test]
fn an_empty_hidden_text_belongs_to_its_own_insertion_not_the_one_before_it() {
    // Rejecting the insertion must remove the first field but leave the second one alone.
    let empty = r#"<text:hidden-text text:condition="x" text:is-hidden="false" text:string-value=""/>"#;
    let d = import(&body(&format!(
        r#"<text:tracked-changes xmlns:dc="http://purl.org/dc/elements/1.1/"><text:changed-region text:id="c1"><text:insertion><office:change-info><dc:creator>Ada</dc:creator><dc:date>2026-01-02T03:04:05</dc:date></office:change-info></text:insertion></text:changed-region></text:tracked-changes><text:p>A<text:change-start text:change-id="c1"/>{empty}B<text:change-end text:change-id="c1"/>{empty}C</text:p>"#
    )))
    .unwrap();
    for d in [&d, &resaved(&d)] {
        let p = d.body[0].as_para().unwrap();
        let inserted = p.props_of_char(p.text.find('B').unwrap()).ins;
        assert!(inserted.is_some());
        let changes = p.object_offsets().into_iter().map(|i| p.props_of_char(i).ins);
        assert_eq!(changes.collect::<Vec<_>>(), [inserted, inserted, None, None]);
    }
}

#[test]
fn a_paragraph_with_only_an_empty_hidden_text_keeps_its_height_and_its_hiding() {
    // A paragraph without text: its mark says how high its line is, and that a section hides it.
    let empty = r#"<text:hidden-text text:condition="x" text:is-hidden="true" text:string-value=""/>"#;
    let content = format!(
        r#"<office:document-content {NS_T}><office:automatic-styles><style:style style:name="P1" style:family="paragraph"><style:text-properties fo:font-size="40pt"/></style:style></office:automatic-styles><office:body><office:text><text:p text:style-name="P1">{empty}</text:p><text:section text:name="s" text:display="none"><text:p>{empty}</text:p></text:section></office:text></office:body></office:document-content>"#
    );
    let d = import(&package(&content, None)).unwrap();
    for d in [&d, &resaved(&d)] {
        let marks = d.body.iter().map(|b| &b.as_para().unwrap().mark);
        assert_eq!(marks.map(|m| (m.size, m.hidden)).collect::<Vec<_>>(), [(Some(40.0), None), (None, Some(true))]);
        assert_eq!(hidden_texts(d).len(), 2);
    }
}

#[test]
fn what_is_typed_or_shown_by_hand_in_hidden_text_is_not_saved_as_hidden() {
    // A word shown by hand, and words typed behind the first bound.
    let mut d =
        import(&body(r#"<text:p>A <text:hidden-text text:condition="x" text:is-hidden="true" text:string-value="one two"/></text:p>"#)).unwrap();
    let p = d.para_mut(StoryRef::Body, &Path::top(0)).unwrap();
    let one = p.text.find("one").unwrap();
    p.format(one + 4, one + 7, &|c| c.hidden = None).unwrap();
    let look = p.props_at(one).clone();
    p.insert_text(one, "typed ", &look).unwrap();
    let back = resaved(&d);
    for d in [&d, &back] {
        assert_eq!(text_in_sight(d), ["A typed two"]);
    }
    assert_eq!(hidden_texts(&back), [("ODFHIDDENTEXT true x".to_string(), "one ".to_string())]);
}

#[test]
fn a_hidden_paragraph_joined_to_one_in_sight_does_not_hide_it() {
    let mut d =
        import(&body(r#"<text:p>Gate</text:p><text:p>Draft<text:hidden-paragraph text:condition="x" text:is-hidden="true"/></text:p>"#)).unwrap();
    d.delete_range(&Pos::body(0, 4), &Pos::body(1, 0)).unwrap();
    let back = resaved(&d);
    for d in [&d, &back] {
        assert_eq!(text_in_sight(d), ["Gate"]);
    }
    // What the marker hid is hidden still, and the condition is kept.
    assert_eq!(back.plain_text(StoryRef::Body), "GateDraft");
    assert_eq!(fields(&back), [("ODFHIDDENPARAGRAPH false x".to_string(), String::new())]);
}

#[test]
fn a_long_condition_over_many_runs_does_not_multiply_the_file() {
    let (condition, runs) = ("x".repeat(20_000), 100);
    let mut d = import(&body(&format!(
        r#"<text:p><text:hidden-text text:condition="{condition}" text:is-hidden="true" text:string-value="{}"/></text:p>"#,
        "ab".repeat(runs / 2)
    )))
    .unwrap();
    let p = d.para_mut(StoryRef::Body, &Path::top(0)).unwrap();
    let start = p.text.find('a').unwrap();
    for i in (start..start + runs).step_by(2) {
        p.format(i, i + 1, &|c| c.bold = Some(true)).unwrap();
    }
    for _ in 0..2 {
        let xml = rebuilt(&d);
        // The original and three copies fit. The runs without it are hidden by their formatting.
        assert_eq!(saved_states(&xml), [true; 4]);
        d = import_flat(xml.as_bytes()).unwrap();
        assert_eq!((d.plain_text(StoryRef::Body), in_sight(&d)), ("ab".repeat(runs / 2), vec![String::new()]));
        assert_eq!(text_in_sight(&shown(&xml)), ["abab"]);
    }
}

#[test]
fn runs_written_as_plain_text_leave_the_condition_for_the_hidden_text() {
    let condition = "x".repeat(40_000);
    let mut d =
        import(&body(&format!(r#"<text:p><text:hidden-text text:condition="{condition}" text:is-hidden="true" text:string-value="ABC"/></text:p>"#)))
            .unwrap();
    let p = d.para_mut(StoryRef::Body, &Path::top(0)).unwrap();
    let a = p.text.find('A').unwrap();
    p.format(a, a + 2, &|c| c.hidden = None).unwrap();
    p.format(a + 1, a + 2, &|c| c.bold = Some(true)).unwrap();
    assert_eq!(text_in_sight(&d), ["AB"]);
    let expected = [(format!("ODFHIDDENTEXT true {condition}"), "C".to_string())];
    for _ in 0..2 {
        let xml = rebuilt(&d);
        assert_eq!(saved_states(&xml), [true]);
        d = import_flat(xml.as_bytes()).unwrap();
        assert!(hidden_texts(&d) == expected);
        assert_eq!(text_in_sight(&d), ["AB"]);
        assert_eq!(text_in_sight(&shown(&xml)), ["ABC"]);
    }
    // If all the letters are shown by hand, don't write an empty field after them.
    let p = d.para_mut(StoryRef::Body, &Path::top(0)).unwrap();
    p.format(0, p.text.len(), &|c| c.hidden = None).unwrap();
    let back = resaved(&d);
    assert_eq!(text_in_sight(&back), ["ABC"]);
    assert!(hidden_texts(&back).is_empty());
}

#[test]
fn an_object_in_place_of_the_last_letter_leaves_an_empty_field() {
    let mut d = import(&body(r#"<text:p><text:hidden-text text:condition="x" text:is-hidden="false">A</text:hidden-text></text:p>"#)).unwrap();
    let p = d.para_mut(StoryRef::Body, &Path::top(0)).unwrap();
    let a = p.text.find('A').unwrap();
    p.delete(a, a + 1).unwrap();
    let equation = InlineObject::Equation { linear: "n".into(), display: false, math: Default::default() };
    p.insert_object(a, equation, &CharProps::default()).unwrap();
    for _ in 0..2 {
        d = resaved(&d);
        assert_eq!(in_sight(&d), ["E"]);
        assert_eq!(hidden_texts(&d), [("ODFHIDDENTEXT false x".to_string(), String::new())]);
    }
}

#[test]
fn a_bound_whose_other_end_was_deleted_takes_no_text_into_hidden_text() {
    let mut d = import(&body(
        r#"<text:p>A<text:hidden-text text:condition="x" text:is-hidden="false" text:string-value="BC"/>DE</text:p><text:p>F</text:p>"#,
    ))
    .unwrap();
    let p = d.para_mut(StoryRef::Body, &Path::top(0)).unwrap();
    p.delete(p.text.find('C').unwrap(), p.text.find('E').unwrap()).unwrap();
    let back = resaved(&d);
    assert_eq!(back.plain_text(StoryRef::Body), "ABE\nF");
    assert!(hidden_texts(&back).is_empty());
}

#[test]
fn a_tracked_deletion_keeps_the_hidden_text_in_it() {
    let d = import(&body(r#"<text:tracked-changes xmlns:dc="http://purl.org/dc/elements/1.1/"><text:changed-region text:id="c1"><text:deletion><office:change-info><dc:creator>Ada</dc:creator><dc:date>2026-01-02T03:04:05</dc:date></office:change-info><text:p>one <text:hidden-text text:condition="x" text:is-hidden="false" text:string-value="two"/></text:p></text:deletion></text:changed-region></text:tracked-changes><text:p>A<text:change text:change-id="c1"/>B</text:p>"#)).unwrap();
    assert_eq!(d.body[0].as_para().unwrap().plain_text(), "Aone twoB");
}

/// An original ODT holding `text`, with a picture and a formula for its frames.
fn with_media(text: &str) -> Document {
    let content = format!(
        r#"<office:document-content {NS_T} xmlns:draw="urn:oasis:names:tc:opendocument:xmlns:drawing:1.0" xmlns:svg="urn:oasis:names:tc:opendocument:xmlns:svg-compatible:1.0" xmlns:xlink="http://www.w3.org/1999/xlink"><office:body><office:text>{text}</office:text></office:body></office:document-content>"#
    );
    let mut png = std::io::Cursor::new(Vec::new());
    image::RgbImage::new(1, 1).write_to(&mut png, image::ImageFormat::Png).unwrap();
    import(&crate::text::tests::zip_of(&[
        ("content.xml", content.as_bytes()),
        ("Pictures/p.png", png.get_ref()),
        ("Formula/content.xml", br#"<math xmlns="http://www.w3.org/1998/Math/MathML"><mi>n</mi></math>"#),
    ]))
    .unwrap()
}

/// A frame anchored as `anchor` says, holding a picture described as `alt`.
fn picture(anchor: &str, alt: &str) -> String {
    format!(r#"<draw:frame text:anchor-type={anchor}><draw:image xlink:href="Pictures/p.png"/><svg:desc>{alt}</svg:desc></draw:frame>"#)
}

const FORMULA: &str = r#"<draw:frame text:anchor-type="as-char"><draw:object xlink:href="./Formula"/></draw:frame>"#;

#[test]
fn a_picture_or_equation_joined_to_a_hidden_paragraph_stays_in_sight() {
    let draft = r#"<text:p>Draft<text:hidden-paragraph text:condition="x" text:is-hidden="true"/></text:p>"#;
    let image = picture(r#""as-char""#, "Map");
    let mut d = with_media(&format!("<text:p>{image}</text:p>{draft}<text:p>{FORMULA}</text:p>{draft}"));
    for i in [2, 0] {
        let end = d.body[i].as_para().unwrap().text.len();
        d.delete_range(&Pos::body(i, end), &Pos::body(i + 1, 0)).unwrap();
    }
    assert_eq!(in_sight(&d), ["P", "E"]);
    let text = d.plain_text(StoryRef::Body);
    assert_eq!(text.lines().filter(|s| s.ends_with("Draft")).count(), 2);
    for _ in 0..2 {
        let xml = rebuilt(&d);
        d = import_flat(xml.as_bytes()).unwrap();
        assert_eq!(in_sight(&d), ["P", "E"]);
        assert_eq!(d.plain_text(StoryRef::Body), text);
        assert_eq!(saved_states(&xml), [false, false]);
        assert_eq!(fields(&d), vec![("ODFHIDDENPARAGRAPH false x".to_string(), String::new()); 2]);
    }
}

#[test]
fn joining_paragraphs_keeps_each_pictures_and_equations_visibility() {
    let image = picture(r#""as-char""#, "Map");
    let mut d = with_media(&format!(
        r#"<text:p>Gate{image}{FORMULA}</text:p><text:p>Draft{image}{FORMULA}<text:hidden-paragraph text:condition="x" text:is-hidden="true"/></text:p>"#
    ));
    let end = d.body[0].as_para().unwrap().text.len();
    d.delete_range(&Pos::body(0, end), &Pos::body(1, 0)).unwrap();
    let check = |d: &Document| {
        assert_eq!(text_in_sight(d), ["Gate"]);
        let p = d.body[0].as_para().unwrap();
        let objects = p.object_offsets().into_iter().filter_map(|i| match p.object_at(i)? {
            InlineObject::Image { .. } => Some(('P', p.props_of_char(i).hidden == Some(true))),
            InlineObject::Equation { .. } => Some(('E', p.props_of_char(i).hidden == Some(true))),
            _ => None,
        });
        assert_eq!(objects.collect::<Vec<_>>(), [('P', false), ('E', false), ('P', true), ('E', true)]);
    };
    check(&d);
    for _ in 0..2 {
        d.kept.clear();
        let odt = export(&d).unwrap();
        assert_eq!(saved_states(&crate::text::tests::content_of(&odt)), [false]);
        d = import(&odt).unwrap();
        check(&d);
    }
    check(&resaved(&d));
}

#[test]
fn a_hidden_paragraph_hides_all_it_holds_until_its_condition_fails() {
    // Words, a picture in line with them, a hidden text, the marker, a formula and a floating picture.
    let para = |hidden: bool| {
        format!(
            r#"<text:p><text:bookmark text:name="route"/>Draft {}<text:hidden-text text:condition="y" text:is-hidden="false" text:string-value="route"/><text:hidden-paragraph text:condition="x" text:is-hidden="{hidden}"/>{FORMULA}{}</text:p>"#,
            picture(r#""as-char""#, "In line"),
            picture(r#""char""#, "Beside"),
        )
    };
    let d = with_media(&(para(true) + &para(false)));
    let mut edited = d.clone();
    let p = edited.para_mut(StoryRef::Body, &Path::top(0)).unwrap();
    p.format(0, p.text.len(), &|c| c.italic = Some(true)).unwrap();
    for d in [&d, &import(&export(&edited).unwrap()).unwrap(), &resaved(&d)] {
        assert_eq!(in_sight(d), ["", "TPTFEP"]);
        // Nothing left in sight, a field's bound neither, so it has no line.
        let p = d.body[0].as_para().unwrap();
        assert!(p.runs.iter().all(|r| r.props.hidden == Some(true)) && p.mark.hidden == Some(true));
    }
    let shown = shown(&rebuilt(&d));
    assert_eq!(in_sight(&shown), ["TPTFEP"; 2]);
    assert_ne!(shown.body[0].as_para().unwrap().mark.hidden, Some(true));
}

#[test]
fn a_picture_on_a_page_by_number_stays_in_sight_before_a_hidden_paragraph() {
    // §19.759: such a frame stands outside the paragraphs. The reader keeps it in the next one,
    // hidden here by a marker in it or by its section. It takes no line there.
    let (page, inside) = (picture(r#""page" text:anchor-page-number="1""#, "Page"), picture(r#""as-char""#, "Inside"));
    for next in [
        format!(r#"<text:p>{inside}<text:hidden-paragraph text:condition="x" text:is-hidden="true"/></text:p>"#),
        format!(r#"<text:section text:name="s" text:display="none"><text:p>{inside}</text:p></text:section>"#),
        r#"<text:section text:name="s" text:display="none"><text:p>Words</text:p></text:section>"#.into(),
    ] {
        let d = with_media(&format!("{page}{next}"));
        for d in [&d, &resaved(&d)] {
            let p = d.body[0].as_para().unwrap();
            let visible = craft_flow::flow_paras(d, p);
            let images: Vec<_> = visible
                .iter()
                .flat_map(|p| &p.inlines)
                .filter_map(|i| match i {
                    craft_flow::Inline::Image(img) => Some(img.alt.as_str()),
                    _ => None,
                })
                .collect();
            assert_eq!(images, ["Page"]);
            let html = craft_html::doc::export(d);
            assert!(html.contains(r#"alt="Page""#) && !html.contains(r#"alt="Inside""#));
            assert_eq!(p.mark.hidden, Some(true));
        }
    }
    // A visible object outside the paragraph isn't a reason to show the paragraph on save.
    let d = with_media(&format!(r#"{page}<text:p>Draft{inside}<text:hidden-paragraph text:condition="x" text:is-hidden="true"/></text:p>"#));
    let xml = rebuilt(&d);
    assert_eq!(saved_states(&xml), [true]);
    assert_eq!(in_sight(&import_flat(xml.as_bytes()).unwrap()), ["P"]);
}

#[test]
fn a_picture_in_a_hidden_section_looks_the_same_once_it_is_saved() {
    // A section hidden unconditionally (§19.802.6) hides its objects and their lines, even
    // when a field in it would show them.
    let picture = picture(r#""as-char""#, "Map");
    let marker = r#"<text:hidden-paragraph text:condition="x" text:is-hidden="true"/>"#;
    let d = with_media(&format!(
        r#"<text:section text:name="s" text:display="none"><text:p>Words {picture}</text:p><text:p>{picture}</text:p><text:p>Words {picture}{FORMULA}{marker}</text:p></text:section>"#
    ));
    let xml = rebuilt(&d);
    assert_eq!(saved_states(&xml), [true]);
    for d in [&d, &import_flat(xml.as_bytes()).unwrap(), &shown(&xml)] {
        let lines: Vec<_> = d.body.iter().map(|b| b.as_para().unwrap().mark.hidden != Some(true)).collect();
        assert_eq!((in_sight(d), lines), (vec![String::new(); 3], vec![false; 3]));
        assert_eq!(
            d.body
                .iter()
                .flat_map(|b| &b.as_para().unwrap().objects)
                .filter(|o| matches!(o, InlineObject::Image { .. } | InlineObject::Equation { .. }))
                .count(),
            4
        );
    }
}

#[test]
fn text_that_more_than_a_field_hides_stays_hidden_when_the_field_shows_it() {
    // By its section, with the section gone, and by its own formatting.
    let field = r#"<text:hidden-text text:condition="x" text:is-hidden="true" text:string-value="field"/>"#;
    let content = format!(
        r#"<office:document-content {NS_T}><office:automatic-styles><style:style style:name="T1" style:family="text"><style:text-properties text:display="none"/></style:style></office:automatic-styles><office:body><office:text><text:p><text:span text:style-name="T1">Own {field}</text:span></text:p><text:section text:name="s" text:display="none"><text:p>Words {field}</text:p><text:p>Words<text:hidden-paragraph text:condition="x" text:is-hidden="true"/></text:p></text:section></office:text></office:body></office:document-content>"#
    );
    let mut d = import(&package(&content, None)).unwrap();
    let check = |d: &Document| {
        assert_eq!(in_sight(d), ["", "", ""]);
        assert_eq!(d.plain_text(StoryRef::Body), "Own field\nWords field\nWords");
    };
    check(&d);
    for _ in 0..2 {
        let xml = rebuilt(&d);
        assert_eq!(saved_states(&xml), [true; 3]);
        d = import_flat(xml.as_bytes()).unwrap();
        check(&d);
        let off = shown(&xml);
        check(&off);
        assert_eq!(saved_states(&rebuilt(&off)), [false; 3]);
        // Conversely, removing the formatting alone still leaves the fields in force.
        let bare = xml.replace(r#" text:display="none""#, "");
        assert_eq!(text_in_sight(&import_flat(bare.as_bytes()).unwrap()), ["Own ", "Words ", ""]);
    }
}

#[test]
fn a_hidden_paragraph_keeps_the_hiding_of_just_one_span() {
    let content = format!(
        r#"<office:document-content {NS_T}><office:automatic-styles><style:style style:name="T1" style:family="text"><style:text-properties text:display="none"/></style:style></office:automatic-styles><office:body><office:text><text:p>A<text:span text:style-name="T1">B</text:span><text:hidden-text text:condition="x" text:is-hidden="true">C</text:hidden-text><text:hidden-paragraph text:condition="y" text:is-hidden="true"/></text:p></office:text></office:body></office:document-content>"#
    );
    let d = import(&package(&content, None)).unwrap();
    let xml = rebuilt(&resaved(&d));
    assert_eq!(saved_states(&xml), [true, true]);
    let off = shown(&xml);
    assert_eq!(off.plain_text(StoryRef::Body), "ABC");
    assert_eq!(text_in_sight(&off), ["AC"]);
}

#[test]
fn a_hidden_paragraph_includes_its_mark_unless_another_field_says_show() {
    // ODF 1.3 §7.7.11: a false condition wins even if it precedes the true one.
    let d = import(&body(r#"<text:p>Before<text:span><text:hidden-paragraph text:condition="x" text:is-hidden="true"/></text:span>After</text:p>
        <text:p><text:hidden-paragraph text:condition="y" text:is-hidden="false"/>Shown<text:hidden-paragraph text:condition="x" text:is-hidden="true"/></text:p>
        <text:p>Next</text:p>"#)).unwrap();
    let p = d.body[0].as_para().unwrap();
    assert_eq!(p.plain_text(), "BeforeAfter");
    assert!(p.runs.iter().all(|r| r.props.hidden == Some(true)));
    assert_eq!(p.mark.hidden, Some(true));
    // Locked: Word would put an error in place of a field that it doesn't know.
    assert!(p.objects.iter().all(|o| matches!(o, InlineObject::Field { locked: true, .. })));
    for (i, text) in [(1, "Shown"), (2, "Next")] {
        let p = d.body[i].as_para().unwrap();
        assert_eq!(p.plain_text(), text);
        assert_ne!(p.mark.hidden, Some(true));
        assert_ne!(p.props_of_char(p.text.find(text).unwrap()).hidden, Some(true));
    }
}

#[test]
fn formatting_a_paragraph_keeps_its_hidden_fields_and_conditions() {
    use crate::text::tests::content_of;

    let d = import(&body(r#"<text:p xmlns:of="urn:oasis:names:tc:opendocument:xmlns:of:1.2">A<text:hidden-text text:condition="of:3 &lt; 4" text:is-hidden="true" text:string-value="B">B</text:hidden-text>C</text:p>
        <text:p><text:hidden-paragraph text:condition="x" text:is-hidden="true"/>D</text:p>"#)).unwrap();
    let check_fields = |d: &Document| {
        let bytes = export(d).unwrap();
        let xml = content_of(&bytes);
        let root = craft_xml::Options::default().strict().parse(xml.as_bytes()).unwrap();
        let text = root.find("text:hidden-text").unwrap();
        assert_eq!(text.attr("text:condition"), Some("of:3 < 4"));
        assert_eq!(text.attr("text:is-hidden"), Some("true"));
        assert_eq!(root.find("text:hidden-paragraph").unwrap().attr("text:condition"), Some("x"));
        let of = Some("urn:oasis:names:tc:opendocument:xmlns:of:1.2");
        assert!(root.attr("xmlns:of") == of || root.descendants().any(|e| e.attr("xmlns:of") == of));
        import(&bytes).unwrap()
    };
    let mut d = check_fields(&d);
    for i in 0..2 {
        let p = d.para_mut(StoryRef::Body, &Path::top(i)).unwrap();
        p.format(0, p.text.len(), &|c| c.italic = Some(true)).unwrap();
    }
    let back = check_fields(&d);
    let p = back.body[0].as_para().unwrap();
    let q = back.body[1].as_para().unwrap();
    assert_eq!(p.plain_text(), "ABC");
    assert_eq!(q.plain_text(), "D");
    let b = p.props_of_char(p.text.find('B').unwrap());
    assert_eq!((b.hidden, b.italic), (Some(true), Some(true)));
    assert_eq!(q.mark.hidden, Some(true));
    assert_eq!(q.props_of_char(q.text.find('D').unwrap()).italic, Some(true));
}

#[test]
fn numeric_expressions_keep_their_cached_results_when_imported_and_rewritten() {
    let content = format!(
        r#"<office:document-content {NS_T} xmlns:of="urn:oasis:names:tc:opendocument:xmlns:of:1.2" xmlns:ooow="http://openoffice.org/2004/writer"><office:body><office:text>
          <text:p><text:expression text:formula="of:=3*4" office:value-type="float" office:value="99">99</text:expression></text:p>
          <text:p><text:expression text:formula="ooow:(2+5)" office:value-type="float" office:value="7">7</text:expression></text:p>
          <text:p><text:expression text:formula="of:=SUM([.A1:.A2])" office:value-type="float" office:value="45">45</text:expression></text:p>
          <text:p><text:expression text:formula="of:=2(3)" office:value-type="float" office:value="60">60</text:expression></text:p>
          <text:p>99</text:p>
          <text:p><text:page-number>3</text:page-number></text:p>
        </office:text></office:body></office:document-content>"#,
    );
    let doc = import(&package(&content, None)).unwrap();
    let expected: [(String, String); 3] = [("= 3*4".into(), "99".into()), ("= (2+5)".into(), "7".into()), ("PAGE".into(), "3".into())];
    assert_eq!(fields(&doc), expected);
    for (index, text) in [(2, "45"), (3, "60"), (4, "99")] {
        assert_eq!(doc.body[index].as_para().unwrap().text, text);
    }

    let rewritten = crate::text::tests::export_model(&doc).unwrap();
    let content = crate::text::tests::content_of(&rewritten);
    assert_eq!(content.matches("<text:expression ").count(), 2, "{content}");
    assert!(content.contains(r#"text:formula="of:=3*4" office:value-type="float" office:value="99">99</text:expression>"#));
    let reopened = import(&rewritten).unwrap();
    assert_eq!(fields(&reopened), expected);
}

#[test]
fn fields_open_as_fields_with_their_shown_text() {
    let d = import(&body(concat!(
        r#"<text:p>Page <text:page-number text:select-page="current">3</text:page-number> of <text:page-count>9</text:page-count>.</text:p>"#,
        r#"<text:p><text:date style:data-style-name="N1" text:date-value="2026-10-31">31/10/2026</text:date> <text:time>12:00</text:time></text:p>"#,
        r#"<text:p><text:title>My title</text:title>|<text:subject>Subj</text:subject>|<text:initial-creator>Ada</text:initial-creator>|<text:file-name>f.odt</text:file-name></text:p>"#,
        r#"<text:p>See <text:bookmark-ref text:reference-format="page" text:ref-name="intro">2</text:bookmark-ref> and <text:bookmark-ref text:reference-format="text" text:ref-name="intro">Intro</text:bookmark-ref></text:p>"#,
    )))
    .unwrap();
    let got = fields(&d);
    let want = [
        ("PAGE", "3"),
        ("NUMPAGES", "9"),
        ("DATE", "31/10/2026"),
        ("TIME", "12:00"),
        ("TITLE", "My title"),
        ("SUBJECT", "Subj"),
        ("AUTHOR", "Ada"),
        ("FILENAME", "f.odt"),
        ("PAGEREF intro \\h", "2"),
        ("REF intro \\h", "Intro"),
    ];
    assert_eq!(got.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect::<Vec<_>>(), want);
    // The text around the fields stays where it was.
    let p0 = d.body[0].as_para().unwrap();
    assert_eq!(p0.text.replace(craft_wordmodel::para::OBJ, "#"), "Page # of #.");
}

#[test]
fn numbered_bookmark_reference_modes_survive_an_edited_odt_round_trip() {
    use craft_wordmodel::StoryRef;

    // Original synthetic ODF with the bookmark on a child item whose label is "(1)" under "2.".
    let styles = format!(
        r#"<office:document-styles {NS_T}><office:styles><text:list-style style:name="Outline">
<text:list-level-style-number text:level="1" style:num-format="1" text:start-value="2" style:num-suffix="."/>
<text:list-level-style-number text:level="2" style:num-format="1" text:start-value="1" style:num-prefix="(" style:num-suffix=")"/>
</text:list-style></office:styles></office:document-styles>"#
    );
    let content = format!(
        r#"<office:document-content {NS_T}><office:body><office:text>
<text:list text:style-name="Outline"><text:list-item><text:p>Parent item</text:p><text:list><text:list-item><text:p><text:bookmark-start text:name="Mark"/>Child item<text:bookmark-end text:name="Mark"/></text:p></text:list-item></text:list></text:list-item></text:list>
<text:p>Standalone <text:bookmark-ref text:reference-format="number-no-superior" text:ref-name="Mark">(1)</text:bookmark-ref></text:p>
<text:p>Full <text:bookmark-ref text:reference-format="number-all-superior" text:ref-name="Mark">2(1)</text:bookmark-ref></text:p>
<text:p>Relative <text:bookmark-ref text:reference-format="number" text:ref-name="Mark">(1)</text:bookmark-ref></text:p>
<text:p>Page <text:bookmark-ref text:reference-format="page" text:ref-name="Mark">4</text:bookmark-ref> and <text:bookmark-ref text:reference-format="text" text:ref-name="Mark">Child item</text:bookmark-ref></text:p>
</office:text></office:body></office:document-content>"#
    );
    let mut d = import(&package(&content, Some(&styles))).unwrap();
    let expected = [
        (r"REF Mark \n \h", "(1)"),
        (r"REF Mark \w \h", "2(1)"),
        (r"REF Mark \r \h", "(1)"),
        (r"PAGEREF Mark \h", "4"),
        (r"REF Mark \h", "Child item"),
    ]
    .map(|(code, cache)| (code.to_string(), cache.to_string()));
    assert_eq!(fields(&d), expected);

    // Edit each reference paragraph so its fields are written from the model.
    let refs: Vec<_> = d
        .para_paths(StoryRef::Body)
        .into_iter()
        .filter(|path| d.para(StoryRef::Body, path).is_some_and(|p| p.objects.iter().any(|o| matches!(o, InlineObject::Field { .. }))))
        .collect();
    assert_eq!(refs.len(), 4);
    for path in &refs {
        d.para_mut(StoryRef::Body, path).unwrap().insert_text(0, "Edited ", &Default::default()).unwrap();
    }
    let saved = export(&d).unwrap();
    let xml = crate::text::tests::content_of(&saved);
    for mode in ["number-no-superior", "number-all-superior", "number", "page", "text"] {
        assert!(xml.contains(&format!(r#"text:reference-format="{mode}" text:ref-name="Mark""#)), "{xml}");
    }
    let back = import(&saved).unwrap();
    assert_eq!(fields(&back), expected);
    assert_eq!(back.bookmarks().iter().map(|(name, _)| name.as_str()).collect::<Vec<_>>(), ["Mark"]);
    let text: Vec<_> = refs.iter().map(|path| back.para(StoryRef::Body, path).unwrap().plain_text()).collect();
    assert_eq!(text, ["Edited Standalone (1)", "Edited Full 2(1)", "Edited Relative (1)", "Edited Page 4 and Child item"]);
}

#[test]
fn a_fixed_date_is_a_locked_field_and_unknown_fields_are_plain_text() {
    // A fixed date (§19.807 `text:fixed`) keeps what it shows: a locked field, written back fixed.
    let d = import(&body(r#"<text:p><text:date text:fixed="true">1 May</text:date>, <text:conditional-text text:condition="ooow:1" text:string-value-if-true="4" text:string-value-if-false="5">4</text:conditional-text>, <text:page-number text:select-page="next">5</text:page-number></text:p>"#)).unwrap();
    assert_eq!(fields(&d), [("DATE".to_string(), "1 May".to_string())]);
    let locked = d.body[0].as_para().unwrap().objects.iter().any(|o| matches!(o, InlineObject::Field { locked: true, .. }));
    assert!(locked);
    // Written back: with no picture to read its value under, as its text (a reader would show a
    // fixed date without a value as today's).
    let c = crate::text::tests::content_of(&crate::text::tests::export_model(&d).unwrap());
    assert!(!c.contains("<text:date") && c.contains("1 May"), "{c}");
    // With a picture, fixed at the value it shows (§19.871).
    let n = r#"xmlns:number="urn:oasis:names:tc:opendocument:xmlns:datastyle:1.0""#;
    let d = import(&package(
        &format!(
            r#"<office:document-content {NS_T} {n}><office:automatic-styles><number:date-style style:name="N1"><number:day/><number:text> </number:text><number:month number:style="long" number:textual="true"/><number:text> </number:text><number:year number:style="long"/></number:date-style><number:time-style style:name="N2"><number:hours number:style="long"/><number:text>:</number:text><number:minutes number:style="long"/></number:time-style></office:automatic-styles><office:body><office:text><text:p><text:date text:fixed="true" style:data-style-name="N1" text:date-value="2026-05-01">1 May 2026</text:date> <text:time text:fixed="true" style:data-style-name="N2" text:time-value="2026-05-01T14:30:00">14:30</text:time></text:p></office:text></office:body></office:document-content>"#
        ),
        None,
    ))
    .unwrap();
    let c = crate::text::tests::content_of(&crate::text::tests::export_model(&d).unwrap());
    assert!(c.contains(r#"text:date-value="2026-05-01""#) && c.contains(">1 May 2026</text:date>"), "{c}");
    assert!(c.contains(r#"text:time-value="1899-12-30T14:30:00""#) && c.contains(">14:30</text:time>"), "{c}");
    assert_eq!(c.matches(r#"text:fixed="true""#).count(), 2, "{c}");
    // A fixed date with neither a value nor text (LibreOffice's templates) shows the day: a
    // date field.
    let d = import(&body(r#"<text:p><text:date text:fixed="true"/>.</text:p>"#)).unwrap();
    assert_eq!(fields(&d).len(), 1);
}

fn field_para(parts: &[(&str, Option<&str>)]) -> std::sync::Arc<craft_wordmodel::Block> {
    // Text pieces, and fields given as (code, Some(result)).
    let mut p = Paragraph::new();
    for (s, field) in parts {
        match field {
            Some(result) => {
                p.text.push(craft_wordmodel::para::OBJ);
                p.objects.push(InlineObject::Field {
                    instr: s.to_string(),
                    result: result.to_string(),
                    locked: false,
                    dirty: false,
                    code: false,
                    form: String::new(),
                });
            }
            None => p.text.push_str(s),
        }
    }
    p.runs = vec![craft_wordmodel::para::Run { len: p.text.len(), props: Default::default() }];
    para_block(p)
}

#[test]
fn fields_round_trip() {
    let mut d = Document::new();
    d.body = vec![field_para(&[
        ("Page ", None),
        ("PAGE", Some("1")),
        (" of ", None),
        ("NUMPAGES", Some("2")),
        (" ", None),
        ("DATE \\@ \"d MMMM yyyy\"", Some("31 October 2026")),
        (" ", None),
        ("TITLE", Some("T")),
        (" ", None),
        ("PAGEREF intro \\h", Some("4")),
    ])];
    let xml = export(&d).unwrap();
    let back = import(&xml).unwrap();
    let got: Vec<String> = fields(&back).into_iter().map(|(c, _)| c).collect();
    // The date keeps its picture (as a date style).
    assert_eq!(got, ["PAGE", "NUMPAGES", "DATE \\@ \"d MMMM yyyy\"", "TITLE", "PAGEREF intro \\h"]);
    assert_eq!(back.body[0].as_para().unwrap().text.matches(craft_wordmodel::para::OBJ).count(), 5);
}

#[test]
fn a_field_odf_has_no_element_for_keeps_its_result_as_text() {
    let mut d = Document::new();
    d.body = vec![field_para(&[("x ", None), ("SECTIONPAGES", Some("7")), (" y", None)])];
    let back = import(&export(&d).unwrap()).unwrap();
    assert!(fields(&back).is_empty());
    assert_eq!(back.body[0].as_para().unwrap().text, "x 7 y");
}

#[test]
fn hostile_fields_do_not_panic() {
    // Unclosed, nested and empty fields, and a long reference name.
    let long = "n".repeat(100_000);
    for xml in [
        "<text:p><text:page-number>".to_string(),
        "<text:p><text:page-number><text:page-count>1</text:page-count></text:page-number></text:p>".to_string(),
        "<text:p><text:page-number/><text:bookmark-ref/></text:p>".to_string(),
        format!(r#"<text:p><text:bookmark-ref text:reference-format="page" text:ref-name="{long}">1</text:bookmark-ref></text:p>"#),
    ] {
        let d = import(&body(&xml)).unwrap();
        let _ = export(&d).unwrap();
    }
}

#[test]
fn an_element_inside_a_field_leaves_the_formatting_after_it_alone() {
    // A span inside a field was skipped at its start but still ended, popping the enclosing
    // span's formatting: the text after the field lost its bold.
    let content = format!(
        r#"<office:document-content {NS_T}><office:automatic-styles><style:style style:name="B" style:family="text"><style:text-properties fo:font-weight="bold"/></style:style></office:automatic-styles><office:body><office:text><text:p><text:span text:style-name="B">x<text:page-number><text:span>1</text:span></text:page-number>y</text:span></text:p></office:text></office:body></office:document-content>"#
    );
    let d = import(&package(&content, None)).unwrap();
    let p = d.body[0].as_para().unwrap();
    assert_eq!(fields(&d), [("PAGE".to_string(), "1".to_string())]);
    assert!(p.runs.iter().all(|r| r.props.bold == Some(true)), "{:?}", p.runs);
}

#[test]
fn a_paragraph_ending_inside_a_field_still_ends() {
    let d = import(&body("<text:p>a<text:page-number>1</text:p><text:p>b</text:p>")).unwrap();
    let texts: Vec<String> = d.body.iter().filter_map(|b| b.as_para()).map(|p| p.text.replace(craft_wordmodel::para::OBJ, "#")).collect();
    assert_eq!(texts, ["a#", "b"]);
}

#[test]
fn custom_properties_and_user_fields_are_docproperty_fields() {
    // A custom property (`meta:user-defined`) shown by `text:user-defined`, and a user field
    // (`text:user-field-decl`) shown by `text:user-field-get`: Word's custom document properties
    // and `DOCPROPERTY` fields.
    let meta = r#"<office:document-meta xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0" xmlns:meta="urn:oasis:names:tc:opendocument:xmlns:meta:1.0"><office:meta><meta:user-defined meta:name="Project" meta:value-type="string">Kiln</meta:user-defined><meta:user-defined meta:name="Budget" meta:value-type="float">1200.5</meta:user-defined></office:meta></office:document-meta>"#;
    let content = format!(
        r#"<office:document-content {NS_T}><office:body><office:text><text:user-field-decls><text:user-field-decl text:name="Owner" office:value-type="string" office:string-value="Ada"/></text:user-field-decls><text:p>For <text:user-defined text:name="Project">Kiln</text:user-defined> by <text:user-field-get text:name="Owner">Ada</text:user-field-get>.</text:p></office:text></office:body></office:document-content>"#
    );
    let pkg = crate::text::tests::zip_of(&[("content.xml", content.as_bytes()), ("meta.xml", meta.as_bytes())]);
    let d = crate::text::import(&pkg).unwrap();
    let props: Vec<(String, String, String)> = d.custom_props.iter().map(|p| (p.name.clone(), p.kind.clone(), p.value.clone())).collect();
    assert_eq!(
        props,
        [
            ("Project".into(), "lpwstr".into(), "Kiln".into()),
            ("Budget".into(), "r8".into(), "1200.5".into()),
            ("Owner".into(), "lpwstr".into(), "Ada".into())
        ]
    );
    let instrs: Vec<String> = d
        .body
        .iter()
        .filter_map(|b| b.as_para())
        .flat_map(|p| p.objects.iter())
        .filter_map(|o| if let craft_wordmodel::para::InlineObject::Field { instr, .. } = o { Some(instr.clone()) } else { None })
        .collect();
    assert_eq!(instrs, [r#"DOCPROPERTY "Project""#, r#"DOCPROPERTY "Owner""#]);
    // Saved: the properties in `meta.xml` with `text:user-defined` fields, the user field as one.
    let saved = crate::text::export(&d).unwrap();
    let m = crate::text::tests::entry(&saved, "meta.xml");
    assert!(m.contains(r#"<meta:user-defined meta:name="Budget" meta:value-type="float">1200.5</meta:user-defined>"#), "{m}");
    assert!(!m.contains(r#"meta:name="Owner""#), "{m}");
    let c = crate::text::tests::content_of(&saved);
    assert!(c.contains(r#"<text:user-defined text:name="Project">Kiln</text:user-defined>"#), "{c}");
    assert!(c.contains(r#"<text:user-field-get text:name="Owner">Ada</text:user-field-get>"#), "{c}");
    assert_eq!(crate::text::import(&saved).unwrap().custom_props.len(), 3);
}

#[test]
fn custom_date_properties_are_full_utc_dates() {
    for (v, kind, want) in [
        ("2026-11-01", "filetime", "2026-11-01T00:00:00Z"),
        ("2026-11-01T10:30:00", "filetime", "2026-11-01T10:30:00Z"),
        ("2026-11-01T10:30:00Z", "filetime", "2026-11-01T10:30:00Z"),
        ("soon", "lpwstr", "soon"),
    ] {
        let p = crate::text::fields::custom_prop("When", Some("date"), v).unwrap();
        assert_eq!((p.kind.as_str(), p.value.as_str()), (kind, want), "{v}");
    }
}

#[test]
fn bibliography_marks_are_citations_of_sources() {
    // `text:bibliography-mark`: a citation carrying its source, which becomes the document's.
    let content = format!(
        r#"<office:document-content {NS_T}><office:body><office:text><text:p>As shown <text:bibliography-mark text:identifier="Smi20" text:bibliography-type="book" text:author="Smith, Jane" text:title="Kilns" text:year="2020" text:publisher="Clay Press">[Smi20]</text:bibliography-mark>, and again <text:bibliography-mark text:identifier="Smi20" text:bibliography-type="book">[Smi20]</text:bibliography-mark>.</text:p></office:text></office:body></office:document-content>"#
    );
    let d = import(&package(&content, None)).unwrap();
    assert_eq!(d.sources.len(), 1);
    let s = &d.sources[0];
    assert_eq!(
        (s.tag.as_str(), s.kind.as_str(), s.author.as_str(), s.title.as_str(), s.year.as_str(), s.publisher.as_str()),
        ("Smi20", "book", "Smith, Jane", "Kilns", "2020", "Clay Press")
    );
    let fields: Vec<(String, String)> = d
        .body
        .iter()
        .filter_map(|b| b.as_para())
        .flat_map(|p| p.objects.iter())
        .filter_map(|o| if let InlineObject::Field { instr, result, .. } = o { Some((instr.clone(), result.clone())) } else { None })
        .collect();
    assert_eq!(fields, [("CITATION Smi20".to_string(), "[Smi20]".to_string()), ("CITATION Smi20".to_string(), "[Smi20]".to_string())]);
    let c = crate::text::tests::content_of(&export(&d).unwrap());
    assert!(
        c.contains(r#"<text:bibliography-mark text:identifier="Smi20" text:bibliography-type="book" text:author="Smith, Jane" text:title="Kilns" text:year="2020" text:publisher="Clay Press">[Smi20]</text:bibliography-mark>"#),
        "{c}"
    );
}

const VARIABLES: &str = r#"<text:variable-decls><text:variable-decl office:value-type="string" text:name="who"/></text:variable-decls><text:p>Set: <text:variable-set text:name="who" office:value-type="string" office:string-value="Ada &quot;AL&quot;">Ada "AL"</text:variable-set>. Hidden: <text:variable-set text:name="who" text:display="none" office:value-type="string" office:string-value="Grace"></text:variable-set>. Get: <text:variable-get text:name="who">Grace</text:variable-get>. Number: <text:variable-set text:name="n" office:value-type="float" office:value="42" text:display="none"/><text:variable-get text:name="n">42</text:variable-get>.</text:p>"#;

#[test]
fn variables_open_as_set_and_ref_fields() {
    let d = import(&body(VARIABLES)).unwrap();
    let want: Vec<(String, String)> = [
        (r#"SET who "Ada \"AL\"""#, ""),
        ("REF who", r#"Ada "AL""#),
        (r#"SET who "Grace""#, ""),
        ("REF who", "Grace"),
        (r#"SET n "42""#, ""),
        ("REF n", "42"),
    ]
    .into_iter()
    .map(|(a, b)| (a.to_string(), b.to_string()))
    .collect();
    assert_eq!(fields(&d), want);
    // The text around them, as LibreOffice shows it.
    assert_eq!(d.body[0].as_para().unwrap().text.replace(craft_wordmodel::para::OBJ, ""), "Set: . Hidden: . Get: . Number: .");
}

#[test]
fn variables_are_written_back_declared() {
    let d = import(&body(VARIABLES)).unwrap();
    let c = crate::text::tests::content_of(&crate::text::tests::export_model(&d).unwrap());
    for want in [
        r#"<text:variable-decls><text:variable-decl office:value-type="string" text:name="n"/><text:variable-decl office:value-type="string" text:name="who"/></text:variable-decls>"#,
        r#"<text:variable-set text:name="who" text:display="none" office:value-type="string" office:string-value="Ada &quot;AL&quot;"/>"#,
        r#"<text:variable-get text:name="who">Grace</text:variable-get>"#,
    ] {
        assert!(c.contains(want), "{want} in {c}");
    }
    assert_eq!(fields(&import(&crate::text::tests::export_model(&d).unwrap()).unwrap()), fields(&d));
}

#[test]
fn hostile_variables_never_panic() {
    let long = "v".repeat(100_000);
    for xml in [
        r#"<text:p><text:variable-set/><text:variable-get/></text:p>"#.to_string(),
        r#"<text:p><text:variable-set text:name="a b" office:string-value="x"/><text:variable-set text:name="q&quot;" office:string-value="x"/></text:p>"#.to_string(),
        format!(r#"<text:p><text:variable-set text:name="v" office:string-value="{long}"/></text:p>"#),
        r#"<text:p><text:variable-set text:name="v" text:formula="ooow:\\&quot;"><text:variable-set text:name="w"/></text:variable-set></text:p>"#.to_string(),
    ] {
        let d = import(&body(&xml)).unwrap();
        let _ = export(&d).unwrap();
    }
}

#[test]
fn a_date_in_the_locales_order_shows_so() {
    // LibreOffice's letters: year, month by name and day, `number:automatic-order`: shown in
    // the locale's order, "November 2, 2026" in US English.
    let styles = format!(
        r#"<office:document-styles {NS_T} xmlns:number="urn:oasis:names:tc:opendocument:xmlns:datastyle:1.0"><office:styles><number:date-style style:name="N112" number:automatic-order="true"><number:year number:style="long"/><number:month number:style="long" number:textual="true"/><number:day/></number:date-style><number:date-style style:name="N2" number:automatic-order="true"><number:day/><number:month/><number:year number:style="long"/></number:date-style></office:styles></office:document-styles>"#
    );
    let content = format!(
        r#"<office:document-content {NS_T}><office:body><office:text><text:p><text:date style:data-style-name="N112" text:date-value="2026-11-02">2026November2</text:date> <text:date style:data-style-name="N2" text:date-value="2026-11-02">2112026</text:date></text:p></office:text></office:body></office:document-content>"#
    );
    let d = import(&package(&content, Some(&styles))).unwrap();
    let codes: Vec<String> = fields(&d).into_iter().map(|(c, _)| c).collect();
    assert_eq!(codes, [r#"DATE \@ "MMMM d, yyyy""#, r#"DATE \@ "M/d/yyyy""#]);
}

#[test]
fn user_fields_stay_user_fields() {
    // LibreOffice's report templates: user fields (§7.4.7 `text:user-field-decl`, §7.4.9
    // `text:user-field-get`) are written back as such, not as document properties.
    let content = format!(
        r#"<office:document-content {NS_T}><office:body><office:text><text:user-field-decls><text:user-field-decl office:value-type="string" office:string-value="Group one" text:name="GroupField1"/><text:user-field-decl office:value-type="float" office:value="3" text:name="Count"/></text:user-field-decls><text:p>Group: <text:user-field-get text:name="GroupField1">Group one</text:user-field-get>, <text:user-field-get text:name="Count">3</text:user-field-get></text:p></office:text></office:body></office:document-content>"#
    );
    let d = import(&package(&content, None)).unwrap();
    assert!(d.custom_props.iter().all(|p| p.odf_user_field), "{:?}", d.custom_props);
    let saved = crate::text::tests::export_model(&d).unwrap();
    let c = crate::text::tests::content_of(&saved);
    assert!(c.contains(r#"<text:user-field-decl text:name="GroupField1" office:value-type="string" office:string-value="Group one"/>"#), "{c}");
    assert!(c.contains(r#"office:value-type="float" office:value="3""#), "{c}");
    assert!(c.contains(r#"<text:user-field-get text:name="GroupField1">Group one</text:user-field-get>"#), "{c}");
    let meta = crate::text::tests::entry(&saved, "meta.xml");
    assert!(!meta.contains("GroupField1"), "not a document property too: {meta}");
    let back = import(&saved).unwrap();
    assert_eq!(back.custom_props, d.custom_props);
}

#[test]
fn sender_fields_stay_fields() {
    // LibreOffice's letter and fax templates: the sender's details (§7.3.6), shown as last filled
    // in (WordCraft's `SENDER` field code), written back as the same fields.
    let d = import(&body(r#"<text:p><text:sender-firstname>Ada</text:sender-firstname> <text:sender-lastname>Lovelace</text:sender-lastname>, <text:sender-email>ada@example.org</text:sender-email></text:p>"#)).unwrap();
    assert_eq!(
        fields(&d),
        [("SENDER firstname".into(), "Ada".into()), ("SENDER lastname".into(), "Lovelace".into()), ("SENDER email".into(), "ada@example.org".into())]
    );
    let c = crate::text::tests::content_of(&export(&d).unwrap());
    assert!(
        c.contains("<text:sender-firstname>Ada</text:sender-firstname>") && c.contains("<text:sender-email>ada@example.org</text:sender-email>"),
        "{c}"
    );
}

#[test]
fn a_field_that_follows_the_document_says_so() {
    // §19.807: not fixed unless said; LibreOffice reads an author field without `text:fixed` as
    // fixed (an empty one stayed empty instead of showing the author), so WordCraft says it, as
    // LibreOffice does. Sender fields it writes without, and so does WordCraft.
    let d = import(&body(r#"<text:p><text:author-name text:fixed="false"/> <text:sender-firstname>Ann</text:sender-firstname></text:p>"#)).unwrap();
    let c = crate::text::tests::content_of(&export(&d).unwrap());
    assert!(c.contains(r#"<text:author-name text:fixed="false""#), "{c}");
    assert!(c.contains("<text:sender-firstname>Ann</text:sender-firstname>"), "{c}");
}
