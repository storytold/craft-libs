//! Damaged documents must import or fail, never panic or hang.

use craft_prproj::{Document, ImportOptions, Report, import, import_document};
use craft_testkit::hostile::{HammerConfig, hammer};
use craft_timeline::fx::Standard;

use crate::support::*;

/// A document touching every mapping path, as JSON.
fn seed() -> Vec<u8> {
    use craft_prproj::{Marker, MarkerKind, SourceBin, SourceTransition, SubclipRange, SyntheticMedia};
    let mut a = clip("a", 0, 4);
    a.link = Some("l".into());
    a.transitions = vec![SourceTransition {
        object_id: "t".into(),
        start: Some(s(3)),
        end: Some(s(5)),
        head: false,
        name: "Cross Dissolve".into(),
        match_name: None,
        duration: s(2),
    }];
    let mut b = clip("b", 4, 8);
    b.transitions = vec![SourceTransition {
        object_id: "t".into(),
        start: Some(s(3)),
        end: Some(s(5)),
        head: true,
        name: "Cross Dissolve".into(),
        match_name: None,
        duration: s(2),
    }];
    b.motion.insert("Position".into(), "0.1:0.2".into());
    let mut gen_clip = clip("g", 0, 2);
    gen_clip.media_path = None;
    gen_clip.synthetic = Some(SyntheticMedia { code: "BARS".into(), media: "g".into() });
    let mut adj = clip("adj", 2, 4);
    adj.media_path = None;
    adj.adjustment_layer = Some("m".into());
    let mut nest = clip("n", 0, 4);
    nest.media_path = None;
    nest.nested_sequence = Some("inner".into());
    let mut sound = clip("a", 0, 4);
    sound.link = Some("l".into());
    let mut outer = sequence(
        "outer",
        vec![track("video", 0, vec![a, b]), track("video", 1, vec![gen_clip, adj]), track("video", 2, vec![nest]), track("audio", 0, vec![sound])],
    );
    outer.markers = vec![Marker {
        start: s(1),
        duration: s(0),
        name: "m".into(),
        comment: String::new(),
        kind: MarkerKind::Chapter,
        color: Some([1, 2, 3]),
        url: String::new(),
    }];
    let inner = sequence("inner", vec![track("video", 0, vec![clip("c", 0, 4)])]);
    let mut doc = document(vec![outer, inner]);
    doc.bins = vec![SourceBin { name: "B".into(), parent: None }, SourceBin { name: "C".into(), parent: Some(0) }];
    let mut sub = entry("sub");
    sub.bin = Some(1);
    sub.media_path = Some("/media/a.mov".into());
    sub.subclip = Some(SubclipRange { start: s(1), end: s(3), hard: true });
    let mut seq_entry = entry("outer");
    seq_entry.nested_sequence = Some("outer".into());
    seq_entry.bin = Some(0);
    doc.items = vec![sub, seq_entry];
    serde_json::to_vec(&doc).expect("json")
}

#[test]
fn damaged_documents_import_or_fail_without_panicking() {
    hammer(&HammerConfig::new("prproj import", 2_000), &seed(), |data| {
        if let Ok(doc) = serde_json::from_slice::<Document>(data) {
            let mut report = Report::default();
            let _ = import_document(&doc, &ImportOptions { base_dir: None, name: None, catalog: &Standard, namespace: "" }, &mut report);
        }
    });
}

#[test]
fn damaged_project_files_import_or_fail_without_panicking() {
    let seeds = [("prproj import xml", crate::mapping::linked_av_xml()), ("prproj import old xml", crate::old_format::old_format_xml())];
    for (label, xml) in seeds {
        hammer(&HammerConfig::new(label, 2_000), xml.as_bytes(), |data| {
            let mut report = Report::default();
            let _ = import(data, &ImportOptions { base_dir: None, name: None, catalog: &Standard, namespace: "" }, &mut report);
        });
    }
}
