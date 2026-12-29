//! Footage items of older files: the path in the binary alias `Pin /LIST Alas/alas` and the
//! sequence naming in `pfix` / `sfix` (EffectCraft issue 4503). The layout is the byte description
//! of that issue, so the files are built here instead of read from the corpus.

use craft_aep::{AepFile, Chunk, ItemKind, Project, parse, write};
use std::borrow::Cow;

/// An `alas` body: `01 00 00 0d`, the file type, 0, the path length with its NUL as `u16`
/// little-endian, the NUL-terminated path, `01 1d`.
fn alias(file_type: [u8; 4], path: &str) -> Vec<u8> {
    let mut b = vec![0x01, 0x00, 0x00, 0x0d];
    b.extend_from_slice(&file_type);
    b.extend_from_slice(&[0; 4]);
    b.extend_from_slice(&u16::try_from(path.len() + 1).unwrap().to_le_bytes());
    b.extend_from_slice(path.as_bytes());
    b.extend_from_slice(&[0, 0x01, 0x1d]);
    b
}

fn put(b: &mut [u8], at: usize, bytes: &[u8]) {
    b[at..at + bytes.len()].copy_from_slice(bytes);
}

/// A footage item with an empty name: `sspc` (file type, 64 x 48, numbering `first`, `last`,
/// `digits`), the given alias chunks and naming chunks, then `opti` with no name.
fn footage_item(file_type: &[u8; 4], numbering: (u32, u32, u32), alias_and_naming: Vec<Chunk<'static>>) -> Chunk<'static> {
    let mut sspc = vec![0u8; 212];
    put(&mut sspc, 22, file_type);
    put(&mut sspc, 30, &64u32.to_be_bytes());
    put(&mut sspc, 34, &48u32.to_be_bytes());
    put(&mut sspc, 172, &numbering.0.to_be_bytes());
    put(&mut sspc, 176, &numbering.1.to_be_bytes());
    put(&mut sspc, 180, &numbering.2.to_be_bytes());
    let mut pin = vec![Chunk::data(*b"sspc", sspc)];
    pin.extend(alias_and_naming);
    pin.push(Chunk::data(*b"opti", vec![0u8; 322]));
    let mut idta = vec![0u8; 60];
    put(&mut idta, 0, &7u16.to_be_bytes());
    Chunk::list(*b"Item", vec![Chunk::data(*b"idta", idta), Chunk::data(*b"Utf8", Vec::new()), Chunk::list(*b"Pin ", pin)])
}

fn old_alias(file_type: [u8; 4], path: &str) -> Chunk<'static> {
    Chunk::list(*b"Alas", vec![Chunk::data(*b"alas", alias(file_type, path))])
}

/// The bytes of a file holding these items, written and read back like a real file.
fn project_bytes(items: Vec<Chunk<'static>>) -> Vec<u8> {
    let file = AepFile { chunks: vec![Chunk::list(*b"Fold", items)], trailer: Cow::Borrowed(&[]) };
    write(&file).unwrap()
}

const STILL: &str = r"\E:\Work\Template\(Footage)\Image\Background_Frame_Plate_000001.png";
const FOLDER: &str = r"\E:\Work\Template\(Footage)\Background 01";

#[test]
fn older_alias_gives_the_path_of_a_still() {
    let bytes = project_bytes(vec![footage_item(b"png!", (0, 0, 0), vec![old_alias(*b"PNGf", STILL)])]);
    let file = parse(&bytes).unwrap();
    let project = Project::new(&file).unwrap();
    let items = project.all_items();
    assert_eq!(items[0].kind(), Some(ItemKind::Footage));
    let f = items[0].footage().unwrap();
    // The drive letter is not preceded by the backslash Windows wrote.
    assert_eq!(f.path.as_deref(), Some(r"E:\Work\Template\(Footage)\Image\Background_Frame_Plate_000001.png"));
    assert!(!f.is_sequence);
    assert_eq!((f.width, f.height), (64, 48));
    assert_eq!(items[0].sequence_info(), None);
    // The item has no name of its own and none in `opti`: the importer names it from the path.
    assert_eq!((items[0].name(), f.name), (None, None));
}

#[test]
fn older_alias_with_file_type_ff_ff_ff_fe_is_a_sequence_named_by_pfix_and_sfix() {
    let naming = vec![Chunk::data(*b"pfix", b"Background 01_\0".to_vec()), Chunk::data(*b"sfix", b".jpg\0".to_vec())];
    let mut chunks = vec![old_alias([0xff, 0xff, 0xff, 0xfe], FOLDER)];
    chunks.extend(naming);
    let bytes = project_bytes(vec![footage_item(b"JPEG", (0, 599, 5), chunks)]);
    let file = parse(&bytes).unwrap();
    let project = Project::new(&file).unwrap();
    let item = &project.all_items()[0];
    let f = item.footage().unwrap();
    assert!(f.is_sequence);
    // A sequence's path is its folder.
    assert_eq!(f.path.as_deref(), Some(r"E:\Work\Template\(Footage)\Background 01"));
    let s = item.sequence_info().unwrap();
    assert_eq!((s.prefix.as_str(), s.suffix.as_str(), s.start, s.end, s.digits), ("Background 01_", ".jpg", 0, 599, 5));
    assert_eq!(s.frame_count(), 600);
    assert_eq!(s.file_name(0), "Background 01_00000.jpg");
    assert_eq!(s.nth_file_name(599).as_deref(), Some("Background 01_00599.jpg"));
}

#[test]
fn older_alias_path_without_a_drive_letter_keeps_its_backslash() {
    // Only the backslash in front of a drive letter is dropped; a network path stays as stored.
    let unc = r"\\server\share\clip.mov";
    let bytes = project_bytes(vec![footage_item(b"MooV", (0, 0, 0), vec![old_alias(*b"MooV", unc)])]);
    let file = parse(&bytes).unwrap();
    let project = Project::new(&file).unwrap();
    assert_eq!(project.all_items()[0].footage().unwrap().path.as_deref(), Some(unc));
}

#[test]
fn json_alias_is_preferred_when_both_records_exist() {
    let json = Chunk::list(*b"Als2", vec![Chunk::data(*b"alas", br#"{"fullpath":"C:\\new\\a.png","target_is_folder":false}"#.to_vec())]);
    let bytes = project_bytes(vec![footage_item(b"png!", (0, 0, 0), vec![json, old_alias([0xff, 0xff, 0xff, 0xfe], STILL)])]);
    let file = parse(&bytes).unwrap();
    let project = Project::new(&file).unwrap();
    let f = project.all_items()[0].footage().unwrap();
    assert_eq!(f.path.as_deref(), Some(r"C:\new\a.png"));
    assert!(!f.is_sequence);
}

#[test]
fn truncated_older_alias_gives_no_path() {
    for len in [0, 8, 13, 14, 30, 14 + STILL.len()] {
        let mut a = alias(*b"PNGf", STILL);
        a.truncate(len);
        let chunk = Chunk::list(*b"Alas", vec![Chunk::data(*b"alas", a)]);
        let bytes = project_bytes(vec![footage_item(b"png!", (0, 0, 0), vec![chunk])]);
        let file = parse(&bytes).unwrap();
        let project = Project::new(&file).unwrap();
        assert_eq!(project.all_items()[0].footage().unwrap().path, None, "{len} bytes");
    }

    let mut a = alias(*b"PNGf", STILL);
    a[14 + STILL.len()] = b'x';
    let chunk = Chunk::list(*b"Alas", vec![Chunk::data(*b"alas", a)]);
    let bytes = project_bytes(vec![footage_item(b"png!", (0, 0, 0), vec![chunk])]);
    let file = parse(&bytes).unwrap();
    assert_eq!(Project::new(&file).unwrap().all_items()[0].footage().unwrap().path, None, "path with no ending NUL");
}

#[test]
fn unrecognized_older_alias_layout_does_not_supply_path_or_sequence_type() {
    let mut a = alias([0xff, 0xff, 0xff, 0xfe], FOLDER);
    a[3] = 0;
    let chunks = vec![Chunk::list(*b"Alas", vec![Chunk::data(*b"alas", a)]), Chunk::data(*b"sfix", b".jpg\0".to_vec())];
    let bytes = project_bytes(vec![footage_item(b"JPEG", (1, 3, 3), chunks)]);
    let file = parse(&bytes).unwrap();
    let project = Project::new(&file).unwrap();
    let item = &project.all_items()[0];
    let footage = item.footage().unwrap();
    assert_eq!(footage.path, None);
    assert!(!footage.is_sequence);
    assert_eq!(item.sequence_info(), None);
}

#[test]
fn incomplete_json_alias_does_not_take_fields_from_the_older_alias() {
    let json = |body: &[u8]| Chunk::list(*b"Als2", vec![Chunk::data(*b"alas", body.to_vec())]);
    let older = || old_alias([0xff, 0xff, 0xff, 0xfe], FOLDER);
    let cases = [
        (json(br#"{"fullpath":"C:\\new\\frame.png"}"#), Some(r"C:\new\frame.png"), false),
        (json(br#"{"target_is_folder":true}"#), None, true),
        (Chunk::list(*b"Als2", Vec::new()), None, false),
    ];
    for (modern, path, is_sequence) in cases {
        let chunks = vec![
            older(),
            Chunk::data(*b"pfix", b"old_\0".to_vec()),
            Chunk::data(*b"sfix", b".jpg\0".to_vec()),
            modern,
            Chunk::data(*b"Utf8", b"new_".to_vec()),
            Chunk::data(*b"Utf8", b".png".to_vec()),
        ];
        let bytes = project_bytes(vec![footage_item(b"png!", (1, 3, 3), chunks)]);
        let file = parse(&bytes).unwrap();
        let project = Project::new(&file).unwrap();
        let item = &project.all_items()[0];
        let footage = item.footage().unwrap();
        assert_eq!(footage.path.as_deref(), path);
        assert_eq!(footage.is_sequence, is_sequence);
        assert_eq!(item.sequence_info().map(|seq| seq.file_name(1)), is_sequence.then(|| "new_001.png".to_string()));
    }
}

#[test]
fn json_alias_sequence_names_win_over_older_pfix_and_sfix() {
    // `Alas` with its `pfix` / `sfix` and `Als2` with the `Utf8` pair, in either order: the folder is
    // the one of `Als2`, so its naming applies.
    let json = || Chunk::list(*b"Als2", vec![Chunk::data(*b"alas", br#"{"fullpath":"C:\\new","target_is_folder":true}"#.to_vec())]);
    let legacy =
        || vec![old_alias([0xff, 0xff, 0xff, 0xfe], FOLDER), Chunk::data(*b"pfix", b"old_\0".to_vec()), Chunk::data(*b"sfix", b".jpg\0".to_vec())];
    let utf8 = || vec![Chunk::data(*b"Utf8", b"new_".to_vec()), Chunk::data(*b"Utf8", b".png".to_vec())];
    let mut alas_first = legacy();
    alas_first.push(json());
    alas_first.extend(utf8());
    let mut als2_first = vec![json()];
    als2_first.extend(utf8());
    als2_first.extend(legacy());
    for (order, chunks) in [("Alas first", alas_first), ("Als2 first", als2_first)] {
        let bytes = project_bytes(vec![footage_item(b"png!", (1, 3, 3), chunks)]);
        let file = parse(&bytes).unwrap();
        let project = Project::new(&file).unwrap();
        let item = &project.all_items()[0];
        assert!(item.footage().unwrap().is_sequence, "{order}");
        let s = item.sequence_info().unwrap();
        assert_eq!((s.prefix.as_str(), s.suffix.as_str()), ("new_", ".png"), "{order}");
        assert_eq!(s.file_name(1), "new_001.png", "{order}");
    }
}
