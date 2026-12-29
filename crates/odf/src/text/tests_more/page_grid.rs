//! The grid lines and characters are set on: Word's document grid, ODF's layout grid.

use std::sync::Arc;

use craft_wordmodel::Document;
use craft_wordmodel::section::{DocGrid, DocGridType};
use craft_wordmodel::styles::{Style, StyleKind};

use crate::text::import;
use crate::text::tests::{NS_T, export_model, package, styles_of};

fn gridded(kind: DocGridType) -> Document {
    let mut d = Document::from_text("On the grid\nOff it\nIn a style off it\nOn it again");
    d.last_section.doc_grid = Some(DocGrid { kind, line_pitch: 15.6, char_space: 1024 });
    let sheet = Arc::make_mut(&mut d.styles);
    let mut off =
        Style { id: "Loose".into(), name: "Loose".into(), kind: StyleKind::Paragraph, based_on: Some("Normal".into()), ..Default::default() };
    off.para.snap_to_grid = Some(false);
    sheet.styles.push(off);
    for (i, (style, snap)) in [(None, None), (None, Some(false)), (Some("Loose"), None), (Some("Loose"), Some(true))].into_iter().enumerate() {
        let craft_wordmodel::Block::Para(p) = Arc::make_mut(&mut d.body[i]) else { panic!("a paragraph") };
        p.props.style = style.map(Into::into);
        p.props.snap_to_grid = snap;
    }
    d
}

/// Whether each paragraph's lines are on the grid.
fn snaps(d: &Document) -> Vec<bool> {
    d.body.iter().map(|b| d.styles.resolve_para(&b.as_para().unwrap().props).snap_to_grid).collect()
}

fn reopened(d: &Document) -> Document {
    import(&export_model(d).unwrap()).unwrap()
}

#[test]
fn a_pages_grid_is_kept() {
    for kind in [DocGridType::Lines, DocGridType::LinesAndChars, DocGridType::SnapToChars] {
        let d = gridded(kind);
        let (was, now) = (&d.last_section, reopened(&d).last_section);
        assert_eq!(now.doc_grid.unwrap().kind, kind);
        assert!((now.grid_line_pitch().unwrap() - 15.6).abs() < 0.05);
        let pitch = |s: &craft_wordmodel::SectionProps| s.grid_char_pitch(11.0).unwrap_or(0.0);
        assert!((pitch(&now) - pitch(was)).abs() < 0.05, "{kind:?}");
    }
    // Word's "no grid" is none.
    let d = gridded(DocGridType::Default);
    assert!(!styles_of(&export_model(&d).unwrap()).contains("layout-grid-mode"));
    assert_eq!(reopened(&d).last_section.doc_grid, None);
}

#[test]
fn paragraphs_off_the_grid_stay_off_it() {
    let mut d = gridded(DocGridType::Lines);
    assert_eq!(snaps(&d), [true, false, false, true]);
    assert_eq!(snaps(&reopened(&d)), snaps(&d));
    // The whole document off it, by its Normal style.
    Arc::make_mut(&mut d.styles).get_mut("Normal").unwrap().para.snap_to_grid = Some(false);
    assert_eq!(snaps(&d), [false, false, false, true]);
    assert_eq!(snaps(&reopened(&d)), snaps(&d));
}

#[test]
fn a_grid_without_standard_mode_has_square_cells() {
    let read = |mode: &str, default_layout: &str| {
        let styles = format!(
            r##"<office:document-styles {NS_T}><office:styles><style:default-style style:family="paragraph"><style:text-properties fo:font-size="10pt"/></style:default-style>{default_layout}</office:styles><office:automatic-styles><style:page-layout style:name="pm1"><style:page-layout-properties fo:page-width="8.5in" fo:page-height="11in" style:layout-grid-mode="{mode}" style:layout-grid-base-height="20pt" style:layout-grid-ruby-height="10pt" style:layout-grid-base-width="12pt"/></style:page-layout></office:automatic-styles><office:master-styles><style:master-page style:name="Standard" style:page-layout-name="pm1"/></office:master-styles></office:document-styles>"##
        );
        let content = format!(
            "<office:document-content {NS_T}><office:body><office:text><text:p>字</text:p></office:text></office:body></office:document-content>"
        );
        let sec = import(&package(&content, Some(&styles))).unwrap().last_section;
        (sec.grid_line_pitch(), sec.grid_char_pitch(10.0))
    };
    let standard = r#"<style:default-page-layout><style:page-layout-properties style:layout-grid-standard-mode="true"/></style:default-page-layout>"#;
    assert_eq!(read("both", standard), (Some(30.0), Some(12.0)));
    assert_eq!(read("both", ""), (Some(30.0), Some(20.0)));
    assert_eq!(read("line", ""), (Some(30.0), None));
    // LibreOffice states the measures of a grid that is off, too.
    assert_eq!(read("none", standard), (None, None));
}

#[test]
fn a_kept_page_layouts_grid_reads_the_same_again() {
    let file = |default_layout: &str| {
        let styles = format!(
            r##"<office:document-styles {NS_T}><office:styles>{default_layout}</office:styles><office:automatic-styles><style:page-layout style:name="pm1"><style:page-layout-properties fo:page-width="8.5in" fo:page-height="11in" style:layout-grid-mode="both" style:layout-grid-base-height="20pt" style:layout-grid-base-width="12pt"/></style:page-layout></office:automatic-styles><office:master-styles><style:master-page style:name="Standard" style:page-layout-name="pm1"/></office:master-styles></office:document-styles>"##
        );
        let content = format!(
            "<office:document-content {NS_T}><office:body><office:text><text:p>字</text:p></office:text></office:body></office:document-content>"
        );
        import(&package(&content, Some(&styles))).unwrap()
    };
    let mode = |m: &str| {
        format!(r#"<style:default-page-layout><style:page-layout-properties style:layout-grid-standard-mode="{m}"/></style:default-page-layout>"#)
    };
    let resaved = |d: &Document| import(&crate::text::export(d).unwrap()).unwrap().last_section.doc_grid.unwrap();
    for default_layout in [String::new(), mode("false"), mode("true")] {
        let mut d = file(&default_layout);
        assert_eq!(resaved(&d), d.last_section.doc_grid.unwrap(), "{default_layout}");
        // And one changed since: its cells are no longer square.
        d.last_section.doc_grid.as_mut().unwrap().line_pitch = 30.0;
        assert_eq!(resaved(&d), d.last_section.doc_grid.unwrap(), "changed: {default_layout}");
    }
}

#[test]
fn a_grids_character_pitch_is_measured_from_the_documents_text() {
    // With no size stated, and with one.
    for style in ["", r#"<style:style style:name="Standard" style:family="paragraph"><style:text-properties fo:font-size="16pt"/></style:style>"#] {
        let styles = format!(
            r##"<office:document-styles {NS_T}><office:styles>{style}</office:styles><office:automatic-styles><style:page-layout style:name="pm1"><style:page-layout-properties fo:page-width="8.5in" fo:page-height="11in" style:layout-grid-mode="both" style:layout-grid-base-height="20pt"/></style:page-layout></office:automatic-styles><office:master-styles><style:master-page style:name="Standard" style:page-layout-name="pm1"/></office:master-styles></office:document-styles>"##
        );
        let content = format!(
            "<office:document-content {NS_T}><office:body><office:text><text:p>字</text:p></office:text></office:body></office:document-content>"
        );
        let d = import(&package(&content, Some(&styles))).unwrap();
        let size = d.styles.resolve_char(None, &Default::default()).size;
        assert_eq!(d.last_section.grid_char_pitch(size), Some(20.0), "{style}");
    }
}

#[test]
fn a_style_without_a_parent_is_on_the_grid_as_the_default_style_is() {
    let para = |name: &str, props: &str| format!(r#"<style:style style:name="{name}" style:family="paragraph"{props}</style:style>"#);
    let snap = |on: bool| format!(r#"><style:paragraph-properties style:snap-to-layout-grid="{on}"/>"#);
    let styles = format!(
        "<office:document-styles {NS_T}><office:styles>{}{}{}{}{}</office:styles></office:document-styles>",
        para("Standard", &snap(false)),
        para("Mine", ">"),
        para("Under", r#" style:parent-style-name="Standard">"#),
        para("Heading_20_1", ">"),
        para("Off", &snap(false)),
    );
    let content = format!(
        r#"<office:document-content {NS_T}><office:automatic-styles>{}</office:automatic-styles><office:body><office:text><text:p text:style-name="Standard">a</text:p><text:p text:style-name="Mine">b</text:p><text:p text:style-name="Under">c</text:p><text:h text:style-name="Heading_20_1" text:outline-level="1">d</text:h><text:p text:style-name="Off">e</text:p><text:p text:style-name="P1">f</text:p></office:text></office:body></office:document-content>"#,
        para("P1", ">")
    );
    let d = import(&package(&content, Some(&styles))).unwrap();
    assert_eq!(snaps(&d), [false, true, false, true, false, true]);
    assert_eq!(snaps(&reopened(&d)), snaps(&d));
}
