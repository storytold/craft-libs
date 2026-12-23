//! How a document maps onto the shared interchange project.

use craft_prproj::{
    ColorComponent, Error, Keyframe, Marker, MarkerKind, Param, Report, SourceBin, SourceTransition, SubclipRange, SyntheticMedia, Value, import,
    import_document,
};
use craft_timeline::build::gain_to_db;
use craft_timeline::fx::Standard;
use craft_timeline::interchange::{
    BinEntry, Catalog, EffectDef, EffectInstance, Generator, Interpolation, ItemKind, Label, MarkerKind as TlMarkerKind, MediaKind, MediaRef,
    ParamValue, TrackKind, TransitionAlign,
};
use craft_timeline::time::{TICKS_PER_SECOND, Tick};

use crate::support::*;

/// A linked picture and sound clip with a volume ramp through silence and a lowered left channel.
pub fn linked_av_xml() -> String {
    let t = TICKS_PER_SECOND;
    format!(
        r#"<PremiereData>
<Sequence ObjectUID="s"><Name>Example</Name><TrackGroups><TrackGroup><Second ObjectRef="vg"/></TrackGroup><TrackGroup><Second ObjectRef="ag"/></TrackGroup></TrackGroups></Sequence>
<VideoTrackGroup ObjectID="vg"><TrackGroup><FrameRate>10584000000</FrameRate><Tracks><Track ObjectURef="vt"/></Tracks></TrackGroup></VideoTrackGroup>
<AudioTrackGroup ObjectID="ag"><TrackGroup><FrameRate>5292000</FrameRate><Tracks><Track ObjectURef="at"/></Tracks></TrackGroup></AudioTrackGroup>
<VideoClipTrack ObjectUID="vt"><ClipTrack><Track><Index>0</Index></Track><ClipItems><TrackItems><TrackItem ObjectRef="v"/></TrackItems></ClipItems></ClipTrack></VideoClipTrack>
<AudioClipTrack ObjectUID="at"><ClipTrack><Track><Index>0</Index></Track><ClipItems><TrackItems><TrackItem ObjectRef="a"/></TrackItems></ClipItems></ClipTrack></AudioClipTrack>
<VideoClipTrackItem ObjectID="v"><ClipTrackItem><TrackItem><Start>{start}</Start><End>{end}</End></TrackItem><SubClip ObjectRef="sv"/></ClipTrackItem></VideoClipTrackItem>
<AudioClipTrackItem ObjectID="a"><ClipTrackItem><ComponentOwner><Components ObjectRef="chain"/></ComponentOwner><TrackItem><Start>{start}</Start><End>{end}</End></TrackItem><SubClip ObjectRef="sa"/></ClipTrackItem></AudioClipTrackItem>
<SubClip ObjectID="sv"><Name>example.mov</Name><Clip ObjectRef="vc"/></SubClip><SubClip ObjectID="sa"><Name>example.mov</Name><Clip ObjectRef="ac"/></SubClip>
<VideoClip ObjectID="vc"><InPoint>{t}</InPoint><OutPoint>{start}</OutPoint><PlaybackSpeed>1</PlaybackSpeed></VideoClip>
<AudioClip ObjectID="ac"><InPoint>{t}</InPoint><OutPoint>{start}</OutPoint><PlaybackSpeed>1</PlaybackSpeed></AudioClip>
<Media><Title>example.mov</Title><FilePath>/media/example.mov</FilePath></Media>
<Link ObjectID="link"><TrackItemGroup><TrackItems><TrackItem ObjectRef="v"/><TrackItem ObjectRef="a"/></TrackItems></TrackItemGroup></Link>
<AudioComponentChain ObjectID="chain"><Components><Component ObjectRef="volume"/><Component ObjectRef="channels"/></Components></AudioComponentChain>
<AudioFilterComponent ObjectID="volume"><AudioComponent><Component><Params><Param Index="1" ObjectRef="level"/></Params></Component></AudioComponent><FilterMatchName>Internal Volume Stereo</FilterMatchName></AudioFilterComponent>
<AudioComponentParam ObjectID="level"><Name>Level</Name><CurrentValue>0.1778279410038923</CurrentValue><Keyframes>{t},0.1778279410038923,0,0;{two},0,0,0;{start},0.1778279410038923,0,0;</Keyframes></AudioComponentParam>
<AudioFilterComponent ObjectID="channels"><AudioComponent><Component><Params><Param Index="1" ObjectRef="left"/><Param Index="2" ObjectRef="right"/></Params></Component></AudioComponent><FilterMatchName>Internal Channel Volume Stereo</FilterMatchName></AudioFilterComponent>
<AudioComponentParam ObjectID="left"><Name>Left</Name><CurrentValue>0.08912509381337455</CurrentValue></AudioComponentParam>
<AudioComponentParam ObjectID="right"><Name>Right</Name><CurrentValue>0.1778279410038923</CurrentValue></AudioComponentParam>
</PremiereData>"#,
        start = 3 * t,
        end = 5 * t,
        two = 2 * t
    )
}

#[test]
fn a_project_file_imports_linked_clips_with_levels_in_db() {
    let mut report = Report::default();
    let imported = import(linked_av_xml().as_bytes(), &options(&TestCatalog), &mut report).unwrap();
    assert_eq!(imported.sequences.len(), 1);
    let seq = timeline(&imported, "Example");
    let (v, a) = (&seq.video_tracks[0].items[0], &seq.audio_tracks[0].items[0]);
    assert!(v.link.is_some());
    assert_eq!(v.link, a.link);
    assert_eq!(v.item, a.item, "one media item for both");
    assert_eq!((a.start, a.source_in, a.duration), (s(3), s(1), s(2)));
    let level = a.effect("volume").and_then(|e| e.param("level")).unwrap();
    let keys: Vec<(Tick, f64)> = level.keyframes.iter().map(|k| (k.time, k.value.as_f64().unwrap())).collect();
    assert_eq!(keys.iter().map(|k| k.0).collect::<Vec<_>>(), [s(1), s(2), s(3)], "source-time keys");
    assert!(keys[0].1.abs() < 1e-6, "0.17782794 is 0 dB");
    assert_eq!(keys[1].1, gain_to_db(0.0), "zero is the model's silence");
    let left = a.effect("channel_volume").and_then(|e| e.param("left")).unwrap().value.as_f64().unwrap();
    assert!((left + 6.0).abs() < 1e-6);
    let media = imported.project.item(v.item).and_then(|i| i.as_media()).unwrap();
    assert!(matches!(&media.media, MediaRef::File { path } if path == "/media/example.mov"));
    assert!(media.info.duration >= a.source_out(), "media covers its uses");
}

#[test]
fn nested_sequences_are_items_and_only_outer_ones_are_listed() {
    let mut nest = clip("nest", 0, 4);
    nest.media_path = None;
    nest.nested_sequence = Some("inner".into());
    let outer = sequence("outer", vec![track("video", 0, vec![nest])]);
    let inner = sequence("inner", vec![track("video", 0, vec![clip("a", 0, 4)])]);
    let (imported, _) = run(&document(vec![inner, outer]));
    let inner_id = imported.project.items.values().find(|i| i.name == "Sequence inner").unwrap().id;
    let outer_id = imported.project.items.values().find(|i| i.name == "Sequence outer").unwrap().id;
    assert_eq!(imported.sequences, [outer_id]);
    assert_eq!(timeline(&imported, "Sequence outer").video_tracks[0].items[0].item, inner_id);
    assert_eq!(imported.project.name, "Sequence outer");
}

#[test]
fn panel_bins_media_and_subclips_are_filed_where_the_panel_puts_them() {
    let mut doc = document(vec![sequence("s", vec![track("video", 0, vec![clip("a", 0, 2)])])]);
    doc.bins = vec![SourceBin { name: "Footage".into(), parent: None }, SourceBin { name: "Day 1".into(), parent: Some(0) }];
    let mut media = entry("Take 1");
    media.bin = Some(1);
    media.media_path = Some("/media/a.mov".into());
    media.markers = vec![Marker {
        start: s(1),
        duration: Tick::ZERO,
        name: "slate".into(),
        comment: String::new(),
        kind: MarkerKind::Comment,
        color: None,
        url: String::new(),
    }];
    let mut again = media.clone();
    again.bin = Some(0);
    let mut sub = entry("Take 1 (part)");
    sub.bin = Some(0);
    sub.media_path = Some("/media/a.mov".into());
    sub.subclip = Some(SubclipRange { start: s(1), end: s(9), hard: true });
    let mut seq_entry = entry("Sequence s");
    seq_entry.bin = Some(0);
    seq_entry.nested_sequence = Some("s".into());
    doc.items = vec![media, again, sub, seq_entry];
    let (imported, report) = run(&doc);
    let p = &imported.project;
    let footage = p.root.children.iter().find_map(|c| match c {
        BinEntry::Bin(b) if b.name == "Footage" => Some(b),
        _ => None,
    });
    let footage = footage.expect("bin");
    let day1 = footage.children.iter().find_map(|c| match c {
        BinEntry::Bin(b) => Some(b.id),
        _ => None,
    });
    let media_id = p.items.values().find(|i| i.name == "Take 1").expect("renamed to the panel name").id;
    assert_eq!(p.root.parent_of(media_id), day1, "first listing wins");
    let seq_id = p.items.values().find(|i| i.as_sequence().is_some()).unwrap().id;
    assert_eq!(p.root.parent_of(seq_id), Some(footage.id));
    let sub_item = p.items.values().find(|i| i.name == "Take 1 (part)").unwrap();
    match &sub_item.kind {
        ItemKind::Subclip { parent, range } => {
            assert_eq!(*parent, media_id);
            assert_eq!((range.start, range.end()), (s(1), s(9)));
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(ext(&sub_item.ext)["hard_subclip"], true);
    let media = p.item(media_id).and_then(|i| i.as_media()).unwrap();
    assert_eq!(media.markers.len(), 1);
    assert!(media.info.duration >= s(9), "covers the subclip");
    assert!(report.mentions("same source"), "a second listing of the same media is reported");
}

#[test]
fn panel_colour_labels_reach_media_subclips_and_sequences() {
    let mut doc = document(vec![sequence("s", vec![track("video", 0, vec![clip("a", 0, 2)])])]);
    let labelled = |name: &str, label: Option<u8>| {
        let mut e = entry(name);
        e.media_path = Some(format!("/media/{name}.mov"));
        e.color_label = label;
        e
    };
    let media = labelled("Take 1", Some(2));
    let mut sub = labelled("Take 1 (part)", Some(3));
    sub.subclip = Some(SubclipRange { start: s(1), end: s(9), hard: false });
    let mut seq_entry = entry("Sequence s");
    seq_entry.nested_sequence = Some("s".into());
    seq_entry.color_label = Some(9);
    // No label, and one past Premiere's sixteen: both keep the importer's default.
    doc.items = vec![media, sub, seq_entry, labelled("Plain", None), labelled("Past", Some(16))];
    let (imported, _) = run(&doc);
    let label = |name: &str| imported.project.items.values().find(|i| i.name == name).unwrap_or_else(|| panic!("{name}")).label;
    assert_eq!(
        [label("Take 1"), label("Take 1 (part)"), label("Sequence s")],
        [Label::Caribbean, Label::Lavender, Label::Blue],
        "the panel's own colours"
    );
    assert_eq!(label("Past"), label("Plain"));
    assert_ne!(label("Plain"), Label::Caribbean);
}

#[test]
fn a_clip_keeps_its_own_colour_label_when_its_item_has_another() {
    // Relabelling media in the panel after placing it does not relabel the clips already placed.
    let mut placed = clip("a", 0, 2);
    placed.color_label = Some(4);
    let mut doc = document(vec![sequence("s", vec![track("video", 0, vec![placed])])]);
    let mut media = entry("Take 1");
    media.media_path = Some("/media/a.mov".into());
    media.color_label = Some(7);
    doc.items = vec![media];
    let (imported, _) = run(&doc);
    let on_track = &timeline(&imported, "Sequence s").video_tracks[0].items[0];
    assert_eq!(on_track.label, Label::Cerulean);
    assert_eq!(imported.project.item(on_track.item).map(|i| i.label), Some(Label::Mango));
}

#[test]
fn a_clip_playing_a_labelled_sequence_keeps_the_default_unless_it_has_its_own_label() {
    let mut plain = clip("plain", 0, 2);
    plain.media_path = None;
    plain.nested_sequence = Some("in".into());
    let mut own = clip("own", 2, 4);
    own.media_path = None;
    own.nested_sequence = Some("in".into());
    own.color_label = Some(4);
    let inner = sequence("in", vec![track("video", 0, vec![clip("a", 0, 4)])]);
    let outer = sequence("out", vec![track("video", 0, vec![plain, own])]);
    let mut doc = document(vec![inner, outer]);
    let mut listed = entry("Sequence in");
    listed.nested_sequence = Some("in".into());
    listed.color_label = Some(7);
    doc.items = vec![listed];
    let (imported, _) = run(&doc);
    let items = &timeline(&imported, "Sequence out").video_tracks[0].items;
    let inner_item = imported.project.items.values().find(|i| i.name == "Sequence in").unwrap();
    assert_eq!(inner_item.label, Label::Mango, "the sequence shows its panel label");
    assert_eq!(items[0].label, Label::Forest, "an unlabelled clip keeps the default, not the sequence's panel label");
    assert_eq!(items[1].label, Label::Cerulean, "a clip's own label wins");
}

#[test]
fn a_shared_transition_joins_both_clips_and_one_sided_ones_fade() {
    let shared = |head: bool| SourceTransition {
        object_id: "x".into(),
        start: Some(s(1)),
        end: Some(s(3)),
        head,
        name: "Dip to Black".into(),
        match_name: None,
        duration: s(2),
    };
    let mut a = clip("a", 0, 2);
    a.transitions = vec![shared(false)];
    let mut b = clip("b", 2, 6);
    b.transitions = vec![
        shared(true),
        SourceTransition {
            object_id: "out".into(),
            start: Some(s(5)),
            end: Some(s(6)),
            head: false,
            name: "Cross Dissolve".into(),
            match_name: None,
            duration: s(1),
        },
    ];
    let mut c = clip("c", 8, 10);
    c.transitions = vec![SourceTransition {
        object_id: String::new(),
        start: None,
        end: None,
        head: true,
        name: "Cross Dissolve".into(),
        match_name: None,
        duration: s(5),
    }];
    let doc = document(vec![sequence("s", vec![track("video", 0, vec![a, b, c])])]);
    let (imported, _) = run(&doc);
    let track = &timeline(&imported, "Sequence s").video_tracks[0];
    let id = |name: &str| track.items.iter().find(|i| i.name == name).unwrap().id;
    assert_eq!(track.transitions.len(), 3);
    let dip = &track.transitions[0];
    assert_eq!((dip.from, dip.to), (Some(id("a")), Some(id("b"))));
    assert_eq!(dip.effect.effect, "dip_to_black");
    assert_eq!((dip.start, dip.end()), (s(1), s(3)));
    assert_eq!(dip.align, TransitionAlign::CenterAtCut);
    let fade_out = &track.transitions[1];
    assert_eq!((fade_out.from, fade_out.to), (Some(id("b")), None));
    let legacy = &track.transitions[2];
    assert_eq!((legacy.from, legacy.to), (None, Some(id("c"))));
    assert_eq!((legacy.start, legacy.end()), (s(8), s(10)), "a legacy fade sits at the clip edge, no longer than the clip");
}

/// Effect id and report of a transition shown as `name` with `match_name`, on a video track.
fn imported_transition(name: &str, match_name: &str, catalog: &dyn Catalog) -> (String, Report) {
    let mut a = clip("a", 0, 4);
    a.transitions = vec![SourceTransition {
        object_id: "t".into(),
        start: Some(s(3)),
        end: Some(s(4)),
        head: false,
        name: name.into(),
        match_name: Some(match_name.into()),
        duration: s(1),
    }];
    let (imported, report) = run_with(&document(vec![sequence("s", vec![track("video", 0, vec![a])])]), catalog);
    (timeline(&imported, "Sequence s").video_tracks[0].transitions[0].effect.effect.clone(), report)
}

#[test]
fn a_transition_named_in_another_language_is_found_by_its_match_name() {
    for (match_name, effect) in [
        ("AE.ADBE Cross Dissolve New", "cross_dissolve"),
        ("AE.ADBE Dip To Black", "dip_to_black_legacy"),
        ("ADBE Film Dissolve", "film_dissolve"),
        ("AE.AE_Impact_Dip_To_Black", "dip_to_black"),
        ("AE.Impact_Additive_Dissolve", "additive_dissolve"),
        ("AE.AE_Impact_Blur_To_Color", "dip_to_color"),
        ("AE.ADBE MorphCut", "morph_cut"),
    ] {
        let (found, report) = imported_transition("Fondu", match_name, &AppCatalog);
        assert_eq!(found, effect, "{match_name}");
        assert!(!report.mentions("not supported"), "{match_name}: {report}");
    }
}

#[test]
fn a_transition_the_app_knows_by_neither_name_is_reported_as_shown() {
    let (found, report) = imported_transition("Panoramique", "AE.ADBE Whip", &TestCatalog);
    assert_eq!(found, "cross_dissolve");
    assert!(report.mentions("\"Panoramique\" is not supported"), "{report}");
}

/// The test catalog plus an app's own transitions, one of them in a legacy form.
struct AppCatalog;

impl Catalog for AppCatalog {
    fn effect(&self, id: &str) -> Option<EffectDef> {
        TestCatalog.effect(id)
    }
    fn effect_by_name(&self, name: &str) -> Option<EffectDef> {
        let own = [("Dip to Black (Legacy)", "dip_to_black_legacy"), ("Dip to Color", "dip_to_color"), ("Morph Cut", "morph_cut")];
        match own.iter().find(|(own_name, _)| own_name.eq_ignore_ascii_case(name)) {
            Some((_, id)) => TestCatalog.effect("dip_to_black").map(|d| EffectDef { id: (*id).into(), ..d }),
            None => TestCatalog.effect_by_name(name),
        }
    }
    fn intrinsic(&self, kind: TrackKind) -> Vec<EffectInstance> {
        TestCatalog.intrinsic(kind)
    }
}

#[test]
fn a_name_the_app_knows_is_taken_as_shown() {
    assert_eq!(imported_transition("Dip to Black", "AE.ADBE Dip To Black", &AppCatalog).0, "dip_to_black");
    assert_eq!(imported_transition("Fondu au noir", "AE.ADBE Dip To Black", &TestCatalog).0, "dip_to_black", "no legacy form");
}

#[test]
fn a_transition_before_the_sequence_start_is_clamped() {
    let mut a = clip("a", 0, 4);
    a.transitions = vec![SourceTransition {
        object_id: "t".into(),
        start: Some(Tick(-TICKS_PER_SECOND)),
        end: Some(s(1)),
        head: true,
        name: "Cross Dissolve".into(),
        match_name: None,
        duration: s(2),
    }];
    let (imported, report) = run(&document(vec![sequence("s", vec![track("video", 0, vec![a])])]));
    let t = &timeline(&imported, "Sequence s").video_tracks[0].transitions[0];
    assert!(t.start >= Tick::ZERO && t.end() == s(1));
    assert!(report.mentions("starts before the sequence"));
}

#[test]
fn generated_media_maps_to_generators_and_unknown_codes_are_reported() {
    let generated = |id: &str, code: &str| {
        let mut c = clip(id, 0, 2);
        c.media_path = None;
        c.synthetic = Some(SyntheticMedia { code: code.into(), media: id.into() });
        c
    };
    let codes = [("b", "BLAK"), ("m", "COLR"), ("t", "TRNV"), ("l", "LEAD"), ("r", "BARS"), ("z", "ZZZZ")];
    let tracks = codes.iter().enumerate().map(|(i, (id, code))| track("video", i, vec![generated(id, code)])).collect();
    let (imported, report) = run(&document(vec![sequence("s", tracks)]));
    let seq = timeline(&imported, "Sequence s");
    let generator = |i: usize| match &imported.project.item(seq.video_tracks[i].items[0].item).and_then(|i| i.as_media()).unwrap().media {
        MediaRef::Generator(g) => g.clone(),
        other => panic!("{other:?}"),
    };
    assert_eq!(generator(0), Generator::BlackVideo);
    assert!(matches!(generator(1), Generator::ColorMatte { .. }));
    assert_eq!(generator(2), Generator::TransparentVideo);
    assert_eq!(generator(3), Generator::CountingLeader);
    assert_eq!(generator(4), Generator::BarsAndTone);
    assert_eq!(generator(5), Generator::BlackVideo);
    assert!(report.mentions("colour is not read"));
    assert!(report.mentions("ZZZZ"));
}

#[test]
fn adjustment_layers_and_graphics_are_reported_placeholders() {
    let mut adjust = clip("adj", 0, 3);
    adjust.media_path = None;
    adjust.adjustment_layer = Some("master".into());
    adjust.source_out = s(3);
    let mut adjust2 = clip("adj2", 4, 9);
    adjust2.media_path = None;
    adjust2.adjustment_layer = Some("master".into());
    adjust2.source_out = s(5);
    let mut title = clip("title", 0, 2);
    title.media_path = None;
    title.graphic = true;
    title.text = Some("Hello".into());
    let doc = document(vec![sequence("s", vec![track("video", 0, vec![adjust, adjust2]), track("video", 1, vec![title])])]);
    let (imported, report) = run(&doc);
    let seq = timeline(&imported, "Sequence s");
    let [a, b] = [&seq.video_tracks[0].items[0], &seq.video_tracks[0].items[1]];
    assert_eq!(a.item, b.item, "one item per master clip");
    match &imported.project.item(a.item).unwrap().kind {
        ItemKind::Uncarried { duration, .. } => assert!(*duration >= s(5), "long enough for every use"),
        other => panic!("{other:?}"),
    }
    let graphic = &seq.video_tracks[1].items[0];
    assert!(matches!(imported.project.item(graphic.item).unwrap().kind, ItemKind::Uncarried { .. }));
    assert_eq!(ext(&graphic.ext)["text"], "Hello");
    assert!(report.mentions("placeholders"));
}

#[test]
fn motion_is_in_frame_pixels_and_defaults_stay_unset() {
    let mut moved = clip("moved", 0, 2);
    moved.motion.insert("Position".into(), "0.25:0.75".into());
    moved.motion.insert("Scale".into(), "100".into());
    moved.motion.insert("Rotation".into(), "15".into());
    let mut animated = clip("animated", 0, 2);
    animated.motion_keys.insert(
        "Position".into(),
        Param {
            value: Value::Point { x: 0.5, y: 0.5 },
            keyframes: vec![
                Keyframe { time: Tick::ZERO, value: Value::Point { x: 0.5, y: 0.5 }, hold: false },
                Keyframe { time: s(1), value: Value::Point { x: 1.0, y: 0.0 }, hold: true },
            ],
        },
    );
    let doc = document(vec![sequence("s", vec![track("video", 0, vec![moved]), track("video", 1, vec![animated])])]);
    let (imported, _) = run(&doc);
    let seq = timeline(&imported, "Sequence s");
    let motion = |i: usize| seq.video_tracks[i].items[0].effect("motion").unwrap().clone();
    let m = motion(0);
    let p = m.param("position").unwrap().value.as_vec2().unwrap();
    assert_eq!((p.x, p.y), (480.0, 810.0));
    assert_eq!(m.param("rotation").unwrap().value, ParamValue::Float(15.0));
    let default_scale = Standard.effect("motion").and_then(|d| d.param("scale").map(|p| p.default.clone()));
    assert_eq!(m.param("scale").map(|p| p.value.clone()), default_scale, "a default value is left as the catalog's");
    let animated = motion(1);
    let keys = &animated.param("position").unwrap().keyframes;
    let last = keys[1].value.as_vec2().unwrap();
    assert_eq!((last.x, last.y), (1920.0, 0.0));
    assert_eq!(keys[1].interp, Interpolation::Hold);
}

#[test]
fn lumetri_maps_through_the_catalog_or_is_reported_once() {
    let graded = |id: &str| {
        let mut c = clip(id, 0, 2);
        let mut params = std::collections::BTreeMap::new();
        params.insert("exposure".to_string(), Param { value: Value::Float(1.5), keyframes: Vec::new() });
        params.insert("basic_on".to_string(), Param { value: Value::Bool(false), keyframes: Vec::new() });
        params.insert("vibrance".to_string(), Param { value: Value::Float(10.0), keyframes: Vec::new() });
        c.color = vec![ColorComponent { enabled: false, params }];
        c
    };
    let doc = document(vec![sequence("s", vec![track("video", 0, vec![graded("a")]), track("video", 1, vec![graded("b")])])]);
    let (imported, report) = run(&doc);
    let lumetri = timeline(&imported, "Sequence s").video_tracks[0].items[0].effect("lumetri").unwrap().clone();
    assert!(!lumetri.enabled);
    assert_eq!(lumetri.param("exposure").unwrap().value, ParamValue::Float(1.5));
    assert_eq!(lumetri.param("basic_on").unwrap().value, ParamValue::Bool(false));
    assert!(report.mentions("vibrance"));

    let (imported, report) = run_with(&doc, &Standard);
    assert!(timeline(&imported, "Sequence s").video_tracks[0].items[0].effect("lumetri").is_none());
    let mentions: u32 = report.entries.iter().filter(|e| e.message.contains("Lumetri Color is not")).map(|e| e.count).sum();
    assert_eq!(mentions, 1);
}

#[test]
fn markers_keep_kind_and_their_exact_colour() {
    let marker = |kind: MarkerKind, color: Option<[u8; 3]>| Marker {
        start: s(1),
        duration: s(1),
        name: "m".into(),
        comment: "note".into(),
        kind,
        color,
        url: String::new(),
    };
    let mut seq = sequence("s", vec![track("video", 0, vec![clip("a", 0, 2)])]);
    seq.markers = vec![marker(MarkerKind::Chapter, Some([0xff, 0x80, 0x00])), marker(MarkerKind::Comment, None)];
    let (imported, _) = run(&document(vec![seq]));
    let markers = &timeline(&imported, "Sequence s").markers;
    assert_eq!(markers[0].kind, TlMarkerKind::Chapter);
    assert_eq!(ext(&markers[0].ext)["color"], "#ff8000");
    assert!(markers[1].ext.is_none());
    assert_ne!(markers[0].id, markers[1].id);
}

#[test]
fn track_state_captions_and_overlaps_are_carried_or_reported() {
    let mut off = clip("off", 0, 2);
    off.disabled = true;
    let mut v = track("video", 0, vec![off, clip("adjacent", 2, 4), clip("later", 6, 8), clip("gap", 4, 6), clip("over", 1, 3)]);
    v.name = Some("Picture".into());
    v.locked = true;
    let mut a = track("audio", 0, vec![clip("sound", 0, 2)]);
    a.muted = true;
    let mut caption = clip("cap", 0, 1);
    caption.media_path = None;
    caption.text = Some("Hi".into());
    let doc = document(vec![sequence("s", vec![v, a, track("caption", 0, vec![caption])])]);
    let (imported, report) = run(&doc);
    let seq = timeline(&imported, "Sequence s");
    let v1 = &seq.video_tracks[0];
    assert_eq!(v1.name, "Picture");
    assert!(v1.locked);
    assert!(!v1.items[0].enabled);
    assert_eq!(v1.items.iter().map(|item| item.name.as_str()).collect::<Vec<_>>(), ["off", "adjacent", "gap", "later"]);
    assert_eq!(seq.video_tracks[1].items[0].name, "over", "an overlapping clip moves up a track");
    assert!(!seq.audio_tracks[0].enabled);
    assert_eq!(seq.audio_tracks[0].items[0].effects.iter().filter(|e| e.effect == "volume").count(), 1);
    assert!(report.mentions("caption track 1"));
    assert!(report.mentions("overlaps"));
    assert!(seq.all_tracks().all(|t| t.items.iter().all(|i| i.name != "cap")));
}

#[test]
fn a_clip_moved_off_its_track_keeps_that_track_s_mute() {
    // V1 is muted and V2 is not; each has a clip overlapping another. Before, the clip moved off V1
    // landed on V2's index (enabled), and V2's state then applied to it; V3, declared muted after
    // V2's clips moved up, disabled them.
    let mut v1 = track("video", 0, vec![clip("v1", 0, 4), clip("v1 over", 1, 3)]);
    v1.muted = true;
    let v2 = track("video", 1, vec![clip("v2", 0, 4), clip("v2 over", 1, 3)]);
    let mut v3 = track("video", 2, vec![clip("v3", 6, 8)]);
    v3.muted = true;
    let (imported, report) = run(&document(vec![sequence("s", vec![v1, v2, v3])]));
    let seq = timeline(&imported, "Sequence s");
    let enabled = |name: &str| {
        let track = seq.video_tracks.iter().find(|t| t.items.iter().any(|i| i.name == name)).unwrap();
        let item = track.items.iter().find(|i| i.name == name).unwrap();
        track.enabled && item.enabled
    };
    assert!(!enabled("v1"));
    assert!(!enabled("v1 over"), "a clip moved off a muted track stays muted");
    assert!(enabled("v2"));
    assert!(enabled("v2 over"), "a later muted track does not mute a clip moved off an unmuted track");
    assert!(!enabled("v3"));
    for name in ["v1 over", "v2 over"] {
        let at = seq.video_tracks.iter().position(|t| t.items.iter().any(|i| i.name == name)).unwrap();
        assert!(at > 2, "{name} moves above every declared track");
    }
    assert!(report.mentions("overlaps"));
}

#[test]
fn a_missing_frame_rate_or_sample_rate_is_reported_and_the_work_area_is_kept() {
    let mut seq = sequence("s", vec![track("video", 0, vec![clip("a", 0, 2)])]);
    seq.frame_rate = None;
    seq.sample_rate = None;
    seq.work_out = s(2);
    let (imported, report) = run(&document(vec![seq]));
    assert!(report.mentions("states no frame rate"));
    assert!(report.mentions("states no audio sample rate"));
    let item = imported.project.items.values().find(|i| i.as_sequence().is_some()).unwrap();
    assert_eq!(ext(&item.ext)["work_out"], s(2).0);
    assert!(!item.as_sequence().unwrap().audio_tracks.is_empty(), "every sequence has an audio track");
}

#[test]
fn a_document_with_nothing_to_import_is_empty_but_bins_alone_import() {
    let mut report = Report::default();
    assert!(matches!(import_document(&document(Vec::new()), &options(&TestCatalog), &mut report), Err(Error::Empty)));
    let mut doc = document(Vec::new());
    doc.bins = vec![SourceBin { name: "Selects".into(), parent: None }];
    let (imported, _) = run(&doc);
    assert!(imported.project.root.children.iter().any(|c| matches!(c, BinEntry::Bin(b) if b.name == "Selects")));
}

#[test]
fn an_out_of_range_track_index_is_reported_not_a_panic() {
    let doc = document(vec![sequence("s", vec![track("video", usize::MAX, vec![clip("a", 0, 2)]), track("caption", usize::MAX, Vec::new())])]);
    let (_, report) = run(&doc);
    assert!(report.mentions("more tracks than are supported"));
}

#[test]
fn media_kind_comes_from_the_extension_and_the_panel() {
    let mut voice = clip("voice", 0, 2);
    voice.media_path = Some("/media/voice.mov".into());
    let mut doc = document(vec![sequence("s", vec![track("audio", 0, vec![voice]), track("video", 0, vec![clip("pic", 0, 2)])])]);
    let mut e = entry("voice.mov");
    e.media_path = Some("/media/voice.mov".into());
    e.video = false;
    doc.items = vec![e];
    let (imported, _) = run(&doc);
    let kind = |path: &str| {
        imported
            .project
            .items
            .values()
            .filter_map(|i| i.as_media())
            .find(|m| matches!(&m.media, MediaRef::File { path: p } if p == path))
            .map(|m| m.info.kind)
    };
    assert_eq!(kind("/media/voice.mov"), Some(MediaKind::AudioOnly));
    assert_eq!(kind("/media/pic.mov"), Some(MediaKind::Movie));
}

#[test]
fn shared_media_path_keeps_video_regardless_of_panel_master_order() {
    for video_first in [true, false] {
        let doc_clip = clip("shared", 0, 2);
        let mut doc = document(vec![sequence("s", vec![track("video", 0, vec![doc_clip])])]);
        let mut video = entry("video");
        video.media_path = Some("/media/shared.mov".into());
        let mut audio = video.clone();
        audio.name = "audio".into();
        audio.video = false;
        doc.items = if video_first { vec![video, audio] } else { vec![audio, video] };
        let (imported, _) = run(&doc);
        let media = imported
            .project
            .items
            .values()
            .filter_map(|i| i.as_media())
            .find(|m| matches!(&m.media, MediaRef::File { path } if path == "/media/shared.mov"))
            .expect("shared media");
        assert_eq!(media.info.kind, MediaKind::Movie, "video_first={video_first}");
    }
}
#[test]
fn nested_bins_keep_panel_order_and_an_item_of_a_missing_bin_stays_at_the_root() {
    let mut doc = document(Vec::new());
    doc.bins = vec![SourceBin { name: "Outer".into(), parent: None }, SourceBin { name: "Inner".into(), parent: Some(0) }];
    let listed = |name: &str, bin: Option<usize>| {
        let mut e = entry(name);
        e.media_path = Some(format!("/media/{name}.mov"));
        e.bin = bin;
        e
    };
    doc.items = vec![listed("d", Some(1)), listed("c", Some(99)), listed("b", Some(0)), listed("a", Some(1))];
    let (imported, _) = run(&doc);
    let p = &imported.project;
    let names = |children: &[BinEntry]| -> Vec<String> {
        children
            .iter()
            .map(|c| match c {
                BinEntry::Item(id) => p.item(*id).map(|i| i.name.clone()).unwrap_or_default(),
                BinEntry::Bin(b) => b.name.clone(),
            })
            .collect()
    };
    assert_eq!(names(&p.root.children), ["Outer", "c"], "an item of a missing bin stays at the root");
    let BinEntry::Bin(outer) = &p.root.children[0] else { panic!("bin") };
    assert_eq!(names(&outer.children), ["Inner", "b"]);
    let BinEntry::Bin(inner) = &outer.children[0] else { panic!("bin") };
    assert_eq!(names(&inner.children), ["d", "a"], "panel order");
}

#[test]
fn filing_many_items_into_many_bins_is_linear() {
    // Filing item by item searches the bin tree each time: 100,000 bins of one item each would
    // take minutes instead of a fraction of a second.
    let mut doc = document(Vec::new());
    doc.bins = (0..100_000).map(|i| SourceBin { name: format!("Bin {i}"), parent: None }).collect();
    doc.items = (0..100_000)
        .map(|i| {
            let mut e = entry(&format!("Layer {i}"));
            e.adjustment_layer = Some(format!("m{i}"));
            e.bin = Some(i);
            e
        })
        .collect();
    let (imported, _) = run(&doc);
    let in_their_bins = imported.project.root.children.iter().enumerate().all(|(i, c)| match c {
        BinEntry::Bin(b) => {
            matches!(b.children.as_slice(), [BinEntry::Item(id)] if imported.project.item(*id).is_some_and(|it| it.name == format!("Layer {i}")))
        }
        BinEntry::Item(_) => false,
    });
    assert!(in_their_bins && imported.project.root.children.len() == 100_000);
}
