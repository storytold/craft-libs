//! Compare the Matroska presentation with the same syncframes decoded without container timing.
use crate::ac3::encoder::{Codec, CodingMode, Config, Encoder};
use crate::{DecodeOptions, Decoder};
use craft_media::matroska::{LacingMode, MkvWriter, MuxOptions, TrackKind, TrackSpec};
use std::io::Cursor;

type TestResult = Result<(), Box<dyn std::error::Error>>;

fn check(codec: Codec, rate: u32, delay: usize, padding: i64, lace: bool) -> TestResult {
    let mut enc = Encoder::new(Config { codec, sample_rate: rate, bitrate_kbps: 192, mode: CodingMode::Mono, lfe: false })?;
    let signal: Vec<_> = (0..18_000).map(|i| 0.2 * (i as f32 * 0.071).sin()).collect();
    let mut packets = enc.push(&[&signal])?;
    packets.extend(enc.finish()?.packets);
    let ns = |n: usize| (n as u64 * 1_000_000_000 + u64::from(rate) / 2) / u64::from(rate);
    let mut spec = TrackSpec::new(
        TrackKind::Audio,
        match codec {
            Codec::Ac3 => "A_AC3",
            Codec::Eac3 => "A_EAC3",
        },
    );
    spec.audio = Some((f64::from(rate), 1, None));
    spec.codec_delay_ns = ns(delay);
    if lace {
        spec.default_duration_ns = Some(31_500_000);
    }
    let opts = MuxOptions { lacing: LacingMode::FixedOrEbml, ..MuxOptions::default() };
    let mut writer = MkvWriter::new(Cursor::new(Vec::new()), vec![spec], opts)?;
    let mut raw = Vec::new();
    let mut pos = 0;
    for count in [1, 2, 1, 1, 2, 1, 1, 1, 1] {
        let data: Vec<_> = packets[pos..pos + count].iter().flat_map(|p| p.data.iter().copied()).collect();
        raw.extend_from_slice(&data);
        let pts = ns(pos * 1536) as i64 - ns(delay) as i64;
        let duration = if lace && pos >= 9 { 31_500_000 } else { ns(count * 1536) };
        if pos == 3 && padding != 0 {
            writer.write_frame_with_discard_padding(0, pts, true, &data, Some(duration), padding)?;
        } else {
            writer.write_frame(0, pts, true, &data, Some(duration))?;
        }
        pos += count;
    }
    let file = writer.finish()?.into_inner();
    if lace {
        let indexed = craft_media::matroska::open(&file[..])?;
        assert_eq!(indexed.tracks[0].samples.last().ok_or("final lace")?.lace, 1);
    }
    let (_, linear) = crate::decode(&raw, None)?;
    let mut expected = linear.channels[0].clone();
    assert_eq!(expected.len(), 11 * 1536);
    if lace {
        expected.truncate(expected.len() - 48); // 63 ms for two 32 ms frames
    }
    if padding != 0 {
        let at = if padding < 0 { 3 * 1536 } else { 4 * 1536 - 32 };
        expected.drain(at..at + 32);
    }
    let expected = &expected[delay..];
    let mut reader = Decoder::from_bytes(&file, Some("mka"), &DecodeOptions::default())?;
    assert_eq!(reader.info().frames, expected.len() as u64);
    let (_, full) = crate::decode(&file, Some("mka"))?;
    assert_eq!(full.frames(), expected.len());
    assert!(full.channels[0] == expected);
    let at = expected.len() - 100;
    assert_eq!(reader.seek(at as u64)?, at as u64);
    assert!(reader.next_block()?.ok_or("final audio")?.channels[0] == expected[at..]);
    assert!(reader.next_block()?.is_none());
    Ok(())
}

#[test]
fn grouped_syncframes_survive_millisecond_rounding() -> TestResult {
    check(Codec::Ac3, 44_100, 0, 0, false)?;
    Ok(())
}

#[test]
fn a_short_final_lace_trims_the_block_once() -> TestResult {
    check(Codec::Eac3, 48_000, 208, 0, true)?;
    Ok(())
}

#[test]
fn seeking_accounts_for_delay_and_interior_padding() -> TestResult {
    for padding in [666_667, -666_667] {
        check(Codec::Ac3, 48_000, 960, padding, true)?;
    }
    Ok(())
}

#[test]
fn a_rounded_duration_tag_preserves_the_last_samples() -> TestResult {
    let mut enc = Encoder::new(Config { codec: Codec::Ac3, sample_rate: 44100, bitrate_kbps: 192, mode: CodingMode::Mono, lfe: false })?;
    let signal = vec![0.1; 18_000];
    let packets = enc.push(&[&signal])?;
    let mut spec = TrackSpec::new(TrackKind::Audio, "A_AC3");
    spec.audio = Some((44100., 1, None));
    let mut writer = MkvWriter::new(Cursor::new(Vec::new()), vec![spec], MuxOptions::default())?;
    for i in 0..11 {
        writer.write_frame(0, i * 1536 * 1_000_000_000 / 44100, true, &packets[0].data, None)?;
    }
    let file = writer.finish()?.into_inner();
    let mut indexed = craft_media::matroska::open(&file[..])?;
    let t = &mut indexed.tracks[0];
    assert_eq!(t.samples.last().ok_or("final sample")?.duration, 0);
    let src = super::Src::Slice(&file);
    let timed = |ms| super::ac3_mkv::index(&src, t, 44100, Some(ms * 1_000_000)).map(|v| v.map(|v| v.frames));
    assert_eq!(timed(383u64)?, Some(16896));
    assert_eq!(timed(380)?, Some(16758));
    assert_eq!(timed(10)?, Some(16896));
    // A tag can name a finer end than a timestamp tick.
    assert_eq!(super::ac3_mkv::index(&src, t, 44100, Some(380_250_000))?.map(|v| v.frames), Some(16769));
    // Even a precise trim within the tick that represents the full track counts.
    assert_eq!(super::ac3_mkv::index(&src, t, 44100, Some(382_750_000))?.map(|v| v.frames), Some(16879));
    t.samples.last_mut().ok_or("last header")?.size = 7;
    assert!(super::ac3_mkv::index(&src, t, 44100, None)?.is_none());
    Ok(())
}

/// The muxer normally flushes its pending lace before writing a padded block.
/// Supply a fixed lace payload and set the Block flags after muxing so padding
/// really spans two frames of one BlockGroup (RFC 9559).
#[test]
fn signed_discard_crosses_a_lace_and_seeks_match_both_edges() -> TestResult {
    let mut enc = Encoder::new(Config { codec: Codec::Ac3, sample_rate: 48_000, bitrate_kbps: 192, mode: CodingMode::Mono, lfe: false })?;
    let signal: Vec<_> = (0..15_360).map(|n| 0.3 * (n as f32 * 0.061).sin()).collect();
    let packets = enc.push(&[&signal])?;
    let raw: Vec<_> = packets[..8].iter().flat_map(|p| p.data.iter().copied()).collect();
    let (_, linear) = crate::decode(&raw, None)?;
    for padding in [-40_000_000, 40_000_000, i64::MIN, i64::MAX] {
        let mut spec = TrackSpec::new(TrackKind::Audio, "A_AC3");
        spec.audio = Some((48000., 1, None));
        spec.codec_delay_ns = 4_333_333; // 208 samples
        let opts = MuxOptions { lacing: LacingMode::FixedOrEbml, ..Default::default() };
        let mut w = MkvWriter::new(Cursor::new(Vec::new()), vec![spec], opts)?;
        for i in [0, 1, 2, 4, 5, 6, 7] {
            let pts = i as i64 * 32_000_000 - 4_333_333;
            if i == 2 {
                let lace = [&[1][..], &packets[i].data, &packets[i + 1].data].concat();
                w.write_frame_with_discard_padding(0, pts, true, &lace, Some(64_000_000), padding)?;
            } else {
                w.write_frame(0, pts, true, &packets[i].data, Some(32_000_000))?;
            }
        }
        let mut file = w.finish()?.into_inner();
        let index = craft_media::matroska::open(&file[..])?;
        let at = index.tracks[0].samples[2].offset as usize;
        file[at - 1] |= 0x04;
        let index = craft_media::matroska::open(&file[..])?;
        let track = &index.tracks[0];
        assert_eq!(track.samples.len(), 8);
        assert_eq!(track.block_padding_ns(2), Some(padding));
        assert_eq!(track.block_padding_ns(3), None);
        let mut expected = linear.channels[0].clone();
        let cut = if padding.unsigned_abs() == 40_000_000 { 1920 } else { 3072 };
        let first = if padding < 0 { 3072 } else { 6144 - cut };
        expected.drain(first..first + cut);
        let expected = &expected[208..];
        let mut reader = Decoder::from_bytes(&file, Some("mka"), &DecodeOptions::default())?;
        assert_eq!(reader.info().frames, expected.len() as u64);
        assert!(crate::decode(&file, Some("mka"))?.1.channels[0] == expected);
        for edge in [3072 - 208, 6144 - cut - 208, expected.len() - 1] {
            for pos in edge - 1..=edge + 1 {
                assert_eq!(reader.seek(pos as u64)?, pos as u64);
                let mut tail = Vec::new();
                while let Some(b) = reader.next_block()? {
                    tail.extend_from_slice(&b.channels[0]);
                }
                assert!(tail == expected[pos..], "padding {padding}, seek {pos}");
            }
        }
    }
    Ok(())
}

/// DiscardPadding is left out of the presented duration (RFC 9559), so a track
/// DURATION tag or a final BlockDuration caps the padding-adjusted count rather
/// than trimming the padding a second time.
#[test]
fn final_padding_and_a_presented_duration_trim_once() -> TestResult {
    let mut enc = Encoder::new(Config { codec: Codec::Ac3, sample_rate: 48_000, bitrate_kbps: 192, mode: CodingMode::Mono, lfe: false })?;
    let packets = enc.push(&[&vec![0.1; 6000]])?;
    let file = |delay_ns: u64, last: Option<u64>| -> Result<Vec<u8>, Box<dyn std::error::Error>> {
        let mut spec = TrackSpec::new(TrackKind::Audio, "A_AC3");
        spec.audio = Some((48000., 1, None));
        spec.codec_delay_ns = delay_ns;
        let mut w = MkvWriter::new(Cursor::new(Vec::new()), vec![spec], MuxOptions::default())?;
        for i in 0..3 {
            let pts = i * 32_000_000 - delay_ns as i64;
            if i == 2 {
                w.write_frame_with_discard_padding(0, pts, true, &packets[0].data, last, 2_000_000)?;
            } else {
                w.write_frame(0, pts, true, &packets[0].data, None)?;
            }
        }
        Ok(w.finish()?.into_inner())
    };
    let frames = |bytes: &[u8], tag: Option<u64>| -> Result<Option<u64>, Box<dyn std::error::Error>> {
        let indexed = craft_media::matroska::open(bytes)?;
        Ok(super::ac3_mkv::index(&super::Src::Slice(bytes), &indexed.tracks[0], 48_000, tag)?.map(|t| t.frames))
    };
    let plain = file(0, None)?;
    assert_eq!(frames(&plain, None)?, Some(4512));
    // 94 ms is the presentation once the 2 ms of padding is gone.
    assert_eq!(frames(&plain, Some(94_000_000))?, Some(4512));
    // A shorter tag still trims, to its own end.
    assert_eq!(frames(&plain, Some(93_000_000))?, Some(4464));
    // A final BlockDuration with or without the padding ends at the same sample.
    for ms in [30, 32] {
        assert_eq!(frames(&file(0, Some(ms * 1_000_000))?, None)?, Some(4512), "{ms} ms");
    }
    // CodecDelay (208 samples) is stored but not presented: the tag counts from after it.
    let delayed = file(4_333_333, None)?;
    assert_eq!(frames(&delayed, Some(89_666_667))?, Some(4512));
    assert_eq!(frames(&delayed, Some(88_666_667))?, Some(4464));
    Ok(())
}

/// A final BlockDuration counts from the block's first stored sample, front padding
/// included (`MkvWriter` does not adjust it for the padding), so the block keeps the
/// same samples whether it is the only block or the last of several.
#[test]
fn a_final_block_keeps_the_same_samples_after_front_padding_wherever_it_starts() -> TestResult {
    let mut enc = Encoder::new(Config { codec: Codec::Ac3, sample_rate: 48_000, bitrate_kbps: 192, mode: CodingMode::Mono, lfe: false })?;
    let packets = enc.push(&[&vec![0.1; 6000]])?;
    let frames = |blocks: i64, last: u64| -> Result<Option<u64>, Box<dyn std::error::Error>> {
        let mut spec = TrackSpec::new(TrackKind::Audio, "A_AC3");
        spec.audio = Some((48000., 1, None));
        let mut w = MkvWriter::new(Cursor::new(Vec::new()), vec![spec], MuxOptions::default())?;
        for i in 0..blocks {
            if i == blocks - 1 {
                w.write_frame_with_discard_padding(0, i * 32_000_000, true, &packets[0].data, Some(last), -2_000_000)?;
            } else {
                w.write_frame(0, i * 32_000_000, true, &packets[0].data, None)?;
            }
        }
        let bytes = w.finish()?.into_inner();
        let indexed = craft_media::matroska::open(&bytes[..])?;
        Ok(super::ac3_mkv::index(&super::Src::Slice(&bytes), &indexed.tracks[0], 48_000, None)?.map(|t| t.frames))
    };
    let earlier = frames(2, 32_000_000)?.ok_or("two blocks")? - frames(1, 32_000_000)?.ok_or("one block")?;
    for ms in [30, 3, 2, 1] {
        let alone = frames(1, ms * 1_000_000)?.ok_or("one block")?;
        let after = frames(3, ms * 1_000_000)?.ok_or("three blocks")? - 2 * earlier;
        assert_eq!(alone, after, "{ms} ms");
        // The padding comes first, so the block keeps less than its duration.
        assert!(alone < ms * 48, "{ms} ms: {alone}");
    }
    // A duration no longer than the padding leaves nothing of the block.
    assert_eq!(frames(1, 2_000_000)?, Some(0));
    Ok(())
}

/// A source still loading fails a read once with `WouldBlock`. The syncframe count is
/// built once at open, so that error must reach the caller rather than leave the file
/// timed by its rounded block timestamps for the rest of the session.
#[test]
fn a_source_not_loaded_yet_fails_the_open_instead_of_rounding_the_length() -> TestResult {
    use craft_media::ByteSource;
    use std::sync::atomic::{AtomicBool, Ordering};
    struct Loading {
        bytes: Vec<u8>,
        at: u64,
        pending: AtomicBool,
    }
    impl ByteSource for Loading {
        fn len(&self) -> u64 {
            self.bytes.len() as u64
        }
        fn read_at(&self, offset: u64, buf: &mut [u8]) -> std::io::Result<()> {
            // Only the 8-byte header reads of the final packet: the lookahead reads whole packets.
            if offset == self.at && buf.len() == 8 && self.pending.swap(false, Ordering::SeqCst) {
                return Err(std::io::ErrorKind::WouldBlock.into());
            }
            self.bytes.as_slice().read_at(offset, buf)
        }
    }
    let mut enc = Encoder::new(Config { codec: Codec::Ac3, sample_rate: 44100, bitrate_kbps: 192, mode: CodingMode::Mono, lfe: false })?;
    let packets = enc.push(&[&vec![0.1; 18_000]])?;
    let mut spec = TrackSpec::new(TrackKind::Audio, "A_AC3");
    spec.audio = Some((44100., 1, None));
    let mut writer = MkvWriter::new(Cursor::new(Vec::new()), vec![spec], MuxOptions::default())?;
    for i in 0..11 {
        writer.write_frame(0, i * 1536 * 1_000_000_000 / 44100, true, &packets[0].data, None)?;
    }
    let bytes = writer.finish()?.into_inner();
    let indexed = craft_media::matroska::open(&bytes[..])?;
    let at = indexed.tracks[0].samples.last().ok_or("final sample")?.offset;
    let src = Loading { bytes: bytes.clone(), at, pending: AtomicBool::new(true) };
    let index = super::ac3_mkv::index(&super::Src::Slice(&src.bytes), &indexed.tracks[0], 44100, None);
    assert_eq!(index?.map(|t| t.frames), Some(16896));
    let failed = super::ac3_mkv::index(&super::Src::Shared(std::sync::Arc::new(src)), &indexed.tracks[0], 44100, None);
    assert!(matches!(&failed, Err(crate::AudioError::Io(e)) if e.kind() == std::io::ErrorKind::WouldBlock), "{:?}", failed.err());
    let opened = Decoder::open(Loading { bytes: bytes.clone(), at, pending: AtomicBool::new(true) }, Some("mka"), &DecodeOptions::default());
    assert!(matches!(&opened, Err(crate::AudioError::Io(e)) if e.kind() == std::io::ErrorKind::WouldBlock), "{:?}", opened.err());
    // Once loaded, the same file opens at its syncframe length.
    let reader = Decoder::open(Loading { bytes, at, pending: AtomicBool::new(false) }, Some("mka"), &DecodeOptions::default())?;
    assert_eq!(reader.info().frames, 16896);
    Ok(())
}
