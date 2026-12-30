//! A project saved in an old XML format (around CS6), through `import`.

use craft_prproj::{Level, Report, import};
use craft_timeline::interchange::{BinEntry, ItemKind, MediaRef, ParamValue, TrackItem, Vec2};
use craft_timeline::time::TICKS_PER_SECOND;

use crate::support::*;

/// A linked picture and sound clip and a second picture clip on another track, their media filed
/// in a bin. As old projects store them: tracks keyed by `ObjectID` and listed by `ObjectRef`, and
/// the no-boundary value on media that is not a subclip, and Motion parameters whose `CurrentValue`
/// is not their value, with a keyframe before the source's first frame. Hand-written, placeholder
/// names.
pub fn old_format_xml() -> String {
    let t = TICKS_PER_SECOND;
    let content = |hard: &str| {
        format!(
            "<Content Version=\"8\"><StartBoundary>-101606400000000000</StartBoundary><EndBoundary>-101606400000000000</EndBoundary>{hard}</Content>"
        )
    };
    let (unset, hard) = (content(""), content("<BoundariesAreHard>true</BoundariesAreHard>"));
    format!(
        r#"<PremiereData Version="3"><Project ObjectRef="1"/>
<Project ObjectID="1" Version="25"><RootProjectItem ObjectURef="root"/></Project>
<RootProjectItem ObjectUID="root"><ProjectItemContainer><Items><Item Index="0" ObjectURef="footage"/></Items></ProjectItemContainer></RootProjectItem>
<BinProjectItem ObjectUID="footage"><ProjectItem><Name>Footage</Name></ProjectItem><ProjectItemContainer><Items><Item Index="0" ObjectURef="talk-item"/><Item Index="1" ObjectURef="cutaway-item"/></Items></ProjectItemContainer></BinProjectItem>
<ClipProjectItem ObjectUID="talk-item"><ProjectItem><Name>talk.mov</Name></ProjectItem><MasterClip ObjectURef="talk"/></ClipProjectItem>
<ClipProjectItem ObjectUID="cutaway-item"><ProjectItem><Name>cutaway.mov</Name></ProjectItem><MasterClip ObjectURef="cutaway"/></ClipProjectItem>
<MasterClip ObjectUID="talk"><Clips><Clip Index="0" ObjectRef="2"/><Clip Index="1" ObjectRef="3"/></Clips><Name>talk.mov</Name></MasterClip>
<MasterClip ObjectUID="cutaway"><Clips><Clip Index="0" ObjectRef="4"/></Clips><Name>cutaway.mov</Name></MasterClip>
<VideoClip ObjectID="2"><Clip><Source ObjectRef="5"/></Clip></VideoClip>
<AudioClip ObjectID="3"><Clip><Source ObjectRef="6"/></Clip></AudioClip>
<VideoClip ObjectID="4"><Clip><Source ObjectRef="7"/></Clip></VideoClip>
<VideoMediaSource ObjectID="5"><MediaSource>{unset}<Media ObjectURef="talk-media"/></MediaSource></VideoMediaSource>
<AudioMediaSource ObjectID="6"><MediaSource>{unset}<Media ObjectURef="talk-media"/></MediaSource></AudioMediaSource>
<VideoMediaSource ObjectID="7"><MediaSource>{hard}<Media ObjectURef="cutaway-media"/></MediaSource></VideoMediaSource>
<Media ObjectUID="talk-media"><FilePath>/media/talk.mov</FilePath><Title>talk.mov</Title></Media>
<Media ObjectUID="cutaway-media"><FilePath>/media/cutaway.mov</FilePath><Title>cutaway.mov</Title></Media>
<Sequence ObjectUID="sequence"><Name>Example</Name><TrackGroups><TrackGroup Index="0"><Second ObjectRef="10"/></TrackGroup><TrackGroup Index="1"><Second ObjectRef="11"/></TrackGroup></TrackGroups></Sequence>
<VideoTrackGroup ObjectID="10"><TrackGroup><Tracks><Track Index="0" ObjectRef="12"/><Track Index="1" ObjectRef="13"/></Tracks><FrameRate>10584000000</FrameRate></TrackGroup></VideoTrackGroup>
<AudioTrackGroup ObjectID="11"><TrackGroup><Tracks><Track Index="0" ObjectRef="14"/></Tracks><FrameRate>5292000</FrameRate></TrackGroup></AudioTrackGroup>
<VideoClipTrack ObjectID="12"><ClipTrack><Track><Index>0</Index></Track><ClipItems><TrackItems><TrackItem Index="0" ObjectRef="15"/></TrackItems></ClipItems></ClipTrack></VideoClipTrack>
<VideoClipTrack ObjectID="13"><ClipTrack><Track><Index>1</Index></Track><ClipItems><TrackItems><TrackItem Index="0" ObjectRef="16"/></TrackItems></ClipItems></ClipTrack></VideoClipTrack>
<AudioClipTrack ObjectID="14"><ClipTrack><Track><Index>0</Index></Track><ClipItems><TrackItems><TrackItem Index="0" ObjectRef="17"/></TrackItems></ClipItems></ClipTrack></AudioClipTrack>
<VideoClipTrackItem ObjectID="15"><ClipTrackItem><ComponentOwner><Components ObjectRef="40"/></ComponentOwner><TrackItem><Start>0</Start><End>{four}</End></TrackItem><SubClip ObjectRef="18"/></ClipTrackItem></VideoClipTrackItem>
<VideoClipTrackItem ObjectID="16"><ClipTrackItem><ComponentOwner><Components ObjectRef="50"/></ComponentOwner><TrackItem><Start>{t}</Start><End>{two}</End></TrackItem><SubClip ObjectRef="19"/></ClipTrackItem></VideoClipTrackItem>
<AudioClipTrackItem ObjectID="17"><ClipTrackItem><TrackItem><Start>0</Start><End>{four}</End></TrackItem><SubClip ObjectRef="20"/></ClipTrackItem></AudioClipTrackItem>
<SubClip ObjectID="18"><Name>talk.mov</Name><MasterClip ObjectURef="talk"/><Clip ObjectRef="21"/></SubClip>
<SubClip ObjectID="19"><Name>cutaway.mov</Name><MasterClip ObjectURef="cutaway"/><Clip ObjectRef="22"/></SubClip>
<SubClip ObjectID="20"><Name>talk.mov</Name><MasterClip ObjectURef="talk"/><Clip ObjectRef="23"/></SubClip>
<VideoClip ObjectID="21"><Clip><Source ObjectRef="5"/><InPoint>{t}</InPoint><OutPoint>{five}</OutPoint></Clip></VideoClip>
<VideoClip ObjectID="22"><Clip><Source ObjectRef="7"/><InPoint>0</InPoint><OutPoint>{t}</OutPoint></Clip></VideoClip>
<AudioClip ObjectID="23"><Clip><Source ObjectRef="6"/><InPoint>{t}</InPoint><OutPoint>{five}</OutPoint></Clip></AudioClip>
<Link ObjectID="30"><TrackItemGroup><TrackItems><TrackItem Index="0" ObjectRef="15"/><TrackItem Index="1" ObjectRef="17"/></TrackItems></TrackItemGroup></Link>
<VideoComponentChain ObjectID="40"><ComponentChain><Components><Component Index="0" ObjectRef="41"/></Components></ComponentChain></VideoComponentChain>
<VideoFilterComponent ObjectID="41"><Component><DisplayName>Motion</DisplayName><Params><Param Index="0" ObjectRef="42"/><Param Index="1" ObjectRef="43"/></Params></Component><MatchName>AE.ADBE Motion</MatchName></VideoFilterComponent>
<PointComponentParam ObjectID="42" Version="3"><ParameterID>1</ParameterID><IsTimeVarying>false</IsTimeVarying><CurrentValue>0,0</CurrentValue><StartKeyframe>-91445760000000000,0.25:0.75,0,0</StartKeyframe></PointComponentParam>
<VideoComponentParam ObjectID="43" Version="8"><ParameterID>2</ParameterID><IsTimeVarying>false</IsTimeVarying><CurrentValue>0.</CurrentValue><StartKeyframe>-91445760000000000,60.,0,0</StartKeyframe></VideoComponentParam>
<VideoComponentChain ObjectID="50"><ComponentChain><Components><Component Index="0" ObjectRef="51"/></Components></ComponentChain></VideoComponentChain>
<VideoFilterComponent ObjectID="51"><Component><DisplayName>Motion</DisplayName><Params><Param Index="0" ObjectRef="52"/></Params></Component><MatchName>AE.ADBE Motion</MatchName></VideoFilterComponent>
<PointComponentParam ObjectID="52" Version="3"><ParameterID>1</ParameterID><IsTimeVarying>true</IsTimeVarying><CurrentValue>0,0</CurrentValue><StartKeyframe>-91445760000000000,0.5:0.5,0,0</StartKeyframe><Keyframes>-{t},0.5:0.5,0,0;{t},0.75:0.5,0,0;</Keyframes></PointComponentParam>
</PremiereData>"#,
        two = 2 * t,
        four = 4 * t,
        five = 5 * t,
    )
}

#[test]
fn a_project_saved_in_an_old_format_keeps_its_clips_and_its_media_in_their_bin() {
    let mut report = Report::default();
    let imported = import(old_format_xml().as_bytes(), &options(&TestCatalog), &mut report).unwrap();
    let seq = timeline(&imported, "Example");
    let (talk, cutaway, sound) = (&seq.video_tracks[0].items[0], &seq.video_tracks[1].items[0], &seq.audio_tracks[0].items[0]);
    assert_eq!((talk.start, talk.source_in, talk.duration), (s(0), s(1), s(4)));
    assert_eq!((cutaway.start, cutaway.duration), (s(1), s(1)));
    assert!(talk.link.is_some());
    assert_eq!(talk.link, sound.link);
    assert_eq!(talk.item, sound.item, "one media item for picture and sound");

    // The panel's own items, not media the clips alone would bring in at the root.
    let footage = imported.project.root.children.iter().find_map(|e| match e {
        BinEntry::Bin(bin) if bin.name == "Footage" => Some(bin),
        _ => None,
    });
    let mut filed = Vec::new();
    footage.expect("the bin").all_items(&mut filed);
    assert_eq!(filed, [talk.item, cutaway.item]);
    for (id, file) in [(talk.item, "/media/talk.mov"), (cutaway.item, "/media/cutaway.mov")] {
        let media = imported.project.item(id).map(|i| &i.kind);
        let Some(ItemKind::Media(media)) = media else { panic!("{file}: {media:?}") };
        assert!(matches!(&media.media, MediaRef::File { path } if path == file), "{:?}", media.media);
    }

    let motion = |clip: &TrackItem, key: &str| clip.effect("motion").and_then(|e| e.param(key)).cloned().unwrap();
    let (w, h) = (f64::from(seq.settings.width), f64::from(seq.settings.height));
    assert_eq!(motion(talk, "position").value, ParamValue::Vec2(Vec2::new(w * 0.25, h * 0.75)));
    assert_eq!(motion(talk, "scale").value, ParamValue::Float(60.0), "not its CurrentValue, which would hide the clip");
    let keys: Vec<_> = motion(cutaway, "position").keyframes.iter().map(|k| k.time).collect();
    assert_eq!(keys, [s(-1), s(1)]);
    let warnings: Vec<_> = report.entries.iter().filter(|e| e.level == Level::Warning && !e.message.contains("easing")).collect();
    assert!(warnings.is_empty(), "{warnings:?}");
}
