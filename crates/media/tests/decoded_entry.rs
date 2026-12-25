//! The sample description a decoder of an MP4 track takes, against the one its samples name.

use craft_media::isobmff::{AvcConfig, Brand, Mp4Writer, SampleEntry, Track, TrackConfig, WriteSample, WriterOptions, open};
use std::io::Cursor;

/// The one video track of a movie written with `entry` and three samples.
fn track(entry: SampleEntry) -> Track {
    let mut w = Mp4Writer::new(Cursor::new(Vec::new()), WriterOptions::new(Brand::Mp4)).expect("writer");
    let t = w.add_track(TrackConfig::new(entry, 1000)).expect("track");
    for i in 0..3 {
        w.write_sample(t, WriteSample { data: &[i; 8], duration: 40, composition_offset: 0, is_sync: true }).expect("sample");
    }
    let bytes = w.finish().expect("finish").into_inner();
    open(bytes.as_slice()).expect("open").tracks.into_iter().next().expect("one track")
}

#[test]
fn the_decoded_entry_is_the_one_the_first_sample_names() {
    let small = track(SampleEntry::avc(AvcConfig::new(vec![vec![0x67, 0x64, 0, 0x28, 1, 2]], vec![vec![0x68, 3]], 4), 320, 240));
    let large = track(SampleEntry::prores(craft_media::isobmff::FourCc(*b"apcn"), 1920, 1080));
    let mut two = small.clone();
    two.entries.push(large.entries[0].clone());
    assert_ne!(two.entries[0], two.entries[1]);

    // Every sample uses the second description: it is the one decoded and described.
    two.samples.iter_mut().for_each(|s| s.description_index = 2);
    assert_eq!(two.decoded_entry(), Some(&two.entries[1]));
    assert_eq!(two.codec_params(), two.codec_params_for(2));
    assert_ne!(two.codec_params(), two.codec_params_for(1));
    assert_eq!(two.video(), two.entries[0].video.as_ref(), "video() still reads the first entry");

    // An index that names no entry, or a track without samples, falls back to the first, as
    // codec_params() always did.
    for index in [0, 3] {
        two.samples.iter_mut().for_each(|s| s.description_index = index);
        assert_eq!(two.decoded_entry(), Some(&two.entries[0]), "index {index}");
        assert_eq!(two.codec_params(), two.codec_params_for(1), "index {index}");
    }
    two.samples.clear();
    assert_eq!(two.decoded_entry(), Some(&two.entries[0]));
    two.entries.clear();
    assert_eq!(two.decoded_entry(), None);
}
