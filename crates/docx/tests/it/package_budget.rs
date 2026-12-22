use std::io::Cursor;

use craft_docx::{DocxError, ReadOptions, encrypt, read, read_with, write};
use craft_wordmodel::{Document, StoryRef};

#[test]
fn read_with_respects_caller_package_budget_on_plain_and_encrypted_packages() {
    let doc = Document::from_text("Hello\nWorld");
    let bytes = write(&doc).unwrap();

    let mut archive = zip::ZipArchive::new(Cursor::new(&bytes)).unwrap();
    let total_uncompressed: u64 = (0..archive.len()).map(|i| archive.by_index_raw(i).unwrap().size()).sum();
    assert!(total_uncompressed > 0);

    // Default bounded read succeeds on ordinary packages.
    let default_doc = read(&bytes).unwrap();
    assert_eq!(default_doc.plain_text(StoryRef::Body), doc.plain_text(StoryRef::Body));

    // Exact budget succeeds; one byte below is refused with DocxError::Limit.
    let at_limit = read_with(&bytes, &ReadOptions { max_package_bytes: Some(total_uncompressed), ..Default::default() }).unwrap();
    assert_eq!(at_limit.plain_text(StoryRef::Body), doc.plain_text(StoryRef::Body));

    let below_limit = read_with(&bytes, &ReadOptions { max_package_bytes: Some(total_uncompressed - 1), ..Default::default() });
    assert!(matches!(below_limit, Err(DocxError::Limit(_))), "expected Limit error, got {below_limit:?}");

    // Budgets above the 2 GiB ceiling are clamped rather than rejected upfront on small files.
    let generous = read_with(&bytes, &ReadOptions { max_package_bytes: Some(u64::MAX), ..Default::default() }).unwrap();
    assert_eq!(generous.plain_text(StoryRef::Body), doc.plain_text(StoryRef::Body));

    // Encrypted packages route the caller-supplied budget through the same path after decryption.
    let encrypted = encrypt(&bytes, "secret").unwrap();
    let enc_at_limit =
        read_with(&encrypted, &ReadOptions { password: Some("secret"), max_package_bytes: Some(total_uncompressed), ..Default::default() }).unwrap();
    assert_eq!(enc_at_limit.plain_text(StoryRef::Body), doc.plain_text(StoryRef::Body));

    let enc_below_limit =
        read_with(&encrypted, &ReadOptions { password: Some("secret"), max_package_bytes: Some(total_uncompressed - 1), ..Default::default() });
    assert!(matches!(enc_below_limit, Err(DocxError::Limit(_))), "expected Limit error, got {enc_below_limit:?}");
}
