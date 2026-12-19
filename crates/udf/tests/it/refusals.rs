//! Trees the file systems cannot hold, and sources that change while they are copied.

use super::support::*;
use craft_udf::{Error, FirstDir, FirstDirFile, ImageFile, Source};
use std::io::Write;
use std::path::PathBuf;

fn refused_by_bridge(files: &[ImageFile], first: Option<&FirstDir>) -> bool {
    matches!(craft_udf::write_bridge(&mut Vec::new(), first, files, &options("T")), Err(Error::InvalidInput(_)))
}

fn refused_by_udf250(files: &[ImageFile]) -> bool {
    matches!(craft_udf::write_udf250(&mut Vec::new(), files, &[], &options("T")), Err(Error::InvalidInput(_)))
}

#[test]
fn trees_the_file_systems_cannot_hold_are_refused() {
    let long_name = "n".repeat(255);
    let cases: Vec<(&str, Vec<ImageFile>)> = vec![
        ("the same path twice", vec![file("a/b.txt", b"1"), file("a/b.txt", b"2")]),
        ("a file where a directory is", vec![file("a", b"1"), file("a/b.txt", b"2")]),
        ("a directory where a file is", vec![file("a/b.txt", b"1"), file("a", b"2")]),
        ("an empty name", vec![file("a//b.txt", b"1")]),
        ("a parent name", vec![file("../b.txt", b"1")]),
        ("a name longer than an identifier holds", vec![file(&long_name, b"1")]),
    ];
    for (what, files) in &cases {
        assert!(refused_by_bridge(files, None), "bridge: {what}");
        assert!(refused_by_udf250(files), "udf 2.50: {what}");
    }
    // ISO 9660 holds eight levels with the root; UDF 2.50 has no such limit.
    let deep = [file("1/2/3/4/5/6/7/8/deep.txt", b"x")];
    assert!(refused_by_bridge(&deep, None));
    assert!(!refused_by_bridge(&[file("1/2/3/4/5/6/7/deep.txt", b"x")], None));
    assert!(!refused_by_udf250(&deep));
    // Two first-directory files with one level 1 name.
    let twins = FirstDir {
        name: "DATA".into(),
        files: ["a.bin", "A.BIN"].iter().map(|n| FirstDirFile { name: n.to_string(), source: Source::Bytes(vec![1]), gap_before: 0 }).collect(),
        reserved_names: Vec::new(),
    };
    assert!(refused_by_bridge(&[], Some(&twins)));
}

/// A writer that rewrites a source file once the image reaches `at` bytes, before the file's data.
struct Meddler {
    image: Vec<u8>,
    at: usize,
    source: PathBuf,
    new_len: u64,
}

impl Write for Meddler {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        if self.image.len() < self.at && self.image.len() + buf.len() >= self.at {
            std::fs::OpenOptions::new().write(true).open(&self.source)?.set_len(self.new_len)?;
        }
        self.image.extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[test]
fn a_source_that_changes_size_while_the_image_is_written_stops_it() {
    let dir = craft_testkit::temp::TempDir::new("craft-udf").unwrap();
    // Shorter and longer than it was when the layout took its size.
    for new_len in [10_000, 30_000] {
        for udf250 in [false, true] {
            let source = dir.file("data.bin").unwrap();
            std::fs::write(&source, pattern(20_000, 1)).unwrap();
            let files = [ImageFile::new("data.bin", Source::Path(source.clone()))];
            // Both writers put the data after sector 257.
            let mut out = Meddler { image: Vec::new(), at: 257 * SECTOR, source, new_len };
            let result = if udf250 {
                craft_udf::write_udf250(&mut out, &files, &[], &options("T"))
            } else {
                craft_udf::write_bridge(&mut out, None, &files, &options("T"))
            };
            assert!(matches!(result, Err(Error::SourceChanged(_))), "{new_len} bytes, UDF 2.50 {udf250}: {result:?}");
        }
    }
}
