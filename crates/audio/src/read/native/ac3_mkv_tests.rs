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
    let timed = |ms| super::ac3_mkv::index(&src, t, 44100, Some(ms * 1_000_000)).map(|v| v.frames);
    assert_eq!(timed(383u64), Some(16896));
    assert_eq!(timed(380), Some(16758));
    assert_eq!(timed(10), Some(16896));
    t.samples.last_mut().ok_or("last header")?.size = 7;
    assert!(super::ac3_mkv::index(&src, t, 44100, None).is_none());
    Ok(())
}
