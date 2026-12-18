//! Hand-written synthetic fixtures. MIT OR Apache-2.0; no private project data.
use super::*;

fn fixture(component: &str, extra: &str) -> String {
    format!(
        r#"<PremiereData>
<Sequence ObjectUID="s"><Name>Example</Name><TrackGroups><TrackGroup><Second ObjectRef="g"/></TrackGroup></TrackGroups></Sequence>
<VideoTrackGroup ObjectID="g"><TrackGroup><FrameRate>10584000000</FrameRate><Tracks><Track ObjectURef="t"/></Tracks></TrackGroup></VideoTrackGroup>
<VideoClipTrack ObjectUID="t"><ClipTrack><Track><Index>0</Index></Track><ClipItems><TrackItems><TrackItem ObjectRef="a"/><TrackItem ObjectRef="b"/></TrackItems></ClipItems><TransitionItems><TrackItems><TrackItem ObjectRef="d"/></TrackItems></TransitionItems></ClipTrack></VideoClipTrack>
<VideoClipTrackItem ObjectID="a"><ClipTrackItem><ComponentOwner><Components ObjectRef="chain"/></ComponentOwner><TrackItem><Start>0</Start><End>{two}</End></TrackItem><SubClip ObjectRef="sa"/><TailTransition ObjectRef="d"/></ClipTrackItem></VideoClipTrackItem>
<VideoClipTrackItem ObjectID="b"><ClipTrackItem><TrackItem><Start>{two}</Start><End>{four}</End></TrackItem><SubClip ObjectRef="sb"/><HeadTransition ObjectRef="d"/></ClipTrackItem></VideoClipTrackItem>
<SubClip ObjectID="sa"><Name>first.mov</Name><Clip ObjectRef="ca"/></SubClip><SubClip ObjectID="sb"><Name>second.mov</Name><Clip ObjectRef="cb"/></SubClip>
<VideoClip ObjectID="ca"><InPoint>0</InPoint><OutPoint>{two}</OutPoint></VideoClip><VideoClip ObjectID="cb"><InPoint>0</InPoint><OutPoint>{two}</OutPoint></VideoClip>
<Media><Title>first.mov</Title><FilePath>first.mov</FilePath></Media><Media><Title>second.mov</Title><FilePath>second.mov</FilePath></Media>
<VideoTransitionTrackItem ObjectID="d"><TransitionTrackItem><TrackItem><Start>{one}</Start><End>{three}</End></TrackItem><DisplayName>Dip to Black</DisplayName></TransitionTrackItem></VideoTransitionTrackItem>
<VideoComponentChain ObjectID="chain"><Components><Component ObjectRef="fx"/></Components></VideoComponentChain>
{component}{extra}</PremiereData>"#,
        one = TICKS_PER_SECOND,
        two = 2 * TICKS_PER_SECOND,
        three = 3 * TICKS_PER_SECOND,
        four = 4 * TICKS_PER_SECOND
    )
}

#[test]
fn transitions_are_not_media_and_shared_references_make_one_real_transition() {
    let (tree, _) = read_test(fixture("", "").as_bytes()).unwrap();
    let items = &tree.sequences[0].tracks[0].items;
    assert_eq!(items.len(), 2);
    let (tail, head) = (&items[0].transitions, &items[1].transitions);
    assert_eq!((tail.len(), head.len()), (1, 1));
    assert!(!tail[0].head && head[0].head);
    // Both sides name the one transition track item.
    assert_eq!(tail[0].object_id, "d");
    assert_eq!(tail[0].object_id, head[0].object_id);
    assert_eq!(tail[0].name, "Dip to Black");
    assert_eq!(tail[0].start, Some(Tick(TICKS_PER_SECOND)));
    assert_eq!(tail[0].duration, Tick(2 * TICKS_PER_SECOND));
}

fn lumetri(saturation: &str) -> String {
    fixture(
        r#"<VideoFilterComponent ObjectID="fx"><MatchName>AE.ADBE Lumetri</MatchName><Component><DisplayName>Localized Color</DisplayName><Params><Param ObjectRef="sat"/><Param ObjectRef="creative"/><Param ObjectRef="exposure"/></Params></Component></VideoFilterComponent>"#,
        &format!(
            r#"<VideoComponentParam ObjectID="sat"><ParameterID>20</ParameterID><Name>Duplicated label</Name><StartKeyframe>-100,{saturation},0,0</StartKeyframe></VideoComponentParam>
<VideoComponentParam ObjectID="creative"><ParameterID>31</ParameterID><Name>Duplicated label</Name><StartKeyframe>-100,115,0,0</StartKeyframe></VideoComponentParam>
<VideoComponentParam ObjectID="exposure"><ParameterID>11</ParameterID><StartKeyframe>-100,0.7,0,0</StartKeyframe></VideoComponentParam>"#
        ),
    )
}

#[test]
fn lumetri_uses_stable_ids_without_requiring_optional_control_type() {
    let (tree, _) = read_test(lumetri("82").as_bytes()).unwrap();
    let c = &tree.sequences[0].tracks[0].items[0];
    let e = c.color.first().expect("color component read");
    assert_eq!(e.params["saturation"].value, Value::Float(82.0));
    assert_eq!(e.params["creative_sat"].value, Value::Float(115.0));
    assert_eq!(e.params["exposure"].value, Value::Float(0.7));
}

#[test]
fn shape_components_create_native_graphics_instead_of_missing_files() {
    let xml = fixture(
        r#"<VideoFilterComponent ObjectID="fx"><MatchName>AE.ADBE Shape</MatchName><Component><DisplayName>Localized Shape</DisplayName></Component></VideoFilterComponent>"#,
        "",
    );
    let (tree, report) = read_test(xml.as_bytes()).unwrap();
    let c = &tree.sequences[0].tracks[0].items[0];
    assert!(c.graphic);
    assert!(c.media_path.is_none());
    assert!(!report.entries.iter().any(|e| e.message.contains("media unresolved")));
}

#[test]
fn hostile_colors_and_keyframe_lists_return_errors_without_panicking() {
    for raw in ["NaN", "inf", "-inf", "1e999", "garbage"] {
        let xml = lumetri(raw);
        let result = std::panic::catch_unwind(|| read_test(xml.as_bytes()));
        assert!(result.is_ok());
        assert!(result.unwrap().is_err());
    }
    for keys in ["-9223372036854775808,1;".to_string(), "9223372036854775808,1;".into(), "1,NaN;".into(), "1,1;1,2;".into(), "1,1;".repeat(10001)] {
        let xml = lumetri("80").replace("<Name>Duplicated label</Name>", &format!("<Keyframes>{keys}</Keyframes>"));
        let result = std::panic::catch_unwind(|| read_test(xml.as_bytes()));
        assert!(result.is_ok());
        assert!(result.unwrap().is_err());
    }
}

#[test]
fn leading_transitions_keep_their_signed_start_and_color_keys_use_source_ticks() {
    let xml = lumetri("80")
        .replace("<Start>254016000000</Start><End>762048000000</End>", "<Start>-254016000000</Start><End>762048000000</End>")
        .replace("<ParameterID>20</ParameterID>", "<ParameterID>20</ParameterID><Keyframes>508032000000,80;254016000000,70;</Keyframes>");
    let (tree, _) = read_test(xml.as_bytes()).unwrap();
    let items = &tree.sequences[0].tracks[0].items;
    // The transition starts before the sequence; cropping it at zero is the app's.
    assert_eq!(items[0].transitions[0].start, Some(Tick(-TICKS_PER_SECOND)));
    assert_eq!(items[0].transitions[0].duration, Tick(4 * TICKS_PER_SECOND));
    let keys = &items[0].color[0].params["saturation"].keyframes;
    assert_eq!(keys.len(), 2);
    assert_eq!(keys[0].time, Tick(TICKS_PER_SECOND));
}

#[test]
fn old_picture_provenance_defaults_remain_readable() {
    let (doc, _) = read_test(lumetri("80").as_bytes()).unwrap();
    let mut json = serde_json::to_value(doc).unwrap();
    for seq in json["sequences"].as_array_mut().unwrap() {
        for track in seq["tracks"].as_array_mut().unwrap() {
            for item in track["items"].as_array_mut().unwrap() {
                item.as_object_mut().unwrap().remove("color");
                item.as_object_mut().unwrap().remove("graphic");
                item.as_object_mut().unwrap().remove("motion_keys");
                for tr in item["transitions"].as_array_mut().unwrap() {
                    for key in ["object_id", "start", "end"] {
                        tr.as_object_mut().unwrap().remove(key);
                    }
                }
            }
        }
    }
    let old: Document = serde_json::from_value(json).unwrap();
    assert!(old.sequences[0].tracks[0].items[0].color.is_empty());
    assert!(!old.sequences[0].tracks[0].items[0].graphic);
}

fn animated_motion(keys: &str) -> String {
    fixture(
        r#"<VideoFilterComponent ObjectID="fx"><MatchName>AE.ADBE Motion</MatchName><Component><Params><Param ObjectRef="position"/><Param ObjectRef="scale"/></Params></Component></VideoFilterComponent>"#,
        &format!(
            r#"<VideoComponentParam ObjectID="position"><ParameterID>1</ParameterID><IsTimeVarying>true</IsTimeVarying><StartKeyframe>-100,0.5:0.5,0,0</StartKeyframe><Keyframes>{keys}</Keyframes></VideoComponentParam>
<VideoComponentParam ObjectID="scale"><ParameterID>2</ParameterID><IsTimeVarying>true</IsTimeVarying><StartKeyframe>-100,100,0,0</StartKeyframe><DiscontinuousInterpolate>true</DiscontinuousInterpolate><Keyframes>0,100;254016000000,50;</Keyframes></VideoComponentParam>"#
        ),
    )
}

#[test]
fn animated_motion_retains_source_times_points_and_hold_segments() {
    let xml = animated_motion("254016000000,0.25:0.75;0,0.5:0.5;").replace("<InPoint>0</InPoint>", "<InPoint>127008000000</InPoint>");
    let (tree, _) = read_test(xml.as_bytes()).unwrap();
    let seq = &tree.sequences[0];
    let clip = &seq.tracks[0].items[0];
    assert_eq!(clip.source_in, Tick(127008000000));
    // Keyframes are sorted by source time, not stored order.
    let position = &clip.motion_keys["Position"];
    assert_eq!(position.keyframes[0].time, Tick::ZERO);
    assert_eq!(position.keyframes[1].time, Tick(254016000000));
    assert_eq!(position.keyframes[1].value, Value::Point { x: 0.25, y: 0.75 });
    assert!(!position.keyframes[1].hold);
    let pixels = position.clone().in_pixels(seq.width, seq.height);
    assert_eq!(pixels.keyframes[1].value, Value::Point { x: f64::from(seq.width) * 0.25, y: f64::from(seq.height) * 0.75 });
    let scale = &clip.motion_keys["Scale"];
    assert!(scale.keyframes.iter().all(|k| k.hold));
    assert_eq!(scale.keyframes.iter().map(|k| k.value).collect::<Vec<_>>(), [Value::Float(100.0), Value::Float(50.0)]);
}

#[test]
fn malformed_motion_keys_return_errors_without_panicking() {
    for keys in [
        "0,NaN:0;".to_string(),
        "0,0:inf;".into(),
        "-9223372036854775808,0:0;".into(),
        "9223372036854775808,0:0;".into(),
        "0,0:0;0,1:1;".into(),
        "0,0:0;".repeat(10001),
    ] {
        let xml = animated_motion(&keys);
        let result = std::panic::catch_unwind(|| read_test(xml.as_bytes()));
        assert!(result.is_ok());
        assert!(result.unwrap().is_err());
    }
}

#[test]
fn plugin_blur_is_identified_and_not_silently_substituted() {
    let xml = fixture(
        r#"<VideoFilterComponent ObjectID="fx"><MatchName>AE.Impact_Blur_FX</MatchName><Component><DisplayName>Gaussian Blur</DisplayName></Component></VideoFilterComponent>"#,
        "",
    );
    let (tree, report) = read_test(xml.as_bytes()).unwrap();
    let clip = &tree.sequences[0].tracks[0].items[0];
    assert!(clip.color.is_empty() && clip.motion_keys.is_empty() && clip.audio.is_empty());
    assert_eq!(clip.effects, ["Gaussian Blur"]);
    assert!(report.entries.iter().any(|e| e.message.contains("AE.Impact_Blur_FX") && e.message.contains("Gaussian Blur")));
}

#[test]
fn a_color_component_no_imported_clip_reaches_is_reported_not_dropped_silently() {
    let unattached = "not on an imported timeline clip";
    let clips = |p: &Document| p.sequences[0].tracks[0].items.clone();
    let (p, report) = read_test(lumetri("80").as_bytes()).unwrap();
    assert!(clips(&p).iter().any(|c| !c.color.is_empty()), "the attached grade is read");
    assert!(!report.mentions(unattached), "{report:?}");
    // The same component, no longer in any clip's chain; then also indexed only by ObjectUID.
    let detached = lumetri("80").replace(r#"<Component ObjectRef="fx"/>"#, "");
    let uid_only = detached.replace(r#"<VideoFilterComponent ObjectID="fx">"#, r#"<VideoFilterComponent ObjectUID="fx">"#);
    for xml in [detached, uid_only] {
        let (p, report) = read_test(xml.as_bytes()).unwrap();
        let kept = clips(&p);
        assert!(!kept.is_empty() && kept.iter().all(|c| c.color.is_empty()));
        assert_eq!(report.entries.iter().filter(|e| e.message.contains(unattached)).count(), 1, "{report:?}");
    }
    // Still in the chain, but of a reverse-speed clip the import skips: the grade is lost.
    let skipped = lumetri("80").replace(r#"<VideoClip ObjectID="ca">"#, r#"<VideoClip ObjectID="ca"><PlaybackSpeed>-1</PlaybackSpeed>"#);
    let (p, report) = read_test(skipped.as_bytes()).unwrap();
    assert_eq!(clips(&p).len(), 1, "{report:?}");
    assert!(report.mentions("clip skipped"), "{report:?}");
    assert_eq!(report.entries.iter().filter(|e| e.message.contains(unattached)).count(), 1, "{report:?}");
}

/// A clip with one video effect: its match name, what else its component holds, and its parameters as
/// `(id, elements)`.
fn with_effect(match_name: &str, extra: &str, params: &[(u32, &str)]) -> String {
    let refs: String = params.iter().map(|(id, _)| format!(r#"<Param ObjectRef="p{id}"/>"#)).collect();
    let values: String = params
        .iter()
        .map(|(id, body)| format!(r#"<VideoComponentParam ObjectID="p{id}"><ParameterID>{id}</ParameterID>{body}</VideoComponentParam>"#))
        .collect();
    fixture(
        &format!(
            r#"<VideoFilterComponent ObjectID="fx"><MatchName>{match_name}</MatchName><Component><DisplayName>Localised</DisplayName>{extra}<Params>{refs}</Params></Component></VideoFilterComponent>"#
        ),
        &values,
    )
}

fn video_effects(xml: &str) -> (Vec<EffectComponent>, Report) {
    let (doc, report) = read_test(xml.as_bytes()).unwrap();
    (doc.sequences[0].tracks[0].items[0].video_effects.clone(), report)
}

#[test]
fn standard_effects_are_read_by_id_with_their_units() {
    let xml = with_effect(
        "AE.ADBE Drop Shadow",
        "<Bypass>true</Bypass>",
        &[
            (1, "<StartKeyframe>-100,280375465082880,0,0</StartKeyframe>"),
            (2, "<StartKeyframe>-100,255.,0,0</StartKeyframe>"),
            (3, "<StartKeyframe>-100,-450.,0,0</StartKeyframe>"),
            (6, "<StartKeyframe>-100,true,0,0</StartKeyframe>"),
            (99, "<StartKeyframe>-100,1.,0,0</StartKeyframe>"),
        ],
    );
    let (effects, report) = video_effects(&xml);
    assert_eq!((effects.len(), effects[0].effect.as_str(), effects[0].enabled), (1, "drop_shadow", false));
    let value = |key: &str| effects[0].params[key].value;
    // 0xff00 in the red channel only.
    assert_eq!(value("color"), Value::Color([1.0, 0.0, 0.0, 1.0]));
    assert_eq!((value("opacity"), value("direction"), value("only")), (Value::Float(100.0), Value::Float(-450.0), Value::Bool(true)));
    assert_eq!(effects[0].params.len(), 4, "a control the reader does not know is left out");
    assert!(!report.mentions("Localised"), "a read effect is not counted as unsupported: {report:?}");
}

#[test]
fn an_animated_blur_keeps_its_source_times() {
    let keys = "<IsTimeVarying>true</IsTimeVarying><StartKeyframe>-100,0.,0,0</StartKeyframe><Keyframes>254016000000,60.,0;0,0.,0;</Keyframes>";
    let (effects, _) = video_effects(&with_effect("AE.ADBE Gaussian Blur 2", "", &[(1, keys), (2, "<StartKeyframe>-100,2,0,0</StartKeyframe>")]));
    let keys: Vec<_> = effects[0].params["blurriness"].keyframes.iter().map(|k| (k.time.0, k.value)).collect();
    assert_eq!(keys, [(0, Value::Float(0.0)), (TICKS_PER_SECOND, Value::Float(60.0))]);
    assert_eq!(effects[0].params["dimensions"].value, Value::Float(2.0));
}

#[test]
fn an_effect_with_a_mask_is_reported_not_applied_to_the_whole_picture() {
    let blur = |extra: &str| with_effect("AE.ADBE Gaussian Blur 2", extra, &[(1, "<StartKeyframe>-100,60.,0,0</StartKeyframe>")]);
    assert_eq!(video_effects(&blur("")).0.len(), 1);
    let masked = blur(r#"<SubComponents><SubComponent ObjectRef="mask"/></SubComponents>"#)
        .replace("</PremiereData>", r#"<VideoFilterComponent ObjectID="mask"><Component/></VideoFilterComponent></PremiereData>"#);
    let (effects, report) = video_effects(&masked);
    assert!(effects.is_empty());
    assert!(report.mentions("has a mask or another part"), "{report:?}");
}

#[test]
fn unusable_effect_values_keep_the_default_and_the_project() {
    for (id, raw) in [(1, "NaN"), (1, "-1"), (1, "1e9"), (1, "x"), (2, "3"), (2, "0.5"), (3, "maybe")] {
        let (effects, report) =
            video_effects(&with_effect("AE.ADBE Gaussian Blur 2", "", &[(id, &format!("<StartKeyframe>-100,{raw},0,0</StartKeyframe>"))]));
        assert!(effects[0].params.is_empty(), "{id}: {raw}");
        assert!(report.mentions("unusable value"), "{id}: {raw}");
    }
    for keys in
        ["9223372036854775808,1;".to_string(), "1,NaN;".into(), "1;".into(), "1,1;1,2;".into(), (0..=10_000).map(|t| format!("{t},1;")).collect()]
    {
        let p = format!("<IsTimeVarying>true</IsTimeVarying><StartKeyframe>-100,7.,0,0</StartKeyframe><Keyframes>{keys}</Keyframes>");
        let (effects, report) = video_effects(&with_effect("AE.ADBE Gaussian Blur 2", "", &[(1, &p)]));
        assert_eq!(effects[0].params["blurriness"], Param::new(Value::Float(7.0)));
        assert!(report.mentions("unusable keyframes"));
    }
}

#[test]
fn warp_stabilizer_settings_are_read_without_an_analysis() {
    let stab = with_effect(
        "AE.ADBE SubspaceStabilizer",
        "",
        &[
            (12, "<StartKeyframe>-100,false,0,0</StartKeyframe>"),
            (20, "<CurrentValue>2</CurrentValue><StartKeyframe>-100,2.,0,0</StartKeyframe>"),
            (28, "<StartKeyframe>-100,3,0,0</StartKeyframe>"),
            (22, "<StartKeyframe>-100,2,0,0</StartKeyframe>"),
            (4, "<StartKeyframe>-100,150.,0,0</StartKeyframe>"),
            (302, "<StartKeyframe>-100,1208.,0,0</StartKeyframe>"),
        ],
    );
    let (effects, report) = video_effects(&stab);
    assert_eq!(effects[0].effect, "warp_stabilizer", "{report:?}");
    let value = |key: &str| effects[0].params[key].value;
    assert_eq!(
        (value("smoothness"), value("method"), value("framing"), value("max_scale")),
        (Value::Float(2.0), Value::Float(3.0), Value::Float(2.0), Value::Float(150.0))
    );
    assert!(!effects[0].params.contains_key("stabilize"), "the analysis is FilmCraft's own");
}
