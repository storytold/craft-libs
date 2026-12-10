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

#[test]
fn a_path_saved_with_two_relative_paths_has_no_fallback_even_when_one_leads_back_to_it() {
    // Two media save /edit/camera.mov: one's RelativePath leads back to it, the other's to a backup.
    let media = |relative: &str| {
        format!(
            "<Media><Title>{relative}</Title><ActualMediaFilePath>/edit/camera.mov</ActualMediaFilePath><RelativePath>{relative}</RelativePath></Media>"
        )
    };
    let xml = fixture().replace("</PremiereData>", &format!("{}{}</PremiereData>", media("camera.mov"), media("backup/camera.mov")));
    let doc = read(xml.as_bytes(), Some("/edit"), &mut Report::default()).unwrap();
    assert!(!doc.relative_media.contains_key("/edit/camera.mov"), "{:?}", doc.relative_media);
    // Alone, the backup is still the fallback.
    let xml = fixture().replace("</PremiereData>", &format!("{}</PremiereData>", media("backup/camera.mov")));
    let doc = read(xml.as_bytes(), Some("/edit"), &mut Report::default()).unwrap();
    assert!(doc.relative_media.contains_key("/edit/camera.mov"), "{:?}", doc.relative_media);
}

#[test]
fn media_without_a_path_makes_its_title_ambiguous() {
    // The fixture's cut finds its media only by the title camera.mov.
    let (plain, report) = read_test(fixture().as_bytes()).unwrap();
    assert!(first_item(&plain).media_path.is_some() && !report.mentions("ambiguous"));
    let pathless = "<Media><Title>camera.mov</Title></Media>";
    for xml in
        [fixture().replace("</PremiereData>", &format!("{pathless}</PremiereData>")), fixture().replace("<Media>", &format!("{pathless}<Media>"))]
    {
        let (doc, report) = read_test(xml.as_bytes()).unwrap();
        assert!(first_item(&doc).media_path.is_none(), "{:?}", first_item(&doc).media_path);
        assert!(report.mentions("ambiguous"));
    }
}

#[test]
fn a_stored_frame_rect_wins_over_an_unreadable_preview_size() {
    let rect = |preview: &str| {
        fixture()
            .replace(
                "<MZ.Sequence.PreviewFrameSizeWidth>1080</MZ.Sequence.PreviewFrameSizeWidth>",
                &format!("<MZ.Sequence.PreviewFrameSizeWidth>{preview}</MZ.Sequence.PreviewFrameSizeWidth>"),
            )
            .replace(
                "<VideoTrackGroup ObjectID=\"10\"><TrackGroup>",
                "<VideoTrackGroup ObjectID=\"10\"><FrameRect>0,0,2560,1440</FrameRect><TrackGroup>",
            )
    };
    let (readable, _) = read_test(rect("1080").as_bytes()).unwrap();
    let (doc, _) = read_test(rect("unknown").as_bytes()).unwrap();
    assert_eq!((doc.sequences[0].width, doc.sequences[0].height), (readable.sequences[0].width, readable.sequences[0].height));
    // Without a rectangle the preview size is still read, and still checked.
    assert!(
        read_test(fixture().replace(">1080</MZ.Sequence.PreviewFrameSizeWidth>", ">unknown</MZ.Sequence.PreviewFrameSizeWidth>").as_bytes()).is_err()
    );
}

#[test]
fn a_mute_stored_only_as_a_start_keyframe_is_reported() {
    use super::fidelity_tests::fixture as audio_fixture;
    let with_mute = |stored: &str| {
        audio_fixture()
            .replace("<Param Index=\"1\" ObjectRef=\"level\"/>", "<Param Index=\"0\" ObjectRef=\"mute\"/><Param Index=\"1\" ObjectRef=\"level\"/>")
            .replace(
                "</PremiereData>",
                &format!("<AudioComponentParam ObjectID=\"mute\"><Name>Mute</Name>{stored}</AudioComponentParam></PremiereData>"),
            )
    };
    let warned = |stored: &str| read_test(with_mute(stored).as_bytes()).unwrap().1.mentions("mute/bypass");
    assert!(warned("<CurrentValue>true</CurrentValue>"));
    assert!(warned("<StartKeyframe>-100,1,0,0</StartKeyframe>"));
    assert!(!warned("<StartKeyframe>-100,0,0,0</StartKeyframe>"));
    // An explicit CurrentValue stays authoritative.
    assert!(!warned("<CurrentValue>false</CurrentValue><StartKeyframe>-100,1,0,0</StartKeyframe>"));
}

#[test]
fn a_subclip_with_one_boundary_is_skipped_not_read_as_whole_media() {
    use super::unit_tests::subclip_fixture;
    let t = TICKS_PER_SECOND;
    let (whole, _) =
        read_test(subclip_fixture(&format!("<StartBoundary>{t}</StartBoundary><EndBoundary>{}</EndBoundary>", 3 * t)).as_bytes()).unwrap();
    assert!(whole.items.iter().any(|e| e.name == "Answer" && e.subclip.is_some()));
    for one in [format!("<StartBoundary>{t}</StartBoundary>"), format!("<EndBoundary>{t}</EndBoundary>")] {
        let (doc, report) = read_test(subclip_fixture(&one).as_bytes()).unwrap();
        assert!(doc.items.iter().all(|e| e.name != "Answer"), "{one}: {:?}", doc.items);
        assert!(report.mentions("Answer") && report.mentions("one boundary"), "{one}: {report:?}");
    }
}

#[test]
fn a_saved_path_is_omitted_when_another_object_saved_the_same_media_its_own_way() {
    // With the project in /edit, `camera.mov` and `/edit/camera.mov` both resolve to
    // /edit/camera.mov: no single saved spelling, in either object order.
    let media = |saved: &str| format!("<Media><ActualMediaFilePath>{saved}</ActualMediaFilePath></Media>");
    let read_with = |saved: &[&str]| {
        let objects: String = saved.iter().map(|s| media(s)).collect();
        let xml = fixture().replace("</PremiereData>", &format!("{objects}</PremiereData>"));
        read(xml.as_bytes(), Some("/edit"), &mut Report::default()).unwrap()
    };
    for order in [["camera.mov", "/edit/camera.mov"], ["/edit/camera.mov", "camera.mov"]] {
        let doc = read_with(&order);
        assert!(!doc.saved_media.contains_key("/edit/camera.mov"), "{order:?}: {:?}", doc.saved_media);
    }
    // Alone, the relative spelling is still published, and an unchanged one never is.
    assert_eq!(read_with(&["camera.mov"]).saved_media.get("/edit/camera.mov").map(String::as_str), Some("camera.mov"));
    assert!(!read_with(&["/edit/camera.mov"]).saved_media.contains_key("/edit/camera.mov"));
}
