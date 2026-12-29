//! Table cell borders and padding (ODF 1.3 §20.183 `fo:border*`, §20.217–20.221 `fo:padding*`).
//! LibreOffice gives each shared edge to one cell only (left and bottom, the first row's top, the
//! last column's right); WordCraft's cells each have all four sides.

use crate::text::tests::{NS_T, package};
use crate::text::{export, import, parse};
use craft_flow::{Cell, FBlock, Inline};
use craft_wordmodel::props::{Border, BorderStyle, Borders, CellProps};
use craft_wordmodel::{Block, Document, Rgb};

const LO_TABLE: &str = r##"<style:style style:name="A1" style:family="table-cell"><style:table-cell-properties fo:padding="0.1cm" fo:border-left="0.5pt solid #000000" fo:border-right="none" fo:border-top="0.5pt solid #000000" fo:border-bottom="0.5pt solid #000000"/></style:style><style:style style:name="B1" style:family="table-cell"><style:table-cell-properties fo:padding="0.1cm" fo:border="0.5pt solid #000000"/></style:style><style:style style:name="A2" style:family="table-cell"><style:table-cell-properties fo:padding-left="2pt" fo:padding-right="3pt" fo:padding-top="0pt" fo:padding-bottom="1pt" fo:border-left="0.5pt solid #000000" fo:border-right="none" fo:border-top="none" fo:border-bottom="2pt double #ff0000"/></style:style><style:style style:name="B2" style:family="table-cell"><style:table-cell-properties fo:border-left="0.5pt solid #000000" fo:border-right="0.5pt solid #000000" fo:border-top="none" fo:border-bottom="0.5pt dashed #000000"/></style:style>"##;

fn table_doc(styles: &str, cells: [&str; 4]) -> Document {
    let content = format!(
        r#"<office:document-content {NS_T}><office:automatic-styles>{styles}</office:automatic-styles><office:body><office:text><table:table><table:table-column table:number-columns-repeated="2"/><table:table-row><table:table-cell table:style-name="{}"><text:p>a</text:p></table:table-cell><table:table-cell table:style-name="{}"><text:p>b</text:p></table:table-cell></table:table-row><table:table-row><table:table-cell table:style-name="{}"><text:p>c</text:p></table:table-cell><table:table-cell table:style-name="{}"><text:p>d</text:p></table:table-cell></table:table-row></table:table></office:text></office:body></office:document-content>"#,
        cells[0], cells[1], cells[2], cells[3]
    );
    import(&package(&content, None)).unwrap()
}

fn cells(d: &Document) -> Vec<CellProps> {
    let t = d.body.iter().find_map(|b| if let Block::Table(t) = &**b { Some(t.clone()) } else { None }).expect("a table");
    t.rows.iter().flat_map(|r| r.cells.iter().map(|c| c.props.clone())).collect()
}

fn side(b: Option<Borders>, f: fn(&Borders) -> Option<Border>) -> Option<(BorderStyle, f32)> {
    b.as_ref().and_then(f).filter(|b| b.is_visible()).map(|b| (b.style, b.width))
}

#[test]
fn a_shared_edge_belongs_to_both_cells() {
    let d = table_doc(LO_TABLE, ["A1", "B1", "A2", "B2"]);
    let c = cells(&d);
    // A1's right is "none" but B1's left draws the edge: both cells have it.
    assert_eq!(side(c[0].borders, |b| b.right), Some((BorderStyle::Single, 0.5)));
    // A2's top is "none" but A1's bottom draws it.
    assert_eq!(side(c[2].borders, |b| b.top), Some((BorderStyle::Single, 0.5)));
    // Each cell's own lines.
    assert_eq!(side(c[2].borders, |b| b.bottom), Some((BorderStyle::Double, 2.0)));
    assert_eq!(c[2].borders.and_then(|b| b.bottom).and_then(|b| b.color), Some(Rgb(255, 0, 0)));
    assert_eq!(side(c[3].borders, |b| b.bottom), Some((BorderStyle::Dashed, 0.5)));
}

#[test]
fn cell_padding_is_read() {
    let d = table_doc(LO_TABLE, ["A1", "B1", "A2", "B2"]);
    let c = cells(&d);
    let m = c[0].margins.expect("padding");
    assert!(m.iter().all(|v| (v - 2.835).abs() < 0.01), "{m:?}");
    assert_eq!(c[2].margins, Some([0.0, 2.0, 1.0, 3.0]));
    assert_eq!(c[3].margins, None);
}

#[test]
fn a_table_without_lines_stays_without() {
    let none = r#"<style:style style:name="N" style:family="table-cell"><style:table-cell-properties fo:border="none"/></style:style>"#;
    let d = table_doc(none, ["N", "N", "N", "N"]);
    assert!(cells(&d).iter().all(|c| !c.borders.is_some_and(|b| b.any_visible())));
    let back = import(&export(&d).unwrap()).unwrap();
    assert!(cells(&back).iter().all(|c| !c.borders.is_some_and(|b| b.any_visible())), "{:?}", cells(&back));
}

#[test]
fn borders_and_padding_round_trip() {
    let d = table_doc(LO_TABLE, ["A1", "B1", "A2", "B2"]);
    let back = import(&export(&d).unwrap()).unwrap();
    let (a, b) = (cells(&d), cells(&back));
    for (i, (x, y)) in a.iter().zip(&b).enumerate() {
        for f in [|b: &Borders| b.top, |b: &Borders| b.left, |b: &Borders| b.bottom, |b: &Borders| b.right] {
            assert_eq!(side(x.borders, f), side(y.borders, f), "cell {i}");
        }
        // A cell without padding of its own has the table's (Word's default), written out.
        let shown = |c: &CellProps| c.resolved_margins([0.0, 5.4, 0.0, 5.4]).map(|v| (v * 100.0).round());
        assert_eq!(shown(x), shown(y), "cell {i}");
    }
}

#[test]
fn hostile_borders_do_not_panic() {
    let bad = r#"<style:style style:name="X" style:family="table-cell"><style:table-cell-properties fo:border="1e30pt solid #zzzzzz" fo:padding="-5pt" fo:border-top="solid" fo:border-left="NaNpt dotted" fo:padding-left="1e30pt"/></style:style>"#;
    let d = table_doc(bad, ["X", "X", "X", "missing"]);
    for c in cells(&d) {
        if let Some(b) = c.borders {
            for s in [b.top, b.left, b.bottom, b.right].into_iter().flatten() {
                assert!(s.width.is_finite() && (0.0..=12.0).contains(&s.width), "{s:?}");
            }
        }
        if let Some(m) = c.margins {
            assert!(m.iter().all(|v| (0.0..=1584.0).contains(v)), "{m:?}");
        }
    }
    let _ = export(&d).unwrap();
}

#[test]
fn only_rows_set_to_repeat_are_written_as_header_rows() {
    // LibreOffice's agendas: a table without repeated rows came back with its first row
    // repeating on the next page, because a table style's header row (on by default in Word's
    // table look) was taken for Repeat as header row.
    let mut d = craft_wordmodel::Document::from_text("");
    let mut t = craft_wordmodel::Table::new(3, 2, 400.0);
    assert!(t.props.look.header_row);
    d.body.push(std::sync::Arc::new(craft_wordmodel::Block::Table(t.clone())));
    let out = crate::text::tests::content_of(&crate::text::export(&d).unwrap());
    assert!(!out.contains("table-header-rows"), "{out}");
    // A row set to repeat is one.
    t.rows[0].props.header = true;
    d.body.pop();
    d.body.push(std::sync::Arc::new(craft_wordmodel::Block::Table(t)));
    let out = crate::text::tests::content_of(&crate::text::export(&d).unwrap());
    assert_eq!(out.matches("<table:table-header-rows>").count(), 1, "{out}");
    let back = crate::text::import(&crate::text::export(&d).unwrap()).unwrap();
    let t = back.body.iter().find_map(|b| b.as_table()).unwrap();
    assert_eq!(t.rows.iter().map(|r| r.props.header).collect::<Vec<_>>(), [true, false, false]);
}

#[test]
fn a_table_styles_look_is_written_into_its_cells() {
    // A WordCraft table in a built-in style (blue header row, banded rows, bold header text):
    // ODF has no table styles of that kind, so each cell gets what the style gives it, and
    // LibreOffice (and WordCraft, reopening it) draws the same table.
    let mut d = Document::new();
    let mut t = craft_wordmodel::Table::new(3, 2, 288.0);
    t.props.style = Some("GridTable4AccentBlue".into());
    t.props.look.header_row = true;
    t.props.look.banded_rows = true;
    for (ri, row) in t.rows.iter_mut().enumerate() {
        for (ci, cell) in row.cells.iter_mut().enumerate() {
            cell.blocks = vec![craft_wordmodel::para_block(craft_wordmodel::Paragraph::with_text(&format!("r{ri}c{ci}"), Default::default()))];
        }
    }
    d.body = vec![std::sync::Arc::new(Block::Table(t)), craft_wordmodel::para_block(craft_wordmodel::Paragraph::default())];
    let st = d.styles.table_style("GridTable4AccentBlue").unwrap().parts;
    let back = import(&export(&d).unwrap()).unwrap();
    let c = cells(&back);
    assert_eq!(c[0].shading, st.header_fill, "the header row's fill");
    assert_eq!(c[2].shading, st.band_fill, "the first band's fill");
    assert_eq!(c[4].shading, None, "the second band is unfilled");
    assert!(side(c[2].borders, |b| b.left).is_some(), "the style's cell borders");
    let t = back.body.iter().find_map(|b| if let Block::Table(t) = &**b { Some(t.clone()) } else { None }).unwrap();
    let first = t.rows[0].cells[0].blocks[0].as_para().unwrap();
    assert_eq!(first.runs[0].props.bold, Some(true), "the header row's bold text");
    let body = t.rows[1].cells[1].blocks[0].as_para().unwrap();
    assert_ne!(body.runs[0].props.bold, Some(true));
}

#[test]
fn a_cells_background_picture_is_read_drawn_and_written() {
    // LibreOffice's elegant agenda: a small gradient at the top left of a cell (§17.3
    // `style:background-image`, no-repeat, top left), under its text.
    let png = {
        let img = image::RgbImage::from_pixel(40, 8, image::Rgb([40, 60, 200]));
        let mut out = std::io::Cursor::new(Vec::new());
        img.write_to(&mut out, image::ImageFormat::Png).unwrap();
        out.into_inner()
    };
    let styles = r#"<style:style style:name="C1" style:family="table-cell"><style:table-cell-properties fo:border="none"><style:background-image xlink:href="Pictures/g.png" xlink:type="simple" xlink:actuate="onLoad" style:position="top left" style:repeat="no-repeat"/></style:table-cell-properties></style:style>"#;
    let content = format!(
        r#"<office:document-content {NS_T} xmlns:xlink="http://www.w3.org/1999/xlink"><office:automatic-styles>{styles}</office:automatic-styles><office:body><office:text><table:table><table:table-column/><table:table-row><table:table-cell table:style-name="C1"><text:p>Title</text:p></table:table-cell></table:table-row></table:table></office:text></office:body></office:document-content>"#
    );
    let mut z = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let o = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    z.start_file("mimetype", o).unwrap();
    std::io::Write::write_all(&mut z, b"application/vnd.oasis.opendocument.text").unwrap();
    z.start_file("content.xml", o).unwrap();
    std::io::Write::write_all(&mut z, content.as_bytes()).unwrap();
    z.start_file("Pictures/g.png", o).unwrap();
    std::io::Write::write_all(&mut z, &png).unwrap();
    let d = import(&z.finish().unwrap().into_inner()).unwrap();
    let pic = cells(&d)[0].picture.clone().expect("the cell's picture");
    assert_eq!((pic.repeat, pic.align), (craft_wordmodel::props::PictureRepeat::None, [0.0, 0.0]));
    assert_eq!(pic.size, [30.0, 6.0], "its own size: 40 × 8 pixels at 96 per inch");
    assert!(d.media.contains_key(&pic.media));
    // Written back with the picture in the package.
    let saved = export(&d).unwrap();
    let back = import(&saved).unwrap();
    let again = cells(&back)[0].picture.clone().expect("kept");
    assert_eq!((again.repeat, again.align, again.size), (pic.repeat, pic.align, pic.size));
}

#[test]
fn what_a_covered_cell_holds_stays_out_of_the_document() {
    // ONLYOFFICE writes paragraphs into covered cells (§9.1.5: not shown); they went before the
    // table as empty paragraphs, pushing it down the page.
    let content = format!(
        r#"<office:document-content {NS_T}><office:body><office:text><table:table><table:table-column table:number-columns-repeated="2"/><table:table-row><table:table-cell table:number-columns-spanned="2"><text:p>wide</text:p></table:table-cell><table:covered-table-cell><text:p>hidden</text:p><text:list><text:list-item><text:p/></text:list-item></text:list></table:covered-table-cell></table:table-row><table:table-row><table:table-cell><text:p>a</text:p></table:table-cell><table:table-cell><text:p>b</text:p></table:table-cell></table:table-row></table:table><text:p>after</text:p></office:text></office:body></office:document-content>"#
    );
    let d = import(&package(&content, None)).unwrap();
    assert!(matches!(&*d.body[0], Block::Table(_)), "the table comes first");
    assert_eq!(d.body.len(), 2);
    assert_eq!(d.body[1].as_para().unwrap().text, "after");
    let Block::Table(t) = &*d.body[0] else { panic!() };
    assert_eq!(t.rows[0].cells[0].props.span, 2);
}

/// The cells of `d`'s first table, to change before saving.
fn edit_cells(d: &mut Document, f: impl Fn(&mut [Vec<craft_wordmodel::table::Cell>])) {
    for b in d.body.iter_mut() {
        if let Block::Table(t) = std::sync::Arc::make_mut(b) {
            let mut rows: Vec<Vec<_>> = t.rows.iter().map(|r| r.cells.clone()).collect();
            f(&mut rows);
            for (r, cells) in t.rows.iter_mut().zip(rows) {
                r.cells = cells;
            }
        }
    }
}

fn set_side(c: &mut craft_wordmodel::table::Cell, set: impl Fn(&mut Borders)) {
    let mut b = c.props.borders.unwrap_or_default();
    set(&mut b);
    c.props.borders = Some(b);
}

const HAIR: Border = Border { style: BorderStyle::Single, width: 0.0, color: Some(Rgb(0, 0, 0)), space: 0.0 };
const NO_LINE: Border = Border { style: BorderStyle::None, width: 0.0, color: None, space: 0.0 };

/// storytold/wordcraft#5764: a DOCX cell border of width 0 (`w:sz="0"`, or no `w:sz`) is a line
/// Word draws without giving it room. ODF has no such border, so it is saved at the thinnest line
/// rather than as `none`.
#[test]
fn a_width_0_cell_border_is_saved_as_the_thinnest_line() {
    let mut d = table_doc(LO_TABLE, ["A1", "B1", "A2", "B2"]);
    edit_cells(&mut d, |rows| {
        set_side(&mut rows[0][0], |b| b.bottom = Some(HAIR));
        set_side(&mut rows[1][0], |b| b.top = Some(NO_LINE));
    });
    let out = crate::text::tests::content_of(&crate::text::tests::export_model(&d).unwrap());
    let want = format!(r#"fo:border-bottom="{} solid #000000""#, crate::text::writer::pt(Border::THINNEST));
    assert!(out.contains(&want), "{want} in {out}");
}

/// An edge two cells share is written once; a line with a width wins over a width-0 one, whichever
/// cell states it, so the neighbour's line isn't lost.
#[test]
fn a_shared_edge_keeps_the_line_with_a_width_over_a_width_0_one() {
    let red = Border { style: BorderStyle::Single, width: 2.0, color: Some(Rgb(255, 0, 0)), space: 0.0 };
    let green = Border { style: BorderStyle::Single, width: 1.5, color: Some(Rgb(0, 255, 0)), space: 0.0 };
    let mut d = table_doc(LO_TABLE, ["A1", "B1", "A2", "B2"]);
    edit_cells(&mut d, |rows| {
        set_side(&mut rows[0][0], |b| {
            b.right = Some(red);
            b.bottom = Some(HAIR);
        });
        set_side(&mut rows[0][1], |b| b.left = Some(HAIR));
        set_side(&mut rows[1][0], |b| b.top = Some(green));
    });
    let out = crate::text::tests::content_of(&crate::text::tests::export_model(&d).unwrap());
    assert!(out.contains(r#"fo:border-left="2pt solid #ff0000""#), "the left cell's right line: {out}");
    assert!(out.contains(r#"fo:border-bottom="1.5pt solid #00ff00""#), "the lower cell's top line: {out}");
}

/// Word's files give the bottom line of a cell merged across rows in the last of them; ODF's merged
/// cell is written once, in the first.
#[test]
fn a_cell_merged_across_rows_has_its_last_rows_bottom_line() {
    use craft_wordmodel::props::VMerge;
    let red = Border { style: BorderStyle::Single, width: 2.0, color: Some(Rgb(255, 0, 0)), space: 0.0 };
    let mut d = Document::new();
    let mut t = craft_wordmodel::Table::new(4, 2, 288.0);
    for (r, merge) in [VMerge::Restart, VMerge::Continue, VMerge::Continue].into_iter().enumerate() {
        t.rows[r].cells[0].props.vmerge = merge;
        t.rows[r].cells[0].props.borders = Some(Borders { bottom: (r == 2).then_some(red), ..Borders::default() });
    }
    d.body = vec![std::sync::Arc::new(Block::Table(t)), craft_wordmodel::para_block(craft_wordmodel::Paragraph::default())];
    let back = import(&export(&d).unwrap()).unwrap();
    assert_eq!(side(cells(&back)[0].borders, |b| b.bottom), Some((BorderStyle::Single, 2.0)));
}

/// However many rows it is merged across: the last one's line, not one's before it.
#[test]
fn a_cell_merged_across_many_rows_has_its_last_rows_bottom_line() {
    use craft_wordmodel::props::VMerge;
    let line = |width| Some(Border { style: BorderStyle::Single, width, color: Some(Rgb(255, 0, 0)), space: 0.0 });
    let rows = 1001;
    let mut d = Document::new();
    let mut t = craft_wordmodel::Table::new(rows, 1, 288.0);
    for (r, row) in t.rows.iter_mut().enumerate() {
        row.cells[0].props.vmerge = if r == 0 { VMerge::Restart } else { VMerge::Continue };
        let bottom = if r + 1 == rows { line(2.0) } else { line(1.0) };
        row.cells[0].props.borders = Some(Borders { bottom, ..Borders::default() });
    }
    d.body = vec![std::sync::Arc::new(Block::Table(t)), craft_wordmodel::para_block(craft_wordmodel::Paragraph::default())];
    let back = import(&export(&d).unwrap()).unwrap();
    assert_eq!(side(cells(&back)[0].borders, |b| b.bottom), Some((BorderStyle::Single, 2.0)));
}

/// An ODT file states the line in the merged cell's first row: it stays when the table is written
/// anew.
#[test]
fn a_merged_cell_read_from_odt_keeps_its_bottom_line() {
    let content = format!(
        r#"<office:document-content {NS_T}><office:automatic-styles><style:style style:name="M" style:family="table-cell"><style:table-cell-properties fo:border="none" fo:border-bottom="2pt solid #ff0000"/></style:style><style:style style:name="N" style:family="table-cell"><style:table-cell-properties fo:border="none"/></style:style></office:automatic-styles><office:body><office:text><table:table table:name="T"><table:table-column table:number-columns-repeated="2"/><table:table-row><table:table-cell table:style-name="M" table:number-rows-spanned="2"><text:p>a</text:p></table:table-cell><table:table-cell table:style-name="N"><text:p>b</text:p></table:table-cell></table:table-row><table:table-row><table:covered-table-cell/><table:table-cell table:style-name="N"><text:p>c</text:p></table:table-cell></table:table-row></table:table><text:p>End</text:p></office:text></office:body></office:document-content>"#
    );
    let d = import(&package(&content, None)).unwrap();
    let back = import(&crate::text::tests::export_model(&d).unwrap()).unwrap();
    assert_eq!(side(cells(&back)[0].borders, |b| b.bottom), Some((BorderStyle::Single, 2.0)));
}

/// A one-cell table with style `T` (and `auto` automatic styles), its cell `C`.
fn one_cell_table(auto: &str, styles: Option<&str>) -> Document {
    let content = format!(
        r#"<office:document-content {NS_T}><office:automatic-styles>{auto}</office:automatic-styles><office:body><office:text><table:table table:style-name="T"><table:table-column/><table:table-row><table:table-cell table:style-name="C"><text:p>a</text:p></table:table-cell></table:table-row></table:table></office:text></office:body></office:document-content>"#
    );
    import(&package(&content, styles)).unwrap()
}

fn first_table(d: &Document) -> craft_wordmodel::Table {
    d.body.iter().find_map(|b| if let Block::Table(t) = &**b { Some(t.clone()) } else { None }).expect("a table")
}

/// ODF gives a cell's padding and borders by the page's sides (§20.217, §20.183); a right-to-left
/// table's cells have theirs by its direction, so its start side, at the right, keeps the
/// padding and line drawn at the right, read and written back.
#[test]
fn a_right_to_left_tables_cells_keep_their_padding_and_lines_on_their_sides() {
    let auto = r#"<style:style style:name="T" style:family="table"><style:table-properties style:width="200pt" style:writing-mode="rl-tb"/></style:style><style:style style:name="C" style:family="table-cell"><style:table-cell-properties fo:padding-top="0pt" fo:padding-bottom="0pt" fo:padding-left="2pt" fo:padding-right="8pt" fo:border-left="none" fo:border-right="2pt solid #000000" fo:border-top="none" fo:border-bottom="none"/></style:style>"#;
    let d = one_cell_table(auto, None);
    let t = first_table(&d);
    assert!(t.props.bidi_visual);
    let c = &cells(&d)[0];
    let m = c.margins.expect("padding");
    assert!(m[1] > m[3], "the start side (left, drawn at the right) has the right padding: {m:?}");
    assert!(side(c.borders, |b| b.left).is_some() && side(c.borders, |b| b.right).is_none(), "{:?}", c.borders);
    // Written from the model (not the markup kept as read), and read again.
    let mut fresh = Document::from_text("");
    let mut t = craft_wordmodel::Table::new(1, 1, 200.0);
    t.props.bidi_visual = true;
    t.rows[0].cells[0].props = c.clone();
    fresh.body.push(std::sync::Arc::new(Block::Table(t)));
    let back = import(&export(&fresh).unwrap()).unwrap();
    let b = &cells(&back)[0];
    assert_eq!(b.margins, c.margins, "padding back on its sides");
    for f in [|b: &Borders| b.left, |b: &Borders| b.right] {
        assert_eq!(side(b.borders, f), side(c.borders, f), "lines back on their sides");
    }
}

/// A table style stating no direction takes the tables' `style:default-style` one (§16.4).
#[test]
fn a_table_style_without_a_direction_takes_the_default_styles() {
    let styles = format!(
        r#"<office:document-styles {NS_T}><office:styles><style:default-style style:family="table"><style:table-properties style:writing-mode="rl-tb"/></style:default-style></office:styles></office:document-styles>"#
    );
    let plain = r#"<style:style style:name="T" style:family="table"><style:table-properties style:width="200pt"/></style:style>"#;
    assert!(first_table(&one_cell_table(plain, Some(&styles))).props.bidi_visual);
    let ltr =
        r#"<style:style style:name="T" style:family="table"><style:table-properties style:width="200pt" style:writing-mode="lr-tb"/></style:style>"#;
    assert!(!first_table(&one_cell_table(ltr, Some(&styles))).props.bidi_visual, "its own direction wins");
}

/// A one-cell table WordCraft writes from the model (no markup kept for it).
fn new_table(rtl: bool, align: Option<craft_wordmodel::Align>) -> Block {
    let mut t = craft_wordmodel::Table::new(1, 1, 200.0);
    t.props.bidi_visual = rtl;
    t.props.align = align;
    Block::Table(t)
}

/// ODF's `table:align` names the page's side (§20.300); the model's names the table's own, and a
/// right-to-left table starts at the right. A table at the page's left stays there, read and
/// written.
#[test]
fn a_right_to_left_tables_alignment_keeps_its_side_of_the_page() {
    use craft_wordmodel::Align;
    let at_left = |dir: &str| {
        format!(
            r#"<style:style style:name="T" style:family="table"><style:table-properties style:width="200pt" table:align="left" style:writing-mode="{dir}"/></style:style>"#
        )
    };
    let rtl = first_table(&one_cell_table(&at_left("rl-tb"), None));
    let ltr = first_table(&one_cell_table(&at_left("lr-tb"), None));
    assert_eq!(rtl.props.align.map(|a| a.visual(true)), ltr.props.align, "both at the page's left: {:?}", rtl.props.align);
    assert_ne!(rtl.props.align, ltr.props.align, "the table's own sides differ");
    // Written from the model: a right-to-left table at its start is at the page's right.
    let mut d = Document::from_text("");
    d.body.push(std::sync::Arc::new(new_table(true, Some(Align::Left))));
    let bytes = export(&d).unwrap();
    assert!(crate::text::tests::content_of(&bytes).contains(r#"table:align="right""#));
    assert_eq!(first_table(&import(&bytes).unwrap()).props.align, Some(Align::Left), "back at its start");
}

/// A left-to-right table added to a file whose tables run right to left by default (its
/// `style:default-style`, kept as read) stays left to right.
#[test]
fn a_new_left_to_right_table_ignores_a_right_to_left_default() {
    let styles = format!(
        r#"<office:document-styles {NS_T}><office:styles><style:default-style style:family="table"><style:table-properties style:writing-mode="rl-tb"/></style:default-style></office:styles></office:document-styles>"#
    );
    let plain = r#"<style:style style:name="T" style:family="table"><style:table-properties style:width="200pt"/></style:style>"#;
    let mut d = one_cell_table(plain, Some(&styles));
    d.body.push(std::sync::Arc::new(new_table(false, None)));
    let back = import(&export(&d).unwrap()).unwrap();
    let dirs: Vec<bool> = back.body.iter().filter_map(|b| if let Block::Table(t) = &**b { Some(t.props.bidi_visual) } else { None }).collect();
    assert_eq!(dirs, [true, false], "the file's table keeps the default, the new one its own");
}

#[test]
fn table_repeats_expand_rows_and_cells() {
    // #1342: `table:number-rows-repeated` and `table:number-columns-repeated` are counted, so
    // repeated populated rows and cells survive and repeated blanks keep later cells in place.
    let content = format!(
        r#"<office:document-content {NS_T}><office:body><office:text><table:table>
            <table:table-column table:number-columns-repeated="4"/>
            <table:table-row table:number-rows-repeated="2"><table:table-cell table:number-columns-repeated="2"><text:p>R</text:p></table:table-cell><table:table-cell><text:p>End</text:p></table:table-cell></table:table-row>
            <table:table-row><table:table-cell><text:p>A</text:p></table:table-cell><table:covered-table-cell table:number-columns-repeated="2"/><table:table-cell><text:p>B</text:p></table:table-cell></table:table-row>
            <table:table-row><table:table-cell table:number-columns-spanned="2" table:number-columns-repeated="2"><text:p>S</text:p></table:table-cell><table:covered-table-cell/><table:covered-table-cell/></table:table-row>
            </table:table></office:text></office:body></office:document-content>"#
    );
    let f = parse(&package(&content, None)).unwrap();
    let Some(FBlock::Table(t)) = f.blocks.iter().find(|b| matches!(b, FBlock::Table(_))) else { panic!("no table") };
    let texts = |r: &[Cell]| r.iter().map(Cell::text).collect::<Vec<_>>();
    // The row repeated twice, its first cell twice.
    assert_eq!(t.rows.len(), 4);
    assert_eq!(texts(&t.rows[0]), ["R", "R", "End"]);
    assert_eq!(texts(&t.rows[1]), ["R", "R", "End"]);
    // A covered cell repeated twice keeps B in the fourth column.
    let cells: Vec<(String, bool)> = t.rows[2].iter().map(|c| (c.text(), c.covered)).collect();
    assert_eq!(cells, [("A".to_string(), false), (String::new(), true), (String::new(), true), ("B".to_string(), false)]);
    // A spanning cell repeated twice, its covered columns owed twice.
    let cells: Vec<(String, u32)> = t.rows[3].iter().map(|c| (c.text(), c.colspan)).collect();
    assert_eq!(cells, [("S".to_string(), 2), ("S".to_string(), 2)]);
}

#[test]
fn table_repeats_stop_at_the_caps() {
    // Hostile repeat counts are clamped to the document table's own limits.
    let content = format!(
        r#"<office:document-content {NS_T}><office:body><office:text><table:table>
            <table:table-row><table:table-cell table:number-columns-repeated="4000000000"><text:p>x</text:p></table:table-cell></table:table-row>
            <table:table-row table:number-rows-repeated="4000000000"><table:table-cell><text:p>y</text:p></table:table-cell></table:table-row>
            </table:table></office:text></office:body></office:document-content>"#
    );
    let f = parse(&package(&content, None)).unwrap();
    let Some(FBlock::Table(t)) = f.blocks.iter().find(|b| matches!(b, FBlock::Table(_))) else { panic!("no table") };
    assert_eq!(t.rows.first().map(|r| r.len()), Some(craft_wordmodel::table::MAX_COLS));
    assert_eq!(t.rows.len(), craft_wordmodel::table::MAX_ROWS);
}

#[test]
fn repeated_spanning_cells_respect_the_column_cap() {
    let max_cols = craft_wordmodel::table::MAX_COLS;
    let content = format!(
        r#"<office:document-content {NS_T}><office:body><office:text><table:table><table:table-row><table:table-cell table:number-columns-spanned="2" table:number-columns-repeated="{max_cols}"><text:p>x</text:p></table:table-cell><table:covered-table-cell table:number-columns-repeated="{max_cols}"/></table:table-row></table:table></office:text></office:body></office:document-content>"#
    );
    let f = parse(&package(&content, None)).unwrap();
    let Some(FBlock::Table(t)) = f.blocks.iter().find(|b| matches!(b, FBlock::Table(_))) else { panic!("no table") };
    let row = &t.rows[0];
    let occupied: usize = row.iter().map(|c| c.colspan as usize).sum();
    assert!(occupied <= max_cols, "{occupied} occupied columns exceed {max_cols}");
    assert_eq!(row.len(), max_cols / 2 + 1);
    assert_eq!(occupied, max_cols);
    assert!(row.last().is_some_and(|c| c.covered));
}

#[test]
fn spanning_copies_dropped_by_the_budget_leave_no_covered_placeholders() {
    // Exhaust the cell budget, then two rows each hold a colspan-2 cell repeated twice and two
    // covered cells. Only one spanning copy fits; the second copy's covered placeholder must be
    // consumed with the row, not kept as a covered cell that to_doc turns into a vertical merge.
    let first = r#"<table:table-row table:number-rows-repeated="32767"><table:table-cell table:number-columns-repeated="63"><text:p>x</text:p></table:table-cell></table:table-row>"#;
    let spend = r#"<table:table-row table:number-rows-repeated="100"><table:table-cell><text:p>x</text:p></table:table-cell></table:table-row>"#;
    let target = r#"<table:table-row><table:table-cell table:number-columns-spanned="2" table:number-columns-repeated="2"><text:p>t</text:p></table:table-cell><table:covered-table-cell table:number-columns-repeated="2"/></table:table-row>"#;
    let content = format!(
        r#"<office:document-content {NS_T}><office:body><office:text><table:table>{first}{spend}{target}{target}</table:table></office:text></office:body></office:document-content>"#
    );
    let f = parse(&package(&content, None)).unwrap();
    let Some(FBlock::Table(t)) = f.blocks.iter().find(|b| matches!(b, FBlock::Table(_))) else { panic!("no table") };
    for row in &t.rows[t.rows.len() - 2..] {
        assert_eq!(row.len(), 1, "the dropped spanning copy left no covered placeholder");
        assert!(row.iter().all(|c| !c.covered), "no covered placeholder is kept");
    }
    // And converting to the document model invents no vertical merge there.
    let d = craft_flow::to_doc(&f);
    let dt = d.body.iter().find_map(|b| b.as_table()).expect("a table");
    for row in &dt.rows[dt.rows.len() - 2..] {
        assert_eq!(row.cells.len(), 1, "the last rows keep their spanning cell only");
        assert!(row.cells.iter().all(|c| c.props.vmerge == craft_wordmodel::props::VMerge::None), "no vertical merge is invented");
    }
}

/// Cells in `blocks`, the tables nested in them counted too.
fn all_cells(blocks: &[FBlock]) -> usize {
    blocks
        .iter()
        .map(|b| match b {
            FBlock::Table(t) => t.rows.iter().flatten().map(|c| 1 + all_cells(&c.blocks)).sum(),
            FBlock::Para(_) => 0,
        })
        .sum()
}

#[test]
fn nested_repeats_do_not_multiply_into_millions_of_cells() {
    // A few hundred bytes: a row repeated 32767 times holding a cell repeated 63 times holding a
    // table that repeats the same way. Every repeat is within the table's own caps; only the
    // document-wide limit on repeated copies bounds the whole.
    let inner = r#"<table:table><table:table-row table:number-rows-repeated="32767"><table:table-cell table:number-columns-repeated="63"><text:p>i</text:p></table:table-cell></table:table-row></table:table>"#;
    let content = format!(
        r#"<office:document-content {NS_T}><office:body><office:text><table:table><table:table-row table:number-rows-repeated="32767"><table:table-cell table:number-columns-repeated="63">{inner}</table:table-cell></table:table-row></table:table></office:text></office:body></office:document-content>"#
    );
    let f = parse(&package(&content, None)).unwrap();
    assert!(all_cells(&f.blocks) <= super::super::limits::MAX_REPEAT_CELLS, "the repeats built {} cells", all_cells(&f.blocks));
    // What fits is still expanded: the innermost table, read first, has its repeats.
    let Some(FBlock::Table(t)) = f.blocks.iter().find(|b| matches!(b, FBlock::Table(_))) else { panic!("no table") };
    let Some(FBlock::Table(inner)) = t.rows[0][0].blocks.iter().find(|b| matches!(b, FBlock::Table(_))) else { panic!("no nested table") };
    assert!(inner.rows.len() > 1 && inner.rows[0].len() > 1);
}

#[test]
fn repeats_past_the_budget_are_kept_once() {
    // Rows and cells with content, repeated beyond what the document's budget pays for, come in
    // once; the rows after them are still read.
    let rows = r#"<table:table-row table:number-rows-repeated="32767"><table:table-cell table:number-columns-repeated="63"><text:p>x</text:p></table:table-cell></table:table-row>"#.repeat(4);
    let content = format!(
        r#"<office:document-content {NS_T}><office:body><office:text><table:table>{rows}<table:table-row><table:table-cell><text:p>last</text:p></table:table-cell></table:table-row></table:table></office:text></office:body></office:document-content>"#
    );
    let f = parse(&package(&content, None)).unwrap();
    let Some(FBlock::Table(t)) = f.blocks.iter().find(|b| matches!(b, FBlock::Table(_))) else { panic!("no table") };
    assert!(all_cells(&f.blocks) <= super::super::limits::MAX_REPEAT_WEIGHT);
    assert_eq!(t.rows.last().map(|r| r[0].text()), Some("last".to_string()));
}

/// Cells in the wordmodel `blocks`, the tables nested in them counted too.
fn model_cells(blocks: &[std::sync::Arc<Block>]) -> usize {
    blocks.iter().filter_map(|b| b.as_table()).map(|t| t.rows.iter().flat_map(|r| &r.cells).map(|c| 1 + model_cells(&c.blocks)).sum::<usize>()).sum()
}

#[test]
fn repeats_in_headers_and_footers_share_the_documents_budget() {
    // Many master pages, each with a header and a footer holding the same nested repeated table:
    // the budget is one for the whole file, not one per header or footer.
    let inner = r#"<table:table><table:table-row table:number-rows-repeated="32767"><table:table-cell table:number-columns-repeated="63"><text:p>i</text:p></table:table-cell></table:table-row></table:table>"#;
    let table = format!(
        r#"<table:table><table:table-row table:number-rows-repeated="32767"><table:table-cell table:number-columns-repeated="63">{inner}</table:table-cell></table:table-row></table:table>"#
    );
    let masters: String = (0..20)
        .map(|i| format!(r#"<style:master-page style:name="M{i}" style:page-layout-name="pm1"><style:header>{table}</style:header><style:footer>{table}</style:footer></style:master-page>"#))
        .collect();
    let styles = format!(
        r#"<office:document-styles {NS_T}><office:automatic-styles><style:page-layout style:name="pm1"><style:page-layout-properties fo:page-width="21cm" fo:page-height="29.7cm"/></style:page-layout></office:automatic-styles><office:master-styles>{masters}</office:master-styles></office:document-styles>"#
    );
    let content = format!(
        r#"<office:document-content {NS_T}><office:body><office:text><text:p>x</text:p></office:text></office:body></office:document-content>"#
    );
    let d = import(&package(&content, Some(&styles))).unwrap();
    let total: usize = d.parts.values().map(|p| model_cells(&p.blocks)).sum();
    assert!(d.parts.len() > 1, "the headers and footers were read");
    // The budget plus the one copy of each row and cell that is always kept.
    let limit = super::super::limits::MAX_REPEAT_WEIGHT + 4 * d.parts.len();
    assert!(total <= limit, "the headers and footers built {total} cells (limit {limit})");
}

fn flow_text_bytes(blocks: &[FBlock]) -> usize {
    blocks
        .iter()
        .map(|b| match b {
            FBlock::Para(p) => p.inlines.iter().map(inline_text_bytes).sum::<usize>(),
            FBlock::Table(t) => t.rows.iter().flatten().map(|c| flow_text_bytes(&c.blocks)).sum::<usize>(),
        })
        .sum()
}

fn inline_text_bytes(i: &Inline) -> usize {
    match i {
        Inline::Text(t, _) => t.len(),
        Inline::Note { blocks, .. } => flow_text_bytes(blocks),
        Inline::Comment { comment, .. } => flow_text_bytes(&comment.blocks),
        Inline::Shape { blocks, .. } => flow_text_bytes(blocks),
        Inline::Group { members, .. } => members.iter().map(|m| inline_text_bytes(&m.inline)).sum(),
        _ => 0,
    }
}

#[test]
fn flat_repeats_stay_within_the_cell_budget() {
    // The 611-byte probe: one row repeated 32767 times holding one cell repeated 63 times.
    // Without the document-wide cell budget it built 2,064,321 cells.
    let content = format!(
        r#"<office:document-content {NS_T}><office:body><office:text><table:table><table:table-row table:number-rows-repeated="32767"><table:table-cell table:number-columns-repeated="63"><text:p>x</text:p></table:table-cell></table:table-row></table:table></office:text></office:body></office:document-content>"#
    );
    let f = parse(&package(&content, None)).unwrap();
    let cells = all_cells(&f.blocks);
    let max = super::super::limits::MAX_REPEAT_CELLS;
    assert!(cells <= max, "the repeats built {cells} cells (limit {max})");
    // What fits is still expanded: the row and its cell repeat.
    let Some(FBlock::Table(t)) = f.blocks.iter().find(|b| matches!(b, FBlock::Table(_))) else { panic!("no table") };
    assert!(t.rows.len() > 1, "the rows still expand");
    assert_eq!(t.rows[0].len(), craft_wordmodel::table::MAX_COLS, "the cells still expand");
}

#[test]
fn a_nested_repeated_table_stays_within_the_cell_budget() {
    // The 774-byte probe: an outer row repeated 40 times holding a cell repeated 63 times, each
    // holding a table whose row and cell repeat the same way (6,352,920 cells uncapped).
    let inner = r#"<table:table><table:table-row table:number-rows-repeated="40"><table:table-cell table:number-columns-repeated="63"><text:p>i</text:p></table:table-cell></table:table-row></table:table>"#;
    let content = format!(
        r#"<office:document-content {NS_T}><office:body><office:text><table:table><table:table-row table:number-rows-repeated="40"><table:table-cell table:number-columns-repeated="63">{inner}</table:table-cell></table:table-row></table:table></office:text></office:body></office:document-content>"#
    );
    let f = parse(&package(&content, None)).unwrap();
    let cells = all_cells(&f.blocks);
    let max = super::super::limits::MAX_REPEAT_CELLS;
    assert!(cells <= max, "the repeats built {cells} cells (limit {max})");
    let Some(FBlock::Table(t)) = f.blocks.iter().find(|b| matches!(b, FBlock::Table(_))) else { panic!("no table") };
    let Some(FBlock::Table(inner)) = t.rows[0][0].blocks.iter().find(|b| matches!(b, FBlock::Table(_))) else { panic!("no nested table") };
    assert!(inner.rows.len() > 1 && inner.rows[0].len() > 1, "the nested repeats still expand");
}

#[test]
fn covered_cells_in_repeated_rows_stay_within_the_cell_budget() {
    // Covered cells are cells too: a row of one cell and 62 covered cells repeated 32767 times
    // fills the row cap with covered copies that the document-wide budget must charge for.
    let content = format!(
        r#"<office:document-content {NS_T}><office:body><office:text><table:table><table:table-row table:number-rows-repeated="32767"><table:table-cell><text:p>x</text:p></table:table-cell><table:covered-table-cell table:number-columns-repeated="63"/></table:table-row></table:table></office:text></office:body></office:document-content>"#
    );
    let f = parse(&package(&content, None)).unwrap();
    let cells = all_cells(&f.blocks);
    let max = super::super::limits::MAX_REPEAT_CELLS;
    assert!(cells <= max, "the repeats built {cells} cells (limit {max})");
    let Some(FBlock::Table(t)) = f.blocks.iter().find(|b| matches!(b, FBlock::Table(_))) else { panic!("no table") };
    assert!(t.rows.len() > 1, "the rows still expand");
    assert_eq!(t.rows[0].len(), craft_wordmodel::table::MAX_COLS, "the covered cells still expand");
}

#[test]
fn a_two_cell_row_still_repeats_to_the_row_cap() {
    // The cell budget leaves room for a two-cell row repeated to MAX_ROWS (65,534 cells).
    let content = format!(
        r#"<office:document-content {NS_T}><office:body><office:text><table:table><table:table-row table:number-rows-repeated="32767"><table:table-cell><text:p>a</text:p></table:table-cell><table:table-cell><text:p>b</text:p></table:table-cell></table:table-row></table:table></office:text></office:body></office:document-content>"#
    );
    let f = parse(&package(&content, None)).unwrap();
    let Some(FBlock::Table(t)) = f.blocks.iter().find(|b| matches!(b, FBlock::Table(_))) else { panic!("no table") };
    assert_eq!(t.rows.len(), craft_wordmodel::table::MAX_ROWS);
    assert_eq!(all_cells(&f.blocks), 2 * craft_wordmodel::table::MAX_ROWS);
}

/// The repeat weight's text bound in bytes: [`MAX_REPEAT_WEIGHT`] at [`REPEAT_TEXT_BYTES`] a unit.
fn text_weight_limit() -> usize {
    super::super::limits::MAX_REPEAT_WEIGHT * super::super::limits::REPEAT_TEXT_BYTES
}

#[test]
fn a_repeated_row_does_not_clone_a_large_footnote_without_bound() {
    // A 64 KiB footnote in a cell whose row repeats 32767 times: unweighted, the footnote alone
    // would be cloned about 2 GiB worth. Its text weighs in, so only a bounded number of copies
    // fit, while some repeats still expand.
    let note_text = "n".repeat(64 << 10);
    let content = format!(
        r#"<office:document-content {NS_T}><office:body><office:text><table:table><table:table-row table:number-rows-repeated="32767"><table:table-cell><text:p><text:note text:note-class="footnote"><text:note-citation>1</text:note-citation><text:note-body><text:p>{note_text}</text:p></text:note-body></text:note></text:p></table:table-cell></table:table-row></table:table></office:text></office:body></office:document-content>"#
    );
    let f = parse(&package(&content, None)).unwrap();
    let cells = all_cells(&f.blocks);
    let max = super::super::limits::MAX_REPEAT_CELLS;
    assert!(cells <= max, "the repeats built {cells} cells (limit {max})");
    let bytes = flow_text_bytes(&f.blocks);
    let limit = text_weight_limit() + note_text.len();
    assert!(bytes <= limit, "the repeats cloned {bytes} bytes of footnote text (limit {limit})");
    assert!(bytes > note_text.len(), "the footnote repeats still expand");
}

#[test]
fn a_repeated_row_does_not_clone_a_large_text_box_without_bound() {
    // The same for an owned text box (an `Inline::Shape`): its blocks are cloned with every copy
    // of the cell, so their text weighs in too.
    let ns = r#"xmlns:draw="urn:oasis:names:tc:opendocument:xmlns:drawing:1.0" xmlns:svg="urn:oasis:names:tc:opendocument:xmlns:svg-compatible:1.0""#;
    let shape_text = "s".repeat(64 << 10);
    let content = format!(
        r#"<office:document-content {NS_T} {ns}><office:body><office:text><table:table><table:table-row table:number-rows-repeated="32767"><table:table-cell><text:p><draw:frame draw:name="Box" text:anchor-type="paragraph" svg:width="2in" svg:height="1in"><draw:text-box><text:p>{shape_text}</text:p></draw:text-box></draw:frame></text:p></table:table-cell></table:table-row></table:table></office:text></office:body></office:document-content>"#
    );
    let f = parse(&package(&content, None)).unwrap();
    let cells = all_cells(&f.blocks);
    let max = super::super::limits::MAX_REPEAT_CELLS;
    assert!(cells <= max, "the repeats built {cells} cells (limit {max})");
    let bytes = flow_text_bytes(&f.blocks);
    let limit = text_weight_limit() + shape_text.len();
    assert!(bytes <= limit, "the repeats cloned {bytes} bytes of text box (limit {limit})");
    assert!(bytes > shape_text.len(), "the text box repeats still expand");
}

/// Cells in `blocks`, the tables nested in them and in the notes, comments, text boxes and groups
/// they hold counted too.
fn deep_cells(blocks: &[FBlock]) -> usize {
    fn inline_cells(i: &Inline) -> usize {
        match i {
            Inline::Note { blocks, .. } | Inline::Shape { blocks, .. } => deep_cells(blocks),
            Inline::Comment { comment, .. } => deep_cells(&comment.blocks),
            Inline::Group { members, .. } => members.iter().map(|m| inline_cells(&m.inline)).sum(),
            _ => 0,
        }
    }
    blocks
        .iter()
        .map(|b| match b {
            FBlock::Table(t) => t.rows.iter().flatten().map(|c| 1 + deep_cells(&c.blocks)).sum::<usize>(),
            FBlock::Para(p) => p.inlines.iter().map(inline_cells).sum::<usize>(),
        })
        .sum()
}

/// A table of 1000 rows of 63 cells (by repeat counts), the shape of the probe that built
/// 3,780,060 cells when the repeat weight ignored what a text box or footnote held.
const BIG_INNER_TABLE: &str = r#"<table:table><table:table-row table:number-rows-repeated="1000"><table:table-cell table:number-columns-repeated="63"><text:p>i</text:p></table:table-cell></table:table-row></table:table>"#;

#[test]
fn a_repeated_row_does_not_clone_a_table_in_a_text_box_without_bound() {
    let ns = r#"xmlns:draw="urn:oasis:names:tc:opendocument:xmlns:drawing:1.0" xmlns:svg="urn:oasis:names:tc:opendocument:xmlns:svg-compatible:1.0""#;
    let content = format!(
        r#"<office:document-content {NS_T} {ns}><office:body><office:text><table:table><table:table-row table:number-rows-repeated="32767"><table:table-cell><text:p><draw:frame draw:name="Box" text:anchor-type="paragraph" svg:width="2in" svg:height="1in"><draw:text-box>{BIG_INNER_TABLE}<text:p>after</text:p></draw:text-box></draw:frame></text:p></table:table-cell></table:table-row></table:table></office:text></office:body></office:document-content>"#
    );
    let f = parse(&package(&content, None)).unwrap();
    let cells = deep_cells(&f.blocks);
    let max = super::super::limits::MAX_REPEAT_CELLS;
    // The budget, plus the one copy of the row and cell that is always kept.
    assert!(cells <= max + 2, "the repeats built {cells} cells (limit {})", max + 2);
    assert!(cells > 1000, "the nested table still expands");
}

#[test]
fn a_repeated_row_does_not_clone_a_table_in_a_footnote_without_bound() {
    let content = format!(
        r#"<office:document-content {NS_T}><office:body><office:text><table:table><table:table-row table:number-rows-repeated="32767"><table:table-cell><text:p><text:note text:note-class="footnote"><text:note-citation>1</text:note-citation><text:note-body>{BIG_INNER_TABLE}<text:p>after</text:p></text:note-body></text:note></text:p></table:table-cell></table:table-row></table:table></office:text></office:body></office:document-content>"#
    );
    let f = parse(&package(&content, None)).unwrap();
    let cells = deep_cells(&f.blocks);
    let max = super::super::limits::MAX_REPEAT_CELLS;
    assert!(cells <= max + 2, "the repeats built {cells} cells (limit {})", max + 2);
    assert!(cells > 1000, "the nested table still expands");
}

#[test]
fn a_repeated_row_does_not_clone_a_long_paragraph_style_name() {
    // A custom paragraph style with a 64 KiB ODF name: `Para.extra.style` holds the name until
    // `custom_styles` renames it after the body is read, so a repeated cell's copies clone it
    // first. Each retained cell holds one paragraph that carried the full name.
    let long = "s".repeat(64 << 10);
    let styles = format!(
        r#"<office:document-styles {NS_T}><office:styles><style:style style:name="Standard" style:family="paragraph"/><style:style style:name="{long}" style:family="paragraph"/></office:styles></office:document-styles>"#
    );
    let content = format!(
        r#"<office:document-content {NS_T}><office:body><office:text><table:table><table:table-row table:number-rows-repeated="32767"><table:table-cell table:number-columns-repeated="2"><text:p text:style-name="{long}">x</text:p></table:table-cell></table:table-row></table:table></office:text></office:body></office:document-content>"#
    );
    let f = parse(&package(&content, Some(&styles))).unwrap();
    let cells = all_cells(&f.blocks);
    let cloned_style_bytes = cells.saturating_mul(long.len());
    let limit = text_weight_limit() + 2 * long.len();
    assert!(cloned_style_bytes <= limit, "the repeats cloned {cloned_style_bytes} bytes of style name (limit {limit})");
    assert!(cells > 1, "the repeats still expand");
}

#[test]
fn a_repeated_unstyled_cell_takes_each_columns_default_background() {
    // Two columns defaulting to green and to no background under a blue row: one unstyled cell
    // repeated twice lands in both columns, so its copies take green and blue. A cell with its
    // own style keeps that background in every copy.
    let styles = r##"<style:style style:name="Col" style:family="table-cell"><style:table-cell-properties fo:background-color="#00ff00"/></style:style><style:style style:name="Row" style:family="table-row"><style:table-row-properties fo:background-color="#0000ff"/></style:style><style:style style:name="Own" style:family="table-cell"><style:table-cell-properties fo:background-color="#ff0000"/></style:style>"##;
    let content = format!(
        r##"<office:document-content {NS_T}><office:automatic-styles>{styles}</office:automatic-styles><office:body><office:text><table:table><table:table-column table:default-cell-style-name="Col"/><table:table-column/><table:table-row table:style-name="Row"><table:table-cell table:number-columns-repeated="2"><text:p>a</text:p></table:table-cell></table:table-row><table:table-row><table:table-cell table:style-name="Own" table:number-columns-repeated="2"><text:p>b</text:p></table:table-cell></table:table-row></table:table></office:text></office:body></office:document-content>"##
    );
    let f = parse(&package(&content, None)).unwrap();
    let Some(FBlock::Table(t)) = f.blocks.iter().find(|b| matches!(b, FBlock::Table(_))) else { panic!("no table") };
    let shades = |row: &[Cell]| row.iter().map(|c| c.shading).collect::<Vec<_>>();
    assert_eq!(shades(&t.rows[0]), [Some(Rgb(0, 255, 0)), Some(Rgb(0, 0, 255))]);
    assert_eq!(shades(&t.rows[1]), [Some(Rgb(255, 0, 0)), Some(Rgb(255, 0, 0))]);
}

#[test]
fn a_cell_whose_span_overruns_the_columns_keeps_its_text() {
    // 62 occupied columns leave one. A colspan-2 cell was dropped (copies = 0) and its text lost;
    // it is now kept once with its span clipped, and later repeated copies are still left out.
    let content = format!(
        r#"<office:document-content {NS_T}><office:body><office:text><table:table><table:table-row><table:table-cell table:number-columns-repeated="62"><text:p>a</text:p></table:table-cell><table:table-cell table:number-columns-spanned="2"><text:p>wide</text:p></table:table-cell></table:table-row><table:table-row><table:table-cell table:number-columns-repeated="62"><text:p>a</text:p></table:table-cell><table:table-cell table:number-columns-spanned="2" table:number-columns-repeated="5"><text:p>repeated</text:p></table:table-cell></table:table-row></table:table></office:text></office:body></office:document-content>"#
    );
    let f = parse(&package(&content, None)).unwrap();
    let Some(FBlock::Table(t)) = f.blocks.iter().find(|b| matches!(b, FBlock::Table(_))) else { panic!("no table") };
    let cols = craft_wordmodel::table::MAX_COLS;
    for (row, want) in t.rows.iter().zip(["wide", "repeated"]) {
        assert_eq!(row.len(), cols, "the row keeps its columns");
        let last = row.last().expect("a last cell");
        assert_eq!(last.text(), want, "the clipped cell keeps its text");
        let occupied: usize = row.iter().map(|c| c.colspan.max(1) as usize).sum();
        assert!(occupied <= cols, "{occupied} occupied columns exceed {cols}");
    }
}

#[test]
fn non_repeated_spanning_cells_past_the_column_cap_keep_their_text() {
    // 30 cells of 4 columns and 3 cells of 40 columns pass the 63 columns a table keeps. Each is
    // a single cell, so it is kept (its span clipped) while the row has fewer than 63 cells, and
    // the document's table keeps its text as it did before cells repeated.
    let four: String = (0..30).map(|i| format!(r#"<table:table-cell table:number-columns-spanned="4"><text:p>c{i}</text:p></table:table-cell><table:covered-table-cell table:number-columns-repeated="3"/>"#)).collect();
    let forty: String = (0..3).map(|i| format!(r#"<table:table-cell table:number-columns-spanned="40"><text:p>w{i}</text:p></table:table-cell><table:covered-table-cell table:number-columns-repeated="39"/>"#)).collect();
    let content = format!(
        r#"<office:document-content {NS_T}><office:body><office:text><table:table><table:table-row>{four}</table:table-row><table:table-row>{forty}</table:table-row></table:table></office:text></office:body></office:document-content>"#
    );
    let f = parse(&package(&content, None)).unwrap();
    let Some(FBlock::Table(t)) = f.blocks.iter().find(|b| matches!(b, FBlock::Table(_))) else { panic!("no table") };
    let texts = |r: &Vec<Cell>| r.iter().filter(|c| !c.covered).map(|c| c.text()).collect::<Vec<_>>();
    assert_eq!(texts(&t.rows[0]), (0..30).map(|i| format!("c{i}")).collect::<Vec<_>>());
    assert_eq!(texts(&t.rows[1]), ["w0", "w1", "w2"]);
    let d = import(&package(&content, None)).unwrap();
    let Some(table) = d.body.iter().find_map(|b| b.as_table().cloned()) else { panic!("no table") };
    let doc_texts = |r: &craft_wordmodel::Row| {
        r.cells.iter().map(|c| c.blocks.iter().filter_map(|b| b.as_para().map(|p| p.plain_text())).collect::<String>()).collect::<Vec<_>>()
    };
    assert_eq!(doc_texts(&table.rows[0]), (0..30).map(|i| format!("c{i}")).collect::<Vec<_>>());
    assert_eq!(doc_texts(&table.rows[1]), ["w0", "w1", "w2"]);
}

#[test]
fn a_discarded_empty_row_leaves_its_properties_behind() {
    // A populated row repeated 32766 times leaves room for one more row. An empty styled row is
    // discarded there; its height and keep flag must not attach to the populated row after it.
    let styles = r#"<style:style style:name="Empty" style:family="table-row"><style:table-row-properties style:row-height="1in" fo:keep-together="always"/></style:style><style:style style:name="Next" style:family="table-row"><style:table-row-properties style:min-row-height="0.25in"/></style:style>"#;
    let content = format!(
        r#"<office:document-content {NS_T}><office:automatic-styles>{styles}</office:automatic-styles><office:body><office:text><table:table><table:table-row table:number-rows-repeated="32766"><table:table-cell><text:p>a</text:p></table:table-cell></table:table-row><table:table-row table:style-name="Empty"/><table:table-row table:style-name="Next"><table:table-cell><text:p>b</text:p></table:table-cell></table:table-row></table:table></office:text></office:body></office:document-content>"#
    );
    let f = parse(&package(&content, None)).unwrap();
    let Some(FBlock::Table(t)) = f.blocks.iter().find(|b| matches!(b, FBlock::Table(_))) else { panic!("no table") };
    assert_eq!(t.rows.len(), craft_wordmodel::table::MAX_ROWS);
    let extra = t.extra.as_deref().expect("the last row's height is kept");
    let last = t.rows.len() - 1;
    assert_eq!(extra.heights[last], Some((18.0, false)), "the last row keeps its own height");
    assert!(!extra.keep_rows[last], "and not the discarded row's keep flag");
}
