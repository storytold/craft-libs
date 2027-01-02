//! LRC lyrics: detection next to the other start-time formats, and hostile input.

use craft_captions::{Format, MAX_CUES, detect, parse};

#[test]
fn lrc_is_detected_by_content_and_does_not_take_other_formats() {
    let lrc = b"[ti:Song]\n[ar:Someone]\n[00:01.00]First\n[00:03.50]Second\n";
    assert_eq!(detect(lrc, None), Some(Format::Lrc));
    assert_eq!(detect(lrc, Some("lrc")), Some(Format::Lrc));
    assert_eq!(detect(b"\xef\xbb\xbf[00:01.00]Only lyrics\n", Some("txt")), Some(Format::Lrc));
    // the bracketed formats around it keep their own detection
    assert_eq!(detect(b"[10][35]MPL2 text\n", None), Some(Format::Mpl2));
    assert_eq!(detect(b"[Script Info]\nScriptType: v4.00+\n", None), Some(Format::Ass));
    // song tags alone are no lyrics to detect
    assert_eq!(detect(b"[ti:Song]\n[ar:Someone]\n", None), None);
}

/// Hostile LRC: huge numbers, endless tags and unclosed brackets read or are refused, never panic,
/// and times stay inside what a cue can hold.
#[test]
fn hostile_lrc_reads_without_overflow() {
    let inputs = [
        "[999999999:59.999]x\n".to_string(),
        format!("[offset:-999999999]\n[{}:00.00]x\n", 9999 * 60),
        "[offset:+999999999]\n[00:01.00]x\n".to_string(),
        format!("{}x\n", "[00:01.00]".repeat(10_000)),
        format!("[00:01.00]{}\n", "<".repeat(10_000)),
        format!("[00:01.00]{}\n", "<00:01.00".repeat(5_000)),
        format!("{}\n", "[".repeat(10_000)),
        "[00:01.0000]x\n[00:60.00]y\n[-1:00.00]z\n[length:99999999:00]\n".to_string(),
    ];
    for input in &inputs {
        if let Ok(doc) = parse(input.as_bytes(), Format::Lrc) {
            assert!(doc.cues.len() <= MAX_CUES);
            for c in &doc.cues {
                assert!(c.start.0 >= 0 && c.end > c.start, "{c:?} from {:?}", input.chars().take(40).collect::<String>());
            }
        }
    }
}
