//! Kdenlive projects (MLT XML): synthetic documents written for these tests, shaped like the files
//! Kdenlive writes (the main one follows the snippet in filmcraft#1089: a `main_bin` playlist, a
//! black background producer, a tractor of two playlists per track flagged `kdenlive:audio_track`,
//! internal track filters). Nothing here comes from MLT or Kdenlive source.

use super::support;

use craft_timeline::interchange::{Generator, ItemKind, MediaRef, Sequence, Track, TrackItem};
use craft_timeline::{Error, FrameRate, Imported, Report, mlt};
use craft_ui::testing::trial;
use support::iopts;

/// Two video tracks and one audio track over a black background, the sequence wrapped in a
/// project tractor. At 30 fps:
///
/// - V1 "Picture": River (frames 30–119 of `footage/river.mp4`) at 0, a 30-frame blank, City
///   (frames 30–89 of `footage/city.mov`, which carries a fade-in effect) at 120;
/// - V2 (locked): a 2 s blank, a red colour clip at 60 for 30 frames, a blank, the title
///   "Opening" at 120 for 45 frames;
/// - A1 (muted): the sound of River at 0 (the same file through its own chain), a 1 s blank, the
///   music `/library/music/theme.wav` (SMPTE in/out 00:00:00:00–00:00:04:29) at 120;
/// - a wipe between V1 and V2, two guides, a bin folder, `unused.mp4` and a second sequence,
///   "Teaser", only in the bin.
const PROJECT: &str = r#"<?xml version='1.0' encoding='utf-8'?>
<mlt LC_NUMERIC="C" producer="main_bin" root="/projects/river" version="7.37.0">
 <profile colorspace="709" description="HD 1080p 30 fps" display_aspect_den="9" display_aspect_num="16" frame_rate_den="1" frame_rate_num="30" height="1080" progressive="1" sample_aspect_den="1" sample_aspect_num="1" width="1920"/>
 <producer id="producer0" in="00:00:00.000" out="00:06:06.100">
  <property name="length">2147483647</property>
  <property name="eof">continue</property>
  <property name="resource">black</property>
  <property name="aspect_ratio">1</property>
  <property name="mlt_service">color</property>
  <property name="kdenlive:playlistid">black_track</property>
  <property name="mlt_image_format">rgba</property>
  <property name="set.test_audio">0</property>
 </producer>
 <chain id="chain0" out="00:00:09.966">
  <property name="length">300</property>
  <property name="eof">pause</property>
  <property name="resource">footage/river.mp4</property>
  <property name="mlt_service">avformat-novalidate</property>
  <property name="video_index">0</property>
  <property name="audio_index">1</property>
  <property name="kdenlive:clipname">River</property>
  <property name="kdenlive:id">2</property>
  <property name="kdenlive:folderid">3</property>
  <property name="kdenlive:markers">[{"comment":"kingfisher","pos":45,"type":2}]</property>
 </chain>
 <chain id="chain1" out="00:00:14.966">
  <property name="length">450</property>
  <property name="resource">/library/music/theme.wav</property>
  <property name="mlt_service">avformat-novalidate</property>
  <property name="video_index">-1</property>
  <property name="audio_index">0</property>
  <property name="kdenlive:id">3</property>
 </chain>
 <chain id="chain2" out="00:00:04.966">
  <property name="length">150</property>
  <property name="resource">/cache/proxy/5f8b839a.mkv</property>
  <property name="kdenlive:proxy">/cache/proxy/5f8b839a.mkv</property>
  <property name="kdenlive:originalurl">footage/city.mov</property>
  <property name="mlt_service">avformat-novalidate</property>
  <property name="kdenlive:clipname">City</property>
  <property name="kdenlive:id">4</property>
  <filter id="filter3" out="00:00:00.966">
   <property name="mlt_service">brightness</property>
   <property name="kdenlive_id">fadein</property>
   <property name="kdenlive:collapsed">0</property>
  </filter>
 </chain>
 <producer id="producer1" in="00:00:00.000" out="00:00:04.966">
  <property name="length">2147483647</property>
  <property name="resource">0xff0000ff</property>
  <property name="mlt_service">color</property>
  <property name="kdenlive:clipname">Red</property>
  <property name="kdenlive:id">5</property>
 </producer>
 <producer id="producer2" in="00:00:00.000" out="00:00:04.966">
  <property name="length">150</property>
  <property name="resource"/>
  <property name="mlt_service">kdenlivetitle</property>
  <property name="kdenlive:clipname">Opening</property>
  <property name="kdenlive:id">6</property>
 </producer>
 <chain id="chain3" out="00:00:01.966">
  <property name="length">60</property>
  <property name="resource">footage/unused.mp4</property>
  <property name="mlt_service">avformat-novalidate</property>
  <property name="kdenlive:id">7</property>
 </chain>
 <chain id="chain4" out="00:00:09.966">
  <property name="length">300</property>
  <property name="resource">footage/river.mp4</property>
  <property name="mlt_service">avformat-novalidate</property>
  <property name="set.test_image">1</property>
  <property name="kdenlive:clipname">River</property>
  <property name="kdenlive:id">2</property>
 </chain>
 <playlist id="playlist0">
  <property name="kdenlive:audio_track">1</property>
  <entry producer="chain4" in="30" out="119"/>
  <blank length="00:00:01.000"/>
  <entry producer="chain1" in="00:00:00:00" out="00:00:04:29"/>
 </playlist>
 <playlist id="playlist1">
  <property name="kdenlive:audio_track">1</property>
 </playlist>
 <tractor id="tractor0" in="00:00:00.000">
  <property name="kdenlive:audio_track">1</property>
  <property name="kdenlive:trackheight">72</property>
  <property name="kdenlive:timeline_active">1</property>
  <property name="kdenlive:collapsed">0</property>
  <property name="kdenlive:thumbs_format"/>
  <property name="kdenlive:audio_rec"/>
  <track hide="video" producer="playlist0"/>
  <track hide="video" producer="playlist1"/>
  <filter id="filter0">
   <property name="window">75</property>
   <property name="max_gain">20dB</property>
   <property name="channel_mask">-1</property>
   <property name="mlt_service">volume</property>
   <property name="internal_added">237</property>
   <property name="disable">1</property>
  </filter>
  <filter id="filter1">
   <property name="iec_scale">0</property>
   <property name="mlt_service">audiolevel</property>
   <property name="disable">1</property>
  </filter>
 </tractor>
 <playlist id="playlist2">
  <entry producer="chain0" in="00:00:01.000" out="00:00:03.966"/>
  <blank length="30"/>
  <entry producer="chain2" in="00:00:01.000" out="00:00:02.966"/>
 </playlist>
 <playlist id="playlist3"/>
 <tractor id="tractor1" in="00:00:00.000">
  <property name="kdenlive:trackheight">72</property>
  <property name="kdenlive:track_name">Picture</property>
  <track hide="audio" producer="playlist2"/>
  <track hide="audio" producer="playlist3"/>
 </tractor>
 <playlist id="playlist4">
  <blank length="00:00:02.000"/>
  <entry producer="producer1" in="0" out="29"/>
  <blank length="30"/>
  <entry producer="producer2" in="00:00:00.000" out="00:00:01.466"/>
 </playlist>
 <playlist id="playlist5"/>
 <tractor id="tractor2" in="00:00:00.000">
  <property name="kdenlive:trackheight">72</property>
  <property name="kdenlive:locked_track">1</property>
  <track hide="audio" producer="playlist4"/>
  <track hide="audio" producer="playlist5"/>
 </tractor>
 <tractor id="tractor3" in="00:00:00.000" out="00:00:08.966">
  <property name="kdenlive:clipname">Main Edit</property>
  <property name="kdenlive:uuid">{9a0e1c62-0000-4000-8000-000000000001}</property>
  <property name="kdenlive:sequenceproperties.guides">[{"comment":"Act 1","pos":0,"type":0},{"comment":"Act 2","pos":120,"type":0}]</property>
  <track producer="producer0"/>
  <track producer="tractor0" hide="both"/>
  <track producer="tractor1"/>
  <track producer="tractor2"/>
  <transition id="transition0">
   <property name="a_track">0</property>
   <property name="b_track">1</property>
   <property name="mlt_service">mix</property>
   <property name="kdenlive_id">mix</property>
   <property name="internal_added">237</property>
   <property name="always_active">1</property>
  </transition>
  <transition id="transition1">
   <property name="a_track">0</property>
   <property name="b_track">2</property>
   <property name="mlt_service">qtblend</property>
   <property name="internal_added">237</property>
   <property name="always_active">1</property>
  </transition>
  <transition id="transition2" in="00:00:02.000" out="00:00:02.966">
   <property name="a_track">2</property>
   <property name="b_track">3</property>
   <property name="mlt_service">luma</property>
   <property name="kdenlive_id">wipe</property>
  </transition>
  <filter id="filter5">
   <property name="mlt_service">volume</property>
   <property name="internal_added">237</property>
  </filter>
 </tractor>
 <tractor id="tractor5" in="00:00:00.000" out="00:00:00.966">
  <property name="kdenlive:clipname">Teaser</property>
  <property name="kdenlive:folderid">9</property>
  <property name="kdenlive:uuid">{9a0e1c62-0000-4000-8000-000000000002}</property>
  <track producer="producer0"/>
  <track producer="tractor1"/>
 </tractor>
 <playlist id="main_bin">
  <property name="kdenlive:folder.-1.3">Selects</property>
  <property name="kdenlive:folder.-1.9">Sequences</property>
  <property name="kdenlive:docproperties.guides">[{"comment":"Act 1","pos":0,"type":0},{"comment":"Act 2","pos":120,"type":0}]</property>
  <property name="xml_retain">1</property>
  <entry producer="chain0" in="00:00:00.000" out="00:00:09.966"/>
  <entry producer="chain1" in="00:00:00.000" out="00:00:14.966"/>
  <entry producer="chain2" in="00:00:00.000" out="00:00:04.966"/>
  <entry producer="producer1" in="00:00:00.000" out="00:00:04.966"/>
  <entry producer="producer2" in="00:00:00.000" out="00:00:04.966"/>
  <entry producer="chain3" in="00:00:00.000" out="00:00:01.966"/>
  <entry producer="tractor3" in="00:00:00.000" out="00:00:08.966"/>
  <entry producer="tractor5" in="00:00:00.000" out="00:00:00.966"/>
 </playlist>
 <tractor id="tractor4" in="00:00:00.000" out="00:00:08.966">
  <property name="kdenlive:projectTractor">1</property>
  <track producer="tractor3"/>
 </tractor>
</mlt>
"#;

fn try_import(text: &str) -> (craft_timeline::Result<Imported>, Report) {
    let mut report = Report::default();
    let r = mlt::import_with_report_limit(text, &iopts(Some("/somewhere/else")), &mut report, Some(200));
    (r, report)
}

fn import_mlt(text: &str) -> (Imported, Report) {
    let (r, report) = try_import(text);
    (r.unwrap(), report)
}

fn only_sequence(imp: &Imported) -> &Sequence {
    assert_eq!(imp.sequences.len(), 1);
    imp.project.sequence(imp.sequences[0]).unwrap()
}

/// `(clip name, start frame, duration in frames, source in frame)` of a track's clips.
fn clips(items: &[TrackItem], rate: FrameRate) -> Vec<(String, i64, i64, i64)> {
    items
        .iter()
        .map(|c| (c.name.clone(), rate.frame_at(c.start), rate.frame_at(c.end()) - rate.frame_at(c.start), rate.frame_at(c.source_in)))
        .collect()
}

fn media_path(imp: &Imported, c: &TrackItem) -> String {
    match &imp.project.item(c.item).unwrap().kind {
        ItemKind::Media(m) => match &m.media {
            MediaRef::File { path } => path.clone(),
            MediaRef::Generator(g) => format!("{g:?}"),
        },
        other => panic!("not media: {other:?}"),
    }
}

fn c(name: &str, start: i64, dur: i64, src: i64) -> (String, i64, i64, i64) {
    (name.to_string(), start, dur, src)
}

#[trial]
fn kdenlive_project_two_video_tracks_one_audio_track() {
    let (imp, report) = import_mlt(PROJECT);
    let seq = only_sequence(&imp);
    let seq_item = imp.project.item(imp.sequences[0]).unwrap();
    assert_eq!(seq_item.name, "Main Edit");
    // the profile
    let rate = FrameRate::FPS_30;
    assert_eq!(seq.settings.frame_rate, rate);
    assert_eq!((seq.settings.width, seq.settings.height, seq.settings.par), (1920, 1080, (1, 1)));
    // the black background is not a track; tractor0 is audio (kdenlive:audio_track)
    assert_eq!((seq.video_tracks.len(), seq.audio_tracks.len()), (2, 1), "{report}");

    let v1 = &seq.video_tracks[0];
    assert_eq!(v1.name, "Picture");
    assert!(v1.enabled && !v1.locked);
    assert_eq!(clips(&v1.items, rate), vec![c("River", 0, 90, 30), c("City", 120, 60, 30)]);
    assert_eq!(media_path(&imp, &v1.items[0]), "/projects/river/footage/river.mp4", "relative to <mlt root>");
    assert_eq!(media_path(&imp, &v1.items[1]), "/projects/river/footage/city.mov", "the original, not its proxy");

    let v2 = &seq.video_tracks[1];
    assert_eq!(v2.name, "Video 2");
    assert!(v2.locked, "kdenlive:locked_track");
    // the title at 120 is a gap
    assert_eq!(clips(&v2.items, rate), vec![c("Red", 60, 30, 0)]);
    assert_eq!(media_path(&imp, &v2.items[0]), format!("{:?}", Generator::ColorMatte { color: [1.0, 0.0, 0.0, 1.0] }));

    let a1 = &seq.audio_tracks[0];
    assert_eq!(a1.name, "Audio 1");
    assert!(!a1.enabled, "hide=\"both\" on an audio track mutes it");
    assert_eq!(clips(&a1.items, rate), vec![c("River", 0, 90, 30), c("theme.wav", 120, 150, 0)]);
    assert_eq!(media_path(&imp, &a1.items[1]), "/library/music/theme.wav");
}

#[trial]
fn kdenlive_project_media_and_links() {
    let (imp, _) = import_mlt(PROJECT);
    let seq = only_sequence(&imp);
    let rate = FrameRate::FPS_30;
    let (v1, a1) = (&seq.video_tracks[0], &seq.audio_tracks[0]);
    // both halves of River: one media item, linked; the music is not linked to anything
    assert_eq!(a1.items[0].item, v1.items[0].item);
    assert!(v1.items[0].link.is_some());
    assert_eq!(a1.items[0].link, v1.items[0].link);
    assert_eq!(a1.items[1].link, None);
    assert_eq!(v1.items[1].link, None);

    // media: every file once (the bin's unused clip too), the red colour; no title
    let mut names: Vec<&str> = imp.project.items.values().filter(|i| i.as_media().is_some()).map(|i| i.name.as_str()).collect();
    names.sort_unstable();
    assert_eq!(names, ["Red", "city.mov", "river.mp4", "theme.wav", "unused.mp4"]);
    let river = imp.project.item(v1.items[0].item).and_then(|i| i.as_media()).unwrap();
    assert!(river.info.video.is_some() && !river.info.audio_streams.is_empty());
    assert_eq!(river.info.duration, rate.tick_of(300), "the producer's length");
    let theme = imp.project.item(a1.items[1].item).and_then(|i| i.as_media()).unwrap();
    assert!(theme.info.video.is_none(), "video_index -1");
}

#[trial]
fn kdenlive_project_report() {
    let (_, report) = import_mlt(PROJECT);
    // what was not imported is reported, Kdenlive's internal track plumbing is not
    for needle in [
        "transition \"wipe\" was not imported",
        "effect (filter) \"fadein\" was not imported",
        "title clip \"Opening\" at frame 120 was not imported",
        "title clip \"Opening\" in the bin was not imported",
        "2 timeline guide(s) were not imported",
        "the markers of 1 clip(s) were not imported",
        "1 bin folder(s) were not imported",
        "sequence \"Teaser\" was not imported",
    ] {
        assert!(report.mentions(needle), "{needle:?} missing from:\n{report}");
    }
    for plumbing in ["mix", "qtblend", "volume", "audiolevel"] {
        assert!(!report.mentions(&format!("\"{plumbing}\"")), "{plumbing} is reported:\n{report}");
    }
    assert_eq!(report.warnings().count(), 8, "{report}");
}

/// A document without Kdenlive properties: no profile (MLT's default, DV PAL), tracks as plain
/// playlists in a `<multitrack>`, audio by `hide="video"`, entries without in/out.
#[trial]
fn plain_mlt_document() {
    let doc = r#"<mlt>
 <producer id="bg"><property name="mlt_service">color</property><property name="resource">#ff000000</property></producer>
 <producer id="a"><property name="resource">/m/a.mp4</property><property name="length">100</property></producer>
 <producer id="a-sound"><property name="resource">/m/c.mp4</property><property name="video_index">-1</property></producer>
 <producer id="a-picture"><property name="resource">/m/c.mp4</property><property name="audio_index">-1</property></producer>
 <producer id="b" in="5" out="54"><property name="resource">/m/b.wav</property></producer>
 <playlist id="background"><entry producer="bg" in="0" out="99"/></playlist>
 <playlist id="v1"><entry producer="a"/><entry producer="a-sound" in="0" out="9"/><entry producer="a-picture" in="0" out="9"/></playlist>
 <playlist id="v2"><blank length="10"/><entry producer="a" in="10" out="19"/></playlist>
 <playlist id="a1"><entry producer="b"/></playlist>
 <playlist id="a2"><blank length="1:00.000"/><entry producer="b" in="00:00:00:00" out="00:00:00:24"/></playlist>
 <tractor id="t">
  <multitrack>
   <track producer="background"/>
   <track producer="v1"/>
   <track producer="v2" hide="both"/>
   <track producer="a1" hide="video"/>
   <track producer="a2" hide="video"/>
  </multitrack>
 </tractor>
</mlt>"#;
    let (imp, report) = import_mlt(doc);
    let seq = only_sequence(&imp);
    let rate = FrameRate::FPS_25;
    assert_eq!(seq.settings.frame_rate, rate);
    assert_eq!((seq.settings.width, seq.settings.height, seq.settings.par), (720, 576, (59, 54)));
    assert!(report.mentions("no <profile>"), "{report}");
    assert!(!report.has_warnings(), "{report}");
    assert_eq!(imp.project.item(imp.sequences[0]).unwrap().name, "Timeline");
    assert_eq!((seq.video_tracks.len(), seq.audio_tracks.len()), (2, 3));
    // an entry without in/out plays its producer from 0 to length - 1
    let (v1, sound) = (&seq.video_tracks[0].items, &seq.audio_tracks[0].items);
    assert_eq!(clips(v1, rate), vec![c("a.mp4", 0, 100, 0), c("c.mp4", 110, 10, 0)]);
    // v1 doesn't hide its sound: it is an audio track, linked to the picture; v2 hides both
    assert_eq!(clips(sound, rate), vec![c("a.mp4", 0, 100, 0), c("c.mp4", 100, 10, 0)]);
    assert!(v1[0].link.is_some() && v1[0].link == sound[0].link);
    // one file played by a producer of its sound and one of its picture is one item with both
    assert_eq!(v1[1].item, sound[1].item);
    let both = imp.project.item(v1[1].item).and_then(|i| i.as_media()).unwrap();
    assert!(both.info.has_video() && both.info.has_audio());
    assert_eq!(clips(&seq.video_tracks[1].items, rate), vec![c("a.mp4", 10, 10, 10)]);
    assert!(seq.video_tracks[0].enabled && !seq.video_tracks[1].enabled, "hide=\"both\" turns a video track off");
    // ... or its producer's own in/out; outside Kdenlive the audio tracks keep the document's order
    assert_eq!(clips(&seq.audio_tracks[1].items, rate), vec![c("b.wav", 0, 50, 5)]);
    assert_eq!(clips(&seq.audio_tracks[2].items, rate), vec![c("b.wav", 1500, 25, 0)]);
    assert!(seq.audio_tracks[1].enabled, "hide=\"video\" leaves the sound on");
    // the first track, all opaque black (`#AARRGGBB`), was the background: no media for it
    assert!(imp.project.items.values().filter_map(|i| i.as_media()).all(|m| matches!(m.media, MediaRef::File { .. })));
}

/// What a document without Kdenlive properties plays: its last tractor or playlist, not its bin.
/// Black at the bottom is a clip like any other there, except for Shotcut's `background`.
#[trial]
fn the_timeline_of_a_plain_document() {
    let doc = |id: &str, last: &str| {
        format!(
            r#"<mlt producer="main_bin">
 <producer id="k"><property name="mlt_service" value="color"/><property name="resource" value="black">white</property></producer>
 <producer id="a"><property name="resource" value="/m/a.mp4"/></producer>
 <playlist id="{id}"><entry producer="k" in="0" out="9"/></playlist>
 <playlist id="over"><entry producer="a" in="0" out="4"/></playlist>
 <tractor id="t"><track producer="{id}"/><track producer="over" hide="audio"/></tractor>
 {last}
 <playlist id="main_bin"><entry producer="a" in="0" out="1"/></playlist>
</mlt>"#
        )
    };
    let video = |doc: &str, lost: Option<&str>| {
        let (imp, report) = import_mlt(doc);
        assert_eq!(report.has_warnings(), lost.is_some(), "{report}");
        assert!(lost.is_none_or(|l| report.mentions(l)), "{report}");
        only_sequence(&imp).video_tracks.iter().map(|t| clips(&t.items, FrameRate::FPS_25)).collect::<Vec<_>>()
    };
    let over = vec![c("a.mp4", 0, 5, 0)];
    assert_eq!(video(&doc("under", ""), None), [vec![c("Color", 0, 10, 0)], over.clone()]);
    assert_eq!(video(&doc("background", ""), None), [over]);
    let last = r#"<playlist id="last"><entry producer="a" in="0" out="7"/></playlist>"#;
    assert_eq!(video(&doc("under", last), Some("sequence \"t\" was not imported")), [vec![c("a.mp4", 0, 8, 0)]]);
}

/// What a wrapper hides stays hidden on the tracks inside it, and what one playlist of a track
/// hides stays hidden on that playlist's clips.
#[trial]
fn hidden_by_a_wrapper_or_by_one_playlist() {
    let doc = |wrapper: &str| {
        format!(
            r#"<mlt>
 <producer id="a"><property name="resource">/m/a.mp4</property></producer>
 <playlist id="p0"><entry producer="a" in="0" out="9"/></playlist>
 <playlist id="p1"><blank length="10"/><entry producer="a" in="0" out="9"/></playlist>
 <tractor id="track"><track producer="p0" hide="audio"/><track producer="p1" hide="video"/></tractor>
 <tractor id="seq"><track producer="track"/><track producer="p0" hide="video"/></tractor>
 <tractor id="project"><track producer="seq"{wrapper}/></tractor>
</mlt>"#
        )
    };
    let shown = |doc: &str| {
        let (imp, _) = import_mlt(doc);
        let on = |tracks: &[Track]| tracks.iter().map(|t| t.items.iter().map(|c| t.enabled && c.enabled).collect()).collect::<Vec<Vec<bool>>>();
        let seq = only_sequence(&imp);
        (on(&seq.video_tracks), on(&seq.audio_tracks))
    };
    assert_eq!(shown(&doc("")), (vec![vec![true, false]], vec![vec![false, true], vec![true]]));
    // the second track then hides both: a video track that is off
    let (video, audio) = shown(&doc(r#" hide="audio""#));
    assert_eq!(video, [vec![true, false], vec![false]]);
    assert!(audio.iter().flatten().all(|on| !on), "{audio:?}");
}

/// Edit points on a producer inside an entry or a playlist are that entry's: another entry that
/// names the producer has its own, or plays all of the media. The bin takes producers written in
/// place too.
#[trial]
fn producers_written_in_place() {
    let doc = r#"<mlt producer="main_bin">
 <playlist id="main_bin">
  <entry><producer id="b0"><property name="resource">/m/entry.mp4</property></producer></entry>
  <producer id="b1"><property name="resource">/m/place.mp4</property></producer>
  <playlist id="inner"><entry producer="b1"/></playlist>
 </playlist>
 <playlist id="p0">
  <entry><producer id="a" in="100" out="149"><property name="resource">/m/a.mp4</property><property name="length">200</property></producer></entry>
  <entry producer="a" out="99"/>
  <producer id="b" in="25" out="78"><property name="resource">/m/b.mp4</property><property name="length">300</property></producer>
  <entry producer="b"/>
  <tractor in="0" out="49"><track producer="b"/></tractor>
  <playlist out="9"><entry producer="b"/></playlist>
  <entry producer="b" out="4"/>
 </playlist>
 <tractor id="t"><track producer="p0"/></tractor>
</mlt>"#;
    let (imp, report) = import_mlt(doc);
    assert_eq!(
        clips(&only_sequence(&imp).video_tracks[0].items, FrameRate::FPS_25),
        vec![c("a.mp4", 0, 50, 100), c("a.mp4", 50, 100, 0), c("b.mp4", 150, 54, 25), c("b.mp4", 204, 300, 0), c("b.mp4", 564, 5, 0)],
        "{report}"
    );
    // a timeline written in place is a gap of its length
    for at in [504, 554] {
        assert!(report.mentions(&format!("at frame {at} was not imported (left as a gap)")), "{at}:\n{report}");
    }
    assert!(report.mentions("sequence \"inner\" was not imported"), "{report}");
    let mut media: Vec<&str> = imp.project.items.values().filter(|i| i.as_media().is_some()).map(|i| i.name.as_str()).collect();
    media.sort_unstable();
    assert_eq!(media, ["a.mp4", "b.mp4", "entry.mp4", "place.mp4"], "{report}");
}

/// Producers that play another document or draw a title from a file are not that file's media.
/// Timelines the document has but doesn't play are named in the report, those it plays are not.
#[trial]
fn documents_titles_and_timelines_not_played() {
    let doc = r#"<mlt>
 <producer id="a"><property name="resource">/m/a.mp4</property></producer>
 <producer id="doc"><property name="mlt_service">xml</property><property name="resource">/m/nested.mlt</property></producer>
 <producer id="text"><property name="mlt_service">pango</property><property name="resource">/m/title.txt</property></producer>
 <playlist id="p0"><entry producer="doc" in="0" out="9"/><entry producer="text" in="0" out="9"/><entry producer="a" in="0" out="9"/></playlist>
 <playlist id="alone"><entry producer="a" in="0" out="9"/></playlist>
 <tractor id="first"><track producer="p0"/></tractor>
 <tractor id="seq"><track producer="p0"/></tractor>
 <tractor id="project"><track producer="seq"/></tractor>
</mlt>"#;
    let (imp, report) = import_mlt(doc);
    assert_eq!(clips(&only_sequence(&imp).video_tracks[0].items, FrameRate::FPS_25), vec![c("a.mp4", 20, 10, 0)], "{report}");
    assert!(report.mentions("nested timeline \"nested.mlt\" at frame 0") && report.mentions("title clip \"title.txt\" at frame 10"), "{report}");
    for id in ["first", "alone"] {
        assert!(report.mentions(&format!("sequence \"{id}\" was not imported")), "{id}:\n{report}");
    }
    for id in ["seq", "project", "p0"] {
        assert!(!report.mentions(&format!("sequence \"{id}\"")), "{id}:\n{report}");
    }
}

/// A producer picks a stream by `astream` before `audio_index`. The shared model has no stream, so
/// clips that don't all play a file's first are reported; so is an image sequence, which is no file.
#[trial]
fn sound_streams_and_image_sequences() {
    let import = |a: &str, b: &str| {
        import_mlt(&format!(
            r#"<mlt>
 <producer id="a"><property name="resource">/m/a.mov</property>{a}</producer>
 <producer id="b"><property name="resource">/m/a.mov</property>{b}</producer>
 <playlist id="p0"><entry producer="a" in="0" out="9"/><entry producer="b" in="0" out="9"/></playlist>
 <tractor id="t"><track producer="p0"/></tractor>
</mlt>"#
        ))
    };
    let index = |n: &str| format!(r#"<property name="audio_index">{n}</property>"#);
    let nth = |n: &str| format!(r#"<property name="astream">{n}</property>"#);
    for (a, b, lost) in [
        (index("1"), index("2"), true),
        (index("1"), index("1"), false),
        (index("1"), String::new(), false),
        (String::new(), index("2"), true),
        (nth("0"), index("1"), false),
        (nth("0"), nth("0"), false),
        (nth("1"), nth("1"), true),
        // the same number of another count
        (nth("1"), index("1"), true),
        // `astream` wins, and turns the sound off
        (index("1"), index("2") + &nth("-1"), false),
    ] {
        let (imp, report) = import(&a, &b);
        assert_eq!(report.mentions("which sound stream clips of \"a.mov\" play was not imported"), lost, "{a} {b}:\n{report}");
        let sounds = only_sequence(&imp).audio_tracks[0].items.len();
        assert_eq!(sounds, if b.contains("-1") { 1 } else { 2 }, "{a} {b}:\n{report}");
    }

    let sequences = r#"<mlt>
 <producer id="all"><property name="mlt_service">qimage</property><property name="resource">/shots/.all.png</property></producer>
 <producer id="count"><property name="mlt_service">pixbuf</property><property name="resource">/shots/f_%04d.png?begin=1001</property></producer>
 <producer id="still"><property name="mlt_service">qimage</property><property name="resource">/shots/100%20done.png</property></producer>
 <producer id="proxied"><property name="mlt_service">avformat</property><property name="resource">/proxy/1.mkv</property><property name="kdenlive:proxy">/proxy/1.mkv</property><property name="kdenlive:originalurl">/more/.all.jpg</property></producer>
 <playlist id="p0"><entry producer="all" in="0" out="9"/><entry producer="count" in="0" out="9"/><entry producer="still" in="0" out="9"/><entry producer="proxied" in="0" out="9"/></playlist>
 <tractor id="t"><track producer="p0"/></tractor>
</mlt>"#;
    let (imp, report) = import_mlt(sequences);
    assert_eq!(clips(&only_sequence(&imp).video_tracks[0].items, FrameRate::FPS_25), vec![c("100%20done.png", 20, 10, 0)], "{report}");
    for lost in ["\".all.png\" at frame 0", "\"f_%04d.png?begin=1001\" at frame 10", "\".all.jpg\" at frame 30"] {
        assert!(report.mentions(&format!("image sequence {lost}")), "{lost}:\n{report}");
    }
}

/// Media that cannot be found or used leaves a gap and a report entry; the rest of the track
/// keeps its timing.
#[trial]
fn missing_media_and_unusable_entries() {
    let doc = r#"<?xml version="1.0"?>
<mlt producer="main_bin">
 <profile width="1280" height="720" frame_rate_num="25" frame_rate_den="1"/>
 <chain id="c0"><property name="resource">/m/a.mp4</property><property name="kdenlive:clipname">A</property></chain>
 <chain id="c1"><property name="mlt_service">avformat</property></chain>
 <producer id="tw"><property name="mlt_service">timewarp</property><property name="resource">2:/m/a.mp4</property><property name="kdenlive:clipname">Fast</property></producer>
 <producer id="odd" in="2" out="later"><property name="resource">/m/odd.mp4</property><property name="length">12</property></producer>
 <producer id="nest"><property name="resource">&lt;tractor&gt;</property><property name="kdenlive:clipname">Nest</property></producer>
 <chain id="spare"><property name="resource">/m/spare.mp4</property><property name="length">soon</property></chain>
 <playlist id="main_bin"><entry producer="c0"/><entry producer="c1"/><entry producer="spare"/></playlist>
 <playlist id="p0">
  <entry producer="ghost" in="0" out="24"/>
  <entry producer="c1" in="0" out="9"/>
  <entry producer="tw" in="0" out="9"/>
  <entry producer="c0" in="0" out="24"/>
  <entry producer="c0" in="10" out="5"/>
  <entry producer="c0"/>
  <blank length="soon"/>
  <entry producer="nest" in="0" out="4"/>
  <entry producer="c0" in="0" out="4"/>
  <entry producer="odd" in="soon" out="1:2:3:4:5"/>
  <entry producer="odd" in=" " out="2"/>
 </playlist>
 <tractor id="t0"><track producer="p0"/><track producer="nowhere"/></tractor>
</mlt>"#;
    let (imp, report) = import_mlt(doc);
    let seq = only_sequence(&imp);
    let rate = FrameRate::FPS_25;
    assert_eq!(
        clips(&seq.video_tracks[0].items, rate),
        vec![c("A", 45, 25, 0), c("A", 75, 5, 0), c("odd.mp4", 80, 10, 2), c("odd.mp4", 90, 1, 2)],
        "{report}"
    );
    for needle in [
        "a clip at frame 0 plays \"ghost\", which the document does not define: left as a gap",
        "clip without a media file \"c1\" at frame 25 was not imported",
        "clip without a media file \"c1\" in the bin was not imported",
        "speed-changed clip (timewarp) \"Fast\" at frame 35 was not imported",
        "a clip at frame 70 ends (out 5) before it starts (in 10) and was skipped",
        "a clip at frame 70 has no out point and was skipped",
        "a blank at frame 70 has no valid length",
        "nested timeline \"Nest\" at frame 70 was not imported",
        "a track plays \"nowhere\", which the document does not define",
        "the in point of clip \"odd.mp4\" at frame 80 can't be read: its media's own was used",
        "the out point of clip \"odd.mp4\" at frame 80 can't be read: its media's own was used",
        "the \"out\" of \"odd.mp4\" can't be read and was ignored",
        "the in point of clip \"odd.mp4\" at frame 90 can't be read",
        "the \"length\" of \"spare.mp4\" can't be read and was ignored",
    ] {
        assert!(report.mentions(needle), "{needle:?} missing from:\n{report}");
    }
}

#[trial]
fn malformed_documents_are_errors() {
    let err = |text: &str| try_import(text).0.unwrap_err();
    assert!(matches!(err("this is not XML"), Error::Parse { .. }));
    assert!(matches!(err("<mlt><producer id=\"a\"></mlt>"), Error::Parse { .. }));
    let e = err("<xmeml version=\"4\"/>");
    assert!(e.to_string().contains("not <mlt>"), "{e}");
    assert_eq!(err("<mlt><producer id=\"a\"/></mlt>"), Error::Empty);
    // a bin and no timeline: the bin's clips are not a track
    let inside = "<entry><tractor id=\"t\"><track producer=\"a\"/></tractor></entry><entry><playlist id=\"p\"/></entry>";
    for property in ["", "<property name=\"kdenlive:docproperties.version\">1.1</property>", inside] {
        let bin = format!("<playlist id=\"main_bin\">{property}<entry producer=\"a\" in=\"0\" out=\"9\"/></playlist>");
        let doc = format!("<mlt producer=\"main_bin\"><producer id=\"a\"><property name=\"resource\">/m/a.mp4</property></producer>{bin}</mlt>");
        assert_eq!(err(&doc), Error::Empty);
    }
    assert!(matches!(err(""), Error::Parse { .. }));
}

/// Hostile numbers and structures: no panic, an import with warnings.
#[trial]
fn hostile_values_and_cycles() {
    let hostile = r#"<mlt producer="a">
 <profile width="-5" height="99999999" frame_rate_num="0" frame_rate_den="0" sample_aspect_num="0" sample_aspect_den="-1"/>
 <producer id="p" in="99999999999999999999" out="-1"><property name="resource">/m/p.mp4</property><property name="length">999999999999999999</property></producer>
 <producer id="q"><property name="resource">/m/q.mp4</property><property name="mlt_service">color</property></producer>
 <playlist id="pl">
  <entry producer="p" in="00:00:99999999999999.5" out="1"/>
  <entry producer="p" in="00:59:59;29" out="99:99:99:99"/>
  <entry producer="q" in="0" out="1"/>
  <blank length="999999999999999999"/>
  <entry producer="p" in="0" out="9"/>
 </playlist>
 <playlist id="pl2">
  <entry producer="p" in="0" out="999999999999999999"/>
  <entry producer="p" in="0" out="9"/>
 </playlist>
 <tractor id="a"><track producer="b"/></tractor>
 <tractor id="b"><track producer="a"/></tractor>
 <tractor id="self"><track producer="self"/></tractor>
</mlt>"#;
    let (imp, report) = import_mlt(hostile);
    assert_eq!(imp.sequences.len(), 1);
    assert!(report.mentions("frame rate is missing or out of range") && report.mentions("frame size is missing or out of range"), "{report}");
    assert!(report.mentions("nested timeline"), "{report}");

    // the playlists on a real timeline: what lies past 30 days is dropped, the rest kept
    let long = hostile
        .replace(r#"<tractor id="a"><track producer="b"/></tractor>"#, r#"<tractor id="a"><track producer="pl"/><track producer="pl2"/></tractor>"#);
    let (imp, report) = import_mlt(&long);
    let seq = only_sequence(&imp);
    let rate = FrameRate::FPS_25;
    // 00:59:59;29 (no drop-frame at 25 fps) to 99:99:99:99, then the colour that is not one (black)
    assert_eq!(clips(&seq.video_tracks[0].items, rate), vec![c("p.mp4", 0, 8_971_071, 90_004), c("Color", 8_971_071, 2, 0)], "{report}");
    assert!(seq.video_tracks[1].items.is_empty(), "{report}");
    assert!(report.mentions("runs past 30 days") && report.mentions("is not understood: read as black"), "{report}");
    assert!(report.mentions("ends (out 1) before it starts"), "{report}");

    // an out point near i64::MAX (its length overflowed), and media played past 30 days
    let far = r#"<mlt><profile width="640" height="480" frame_rate_num="1" frame_rate_den="1"/>
 <producer id="p"><property name="resource">/m/p.mp4</property></producer>
 <playlist id="pl"><entry producer="p" in="9999999" out="9999999"/><entry producer="p" in="0" out="2562047788015215:30:07"/></playlist>
 <tractor id="t"><track producer="pl"/></tractor>
</mlt>"#;
    let (imp, report) = import_mlt(far);
    assert!(only_sequence(&imp).video_tracks[0].items.is_empty(), "{report}");
    assert!(report.mentions("plays its media past 30 days") && report.mentions("runs past 30 days"), "{report}");

    // a chain of wrapper tractors deeper than the importer looks: stops, reports, no recursion
    let mut deep = String::from(
        "<mlt><producer id=\"m\"><property name=\"resource\">/m/m.mp4</property></producer><playlist id=\"pl\"><entry producer=\"m\" in=\"0\" out=\"9\"/></playlist><tractor id=\"t0\"><track producer=\"pl\"/><track producer=\"pl\"/></tractor>",
    );
    for i in 1..=500 {
        deep.push_str(&format!("<tractor id=\"t{i}\"><track producer=\"t{}\"/></tractor>", i - 1));
    }
    deep.push_str("</mlt>");
    let (imp, report) = import_mlt(&deep);
    assert_eq!(imp.sequences.len(), 1);
    assert!(report.mentions("nested timeline"), "{report}");
}

/// Truncations and byte changes of the main document are read or refused, without a panic.
#[trial]
fn truncated_and_corrupted_documents_never_panic() {
    let bytes = PROJECT.as_bytes();
    let run = |b: &[u8]| drop(try_import(&craft_timeline::decode_text(b)));
    for cut in (0..bytes.len()).step_by(37) {
        run(&bytes[..cut]);
    }
    // xorshift: reproducible positions and values
    let mut x: u64 = 0x9e37_79b9_7f4a_7c15;
    let mut next = || {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        x
    };
    let swaps: &[u8] = b"<>\"/=0123456789:;.,-x \n&";
    for _ in 0..400 {
        let mut b = bytes.to_vec();
        for _ in 0..1 + next() % 8 {
            let at = (next() % b.len() as u64) as usize;
            b[at] = swaps[(next() % swaps.len() as u64) as usize];
        }
        run(&b);
    }
}

/// A small document whose tracks all play one long playlist can't multiply it into an import
/// without bound: tracks are read until the limit, and the rest reported.
#[trial]
fn a_playlist_played_by_many_tracks_is_bounded() {
    const CLIPS: usize = 3_000;
    let mut doc = String::from(r#"<mlt><producer id="p"><property name="resource">/m/p.mp4</property></producer><playlist id="pl">"#);
    doc.push_str(&r#"<entry producer="p" in="0" out="1"/>"#.repeat(CLIPS));
    doc.push_str(r#"</playlist><tractor id="t">"#);
    doc.push_str(&r#"<track producer="pl"/>"#.repeat(200));
    doc.push_str("</tractor></mlt>");
    let (imp, report) = import_mlt(&doc);
    let seq = only_sequence(&imp);
    assert!(!seq.video_tracks.is_empty() && seq.video_tracks.len() < 100, "{} tracks", seq.video_tracks.len());
    assert!(seq.video_tracks.iter().all(|t| t.items.len() == CLIPS), "a track is read whole or not at all");
    assert!(report.mentions("the rest were skipped"), "{report}");

    // a longer playlist played once is the document's own size, and read whole
    let clips = 100_001;
    let long = format!(
        r#"<mlt><producer id="p"><property name="resource">/m/p.mp4</property></producer><playlist id="pl">{}</playlist></mlt>"#,
        r#"<entry producer="p" in="0" out="1"/>"#.repeat(clips)
    );
    let (imp, report) = import_mlt(&long);
    assert_eq!(only_sequence(&imp).video_tracks[0].items.len(), clips, "{report}");

    // every media path has a copy of the document's root: one no folder can have is not used
    let rooted = format!(
        r#"<mlt root="/{}"><producer id="p"><property name="resource">a.mp4</property></producer><playlist id="pl"><entry producer="p" in="0" out="1"/></playlist></mlt>"#,
        "r".repeat(100_000)
    );
    let (imp, report) = import_mlt(&rooted);
    let media = imp.project.items.values().find_map(|i| i.as_media()).unwrap();
    assert!(matches!(&media.media, MediaRef::File { path } if path.ends_with("a.mp4") && path.len() < 1_000), "{:?}", media.media);
    assert!(report.mentions("root folder is too long"), "{report}");

    // nor is one a folder could have, when the files that would each get a copy are too many
    let files = 20_000;
    let crowded = format!(
        r#"<mlt root="/{}"><producer id="p"><property name="resource">a.mp4</property></producer>{}<playlist id="pl"><entry producer="p" in="0" out="1"/></playlist></mlt>"#,
        "r".repeat(4_000),
        "<producer/>".repeat(files)
    );
    let (imp, report) = import_mlt(&crowded);
    assert!(media_path(&imp, &only_sequence(&imp).video_tracks[0].items[0]).len() < 1_000);
    assert!(report.mentions("root folder is too long"), "{report}");

    // every clip has a copy of its producer's name, and every track of its playlist's
    let named = format!(
        r#"<mlt><producer id="p"><property name="resource">/m/{0}.mp4</property></producer><playlist id="pl"><property name="kdenlive:track_name">{0}</property><entry producer="p" in="0" out="1"/></playlist></mlt>"#,
        "é".repeat(100_000)
    );
    let (imp, _) = import_mlt(&named);
    let track = &only_sequence(&imp).video_tracks[0];
    assert!(track.items[0].name.len() < 2_000 && track.name.len() < 2_000, "{} {}", track.items[0].name.len(), track.name.len());
}

/// Two playlists of one Kdenlive track that overlap (a same-track mix): the later clip goes to a
/// track of its own, with a report entry. Past the import's track limit, tracks and such clips are
/// skipped and reported.
#[trial]
fn same_track_mixes_and_the_track_limit() {
    let mix = r#"<mlt>
 <chain id="c0"><property name="resource">/m/a.mp4</property><property name="kdenlive:clipname">A</property></chain>
 <playlist id="p0"><entry producer="c0" in="0" out="49"/></playlist>
 <playlist id="p1"><blank length="40"/><entry producer="c0" in="0" out="19"/></playlist>
 <tractor id="track"><track producer="p0"/><track producer="p1"/></tractor>
 <tractor id="seq"><track producer="track" hide="both"/><track producer="track"/></tractor>
</mlt>"#;
    let (imp, report) = import_mlt(mix);
    let seq = only_sequence(&imp);
    let rate = FrameRate::FPS_25;
    // each track keeps its first clip; the overlapping one gets a track right above, as hidden as its own
    let tracks: Vec<_> = seq.video_tracks.iter().map(|t| (t.enabled, clips(&t.items, rate))).collect();
    let (first, second) = (vec![c("A", 0, 50, 0)], vec![c("A", 40, 20, 0)]);
    assert_eq!(tracks, [(false, first.clone()), (false, second.clone()), (true, first), (true, second)], "{report}");
    assert!(report.mentions("clip \"A\" at frame 40 overlaps another on its track (a same-track mix): put on Video 2"), "{report}");

    // 255 tracks, the overlapping Kdenlive track, then 4 more: 256 tracks, the rest reported
    let mut many = String::from(
        r#"<mlt><chain id="c0"><property name="resource">/m/a.mp4</property></chain><playlist id="one"><entry producer="c0" in="0" out="9"/></playlist>"#,
    );
    many.push_str(r#"<playlist id="p0"><entry producer="c0" in="0" out="49"/></playlist><playlist id="p1"><blank length="40"/><entry producer="c0" in="0" out="19"/></playlist>"#);
    many.push_str(r#"<tractor id="track"><track producer="p0"/><track producer="p1"/></tractor><tractor id="seq">"#);
    many.push_str(&r#"<track producer="one"/>"#.repeat(255));
    many.push_str(r#"<track producer="track"/>"#);
    many.push_str(&r#"<track producer="one"/>"#.repeat(4));
    many.push_str("</tractor></mlt>");
    let (imp, report) = import_mlt(&many);
    let seq = only_sequence(&imp);
    assert_eq!(seq.video_tracks.len(), 256, "{report}");
    assert_eq!(clips(&seq.video_tracks[255].items, rate), vec![c("a.mp4", 0, 50, 0)]);
    assert!(report.mentions("MLT Video tracks beyond 256 were skipped"), "{report}");
    assert!(report.mentions("and was skipped: no room within the 256-track import limit"), "{report}");
}
