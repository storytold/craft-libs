//! avcC / length-prefixed input and resilience against damaged streams.

use super::common;

use craft_media::bitstream::{BitReader, annexb_nals};
use craft_video::h264::decode::Decoder;

/// Build an avcC record and length-prefixed samples from an Annex-B stream.
fn to_avcc(data: &[u8]) -> (Vec<u8>, Vec<Vec<u8>>) {
    let mut sps = Vec::new();
    let mut pps = Vec::new();
    let mut samples = Vec::new();
    for au in common::split_access_units(data) {
        let mut sample = Vec::new();
        for nal in annexb_nals(au) {
            match nal[0] & 0x1f {
                7 => sps.push(nal.to_vec()),
                8 => pps.push(nal.to_vec()),
                _ => {
                    sample.extend((nal.len() as u32).to_be_bytes());
                    sample.extend_from_slice(nal);
                }
            }
        }
        if !sample.is_empty() {
            samples.push(sample);
        }
    }
    sps.dedup();
    pps.dedup();
    let s0 = &sps[0];
    let mut avcc = vec![1, s0[1], s0[2], s0[3], 0xff, 0xe0 | sps.len() as u8];
    for s in &sps {
        avcc.extend((s.len() as u16).to_be_bytes());
        avcc.extend_from_slice(s);
    }
    avcc.push(pps.len() as u8);
    for p in &pps {
        avcc.extend((p.len() as u16).to_be_bytes());
        avcc.extend_from_slice(p);
    }
    (avcc, samples)
}

#[test]
fn avcc_input_matches_reference() {
    for name in ["main_cabac_b", "baseline_qcif"] {
        let f = common::fixture(name);
        let Some((h264, yuv)) = common::ensure(f) else { return };
        let (avcc, samples) = to_avcc(&std::fs::read(h264).unwrap());
        let mut dec = Decoder::from_avcc(&avcc).unwrap();
        assert_eq!(dec.nal_length_size(), Some(4));
        let mut pics = Vec::new();
        for (i, s) in samples.iter().enumerate() {
            pics.extend(dec.decode(s, i as i64 * 1000).unwrap());
        }
        pics.extend(dec.flush());
        let reference = std::fs::read(yuv).unwrap();
        common::compare(&pics, &reference, f.width as usize, f.height as usize).unwrap();
        // pts are passed through reordering
        let mut pts: Vec<i64> = pics.iter().map(|p| p.pts).collect();
        pts.sort();
        assert_eq!(pts, (0..samples.len() as i64).map(|i| i * 1000).collect::<Vec<_>>());
        let p0 = &pics[0];
        assert!(p0.key);
        assert_eq!((p0.y_stride, p0.uv_stride), (f.width as usize, f.width as usize / 2));
    }
}

fn xorshift(seed: &mut u64) -> u64 {
    *seed ^= *seed << 13;
    *seed ^= *seed >> 7;
    *seed ^= *seed << 17;
    *seed
}

/// Damaged streams must never panic or hang; errors are fine.
#[test]
fn corrupted_streams_do_not_panic() {
    for name in ["main_cabac_b", "baseline_cif_noise", "cavlc_b", "bpyramid"] {
        let f = common::fixture(name);
        let Some((h264, _)) = common::ensure(f) else { return };
        let data = std::fs::read(h264).unwrap();
        let mut seed = 0x1234_5678_9abc_def0u64 ^ name.len() as u64;
        for round in 0..12 {
            let mut d = data.clone();
            // flip bytes after the parameter sets
            for _ in 0..(1 + round * 3) {
                let pos = 64 + (xorshift(&mut seed) as usize) % (d.len() - 64);
                d[pos] ^= 1 << (xorshift(&mut seed) % 8);
            }
            if round % 4 == 3 {
                d.truncate(d.len() * 2 / 3);
            }
            for threads in [1, 4] {
                let mut dec = Decoder::with_threads(threads);
                for au in common::split_access_units(&d) {
                    let _ = dec.decode(au, 0);
                }
                let _ = dec.flush();
                let _ = dec.take_error();
            }
        }
    }
}

#[test]
fn garbage_input_is_rejected_gracefully() {
    let mut seed = 42u64;
    for len in [0usize, 1, 5, 100, 5000] {
        let mut g: Vec<u8> = (0..len).map(|_| xorshift(&mut seed) as u8).collect();
        if len > 10 {
            g[..4].copy_from_slice(&[0, 0, 0, 1]);
        }
        let mut dec = Decoder::new();
        let _ = dec.decode(&g, 0);
        let _ = dec.flush();
    }
    assert!(Decoder::from_avcc(&[1, 2, 3]).is_err());
}

fn is_idr(au: &[u8]) -> bool {
    annexb_nals(au).iter().any(|n| n.first().is_some_and(|h| h & 0x1f == 5))
}

fn decode_all(dec: &mut Decoder, aus: &[&[u8]], first_pts: usize) -> Vec<craft_video::h264::decode::Picture> {
    let mut pics = Vec::new();
    for (i, au) in aus.iter().enumerate() {
        pics.extend(dec.decode(au, (first_pts + i) as i64).unwrap());
    }
    pics.extend(dec.flush());
    assert_eq!(dec.take_error(), None);
    pics
}

fn assert_same(a: &[craft_video::h264::decode::Picture], b: &[craft_video::h264::decode::Picture]) {
    assert_eq!(a.len(), b.len());
    for (p, q) in a.iter().zip(b) {
        assert_eq!((p.pts, p.poc, p.key, p.width, p.height), (q.pts, q.poc, q.key, q.width, q.height));
        assert!(p.y == q.y && p.u == q.u && p.v == q.v, "picture {} differs", p.pts);
    }
}

#[test]
fn reset_mid_stream_matches_a_new_decoder() {
    for name in ["keyint10", "open_gop", "slices4"] {
        let f = common::fixture(name);
        let Some((h264, _)) = common::ensure(f) else { return };
        let data = std::fs::read(h264).unwrap();
        let aus = common::split_access_units(&data);
        let idrs: Vec<usize> = (0..aus.len()).filter(|&i| is_idr(aus[i])).collect();
        for (threads, draft) in [(1, false), (3, false), (8, false), (8, true)] {
            for stop in [1, 4, 9, 13, 22].map(|s| s.min(aus.len())) {
                // seek to the next IDR, or back to the start
                let next = idrs.iter().copied().find(|&i| i >= stop).unwrap_or(0);
                let mut dec = Decoder::with_threads(threads);
                dec.set_draft(draft);
                for (i, au) in aus[..stop].iter().enumerate() {
                    let _ = dec.decode(au, i as i64);
                }
                dec.reset();
                assert_eq!(dec.draft(), draft);
                let got = decode_all(&mut dec, &aus[next..], next);
                let mut fresh = Decoder::with_threads(threads);
                fresh.set_draft(draft);
                let want = decode_all(&mut fresh, &aus[next..], next);
                assert!(want.len() >= aus.len() - next - 1);
                assert_same(&got, &want);
            }
        }
        // length-prefixed input: the avcC configuration is reapplied after the reset
        let (avcc, samples) = to_avcc(&data);
        let samples: Vec<&[u8]> = samples.iter().map(|s| s.as_slice()).collect();
        let mut dec = Decoder::from_avcc(&avcc).unwrap();
        for s in &samples[..7] {
            let _ = dec.decode(s, 0);
        }
        dec.reset();
        assert_eq!(dec.nal_length_size(), None);
        dec.configure_avcc(&avcc).unwrap();
        let got = decode_all(&mut dec, &samples, 0);
        let want = decode_all(&mut Decoder::from_avcc(&avcc).unwrap(), &samples, 0);
        assert_same(&got, &want);
    }
}

/// Whether the first slice of `au` is an I slice (7.3.3).
fn starts_with_an_i_slice(au: &[u8]) -> bool {
    let Some(slice) = annexb_nals(au).into_iter().find(|n| n.first().is_some_and(|h| matches!(h & 0x1f, 1 | 5))) else { return false };
    let mut r = BitReader::new(&slice[1..]);
    r.read_ue().unwrap(); // first_mb_in_slice
    matches!(r.read_ue().unwrap(), 2 | 7)
}

/// An open-GOP stream with one IDR picture, at the start. Its frame_num counts on from there over the
/// I pictures, as in broadcasts and camcorder recordings.
const ONE_IDR: common::Fixture = common::Fixture {
    name: "one_idr_open_gops",
    source: "testsrc2",
    width: 176,
    height: 144,
    frames: 180,
    filter: "noise=alls=12:allf=t+u",
    args: &[
        "-profile:v",
        "high",
        "-x264-params",
        "open-gop=1:keyint=15:min-keyint=15:scenecut=0:bframes=5:b-pyramid=normal:ref=16:direct=temporal:repeat-headers=1",
    ],
};

/// Decoding from any I picture gives the pictures shown from that one on exactly as decoding from
/// the IDR picture does.
#[test]
fn decoding_starts_at_every_i_picture() {
    let Some((h264, _)) = common::ensure(&ONE_IDR) else { return };
    let data = std::fs::read(h264).unwrap();
    let aus = common::split_access_units(&data);
    let whole = decode_all(&mut Decoder::with_threads(3), &aus, 0);
    assert_eq!(whole.len(), aus.len());
    let starts: Vec<usize> = (1..aus.len()).filter(|&i| starts_with_an_i_slice(aus[i])).collect();
    assert!(starts.len() >= 8 && starts.iter().all(|&i| !is_idr(aus[i])), "I pictures at {starts:?}");
    let shown_from = |pics: &[craft_video::h264::decode::Picture], start: usize| pics.iter().position(|p| p.pts == start as i64).unwrap();
    for start in starts {
        let got = decode_all(&mut Decoder::with_threads(3), &aus[start..], start);
        // the pictures before the I picture in output order refer to pictures before the start
        let (got, want) = (&got[shown_from(&got, start)..], &whole[shown_from(&whole, start)..]);
        assert_eq!(got.iter().map(|p| p.pts).collect::<Vec<_>>(), want.iter().map(|p| p.pts).collect::<Vec<_>>(), "start {start}");
        for (p, q) in got.iter().zip(want) {
            assert!(p.y == q.y && p.u == q.u && p.v == q.v, "start {start}: picture {} differs", p.pts);
        }
    }
}

#[test]
fn rapid_resets_do_not_hang() {
    let f = common::fixture("bench_1080p");
    let Some((h264, _)) = common::ensure(f) else { return };
    let data = std::fs::read(h264).unwrap();
    let aus = common::split_access_units(&data);
    let mut seed = 7u64;
    for threads in [2, 8, 16] {
        let mut dec = Decoder::with_threads(threads);
        for round in 0..40 {
            // mostly from the IDR (pictures in flight at the reset), sometimes from a random point
            let start = if round % 4 == 3 { xorshift(&mut seed) as usize % aus.len() } else { 0 };
            let n = 1 + xorshift(&mut seed) as usize % 12;
            for au in aus.iter().skip(start).take(n) {
                let _ = dec.decode(au, 0);
            }
            dec.reset();
        }
        // after the resets the decoder gives the whole stream, picture for picture, as a new one
        let got = decode_all(&mut dec, &aus, 0);
        let want = decode_all(&mut Decoder::with_threads(threads), &aus, 0);
        assert_same(&got, &want);
    }
}
