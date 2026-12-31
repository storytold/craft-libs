//! Tests for the panel colour label and the media path order (storytold/craft-libs#6756).
//! Hand-written XML; the element names and values are the ones Premiere's own files use, with no
//! names, IDs or paths copied from a project. MIT OR Apache-2.0.
use super::unit_tests::{bins_fixture, fixture};
use super::*;

#[test]
fn panel_items_read_their_colour_label_index() {
    let label = |item: &str, value: &str| {
        (
            format!(r#"<ClipProjectItem ObjectUID="{item}"><ProjectItem>"#),
            format!(
                r#"<ClipProjectItem ObjectUID="{item}"><ProjectItem><Node><Properties><Column.PropertyText.Label>{value}</Column.PropertyText.Label></Properties></Node>"#
            ),
        )
    };
    let read_labels = |camera: &str| {
        let mut xml = bins_fixture();
        // Index 0 is a colour, not "no label".
        for (item, value) in [("camera-item", camera), ("sequence-item", "BE.Prefs.LabelColors.0")] {
            let (from, to) = label(item, value);
            xml = xml.replace(&from, &to);
        }
        let (doc, _) = read_test(xml.as_bytes()).unwrap();
        let by = |name: &str| doc.items.iter().find(|e| e.name == name).unwrap().color_label;
        (by("Camera A"), by("Sequence 01"), by("Vídeo negro"))
    };
    assert_eq!(read_labels("BE.Prefs.LabelColors.11"), (Some(11), Some(0), None), "an item without the property has no label");
    for bad in ["BE.Prefs.LabelColors.16", "BE.Prefs.LabelColors.-1", "BE.Prefs.LabelColors.", "Caribbean", ""] {
        assert_eq!(read_labels(bad).0, None, "{bad:?}");
    }
}

#[test]
fn the_file_path_wins_over_the_actual_media_path_when_both_are_stored() {
    let path = |media: &str| {
        let xml = fixture().replace("<ActualMediaFilePath>/missing/camera.mov</ActualMediaFilePath>", media);
        read_test(xml.as_bytes()).unwrap().0.sequences[0].tracks[0].items[0].media_path.clone()
    };
    let both = "<FilePath>/saved/camera.mov</FilePath><ActualMediaFilePath>/found/camera.mov</ActualMediaFilePath>";
    assert_eq!(path(both).as_deref(), Some("/saved/camera.mov"), "Premiere opens the FilePath copy when both are stored");
    assert_eq!(path("<ActualMediaFilePath>/found/camera.mov</ActualMediaFilePath>").as_deref(), Some("/found/camera.mov"));
}

#[test]
fn a_clip_reads_its_own_colour_label() {
    let label = |stored: &str| {
        let xml = fixture().replace(
            "<VideoClip ObjectID=\"22\"><Clip>",
            &format!("<VideoClip ObjectID=\"22\"><Clip><Node><Properties><asl.clip.label.name>{stored}</asl.clip.label.name></Properties></Node>"),
        );
        read_test(xml.as_bytes()).unwrap().0.sequences[0].tracks[0].items[0].color_label
    };
    assert_eq!(label("BE.Prefs.LabelColors.7"), Some(7));
    assert_eq!(label("BE.Prefs.LabelColors.16"), None);
    assert_eq!(read_test(fixture().as_bytes()).unwrap().0.sequences[0].tracks[0].items[0].color_label, None, "a clip without the property has none");
}
