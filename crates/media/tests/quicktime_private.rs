//! The `CodecPrivate` of a Matroska `V_QUICKTIME` track, read as the sample description it holds.

use craft_media::isobmff::{AvcConfig, CodecConfig, FourCc, SampleEntry};

/// A sample description with its size: `fixed` (the fields between the FourCC and the boxes), then `boxes`.
fn sized(fourcc: &[u8; 4], fixed: &[u8], boxes: &[u8]) -> Vec<u8> {
    let size = u32::try_from(8 + fixed.len() + boxes.len()).expect("small");
    [&size.to_be_bytes(), fourcc.as_slice(), fixed, boxes].concat()
}

fn size_of(e: &SampleEntry) -> (u16, u16) {
    e.video.as_ref().map(|v| (v.width, v.height)).expect("a video entry")
}

/// What ffmpeg writes for DNxHR taken into Matroska: a description whose fixed fields are zero.
#[test]
fn a_description_of_zeros_takes_the_tracks_size_with_or_without_its_own() {
    let with = sized(b"AVdh", &[0; 82], b"\0\0\0\x18ACLRACLR0001\0\0\0\x01\0\0\0\0");
    for private in [with.as_slice(), &with[4..], b"AVdh", b"\0\0\0\x08AVdh", b"\0\0\0\0AVdh"] {
        let e = SampleEntry::from_quicktime_private(private, 1920, 1080).expect("an entry");
        assert_eq!(e.codec, CodecConfig::Dnx { fourcc: FourCc(*b"AVdh") }, "{private:?}");
        assert_eq!(size_of(&e), (1920, 1080), "{private:?}");
    }
}

/// A description that gives one side of the picture keeps it.
#[test]
fn each_side_the_description_leaves_out_comes_from_the_track() {
    for (at, size) in [(24, (640, 1080)), (26, (1920, 640))] {
        let mut fixed = [0; 82];
        fixed[at..at + 2].copy_from_slice(&640u16.to_be_bytes());
        let e = SampleEntry::from_quicktime_private(&sized(b"AVdh", &fixed, &[]), 1920, 1080).expect("an entry");
        assert_eq!(size_of(&e), size);
    }
}

/// A whole description keeps what it says: its own size, depth and codec configuration.
#[test]
fn a_whole_description_is_read_with_its_boxes() {
    let mut fixed = [0; 78];
    fixed[24..28].copy_from_slice(&[2, 128, 1, 224]);
    fixed[74..76].copy_from_slice(&[0, 32]);
    let avcc = AvcConfig::new(vec![vec![0x67, 0x64, 0, 0x28, 1, 2]], vec![vec![0x68, 3]], 4);
    let body = avcc.to_bytes();
    let avcc_box = [&u32::try_from(8 + body.len()).expect("small").to_be_bytes(), b"avcC".as_slice(), &body].concat();
    // A second description follows; the size of the first ends it.
    let private = [sized(b"avc1", &fixed, &avcc_box), sized(b"AVdh", &fixed, &[])].concat();
    let e = SampleEntry::from_quicktime_private(&private, 16, 16).expect("an entry");
    assert_eq!(e.codec, CodecConfig::Avc(avcc));
    assert_eq!(size_of(&e), (640, 480));
    assert_eq!(e.video.map(|v| v.depth), Some(32));
}

#[test]
fn data_that_describes_no_video_is_refused() {
    let sound = sized(b"mp4a", &[0; 78], &[]);
    let bad: [&[u8]; 7] = [b"", b"\0\0", b"\0\0\0\0", b"\0\0\0\x07AVdh", b"\0\0\0\x5aAVdh", b"\xff\xff\xff\xffAVdh", &sound];
    for private in bad {
        assert!(SampleEntry::from_quicktime_private(private, 16, 16).is_err(), "{private:?}");
    }
}

#[test]
fn hostile_private_data_never_panics() {
    for seed in [sized(b"cvid", &[0; 82], &[]), sized(b"avc1", &[0; 78], b"\0\0\0\x10avcC\x01\x64\0\x28\xff\xe1\0\x01")] {
        craft_media_testkit::hostile::hammer("V_QUICKTIME", &seed, 20_000, |d| {
            let _ = SampleEntry::from_quicktime_private(d, 16, 16);
        });
    }
}
