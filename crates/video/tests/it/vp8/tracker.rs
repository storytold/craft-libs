//! HeaderTracker parity with Decoder::is_disposable: the tracker is fed the same frames a real
//! decoder decodes, and must predict disposability exactly as the decoder does at each point.

use super::common;

use craft_video::vp8::{Decoder, Error, HeaderTracker};

/// Before each decode the tracker's prediction must equal the decoder's; after it, the frame is
/// observed into the tracker. Covers a key-frame-first stream, hidden altref frames and the
/// disposable temporal enhancement layer.
#[test]
fn tracker_agrees_with_decoder() {
    for name in ["default", "altref_2pass", "temporal_layers", "realtime_segments"] {
        let f = common::fixture(name);
        let Some((ivf, _)) = common::ensure(f) else { return };
        let data = std::fs::read(&ivf).unwrap();
        let frames = common::ivf_frames(&data);
        assert!(craft_video::vp8::is_keyframe(frames[0]), "{name}: first frame is a key frame");
        let mut dec = Decoder::new();
        let mut tracker = HeaderTracker::new();
        let mut disposable = 0usize;
        let mut hidden = 0usize;
        for (i, frame) in frames.iter().enumerate() {
            let expected = dec.is_disposable(frame);
            assert_eq!(tracker.is_disposable(frame), expected, "{name}: frame {i}");
            // a second probe must give the same answer: probing does not mutate the tracker
            assert_eq!(tracker.is_disposable(frame), expected, "{name}: frame {i} probed twice");
            if i == 0 {
                assert!(!expected, "{name}: the key frame is never disposable");
            }
            disposable += usize::from(expected);
            if dec.decode(frame, i as i64).unwrap().is_none() {
                hidden += 1;
            }
            tracker.observe(frame).unwrap();
        }
        if name == "altref_2pass" {
            assert!(hidden > 0, "{name}: has hidden altref frames");
        }
        if name == "temporal_layers" {
            assert!(disposable >= frames.len() / 3, "{name}: enhancement layer disposable: {disposable} of {}", frames.len());
        }
    }
}

/// `snapshot` parses each frame's header without committing it: every frame of a real stream
/// snapshots successfully (renormalised bool context, bit offset inside the first partition,
/// repeatable), and a snapshot of the key frame alone does not make the next inter frame
/// acceptable — only `observe` commits.
#[test]
fn snapshot_matches_observe_without_mutating() {
    for name in ["default", "altref_2pass", "temporal_layers"] {
        let f = common::fixture(name);
        let Some((ivf, _)) = common::ensure(f) else { return };
        let data = std::fs::read(&ivf).unwrap();
        let frames = common::ivf_frames(&data);
        let mut tracker = HeaderTracker::new();
        for (i, frame) in frames.iter().enumerate() {
            let snap = tracker.snapshot(frame).unwrap_or_else(|e| panic!("{name}: frame {i} snapshot: {e}"));
            assert_eq!(snap.tag.key_frame, craft_video::vp8::is_keyframe(frame), "{name}: frame {i}");
            assert!(
                snap.bit_offset <= snap.tag.first_part_size * 8,
                "{name}: frame {i} offset {} past partition {}",
                snap.bit_offset,
                snap.tag.first_part_size
            );
            assert!(snap.bool_context.range >= 128, "{name}: frame {i} unrenormalised range {}", snap.bool_context.range);
            let again = tracker.snapshot(frame).unwrap();
            assert_eq!((snap.bit_offset, snap.bool_context), (again.bit_offset, again.bool_context), "{name}: frame {i} snapshot not repeatable");
            assert_eq!(snap.header.quant.y_ac, again.header.quant.y_ac, "{name}: frame {i}");
            if i == 0 {
                // peeking at the key frame must not commit it: the inter frame is still refused
                assert!(tracker.snapshot(frames[1]).is_err(), "{name}: snapshot committed the key frame");
            }
            tracker.observe(frame).unwrap();
        }
    }
}

/// A fresh (or reset) tracker holds no reference frame: an inter frame is an error to observe
/// and is never disposable. A failed observe changes nothing, and parity resumes from the next
/// key frame.
#[test]
fn tracker_before_first_key_frame() {
    let f = common::fixture("default");
    let Some((ivf, _)) = common::ensure(f) else { return };
    let data = std::fs::read(&ivf).unwrap();
    let frames = common::ivf_frames(&data);
    let mut tracker = HeaderTracker::new();
    assert!(matches!(tracker.observe(frames[1]), Err(Error::MissingReference(_))));
    assert!(!tracker.is_disposable(frames[1]));
    tracker.observe(frames[0]).unwrap();
    let mut dec = Decoder::new();
    dec.decode(frames[0], 0).unwrap();
    assert_eq!(tracker.is_disposable(frames[1]), dec.is_disposable(frames[1]));
    assert_eq!(tracker.is_disposable(frames[2]), dec.is_disposable(frames[2]));
    tracker.reset();
    dec.reset();
    assert!(!tracker.is_disposable(frames[1]));
    assert!(matches!(tracker.observe(frames[1]), Err(Error::MissingReference(_))));
    tracker.observe(frames[0]).unwrap();
    dec.decode(frames[0], 0).unwrap();
    assert_eq!(tracker.is_disposable(frames[1]), dec.is_disposable(frames[1]));
}
