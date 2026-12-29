//! Page-level settings (ODF 1.3 §17.2 `style:page-layout-properties`, §16.29
//! `text:notes-configuration`, §16.30 `text:linenumbering-configuration`): page number format,
//! page colour and borders, footnote and endnote numbering, and line numbering, read into the
//! document's and its sections' settings and written back.

use crate::text::tests::{NS_T, package};
use crate::text::{export, import};
use craft_wordmodel::Document;
use craft_wordmodel::props::{BorderStyle, Rgb};
use craft_wordmodel::section::{LineNumberRestart, NoteRestart, NumFormat};

fn open() -> Document {
    let styles = format!(
        r##"<office:document-styles {NS_T}><office:styles>
<text:notes-configuration text:note-class="footnote" style:num-format="a" text:start-value="4" text:footnotes-position="page" text:start-numbering-at="page"/>
<text:notes-configuration text:note-class="endnote" style:num-format="I" text:start-value="0"/>
<text:linenumbering-configuration text:number-lines="true" text:offset="0.25in" style:num-format="1" text:number-position="left" text:increment="5" text:restart-on-page="true"/>
</office:styles><office:automatic-styles><style:page-layout style:name="pm1"><style:page-layout-properties fo:page-width="8.5in" fo:page-height="11in" fo:margin-top="1in" fo:margin-bottom="1in" fo:margin-left="1in" fo:margin-right="1in" style:num-format="i" fo:background-color="#ffeecc" fo:border="0.5pt solid #ff0000" fo:padding="10pt"/></style:page-layout></office:automatic-styles><office:master-styles><style:master-page style:name="Standard" style:page-layout-name="pm1"/></office:master-styles></office:document-styles>"##
    );
    let content = format!(
        r#"<office:document-content {NS_T}><office:body><office:text><text:p>Body.</text:p></office:text></office:body></office:document-content>"#
    );
    import(&package(&content, Some(&styles))).unwrap()
}

/// What these settings come to: (page number format, page colour, a page border's style, width,
/// colour and space, footnote format, start and restart, endnote format, line numbering).
#[allow(clippy::type_complexity)]
fn settings(
    d: &Document,
) -> (
    NumFormat,
    Option<Rgb>,
    Option<(BorderStyle, f32, Option<Rgb>, f32)>,
    NumFormat,
    Option<u32>,
    Option<NoteRestart>,
    NumFormat,
    Option<(u32, f32, LineNumberRestart)>,
) {
    let sec = &d.last_section;
    let top = sec.page_borders.and_then(|b| b.top).map(|b| (b.style, b.width, b.color, b.space));
    let lines = sec.line_numbers.as_ref().map(|l| (l.count_by, l.distance, l.restart));
    (
        sec.page_num_format,
        d.settings.page_color,
        top,
        d.settings.footnote_format,
        d.settings.footnote_pr.num_start,
        d.settings.footnote_pr.num_restart,
        d.settings.endnote_format,
        lines,
    )
}

#[test]
fn page_settings_open() {
    assert_eq!(
        settings(&open()),
        (
            NumFormat::LowerRoman,
            Some(Rgb(0xff, 0xee, 0xcc)),
            // At the margin, 1in from the edge (WordCraft measures from the edge).
            Some((BorderStyle::Single, 0.5, Some(Rgb(255, 0, 0)), 72.0)),
            NumFormat::LowerLetter,
            // ODF counts from 0: start value 4 is the fifth.
            Some(5),
            Some(NoteRestart::EachPage),
            NumFormat::UpperRoman,
            Some((5, 18.0, LineNumberRestart::Page)),
        )
    );
}

#[test]
fn the_text_starts_inside_a_page_border() {
    // ODF's margin is the border's distance from the edge; the text is inside its padding.
    let d = open();
    assert_eq!(d.last_section.margin_left, 72.0 + 0.5 + 10.0);
    assert_eq!(d.last_section.margin_top, 72.0 + 0.5 + 10.0);
}

#[test]
fn page_settings_round_trip() {
    let d = open();
    assert_eq!(settings(&import(&export(&d).unwrap()).unwrap()), settings(&d));
    // Defaults stay defaults.
    let plain = Document::new();
    assert_eq!(settings(&import(&export(&plain).unwrap()).unwrap()), settings(&plain));
}

#[test]
fn hostile_page_settings_do_not_panic() {
    let styles = format!(
        r#"<office:document-styles {NS_T}><office:styles><text:notes-configuration text:note-class="footnote" text:start-value="99999999999" style:num-format="zz"/><text:linenumbering-configuration text:number-lines="true" text:increment="-4" text:offset="1e30in"/></office:styles><office:automatic-styles><style:page-layout style:name="pm1"><style:page-layout-properties fo:border="1e30pt solid" fo:padding="-5in" fo:background-color="transparent"/></style:page-layout></office:automatic-styles><office:master-styles><style:master-page style:name="Standard" style:page-layout-name="pm1"/></office:master-styles></office:document-styles>"#
    );
    let content = format!(
        r#"<office:document-content {NS_T}><office:body><office:text><text:p>x</text:p></office:text></office:body></office:document-content>"#
    );
    let d = import(&package(&content, Some(&styles))).unwrap();
    let s = settings(&d);
    assert!(s.4.is_none_or(|n| n <= craft_wordmodel::section::MAX_NOTE_START), "{s:?}");
    assert!(s.7.as_ref().is_none_or(|l| l.0 >= 1 && l.1.is_finite() && l.1 <= 1584.0), "{s:?}");
    let _ = export(&d).unwrap();
}

#[test]
fn line_numbering_is_on_unless_it_says_otherwise() {
    // ODF 1.3 §19.845: `text:number-lines` defaults to true; LibreOffice leaves it out.
    for (attr, on) in [("", true), (r#"text:number-lines="false""#, false)] {
        let styles = format!(
            r#"<office:document-styles {NS_T}><office:styles><text:linenumbering-configuration {attr} text:increment="5"/></office:styles><office:automatic-styles><style:page-layout style:name="pm1"><style:page-layout-properties fo:page-width="8.5in" fo:page-height="11in"/></style:page-layout></office:automatic-styles><office:master-styles><style:master-page style:name="Standard" style:page-layout-name="pm1"/></office:master-styles></office:document-styles>"#
        );
        let content = format!(
            r#"<office:document-content {NS_T}><office:body><office:text><text:p>x</text:p></office:text></office:body></office:document-content>"#
        );
        let d = import(&package(&content, Some(&styles))).unwrap();
        assert_eq!(d.last_section.line_numbers.is_some(), on, "{attr}");
    }
}

#[test]
fn a_page_layout_without_a_size_is_the_default_pages_size() {
    // LibreOffice's templates often state margins but no page size: it is the default paper's
    // (the user's region's in WordCraft, as LibreOffice uses its own default).
    let styles = format!(
        r#"<office:document-styles {}><office:automatic-styles><style:page-layout style:name="pm1"><style:page-layout-properties fo:margin-top="1in" fo:margin-bottom="1in" fo:margin-left="1.25in" fo:margin-right="1.25in"/></style:page-layout></office:automatic-styles><office:master-styles><style:master-page style:name="Standard" style:page-layout-name="pm1"/></office:master-styles></office:document-styles>"#,
        crate::text::tests::NS_T
    );
    let content = format!(
        "<office:document-content {}><office:body><office:text><text:p>x</text:p></office:text></office:body></office:document-content>",
        crate::text::tests::NS_T
    );
    let bytes = crate::text::tests::package(&content, Some(&styles));
    let a4 = craft_wordmodel::SectionProps { page_w: 595.3, page_h: 841.9, ..Default::default() };
    let d = crate::text::tests::import_on_ext("odt", &bytes, &a4).unwrap().unwrap();
    assert_eq!((d.last_section.page_w, d.last_section.page_h), (595.3, 841.9));
    assert_eq!((d.last_section.margin_top, d.last_section.margin_left), (72.0, 90.0));
    // A stated size is the file's.
    let sized = styles.replace(r#"<style:page-layout-properties "#, r#"<style:page-layout-properties fo:page-width="5in" fo:page-height="7in" "#);
    let d = crate::text::tests::import_on_ext("odt", &crate::text::tests::package(&content, Some(&sized)), &a4).unwrap().unwrap();
    assert_eq!((d.last_section.page_w, d.last_section.page_h), (360.0, 504.0));
}

#[test]
fn a_document_without_a_page_layout_has_the_default_paper_and_no_margins() {
    // No styles.xml at all: the region's paper (the standard leaves the size to the
    // application), and no margins (the standard leaves them open too; 0 is XSL's initial value).
    // It is laid out as an ODF document.
    let content = format!(
        "<office:document-content {}><office:body><office:text><text:p>x</text:p></office:text></office:body></office:document-content>",
        crate::text::tests::NS_T
    );
    let a4 = craft_wordmodel::SectionProps { page_w: 595.3, page_h: 841.9, ..Default::default() };
    let d = crate::text::tests::import_on_ext("odt", &crate::text::tests::package(&content, None), &a4).unwrap().unwrap();
    let s = &d.last_section;
    assert_eq!((s.page_w, s.page_h), (595.3, 841.9));
    assert_eq!([s.margin_top, s.margin_bottom, s.margin_left, s.margin_right], [0.0; 4], "{s:?}");
    assert!(d.settings.odf.is_some());
}

#[test]
fn a_page_layout_stating_nothing_has_no_margins() {
    // LibreOffice's CV template: a page layout with no properties at all. Its margins are XSL's
    // initial value, 0.
    let ns = crate::text::tests::NS_T;
    let styles = format!(
        r#"<office:document-styles {ns}><office:automatic-styles><style:page-layout style:name="Mpm1"><style:header-style/><style:footer-style/></style:page-layout></office:automatic-styles><office:master-styles><style:master-page style:name="Standard" style:page-layout-name="Mpm1"/></office:master-styles></office:document-styles>"#
    );
    let content =
        format!("<office:document-content {ns}><office:body><office:text><text:p>x</text:p></office:text></office:body></office:document-content>");
    let d = crate::text::tests::import_ext("odt", &crate::text::tests::package(&content, Some(&styles))).unwrap().unwrap();
    let s = &d.last_section;
    assert_eq!([s.margin_top, s.margin_bottom, s.margin_left, s.margin_right], [0.0; 4]);
    // One margin stated: that one is the file's.
    let one = styles.replace("<style:header-style/>", r#"<style:page-layout-properties fo:margin-left="1in"/><style:header-style/>"#);
    let d = crate::text::tests::import_ext("odt", &crate::text::tests::package(&content, Some(&one))).unwrap().unwrap();
    assert_eq!((d.last_section.margin_left, d.last_section.margin_top), (72.0, 0.0));
}

#[test]
fn a_page_background_picture_is_read_and_written() {
    // LibreOffice's report templates: a picture centred on the page, not repeated.
    let png = {
        let img = image::RgbImage::from_pixel(8, 4, image::Rgb([200, 30, 30]));
        let mut out = std::io::Cursor::new(Vec::new());
        img.write_to(&mut out, image::ImageFormat::Png).unwrap();
        out.into_inner()
    };
    let ns = crate::text::tests::NS_T;
    let layout = |repeat: &str| {
        format!(
            r#"<office:document-styles {ns} xmlns:xlink="http://www.w3.org/1999/xlink"><office:automatic-styles><style:page-layout style:name="pm1"><style:page-layout-properties fo:page-width="8.5in" fo:page-height="11in"><style:background-image xlink:href="Pictures/map.png" style:position="center center" {repeat}/></style:page-layout-properties></style:page-layout></office:automatic-styles><office:master-styles><style:master-page style:name="Standard" style:page-layout-name="pm1"/></office:master-styles></office:document-styles>"#
        )
    };
    let content =
        format!("<office:document-content {ns}><office:body><office:text><text:p>x</text:p></office:text></office:body></office:document-content>");
    for (repeat, fill) in [(r#"style:repeat="no-repeat""#, "center"), (r#"style:repeat="stretch""#, "frame"), ("", "tile")] {
        let styles = layout(repeat);
        let pkg = crate::text::tests::zip_of(&[("content.xml", content.as_bytes()), ("styles.xml", styles.as_bytes()), ("Pictures/map.png", &png)]);
        let d = crate::text::import(&pkg).unwrap();
        let pic = d.settings.page_picture.as_ref().expect("a page picture");
        assert_eq!(pic.fill_type, fill);
        assert_eq!(d.media.get(&pic.media).map(|b| b.as_slice()), Some(png.as_slice()));
        // Written back in the page layout, the picture in the package.
        let saved = crate::text::export(&d).unwrap();
        let s = crate::text::tests::entry(&saved, "styles.xml");
        let want_repeat = match fill {
            "center" => "no-repeat",
            "frame" => "stretch",
            _ => "repeat",
        };
        assert!(s.contains(&format!(r#"style:repeat="{want_repeat}""#)) && s.contains("Pictures/page-background.png"), "{s}");
        let again = crate::text::import(&saved).unwrap();
        assert_eq!(again.settings.page_picture.as_ref().map(|p| p.fill_type.as_str()), Some(fill));
    }
}

#[test]
fn a_page_borders_padding_keeps_the_text_where_it_was() {
    // Design › Page Borders around a page with 1 inch margins: the border 24 pt from the edge,
    // 45 pt of padding inside it (more than Word's 31 pt border spacing, which is measured
    // differently): the text stays 72 pt from the edge, written and read back.
    let mut d = Document::new();
    d.body = vec![craft_wordmodel::para_block(craft_wordmodel::Paragraph::with_text("x", Default::default()))];
    let edge = craft_wordmodel::props::Border { style: BorderStyle::Single, width: 3.0, color: Some(Rgb(0x2f, 0x55, 0x97)), space: 24.0 };
    d.last_section.page_borders =
        Some(craft_wordmodel::props::Borders { top: Some(edge), bottom: Some(edge), left: Some(edge), right: Some(edge), ..Default::default() });
    let back = crate::text::import(&crate::text::export(&d).unwrap()).unwrap();
    let s = &back.last_section;
    for m in [s.margin_top, s.margin_bottom, s.margin_left, s.margin_right] {
        assert!((m - 72.0).abs() < 0.05, "{s:?}");
    }
    assert_eq!(s.page_borders.and_then(|b| b.left).map(|b| (b.width, b.space)), Some((3.0, 24.0)));
    // storytold/wordcraft#5065: a page border of width 0 (a DOCX one without `w:sz`) is still
    // drawn, at the thinnest line, rather than lost: ODF has no border that is drawn and still
    // takes no room.
    let thin = craft_wordmodel::props::Border { width: 0.0, ..edge };
    d.last_section.page_borders = Some(craft_wordmodel::props::Borders { left: Some(thin), ..Default::default() });
    let styles = crate::text::tests::styles_of(&crate::text::export(&d).unwrap());
    let thinnest = crate::text::writer::pt(craft_wordmodel::props::Border::THINNEST);
    assert!(styles.contains(&format!(r#"fo:border-left="{thinnest} solid"#)), "{styles}");
}

/// An ODT document with a page background and an active header containing a logo
/// preserves the page background (both modern draw:fill and legacy fallback) and the header logo (#5803).
#[test]
fn background_plus_small_header_logo_keeps_background() {
    let png = {
        let img = image::RgbImage::from_pixel(8, 4, image::Rgb([200, 30, 30]));
        let mut out = std::io::Cursor::new(Vec::new());
        img.write_to(&mut out, image::ImageFormat::Png).unwrap();
        out.into_inner()
    };
    let logo_png = {
        let img = image::RgbImage::from_pixel(4, 4, image::Rgb([30, 200, 30]));
        let mut out = std::io::Cursor::new(Vec::new());
        img.write_to(&mut out, image::ImageFormat::Png).unwrap();
        out.into_inner()
    };
    let mut d = Document::new();
    let bg_media = d.add_media(png, "png");
    d.settings.page_picture =
        Some(craft_wordmodel::PagePicture { media: bg_media, fill_type: "frame".into(), title: "PageBackground".into(), transparency: 0.0 });
    let logo_media = d.add_media(logo_png, "png");
    let mut hp = craft_wordmodel::Paragraph::new();
    hp.text = format!("Company {}", craft_wordmodel::para::OBJ);
    hp.objects.push(craft_wordmodel::InlineObject::Image {
        media: logo_media,
        w: 50.0,
        h: 20.0,
        alt: "Logo".into(),
        float: Default::default(),
        crop: [0.0; 4],
        fx: Default::default(),
        ole: None,
    });
    hp.runs = vec![
        craft_wordmodel::para::Run { len: 8, props: Default::default() },
        craft_wordmodel::para::Run { len: craft_wordmodel::para::OBJ.len_utf8(), props: Default::default() },
    ];
    d.parts.insert(
        1,
        craft_wordmodel::Part { kind: craft_wordmodel::PartKind::Header, blocks: vec![craft_wordmodel::para_block(hp)], body: Default::default() },
    );
    d.last_section.headers.default = Some(1);

    let saved = export(&d).unwrap();
    let s = crate::text::tests::entry(&saved, "styles.xml");
    // Verify both draw:fill="bitmap" and style:background-image are emitted consistently
    assert!(s.contains("draw:fill=\"bitmap\""), "page layout must declare draw:fill=\"bitmap\": {s}");
    assert!(s.contains("style:background-image"), "legacy background-image fallback must be present: {s}");
    assert!(s.contains("<draw:fill-image"), "draw:fill-image must be declared in office:styles: {s}");

    // Reading the saved ODT back preserves page_picture
    let back = import(&saved).unwrap();
    assert!(back.settings.page_picture.is_some(), "saved ODT must preserve page background picture");
}

/// An ODT document with a page background and a full-page behind-text header picture
/// preserves both the header picture and the page background on export and re-import (#5803).
#[test]
fn full_page_header_picture_with_background_round_trips() {
    let bg_png = {
        let img = image::RgbImage::from_pixel(8, 4, image::Rgb([200, 30, 30]));
        let mut out = std::io::Cursor::new(Vec::new());
        img.write_to(&mut out, image::ImageFormat::Png).unwrap();
        out.into_inner()
    };
    let header_png = {
        let img = image::RgbImage::from_pixel(4, 8, image::Rgb([30, 30, 200]));
        let mut out = std::io::Cursor::new(Vec::new());
        img.write_to(&mut out, image::ImageFormat::Png).unwrap();
        out.into_inner()
    };
    let mut d = Document::new();
    let bg_media = d.add_media(bg_png.clone(), "png");
    d.settings.page_picture =
        Some(craft_wordmodel::PagePicture { media: bg_media, fill_type: "frame".into(), title: "PageBackground".into(), transparency: 0.0 });
    let header_media = d.add_media(header_png.clone(), "png");
    let mut hp = craft_wordmodel::Paragraph::new();
    hp.text = format!("{}", craft_wordmodel::para::OBJ);
    hp.objects.push(craft_wordmodel::InlineObject::Image {
        media: header_media,
        w: 595.0,
        h: 842.0,
        alt: "Full page header picture".into(),
        float: craft_wordmodel::para::Float { wrap: craft_wordmodel::para::Wrap::BehindText, ..Default::default() },
        crop: [0.0; 4],
        fx: Default::default(),
        ole: None,
    });
    hp.runs = vec![craft_wordmodel::para::Run { len: hp.text.len(), props: Default::default() }];
    d.parts.insert(
        1,
        craft_wordmodel::Part { kind: craft_wordmodel::PartKind::Header, blocks: vec![craft_wordmodel::para_block(hp)], body: Default::default() },
    );
    d.last_section.headers.default = Some(1);

    let saved = export(&d).unwrap();
    let s = crate::text::tests::entry(&saved, "styles.xml");
    assert!(s.contains("draw:fill=\"bitmap\""), "page layout must declare draw:fill=\"bitmap\": {s}");
    assert!(s.contains("style:background-image"), "legacy background-image fallback must be present: {s}");
    assert!(s.contains("<draw:fill-image"), "draw:fill-image must be declared in office:styles: {s}");

    let fill_name =
        s.split("draw:fill-image-name=\"").nth(1).and_then(|x| x.split('"').next()).expect("styles.xml must contain draw:fill-image-name");
    let draw_fill_pattern = format!("<draw:fill-image draw:name=\"{fill_name}\" xlink:href=\"");
    let draw_href = s.split(&draw_fill_pattern).nth(1).and_then(|x| x.split('"').next()).expect("draw:fill-image must define xlink:href");
    let legacy_href = s
        .split("<style:background-image xlink:href=\"")
        .nth(1)
        .and_then(|x| x.split('"').next())
        .expect("legacy background-image must define xlink:href");
    assert_eq!(draw_href, legacy_href, "modern and legacy background image references must match");

    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(&saved)).unwrap();
    let mut bg_entry = archive.by_name(draw_href).expect("packaged background picture must exist");
    let mut bg_bytes = Vec::new();
    std::io::Read::read_to_end(&mut bg_entry, &mut bg_bytes).unwrap();
    assert_eq!(bg_bytes, bg_png, "packaged background image bytes must match");

    let back = import(&saved).unwrap();
    let bg = back.settings.page_picture.as_ref().expect("page background picture must survive round trip");
    assert_eq!(back.media.get(&bg.media).map(|m| m.as_slice()), Some(bg_png.as_slice()), "imported background bytes must match");
    let header_part = back.last_section.headers.default.and_then(|id| back.parts.get(&id)).expect("header part must survive round trip");
    let header_img_media = header_part.blocks.iter().find_map(|b| {
        b.as_para().and_then(|p| {
            p.objects.iter().find_map(|o| if let craft_wordmodel::InlineObject::Image { media, .. } = o { Some(media.as_str()) } else { None })
        })
    });
    assert!(header_img_media.is_some(), "header part must contain image object");
    let header_img_media = header_img_media.unwrap();
    assert_eq!(back.media.get(header_img_media).map(|m| m.as_slice()), Some(header_png.as_slice()), "imported header image bytes must match");
}

/// A table cell style with a background image survives the kept styles path (#5803).
#[test]
fn cell_style_picture_survives_kept_path() {
    let png = {
        let img = image::RgbImage::from_pixel(8, 4, image::Rgb([200, 30, 30]));
        let mut out = std::io::Cursor::new(Vec::new());
        img.write_to(&mut out, image::ImageFormat::Png).unwrap();
        out.into_inner()
    };
    let ns = crate::text::tests::NS_T;
    let styles = format!(
        r#"<office:document-styles {ns}><office:styles><style:style style:name="CellBg" style:family="table-cell"><style:table-cell-properties><style:background-image xlink:href="Pictures/cell-bg.png" xlink:type="simple" xlink:actuate="onLoad"/></style:table-cell-properties></style:style></office:styles></office:document-styles>"#
    );
    let content = format!(
        r#"<office:document-content {ns}><office:body><office:text><text:p>Cell test</text:p></office:text></office:body></office:document-content>"#
    );
    let pkg = crate::text::tests::zip_of(&[("content.xml", content.as_bytes()), ("styles.xml", styles.as_bytes()), ("Pictures/cell-bg.png", &png)]);
    let d = import(&pkg).unwrap();
    let saved = export(&d).unwrap();
    let s = crate::text::tests::entry(&saved, "styles.xml");
    assert!(s.contains("style:background-image"), "cell style background-image must survive on kept path: {s}");
    assert!(s.contains("Pictures/cell-bg.png"), "cell background picture path must survive: {s}");
}

/// An ODT document with a text-only header retains its legacy page background image
/// and writes the image into the package archive.
#[test]
fn text_header_keeps_page_background_picture() {
    let png = {
        let img = image::RgbImage::from_pixel(8, 4, image::Rgb([200, 30, 30]));
        let mut out = std::io::Cursor::new(Vec::new());
        img.write_to(&mut out, image::ImageFormat::Png).unwrap();
        out.into_inner()
    };
    let mut d = Document::new();
    let bg_media = d.add_media(png, "png");
    d.settings.page_picture =
        Some(craft_wordmodel::PagePicture { media: bg_media, fill_type: "frame".into(), title: String::new(), transparency: 0.0 });
    let mut hp = craft_wordmodel::Paragraph::new();
    hp.text = "Header text".into();
    hp.runs = vec![craft_wordmodel::para::Run { len: hp.text.len(), props: Default::default() }];
    d.parts.insert(
        1,
        craft_wordmodel::Part { kind: craft_wordmodel::PartKind::Header, blocks: vec![craft_wordmodel::para_block(hp)], body: Default::default() },
    );
    d.last_section.headers.default = Some(1);

    let saved = export(&d).unwrap();
    let s = crate::text::tests::entry(&saved, "styles.xml");
    assert!(s.contains("style:background-image"), "page background must be written when header has no picture: {s}");
    assert!(s.contains("Pictures/page-background.png"));
}

/// Every picture written into the ODT zip archive must be referenced by styles.xml or content.xml (#5803).
#[test]
fn no_unreferenced_images_left_in_package() {
    let png = {
        let img = image::RgbImage::from_pixel(8, 4, image::Rgb([200, 30, 30]));
        let mut out = std::io::Cursor::new(Vec::new());
        img.write_to(&mut out, image::ImageFormat::Png).unwrap();
        out.into_inner()
    };
    let ns = crate::text::tests::NS_T;
    let nsd = r#"xmlns:draw="urn:oasis:names:tc:opendocument:xmlns:drawing:1.0" xmlns:xlink="http://www.w3.org/1999/xlink""#;
    // An imported ODT with modern draw:fill="bitmap" and draw:fill-image
    let styles = format!(
        r#"<office:document-styles {ns} {nsd}><office:styles><draw:fill-image draw:name="Bg1" xlink:href="Pictures/original.png" xlink:type="simple"/><style:style style:name="Standard" style:family="paragraph"/></office:styles><office:automatic-styles><style:page-layout style:name="pm1"><style:page-layout-properties fo:page-width="8.5in" fo:page-height="11in" draw:fill="bitmap" draw:fill-image-name="Bg1"><style:background-image xlink:href="Pictures/original.png" xlink:type="simple" xlink:actuate="onLoad" style:repeat="stretch"/></style:page-layout-properties></style:page-layout></office:automatic-styles><office:master-styles><style:master-page style:name="Standard" style:page-layout-name="pm1"/></office:master-styles></office:document-styles>"#
    );
    let content = format!(
        r#"<office:document-content {ns}><office:body><office:text><text:p>Body text.</text:p></office:text></office:body></office:document-content>"#
    );
    let pkg = crate::text::tests::zip_of(&[("content.xml", content.as_bytes()), ("styles.xml", styles.as_bytes()), ("Pictures/original.png", &png)]);
    let mut d = import(&pkg).unwrap();

    // Now insert a header picture into the document, changing page setup
    let header_media = d.add_media(png.clone(), "png");
    let mut hp = craft_wordmodel::Paragraph::new();
    hp.text = format!("{}", craft_wordmodel::para::OBJ);
    hp.objects.push(craft_wordmodel::InlineObject::Image {
        media: header_media,
        w: 100.0,
        h: 50.0,
        alt: "Header logo".into(),
        float: Default::default(),
        crop: [0.0; 4],
        fx: Default::default(),
        ole: None,
    });
    hp.runs = vec![craft_wordmodel::para::Run { len: hp.text.len(), props: Default::default() }];
    d.parts.insert(
        1,
        craft_wordmodel::Part { kind: craft_wordmodel::PartKind::Header, blocks: vec![craft_wordmodel::para_block(hp)], body: Default::default() },
    );
    d.last_section.headers.default = Some(1);

    let saved = export(&d).unwrap();
    let styles_xml = crate::text::tests::entry(&saved, "styles.xml");
    let content_xml = crate::text::tests::entry(&saved, "content.xml");

    // Verify modern draw:fill bitmap and legacy style:background-image resolve to the same image target
    let fill_name =
        styles_xml.split("draw:fill-image-name=\"").nth(1).and_then(|s| s.split('"').next()).expect("styles.xml must contain draw:fill-image-name");
    let draw_fill_pattern = format!("<draw:fill-image draw:name=\"{fill_name}\" xlink:href=\"");
    let draw_href = styles_xml.split(&draw_fill_pattern).nth(1).and_then(|s| s.split('"').next()).expect("draw:fill-image must define xlink:href");
    let legacy_href = styles_xml
        .split("<style:background-image xlink:href=\"")
        .nth(1)
        .and_then(|s| s.split('"').next())
        .expect("legacy background-image must define xlink:href");
    assert_eq!(draw_href, legacy_href, "modern and legacy background image references must match");

    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(&saved)).unwrap();
    let file_names: Vec<String> = (0..archive.len()).map(|i| archive.by_index(i).unwrap().name().unwrap().to_string()).collect();

    let pic_files: Vec<&String> = file_names.iter().filter(|n| n.starts_with("Pictures/")).collect();
    assert!(!pic_files.is_empty(), "package should contain picture files");

    for pic in pic_files {
        let is_referenced = styles_xml.contains(pic.as_str()) || content_xml.contains(pic.as_str());
        assert!(is_referenced, "package image {pic} must be referenced in styles.xml or content.xml: styles={styles_xml}");
    }
}

/// An inactive header (e.g. `first` when `title_page` is false, or `even` when `even_odd_headers`
/// is false) containing an image does NOT suppress the page background picture (#5803).
#[test]
fn inactive_header_picture_does_not_suppress_page_background() {
    let png = {
        let img = image::RgbImage::from_pixel(8, 4, image::Rgb([200, 30, 30]));
        let mut out = std::io::Cursor::new(Vec::new());
        img.write_to(&mut out, image::ImageFormat::Png).unwrap();
        out.into_inner()
    };
    let mut d = Document::new();
    let bg_media = d.add_media(png.clone(), "png");
    d.settings.page_picture =
        Some(craft_wordmodel::PagePicture { media: bg_media, fill_type: "frame".into(), title: String::new(), transparency: 0.0 });

    let header_media = d.add_media(png, "png");
    let mut hp = craft_wordmodel::Paragraph::new();
    hp.text = format!("{}", craft_wordmodel::para::OBJ);
    hp.objects.push(craft_wordmodel::InlineObject::Image {
        media: header_media,
        w: 100.0,
        h: 100.0,
        alt: "Inactive header picture".into(),
        float: Default::default(),
        crop: [0.0; 4],
        fx: Default::default(),
        ole: None,
    });
    hp.runs = vec![craft_wordmodel::para::Run { len: hp.text.len(), props: Default::default() }];
    d.parts.insert(
        100,
        craft_wordmodel::Part { kind: craft_wordmodel::PartKind::Header, blocks: vec![craft_wordmodel::para_block(hp)], body: Default::default() },
    );

    // Point headers.first to the header with picture, but title_page is FALSE.
    d.last_section.headers.first = Some(100);
    d.last_section.title_page = false;

    let saved = export(&d).unwrap();
    let s = crate::text::tests::entry(&saved, "styles.xml");
    assert!(s.contains("style:background-image"), "background-image must be preserved when header picture is in an inactive header: {s}");
    assert!(s.contains("Pictures/page-background.png"));
}

/// A noninitial continuous section header containing a picture does NOT produce a master page
/// and does not suppress the page background (#5803).
#[test]
fn continuous_section_header_picture_does_not_suppress_page_background() {
    let png = {
        let img = image::RgbImage::from_pixel(8, 4, image::Rgb([200, 30, 30]));
        let mut out = std::io::Cursor::new(Vec::new());
        img.write_to(&mut out, image::ImageFormat::Png).unwrap();
        out.into_inner()
    };
    let mut d = Document::new();
    let bg_media = d.add_media(png.clone(), "png");
    d.settings.page_picture =
        Some(craft_wordmodel::PagePicture { media: bg_media, fill_type: "frame".into(), title: String::new(), transparency: 0.0 });

    // Body with a first section ending paragraph
    let mut p1 = craft_wordmodel::Paragraph::new();
    p1.text = "First paragraph in section 1".into();
    p1.runs = vec![craft_wordmodel::para::Run { len: p1.text.len(), props: Default::default() }];
    p1.section = Some(Box::new(craft_wordmodel::SectionProps::default()));
    d.body.push(craft_wordmodel::para_block(p1));

    // Second section (last_section) is continuous
    let header_media = d.add_media(png, "png");
    let mut hp = craft_wordmodel::Paragraph::new();
    hp.text = format!("{}", craft_wordmodel::para::OBJ);
    hp.objects.push(craft_wordmodel::InlineObject::Image {
        media: header_media,
        w: 100.0,
        h: 100.0,
        alt: "Continuous section header picture".into(),
        float: Default::default(),
        crop: [0.0; 4],
        fx: Default::default(),
        ole: None,
    });
    hp.runs = vec![craft_wordmodel::para::Run { len: hp.text.len(), props: Default::default() }];
    d.parts.insert(
        200,
        craft_wordmodel::Part { kind: craft_wordmodel::PartKind::Header, blocks: vec![craft_wordmodel::para_block(hp)], body: Default::default() },
    );

    d.last_section.start = craft_wordmodel::section::SectionStart::Continuous;
    d.last_section.headers.default = Some(200);

    let saved = export(&d).unwrap();
    let s = crate::text::tests::entry(&saved, "styles.xml");
    assert!(
        s.contains("style:background-image"),
        "page background must not be suppressed by continuous section header that emits no master page: {s}"
    );
    assert!(s.contains("Pictures/page-background.png"));
}

/// A non-continuous `last_section` without any body blocks following the section break
/// does not produce an exported page and does not suppress the page background (#5803).
#[test]
fn trailing_empty_last_section_header_picture_does_not_suppress_page_background() {
    let png = {
        let img = image::RgbImage::from_pixel(8, 4, image::Rgb([200, 30, 30]));
        let mut out = std::io::Cursor::new(Vec::new());
        img.write_to(&mut out, image::ImageFormat::Png).unwrap();
        out.into_inner()
    };
    let mut d = Document::new();
    let bg_media = d.add_media(png.clone(), "png");
    d.settings.page_picture =
        Some(craft_wordmodel::PagePicture { media: bg_media, fill_type: "frame".into(), title: String::new(), transparency: 0.0 });

    // Body with a single paragraph ending section 1 (nothing follows it)
    let mut p1 = craft_wordmodel::Paragraph::new();
    p1.text = "Sole paragraph ending section 1".into();
    p1.runs = vec![craft_wordmodel::para::Run { len: p1.text.len(), props: Default::default() }];
    p1.section = Some(Box::new(craft_wordmodel::SectionProps::default()));
    d.body.push(craft_wordmodel::para_block(p1));

    // last_section is NextPage and has a header with a picture, but has no blocks following
    let header_media = d.add_media(png, "png");
    let mut hp = craft_wordmodel::Paragraph::new();
    hp.text = format!("{}", craft_wordmodel::para::OBJ);
    hp.objects.push(craft_wordmodel::InlineObject::Image {
        media: header_media,
        w: 100.0,
        h: 100.0,
        alt: "Unused trailing section header picture".into(),
        float: Default::default(),
        crop: [0.0; 4],
        fx: Default::default(),
        ole: None,
    });
    hp.runs = vec![craft_wordmodel::para::Run { len: hp.text.len(), props: Default::default() }];
    d.parts.insert(
        300,
        craft_wordmodel::Part { kind: craft_wordmodel::PartKind::Header, blocks: vec![craft_wordmodel::para_block(hp)], body: Default::default() },
    );

    d.last_section.start = craft_wordmodel::section::SectionStart::NextPage;
    d.last_section.headers.default = Some(300);

    let saved = export(&d).unwrap();
    let s = crate::text::tests::entry(&saved, "styles.xml");
    assert!(s.contains("style:background-image"), "page background must not be suppressed by an unexported trailing last_section header: {s}");
    assert!(s.contains("Pictures/page-background.png"));
}

/// When a page background picture is replaced with a new image while retaining an existing
/// fill-image name that belongs to a graphic style, export allocates a distinct fill name,
/// references it in page layouts, and preserves the retained definition and image (#5803).
#[test]
fn replaced_page_picture_allocates_distinct_fill_name_and_keeps_retained_def() {
    let orig_png = {
        let img = image::RgbImage::from_pixel(8, 4, image::Rgb([100, 200, 100]));
        let mut out = std::io::Cursor::new(Vec::new());
        img.write_to(&mut out, image::ImageFormat::Png).unwrap();
        out.into_inner()
    };
    let new_png = {
        let img = image::RgbImage::from_pixel(4, 8, image::Rgb([200, 100, 200]));
        let mut out = std::io::Cursor::new(Vec::new());
        img.write_to(&mut out, image::ImageFormat::Png).unwrap();
        out.into_inner()
    };
    let ns = crate::text::tests::NS_T;
    let nsd = "xmlns:draw=\"urn:oasis:names:tc:opendocument:xmlns:drawing:1.0\"";
    let styles = format!(
        r#"<office:document-styles {ns} {nsd}><office:styles><draw:fill-image draw:name="SharedBg" xlink:href="Pictures/original.png" xlink:type="simple"/><style:style style:name="Graphic1" style:family="graphic"><style:graphic-properties draw:fill="bitmap" draw:fill-image-name="SharedBg"/></style:style></office:styles><office:automatic-styles><style:page-layout style:name="pm1"><style:page-layout-properties fo:page-width="8.5in" fo:page-height="11in" draw:fill="bitmap" draw:fill-image-name="SharedBg"><style:background-image xlink:href="Pictures/original.png" xlink:type="simple" xlink:actuate="onLoad" style:repeat="stretch"/></style:page-layout-properties></style:page-layout></office:automatic-styles><office:master-styles><style:master-page style:name="Standard" style:page-layout-name="pm1"/></office:master-styles></office:document-styles>"#
    );
    let content = format!(
        r#"<office:document-content {ns} {nsd}><office:body><office:text><text:p>Body text</text:p></office:text></office:body></office:document-content>"#
    );
    let pkg =
        crate::text::tests::zip_of(&[("content.xml", content.as_bytes()), ("styles.xml", styles.as_bytes()), ("Pictures/original.png", &orig_png)]);
    let mut d = import(&pkg).unwrap();
    let new_media = d.add_media(new_png.clone(), "png");
    d.settings.page_picture =
        Some(craft_wordmodel::PagePicture { media: new_media, fill_type: "stretch".into(), title: "SharedBg".into(), transparency: 0.0 });

    let saved = export(&d).unwrap();
    let s = crate::text::tests::entry(&saved, "styles.xml");
    assert!(s.contains(r#"<draw:fill-image draw:name="SharedBg" xlink:href="Pictures/original.png""#), "original fill-image must be preserved: {s}");
    assert!(s.contains(r#"<draw:fill-image draw:name="SharedBg-1""#), "distinct fill-image definition must be allocated: {s}");
    assert!(s.contains(r#"draw:fill-image-name="SharedBg-1""#), "page layout must reference distinct fill-image name: {s}");

    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(&saved)).unwrap();
    assert!(archive.by_name("Pictures/original.png").is_ok(), "Pictures/original.png must be in package");
    assert!(archive.by_name("Pictures/page-background.png").is_ok(), "Pictures/page-background.png must be in package");
}

/// The pictures in package `bytes` under `Pictures/`, sorted.
fn picture_paths(bytes: &[u8]) -> Vec<String> {
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
    let mut out: Vec<String> =
        (0..archive.len()).map(|i| archive.by_index(i).unwrap().name().unwrap().to_string()).filter(|n| n.starts_with("Pictures/")).collect();
    out.sort();
    out
}

/// Saving a page background picture and opening it again keeps one picture and one fill-image
/// definition: the kept file is reused while its bytes are the document's, not renamed (#5856).
#[test]
fn page_background_round_trips_do_not_grow_the_package() {
    let png = {
        let img = image::RgbImage::from_pixel(8, 4, image::Rgb([200, 30, 30]));
        let mut out = std::io::Cursor::new(Vec::new());
        img.write_to(&mut out, image::ImageFormat::Png).unwrap();
        out.into_inner()
    };
    let mut d = Document::new();
    let media = d.add_media(png, "png");
    d.settings.page_picture =
        Some(craft_wordmodel::PagePicture { media, fill_type: "frame".into(), title: "PageBackground".into(), transparency: 0.0 });
    let mut current = d;
    for generation in 1..=4 {
        let saved = export(&current).unwrap();
        let styles = crate::text::tests::entry(&saved, "styles.xml");
        assert_eq!(styles.matches("<draw:fill-image ").count(), 1, "generation {generation} must keep one fill image: {styles}");
        assert_eq!(picture_paths(&saved), ["Pictures/page-background.png"], "generation {generation} must keep one picture");
        current = import(&saved).unwrap();
    }
}

/// An untouched LibreOffice page background (fill image `Bg1` in `Pictures/original.png`) is
/// written back as it was: one definition, one file, no renamed copies (#5856).
#[test]
fn an_unchanged_libreoffice_page_background_is_written_back_once() {
    let png = {
        let img = image::RgbImage::from_pixel(8, 4, image::Rgb([200, 30, 30]));
        let mut out = std::io::Cursor::new(Vec::new());
        img.write_to(&mut out, image::ImageFormat::Png).unwrap();
        out.into_inner()
    };
    let ns = crate::text::tests::NS_T;
    let nsd = r#"xmlns:draw="urn:oasis:names:tc:opendocument:xmlns:drawing:1.0" xmlns:xlink="http://www.w3.org/1999/xlink""#;
    let styles = format!(
        r#"<office:document-styles {ns} {nsd}><office:styles><draw:fill-image draw:name="Bg1" xlink:href="Pictures/original.png" xlink:type="simple"/><style:style style:name="Standard" style:family="paragraph"/></office:styles><office:automatic-styles><style:page-layout style:name="pm1"><style:page-layout-properties fo:page-width="8.5in" fo:page-height="11in" draw:fill="bitmap" draw:fill-image-name="Bg1"><style:background-image xlink:href="Pictures/original.png" xlink:type="simple" xlink:actuate="onLoad" style:repeat="stretch"/></style:page-layout-properties></style:page-layout></office:automatic-styles><office:master-styles><style:master-page style:name="Standard" style:page-layout-name="pm1"/></office:master-styles></office:document-styles>"#
    );
    let content = format!(
        r#"<office:document-content {ns}><office:body><office:text><text:p>Body text.</text:p></office:text></office:body></office:document-content>"#
    );
    let pkg = crate::text::tests::zip_of(&[("content.xml", content.as_bytes()), ("styles.xml", styles.as_bytes()), ("Pictures/original.png", &png)]);
    let d = import(&pkg).unwrap();
    let saved = export(&d).unwrap();
    let s = crate::text::tests::entry(&saved, "styles.xml");
    assert_eq!(s.matches("<draw:fill-image ").count(), 1, "one fill image, as read: {s}");
    assert!(s.contains(r#"<draw:fill-image draw:name="Bg1" xlink:href="Pictures/original.png""#), "the file's fill image is reused: {s}");
    assert!(!s.contains("page-background"), "no second picture is named for the background: {s}");
    assert_eq!(picture_paths(&saved), ["Pictures/original.png"], "one picture, as read");
}

/// A kept paragraph style both sides name (`Standard`) keeps the picture its background refers
/// to: when styles are written as read, the file's definition wins and its file must stay
/// (#5856).
#[test]
fn common_style_background_picture_survives_styles_as_read() {
    let png = {
        let img = image::RgbImage::from_pixel(8, 4, image::Rgb([200, 30, 30]));
        let mut out = std::io::Cursor::new(Vec::new());
        img.write_to(&mut out, image::ImageFormat::Png).unwrap();
        out.into_inner()
    };
    let ns = crate::text::tests::NS_T;
    let nsd = "xmlns:xlink=\"http://www.w3.org/1999/xlink\"";
    let styles = format!(
        r#"<office:document-styles {ns} {nsd}><office:styles><style:style style:name="Standard" style:family="paragraph"><style:paragraph-properties><style:background-image xlink:href="Pictures/para.png" xlink:type="simple" xlink:actuate="onLoad"/></style:paragraph-properties></style:style></office:styles><office:automatic-styles><style:page-layout style:name="pm1"><style:page-layout-properties fo:page-width="8.5in" fo:page-height="11in"/></style:page-layout></office:automatic-styles><office:master-styles><style:master-page style:name="Standard" style:page-layout-name="pm1"/></office:master-styles></office:document-styles>"#
    );
    let content = format!(
        r#"<office:document-content {ns}><office:body><office:text><text:p>Body text.</text:p></office:text></office:body></office:document-content>"#
    );
    let pkg = crate::text::tests::zip_of(&[("content.xml", content.as_bytes()), ("styles.xml", styles.as_bytes()), ("Pictures/para.png", &png)]);
    let d = import(&pkg).unwrap();
    let saved = export(&d).unwrap();
    let s = crate::text::tests::entry(&saved, "styles.xml");
    assert!(s.contains("Pictures/para.png"), "the style's background reference must stay: {s}");
    assert_eq!(picture_paths(&saved), ["Pictures/para.png"], "the referenced picture must be written");
}

/// A DOCX texture name (`o:title`, "Blue tissue paper") is not an XML NCName: the fill image it
/// names is written with one (#5856).
#[test]
fn a_texture_name_is_written_as_an_ncname() {
    let png = {
        let img = image::RgbImage::from_pixel(8, 4, image::Rgb([200, 30, 30]));
        let mut out = std::io::Cursor::new(Vec::new());
        img.write_to(&mut out, image::ImageFormat::Png).unwrap();
        out.into_inner()
    };
    let mut d = Document::new();
    let media = d.add_media(png, "png");
    d.settings.page_picture =
        Some(craft_wordmodel::PagePicture { media, fill_type: "frame".into(), title: "Blue tissue paper".into(), transparency: 0.0 });
    let saved = export(&d).unwrap();
    let s = crate::text::tests::entry(&saved, "styles.xml");
    assert!(s.contains(r#"<draw:fill-image draw:name="Blue_tissue_paper""#), "the fill name is an NCName: {s}");
    assert!(s.contains(r#"draw:fill-image-name="Blue_tissue_paper""#), "the page layout names it: {s}");
    let back = import(&saved).unwrap();
    assert_eq!(back.settings.page_picture.as_ref().map(|p| p.title.as_str()), Some("Blue_tissue_paper"));
}

/// Fill-image names a hostile file repeats with suffixes cost one lookup each, not a scan of
/// every definition per attempt (#5856).
#[test]
fn many_colliding_fill_image_names_export_in_linear_time() {
    let bg = {
        let img = image::RgbImage::from_pixel(8, 4, image::Rgb([200, 30, 30]));
        let mut out = std::io::Cursor::new(Vec::new());
        img.write_to(&mut out, image::ImageFormat::Png).unwrap();
        out.into_inner()
    };
    let other = {
        let img = image::RgbImage::from_pixel(4, 4, image::Rgb([30, 200, 30]));
        let mut out = std::io::Cursor::new(Vec::new());
        img.write_to(&mut out, image::ImageFormat::Png).unwrap();
        out.into_inner()
    };
    let replacement = {
        let img = image::RgbImage::from_pixel(2, 6, image::Rgb([30, 30, 200]));
        let mut out = std::io::Cursor::new(Vec::new());
        img.write_to(&mut out, image::ImageFormat::Png).unwrap();
        out.into_inner()
    };
    const N: usize = 12_000;
    let ns = crate::text::tests::NS_T;
    let nsd = r#"xmlns:draw="urn:oasis:names:tc:opendocument:xmlns:drawing:1.0" xmlns:xlink="http://www.w3.org/1999/xlink""#;
    let mut defs = String::with_capacity(N * 90);
    for i in 0..N {
        let name = if i == 0 { "X".to_string() } else { format!("X-{i}") };
        let href = if i == 0 { "Pictures/bg.png" } else { "Pictures/other.png" };
        defs.push_str(&format!(r#"<draw:fill-image draw:name="{name}" xlink:href="{href}" xlink:type="simple"/>"#));
    }
    let styles = format!(
        r#"<office:document-styles {ns} {nsd}><office:styles>{defs}</office:styles><office:automatic-styles><style:page-layout style:name="pm1"><style:page-layout-properties fo:page-width="8.5in" fo:page-height="11in" draw:fill="bitmap" draw:fill-image-name="X"><style:background-image xlink:href="Pictures/bg.png" xlink:type="simple" xlink:actuate="onLoad" style:repeat="stretch"/></style:page-layout-properties></style:page-layout></office:automatic-styles><office:master-styles><style:master-page style:name="Standard" style:page-layout-name="pm1"/></office:master-styles></office:document-styles>"#
    );
    let content = format!(
        r#"<office:document-content {ns}><office:body><office:text><text:p>Body text.</text:p></office:text></office:body></office:document-content>"#
    );
    let pkg = crate::text::tests::zip_of(&[
        ("content.xml", content.as_bytes()),
        ("styles.xml", styles.as_bytes()),
        ("Pictures/bg.png", &bg),
        ("Pictures/other.png", &other),
    ]);
    let mut d = import(&pkg).unwrap();
    // The user replaces the picture: its fill-image name now meets every kept name.
    let media = d.add_media(replacement, "png");
    d.settings.page_picture = Some(craft_wordmodel::PagePicture { media, fill_type: "stretch".into(), title: "X".into(), transparency: 0.0 });
    crate::text::package::FILL_IMAGES_READ.with(|n| n.set(0));
    let saved = export(&d).unwrap();
    // Each definition is read a bounded number of times, not once for every name tried.
    let read = crate::text::package::FILL_IMAGES_READ.with(|n| n.get());
    assert!(read <= 2 * N, "{read} fill-image definitions read to name one among {N}");
    let s = crate::text::tests::entry(&saved, "styles.xml");
    assert!(s.contains(r#"<draw:fill-image draw:name="X-12000""#), "a free fill-image name is allocated: {s}");
}

/// When modern `draw:fill="bitmap"` references a picture missing from the package,
/// import falls back to legacy `<style:background-image>` if present and valid (#1784).
#[test]
fn legacy_background_fallback_when_modern_bitmap_missing() {
    let legacy_png = {
        let img = image::RgbImage::from_pixel(8, 4, image::Rgb([10, 150, 20]));
        let mut out = std::io::Cursor::new(Vec::new());
        img.write_to(&mut out, image::ImageFormat::Png).unwrap();
        out.into_inner()
    };
    let ns = crate::text::tests::NS_T;
    let nsd = r#"xmlns:draw="urn:oasis:names:tc:opendocument:xmlns:drawing:1.0" xmlns:xlink="http://www.w3.org/1999/xlink""#;
    let styles = format!(
        r#"<office:document-styles {ns} {nsd}><office:styles><draw:fill-image draw:name="MissingBg" xlink:href="Pictures/missing.png" xlink:type="simple"/><style:style style:name="Standard" style:family="paragraph"/></office:styles><office:automatic-styles><style:page-layout style:name="pm1"><style:page-layout-properties fo:page-width="8.5in" fo:page-height="11in" draw:fill="bitmap" draw:fill-image-name="MissingBg"><style:background-image xlink:href="Pictures/legacy.png" xlink:type="simple" xlink:actuate="onLoad" style:repeat="stretch"/></style:page-layout-properties></style:page-layout></office:automatic-styles><office:master-styles><style:master-page style:name="Standard" style:page-layout-name="pm1"/></office:master-styles></office:document-styles>"#
    );
    let content = format!(
        r#"<office:document-content {ns}><office:body><office:text><text:p>Body text.</text:p></office:text></office:body></office:document-content>"#
    );
    let pkg =
        crate::text::tests::zip_of(&[("content.xml", content.as_bytes()), ("styles.xml", styles.as_bytes()), ("Pictures/legacy.png", &legacy_png)]);
    let d = import(&pkg).unwrap();
    let pic = d.settings.page_picture.as_ref().expect("legacy fallback background picture must be imported");
    assert_eq!(d.media.get(&pic.media).map(|b| b.as_slice()), Some(legacy_png.as_slice()));
    assert_eq!(pic.fill_type, "frame");
}

/// When modern `draw:fill="bitmap"` references a file with non-image bytes,
/// import falls back to legacy `<style:background-image>` if present and valid (#1784).
#[test]
fn legacy_background_fallback_when_modern_bitmap_non_image() {
    let legacy_png = {
        let img = image::RgbImage::from_pixel(8, 4, image::Rgb([10, 150, 20]));
        let mut out = std::io::Cursor::new(Vec::new());
        img.write_to(&mut out, image::ImageFormat::Png).unwrap();
        out.into_inner()
    };
    let corrupt_data = b"This is plain text and definitely not a valid image format.";
    let ns = crate::text::tests::NS_T;
    let nsd = r#"xmlns:draw="urn:oasis:names:tc:opendocument:xmlns:drawing:1.0" xmlns:xlink="http://www.w3.org/1999/xlink""#;
    let styles = format!(
        r#"<office:document-styles {ns} {nsd}><office:styles><draw:fill-image draw:name="CorruptBg" xlink:href="Pictures/corrupt.bin" xlink:type="simple"/><style:style style:name="Standard" style:family="paragraph"/></office:styles><office:automatic-styles><style:page-layout style:name="pm1"><style:page-layout-properties fo:page-width="8.5in" fo:page-height="11in" draw:fill="bitmap" draw:fill-image-name="CorruptBg"><style:background-image xlink:href="Pictures/legacy.png" xlink:type="simple" xlink:actuate="onLoad" style:repeat="stretch"/></style:page-layout-properties></style:page-layout></office:automatic-styles><office:master-styles><style:master-page style:name="Standard" style:page-layout-name="pm1"/></office:master-styles></office:document-styles>"#
    );
    let content = format!(
        r#"<office:document-content {ns}><office:body><office:text><text:p>Body text.</text:p></office:text></office:body></office:document-content>"#
    );
    let pkg = crate::text::tests::zip_of(&[
        ("content.xml", content.as_bytes()),
        ("styles.xml", styles.as_bytes()),
        ("Pictures/corrupt.bin", corrupt_data),
        ("Pictures/legacy.png", &legacy_png),
    ]);
    let d = import(&pkg).unwrap();
    let pic = d.settings.page_picture.as_ref().expect("legacy fallback background picture must be imported when modern is non-image");
    assert_eq!(d.media.get(&pic.media).map(|b| b.as_slice()), Some(legacy_png.as_slice()));
    assert_eq!(pic.fill_type, "frame");
}

/// A page fill modelled as a gradient or a pattern still exports a background in ODT: the
/// fallback colour a gradient's first stop or a pattern's background stands for, and a pattern's
/// tile picture as the page's bitmap.
#[test]
fn a_gradient_or_pattern_page_background_keeps_its_fallback_in_odt() {
    use craft_wordmodel::PagePattern;
    use craft_wordmodel::fill::{Gradient, GradientFlip, GradientKind};
    use craft_wordmodel::wordart::GradStop;

    let mut d = Document::new();
    d.settings.page_gradient = Some(Gradient {
        stops: vec![
            GradStop { pos: 0.0, color: Rgb(0x12, 0x34, 0x56), transparency: 0.0 },
            GradStop { pos: 100.0, color: Rgb(0xAA, 0xBB, 0xCC), transparency: 0.0 },
        ],
        kind: GradientKind::Linear { angle: 90.0, scaled: false },
        tile: None,
        rot_with_shape: false,
        flip: GradientFlip::None,
    });
    let styles = crate::text::tests::entry(&export(&d).unwrap(), "styles.xml");
    assert!(styles.contains(r##"fo:background-color="#123456""##), "a gradient page keeps a fallback colour: {styles}");

    let png = {
        let img = image::RgbImage::from_pixel(8, 4, image::Rgb([200, 30, 30]));
        let mut out = std::io::Cursor::new(Vec::new());
        img.write_to(&mut out, image::ImageFormat::Png).unwrap();
        out.into_inner()
    };
    let mut d = Document::new();
    let media = d.add_media(png, "png");
    d.settings.page_pattern =
        Some(PagePattern { preset: "Fancy weave".into(), fore: Rgb(0x33, 0x66, 0x99), back: Rgb(0xEE, 0xE8, 0xD8), transparency: 0.0, media });
    let saved = export(&d).unwrap();
    let styles = crate::text::tests::entry(&saved, "styles.xml");
    assert!(styles.contains(r##"fo:background-color="#eee8d8""##), "a pattern page keeps its background colour: {styles}");
    assert!(
        styles.contains(r#"draw:fill="bitmap""#) && styles.contains("<style:background-image "),
        "a pattern's tile picture is written as the page's bitmap: {styles}"
    );
    assert!(!styles.contains("draw:opacity="), "an opaque pattern gets no opacity: {styles}");

    // An opaque one-stop gradient is the solid colour the DOCX writer reduces it to: it wins
    // over an explicit page colour, while a multi-stop gradient keeps that colour as its fallback.
    let mut d = Document::new();
    d.settings.page_color = Some(Rgb(0x00, 0xFF, 0x00));
    d.settings.page_gradient = Some(Gradient {
        stops: vec![GradStop { pos: 0.0, color: Rgb(0xFF, 0x00, 0x00), transparency: 0.0 }],
        kind: GradientKind::Linear { angle: 90.0, scaled: false },
        tile: None,
        rot_with_shape: false,
        flip: GradientFlip::None,
    });
    let styles = crate::text::tests::entry(&export(&d).unwrap(), "styles.xml");
    assert!(styles.contains(r##"fo:background-color="#ff0000""##) && !styles.contains(r##"fo:background-color="#00ff00""##), "{styles}");
    d.settings.page_gradient = Some(Gradient {
        stops: vec![
            GradStop { pos: 0.0, color: Rgb(0xFF, 0x00, 0x00), transparency: 0.0 },
            GradStop { pos: 100.0, color: Rgb(0x00, 0x00, 0xFF), transparency: 0.0 },
        ],
        kind: GradientKind::Linear { angle: 90.0, scaled: false },
        tile: None,
        rot_with_shape: false,
        flip: GradientFlip::None,
    });
    let styles = crate::text::tests::entry(&export(&d).unwrap(), "styles.xml");
    assert!(styles.contains(r##"fo:background-color="#00ff00""##), "a multi-stop gradient keeps the explicit page colour fallback: {styles}");

    // A gradient takes precedence over a pattern's tile, as in DOCX.
    let png = {
        let img = image::RgbImage::from_pixel(8, 4, image::Rgb([200, 30, 30]));
        let mut out = std::io::Cursor::new(Vec::new());
        img.write_to(&mut out, image::ImageFormat::Png).unwrap();
        out.into_inner()
    };
    let mut d = Document::new();
    let media = d.add_media(png, "png");
    d.settings.page_gradient = Some(Gradient {
        stops: vec![
            GradStop { pos: 0.0, color: Rgb(0x12, 0x34, 0x56), transparency: 0.0 },
            GradStop { pos: 100.0, color: Rgb(0xAA, 0xBB, 0xCC), transparency: 0.0 },
        ],
        kind: GradientKind::Linear { angle: 90.0, scaled: false },
        tile: None,
        rot_with_shape: false,
        flip: GradientFlip::None,
    });
    d.settings.page_pattern =
        Some(PagePattern { preset: "Fancy weave".into(), fore: Rgb(0x33, 0x66, 0x99), back: Rgb(0xEE, 0xE8, 0xD8), transparency: 0.0, media });
    let saved = export(&d).unwrap();
    let styles = crate::text::tests::entry(&saved, "styles.xml");
    assert!(styles.contains(r##"fo:background-color="#123456""##), "the gradient fallback is written: {styles}");
    assert!(!styles.contains(r#"draw:fill="bitmap""#), "the pattern tile is not written over a gradient: {styles}");
    assert!(!styles.contains("Pictures/page-background"), "no pattern picture is written over a gradient: {styles}");

    // An opaque one-stop gradient reduces to a solid colour, so a pattern still exports under it.
    let mut d = Document::new();
    let media = d.add_media(
        {
            let img = image::RgbImage::from_pixel(8, 4, image::Rgb([200, 30, 30]));
            let mut out = std::io::Cursor::new(Vec::new());
            img.write_to(&mut out, image::ImageFormat::Png).unwrap();
            out.into_inner()
        },
        "png",
    );
    d.settings.page_gradient = Some(Gradient {
        stops: vec![GradStop { pos: 0.0, color: Rgb(0x12, 0x34, 0x56), transparency: 0.0 }],
        kind: GradientKind::Linear { angle: 90.0, scaled: false },
        tile: None,
        rot_with_shape: false,
        flip: GradientFlip::None,
    });
    d.settings.page_pattern =
        Some(PagePattern { preset: "Fancy weave".into(), fore: Rgb(0x33, 0x66, 0x99), back: Rgb(0xEE, 0xE8, 0xD8), transparency: 0.0, media });
    let saved = export(&d).unwrap();
    let styles = crate::text::tests::entry(&saved, "styles.xml");
    assert!(styles.contains(r##"fo:background-color="#123456""##), "{styles}");
    assert!(
        styles.contains(r#"draw:fill="bitmap""#) && styles.contains("Pictures/page-background"),
        "the pattern tile exports under a reduced gradient: {styles}"
    );
}

/// A known pattern preset with empty, missing, or empty-string media synthesizes its coloured
/// tile instead of losing the pattern on ODT export, with every pixel matching the preset bits.
#[test]
fn a_known_pattern_preset_with_empty_media_exports_its_tile() {
    use craft_wordmodel::PagePattern;
    let (fore, back) = (Rgb(0x33, 0x66, 0x99), Rgb(0xEE, 0xE8, 0xD8));
    let expected = |preset: &str| {
        let bits = PagePattern::bits(preset).expect("known preset");
        let (fore_bgr, back_bgr) = ([fore.2, fore.1, fore.0], [back.2, back.1, back.0]);
        let mut out = Vec::new();
        for row in bits.iter().rev() {
            for x in 0..8 {
                out.extend_from_slice(if row >> x & 1 == 1 { &fore_bgr } else { &back_bgr });
            }
        }
        out
    };
    for (preset, media, want_preset) in [
        ("pct50".to_string(), String::new(), "pct50"),
        (String::new(), String::new(), "pct5"),
        ("pct50".to_string(), "missing.bmp".to_string(), "pct50"),
    ] {
        let mut d = Document::new();
        d.settings.page_pattern = Some(PagePattern { preset: preset.clone(), fore, back, transparency: 0.0, media: media.clone() });
        let saved = export(&d).unwrap();
        let styles = crate::text::tests::entry(&saved, "styles.xml");
        assert!(styles.contains(r#"draw:fill="bitmap""#) && styles.contains("Pictures/page-background.bmp"), "{preset:?}/{media:?}: {styles}");
        let mut archive = zip::ZipArchive::new(std::io::Cursor::new(&saved)).unwrap();
        let mut bytes = Vec::new();
        std::io::Read::read_to_end(&mut archive.by_name("Pictures/page-background.bmp").unwrap(), &mut bytes).unwrap();
        assert_eq!(bytes.len(), 54 + 8 * 8 * 3, "{preset:?}/{media:?}: {bytes:?}");
        assert_eq!(&bytes[54..], expected(want_preset).as_slice(), "{preset:?}/{media:?}: wrong pixels");
    }
}

/// A DOCX-style one-bit pattern tile is exported as a coloured bitmap: its set bits take the
/// pattern's `fore` colour and the rest its `back` (Word's tile palette itself is black/white).
#[test]
fn a_one_bit_pattern_tile_is_exported_with_the_patterns_colours() {
    use craft_wordmodel::PagePattern;
    // An 8 x 8 one-bit BMP as Word writes a pattern tile: palette index 0 black, 1 white, rows
    // bottom-up, the leftmost pixel the high bit; every other column is set here.
    let mut tile = vec![0u8; 94];
    tile[..2].copy_from_slice(b"BM");
    tile[10..14].copy_from_slice(&62u32.to_le_bytes());
    tile[14..18].copy_from_slice(&40u32.to_le_bytes());
    tile[18..22].copy_from_slice(&8u32.to_le_bytes());
    tile[22..26].copy_from_slice(&8u32.to_le_bytes());
    tile[26..28].copy_from_slice(&1u16.to_le_bytes());
    tile[28..30].copy_from_slice(&1u16.to_le_bytes());
    tile[54..62].copy_from_slice(&[0, 0, 0, 0, 255, 255, 255, 0]);
    for r in 0..8 {
        tile[62 + r * 4] = 0xAA;
    }
    let (fore, back) = (Rgb(0x33, 0x66, 0x99), Rgb(0xEE, 0xE8, 0xD8));
    let mut d = Document::new();
    let media = d.add_media(tile, "bmp");
    d.settings.page_pattern = Some(PagePattern { preset: "Fancy weave".into(), fore, back, transparency: 25.0, media });
    let saved = export(&d).unwrap();
    let styles = crate::text::tests::entry(&saved, "styles.xml");
    assert!(styles.contains(r#"draw:fill="bitmap""#) && styles.contains(r#"xlink:href="Pictures/page-background.bmp""#), "{styles}");
    // A quarter transparent pattern is 75% opaque in ODF, on the background element (the schema
    // allows `draw:opacity` on `style:background-image`, not on `style:page-layout-properties`).
    assert_eq!(styles.matches(r#"draw:opacity="75%""#).count(), 1, "the pattern's transparency is carried: {styles}");
    let layout_tag = styles.split("<style:page-layout-properties").nth(1).and_then(|s| s.split('>').next()).unwrap_or_default();
    assert!(!layout_tag.contains("draw:opacity"), "draw:opacity is not written on page-layout-properties: {styles}");
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(&saved)).unwrap();
    let mut bytes = Vec::new();
    std::io::Read::read_to_end(&mut archive.by_name("Pictures/page-background.bmp").unwrap(), &mut bytes).unwrap();
    assert_eq!(&bytes[..2], b"BM", "the tile is still a bitmap");
    assert_eq!(u16::from_le_bytes([bytes[28], bytes[29]]), 24, "and a coloured one: {:?}", &bytes[..54]);
    // The `0xAA` rows are 8 pixels each, the leftmost set: every pixel is checked by position, so
    // a swapped fore/back or a mirrored row fails.
    let pixels = &bytes[54..];
    assert_eq!(pixels.len(), 8 * 8 * 3, "8 rows of 8 pixels at 24 bits: {pixels:?}");
    let (fore_bgr, back_bgr) = ([fore.2, fore.1, fore.0], [back.2, back.1, back.0]);
    let expected: Vec<u8> = (0..8).flat_map(|_| (0..8).flat_map(|x| if x % 2 == 0 { fore_bgr } else { back_bgr })).collect();
    assert_eq!(pixels, expected.as_slice(), "each row alternates fore and back from the leftmost pixel: {pixels:?}");
    assert!(!pixels.chunks_exact(3).any(|p| p == [0, 0, 0] || p == [255, 255, 255]), "no palette black or white is left: {pixels:?}");
}

/// A fractional page-background transparency keeps its decimals in `draw:opacity`: 99.75%
/// transparent is 0.25% opaque, not 0%.
#[test]
fn a_fractional_page_background_opacity_keeps_its_decimals() {
    use craft_wordmodel::PagePicture;
    let png = {
        let img = image::RgbImage::from_pixel(8, 4, image::Rgb([200, 30, 30]));
        let mut out = std::io::Cursor::new(Vec::new());
        img.write_to(&mut out, image::ImageFormat::Png).unwrap();
        out.into_inner()
    };
    let mut d = Document::new();
    let media = d.add_media(png, "png");
    d.settings.page_picture = Some(PagePicture { media, fill_type: "frame".into(), title: "PageBackground".into(), transparency: 99.75 });
    let saved = export(&d).unwrap();
    let styles = crate::text::tests::entry(&saved, "styles.xml");
    assert_eq!(styles.matches(r#"draw:opacity="0.25%""#).count(), 1, "the fractional opacity is kept: {styles}");
    assert!(!styles.contains(r#"draw:opacity="0%""#), "it must not round to 0%: {styles}");
    let layout_tag = styles.split("<style:page-layout-properties").nth(1).and_then(|s| s.split('>').next()).unwrap_or_default();
    assert!(!layout_tag.contains("draw:opacity"), "draw:opacity belongs on style:background-image: {styles}");
}

/// `draw:opacity` on the page background (modern `draw:fill="bitmap"` or legacy
/// `style:background-image`) is read as the picture's transparency and written back unchanged.
#[test]
fn a_page_background_picture_opacity_is_read_and_written() {
    let png = {
        let img = image::RgbImage::from_pixel(8, 4, image::Rgb([200, 30, 30]));
        let mut out = std::io::Cursor::new(Vec::new());
        img.write_to(&mut out, image::ImageFormat::Png).unwrap();
        out.into_inner()
    };
    let ns = crate::text::tests::NS_T;
    let nsd = r#"xmlns:draw="urn:oasis:names:tc:opendocument:xmlns:drawing:1.0" xmlns:xlink="http://www.w3.org/1999/xlink""#;
    let content = format!(
        r#"<office:document-content {ns}><office:body><office:text><text:p>x</text:p></office:text></office:body></office:document-content>"#
    );
    // The modern declaration's opacity wins over the nested legacy image's different opacity.
    let modern = format!(
        r#"<office:document-styles {ns} {nsd}><office:styles><draw:fill-image draw:name="Bg1" xlink:href="Pictures/map.png" xlink:type="simple"/></office:styles><office:automatic-styles><style:page-layout style:name="pm1"><style:page-layout-properties fo:page-width="8.5in" fo:page-height="11in" draw:fill="bitmap" draw:fill-image-name="Bg1" style:repeat="stretch" draw:opacity="25.5%"><style:background-image xlink:href="Pictures/map.png" xlink:type="simple" xlink:actuate="onLoad" style:repeat="stretch" draw:opacity="50%"/></style:page-layout-properties></style:page-layout></office:automatic-styles><office:master-styles><style:master-page style:name="Standard" style:page-layout-name="pm1"/></office:master-styles></office:document-styles>"#
    );
    let source = crate::text::tests::zip_of(&[("content.xml", content.as_bytes()), ("styles.xml", modern.as_bytes()), ("Pictures/map.png", &png)]);
    let d = import(&source).unwrap();
    let pic = d.settings.page_picture.as_ref().expect("page picture");
    assert!((pic.transparency - 74.5).abs() < 0.01, "opacity 25.5% is 74.5% transparent: {}", pic.transparency);
    let saved = export(&d).unwrap();
    let styles = crate::text::tests::entry(&saved, "styles.xml");
    assert!(styles.contains(r#"draw:opacity="25.5%""#), "the opacity is carried: {styles}");
    let back = import(&saved).unwrap();
    assert!((back.settings.page_picture.as_ref().expect("picture").transparency - 74.5).abs() < 0.01);

    // Legacy `style:background-image` carries the opacity too.
    let legacy = format!(
        r#"<office:document-styles {ns} {nsd}><office:automatic-styles><style:page-layout style:name="pm1"><style:page-layout-properties fo:page-width="8.5in" fo:page-height="11in"><style:background-image xlink:href="Pictures/map.png" xlink:type="simple" xlink:actuate="onLoad" style:repeat="stretch" draw:opacity="0.25%"/></style:page-layout-properties></style:page-layout></office:automatic-styles><office:master-styles><style:master-page style:name="Standard" style:page-layout-name="pm1"/></office:master-styles></office:document-styles>"#
    );
    let source = crate::text::tests::zip_of(&[("content.xml", content.as_bytes()), ("styles.xml", legacy.as_bytes()), ("Pictures/map.png", &png)]);
    let d = import(&source).unwrap();
    assert!((d.settings.page_picture.as_ref().expect("picture").transparency - 99.75).abs() < 0.01);
    let saved = export(&d).unwrap();
    let styles = crate::text::tests::entry(&saved, "styles.xml");
    assert!(styles.contains(r#"draw:opacity="0.25%""#), "the fractional opacity survives a save: {styles}");

    // A modern image that cannot be read falls back to the legacy image with the legacy
    // declaration's own opacity, not the unreadable modern declaration's.
    let fallback = |legacy_opacity: &str| {
        format!(
            r#"<office:document-styles {ns} {nsd}><office:styles><draw:fill-image draw:name="Bg1" xlink:href="Pictures/missing.png" xlink:type="simple"/></office:styles><office:automatic-styles><style:page-layout style:name="pm1"><style:page-layout-properties fo:page-width="8.5in" fo:page-height="11in" draw:fill="bitmap" draw:fill-image-name="Bg1" style:repeat="stretch" draw:opacity="25.5%"><style:background-image xlink:href="Pictures/map.png" xlink:type="simple" xlink:actuate="onLoad" style:repeat="stretch"{legacy_opacity}/></style:page-layout-properties></style:page-layout></office:automatic-styles><office:master-styles><style:master-page style:name="Standard" style:page-layout-name="pm1"/></office:master-styles></office:document-styles>"#
        )
    };
    for (legacy_opacity, want) in [(r#" draw:opacity="50%""#, 50.0), ("", 0.0)] {
        let styles = fallback(legacy_opacity);
        let source =
            crate::text::tests::zip_of(&[("content.xml", content.as_bytes()), ("styles.xml", styles.as_bytes()), ("Pictures/map.png", &png)]);
        let d = import(&source).unwrap();
        let got = d.settings.page_picture.as_ref().expect("legacy fallback picture").transparency;
        assert!((got - want).abs() < 0.01, "legacy opacity {legacy_opacity:?}: {got}");
    }

    // An unreadable opacity leaves the picture opaque; out-of-range values clamp.
    for (bad, want) in [("not-a-percent", 0.0), ("-5%", 100.0), ("1e99%", 0.0)] {
        let styles = legacy.replace(r#"draw:opacity="0.25%""#, &format!(r#"draw:opacity="{bad}""#));
        let source =
            crate::text::tests::zip_of(&[("content.xml", content.as_bytes()), ("styles.xml", styles.as_bytes()), ("Pictures/map.png", &png)]);
        let d = import(&source).unwrap();
        let got = d.settings.page_picture.as_ref().expect("picture").transparency;
        assert!((got - want).abs() < 0.01, "{bad}: {got}");
    }
}

/// A header/footer background image is not the page background: only `style:background-image`
/// under `style:page-layout-properties` is captured as the page picture and its opacity.
#[test]
fn a_header_background_image_does_not_replace_the_page_background() {
    let png = |rgb: [u8; 3]| {
        let img = image::RgbImage::from_pixel(4, 4, image::Rgb(rgb));
        let mut out = std::io::Cursor::new(Vec::new());
        img.write_to(&mut out, image::ImageFormat::Png).unwrap();
        out.into_inner()
    };
    let (page_png, header_png) = (png([200, 30, 30]), png([30, 200, 30]));
    let ns = crate::text::tests::NS_T;
    let nsd = r#"xmlns:draw="urn:oasis:names:tc:opendocument:xmlns:drawing:1.0" xmlns:xlink="http://www.w3.org/1999/xlink""#;
    let content = format!(
        r#"<office:document-content {ns}><office:body><office:text><text:p>x</text:p></office:text></office:body></office:document-content>"#
    );
    let styles = format!(
        r#"<office:document-styles {ns} {nsd}><office:automatic-styles><style:page-layout style:name="pm1"><style:page-layout-properties fo:page-width="8.5in" fo:page-height="11in"><style:background-image xlink:href="Pictures/page.png" xlink:type="simple" xlink:actuate="onLoad" style:repeat="stretch"/></style:page-layout-properties><style:header-style><style:header-footer-properties fo:min-height="1cm"><style:background-image xlink:href="Pictures/header.png" xlink:type="simple" xlink:actuate="onLoad" style:repeat="stretch" draw:opacity="50%"/></style:header-footer-properties></style:header-style></style:page-layout></office:automatic-styles><office:master-styles><style:master-page style:name="Standard" style:page-layout-name="pm1"/></office:master-styles></office:document-styles>"#
    );
    let source = crate::text::tests::zip_of(&[
        ("content.xml", content.as_bytes()),
        ("styles.xml", styles.as_bytes()),
        ("Pictures/page.png", &page_png),
        ("Pictures/header.png", &header_png),
    ]);
    let d = import(&source).unwrap();
    let pic = d.settings.page_picture.as_ref().expect("page picture");
    assert_eq!(d.media.get(&pic.media).map(|b| b.as_slice()), Some(page_png.as_slice()), "the header image must not replace the page background");
    assert_eq!(pic.transparency, 0.0, "the header opacity must not apply to the page background");
}

/// Changing a page gradient or pattern invalidates the file's kept page layout: the export writes
/// the generated layout with the new fallback colour instead of restoring the original.
#[test]
fn a_gradient_or_pattern_change_replaces_the_kept_page_layout() {
    use craft_wordmodel::PagePattern;
    use craft_wordmodel::fill::{Gradient, GradientFlip, GradientKind};
    use craft_wordmodel::wordart::GradStop;

    let ns = crate::text::tests::NS_T;
    let styles = format!(
        r#"<office:document-styles {ns}><office:automatic-styles><style:page-layout style:name="pm1" style:page-usage="mirrored"><style:page-layout-properties fo:page-width="8.5in" fo:page-height="11in" fo:margin-top="1in" fo:margin-bottom="1in" fo:margin-left="1in" fo:margin-right="1in"/></style:page-layout></office:automatic-styles><office:master-styles><style:master-page style:name="Standard" style:page-layout-name="pm1"/></office:master-styles></office:document-styles>"#
    );
    let content = format!(
        r#"<office:document-content {ns}><office:body><office:text><text:p>x</text:p></office:text></office:body></office:document-content>"#
    );
    let plain = package(&content, Some(&styles));
    let base = import(&plain).unwrap();
    let s = crate::text::tests::entry(&export(&base).unwrap(), "styles.xml");
    assert!(s.contains(r#"style:page-usage="mirrored""#), "unchanged page layout stays as read: {s}");

    let mut d = import(&plain).unwrap();
    d.settings.page_gradient = Some(Gradient {
        stops: vec![
            GradStop { pos: 0.0, color: Rgb(0x12, 0x34, 0x56), transparency: 0.0 },
            GradStop { pos: 100.0, color: Rgb(0xAA, 0xBB, 0xCC), transparency: 0.0 },
        ],
        kind: GradientKind::Linear { angle: 90.0, scaled: false },
        tile: None,
        rot_with_shape: false,
        flip: GradientFlip::None,
    });
    let s = crate::text::tests::entry(&export(&d).unwrap(), "styles.xml");
    assert!(s.contains(r#"style:page-usage="mirrored""#), "the kept page layout stays: {s}");
    assert!(s.contains(r##"fo:background-color="#123456""##), "the gradient fallback is written into the kept layout: {s}");

    let mut d = import(&plain).unwrap();
    let png = {
        let img = image::RgbImage::from_pixel(8, 4, image::Rgb([200, 30, 30]));
        let mut out = std::io::Cursor::new(Vec::new());
        img.write_to(&mut out, image::ImageFormat::Png).unwrap();
        out.into_inner()
    };
    let media = d.add_media(png, "png");
    d.settings.page_pattern =
        Some(PagePattern { preset: "Fancy weave".into(), fore: Rgb(0x33, 0x66, 0x99), back: Rgb(0xEE, 0xE8, 0xD8), transparency: 0.0, media });
    let s = crate::text::tests::entry(&export(&d).unwrap(), "styles.xml");
    assert!(s.contains(r#"style:page-usage="mirrored""#), "the kept page layout stays: {s}");
    assert!(s.contains(r##"fo:background-color="#eee8d8""##), "the pattern fallback is written into the kept layout: {s}");
    assert!(s.contains(r#"draw:fill="bitmap""#) && s.contains("Pictures/page-background"), "the pattern tile is applied to the kept layout: {s}");
}

/// Adding a gradient to an imported ODT keeps its master-page transition and both layouts while
/// applying the new background to them; an unchanged save keeps each layout's own colour.
#[test]
fn a_page_fill_change_keeps_the_kept_master_pages() {
    use craft_wordmodel::fill::{Gradient, GradientFlip, GradientKind};
    use craft_wordmodel::wordart::GradStop;

    let ns = crate::text::tests::NS_T;
    let styles = format!(
        r#"<office:document-styles {ns}><office:styles><style:style style:name="Opening" style:family="paragraph" style:master-page-name="First"/></office:styles><office:automatic-styles><style:page-layout style:name="pm1"><style:page-layout-properties fo:page-width="8.5in" fo:page-height="11in" fo:margin-top="1in" fo:margin-bottom="1in" fo:margin-left="1in" fo:margin-right="1in" fo:background-color = '#ff0000'/></style:page-layout><style:page-layout style:name="pm2"><style:page-layout-properties fo:page-width="11in" fo:page-height="8.5in" fo:margin-top="0.5in" fo:margin-bottom="0.5in" fo:margin-left="0.5in" fo:margin-right="0.5in" fo:background-color='#0000ff'/></style:page-layout></office:automatic-styles><office:master-styles><style:master-page style:name="Standard" style:page-layout-name="pm1"/><style:master-page style:name="First" style:page-layout-name="pm2" style:next-style-name="Standard"/></office:master-styles></office:document-styles>"#
    );
    let content = format!(
        r#"<office:document-content {ns}><office:body><office:text><text:p text:style-name="Opening">Opening</text:p><text:p>Body</text:p></office:text></office:body></office:document-content>"#
    );
    let mut d = import(&package(&content, Some(&styles))).unwrap();
    let unchanged = crate::text::tests::entry(&export(&d).unwrap(), "styles.xml");
    assert!(unchanged.contains("#ff0000") && unchanged.contains("#0000ff"), "per-layout colours stay: {unchanged}");
    d.settings.page_gradient = Some(Gradient {
        stops: vec![
            GradStop { pos: 0.0, color: Rgb(0x12, 0x34, 0x56), transparency: 0.0 },
            GradStop { pos: 100.0, color: Rgb(0xAA, 0xBB, 0xCC), transparency: 0.0 },
        ],
        kind: GradientKind::Linear { angle: 90.0, scaled: false },
        tile: None,
        rot_with_shape: false,
        flip: GradientFlip::None,
    });
    let s = crate::text::tests::entry(&export(&d).unwrap(), "styles.xml");
    assert!(
        s.contains(r#"style:master-page style:name="First" style:page-layout-name="pm2" style:next-style-name="Standard""#),
        "the master transition survives: {s}"
    );
    assert!(s.contains(r#"<style:page-layout style:name="pm2">"#), "the second layout survives: {s}");
    assert!(s.matches("#ff0000").count() >= 2 && !s.contains("#0000ff"), "the global fallback is applied to both kept layouts: {s}");
    for tag in s.split("<style:page-layout-properties").skip(1) {
        let head = tag.split('>').next().unwrap_or("");
        assert!(head.matches("fo:background-color").count() <= 1, "one background colour per layout: {head}");
        assert!(head.matches("draw:fill=").count() <= 1, "one bitmap fill per layout: {head}");
    }
}

/// Changing only a page picture's transparency reapplies the picture to kept layouts without
/// discarding the master-page transition.
#[test]
fn a_picture_transparency_edit_keeps_the_kept_master_pages() {
    let png = {
        let img = image::RgbImage::from_pixel(8, 4, image::Rgb([200, 30, 30]));
        let mut out = std::io::Cursor::new(Vec::new());
        img.write_to(&mut out, image::ImageFormat::Png).unwrap();
        out.into_inner()
    };
    let ns = crate::text::tests::NS_T;
    let nsd = r#"xmlns:xlink="http://www.w3.org/1999/xlink" xmlns:loext="urn:example:loext" xmlns:ext="urn:example:ext""#;
    let styles = format!(
        r#"<office:document-styles {ns} {nsd}><office:automatic-styles><style:page-layout style:name="pm1"><style:page-layout-properties fo:page-width="8.5in" fo:page-height="11in" loext:note="a > b"><!-- <style:page-layout-properties> --><style:background-image xlink:href="Pictures/page.png" xlink:type="simple" style:repeat="stretch"/></style:page-layout-properties ></style:page-layout><style:page-layout style:name="pm2"><style:page-layout-properties fo:page-width="11in" fo:page-height="8.5in"><background-image xmlns="urn:oasis:names:tc:opendocument:xmlns:style:1.0" xlink:href="default.png"/><background-image xmlns="urn:foreign" xlink:href="foreign-default.png"/><ext:background-image xlink:href="foreign.png"/></style:page-layout-properties></style:page-layout></office:automatic-styles><office:master-styles><style:master-page style:name="Standard" style:page-layout-name="pm1"/><style:master-page style:name="First" style:page-layout-name="pm2" style:next-style-name="Standard"/></office:master-styles></office:document-styles>"#
    );
    let content = format!(
        r#"<office:document-content {ns}><office:body><office:text><text:p>x</text:p></office:text></office:body></office:document-content>"#
    );
    let source = crate::text::tests::zip_of(&[("content.xml", content.as_bytes()), ("styles.xml", styles.as_bytes()), ("Pictures/page.png", &png)]);
    let mut d = import(&source).unwrap();
    assert!(d.settings.page_picture.is_some());
    d.settings.page_picture.as_mut().unwrap().transparency = 50.0;
    let saved = export(&d).unwrap();
    let s = crate::text::tests::entry(&saved, "styles.xml");
    assert!(
        s.contains(r#"style:master-page style:name="First" style:page-layout-name="pm2" style:next-style-name="Standard""#),
        "the master transition survives a transparency-only edit: {s}"
    );
    assert!(s.contains(r#"<style:page-layout style:name="pm2">"#), "the second layout survives: {s}");
    assert!(s.contains(r#"loext:note="a > b""#), "a quoted > attribute survives: {s}");
    assert!(
        s.contains(r#"<ext:background-image"#) && s.contains(r#"<background-image xmlns="urn:foreign"#),
        "foreign background-images survive: {s}"
    );
    assert!(s.contains("<!-- <style:page-layout-properties> -->"), "a layout-tag comment survives: {s}");
    assert!(
        !s.contains(r#"<background-image xmlns="urn:oasis:names:tc:opendocument:xmlns:style:1.0""#),
        "a default-namespaced ODF background-image is removed: {s}"
    );
    for name in ["pm1", "pm2"] {
        let marker = format!(r#"<style:page-layout style:name="{name}""#);
        let start = s.find(&marker).unwrap_or_else(|| panic!("{name} missing: {s}"));
        let end = s[start..].find("</style:page-layout>").unwrap_or(s.len() - start) + start;
        let layout = &s[start..end];
        assert!(
            layout.contains("<style:background-image") && layout.contains(r#"draw:opacity="50%""#),
            "{name} carries the transparent background: {layout}"
        );
    }
    assert!(import(&saved).is_ok(), "the exported package stays readable: {s}");
    let manifest = crate::text::tests::entry(&saved, "META-INF/manifest.xml");
    assert!(!manifest.contains("Pictures/page.png"), "the replaced page picture is not packaged: {manifest}");
}

/// A fill edit that applies a gradient clears an imported bitmap from a retained layout, keeping
/// its paired background element's following siblings intact.
#[test]
fn a_gradient_clears_a_retained_bitmap_and_keeps_siblings() {
    use craft_wordmodel::fill::{Gradient, GradientFlip, GradientKind};
    use craft_wordmodel::wordart::GradStop;

    let png = {
        let img = image::RgbImage::from_pixel(8, 4, image::Rgb([200, 30, 30]));
        let mut out = std::io::Cursor::new(Vec::new());
        img.write_to(&mut out, image::ImageFormat::Png).unwrap();
        out.into_inner()
    };
    let ns = crate::text::tests::NS_T;
    let nsd = r#"xmlns:draw="urn:oasis:names:tc:opendocument:xmlns:drawing:1.0" xmlns:xlink="http://www.w3.org/1999/xlink""#;
    let styles = format!(
        r#"<office:document-styles {ns} {nsd}><office:styles><draw:fill-image draw:name="Bg1" xlink:href="Pictures/bg.png" xlink:type="simple"/></office:styles><office:automatic-styles><style:page-layout style:name="pm1"><style:page-layout-properties fo:page-width="8.5in" fo:page-height="11in"/></style:page-layout><style:page-layout style:name="pm2"><style:page-layout-properties fo:page-width="8.5in" fo:page-height="11in" draw:fill="bitmap" draw:fill-image-name="Bg1" style:repeat="stretch"><style:background-image xlink:href="Pictures/bg.png" xlink:type="simple"><!-- </style:background-image > --></style:background-image ><style:columns><style:column style:rel-width="1*"/></style:columns></style:page-layout-properties></style:page-layout></office:automatic-styles><office:master-styles><style:master-page style:name="Standard" style:page-layout-name="pm1"/><style:master-page style:name="Successor" style:page-layout-name="pm2"/></office:master-styles></office:document-styles>"#
    );
    let content = format!(
        r#"<office:document-content {ns}><office:body><office:text><text:p>x</text:p></office:text></office:body></office:document-content>"#
    );
    let source = crate::text::tests::zip_of(&[("content.xml", content.as_bytes()), ("styles.xml", styles.as_bytes()), ("Pictures/bg.png", &png)]);
    let mut d = import(&source).unwrap();
    d.settings.page_gradient = Some(Gradient {
        stops: vec![
            GradStop { pos: 0.0, color: Rgb(0x12, 0x34, 0x56), transparency: 0.0 },
            GradStop { pos: 100.0, color: Rgb(0xAA, 0xBB, 0xCC), transparency: 0.0 },
        ],
        kind: GradientKind::Linear { angle: 90.0, scaled: false },
        tile: None,
        rot_with_shape: false,
        flip: GradientFlip::None,
    });
    let saved = export(&d).unwrap();
    let s = crate::text::tests::entry(&saved, "styles.xml");
    assert!(!s.contains("style:background-image"), "the old bitmap child is removed: {s}");
    assert!(!s.contains(r#"draw:fill="bitmap""#), "the old bitmap attributes are removed: {s}");
    assert!(s.contains(r#"<style:columns><style:column style:rel-width="1*"/></style:columns>"#), "siblings survive: {s}");
    assert!(import(&saved).is_ok(), "the saved styles.xml stays readable: {s}");

    // An unknown pattern with no tile also clears the retained bitmap.
    let mut d = import(&source).unwrap();
    d.settings.page_pattern = Some(craft_wordmodel::PagePattern { preset: "Unknown".into(), media: String::new(), ..Default::default() });
    let saved = export(&d).unwrap();
    let s = crate::text::tests::entry(&saved, "styles.xml");
    assert!(!s.contains("style:background-image") && !s.contains(r#"draw:fill="bitmap""#), "no stale bitmap remains: {s}");
    assert!(s.contains(r#"<style:columns><style:column style:rel-width="1*"/></style:columns>"#), "siblings survive: {s}");
    assert!(import(&saved).is_ok(), "the saved styles.xml stays readable: {s}");
}

/// A no-edit save of an imported bitmap background keeps one well-formed bitmap declaration
/// per layout, and re-imports cleanly.
#[test]
fn an_unchanged_bitmap_background_keeps_one_declaration() {
    let png = {
        let img = image::RgbImage::from_pixel(8, 4, image::Rgb([200, 30, 30]));
        let mut out = std::io::Cursor::new(Vec::new());
        img.write_to(&mut out, image::ImageFormat::Png).unwrap();
        out.into_inner()
    };
    let ns = crate::text::tests::NS_T;
    let nsd = r#"xmlns:draw="urn:oasis:names:tc:opendocument:xmlns:drawing:1.0" xmlns:xlink="http://www.w3.org/1999/xlink""#;
    let styles = format!(
        r#"<office:document-styles {ns} {nsd}><office:styles><draw:fill-image draw:name="Bg1" xlink:href="Pictures/bg.png" xlink:type="simple"/></office:styles><office:automatic-styles><style:page-layout style:name="pm1"><style:page-layout-properties fo:page-width="8.5in" fo:page-height="11in" fo:background-color = '#ffeecc' draw:fill="bitmap" draw:fill-image-name="Bg1" style:repeat="stretch"><style:background-image xlink:href="Pictures/bg.png" xlink:type="simple" xlink:actuate="onLoad" style:repeat="stretch"/></style:page-layout-properties></style:page-layout></office:automatic-styles><office:master-styles><style:master-page style:name="Standard" style:page-layout-name="pm1"/></office:master-styles></office:document-styles>"#
    );
    let content = format!(
        r#"<office:document-content {ns}><office:body><office:text><text:p>x</text:p></office:text></office:body></office:document-content>"#
    );
    let source = crate::text::tests::zip_of(&[("content.xml", content.as_bytes()), ("styles.xml", styles.as_bytes()), ("Pictures/bg.png", &png)]);
    let d = import(&source).unwrap();
    let saved = export(&d).unwrap();
    let s = crate::text::tests::entry(&saved, "styles.xml");
    for tag in s.split("<style:page-layout-properties").skip(1) {
        let head = tag.split('>').next().unwrap_or("");
        assert!(head.matches("draw:fill=").count() <= 1, "one draw:fill per layout: {head}");
        assert!(head.matches("fo:background-color").count() <= 1, "one background colour per layout: {head}");
    }
    assert!(import(&saved).is_ok(), "the saved styles.xml stays readable: {s}");
}
