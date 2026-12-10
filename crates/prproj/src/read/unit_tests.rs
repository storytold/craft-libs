use super::*;
use std::io::Write;
const TPS: i64 = TICKS_PER_SECOND;
pub(super) fn fixture() -> String {
    format!(
        r#"<PremiereData Version="3">
<Sequence ObjectUID="sequence"><Name>Sequence 01</Name><Node><Properties><MZ.Sequence.PreviewFrameSizeWidth>1080</MZ.Sequence.PreviewFrameSizeWidth><MZ.Sequence.PreviewFrameSizeHeight>1920</MZ.Sequence.PreviewFrameSizeHeight></Properties></Node><TrackGroups><TrackGroup><Second ObjectRef="10"/></TrackGroup></TrackGroups></Sequence>
<VideoTrackGroup ObjectID="10"><TrackGroup><Tracks><Track ObjectURef="track"/></Tracks></TrackGroup></VideoTrackGroup>
<VideoClipTrack ObjectUID="track"><ClipTrack><Track><Index>0</Index><IsMuted>false</IsMuted></Track><ClipItems><TrackItems><TrackItem ObjectRef="20"/></TrackItems></ClipItems></ClipTrack></VideoClipTrack>
<VideoClipTrackItem ObjectID="20"><ClipTrackItem><TrackItem><Start>0</Start><End>{}</End></TrackItem><SubClip ObjectRef="21"/></ClipTrackItem></VideoClipTrackItem>
<SubClip ObjectID="21"><Name>camera.mov</Name><Clip ObjectRef="22"/></SubClip>
<VideoClip ObjectID="22"><Clip><InPoint>{}</InPoint><OutPoint>{}</OutPoint><PlaybackSpeed>2</PlaybackSpeed></Clip></VideoClip>
<Media><Title>camera.mov</Title><ActualMediaFilePath>/missing/camera.mov</ActualMediaFilePath></Media></PremiereData>"#,
        3 * TPS,
        4 * TPS,
        10 * TPS
    )
}
// Hand-written from the reference chain observed in user-owned project XML; no project
// names, IDs, media paths or payloads are copied. Audio and media rates are distractors.
fn real_shaped_rates(first: &str, second: &str) -> String {
    format!(
        r#"<PremiereData Version="3">
<Sequence ObjectUID="episode"><Name>Episode</Name><TrackGroups>
<TrackGroup Index="0"><First>1</First><Second ObjectRef="audio"/></TrackGroup>
<TrackGroup Index="1"><First>0</First><Second ObjectRef="video"/></TrackGroup>
</TrackGroups></Sequence>
<Sequence ObjectUID="nest"><Name>Nest</Name><TrackGroups>
<TrackGroup Index="0"><First>0</First><Second ObjectRef="nested-video"/></TrackGroup>
</TrackGroups></Sequence>
<AudioTrackGroup ObjectID="audio"><TrackGroup><FrameRate>5292000</FrameRate><Tracks/></TrackGroup></AudioTrackGroup>
<VideoTrackGroup ObjectID="video"><TrackGroup><Node><Properties><FrameRate>10584000000</FrameRate></Properties></Node>{first}<Tracks/></TrackGroup></VideoTrackGroup>
<VideoTrackGroup ObjectID="nested-video"><TrackGroup>{second}<Tracks/></TrackGroup></VideoTrackGroup>
<VideoMediaSource ObjectID="unused"><FrameRate>4233600000</FrameRate></VideoMediaSource>
</PremiereData>"#
    )
}
#[test]
fn real_shaped_sequence_rates_use_video_group_and_exact_ntsc_rationals() {
    for (ticks, expected) in [
        (8467191533i64, FrameRate::FPS_30),
        (8468512416, FrameRate::FPS_30),
        (10594584000, FrameRate::FPS_23_976),
        (8475667200, FrameRate::FPS_29_97),
        (4237833600, FrameRate::FPS_59_94),
    ] {
        let xml = real_shaped_rates(&format!("<FrameRate>{ticks}</FrameRate>"), "<FrameRate>10160640000</FrameRate>");
        let (tree, report) = read_test(xml.as_bytes()).unwrap();
        let rates: Vec<_> = tree.sequences.iter().map(|s| s.frame_rate).collect();
        assert_eq!(rates, vec![Some(expected), Some(FrameRate::FPS_25)]);
        assert!(!report.has_warnings(), "{report:?}");
    }
}
#[test]
fn only_sequences_without_video_rate_have_no_frame_rate() {
    // Choosing a rate for a sequence that states none (and warning about it) is the app's.
    let xml = real_shaped_rates("", "<FrameRate>8475667200</FrameRate>");
    let (tree, report) = read_test(xml.as_bytes()).unwrap();
    assert_eq!(tree.sequences[0].frame_rate, None);
    assert_eq!(tree.sequences[1].frame_rate, Some(FrameRate::FPS_29_97));
    assert!(!report.has_warnings(), "{report:?}");
}
#[test]
fn malformed_sequence_frame_ticks_fail_without_panicking() {
    for ticks in ["0", "-1", "NaN", "", "1.5", "9223372036854775808"] {
        let xml = real_shaped_rates(&format!("<FrameRate>{ticks}</FrameRate>"), "");
        let result = std::panic::catch_unwind(|| read_test(xml.as_bytes()));
        assert!(result.is_ok());
        assert!(result.unwrap().is_err(), "{ticks}");
    }
}
#[test]
fn gzip_plain_and_exact_times_match_python_reference() {
    let xml = fixture();
    let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
    gz.write_all(xml.as_bytes()).unwrap();
    let zipped = gz.finish().unwrap();
    for data in [xml.as_bytes(), zipped.as_slice()] {
        let (tree, report) = read_test(data).unwrap();
        let seq = &tree.sequences[0];
        assert_eq!((seq.width, seq.height), (1080, 1920));
        let clip = &seq.tracks[0].items[0];
        assert_eq!(
            (clip.start, clip.end - clip.start, clip.source_in, clip.source_out, clip.speed),
            (Tick::ZERO, Tick(3 * TPS), Tick(4 * TPS), Tick(10 * TPS), 2.0)
        );
        assert_eq!(clip.media_path.as_deref(), Some("/missing/camera.mov"));
        assert!(report.mentions("using title fallback"));
    }
}
#[test]
fn corrupt_sizes_ticks_speeds_entities_and_duplicate_ids_are_errors() {
    let xml = fixture();
    let cases = [
        xml.replace("<Index>0", "<Index>999999999999"),
        xml.replace("<Start>0", "<Start>-1"),
        xml.replace("<Start>0", "<Start>NaN"),
        xml.replace(&format!("<End>{}", 3 * TPS), "<End>-1"),
        xml.replace(&format!("<End>{}", 3 * TPS), "<End>invalid"),
        xml.replace(&format!("<OutPoint>{}", 10 * TPS), "<OutPoint>invalid"),
        xml.replace("<PlaybackSpeed>2", "<PlaybackSpeed>invalid"),
        xml.replace("<InPoint>", "<InPoint>999999999999999999999"),
        xml.replace("<PremiereData Version=\"3\">", "<!DOCTYPE x [<!ENTITY a SYSTEM 'file:///etc/passwd'>]><PremiereData Version=\"3\">"),
        xml.replace("<Media>", "<Media ObjectID=\"20\">"),
        xml.replace("1080</MZ.Sequence", "4294967295</MZ.Sequence"),
        mixed_support_fixture(3 * TPS, "invalid", "", "1"),
    ];
    for case in cases {
        let r = std::panic::catch_unwind(|| read_test(case.as_bytes()));
        assert!(r.is_ok());
        assert!(r.unwrap().is_err());
    }
}
// Hand-written additions keep supported clips before and after one unsupported item.
fn mixed_support_fixture(end: i64, source_in: &str, source_out: &str, speed: &str) -> String {
    let extra = format!(
        r#"<VideoClipTrackItem ObjectID="unsupported"><ClipTrackItem><TrackItem><Start>{}</Start><End>{end}</End></TrackItem><SubClip ObjectRef="unsupported-sub"/></ClipTrackItem></VideoClipTrackItem>
<SubClip ObjectID="unsupported-sub"><Name>Unsupported clip</Name><Clip ObjectRef="unsupported-clip"/></SubClip>
<VideoClip ObjectID="unsupported-clip"><Clip><InPoint>{source_in}</InPoint>{source_out}<PlaybackSpeed>{speed}</PlaybackSpeed></Clip></VideoClip>
<VideoClipTrackItem ObjectID="after"><ClipTrackItem><TrackItem><Start>{}</Start><End>{}</End></TrackItem><SubClip ObjectRef="21"/></ClipTrackItem></VideoClipTrackItem>"#,
        3 * TPS,
        4 * TPS,
        5 * TPS,
    );
    fixture()
        .replace(r#"<TrackItem ObjectRef="20"/>"#, r#"<TrackItem ObjectRef="20"/><TrackItem ObjectRef="unsupported"/><TrackItem ObjectRef="after"/>"#)
        .replace("</PremiereData>", &format!("{extra}</PremiereData>"))
}
#[test]
fn unsupported_clips_are_skipped_without_losing_supported_neighbors() {
    let cases = [
        mixed_support_fixture(3 * TPS, "0", "", "1"),
        mixed_support_fixture(2 * TPS, "0", "", "1"),
        mixed_support_fixture(4 * TPS, "0", "", "0"),
        mixed_support_fixture(4 * TPS, "0", "", "-1"),
        mixed_support_fixture(4 * TPS, "0", "", "0.0009"),
        mixed_support_fixture(4 * TPS, "0", "", "1000.001"),
        mixed_support_fixture(4 * TPS, "0", "", "NaN"),
        mixed_support_fixture(4 * TPS, "0", "", "inf"),
        mixed_support_fixture(4 * TPS, "0", "", "-inf"),
        mixed_support_fixture(4 * TPS, "1", "<OutPoint>0</OutPoint>", "1"),
        mixed_support_fixture(4 * TPS, "0", "<OutPoint>-1</OutPoint>", "1"),
        mixed_support_fixture(4 * TPS, "-5", "<OutPoint>-10</OutPoint>", "1"),
        mixed_support_fixture(4 * TPS, &Tick::MAX.0.to_string(), "", "1"),
        mixed_support_fixture(4 * TPS, &(Tick::MAX.0 - TPS).to_string(), "", "1000"),
        // one tick ending a tick past the limit: a floating-point sum would lose that tick
        mixed_support_fixture(3 * TPS + 1, &Tick::MAX.0.to_string(), &format!("<OutPoint>{}</OutPoint>", Tick::MAX.0), "1"),
    ];
    for (index, xml) in cases.iter().enumerate() {
        let result = std::panic::catch_unwind(|| read_test(xml.as_bytes())).unwrap();
        let (tree, report) = result.unwrap_or_else(|error| panic!("case {index}: {error}"));
        let items = &tree.sequences[0].tracks[0].items;
        assert_eq!(items.iter().map(|item| item.object_id.as_str()).collect::<Vec<_>>(), ["20", "after"], "case {index}");
        assert_eq!(items.iter().map(|item| item.start).collect::<Vec<_>>(), [Tick::ZERO, Tick(4 * TPS)]);
        assert!(
            report.entries.iter().any(|entry| entry.message.contains("Unsupported clip") && entry.message.contains("skipped")),
            "case {index}: {report:?}"
        );
    }
    for speed in ["0.001", "1000"] {
        let xml = mixed_support_fixture(4 * TPS, "0", &format!("<OutPoint>{}</OutPoint>", 1000 * TPS), speed);
        let (tree, report) = read_test(xml.as_bytes()).unwrap();
        assert_eq!(tree.sequences[0].tracks[0].items.len(), 3);
        assert!(!report.mentions("clip skipped"));
    }
}
#[test]
fn unsupported_clips_do_not_bypass_timeline_item_limit() {
    let xml = fixture()
        .replace(&format!("<End>{}</End>", 3 * TPS), "<End>0</End>")
        .replace(r#"<TrackItem ObjectRef="20"/>"#, &r#"<TrackItem ObjectRef="20"/>"#.repeat(100_001));
    let result = std::panic::catch_unwind(|| read_test(xml.as_bytes())).unwrap();
    assert!(result.unwrap_err().to_string().contains("too many timeline items"));
}
#[test]
fn repeated_effect_warnings_keep_late_media_diagnostics_visible() {
    let pointers: String = (0..2000).map(|index| format!(r#"<TrackItem ObjectRef="effect-item-{index}"/>"#)).collect();
    let items: String = (0..2000)
        .map(|index| {
            format!(
                r#"<VideoClipTrackItem ObjectID="effect-item-{index}"><ClipTrackItem><TrackItem><Start>{}</Start><End>{}</End></TrackItem><SubClip ObjectRef="effect-sub-{index}"/></ClipTrackItem><ComponentOwner><Components ObjectRef="effects"/></ComponentOwner></VideoClipTrackItem>
<SubClip ObjectID="effect-sub-{index}"><Name>Effect clip {index}</Name><Clip ObjectRef="22"/></SubClip>"#,
                index * TPS,
                (index + 1) * TPS,
            )
        })
        .collect();
    let extra = format!(
        r#"{items}<VideoMediaSource ObjectID="media-source"><MediaSource><Media ObjectURef="media"/></MediaSource></VideoMediaSource>
<VideoComponentChain ObjectID="effects"><Components><Component ObjectRef="unknown-effect"/></Components></VideoComponentChain>
<VideoFilterComponent ObjectID="unknown-effect"><DisplayName>Example effect</DisplayName><MatchName>example.unknown</MatchName></VideoFilterComponent>
<VideoClipTrackItem ObjectID="unresolved"><ClipTrackItem><TrackItem><Start>{}</Start><End>{}</End></TrackItem><SubClip ObjectRef="unresolved-sub"/></ClipTrackItem></VideoClipTrackItem>
<SubClip ObjectID="unresolved-sub"><Name>Unresolved media clip</Name><Clip ObjectRef="unresolved-clip"/></SubClip>
<VideoClip ObjectID="unresolved-clip"><Clip><InPoint>0</InPoint><OutPoint>{TPS}</OutPoint></Clip></VideoClip></PremiereData>"#,
        2000 * TPS,
        2001 * TPS,
    );
    let xml = fixture()
        .replace(r#"<TrackItem ObjectRef="20"/>"#, &format!(r#"{pointers}<TrackItem ObjectRef="unresolved"/>"#))
        .replace("<Media>", r#"<Media ObjectUID="media">"#)
        .replace("<Clip><InPoint>", r#"<Clip><Source ObjectRef="media-source"/><InPoint>"#)
        .replace("</PremiereData>", &extra);
    let (tree, report) = read_test(xml.as_bytes()).unwrap();
    assert_eq!(tree.sequences[0].tracks[0].items.len(), 2001);
    // The late clip's media stays unresolved; reporting that is the app's, when it finds no file.
    let late = &tree.sequences[0].tracks[0].items[2000];
    assert_eq!((late.label.as_str(), late.media_path.as_deref()), ("Unresolved media clip", None));
    let effects: Vec<_> = report.entries.iter().filter(|entry| entry.message.contains("effect Example effect not rendered")).collect();
    assert_eq!(effects.len(), 1);
    assert!(effects[0].message.contains("2000"));
    assert!(!report.mentions("further diagnostics omitted"));
}
#[test]
fn self_nesting_refused_and_ambiguous_media_stays_offline() {
    let cycle = fixture().replace("<Name>camera.mov</Name>", "<Name>Sequence 01</Name>");
    assert!(read_test(cycle.as_bytes()).unwrap_err().to_string().contains("cyclic"));
    let unsupported_cycle = cycle.replace(&format!("<End>{}</End>", 3 * TPS), "<End>0</End>");
    assert!(read_test(unsupported_cycle.as_bytes()).unwrap_err().to_string().contains("cyclic"));
    let xml = fixture().replace("</PremiereData>", "<Media><Title>camera.mov</Title><FilePath>/different.mov</FilePath></Media></PremiereData>");
    let (tree, report) = read_test(xml.as_bytes()).unwrap();
    assert!(tree.sequences[0].tracks[0].items[0].media_path.is_none());
    assert!(report.mentions("ambiguous"));
}
// Hand-written XML: many pointers share one small caption item and one large payload.
fn repeated_caption_block(pointers: usize) -> String {
    let mut bytes = vec![0; 3 * (1024 * 1024 / 4)];
    bytes[..4].copy_from_slice(&4u32.to_le_bytes());
    bytes[4..8].copy_from_slice(b"Test");
    let encoded = base64::engine::general_purpose::STANDARD.encode(bytes);
    assert_eq!(encoded.len(), 1024 * 1024);
    let pointers = r#"<TrackItem ObjectRef="caption"/>"#.repeat(pointers);
    format!(
        r#"<PremiereData><Sequence ObjectUID="sequence"><Name>Captions</Name><TrackGroups><TrackGroup><Second ObjectRef="group"/></TrackGroup></TrackGroups></Sequence>
<CaptionTrackGroup ObjectID="group"><TrackGroup><Tracks><Track ObjectURef="track"/></Tracks></TrackGroup></CaptionTrackGroup>
<CaptionTrack ObjectUID="track"><ClipTrack><Track><Index>0</Index></Track><ClipItems><TrackItems>{pointers}</TrackItems></ClipItems></ClipTrack></CaptionTrack>
<CaptionTrackItem ObjectID="caption"><TrackItem><Start>0</Start><End>254016000000</End></TrackItem><BlockVectorItem ObjectRef="block"/></CaptionTrackItem>
<BlockVectorItem ObjectID="block"><FormattedTextData>{encoded}</FormattedTextData></BlockVectorItem></PremiereData>"#
    )
}
#[test]
fn repeated_large_caption_blocks_exhaust_import_work_budget() {
    let small = repeated_caption_block(2);
    let (tree, _) = read_test(small.as_bytes()).unwrap();
    let captions = &tree.sequences[0].tracks[0].items;
    assert_eq!(captions.len(), 2);
    assert!(captions.iter().all(|caption| caption.text.as_deref() == Some("Test")));

    let repeated = repeated_caption_block(400);
    assert!(repeated.len() < MAX_DOCUMENT_BYTES);
    match read_test(repeated.as_bytes()) {
        Err(error) => assert!(error.to_string().contains("import work limit"), "{error}"),
        Ok(_) => panic!("repeated caption payload bypassed the import work limit"),
    }
}
#[test]
fn a_shared_text_payload_is_decoded_once() {
    let mut bytes = b"synthetic-envelope".to_vec();
    bytes.extend(4u32.to_le_bytes());
    bytes.extend(b"Test\0");
    let encoded = base64::engine::general_purpose::STANDARD.encode(bytes);
    let xml = format!("<FormattedTextData>{encoded}</FormattedTextData>");
    let doc = roxmltree::Document::parse(&xml).unwrap();
    let element = doc.root_element();
    let mut decoded = DecodedText::default();
    let mut work = usize::MAX;
    assert_eq!(decoded.get(element, &mut work).unwrap().as_deref(), Some("Test"));
    // Later references to the same element reuse that result instead of reading it again.
    decoded.decoded.insert(element.id(), Some("cached".into()));
    assert_eq!(decoded.get(element, &mut work).unwrap().as_deref(), Some("cached"));
    // Many caption items sharing one large block all show its text.
    let (tree, _) = read_test(repeated_caption_block(40).as_bytes()).unwrap();
    let captions = &tree.sequences[0].tracks[0].items;
    assert_eq!(captions.len(), 40);
    assert!(captions.iter().all(|caption| caption.text.as_deref() == Some("Test")));
}
#[test]
fn missing_caption_block_references_remain_optional() {
    let xml = repeated_caption_block(1);
    for xml in [xml.replace(r#"<BlockVectorItem ObjectRef="block"/>"#, ""), xml.replace(r#"ObjectRef="block""#, r#"ObjectRef="absent""#)] {
        let (tree, report) = read_test(xml.as_bytes()).unwrap();
        assert!(tree.sequences[0].tracks[0].items[0].text.is_none());
        assert!(report.mentions("caption text could not be decoded"));
    }
}
#[test]
fn caption_unicode_envelope_and_gzip_bomb_bounds() {
    let text = "Maybe it fits\rIt’s a 2 + 2.";
    let mut bytes = b"binary-prefix".to_vec();
    bytes.extend((text.chars().count() as u32).to_le_bytes());
    bytes.extend(text.as_bytes());
    bytes.extend([0, 0]);
    assert_eq!(caption_text(&base64::engine::general_purpose::STANDARD.encode(bytes)).as_deref(), Some("Maybe it fits\nIt’s a 2 + 2."));
    let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
    let chunk = [b' '; 65536];
    for _ in 0..=MAX_DOCUMENT_BYTES / chunk.len() {
        gz.write_all(&chunk).unwrap();
    }
    assert!(read_test(&gz.finish().unwrap()).unwrap_err().to_string().contains("expanded project exceeds 512 MiB"));
}
#[test]
fn caption_payload_truncation_bit_flips_and_size_limits_never_panic() {
    let mut bytes = b"synthetic-envelope".to_vec();
    let text = "Caption\rUnicode: é 日本";
    bytes.extend((text.len() as u32).to_le_bytes());
    bytes.extend(text.as_bytes());
    bytes.push(0);
    let encoded = base64::engine::general_purpose::STANDARD.encode(&bytes);
    assert_eq!(caption_text(&encoded).as_deref(), Some("Caption\nUnicode: é 日本"));
    for end in 0..=encoded.len() {
        assert!(std::panic::catch_unwind(|| caption_text(&encoded[..end])).is_ok());
    }
    for index in 0..bytes.len() {
        for bit in 0..8 {
            let mut mutated = bytes.clone();
            mutated[index] ^= 1 << bit;
            let encoded = base64::engine::general_purpose::STANDARD.encode(mutated);
            assert!(std::panic::catch_unwind(|| caption_text(&encoded)).is_ok());
        }
    }
    for index in 0..encoded.len() {
        let mut mutated = encoded.as_bytes().to_vec();
        mutated[index] ^= 1;
        let mutated = String::from_utf8(mutated).unwrap();
        assert!(std::panic::catch_unwind(|| caption_text(&mutated)).is_ok());
    }
    for payload in ["A".repeat(1024 * 1024 + 1), " ".repeat(1024 * 1024 + 1)] {
        assert_eq!(std::panic::catch_unwind(|| caption_text(&payload)).unwrap(), None);
    }
}
#[test]
fn inverted_transition_is_skipped_without_losing_clip_or_valid_transition() {
    let xml = fixture()
        .replace("<SubClip ObjectRef=\"21\"/>", "<SubClip ObjectRef=\"21\"/><HeadTransition ObjectRef=\"bad\"/><TailTransition ObjectRef=\"good\"/>")
        .replace(
            "</PremiereData>",
            r#"<Transition ObjectID="bad"><DisplayName>Bad fade</DisplayName><Start>2</Start><End>1</End></Transition>
<Transition ObjectID="good"><DisplayName>Cross Dissolve</DisplayName><Start>0</Start><End>25401600000</End></Transition></PremiereData>"#,
        );
    let (tree, report) = read_test(xml.as_bytes()).unwrap();
    assert_eq!(tree.sequences[0].tracks[0].items.len(), 1);
    let transitions = &tree.sequences[0].tracks[0].items[0].transitions;
    assert_eq!(transitions.len(), 1);
    assert!(!transitions[0].head);
    assert!(
        report.entries.iter().any(|e| e.message.contains("camera.mov") && e.message.contains("Bad fade") && e.message.contains("transition skipped"))
    );
}
#[test]
fn nested_sequences_mute_and_edge_fades_are_read() {
    let xml=fixture().replace("<IsMuted>false", "<IsMuted>true").replace("<SubClip ObjectRef=\"21\"/>","<SubClip ObjectRef=\"21\"/><HeadTransition ObjectRef=\"30\"/>")
        .replace("</PremiereData>",&format!(r#"<Transition ObjectID="30"><DisplayName>Cross Dissolve</DisplayName><Start>-63504000000</Start><End>{}</End></Transition>
<Sequence ObjectUID="parent"><Name>Parent</Name><TrackGroups><TrackGroup><Second ObjectRef="40"/></TrackGroup></TrackGroups></Sequence>
<VideoTrackGroup ObjectID="40"><TrackGroup><Tracks><Track ObjectURef="pt"/></Tracks></TrackGroup></VideoTrackGroup>
<VideoClipTrack ObjectUID="pt"><ClipTrack><Track><Index>2</Index></Track><ClipItems><TrackItems><TrackItem ObjectRef="41"/></TrackItems></ClipItems></ClipTrack></VideoClipTrack>
<VideoClipTrackItem ObjectID="41"><TrackItem><Start>{}</Start><End>{}</End></TrackItem><SubClip ObjectRef="42"/></VideoClipTrackItem>
<SubClip ObjectID="42"><Name>Sequence 01</Name><Clip ObjectRef="43"/></SubClip><Clip ObjectID="43"><InPoint>{}</InPoint><OutPoint>{}</OutPoint></Clip></PremiereData>"#,TPS/4,5*TPS,7*TPS,TPS,3*TPS));
    let (tree, _) = read_test(xml.as_bytes()).unwrap();
    let child = &tree.sequences[0];
    assert!(child.tracks[0].muted);
    // A legacy clip-edge fade has no timeline range of its own.
    let fade = &child.tracks[0].items[0].transitions[0];
    assert!(fade.head && fade.start.is_none());
    assert_eq!(fade.duration, Tick(TPS / 2));
    let parent = &tree.sequences[1];
    assert_eq!(parent.tracks[0].index, 2);
    let clip = &parent.tracks[0].items[0];
    assert_eq!(clip.nested_sequence.as_deref(), Some("sequence"));
    assert_eq!((clip.start, clip.end - clip.start, clip.source_in), (Tick(5 * TPS), Tick(2 * TPS), Tick(TPS)));
}
#[test]
fn nesting_depth_is_checked_even_with_shortcuts_to_shared_sequences() {
    let item = |name: String| Item {
        object_id: String::new(),
        link: None,
        audio: BTreeMap::new(),
        color: Vec::new(),
        graphic: false,
        disabled: false,
        label: name.clone(),
        start: Tick::ZERO,
        end: Tick(TPS),
        source_in: Tick::ZERO,
        source_out: Tick(TPS),
        speed: 1.0,
        media_path: None,
        synthetic: None,
        adjustment_layer: None,
        media_markers: Vec::new(),
        nested_sequence: Some(name),
        text: None,
        audio_category: None,
        effects: vec![],
        motion: BTreeMap::new(),
        motion_keys: BTreeMap::new(),
        transitions: vec![],
    };
    let mut seqs = Vec::new();
    for i in 0..65 {
        let items = if i < 64 { vec![item("64".into()), item((i + 1).to_string())] } else { vec![] };
        seqs.push(Sequence {
            object_uid: i.to_string(),
            name: i.to_string(),
            width: 16,
            height: 16,
            frame_rate: None,
            sample_rate: None,
            work_out: Tick::ZERO,
            markers: Vec::new(),
            tracks: vec![Track { kind: "video".into(), index: 0, muted: false, name: None, locked: false, items }],
        });
    }
    assert!(validate_nesting(&seqs).is_err());
    seqs.remove(0);
    assert!(validate_nesting(&seqs).is_ok());
}
#[test]
fn truncated_and_mutated_documents_never_panic() {
    let data = fixture().into_bytes();
    for n in (0..data.len()).step_by(7) {
        assert!(std::panic::catch_unwind(|| read_test(&data[..n])).is_ok());
    }
    for n in (0..data.len()).step_by(11) {
        let mut changed = data.clone();
        changed[n] ^= 0xff;
        assert!(std::panic::catch_unwind(|| read_test(&changed)).is_ok());
    }
    for data in [&[0x1f, 0x8b][..], &[0x1f, 0x8b, 0x08, 0xff][..], b"<PremiereData/>".as_slice()] {
        assert!(read_test(data).is_err());
    }
}

#[test]
fn text_uses_match_name_and_not_timeline_label() {
    let xml = fixture().replace("camera.mov", "Título renombrado").replace(
        "<SubClip ObjectRef=\"21\"/>",
        "<SubClip ObjectRef=\"21\"/><ComponentOwner><Components ObjectRef=\"text-chain\"/></ComponentOwner>",
    ).replace("</PremiereData>", r#"<VideoComponentChain ObjectID="text-chain"><Components><Component ObjectRef="text-component"/></Components></VideoComponentChain>
<VideoFilterComponent ObjectID="text-component"><Component><DisplayName>Texto</DisplayName><InstanceName>Renamed layer</InstanceName><Params><Param ObjectRef="source-text"/></Params></Component><MatchName>AE.ADBE Text</MatchName></VideoFilterComponent>
<ArbVideoComponentParam ObjectID="source-text"><IsTimeVarying>false</IsTimeVarying><ParameterID>1</ParameterID><Name>Texto de origen</Name><StartKeyframeValue Encoding="base64">SOURCE_TEXT</StartKeyframeValue></ArbVideoComponentParam></PremiereData>"#);
    // Hand-written envelope: length-prefixed UTF-8, independent of the layer's name.
    let mut bytes = b"synthetic-envelope".to_vec();
    bytes.extend(10u32.to_le_bytes());
    bytes.extend(b"Hola mundo\0");
    let encoded = base64::engine::general_purpose::STANDARD.encode(bytes);
    let xml = xml.replace("SOURCE_TEXT", &encoded);
    let (tree, _) = read_test(xml.as_bytes()).unwrap();
    assert_eq!(tree.sequences[0].tracks[0].items[0].text.as_deref(), Some("Hola mundo"));
    assert!(tree.sequences[0].tracks[0].items[0].graphic);
    let unknown = xml.replace("AE.ADBE Text", "custom.not-text").replace("Texto", "Text");
    let (tree, _) = read_test(unknown.as_bytes()).unwrap();
    assert!(tree.sequences[0].tracks[0].items[0].text.is_none());
    for xml in [
        xml.replace(&encoded, "invalid!"),
        xml.replace("<IsTimeVarying>false", "<IsTimeVarying>true"),
        xml.replace("<ParameterID>1", "<ParameterID>99"),
    ] {
        let (tree, report) = read_test(xml.as_bytes()).unwrap();
        assert!(tree.sequences[0].tracks[0].items[0].text.is_none());
        assert!(report.mentions("Source Text") && report.mentions("layer name"));
    }
}

/// The fixture's clip with one text layer per `StartKeyframeValue` element in `values`.
fn text_layers_fixture(values: &[String]) -> String {
    let refs: String = (0..values.len()).map(|i| format!(r#"<Component ObjectRef="text-{i}"/>"#)).collect();
    let objects: String = values
        .iter()
        .enumerate()
        .map(|(i, value)| {
            format!(
                r#"<VideoFilterComponent ObjectID="text-{i}"><Component><Params><Param ObjectRef="param-{i}"/></Params></Component><MatchName>AE.ADBE Text</MatchName></VideoFilterComponent>
<ArbVideoComponentParam ObjectID="param-{i}"><IsTimeVarying>false</IsTimeVarying><ParameterID>1</ParameterID>{value}</ArbVideoComponentParam>"#
            )
        })
        .collect();
    fixture()
        .replace("<SubClip ObjectRef=\"21\"/>", "<SubClip ObjectRef=\"21\"/><ComponentOwner><Components ObjectRef=\"text-chain\"/></ComponentOwner>")
        .replace(
            "</PremiereData>",
            &format!(r#"<VideoComponentChain ObjectID="text-chain"><Components>{refs}</Components></VideoComponentChain>{objects}</PremiereData>"#),
        )
}
/// A hand-written length-prefixed UTF-8 Source Text payload.
fn utf8_source_text(text: &str) -> String {
    let mut bytes = b"synthetic-envelope".to_vec();
    bytes.extend(u32::try_from(text.len()).unwrap().to_le_bytes());
    bytes.extend(text.as_bytes());
    bytes.push(0);
    base64::engine::general_purpose::STANDARD.encode(bytes)
}
/// A hand-written Source Text payload: a u64 byte count, then UTF-16LE JSON.
fn utf16_json_source_text(text: &str) -> String {
    let json = serde_json::json!({ "mTextParam": { "mStyleSheet": { "mText": text } } }).to_string();
    let body: Vec<u8> = json.encode_utf16().flat_map(u16::to_le_bytes).collect();
    let mut bytes = u64::try_from(body.len()).unwrap().to_le_bytes().to_vec();
    bytes.extend(body);
    base64::engine::general_purpose::STANDARD.encode(bytes)
}
#[test]
fn source_text_is_read_through_its_binary_hash_and_an_empty_layer_keeps_the_others() {
    // Premiere writes a payload once; another element with the same BinaryHash is left empty.
    let held = format!(r#"<StartKeyframeValue Encoding="base64" BinaryHash="shared">{}</StartKeyframeValue>"#, utf8_source_text("Hola"));
    let empty = r#"<StartKeyframeValue Encoding="base64" BinaryHash="shared"/>"#.to_string();
    let (tree, report) = read_test(text_layers_fixture(&[empty, held]).as_bytes()).unwrap();
    assert_eq!(tree.sequences[0].tracks[0].items[0].text.as_deref(), Some("Hola\nHola"));
    assert!(!report.mentions("Source Text"), "{report:?}");
    // A layer whose text is empty neither erases an earlier layer's text nor warns.
    let layers = [
        format!(r#"<StartKeyframeValue Encoding="base64">{}</StartKeyframeValue>"#, utf8_source_text("Hola")),
        format!(r#"<StartKeyframeValue Encoding="base64">{}</StartKeyframeValue>"#, utf16_json_source_text("")),
    ];
    let (tree, report) = read_test(text_layers_fixture(&layers).as_bytes()).unwrap();
    assert_eq!(tree.sequences[0].tracks[0].items[0].text.as_deref(), Some("Hola"));
    assert!(!report.mentions("Source Text"), "{report:?}");
    // An empty element whose hash no element holds stays unreadable and is reported.
    let orphan = [r#"<StartKeyframeValue Encoding="base64" BinaryHash="nowhere"/>"#.to_string()];
    let (tree, report) = read_test(text_layers_fixture(&orphan).as_bytes()).unwrap();
    assert!(tree.sequences[0].tracks[0].items[0].text.is_none());
    assert!(report.mentions("Source Text"));
}
#[test]
fn text_shared_by_many_references_counts_each_copy_against_the_text_limit() {
    // One payload referenced again and again is decoded once, but every reference keeps its
    // own copy of the text: those copies are what the limit bounds.
    let xml = "<FormattedTextData>x</FormattedTextData>";
    let doc = roxmltree::Document::parse(xml).unwrap();
    let element = doc.root_element();
    let mut decoded = DecodedText::default();
    let mut work = usize::MAX;
    decoded.decoded.insert(element.id(), Some("x".repeat(MAX_RETAINED_TEXT / 4)));
    for _ in 0..4 {
        assert!(decoded.get(element, &mut work).unwrap().is_some());
    }
    let refused = decoded.get(element, &mut work).unwrap_err();
    assert!(refused.to_string().contains("text limit"), "{refused}");
}
#[test]
fn source_text_stored_as_utf16_json_is_read() {
    let layer = [format!(r#"<StartKeyframeValue Encoding="base64">{}</StartKeyframeValue>"#, utf16_json_source_text("Línea uno\rLínea dos"))];
    let (tree, report) = read_test(text_layers_fixture(&layer).as_bytes()).unwrap();
    assert_eq!(tree.sequences[0].tracks[0].items[0].text.as_deref(), Some("Línea uno\nLínea dos"));
    assert!(!report.mentions("Source Text"), "{report:?}");
}
#[test]
fn clip_slipped_before_source_start_reads_at_source_start() {
    // Hand-written: a clip slipped earlier than its source's first frame has a negative in point.
    let xml = fixture().replace(&format!("<InPoint>{}", 4 * TPS), &format!("<InPoint>-{}", TPS / 3));
    let (tree, report) = read_test(xml.as_bytes()).unwrap();
    let item = &tree.sequences[0].tracks[0].items[0];
    assert_eq!((item.start, item.end, item.source_in, item.source_out), (Tick::ZERO, Tick(3 * TPS), Tick::ZERO, Tick(10 * TPS)));
    assert!(report.entries.iter().any(|e| e.message.contains("camera.mov") && e.message.contains("in point")), "{report:?}");
}
#[test]
fn a_range_stored_wholly_before_the_source_start_keeps_its_length() {
    // Hand-written: a project converted from an older version can store both points negative.
    let xml = fixture()
        .replace(&format!("<InPoint>{}", 4 * TPS), &format!("<InPoint>-{}", 10 * TPS))
        .replace(&format!("<OutPoint>{}", 10 * TPS), &format!("<OutPoint>-{}", 4 * TPS));
    let (tree, report) = read_test(xml.as_bytes()).unwrap();
    let item = &tree.sequences[0].tracks[0].items[0];
    assert_eq!(item.source_in, Tick::ZERO);
    assert_eq!(item.source_out.0 - item.source_in.0, 6 * TPS, "the stored length is kept");
    assert!(report.mentions("in point") && !report.mentions("clip skipped"), "{report:?}");
}
#[test]
fn disabled_clips_read_disabled() {
    // Hand-written: Clip > Enable is stored as the clip track item's IsMuted.
    let xml = fixture().replace("<SubClip ObjectRef=\"21\"/></ClipTrackItem>", "<SubClip ObjectRef=\"21\"/><IsMuted>true</IsMuted></ClipTrackItem>");
    let (tree, _) = read_test(xml.as_bytes()).unwrap();
    assert!(tree.sequences[0].tracks[0].items[0].disabled);
    assert!(!tree.sequences[0].tracks[0].muted, "a disabled clip does not disable its track");
    let (tree, _) = read_test(fixture().as_bytes()).unwrap();
    assert!(!tree.sequences[0].tracks[0].items[0].disabled);
}
#[test]
fn track_names_and_locks_are_read() {
    // Hand-written: a renamed, locked track; names are user text, never resolved as references.
    let xml = fixture().replace(
        "<Track><Index>0</Index>",
        "<Track><Node><Properties><MZ.TrackName>Interviews</MZ.TrackName></Properties></Node><Index>0</Index><IsLocked>true</IsLocked>",
    );
    let (tree, _) = read_test(xml.as_bytes()).unwrap();
    assert_eq!((tree.sequences[0].tracks[0].name.as_deref(), tree.sequences[0].tracks[0].locked), (Some("Interviews"), true));
    let (default, _) = read_test(fixture().as_bytes()).unwrap();
    let track = &default.sequences[0].tracks[0];
    assert!(!track.locked && track.name.is_none());
    let blank = xml.replace("<MZ.TrackName>Interviews", "<MZ.TrackName> ");
    let (blank, _) = read_test(blank.as_bytes()).unwrap();
    assert_eq!(blank.sequences[0].tracks[0].name, None, "a blank stored name is no name");
    let long = xml.replace("Interviews", &"n".repeat(4097));
    assert!(read_test(long.as_bytes()).unwrap_err().to_string().contains("track name"));
}
#[test]
fn track_mute_and_index_come_from_the_track_element_only() {
    // Hand-written: the track's own `ClipTrack/Track` stores neither IsMuted nor Index; an
    // element nested deeper in the track (an inlined clip track item) stores both.
    let xml = fixture().replace(
        r#"<Track><Index>0</Index><IsMuted>false</IsMuted></Track><ClipItems><TrackItems><TrackItem ObjectRef="20"/></TrackItems>"#,
        r#"<Track></Track><ClipItems><TrackItems><TrackItem ObjectRef="20"/></TrackItems><ClipTrackItem><Index>5</Index><IsMuted>true</IsMuted></ClipTrackItem>"#,
    );
    let (tree, _) = read_test(xml.as_bytes()).unwrap();
    let track = &tree.sequences[0].tracks[0];
    assert_eq!((track.index, track.muted), (0, false), "a nested clip's fields are not the track's");
    assert_eq!(tree.sequences[0].tracks.len(), 1);
    // The track's own fields still apply.
    let own = fixture().replace("<Index>0</Index><IsMuted>false", "<Index>2</Index><IsMuted>true");
    let (tree, _) = read_test(own.as_bytes()).unwrap();
    assert_eq!((tree.sequences[0].tracks[0].index, tree.sequences[0].tracks[0].muted), (2, true));
}
// Hand-written marker records in the DVAMarker JSON shape; colours are 0xAABBGGRR.
fn marker_fixture() -> String {
    let record = |id: &str, json: &str| format!(r#"<Marker ObjectID="{id}"><DVAMarker>{}</DVAMarker></Marker>"#, json.replace('"', "&quot;"));
    let markers = [
        record("m-comment", r#"{"DVAMarker":{"mComment":"with end","mCuePointList":[{"mKey":"k","mValue":"{\"color\":4281740498}"}],"mDuration":{"ticks":254016000000},"mName":"comment","mStartTime":{"ticks":127008000000},"mType":"Comment"}}"#),
        record("m-web", r#"{"DVAMarker":{"mLocation":"https://example.com","mName":"web","mStartTime":{"ticks":"381024000000"},"mType":"WebLink"}}"#),
        record("m-chapter", r#"{"DVAMarker":{"mName":"chapter","mStartTime":{"ticks":0},"mType":"Chapter"}}"#),
        record("m-bad", "not json"),
        record("m-media", r#"{"DVAMarker":{"mName":"media note","mStartTime":{"ticks":63504000000},"mType":"Segmentation"}}"#),
    ]
    .concat();
    fixture()
        .replace("<Name>Sequence 01</Name>", r#"<MarkerOwner><Markers ObjectRef="seq-markers"/></MarkerOwner><Name>Sequence 01</Name>"#)
        .replace(r#"<Name>camera.mov</Name><Clip ObjectRef="22"/>"#, r#"<Name>camera.mov</Name><MasterClip ObjectURef="master"/><Clip ObjectRef="22"/>"#)
        .replace(
            "</PremiereData>",
            &format!(
                r#"<Markers ObjectID="seq-markers"><Markers><Marker Index="0"><Second ObjectRef="m-comment"/></Marker><Marker Index="1"><Second ObjectRef="m-web"/></Marker><Marker Index="2"><Second ObjectRef="m-chapter"/></Marker><Marker Index="3"><Second ObjectRef="m-bad"/></Marker></Markers></Markers>
<MasterClip ObjectUID="master"><Clips><Clip Index="0" ObjectRef="master-clip"/></Clips></MasterClip>
<VideoClip ObjectID="master-clip"><Clip><MarkerOwner><Markers ObjectRef="media-markers"/></MarkerOwner></Clip></VideoClip>
<Markers ObjectID="media-markers"><Markers><Marker Index="0"><Second ObjectRef="m-media"/></Marker></Markers></Markers>
{markers}</PremiereData>"#
            ),
        )
}
#[test]
fn sequence_and_master_clip_markers_are_read() {
    let (tree, report) = read_test(marker_fixture().as_bytes()).unwrap();
    let seq = &tree.sequences[0];
    let got: Vec<_> = seq.markers.iter().map(|m| (m.start, m.duration, m.name.as_str(), m.comment.as_str(), m.kind)).collect();
    assert_eq!(
        got,
        [
            (Tick::ZERO, Tick::ZERO, "chapter", "", MarkerKind::Chapter),
            (Tick(TPS / 2), Tick(TPS), "comment", "with end", MarkerKind::Comment),
            (Tick(3 * TPS / 2), Tick::ZERO, "web", "", MarkerKind::WebLink),
        ]
    );
    assert_eq!(seq.markers[1].color, Some([0xd2, 0x2c, 0x36]), "the cue point's 0xAABBGGRR colour");
    assert_eq!(seq.markers[0].color, None, "no stored colour");
    let urls: Vec<_> = seq.markers.iter().map(|m| m.url.as_str()).collect();
    assert_eq!(urls, ["", "", "https://example.com"], "a web link's URL is read");
    assert!(!report.mentions("URL"), "{report:?}");
    assert!(report.mentions("marker could not be read"), "{report:?}");
    // The master clip's markers go with the first timeline item that uses it.
    let clip = &seq.tracks[0].items[0];
    assert_eq!(
        clip.media_markers.iter().map(|m| (m.start, m.name.as_str(), m.kind)).collect::<Vec<_>>(),
        [(Tick(TPS / 4), "media note", MarkerKind::Segmentation)]
    );
}
#[test]
fn master_clip_markers_are_read_once_however_often_the_media_is_cut() {
    // A second cut of the same media; its master clip also holds a web-link marker and an
    // unreadable record, whose warning would repeat for every cut if the markers were read
    // per timeline item.
    let xml = marker_fixture()
        .replace(r#"<TrackItem ObjectRef="20"/>"#, r#"<TrackItem ObjectRef="20"/><TrackItem ObjectRef="20b"/>"#)
        .replace(
            r#"<Second ObjectRef="m-media"/></Marker>"#,
            r#"<Second ObjectRef="m-media"/></Marker><Marker Index="1"><Second ObjectRef="m-web"/></Marker><Marker Index="2"><Second ObjectRef="m-bad"/></Marker>"#,
        )
        .replace(
            "</PremiereData>",
            &format!(
                r#"<VideoClipTrackItem ObjectID="20b"><ClipTrackItem><TrackItem><Start>{}</Start><End>{}</End></TrackItem><SubClip ObjectRef="21"/></ClipTrackItem></VideoClipTrackItem></PremiereData>"#,
                3 * TPS,
                6 * TPS
            ),
        );
    let (tree, report) = read_test(xml.as_bytes()).unwrap();
    let items = &tree.sequences[0].tracks[0].items;
    assert_eq!(items.iter().map(|i| i.media_markers.len()).collect::<Vec<_>>(), [2, 0]);
    // identical warnings merge into one entry with a count: sum the counts
    let unreadable: u32 = report.entries.iter().filter(|e| e.message.contains("camera.mov: a marker could not be read")).map(|e| e.count).sum();
    assert_eq!(unreadable, 1, "{report:?}");
    assert!(items[0].media_markers.iter().any(|m| m.url == "https://example.com"));
}
#[test]
fn a_skipped_cut_leaves_its_master_clip_markers_to_a_kept_cut() {
    // Hand-written: before the kept cut, a zero-length cut of the same subclip and a cut at an
    // unsupported speed of another subclip of the same master clip. The import skips both.
    let xml = marker_fixture()
        .replace(r#"<TrackItem ObjectRef="20"/>"#, r#"<TrackItem ObjectRef="zero-length"/><TrackItem ObjectRef="zero-speed"/><TrackItem ObjectRef="20"/>"#)
        .replace(
            "</PremiereData>",
            &format!(
                r#"<VideoClipTrackItem ObjectID="zero-length"><ClipTrackItem><TrackItem><Start>0</Start><End>0</End></TrackItem><SubClip ObjectRef="21"/></ClipTrackItem></VideoClipTrackItem>
<VideoClipTrackItem ObjectID="zero-speed"><ClipTrackItem><TrackItem><Start>0</Start><End>{TPS}</End></TrackItem><SubClip ObjectRef="zero-speed-sub"/></ClipTrackItem></VideoClipTrackItem>
<SubClip ObjectID="zero-speed-sub"><Name>camera.mov</Name><MasterClip ObjectURef="master"/><Clip ObjectRef="zero-speed-clip"/></SubClip>
<VideoClip ObjectID="zero-speed-clip"><Clip><InPoint>0</InPoint><PlaybackSpeed>0</PlaybackSpeed></Clip></VideoClip></PremiereData>"#
            ),
        );
    let (tree, report) = read_test(xml.as_bytes()).unwrap();
    assert_eq!(report.entries.iter().filter(|e| e.message.contains("clip skipped")).count(), 2, "{report:?}");
    let items = &tree.sequences[0].tracks[0].items;
    assert_eq!(items.iter().map(|i| (i.object_id.as_str(), i.media_markers.len())).collect::<Vec<_>>(), [("20", 1)], "{report:?}");
    assert_eq!(items[0].media_markers.iter().map(|m| m.name.as_str()).collect::<Vec<_>>(), ["media note"]);
}
#[test]
fn marker_urls_are_kept_as_bounded_text() {
    // `url` is JSON text inside the XML-escaped DVAMarker record.
    let with_url = |url: &str| {
        let json = serde_json::to_string(url).unwrap().replace('&', "&amp;").replace('<', "&lt;").replace('"', "&quot;");
        let xml = marker_fixture().replace("&quot;https://example.com&quot;", &json);
        let (tree, report) = read_test(xml.as_bytes()).unwrap();
        let web = tree.sequences[0].markers.iter().find(|m| m.name == "web").unwrap();
        (web.url.clone(), report.entries.iter().any(|e| e.message.contains("marker web") && e.message.contains("URL")))
    };
    assert_eq!(with_url("  https://example.com/review?q=1  "), ("https://example.com/review?q=1".into(), false), "trimmed");
    // Kept as text: deciding whether a URL may be opened is the app's.
    let (kept, warned) = with_url("javascript:alert(1)");
    assert_eq!((kept.as_str(), warned), ("javascript:alert(1)", false));
    // An overlong URL or one with control characters is not kept, and the report says so.
    for dropped in [format!("https://example.com/{}", "a".repeat(8192)), "https://exa\nmple.com".into(), "https://example.com/\u{7}".into()] {
        assert_eq!(with_url(&dropped), (String::new(), true), "{dropped:?}");
    }
    let at_limit = format!("https://example.com/{}", "a".repeat(8192 - "https://example.com/".len()));
    assert_eq!(with_url(&at_limit), (at_limit.clone(), false));
}
#[test]
fn more_markers_than_the_limit_are_truncated_with_a_warning() {
    let entries: String = (0..10_001).map(|i| format!(r#"<Marker Index="{i}"><Second ObjectRef="m-chapter"/></Marker>"#)).collect();
    let xml = marker_fixture().replace(
        r#"<Marker Index="0"><Second ObjectRef="m-comment"/></Marker><Marker Index="1"><Second ObjectRef="m-web"/></Marker><Marker Index="2"><Second ObjectRef="m-chapter"/></Marker><Marker Index="3"><Second ObjectRef="m-bad"/></Marker>"#,
        &entries,
    );
    let (tree, report) = read_test(xml.as_bytes()).unwrap();
    assert_eq!(tree.sequences[0].markers.len(), 10_000);
    assert!(report.mentions("more than 10000 markers"), "{report:?}");
}
#[test]
fn a_marker_whose_stored_time_cannot_be_read_is_skipped_and_reported() {
    // m-chapter's start and m-comment's duration are stored but unreadable; m-web and the
    // rest stay. An absent time (m-web's duration) is still zero.
    let xml = marker_fixture()
        .replace(r#"mStartTime&quot;:{&quot;ticks&quot;:0}"#, r#"mStartTime&quot;:{&quot;ticks&quot;:&quot;bad&quot;}"#)
        .replace(r#"mDuration&quot;:{&quot;ticks&quot;:254016000000}"#, r#"mDuration&quot;:{&quot;ticks&quot;:1.5}"#);
    let (tree, report) = read_test(xml.as_bytes()).unwrap();
    let names: Vec<&str> = tree.sequences[0].markers.iter().map(|m| m.name.as_str()).collect();
    assert_eq!(names, ["web"], "{report:?}");
    let unreadable: u32 = report.entries.iter().filter(|e| e.message.contains("a marker could not be read")).map(|e| e.count).sum();
    assert_eq!(unreadable, 3, "the two unreadable times and the record that is not JSON: {report:?}");
    assert_eq!(tree.sequences[0].markers[0].duration, Tick::ZERO);
}
#[test]
fn a_marker_record_whose_marker_is_not_an_object_is_skipped_not_placed_at_zero() {
    let chapter = r#"{&quot;DVAMarker&quot;:{&quot;mName&quot;:&quot;chapter&quot;,&quot;mStartTime&quot;:{&quot;ticks&quot;:0},&quot;mType&quot;:&quot;Chapter&quot;}}"#;
    let (plain, plain_report) = read_test(marker_fixture().as_bytes()).unwrap();
    let skipped = |r: &Report| -> u32 { r.entries.iter().filter(|e| e.message.contains("a marker could not be read")).map(|e| e.count).sum() };
    for bad in ["null", "&quot;x&quot;", "[]", "7"] {
        let xml = marker_fixture().replace(chapter, &format!("{{&quot;DVAMarker&quot;:{bad}}}"));
        assert_ne!(xml, marker_fixture(), "the chapter record is in the fixture");
        let (tree, report) = read_test(xml.as_bytes()).unwrap();
        let markers = &tree.sequences[0].markers;
        assert_eq!(markers.len() + 1, plain.sequences[0].markers.len(), "{bad}: {markers:?}");
        assert!(!markers.iter().any(|m| m.name.is_empty() && m.start == Tick::ZERO), "{bad}: {markers:?}");
        assert_eq!(skipped(&report), skipped(&plain_report) + 1, "{bad}: {report:?}");
    }
}
#[test]
fn hostile_marker_records_never_panic_or_escape_bounds() {
    let base = marker_fixture();
    for bad in ["{\"ticks\":-5}", "{\"ticks\":9223372036854775807}", "{\"ticks\":1.5}", "{\"ticks\":\"x\"}", "[]", "null"] {
        let xml = base.replace("{&quot;ticks&quot;:0}", &bad.replace('"', "&quot;"));
        let result = std::panic::catch_unwind(|| read_test(xml.as_bytes())).unwrap();
        let (tree, _) = result.unwrap_or_else(|e| panic!("{bad}: {e}"));
        let seq = &tree.sequences[0];
        assert!(seq.markers.iter().all(|m| m.start >= Tick::ZERO && m.duration >= Tick::ZERO && m.start.0 + m.duration.0 <= Tick::MAX.0), "{bad}");
    }
    let cyclic = base.replace(r#"<Second ObjectRef="m-comment"/>"#, r#"<Second ObjectRef="seq-markers"/>"#);
    assert!(std::panic::catch_unwind(|| read_test(cyclic.as_bytes())).unwrap().is_ok());
}
#[test]
fn paths_saved_on_another_system_use_the_relative_path() {
    // Hand-written: Media keeps the absolute path where it was saved and a project-relative one.
    let media = |absolute: &str, relative: &str| {
        fixture().replace(
            "<ActualMediaFilePath>/missing/camera.mov</ActualMediaFilePath>",
            &format!("<ActualMediaFilePath>{absolute}</ActualMediaFilePath><RelativePath>{relative}</RelativePath>"),
        )
    };
    let read_with = |xml: &str, base: &str| read(xml.as_bytes(), Some(base), &mut Report::default()).unwrap();
    let cases = [
        ("/Users/editor/Shoot/camera.mov", r"..\Shoot\camera.mov", r"D:\Edit\Project", r"D:\Edit\Shoot\camera.mov"),
        (r"C:\Users\editor\Shoot\camera.mov", "../Shoot/camera.mov", "/home/editor/Project", "/home/editor/Shoot/camera.mov"),
        (r"\\server\share\camera.mov", "camera.mov", "/home/editor/Project", "/home/editor/Project/camera.mov"),
    ];
    for (absolute, relative, base, expected) in cases {
        let doc = read_with(&media(absolute, relative), base);
        assert_eq!(doc.sequences[0].tracks[0].items[0].media_path.as_deref(), Some(expected), "{absolute}");
        assert!(doc.relative_media.is_empty());
    }
    // Same system: the absolute path stays first; the relative one is the engine's fallback.
    let doc = read_with(&media("/Volumes/Shoot/camera.mov", "../Shoot/camera.mov"), "/Users/editor/Project");
    assert_eq!(doc.sequences[0].tracks[0].items[0].media_path.as_deref(), Some("/Volumes/Shoot/camera.mov"));
    assert_eq!(doc.relative_media.get("/Volumes/Shoot/camera.mov").map(String::as_str), Some("/Users/editor/Shoot/camera.mov"));
    // Without a project folder, or without a relative path, nothing changes.
    let doc = read(media("/Users/editor/Shoot/camera.mov", r"..\Shoot\camera.mov").as_bytes(), None, &mut Report::default()).unwrap();
    assert_eq!(doc.sequences[0].tracks[0].items[0].media_path.as_deref(), Some("/Users/editor/Shoot/camera.mov"));
    let doc = read_with(&fixture(), r"D:\Edit\Project");
    assert_eq!(doc.sequences[0].tracks[0].items[0].media_path.as_deref(), Some("/missing/camera.mov"));
    // A "relative" path that climbs onto another drive is never joined to the project folder.
    let doc = read_with(&media(r"C:\Users\editor\Shoot\camera.mov", r"..\..\C:\Users\editor\Shoot\camera.mov"), "/home/editor/Project");
    assert_eq!(doc.sequences[0].tracks[0].items[0].media_path.as_deref(), Some(r"C:\Users\editor\Shoot\camera.mov"));
    assert!(doc.relative_media.is_empty());
    let long = media("/Users/editor/camera.mov", &"r".repeat(16385));
    assert!(read(long.as_bytes(), Some("/x"), &mut Report::default()).unwrap_err().to_string().contains("too long"));
}
// Hand-written: generated media stores a four-character code as its file path, so its title
// is UI-language text (here Spanish) and never a file to probe.
fn generator_fixture(code: u32, title: &str) -> String {
    fixture().replace("<PlaybackSpeed>2</PlaybackSpeed>", "<PlaybackSpeed>1</PlaybackSpeed><Source ObjectRef=\"23\"/>").replace(
        "<Media><Title>camera.mov</Title><ActualMediaFilePath>/missing/camera.mov</ActualMediaFilePath></Media>",
        &format!(
            r#"<VideoMediaSource ObjectID="23"><MediaSource><Media ObjectURef="generated"/></MediaSource></VideoMediaSource>
<Media ObjectUID="generated"><FilePath>{code}</FilePath><Title>{title}</Title><ActualMediaFilePath>{code}</ActualMediaFilePath></Media>"#
        ),
    )
}
#[test]
fn generated_media_is_read_by_four_character_code() {
    let code = |c: &[u8; 4]| u32::from_be_bytes(*c);
    // Which codes an app can generate is the app's; the reader keeps every code.
    for fourcc in [b"BLAK", b"COLR", b"BARS", b"TRNV", b"LEAD", b"ZZZZ"] {
        let xml = generator_fixture(code(fourcc), "Vídeo generado");
        let (tree, report) = read(xml.as_bytes(), Some("/project"), &mut Report::default()).map(|d| (d, ())).unwrap();
        let item = &tree.sequences[0].tracks[0].items[0];
        assert_eq!(item.media_path, None, "a code is not a file path");
        assert!(tree.relative_media.is_empty());
        let synthetic = item.synthetic.as_ref().unwrap_or_else(|| panic!("{report:?}"));
        assert_eq!(synthetic.code.as_bytes(), fourcc);
        assert_eq!(synthetic.media, "generated");
        assert!(!item.graphic);
    }
    let (_, report) = read_test(generator_fixture(code(b"BLAK"), "Vídeo negro").as_bytes()).unwrap();
    assert!(!report.mentions("unresolved"), "{report:?}");
    // A graphic's canvas is a graphic, not generated media.
    let (tree, _) = read_test(generator_fixture(code(b"GRFV"), "Gráfico").as_bytes()).unwrap();
    let item = &tree.sequences[0].tracks[0].items[0];
    assert!(item.graphic && item.synthetic.is_none() && item.media_path.is_none());
}
#[test]
fn adjustment_layers_are_read_as_adjustment_layers() {
    // Hand-written: an adjustment layer is a master clip flagged IsAdjustmentLayer over black video.
    let xml = generator_fixture(u32::from_be_bytes(*b"BLAK"), "Capa de ajuste")
        .replace(r#"<Name>camera.mov</Name><Clip ObjectRef="22"/>"#, r#"<Name>Grade</Name><MasterClip ObjectURef="layer"/><Clip ObjectRef="22"/>"#)
        .replace("</PremiereData>", r#"<MasterClip ObjectUID="layer"><Clips><Clip Index="0" ObjectRef="22"/></Clips><Name>Grade</Name><IsAdjustmentLayer>true</IsAdjustmentLayer></MasterClip></PremiereData>"#);
    let (tree, report) = read_test(xml.as_bytes()).unwrap();
    let item = &tree.sequences[0].tracks[0].items[0];
    assert!(item.synthetic.is_none() && item.media_path.is_none());
    assert_eq!(item.adjustment_layer.as_deref(), Some("layer"));
    assert_eq!(item.label, "Grade");
    assert!(!report.mentions("unresolved") && !report.mentions("offline"), "{report:?}");
    // The same master clip without the flag is plain black video.
    let plain = xml.replace("<IsAdjustmentLayer>true", "<IsAdjustmentLayer>false");
    let (tree, _) = read_test(plain.as_bytes()).unwrap();
    let item = &tree.sequences[0].tracks[0].items[0];
    assert!(item.adjustment_layer.is_none());
    assert_eq!(item.synthetic.as_ref().map(|m| m.code.as_str()), Some("BLAK"));
}
// Hand-written project panel: Project → RootProjectItem → ClipProjectItem → MasterClip, whose
// clip's media source carries the subclip boundaries.
pub(super) fn subclip_fixture(boundaries: &str) -> String {
    fixture().replace(
        "</PremiereData>",
        &format!(
            r#"<Project ObjectRef="project"/><Project ObjectID="project"><RootProjectItem ObjectURef="root"/></Project>
<RootProjectItem ObjectUID="root"><ProjectItem><Name>Root Bin</Name></ProjectItem><ProjectItemContainer><Items><Item Index="0" ObjectURef="answer"/><Item Index="1" ObjectURef="root"/></Items></ProjectItemContainer></RootProjectItem>
<ClipProjectItem ObjectUID="answer"><ProjectItem><Name>interview.mov</Name></ProjectItem><MasterClip ObjectURef="answer-master"/></ClipProjectItem>
<MasterClip ObjectUID="answer-master"><Clips><Clip Index="0" ObjectRef="answer-clip"/></Clips><Name>Answer</Name></MasterClip>
<VideoClip ObjectID="answer-clip"><Clip><Source ObjectRef="answer-source"/></Clip></VideoClip>
<VideoMediaSource ObjectID="answer-source"><MediaSource><Content>{boundaries}</Content><Media ObjectURef="interview"/></MediaSource></VideoMediaSource>
<Media ObjectUID="interview"><Title>interview.mov</Title><ActualMediaFilePath>/media/interview.mov</ActualMediaFilePath></Media></PremiereData>"#
        ),
    )
}
#[test]
fn subclips_are_read_as_project_items() {
    let bounds = |start: i64, end: i64, hard: bool| {
        format!("<StartBoundary>{start}</StartBoundary><EndBoundary>{end}</EndBoundary><BoundariesAreHard>{hard}</BoundariesAreHard>")
    };
    let (tree, report) = read_test(subclip_fixture(&bounds(TPS, 3 * TPS, true)).as_bytes()).unwrap();
    assert_eq!(tree.items.len(), 1, "{report:?}");
    let entry = &tree.items[0];
    assert_eq!(entry.name, "Answer", "a renamed subclip keeps its master clip name");
    let range = entry.subclip.as_ref().unwrap();
    assert_eq!((range.start, range.end, range.hard), (Tick(TPS), Tick(3 * TPS), true));
    assert_eq!(entry.media_path.as_deref(), Some("/media/interview.mov"));
    // A master clip without boundaries is not a subclip; hostile boundaries are skipped and reported.
    let (tree, _) = read_test(subclip_fixture("").as_bytes()).unwrap();
    assert!(!tree.items.is_empty() && tree.items.iter().all(|e| e.subclip.is_none()));
    for bad in [bounds(3 * TPS, TPS, false), bounds(-TPS, TPS, false), "<StartBoundary>x</StartBoundary><EndBoundary>1</EndBoundary>".into()] {
        let (tree, report) = read_test(subclip_fixture(&bad).as_bytes()).unwrap();
        assert!(tree.items.iter().all(|e| e.subclip.is_none()), "{bad}");
        assert!(report.mentions("Answer") && report.mentions("subclip"), "{bad}: {report:?}");
    }
}
/// Old projects store a value that means "no boundary" where later ones store none.
#[test]
fn the_no_boundary_value_is_not_a_subclips_boundary() {
    const NONE: i64 = -101_606_400_000_000_000;
    let bounds = |start: i64, end: i64| format!("<StartBoundary>{start}</StartBoundary><EndBoundary>{end}</EndBoundary>");
    let (tree, report) =
        read_test(subclip_fixture(&format!("{}<BoundariesAreHard>true</BoundariesAreHard>", bounds(NONE, NONE))).as_bytes()).unwrap();
    assert!(tree.items.iter().any(|e| e.media_path.is_some() && e.subclip.is_none()), "{report:?}");
    assert!(!report.mentions("subclip"), "{report:?}");
    // Beside one real boundary it is the missing end of a range, not a whole clip.
    for one in [bounds(NONE, TPS), bounds(TPS, NONE)] {
        let (tree, report) = read_test(subclip_fixture(&one).as_bytes()).unwrap();
        assert!(tree.items.is_empty(), "{one}: {:?}", tree.items);
        assert!(report.mentions("one boundary"), "{one}: {report:?}");
    }
    // Another source of the master clip that stores a real range still makes it a subclip.
    let xml = subclip_fixture(&bounds(TPS, 3 * TPS))
        .replace(r#"<Clips><Clip Index="0""#, r#"<Clips><Clip Index="1" ObjectRef="unset-clip"/><Clip Index="0""#)
        .replace(
            "</PremiereData>",
            &format!(
                r#"<AudioClip ObjectID="unset-clip"><Clip><Source ObjectRef="unset-source"/></Clip></AudioClip>
<AudioMediaSource ObjectID="unset-source"><MediaSource><Content>{}</Content><Media ObjectURef="interview"/></MediaSource></AudioMediaSource></PremiereData>"#,
                bounds(NONE, NONE)
            ),
        );
    let (tree, report) = read_test(xml.as_bytes()).unwrap();
    assert!(tree.items.iter().any(|e| e.subclip.is_some()), "{report:?}");
}
// Hand-written project panel: nested bins, a timeline clip's media filed in a sub-bin, the
// sequence at the root, bin-only black video, and a search bin.
fn bins_fixture() -> String {
    let black = u32::from_be_bytes(*b"BLAK");
    let ten_seconds = 10 * TPS;
    fixture().replace(
        "</PremiereData>",
        &format!(
            r#"<Project ObjectRef="project"/><Project ObjectID="project"><RootProjectItem ObjectURef="root"/></Project>
<RootProjectItem ObjectUID="root"><ProjectItem><Name>Root Bin</Name></ProjectItem><ProjectItemContainer><Items><Item Index="0" ObjectURef="footage"/><Item Index="1" ObjectURef="sequence-item"/><Item Index="2" ObjectURef="search"/><Item Index="3" ObjectURef="unused"/></Items></ProjectItemContainer></RootProjectItem>
<BinProjectItem ObjectUID="footage"><ProjectItem><Name>Footage</Name></ProjectItem><ProjectItemContainer><Items><Item Index="0" ObjectURef="selects"/></Items></ProjectItemContainer></BinProjectItem>
<BinProjectItem ObjectUID="selects"><ProjectItem><Name>Selects</Name></ProjectItem><ProjectItemContainer><Items><Item Index="0" ObjectURef="camera-item"/><Item Index="1" ObjectURef="footage"/></Items></ProjectItemContainer></BinProjectItem>
<BinProjectItem ObjectUID="unused"><ProjectItem><Name>Unused</Name></ProjectItem><ProjectItemContainer><Items><Item Index="0" ObjectURef="black-item"/></Items></ProjectItemContainer></BinProjectItem>
<SmartBinProjectItem ObjectUID="search"><BinProjectItem><ProjectItem><Name>Reds</Name></ProjectItem></BinProjectItem></SmartBinProjectItem>
<ClipProjectItem ObjectUID="camera-item"><ProjectItem><Name>camera.mov</Name></ProjectItem><MasterClip ObjectURef="camera-master"/></ClipProjectItem>
<MasterClip ObjectUID="camera-master"><Clips><Clip Index="0" ObjectRef="camera-clip"/></Clips><Name>Camera A</Name></MasterClip>
<VideoClip ObjectID="camera-clip"><Clip><Source ObjectRef="camera-source"/></Clip></VideoClip>
<VideoMediaSource ObjectID="camera-source"><MediaSource><Media ObjectURef="camera-media"/></MediaSource></VideoMediaSource>
<Media ObjectUID="camera-media"><Title>camera.mov</Title><ActualMediaFilePath>/missing/camera.mov</ActualMediaFilePath></Media>
<ClipProjectItem ObjectUID="sequence-item"><ProjectItem><Name>Sequence 01</Name></ProjectItem><MasterClip ObjectURef="sequence-master"/></ClipProjectItem>
<MasterClip ObjectUID="sequence-master"><Clips><Clip Index="0" ObjectRef="sequence-clip"/></Clips><Name>Sequence 01</Name></MasterClip>
<VideoClip ObjectID="sequence-clip"><Clip><Source ObjectRef="sequence-source"/></Clip></VideoClip>
<VideoSequenceSource ObjectID="sequence-source"><SequenceSource><Sequence ObjectURef="sequence"/></SequenceSource></VideoSequenceSource>
<ClipProjectItem ObjectUID="black-item"><ProjectItem><Name>Vídeo negro</Name></ProjectItem><MasterClip ObjectURef="black-master"/></ClipProjectItem>
<MasterClip ObjectUID="black-master"><Clips><Clip Index="0" ObjectRef="black-clip"/></Clips><Name>Vídeo negro</Name></MasterClip>
<VideoClip ObjectID="black-clip"><Clip><Source ObjectRef="black-source"/><OutPoint>{ten_seconds}</OutPoint></Clip></VideoClip>
<VideoMediaSource ObjectID="black-source"><MediaSource><Media ObjectURef="black-media"/></MediaSource></VideoMediaSource>
<Media ObjectUID="black-media"><Title>Vídeo negro</Title><FilePath>{black}</FilePath></Media></PremiereData>"#
        ),
    )
}
#[test]
fn bins_and_their_items_are_read() {
    let (tree, report) = read_test(bins_fixture().as_bytes()).unwrap();
    let names: Vec<_> = tree.bins.iter().map(|b| (b.name.as_str(), b.parent)).collect();
    assert_eq!(names, [("Footage", None), ("Selects", Some(0)), ("Unused", None)], "a bin listing its parent is read once");
    let bin_of = |e: &ProjectEntry| e.bin.map(|b| tree.bins[b].name.as_str());
    let camera = tree.items.iter().find(|e| e.media_path.as_deref() == Some("/missing/camera.mov")).unwrap();
    assert_eq!(bin_of(camera), Some("Selects"), "timeline media sits in its bin");
    assert_eq!(camera.name, "Camera A", "the master clip's name, not the panel item's");
    assert_eq!(tree.sequences[0].tracks[0].items[0].label, "camera.mov", "renamed in the panel only");
    let sequence = tree.items.iter().find(|e| e.nested_sequence.is_some()).unwrap();
    assert_eq!((sequence.nested_sequence.as_deref(), bin_of(sequence)), (Some("sequence"), None), "the sequence stays at the root");
    let black = tree.items.iter().find(|e| e.name == "Vídeo negro").unwrap();
    assert_eq!(black.synthetic.as_ref().map(|m| m.code.as_str()), Some("BLAK"));
    assert_eq!(black.duration, Some(Tick(10 * TPS)), "its master clip's length");
    assert_eq!(bin_of(black), Some("Unused"), "bin-only media is read into its bin");
    assert!(report.mentions("Reds") && report.mentions("search bin"), "{report:?}");
    // Media and bins without any sequence are still read.
    let no_sequence =
        bins_fixture().replace(r#"<Sequence ObjectUID="sequence">"#, r#"<Unused ObjectUID="sequence">"#).replace("</Sequence>", "</Unused>");
    let (tree, _) = read_test(no_sequence.as_bytes()).unwrap();
    assert!(tree.sequences.is_empty());
    assert!(tree.items.iter().any(|e| e.name == "Camera A" && e.media_path.is_some()));
    // A project with neither sequences nor project items is still empty.
    let empty = r#"<PremiereData><Project ObjectID="p"><RootProjectItem ObjectURef="r"/></Project><RootProjectItem ObjectUID="r"/></PremiereData>"#;
    assert!(matches!(read_test(empty.as_bytes()), Err(Error::Empty)));
}
#[test]
fn a_compound_project_item_groups_clip_items_and_is_not_reported_as_lost() {
    // Hand-written: an unnamed compound item listed before the bins refers to one clip item a
    // bin lists and one nothing else lists.
    let xml = bins_fixture()
        .replace(r#"<Item Index="0" ObjectURef="footage"/>"#, r#"<Item Index="9" ObjectURef="compound"/><Item Index="0" ObjectURef="footage"/>"#)
        .replace(
            "</PremiereData>",
            r#"<CompoundProjectItem ObjectUID="compound"><ProjectItem/><EditingProjectItem ObjectURef="camera-item"/><AdditionalProjectItemsVector><Item ObjectURef="loose-item"/></AdditionalProjectItemsVector></CompoundProjectItem>
<ClipProjectItem ObjectUID="loose-item"><ProjectItem><Name>Loose</Name></ProjectItem><MasterClip ObjectURef="loose-master"/></ClipProjectItem>
<MasterClip ObjectUID="loose-master"><Clips><Clip Index="0" ObjectRef="loose-clip"/></Clips><Name>Loose</Name></MasterClip>
<VideoClip ObjectID="loose-clip"><Clip><Source ObjectRef="loose-source"/></Clip></VideoClip>
<VideoMediaSource ObjectID="loose-source"><MediaSource><Media ObjectURef="loose-media"/></MediaSource></VideoMediaSource>
<Media ObjectUID="loose-media"><Title>loose.mov</Title><ActualMediaFilePath>/missing/loose.mov</ActualMediaFilePath></Media></PremiereData>"#,
        );
    let (tree, report) = read_test(xml.as_bytes()).unwrap();
    assert!(!report.mentions("CompoundProjectItem"), "{report:?}");
    let bin_of = |name: &str| {
        let entry = tree.items.iter().find(|e| e.name == name).unwrap_or_else(|| panic!("{name} read"));
        entry.bin.map(|b| tree.bins[b].name.as_str())
    };
    assert_eq!(bin_of("Camera A"), Some("Selects"), "a member a bin lists stays in that bin");
    assert_eq!(bin_of("Loose"), None, "a member nothing else lists is read beside the compound, at the root");
    // A compound that refers to no clip item is still reported.
    let hollow = xml.replace(r#"<EditingProjectItem ObjectURef="camera-item"/>"#, "").replace(r#"<Item ObjectURef="loose-item"/>"#, "");
    let (_, report) = read_test(hollow.as_bytes()).unwrap();
    assert!(report.mentions("CompoundProjectItem") && report.mentions("not imported"), "{report:?}");
}
// Hand-written: one file cut on a video and an audio track, its master clip filed in a bin.
// `groups` orders the sequence's track groups, so either kind of clip can come first.
fn av_fixture(groups: &str) -> String {
    format!(
        r#"<PremiereData>
<Sequence ObjectUID="s"><Name>Sequence 01</Name><TrackGroups>{groups}</TrackGroups></Sequence>
<VideoTrackGroup ObjectID="vg"><TrackGroup><FrameRate>10584000000</FrameRate><Tracks><Track ObjectURef="vt"/></Tracks></TrackGroup></VideoTrackGroup>
<AudioTrackGroup ObjectID="ag"><TrackGroup><Tracks><Track ObjectURef="at"/></Tracks></TrackGroup></AudioTrackGroup>
<VideoClipTrack ObjectUID="vt"><ClipTrack><Track><Index>0</Index></Track><ClipItems><TrackItems><TrackItem ObjectRef="v"/></TrackItems></ClipItems></ClipTrack></VideoClipTrack>
<AudioClipTrack ObjectUID="at"><ClipTrack><Track><Index>0</Index></Track><ClipItems><TrackItems><TrackItem ObjectRef="a"/></TrackItems></ClipItems></ClipTrack></AudioClipTrack>
<VideoClipTrackItem ObjectID="v"><ClipTrackItem><TrackItem><Start>0</Start><End>{TPS}</End></TrackItem><SubClip ObjectRef="sv"/></ClipTrackItem></VideoClipTrackItem>
<AudioClipTrackItem ObjectID="a"><ClipTrackItem><TrackItem><Start>0</Start><End>{TPS}</End></TrackItem><SubClip ObjectRef="sa"/></ClipTrackItem></AudioClipTrackItem>
<SubClip ObjectID="sv"><Name>interview.mov</Name><MasterClip ObjectURef="master"/><Clip ObjectRef="cv"/></SubClip>
<SubClip ObjectID="sa"><Name>interview.mov</Name><MasterClip ObjectURef="master"/><Clip ObjectRef="ca"/></SubClip>
<VideoClip ObjectID="cv"><Clip><Source ObjectRef="vs"/><InPoint>0</InPoint><OutPoint>{TPS}</OutPoint></Clip></VideoClip>
<AudioClip ObjectID="ca"><Clip><Source ObjectRef="as"/><InPoint>0</InPoint><OutPoint>{TPS}</OutPoint></Clip></AudioClip>
<VideoMediaSource ObjectID="vs"><MediaSource><Media ObjectURef="media"/></MediaSource></VideoMediaSource>
<AudioMediaSource ObjectID="as"><MediaSource><Media ObjectURef="media"/></MediaSource></AudioMediaSource>
<Media ObjectUID="media"><Title>interview.mov</Title><ActualMediaFilePath>/media/interview.mov</ActualMediaFilePath></Media>
<Project ObjectRef="project"/><Project ObjectID="project"><RootProjectItem ObjectURef="root"/></Project>
<RootProjectItem ObjectUID="root"><ProjectItemContainer><Items><Item Index="0" ObjectURef="footage"/></Items></ProjectItemContainer></RootProjectItem>
<BinProjectItem ObjectUID="footage"><ProjectItem><Name>Footage</Name></ProjectItem><ProjectItemContainer><Items><Item Index="0" ObjectURef="clip-item"/></Items></ProjectItemContainer></BinProjectItem>
<ClipProjectItem ObjectUID="clip-item"><ProjectItem><Name>interview.mov</Name></ProjectItem><MasterClip ObjectURef="master"/></ClipProjectItem>
<MasterClip ObjectUID="master"><Clips><Clip Index="0" ObjectRef="master-video"/><Clip Index="1" ObjectRef="master-audio"/></Clips><Name>Interview</Name></MasterClip>
<VideoClip ObjectID="master-video"><Clip><Source ObjectRef="vs"/></Clip></VideoClip>
<AudioClip ObjectID="master-audio"><Clip><Source ObjectRef="as"/></Clip></AudioClip>
</PremiereData>"#
    )
}
#[test]
fn one_file_cut_on_video_and_audio_tracks_is_one_project_item_in_its_bin() {
    let video = r#"<TrackGroup><Second ObjectRef="vg"/></TrackGroup>"#;
    let audio = r#"<TrackGroup><Second ObjectRef="ag"/></TrackGroup>"#;
    for groups in [format!("{video}{audio}"), format!("{audio}{video}")] {
        let (tree, report) = read_test(av_fixture(&groups).as_bytes()).unwrap();
        // The panel lists the master clip once, in its bin, under its own name.
        let entries: Vec<_> =
            tree.items.iter().map(|e| (e.name.as_str(), e.bin.map(|b| tree.bins[b].name.as_str()), e.media_path.as_deref(), e.video)).collect();
        assert_eq!(entries, [("Interview", Some("Footage"), Some("/media/interview.mov"), true)], "{groups}: {report:?}");
        // Both cuts name the same file.
        let paths: Vec<_> = tree.sequences[0].tracks.iter().flat_map(|t| &t.items).map(|i| i.media_path.as_deref()).collect();
        assert_eq!(paths, [Some("/media/interview.mov"); 2], "{groups}");
    }
}
// A hand-written comment marker in the DVAMarker JSON shape.
fn marker_record(id: &str, name: &str, ticks: i64) -> String {
    let json = format!(r#"{{"DVAMarker":{{"mName":"{name}","mStartTime":{{"ticks":{ticks}}},"mType":"Comment"}}}}"#);
    format!(r#"<Marker ObjectID="{id}"><DVAMarker>{}</DVAMarker></Marker>"#, json.replace('"', "&quot;"))
}
// `av_fixture` with two markers on its master clip, held by the master clip's first clip.
fn marked_av_fixture(groups: &str) -> String {
    av_fixture(groups)
        .replace(
            r#"<VideoClip ObjectID="master-video"><Clip><Source ObjectRef="vs"/></Clip></VideoClip>"#,
            r#"<VideoClip ObjectID="master-video"><Clip><MarkerOwner><Markers ObjectRef="master-markers"/></MarkerOwner><Source ObjectRef="vs"/></Clip></VideoClip>"#,
        )
        .replace(
            "</PremiereData>",
            &format!(
                r#"<Markers ObjectID="master-markers"><Markers><Marker Index="0"><Second ObjectRef="mark-a"/></Marker><Marker Index="1"><Second ObjectRef="mark-b"/></Marker></Markers></Markers>
{}{}</PremiereData>"#,
                marker_record("mark-a", "first", 0),
                marker_record("mark-b", "second", TPS / 2)
            ),
        )
}
#[test]
fn a_marked_master_cut_on_video_and_audio_tracks_gives_its_one_media_item_the_markers_once() {
    let video = r#"<TrackGroup><Second ObjectRef="vg"/></TrackGroup>"#;
    let audio = r#"<TrackGroup><Second ObjectRef="ag"/></TrackGroup>"#;
    for groups in [format!("{video}{audio}"), format!("{audio}{video}")] {
        let (tree, report) = read_test(marked_av_fixture(&groups).as_bytes()).unwrap();
        // The document records them on one of the two cuts, and not again on the panel's media.
        let carried: Vec<_> = tree.sequences[0].tracks.iter().flat_map(|t| &t.items).filter(|i| !i.media_markers.is_empty()).collect();
        assert_eq!(carried.len(), 1, "{groups}: {report:?}");
        assert_eq!(carried[0].media_markers.iter().map(|m| m.name.as_str()).collect::<Vec<_>>(), ["first", "second"], "{groups}");
        assert!(tree.items.iter().all(|e| e.markers.is_empty()), "{groups}");
    }
}
#[test]
fn a_master_clip_no_kept_cut_uses_brings_its_markers_to_its_panel_media() {
    let names = |tree: &Document, path: &str| {
        let entry = tree.items.iter().find(|e| e.media_path.as_deref() == Some(path)).unwrap();
        entry.markers.iter().map(|m| (m.start, m.name.clone())).collect::<Vec<_>>()
    };
    // Hand-written: the panel's interview master clip, which no timeline clip uses, holds a marker.
    let xml = subclip_fixture("")
        .replace(
            r#"<VideoClip ObjectID="answer-clip"><Clip><Source ObjectRef="answer-source"/></Clip></VideoClip>"#,
            r#"<VideoClip ObjectID="answer-clip"><Clip><MarkerOwner><Markers ObjectRef="answer-markers"/></MarkerOwner><Source ObjectRef="answer-source"/></Clip></VideoClip>"#,
        )
        .replace(
            "</PremiereData>",
            &format!(
                r#"<Markers ObjectID="answer-markers"><Markers><Marker Index="0"><Second ObjectRef="question"/></Marker></Markers></Markers>{}</PremiereData>"#,
                marker_record("question", "question", TPS)
            ),
        );
    let (tree, report) = read_test(xml.as_bytes()).unwrap();
    assert_eq!(names(&tree, "/media/interview.mov"), [(Tick(TPS), "question".to_string())], "{report:?}");
    assert_eq!(tree.items.iter().map(|e| e.markers.len()).collect::<Vec<_>>(), [1]);
    // The same when the master clip's only cuts are skipped.
    let groups = r#"<TrackGroup><Second ObjectRef="vg"/></TrackGroup><TrackGroup><Second ObjectRef="ag"/></TrackGroup>"#;
    let skipped = marked_av_fixture(groups).replace(&format!("<End>{TPS}</End>"), "<End>0</End>");
    let (tree, report) = read_test(skipped.as_bytes()).unwrap();
    assert!(tree.sequences[0].tracks.iter().all(|t| t.items.is_empty()), "{report:?}");
    assert_eq!(names(&tree, "/media/interview.mov"), [(Tick::ZERO, "first".to_string()), (Tick(TPS / 2), "second".to_string())], "{report:?}");
    // A kept cut brings them instead; its media, which the panel also lists, gets them once.
    let (tree, report) = read_test(marked_av_fixture(groups).as_bytes()).unwrap();
    let carried: usize = tree.sequences[0].tracks.iter().flat_map(|t| &t.items).map(|i| i.media_markers.len()).sum();
    assert_eq!(carried, 2, "{report:?}");
    assert!(tree.items.iter().all(|e| e.markers.is_empty()), "the document records them on the cut only");
}
#[test]
fn project_items_keep_panel_order_and_their_bins() {
    // Hand-written: a second file after the interview in Footage, and a second master clip of
    // the interview's file in a later bin. Both master clips are listed, each in its bin.
    let groups = r#"<TrackGroup><Second ObjectRef="vg"/></TrackGroup>"#;
    let xml = av_fixture(groups)
        .replace(r#"<Item Index="0" ObjectURef="footage"/>"#, r#"<Item Index="0" ObjectURef="footage"/><Item Index="1" ObjectURef="selects"/>"#)
        .replace(r#"<Item Index="0" ObjectURef="clip-item"/>"#, r#"<Item Index="0" ObjectURef="clip-item"/><Item Index="1" ObjectURef="broll-item"/>"#)
        .replace(
            "</PremiereData>",
            r#"<BinProjectItem ObjectUID="selects"><ProjectItem><Name>Selects</Name></ProjectItem><ProjectItemContainer><Items><Item Index="0" ObjectURef="copy-item"/></Items></ProjectItemContainer></BinProjectItem>
<ClipProjectItem ObjectUID="copy-item"><ProjectItem><Name>interview.mov</Name></ProjectItem><MasterClip ObjectURef="copy-master"/></ClipProjectItem>
<MasterClip ObjectUID="copy-master"><Clips><Clip Index="0" ObjectRef="copy-video"/></Clips><Name>Interview</Name></MasterClip>
<VideoClip ObjectID="copy-video"><Clip><Source ObjectRef="vs"/></Clip></VideoClip>
<ClipProjectItem ObjectUID="broll-item"><ProjectItem><Name>broll.mov</Name></ProjectItem><MasterClip ObjectURef="broll-master"/></ClipProjectItem>
<MasterClip ObjectUID="broll-master"><Clips><Clip Index="0" ObjectRef="broll-video"/></Clips><Name>B-roll</Name></MasterClip>
<VideoClip ObjectID="broll-video"><Clip><Source ObjectRef="broll-source"/></Clip></VideoClip>
<VideoMediaSource ObjectID="broll-source"><MediaSource><Media ObjectURef="broll"/></MediaSource></VideoMediaSource>
<Media ObjectUID="broll"><Title>broll.mov</Title><ActualMediaFilePath>/media/broll.mov</ActualMediaFilePath></Media></PremiereData>"#,
        );
    let (tree, report) = read_test(xml.as_bytes()).unwrap();
    let entries: Vec<_> = tree.items.iter().map(|e| (e.name.as_str(), e.bin.map(|b| tree.bins[b].name.as_str()))).collect();
    assert_eq!(entries, [("Interview", Some("Footage")), ("B-roll", Some("Footage")), ("Interview", Some("Selects"))], "{report:?}");
}
#[test]
fn an_item_listed_at_the_root_has_no_bin() {
    // Hand-written: the interview's master clip listed at the root, then a second master clip of
    // the same file in Footage.
    let groups = r#"<TrackGroup><Second ObjectRef="vg"/></TrackGroup>"#;
    let xml = av_fixture(groups)
        .replace(r#"<Item Index="0" ObjectURef="footage"/>"#, r#"<Item Index="0" ObjectURef="clip-item"/><Item Index="1" ObjectURef="footage"/>"#)
        .replace(
            r#"<Item Index="0" ObjectURef="clip-item"/></Items></ProjectItemContainer></BinProjectItem>"#,
            r#"<Item Index="0" ObjectURef="copy-item"/></Items></ProjectItemContainer></BinProjectItem>"#,
        )
        .replace(
            "</PremiereData>",
            r#"<ClipProjectItem ObjectUID="copy-item"><ProjectItem><Name>interview.mov</Name></ProjectItem><MasterClip ObjectURef="copy-master"/></ClipProjectItem>
<MasterClip ObjectUID="copy-master"><Clips><Clip Index="0" ObjectRef="copy-video"/></Clips><Name>Interview</Name></MasterClip>
<VideoClip ObjectID="copy-video"><Clip><Source ObjectRef="vs"/></Clip></VideoClip></PremiereData>"#,
        );
    let (tree, report) = read_test(xml.as_bytes()).unwrap();
    assert_eq!(tree.items.iter().map(|e| e.bin).collect::<Vec<_>>(), [None, Some(0)], "{report:?}");
}
#[test]
fn a_subclip_of_cut_media_is_read_beside_it() {
    // Hand-written: the timeline cuts the first second of the interview, whose panel bin also
    // holds a subclip of it.
    let subclip = |start: i64, end: i64| {
        av_fixture(r#"<TrackGroup><Second ObjectRef="vg"/></TrackGroup>"#)
            .replace(r#"<Item Index="0" ObjectURef="clip-item"/>"#, r#"<Item Index="0" ObjectURef="clip-item"/><Item Index="1" ObjectURef="answer-item"/>"#)
            .replace(
                "</PremiereData>",
                &format!(
                    r#"<ClipProjectItem ObjectUID="answer-item"><ProjectItem><Name>interview.mov</Name></ProjectItem><MasterClip ObjectURef="answer-master"/></ClipProjectItem>
<MasterClip ObjectUID="answer-master"><Clips><Clip Index="0" ObjectRef="answer-clip"/></Clips><Name>Answer</Name></MasterClip>
<VideoClip ObjectID="answer-clip"><Clip><Source ObjectRef="answer-source"/></Clip></VideoClip>
<VideoMediaSource ObjectID="answer-source"><MediaSource><Content><StartBoundary>{start}</StartBoundary><EndBoundary>{end}</EndBoundary></Content><Media ObjectURef="media"/></MediaSource></VideoMediaSource></PremiereData>"#
                ),
            )
    };
    for (start, end) in [(10 * TPS, 20 * TPS), (0, TPS / 2)] {
        let (tree, report) = read_test(subclip(start, end).as_bytes()).unwrap();
        let ranges: Vec<_> = tree.items.iter().map(|e| (e.media_path.as_deref(), e.subclip.as_ref().map(|r| (r.start, r.end)))).collect();
        assert_eq!(ranges, [(Some("/media/interview.mov"), None), (Some("/media/interview.mov"), Some((Tick(start), Tick(end))))], "{report:?}");
        assert_eq!(tree.sequences[0].tracks[0].items[0].media_path.as_deref(), Some("/media/interview.mov"));
    }
}
#[test]
fn speed_reads_stored_ratio_not_frame_grid_durations() {
    let xml = fixture().replace("<PlaybackSpeed>2</PlaybackSpeed>", "<PlaybackSpeed>1</PlaybackSpeed>");
    let (tree, _) = read_test(xml.as_bytes()).unwrap();
    assert_eq!(tree.sequences[0].tracks[0].items[0].speed, 1.0);
    assert_eq!(tree.sequences[0].tracks[0].items[0].start, Tick(0));
    assert_eq!(tree.sequences[0].tracks[0].items[0].end, Tick(3 * TPS));
    assert_eq!(tree.sequences[0].tracks[0].items[0].source_in, Tick(4 * TPS));
    assert_eq!(tree.sequences[0].tracks[0].items[0].source_out, Tick(10 * TPS));
}
/// Damaged copies of every kind of fixture, plain and gzip: truncations and byte edits must give
/// a document or an error, never a panic or a hang.
#[test]
fn hostile_projects_never_panic_or_hang() {
    use craft_testkit::hostile::{HammerConfig, hammer};
    let gzip = |xml: &str| {
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        gz.write_all(xml.as_bytes()).unwrap();
        gz.finish().unwrap()
    };
    let video = r#"<TrackGroup><Second ObjectRef="vg"/></TrackGroup>"#;
    let audio = r#"<TrackGroup><Second ObjectRef="ag"/></TrackGroup>"#;
    // One caption with a small payload: the shared fixture's 1 MiB payload is too long to truncate at every length.
    let caption = repeated_caption_block(1);
    let (open, close) = (caption.find("<FormattedTextData>").unwrap() + "<FormattedTextData>".len(), caption.find("</FormattedTextData>").unwrap());
    let small_caption = format!("{}{}{}", &caption[..open], base64::engine::general_purpose::STANDARD.encode(b"\x04\0\0\0Test"), &caption[close..]);
    let seeds = [
        ("prproj markers", marker_fixture().into_bytes()),
        ("prproj bins", bins_fixture().into_bytes()),
        ("prproj av", marked_av_fixture(&format!("{video}{audio}")).into_bytes()),
        ("prproj generated", generator_fixture(u32::from_be_bytes(*b"BLAK"), "Vídeo negro").into_bytes()),
        ("prproj captions", small_caption.into_bytes()),
        ("prproj gzip", gzip(&marker_fixture())),
    ];
    for (label, seed) in seeds {
        hammer(&HammerConfig::new(label, 2_000), &seed, |data| {
            let _ = read_test(data);
        });
    }
}
