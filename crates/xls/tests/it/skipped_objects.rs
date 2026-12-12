//! What the reader says about drawing objects it does not read, each record assembled here from [MS-XLS]; no Excel-produced file is used.

use super::common;

use common::{bof, cat, compound, eof, read_xls, rec, u16s};

fn stream(sheet_records: &[Vec<u8>]) -> Vec<u8> {
    let xf = rec(0x00E0, &cat(&[&u16s(&[0, 0, 0]), &[0; 14]]));
    let globals = |pos: u32| cat(&[&bof(0x0005), &xf, &rec(0x0085, &cat(&[&pos.to_le_bytes(), &[0, 0, 6, 0], b"Sheet1"])), &eof()]);
    let sheet = cat(&[&bof(0x0010), &sheet_records.concat(), &eof()]);
    cat(&[&globals(globals(0).len() as u32), &sheet])
}

/// An Obj record: FtCmo (ft 0x15, its size, the object type and id, flags) and FtEnd.
fn obj(object_type: u16, id: u16) -> Vec<u8> {
    rec(0x005D, &cat(&[&u16s(&[0x15, 0x12, object_type, id, 0x4011]), &[0; 12], &u16s(&[0, 0])]))
}

fn warnings(sheet_records: &[Vec<u8>]) -> Vec<String> {
    read_xls(&compound("Workbook", &stream(sheet_records))).unwrap().1.warnings
}

fn says(w: &[String], word: &str) -> bool {
    w.iter().any(|m| m.contains(word))
}

#[test]
fn shapes_text_boxes_and_form_controls_are_named_as_not_read() {
    // Rectangle (2), text box (6), check box (0x0B), dialog box (0x0F), list box (0x12).
    for ot in [2, 6, 0x0B, 0x0F, 0x12] {
        assert!(says(&warnings(&[obj(ot, 1)]), "text boxes"), "object type {ot:#04x}");
    }
}

#[test]
fn comments_pictures_charts_and_filter_drop_downs_are_not_shapes() {
    // Comment (0x19), picture (8), the drop-down of an AutoFilter (0x14): read, or reported on their own.
    let w = warnings(&[obj(0x19, 1), obj(8, 2), obj(0x14, 3)]);
    assert!(!says(&w, "text boxes"), "{w:?}");
    assert!(says(&warnings(&[obj(5, 1)]), "charts"), "a chart keeps its own warning");
}

#[test]
fn embedded_ole_storages_are_named_as_not_read() {
    let mut plain = craft_cfb::Writer::new(craft_cfb::Version::V3);
    plain.stream_at("Workbook", stream(&[])).unwrap();
    let mut embedded = craft_cfb::Writer::new(craft_cfb::Version::V3);
    embedded.stream_at("Workbook", stream(&[])).unwrap();
    embedded.stream_at("MBD0000ABCD/Package", vec![1; 8]).unwrap();
    let (plain, embedded) = (read_xls(&plain.finish()).unwrap().1.warnings, read_xls(&embedded.finish()).unwrap().1.warnings);
    assert!(!says(&plain, "OLE") && says(&embedded, "OLE"), "{plain:?} {embedded:?}");
}
