//! Tests of the HWP 5.0 reader on files written here record by record, from the record layouts
//! in Hancom's format document.
//!
//! 본 제품은 한글과컴퓨터의 한글 문서 파일(.hwp) 공개 문서를 참고하여 개발하였습니다.

use crate::read::{self, BIN_DATA, CTRL_HEADER, LIST_HEADER, MAX_RECORDS, OLE_SIG, PARA_HEADER, PARA_TEXT, Records, SHAPE_COMPONENT, TABLE};
use crate::{HwpError, sniff};

/// One HWP 5.0 record: header (tag, level, size) and data. A size of 4095 bytes or more is
/// written as 4095 in the header and the size itself in the 4 bytes after it.
pub(crate) fn record(tag: u32, level: u32, data: &[u8]) -> Vec<u8> {
    let size = data.len() as u32;
    let mut out = (tag | (level << 10) | (size.min(0xFFF) << 20)).to_le_bytes().to_vec();
    if size >= 0xFFF {
        out.extend_from_slice(&size.to_le_bytes());
    }
    out.extend_from_slice(data);
    out
}

/// A compound file of these streams.
pub(crate) fn compound(streams: &[(&str, &[u8])]) -> Vec<u8> {
    craft_cfb::write_streams(craft_cfb::Version::V3, streams).unwrap_or_default()
}

/// A FileHeader stream with these flags (0x01 compressed, 0x02 password, 0x04 distribution-only).
fn file_header(flags: u32) -> Vec<u8> {
    let mut head = b"HWP Document File".to_vec();
    head.resize(256, 0);
    head[36..40].copy_from_slice(&flags.to_le_bytes());
    head
}

/// A minimal uncompressed HWP 5.0 file with one paragraph of `text`.
pub(crate) fn hwp(text: &str, flags: u32) -> Vec<u8> {
    let mut chars: Vec<u8> = text.encode_utf16().flat_map(u16::to_le_bytes).collect();
    chars.extend_from_slice(&13u16.to_le_bytes());
    let mut section = record(0x42, 0, &[0u8; 22]); // PARA_HEADER
    section.extend(record(0x43, 1, &chars)); // PARA_TEXT
    compound(&[("FileHeader", &file_header(flags)), ("DocInfo", &[]), ("BodyText/Section0", &section)])
}

/// An uncompressed HWP 5.0 file whose one section holds `section` (records).
pub(crate) fn hwp_with(section: &[u8]) -> Vec<u8> {
    compound(&[("FileHeader", &file_header(0)), ("DocInfo", &[]), ("BodyText/Section0", section)])
}

/// The bytes of the picture item `id` of an opened file, as the package holds them: those of the
/// first item naming the same stream.
fn binary<'a>(rebuilt: &'a read::Rebuilt, id: &str) -> Option<&'a [u8]> {
    let name = &rebuilt.binaries.iter().find(|b| b.id == id)?.name;
    rebuilt.binaries.iter().find(|b| &b.name == name).map(|b| b.data.as_slice())
}

/// Records of 4095 bytes or more carry their size after the header, so the helper makes such
/// records as the reader takes them.
#[test]
fn the_record_helper_writes_extended_sizes() {
    for n in [0usize, 10, 0xFFE, 0xFFF, 5000] {
        let data = record(0x42, 0, &vec![7u8; n]);
        let r = Records::parse(&data);
        assert_eq!((r.recs.len(), r.data(0).len()), (1, n), "{n} bytes");
    }
}

/// A group's members are placed in final units (their rendering matrices multiplied in), so the
/// outermost group's drawing space is its current size, as a nested group's is. Its stored
/// original size (before the group was resized) squeezed the members: a group of lines 159 pt
/// tall was drawn in 220 pt of space, 0.72 times too short.
#[test]
fn hwp5_outer_group_draws_its_members_at_their_size() {
    let put = |d: &mut Vec<u8>, at: usize, v: &[u8]| d[at..at + v.len()].copy_from_slice(v);
    // the component: id(s), then offset, group level, original and current size, matrices
    let component = |ids: &[&[u8; 4]], org: (u32, u32), cur: (u32, u32), at: (f64, f64)| {
        let o = 4 * ids.len();
        let mut d = vec![0u8; o + 44 + 48 * 3];
        for (k, id) in ids.iter().enumerate() {
            put(&mut d, 4 * k, &id[..]);
        }
        put(&mut d, o + 12, &org.0.to_le_bytes());
        put(&mut d, o + 16, &org.1.to_le_bytes());
        put(&mut d, o + 20, &cur.0.to_le_bytes());
        put(&mut d, o + 24, &cur.1.to_le_bytes());
        put(&mut d, o + 42, &1u16.to_le_bytes()); // one scale and rotation pair
        // translation, scale, rotation: each a b c / d e f
        for (m, v) in [[1.0, 0.0, at.0, 0.0, 1.0, at.1], [1.0, 0.0, 0.0, 0.0, 1.0, 0.0], [1.0, 0.0, 0.0, 0.0, 1.0, 0.0]].iter().enumerate() {
            for (k, x) in v.iter().enumerate() {
                put(&mut d, o + 44 + 48 * m + 8 * k, &x.to_le_bytes());
            }
        }
        d
    };
    let mut gso = b" osg".to_vec();
    gso.resize(46, 0);
    put(&mut gso, 16, &15000u32.to_le_bytes());
    put(&mut gso, 20, &10000u32.to_le_bytes());
    let text: Vec<u8> = [11u16, 0, 0, 0, 0, 0, 0, 11, 13].iter().flat_map(|c| c.to_le_bytes()).collect();
    let mut sec = record(PARA_HEADER, 0, &[0; 24]);
    sec.extend(record(PARA_TEXT, 1, &text));
    sec.extend(record(CTRL_HEADER, 1, &gso));
    // a group resized to half its original size; its member already placed at the final size
    sec.extend(record(SHAPE_COMPONENT, 2, &component(&[b"noc$", b"noc$"], (30000, 20000), (15000, 10000), (0.0, 0.0))));
    sec.extend(record(SHAPE_COMPONENT, 3, &component(&[b"cer$"], (15000, 10000), (15000, 10000), (0.0, 0.0))));
    let root = read::section(&sec);
    let group = root.iter("hp:container").next().unwrap_or_else(|| panic!("no group: {root:?}"));
    let size = |tag: &str| group.find(tag).map(|e| (e.get("width").unwrap_or("").to_string(), e.get("height").unwrap_or("").to_string()));
    assert_eq!(size("hp:curSz"), Some(("15000".into(), "10000".into())));
    assert_eq!(size("hp:orgSz"), size("hp:curSz"), "{group:?}");
    assert_eq!(group.children.iter().filter(|c| c.tag == "hp:rect").count(), 1, "{group:?}");
}

#[test]
fn hwp5_paragraphs_convert() {
    let bytes = hwp("안녕 HWP", 0);
    assert!(sniff(&bytes));
    let doc = crate::read(&bytes).unwrap();
    assert!(doc.body.iter().filter_map(|b| b.as_para()).any(|p| p.text == "안녕 HWP"), "{:?}", doc.body);
}

#[test]
fn hwp5_protected_and_damaged_files_are_errors() {
    assert_eq!(crate::read(&hwp("x", 0x02)).unwrap_err(), HwpError::Protected);
    assert_eq!(crate::read(&hwp("x", 0x04)).unwrap_err(), HwpError::Protected);
    let mut cut = hwp("x", 0);
    cut.truncate(700);
    assert!(crate::read(&cut).is_err());
    assert!(crate::read(&OLE_SIG.repeat(64)).is_err());
    // records that claim more than they hold, or nest absurdly deep, still read
    let mut deep = Vec::new();
    for level in 0..1000 {
        deep.extend(record(0x42, level, &[0u8; 22]));
    }
    deep.extend(record(0x43, 0, &[0xFF; 3]));
    deep.extend((0x42u32 | (0xFFF << 20)).to_le_bytes());
    deep.extend(u32::MAX.to_le_bytes());
    let _ = read::section(&deep);
}

/// Cell margins are signed (HWPUNIT16): a cell with its own margins and some sides -1 reads them
/// as 0. Before, -1 read as 65,535, and the cell's text width collapsed to its minimum.
#[test]
fn hwp5_cell_margins_are_signed() {
    let text: Vec<u8> = [11u16, 0, 0, 0, 0, 0, 0, 11, 13].iter().flat_map(|c| c.to_le_bytes()).collect();
    let mut tbl = b" lbt".to_vec();
    tbl.resize(46, 0);
    let mut td = vec![0u8; 24];
    td[4..6].copy_from_slice(&1u16.to_le_bytes());
    td[6..8].copy_from_slice(&1u16.to_le_bytes());
    let margins = |sides: [u16; 4]| {
        let mut cell = vec![0u8; 47];
        cell[0..2].copy_from_slice(&1u16.to_le_bytes());
        cell[16..20].copy_from_slice(&5000u32.to_le_bytes());
        for (k, v) in sides.iter().enumerate() {
            cell[24 + 2 * k..26 + 2 * k].copy_from_slice(&v.to_le_bytes());
        }
        let mut sec = record(PARA_HEADER, 0, &[0; 24]);
        sec.extend(record(PARA_TEXT, 1, &text));
        sec.extend(record(CTRL_HEADER, 1, &tbl));
        sec.extend(record(TABLE, 2, &td));
        sec.extend(record(LIST_HEADER, 2, &cell));
        sec.extend(record(PARA_HEADER, 2, &[0; 24]));
        let root = read::section(&sec);
        let m = root.iter("hp:cellMargin").next().map(|m| ["left", "right", "top", "bottom"].map(|s| m.get(s).unwrap_or("").to_string()));
        m.unwrap_or_else(|| panic!("no cell margin: {root:?}"))
    };
    assert_eq!(margins([0xFFFF, 141, 0xFFFF, 141]), ["0", "141", "0", "141"]);
    // all four -1: the table's margins, kept as they are for a save
    assert_eq!(margins([0xFFFF; 4]), ["65535", "65535", "65535", "65535"]);
}

/// The DocInfo of `n` embedded PNG pictures (BIN_DATA records), numbered from 1.
fn bin_data_records(n: u16) -> Vec<u8> {
    let mut doc_info = Vec::new();
    for k in 1..=n {
        let mut d = Vec::new();
        d.extend(1u16.to_le_bytes()); // embedded
        d.extend(k.to_le_bytes());
        d.extend(3u16.to_le_bytes());
        d.extend("png".encode_utf16().flat_map(u16::to_le_bytes));
        doc_info.extend(record(BIN_DATA, 0, &d));
    }
    doc_info
}

/// An HWP 5.0 DocInfo of 60,000 BIN_DATA records (120,000 picture items, by stream name and by
/// number) opens, and its pictures are found by either id. Before, each item went through every
/// item before it.
#[test]
fn hwp5_many_picture_records_open() {
    let bytes = compound(&[
        ("FileHeader", &file_header(0)),
        ("DocInfo", &bin_data_records(60_000)),
        ("BodyText/Section0", &record(PARA_HEADER, 0, &[0; 24])),
        ("BinData/BIN0001.png", b"picture"),
    ]);
    let rebuilt = read::open(&bytes).unwrap();
    assert_eq!(binary(&rebuilt, "BIN0001"), Some(&b"picture"[..]));
    assert_eq!(binary(&rebuilt, "1"), Some(&b"picture"[..]));
    assert!(binary(&rebuilt, "2").is_none(), "listed, but no stream holds it");
}

/// Many picture records naming one stream hold its bytes once, not a copy per item: a small file
/// can't make the reader allocate its picture again for every record.
#[test]
fn hwp5_picture_records_of_one_stream_share_its_bytes() {
    let mut d = Vec::new();
    d.extend(1u16.to_le_bytes()); // embedded
    d.extend(1u16.to_le_bytes());
    d.extend(3u16.to_le_bytes());
    d.extend("png".encode_utf16().flat_map(u16::to_le_bytes));
    let doc_info: Vec<u8> = (0..200).flat_map(|_| record(BIN_DATA, 0, &d)).collect();
    let picture = vec![7u8; 10_000];
    let bytes = compound(&[
        ("FileHeader", &file_header(0)),
        ("DocInfo", &doc_info),
        ("BodyText/Section0", &record(PARA_HEADER, 0, &[0; 24])),
        ("BinData/BIN0001.png", &picture),
    ]);
    let rebuilt = read::open(&bytes).unwrap();
    let held: usize = rebuilt.binaries.iter().map(|b| b.data.len()).sum();
    assert!(held <= picture.len(), "{held} bytes held for one {}-byte picture", picture.len());
    assert_eq!(binary(&rebuilt, "1"), Some(&picture[..]));
}

/// A picture item marked always compressed (BIN_DATA 0x10) is inflated in a document that isn't
/// compressed. Before, only the document's flag counted, and its deflated bytes were taken as the
/// picture.
#[test]
fn a_picture_compressed_in_an_uncompressed_document_is_inflated() {
    let mut d = Vec::new();
    d.extend((1u16 | 0x10).to_le_bytes()); // embedded, always compressed
    d.extend(1u16.to_le_bytes());
    d.extend(3u16.to_le_bytes());
    d.extend("png".encode_utf16().flat_map(u16::to_le_bytes));
    let deflated = miniz_oxide::deflate::compress_to_vec(b"picture", 6);
    let bytes = compound(&[
        ("FileHeader", &file_header(0)),
        ("DocInfo", &record(BIN_DATA, 0, &d)),
        ("BodyText/Section0", &record(PARA_HEADER, 0, &[0; 24])),
        ("BinData/BIN0001.png", &deflated),
    ]);
    let rebuilt = read::open(&bytes).unwrap();
    assert_eq!(binary(&rebuilt, "BIN0001"), Some(&b"picture"[..]));
}

/// An HWP 5.0 file of 20,000 picture streams and their BIN_DATA records opens, each picture
/// read with its own bytes. Before, every stream read went through the whole stream list.
#[test]
fn hwp5_many_picture_streams_open() {
    let n: u16 = 20_000;
    let doc_info = bin_data_records(n);
    let head = file_header(0);
    let section = record(PARA_HEADER, 0, &[0; 24]);
    let names: Vec<String> = (1..=n).map(|k| format!("BinData/BIN{k:04X}.png")).collect();
    let data: Vec<[u8; 2]> = (1..=n).map(u16::to_le_bytes).collect();
    let mut streams: Vec<(&str, &[u8])> = vec![("FileHeader", &head), ("DocInfo", &doc_info), ("BodyText/Section0", &section)];
    streams.extend(names.iter().map(String::as_str).zip(data.iter().map(|d| &d[..])));
    let rebuilt = read::open(&compound(&streams)).unwrap();
    assert_eq!(binary(&rebuilt, "BIN4E20"), Some(&n.to_le_bytes()[..]));
    assert_eq!(binary(&rebuilt, "1"), Some(&1u16.to_le_bytes()[..]));
}

/// A stream of nothing but empty records (4 bytes each, about 50 in memory) is refused past
/// [`MAX_RECORDS`] instead of taking gigabytes. Before, 256 MB of zeros made 67 million records.
#[test]
fn hwp5_too_many_records_is_an_error() {
    let zeros = vec![0u8; 4 * (MAX_RECORDS + 1)];
    assert_eq!(crate::read(&hwp_with(&zeros)).unwrap_err(), HwpError::TooLarge("records"));
    assert!(crate::read(&hwp_with(&zeros[..4 * MAX_RECORDS])).is_ok());
}

/// A record header claiming more than the stream holds (the largest extended size) ends the
/// records there: no step past the end, which on a 32-bit target overflowed the offset.
#[test]
fn hwp5_record_sizes_past_the_end_stop_the_records() {
    let mut data = vec![0xFF; 11];
    let r = Records::parse(&data);
    assert_eq!(r.recs.len(), 1);
    data = record(0x42, 0, &[0; 22]);
    data.extend((0x43u32 | (0xFFF << 20)).to_le_bytes());
    data.extend(u32::MAX.to_le_bytes());
    data.extend(record(0x44, 0, &[0; 8])); // inside the oversized record: not a record of its own
    let r = Records::parse(&data);
    assert_eq!(r.recs.iter().map(|x| x.tag).collect::<Vec<_>>(), [0x42, 0x43]);
    assert_eq!(r.data(1).len(), 12, "the oversized record keeps what the stream holds");
}

/// A TABLE record gives its cell zone count (up to 65,535) and then 10 bytes a zone; only the
/// zones it holds are read. Before, a count with no zone bytes made 65,535 empty zones a table.
#[test]
fn hwp5_table_zones_are_only_those_the_record_holds() {
    let text: Vec<u8> = [11u16, 0, 0, 0, 0, 0, 0, 11, 13].iter().flat_map(|c| c.to_le_bytes()).collect();
    let mut tbl = b" lbt".to_vec();
    tbl.resize(46, 0);
    // attributes, 1 row, 1 column, spacing, margins, one row size, border fill, 65,535 zones
    let mut td = vec![0u8; 24];
    td[4..6].copy_from_slice(&1u16.to_le_bytes());
    td[6..8].copy_from_slice(&1u16.to_le_bytes());
    td[22..24].copy_from_slice(&u16::MAX.to_le_bytes());
    let zones = |td: &[u8]| {
        let mut sec = record(PARA_HEADER, 0, &[0; 24]);
        sec.extend(record(PARA_TEXT, 1, &text));
        sec.extend(record(CTRL_HEADER, 1, &tbl));
        sec.extend(record(TABLE, 2, td));
        read::section(&sec).iter("hp:cellzone").count()
    };
    assert_eq!(zones(&td), 0);
    let mut one = td.clone();
    one.extend([0u8, 0, 0, 0, 1, 0, 1, 0, 2, 0]); // one zone, and a few bytes short of a second
    one.extend([0u8; 9]);
    assert_eq!(zones(&one), 1);
}

/// An HWP table cell whose four margins are -1 (0xFFFF; HWPUNIT16 is signed) has no margins of
/// its own: it takes the table's, as HWPX's hasMargin="0" does, instead of 655.35 pt each.
#[test]
fn hwp_cell_margins_of_minus_one_take_the_tables() {
    let u16s = |v: &[u16]| -> Vec<u8> { v.iter().flat_map(|x| x.to_le_bytes()).collect() };
    let mut text = u16s(&[0x0B, 0x6C20, 0x7462, 0, 0, 0, 0, 0x0B, 13]);
    let mut head = [0u8; 24];
    head[0..4].copy_from_slice(&(0x8000_0009u32).to_le_bytes());
    head[12..14].copy_from_slice(&1u16.to_le_bytes());
    let mut s = record(0x42, 0, &head);
    s.extend(record(0x43, 1, &text));
    s.extend(record(0x44, 1, &[0u8; 8]));
    let mut ctrl = 0x7462_6C20u32.to_le_bytes().to_vec();
    ctrl.extend([0u8; 12]);
    ctrl.extend(20000u32.to_le_bytes()); // width
    ctrl.extend(2000u32.to_le_bytes()); // height
    ctrl.extend([0u8; 22]);
    s.extend(record(0x47, 1, &ctrl)); // CTRL_HEADER
    let mut tbl = 0u32.to_le_bytes().to_vec();
    tbl.extend(u16s(&[1, 1, 0, 141, 141, 141, 141, 1, 1, 0]));
    s.extend(record(0x4D, 2, &tbl)); // TABLE
    let mut cell = u16s(&[1, 0]);
    cell.extend(0u32.to_le_bytes());
    cell.extend(u16s(&[0, 0, 1, 1]));
    cell.extend(20000u32.to_le_bytes());
    cell.extend(2000u32.to_le_bytes());
    cell.extend(u16s(&[0xFFFF, 0xFFFF, 0xFFFF, 0xFFFF, 1]));
    cell.extend([0u8; 8]);
    s.extend(record(0x48, 2, &cell)); // LIST_HEADER
    text = u16s(&[0xCE78, 13]); // 칸
    let mut head = [0u8; 24];
    head[0..4].copy_from_slice(&(0x8000_0002u32).to_le_bytes());
    head[12..14].copy_from_slice(&1u16.to_le_bytes());
    s.extend(record(0x42, 2, &head));
    s.extend(record(0x43, 3, &text));
    s.extend(record(0x44, 3, &[0u8; 8]));
    let doc = crate::read(&hwp_with(&s)).unwrap();
    let t = doc.body.iter().find_map(|b| b.as_table()).expect("no table");
    let cell =
        t.rows.iter().flat_map(|r| &r.cells).find(|c| c.blocks.iter().filter_map(|b| b.as_para()).any(|p| p.text.contains('칸'))).expect("the cell");
    // the table's 141 HWPUNIT (about 1.4 pt) each, not 655.35 pt
    let margins: Vec<f32> =
        cell.props.margins.iter().flatten().copied().chain(cell.props.partial_margins.iter().flatten().flatten().copied()).collect();
    assert!(margins.iter().all(|m| *m < 10.0), "{margins:?}");
    // in effect on every side: the cell's own, or else the table's, 141 HWPUNIT
    let effective = cell.props.margins.or(t.props.cell_margins).expect("margins in effect");
    assert!(effective.iter().all(|m| (m - 1.41).abs() < 0.05), "{effective:?}");
}

/// An object's placement among the text (common properties, bits 21-23) is read in the order
/// Hancom's files use: 0 square, 1 top and bottom, 2 behind text, 3 in front of text. The format
/// document's table lists HWPX's six values instead (1 tight ...), which real files don't follow
/// (2026-11-25: a picture of value 1 has its paragraph's stored lines below it, across the whole
/// width); read that way, the ordinary tables of a document float with text beside them.
#[test]
fn object_placement_follows_hancoms_files() {
    let wrap = |v: u32| {
        let mut d = vec![0u8; 64];
        d[4..8].copy_from_slice(&(v << 21).to_le_bytes());
        let mut obj = craft_hwpx::owpml::Element::new("hp:pic");
        read::common(&mut obj, &d);
        obj.get("textWrap").unwrap_or("").to_string()
    };
    let got: Vec<String> = (0..4).map(wrap).collect();
    assert_eq!(got, ["SQUARE", "TOP_AND_BOTTOM", "BEHIND_TEXT", "IN_FRONT_OF_TEXT"]);
}

/// A document that never was an HWP becomes an HWP 5.0 file this crate reads back: text, a
/// numbered paragraph and a table with its text.
#[test]
fn new_hwp_holds_the_document() {
    use craft_wordmodel::props::NumRef;
    let mut doc = craft_wordmodel::Document::from_text("새 HWP 문서\n목록 항목");
    let num = std::sync::Arc::make_mut(&mut doc.numbering).add_list(craft_wordmodel::ListKind::Numbered);
    if let Some(craft_wordmodel::Block::Para(p)) = doc.body.get_mut(1).map(std::sync::Arc::make_mut) {
        p.props.numbering = Some(NumRef { num, level: 0 });
    }
    let mut t = craft_wordmodel::Table::new(2, 2, 200.0);
    if let Some(c) = t.rows.first_mut().and_then(|r| r.cells.first_mut()) {
        c.blocks = craft_wordmodel::Document::from_text("칸").body;
    }
    doc.body.push(std::sync::Arc::new(craft_wordmodel::Block::Table(t)));
    doc.body.push(std::sync::Arc::new(craft_wordmodel::Block::Para(craft_wordmodel::Paragraph::default())));
    let (bytes, report) = crate::write_reported(&doc, &crate::WriteOptions::default()).unwrap();
    assert!(report.skipped.is_empty(), "{:?}", report.skipped);
    assert!(crate::sniff(&bytes) && bytes.starts_with(OLE_SIG));
    let back = crate::read(&bytes).unwrap();
    let texts: Vec<String> = back.body.iter().filter_map(|b| b.as_para()).map(|p| p.text.clone()).collect();
    assert!(texts.iter().any(|t| t.contains("새 HWP 문서")) && texts.iter().any(|t| t.contains("목록 항목")), "{texts:?}");
    let table = back.body.iter().find_map(|b| b.as_table()).expect("the table");
    assert!(table.rows.iter().flat_map(|r| &r.cells).any(|c| c.blocks.iter().filter_map(|b| b.as_para()).any(|p| p.text == "칸")));
    assert!(back.body.iter().filter_map(|b| b.as_para()).any(|p| p.text.contains("목록 항목") && p.props.numbering.is_some()), "numbered");
}

/// A document read from an HWPX, saved as HWP, is written as a new HWP (not into the HWPX it
/// came from), and reads back with its text.
#[test]
fn a_document_from_an_hwpx_is_written_as_a_new_hwp() {
    let mut doc = craft_wordmodel::Document::from_text("가나다");
    let hwpx = craft_hwpx::write(&doc).unwrap();
    doc = craft_hwpx::read(&hwpx).unwrap();
    assert!(doc.passthrough.contains_key(craft_hwpx::PACKAGE_KEY));
    let bytes = crate::write(&doc).unwrap();
    assert!(crate::sniff(&bytes));
    let back = crate::read(&bytes).unwrap();
    assert!(back.body.iter().filter_map(|b| b.as_para()).any(|p| p.text.contains("가나다")));
}

/// A paragraph's records: PARA_HEADER (its character count, the last of its list or not, char
/// shape count 1), PARA_TEXT and PARA_CHAR_SHAPE.
fn hwp_paragraph(text: &str, last: bool) -> Vec<u8> {
    let mut chars: Vec<u8> = text.encode_utf16().flat_map(u16::to_le_bytes).collect();
    chars.extend_from_slice(&13u16.to_le_bytes());
    let mut head = [0u8; 24];
    let n = (chars.len() / 2) as u32 | if last { 0x8000_0000 } else { 0 };
    head[0..4].copy_from_slice(&n.to_le_bytes());
    head[12..14].copy_from_slice(&1u16.to_le_bytes());
    let mut out = record(PARA_HEADER, 0, &head);
    out.extend(record(PARA_TEXT, 1, &chars));
    out.extend(record(PARA_TEXT + 1, 1, &[0u8; 8]));
    out
}

/// The first section stream of an HWP file.
fn hwp_section(bytes: &[u8]) -> Vec<u8> {
    craft_cfb::CompoundFile::open(bytes).and_then(|c| c.read_path("BodyText/Section0")).unwrap()
}

/// `bytes` read, with `from` in a body paragraph replaced by `to`.
fn edited(bytes: &[u8], from: &str, to: &str) -> craft_wordmodel::Document {
    let mut doc = crate::read(bytes).unwrap();
    let mut done = false;
    for b in doc.body.iter_mut() {
        if let craft_wordmodel::Block::Para(p) = std::sync::Arc::make_mut(b)
            && let Some(at) = p.text.find(from)
        {
            let props = p.runs.first().map(|r| r.props.clone()).unwrap_or_default();
            p.delete(at, at + from.len()).unwrap();
            p.insert_text(at, to, &props).unwrap();
            done = true;
            break;
        }
    }
    assert!(done, "no {from:?} in the body");
    doc
}

/// A document read from an HWP file goes back into that file: unedited, the very same bytes; with
/// a paragraph's text edited, that paragraph's records are rebuilt (no layout cache, its count
/// set), the other paragraph keeps its bytes, and the file reads with the edit.
#[test]
fn hwp5_write_back_rewrites_edited_paragraphs() {
    let first = hwp_paragraph("첫째 문단", false);
    let second = hwp_paragraph("둘째", true);
    let original = hwp_with(&[first, second.clone()].concat());
    let (same, report) = crate::write_reported(&crate::read(&original).unwrap(), &crate::WriteOptions::default()).unwrap();
    assert_eq!(same, original);
    assert_eq!(report.modified, 0);
    let doc = edited(&original, "첫째 문단", "고친 첫 문단입니다");
    let (out, report) = crate::write_reported(&doc, &crate::WriteOptions::default()).unwrap();
    assert_eq!(report.modified, 1, "{report:?}");
    assert!(report.skipped.is_empty(), "{report:?}");
    let section = hwp_section(&out);
    assert!(section.ends_with(&second), "the untouched paragraph keeps its records");
    let text: Vec<u8> = "고친 첫 문단입니다\r".encode_utf16().flat_map(u16::to_le_bytes).collect();
    let head = section.get(4..28).unwrap();
    assert_eq!(u32::from_le_bytes(head[0..4].try_into().unwrap()), (text.len() / 2) as u32, "count, not the last of its list");
    assert_eq!(&section[28..32], &(PARA_TEXT | (1 << 10) | ((text.len() as u32) << 20)).to_le_bytes());
    assert_eq!(section.get(32..32 + text.len()), Some(text.as_slice()));
    let again = crate::read(&out).unwrap();
    let texts: Vec<&str> = again.body.iter().filter_map(|b| b.as_para()).map(|p| p.text.as_str()).collect();
    assert_eq!(texts, ["고친 첫 문단입니다", "둘째"]);
}

/// A new file's table rows are as tall as their text: Hancom's viewer draws an HWP table's rows
/// at the heights its cells give (it doesn't grow them as it does an HWPX's), and the cells had
/// only their margins' height, so their text ran over the lines below. A cell of many lines
/// makes its row taller than a row of one line.
#[test]
fn a_new_files_table_rows_hold_their_text() {
    let mut t = craft_wordmodel::table::Table::new(2, 2, 200.0);
    let long = "가나다라마바사아자차카타파하 ".repeat(20);
    for (r, row) in t.rows.iter_mut().enumerate() {
        for cell in row.cells.iter_mut() {
            let text = if r == 1 { long.as_str() } else { "칸" };
            *cell = craft_wordmodel::table::Cell { props: cell.props.clone(), ..craft_wordmodel::table::Cell::with_text(text) };
        }
    }
    let mut doc = craft_wordmodel::Document::from_text("");
    doc.body = vec![std::sync::Arc::new(craft_wordmodel::Block::Table(t))];
    let rebuilt = read::open(&crate::write(&doc).unwrap()).unwrap();
    let heights: Vec<(i64, i64)> = rebuilt
        .sections
        .iter()
        .flat_map(|s| s.iter("hp:tc"))
        .map(|tc| {
            let at =
                |tag: &str, name: &str| tc.children.iter().find(|c| c.tag == tag).and_then(|e| e.get(name)).and_then(|v| v.parse().ok()).unwrap_or(0);
            (at("hp:cellAddr", "rowAddr"), at("hp:cellSz", "height"))
        })
        .collect();
    let row = |r: i64| heights.iter().filter(|(at, _)| *at == r).map(|(_, h)| *h).min().unwrap_or(0);
    // a line of 10 pt text is 1000 HWPUNIT and more
    assert!(row(0) >= 1000, "a row of one line: {heights:?}");
    assert!(row(1) > 3 * row(0), "a row of many lines: {heights:?}");
}

/// Two things the viewer showed (2026-12-06): an underline of kind 2 is drawn through the middle
/// of the characters, so it reads as a strikeout; a line height other than a percentage is stored
/// doubled, like the margins (a least height of 6000 was drawn 30pt apart).
#[test]
fn hwp5_center_underlines_and_doubled_line_heights() {
    let mut cs = vec![0u8; 74];
    cs[42..46].copy_from_slice(&1000u32.to_le_bytes());
    cs[46..50].copy_from_slice(&(2u32 << 2).to_le_bytes()); // underline kind 2, solid
    let mut ps = vec![0u8; 54];
    ps[46..50].copy_from_slice(&3u32.to_le_bytes()); // least
    ps[50..54].copy_from_slice(&6000u32.to_le_bytes());
    let mut doc_info = record(read::CHAR_SHAPE, 0, &cs);
    doc_info.extend(record(read::PARA_SHAPE, 0, &ps));
    let mut head = b"HWP Document File".to_vec();
    head.resize(256, 0);
    let bytes = compound(&[("FileHeader", &head), ("DocInfo", &doc_info), ("BodyText/Section0", &[])]);
    let rebuilt = read::open(&bytes).unwrap();
    let cp = rebuilt.header.iter("hh:charPr").next().expect("a character shape");
    assert!(cp.find("hh:strikeout").is_some() && cp.find("hh:underline").is_none(), "{cp:?}");
    let pp = rebuilt.header.iter("hh:paraPr").next().expect("a paragraph shape");
    let ls = pp.find("hh:lineSpacing").and_then(|l| l.get("value")).unwrap_or("");
    assert_eq!(ls, "3000", "{pp:?}");
}

/// A new file's least line height reads back as written (stored doubled, like the margins).
#[test]
fn a_new_files_least_line_height_reads_back() {
    let mut p = craft_wordmodel::Paragraph::with_text("줄", craft_wordmodel::CharProps { size: Some(10.0), ..Default::default() });
    // more than five times the font size: written as a least height, not a percentage
    p.props.line_spacing = Some(craft_wordmodel::props::LineSpacing::AtLeast(60.0));
    let mut doc = craft_wordmodel::Document::from_text("");
    doc.body = vec![craft_wordmodel::para_block(p)];
    let rebuilt = read::open(&crate::write(&doc).unwrap()).unwrap();
    let least: Vec<i64> = rebuilt
        .header
        .iter("hh:lineSpacing")
        .filter(|l| l.get("type") == Some("AT_LEAST"))
        .filter_map(|l| l.get("value").and_then(|v| v.parse().ok()))
        .collect();
    // 60 pt is 6000 HWPUNIT
    assert!(least.iter().any(|v| (v - 6000).abs() <= 2), "{least:?}");
}

/// A row's height counts spaces and punctuation narrower than Hangul: a cell of them takes far
/// fewer lines than a cell of as many Hangul syllables (counting them wide made rows of short
/// mixed lines two lines tall, and cells' text sat in the middle of rows far too tall).
#[test]
fn a_new_files_rows_count_narrow_characters_narrow() {
    let mut t = craft_wordmodel::table::Table::new(2, 1, 200.0);
    for (r, row) in t.rows.iter_mut().enumerate() {
        let text = if r == 0 { "가".repeat(300) } else { ", ".repeat(150) };
        for cell in row.cells.iter_mut() {
            *cell = craft_wordmodel::table::Cell { props: cell.props.clone(), ..craft_wordmodel::table::Cell::with_text(&text) };
        }
    }
    let mut doc = craft_wordmodel::Document::from_text("");
    doc.body = vec![std::sync::Arc::new(craft_wordmodel::Block::Table(t))];
    let rebuilt = read::open(&crate::write(&doc).unwrap()).unwrap();
    let heights: Vec<i64> = rebuilt.sections[0].iter("hp:cellSz").filter_map(|c| c.get("height").and_then(|h| h.parse().ok())).collect();
    assert!(heights.len() >= 2 && heights[0] > 2 * heights[1], "{heights:?}");
}

/// A row's height counts the text after a line break in the same run (it was left out, so a cell
/// of a short line, a break and a long text got the height of one line).
#[test]
fn a_new_files_rows_count_text_after_a_line_break() {
    let mut t = craft_wordmodel::table::Table::new(2, 1, 200.0);
    for (r, row) in t.rows.iter_mut().enumerate() {
        let text = if r == 0 { "가".to_string() } else { format!("가{}{}", craft_wordmodel::para::LINE_BREAK, "나".repeat(300)) };
        for cell in row.cells.iter_mut() {
            *cell = craft_wordmodel::table::Cell { props: cell.props.clone(), ..craft_wordmodel::table::Cell::with_text(&text) };
        }
    }
    let mut doc = craft_wordmodel::Document::from_text("");
    doc.body = vec![std::sync::Arc::new(craft_wordmodel::Block::Table(t))];
    let rebuilt = read::open(&crate::write(&doc).unwrap()).unwrap();
    let heights: Vec<i64> = rebuilt.sections[0].iter("hp:cellSz").filter_map(|c| c.get("height").and_then(|h| h.parse().ok())).collect();
    assert!(heights.len() >= 2 && heights[1] > 5 * heights[0], "{heights:?}");
}

/// A line spacing of a kind the document doesn't name reads as a percentage of its own value, not
/// halved as a stored height is.
#[test]
fn hwp5_an_unknown_line_spacing_kind_keeps_its_value() {
    let mut ps = vec![0u8; 54];
    ps[46..50].copy_from_slice(&4u32.to_le_bytes());
    ps[50..54].copy_from_slice(&160u32.to_le_bytes());
    let doc_info = record(read::PARA_SHAPE, 0, &ps);
    let mut head = b"HWP Document File".to_vec();
    head.resize(256, 0);
    let bytes = compound(&[("FileHeader", &head), ("DocInfo", &doc_info), ("BodyText/Section0", &[])]);
    let rebuilt = read::open(&bytes).unwrap();
    let pp = rebuilt.header.iter("hh:paraPr").next().expect("a paragraph shape");
    let ls = pp.find("hh:lineSpacing").map(|l| (l.get("type").unwrap_or("").to_string(), l.get("value").unwrap_or("").to_string()));
    assert_eq!(ls, Some(("PERCENT".into(), "160".into())), "{pp:?}");
}

/// A cell with more paragraphs than its list header's 16-bit count holds keeps the first 65,535,
/// the rest left out and reported. Before, the count wrapped to 0 and the cell read back empty.
#[test]
fn a_cell_past_the_paragraph_count_keeps_its_text() {
    let mut t = craft_wordmodel::table::Table::new(1, 1, 200.0);
    let paras: Vec<_> = (0..65_536).map(|_| craft_wordmodel::para_block(craft_wordmodel::Paragraph::with_text("가", Default::default()))).collect();
    if let Some(cell) = t.rows.first_mut().and_then(|r| r.cells.first_mut()) {
        cell.blocks = paras;
    }
    let mut doc = craft_wordmodel::Document::from_text("");
    doc.body = vec![std::sync::Arc::new(craft_wordmodel::Block::Table(t))];
    let (bytes, report) = crate::write_reported(&doc, &Default::default()).unwrap();
    assert!(!report.skipped.is_empty(), "the paragraphs left out are reported");
    let back = crate::read(&bytes).unwrap();
    let kept = back.body.iter().find_map(|b| b.as_table()).and_then(|t| t.rows.first()?.cells.first().map(|c| c.blocks.len())).unwrap_or(0);
    assert!(kept >= 60_000, "{kept} paragraphs in the cell");
}

/// A row added to a table whose cell holds a picture is saved back with the picture kept: the
/// unchanged cell is known by its picture's bytes. Picture items naming one stream share it, its
/// bytes held by the first item, so the picture is looked up by its stream; before, an item of
/// no bytes made the cell look changed, and what it held was reported as not kept.
#[test]
fn a_row_added_beside_a_cell_picture_keeps_the_picture() {
    let mut opened = crate::read(&table_with_a_cell_picture()).unwrap();
    add_a_row(&mut opened);
    let (out, report) = crate::write_reported(&opened, &crate::WriteOptions::default()).unwrap();
    assert!(report.skipped.is_empty(), "{report:?}");
    assert!(!cell_crops(&crate::read(&out).unwrap()).is_empty(), "the cell's picture is kept");
}

/// A cell picture cropped anew in the same save as a row added: the cell isn't taken from its
/// original records (which would bring the old crop back), it is written again with the new crop.
#[test]
fn a_cell_picture_cropped_with_a_new_row_keeps_its_crop() {
    let crops = cell_crops(&crate::read(&crop_with_a_new_row(&table_with_a_cell_picture(), [0.2, 0.0, 0.0, 0.0])).unwrap());
    assert!(!crops.is_empty() && crops.iter().all(|c| c[0] > 0.1), "{crops:?}");
}

/// A crop too small to show at 1/1,000 of the picture is still a change the reader keeps.
#[test]
fn a_cell_picture_cropped_by_a_sliver_keeps_its_crop() {
    let file = table_with_a_cell_image(png_header(1000));
    let crops = cell_crops(&crate::read(&crop_with_a_new_row(&file, [0.0004, 0.0, 0.0, 0.0])).unwrap());
    assert!(!crops.is_empty() && crops.iter().all(|c| c[0] > 0.0), "{crops:?}");
}

/// A picture whose size in pixels isn't read (a WMF) has its clip in the size the save gives
/// it: a crop of its right side is a change too, and the clip saved is the new one. (Read
/// back, the reader can't tell that crop without the picture's size: the clip is compared.)
#[test]
fn a_cell_picture_of_unknown_pixels_keeps_its_crop() {
    let mut wmf = vec![0xD7, 0xCD, 0xC6, 0x9A];
    wmf.resize(64, 0);
    let file = table_with_a_cell_image(wmf);
    let (before, after) = (clips(&file), clips(&crop_with_a_new_row(&file, [0.0, 0.0, 0.2, 0.0])));
    assert!(!after.is_empty() && after != before, "{before:?} {after:?}");
}

/// The picture clips (`hp:imgClip`) a .hwp holds, in order.
fn clips(file: &[u8]) -> Vec<Vec<String>> {
    fn walk(e: &craft_hwpx::owpml::Element, out: &mut Vec<Vec<String>>) {
        if e.tag == "hp:imgClip" {
            out.push(["left", "top", "right", "bottom"].iter().map(|a| e.get(a).unwrap_or("").to_string()).collect());
        }
        for c in &e.children {
            walk(c, out);
        }
    }
    let mut out = Vec::new();
    for sec in &read::open(file).unwrap().sections {
        walk(sec, &mut out);
    }
    out
}

/// `file` saved with a row added and every cell picture cropped to `crop` in the same save.
fn crop_with_a_new_row(file: &[u8], crop: [f32; 4]) -> Vec<u8> {
    let mut opened = crate::read(file).unwrap();
    add_a_row(&mut opened);
    for b in &mut opened.body {
        if let craft_wordmodel::Block::Table(t) = std::sync::Arc::make_mut(b) {
            for cell in t.rows.iter_mut().flat_map(|r| r.cells.iter_mut()) {
                for blk in &mut cell.blocks {
                    if let craft_wordmodel::Block::Para(p) = std::sync::Arc::make_mut(blk) {
                        for o in &mut p.objects {
                            if let craft_wordmodel::InlineObject::Image { crop: c, .. } = o {
                                *c = crop;
                            }
                        }
                    }
                }
            }
        }
    }
    let (out, report) = crate::write_reported(&opened, &crate::WriteOptions::default()).unwrap();
    assert!(report.skipped.is_empty(), "{report:?}");
    out
}

/// A new .hwp of a one-row table whose first cell holds text and a picture.
fn table_with_a_cell_picture() -> Vec<u8> {
    table_with_a_cell_image(png_header(4))
}

/// The header of a PNG `side` pixels square (all a picture's size is read from).
fn png_header(side: u32) -> Vec<u8> {
    let mut png = b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR".to_vec();
    png.extend(side.to_be_bytes());
    png.extend(side.to_be_bytes());
    png.extend([8, 6, 0, 0, 0]);
    png
}

/// [`table_with_a_cell_picture`] with the image `data`.
fn table_with_a_cell_image(data: Vec<u8>) -> Vec<u8> {
    let mut doc = craft_wordmodel::Document::from_text("");
    doc.media.insert("cell.png".into(), std::sync::Arc::new(data));
    let picture = craft_wordmodel::InlineObject::Image {
        media: "cell.png".into(),
        w: 20.0,
        h: 20.0,
        alt: String::new(),
        float: Default::default(),
        crop: [0.0; 4],
        fx: Default::default(),
        ole: None,
    };
    let mut t = craft_wordmodel::table::Table::new(1, 2, 200.0);
    if let Some(cell) = t.rows.first_mut().and_then(|r| r.cells.first_mut()) {
        let mut p = craft_wordmodel::Paragraph::with_text("칸 ", craft_wordmodel::CharProps::default());
        p.push_object(picture, &craft_wordmodel::CharProps::default());
        cell.blocks = vec![craft_wordmodel::para_block(p)];
    }
    doc.body = vec![std::sync::Arc::new(craft_wordmodel::Block::Table(t))];
    crate::write(&doc).unwrap()
}

fn add_a_row(doc: &mut craft_wordmodel::Document) {
    let table = doc.body.iter_mut().find(|b| b.as_table().is_some()).expect("the table");
    if let craft_wordmodel::Block::Table(t) = std::sync::Arc::make_mut(table) {
        t.insert_row(1, 0);
    }
}

/// The crop of each picture in the document's tables.
fn cell_crops(doc: &craft_wordmodel::Document) -> Vec<[f32; 4]> {
    doc.body
        .iter()
        .filter_map(|b| b.as_table())
        .flat_map(|t| t.rows.iter().flat_map(|r| r.cells.iter().flat_map(|c| c.blocks.iter())))
        .filter_map(|b| b.as_para())
        .flat_map(|p| p.objects.iter())
        .filter_map(|o| match o {
            craft_wordmodel::InlineObject::Image { crop, .. } => Some(*crop),
            _ => None,
        })
        .collect()
}
