use std::io::Cursor;

use craft_docx::{DocxError, ReadOptions, encrypt, read, read_with, read_with_budget, write};
use craft_wordmodel::{Document, StoryRef};

/// A budget of exactly the unpacked size reads a package, plain or encrypted, and one byte less refuses it. The other
/// readers and the options they take stay as they were.
#[test]
fn a_package_is_read_within_the_callers_budget() {
    let doc = Document::from_text("Hello\nWorld");
    let plain = write(&doc).unwrap();
    let encrypted = encrypt(&plain, "secret").unwrap();
    let mut archive = zip::ZipArchive::new(Cursor::new(&plain)).unwrap();
    let unpacked: u64 = (0..archive.len()).map(|i| archive.by_index_raw(i).unwrap().size()).sum();

    let text = doc.plain_text(StoryRef::Body);
    for (bytes, password) in [(&plain, None), (&encrypted, Some("secret"))] {
        // Every field is named: a new one would break the callers who write it so.
        let options = ReadOptions { password, chunks: None };
        for budget in [unpacked, u64::MAX] {
            assert_eq!(read_with_budget(bytes, &options, budget).unwrap().plain_text(StoryRef::Body), text, "{budget}");
        }
        let over = read_with_budget(bytes, &options, unpacked - 1);
        assert!(matches!(over, Err(DocxError::Limit(_))), "{over:?}");
        assert_eq!(read_with(bytes, &options).unwrap().plain_text(StoryRef::Body), text);
    }
    assert_eq!(read(&plain).unwrap().plain_text(StoryRef::Body), text);
}
