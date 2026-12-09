//! The encoder's decisions are pinned: the coded slices of synthetic clips hash to fixed values,
//! so a change that alters any decision (a mode, a motion vector, a quantiser), and not only one
//! that breaks decoding, fails here. Only slice NAL units are hashed: the SEI names the version.

use super::common::{annexb_nals, synth};
use craft_video::h264::*;

/// FNV-1a over the slice NAL units of `n` frames of [`synth`] encoded with `c`.
fn slices_hash(c: EncoderConfig, n: usize) -> u64 {
    slices_hash_with_starts(c, n, MotionSearchStarts::Extended)
}

fn slices_hash_with_starts(c: EncoderConfig, n: usize, starts: MotionSearchStarts) -> u64 {
    let (w, h) = (c.width as usize, c.height as usize);
    let mut enc = Encoder::new_with_motion_search_starts(c, starts).unwrap();
    let mut stream = Vec::new();
    for t in 0..n {
        let f = synth(w, h, t);
        for p in enc.encode(&f.frame(), t as i64).unwrap() {
            stream.extend(p.data);
        }
    }
    for p in enc.flush() {
        stream.extend(p.data);
    }
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    for r in annexb_nals(&stream) {
        let nal = &stream[r];
        if matches!(nal.get(3).map(|b| b & 31), Some(1 | 5)) {
            for &b in nal {
                hash = (hash ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3);
            }
        }
    }
    hash
}

fn cfg(profile: Profile, preset: Preset, rate: RateControl) -> EncoderConfig {
    let mut c = EncoderConfig::new(320, 192, 24, 1);
    c.profile = profile;
    c.preset = preset;
    c.rate = rate;
    c.slices = 3;
    c.threads = 3;
    c
}

/// Pinned on this crate's encoder. FilmCraft's copy, which these tests come from, pinned
/// 0x6223db8241eb7da1, 0x721d6e683f965bf1, 0x777291d54c75c320 and 0x72ff5e78a3f0e46e; this encoder
/// gave exactly those with the 16x16 search's extra start candidates (skip, zero and co-located
/// vectors) left out and FilmCraft's writer name in the SEI (whose size the bitrate modes count).
/// The two bitrate cases have changed since, with the one-pass rate control's spread over the GOP (#5350), and the
/// High cases with rate-distortion optimised quantisation and intra size decisions, and the High VBR case again with
/// one-pass P and B-frames measured against their references. The Balanced and Quality cases have changed with the
/// macroblock tree, and the High ones again with B-frames kept as references, again with inter blocks no longer
/// decimated after rate-distortion optimised quantisation, and again with B_Skip accepted at once only for all but exact
/// direct predictions. The Quality case has changed again with B_8x8 macroblocks, and all but the Speed one with the
/// default adaptive quantisation strength going from 0.6 to 0.15, and the High ones again with rate-distortion decisions
/// weighing bits at 0.7 of the lambda, and again with the inter transform size chosen by rate-distortion cost; the
/// Quality one again with P partitions chosen by rate-distortion cost, and the one-pass VBR and CBR ones with one-pass
/// rate control spending ahead what the frames in its lookahead are expected to leave unspent; the High ones again with
/// B macroblocks coded B_Skip when the direct prediction without its residual costs less by rate-distortion cost; the
/// B-frame ones (all but the Baseline one) with bi-predicted blocks weighted by their references' distances, and the
/// High ones again with the two vectors of 16x16 bi-predictions refined together; the Balanced ones with the intra
/// candidate analysed in every P macroblock; the one-pass VBR and CBR ones again with I frames given their quantiser
/// by what the P frame after them costs to predict, and the Balanced and Quality ones again with the macroblock tree's
/// offsets going down to -9.
#[test]
fn coded_slices_are_pinned() {
    let cases = [
        ("high balanced crf", cfg(Profile::High, Preset::Balanced, RateControl::Crf(23.0)), 0x64df_efc1_4107_8e02u64),
        ("high quality vbr", cfg(Profile::High, Preset::Quality, RateControl::Vbr { target_kbps: 800, max_kbps: 1200 }), 0xb954_19cc_c8d5_2387),
        ("main speed qp", cfg(Profile::Main, Preset::Speed, RateControl::Qp(30)), 0x0a84_0b6f_fdbf_c269),
        ("baseline balanced cbr", cfg(Profile::Baseline, Preset::Balanced, RateControl::Cbr { kbps: 600 }), 0xfee9_37a5_5417_f84f),
    ];
    let got: Vec<u64> = cases.iter().map(|(_, c, _)| slices_hash(c.clone(), 20)).collect();
    for ((name, _, _), got) in cases.iter().zip(&got) {
        eprintln!("{name}: {got:#018x}");
    }
    for ((name, _, want), got) in cases.iter().zip(&got) {
        assert_eq!(*got, *want, "{name}: the coded slices changed");
    }
}

/// FilmCraft's configuration (its writer name, the 16x16 search without the extra starts). The High cases no longer give
/// FilmCraft's own values (0x6223db8241eb7da1, 0x721d6e683f965bf1): rate-distortion optimised quantisation and intra
/// size decisions changed them, and the macroblock tree, B-frames kept as references, inter blocks no longer decimated
/// after rate-distortion optimised quantisation and B_Skip accepted at once only for all but exact direct predictions
/// the Balanced and Quality ones again, B_8x8 macroblocks the Quality one again, and the default adaptive quantisation
/// strength going from 0.6 to 0.15 all but the Speed one, and rate-distortion decisions weighing bits at 0.7 of the
/// lambda and the inter transform size chosen by rate-distortion cost the High ones again, and P partitions chosen by
/// rate-distortion cost the Quality one again, and one-pass rate control spending ahead what the frames in its
/// lookahead are expected to leave unspent the VBR and CBR ones again, and B_Skip chosen by rate-distortion cost the
/// High ones again, and implicit weighted bi-prediction all but the Baseline one: the Main Speed one, FilmCraft's own
/// value until then, too; and the joint refinement of bi-predictions' vectors the High ones again, and the intra
/// candidate analysed in every P macroblock the Balanced ones again, and one-pass I frames given their quantiser by what
/// the P frame after them costs to predict the VBR and CBR ones again, and the macroblock tree's offsets going down to
/// -9 the Balanced and Quality ones again.
#[test]
fn filmcraft_writer_keeps_shared_search_decisions_pinned() {
    let cases = [
        ("high balanced crf", cfg(Profile::High, Preset::Balanced, RateControl::Crf(23.0)), 0x76f1_7cb7_e0a5_fdcau64),
        ("high quality vbr", cfg(Profile::High, Preset::Quality, RateControl::Vbr { target_kbps: 800, max_kbps: 1200 }), 0x37e6_7768_37b6_968d),
        ("main speed qp", cfg(Profile::Main, Preset::Speed, RateControl::Qp(30)), 0x448c_5394_ac93_62d0),
        ("baseline balanced cbr", cfg(Profile::Baseline, Preset::Balanced, RateControl::Cbr { kbps: 600 }), 0x6038_1ff5_982a_600b),
    ];
    let got: Vec<u64> = cases
        .iter()
        .map(|(_, c, _)| {
            let mut c = c.clone();
            c.writer = "filmcraft-h264enc 0.20.1".into();
            slices_hash_with_starts(c, 20, MotionSearchStarts::SeedAndNeighbour)
        })
        .collect();
    for ((name, _, _), got) in cases.iter().zip(&got) {
        eprintln!("FilmCraft {name}: {got:#018x}");
    }
    for ((name, _, want), got) in cases.iter().zip(&got) {
        assert_eq!(*got, *want, "{name}: FilmCraft's coded slices changed");
    }
}
