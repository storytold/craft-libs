//! OpenTimelineIO: a hand-written plain OTIO document (from the public OTIO schema docs) with gaps,
//! transitions, markers and legacy `Clip.1`; lossless round trips through `metadata.<namespace>`.

use super::support;

use craft_timeline::interchange::{
    AudioChannels, ClipId, Generator, ItemId, Keyframe, Label, Marker, MarkerId, MarkerKind, MediaRef, Param, ParamValue, Project, TrackKind,
    TransitionAlign,
};
use craft_timeline::{ExportOptions, Format, Imported, detect_text as detect};
use craft_timeline::{FrameRate, TICKS_PER_SECOND, Tick};
use craft_ui::testing::trial;
use proptest::prelude::*;
#[allow(clippy::wildcard_imports, reason = "tests use most of the module under test and its helpers")]
use support::*;

fn rt(v: f64, rate: f64) -> String {
    format!(r#"{{"OTIO_SCHEMA": "RationalTime.1", "rate": {rate}, "value": {v}}}"#)
}
fn tr(s: f64, d: f64, rate: f64) -> String {
    format!(r#"{{"OTIO_SCHEMA": "TimeRange.1", "start_time": {}, "duration": {}}}"#, rt(s, rate), rt(d, rate))
}

fn doc() -> String {
    let r = 24.0;
    format!(
        r#"{{
  "OTIO_SCHEMA": "Timeline.1",
  "name": "River Story",
  "global_start_time": {gst},
  "metadata": {{}},
  "tracks": {{
    "OTIO_SCHEMA": "Stack.1",
    "name": "tracks",
    "children": [
      {{
        "OTIO_SCHEMA": "Track.1",
        "name": "V1",
        "kind": "Video",
        "children": [
          {{"OTIO_SCHEMA": "Gap.1", "name": "", "source_range": {gap}}},
          {{"OTIO_SCHEMA": "Transition.1", "name": "Fade In", "transition_type": "SMPTE_Dissolve", "in_offset": {z}, "out_offset": {t6}}},
          {{
            "OTIO_SCHEMA": "Clip.2",
            "name": "river_a",
            "source_range": {src_a},
            "media_references": {{"DEFAULT_MEDIA": {{"OTIO_SCHEMA": "ExternalReference.1", "target_url": "file:///footage/river%20a.mov", "available_range": {avail_a}}}}},
            "active_media_reference_key": "DEFAULT_MEDIA",
            "markers": [{{"OTIO_SCHEMA": "Marker.2", "name": "kingfisher", "color": "RED", "comment": "", "marked_range": {mk}}}]
          }},
          {{"OTIO_SCHEMA": "Transition.1", "name": "", "transition_type": "SMPTE_Dissolve", "in_offset": {t6}, "out_offset": {t6}}},
          {{
            "OTIO_SCHEMA": "Clip.1",
            "name": "river_b",
            "source_range": {src_b},
            "media_reference": {{"OTIO_SCHEMA": "ExternalReference.1", "target_url": "clips/river_b.mov", "available_range": null}},
            "effects": [{{"OTIO_SCHEMA": "LinearTimeWarp.1", "effect_name": "LinearTimeWarp", "time_scalar": 2.0}}]
          }},
          {{"OTIO_SCHEMA": "Gap.1", "source_range": {gap2}}},
          {{
            "OTIO_SCHEMA": "Clip.2",
            "name": "lost",
            "source_range": {src_c},
            "media_references": {{"DEFAULT_MEDIA": {{"OTIO_SCHEMA": "MissingReference.1", "name": "lost_shot.mov"}}}},
            "active_media_reference_key": "DEFAULT_MEDIA",
            "enabled": false
          }},
          {{"OTIO_SCHEMA": "Transition.1", "name": "Fade Out", "transition_type": "SMPTE_Dissolve", "in_offset": {t6}, "out_offset": {z}}}
        ]
      }},
      {{
        "OTIO_SCHEMA": "Track.1",
        "name": "A1",
        "kind": "Audio",
        "children": [
          {{
            "OTIO_SCHEMA": "Clip.2",
            "name": "ambience",
            "source_range": {src_amb},
            "media_references": {{"DEFAULT_MEDIA": {{"OTIO_SCHEMA": "ExternalReference.1", "target_url": "file:///footage/amb.wav"}}}},
            "active_media_reference_key": "DEFAULT_MEDIA",
            "effects": [{{"OTIO_SCHEMA": "Effect.1", "effect_name": "Reverb"}}]
          }}
        ]
      }}
    ],
    "markers": [{{"OTIO_SCHEMA": "Marker.2", "name": "act two", "color": "BLUE", "comment": "", "marked_range": {smk}}}]
  }}
}}"#,
        gst = rt(86_400.0, r),
        z = rt(0.0, r),
        t6 = rt(6.0, r),
        gap = tr(0.0, 12.0, r),
        avail_a = tr(86_400.0, 2400.0, r),
        src_a = tr(86_448.0, 48.0, r),
        mk = tr(86_460.0, 0.0, r),
        src_b = tr(10.0, 36.0, r),
        gap2 = tr(0.0, 24.0, r),
        src_c = tr(0.0, 30.0, r),
        src_amb = tr(0.0, 150.0, r),
        smk = tr(60.0, 0.0, r),
    )
}

#[trial]
fn golden_gaps_and_transitions() {
    let d = doc();
    assert_eq!(detect(d.as_bytes(), Some("otio")), Some(Format::Otio));
    let (imp, rep) = import(d.as_bytes(), Format::Otio, Some("/proj")).unwrap();
    let p = &imp.project;
    let sid = only_seq(&imp);
    let s = p.sequence(sid).unwrap();
    let r = FrameRate::FPS_24;
    assert_eq!(p.item(sid).unwrap().name, "River Story");
    assert_eq!(s.settings.frame_rate, r);
    assert_eq!(s.start_timecode, 86_400);
    let v1 = &s.video_tracks[0];
    assert_eq!(v1.items.len(), 3);
    let (a, b, c) = (&v1.items[0], &v1.items[1], &v1.items[2]);
    // source times are relative to the reference's available range start
    assert_eq!((a.start, a.duration, a.source_in), (r.tick_of(12), r.tick_of(48), r.tick_of(48)));
    assert_eq!(media_key(p, a.item), "/footage/river a.mov");
    assert_eq!(a.markers[0].name, "kingfisher");
    assert_eq!(a.markers[0].start, r.tick_of(60));
    assert_eq!(a.markers[0].color, Label::Rose);
    assert_eq!((b.start, b.duration, b.source_in, b.speed), (r.tick_of(60), r.tick_of(36), r.tick_of(10), 2.0));
    assert_eq!(media_key(p, b.item), "/proj/clips/river_b.mov");
    assert_eq!(c.start, r.tick_of(120));
    assert!(!c.enabled);
    assert!(p.item(c.item).unwrap().as_media().unwrap().offline);
    let ts = &v1.transitions;
    assert_eq!(ts.len(), 3);
    assert_eq!(
        (ts[0].from, ts[0].to, ts[0].start, ts[0].duration, ts[0].align),
        (None, Some(a.id), r.tick_of(12), r.tick_of(6), TransitionAlign::StartAtCut)
    );
    assert_eq!(
        (ts[1].from, ts[1].to, ts[1].start, ts[1].duration, ts[1].align),
        (Some(a.id), Some(b.id), r.tick_of(54), r.tick_of(12), TransitionAlign::CenterAtCut)
    );
    assert_eq!((ts[2].from, ts[2].to, ts[2].start, ts[2].align), (Some(c.id), None, r.tick_of(144), TransitionAlign::EndAtCut));
    assert!(ts.iter().all(|t| t.effect.effect == "cross_dissolve"), "{rep}");
    let amb = &s.audio_tracks[0].items[0];
    assert_eq!(amb.duration, r.tick_of(150));
    assert!(rep.mentions("Reverb"), "{rep}");
    assert_eq!(s.markers[0].name, "act two");
    assert_eq!(s.markers[0].start, r.tick_of(60));
}

fn project() -> (Project, ItemId) {
    let r = FrameRate::FPS_23_976;
    let mut p = Project::new("P");
    let a = media(&mut p, "/m/a.mov", true, true, r);
    p.item_mut(a).unwrap().ext = Some(r##"{"custom_label_color":"#ABCDEF"}"##.into());
    if let Some(m) = p.item_mut(a).and_then(|i| i.as_media_mut()) {
        m.info.start_timecode = Some(86_400);
    }
    let b = media(&mut p, "/m/b.mov", true, true, r);
    let g = generator(&mut p, "Matte", Generator::ColorMatte { color: [0.2, 0.4, 0.6, 1.0] });
    let nest = sequence(&mut p, "Inner", r, false);
    clip(&mut p, nest, TrackKind::Video, 0, b, 0..50, 5);
    let s = sequence(&mut p, "Outer", r, false);
    p.item_mut(s).unwrap().ext = Some(r##"{"custom_colors":["#12ABCD"]}"##.into());
    let v1 = clip(&mut p, s, TrackKind::Video, 0, a, 0..48, 24);
    let a1 = clip(&mut p, s, TrackKind::Audio, 0, a, 0..48, 24);
    link(&mut p, s, &[v1, a1]);
    let v2 = clip(&mut p, s, TrackKind::Video, 0, nest, 48..48 + (40), 3);
    transition(&mut p, s, (TrackKind::Video, 0), "iris_round", (Some(v1), Some(v2)), 40..40 + (16), TransitionAlign::CenterAtCut);
    clip(&mut p, s, TrackKind::Video, 1, g, 10..10 + (20), 0);
    {
        let q = p.sequence_mut(s).unwrap();
        // sub-frame audio position
        let mut ai = q.audio_tracks[0].items[0].clone();
        ai.id = ClipId(9999);
        ai.link = None;
        ai.start = Tick(TICKS_PER_SECOND * 3 + TICKS_PER_SECOND / 48_000 * 7);
        ai.duration = Tick(TICKS_PER_SECOND / 48_000 * 33_333);
        ai.gain_db = 4.5;
        q.audio_tracks[1].items.push(ai);
        let (_, it) = q.find_item_mut(v1).unwrap();
        it.label = Label::Teal;
        it.ext = Some(r##"{"custom_label_color":"#12ABCD"}"##.into());
        let mut op = Param::new(ParamValue::Float(100.0));
        op.keyframes.push(Keyframe::new(r.tick_of(24), ParamValue::Float(0.0)));
        op.keyframes.push(Keyframe::new(r.tick_of(36), ParamValue::Float(100.0)));
        it.effect_mut("opacity").unwrap().params.insert("opacity".into(), op);
        it.effects.push(instance("gaussian_blur"));
        it.markers.push(Marker {
            url: String::new(),
            author: "Editor 日本語".into(),
            ext: Some(r##"{"custom_color":"#FF80C0"}"##.into()),
            id: MarkerId(5),
            start: r.tick_of(30),
            duration: r.tick_of(2),
            name: "m".into(),
            comment: "c".into(),
            kind: MarkerKind::Comment,
            color: Label::Yellow,
        });
        let (_, n) = q.find_item_mut(v2).unwrap();
        n.reverse = true;
        n.speed = 1.5;
        q.video_tracks[1].locked = true;
        q.audio_tracks[1].ext = Some(r#"{"volume_db":-3.0}"#.into());
        q.audio_tracks[1].channels = AudioChannels::Surround71;
        q.markers.push(Marker {
            url: String::new(),
            author: "Editor 日本語".into(),
            ext: Some(r##"{"custom_color":"#FF80C0"}"##.into()),
            id: MarkerId(6),
            start: r.tick_of(70),
            duration: Tick::ZERO,
            name: "chap".into(),
            comment: String::new(),
            kind: MarkerKind::Chapter,
            color: Label::Mango,
        });
    }
    (p, s)
}

#[trial]
fn lossless_roundtrip_with_application_metadata() {
    let (p, s) = project();
    let (imp, text, rep) = roundtrip(&p, s, Format::Otio, &xopts());
    assert!(!rep.has_warnings(), "{rep}");
    assert!(text.contains("\"OTIO_SCHEMA\": \"Timeline.1\""));
    assert!(text.contains("\"target_url\": \"file:///m/a.mov\""));
    let si = only_seq(&imp);
    let q = &imp.project;
    assert_eq!(q.item(si).unwrap().ext, p.item(s).unwrap().ext);
    assert!(q.items.values().any(|i| i.ext.as_deref() == Some(r##"{"custom_label_color":"#ABCDEF"}"##)));
    let (qs, ps) = (q.sequence(si).unwrap(), p.sequence(s).unwrap());
    for kind in [TrackKind::Video, TrackKind::Audio] {
        assert_eq!(structure(q, si, kind), structure(&p, s, kind), "{text}");
    }
    assert_eq!(links(q, si), links(&p, s));
    assert_eq!(qs.settings, ps.settings);
    assert_eq!(
        qs.markers.iter().map(|m| (&m.name, m.start, m.kind, m.color, &m.ext, &m.author)).collect::<Vec<_>>(),
        ps.markers.iter().map(|m| (&m.name, m.start, m.kind, m.color, &m.ext, &m.author)).collect::<Vec<_>>()
    );
    assert!(qs.video_tracks[1].locked);
    assert_eq!(qs.audio_tracks[1].ext.as_deref(), Some(r#"{"volume_db":-3.0}"#));
    assert_eq!(qs.audio_tracks[1].channels, AudioChannels::Surround71);
    // clip-level fields restored exactly
    let (qa, pa) = (&qs.video_tracks[0].items[0], &ps.video_tracks[0].items[0]);
    assert_eq!(format!("{:?}", qa.effects), format!("{:?}", pa.effects)); // NaN auto points compare unequal
    assert_eq!(qa.label, Label::Teal);
    assert_eq!(qa.ext.as_deref(), Some(r##"{"custom_label_color":"#12ABCD"}"##));
    assert_eq!(
        qa.markers.iter().map(|m| (&m.name, m.start, m.duration, &m.ext, &m.author)).collect::<Vec<_>>(),
        pa.markers.iter().map(|m| (&m.name, m.start, m.duration, &m.ext, &m.author)).collect::<Vec<_>>()
    );
    assert_eq!(qs.audio_tracks[1].items[0].gain_db, 4.5);
    assert_eq!(qs.audio_tracks[1].items[0].start, ps.audio_tracks[1].items[0].start);
    assert_eq!(qs.video_tracks[0].transitions[0].effect.effect, "iris_round");
    // media info and generator restored
    let qa_media = q.item(qa.item).unwrap().as_media().unwrap();
    assert_eq!(qa_media.info, p.item(pa.item).unwrap().as_media().unwrap().info);
    let gm = q.item(qs.video_tracks[1].items[0].item).unwrap().as_media().unwrap();
    assert_eq!(gm.media, MediaRef::Generator(Generator::ColorMatte { color: [0.2, 0.4, 0.6, 1.0] }));
    // nested sequence
    let nested = qs.video_tracks[0].items[1].item;
    assert_eq!(q.item(nested).unwrap().name, "Inner");
    assert_eq!(q.sequence(nested).unwrap().video_tracks[0].items[0].source_in, FrameRate::FPS_23_976.tick_of(5));
    // relative media paths
    let o = ExportOptions { relative_to: Some("/m/otio"), ..xopts() };
    let (bytes, _) = export(&p, s, Format::Otio, &o).unwrap();
    let t = String::from_utf8(bytes.clone()).unwrap();
    assert!(t.contains("\"target_url\": \"../a.mov\""), "{t}");
    let (imp2, _) = import(&bytes, Format::Otio, Some("/m/otio")).unwrap();
    assert_eq!(structure(&imp2.project, imp2.sequences[0], TrackKind::Video), structure(&p, s, TrackKind::Video));
}

// Ported from vbasky's FilmCraft #947, which fixed FilmCraft #901.
#[trial]
fn nested_sequence_markers_stay_separate_from_clip_instance_markers() {
    let rate = FrameRate::FPS_24;
    let mut project = Project::new("Marker ownership");
    let source = media(&mut project, "/m/a.mov", true, false, rate);
    let nested = sequence(&mut project, "Nested", rate, false);
    clip(&mut project, nested, TrackKind::Video, 0, source, 0..48, 0);

    let marker = |id, name: &str, frame| Marker {
        id: MarkerId(id),
        start: rate.tick_of(frame),
        duration: Tick::ZERO,
        name: name.into(),
        comment: String::new(),
        kind: MarkerKind::Comment,
        color: Label::Yellow,
        url: String::new(),
        author: String::new(),
        ext: None,
    };
    let sequence_marker = marker(project.alloc_id(), "Sequence marker", 12);
    project.sequence_mut(nested).unwrap().markers.push(sequence_marker.clone());

    let outer = sequence(&mut project, "Outer", rate, false);
    clip(&mut project, outer, TrackKind::Video, 0, nested, 0..24, 0);
    let marked = clip(&mut project, outer, TrackKind::Video, 0, nested, 24..48, 0);
    let instance_marker = marker(project.alloc_id(), "Clip marker", 6);
    let (_, item) = project.sequence_mut(outer).unwrap().find_item_mut(marked).unwrap();
    item.markers.push(instance_marker.clone());

    let (imported, text, _) = roundtrip(&project, outer, Format::Otio, &xopts());
    let json: serde_json::Value = serde_json::from_str(&text).unwrap();
    let stacks = json["tracks"]["children"][0]["children"].as_array().unwrap();
    assert_eq!(stacks.len(), 2);
    for stack in stacks {
        let markers = stack["markers"].as_array().unwrap();
        assert_eq!(markers.len(), 1);
        assert_eq!(markers[0]["name"], sequence_marker.name);
    }
    assert!(stacks[0]["metadata"][NS]["clip"]["markers"].as_array().unwrap().is_empty());
    let markers = stacks[1]["metadata"][NS]["clip"]["markers"].as_array().unwrap();
    assert_eq!(markers.len(), 1);
    assert_eq!(markers[0]["name"], instance_marker.name);

    let outer = imported.project.sequence(only_seq(&imported)).unwrap();
    let instances = &outer.video_tracks[0].items;
    assert_eq!(instances.len(), 2);
    assert!(instances[0].markers.is_empty());
    assert_eq!(instances[1].markers.len(), 1);
    assert_eq!(instances[1].markers[0].name, instance_marker.name);
    assert_eq!(instances[1].markers[0].start, instance_marker.start);
    for instance in instances {
        let markers = &imported.project.sequence(instance.item).unwrap().markers;
        assert_eq!(markers.len(), 1);
        assert_eq!(markers[0].name, sequence_marker.name);
        assert_eq!(markers[0].start, sequence_marker.start);
    }
}

#[trial]
fn collections_and_bare_tracks() {
    let one = r#"{"OTIO_SCHEMA": "SerializableCollection.1", "name": "Bundle", "children": [
        {"OTIO_SCHEMA": "Timeline.1", "name": "T1", "tracks": {"OTIO_SCHEMA": "Stack.1", "children": [
            {"OTIO_SCHEMA": "Track.1", "kind": "Video", "children": [
                {"OTIO_SCHEMA": "Clip.2", "name": "x", "source_range": {"OTIO_SCHEMA": "TimeRange.1", "start_time": {"OTIO_SCHEMA": "RationalTime.1", "rate": 25, "value": 0}, "duration": {"OTIO_SCHEMA": "RationalTime.1", "rate": 25, "value": 50}},
                 "media_references": {"DEFAULT_MEDIA": {"OTIO_SCHEMA": "GeneratorReference.1", "generator_kind": "SMPTEBars"}}, "active_media_reference_key": "DEFAULT_MEDIA"}]}]}},
        {"OTIO_SCHEMA": "Timeline.1", "name": "T2", "tracks": {"OTIO_SCHEMA": "Stack.1", "children": []}}
    ]}"#;
    let (imp, _) = import(one.as_bytes(), Format::Otio, None).unwrap();
    assert_eq!(imp.sequences.len(), 2);
    let s = imp.project.sequence(imp.sequences[0]).unwrap();
    assert_eq!(s.settings.frame_rate, FrameRate::FPS_25);
    assert_eq!(s.video_tracks[0].items[0].duration, FrameRate::FPS_25.tick_of(50));
    let m = imp.project.item(s.video_tracks[0].items[0].item).unwrap().as_media().unwrap();
    assert_eq!(m.media, MediaRef::Generator(Generator::BarsAndTone));
    assert!(import(b"{\"OTIO_SCHEMA\": \"Clip.2\"}", Format::Otio, None).is_err());
    assert!(import(b"not json", Format::Otio, None).is_err());
}

/// An item may be at an audio sample rate: a 1.5 s gap written as 72 000 at rate 48 000 is valid
/// OTIO, and so is a global start time at that rate. No sequence runs at 48 000 fps, so these do
/// not set the sequence rate (it was 48 000, and importing the file into a project failed); the
/// items keep their exact times.
#[trial]
fn items_at_a_sample_rate_do_not_set_the_sequence_rate() {
    let (sr, fps) = (48_000.0, 25.0);
    for global_start in ["null".to_string(), rt(3600.0 * sr, sr)] {
        let d = format!(
            r#"{{"OTIO_SCHEMA": "Timeline.1", "name": "Synced", "global_start_time": {global_start}, "tracks": {{"OTIO_SCHEMA": "Stack.1", "children": [
                {{"OTIO_SCHEMA": "Track.1", "name": "A", "kind": "Video", "children": [
                    {{"OTIO_SCHEMA": "Gap.1", "source_range": {gap}}},
                    {{"OTIO_SCHEMA": "Clip.2", "name": "cam", "source_range": {cam}, "media_references": {{"DEFAULT_MEDIA": {{"OTIO_SCHEMA": "MissingReference.1"}}}}, "active_media_reference_key": "DEFAULT_MEDIA"}}]}},
                {{"OTIO_SCHEMA": "Track.1", "name": "REC", "kind": "Audio", "children": [
                    {{"OTIO_SCHEMA": "Clip.2", "name": "rec", "source_range": {rec}, "media_references": {{"DEFAULT_MEDIA": {{"OTIO_SCHEMA": "MissingReference.1"}}}}, "active_media_reference_key": "DEFAULT_MEDIA"}}]}}]}}}}"#,
            gap = tr(0.0, 1.5 * sr, sr),
            cam = tr(0.0, 100.0, fps),
            rec = tr(0.0, 10.0 * sr, sr),
        );
        let (imp, rep) = import(d.as_bytes(), Format::Otio, None).unwrap();
        let s = imp.project.sequence(only_seq(&imp)).unwrap();
        assert_eq!(s.settings.frame_rate, FrameRate::FPS_25, "global start {global_start}: {rep}");
        assert!(s.settings.frame_rate.as_f64() <= 1000.0);
        assert_eq!(s.start_timecode, if global_start == "null" { 0 } else { 3600 * 25 });
        let cam = &s.video_tracks[0].items[0];
        assert_eq!((cam.start, cam.duration), (Tick(TICKS_PER_SECOND * 3 / 2), FrameRate::FPS_25.tick_of(100)));
        assert_eq!(s.audio_tracks[0].items[0].duration, Tick(TICKS_PER_SECOND * 10));
    }
}

/// What an application wrote for itself next to the model's fields (FilmCraft's saved palette on a
/// timeline) comes back in `ext`, and is written back.
#[trial]
fn unknown_metadata_keys_come_back_in_ext() {
    use serde_json::json;
    let doc = json!({"OTIO_SCHEMA":"Timeline.1","name":"T","metadata":{"testapp":{"label":"Teal","custom_colors":["#FFFFFE"],"custom_color_names":{"#FFFFFE":"Sea"}},"other":{"x":1}},
        "tracks":{"OTIO_SCHEMA":"Stack.1","children":[]}});
    let (imp, rep) = import(&serde_json::to_vec(&doc).unwrap(), Format::Otio, None).unwrap();
    assert!(!rep.has_warnings(), "{rep}");
    let item = imp.project.item(only_seq(&imp)).unwrap();
    assert_eq!(item.label, Label::Teal);
    assert_eq!(item.ext.as_deref(), Some(r##"{"custom_color_names":{"#FFFFFE":"Sea"},"custom_colors":["#FFFFFE"]}"##));
    let (again, _) = export(&imp.project, only_seq(&imp), Format::Otio, &xopts()).unwrap();
    let again: serde_json::Value = serde_json::from_slice(&again).unwrap();
    assert_eq!(again["metadata"]["testapp"]["custom_colors"], json!(["#FFFFFE"]));
    assert_eq!(again["metadata"]["testapp"]["label"], json!("Teal"));
    // ext that is not a JSON object is not written, and the report says so
    let mut p = imp.project.clone();
    p.item_mut(only_seq(&imp)).unwrap().ext = Some("not json".into());
    let (_, rep) = export(&p, only_seq(&imp), Format::Otio, &xopts()).unwrap();
    assert!(rep.mentions("not a JSON object"), "{rep}");
}

/// JSON nesting beyond serde_json's limit is a parse error, not a deep recursion.
#[trial]
fn deep_nesting_is_an_error() {
    let deep = format!("{}{}", "[".repeat(100_000), "]".repeat(100_000));
    assert!(import(deep.as_bytes(), Format::Otio, None).is_err());
}

#[trial]
fn review_generator_preset_labels_survive_otio_round_trip() {
    let mut p = Project::new("Generator labels");
    let s = sequence(&mut p, "Main", FrameRate::FPS_25, false);
    for (index, (kind, label, custom)) in [
        (Generator::BlackVideo, Label::Teal, None),
        (Generator::BarsAndTone, Label::Magenta, Some(r##"{"custom_label_color":"#123456"}"##.to_string())),
        (Generator::ColorMatte { color: [0.2, 0.4, 0.6, 1.0] }, Label::Mango, None),
    ]
    .into_iter()
    .enumerate()
    {
        let id = generator(&mut p, &format!("Generator {index}"), kind);
        let item = p.item_mut(id).unwrap();
        item.label = label;
        item.ext = custom;
        clip(&mut p, s, TrackKind::Video, 0, id, (index as i64 * 25)..(index as i64 * 25 + 25), 0);
    }
    let (bytes, _) = export(&p, s, Format::Otio, &xopts()).unwrap();
    let (imp, _) = import(&bytes, Format::Otio, None).unwrap();
    for original in p.items.values().filter(|i| i.as_media().is_some()) {
        let restored = imp.project.items.values().find(|i| i.name == original.name).unwrap();
        assert_eq!(restored.label, original.label, "{}", original.name);
        assert_eq!(restored.ext, original.ext);
        assert_eq!(restored.as_media().unwrap().media, original.as_media().unwrap().media);
    }
}

#[trial]
fn review_distinct_identical_generators_keep_identity_and_shared_references() {
    let mut p = Project::new("Generator identity");
    let s = sequence(&mut p, "Main", FrameRate::FPS_25, false);
    let mut pairs = Vec::new();
    for (index, kind) in
        [Generator::BlackVideo, Generator::BarsAndTone, Generator::ColorMatte { color: [0.2, 0.4, 0.6, 1.0] }].into_iter().enumerate()
    {
        let first = generator(&mut p, &format!("First {index}"), kind.clone());
        let second = generator(&mut p, &format!("Second {index}"), kind);
        p.item_mut(first).unwrap().label = Label::Teal;
        let item = p.item_mut(second).unwrap();
        item.label = Label::Mango;
        item.ext = Some(r##"{"custom_label_color":"#123456"}"##.into());
        for (offset, id) in [first, second, first].into_iter().enumerate() {
            clip(&mut p, s, TrackKind::Video, 0, id, ((index * 3 + offset) as i64 * 25)..((index * 3 + offset) as i64 * 25 + 25), 0);
        }
        pairs.push((first, second));
    }
    let (imp, _, _) = roundtrip(&p, s, Format::Otio, &xopts());
    let clips = &imp.project.sequence(only_seq(&imp)).unwrap().video_tracks[0].items;
    assert_eq!(clips.len(), 9);
    assert_eq!(imp.project.items.values().filter(|i| i.as_media().is_some()).count(), 6);
    for ((first, second), group) in pairs.into_iter().zip(clips.as_chunks::<3>().0) {
        assert_ne!(group[0].item, group[1].item, "distinct source items must remain distinct");
        assert_eq!(group[0].item, group[2].item, "repeated source references must remain shared");
        for (original_id, clip) in [(first, &group[0]), (second, &group[1])] {
            let original = p.item(original_id).unwrap();
            let restored = imp.project.item(clip.item).unwrap();
            assert_eq!(restored.name, original.name);
            assert_eq!(restored.label, original.label);
            assert_eq!(restored.ext, original.ext);
            assert_eq!(restored.as_media().unwrap().media, original.as_media().unwrap().media);
        }
    }
}

#[trial]
fn review_generators_without_valid_item_ids_keep_legacy_sharing() {
    use serde_json::json;
    let mut p = Project::new("Legacy generators");
    let s = sequence(&mut p, "Main", FrameRate::FPS_25, false);
    let first = generator(&mut p, "Black", Generator::BlackVideo);
    let second = generator(&mut p, "Other Black", Generator::BlackVideo);
    let bars = generator(&mut p, "Bars", Generator::BarsAndTone);
    for (offset, id) in [first, second, first, bars].into_iter().enumerate() {
        clip(&mut p, s, TrackKind::Video, 0, id, (offset as i64 * 25)..(offset as i64 * 25 + 25), 0);
    }
    let (bytes, _) = export(&p, s, Format::Otio, &xopts()).unwrap();
    let doc: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    for identity in [None, Some(json!(null)), Some(json!(-1)), Some(json!("invalid")), Some(json!({})), Some(json!([]))] {
        let mut doc = doc.clone();
        for clip in doc["tracks"]["children"][0]["children"].as_array_mut().unwrap() {
            let meta = clip["media_references"]["DEFAULT_MEDIA"]["metadata"]["testapp"].as_object_mut().unwrap();
            meta.remove("item");
            if let Some(ref identity) = identity {
                meta.insert("item".into(), identity.clone());
            }
        }
        let (imp, _) = import(&serde_json::to_vec(&doc).unwrap(), Format::Otio, None).unwrap();
        let clips = &imp.project.sequence(only_seq(&imp)).unwrap().video_tracks[0].items;
        assert_eq!(clips[0].item, clips[1].item);
        assert_eq!(clips[0].item, clips[2].item);
        assert_ne!(clips[0].item, clips[3].item);
    }
}

#[derive(Clone, Debug)]
struct G {
    track: usize,
    gap: i64,
    dur: i64,
    media: usize,
    src: i64,
    speed: u8,
    enabled: bool,
    tr: u8,
    tr_len: i64,
    audio: bool,
    subframe: i64,
}

fn gen_clip() -> impl Strategy<Value = G> {
    (0usize..3, 0i64..3, 20i64..150, 0usize..3, 0i64..2000, 0u8..5, prop::bool::weighted(0.9), 0u8..6, 1i64..9, any::<bool>(), 0i64..2000).prop_map(
        |(track, gap, dur, media, src, speed, enabled, tr, tr_len, audio, subframe)| G {
            track,
            gap: gap * 5,
            dur,
            media,
            src,
            speed,
            enabled,
            tr,
            tr_len,
            audio,
            subframe,
        },
    )
}

#[trial]
fn otio_roundtrip() {
    let mut config = ProptestConfig::with_cases(48);
    config.source_file = Some(file!());
    let mut runner = proptest::test_runner::TestRunner::new(config);
    runner
        .run(&(prop::collection::vec(gen_clip(), 1..20), 0usize..5), |(clips, ri)| {
            let rate = [FrameRate::FPS_23_976, FrameRate::FPS_25, FrameRate::FPS_29_97, FrameRate::FPS_59_94, FrameRate::FPS_24][ri];
            let mut p = Project::new("P");
            let ms = [
                media(&mut p, "/x/one.mov", true, true, rate),
                media(&mut p, "/x/two.mov", true, true, rate),
                media(&mut p, "/y/three four.mxf", true, true, rate),
            ];
            let s = sequence(&mut p, "S", rate, rate == FrameRate::FPS_29_97);
            let mut ends = [0i64; 3];
            let mut prev: [Option<ClipId>; 3] = [None; 3];
            let mut aend = [Tick::ZERO; 3];
            for g in &clips {
                let t = ends[g.track] + g.gap;
                let v = clip(&mut p, s, TrackKind::Video, g.track, ms[g.media], t..t + (g.dur), g.src);
                {
                    let q = p.sequence_mut(s).unwrap();
                    let (_, it) = q.find_item_mut(v).unwrap();
                    it.enabled = g.enabled;
                    match g.speed {
                        1 => it.speed = 2.0,
                        2 => it.speed = 0.5,
                        3 => it.reverse = true,
                        4 => it.frame_hold = Some(rate.tick_of(g.src + 3)),
                        _ => {}
                    }
                }
                let d = g.tr_len;
                let adjacent = g.gap == 0 && prev[g.track].is_some();
                match g.tr {
                    0 if adjacent => transition(
                        &mut p,
                        s,
                        (TrackKind::Video, g.track),
                        "cross_dissolve",
                        (prev[g.track], Some(v)),
                        t - d / 2..t - d / 2 + (d),
                        TransitionAlign::CenterAtCut,
                    ),
                    1 if adjacent => transition(
                        &mut p,
                        s,
                        (TrackKind::Video, g.track),
                        "dip_to_white",
                        (prev[g.track], Some(v)),
                        t..t + (d),
                        TransitionAlign::StartAtCut,
                    ),
                    2 if adjacent => transition(
                        &mut p,
                        s,
                        (TrackKind::Video, g.track),
                        "push",
                        (prev[g.track], Some(v)),
                        t - d..t - d + (d),
                        TransitionAlign::EndAtCut,
                    ),
                    3 if !adjacent => {
                        transition(&mut p, s, (TrackKind::Video, g.track), "cross_dissolve", (None, Some(v)), t..t + (d), TransitionAlign::StartAtCut)
                    }
                    _ => {}
                }
                // Audio at sample (not frame) positions, linked to the video.
                let at = rate.tick_of(t) + Tick(TICKS_PER_SECOND / 48_000 * g.subframe % rate.frame_duration().0.max(1));
                if g.audio && aend[g.track] <= at {
                    let a = clip(&mut p, s, TrackKind::Audio, g.track, ms[g.media], t..t + (g.dur), g.src);
                    let q = p.sequence_mut(s).unwrap();
                    let (_, ai) = q.find_item_mut(a).unwrap();
                    ai.start = at;
                    aend[g.track] = ai.end();
                    link(&mut p, s, &[v, a]);
                }
                ends[g.track] = t + g.dur;
                prev[g.track] = Some(v);
            }
            let (imp, text, _) = roundtrip(&p, s, Format::Otio, &xopts());
            let si = only_seq(&imp);
            prop_assert_eq!(structure(&imp.project, si, TrackKind::Video), structure(&p, s, TrackKind::Video), "{}", text);
            prop_assert_eq!(structure(&imp.project, si, TrackKind::Audio), structure(&p, s, TrackKind::Audio));
            prop_assert_eq!(links(&imp.project, si), links(&p, s));
            Ok(())
        })
        .unwrap();
}

#[trial]
fn marker_urls_roundtrip_in_otio_and_warn_in_other_formats() {
    let (mut p, s) = project();
    let sequence_url = "https://example.com/sequence?q=日本語#review";
    let clip_url = "https://example.com/clip?take=2";
    {
        let q = p.sequence_mut(s).unwrap();
        q.markers[0].url = sequence_url.into();
        q.markers[0].kind = MarkerKind::WebLink;
        q.video_tracks[0].items[0].markers[0].url = clip_url.into();
        q.video_tracks[0].items[0].markers[0].kind = MarkerKind::WebLink;
    }
    let (imp, _, report) = roundtrip(&p, s, Format::Otio, &xopts());
    assert!(!report.has_warnings(), "{report}");
    let imported = imp.project.sequence(only_seq(&imp)).unwrap();
    assert_eq!(imported.markers[0].url, sequence_url);
    assert_eq!(imported.video_tracks[0].items[0].markers[0].url, clip_url);
    assert_eq!(imported.markers[0].comment, p.sequence(s).unwrap().markers[0].comment);
    // Imported metadata remains editable text; it must never become permission to launch a handler.
    let unsafe_url = "javascript:alert(1)";
    p.sequence_mut(s).unwrap().markers[0].url = unsafe_url.into();
    let (untrusted, _, _) = roundtrip(&p, s, Format::Otio, &xopts());
    let retained = &untrusted.project.sequence(only_seq(&untrusted)).unwrap().markers[0].url;
    assert_eq!(retained, unsafe_url);
}

fn frames(start: i64, duration: i64) -> serde_json::Value {
    let at = |value: i64| serde_json::json!({"OTIO_SCHEMA": "RationalTime.1", "rate": 24.0, "value": value});
    serde_json::json!({"OTIO_SCHEMA": "TimeRange.1", "start_time": at(start), "duration": at(duration)})
}

fn clip_of(name: &str, duration: i64) -> serde_json::Value {
    let media = serde_json::json!({"OTIO_SCHEMA": "ExternalReference.1", "target_url": format!("file:///m/{name}.mov")});
    serde_json::json!({"OTIO_SCHEMA": "Clip.2", "name": name, "source_range": frames(0, duration), "media_references": {"DEFAULT_MEDIA": media}})
}

/// An item that holds others, with no `source_range`: it lasts as long as what it holds.
fn holder(schema: &str, name: &str, children: serde_json::Value) -> serde_json::Value {
    serde_json::json!({"OTIO_SCHEMA": schema, "name": name, "source_range": null, "children": children})
}

/// A timeline of `tracks`.
fn import_tracks(tracks: serde_json::Value) -> Imported {
    let doc = serde_json::json!({"OTIO_SCHEMA": "Timeline.1", "name": "T", "tracks": holder("Stack.1", "", tracks)}).to_string();
    let (imported, report) = import(doc.as_bytes(), Format::Otio, None).unwrap();
    assert!(!report.has_warnings(), "{report}");
    imported
}

/// The clips of a track holding `children`: name, start and end in frames, and the media of what is
/// nested in it, track by track.
fn read_track(children: serde_json::Value) -> Vec<(String, i64, i64, Vec<Vec<String>>)> {
    let imported = import_tracks(serde_json::json!([holder("Track.1", "V1", children)]));
    let project = &imported.project;
    let frame = |t: Tick| FrameRate::FPS_24.frame_at(t);
    let media = |item: ItemId| {
        let tracks = project.sequence(item).map(|s| s.video_tracks.as_slice()).unwrap_or_default();
        tracks.iter().map(|t| t.items.iter().map(|c| media_key(project, c.item)).collect()).collect()
    };
    let track = &project.sequence(imported.sequences[0]).unwrap().video_tracks[0];
    track.items.iter().map(|c| (c.name.clone(), frame(c.start), frame(c.end()), media(c.item))).collect()
}

/// `source_range` is optional: without one, a nested item is all of its content, and what follows it
/// stays in place.
#[trial]
fn nested_items_without_a_source_range_are_read_in_full() {
    for schema in ["Stack.1", "Track.1"] {
        let inner = serde_json::json!([clip_of("A", 20), clip_of("B", 30)]);
        let nested = if schema == "Track.1" {
            holder(schema, "Nest", inner)
        } else {
            holder(
                schema,
                "Nest",
                serde_json::json!([holder("Track.1", "short", serde_json::json!([clip_of("C", 5)])), holder("Track.1", "long", inner)]),
            )
        };
        let read = read_track(serde_json::json!([clip_of("X", 10), nested, clip_of("Y", 10)]));
        let places: Vec<_> = read.iter().map(|(name, start, end, _)| (name.as_str(), *start, *end)).collect();
        assert_eq!(places, [("X", 0, 10), ("Nest", 10, 60), ("Y", 60, 70)], "{schema}");
        assert_eq!(read[1].3.last().unwrap(), &["/m/A.mov", "/m/B.mov"], "{schema}");
    }
}

/// A clip can sit directly in a stack: each is a layer.
#[trial]
fn clips_directly_in_a_nested_stack_are_layers() {
    let read = read_track(serde_json::json!([holder("Stack.1", "Layers", serde_json::json!([clip_of("A", 20), clip_of("B", 20)]))]));
    assert_eq!(read[0].3, [["/m/A.mov"], ["/m/B.mov"]]);
}

/// Names do not identify a stack: two with one name, or none, keep their own content, and two of the
/// same content share a sequence.
#[trial]
fn nested_stacks_of_one_name_keep_their_own_content() {
    for name in ["", "Nest"] {
        let nest = |media: &str| holder("Stack.1", name, serde_json::json!([holder("Track.1", "", serde_json::json!([clip_of(media, 20)]))]));
        let read = read_track(serde_json::json!([nest("A"), nest("B"), nest("A")]));
        let media: Vec<_> = read.iter().map(|clip| clip.3[0][0].as_str()).collect();
        assert_eq!(media, ["/m/A.mov", "/m/B.mov", "/m/A.mov"], "name {name:?}");
        let imported = import_tracks(serde_json::json!([holder("Track.1", "V1", serde_json::json!([nest("A"), nest("B"), nest("A")]))]));
        let used: Vec<_> = imported.project.sequence(imported.sequences[0]).unwrap().video_tracks[0].items.iter().map(|c| c.item).collect();
        assert!(used[0] == used[2] && used[0] != used[1], "name {name:?}: {used:?}");
    }
}

/// The same items as picture and as sound are two sequences, each with its items on tracks of its kind.
#[trial]
fn nested_items_of_one_content_keep_their_kind() {
    let filled = |project: &Project, item: ItemId| {
        let seq = project.sequence(item).unwrap();
        [&seq.video_tracks, &seq.audio_tracks].map(|tracks| tracks.iter().any(|t| !t.items.is_empty()))
    };
    let of_kind = |mut track: serde_json::Value, kind: &str| {
        track["kind"] = kind.into();
        track
    };
    // Clips directly in a stack take the kind of the track the stack is on, also when the stack names its item.
    let plain = holder("Stack.1", "Nest", serde_json::json!([clip_of("A", 20)]));
    let mut with_item = plain.clone();
    with_item["metadata"] = serde_json::json!({NS: {"item": 7}});
    for nest in [plain, with_item] {
        let track = holder("Track.1", "", serde_json::json!([nest]));
        let imported = import_tracks(serde_json::json!([of_kind(track.clone(), "Video"), of_kind(track, "Audio")]));
        let top = imported.project.sequence(imported.sequences[0]).unwrap();
        let (video, audio) = (top.video_tracks[0].items[0].item, top.audio_tracks[0].items[0].item);
        assert_eq!((filled(&imported.project, video), filled(&imported.project, audio)), ([true, false], [false, true]));
    }
    // A nested track has a kind of its own.
    let inner = holder("Track.1", "Nest", serde_json::json!([clip_of("A", 20)]));
    let both = serde_json::json!([of_kind(inner.clone(), "Video"), of_kind(inner, "Audio")]);
    let imported = import_tracks(serde_json::json!([holder("Track.1", "V1", both)]));
    let top = &imported.project.sequence(imported.sequences[0]).unwrap().video_tracks[0].items;
    assert_eq!([top[0].item, top[1].item].map(|i| filled(&imported.project, i)), [[true, false], [false, true]]);
}

/// filmcraft#2195: a relative `target_url` is a URL: `Clip%20A.mov` is the file `Clip A.mov`.
#[trial]
fn relative_target_urls_are_percent_decoded() {
    let doc = r#"{"OTIO_SCHEMA": "Timeline.1", "name": "T", "tracks": {"OTIO_SCHEMA": "Stack.1", "children": [
        {"OTIO_SCHEMA": "Track.1", "kind": "Video", "children": [
            {"OTIO_SCHEMA": "Clip.2", "name": "a", "source_range": {"OTIO_SCHEMA": "TimeRange.1", "start_time": {"OTIO_SCHEMA": "RationalTime.1", "rate": 25, "value": 0}, "duration": {"OTIO_SCHEMA": "RationalTime.1", "rate": 25, "value": 50}},
             "media_references": {"DEFAULT_MEDIA": {"OTIO_SCHEMA": "ExternalReference.1", "target_url": "media/Clip%20A.mov"}}, "active_media_reference_key": "DEFAULT_MEDIA"}]}]}}"#;
    let (imp, _) = import(doc.as_bytes(), Format::Otio, Some("/proj")).unwrap();
    let p = &imp.project;
    let clip = &p.sequence(imp.sequences[0]).unwrap().video_tracks[0].items[0];
    assert_eq!(media_key(p, clip.item), "/proj/media/Clip A.mov");
}

#[trial]
fn optional_report_limit_bounds_distinct_otio_diagnostics_without_changing_default() {
    let children: Vec<_> = (0..10).map(|i| serde_json::json!({"OTIO_SCHEMA": format!("Unsupported{i}.1")})).collect();
    let doc = serde_json::json!({"OTIO_SCHEMA":"Timeline.1", "tracks":{"OTIO_SCHEMA":"Stack.1", "children":[{"OTIO_SCHEMA":"Track.1", "kind":"Video", "children":children}]}}).to_string();
    let opts = iopts(None);
    let mut bounded = craft_timeline::Report::default();
    assert!(craft_timeline::otio::import_with_report_limit(&doc, &opts, &mut bounded, Some(2)).is_ok());
    assert_eq!(bounded.entries.len(), 3);
    assert!(bounded.mentions("further diagnostics omitted"));
    let mut unlimited = craft_timeline::Report::default();
    assert!(craft_timeline::otio::import(&doc, &opts, &mut unlimited).is_ok());
    assert_eq!(unlimited.entries.len(), 10);
}
