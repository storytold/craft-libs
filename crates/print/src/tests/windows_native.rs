//! The Windows backend's tests: the printer list, the sheets read from a print-ready PDF and
//! the incremental update that gives them one shape (all platforms), and a job reaching a
//! paused test printer (Windows).

use crate::Error;
use craft_ui::testing::trial;

#[cfg(windows)]
#[trial]
fn the_default_printer_read_retries_invalid_parameter_up_to_four_reads() {
    use crate::windows::default_printer_from;
    use winsafe::co::ERROR;

    let mut reads = 0;
    let printer = default_printer_from(|| {
        reads += 1;
        if reads <= 2 { Err(ERROR::INVALID_PARAMETER) } else { Ok("Office".into()) }
    });
    assert_eq!(printer.as_deref(), Some("Office"));
    assert_eq!(reads, 3);

    for (error, expected_reads) in [(ERROR::INVALID_PARAMETER, 4), (ERROR::FILE_NOT_FOUND, 1)] {
        let mut reads = 0;
        let printer = default_printer_from(|| {
            reads += 1;
            Err(error)
        });
        assert_eq!(printer, None);
        assert_eq!(reads, expected_reads);
    }
}

/// One page of a test PDF: its MediaBox (`None` = inherited from the page tree's root, which is
/// Letter), CropBox and `/Rotate`.
#[derive(Clone, Copy)]
struct TestPage {
    media: Option<[f64; 4]>,
    crop: Option<[f64; 4]>,
    rotate: Option<i32>,
}

const LETTER: TestPage = TestPage { media: Some([0.0, 0.0, 612.0, 792.0]), crop: None, rotate: None };
const TABLOID: TestPage = TestPage { media: Some([0.0, 0.0, 792.0, 1224.0]), crop: None, rotate: None };

/// A print-ready PDF of `pages`, each with a small black square: a classic cross-reference
/// table, or (`compressed`) the pages inside a Flate object stream with a predicted
/// cross-reference stream, as modern writers save. The root page node sets a Letter MediaBox
/// for pages that inherit it.
fn test_pdf(pages: &[TestPage], compressed: bool) -> Vec<u8> {
    test_pdf_with_annotations(pages, compressed, None)
}

fn test_pdf_with_annotations(pages: &[TestPage], compressed: bool, annotations: Option<&str>) -> Vec<u8> {
    let n = pages.len();
    // 1 catalog, 2 page tree, 3 content, then the pages.
    let kids: Vec<String> = (0..n).map(|i| format!("{} 0 R", 4 + i)).collect();
    let mut objects = vec![
        "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
        format!("<< /Type /Pages /Kids [{}] /Count {n} /MediaBox [0 0 612 792] >>", kids.join(" ")),
        "<< /Length 26 >>\nstream\n0 0 0 rg 36 36 72 72 re f\nendstream".to_string(),
    ];
    let rect = |r: [f64; 4]| format!("[{} {} {} {}]", r[0], r[1], r[2], r[3]);
    for p in pages {
        let mut page = "<< /Type /Page /Parent 2 0 R /Resources << >> /Contents 3 0 R".to_string();
        if let Some(m) = p.media {
            page += &format!(" /MediaBox {}", rect(m));
        }
        if let Some(c) = p.crop {
            page += &format!(" /CropBox {}", rect(c));
        }
        if let Some(r) = p.rotate {
            page += &format!(" /Rotate {r}");
        }
        if let Some(annotations) = annotations {
            page += &format!(" /Annots {annotations}");
        }
        objects.push(page + " >>");
    }
    let mut pdf = b"%PDF-1.7\n%\xe2\xe3\xcf\xd3\n".to_vec();
    if !compressed {
        let mut offsets = Vec::new();
        for (i, object) in objects.iter().enumerate() {
            offsets.push(pdf.len());
            pdf.extend_from_slice(format!("{} 0 obj\n{object}\nendobj\n", i + 1).as_bytes());
        }
        let xref = pdf.len();
        pdf.extend_from_slice(format!("xref\n0 {}\n0000000000 65535 f\r\n", offsets.len() + 1).as_bytes());
        for offset in &offsets {
            pdf.extend_from_slice(format!("{offset:010} 00000 n\r\n").as_bytes());
        }
        pdf.extend_from_slice(format!("trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n", offsets.len() + 1).as_bytes());
        return pdf;
    }
    // Objects 1, 2 and the pages go in object stream `stm`; the content stream can't.
    let stm = objects.len() + 1;
    let inside: Vec<usize> = (1..=objects.len()).filter(|&i| i != 3).collect();
    let (mut header, mut body) = (String::new(), String::new());
    for &i in &inside {
        header += &format!("{i} {} ", body.len());
        body += &objects[i - 1];
        body += "\n";
    }
    let packed = miniz_oxide::deflate::compress_to_vec_zlib(format!("{header}{body}").as_bytes(), 6);
    let content_at = pdf.len();
    pdf.extend_from_slice(format!("3 0 obj\n{}\nendobj\n", objects[2]).as_bytes());
    let stm_at = pdf.len();
    pdf.extend_from_slice(
        format!(
            "{stm} 0 obj\n<< /Type /ObjStm /N {} /First {} /Filter /FlateDecode /Length {} >>\nstream\n",
            inside.len(),
            header.len(),
            packed.len()
        )
        .as_bytes(),
    );
    pdf.extend_from_slice(&packed);
    pdf.extend_from_slice(b"\nendstream\nendobj\n");
    let xref_num = stm + 1;
    let xref_at = pdf.len();
    // Rows of 1 + 2 + 1 bytes, PNG "Up"-predicted (filter byte 2), as Acrobat writes them.
    let mut rows: Vec<[u8; 4]> = vec![[0, 0, 0, 255]];
    for i in 1..=xref_num {
        rows.push(match i {
            3 => [1, (content_at >> 8) as u8, content_at as u8, 0],
            i if i == stm => [1, (stm_at >> 8) as u8, stm_at as u8, 0],
            i if i == xref_num => [1, (xref_at >> 8) as u8, xref_at as u8, 0],
            i => [2, 0, stm as u8, inside.iter().position(|&x| x == i).unwrap() as u8],
        });
    }
    let mut predicted = Vec::new();
    let mut prev = [0u8; 4];
    for row in rows {
        predicted.push(2);
        predicted.extend(row.iter().zip(prev).map(|(b, p)| b.wrapping_sub(p)));
        prev = row;
    }
    let packed = miniz_oxide::deflate::compress_to_vec_zlib(&predicted, 6);
    pdf.extend_from_slice(
        format!(
            "{xref_num} 0 obj\n<< /Type /XRef /Size {} /W [1 2 1] /Root 1 0 R /Filter /FlateDecode /DecodeParms << /Predictor 12 /Columns 4 >> /Length {} >>\nstream\n",
            xref_num + 1,
            packed.len()
        )
        .as_bytes(),
    );
    pdf.extend_from_slice(&packed);
    pdf.extend_from_slice(format!("\nendstream\nendobj\nstartxref\n{xref_at}\n%%EOF\n").as_bytes());
    pdf
}

/// Each sheet's printed size (rounded to a point) and rotation.
fn shapes(pdf: &[u8]) -> Vec<((i64, i64), u32)> {
    let read = crate::sheets::read(pdf).unwrap();
    read.sheets.iter().map(|s| ((s.size().0.round() as i64, s.size().1.round() as i64), s.rotate)).collect()
}

#[trial]
fn uncollated_copies_repeat_each_sheet_with_its_back() {
    use crate::sheets::{Repeat, read};
    let postcard = TestPage { media: Some([0.0, 0.0, 360.0, 504.0]), ..LETTER };
    for compressed in [false, true] {
        let pdf = test_pdf(&[LETTER, TABLOID, postcard], compressed);
        let source = shapes(&pdf);
        let sheets = read(&pdf).unwrap();
        let [front, back, last] = [source[0], source[1], source[2]];

        let simplex = sheets.repeated(&[], Repeat { copies: 2, two_sided: false, collate: false }).unwrap().unwrap();
        assert_eq!(shapes(&simplex), [front, front, back, back, last, last]);

        let duplex = sheets.repeated(&[], Repeat { copies: 2, two_sided: true, collate: false }).unwrap().unwrap();
        // A blank back takes the last page's shape. Include it between the last sheet's
        // two fronts, and omit it after the job's final page.
        assert_eq!(shapes(&duplex), [front, back, front, back, last, last, last]);
    }
}

/// The `q … cm … re W n` line a reframed page's content starts with.
fn frame_of(updated: &[u8], original: usize) -> String {
    let tail = String::from_utf8_lossy(&updated[original..]).into_owned();
    tail.lines().find(|l| l.starts_with("q ")).unwrap_or_default().to_string()
}

#[trial]
fn shrink_to_fit_reframes_sheets_on_the_paper() {
    use crate::sheets::{Fit, plan, read};
    // Tabloid onto Letter with an 18 pt margin: 756 / 1224 of the height wins, centred.
    let pdf = test_pdf(&[TABLOID], true);
    let sheets = read(&pdf).unwrap();
    let edits = plan(&sheets.sheets, (612.0, 792.0), Fit::Shrink { margin: 18.0 }).unwrap();
    let updated = sheets.update(&edits).unwrap();
    assert_eq!(shapes(&updated), [((612, 792), 0)]);
    assert_eq!(frame_of(&updated, pdf.len()), "q 0.6176 0 0 0.6176 61.4118 18 cm 0 0 792 1224 re W n");
    let tail = String::from_utf8_lossy(&updated[pdf.len()..]).into_owned();
    assert!(tail.contains("/Contents [7 0 R 3 0 R 8 0 R]"), "the page's own content between q … Q: {tail}");

    // A smaller sheet keeps its size, centred; a sheet with a CropBox is clipped to it, and the
    // crop is what lands centred.
    let card = TestPage { media: Some([0.0, 0.0, 360.0, 504.0]), ..LETTER };
    let cropped = TestPage { crop: Some([100.0, 100.0, 400.0, 500.0]), ..LETTER };
    let pdf = test_pdf(&[card, cropped], false);
    let sheets = read(&pdf).unwrap();
    let edits = plan(&sheets.sheets, (612.0, 792.0), Fit::Shrink { margin: 18.0 }).unwrap();
    assert_eq!(edits.len(), 2);
    assert_eq!(edits[0].frame.as_ref().unwrap().matrix, [1.0, 0.0, 0.0, 1.0, 126.0, 144.0], "never enlarged");
    assert_eq!(edits[1].frame.as_ref().unwrap().matrix, [1.0, 0.0, 0.0, 1.0, 56.0, 96.0]);
    assert_eq!(edits[1].frame.as_ref().unwrap().clip, [100.0, 100.0, 300.0, 400.0]);
    assert_eq!(shapes(&sheets.update(&edits).unwrap()), [((612, 792), 0), ((612, 792), 0)]);

    // The paper's own size: shrunk into the printable area when the printer has margins, as
    // CUPS' auto-fit does, and left alone when it prints to the edge.
    let pdf = test_pdf(&[LETTER], false);
    let sheets = read(&pdf).unwrap();
    assert_eq!(plan(&sheets.sheets, (612.0, 792.0), Fit::Shrink { margin: 12.0 }).unwrap().len(), 1);
    assert!(plan(&sheets.sheets, (612.0, 792.0), Fit::Shrink { margin: 0.0 }).unwrap().is_empty());

    // Sheets of the other orientation turn first, then fit. A Tabloid page with /Rotate 90 is a
    // landscape sheet: turned back to 0 and shrunk; a landscape Tabloid page is turned to 270.
    let pdf = test_pdf(&[LETTER, TestPage { media: Some([0.0, 0.0, 1224.0, 792.0]), ..LETTER }, TestPage { rotate: Some(90), ..TABLOID }], true);
    let sheets = read(&pdf).unwrap();
    let edits = plan(&sheets.sheets, (612.0, 792.0), Fit::Shrink { margin: 0.0 }).unwrap();
    assert_eq!(edits.iter().map(|e| (e.sheet, e.rotate)).collect::<Vec<_>>(), [(1, 270), (2, 0)]);
    assert_eq!(edits[0].frame.as_ref().unwrap().media, (792.0, 612.0), "the paper in the page's unrotated space");
    assert_eq!(shapes(&sheets.update(&edits).unwrap()), [((612, 792), 0), ((612, 792), 270), ((612, 792), 0)]);
}

#[trial]
fn actual_size_prints_paper_sized_sheets_unscaled() {
    use crate::sheets::{Fit, plan, read};
    // The paper's own size is left alone even when the printer has margins: hardware margins clip
    // it, as a word processor's print does, instead of the whole page shrinking.
    let pdf = test_pdf(&[LETTER], false);
    let sheets = read(&pdf).unwrap();
    assert!(plan(&sheets.sheets, (612.0, 792.0), Fit::ActualSize { margin: 12.0 }).unwrap().is_empty());
    assert_eq!(plan(&sheets.sheets, (612.0, 792.0), Fit::Shrink { margin: 12.0 }).unwrap().len(), 1, "shrink-to-fit still shrinks it");
    // A driver's Letter of 215.7 × 279.4 mm is chosen for the sheet (within a quarter of a
    // millimetre), so it is the sheet's paper here too; 0.3 mm off is another paper.
    let mm = |v: f64| v * 72.0 / 25.4;
    assert!(plan(&sheets.sheets, (mm(215.7), mm(279.4)), Fit::ActualSize { margin: 12.0 }).unwrap().is_empty());
    assert_eq!(plan(&sheets.sheets, (mm(215.6), mm(279.4)), Fit::ActualSize { margin: 12.0 }).unwrap().len(), 1);

    // A landscape sheet of the paper's size turns, unscaled.
    let pdf = test_pdf(&[TestPage { media: Some([0.0, 0.0, 792.0, 612.0]), ..LETTER }], false);
    let sheets = read(&pdf).unwrap();
    let edits = plan(&sheets.sheets, (612.0, 792.0), Fit::ActualSize { margin: 12.0 }).unwrap();
    assert_eq!(edits.iter().map(|e| (e.sheet, e.rotate, e.frame.is_none())).collect::<Vec<_>>(), [(0, 270, true)]);

    // Other sizes are fitted as in shrink-to-fit: a Tabloid sheet into the printable area, a
    // smaller sheet centred at its own size.
    let card = TestPage { media: Some([0.0, 0.0, 360.0, 504.0]), ..LETTER };
    let pdf = test_pdf(&[TABLOID, card], false);
    let sheets = read(&pdf).unwrap();
    let actual = plan(&sheets.sheets, (612.0, 792.0), Fit::ActualSize { margin: 18.0 }).unwrap();
    let shrink = plan(&sheets.sheets, (612.0, 792.0), Fit::Shrink { margin: 18.0 }).unwrap();
    assert_eq!(actual, shrink);

    // A sheet just short of the paper (a Word document's 209 × 296 mm page on A4) prints at
    // 100%, centred, however wide the printer's margins: shrinking it into the printable area
    // made its margins print about half a centimetre wider.
    let a4 = (mm(210.0), mm(297.0));
    let short = TestPage { media: Some([0.0, 0.0, mm(209.0), mm(296.0)]), ..LETTER };
    let pdf = test_pdf(&[short], false);
    let sheets = read(&pdf).unwrap();
    let edits = plan(&sheets.sheets, a4, Fit::ActualSize { margin: 12.0 }).unwrap();
    let frame = edits[0].frame.as_ref().expect("reframed onto A4");
    assert_eq!(frame.matrix[0], 1.0, "unscaled");
    assert!((frame.matrix[4] - mm(0.5)).abs() < 1e-6 && (frame.matrix[5] - mm(0.5)).abs() < 1e-6, "{:?}", frame.matrix);
    let shrink = plan(&sheets.sheets, a4, Fit::Shrink { margin: 12.0 }).unwrap();
    assert!(shrink[0].frame.as_ref().unwrap().matrix[0] < 0.98, "shrink-to-fit still shrinks it (to 97.5%)");

    // A sheet a hair over the paper on one side, within the paper tolerance (210.2 × 250 mm on
    // A4), fits too: it prints at 100%, not shrunk by the hair. (210.2 × 200 mm is a landscape
    // sheet: it turns onto A4 as 200 × 210.2 and fits anyway.)
    let over = TestPage { media: Some([0.0, 0.0, mm(210.2), mm(250.0)]), ..LETTER };
    let pdf = test_pdf(&[over], false);
    let sheets = read(&pdf).unwrap();
    let edits = plan(&sheets.sheets, a4, Fit::ActualSize { margin: 12.0 }).unwrap();
    assert_eq!(edits[0].frame.as_ref().expect("reframed onto A4").matrix[0], 1.0, "unscaled");
}

#[trial]
fn shrink_to_fit_refuses_a_sheet_the_output_cannot_represent() {
    use crate::sheets::{Fit, plan, read};
    // A runaway-zoom export: 16 000 000 pt wide. Written with four decimals the scale would be
    // "0" -- a singular matrix, a blank page, reported back as a spooled job.
    let huge = TestPage { media: Some([0.0, 0.0, 16_000_000.0, 792.0]), ..LETTER };
    let pdf = test_pdf(&[huge], false);
    let sheets = read(&pdf).unwrap();
    let refused = plan(&sheets.sheets, (612.0, 792.0), Fit::Shrink { margin: 18.0 });
    assert!(matches!(refused, Err(Error::Spool(ref m)) if m.contains("shrink")), "{refused:?}");
}

#[trial]
fn shrink_to_fit_holds_the_one_percent_scale_boundary() {
    use crate::sheets::{Fit, plan, read};
    // The matrix carries the scale through the four-decimal formatter, so the plan refuses when
    // what would be written is more than 1% off the real scale. Letter with an 18 pt margin gives
    // 576 pt of printable width: a 118 700 pt wide, 120 000 pt tall sheet (no quarter turn) scales
    // by 576 / 118 700 = 0.00485257, written 0.0049 -- 0.98% short, inside the bound, so it
    // prints.
    let inside = TestPage { media: Some([0.0, 0.0, 118_700.0, 120_000.0]), ..LETTER };
    let pdf = test_pdf(&[inside], false);
    let sheets = read(&pdf).unwrap();
    let edits = plan(&sheets.sheets, (612.0, 792.0), Fit::Shrink { margin: 18.0 }).unwrap();
    let updated = sheets.update(&edits).unwrap();
    let frame = frame_of(&updated, pdf.len());
    let written: f64 = frame.split_whitespace().nth(1).unwrap().parse().unwrap();
    let real = edits[0].frame.as_ref().unwrap().matrix[0];
    assert!(written != real && (written - real).abs() < real * 0.01, "just inside the 1% bound the written scale is accepted: {frame}");

    // A 118 750 pt wide sheet: 576 / 118 750 = 0.00485053, written 0.0049, 1.02% off -- refused as
    // an error before anything is sent, rather than printed a percent too small.
    let outside = TestPage { media: Some([0.0, 0.0, 118_750.0, 120_000.0]), ..LETTER };
    let pdf = test_pdf(&[outside], false);
    let sheets = read(&pdf).unwrap();
    let refused = plan(&sheets.sheets, (612.0, 792.0), Fit::Shrink { margin: 18.0 });
    assert!(matches!(refused, Err(Error::Spool(ref m)) if m.contains("shrink") && m.contains("nothing was sent")), "{refused:?}");
}
