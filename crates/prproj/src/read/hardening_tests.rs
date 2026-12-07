//! Tests for the reader changes from #6298's review (storytold/craft-libs#6535). Hand-written XML;
//! no names, IDs, paths or payloads copied from projects. MIT OR Apache-2.0.
use super::unit_tests::fixture;
use super::*;

fn first_item(doc: &Document) -> &Item {
    &doc.sequences[0].tracks[0].items[0]
}

#[test]
fn a_comment_inside_a_value_does_not_cut_it_short() {
    let (plain, _) = read_test(fixture().as_bytes()).unwrap();
    let end = 3 * TICKS_PER_SECOND;
    let digits = end.to_string();
    let (head, tail) = digits.split_at(6);
    let split = fixture()
        .replace(
            "<ActualMediaFilePath>/missing/camera.mov</ActualMediaFilePath>",
            "<ActualMediaFilePath>/missing/<!-- moved -->camera.mov</ActualMediaFilePath>",
        )
        .replace(&format!("<End>{end}</End>"), &format!("<End>{head}<!-- trimmed -->{tail}</End>"));
    let (doc, _) = read_test(split.as_bytes()).unwrap();
    assert_eq!(first_item(&doc).media_path, first_item(&plain).media_path);
    assert_eq!(first_item(&doc).end, first_item(&plain).end);
}

#[test]
fn an_empty_actual_media_path_falls_back_to_the_file_path() {
    let xml = fixture().replace(
        "<ActualMediaFilePath>/missing/camera.mov</ActualMediaFilePath>",
        "<ActualMediaFilePath></ActualMediaFilePath><FilePath>/missing/camera.mov</FilePath>",
    );
    let (doc, _) = read_test(xml.as_bytes()).unwrap();
    let (plain, _) = read_test(fixture().as_bytes()).unwrap();
    assert!(first_item(&plain).media_path.is_some());
    assert_eq!(first_item(&doc).media_path, first_item(&plain).media_path);
}

#[test]
fn a_share_written_with_forward_slashes_uses_the_relative_path_on_posix() {
    let with_share = |share: &str| {
        fixture().replace(
            "<ActualMediaFilePath>/missing/camera.mov</ActualMediaFilePath>",
            &format!("<ActualMediaFilePath>{share}</ActualMediaFilePath><RelativePath>camera.mov</RelativePath>"),
        )
    };
    let path = |xml: String| first_item(&read(xml.as_bytes(), Some("/home/editor/Project"), &mut Report::default()).unwrap()).media_path.clone();
    let backslashes = path(with_share(r"\\server\share\camera.mov"));
    assert!(backslashes.as_deref().is_some_and(|p| p.starts_with("/home/editor/Project")), "{backslashes:?}");
    assert_eq!(path(with_share("//server/share/camera.mov")), backslashes);
}
