//! A caption at the start of an MCC with a packet on every frame.

use craft_captions::{Cue, Document, Format, mcc, parse};

/// A padded MCC (one packet per video frame from frame 0) has no frames before its first one to
/// load a caption in. A CEA-608 pop-on caption that starts there would show only once its load,
/// two characters a frame, is done, so it is painted on from its start frame instead. The sparse
/// file, which a reader does not line up with video frames, keeps loading it first.
#[test]
fn padded_mcc_paints_a_caption_at_frame_zero_from_its_start() {
    let text = "A caption at the In point, long enough to load";
    let cues = vec![
        Cue { start: mcc::RATE.tick_of(0), end: mcc::RATE.tick_of(90), text: text.into(), ..Default::default() },
        Cue { start: mcc::RATE.tick_of(150), end: mcc::RATE.tick_of(210), text: "Later".into(), ..Default::default() },
    ];
    let doc = Document { cues, ..Default::default() };
    let first_shown = |mcc_text: &str| {
        let back = parse(mcc_text.as_bytes(), Format::Mcc).unwrap();
        // the writer wraps the text into rows of 32 columns
        let texts: Vec<String> = back.cues.iter().map(|c| c.text.replace('\n', " ")).collect();
        assert_eq!(texts, [text, "Later"], "one caption each, read back whole");
        assert_eq!(back.cues[1], doc.cues[1], "the next caption keeps its frames");
        assert_eq!(back.cues[0].end, doc.cues[0].end);
        mcc::RATE.frame_at(back.cues[0].start)
    };
    for drop_frame in [true, false] {
        let padded = first_shown(&mcc::write_padded(&doc, drop_frame, true, false, 300, "test"));
        let sparse = first_shown(&mcc::write_with(&doc, drop_frame, true, false, "test"));
        assert!(padded < sparse / 2, "padded shows it from frame {padded}, sparse from {sparse}");
    }
    // a caption that leaves room for its load is loaded and shown on its start frame either way
    let late = Document {
        cues: doc.cues.iter().map(|c| Cue { start: c.start + mcc::RATE.tick_of(60), end: c.end + mcc::RATE.tick_of(60), ..c.clone() }).collect(),
        ..Default::default()
    };
    let padded = parse(mcc::write_padded(&late, true, true, false, 400, "test").as_bytes(), Format::Mcc).unwrap();
    let frames = |cues: &[Cue]| cues.iter().map(|c| (c.start, c.end, c.text.replace('\n', " "))).collect::<Vec<_>>();
    assert_eq!(frames(&padded.cues), frames(&late.cues));
}
