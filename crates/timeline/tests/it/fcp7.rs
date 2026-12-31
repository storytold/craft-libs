//! Final Cut Pro 7 XML (xmeml): a hand-written Premiere-style document (written from the public
//! xmeml element descriptions) and export → import round trips.

use super::support;

use craft_timeline::interchange::{
    BinEntry, ClipId, Generator, ItemId, ItemKind, Keyframe, Label, Marker, MarkerId, MarkerKind, MediaRef, Param, ParamValue, Project, Sequence,
    TrackKind, TransitionAlign,
};
use craft_timeline::{ExportOptions, Format, Imported, Report, detect_text};
use craft_timeline::{FrameRate, Tick};
use craft_ui::testing::trial;
use proptest::prelude::*;
#[allow(clippy::wildcard_imports, reason = "tests use most of the module under test and its helpers")]
use support::*;

const RATE: &str = "<rate><timebase>24</timebase><ntsc>TRUE</ntsc></rate>";

fn premiere_style_doc() -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE xmeml>
<xmeml version="4">
  <project>
    <name>Lighthouse</name>
    <children>
      <bin>
        <name>Footage</name>
        <children>
          <clip id="masterclip-1">
            <name>tower.mov</name>
            <duration>2400</duration>
            {RATE}
            <labels><label2>Mango</label2></labels>
            <media><video><track><clipitem id="clipitem-m1"><name>tower.mov</name>
              <file id="file-1">
                <name>tower.mov</name>
                <pathurl>file://localhost/Volumes/Shoot/tower%20wide.mov</pathurl>
                {RATE}
                <duration>2400</duration>
                <timecode>{RATE}<string>01:00:00:00</string><frame>86400</frame><displayformat>NDF</displayformat></timecode>
                <media>
                  <video><samplecharacteristics>{RATE}<width>3840</width><height>2160</height></samplecharacteristics></video>
                  <audio><samplecharacteristics><depth>24</depth><samplerate>48000</samplerate></samplecharacteristics><channelcount>2</channelcount></audio>
                </media>
              </file>
            </clipitem></track></video></media>
          </clip>
        </children>
      </bin>
      <sequence id="sequence-1">
        <name>Main Edit</name>
        <duration>130</duration>
        {RATE}
        <timecode>{RATE}<string>01:00:00:00</string><frame>86400</frame><displayformat>NDF</displayformat></timecode>
        <media>
          <video>
            <format><samplecharacteristics>{RATE}<width>1920</width><height>1080</height><pixelaspectratio>square</pixelaspectratio></samplecharacteristics></format>
            <track>
              <clipitem id="clipitem-1">
                <masterclipid>masterclip-1</masterclipid>
                <name>tower.mov</name>
                <enabled>TRUE</enabled>
                {RATE}
                <start>0</start><end>-1</end><in>0</in><out>48</out>
                <file id="file-1"/>
                <link><linkclipref>clipitem-1</linkclipref><mediatype>video</mediatype><trackindex>1</trackindex><clipindex>1</clipindex></link>
                <link><linkclipref>clipitem-3</linkclipref><mediatype>audio</mediatype><trackindex>1</trackindex><clipindex>1</clipindex></link>
                <labels><label2>Cerulean</label2></labels>
              </clipitem>
              <transitionitem>
                {RATE}
                <start>36</start><end>60</end><alignment>center</alignment>
                <effect><name>Cross Dissolve</name><effectid>Cross Dissolve</effectid><effectcategory>Dissolve</effectcategory><effecttype>transition</effecttype><mediatype>video</mediatype></effect>
              </transitionitem>
              <clipitem id="clipitem-2">
                <name>waves</name>
                {RATE}
                <start>-1</start><end>120</end><in>100</in><out>172</out>
                <file id="file-2">
                  <name>waves.mov</name>
                  <pathurl>media/waves.mov</pathurl>
                  {RATE}
                  <duration>1000</duration>
                  <media><video><samplecharacteristics><width>1920</width><height>1080</height></samplecharacteristics></video></media>
                </file>
                <filter><effect>
                  <name>Basic Motion</name><effectid>basic</effectid><effectcategory>motion</effectcategory><effecttype>motion</effecttype><mediatype>video</mediatype>
                  <parameter><parameterid>scale</parameterid><name>Scale</name><valuemin>0</valuemin><valuemax>1000</valuemax><value>100</value>
                    <keyframe><when>100</when><value>100</value></keyframe>
                    <keyframe><when>160</when><value>150</value></keyframe>
                  </parameter>
                  <parameter><parameterid>rotation</parameterid><name>Rotation</name><value>-12.5</value></parameter>
                  <parameter><parameterid>center</parameterid><name>Center</name><value><horiz>0.25</horiz><vert>-0.1</vert></value></parameter>
                </effect></filter>
                <filter><effect>
                  <name>Opacity</name><effectid>opacity</effectid><effectcategory>motion</effectcategory><effecttype>motion</effecttype><mediatype>video</mediatype>
                  <parameter><parameterid>opacity</parameterid><name>opacity</name><valuemin>0</valuemin><valuemax>100</valuemax><value>50</value></parameter>
                </effect></filter>
                <filter><effect>
                  <name>Gaussian Blur</name><effectid>GaussianBlur</effectid><effecttype>filter</effecttype><mediatype>video</mediatype>
                </effect></filter>
                <filter><effect>
                  <name>Mystery Glow Pro</name><effectid>mystery</effectid><effecttype>filter</effecttype><mediatype>video</mediatype>
                </effect></filter>
                <marker><name>wave peak</name><comment>use this</comment><in>130</in><out>-1</out></marker>
              </clipitem>
            </track>
            <track>
              <clipitem id="clipitem-4">
                <name>Titles Nest</name>
                {RATE}
                <start>24</start><end>72</end><in>0</in><out>48</out>
                <sequence id="sequence-2"/>
              </clipitem>
              <generatoritem id="clipitem-7">
                <name>Red Matte</name>
                {RATE}
                <start>100</start><end>130</end><in>0</in><out>30</out>
                <effect><name>Color</name><effectid>Color</effectid><effectcategory>Matte</effectcategory><effecttype>generator</effecttype><mediatype>video</mediatype>
                  <parameter><parameterid>fillcolor</parameterid><name>Color</name><value><alpha>255</alpha><red>255</red><green>0</green><blue>0</blue></value></parameter>
                </effect>
              </generatoritem>
              <enabled>TRUE</enabled>
              <locked>TRUE</locked>
            </track>
          </video>
          <audio>
            <track>
              <clipitem id="clipitem-3">
                <name>tower.mov</name>
                {RATE}
                <start>0</start><end>48</end><in>0</in><out>48</out>
                <file id="file-1"/>
                <sourcetrack><mediatype>audio</mediatype><trackindex>1</trackindex></sourcetrack>
                <filter><effect>
                  <name>Audio Levels</name><effectid>audiolevels</effectid><effectcategory>audiolevels</effectcategory><effecttype>audiolevels</effecttype><mediatype>audio</mediatype>
                  <parameter><parameterid>level</parameterid><name>Level</name><valuemin>0</valuemin><valuemax>3.98109</valuemax><value>0.5</value>
                    <keyframe><when>0</when><value>1</value></keyframe>
                    <keyframe><when>24</when><value>0.5</value></keyframe>
                  </parameter>
                </effect></filter>
                <link><linkclipref>clipitem-1</linkclipref><mediatype>video</mediatype></link>
                <link><linkclipref>clipitem-3</linkclipref><mediatype>audio</mediatype></link>
              </clipitem>
            </track>
            <track>
              <clipitem id="clipitem-5">
                <name>music.wav</name>
                <enabled>FALSE</enabled>
                {RATE}
                <start>0</start><end>120</end><in>0</in><out>120</out>
                <file id="file-3"><name>music.wav</name><pathurl>file:///Volumes/Audio/music.wav</pathurl>
                  <media><audio><samplecharacteristics><samplerate>44100</samplerate></samplecharacteristics><channelcount>2</channelcount></audio></media>
                </file>
              </clipitem>
            </track>
          </audio>
        </media>
        <marker><name>Check sky</name><comment></comment><in>30</in><out>-1</out></marker>
      </sequence>
      <sequence id="sequence-2">
        <name>Titles Nest</name>
        {RATE}
        <media>
          <video>
            <track>
              <clipitem id="clipitem-6">
                <name>waves fast</name>
                {RATE}
                <start>0</start><end>48</end><in>0</in><out>96</out>
                <file id="file-2"/>
                <filter><effect><name>Time Remap</name><effectid>timeremap</effectid><effectcategory>motion</effectcategory><effecttype>motion</effecttype><mediatype>video</mediatype>
                  <parameter><parameterid>speed</parameterid><name>speed</name><value>200</value></parameter>
                  <parameter><parameterid>reverse</parameterid><name>reverse</name><value>FALSE</value></parameter>
                </effect></filter>
              </clipitem>
            </track>
          </video>
        </media>
      </sequence>
    </children>
  </project>
</xmeml>
"#
    )
}

/// Dolby files with no media characteristics import as audio, as other audio extensions do.
#[trial]
fn dolby_files_without_media_characteristics_import_as_audio() {
    for ext in ["ac3", "eac3", "ec3", "AC3", "EC3"] {
        let xml = format!(
            r#"<xmeml version="4"><project><name>P</name><children>
          <clip><name>Audio</name><file id="f"><name>Audio</name>
            <pathurl>file:///Media/test.{ext}</pathurl><duration>24</duration>
          </file></clip>
        </children></project></xmeml>"#
        );
        let (imported, _) = import(xml.as_bytes(), Format::Fcp7Xml, None).unwrap();
        let media: Vec<_> = imported.project.items.values().filter_map(|item| item.as_media()).collect();
        assert_eq!(media.len(), 1, "{ext}: imported media");
        assert!(media[0].info.video.is_none() && media[0].info.has_audio(), "{ext}: audio-only fallback");
    }
}

#[trial]
fn golden_premiere_style_nested_and_transitions() {
    let doc = premiere_style_doc();
    assert_eq!(detect_text(doc.as_bytes(), Some("xml")), Some(Format::Fcp7Xml));
    let (imp, rep) = fcp7_import(&doc, Some("/proj"));
    let p = &imp.project;
    assert_eq!(p.name, "Lighthouse");
    assert_eq!(imp.sequences.len(), 2);
    let main = imp.sequences.iter().copied().find(|s| p.item(*s).unwrap().name == "Main Edit").unwrap();
    let nest = imp.sequences.iter().copied().find(|s| p.item(*s).unwrap().name == "Titles Nest").unwrap();
    let s = p.sequence(main).unwrap();
    let r = FrameRate::FPS_23_976;
    assert_eq!(s.settings.frame_rate, r);
    assert_eq!(s.start_timecode, 86_400);

    assert_master_clip(p, r);
    assert_main_video_and_effects(p, s, r, &rep);
    assert_nested_and_audio(p, s, r, nest);
}

fn assert_master_clip(p: &Project, r: FrameRate) {
    // Master clip in the Footage bin, with its file characteristics.
    let tower = p.items.values().find(|i| i.name == "tower.mov").unwrap();
    let tm = tower.as_media().unwrap();
    assert_eq!(tm.media, MediaRef::File { path: "/Volumes/Shoot/tower wide.mov".into() });
    assert_eq!(tm.info.video.as_ref().unwrap().width, 3840);
    assert_eq!(tm.info.start_timecode, Some(86_400));
    assert_eq!(tm.info.duration, r.tick_of(2400));
    assert_eq!(tower.label, Label::Mango);
    let bin = p.root.children.iter().find_map(|c| if let BinEntry::Bin(b) = c { Some(b) } else { None }).unwrap();
    assert_eq!(bin.name, "Footage");
    assert_eq!(p.root.parent_of(tower.id), Some(bin.id));
}

fn assert_main_video_and_effects(p: &Project, s: &Sequence, r: FrameRate, rep: &Report) {
    // V1: -1 start/end resolved from the centred dissolve (36-60: cut at 48); the second clip's
    // `in` 100 is its source at the dissolve's start, so at the cut it is 112 (filmcraft#1687).
    let v1 = &s.video_tracks[0];
    assert_eq!(v1.items.len(), 2);
    let (c1, c2) = (&v1.items[0], &v1.items[1]);
    assert_eq!((c1.start, c1.duration), (r.tick_of(0), r.tick_of(48)));
    assert_eq!((c2.start, c2.duration, c2.source_in), (r.tick_of(48), r.tick_of(72), r.tick_of(112)));
    assert_eq!(c1.label, Label::Cerulean);
    assert_eq!(media_key(p, c2.item), "/proj/media/waves.mov");
    let t = &v1.transitions[0];
    assert_eq!((t.start, t.duration, t.from, t.to, t.align), (r.tick_of(36), r.tick_of(24), Some(c1.id), Some(c2.id), TransitionAlign::CenterAtCut));
    assert_eq!(t.effect.effect, "cross_dissolve");
    // Motion / opacity / generic effect by name.
    let scale = c2.effect("motion").unwrap().param("scale").unwrap();
    assert_eq!(scale.keyframes.len(), 2);
    assert_eq!(scale.keyframes[1].time, r.tick_of(160));
    assert_eq!(scale.keyframes[1].value, ParamValue::Float(150.0));
    assert_eq!(c2.effect("motion").unwrap().param("rotation").unwrap().value, ParamValue::Float(-12.5));
    let pos = c2.effect("motion").unwrap().param("position").unwrap().value.as_vec2().unwrap();
    assert!((pos.x - (960.0 + 480.0)).abs() < 1e-9 && (pos.y - (540.0 - 108.0)).abs() < 1e-9, "{pos:?}");
    assert_eq!(c2.effect("opacity").unwrap().param("opacity").unwrap().value, ParamValue::Float(50.0));
    assert!(c2.effect("gaussian_blur").is_some());
    assert!(rep.mentions("Mystery Glow Pro"), "{rep}");
    assert_eq!(c2.markers.len(), 1);
    assert_eq!((c2.markers[0].name.as_str(), c2.markers[0].start), ("wave peak", r.tick_of(130)));
}

fn assert_nested_and_audio(p: &Project, s: &Sequence, r: FrameRate, nest: ItemId) {
    // V2: nested sequence clip, colour matte generator, locked track.
    let v2 = &s.video_tracks[1];
    assert!(v2.locked);
    assert_eq!(v2.items[0].item, nest);
    assert!(matches!(p.item(v2.items[0].item).unwrap().kind, ItemKind::Sequence(_)));
    let g = p.item(v2.items[1].item).unwrap().as_media().unwrap();
    assert_eq!(g.media, MediaRef::Generator(Generator::ColorMatte { color: [1.0, 0.0, 0.0, 1.0] }));
    let ns = p.sequence(nest).unwrap();
    assert_eq!(ns.video_tracks[0].items[0].speed, 2.0);
    assert_eq!(ns.video_tracks[0].items[0].item, s.video_tracks[0].items[1].item, "file-2 reference shared across sequences");

    // Audio: levels as dB with keyframes, link to the video clip, disabled music.
    let a1 = &s.audio_tracks[0].items[0];
    let lvl = a1.effect("volume").unwrap().param("level").unwrap();
    assert!((lvl.keyframes[1].value.as_f64().unwrap() + 6.0206).abs() < 1e-3);
    assert_eq!(lvl.keyframes[0].value, ParamValue::Float(0.0));
    assert!(a1.link.is_some());
    assert_eq!(a1.link, s.video_tracks[0].items[0].link);
    let music = &s.audio_tracks[1].items[0];
    assert!(!music.enabled);
    assert!(p.item(music.item).unwrap().as_media().unwrap().info.video.is_none());
    assert_eq!(s.markers[0].name, "Check sky");
    assert_eq!(s.markers[0].start, r.tick_of(30));
}

fn rich_project() -> (Project, ItemId) {
    let r = FrameRate::FPS_29_97;
    let mut p = Project::new("P");
    let a = media(&mut p, "/m/a b.mov", true, true, r);
    let b = media(&mut p, "/m/b.mov", true, true, r);
    let m = media(&mut p, "/m/music.wav", false, true, r);
    let nest = sequence(&mut p, "Nested", r, true);
    clip(&mut p, nest, TrackKind::Video, 0, b, 0..90, 30);
    let s = sequence(&mut p, "Main", r, true);
    p.sequence_mut(s).unwrap().start_timecode = 107_892;
    let v1 = clip(&mut p, s, TrackKind::Video, 0, a, 0..60, 10);
    let a1 = clip(&mut p, s, TrackKind::Audio, 0, a, 0..60, 10);
    link(&mut p, s, &[v1, a1]);
    let v2 = clip(&mut p, s, TrackKind::Video, 0, b, 60..60 + (45), 300);
    transition(&mut p, s, (TrackKind::Video, 0), "dip_to_black", (Some(v1), Some(v2)), 50..50 + (20), TransitionAlign::CenterAtCut);
    transition(&mut p, s, (TrackKind::Video, 0), "cross_dissolve", (Some(v2), None), 90..90 + (15), TransitionAlign::EndAtCut);
    let n = clip(&mut p, s, TrackKind::Video, 1, nest, 20..20 + (40), 0);
    let mm = clip(&mut p, s, TrackKind::Audio, 1, m, 0..105, 0);
    transition(&mut p, s, (TrackKind::Audio, 1), "constant_power", (None, Some(mm)), 0..10, TransitionAlign::StartAtCut);
    {
        let q = p.sequence_mut(s).unwrap();
        let (_, it) = q.find_item_mut(v2).unwrap();
        it.speed = 1.5;
        it.label = Label::Rose;
        let mut sc = Param::new(ParamValue::Float(100.0));
        sc.keyframes.push(Keyframe::new(r.tick_of(300), ParamValue::Float(100.0)));
        sc.keyframes.push(Keyframe::new(r.tick_of(330), ParamValue::Float(80.0)));
        it.effect_mut("motion").unwrap().params.insert("scale".into(), sc);
        it.effect_mut("opacity").unwrap().params.insert("opacity".into(), Param::new(ParamValue::Float(75.0)));
        it.effects.push(instance("gaussian_blur"));
        it.markers.push(Marker {
            url: String::new(),
            author: String::new(),
            ext: None,
            id: MarkerId(900),
            start: r.tick_of(310),
            duration: r.tick_of(5),
            name: "hit".into(),
            comment: "c".into(),
            kind: MarkerKind::Comment,
            color: Label::Yellow,
        });
        let (_, ni) = q.find_item_mut(n).unwrap();
        ni.enabled = false;
        ni.reverse = true;
        let (_, ai) = q.find_item_mut(a1).unwrap();
        ai.effect_mut("volume").unwrap().params.insert("level".into(), Param::new(ParamValue::Float(-6.0)));
        q.markers.push(Marker {
            url: String::new(),
            author: String::new(),
            ext: None,
            id: MarkerId(901),
            start: r.tick_of(12),
            duration: Tick::ZERO,
            name: "seq m".into(),
            comment: String::new(),
            kind: MarkerKind::Comment,
            color: Label::Blue,
        });
        q.video_tracks[1].locked = true;
    }
    (p, s)
}

#[trial]
fn rich_roundtrip() {
    let (p, s) = rich_project();
    let (imp, text, rep) = fcp7_roundtrip(&p, s, &xopts());
    assert!(text.starts_with("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE xmeml>\n<xmeml version=\"4\">"));
    assert!(text.contains("<pathurl>file://localhost/m/a%20b.mov</pathurl>"), "{text}");
    assert!(!rep.has_warnings(), "{rep}");
    let si = only_seq(&imp);
    let q = &imp.project;
    for kind in [TrackKind::Video, TrackKind::Audio] {
        assert_eq!(structure(q, si, kind), structure(&p, s, kind), "{text}");
    }
    assert_eq!(links(q, si), links(&p, s));
    let qs = q.sequence(si).unwrap();
    let ps = p.sequence(s).unwrap();
    assert_eq!(qs.start_timecode, ps.start_timecode);
    assert!(qs.settings.drop_frame);
    assert_eq!(
        qs.markers.iter().map(|m| (&m.name, m.start, m.color)).collect::<Vec<_>>(),
        ps.markers.iter().map(|m| (&m.name, m.start, m.color)).collect::<Vec<_>>()
    );
    assert!(qs.video_tracks[1].locked);
    let v2 = &qs.video_tracks[0].items[1];
    let pv2 = &ps.video_tracks[0].items[1];
    assert_eq!(v2.label, Label::Rose);
    assert_eq!(v2.effect("motion").unwrap().param("scale"), pv2.effect("motion").unwrap().param("scale"));
    assert_eq!(v2.effect("opacity").unwrap().param("opacity").unwrap().value, ParamValue::Float(75.0));
    assert!(v2.effect("gaussian_blur").is_some());
    assert_eq!(
        v2.markers.iter().map(|m| (&m.name, m.start, m.duration)).collect::<Vec<_>>(),
        pv2.markers.iter().map(|m| (&m.name, m.start, m.duration)).collect::<Vec<_>>()
    );
    let lvl = qs.audio_tracks[0].items[0].effect("volume").unwrap().param("level").unwrap().value.as_f64().unwrap();
    assert!((lvl + 6.0).abs() < 1e-9);
    // nested sequence survived as a sequence item with its own clip
    let nested = qs.video_tracks[1].items[0].item;
    assert_eq!(q.item(nested).unwrap().name, "Nested");
    assert_eq!(q.sequence(nested).unwrap().video_tracks[0].items[0].source_in, FrameRate::FPS_29_97.tick_of(30));
    // Re-export is stable.
    let (again, _) = fcp7_export(q, si, &xopts());
    let (imp2, _) = fcp7_import(&again, None);
    assert_eq!(structure(&imp2.project, imp2.sequences[0], TrackKind::Video), structure(&p, s, TrackKind::Video));
}

/// filmcraft#1868: a filter is written by the catalog's stable name, which other applications read back.
#[trial]
fn grading_keeps_its_interchange_name() {
    let (mut p, s) = rich_project();
    let first = p.sequence(s).unwrap().video_tracks[0].items[0].id;
    let (_, it) = p.sequence_mut(s).unwrap().find_item_mut(first).unwrap();
    it.effects.push(instance("lumetri"));
    let (fcp7, _) = fcp7_export(&p, s, &xopts());
    assert!(fcp7.contains("<name>Lumetri Color</name>"), "{fcp7}");
    assert!(fcp7.contains("<effectcategory>Color Correction</effectcategory>"), "{fcp7}");
    let (fcpxml, _) = export(&p, s, Format::Fcpxml, &xopts()).unwrap();
    let fcpxml = String::from_utf8(fcpxml).unwrap();
    assert!(fcpxml.contains("name=\"Lumetri Color\""), "{fcpxml}");
    assert!(fcpxml.contains("uid=\"testapp.lumetri\""), "{fcpxml}");
}

#[trial]
fn version_5_and_generators() {
    let (mut p, s) = rich_project();
    let g = generator(&mut p, "Bars", Generator::BarsAndTone);
    let k = generator(&mut p, "Black", Generator::BlackVideo);
    clip(&mut p, s, TrackKind::Video, 2, g, 0..30, 0);
    clip(&mut p, s, TrackKind::Video, 2, k, 30..30 + (30), 0);
    let o = ExportOptions { xmeml_version: 5, ..xopts() };
    let (imp, text, _) = fcp7_roundtrip(&p, s, &o);
    assert!(text.contains("<xmeml version=\"5\">"));
    assert!(text.contains("<effectid>slug</effectid>"));
    let si = only_seq(&imp);
    assert_eq!(structure(&imp.project, si, TrackKind::Video), structure(&p, s, TrackKind::Video));
}

// ---------------------------------------------------------------------------------------------
// Property round trip over multi-track timelines with transitions, speed, links, enable flags.
// ---------------------------------------------------------------------------------------------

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
}

fn gen_clip() -> impl Strategy<Value = G> {
    (0usize..3, 0i64..3, 20i64..150, 0usize..3, 0i64..2000, 0u8..5, prop::bool::weighted(0.9), 0u8..6, 1i64..9, any::<bool>()).prop_map(
        |(track, gap, dur, media, src, speed, enabled, tr, tr_len, audio)| G {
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
        },
    )
}

#[trial]
fn xmeml_roundtrip() {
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
            let s = sequence(&mut p, "S", rate, false);
            let mut ends = [0i64; 3];
            let mut prev: [Option<ClipId>; 3] = [None; 3];
            let mut aends = [0i64; 3];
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
                if g.audio && aends[g.track] <= t {
                    let a = clip(&mut p, s, TrackKind::Audio, g.track, ms[g.media], t..t + (g.dur), g.src);
                    link(&mut p, s, &[v, a]);
                    aends[g.track] = t + g.dur;
                }
                ends[g.track] = t + g.dur;
                prev[g.track] = Some(v);
            }
            let (imp, text, _) = fcp7_roundtrip(&p, s, &xopts());
            let si = only_seq(&imp);
            prop_assert_eq!(structure(&imp.project, si, TrackKind::Video), structure(&p, s, TrackKind::Video), "{}", text);
            prop_assert_eq!(structure(&imp.project, si, TrackKind::Audio), structure(&p, s, TrackKind::Audio));
            prop_assert_eq!(links(&imp.project, si), links(&p, s));
            Ok(())
        })
        .unwrap();
}

#[trial]
fn a_master_clip_used_by_an_earlier_sequence_still_lands_in_its_bin() {
    // Premiere and other writers may put a stringout sequence ahead of the bins that hold its clips.
    let file = format!(
        r#"<file id="file-1"><name>take.mov</name><pathurl>file://localhost/media/take.mov</pathurl>{RATE}<duration>120</duration><media><video><samplecharacteristics><width>1920</width><height>1080</height></samplecharacteristics></video></media></file>"#
    );
    let doc = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE xmeml>
<xmeml version="4"><project><name>Order</name><children>
  <bin><name>Stringouts</name><children>
    <sequence id="sequence-1"><name>All takes</name><duration>120</duration>{RATE}
      <media><video><track><clipitem id="clipitem-1"><masterclipid>masterclip-1</masterclipid><name>take</name>{RATE}
        <start>0</start><end>120</end><in>0</in><out>120</out>{file}</clipitem></track></video></media>
    </sequence>
  </children></bin>
  <bin><name>Footage</name><children><bin><name>Comedy</name><children>
    <clip id="masterclip-1"><name>take</name><duration>120</duration>{RATE}
      <media><video><track><clipitem id="clipitem-2"><masterclipid>masterclip-1</masterclipid><name>take</name>{RATE}<file id="file-1"/></clipitem></track></video></media>
    </clip>
  </children></bin></children></bin>
</children></project></xmeml>"#
    );
    let (imp, _) = fcp7_import(&doc, None);
    let p = &imp.project;
    let mut items = Vec::new();
    p.root.all_items(&mut items);
    let take = items.iter().copied().find(|i| p.item(*i).unwrap().name == "take.mov").unwrap();
    assert_eq!(items.iter().filter(|i| **i == take).count(), 1);
    let bin = p.root.parent_of(take).unwrap();
    assert_ne!(bin, p.root.id, "the take was left loose at the top");
    assert_eq!(p.root.find_bin(bin).unwrap().name, "Comedy");
}

/// `start`/`end`/`in`/`out` of every sequence clip item in an exported document.
fn clip_spans(xml: &str) -> Vec<(i64, i64, i64, i64)> {
    let tag = |block: &str, name: &str| -> i64 {
        let open = format!("<{name}>");
        let at = block.find(&open).unwrap_or_else(|| panic!("no <{name}> in {block}")) + open.len();
        block[at..].split('<').next().unwrap().trim().parse().unwrap()
    };
    xml.split("<clipitem").skip(1).filter(|b| b.contains("<start>")).map(|b| (tag(b, "start"), tag(b, "end"), tag(b, "in"), tag(b, "out"))).collect()
}

/// filmcraft#340: a clip placed by seconds in a 23.976 sequence has sub-frame start, duration and source in.
/// Its record span and source span were rounded to frames independently, so `out - in` could come
/// out a frame shorter than `end - start` (Premiere then reads a different source range).
#[trial]
fn sub_frame_clips_keep_equal_source_and_record_spans() {
    const SECOND: i64 = 254_016_000_000;
    let r = FrameRate::FPS_23_976;
    let mut p = Project::new("P");
    let a = media(&mut p, "/m/a.mov", true, true, r);
    let s = sequence(&mut p, "t", r, false);
    let c = clip(&mut p, s, TrackKind::Video, 0, a, 0..24, 0);
    // the issue's case first (start 0, source in 20 s, 3 s long), then starts, ins and lengths in tenths of a second
    let mut cases = vec![(0, 200, 30)];
    for start in [0, 1, 5, 17, 33] {
        for src in [0, 3, 7, 200, 413] {
            for dur in [1, 4, 30, 71, 125] {
                cases.push((start, src, dur));
            }
        }
    }
    for (start, src, dur) in cases {
        let (_, it) = p.sequence_mut(s).unwrap().find_item_mut(c).unwrap();
        it.start = Tick(start * SECOND / 10);
        it.source_in = Tick(src * SECOND / 10);
        it.duration = Tick(dur * SECOND / 10);
        let (xml, _) = fcp7_export(&p, s, &xopts());
        let spans = clip_spans(&xml);
        assert_eq!(spans.len(), 1, "{xml}");
        let (start_f, end_f, in_f, out_f) = spans[0];
        assert_eq!(out_f - in_f, end_f - start_f, "start {start}, in {src}, duration {dur} (tenths of a second): {spans:?}");
    }
}

/// filmcraft#463: a stereo file split onto two mono tracks (A1 = channel 1, A2 = channel 2) lost the right channel,
/// because every audio clip item was written with `sourcetrack/trackindex` 1 and the importer ignored it.
#[trial]
fn split_mono_tracks_keep_their_source_channel() {
    let r = FrameRate::FPS_23_976;
    let mut p = Project::new("P");
    let a = media(&mut p, "/m/a.wav", false, true, r);
    let s = sequence(&mut p, "t", r, false);
    let left = clip(&mut p, s, TrackKind::Audio, 0, a, 0..24, 0);
    let right = clip(&mut p, s, TrackKind::Audio, 1, a, 0..24, 0);
    for (id, ch) in [(left, 0u16), (right, 1u16)] {
        let (_, it) = p.sequence_mut(s).unwrap().find_item_mut(id).unwrap();
        it.source_channels = vec![ch];
    }
    let (imp, xml, _) = fcp7_roundtrip(&p, s, &xopts());
    assert!(xml.contains("<trackindex>2</trackindex>"), "{xml}");
    let seq = imp.project.sequence(only_seq(&imp)).unwrap();
    let channels = |t: usize| seq.tracks(TrackKind::Audio)[t].items.iter().map(|i| i.source_channels.clone()).collect::<Vec<_>>();
    assert_eq!(channels(0), vec![vec![0u16]], "{xml}");
    assert_eq!(channels(1), vec![vec![1u16]], "{xml}");
    let (again, _) = fcp7_export(&imp.project, only_seq(&imp), &xopts());
    assert!(again.contains("<trackindex>2</trackindex>"));
}

#[trial]
fn audio_sourcetrack_trackindex_2_imports_as_source_channel_1() {
    let doc = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE xmeml>
<xmeml version="4"><sequence id="sequence-1"><name>S</name><duration>48</duration>{RATE}
  <media><audio><track><clipitem id="clipitem-1"><name>take</name>{RATE}<start>0</start><end>48</end><in>0</in><out>48</out>
    <file id="file-1"><name>take.wav</name><pathurl>file://localhost/media/take.wav</pathurl>{RATE}<duration>48</duration><media><audio><channelcount>2</channelcount></audio></media></file>
    <sourcetrack><mediatype>audio</mediatype><trackindex>2</trackindex></sourcetrack>
  </clipitem></track></audio></media>
</sequence></xmeml>"#
    );
    let (imp, _) = fcp7_import(&doc, None);
    let seq = imp.project.sequence(only_seq(&imp)).unwrap();
    assert_eq!(seq.tracks(TrackKind::Audio)[0].items[0].source_channels, vec![1u16]);
}

/// filmcraft#463: Premiere writes a stereo file split onto two mono tracks as clip items with `trackindex` 1 and 2;
/// a file used only with `trackindex` 1 is a stereo clip and keeps the default (all channels) mapping.
#[trial]
fn audio_trackindex_1_is_channel_0_only_when_the_file_is_split() {
    let doc = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE xmeml>
<xmeml version="4"><sequence id="sequence-1"><name>S</name><duration>48</duration>{RATE}
  <media><audio>
  <track><clipitem id="clipitem-1"><name>take</name>{RATE}<start>0</start><end>48</end><in>0</in><out>48</out>
    <file id="file-1"><name>take.wav</name><pathurl>file://localhost/media/take.wav</pathurl>{RATE}<duration>48</duration><media><audio><channelcount>2</channelcount></audio></media></file>
    <sourcetrack><mediatype>audio</mediatype><trackindex>1</trackindex></sourcetrack>
  </clipitem>
  <clipitem id="clipitem-3"><name>other</name>{RATE}<start>48</start><end>96</end><in>0</in><out>48</out>
    <file id="file-2"><name>other.wav</name><pathurl>file://localhost/media/other.wav</pathurl>{RATE}<duration>48</duration><media><audio><channelcount>2</channelcount></audio></media></file>
    <sourcetrack><mediatype>audio</mediatype><trackindex>1</trackindex></sourcetrack>
  </clipitem></track>
  <track><clipitem id="clipitem-2"><name>take</name>{RATE}<start>0</start><end>48</end><in>0</in><out>48</out>
    <file id="file-1"/>
    <sourcetrack><mediatype>audio</mediatype><trackindex>2</trackindex></sourcetrack>
  </clipitem></track>
  </audio></media>
</sequence></xmeml>"#
    );
    let (imp, _) = fcp7_import(&doc, None);
    let seq = imp.project.sequence(only_seq(&imp)).unwrap();
    let a1 = &seq.tracks(TrackKind::Audio)[0].items;
    assert_eq!(a1[0].source_channels, vec![0u16]);
    assert!(a1[1].source_channels.is_empty(), "{:?}", a1[1].source_channels);
    assert_eq!(seq.tracks(TrackKind::Audio)[1].items[0].source_channels, vec![1u16]);
}

/// A Premiere-style stereo file split onto two mono tracks (A1 = `trackindex` 1, A2 = 2).
fn split_stereo_doc(pan_a1: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE xmeml>
<xmeml version="4"><sequence id="sequence-1"><name>S</name><duration>48</duration>{RATE}
  <media><audio>
  <track currentExplodedTrackIndex="0" totalExplodedTrackCount="2" premiereTrackType="Stereo"><clipitem id="clipitem-1"><name>sfx</name>{RATE}<start>0</start><end>48</end><in>0</in><out>48</out>
    <file id="file-1"><name>sfx.wav</name><pathurl>file://localhost/media/sfx.wav</pathurl>{RATE}<duration>48</duration><media><audio><channelcount>2</channelcount></audio></media></file>
    <sourcetrack><mediatype>audio</mediatype><trackindex>1</trackindex></sourcetrack>{pan_a1}
  </clipitem><outputchannelindex>1</outputchannelindex></track>
  <track currentExplodedTrackIndex="1" totalExplodedTrackCount="2" premiereTrackType="Stereo"><clipitem id="clipitem-2"><name>sfx</name>{RATE}<start>0</start><end>48</end><in>0</in><out>48</out>
    <file id="file-1"/>
    <sourcetrack><mediatype>audio</mediatype><trackindex>2</trackindex></sourcetrack>
  </clipitem><outputchannelindex>2</outputchannelindex></track>
  </audio></media>
</sequence></xmeml>"#
    )
}

fn balances(imp: &Imported) -> Vec<f64> {
    let seq = imp.project.sequence(only_seq(imp)).unwrap();
    seq.tracks(TrackKind::Audio)
        .iter()
        .flat_map(|t| &t.items)
        .map(|i| i.effect("panner").and_then(|e| e.param("balance")).and_then(|p| p.value.as_f64()).unwrap_or(0.0))
        .collect()
}

/// filmcraft#371: the halves of a split stereo file played centred, so both channels summed on both sides
/// (+3 dB for a stereo effect, +6 dB for dual-mono dialogue). They now play on their own side.
#[trial]
fn split_stereo_halves_are_panned_to_their_side() {
    let (imp, _) = fcp7_import(&split_stereo_doc(""), None);
    assert_eq!(balances(&imp), vec![-100.0, 100.0]);
}

/// An Audio Pan filter on a split half still wins.
#[trial]
fn split_stereo_half_keeps_its_audio_pan() {
    let pan = r#"<filter><effect><name>Audio Pan</name><effectid>audiopan</effectid><effectcategory>audiopan</effectcategory><effecttype>audiopan</effecttype><mediatype>audio</mediatype>
      <parameter><parameterid>pan</parameterid><name>Pan</name><valuemin>-1</valuemin><valuemax>1</valuemax><value>0</value></parameter></effect></filter>"#;
    let (imp, _) = fcp7_import(&split_stereo_doc(pan), None);
    assert_eq!(balances(&imp), vec![0.0, 100.0]);
}

/// A centred one-channel clip (Breakout to Mono) round-trips centred: export writes its Audio Pan.
#[trial]
fn centred_mono_breakout_round_trips_centred() {
    let r = FrameRate::FPS_23_976;
    let mut p = Project::new("P");
    let a = media(&mut p, "/m/a.wav", false, true, r);
    let s = sequence(&mut p, "t", r, false);
    let left = clip(&mut p, s, TrackKind::Audio, 0, a, 0..24, 0);
    let right = clip(&mut p, s, TrackKind::Audio, 1, a, 0..24, 0);
    for (id, ch) in [(left, 0u16), (right, 1u16)] {
        let (_, it) = p.sequence_mut(s).unwrap().find_item_mut(id).unwrap();
        it.source_channels = vec![ch];
    }
    let (imp, xml, _) = fcp7_roundtrip(&p, s, &xopts());
    assert_eq!(balances(&imp), vec![0.0, 0.0], "{xml}");
}

/// The Premiere stereo tracks of an exported document: `currentExplodedTrackIndex` and the track's XML.
fn stereo_tracks(xml: &str) -> Vec<(&str, &str)> {
    xml.split("<track ")
        .skip(1)
        .map(|t| {
            let (attrs, body) = t.split_once('>').unwrap();
            assert!(attrs.contains(r#"premiereTrackType="Stereo""#) && attrs.contains(r#"totalExplodedTrackCount="2""#), "{attrs}");
            let index = attrs.split(r#"currentExplodedTrackIndex=""#).nth(1).and_then(|r| r.split('"').next()).unwrap();
            (index, body.split("</track>").next().unwrap())
        })
        .collect()
}

/// The text of every `<name>` in `xml`.
fn texts<'a>(xml: &'a str, name: &str) -> Vec<&'a str> {
    xml.split(&format!("<{name}>")).skip(1).map(|r| r.split('<').next().unwrap()).collect()
}

/// The `sourcetrack/trackindex` of every clip item in `xml`.
fn source_tracks(xml: &str) -> Vec<&str> {
    xml.split("<sourcetrack>").skip(1).map(|r| texts(r, "trackindex")[0]).collect()
}

/// A stereo clip linked to its picture on A1, and the right channel alone of the same file on A2 (linked to a second picture).
fn stereo_project() -> (Project, ItemId) {
    let r = FrameRate::FPS_23_976;
    let mut p = Project::new("P");
    let a = media(&mut p, "/m/a.mov", true, true, r);
    let s = sequence(&mut p, "t", r, false);
    let v1 = clip(&mut p, s, TrackKind::Video, 0, a, 0..24, 0);
    let a1 = clip(&mut p, s, TrackKind::Audio, 0, a, 0..24, 0);
    let v2 = clip(&mut p, s, TrackKind::Video, 0, a, 24..48, 48);
    let a2 = clip(&mut p, s, TrackKind::Audio, 1, a, 24..48, 48);
    link(&mut p, s, &[v1, a1]);
    link(&mut p, s, &[v2, a2]);
    p.sequence_mut(s).unwrap().find_item_mut(a2).unwrap().1.source_channels = vec![1];
    (p, s)
}

/// filmcraft#6730: a stereo clip was written as one clip item with `trackindex` 1 on a plain track, which Premiere
/// Pro reads as the left channel alone. Its own layout is a pair of tracks, one for each channel.
#[trial]
fn a_stereo_clip_is_written_as_a_pair_of_tracks_one_for_each_channel() {
    let (p, s) = stereo_project();
    let (xml, _) = fcp7_export(&p, s, &xopts());
    let tracks = stereo_tracks(&xml);
    assert_eq!(tracks.iter().map(|(index, body)| (*index, source_tracks(body))).collect::<Vec<_>>(), [("0", vec!["1"]), ("1", vec!["2"])], "{xml}");
    for (_, body) in &tracks {
        assert!(body.contains(r#"premiereChannelType="stereo""#), "{body}");
    }
    assert_eq!(clip_spans(tracks[0].1), clip_spans(tracks[1].1));
    // the one-channel clip stays a single clip item on a plain track
    assert_eq!(source_tracks(&xml), ["1", "2", "2"], "{xml}");
}

/// The second track of a pair moves the tracks below it down, and both halves belong to the clip's link group.
#[trial]
fn links_point_at_both_halves_of_a_stereo_clip_and_past_them() {
    let (p, s) = stereo_project();
    let (xml, _) = fcp7_export(&p, s, &xopts());
    let link_targets = |clip: &str| -> Vec<(String, String, String, String)> {
        clip.split("<link>")
            .skip(1)
            .map(|l| {
                let t = |name: &str| texts(l, name)[0].to_string();
                (t("linkclipref"), t("mediatype"), t("trackindex"), t("clipindex"))
            })
            .collect()
    };
    // where every clip item really is, by its id
    let mut places = std::collections::HashMap::new();
    // files are defined where they are first used, in the video tracks, so the last sample rate is the sequence's own
    let audio_at = xml.rfind("<samplerate>").unwrap();
    let mut groups = Vec::new();
    for (kind, part) in [("video", &xml[..audio_at]), ("audio", &xml[audio_at..])] {
        for (ti, track) in part.replace("<track ", "<track>").split("<track>").skip(1).enumerate() {
            for (ci, item) in track.split("<clipitem id=\"").skip(1).enumerate() {
                let id = item.split('"').next().unwrap().to_string();
                let place = (id.clone(), kind.to_string(), (ti + 1).to_string(), (ci + 1).to_string());
                assert!(places.insert(id, place).is_none(), "two clip items share an id: {xml}");
                groups.push(link_targets(item));
            }
        }
    }
    assert_eq!(groups.iter().map(Vec::len).collect::<Vec<_>>(), [3, 2, 3, 3, 2], "{xml}");
    for target in groups.iter().flatten() {
        assert_eq!(places.get(&target.0), Some(target), "{xml}");
    }
}

/// The pair is one stereo clip again when it is read, beside a one-channel clip of the same file.
#[trial]
fn a_stereo_clip_round_trips_as_one_clip() {
    let (mut p, s) = stereo_project();
    let a1 = p.sequence(s).unwrap().tracks(TrackKind::Audio)[0].items[0].id;
    let level = Param::new(ParamValue::Float(-6.0));
    p.sequence_mut(s).unwrap().find_item_mut(a1).unwrap().1.effect_mut("volume").unwrap().params.insert("level".into(), level);
    let (imp, xml, rep) = fcp7_roundtrip(&p, s, &xopts());
    assert!(!rep.has_warnings(), "{rep}");
    let si = only_seq(&imp);
    assert_eq!(structure(&imp.project, si, TrackKind::Audio), structure(&p, s, TrackKind::Audio), "{xml}");
    assert_eq!(links(&imp.project, si), links(&p, s), "{xml}");
    let audio = imp.project.sequence(si).unwrap().tracks(TrackKind::Audio);
    assert!(audio[0].items[0].source_channels.is_empty(), "{:?}", audio[0].items[0].source_channels);
    assert_eq!(audio[1].items[0].source_channels, vec![1u16]);
    assert_eq!(balances(&imp)[0], 0.0);
}

/// Stereo and one-channel clips on one track: only the stereo clips, and the transitions between them, are on the right channel's track.
#[trial]
fn a_track_of_stereo_and_mono_clips_round_trips() {
    let r = FrameRate::FPS_23_976;
    let mut p = Project::new("P");
    let a = media(&mut p, "/m/a.wav", false, true, r);
    let s = sequence(&mut p, "t", r, false);
    let mono = clip(&mut p, s, TrackKind::Audio, 0, a, 0..24, 100);
    let one = clip(&mut p, s, TrackKind::Audio, 0, a, 24..48, 200);
    let two = clip(&mut p, s, TrackKind::Audio, 0, a, 48..72, 300);
    p.sequence_mut(s).unwrap().find_item_mut(mono).unwrap().1.source_channels = vec![0];
    transition(&mut p, s, (TrackKind::Audio, 0), "constant_power", (Some(one), Some(two)), 44..52, TransitionAlign::CenterAtCut);
    p.sequence_mut(s).unwrap().audio_tracks[0].locked = true;
    let (imp, xml, _) = fcp7_roundtrip(&p, s, &xopts());
    let tracks = stereo_tracks(&xml);
    assert_eq!(tracks.iter().map(|(_, body)| source_tracks(body)).collect::<Vec<_>>(), [vec!["1", "1", "1"], vec!["2", "2"]], "{xml}");
    assert!(tracks.iter().all(|(_, body)| body.contains("<transitionitem>") && body.contains("<locked>TRUE</locked>")), "{xml}");
    let si = only_seq(&imp);
    assert_eq!(structure(&imp.project, si, TrackKind::Audio), structure(&p, s, TrackKind::Audio), "{xml}");
    let items = &imp.project.sequence(si).unwrap().tracks(TrackKind::Audio)[0].items;
    assert_eq!(items.iter().map(|i| i.source_channels.clone()).collect::<Vec<_>>(), [vec![0u16], vec![], vec![]]);
}

/// A transition from a stereo clip to a one-channel clip has only one of them on the right channel's track, so it is left out there and reported.
#[trial]
fn a_transition_between_a_stereo_and_a_mono_clip_is_reported() {
    let r = FrameRate::FPS_23_976;
    let mut p = Project::new("P");
    let a = media(&mut p, "/m/a.wav", false, true, r);
    let s = sequence(&mut p, "t", r, false);
    let stereo = clip(&mut p, s, TrackKind::Audio, 0, a, 0..24, 100);
    let mono = clip(&mut p, s, TrackKind::Audio, 0, a, 24..48, 200);
    p.sequence_mut(s).unwrap().find_item_mut(mono).unwrap().1.source_channels = vec![0];
    transition(&mut p, s, (TrackKind::Audio, 0), "constant_power", (Some(stereo), Some(mono)), 20..28, TransitionAlign::CenterAtCut);
    let (xml, rep) = fcp7_export(&p, s, &xopts());
    assert_eq!(stereo_tracks(&xml).iter().map(|(_, body)| body.contains("<transitionitem>")).collect::<Vec<_>>(), [true, false], "{xml}");
    assert!(rep.mentions("transition between a stereo and a one-channel clip"), "{rep}");
    let (imp, _) = fcp7_import(&xml, None);
    assert_eq!(structure(&imp.project, only_seq(&imp), TrackKind::Audio), structure(&p, s, TrackKind::Audio), "{xml}");
}

/// The halves of a stereo clip that were changed one by one stay two clips: as one clip, a side would lose its own pan.
#[trial]
fn stereo_halves_with_different_filters_stay_two_clips() {
    let pan = r#"<filter><effect><name>Audio Pan</name><effectid>audiopan</effectid><effectcategory>audiopan</effectcategory><effecttype>audiopan</effecttype><mediatype>audio</mediatype>
      <parameter><parameterid>pan</parameterid><name>Pan</name><valuemin>-1</valuemin><valuemax>1</valuemax><value>0</value></parameter></effect></filter>"#;
    let doc = |pan: &str| split_stereo_doc(pan).replace("<clipitem ", r#"<clipitem premiereChannelType="stereo" "#);
    assert_eq!(balances(&fcp7_import(&doc(pan), None).0), vec![0.0, 100.0]);
    assert_eq!(balances(&fcp7_import(&doc(""), None).0), vec![0.0]);
}

/// Halves that do not play the two channels of one stereo source at one place stay two clips, each with its own channel: as one
/// clip, a side would be lost or moved, or every channel of a multichannel file would play.
#[trial]
fn halves_that_are_not_one_stereo_source_stay_two_clips() {
    let pair = split_stereo_doc("").replace("<clipitem ", r#"<clipitem premiereChannelType="stereo" "#);
    let channels = |doc: &str| -> Vec<Vec<u16>> {
        let (imp, _) = fcp7_import(doc, None);
        let id = imp.sequences.iter().copied().find(|s| imp.project.item(*s).is_some_and(|i| i.name == "S")).unwrap();
        imp.project.sequence(id).unwrap().tracks(TrackKind::Audio).iter().flat_map(|t| &t.items).map(|c| c.source_channels.clone()).collect()
    };
    assert_eq!(channels(&pair), [Vec::<u16>::new()], "the plain pair is one clip");

    let six = pair.replace("<channelcount>2<", "<channelcount>6<");
    assert_eq!(channels(&six), [[0], [1]], "a multichannel file");

    let (left, right) = pair.split_once(r#"<track currentExplodedTrackIndex="1""#).unwrap();
    let join = |left: &str, right: &str| format!(r#"{left}<track currentExplodedTrackIndex="1"{right}"#);
    let ticks = |t: i64| format!("<out>48</out><pproTicksIn>{t}</pproTicksIn>");
    let moved = join(&left.replace("<out>48</out>", &ticks(0)), &right.replace("<out>48</out>", &ticks(1_000_000)));
    assert_eq!(channels(&moved), [[0], [1]], "a source offset of less than a frame");
    let rated = join(left, &right.replace(RATE, "<rate><timebase>25</timebase><ntsc>FALSE</ntsc></rate>"));
    assert_eq!(channels(&rated), [[0], [1]], "a clip rate of its own");
    let named = join(left, &right.replace("<name>sfx</name>", "<name>sfx right</name>"));
    assert_eq!(channels(&named), [[0], [1]], "a name of its own");
    let label = |name: &str| format!("<labels><label2>{name}</label2></labels><sourcetrack>");
    let labelled = join(&left.replace("<sourcetrack>", &label("Iris")), &right.replace("<sourcetrack>", &label("Caribbean")));
    assert_eq!(channels(&labelled), [[0], [1]], "a label of its own");
    // a start of -1 is where the transition before the clip puts it
    let open = |half: &str| half.replace("<start>0</start>", "<start>-1</start>");
    let faded = |half: &str| open(half).replacen("<clipitem ", &format!("{}<clipitem ", dissolve(0)), 1);
    assert_eq!(channels(&join(&faded(left), &faded(right))), [Vec::<u16>::new()], "the same transition before both is one clip");
    assert_eq!(channels(&join(&faded(left), &open(right))), [[0], [1]], "a transition that moves the left half alone");

    let nest =
        |id: &str| format!(r#"<sequence id="{id}"><name>{id}</name><duration>48</duration>{RATE}<media><audio><track/></audio></media></sequence>"#);
    let (before, file) = left.split_once("<file ").unwrap();
    let after = file.split_once("</file>").unwrap().1;
    let nested = join(&format!("{before}{}{after}", nest("nest-a")), &right.replace(r#"<file id="file-1"/>"#, &nest("nest-b")));
    assert_eq!(channels(&nested).len(), 2, "two nested sequences");
}

/// A link that only the right half declares still ties the stereo clip to its picture.
#[trial]
fn a_link_of_the_right_half_alone_is_kept() {
    let link = "<link><linkclipref>clipitem-9</linkclipref></link>";
    let video = format!(
        r#"<media><video><track><clipitem id="clipitem-9"><name>pic</name>{RATE}<start>0</start><end>48</end><in>0</in><out>48</out>
    <file id="file-9"><name>pic.mov</name><pathurl>file://localhost/media/pic.mov</pathurl>{RATE}<duration>48</duration><media><video/></media></file></clipitem></track></video><audio>"#
    );
    let doc = split_stereo_doc("").replace("<clipitem ", r#"<clipitem premiereChannelType="stereo" "#).replacen("<media><audio>", &video, 1);
    let doc = doc.replace("<trackindex>2</trackindex></sourcetrack>", &format!("<trackindex>2</trackindex></sourcetrack>{link}"));
    let (imp, _) = fcp7_import(&doc, None);
    let seq = imp.project.sequence(only_seq(&imp)).unwrap();
    let (picture, sound) = (&seq.tracks(TrackKind::Video)[0].items[0], &seq.tracks(TrackKind::Audio)[0].items);
    assert_eq!(sound.len(), 1, "the pair is one clip");
    assert!(picture.link.is_some() && picture.link == sound[0].link, "{:?} {:?}", picture.link, sound[0].link);
}

/// A `timebase` near `i64::MAX` made a rate of ~9e18 per second: with `ntsc` the importer multiplied it by
/// 1000 (overflow), without it the export overflowed adding 1 to a clamped frame index. The timebase is
/// limited instead, and the document imports and exports.
#[trial]
fn absurd_timebase_is_bounded() {
    for (tb, ntsc) in [("9223372036854775807", "TRUE"), ("9223372036854775807", "FALSE"), ("4294967296", "FALSE"), ("-5", "TRUE")] {
        let doc = format!(
            r#"<?xml version="1.0"?><xmeml version="4"><sequence id="s"><name>S</name><rate><timebase>{tb}</timebase><ntsc>{ntsc}</ntsc></rate>
<timecode><rate><timebase>{tb}</timebase><ntsc>{ntsc}</ntsc></rate><string>01:00:00:00</string><frame>90000</frame></timecode>
<media><video><track><clipitem id="c"><name>A</name><start>0</start><end>100</end><in>0</in><out>100</out>
<file id="f"><name>a.mov</name><pathurl>file:///tmp/a.mov</pathurl><rate><timebase>{tb}</timebase><ntsc>{ntsc}</ntsc></rate><media><video/></media></file>
<marker><name>m</name><in>5</in><out>-1</out></marker></clipitem></track></video></media></sequence></xmeml>"#
        );
        let (imported, _) = fcp7_import(&doc, None);
        for seq in &imported.sequences {
            for format in [Format::Fcp7Xml, Format::Fcpxml, Format::Otio] {
                export(&imported.project, *seq, format, &xopts()).unwrap_or_else(|e| panic!("{format:?}: {e}"));
            }
        }
    }
}

/// A start timecode of 18446744073709551615 frames saturates to `i64::MAX`; the EDL export then
/// overflowed adding frame numbers to it. Out-of-range start timecodes are reset with a warning.
#[trial]
fn absurd_start_timecode_is_bounded() {
    let doc = r#"<?xml version="1.0"?><xmeml version="4"><sequence id="s"><name>S</name><rate><timebase>25</timebase><ntsc>FALSE</ntsc></rate>
<timecode><rate><timebase>25</timebase><ntsc>FALSE</ntsc></rate><string>00:00:00:00</string><frame>18446744073709551615</frame></timecode>
<media><video><track><clipitem id="c"><name>A</name><start>0</start><end>100</end><in>0</in><out>100</out>
<file id="f"><name>a.mov</name><pathurl>file:///tmp/a.mov</pathurl><rate><timebase>25</timebase><ntsc>FALSE</ntsc></rate>
<timecode><rate><timebase>25</timebase><ntsc>FALSE</ntsc></rate><string>00:00:00:00</string><frame>18446744073709551615</frame></timecode><media><video/></media></file>
</clipitem></track></video></media></sequence></xmeml>"#;
    let (imported, report) = fcp7_import(doc, None);
    for seq in &imported.sequences {
        for format in [Format::Fcp7Xml, Format::Fcpxml, Format::Otio] {
            export(&imported.project, *seq, format, &xopts()).unwrap_or_else(|e| panic!("{format:?}: {e}"));
        }
        assert_eq!(imported.project.sequence(*seq).map(|s| s.start_timecode), Some(0));
    }
    assert!(report.mentions("out-of-range start timecode"), "{report}");
}

#[trial]
fn a_huge_link_group_does_not_write_quadratic_links() {
    let r = FrameRate::FPS_29_97;
    let mut p = Project::new("P");
    let a = media(&mut p, "/m/a.mov", true, true, r);
    let s = sequence(&mut p, "Main", r, true);
    let ids: Vec<_> = (0..300).map(|i| clip(&mut p, s, TrackKind::Audio, 0, a, 0..10, i * 10)).collect();
    link(&mut p, s, &ids);
    // the truncation warning is reported by the export, so it is the export's report that is checked
    let (text, rep) = fcp7_export(&p, s, &xopts());
    // only the first 64 clips are linked, each to the 64 members: the other 236 stay unlinked
    assert_eq!(text.matches("<linkclipref>").count(), 64 * 64);
    assert!(rep.has_warnings(), "{rep}");
}

#[trial]
fn nested_sequence_chain_is_bounded_and_reimported_at_a_shallower_depth() {
    let mut doc = String::from("<xmeml><project><children>");
    for i in 0..66 {
        let nested = if i < 65 {
            format!(
                "<clipitem id=\"c{i}\"><name>nest</name><start>0</start><end>24</end><in>0</in><out>24</out><sequence id=\"s{}\"/></clipitem>",
                i + 1
            )
        } else {
            String::new()
        };
        doc.push_str(&format!("<sequence id=\"s{i}\"><name>S{i}</name><rate><timebase>24</timebase></rate><duration>24</duration><media><video><track>{nested}</track></video></media></sequence>"));
    }
    doc.push_str("</children></project></xmeml>");
    let (imported, report) = fcp7_import(&doc, None);
    assert!(report.mentions("nested too deeply"));
    let nested = imported.project.items.values().find(|item| item.name == "S63").and_then(|item| imported.project.sequence(item.id));
    assert!(nested.is_some_and(|seq| seq.video_tracks.first().is_some_and(|track| track.items.len() == 1)));
}

#[trial]
fn optional_report_limit_bounds_distinct_fcp7_diagnostics() {
    let clips = (0..10).map(|i| format!("<clipitem id=\"c{i}\"><name>A{i}</name><start>{i}</start><end>{}</end><in>0</in><out>1</out><file id=\"f{i}\"><name>missing{i}</name></file></clipitem>", i + 1)).collect::<String>();
    let doc = format!("<xmeml><sequence id=\"s\"><name>S</name><media><video><track>{clips}</track></video></media></sequence></xmeml>");
    let opts = iopts(None);
    let mut limited = Report::default();
    assert!(craft_timeline::fcp7::import_with_report_limit(&doc, &opts, &mut limited, Some(2)).is_ok());
    assert_eq!(limited.entries.len(), 3);
    assert!(limited.mentions("further diagnostics omitted"));
    let mut ordinary = Report::default();
    assert!(craft_timeline::fcp7::import(&doc, &opts, &mut ordinary).is_ok());
    assert_eq!(ordinary.entries.len(), 10);
}

/// A 30 fps sequence with one video track of `track`, whose first clip item defines `file-1`.
fn takes_doc(track: &str) -> String {
    const R: &str = "<rate><timebase>30</timebase><ntsc>FALSE</ntsc></rate>";
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?><!DOCTYPE xmeml><xmeml version="5"><project><name>Takes</name><children><sequence id="seq-1"><name>Cut</name>{R}<media><video><format><samplecharacteristics>{R}<width>1920</width><height>1080</height></samplecharacteristics></format><track>{track}</track></video></media></sequence></children></project></xmeml>"#
    )
}

/// A clip item of [`takes_doc`]; `file` is its `<file>` element.
fn take(id: usize, (start, end): (i64, i64), (src_in, src_out): (i64, i64), file: &str) -> String {
    format!(
        r#"<clipitem id="c{id}"><name>take {id}</name><rate><timebase>30</timebase><ntsc>FALSE</ntsc></rate><start>{start}</start><end>{end}</end><in>{src_in}</in><out>{src_out}</out>{file}</clipitem>"#
    )
}

/// A centred 12-frame Cross Dissolve from frame `s`.
fn dissolve(s: i64) -> String {
    format!(
        r#"<transitionitem><rate><timebase>30</timebase><ntsc>FALSE</ntsc></rate><start>{s}</start><end>{}</end><alignment>center</alignment><effect><name>Cross Dissolve</name><effectid>Cross Dissolve</effectid><effecttype>transition</effecttype><mediatype>video</mediatype></effect></transitionitem>"#,
        s + 12
    )
}

const TAKES_FILE: &str = r#"<file id="file-1"><name>takes.mov</name><pathurl>file://localhost/Volumes/S/takes.mov</pathurl><rate><timebase>30</timebase><ntsc>FALSE</ntsc></rate><duration>3000</duration><media><video><samplecharacteristics><width>1920</width><height>1080</height></samplecharacteristics></video></media></file>"#;
const TAKES_REF: &str = r#"<file id="file-1"/>"#;

/// A span over both handles is still no change of speed when it is not exact to the tick: Premiere's
/// ticks a little off the frame grid, a span one frame out, and a 29.97 clip in a 30 fps sequence.
#[trial]
fn a_source_span_near_the_whole_transition_is_no_change_of_speed() {
    let speeds = |first: String| {
        let track = [first, dissolve(90), take(2, (-1, 198), (50, 158), TAKES_REF)].concat();
        let (imp, _) = fcp7_import(&takes_doc(&track), None);
        let s = imp.project.sequence(only_seq(&imp)).unwrap();
        s.video_tracks[0].items.iter().map(|c| c.speed).collect::<Vec<_>>()
    };
    let ticks = format!("<pproTicksIn>0</pproTicksIn><pproTicksOut>{}</pproTicksOut>{TAKES_FILE}", 102 * 8_467_200_000_i64 - 1_000);
    assert_eq!(speeds(take(1, (0, -1), (0, 102), &ticks)), [1.0, 1.0], "ticks off the frame grid");
    assert_eq!(speeds(take(1, (0, -1), (0, 103), TAKES_FILE)), [1.0, 1.0], "one frame out");
    let ntsc = take(1, (0, -1), (0, 102), TAKES_FILE).replacen("<ntsc>FALSE</ntsc>", "<ntsc>TRUE</ntsc>", 1);
    assert_eq!(speeds(ntsc), [1.0, 1.0], "29.97 in 30");
    // Ten minutes of 29.97 in 30 is 18 frames out: more than a frame, and still the rate's drift.
    let long = [
        take(1, (0, -1), (0, 18_000), TAKES_FILE).replacen("<ntsc>FALSE</ntsc>", "<ntsc>TRUE</ntsc>", 1),
        dissolve(17_988),
        take(2, (-1, 18_096), (50, 158), TAKES_REF),
    ]
    .concat();
    let (imp, _) = fcp7_import(&takes_doc(&long), None);
    let s = imp.project.sequence(only_seq(&imp)).unwrap();
    assert_eq!(s.video_tracks[0].items.iter().map(|c| c.speed).collect::<Vec<_>>(), [1.0, 1.0], "a long 29.97 clip in 30");
}

/// filmcraft#1687: a clip edge under a transition is written as -1 (Premiere and Resolve both do),
/// meaning the neighbouring `transitionitem` defines it: the edge is the transition's cut, and
/// `in` / `out` are the source at the transition's start. Six takes joined by five centred
/// 12-frame dissolves, as Resolve 21 exports them; the expected places and source ins are
/// Resolve's own API readback. Before the fix the four clips with both edges at -1 were skipped,
/// and the dissolves with them.
#[trial]
fn transition_defined_clip_edges_come_from_the_neighbouring_transition() {
    let track = [
        take(1, (54, -1), (589, 787), TAKES_FILE),
        dissolve(246),
        take(2, (-1, -1), (789, 828), TAKES_REF),
        dissolve(285),
        take(3, (-1, -1), (835, 1151), TAKES_REF),
        dissolve(601),
        take(4, (-1, -1), (1170, 1396), TAKES_REF),
        dissolve(827),
        take(5, (-1, -1), (1781, 1857), TAKES_REF),
        dissolve(903),
        take(6, (-1, 1171), (1870, 2132), TAKES_REF),
    ]
    .concat();
    let (imp, rep) = fcp7_import(&takes_doc(&track), None);
    assert!(!rep.mentions("skipped"), "{rep}");
    let s = imp.project.sequence(only_seq(&imp)).unwrap();
    let r = FrameRate::FPS_30;
    let v1 = &s.video_tracks[0];
    let frames = |t: Tick| t.0 / r.tick_of(1).0;
    let starts: Vec<i64> = v1.items.iter().map(|c| frames(c.start)).collect();
    let ends: Vec<i64> = v1.items.iter().map(|c| frames(c.end())).collect();
    let ins: Vec<i64> = v1.items.iter().map(|c| frames(c.source_in)).collect();
    assert_eq!(starts, [54, 252, 291, 607, 833, 909]);
    assert_eq!(ends, [252, 291, 607, 833, 909, 1171]);
    assert_eq!(ins, [589, 795, 841, 1176, 1787, 1876]);
    assert_eq!(v1.transitions.len(), 5, "{rep}");
    for (t, (i, at)) in v1.transitions.iter().zip([246, 285, 601, 827, 903].into_iter().enumerate()) {
        assert_eq!((t.start, t.duration, t.align), (r.tick_of(at), r.tick_of(12), TransitionAlign::CenterAtCut), "dissolve {i}");
        assert_eq!((t.from, t.to), (Some(v1.items[i].id), Some(v1.items[i + 1].id)), "dissolve {i} joins takes {} and {}", i + 1, i + 2);
    }
}

/// filmcraft#1687, the handle before a transition-defined start: at the clip's speed when the
/// speed comes from the source span (no Time Remap filter), and against the source's direction
/// when the clip plays in reverse. One 12-frame centred dissolve from 90, so the cut is at 96 and
/// the handle is six sequence frames.
#[trial]
fn a_transition_handle_follows_the_clips_speed_and_direction() {
    let reverse = r#"<filter><effect><name>Time Remap</name><effectid>timeremap</effectid><parameter><parameterid>speed</parameterid><value>-100</value></parameter></effect></filter>"#;
    let second = |second: String| {
        let track = [take(1, (0, -1), (0, 96), TAKES_FILE), dissolve(90), second].concat();
        let (imp, rep) = fcp7_import(&takes_doc(&track), None);
        assert!(!rep.mentions("skipped"), "{rep}");
        let s = imp.project.sequence(only_seq(&imp)).unwrap();
        let c = s.video_tracks[0].items[1].clone();
        let one = FrameRate::FPS_30.tick_of(1).0;
        (c.start.0 / one, c.source_in.0 / one, c.speed, c.reverse)
    };
    // 208 source frames over the 104 visible ones (96..200): twice as fast, so the handle is 12 source frames
    let fast = second(take(2, (-1, 200), (1000, 1208), TAKES_REF));
    assert_eq!(fast, (96, 1012, 2.0, false), "sped up by its source span");
    // reversed: the source runs down as the timeline runs on, so the visible part starts 6 frames lower
    let back = second(take(2, (-1, 200), (1000, 1104), &format!("{TAKES_REF}{reverse}")));
    assert_eq!(back, (96, 994, 1.0, true), "reversed");
}

/// filmcraft#1687, the other way of writing a clip under a transition: `in` .. `out` runs over
/// the whole transition, as in the format's own example (Final Cut Pro XML Interchange Format,
/// "Basics", a transition between video clips: a 123..153 centred dissolve between a clip with
/// `end` -1, `in` 74, `out` 227 and one with `start` -1, `end` 243, `in` 36, `out` 156). Both
/// clips meet at the cut, 138, at normal speed, and the second starts on source frame 51. A
/// reversed clip written that way keeps the source frame it starts on.
#[trial]
fn a_source_span_over_the_whole_transition_is_no_change_of_speed() {
    let wide = |s: i64| dissolve(s).replace(&format!("<end>{}</end>", s + 12), &format!("<end>{}</end>", s + 30));
    let track = [take(1, (0, -1), (74, 227), TAKES_FILE), wide(123), take(2, (-1, 243), (36, 156), TAKES_REF)].concat();
    let (imp, rep) = fcp7_import(&takes_doc(&track), None);
    assert!(!rep.mentions("skipped"), "{rep}");
    let s = imp.project.sequence(only_seq(&imp)).unwrap();
    let one = FrameRate::FPS_30.tick_of(1).0;
    let got: Vec<_> = s.video_tracks[0].items.iter().map(|c| (c.start.0 / one, c.end().0 / one, c.source_in.0 / one, c.speed)).collect();
    assert_eq!(got, [(0, 138, 74, 1.0), (138, 243, 51, 1.0)]);

    // Reversed, 102 source frames over 0..102 with a centred dissolve from 90: the clip ends at
    // the cut, 96, and still starts on its top frame, so its low end is 1006.
    let reverse = r#"<filter><effect><name>Time Remap</name><effectid>timeremap</effectid><parameter><parameterid>speed</parameterid><value>-100</value></parameter></effect></filter>"#;
    let track = [take(1, (0, -1), (1000, 1102), &format!("{TAKES_FILE}{reverse}")), dissolve(90), take(2, (-1, 200), (0, 104), TAKES_REF)].concat();
    let (imp, rep) = fcp7_import(&takes_doc(&track), None);
    assert!(!rep.mentions("skipped"), "{rep}");
    let s = imp.project.sequence(only_seq(&imp)).unwrap();
    let c = &s.video_tracks[0].items[0];
    assert_eq!((c.end().0 / one, c.source_in.0 / one, c.speed, c.reverse), (96, 1006, 1.0, true));
}

/// A clip skipped because its overlap has no track left to move to was never imported, so a partner
/// that links to it must not end up in a one-member link group.
#[trial]
fn a_clip_skipped_at_the_track_limit_leaves_no_dangling_link() {
    let empty_tracks = "<track></track>".repeat(255);
    let doc = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE xmeml>
<xmeml version="4"><sequence id="sequence-1"><name>S</name><duration>48</duration>{RATE}
  <media><video>{empty_tracks}<track>
    <clipitem id="clipitem-1"><name>a</name>{RATE}<start>0</start><end>48</end><in>0</in><out>48</out>
      <file id="file-1"><name>a.mov</name><pathurl>file://localhost/media/a.mov</pathurl>{RATE}<duration>48</duration><media><video><samplecharacteristics><width>1920</width><height>1080</height></samplecharacteristics></video></media></file>
    </clipitem>
    <clipitem id="clipitem-2"><name>b</name>{RATE}<start>0</start><end>48</end><in>0</in><out>48</out><file id="file-1"/></clipitem>
  </track></video>
  <audio><track>
    <clipitem id="clipitem-3"><name>c</name>{RATE}<start>0</start><end>48</end><in>0</in><out>48</out>
      <file id="file-2"><name>c.wav</name><pathurl>file://localhost/media/c.wav</pathurl>{RATE}<duration>48</duration><media><audio><channelcount>2</channelcount></audio></media></file>
      <sourcetrack><mediatype>audio</mediatype><trackindex>1</trackindex></sourcetrack>
      <link><linkclipref>clipitem-2</linkclipref><mediatype>video</mediatype></link>
      <link><linkclipref>clipitem-3</linkclipref><mediatype>audio</mediatype></link>
    </clipitem>
  </track></audio></media>
</sequence></xmeml>"#
    );
    let (imp, rep) = fcp7_import(&doc, None);
    let seq = imp.project.sequence(only_seq(&imp)).unwrap();
    assert!(rep.has_warnings(), "{rep}");
    assert_eq!(seq.tracks(TrackKind::Video).iter().map(|t| t.items.len()).sum::<usize>(), 1, "clip-2 is skipped");
    assert_eq!(seq.tracks(TrackKind::Audio)[0].items[0].link, None);
}

/// A clip whose transitions define its start after its end has no length: it is skipped and the
/// import report says so, naming the clip.
#[trial]
fn a_clip_whose_transitions_leave_no_length_is_reported_as_skipped() {
    let track = [
        take(1, (0, 240), (0, 240), TAKES_FILE),
        dissolve(246),
        take(2, (-1, -1), (100, 140), TAKES_REF),
        dissolve(240),
        take(3, (400, 500), (0, 100), TAKES_REF),
    ]
    .concat();
    let (imp, rep) = fcp7_import(&takes_doc(&track), None);
    let s = imp.project.sequence(only_seq(&imp)).unwrap();
    assert!(s.video_tracks[0].items.iter().all(|c| c.name != "take 2"), "{rep}");
    assert!(rep.warnings().any(|e| e.message.contains("take 2") && e.message.to_ascii_lowercase().contains("skipped")), "{rep}");
}
