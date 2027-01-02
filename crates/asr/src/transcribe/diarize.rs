//! Speaker labelling ("who spoke when") without a model.
//!
//! A classical, openly documented method (MFCC statistics + agglomerative clustering, as in the
//! speaker-clustering literature, e.g. Reynolds & Torres-Carrasquillo 2005; no code or data from
//! any implementation is used):
//!
//! 1. The transcript's words are grouped into **chunks**: a new chunk starts at a pause of at least
//!    [`Params::chunk_gap`] or when the chunk reaches [`Params::max_chunk`]; chunks shorter than
//!    [`Params::min_chunk`] are joined to the previous one.
//! 2. Each chunk gets a voice vector: 40-band log-mel energies → DCT → MFCC 1–19 over the chunk's
//!    voiced frames (within 30 dB of its loudest), then the mean and standard deviation of each
//!    coefficient (38 values), each scaled by that coefficient's spread over all voiced frames of
//!    the file.
//! 3. Average-linkage agglomerative clustering with RMS distance merges the closest clusters
//!    until the closest pair is farther apart than [`Params::threshold`] or only
//!    `max_speakers` remain. Clusters holding less than 5 % of the speech are folded into their
//!    nearest neighbour.
//! 4. Speakers are numbered in order of first appearance ("Speaker 1", "Speaker 2"…).
//!
//! It works for interviews and dialogue with distinct voices and clean turns; overlapping speech,
//! very similar voices or music beds confuse it. An app should let the user rename a speaker or
//! assign words to a speaker by hand, as the fallback when it gets them wrong.

use std::sync::OnceLock;

use crate::transcribe::{SAMPLE_RATE, Speaker, TICKS_PER_SAMPLE, Transcript};
use craft_time::Tick;

/// Tunables (defaults chosen on LibriSpeech test-clean dialogues).
#[derive(Clone, Debug, PartialEq)]
pub struct Params {
    pub chunk_gap: Tick,
    pub min_chunk: Tick,
    pub max_chunk: Tick,
    pub threshold: f32,
    pub max_speakers: usize,
}

impl Default for Params {
    fn default() -> Self {
        let ms = |m: i64| Tick(m * TICKS_PER_SAMPLE * SAMPLE_RATE as i64 / 1000);
        Self { chunk_gap: ms(250), min_chunk: ms(700), max_chunk: ms(4000), threshold: 0.4, max_speakers: 6 }
    }
}

const N_MELS: usize = 40;
const N_MFCC: usize = 20;
const FRAME_TICKS: i64 = TICKS_PER_SAMPLE * crate::transcribe::mel::HOP as i64;
/// Agglomerative UPGMA clustering uses the nearest-neighbour chain algorithm with Lance-Williams
/// updates, which takes quadratic worst-case time and space (`O(m^2)`) in the sample size `m`, so
/// at most this many voiced chunks are clustered: all voiced chunks when at most this many exist,
/// otherwise one from each of that many equal stretches of the voiced chunks, at a quasi-random
/// position in the stretch (see [`sample_chunks`]); every other chunk then joins the cluster whose
/// sampled members it is closest to on average (`O(n * m)`). Folding a small cluster afterwards
/// compares its voiced members with the voiced members of the remaining clusters, at worst
/// quadratic in `n`, which `MAX_CHUNKS` bounds. A 48-minute interview has about 800 chunks.
const MAX_CLUSTER_CHUNKS: usize = 256;
/// Beyond this many chunks (about eight hours of dense dialogue) the assignment pass, the
/// small-cluster fold and the per-chunk vectors would still be a document-controlled amount of
/// work, so the transcript keeps a single speaker instead.
const MAX_CHUNKS: usize = 8_192;
/// Frames per analysis window (60 s). The spectrum, mel and MFCC buffers are built one window at a
/// time, never for the whole file (eight hours of power spectrum would be 2.3 GB). A chunk longer
/// than a window (a short chunk after a long gap joins the chunk before it, so a span can run to
/// minutes) is read window by window.
const MAX_CHUNK_FRAMES: usize = 6_000;

/// Why [`diarize`] gave every word one speaker without comparing voices. The speaker keeps the plain
/// name `Speaker 1`; an app that wants to tell the user shows its own (translated) notice.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Degraded {
    /// More turns than the diarization bound (8,192); very long recordings reach it.
    TooManyTurns,
    /// The voice features of the recording could not be allocated.
    OutOfMemory,
}

/// What [`diarize`] did: the number of speakers, and why it fell back to one when it did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Labelling {
    pub speakers: usize,
    pub degraded: Option<Degraded>,
}

/// Word index ranges of the chunks.
pub fn chunks(t: &Transcript, p: &Params) -> Vec<std::ops::Range<usize>> {
    let w = &t.words;
    let mut out: Vec<std::ops::Range<usize>> = Vec::new();
    let mut a = 0;
    for i in 1..=w.len() {
        if i == w.len() || w[i].start - w[i - 1].end >= p.chunk_gap || w[i].end - w[a].start > p.max_chunk {
            if a < i {
                out.push(a..i);
            }
            a = i;
        }
    }
    // join short chunks to the previous one
    let mut merged: Vec<std::ops::Range<usize>> = Vec::new();
    for c in out {
        let dur = w[c.end - 1].end - w[c.start].start;
        match merged.last_mut() {
            Some(l) if dur < p.min_chunk => l.end = c.end,
            _ => merged.push(c),
        }
    }
    // a short first chunk joins the next
    if merged.len() > 1 && w[merged[0].end - 1].end - w[0].start < p.min_chunk {
        let first = merged.remove(0);
        merged[0].start = first.start;
    }
    merged
}

fn dct_table() -> &'static [f32] {
    static DCT: OnceLock<Vec<f32>> = OnceLock::new();
    DCT.get_or_init(|| {
        (0..N_MFCC * N_MELS)
            .map(|i| {
                let (k, m) = (i / N_MELS, i % N_MELS);
                (std::f32::consts::PI * k as f32 * (m as f32 + 0.5) / N_MELS as f32).cos()
            })
            .collect()
    })
}

/// Per 10 ms frame of `audio`: the number of frames, each frame's energy (dB, the sum of its mel
/// energies; negative infinity for a frame with no signal at all, so that digital silence is told
/// from quiet sound before any log floor) and its `N_MFCC` MFCCs (the DCT-II of the log mel
/// energies), frame-major. An error when the memory for them cannot be had.
fn mfcc_frames(audio: &[f32]) -> Result<(usize, Vec<f32>, Vec<f32>), String> {
    let (frames, mel) = crate::transcribe::mel::mel_energies(audio, N_MELS)?;
    // per frame: log energies (dB-ish) and the DCT-II of the log mel
    let mut energy = crate::transcribe::mel::zeroed(frames, "speaker features")?;
    let mut mfcc = crate::transcribe::mel::zeroed(frames.checked_mul(N_MFCC).ok_or("speaker features are too large")?, "speaker features")?;
    let dct = dct_table();
    let mut lm = [0f32; N_MELS];
    for f in 0..frames {
        let mut e = 0f32;
        for m in 0..N_MELS {
            let v = mel[m * frames + f];
            e += v;
            lm[m] = (v + 1e-10).ln();
        }
        energy[f] = if e > 0.0 { 10.0 * (e + 1e-10).log10() } else { f32::NEG_INFINITY };
        for k in 0..N_MFCC {
            mfcc[f * N_MFCC + k] = (0..N_MELS).map(|m| dct[k * N_MELS + m] * lm[m]).sum();
        }
    }
    Ok((frames, energy, mfcc))
}

/// Energy and MFCCs of frames `a..b` of `audio`, computed from that stretch alone (including two
/// hops of left context clamped at the recording start and one analysis window past `b`, so both
/// edge frames are centred on the same real samples as in whole-file extraction). Returns the
/// number of frames produced, at most `b - a`.
fn chunk_mfcc(audio: &[f32], a: usize, b: usize) -> Result<(usize, Vec<f32>, Vec<f32>), String> {
    if a >= b {
        return Ok((0, Vec::new(), Vec::new()));
    }
    // `power_spectrum` centres each frame on `N_FFT / 2 = 200` preceding samples; two hops
    // (320 samples) supply full left context without reflecting at internal window boundaries,
    // while clamping at 0 preserves reflection at the recording start.
    let pad_frames = a.min(2);
    let start_frame = a - pad_frames;
    let lo = start_frame.saturating_mul(crate::transcribe::mel::HOP).min(audio.len());
    let hi = b.saturating_mul(crate::transcribe::mel::HOP).saturating_add(crate::transcribe::mel::N_FFT).min(audio.len());
    let Some(slice) = audio.get(lo..hi) else { return Ok((0, Vec::new(), Vec::new())) };
    let (frames, mut energy, mut mfcc) = mfcc_frames(slice)?;
    let skip = pad_frames.min(frames);
    let keep = frames.saturating_sub(skip).min(b.saturating_sub(a));
    if skip > 0 {
        energy.drain(..skip);
        mfcc.drain(..skip * N_MFCC);
    }
    energy.truncate(keep);
    mfcc.truncate(keep * N_MFCC);
    Ok((keep, energy, mfcc))
}

/// A chunk's voice: mean and standard deviation of MFCC 1..N over its voiced frames (the vector
/// the clustering compares), the number of voiced frames (its weight), and the sums the file-wide
/// yardstick needs.
struct ChunkVoice {
    vector: Vec<f32>,
    weight: f32,
    sum: [f64; N_MFCC],
    sumsq: [f64; N_MFCC],
}

/// The voice of frames `a..b`, read in windows of at most [`MAX_CHUNK_FRAMES`] so memory is
/// bounded by a window however long the chunk. A frame is voiced when its energy is within 30 dB
/// of the chunk's peak and it has any signal at all (a frame of digital silence has an energy of
/// negative infinity and carries no voice and no weight; a quiet frame, however quiet, is still
/// sound). A chunk longer than one window is read twice: once for its energies and peak, once for
/// the MFCCs of its voiced frames. An error when the memory for a window's features cannot be had.
fn chunk_voice(audio: &[f32], a: usize, b: usize, progress: &mut dyn FnMut() -> bool) -> Result<ChunkVoice, Stop> {
    let mut out = ChunkVoice { vector: vec![0f32; 2 * (N_MFCC - 1)], weight: 0.0, sum: [0.0; N_MFCC], sumsq: [0.0; N_MFCC] };
    let windows: Vec<(usize, usize)> = (a..b).step_by(MAX_CHUNK_FRAMES).map(|lo| (lo, lo.saturating_add(MAX_CHUNK_FRAMES).min(b))).collect();
    let mut single = None;
    let mut peak = f32::NEG_INFINITY;
    for &(lo, hi) in &windows {
        if !progress() {
            return Err(Stop::Cancelled);
        }
        let (_, energy, mfcc) = chunk_mfcc(audio, lo, hi).map_err(|_| Stop::Feature(()))?;
        peak = energy.iter().copied().fold(peak, f32::max);
        if windows.len() == 1 {
            single = Some((energy, mfcc));
        }
    }
    let floor = peak - 30.0;
    let mut add = |energy: &[f32], mfcc: &[f32]| {
        for (f, &e) in energy.iter().enumerate() {
            if e.is_finite() && e > floor {
                out.weight += 1.0;
                for k in 1..N_MFCC {
                    let x = mfcc.get(f * N_MFCC + k).copied().unwrap_or(0.0) as f64;
                    out.sum[k] += x;
                    out.sumsq[k] += x * x;
                }
            }
        }
    };
    match single {
        Some((energy, mfcc)) => add(&energy, &mfcc),
        None => {
            for &(lo, hi) in &windows {
                if !progress() {
                    return Err(Stop::Cancelled);
                }
                let (_, energy, mfcc) = chunk_mfcc(audio, lo, hi).map_err(|_| Stop::Feature(()))?;
                add(&energy, &mfcc);
            }
        }
    }
    if out.weight > 0.0 {
        let n = out.weight as f64;
        for k in 1..N_MFCC {
            let mean = out.sum[k] / n;
            let var = (out.sumsq[k] / n - mean * mean).max(0.0);
            out.vector[k - 1] = mean as f32;
            out.vector[N_MFCC - 1 + k - 1] = var.sqrt() as f32;
        }
    }
    Ok(out)
}

/// Root-mean-square difference between two voice vectors (zero when either is empty).
fn rms_distance(a: &[f32], b: &[f32]) -> f32 {
    (a.iter().zip(b).map(|(x, y)| (x - y).powi(2)).sum::<f32>() / a.len().max(1) as f32).sqrt()
}

/// The voiced chunks that take part in the agglomerative step: zero-weight (silent) chunks are
/// dropped first; if at most [`MAX_CLUSTER_CHUNKS`] voiced chunks remain, all of them are used,
/// otherwise one is picked from each of that many equal stretches of the voiced chunks. The pick
/// inside a stretch follows the golden-ratio sequence, so it is spread over the stretch's
/// positions rather than tied to one of them: taking the heaviest (or the first, or the last)
/// chunk of every stretch would sample one voice only from a dialogue whose turns alternate two
/// chunks per stretch, or whose answers always outweigh the questions.
pub(crate) fn sample_chunks(n: usize, weight: &[f32]) -> Vec<usize> {
    let voiced: Vec<usize> = (0..n).filter(|&i| weight.get(i).copied().unwrap_or(0.0) > 0.0).collect();
    if voiced.len() <= MAX_CLUSTER_CHUNKS {
        return voiced;
    }
    const GOLDEN: f64 = 0.618_033_988_749_895;
    let nv = voiced.len();
    (0..MAX_CLUSTER_CHUNKS)
        .map(|k| {
            let lo = k * nv / MAX_CLUSTER_CHUNKS;
            let hi = ((k + 1) * nv / MAX_CLUSTER_CHUNKS).clamp(lo + 1, nv);
            let pos = ((k + 1) as f64 * GOLDEN).fract();
            let pick = lo + ((pos * (hi - lo) as f64) as usize).min(hi - lo - 1);
            voiced[pick]
        })
        .collect()
}

/// UPGMA average-linkage agglomerative clustering in `O(m^2)` worst-case time and space via the
/// nearest-neighbour chain algorithm with Lance-Williams distance updates. Replays the `m - 1`
/// merges in non-decreasing distance order and stops once the next merge exceeds `threshold` and
/// at most `max_speakers` clusters remain.
pub(crate) fn cluster_upgma(
    dist: &mut [f32],
    m: usize,
    threshold: f32,
    max_speakers: usize,
    progress: &mut dyn FnMut() -> bool,
) -> Result<Vec<Vec<usize>>, Stop> {
    if m == 0 {
        return Ok(Vec::new());
    }
    if m == 1 {
        return Ok(vec![vec![0]]);
    }
    let mut active = vec![true; m];
    let mut size = vec![1.0f32; m];
    let mut chain: Vec<usize> = Vec::with_capacity(m);
    let mut merges: Vec<(usize, usize, f32)> = Vec::with_capacity(m - 1);
    let mut remaining = m;
    let mut next_seed = 0usize;

    while remaining > 1 {
        if !progress() {
            return Err(Stop::Cancelled);
        }
        if chain.is_empty() {
            while next_seed < m && !active[next_seed] {
                next_seed += 1;
            }
            if next_seed >= m {
                break;
            }
            chain.push(next_seed);
        }
        let Some(&top) = chain.last() else { break };
        let prev = (chain.len() >= 2).then(|| chain[chain.len() - 2]);
        // Find the nearest active neighbour of `top`. On exact distance ties, prefer `prev` so
        // reciprocal nearest neighbours merge immediately without cycling.
        let mut best_d = f32::INFINITY;
        let mut best_j = usize::MAX;
        let row = top * m;
        for (j, &is_active) in active.iter().enumerate() {
            if !is_active || j == top {
                continue;
            }
            let d = dist[row + j];
            let cmp = d.total_cmp(&best_d);
            if best_j == usize::MAX || cmp.is_lt() || (cmp.is_eq() && Some(j) == prev) {
                best_d = d;
                best_j = j;
            }
        }
        if best_j == usize::MAX {
            break;
        }
        if Some(best_j) == prev {
            chain.pop();
            chain.pop();
            let (sa, sb) = if top < best_j { (top, best_j) } else { (best_j, top) };
            merges.push((sa, sb, best_d));
            let (na, nb) = (size[sa], size[sb]);
            let denom = (na + nb).max(1.0);
            active[sb] = false;
            size[sa] = na + nb;
            remaining -= 1;
            if sa < next_seed {
                next_seed = sa;
            }
            for (k, &is_active) in active.iter().enumerate() {
                if !is_active || k == sa {
                    continue;
                }
                let da = dist[sa * m + k];
                let db = dist[sb * m + k];
                // Clamp to min(da, db) so floating-point rounding never breaks UPGMA monotonicity.
                let d = ((na * da + nb * db) / denom).max(da.min(db));
                dist[sa * m + k] = d;
                dist[k * m + sa] = d;
            }
        } else {
            chain.push(best_j);
        }
    }

    // UPGMA is reducible and monotone, so sorting the recorded merges stably by distance yields
    // a minimum-distance-first merge sequence with every child merge preceding its parent. Equal
    // distances keep the chain's order, which can differ from a scan for the smallest pair: when
    // ties straddle the cutoff (the threshold, or the speaker cap), either tied partition is a
    // valid result.
    merges.sort_by(|a, b| a.2.total_cmp(&b.2));
    let mut clusters: Vec<Vec<usize>> = (0..m).map(|i| vec![i]).collect();
    let mut count = m;
    for (sa, sb, d) in merges {
        if count <= 1 || (d > threshold && count <= max_speakers) {
            break;
        }
        let b = std::mem::take(&mut clusters[sb]);
        clusters[sa].extend(b);
        count -= 1;
    }
    Ok(clusters.into_iter().filter(|c| !c.is_empty()).collect())
}

/// Fold clusters holding less than 5 % of the voiced frames into their nearest neighbour.
/// Distances are averaged over positive-weight (voiced) members only so silent chunks assigned to
/// a cluster for word labelling never skew which speaker absorbs a rare voice.
fn fold_rare_clusters(members: &mut Vec<Vec<usize>>, vecs: &[Vec<f32>], weight: &[f32]) {
    let voiced = |i: usize| weight.get(i).copied().unwrap_or(0.0) > 0.0;
    let link_voiced = |a: &[usize], b: &[usize]| -> f32 {
        let mut s = 0f32;
        let mut pairs = 0usize;
        for &i in a {
            if !voiced(i) {
                continue;
            }
            let vi = vecs.get(i).map(Vec::as_slice).unwrap_or(&[]);
            for &j in b {
                if !voiced(j) {
                    continue;
                }
                s += rms_distance(vi, vecs.get(j).map(Vec::as_slice).unwrap_or(&[]));
                pairs += 1;
            }
        }
        if pairs > 0 { s / pairs as f32 } else { f32::INFINITY }
    };
    let total: f32 = weight.iter().sum::<f32>().max(1.0);
    loop {
        if members.len() <= 1 {
            break;
        }
        // Fold the smallest under-threshold cluster first so noise fragments merge before larger ones.
        let small = members
            .iter()
            .enumerate()
            .map(|(idx, c)| (idx, c.iter().map(|&i| weight.get(i).copied().unwrap_or(0.0)).sum::<f32>()))
            .filter(|&(_, w)| w < 0.05 * total)
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(idx, _)| idx);
        let Some(si) = small else { break };
        let s = members.remove(si);
        let near = (0..members.len()).map(|a| (link_voiced(&s, &members[a]), a)).min_by(|x, y| x.0.total_cmp(&y.0)).map_or(0, |x| x.1);
        members[near].extend(s);
    }
}

/// Label the speakers of `t` from `audio` (mono 16 kHz, the transcript's time base). Replaces
/// `t.speakers` and every word's speaker; returns the number of speakers found, and why every word
/// got one speaker when the voices could not be compared.
pub fn diarize(audio: &[f32], t: &mut Transcript, p: &Params) -> Labelling {
    // this entry point takes no cancellation input, so its callback never stops the labelling
    diarize_cancellable(audio, t, p, &mut |_, _| true).unwrap_or(Labelling { speakers: 1, degraded: None })
}

/// diarize with the caller's progress callback, polled between feature windows and between
/// clustering passes: false from it stops the labelling with SpeechError::Cancelled, and t is
/// left as it was. Long files label up to MAX_CHUNKS chunks here, so a cancel request is honoured
/// during that work instead of after it.
pub(crate) fn diarize_cancellable(
    audio: &[f32],
    t: &mut Transcript,
    p: &Params,
    progress: crate::transcribe::ProgressFn<'_>,
) -> Result<Labelling, crate::transcribe::SpeechError> {
    diarize_with_limit(audio, t, p, MAX_CHUNKS, progress).map_err(|stop| match stop {
        Stop::Feature(()) => crate::transcribe::SpeechError::Model("speaker features".into()),
        Stop::Cancelled => crate::transcribe::SpeechError::Cancelled,
    })
}

/// Why labelling stopped early.
#[derive(Debug)]
pub(crate) enum Stop {
    Cancelled,
    Feature(()),
}

fn diarize_with_limit(
    audio: &[f32],
    t: &mut Transcript,
    p: &Params,
    max_chunks: usize,
    progress: crate::transcribe::ProgressFn<'_>,
) -> Result<Labelling, Stop> {
    let ch = chunks(t, p);
    if t.words.is_empty() {
        t.speakers.clear();
        return Ok(Labelling { speakers: 0, degraded: None });
    }
    let one = |t: &mut Transcript, degraded: Option<Degraded>| {
        t.speakers = vec![Speaker::new("Speaker 1")];
        for w in &mut t.words {
            w.speaker = Some(0);
        }
        Labelling { speakers: 1, degraded }
    };
    if ch.len() < 2 {
        return Ok(one(t, None));
    }
    if ch.len() > max_chunks {
        return Ok(one(t, Some(Degraded::TooManyTurns)));
    }
    let frames = audio.len() / crate::transcribe::mel::HOP;
    // chunk vectors: mean and std of MFCC 1..N over the chunk's voiced frames, computed chunk by
    // chunk in bounded windows, so memory is bounded by a window, not by the file
    let mut vecs: Vec<Vec<f32>> = Vec::new();
    let mut weight: Vec<f32> = Vec::new();
    // running sums of the MFCCs over every chunk's voiced frames, for the yardstick below
    let mut sum = [0f64; N_MFCC];
    let mut sumsq = [0f64; N_MFCC];
    let mut count = 0f64;
    for c in &ch {
        let a = ((t.words[c.start].start.0 / FRAME_TICKS).max(0) as usize).min(frames);
        let b = ((t.words[c.end - 1].end.0 / FRAME_TICKS).max(0) as usize).min(frames).max(a);
        // without the memory for a window's features, every word stays with one speaker
        let cv = match chunk_voice(audio, a, b, &mut || progress(0.96, "Labelling speakers")) {
            Ok(cv) => cv,
            Err(Stop::Cancelled) => return Err(Stop::Cancelled),
            // without the memory for a window's features, every word stays with one speaker
            Err(Stop::Feature(())) => return Ok(one(t, Some(Degraded::OutOfMemory))),
        };
        for k in 1..N_MFCC {
            sum[k] += cv.sum[k];
            sumsq[k] += cv.sumsq[k];
        }
        count += cv.weight as f64;
        vecs.push(cv.vector);
        weight.push(cv.weight);
    }
    // scale each dimension by its spread over the voiced frames of every chunk (an absolute
    // yardstick: one voice stays close to itself however many chunks there are)
    let nf = count.max(1.0);
    for k in 1..N_MFCC {
        let mean = sum[k] / nf;
        let sd = ((sumsq[k] / nf - mean * mean).max(0.0).sqrt() as f32).max(1e-6);
        for v in &mut vecs {
            v[k - 1] = (v[k - 1] - mean as f32) / sd;
            v[N_MFCC - 1 + k - 1] /= sd;
        }
    }
    // the chunks that take part in the agglomerative step (all of them on a short file)
    let n = vecs.len();
    let sample = sample_chunks(n, &weight);
    let m = sample.len();
    let vec_of = |s: usize| vecs.get(sample.get(s).copied().unwrap_or(0)).map(Vec::as_slice).unwrap_or(&[]);
    // UPGMA average-linkage agglomerative clustering in O(m^2) via nearest-neighbour chain
    let Ok(mut dist) = crate::transcribe::mel::zeroed(m * m, "speaker distances") else {
        return Ok(one(t, Some(Degraded::OutOfMemory)));
    };
    for i in 0..m {
        for j in i + 1..m {
            let d = rms_distance(vec_of(i), vec_of(j));
            dist[i * m + j] = d;
            dist[j * m + i] = d;
        }
    }
    let max_speakers = p.max_speakers.max(1);
    let clusters = cluster_upgma(&mut dist, m, p.threshold, max_speakers, &mut || progress(0.96, "Labelling speakers"))?;
    // every chunk's cluster: a sampled chunk keeps its own, any other joins the cluster whose
    // sampled members it is closest to on average
    let mut label = vec![usize::MAX; n];
    for (ci, c) in clusters.iter().enumerate() {
        for &s in c {
            if let Some(l) = sample.get(s).and_then(|&i| label.get_mut(i)) {
                *l = ci;
            }
        }
    }
    for (i, slot_label) in label.iter_mut().enumerate() {
        if *slot_label != usize::MAX {
            continue;
        }
        let v = vecs.get(i).map(Vec::as_slice).unwrap_or(&[]);
        let nearest = clusters
            .iter()
            .enumerate()
            .map(|(ci, c)| (c.iter().map(|&s| rms_distance(v, vec_of(s))).sum::<f32>() / c.len().max(1) as f32, ci))
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .map(|x| x.1)
            .unwrap_or(0);
        *slot_label = nearest;
    }
    // fold clusters with < 5 % of the voiced frames into their nearest neighbour (over voiced chunks)
    let mut members: Vec<Vec<usize>> = (0..clusters.len()).map(|ci| (0..n).filter(|&i| label[i] == ci).collect()).collect();
    fold_rare_clusters(&mut members, &vecs, &weight);
    if members.len() <= 1 {
        return Ok(one(t, None));
    }
    // number speakers by first appearance
    for (ci, c) in members.iter().enumerate() {
        for &i in c {
            if let Some(l) = label.get_mut(i) {
                *l = ci;
            }
        }
    }
    let mut order: Vec<usize> = Vec::new();
    for &l in &label {
        if !order.contains(&l) {
            order.push(l);
        }
    }
    for (k, c) in ch.iter().enumerate() {
        let sp = order.iter().position(|&o| o == label[k]).unwrap_or(0) as u32;
        for w in &mut t.words[c.clone()] {
            w.speaker = Some(sp);
        }
    }
    t.speakers = (0..order.len()).map(|i| Speaker::new(format!("Speaker {}", i + 1))).collect();
    Ok(Labelling { speakers: order.len(), degraded: None })
}

/// Summary of a cross-clip speaker matching pass.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CrossClipMatchReport {
    /// Distinct voices identified across all transcripts that carried embeddings.
    pub unified_speakers: usize,
    /// Number of speaker entries whose display name was updated to match another clip.
    pub speakers_renamed: usize,
}

fn is_generic_speaker_name(name: &str) -> bool {
    name.trim().strip_prefix("Speaker ").is_some_and(|rest| !rest.is_empty() && rest.chars().all(|c| c.is_ascii_digit()))
}

/// Unify speaker names across multiple clip transcripts in a sequence by comparing their neural
/// speaker centroids (`Speaker::embedding`) with cosine similarity.
///
/// Any speaker already renamed by the user (i.e. not matching `"Speaker <N>"`) becomes the
/// canonical name for its matched cluster across all clips. Transcripts without embeddings are
/// left untouched.
pub fn match_speakers_across_clips(transcripts: &mut [&mut Transcript], similarity_threshold: f32) -> CrossClipMatchReport {
    let threshold = if similarity_threshold.is_finite() { similarity_threshold.clamp(0.0, 1.0) } else { 0.68 };
    struct VoiceCluster {
        centroid: Vec<f32>,
        count: usize,
        name: String,
        user_named: bool,
    }
    let mut clusters: Vec<VoiceCluster> = Vec::new();
    // Reserve names retained by speakers skipped for lacking embeddings so newly generated
    // generic labels ("Speaker N") never collide with an untouched speaker's display name.
    let mut reserved_names: std::collections::HashSet<String> = std::collections::HashSet::new();
    for t in transcripts.iter() {
        for sp in &t.speakers {
            let has_emb = sp.embedding.as_deref().is_some_and(|e| !e.is_empty() && e.iter().all(|x| x.is_finite()));
            if !has_emb && !sp.name.trim().is_empty() {
                reserved_names.insert(sp.name.clone());
            }
        }
    }
    let mut next_generic_num = 1usize;
    let mut alloc_generic = |reserved: &mut std::collections::HashSet<String>| -> String {
        loop {
            let candidate = format!("Speaker {next_generic_num}");
            next_generic_num += 1;
            if reserved.insert(candidate.clone()) {
                return candidate;
            }
        }
    };
    // Map each (clip_idx, speaker_idx) with an embedding to its cluster index.
    let mut assignments: Vec<(usize, usize, usize)> = Vec::new();

    for (ci, t) in transcripts.iter().enumerate() {
        for (si, sp) in t.speakers.iter().enumerate() {
            let Some(emb) = sp.embedding.as_deref().filter(|e| !e.is_empty() && e.iter().all(|x| x.is_finite())) else {
                continue;
            };
            let user_named = !is_generic_speaker_name(&sp.name) && !sp.name.trim().is_empty();
            let best = clusters
                .iter()
                .enumerate()
                .filter(|(_, c)| c.centroid.len() == emb.len() && !(user_named && c.user_named && c.name != sp.name))
                .map(|(k, c)| (k, super::diarize_neural::cosine_similarity(&c.centroid, emb)))
                .max_by(|a, b| a.1.total_cmp(&b.1));
            let cluster_idx = match best {
                Some((k, sim)) if sim >= threshold => {
                    let c = &mut clusters[k];
                    let prev = c.count as f32;
                    for (dst, &x) in c.centroid.iter_mut().zip(emb.iter()) {
                        *dst = (*dst * prev + x) / (prev + 1.0);
                    }
                    let _ = super::diarize_neural::l2_normalize(&mut c.centroid);
                    c.count += 1;
                    if user_named && !c.user_named {
                        c.name = sp.name.clone();
                        c.user_named = true;
                        reserved_names.insert(sp.name.clone());
                    }
                    k
                }
                _ => {
                    let mut c = emb.to_vec();
                    let _ = super::diarize_neural::l2_normalize(&mut c);
                    let k = clusters.len();
                    let name = if user_named {
                        reserved_names.insert(sp.name.clone());
                        sp.name.clone()
                    } else {
                        alloc_generic(&mut reserved_names)
                    };
                    clusters.push(VoiceCluster { centroid: c, count: 1, name, user_named });
                    k
                }
            };
            assignments.push((ci, si, cluster_idx));
        }
    }

    let mut renamed = 0usize;
    for (ci, si, k) in assignments {
        let target = &clusters[k].name;
        if transcripts[ci].speakers[si].name != *target {
            transcripts[ci].speakers[si].name = target.clone();
            renamed += 1;
        }
    }
    CrossClipMatchReport { unified_speakers: clusters.len(), speakers_renamed: renamed }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::transcribe::{Word, seconds_tick};

    /// A synthetic "voice": a pulse train at `f0` through two resonances (formants), with a slow
    /// syllable envelope.
    fn voice(f0: f32, formants: [(f32, f32); 2], secs: f32, seed: u32) -> Vec<f32> {
        let n = (secs * 16_000.0) as usize;
        let mut out = vec![0f32; n];
        let mut phase = 0f32;
        let mut st = [[0f32; 2]; 2];
        let mut rng = seed;
        for (i, o) in out.iter_mut().enumerate() {
            let t = i as f32 / 16_000.0;
            let jitter = 1.0 + 0.03 * (2.0 * std::f32::consts::PI * 5.0 * t).sin();
            phase += f0 * jitter / 16_000.0;
            let mut x = if phase >= 1.0 {
                phase -= 1.0;
                1.0
            } else {
                0.0
            };
            rng = rng.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            x += ((rng >> 8) as f32 / (1u32 << 24) as f32 - 0.5) * 0.02;
            let mut y = 0f32;
            for (k, (fc, bw)) in formants.iter().enumerate() {
                let r = (-std::f32::consts::PI * bw / 16_000.0).exp();
                let a1 = 2.0 * r * (2.0 * std::f32::consts::PI * fc / 16_000.0).cos();
                let a2 = -r * r;
                let v = x + a1 * st[k][0] + a2 * st[k][1];
                st[k][1] = st[k][0];
                st[k][0] = v;
                y += v;
            }
            let env = (std::f32::consts::PI * (t * 4.0).fract()).sin().max(0.0);
            *o = y * env * 0.05;
        }
        out
    }

    #[test]
    fn two_synthetic_voices_are_told_apart() {
        let a = |s| voice(110.0, [(600.0, 90.0), (1100.0, 120.0)], 2.0, s);
        let b = |s| voice(230.0, [(400.0, 80.0), (2600.0, 150.0)], 2.0, s);
        let silence = vec![0f32; 8000];
        let turns = [true, false, true, true, false, false, true, false];
        let mut audio = Vec::new();
        let mut words = Vec::new();
        for (k, &is_a) in turns.iter().enumerate() {
            let t0 = audio.len() as f64 / 16_000.0;
            audio.extend(if is_a { a(k as u32) } else { b(k as u32) });
            // four 0.5 s "words" per turn
            for w in 0..4 {
                let s = t0 + w as f64 * 0.5;
                words.push(Word::new(format!("w{k}.{w}"), seconds_tick(s), seconds_tick(s + 0.45)));
            }
            audio.extend(&silence);
        }
        let mut t = Transcript { words, ..Default::default() };
        let n = diarize(&audio, &mut t, &Params::default()).speakers;
        assert_eq!(n, 2);
        for (k, &is_a) in turns.iter().enumerate() {
            let want = if is_a { 0 } else { 1 };
            for w in &t.words[k * 4..k * 4 + 4] {
                assert_eq!(w.speaker, Some(want), "turn {k}");
            }
        }
        assert_eq!(t.speakers[1].name, "Speaker 2");
        t.check().unwrap();
    }

    #[test]
    fn one_voice_is_one_speaker() {
        let audio = voice(140.0, [(500.0, 90.0), (1500.0, 120.0)], 12.0, 1);
        let words = (0..20).map(|i| Word::new("x", seconds_tick(i as f64 * 0.6), seconds_tick(i as f64 * 0.6 + 0.4))).collect();
        let mut t = Transcript { words, ..Default::default() };
        assert_eq!(diarize(&audio, &mut t, &Params::default()).speakers, 1);
        assert!(t.words.iter().all(|w| w.speaker == Some(0)));
    }

    #[test]
    fn a_transcript_without_words_keeps_no_speakers() {
        let mut t = Transcript { speakers: vec![Speaker::new("Speaker 1")], ..Default::default() };
        assert_eq!(diarize(&[], &mut t, &Params::default()).speakers, 0);
        assert!(t.speakers.is_empty(), "the old labels are replaced, as the docs say");
    }

    #[test]
    fn chunks_split_at_pauses_and_join_short_ones() {
        let w = |a: f64, b: f64| Word::new("x", seconds_tick(a), seconds_tick(b));
        let t = Transcript { words: vec![w(0.0, 0.5), w(0.5, 1.0), w(2.0, 2.2), w(3.0, 3.6), w(3.6, 4.4)], ..Default::default() };
        assert_eq!(chunks(&t, &Params::default()), vec![0..3, 3..5]);
    }

    #[test]
    fn hostile_words_never_panic() {
        let audio = voice(140.0, [(500.0, 90.0), (1500.0, 120.0)], 3.0, 1);
        let hostile = vec![
            Word::new("", Tick(i64::MIN), Tick(i64::MIN)),
            Word::new("x", Tick(i64::MAX - 1), Tick(i64::MAX)),
            Word::new("back", seconds_tick(2.0), seconds_tick(1.0)),
            Word::new("y", Tick(i64::MIN), Tick(i64::MAX)),
            Word::new("past", seconds_tick(50.0), seconds_tick(60.0)),
            Word::new("z", Tick(-1), Tick(0)),
        ];
        for words in [hostile.clone(), hostile.into_iter().rev().collect()] {
            let mut t = Transcript { words, ..Default::default() };
            let _ = chunks(&t, &Params::default());
            diarize(&audio, &mut t, &Params::default());
            diarize(&[], &mut t, &Params::default());
            assert!(t.words.iter().all(|w| w.speaker.is_some_and(|s| (s as usize) < t.speakers.len())));
        }
    }

    #[test]
    fn a_long_file_with_more_chunks_than_are_clustered_still_gets_its_speakers() {
        // two voices taking 300 turns: more chunks than MAX_CLUSTER_CHUNKS
        let p = Params { chunk_gap: seconds_tick(0.05), min_chunk: seconds_tick(0.15), ..Default::default() };
        let turns: Vec<bool> = (0..300).map(|k| matches!(k % 5, 0 | 2 | 3)).collect();
        let (audio, mut t) = dialogue(&turns, 0.35, 0.35, 0.1);
        assert!(chunks(&t, &p).len() > MAX_CLUSTER_CHUNKS);
        let n = diarize(&audio, &mut t, &p);
        assert_eq!(n, Labelling { speakers: 2, degraded: None });
        assert_eq!(wrong_turns(&t, &turns), 0, "turns labelled with the wrong speaker");
        t.check().unwrap();
    }

    /// `turns` of two voices (`true` is voice A) with per-voice turn lengths, `gap` seconds apart;
    /// three equal "words" per turn. Returns the audio and the transcript.
    fn dialogue(turns: &[bool], secs_a: f32, secs_b: f32, gap: f32) -> (Vec<f32>, Transcript) {
        let silence = vec![0f32; (gap * 16_000.0) as usize];
        let mut audio = Vec::new();
        let mut words = Vec::new();
        for (k, &is_a) in turns.iter().enumerate() {
            let t0 = audio.len() as f64 / 16_000.0;
            let secs = if is_a { secs_a } else { secs_b };
            audio.extend(if is_a {
                voice(110.0, [(600.0, 90.0), (1100.0, 120.0)], secs, k as u32)
            } else {
                voice(230.0, [(400.0, 80.0), (2600.0, 150.0)], secs, k as u32)
            });
            let step = secs as f64 / 3.0;
            for w in 0..3 {
                let s = t0 + w as f64 * step;
                words.push(Word::new(format!("w{k}.{w}"), seconds_tick(s), seconds_tick(s + step * 0.9)));
            }
            audio.extend(&silence);
        }
        (audio, Transcript { words, ..Default::default() })
    }

    /// How many turns of a `dialogue` transcript have a word with the wrong speaker (voice A is
    /// speaker 0), or none.
    fn wrong_turns(t: &Transcript, turns: &[bool]) -> usize {
        turns.iter().enumerate().filter(|&(k, &is_a)| (k * 3..k * 3 + 3).any(|i| t.words[i].speaker != Some(if is_a { 0 } else { 1 }))).count()
    }

    #[test]
    fn strictly_alternating_equal_turns_are_sampled_from_both_voices() {
        // 512 turns, A B A B..., all the same length: two chunks per sampling stretch, and the two
        // weigh the same, so a tie-break that always takes the same side would sample one voice only
        let p = Params { chunk_gap: seconds_tick(0.05), min_chunk: seconds_tick(0.15), ..Default::default() };
        let turns: Vec<bool> = (0..512).map(|k| k % 2 == 0).collect();
        let (audio, mut t) = dialogue(&turns, 0.25, 0.25, 0.1);
        assert_eq!(chunks(&t, &p).len(), 512);
        assert_eq!(diarize(&audio, &mut t, &p), Labelling { speakers: 2, degraded: None });
        assert_eq!(wrong_turns(&t, &turns), 0, "turns labelled with the wrong speaker");
        t.check().unwrap();
    }

    #[test]
    fn short_questions_between_long_answers_are_still_a_speaker() {
        // 512 turns, a short question then a twice-as-long answer: the answer outweighs the
        // question in every two-chunk stretch, so a sample of the heaviest chunks would hold the
        // answering voice only
        let p = Params { chunk_gap: seconds_tick(0.05), min_chunk: seconds_tick(0.15), ..Default::default() };
        let turns: Vec<bool> = (0..512).map(|k| k % 2 == 0).collect();
        let (audio, mut t) = dialogue(&turns, 0.2, 0.4, 0.1);
        assert_eq!(chunks(&t, &p).len(), 512);
        assert_eq!(diarize(&audio, &mut t, &p), Labelling { speakers: 2, degraded: None });
        assert_eq!(wrong_turns(&t, &turns), 0, "turns labelled with the wrong speaker");
        t.check().unwrap();
    }

    #[test]
    fn a_chunk_longer_than_a_window_is_read_to_its_end() {
        // 2 s of a voice, 90 s of nothing, 0.5 s of the voice again: one chunk spanning 92.5 s, longer
        // than an analysis window, whose later speech must still count
        let mut audio = voice(110.0, [(600.0, 90.0), (1100.0, 120.0)], 2.0, 1);
        audio.extend(vec![0f32; 90 * 16_000]);
        audio.extend(voice(110.0, [(600.0, 90.0), (1100.0, 120.0)], 0.5, 2));
        let frames = audio.len() / crate::transcribe::mel::HOP;
        let whole = chunk_voice(&audio, 0, frames, &mut || true).unwrap();
        let first = chunk_voice(&audio, 0, 200, &mut || true).unwrap();
        assert!(whole.weight > first.weight + 30.0, "later speech counts: {} voiced frames in all, {} in the first 2 s", whole.weight, first.weight);
        assert_eq!(chunk_voice(&audio, 400, 1000, &mut || true).unwrap().weight, 0.0, "digital silence carries no weight");
    }

    #[test]
    fn chunk_mfcc_matches_whole_file_across_window_seams() {
        let audio = voice(140.0, [(500.0, 90.0), (1500.0, 120.0)], 1.0, 7);
        let (all_frames, all_energy, all_mfcc) = mfcc_frames(&audio).unwrap();
        assert_eq!(all_frames, 100);
        for (a, b) in [(0, 25), (1, 25), (20, 60), (60, 100)] {
            let (n, e, m) = chunk_mfcc(&audio, a, b).unwrap();
            assert_eq!(n, b - a, "range {a}..{b}");
            for f in 0..n {
                assert!((e[f] - all_energy[a + f]).abs() < 1e-4, "energy mismatch at frame {} in {a}..{b}: {} vs {}", a + f, e[f], all_energy[a + f]);
                for k in 0..N_MFCC {
                    assert!((m[f * N_MFCC + k] - all_mfcc[(a + f) * N_MFCC + k]).abs() < 1e-3, "mfcc[{k}] mismatch at frame {} in {a}..{b}", a + f);
                }
            }
        }
    }

    #[test]
    fn quiet_frames_are_voice_and_frames_of_nothing_are_not() {
        // a voice 160 dB down is still a signal; samples that are exactly zero are not
        let quiet: Vec<f32> = voice(110.0, [(600.0, 90.0), (1100.0, 120.0)], 1.0, 3).iter().map(|v| v * 1e-8).collect();
        assert!(quiet.iter().any(|&v| v != 0.0));
        let frames = quiet.len() / crate::transcribe::mel::HOP;
        assert!(chunk_voice(&quiet, 0, frames, &mut || true).unwrap().weight > 50.0, "a quiet voice has voiced frames");
        let nothing = vec![0f32; quiet.len()];
        assert_eq!(chunk_voice(&nothing, 0, frames, &mut || true).unwrap().weight, 0.0, "frames of nothing carry no weight");
    }

    #[test]
    fn a_cancel_request_during_labelling_stops_it_and_leaves_the_transcript_alone() {
        // several turns of two voices; the progress callback says stop on its third poll, after
        // labelling has started
        let p = Params::default();
        let mut audio = Vec::new();
        let mut words = Vec::new();
        for k in 0..12usize {
            let t0 = audio.len() as f64 / 16_000.0;
            if k % 2 == 0 {
                audio.extend(voice(110.0, [(600.0, 90.0), (1100.0, 120.0)], 0.8, k as u32));
            } else {
                audio.extend(voice(230.0, [(400.0, 80.0), (2600.0, 150.0)], 0.8, k as u32));
            }
            words.push(Word::new(format!("w{k}"), seconds_tick(t0), seconds_tick(t0 + 0.75)));
            audio.extend(vec![0f32; 8_000]);
        }
        let mut t = Transcript { language: "en".into(), source: "test".into(), speakers: Vec::new(), words };
        let before = t.clone();
        let mut polls = 0;
        let result = diarize_cancellable(&audio, &mut t, &p, &mut |_, _| {
            polls += 1;
            polls < 3
        });
        assert_eq!(result, Err(crate::transcribe::SpeechError::Cancelled));
        assert!(polls >= 3, "labelling polled {polls} times");
        assert_eq!(t, before, "a cancelled labelling leaves the transcript as it was");
        // without a cancel it labels
        let mut t2 = before.clone();
        assert!(diarize_cancellable(&audio, &mut t2, &p, &mut |_, _| true).is_ok());
    }

    #[test]
    fn digital_silence_carries_no_weight() {
        // 384 turns: A, B, then a "turn" of nothing at all (words over zero samples), more chunks than
        // are clustered. The silent chunks must not be sampled as a voice of their own.
        let p = Params { chunk_gap: seconds_tick(0.05), min_chunk: seconds_tick(0.15), ..Default::default() };
        let silence = vec![0f32; 1600];
        let mut audio = Vec::new();
        let mut words = Vec::new();
        let mut voiced_turns = Vec::new();
        for k in 0..384usize {
            let t0 = audio.len() as f64 / 16_000.0;
            match k % 3 {
                0 => audio.extend(voice(110.0, [(600.0, 90.0), (1100.0, 120.0)], 0.3, k as u32)),
                1 => audio.extend(voice(230.0, [(400.0, 80.0), (2600.0, 150.0)], 0.3, k as u32)),
                _ => audio.extend(vec![0f32; 4_800]),
            }
            for w in 0..3 {
                let s = t0 + w as f64 * 0.1;
                words.push(Word::new(format!("w{k}.{w}"), seconds_tick(s), seconds_tick(s + 0.09)));
            }
            if k % 3 < 2 {
                voiced_turns.push((k, k % 3 == 0));
            }
            audio.extend(&silence);
        }
        let mut t = Transcript { words, ..Default::default() };
        assert!(chunks(&t, &p).len() > MAX_CLUSTER_CHUNKS);
        assert_eq!(diarize(&audio, &mut t, &p), Labelling { speakers: 2, degraded: None });
        let wrong = voiced_turns.iter().filter(|&&(k, is_a)| t.words[k * 3].speaker != Some(if is_a { 0 } else { 1 })).count();
        assert_eq!(wrong, 0, "voiced turns labelled with the wrong speaker");
        t.check().unwrap();
    }

    /// A synthetic voice's pitch and its two formants (centre, bandwidth).
    type VoiceSpec = (f32, [(f32, f32); 2]);
    const VOICE_A: VoiceSpec = (110.0, [(600.0, 90.0), (1100.0, 120.0)]);
    const VOICE_B: VoiceSpec = (230.0, [(400.0, 80.0), (2600.0, 150.0)]);
    /// A third voice, between the two in pitch and with formants of its own.
    const VOICE_C: VoiceSpec = (160.0, [(900.0, 100.0), (1800.0, 140.0)]);

    /// Turn `k` is `voices[turns[k]]` speaking for `secs`, then `gap` seconds of nothing; `words` equal
    /// words per turn. Returns the audio and the transcript.
    fn conversation(voices: &[VoiceSpec], turns: &[usize], secs: f32, gap: f32, words: usize) -> (Vec<f32>, Transcript) {
        let silence = vec![0f32; (gap * 16_000.0) as usize];
        let mut audio = Vec::new();
        let mut out = Vec::new();
        for (k, &v) in turns.iter().enumerate() {
            let t0 = audio.len() as f64 / 16_000.0;
            let (f0, formants) = voices[v];
            audio.extend(voice(f0, formants, secs, k as u32));
            let step = secs as f64 / words as f64;
            for w in 0..words {
                let s = t0 + w as f64 * step;
                out.push(Word::new(format!("w{k}.{w}"), seconds_tick(s), seconds_tick(s + step * 0.9)));
            }
            audio.extend(&silence);
        }
        (audio, Transcript { words: out, ..Default::default() })
    }

    /// The speaker each voice of a `conversation` was given, read off the first word of its first
    /// turn, and how many turns of the listed voices have a word with a different one, or with
    /// none.
    fn wrong_turns_of(t: &Transcript, turns: &[usize], words: usize, voices: &[usize]) -> usize {
        let first = |v: usize| turns.iter().position(|&x| x == v).map(|k| t.words[k * words].speaker);
        turns
            .iter()
            .enumerate()
            .filter(|&(k, v)| {
                voices.contains(v)
                    && (0..words).any(|w| t.words[k * words + w].speaker.is_none() || Some(t.words[k * words + w].speaker) != first(*v))
            })
            .count()
    }

    #[test]
    fn the_chunk_limit_alone_keeps_a_two_voice_file_at_one_speaker() {
        // Test the exact limit boundary on two real voices (at `limit` it clusters into 2 speakers;
        // at `limit + 1` of the same audio it returns 1 speaker with `Degraded::TooManyTurns`),
        // plus verify `diarize` applies `MAX_CHUNKS` directly without needing an 8,192-chunk debug
        // DFT pass.
        let p = Params { chunk_gap: seconds_tick(0.02), min_chunk: seconds_tick(0.05), ..Default::default() };
        let limit = MAX_CLUSTER_CHUNKS + 16;
        let turns: Vec<usize> = (0..=limit).map(|k| k % 2).collect();
        let (audio, mut over) = conversation(&[VOICE_A, VOICE_B], &turns, 0.12, 0.03, 1);
        let mut at = Transcript { words: over.words[..limit].to_vec(), ..Default::default() };
        assert_eq!(chunks(&at, &p).len(), limit);
        assert_eq!(diarize_with_limit(&audio, &mut at, &p, limit, &mut |_, _| true).unwrap(), Labelling { speakers: 2, degraded: None });
        assert_eq!(wrong_turns_of(&at, &turns[..limit], 1, &[0, 1]), 0, "turns labelled with the wrong speaker");
        at.check().unwrap();

        assert_eq!(chunks(&over, &p).len(), limit + 1);
        assert_eq!(
            diarize_with_limit(&audio, &mut over, &p, limit, &mut |_, _| true).unwrap(),
            Labelling { speakers: 1, degraded: Some(Degraded::TooManyTurns) }
        );
        assert_eq!(over.speakers.len(), 1);
        assert_eq!(over.speakers[0].name, "Speaker 1");
        assert!(over.words.iter().all(|word| word.speaker == Some(0)));
        over.check().unwrap();

        // Past the production `MAX_CHUNKS` limit, `diarize` short-circuits to one speaker.
        let words: Vec<Word> =
            (0..=MAX_CHUNKS).map(|i| Word::new("x", seconds_tick(i as f64 * 0.15), seconds_tick(i as f64 * 0.15 + 0.12))).collect();
        let mut huge = Transcript { words, ..Default::default() };
        assert_eq!(chunks(&huge, &p).len(), MAX_CHUNKS + 1);
        assert_eq!(diarize(&[], &mut huge, &p), Labelling { speakers: 1, degraded: Some(Degraded::TooManyTurns) });
        assert_eq!(huge.speakers.len(), 1);
        // the reason is returned, not written into a name the user sees, renames and exports
        assert_eq!(huge.speakers[0].name, "Speaker 1");
        assert!(huge.words.iter().all(|word| word.speaker == Some(0)));
        huge.check().unwrap();
    }

    #[test]
    fn a_long_transcript_over_no_audio_is_one_speaker() {
        // more chunks than are clustered and not a sample of audio: nothing is voiced, nothing is
        // sampled, and every word still gets the one speaker (not degraded: no turn limit hit)
        let words: Vec<Word> = (0..300).map(|i| Word::new("x", seconds_tick(i as f64 * 2.0), seconds_tick(i as f64 * 2.0 + 1.0))).collect();
        let mut t = Transcript { words, ..Default::default() };
        assert!(chunks(&t, &Params::default()).len() > MAX_CLUSTER_CHUNKS);
        assert_eq!(diarize(&[], &mut t, &Params::default()), Labelling { speakers: 1, degraded: None });
        assert!(t.words.iter().all(|word| word.speaker == Some(0)));
        assert_eq!(t.speakers[0].name, "Speaker 1");
    }

    /// 320 turns of 0.3 s, A B A B..., with voice C taking every `every`th turn.
    fn three_voices(every: usize) -> (Params, Vec<usize>, Vec<f32>, Transcript) {
        let p = Params { chunk_gap: seconds_tick(0.05), min_chunk: seconds_tick(0.15), ..Default::default() };
        let turns: Vec<usize> = (0..320).map(|k| if k % every == every / 2 { 2 } else { k % 2 }).collect();
        let (audio, t) = conversation(&[VOICE_A, VOICE_B, VOICE_C], &turns, 0.3, 0.1, 3);
        (p, turns, audio, t)
    }

    #[test]
    fn a_brief_third_voice_in_a_long_file_folds_into_a_speaker() {
        // C speaks 8 turns of 320, 2.5 % of the speech: under the 5 % a speaker needs, so its cluster
        // folds into the nearer of the two, over all chunks, and A and B keep every turn of theirs
        let (p, turns, audio, mut t) = three_voices(40);
        assert_eq!(chunks(&t, &p).len(), 320);
        assert_eq!(diarize(&audio, &mut t, &p), Labelling { speakers: 2, degraded: None });
        assert_eq!(wrong_turns_of(&t, &turns, 3, &[0, 1]), 0, "turns of the two main voices labelled with the wrong speaker");
        assert!(t.words.iter().all(|w| matches!(w.speaker, Some(0 | 1))));
        t.check().unwrap();
    }

    #[test]
    fn a_third_voice_with_a_share_of_a_long_file_stays_a_speaker() {
        // the same three voices with C on 40 turns of 320, 12.5 % of the speech: a speaker of its own
        let (p, turns, audio, mut t) = three_voices(8);
        assert_eq!(chunks(&t, &p).len(), 320);
        assert_eq!(diarize(&audio, &mut t, &p), Labelling { speakers: 3, degraded: None });
        assert_eq!(wrong_turns_of(&t, &turns, 3, &[0, 1, 2]), 0, "turns labelled with the wrong speaker");
        t.check().unwrap();
    }

    #[test]
    fn a_file_just_past_the_clustering_limit_is_sampled_once_per_stretch() {
        let all = |n: usize| vec![1f32; n];
        // at the limit every chunk takes part
        assert_eq!(sample_chunks(MAX_CLUSTER_CHUNKS, &all(MAX_CLUSTER_CHUNKS)), (0..MAX_CLUSTER_CHUNKS).collect::<Vec<_>>());
        for n in [MAX_CLUSTER_CHUNKS + 1, MAX_CLUSTER_CHUNKS + 2, 2 * MAX_CLUSTER_CHUNKS - 1, 1000, MAX_CHUNKS] {
            let s = sample_chunks(n, &all(n));
            assert_eq!(s.len(), MAX_CLUSTER_CHUNKS, "{n} chunks");
            for (k, &i) in s.iter().enumerate() {
                let (lo, hi) = (k * n / MAX_CLUSTER_CHUNKS, (k + 1) * n / MAX_CLUSTER_CHUNKS);
                assert!((lo..hi).contains(&i), "{n} chunks: pick {i} of stretch {k} is outside {lo}..{hi}");
            }
            assert!(s.windows(2).all(|w| w[0] < w[1]), "{n} chunks: a chunk is sampled twice");
        }
    }

    #[test]
    fn silent_chunks_are_dropped_before_sampling() {
        // four chunks per stretch, every third stretch silent throughout: all MAX_CLUSTER_CHUNKS
        // sample slots go to the remaining voiced chunks, and no silent chunk is ever sampled
        let n = 4 * MAX_CLUSTER_CHUNKS;
        let mut weight = vec![1f32; n];
        for k in (0..MAX_CLUSTER_CHUNKS).step_by(3) {
            weight[4 * k..4 * k + 4].fill(0.0);
        }
        let s = sample_chunks(n, &weight);
        assert_eq!(s.len(), MAX_CLUSTER_CHUNKS);
        assert!(s.iter().all(|&i| weight[i] > 0.0 && (i / 4) % 3 != 0), "a silent chunk was sampled");
        assert!(s.windows(2).all(|w| w[0] < w[1]), "sample must be strictly increasing");
        // when at most MAX_CLUSTER_CHUNKS voiced chunks remain after dropping silence, keep all of
        // them even if total chunks exceed MAX_CLUSTER_CHUNKS
        let mut sparse = vec![0f32; MAX_CLUSTER_CHUNKS + 1];
        sparse[MAX_CLUSTER_CHUNKS - 1] = 10.0;
        sparse[MAX_CLUSTER_CHUNKS] = 10.0;
        assert_eq!(sample_chunks(sparse.len(), &sparse), vec![MAX_CLUSTER_CHUNKS - 1, MAX_CLUSTER_CHUNKS]);
        // nothing voiced anywhere: nothing to cluster
        assert!(sample_chunks(n, &vec![0f32; n]).is_empty());
    }

    #[test]
    fn sparse_speech_after_many_silent_chunks_keeps_both_voices() {
        // 255 silent turns followed by two distinct voices at the end (257 total chunks > 256):
        // dropping zero-weight chunks before sampling keeps both voices in the clustering pass
        let p = Params { chunk_gap: seconds_tick(0.05), min_chunk: seconds_tick(0.15), ..Default::default() };
        let silent_turns = MAX_CLUSTER_CHUNKS - 1;
        let mut audio = vec![0f32; silent_turns * 4_800];
        let mut words = Vec::new();
        for k in 0..silent_turns {
            let t0 = (k * 4_800) as f64 / 16_000.0;
            words.push(Word::new(format!("s{k}"), seconds_tick(t0), seconds_tick(t0 + 0.2)));
        }
        for (idx, &(f0, formants)) in [VOICE_A, VOICE_B].iter().enumerate() {
            let t0 = audio.len() as f64 / 16_000.0;
            audio.extend(voice(f0, formants, 0.4, idx as u32 + 1));
            words.push(Word::new(format!("v{idx}"), seconds_tick(t0), seconds_tick(t0 + 0.35)));
            audio.extend(vec![0f32; 1_600]);
        }
        let mut t = Transcript { words, ..Default::default() };
        assert_eq!(chunks(&t, &p).len(), MAX_CLUSTER_CHUNKS + 1);
        assert_eq!(diarize(&audio, &mut t, &p), Labelling { speakers: 2, degraded: None });
        let last = t.words.len();
        assert_ne!(t.words[last - 2].speaker, t.words[last - 1].speaker);
        t.check().unwrap();
    }

    #[test]
    fn zero_voice_chunks_do_not_skew_rare_speaker_folding() {
        // Cluster 0 has a voiced chunk at 10.0 plus a silent (zero-weight) chunk at 0.0; cluster 1
        // is at 14.0; rare cluster 2 (< 5% voiced weight) is at 11.0. Averaging over all members
        // would give distance (1 + 11) / 2 = 6 to cluster 0 versus 3 to cluster 1 and fold the rare
        // utterance into the wrong speaker. Ignoring zero-weight members keeps distance 1 < 3.
        let vecs = vec![vec![10.0], vec![0.0], vec![14.0], vec![11.0]];
        let weight = vec![50.0, 0.0, 50.0, 1.0];
        let mut members = vec![vec![0, 1], vec![2], vec![3]];
        fold_rare_clusters(&mut members, &vecs, &weight);
        assert_eq!(members.len(), 2);
        assert_eq!(members[0], vec![0, 1, 3], "rare chunk folds into speaker 0 while keeping silent chunk 1");
        assert_eq!(members[1], vec![2]);
    }

    #[test]
    fn nn_chain_upgma_matches_naive_global_minimum_clustering() {
        /// Naive O(m^3) global-minimum UPGMA reference for checking `cluster_upgma`.
        fn naive_upgma(mut dist: Vec<f32>, m: usize, threshold: f32, max_speakers: usize) -> Vec<Vec<usize>> {
            let mut clusters: Vec<Vec<usize>> = (0..m).map(|i| vec![i]).collect();
            let mut slot: Vec<usize> = (0..m).collect();
            loop {
                if clusters.len() <= 1 {
                    break;
                }
                let mut best = (f32::INFINITY, 0, 0);
                for i in 0..clusters.len() {
                    let si = slot[i] * m;
                    for j in i + 1..clusters.len() {
                        let d = dist[si + slot[j]];
                        if d < best.0 {
                            best = (d, i, j);
                        }
                    }
                }
                if best.0 > threshold && clusters.len() <= max_speakers {
                    break;
                }
                let (ci, cj) = (best.1, best.2);
                let (sa, sb) = (slot[ci], slot[cj]);
                let (na, nb) = (clusters[ci].len() as f32, clusters[cj].len() as f32);
                let denom = (na + nb).max(1.0);
                for (k, &sk) in slot.iter().enumerate() {
                    if k == ci || k == cj {
                        continue;
                    }
                    let da = dist[sa * m + sk];
                    let db = dist[sb * m + sk];
                    let d = ((na * da + nb * db) / denom).max(da.min(db));
                    dist[sa * m + sk] = d;
                    dist[sk * m + sa] = d;
                }
                let b = clusters.remove(cj);
                slot.remove(cj);
                clusters[ci].extend(b);
            }
            clusters
        }

        let canonical = |mut cs: Vec<Vec<usize>>| {
            for c in &mut cs {
                c.sort_unstable();
            }
            cs.sort();
            cs
        };

        assert_eq!(cluster_upgma(&mut [], 0, 0.4, 6, &mut || true).unwrap(), Vec::<Vec<usize>>::new());
        assert_eq!(cluster_upgma(&mut [0.0], 1, 0.4, 6, &mut || true).unwrap(), vec![vec![0]]);

        // Deterministic pseudo-random point sets (including exact duplicates / ties) across several
        // sizes, thresholds and speaker caps.
        let mut rng = 0x1234_5678u32;
        let mut next_f32 = || {
            rng = rng.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (rng >> 8) as f32 / (1u32 << 24) as f32
        };
        for &(m, threshold, max_speakers, duplicate_prefix) in
            &[(6usize, 0.35f32, 4usize, true), (16, 0.4, 3, false), (32, 0.45, 6, true), (64, 0.5, 5, false)]
        {
            let mut pts: Vec<[f32; 4]> = (0..m).map(|_| [next_f32(), next_f32(), next_f32(), next_f32()]).collect();
            if duplicate_prefix && m >= 4 {
                pts[1] = pts[0];
                pts[2] = pts[0];
            }
            let mut dist = vec![0.0f32; m * m];
            for i in 0..m {
                for j in i + 1..m {
                    let d = rms_distance(&pts[i], &pts[j]);
                    dist[i * m + j] = d;
                    dist[j * m + i] = d;
                }
            }
            let want = canonical(naive_upgma(dist.clone(), m, threshold, max_speakers));
            let got = canonical(cluster_upgma(&mut dist, m, threshold, max_speakers, &mut || true).unwrap());
            assert_eq!(got, want, "m={m} threshold={threshold} max_speakers={max_speakers}");
        }
    }

    #[test]
    fn two_close_voices_are_told_apart_in_a_short_file_and_a_long_one() {
        // voice A and a voice with A's formants 20 Hz higher in pitch: apart only by the yardstick,
        // each MFCC dimension scaled by its spread over every chunk's voiced frames. Unscaled, or with
        // a yardstick three times too wide, the two are one speaker; the distinct pair of the other
        // tests is two speakers either way.
        let p = Params { chunk_gap: seconds_tick(0.05), min_chunk: seconds_tick(0.15), ..Default::default() };
        let near: VoiceSpec = (130.0, VOICE_A.1);
        for n in [16usize, 300] {
            let turns: Vec<usize> = (0..n).map(|k| usize::from(!matches!(k % 5, 0 | 2 | 3))).collect();
            let (audio, mut t) = conversation(&[VOICE_A, near], &turns, 0.35, 0.1, 3);
            assert_eq!(chunks(&t, &p).len(), n);
            assert_eq!(diarize(&audio, &mut t, &p), Labelling { speakers: 2, degraded: None }, "{n} turns");
            assert_eq!(wrong_turns_of(&t, &turns, 3, &[0, 1]), 0, "{n} turns: turns labelled with the wrong speaker");
            t.check().unwrap();
        }
    }

    #[test]
    fn cross_clip_speaker_matching_unifies_voices_and_preserves_user_names() {
        let mut clip1 = Transcript {
            speakers: vec![
                Speaker { name: "Host".into(), embedding: Some(vec![1.0, 0.0, 0.0, 0.0]) },
                Speaker { name: "Speaker 2".into(), embedding: Some(vec![0.0, 1.0, 0.0, 0.0]) },
            ],
            ..Default::default()
        };
        let mut clip2 = Transcript {
            speakers: vec![
                // Same voice as clip1 Speaker 2, appears first in clip2
                Speaker { name: "Speaker 1".into(), embedding: Some(vec![0.05, 0.99, 0.0, 0.0]) },
                // Same voice as clip1 Host
                Speaker { name: "Speaker 2".into(), embedding: Some(vec![0.99, 0.05, 0.0, 0.0]) },
                // A brand-new third voice
                Speaker { name: "Speaker 3".into(), embedding: Some(vec![0.0, 0.0, 1.0, 0.0]) },
            ],
            ..Default::default()
        };
        // A clip without embeddings is untouched.
        let mut clip3 = Transcript { speakers: vec![Speaker::new("Guest Without Emb")], ..Default::default() };
        let report = match_speakers_across_clips(&mut [&mut clip1, &mut clip2, &mut clip3], 0.68);
        assert_eq!(report.unified_speakers, 3);
        assert_eq!(clip1.speakers[0].name, "Host");
        assert_eq!(clip2.speakers[1].name, "Host", "user-renamed speaker propagates across clips");
        assert_eq!(clip1.speakers[1].name, clip2.speakers[0].name, "matching voices share a single label");
        assert_ne!(clip2.speakers[2].name, clip1.speakers[0].name);
        assert_ne!(clip2.speakers[2].name, clip1.speakers[1].name);
        assert_eq!(clip3.speakers[0].name, "Guest Without Emb", "clips without embeddings are left untouched");
    }

    #[test]
    fn cross_clip_speaker_matching_preserves_conflicting_user_names() {
        let mut clip1 = Transcript {
            speakers: vec![
                Speaker { name: "Alice".into(), embedding: Some(vec![1.0, 0.0]) },
                Speaker { name: "Bob".into(), embedding: Some(vec![0.8, 0.6]) },
            ],
            ..Default::default()
        };
        let mut clip2 = Transcript { speakers: vec![Speaker { name: "Speaker 1".into(), embedding: Some(vec![0.99, 0.14]) }], ..Default::default() };
        let report = match_speakers_across_clips(&mut [&mut clip1, &mut clip2], 0.68);
        assert_eq!(report.unified_speakers, 2, "conflicting user names must not be merged");
        assert_eq!(clip1.speakers[0].name, "Alice");
        assert_eq!(clip1.speakers[1].name, "Bob");
        assert_eq!(clip2.speakers[0].name, "Alice", "generic label still inherits closest matching user name");
    }

    #[test]
    fn cross_clip_speaker_matching_reserves_unembedded_speaker_names() {
        let mut clip = Transcript {
            speakers: vec![
                Speaker { name: "Speaker 1".into(), embedding: Some(vec![1.0, 0.0, 0.0]) },
                Speaker { name: "Speaker 2".into(), embedding: None },
                Speaker { name: "Speaker 3".into(), embedding: Some(vec![0.0, 0.0, 1.0]) },
            ],
            ..Default::default()
        };
        let report = match_speakers_across_clips(&mut [&mut clip], 0.68);
        assert_eq!(report.unified_speakers, 2);
        assert_eq!(clip.speakers[0].name, "Speaker 1");
        assert_eq!(clip.speakers[1].name, "Speaker 2");
        assert_eq!(clip.speakers[2].name, "Speaker 3", "must not collide with retained Speaker 2");
    }
}
