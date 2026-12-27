use craft_captions::{Document, Format, FrameRate, TICKS_PER_SECOND, Tick, parse};

fn read(params: &str, begin: &str, end: &str) -> Document {
    let xml = format!(
        r#"<tt xmlns="http://www.w3.org/ns/ttml" xmlns:ttp="http://www.w3.org/ns/ttml#parameter" {params}><body><div><p begin="{begin}" end="{end}">Hello</p></div></body></tt>"#
    );
    parse(xml.as_bytes(), Format::Ttml).unwrap()
}

const FILM: &str = r#"ttp:frameRate="24" ttp:frameRateMultiplier="1000 1001""#;
const NTSC: &str = r#"ttp:frameRate="30" ttp:frameRateMultiplier="1000 1001""#;

/// SMPTE time codes name frames: a caption an hour in lands on the frame its label counts to, not
/// 3.6 s before it. Drop-frame labels skip two a minute, except every tenth.
#[test]
fn smpte_time_codes_land_on_the_frames_they_name() {
    let (film, ntsc) = (FrameRate::FPS_23_976, FrameRate::FPS_29_97);
    let rows = [
        (FILM, r#"ttp:timeBase="smpte""#, "01:00:00:12", film.tick_of(86_412)),
        (FILM, r#"ttp:timeBase="smpte" ttp:dropMode="nonDrop""#, "01:00:00", film.tick_of(86_400)),
        (NTSC, r#"ttp:timeBase="smpte" ttp:dropMode="nonDrop""#, "01:00:00:00", ntsc.tick_of(108_000)),
        (NTSC, r#"ttp:timeBase="smpte" ttp:dropMode="dropNTSC""#, "00:01:00:02", ntsc.tick_of(1800)),
        (NTSC, r#"ttp:timeBase="smpte" ttp:dropMode="dropNTSC""#, "00:10:00:00", ntsc.tick_of(17_982)),
        (NTSC, r#"ttp:timeBase="smpte" ttp:dropMode="dropNTSC""#, "01:00:00:00", ntsc.tick_of(107_892)),
        // the media time base's clock is real time, whatever the frame rate and drop mode
        (NTSC, r#"ttp:timeBase="media" ttp:dropMode="dropNTSC""#, "01:00:00:00", Tick(3600 * TICKS_PER_SECOND)),
        (FILM, "", "01:00:00:00", Tick(3600 * TICKS_PER_SECOND)),
    ];
    for (rate, base, begin, want) in rows {
        let doc = read(&format!("{rate} {base}"), begin, "02:00:00:00");
        assert_eq!(doc.cues.first().map(|c| c.start), Some(want), "{rate} {base} {begin}");
        assert!(doc.warnings.is_empty(), "{:?}", doc.warnings);
    }
}

/// A time code and the frame count it stands for are the same time, also at a rate whose frames do
/// not fall on whole ticks.
#[test]
fn a_time_code_is_the_time_of_its_frame_count() {
    for multiplier in ["1000 1001", "999 1000"] {
        for (drop, label, count) in [
            ("nonDrop", "00:00:01:01", "31f"),
            ("nonDrop", "00:00:59:29", "1799f"),
            ("nonDrop", "01:00:00:12", "108012f"),
            ("dropNTSC", "00:01:00:03", "1801f"),
        ] {
            let params = format!(r#"ttp:frameRate="30" ttp:frameRateMultiplier="{multiplier}" ttp:timeBase="smpte" ttp:dropMode="{drop}""#);
            let start = |begin: &str| read(&params, begin, "02:00:00:00").cues.first().map(|c| c.start);
            assert!(start(count).is_some());
            assert_eq!(start(label), start(count), "{params} {label}");
        }
    }
}

/// A label too far out for a tick count is reported, not placed at the end of time.
#[test]
fn an_overflowing_time_code_is_a_bad_time() {
    let doc = read(&format!(r#"{FILM} ttp:timeBase="smpte""#), "00:00:01:00", "999999:00:00:00");
    assert!(doc.cues.is_empty());
    assert!(doc.warnings.iter().any(|w| w.contains("999999:00:00:00")), "{:?}", doc.warnings);
}

/// Drop-frame PAL is not read: the import says so rather than drifting silently.
#[test]
fn an_unsupported_drop_mode_is_reported() {
    let doc = read(r#"ttp:frameRate="30" ttp:timeBase="smpte" ttp:dropMode="dropPAL""#, "00:00:01:00", "00:00:02:00");
    assert!(doc.warnings.iter().any(|w| w.contains("dropPAL")), "{:?}", doc.warnings);
}

/// Only the parameter namespace's `timeBase` and `dropMode` select time codes; an extension's
/// attributes of those names do not, whichever comes first.
#[test]
fn a_foreign_time_base_or_drop_mode_is_ignored() {
    let ntsc = FrameRate::FPS_29_97;
    let foreign = r#"xmlns:x="urn:example" x:timeBase="smpte" x:dropMode="dropNTSC""#;
    let doc = read(&format!("{foreign} {NTSC}"), "01:00:00:00", "02:00:00:00");
    assert_eq!(doc.cues[0].start, Tick(3600 * TICKS_PER_SECOND));
    let doc = read(
        &format!(r#"xmlns:x="urn:example" x:timeBase="media" x:dropMode="dropNTSC" {NTSC} ttp:timeBase="smpte" ttp:dropMode="nonDrop""#),
        "01:00:00:00",
        "02:00:00:00",
    );
    assert_eq!(doc.cues[0].start, ntsc.tick_of(108_000));
    // the drafts' parameter namespace counts too
    let xml = r#"<tt xmlns="http://www.w3.org/2006/10/ttaf1" xmlns:p="http://www.w3.org/2006/10/ttaf1#parameter" p:frameRate="30" p:frameRateMultiplier="1000 1001" p:timeBase="smpte"><body><div><p begin="01:00:00:00" end="02:00:00:00">Hello</p></div></body></tt>"#;
    assert_eq!(parse(xml.as_bytes(), Format::Ttml).unwrap().cues[0].start, ntsc.tick_of(108_000));
}
