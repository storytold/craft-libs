//! The integration binary of craft-font-map.

use std::io::Write as _;

use craft_font_map::with_mapped;
use craft_testkit::TempDir;

const FILE: &[u8] = b"OTTO font file bytes";

#[test]
fn a_mapped_file_lends_its_bytes_and_a_file_changed_meanwhile_is_refused() {
    let dir = TempDir::new("font-map").expect("a temporary folder");
    let path = dir.file("font.otf").expect("a file path");
    std::fs::write(&path, FILE).expect("the file");
    let read = with_mapped(&path, 1 << 20, <[u8]>::to_vec).expect("the file's bytes");
    assert_eq!(read, FILE, "the call gets the file's bytes");
    assert!(with_mapped(&path, 4, <[u8]>::len).is_err(), "a file over the limit is refused");
    let changed = with_mapped(&path, 1 << 20, |bytes| {
        let mut file = std::fs::OpenOptions::new().append(true).open(&path).expect("the file, to append to");
        file.write_all(b" and more").expect("appended bytes");
        bytes.len()
    });
    assert!(changed.is_err(), "a file that changes during the call is refused");
}
