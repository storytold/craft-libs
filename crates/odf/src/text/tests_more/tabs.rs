//! Tab stops (ODF 1.3 §17.7–17.8 `style:tab-stops`): position, alignment and leader, read from
//! paragraph styles and written back. A file whose `TabsRelativeToIndent` setting is on measures
//! them from the paragraph's indent (LibreOffice's default); otherwise from the margin, as Word.

use crate::text::tests::{NS_T, package};
use crate::text::{export, import};
use craft_wordmodel::props::{ParaProps, TabAlign, TabLeader, TabStop};
use craft_wordmodel::{Document, Paragraph, para_block};

const TABS: &str = r#"<style:tab-stops><style:tab-stop style:position="1in"/><style:tab-stop style:position="2in" style:type="center" style:leader-style="dotted" style:leader-text="."/><style:tab-stop style:position="3in" style:type="char" style:char="."/><style:tab-stop style:position="4in" style:type="right" style:leader-style="solid" style:leader-text="_"/><style:tab-stop style:position="5in" style:leader-text="-"/></style:tab-stops>"#;

/// A `settings.xml` saying whether tab stops are measured from the indent.
fn settings_xml(relative: bool) -> String {
    format!(
        r#"<office:document-settings xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0" xmlns:config="urn:oasis:names:tc:opendocument:xmlns:config:1.0"><office:settings><config:config-item-set config:name="ooo:configuration-settings"><config:config-item config:name="TabsRelativeToIndent" config:type="boolean">{relative}</config:config-item></config:config-item-set></office:settings></office:document-settings>"#
    )
}

fn with_settings(content: &str, relative: Option<bool>) -> Vec<u8> {
    let mut bytes = package(content, None);
    if let Some(r) = relative {
        // Re-pack with a settings.xml.
        let settings = settings_xml(r);
        let mut z = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        let o = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
        for (name, data) in [("mimetype", "application/vnd.oasis.opendocument.text"), ("content.xml", content), ("settings.xml", settings.as_str())] {
            z.start_file(name, o).unwrap();
            std::io::Write::write_all(&mut z, data.as_bytes()).unwrap();
        }
        bytes = z.finish().unwrap().into_inner();
    }
    bytes
}

fn content(indent: &str) -> String {
    format!(
        r#"<office:document-content {NS_T}><office:automatic-styles><style:style style:name="P1" style:family="paragraph"><style:paragraph-properties {indent}>{TABS}</style:paragraph-properties></style:style></office:automatic-styles><office:body><office:text><text:p text:style-name="P1">a	b</text:p></office:text></office:body></office:document-content>"#
    )
}

fn tabs(d: &Document) -> Vec<TabStop> {
    d.body[0].as_para().unwrap().props.tabs.clone().unwrap_or_default()
}

#[test]
fn tab_stops_are_read() {
    let d = import(&with_settings(&content(""), Some(false))).unwrap();
    let t = tabs(&d);
    assert_eq!(t.len(), 5);
    let pos: Vec<f32> = t.iter().map(|t| t.pos).collect();
    assert_eq!(pos, [72.0, 144.0, 216.0, 288.0, 360.0]);
    let kinds: Vec<(TabAlign, TabLeader)> = t.iter().map(|t| (t.align, t.leader)).collect();
    assert_eq!(
        kinds,
        [
            (TabAlign::Left, TabLeader::None),
            (TabAlign::Center, TabLeader::Dot),
            (TabAlign::Decimal, TabLeader::None),
            (TabAlign::Right, TabLeader::Underscore),
            // A leader text without a leader style draws no leader (§19.489: style none).
            (TabAlign::Left, TabLeader::None),
        ]
    );
}

#[test]
fn tabs_relative_to_the_indent_move_with_it() {
    // The document's own setting rules; without one (the standard doesn't say) from the margin.
    let first = |relative: Option<bool>| {
        let d = import(&with_settings(&content(r#"fo:margin-left="0.5in""#), relative)).unwrap();
        tabs(&d).first().map(|t| t.pos)
    };
    assert_eq!(first(Some(true)), Some(108.0));
    assert_eq!(first(Some(false)), Some(72.0));
    assert_eq!(first(None), Some(72.0));
}

#[test]
fn tab_stops_round_trip() {
    let want = vec![
        TabStop { pos: 36.0, align: TabAlign::Left, leader: TabLeader::None },
        TabStop { pos: 100.0, align: TabAlign::Center, leader: TabLeader::Dot },
        TabStop { pos: 200.0, align: TabAlign::Decimal, leader: TabLeader::MiddleDot },
        TabStop { pos: 300.0, align: TabAlign::Right, leader: TabLeader::Hyphen },
    ];
    let mut p = Paragraph::new();
    p.text = "a\tb".into();
    p.runs = vec![craft_wordmodel::para::Run { len: 3, props: Default::default() }];
    p.props = ParaProps { tabs: Some(want.clone()), indent_left: Some(18.0), ..Default::default() };
    let mut d = Document::new();
    d.body = vec![para_block(p)];
    let back = import(&export(&d).unwrap()).unwrap();
    assert_eq!(tabs(&back), want);
}

#[test]
fn clearing_an_inherited_tab_keeps_the_other_stops_and_the_style() {
    use craft_wordmodel::styles::{Style, StyleKind};

    // A synthetic style chain and per-position edits, as in a document read from DOCX.
    let decimal = TabStop { pos: 45.0, align: TabAlign::Decimal, leader: TabLeader::None };
    let right = TabStop { pos: 90.0, align: TabAlign::Right, leader: TabLeader::Dot };
    let clear = TabStop { align: TabAlign::Clear, ..decimal };
    let mut d = Document::new();
    for (id, parent, stop) in [("Rate", "Normal", decimal), ("Detail", "Rate", right), ("Net", "Detail", clear)] {
        std::sync::Arc::make_mut(&mut d.styles).upsert(Style {
            id: id.into(),
            name: id.into(),
            kind: StyleKind::Paragraph,
            based_on: Some(parent.into()),
            para: ParaProps { tabs: Some(vec![stop]), ..Default::default() },
            ..Default::default()
        });
    }
    let cases = [("Rate", true, vec![]), ("Detail", true, vec![right]), ("Detail", false, vec![decimal, right]), ("Net", false, vec![right])];
    d.body = cases
        .iter()
        .map(|(style, remove, _)| {
            let mut p = Paragraph::with_text("A\t1.2", Default::default());
            p.props.style = Some((*style).into());
            p.props.tabs = remove.then(|| vec![clear]);
            para_block(p)
        })
        .collect();
    for _ in 0..2 {
        d = import(&crate::text::tests::export_model(&d).unwrap()).unwrap();
        for (i, (style, remove, expected)) in cases.iter().enumerate() {
            let props = &d.body[i].as_para().unwrap().props;
            assert_eq!(props.style.as_deref(), Some(*style));
            assert_eq!(props.tabs.is_some(), *remove, "a style-only paragraph must still inherit");
            assert_eq!(d.styles.resolve_para(props).tabs, *expected, "paragraph {i}");
        }
        assert_eq!(d.styles.get("Detail").unwrap().based_on.as_deref(), Some("Rate"));
        assert_eq!(d.styles.get("Net").unwrap().based_on.as_deref(), Some("Detail"));
    }
}

#[test]
fn a_stop_added_to_a_full_inherited_list_survives_reopening() {
    use craft_wordmodel::styles::{Style, StyleKind};

    let stop = |pos: f32| TabStop { pos, align: TabAlign::Left, leader: TabLeader::None };
    let mut d = Document::new();
    let upsert = |d: &mut Document, id: &str, parent: &str, tabs: Vec<TabStop>| {
        std::sync::Arc::make_mut(&mut d.styles).upsert(Style {
            id: id.into(),
            name: id.into(),
            kind: StyleKind::Paragraph,
            based_on: Some(parent.into()),
            para: ParaProps { tabs: Some(tabs), ..Default::default() },
            ..Default::default()
        });
    };
    // Two styles give 128 stops: with the added one the list is as long as the reader takes.
    upsert(&mut d, "Half", "Normal", (1..=64).map(|i| stop(i as f32 * 10.0)).collect());
    upsert(&mut d, "Full", "Half", (1..=64).map(|i| stop(i as f32 * 10.0 - 5.0)).collect());
    upsert(&mut d, "More", "Full", vec![stop(650.0)]);
    d.body = ["Full", "More"]
        .iter()
        .map(|style| {
            let mut p = Paragraph::with_text("A\tB", Default::default());
            p.props.style = Some((*style).into());
            p.props.tabs = Some(vec![stop(650.0)]);
            para_block(p)
        })
        .collect();
    for _ in 0..2 {
        d = import(&crate::text::tests::export_model(&d).unwrap()).unwrap();
        for (i, style) in ["Full", "More"].iter().enumerate() {
            let resolved = d.styles.resolve_para(&d.body[i].as_para().unwrap().props).tabs;
            assert_eq!(resolved.len(), 129, "{style}");
            assert!(resolved.iter().any(|t| (t.pos - 650.0).abs() < 0.5), "{style} lost the added stop");
            assert!(resolved.iter().any(|t| (t.pos - 10.0).abs() < 0.5), "{style} lost its first inherited stop");
        }
        let more = d.styles.resolve_para(&ParaProps { style: Some("More".into()), ..Default::default() }).tabs;
        assert!(more.iter().any(|t| (t.pos - 650.0).abs() < 0.5), "the child style lost its added stop");
    }
}

/// A document with paragraph styles `styles` (name, parent, own stops) and a paragraph in each
/// style of `paras`, with its own stops. With an `indent` the paragraphs have it, and the file
/// measures the stops from it.
fn styled(styles: &[(&str, &str, Vec<TabStop>)], paras: &[(&str, Vec<TabStop>)], indent: Option<f32>) -> Document {
    use craft_wordmodel::styles::{Style, StyleKind};
    let mut d = Document::new();
    d.settings.odf = indent.map(|_| craft_wordmodel::OdfLayout { tabs_from_indent: true });
    for (id, parent, tabs) in styles {
        std::sync::Arc::make_mut(&mut d.styles).upsert(Style {
            id: (*id).into(),
            name: (*id).into(),
            kind: StyleKind::Paragraph,
            based_on: Some((*parent).into()),
            para: ParaProps { tabs: Some(tabs.clone()), ..Default::default() },
            ..Default::default()
        });
    }
    let para = |(style, own): &(&str, Vec<TabStop>)| {
        let mut p = Paragraph::with_text("A\tB", Default::default());
        p.props = ParaProps { style: Some((*style).into()), tabs: Some(own.clone()), indent_left: indent, ..Default::default() };
        para_block(p)
    };
    d.body = paras.iter().map(para).collect();
    d
}

/// The stops that each paragraph of the body ends up with.
fn resolved(d: &Document) -> Vec<Vec<TabStop>> {
    d.body.iter().map(|b| d.styles.resolve_para(&b.as_para().unwrap().props).tabs).collect()
}

#[test]
fn a_full_inherited_list_and_the_stops_added_to_it_come_back_whole() {
    let stop = |i: i32| TabStop { pos: i as f32 * 4.96, align: TabAlign::Left, leader: TabLeader::None };
    let full = |from: i32| (from..from + 64).map(stop).collect::<Vec<_>>();
    // To a tenth of a point: a stop measured from another indent may come back a rounding step off.
    let rounded = |tabs: &Vec<TabStop>| tabs.iter().map(|t| ((t.pos * 10.0).round() as i32, t.align, t.leader)).collect::<Vec<_>>();
    // Paragraphs that change two stops and add one, add 64, take a child style's 65, clear one of those.
    let changed = vec![TabStop { align: TabAlign::Right, ..stop(2) }, TabStop { leader: TabLeader::Dot, ..stop(3) }, stop(65)];
    let cleared = vec![TabStop { align: TabAlign::Clear, ..stop(1) }];
    let styles = [("Full", "Normal", full(1)), ("More", "Full", vec![stop(65)])];
    let paras = [("Full", changed), ("Full", full(65)), ("More", vec![]), ("More", cleared)];
    for indent in [None, Some(14.17)] {
        let mut d = styled(&styles, &paras, indent);
        let made: Vec<_> = resolved(&d).iter().map(rounded).collect();
        assert_eq!(made.iter().map(Vec::len).collect::<Vec<_>>(), [65, 128, 65, 64]);
        for _ in 0..2 {
            d = import(&crate::text::tests::export_model(&d).unwrap()).unwrap();
            assert_eq!(resolved(&d).iter().map(rounded).collect::<Vec<_>>(), made);
        }
    }
}

#[test]
fn a_list_longer_than_the_reader_takes_comes_back_whole() {
    let stop = |i: i32| TabStop { pos: i as f32 * 5.0, align: TabAlign::Left, leader: TabLeader::None };
    let full = |from: i32| (from..from + 64).map(stop).collect::<Vec<_>>();
    // Three styles that add 64 stops each. A paragraph and a child style add one to the stops of
    // two of them; over all three they clear 63 and add one. The last paragraph changes nothing.
    let edits: Vec<_> = (1..64).map(|i| TabStop { align: TabAlign::Clear, ..stop(i) }).chain([stop(193)]).collect();
    let styles = [
        ("One", "Normal", full(1)),
        ("Two", "One", full(65)),
        ("Three", "Two", full(129)),
        ("TwoMore", "Two", vec![stop(129)]),
        ("ThreeEdited", "Three", edits.clone()),
    ];
    let paras = [("Two", vec![stop(129)]), ("TwoMore", vec![]), ("Three", edits), ("ThreeEdited", vec![]), ("Three", vec![])];
    let mut d = styled(&styles, &paras, None);
    let made = resolved(&d);
    assert_eq!(made.iter().map(Vec::len).collect::<Vec<_>>(), [129, 129, 130, 130, 192]);
    for _ in 0..2 {
        d = import(&crate::text::tests::export_model(&d).unwrap()).unwrap();
        assert_eq!(resolved(&d), made);
    }
}

#[test]
fn a_long_list_starts_with_the_edited_stops() {
    // An older build keeps the first 64 stops of a list and inherits the rest.
    let stop = |i: i32| TabStop { pos: i as f32 * 10.0, align: TabAlign::Left, leader: TabLeader::None };
    let full = |from: i32| (from..from + 64).map(stop).collect::<Vec<_>>();
    let d = styled(&[("Full", "Normal", full(1)), ("Fuller", "Full", full(65))], &[("Full", full(65)), ("Fuller", vec![])], None);
    let bytes = crate::text::tests::export_model(&d).unwrap();
    for xml in [crate::text::tests::content_of(&bytes), crate::text::tests::styles_of(&bytes)] {
        let list = xml.split("<style:tab-stops>").find(|l| l.contains(r#""1280pt""#)).unwrap();
        let first = list.split(r#"style:position=""#).skip(1).take(64).map(|p| p.split("pt").next().unwrap().parse::<f32>().unwrap());
        assert_eq!(first.collect::<Vec<_>>(), full(65).iter().map(|t| t.pos).collect::<Vec<_>>());
    }
}

#[test]
fn a_cleared_stop_leaves_the_others_in_place_in_an_indented_document() {
    // The stops are measured from the indent, which only the document's defaults give.
    let [first, second] = [45.0, 90.0].map(|pos| TabStop { pos, align: TabAlign::Left, leader: TabLeader::None });
    let clear = TabStop { align: TabAlign::Clear, ..first };
    let mut d = styled(&[("Two", "Normal", vec![first, second])], &[("Two", vec![clear])], None);
    d.settings.odf = Some(craft_wordmodel::OdfLayout { tabs_from_indent: true });
    std::sync::Arc::make_mut(&mut d.styles).default_para.indent_left = Some(18.0);
    for _ in 0..2 {
        d = import(&crate::text::tests::export_model(&d).unwrap()).unwrap();
        assert_eq!(resolved(&d), [[second]]);
        assert_eq!(tabs(&d), [clear], "a stop that the list repeats from the style is not the paragraph's own");
    }
}

/// Paragraph style `id` of `d` with its own formatting changed by `f`, as an app edits it.
fn restyle(d: &mut Document, id: &str, f: impl Fn(&mut craft_wordmodel::styles::Style)) {
    let mut style = d.styles.get(id).unwrap().clone();
    f(&mut style);
    std::sync::Arc::make_mut(&mut d.styles).upsert(style);
}

#[test]
fn a_style_changed_after_opening_reaches_paragraphs_with_stops_of_their_own() {
    let stop = |pos: f32| TabStop { pos, align: TabAlign::Left, leader: TabLeader::None };
    let clear = TabStop { align: TabAlign::Clear, ..stop(45.0) };
    // One paragraph clears a stop of its style, one adds a stop, one has a child style that does,
    // and one has a stop of its own so near its style's second one that it is in place of that.
    let styles = [("Two", "Normal", vec![stop(45.0), stop(90.0)]), ("Child", "Two", vec![stop(200.0)])];
    let paras = [("Two", vec![clear]), ("Two", vec![stop(200.0)]), ("Child", vec![]), ("Two", vec![stop(90.25)])];
    // A save that leaves what nobody edited as it was read: the paragraphs, not the style.
    let reopened = |d: &Document| import(&export(d).unwrap()).unwrap();
    for tabs_from_indent in [false, true] {
        let mut d = styled(&styles, &paras, None);
        d.settings.odf = Some(craft_wordmodel::OdfLayout { tabs_from_indent });
        let shown = resolved(&d);
        d = reopened(&d);
        assert_eq!(resolved(&d), shown);
        // Another indent moves no stop, though a file may measure them from it.
        restyle(&mut d, "Two", |s| s.para.indent_left = Some(36.0));
        d = reopened(&d);
        assert_eq!(resolved(&d), shown);
        // The style's second stop moves and is a right one now, and it has a new one.
        let moved = TabStop { align: TabAlign::Right, ..stop(100.0) };
        restyle(&mut d, "Two", |s| s.para.tabs = Some(vec![stop(45.0), moved, stop(300.0)]));
        let added = vec![stop(45.0), moved, stop(200.0), stop(300.0)];
        let shown = [vec![moved, stop(300.0)], added.clone(), added, vec![stop(45.0), stop(90.25), moved, stop(300.0)]];
        assert_eq!(resolved(&d), shown);
        assert_eq!(resolved(&reopened(&d)), shown);
    }
}

/// Paragraph properties with a list of stops `at` these points.
fn list_of(at: &[f32]) -> String {
    let stops: String = at.iter().map(|p| format!(r#"<style:tab-stop style:position="{p}pt"/>"#)).collect();
    format!("<style:paragraph-properties><style:tab-stops>{stops}</style:tab-stops></style:paragraph-properties>")
}

#[test]
fn a_kept_list_of_stops_follows_its_style_and_all_else_stays_as_read() {
    // `x:odd` tells markup written as read. A paragraph that lists one of its style's two stops:
    // in the body, a table, a list, an index, a note and a header. The last one has no list.
    let auto = format!(r#"<style:style style:name="P1" style:family="paragraph" style:parent-style-name="Two">{}</style:style>"#, list_of(&[90.0]));
    let p = r#"<text:p text:style-name="P1" x:odd="1">a</text:p>"#;
    let note = format!(
        r#"<text:p x:odd="1"><text:note text:note-class="footnote"><text:note-citation>1</text:note-citation><text:note-body>{p}</text:note-body></text:note></text:p>"#
    );
    let content = format!(
        r#"<office:document-content {NS_T} xmlns:x="urn:example:x"><office:automatic-styles>{auto}</office:automatic-styles><office:body><office:text>{p}<table:table><table:table-column/><table:table-row><table:table-cell>{p}</table:table-cell></table:table-row></table:table><text:list><text:list-item>{p}</text:list-item></text:list><text:table-of-content text:name="C"><text:index-body>{p}</text:index-body></text:table-of-content>{note}<text:p text:style-name="Two" x:odd="1">b</text:p></office:text></office:body></office:document-content>"#
    );
    let styles = format!(
        r#"<office:document-styles {NS_T} xmlns:x="urn:example:x"><office:styles><style:style style:name="Two" style:family="paragraph">{}</style:style></office:styles><office:automatic-styles><style:page-layout style:name="L1"/>{auto}</office:automatic-styles><office:master-styles><style:master-page style:name="Standard" style:page-layout-name="L1"><style:header>{p}</style:header></style:master-page></office:master-styles></office:document-styles>"#,
        list_of(&[45.0, 90.0])
    );
    let mut d = import(&package(&content, Some(&styles))).unwrap();
    let parts = |saved: &[u8]| [crate::text::tests::content_of(saved), crate::text::tests::styles_of(saved)];
    // The style in another size and with an indent, from which this file doesn't measure stops.
    restyle(&mut d, "Two", |s| (s.chr.size, s.para.indent_left) = (Some(20.0), Some(36.0)));
    for xml in parts(&export(&d).unwrap()) {
        assert!(xml.contains(&auto), "{xml}");
    }
    // The style with a third stop, which every paragraph shows, before the save and after it.
    restyle(&mut d, "Two", |s| s.para.tabs.as_mut().unwrap().push(TabStop { pos: 300.0, align: TabAlign::Left, leader: TabLeader::None }));
    let with_new_stop = |d: &Document| {
        let mut n = 0;
        for b in d.body.iter().chain(d.parts.values().flat_map(|part| &part.blocks)) {
            craft_wordmodel::walk::each_para(b, 0, &mut |p| n += usize::from(d.styles.resolve_para(&p.props).tabs.iter().any(|t| t.pos == 300.0)));
        }
        n
    };
    assert_eq!(with_new_stop(&d), 7);
    let saved = export(&d).unwrap();
    assert_eq!(with_new_stop(&import(&saved).unwrap()), 7);
    assert_eq!(parts(&saved).map(|xml| xml.matches("x:odd=").count()), [7, 1]);
}

#[test]
fn a_kept_list_is_written_anew_from_the_indent_of_its_paragraph_style() {
    // Stops at 45 and 90 pt, measured from the style's 36 pt; the paragraph lists the second one.
    // A character style has the same name.
    let two = list_of(&[9.0, 54.0]).replace("<style:paragraph-properties>", r#"<style:paragraph-properties fo:margin-left="36pt">"#);
    let styles = format!(
        r#"<office:document-styles {NS_T}><office:styles><style:style style:name="Two" style:family="text"/><style:style style:name="Two" style:family="paragraph">{two}</style:style></office:styles></office:document-styles>"#
    );
    let content = format!(
        r#"<office:document-content {NS_T}><office:automatic-styles><style:style style:name="P1" style:family="paragraph" style:parent-style-name="Two">{}</style:style></office:automatic-styles><office:body><office:text><text:p text:style-name="P1">a</text:p></office:text></office:body></office:document-content>"#,
        list_of(&[54.0])
    );
    let settings = settings_xml(true);
    let parts = [("content.xml", content.as_bytes()), ("styles.xml", styles.as_bytes()), ("settings.xml", settings.as_bytes())];
    let mut d = import(&crate::text::tests::zip_of(&parts)).unwrap();
    let [second, third] = [90.0, 300.0].map(|pos| TabStop { pos, align: TabAlign::Left, leader: TabLeader::None });
    assert_eq!(resolved(&d), [[second]]);
    restyle(&mut d, "Two", |s| s.para.tabs.as_mut().unwrap().push(third));
    assert_eq!(resolved(&import(&export(&d).unwrap()).unwrap()), [[second, third]]);
}

#[test]
fn kept_lists_in_styles_of_one_name_in_two_files_stay_apart() {
    // content.xml and styles.xml may each have an automatic style P1 (ODF 1.3 §19.502.2). The
    // header's adds a stop to its style's one, the body's has another in place of it.
    let p1 =
        |at: &[f32]| format!(r#"<style:style style:name="P1" style:family="paragraph" style:parent-style-name="One">{}</style:style>"#, list_of(at));
    let p = r#"<text:p text:style-name="P1">a</text:p>"#;
    let content = format!(
        r#"<office:document-content {NS_T}><office:automatic-styles>{}</office:automatic-styles><office:body><office:text>{p}</office:text></office:body></office:document-content>"#,
        p1(&[200.0])
    );
    let styles = format!(
        r#"<office:document-styles {NS_T}><office:styles><style:style style:name="One" style:family="paragraph">{}</style:style></office:styles><office:automatic-styles><style:page-layout style:name="L1"/>{}</office:automatic-styles><office:master-styles><style:master-page style:name="Standard" style:page-layout-name="L1"><style:header>{p}</style:header></style:master-page></office:master-styles></office:document-styles>"#,
        list_of(&[45.0]),
        p1(&[45.0, 250.0])
    );
    let mut d = import(&package(&content, Some(&styles))).unwrap();
    let in_header = |d: &Document| {
        let p = d.parts.values().flat_map(|part| &part.blocks).find_map(|b| b.as_para()).unwrap();
        d.styles.resolve_para(&p.props).tabs.iter().map(|t| t.pos).collect::<Vec<_>>()
    };
    assert_eq!(in_header(&d), [45.0, 250.0]);
    restyle(&mut d, "One", |s| s.para.tabs.as_mut().unwrap().push(TabStop { pos: 300.0, align: TabAlign::Left, leader: TabLeader::None }));
    let saved = export(&d).unwrap();
    let (content, styles) = (crate::text::tests::content_of(&saved), crate::text::tests::styles_of(&saved));
    assert!(content.contains(&p1(&[200.0, 300.0])), "{content}");
    assert!(styles.contains(&p1(&[45.0, 250.0, 300.0])), "{styles}");
    assert_eq!(in_header(&import(&saved).unwrap()), [45.0, 250.0, 300.0]);
}

#[test]
fn a_listed_stop_stays_wherever_it_is_in_a_long_list() {
    // A list longer than the reader takes and in no order: two of its style's three stops are last.
    let long: Vec<f32> = (0..140).map(|i| 200.0 + 5.0 * i as f32).chain([90.0, 45.0]).collect();
    let content = format!(
        r#"<office:document-content {NS_T}><office:automatic-styles><style:style style:name="P1" style:family="paragraph" style:parent-style-name="Three">{}</style:style></office:automatic-styles><office:body><office:text><text:p text:style-name="P1">a</text:p></office:text></office:body></office:document-content>"#,
        list_of(&long)
    );
    let styles = format!(
        r#"<office:document-styles {NS_T}><office:styles><style:style style:name="Three" style:family="paragraph">{}</style:style></office:styles></office:document-styles>"#,
        list_of(&[45.0, 90.0, 135.0])
    );
    let d = import(&package(&content, Some(&styles))).unwrap();
    let near: Vec<f32> = resolved(&d)[0].iter().map(|t| t.pos).filter(|p| *p < 200.0).collect();
    assert_eq!(near, [45.0, 90.0]);
}

#[test]
fn a_list_shows_as_it_is_where_stops_are_close_together() {
    // The model takes stops less than half a point apart for one. Each list repeats a stop of its
    // style, two of them a rounding step off, and has another stop about that near: the style's
    // other one, which the list replaces or clears, or one that the list adds.
    for (style, list) in [(vec![45.0, 45.51], vec![45.48]), (vec![45.0, 45.49], vec![45.51]), (vec![45.0], vec![45.0, 45.3])] {
        let content = format!(
            r#"<office:document-content {NS_T}><office:automatic-styles><style:style style:name="P1" style:family="paragraph" style:parent-style-name="Two">{}</style:style></office:automatic-styles><office:body><office:text><text:p text:style-name="P1">a</text:p></office:text></office:body></office:document-content>"#,
            list_of(&list)
        );
        let styles = format!(
            r#"<office:document-styles {NS_T}><office:styles><style:style style:name="Two" style:family="paragraph">{}</style:style></office:styles></office:document-styles>"#,
            list_of(&style)
        );
        let d = import(&package(&content, Some(&styles))).unwrap();
        assert_eq!(resolved(&d)[0].iter().map(|t| t.pos).collect::<Vec<_>>(), list, "in a style with {style:?}");
    }
}

#[test]
fn hostile_tab_stops_are_bounded() {
    let many: String = (0..5000).map(|i| format!(r#"<style:tab-stop style:position="{i}pt"/>"#)).collect();
    let xml = format!(
        r#"<office:document-content {NS_T}><office:automatic-styles><style:style style:name="P1" style:family="paragraph"><style:paragraph-properties><style:tab-stops>{many}<style:tab-stop style:position="1e30in"/><style:tab-stop style:position="NaNpt"/><style:tab-stop/></style:tab-stops></style:paragraph-properties></style:style></office:automatic-styles><office:body><office:text><text:p text:style-name="P1">x</text:p></office:text></office:body></office:document-content>"#
    );
    let d = import(&package(&xml, None)).unwrap();
    let t = tabs(&d);
    assert!(t.len() <= 64, "{}", t.len());
    assert!(t.iter().all(|t| t.pos.is_finite() && t.pos.abs() <= 1584.0));
    let _ = export(&d).unwrap();
    // Nor does an empty list make a clear for each stop of a chain of full styles.
    let full =
        |from: i32| (from..from + 64).map(|i| TabStop { pos: i as f32 * 5.0, align: TabAlign::Left, leader: TabLeader::None }).collect::<Vec<_>>();
    let clears = [full(1), full(65), full(129)].concat().into_iter().map(|t| TabStop { align: TabAlign::Clear, ..t }).collect();
    let styles = [("One", "Normal", full(1)), ("Two", "One", full(65)), ("Three", "Two", full(129))];
    let d = import(&export(&styled(&styles, &[("Three", clears)], None)).unwrap()).unwrap();
    assert!(tabs(&d).len() <= 64, "{}", tabs(&d).len());
}

#[test]
fn the_default_tab_interval_round_trips() {
    let styles = format!(
        r#"<office:document-styles {NS_T}><office:styles><style:default-style style:family="paragraph"><style:paragraph-properties style:tab-stop-distance="0.5in"/></style:default-style></office:styles></office:document-styles>"#
    );
    let content = format!(
        r#"<office:document-content {NS_T}><office:body><office:text><text:p>x</text:p></office:text></office:body></office:document-content>"#
    );
    let mut d = import(&package(&content, Some(&styles))).unwrap();
    assert_eq!(d.settings.default_tab, 36.0);
    d.settings.default_tab = 28.35;
    let back = import(&export(&d).unwrap()).unwrap();
    assert!((back.settings.default_tab - 28.35).abs() < 0.01, "{}", back.settings.default_tab);
}

#[test]
fn tabs_are_measured_from_the_indent_a_style_gives() {
    // A paragraph whose own (automatic) style holds the tab stop and whose named style holds
    // the indent, as LibreOffice writes table of contents entries: the stop is from the indent.
    let styles = format!(
        r#"<office:document-styles {NS_T}><office:styles>
        <style:style style:name="Indented" style:family="paragraph"><style:paragraph-properties fo:margin-left="0.5in"><style:tab-stops><style:tab-stop style:position="2in"/></style:tab-stops></style:paragraph-properties></style:style>
        <style:style style:name="Child" style:family="paragraph" style:parent-style-name="Indented"><style:paragraph-properties><style:tab-stops><style:tab-stop style:position="3in"/></style:tab-stops></style:paragraph-properties></style:style>
        </office:styles></office:document-styles>"#
    );
    let content = format!(
        r#"<office:document-content {NS_T}><office:automatic-styles><style:style style:name="P1" style:family="paragraph" style:parent-style-name="Indented"><style:paragraph-properties><style:tab-stops><style:tab-stop style:position="3in"/></style:tab-stops></style:paragraph-properties></style:style></office:automatic-styles><office:body><office:text><text:p text:style-name="P1">a<text:tab/>b</text:p><text:p text:style-name="Indented">c<text:tab/>d</text:p><text:p text:style-name="Child">e<text:tab/>f</text:p></office:text></office:body></office:document-content>"#
    );
    // Measured from the indent, as the document says.
    let settings = settings_xml(true);
    let d = import(&crate::text::tests::zip_of(&[
        ("content.xml", content.as_bytes()),
        ("styles.xml", styles.as_bytes()),
        ("settings.xml", settings.as_bytes()),
    ]))
    .unwrap();
    let props = &d.body[0].as_para().unwrap().props;
    // The automatic list replaces the named one, at the positions measured from the margin.
    let own = d.styles.resolve_para(props).tabs;
    assert_eq!(own.iter().map(|t| t.pos).collect::<Vec<_>>(), [252.0], "3in from a 0.5in indent");
    assert_eq!(tabs(&d).iter().map(|t| (t.pos, t.align)).collect::<Vec<_>>(), [(252.0, TabAlign::Left), (180.0, TabAlign::Clear)]);
    let style = d.styles.get("Indented").unwrap().para.tabs.clone().unwrap_or_default();
    assert_eq!(style.iter().map(|t| t.pos).collect::<Vec<_>>(), [180.0], "2in from the style's own 0.5in indent");
    // The same replacement in a named child uses the same inherited indent, in both directions.
    let back = import(&crate::text::tests::export_model(&d).unwrap()).unwrap();
    for doc in [&d, &back] {
        assert_eq!(doc.styles.resolve_para(&doc.body[2].as_para().unwrap().props).tabs, own);
    }
}

#[test]
fn a_style_without_a_parent_measures_its_tabs_from_the_default_styles_indent() {
    // Every list has one stop, 72 pt from the indent. The default style's indent is 18 pt;
    // Standard's 36 pt count only for the styles that are based on it.
    let tab =
        r#"<style:paragraph-properties><style:tab-stops><style:tab-stop style:position="72pt"/></style:tab-stops></style:paragraph-properties>"#;
    let styles = format!(
        r#"<office:document-styles {NS_T}><office:styles>
        <style:default-style style:family="paragraph"><style:paragraph-properties fo:margin-left="18pt"/></style:default-style>
        <style:style style:name="Standard" style:family="paragraph"><style:paragraph-properties fo:margin-left="36pt"/></style:style>
        <style:style style:name="Free" style:family="paragraph">{tab}</style:style>
        <style:style style:name="Based" style:family="paragraph" style:parent-style-name="Standard">{tab}</style:style>
        </office:styles></office:document-styles>"#
    );
    let content = format!(
        r#"<office:document-content {NS_T}><office:automatic-styles><style:style style:name="P1" style:family="paragraph" style:parent-style-name="Free">{tab}</style:style><style:style style:name="P2" style:family="paragraph" style:parent-style-name="Based">{tab}</style:style></office:automatic-styles><office:body><office:text><text:p text:style-name="P1">a</text:p><text:p text:style-name="Free">b</text:p><text:p text:style-name="P2">c</text:p><text:p text:style-name="Based">d</text:p></office:text></office:body></office:document-content>"#
    );
    let settings = settings_xml(true);
    let d = import(&crate::text::tests::zip_of(&[
        ("content.xml", content.as_bytes()),
        ("styles.xml", styles.as_bytes()),
        ("settings.xml", settings.as_bytes()),
    ]))
    .unwrap();
    let back = import(&crate::text::tests::export_model(&d).unwrap()).unwrap();
    for doc in [&d, &back] {
        let from_margin: Vec<Vec<f32>> = resolved(doc).iter().map(|tabs| tabs.iter().map(|t| t.pos).collect()).collect();
        assert_eq!(from_margin, [[90.0], [90.0], [108.0], [108.0]]);
    }
}

#[test]
fn tab_stops_and_other_paragraph_properties_together() {
    // The tab stops are a child of the paragraph properties; the background and contextual
    // spacing stay attributes of it.
    let mut p = Paragraph::with_text("a\tb", Default::default());
    p.props = ParaProps {
        tabs: Some(vec![TabStop { pos: 100.0, align: TabAlign::Left, leader: TabLeader::None }]),
        shading: Some(craft_wordmodel::props::Rgb(200, 220, 240)),
        contextual_spacing: Some(true),
        ..Default::default()
    };
    let mut d = Document::new();
    d.body = vec![para_block(p)];
    let back = import(&export(&d).unwrap()).unwrap();
    let props = &back.body[0].as_para().unwrap().props;
    assert_eq!(props.tabs.as_ref().map(|t| t.iter().map(|t| t.pos).collect::<Vec<_>>()), Some(vec![100.0]));
    assert_eq!((props.shading, props.contextual_spacing), (Some(craft_wordmodel::props::Rgb(200, 220, 240)), Some(true)));
}

#[test]
fn tabs_measured_from_the_indent_are_written_so() {
    // A file measuring tabs from the indent (LibreOffice's own) is written back so, its stops
    // from the indent again: LibreOffice's default stops then count from the indent as before
    // (measured: with the setting false they moved to the margin's grid).
    let d = import(&with_settings(&content(r#"fo:margin-left="0.5in""#), Some(true))).unwrap();
    assert!(d.settings.odf.is_some_and(|o| o.tabs_from_indent));
    let saved = export(&d).unwrap();
    let s = crate::text::tests::entry(&saved, "settings.xml");
    assert!(s.contains(r#"config:name="TabsRelativeToIndent" config:type="boolean">true<"#), "{s}");
    let c = crate::text::tests::content_of(&saved);
    assert!(c.contains(r#"style:position="1in""#) || c.contains(r#"style:position="72pt""#), "{c}");
    let back = import(&saved).unwrap();
    assert_eq!(tabs(&back).first().map(|t| t.pos), Some(108.0));
    // One measuring them from the margin stays so.
    let d = import(&with_settings(&content(r#"fo:margin-left="0.5in""#), Some(false))).unwrap();
    let s = crate::text::tests::entry(&export(&d).unwrap(), "settings.xml");
    assert!(s.contains(r#"config:name="TabsRelativeToIndent" config:type="boolean">false<"#), "{s}");
}
