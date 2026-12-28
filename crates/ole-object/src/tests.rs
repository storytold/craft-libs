//! The storages are built here from made-up names and data, laid out as Word 16 leaves them.

use super::*;
use craft_cfb::{Version, Writer};

/// The packager's stream for a file. `ansi` and `utf16` are its label, source path and temporary
/// path; writers that keep no UTF-16 copy give `None`.
fn packaged(ansi: [&[u8]; 3], data: &[u8], utf16: Option<[&str; 3]>) -> Vec<u8> {
    let count = |n: usize| (n as u32).to_le_bytes();
    let [label, source, temporary] = ansi;
    let mut b = [&2u16.to_le_bytes()[..], label, &[0], source, &[0]].concat();
    b.extend([0, 0, 3, 0]);
    b.extend(count(temporary.len() + 1));
    b.extend([temporary, &[0], &count(data.len()), data].concat());
    if let Some([label, source, temporary]) = utf16 {
        for text in [temporary, label, source] {
            b.extend(count(text.encode_utf16().count()));
            b.extend(text.encode_utf16().flat_map(u16::to_le_bytes));
        }
    }
    [&count(b.len())[..], &b].concat()
}

/// A storage with `stream` among the streams Word keeps beside it, a preview picture included.
fn storage(stream: &str, data: Vec<u8>) -> Vec<u8> {
    let mut w = Writer::new(Version::V3);
    for (name, data) in [("\u{3}EPRINT", vec![7; 5000]), ("\u{1}CompObj", vec![1; 76]), ("\u{3}ObjInfo", vec![0; 6]), (stream, data)] {
        w.stream(Writer::ROOT, name, data).unwrap();
    }
    w.finish()
}

fn file(label: &str, source_path: &str, bytes: &[u8]) -> PackagedFile {
    PackagedFile { label: label.into(), source_path: source_path.into(), bytes: bytes.to_vec() }
}

const NOTES: [&[u8]; 3] = [b"notes.txt", b"C:\\Docs\\notes.txt", b"C:\\Temp\\notes.txt"];

/// The file alone comes out, from a stream in the storage's small sectors or in its regular ones.
#[test]
fn a_packaged_file_comes_out_byte_for_byte() {
    for len in [0usize, 1, 100, 4096, 70_000] {
        let data: Vec<u8> = (0..len).map(|i| (i % 251) as u8).collect();
        for utf16 in [None, Some(["notes.txt", "C:\\Docs\\notes.txt", "C:\\Temp\\notes.txt"])] {
            let read = read(&storage(NATIVE, packaged(NOTES, &data, utf16)));
            assert_eq!(read, Ok(Embedded::Packaged(file("notes.txt", "C:\\Docs\\notes.txt", &data))), "{len}");
        }
    }
}

/// The document's own stream decides, not the class of the root: Word leaves that empty.
#[test]
fn an_office_document_is_told_by_its_main_stream() {
    for (stream, extension) in [("WordDocument", "doc"), ("Workbook", "xls"), ("Book", "xls"), ("PowerPoint Document", "ppt")] {
        let Ok(Embedded::Office(program)) = read(&storage(stream, vec![9; 5000])) else { panic!("{stream}") };
        assert_eq!(program.extension(), extension, "{stream}");
    }
}

/// A document whose main stream can't be read is still given: its program may be able to repair it.
#[test]
fn a_damaged_office_document_is_still_told() {
    let mut damaged = storage("Workbook", vec![9; 5000]);
    let name: Vec<u8> = "Workbook".encode_utf16().flat_map(u16::to_le_bytes).collect();
    let entry = damaged.windows(name.len()).position(|w| w == name).unwrap();
    damaged[entry + 116..entry + 120].copy_from_slice(&0x00FF_FFFFu32.to_le_bytes());
    assert!(CompoundFile::open(&damaged).unwrap().read_path("Workbook").is_err());
    assert_eq!(read(&damaged), Ok(Embedded::Office(OfficeProgram::Excel)));
}

/// A Microsoft Graph chart keeps its data under Excel's stream name. Only the version tells them
/// apart, so a workbook, or a stream too short to have one, is still Excel's.
#[test]
fn a_graph_chart_is_not_an_excel_workbook() {
    let bof = |version: u16| [&[0x09, 0x08, 16, 0][..], &version.to_le_bytes(), &[5, 0], &[0; 12]].concat();
    for padding in [0, 5000] {
        let stream = |version| storage("Workbook", [bof(version), vec![0; padding]].concat());
        assert_eq!(read(&stream(0x0680)), Err(Error::Unknown), "{padding}");
        assert_eq!(read(&stream(0x0600)), Ok(Embedded::Office(OfficeProgram::Excel)), "{padding}");
    }
    let other_record = [&[0x0A, 0x08][..], &bof(0x0680)[2..]].concat();
    for not_graph in [other_record, bof(0x0680)[..5].to_vec(), Vec::new()] {
        assert_eq!(read(&storage("Workbook", not_graph)), Ok(Embedded::Office(OfficeProgram::Excel)));
    }
}

/// The UTF-16 copy is exact; the first names depend on the author's code page.
#[test]
fn each_name_comes_from_the_utf16_copy_when_it_is_there() {
    let lossy: [&[u8]; 3] = [b"???.txt", b"C:\\???.txt", b"C:\\t"];
    let names = |ansi, utf16| unpack(packaged(ansi, b"x", utf16)).unwrap();
    assert_eq!(names(lossy, Some(["имя.txt", "C:\\имя.txt", "C:\\t"])), file("имя.txt", "C:\\имя.txt", b"x"));
    assert_eq!(names(NOTES, Some(["", "", ""])), file("notes.txt", "C:\\Docs\\notes.txt", b"x"));
    assert_eq!(names(NOTES, Some(["", "D:\\é.txt", ""])), file("notes.txt", "D:\\é.txt", b"x"));
    assert_eq!(names(NOTES, Some(["é.txt", "", ""])), file("é.txt", "C:\\Docs\\notes.txt", b"x"));
    assert_eq!(names([b"caf\xE9.txt", b"C:\\caf\xE9.txt", b""], None), file("café.txt", "C:\\café.txt", b"x"));
    assert_eq!(utf16(&[0x00, 0xD8, 0x61, 0x00]), "\u{FFFD}a");
}

/// Another program's data is not taken for a file, wherever it stops looking like one.
#[test]
fn a_storage_without_a_known_file_is_unknown() {
    assert_eq!(read(&storage("CONTENTS", vec![1; 10])), Err(Error::Unknown));
    assert_eq!(read(&storage(NATIVE, b"\x04\0\0\0BM12".to_vec())), Err(Error::Unknown));
    let mut other = packaged(NOTES, b"x", None);
    let marker = 4 + 2 + NOTES[0].len() + 1 + NOTES[1].len() + 1 + 2;
    other[marker] = 1;
    assert_eq!(unpack(other), Err(Error::Unknown));
    assert!(matches!(read(b"plain text"), Err(Error::Storage(_))));
}

/// A stream cut inside the file gives an error, not part of the file. One cut in the UTF-16 names
/// after it still gives the file, under its first names.
#[test]
fn a_cut_stream_never_gives_part_of_the_file() {
    let whole = packaged(NOTES, b"some text", None);
    let long = packaged(NOTES, b"some text", Some(["b.txt", "C:\\b.txt", "C:\\t"]));
    for cut in 0..long.len() {
        let expected = if cut < whole.len() { Err(Error::Truncated) } else { Ok(file("notes.txt", "C:\\Docs\\notes.txt", b"some text")) };
        assert_eq!(unpack(long[..cut].to_vec()), expected, "{cut}");
    }
}

#[test]
fn hostile_input_never_panics() {
    let stream = packaged(NOTES, b"some text", Some(["notes.txt", "C:\\Docs\\notes.txt", "C:\\t"]));
    craft_media_testkit::hostile::hammer("ole-object stream", &stream, 20_000, |bytes| {
        if let Ok(file) = unpack(bytes.to_vec()) {
            assert!(file.bytes.len() <= bytes.len());
        }
    });
    craft_media_testkit::hostile::hammer("ole-object storage", &storage(NATIVE, stream), 5_000, |bytes| {
        let _ = read(bytes);
    });
}
