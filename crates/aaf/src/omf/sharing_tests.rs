//! Sources that take their audio from the same bytes of an OMF file share one copy of it.

use std::sync::Arc;

use super::read::AUDIO_WARNING;
use super::*;
use crate::growth_tests::{self, Omf, assert_linear};
use crate::testdoc::pcm_ramp;

fn wave(pcm: &[u8]) -> Vec<u8> {
    craft_audio::pcm_wav_file(pcm, 2, 48_000, 16)
}

/// A file that stores `audio` once. Each entry of `skips` is a source with a file mob and a media object
/// of its own, whose audio is `audio` without that many bytes at its start. All their descriptors name
/// `summary`, also stored once.
fn shared_audio(audio: &[u8], summary: &[u8], skips: &[u32]) -> Vec<u8> {
    let mut omf = Omf::new();
    let stored = omf.w.new_object();
    omf.w.set(stored, "OMFI:WAVE:Data", "omfi:DataValue", audio);
    omf.w.set(stored, "OMFI:WAVD:Summary", "omfi:DataValue", summary);
    let (mut mobs, mut clips) = (Vec::new(), Vec::new());
    for (number, &skip) in (1u32..).zip(skips) {
        let mut id = [0; 12];
        id[..4].copy_from_slice(&number.to_be_bytes());
        let media = omf.obj(b"WAVE");
        omf.w.set(media, "OMFI:MDAT:MobID", "omfi:UID", &id);
        omf.w.share_rest(media, "OMFI:WAVE:Data", stored, skip);
        let desc = omf.obj(b"WAVD");
        omf.w.share_rest(desc, "OMFI:WAVD:Summary", stored, 0);
        let segment = omf.component(b"SCLP");
        let mob = omf.mob(b"SMOB", &id, &[segment]);
        omf.w.set(mob, "OMFI:SMOB:MediaDescription", "omfi:ObjRef", &desc.to_be_bytes());
        mobs.push(mob);
        let clip = omf.component(b"SCLP");
        omf.w.set(clip, "OMFI:SCLP:SourceID", "omfi:UID", &id);
        omf.w.set(clip, "OMFI:SCLP:SourceTrackID", "omfi:UInt32", &1u32.to_be_bytes());
        clips.push(clip);
    }
    mobs.push(omf.mob(b"CMOB", &[0xFF; 12], &clips));
    omf.finish(&mobs)
}

#[test]
fn media_objects_that_name_the_same_bytes_share_one_copy() {
    let pcm = pcm_ramp(480, 2, 3);
    let mut report = Report::default();
    let doc = read(&shared_audio(&wave(&pcm), &wave(&[]), &[0; 3]), &mut report).unwrap();
    assert!(!report.has_warnings(), "{report}");
    let audio: Vec<_> = doc.sources.iter().map(|s| s.embedded.as_ref().unwrap()).collect();
    assert_eq!(audio.len(), 3);
    assert_eq!(audio[0][..], pcm[..]);
    assert_eq!([1, 2].map(|i| Arc::ptr_eq(audio[0], audio[i])), [true; 2]);
    assert_eq!((doc.sources[2].file_channels, doc.sources[2].sample_rate, doc.sources[2].bits), (2, 48_000, 16));
}

/// The audio, or the summary, gets longer in step with the number of media objects, or descriptors, that
/// name it.
#[test]
fn shared_audio_and_summaries_are_read_once() {
    for long_audio in [true, false] {
        assert_linear(|n| {
            let (long, short) = (wave(&pcm_ramp(25 * n, 2, 3)), wave(&[]));
            let (audio, summary) = if long_audio { (long, short) } else { (short, long) };
            let (doc, counted) = growth_tests::read(&shared_audio(&audio, &summary, &vec![0; n]), read);
            assert_eq!(doc.sources.len(), n);
            counted
        });
    }
}

/// Each source's audio starts one WAVE header after that of the source before it, so no two are the same.
#[test]
fn audio_that_overlaps_in_part_stops_at_the_limit() {
    let payload = vec![7; 9 << 20];
    let header = craft_audio::pcm_wav_header(0, 2, 48_000, 16).len();
    let mut audio = Vec::new();
    for left in (0..4).rev() {
        audio.extend(craft_audio::pcm_wav_header((header * left + payload.len()) as u32, 2, 48_000, 16));
    }
    audio.extend(payload);
    let skips = [0, 1, 2, 3].map(|i| (header * i) as u32);
    let mut report = Report::default();
    let doc = read(&shared_audio(&audio, &wave(&[]), &skips), &mut report).unwrap();
    // two times 9 MiB fit in the length of the file and 16 MiB more
    let lengths: Vec<_> = doc.sources.iter().map(|s| s.embedded.as_ref().map(|pcm| pcm.len())).collect();
    assert_eq!(lengths, [Some(audio.len() - header), Some(audio.len() - 2 * header), None, None]);
    assert!(report.mentions(AUDIO_WARNING), "{report}");
}
