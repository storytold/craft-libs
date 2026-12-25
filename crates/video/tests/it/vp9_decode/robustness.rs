//! Damaged, truncated and random input must never panic or hang (errors are fine).

use super::common;

use craft_video::vp9::decode::{Decoder, keyframe_info};

fn xorshift(seed: &mut u64) -> u64 {
    *seed ^= *seed << 13;
    *seed ^= *seed >> 7;
    *seed ^= *seed << 17;
    *seed
}

/// The frames a chunk can hold: the count in its superframe index, or 1 (an upper bound: the
/// decoder stops early at a damaged index).
fn subframes(chunk: &[u8]) -> u64 {
    match chunk.last() {
        Some(&last) if last & 0xe0 == 0xc0 => {
            let num = usize::from(last & 7) + 1;
            let index_size = 2 + num * (usize::from((last >> 3) & 3) + 1);
            if chunk.len() >= index_size && chunk[chunk.len() - index_size] == last { num as u64 } else { 1 }
        }
        _ => 1,
    }
}

/// 8x8 mode-info cells of a `width` x `height` frame: the most blocks one frame codes.
fn cells(width: u32, height: u32) -> u64 {
    u64::from(width.div_ceil(8)) * u64::from(height.div_ceil(8))
}

fn coded_blocks(dec: &Decoder) -> u64 {
    let stats = dec.stats();
    stats.intra_blocks + stats.inter_blocks
}

/// Decode `frames` one chunk at a time. Returns, for each chunk, the blocks the decoder coded
/// during its call and the frames the chunk can hold, with the cells of the largest frame seen
/// (the fixture's, a key frame's or an output picture's). With frame threads a block may be
/// coded during a later call.
fn decode_counting(frames: &[Vec<u8>], threads: usize, width: u32, height: u32) -> (Vec<(u64, u64)>, u64) {
    let mut dec = Decoder::with_threads(threads);
    let mut most = cells(width, height);
    let mut calls = Vec::with_capacity(frames.len() + 1);
    for (i, f) in frames.iter().enumerate() {
        if let Some(k) = keyframe_info(f) {
            most = most.max(cells(k.width, k.height));
        }
        let before = coded_blocks(&dec);
        let pictures = dec.decode(f, i as i64).unwrap_or_default();
        calls.push((coded_blocks(&dec) - before, subframes(f)));
        most = pictures.iter().fold(most, |m, p| m.max(cells(p.width, p.height)));
    }
    let before = coded_blocks(&dec);
    let pictures = dec.flush();
    calls.push((coded_blocks(&dec) - before, 0));
    most = pictures.iter().fold(most, |m, p| m.max(cells(p.width, p.height)));
    (calls, most)
}

#[test]
fn corrupted_streams_do_not_panic() {
    for name in ["default_good", "altref_hidden", "profile2_10bit", "tiles_cols4", "aq_segmentation", "lossless", "profile1_444", "tiles_rows4"] {
        let f = common::fixture(name);
        let Some((ivf, _)) = common::ensure(f) else { return };
        let data = std::fs::read(ivf).unwrap();
        let frames: Vec<Vec<u8>> = common::ivf_frames(&data).into_iter().map(|f| f.to_vec()).collect();
        let mut seed = 0x1234_5678_9abc_def0u64 ^ name.len() as u64;
        for round in 0..10 {
            let mut d = frames.clone();
            for _ in 0..(1 + round * 4) {
                let fi = (xorshift(&mut seed) as usize) % d.len();
                let fr = &mut d[fi];
                if fr.is_empty() {
                    continue;
                }
                let pos = (xorshift(&mut seed) as usize) % fr.len();
                match round % 3 {
                    0 => fr[pos] ^= 1 << (xorshift(&mut seed) % 8),
                    1 => fr[pos] = xorshift(&mut seed) as u8,
                    _ => fr.truncate(pos),
                }
            }
            // a damaged frame codes each 8x8 cell of its picture at most once, whatever its data:
            // for each chunk on one thread, and for the whole stream on four
            let (calls, most) = decode_counting(&d, 1, f.width, f.height);
            for (i, &(blocks, frames)) in calls.iter().enumerate() {
                assert!(blocks <= frames * most, "{name} round {round}, chunk {i}: {blocks} blocks, at most {} expected", frames * most);
            }
            let (calls, most) = decode_counting(&d, 4, f.width, f.height);
            let (blocks, frames) = calls.iter().fold((0, 0), |(b, n), &(cb, cn)| (b + cb, n + cn));
            assert!(blocks <= frames * most, "{name} round {round}, 4 threads: {blocks} blocks, at most {} expected", frames * most);
        }
    }
}

#[test]
fn garbage_input_is_rejected_gracefully() {
    let mut seed = 42u64;
    for len in [0usize, 1, 2, 5, 30, 100, 5000] {
        for k in 0..40 {
            let mut g: Vec<u8> = (0..len).map(|_| xorshift(&mut seed) as u8).collect();
            if len > 10 && k % 2 == 0 {
                // A plausible key frame start: frame marker, profile 0, key frame, sync code.
                g[0] = 0x82;
                g[1] = 0x49;
                g[2] = 0x83;
                g[3] = 0x42;
            }
            let mut dec = Decoder::with_threads(1 + k % 3);
            let _ = dec.decode(&g, 0);
            let _ = dec.decode(&g, 1);
        }
    }
    // Inter frame / show_existing without references.
    let mut dec = Decoder::new();
    assert!(dec.decode(&[0x88], 0).is_err());
    assert!(dec.decode(&[0x86, 0, 0, 0, 0], 0).is_err());
}

/// A key frame whose picture store would not fit the decoder's memory budget is refused before
/// anything is allocated for it.
#[test]
fn frame_over_the_memory_budget_is_rejected() {
    // Key frame header: marker 2, profile 0, show_existing 0, key, show, no error res, sync,
    // color (4 bits), width-1 = height-1 = 63, then the rest of the uncompressed header as zeros
    // (28 bits) and header_size_in_bytes = 1.
    let size = "0000000000111111";
    let bits =
        "10".to_string() + "00" + "0" + "0" + "1" + "0" + "010010011000001101000010" + "0000" + size + size + &"0".repeat(28) + "0000000000000001";
    let mut v = vec![0u8; bits.len().div_ceil(8) + 8];
    for (i, c) in bits.chars().enumerate() {
        if c == '1' {
            v[i / 8] |= 0x80 >> (i % 8);
        }
    }
    let over_budget = |e: craft_video::vp9::decode::Error| e.to_string().contains("memory budget");
    // One 64x64 4:2:0 picture is 12288 bytes at two bytes a sample; one thread holds 12 of them.
    let mut dec = Decoder::with_threads(1);
    dec.set_memory_budget(12 * 12288 - 1);
    assert!(dec.decode(&v, 0).is_err_and(over_budget));
    let mut dec = Decoder::with_threads(1);
    dec.set_memory_budget(12 * 12288);
    assert!(!dec.decode(&v, 0).is_err_and(over_budget));
}
