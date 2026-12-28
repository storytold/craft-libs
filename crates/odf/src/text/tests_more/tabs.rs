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
        TabStop { pos: 36.0, align: TabAlign::Left, leader: TabLeader::None, align_char: None },
        TabStop { pos: 100.0, align: TabAlign::Center, leader: TabLeader::Dot, align_char: None },
        TabStop { pos: 200.0, align: TabAlign::Decimal, leader: TabLeader::MiddleDot, align_char: None },
        TabStop { pos: 300.0, align: TabAlign::Right, leader: TabLeader::Hyphen, align_char: None },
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
        r#"<office:document-styles {NS_T}><office:styles><style:style style:name="Indented" style:family="paragraph"><style:paragraph-properties fo:margin-left="0.5in"><style:tab-stops><style:tab-stop style:position="2in"/></style:tab-stops></style:paragraph-properties></style:style></office:styles></office:document-styles>"#
    );
    let content = format!(
        r#"<office:document-content {NS_T}><office:automatic-styles><style:style style:name="P1" style:family="paragraph" style:parent-style-name="Indented"><style:paragraph-properties><style:tab-stops><style:tab-stop style:position="3in"/></style:tab-stops></style:paragraph-properties></style:style></office:automatic-styles><office:body><office:text><text:p text:style-name="P1">a<text:tab/>b</text:p><text:p text:style-name="Indented">c<text:tab/>d</text:p></office:text></office:body></office:document-content>"#
    );
    // Measured from the indent, as the document says.
    let settings = settings_xml(true);
    let d = import(&crate::text::tests::zip_of(&[
        ("content.xml", content.as_bytes()),
        ("styles.xml", styles.as_bytes()),
        ("settings.xml", settings.as_bytes()),
    ]))
    .unwrap();
    let own = d.body[0].as_para().unwrap().props.tabs.clone().unwrap_or_default();
    assert_eq!(own.iter().map(|t| t.pos).collect::<Vec<_>>(), [252.0], "3in from a 0.5in indent");
    let style = d.styles.get("Indented").unwrap().para.tabs.clone().unwrap_or_default();
    assert_eq!(style.iter().map(|t| t.pos).collect::<Vec<_>>(), [180.0], "2in from the style's own 0.5in indent");
}

#[test]
fn tab_stops_and_other_paragraph_properties_together() {
    // The tab stops are a child of the paragraph properties; the background and contextual
    // spacing stay attributes of it.
    let mut p = Paragraph::with_text("a\tb", Default::default());
    p.props = ParaProps {
        tabs: Some(vec![TabStop { pos: 100.0, align: TabAlign::Left, leader: TabLeader::None, align_char: None }]),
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

/// Three paragraphs, the last two each with a character-aligned stop of its own on `ch` (as
/// escaped for XML), wordcraft#7291's file.
fn char_tabs(ch: &str) -> Vec<u8> {
    let style = |name: &str| {
        format!(
            r#"<style:style style:name="{name}" style:family="paragraph"><style:paragraph-properties><style:tab-stops><style:tab-stop style:position="2in" style:type="char" style:char="{ch}"/></style:tab-stops></style:paragraph-properties></style:style>"#
        )
    };
    let content = format!(
        r#"<office:document-content {NS_T}><office:automatic-styles>{}{}</office:automatic-styles><office:body><office:text><text:p>Opening</text:p><text:p text:style-name="P1">a<text:tab/>12:3</text:p><text:p text:style-name="P2">b<text:tab/>4:56</text:p></office:text></office:body></office:document-content>"#,
        style("P1"),
        style("P2")
    );
    with_settings(&content, Some(false))
}

/// The alignment characters of the tab stops of the body's paragraphs, in order.
fn align_chars(d: &Document) -> Vec<Option<char>> {
    d.body.iter().filter_map(|b| b.as_para()).flat_map(|p| p.props.tabs.clone().unwrap_or_default()).map(|t| t.align_char).collect()
}

#[test]
fn an_edited_paragraph_keeps_its_tab_alignment_character() {
    use craft_wordmodel::StoryRef;
    let mut d = import(&char_tabs(":")).unwrap();
    assert_eq!(align_chars(&d), [Some(':'), Some(':')]);
    // Typing at the start of the first tabbed paragraph: it is then written from the model.
    let path = d.para_paths(StoryRef::Body).into_iter().nth(1).unwrap();
    d.para_mut(StoryRef::Body, &path).unwrap().insert_text(0, "Edited ", &Default::default()).unwrap();
    let saved = export(&d).unwrap();
    let xml = crate::text::tests::content_of(&saved);
    assert!(!xml.contains(r#"style:char=".""#), "{xml}");
    let back = import(&saved).unwrap();
    assert_eq!(align_chars(&back), [Some(':'), Some(':')]);
    assert_eq!(tabs(&back).len(), 0, "the opening paragraph has no stop");
    // The decimal point is the stop with no character of its own, as every other format reads it.
    assert_eq!(align_chars(&import(&char_tabs(".")).unwrap()), [None, None]);
}

#[test]
fn a_tab_alignment_character_xml_reserves_is_written_escaped() {
    let mut d = import(&char_tabs("&amp;")).unwrap();
    let path = d.para_paths(craft_wordmodel::StoryRef::Body).into_iter().nth(2).unwrap();
    d.para_mut(craft_wordmodel::StoryRef::Body, &path).unwrap().insert_text(0, "Edited ", &Default::default()).unwrap();
    let back = import(&export(&d).unwrap()).unwrap();
    assert_eq!(align_chars(&back), [Some('&'), Some('&')]);
}
