//! A line numbering start other than 1 (ODF 1.3 §20.315 `text:line-number` on the first
//! paragraph's `style:paragraph-properties`): read into the first section's start, and written
//! from it. storytold/wordcraft#7278.

use crate::text::tests::{NS_T, content_of, export_model, package};
use crate::text::{export, import};
use craft_wordmodel::section::{LineNumberRestart, LineNumbering};
use craft_wordmodel::{Document, Paragraph, Pos, para_block};

fn open(restart_on_page: bool, props: &str) -> Document {
    let styles = format!(
        r#"<office:document-styles {NS_T}><office:styles><text:linenumbering-configuration text:number-lines="true" text:increment="1" style:num-format="1" text:number-position="left" text:restart-on-page="{restart_on_page}"/></office:styles><office:automatic-styles><style:page-layout style:name="pm1"><style:page-layout-properties fo:page-width="8.5in" fo:page-height="11in"/></style:page-layout></office:automatic-styles><office:master-styles><style:master-page style:name="Standard" style:page-layout-name="pm1"/></office:master-styles></office:document-styles>"#
    );
    let content = format!(
        r#"<office:document-content {NS_T}><office:automatic-styles><style:style style:name="P1" style:family="paragraph" style:parent-style-name="Standard"><style:paragraph-properties {props}/></style:style></office:automatic-styles><office:body><office:text><text:p text:style-name="P1">First</text:p><text:p>Second</text:p></office:text></office:body></office:document-content>"#
    );
    import(&package(&content, Some(&styles))).unwrap()
}

/// The first paragraph in common style `MyStyle`, which restarts numbering at 41: directly, or
/// through an automatic style based on it.
fn open_named(through_auto: bool) -> Document {
    open_named_with(through_auto, r#"fo:margin-left="0.5in""#)
}

/// As [`open_named`], with automatic style `P1` (based on `MyStyle`) having `props`.
fn open_named_with(through_auto: bool, props: &str) -> Document {
    let styles = format!(
        r#"<office:document-styles {NS_T}><office:styles><style:style style:name="MyStyle" style:family="paragraph" style:parent-style-name="Standard"><style:paragraph-properties text:number-lines="true" text:line-number="41"/></style:style><text:linenumbering-configuration text:number-lines="true" text:increment="1" style:num-format="1" text:number-position="left" text:restart-on-page="false"/></office:styles><office:automatic-styles><style:page-layout style:name="pm1"><style:page-layout-properties fo:page-width="8.5in" fo:page-height="11in"/></style:page-layout></office:automatic-styles><office:master-styles><style:master-page style:name="Standard" style:page-layout-name="pm1"/></office:master-styles></office:document-styles>"#
    );
    let first = if through_auto { "P1" } else { "MyStyle" };
    let content = format!(
        r#"<office:document-content {NS_T}><office:automatic-styles><style:style style:name="P1" style:family="paragraph" style:parent-style-name="MyStyle"><style:paragraph-properties {props}/></style:style></office:automatic-styles><office:body><office:text><text:p text:style-name="{first}">First</text:p><text:p>Second</text:p></office:text></office:body></office:document-content>"#
    );
    import(&package(&content, Some(&styles))).unwrap()
}

fn start(d: &Document) -> Option<u32> {
    d.last_section.line_numbers.as_ref().map(|l| l.start)
}

#[test]
fn the_first_paragraphs_line_number_is_the_start() {
    assert_eq!(start(&open(false, r#"text:number-lines="true" text:line-number="41""#)), Some(41));
    assert_eq!(start(&open(false, r#"text:line-number="41""#)), Some(41), "number-lines left unsaid is true");
    assert_eq!(start(&open(false, r#"text:number-lines="false" text:line-number="41""#)), Some(1), "ignored on an unnumbered paragraph");
    assert_eq!(start(&open(true, r#"text:number-lines="true" text:line-number="41""#)), Some(1), "not every page's start");
}

#[test]
fn a_named_styles_line_number_is_the_start() {
    assert_eq!(start(&open_named(false)), Some(41), "the common style's own");
    assert_eq!(start(&open_named(true)), Some(41), "an automatic style based on it");
}

#[test]
fn an_unnumbered_paragraph_takes_no_restart_from_its_style() {
    assert_eq!(start(&open_named_with(true, r#"text:number-lines="false""#)), Some(1), "the parent's restart, lines excluded");
    assert_eq!(start(&open_named_with(true, r#"text:number-lines="true""#)), Some(41), "numbered: the parent's restart");
}

#[test]
fn a_kept_first_paragraph_keeps_the_start_off_the_next() {
    let mut d = open(false, r#"text:number-lines="true" text:line-number="41""#);
    // Only the second paragraph edited: the first is written as read, with its start.
    d.insert_text(&Pos::body(1, 0), "Now ", &Default::default()).unwrap();
    let c = content_of(&export(&d).unwrap());
    assert!(c.contains("Now Second"), "{c}");
    assert_eq!(c.matches("text:line-number=").count(), 1, "{c}");
}

#[test]
fn a_changed_start_rewrites_the_kept_first_paragraph() {
    let mut d = open(false, r#"text:number-lines="true" text:line-number="41""#);
    d.last_section.line_numbers.as_mut().unwrap().start = 57;
    let c = content_of(&export(&d).unwrap());
    assert!(!c.contains(r#"text:line-number="41""#), "{c}");
    assert_eq!(start(&import(&export(&d).unwrap()).unwrap()), Some(57));
}

#[test]
fn a_changed_start_rewrites_a_kept_first_list() {
    let styles = format!(
        r#"<office:document-styles {NS_T}><office:styles><text:linenumbering-configuration text:number-lines="true" text:increment="1" style:num-format="1" text:number-position="left" text:restart-on-page="false"/></office:styles><office:automatic-styles><style:page-layout style:name="pm1"><style:page-layout-properties fo:page-width="8.5in" fo:page-height="11in"/></style:page-layout></office:automatic-styles><office:master-styles><style:master-page style:name="Standard" style:page-layout-name="pm1"/></office:master-styles></office:document-styles>"#
    );
    let content = format!(
        r#"<office:document-content {NS_T}><office:automatic-styles><style:style style:name="P1" style:family="paragraph" style:parent-style-name="Standard"><style:paragraph-properties text:number-lines="true" text:line-number="41"/></style:style></office:automatic-styles><office:body><office:text><text:list xml:id="l1"><text:list-item><text:p text:style-name="P1">First</text:p></text:list-item><text:list-item><text:p>Second</text:p></text:list-item></text:list><text:p>Third</text:p></office:text></office:body></office:document-content>"#
    );
    let mut d = import(&package(&content, Some(&styles))).unwrap();
    assert_eq!(start(&d), Some(41));
    // As read, the list keeps its markup and the start.
    assert_eq!(start(&import(&export(&d).unwrap()).unwrap()), Some(41));
    d.last_section.line_numbers.as_mut().unwrap().start = 57;
    assert_eq!(start(&import(&export(&d).unwrap()).unwrap()), Some(57));
}

#[test]
fn a_start_saves_on_the_first_paragraph_and_survives_an_edit() {
    let mut d = Document::new();
    d.body = vec![para_block(Paragraph::with_text("First", Default::default())), para_block(Paragraph::with_text("Second", Default::default()))];
    d.last_section.line_numbers = Some(LineNumbering { count_by: 1, start: 41, distance: 0.0, restart: LineNumberRestart::Continuous });
    let bytes = export_model(&d).unwrap();
    let content = content_of(&bytes);
    assert_eq!(content.matches(r#"text:line-number="41""#).count(), 1, "{content}");
    let back = import(&bytes).unwrap();
    assert_eq!(start(&back), Some(41));
    // The first paragraph's text edited, then saved from the model: the start stays.
    let mut edited = back.clone();
    edited.body[0] = para_block(Paragraph::with_text("First, edited", Default::default()));
    assert_eq!(start(&import(&export_model(&edited).unwrap()).unwrap()), Some(41));
    // Saved as read, it stays too, written once.
    let again = export(&back).unwrap();
    assert_eq!(content_of(&again).matches("text:line-number=").count(), 1);
    assert_eq!(start(&import(&again).unwrap()), Some(41));
}

#[test]
fn a_start_of_one_or_per_page_writes_no_line_number() {
    for (start, restart) in [(1, LineNumberRestart::Continuous), (41, LineNumberRestart::Page)] {
        let mut d = Document::new();
        d.body = vec![para_block(Paragraph::with_text("First", Default::default()))];
        d.last_section.line_numbers = Some(LineNumbering { count_by: 1, start, distance: 0.0, restart });
        assert!(!content_of(&export_model(&d).unwrap()).contains("text:line-number="), "{start} {restart:?}");
    }
}

#[test]
fn a_start_reset_to_one_overrides_a_kept_styles_restart() {
    // The first paragraph's common style `MyStyle` (kept as read) restarts at 41: a start of 1
    // is written on the rebuilt paragraph over it, directly or through its automatic style.
    for through_auto in [false, true] {
        let mut d = open_named(through_auto);
        d.last_section.line_numbers.as_mut().unwrap().start = 1;
        assert_eq!(start(&import(&export(&d).unwrap()).unwrap()), Some(1), "through_auto {through_auto}");
    }
}

#[test]
fn a_restart_ignored_per_page_is_checked_when_numbering_turns_continuous() {
    // Read per page, the restart at 41 is no start; numbering then made continuous keeps 1.
    let mut d = open(true, r#"text:number-lines="true" text:line-number="41""#);
    assert_eq!(start(&d), Some(1));
    d.last_section.line_numbers.as_mut().unwrap().restart = LineNumberRestart::Continuous;
    assert_eq!(start(&import(&export(&d).unwrap()).unwrap()), Some(1));
    // Left per page, the paragraph is still written as read.
    let d = open(true, r#"text:number-lines="true" text:line-number="41""#);
    assert!(content_of(&export(&d).unwrap()).contains(r#"text:line-number="41""#));
}

#[test]
fn a_start_follows_the_first_paragraph_when_it_is_removed() {
    // The paragraph whose markup gives 41 removed: the next one, as read, gives none, so it is
    // written from the model with the start.
    let mut d = open(false, r#"text:number-lines="true" text:line-number="41""#);
    d.remove_block(craft_wordmodel::StoryRef::Body, &craft_wordmodel::Path::top(0)).unwrap();
    assert_eq!(start(&d), Some(41));
    assert_eq!(start(&import(&export(&d).unwrap()).unwrap()), Some(41));
}

#[test]
fn a_parent_left_out_of_numbering_drops_a_childs_restart() {
    // `MyStyle` says its lines aren't numbered; `P1` restarts at 41 and says nothing of it.
    let styles = format!(
        r#"<office:document-styles {NS_T}><office:styles><style:style style:name="MyStyle" style:family="paragraph" style:parent-style-name="Standard"><style:paragraph-properties text:number-lines="false"/></style:style><text:linenumbering-configuration text:number-lines="true" text:increment="1" style:num-format="1" text:number-position="left" text:restart-on-page="false"/></office:styles><office:automatic-styles><style:page-layout style:name="pm1"><style:page-layout-properties fo:page-width="8.5in" fo:page-height="11in"/></style:page-layout></office:automatic-styles><office:master-styles><style:master-page style:name="Standard" style:page-layout-name="pm1"/></office:master-styles></office:document-styles>"#
    );
    let content = format!(
        r#"<office:document-content {NS_T}><office:automatic-styles><style:style style:name="P1" style:family="paragraph" style:parent-style-name="MyStyle"><style:paragraph-properties text:line-number="41"/></style:style></office:automatic-styles><office:body><office:text><text:p text:style-name="P1">First</text:p><text:p>Second</text:p></office:text></office:body></office:document-content>"#
    );
    assert_eq!(start(&import(&package(&content, Some(&styles))).unwrap()), Some(1));
}

#[test]
fn an_unnumbered_first_paragraph_passes_the_start_on() {
    // Read: the first paragraph is left out, the second restarts at 41: numbering starts there.
    let d = open(false, r#"text:number-lines="false""#);
    assert_eq!(start(&d), Some(1));
    let styles = format!(
        r#"<office:document-styles {NS_T}><office:styles><text:linenumbering-configuration text:number-lines="true" text:increment="1" style:num-format="1" text:number-position="left" text:restart-on-page="false"/></office:styles><office:automatic-styles><style:page-layout style:name="pm1"><style:page-layout-properties fo:page-width="8.5in" fo:page-height="11in"/></style:page-layout></office:automatic-styles><office:master-styles><style:master-page style:name="Standard" style:page-layout-name="pm1"/></office:master-styles></office:document-styles>"#
    );
    let content = format!(
        r#"<office:document-content {NS_T}><office:automatic-styles><style:style style:name="P1" style:family="paragraph" style:parent-style-name="Standard"><style:paragraph-properties text:number-lines="false"/></style:style><style:style style:name="P2" style:family="paragraph" style:parent-style-name="Standard"><style:paragraph-properties text:line-number="41"/></style:style></office:automatic-styles><office:body><office:text><text:p text:style-name="P1">First</text:p><text:p text:style-name="P2">Second</text:p></office:text></office:body></office:document-content>"#
    );
    let d = import(&package(&content, Some(&styles))).unwrap();
    assert_eq!(start(&d), Some(41));
    // Saved as read: the first paragraph stays out of the numbering, the second gives 41.
    let bytes = export(&d).unwrap();
    assert!(content_of(&bytes).contains(r#"text:number-lines="false""#));
    assert_eq!(start(&import(&bytes).unwrap()), Some(41));
}
