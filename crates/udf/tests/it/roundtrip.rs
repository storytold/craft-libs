//! Trees written and listed back.

use super::support::*;
use craft_udf::{FirstDir, FirstDirFile, Source};

/// Content files: (path in the image, bytes, ISO 9660 path).
fn content() -> Vec<(&'static str, Vec<u8>, &'static str)> {
    vec![
        ("README.TXT", b"read me".to_vec(), "README.TXT"),
        ("LICENSE", pattern(300, 1), "LICENSE"),
        ("Extras/Manual of the disc.pdf", pattern(5000, 2), "EXTRAS/MANUAL_O.PDF"),
        ("Extras/\u{65e5}\u{672c}\u{8a9e}.txt", pattern(100, 3), "EXTRAS/___.TXT"),
        ("Extras/Pictures/EMPTY.DAT", Vec::new(), "EXTRAS/PICTURES/EMPTY.DAT"),
        ("Extras/Pictures/Caf\u{e9} au lait.png", pattern(2048, 4), "EXTRAS/PICTURES/CAF__AU_.PNG"),
        // Two names that shorten to one: the second by name gets a number.
        ("Extras/Pictures/Caf\u{e9} au lait.jpg", pattern(4097, 5), "EXTRAS/PICTURES/CAF__AU1.JPG"),
        ("Extras/Pictures/Caf\u{e9} au lait 2.jpg", pattern(1, 6), "EXTRAS/PICTURES/CAF__AU_.JPG"),
    ]
}

fn first_dir() -> FirstDir {
    let file =
        |name: &str, len: usize, gap_before: u32| FirstDirFile { name: name.into(), source: Source::Bytes(pattern(len, len as u8)), gap_before };
    FirstDir {
        name: "DATA".into(),
        files: vec![file("ONE.BIN", 4096, 0), file("TWO.BIN", 7000, 3), file("THREE.BIN", 0, 0), file("FOUR.BIN", 1, 1)],
        reserved_names: vec!["OTHER".into()],
    }
}

#[test]
fn a_bridge_image_holds_the_same_files_in_udf_and_iso9660_at_the_same_sectors() {
    let tree = content();
    let files: Vec<_> = tree.iter().map(|(path, bytes, _)| file(path, bytes)).collect();
    let first = first_dir();
    let (image, report) = bridge(Some(&first), &files);
    assert_eq!(image.len(), report.sectors as usize * SECTOR);
    let udf = list_udf(&image);
    let iso = list_iso(&image);

    for (path, bytes, iso_path) in &tree {
        let (u, i) = (find(&udf, path), find(&iso, iso_path));
        assert_eq!(read(&image, u), *bytes, "{path} through UDF");
        assert_eq!(read(&image, i), *bytes, "{path} through ISO 9660");
        if !bytes.is_empty() {
            assert_eq!(u.first_sector(), i.first_sector(), "{path}");
        }
    }
    for f in &first.files {
        let Source::Bytes(bytes) = &f.source else { unreachable!() };
        let path = format!("DATA/{}", f.name);
        let (u, i) = (find(&udf, &path), find(&iso, &path));
        assert_eq!(read(&image, u), *bytes, "{path} through UDF");
        assert_eq!(read(&image, i), *bytes, "{path} through ISO 9660");
        if !bytes.is_empty() {
            assert_eq!(u.first_sector(), i.first_sector(), "{path}");
        }
    }
    // The same files and directories in both, nothing else.
    let count = |entries: &[craft_udf::Entry], dirs: bool| entries.iter().filter(|e| e.is_dir == dirs).count();
    assert_eq!((count(&udf, false), count(&iso, false)), (tree.len() + first.files.len(), tree.len() + first.files.len()));
    assert_eq!((count(&udf, true), count(&iso, true)), (3, 3));
}

#[test]
fn the_first_directorys_files_lie_first_in_order_with_their_gaps() {
    let first = first_dir();
    let files = vec![file("A.TXT", b"after")];
    let (image, report) = bridge(Some(&first), &files);
    let udf = list_udf(&image);
    let sector = |name: &str| find(&udf, &format!("DATA/{name}")).first_sector().unwrap();
    assert_eq!(u64::from(report.first_file_sector), sector("ONE.BIN"));
    // ONE takes 2 sectors, then 3 unused, TWO 4, THREE (empty) keeps 1, then 1 unused before FOUR.
    assert_eq!(sector("TWO.BIN"), sector("ONE.BIN") + 2 + 3);
    assert_eq!(sector("THREE.BIN"), sector("TWO.BIN") + 4);
    assert_eq!(sector("FOUR.BIN"), sector("THREE.BIN") + 1 + 1);
    assert!(find(&udf, "A.TXT").first_sector().unwrap() > sector("FOUR.BIN"));
}

#[test]
fn a_udf250_image_holds_its_files_and_empty_directories() {
    let tree = [
        ("BDMV/index.bdmv", pattern(3000, 1)),
        ("BDMV/MovieObject.bdmv", pattern(3001, 2)),
        ("BDMV/STREAM/00001.m2ts", pattern(300_000, 3)),
        ("BDMV/PLAYLIST/00000.mpls", pattern(200, 4)),
        ("CERTIFICATE/id.bdmv", Vec::new()),
        ("\u{65e5}\u{672c}/\u{8a9e} \u{1F3AC}.txt", pattern(10, 5)),
        ("Caf\u{e9}/cr\u{e8}me.txt", pattern(11, 6)),
    ];
    let files: Vec<_> = tree.iter().map(|(path, bytes)| file(path, bytes)).collect();
    let (image, report) = udf250(&files, &["BDMV/AUXDATA", "CERTIFICATE/BACKUP", "BDMV/STREAM"]);
    assert_eq!(image.len(), report.sectors as usize * SECTOR);
    let udf = list_udf(&image);
    for (path, bytes) in &tree {
        assert_eq!(read(&image, find(&udf, path)), *bytes, "{path}");
    }
    for dir in ["BDMV", "BDMV/AUXDATA", "BDMV/STREAM", "BDMV/PLAYLIST", "CERTIFICATE", "CERTIFICATE/BACKUP", "\u{65e5}\u{672c}", "Caf\u{e9}"] {
        assert!(find(&udf, dir).is_dir, "{dir}");
    }
    assert_eq!(udf.len(), tree.len() + 8);
    // The first file in tree order (the root's files, then breadth-first) starts the data.
    let first = udf.iter().filter(|e| !e.is_dir).filter_map(|e| e.first_sector()).min().unwrap();
    assert_eq!(first, u64::from(report.first_file_sector));
    // No ISO 9660 in a UDF 2.50 image.
    assert!(craft_udf::list_iso9660(&mut std::io::Cursor::new(&image)).is_err());
}

#[test]
fn a_bridge_image_without_a_first_directory_holds_its_tree() {
    let tree = content();
    let files: Vec<_> = tree.iter().map(|(path, bytes, _)| file(path, bytes)).collect();
    let (image, _) = bridge(None, &files);
    let (udf, iso) = (list_udf(&image), list_iso(&image));
    for (path, bytes, iso_path) in &tree {
        assert_eq!(read(&image, find(&udf, path)), *bytes, "{path}");
        assert_eq!(read(&image, find(&iso, iso_path)), *bytes, "{iso_path}");
    }
    assert_eq!(udf.len(), iso.len());
}

#[test]
fn a_file_in_several_iso9660_extents_is_listed_once_with_all_of_them() {
    // Two files of one sector each, adjacent; then their records patched into one file recorded in
    // two extents (ECMA-119 9.1.6): the first record flagged, both with the same name.
    let (mut image, _) = bridge(None, &[file("A.DAT", &pattern(2048, 1)), file("B.DAT", &pattern(2048, 2))]);
    let root = 259 * SECTOR;
    let dir = &mut image[root..root + SECTOR];
    let at = |dir: &[u8], name: &[u8]| dir.windows(name.len()).position(|w| w == name).unwrap() - 33;
    let a = at(dir, b"A.DAT;1");
    let b = at(dir, b"B.DAT;1");
    dir[a + 25] |= 0x80;
    dir[b + 33] = b'A';
    let iso = list_iso(&image);
    let entry = find(&iso, "A.DAT");
    assert_eq!(entry.size, 4096);
    let mut want = pattern(2048, 1);
    want.extend(pattern(2048, 2));
    assert_eq!(read(&image, entry), want);
    assert_eq!(iso.iter().filter(|e| !e.is_dir).count(), 1);
}
