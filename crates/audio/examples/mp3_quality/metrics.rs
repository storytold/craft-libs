//! Objective measures of a decoded MP3 against its input. None of them is a listening test;
//! together they show where an encoder loses: noise above an estimated masking threshold, energy
//! before a transient (pre-echo), the stereo image, and the high-frequency cut-off.

use std::f64::consts::TAU;

/// Samples per analysis frame (a power of two) and the hop between frames.
const N: usize = 2048;
const HOP: usize = 1024;

/// What one decoded file scored.
#[derive(Default)]
pub struct Scores {
    /// Signal-to-noise ratio over the whole file, dB.
    pub snr_db: f64,
    /// Noise-to-mask ratio over the frames and bands that carry signal, averaged as power, dB.
    pub nmr_db: f64,
    /// Share of those bands whose noise is above the estimated mask, 0..1.
    pub audible: f64,
    /// Mean energy in the 40 ms before each onset, relative to the first 40 ms after it, dB.
    pub pre_echo_db: Option<f64>,
    /// Signal-to-noise ratio of the side signal `(L - R) / 2`, dB.
    pub side_snr_db: Option<f64>,
    /// How a stereo image changed: mid and side energy, and the left/right correlation.
    pub stereo: Option<Stereo>,
    /// Up to where the decoded spectrum stays within 10 dB of the input.
    pub cutoff: Option<Cutoff>,
}

/// The stereo image before and after: energy changes of mid `(L + R) / 2` and side `(L - R) / 2`
/// (decoded over reference, dB; below 0 the component lost energy), and the normalised
/// left/right correlation of the reference and of the decoded audio (1 is mono, 0 unrelated).
pub struct Stereo {
    pub mid_change_db: f64,
    pub side_change_db: f64,
    pub corr_reference: f64,
    pub corr_decoded: f64,
}

/// The effective low-pass, as far as the input lets it be measured.
pub enum Cutoff {
    /// The decoded level falls more than 10 dB below the input's above this frequency, Hz.
    At(f64),
    /// Every band in which the input carries usable energy passed; the last one is this, Hz.
    AtLeast(f64),
    /// The first band with usable input energy, at this frequency (Hz), already failed.
    Below(f64),
}

/// The lag (in samples, `0..max`) at which `decoded` best matches `reference`: the encoder and
/// decoder delay, which differs between encoders.
pub fn best_lag(reference: &[f32], decoded: &[f32], max: usize) -> usize {
    let span = reference.len().min(decoded.len().saturating_sub(max)).min(48_000 * 3);
    let start = reference.len().min(4_800);
    let corr = |lag: usize| -> f64 { (start..span).map(|i| f64::from(reference[i]) * f64::from(decoded.get(i + lag).copied().unwrap_or(0.0))).sum() };
    (0..max).max_by(|&a, &b| corr(a).total_cmp(&corr(b))).unwrap_or(0)
}

/// Score `decoded` (aligned, one `Vec` per channel) against `reference`.
pub fn score(reference: &[Vec<f32>], decoded: &[Vec<f32>], rate: u32, onsets: &[usize], cutoff: bool) -> Scores {
    let mut s = Scores::default();
    let (mut sig, mut err) = (0.0, 0.0);
    let (mut nmr_sum, mut nmr_n, mut audible) = (0.0, 0usize, 0usize);
    for (x, y) in reference.iter().zip(decoded) {
        sig += energy(x);
        err += x.iter().zip(y).map(|(a, b)| (f64::from(*b) - f64::from(*a)).powi(2)).sum::<f64>();
        let (sum, n, over) = nmr(x, y, rate);
        nmr_sum += sum;
        nmr_n += n;
        audible += over;
    }
    s.snr_db = db(sig / err.max(1e-30));
    s.nmr_db = if nmr_n > 0 { db(nmr_sum / nmr_n as f64) } else { f64::NAN };
    s.audible = if nmr_n > 0 { audible as f64 / nmr_n as f64 } else { 0.0 };
    if !onsets.is_empty() {
        s.pre_echo_db = Some(pre_echo(&reference[0], &decoded[0], rate, onsets));
    }
    if let ([l, r], [dl, dr]) = (reference, decoded) {
        let side = |a: &[f32], b: &[f32]| a.iter().zip(b).map(|(p, q)| (p - q) * 0.5).collect::<Vec<f32>>();
        let (rs, ds) = (side(l, r), side(dl, dr));
        let e: f64 = rs.iter().zip(&ds).map(|(a, b)| (f64::from(*b) - f64::from(*a)).powi(2)).sum();
        s.side_snr_db = Some(db(energy(&rs) / e.max(1e-30)));
        let mid = |a: &[f32], b: &[f32]| a.iter().zip(b).map(|(p, q)| (p + q) * 0.5).collect::<Vec<f32>>();
        s.stereo = Some(Stereo {
            mid_change_db: db(energy(&mid(dl, dr)) / energy(&mid(l, r)).max(1e-30)),
            side_change_db: db(energy(&ds) / energy(&rs).max(1e-30)),
            corr_reference: correlation(l, r),
            corr_decoded: correlation(dl, dr),
        });
    }
    if cutoff {
        s.cutoff = Some(cutoff_hz(&reference[0], &decoded[0], rate));
    }
    s
}

/// Normalised correlation of two channels at lag 0.
fn correlation(a: &[f32], b: &[f32]) -> f64 {
    let ab: f64 = a.iter().zip(b).map(|(p, q)| f64::from(*p) * f64::from(*q)).sum();
    ab / (energy(a) * energy(b)).sqrt().max(1e-30)
}

fn energy(x: &[f32]) -> f64 {
    x.iter().map(|v| f64::from(*v).powi(2)).sum()
}

fn db(ratio: f64) -> f64 {
    10.0 * ratio.max(1e-30).log10()
}

/// Mean over onsets of the decoded energy in the 40 ms before each onset (where the input is
/// silent) relative to the input's energy in the 40 ms after it.
fn pre_echo(x: &[f32], y: &[f32], rate: u32, onsets: &[usize]) -> f64 {
    let w = (0.04 * f64::from(rate)) as usize;
    let gap = (0.0005 * f64::from(rate)) as usize; // leave the onset's own smearing out
    let vals: Vec<f64> = onsets
        .iter()
        .filter(|&&o| o > w + gap && o + w <= x.len().min(y.len()))
        .map(|&o| db(energy(&y[o - gap - w..o - gap]) / energy(&x[o..o + w]).max(1e-30)))
        .collect();
    vals.iter().sum::<f64>() / vals.len().max(1) as f64
}

/// Band edges in Hz, about one critical band each (Zwicker's table).
const BANDS: [f64; 26] = [
    0.0, 100.0, 200.0, 300.0, 400.0, 510.0, 630.0, 770.0, 920.0, 1080.0, 1270.0, 1480.0, 1720.0, 2000.0, 2320.0, 2700.0, 3150.0, 3700.0, 4400.0,
    5300.0, 6400.0, 7700.0, 9500.0, 12000.0, 15500.0, 20500.0,
];

/// Noise-to-mask ratio per frame and band: the error's energy against a mask made from the
/// input's band energies, spread across bands (10 dB per band upward, 25 dB downward) and
/// lowered by an offset that depends on how tonal the band is (Johnston, "Transform coding of
/// audio signals using perceptual noise criteria", IEEE JSAC 1988: about 14.5 + band dB below a
/// tone, 5.5 dB below noise, from the band's spectral flatness), with a floor near the 16-bit
/// noise level. A rough stand-in for a perceptual model: it finds the bands at risk, it does not
/// predict audibility exactly. A top end the encoder leaves out counts as noise, so it cannot
/// compare encoders with different low-passes. Returns the sum of the linear ratios, their count,
/// and how many are above 1 (0 dB).
fn nmr(x: &[f32], y: &[f32], rate: u32) -> (f64, usize, usize) {
    let bins = band_bins(rate);
    let window: Vec<f64> = (0..N).map(|i| 0.5 - 0.5 * (TAU * i as f64 / N as f64).cos()).collect();
    let floor = (N as f64 * 0.375) * 10f64.powf(-100.0 / 10.0); // ~ -100 dBFS per bin, Hann gain
    let (mut sum, mut n, mut over) = (0.0, 0usize, 0usize);
    let len = x.len().min(y.len());
    let mut at = 0;
    while at + N <= len {
        let xs: Vec<f64> = x[at..at + N].iter().map(|v| f64::from(*v)).collect();
        let es: Vec<f64> = x[at..at + N].iter().zip(&y[at..at + N]).map(|(a, b)| f64::from(*b) - f64::from(*a)).collect();
        let px = power(&xs, &window);
        let pe = power(&es, &window);
        let band = |p: &[f64]| -> Vec<f64> { bins.windows(2).map(|w| p[w[0]..w[1]].iter().sum()).collect() };
        let (sig, noise) = (band(&px), band(&pe));
        let mask = spread(&sig);
        for (b, w) in bins.windows(2).enumerate() {
            let width = (w[1] - w[0]) as f64;
            if sig[b] > floor * width * 10.0 {
                let offset = tonality(&px[w[0]..w[1]]) * (14.5 + b as f64) + (1.0 - tonality(&px[w[0]..w[1]])) * 5.5;
                let r = noise[b] / (mask[b] * 10f64.powf(-offset / 10.0)).max(floor * width);
                sum += r;
                n += 1;
                over += usize::from(r > 1.0);
            }
        }
        at += HOP;
    }
    (sum, n, over)
}

/// How tonal a band's bins are, 0 (flat, noise-like) to 1 (one line): its spectral flatness
/// (geometric over arithmetic mean) in dB over -60 dB, clamped.
fn tonality(p: &[f64]) -> f64 {
    if p.len() < 2 {
        return 1.0;
    }
    let n = p.len() as f64;
    let geo = (p.iter().map(|v| v.max(1e-30).ln()).sum::<f64>() / n).exp();
    let arith = p.iter().sum::<f64>() / n;
    (db(geo / arith.max(1e-30)) / -60.0).clamp(0.0, 1.0)
}

/// Power per FFT bin (up to Nyquist) of the windowed frame `a`.
fn power(a: &[f64], window: &[f64]) -> Vec<f64> {
    let mut re: Vec<f64> = a.iter().zip(window).map(|(s, w)| s * w).collect();
    let mut im = vec![0.0; N];
    fft(&mut re, &mut im);
    (0..N / 2).map(|k| re[k] * re[k] + im[k] * im[k]).collect()
}

/// The FFT bin where each band starts, and one past the last band.
fn band_bins(rate: u32) -> Vec<usize> {
    let hz = f64::from(rate) / N as f64;
    let nyq = N / 2;
    let mut edges: Vec<usize> = BANDS.iter().map(|f| ((f / hz).round() as usize).min(nyq)).collect();
    edges.dedup();
    edges
}

/// Each band's masking energy: the band itself plus its neighbours, attenuated per band apart.
fn spread(sig: &[f64]) -> Vec<f64> {
    (0..sig.len())
        .map(|i| {
            sig.iter()
                .enumerate()
                .map(|(j, &e)| {
                    let d = i as f64 - j as f64;
                    e * if d >= 0.0 { 10f64.powf(-d) } else { 10f64.powf(2.5 * d) }
                })
                .sum()
        })
        .collect()
}

/// Highest frequency up to which the decoded long-term spectrum stays within 10 dB of the
/// input's, in twelfth-octave steps from 1 kHz. A band counts only where the input carries
/// energy within 60 dB of its strongest band, so spectral leakage above the input's own top is
/// not read as a pass.
fn cutoff_hz(x: &[f32], y: &[f32], rate: u32) -> Cutoff {
    let window: Vec<f64> = (0..N).map(|i| 0.5 - 0.5 * (TAU * i as f64 / N as f64).cos()).collect();
    let (mut px, mut py) = (vec![0.0; N / 2], vec![0.0; N / 2]);
    let len = x.len().min(y.len());
    let mut at = 0;
    while at + N <= len {
        for (src, acc) in [(&x[at..at + N], &mut px), (&y[at..at + N], &mut py)] {
            let mut re: Vec<f64> = src.iter().zip(&window).map(|(s, w)| f64::from(*s) * w).collect();
            let mut im = vec![0.0; N];
            fft(&mut re, &mut im);
            for (k, a) in acc.iter_mut().enumerate() {
                *a += re[k] * re[k] + im[k] * im[k];
            }
        }
        at += HOP;
    }
    let hz = f64::from(rate) / N as f64;
    let mut bands = Vec::new();
    let centres = std::iter::successors(Some(1000.0), |f| Some(f * 2f64.powf(1.0 / 12.0)));
    for f in centres.take_while(|f| f * 2f64.powf(1.0 / 24.0) < f64::from(rate) / 2.0) {
        let (lo, hi) = ((f * 2f64.powf(-1.0 / 24.0) / hz) as usize, ((f * 2f64.powf(1.0 / 24.0) / hz) as usize).min(N / 2));
        bands.push((f, px[lo..hi].iter().sum::<f64>(), py[lo..hi].iter().sum::<f64>()));
    }
    let strongest = bands.iter().map(|b| b.1).fold(0.0, f64::max);
    let mut passed = None;
    for &(f, ex, ey) in bands.iter().filter(|b| b.1 >= strongest * 1e-6) {
        if db(ey / ex.max(1e-30)) < -10.0 {
            return passed.map_or(Cutoff::Below(f), Cutoff::At);
        }
        passed = Some(f);
    }
    passed.map_or(Cutoff::Below(1000.0), Cutoff::AtLeast)
}

/// In-place radix-2 complex FFT; `re.len()` must be a power of two.
fn fft(re: &mut [f64], im: &mut [f64]) {
    let n = re.len();
    let mut j = 0;
    for i in 1..n {
        let mut bit = n >> 1;
        while j & bit != 0 {
            j ^= bit;
            bit >>= 1;
        }
        j |= bit;
        if i < j {
            re.swap(i, j);
            im.swap(i, j);
        }
    }
    let mut len = 2;
    while len <= n {
        let step = -TAU / len as f64;
        for start in (0..n).step_by(len) {
            for k in 0..len / 2 {
                let (s, c) = (step * k as f64).sin_cos();
                let (a, b) = (start + k, start + k + len / 2);
                let (tr, ti) = (re[b] * c - im[b] * s, re[b] * s + im[b] * c);
                re[b] = re[a] - tr;
                im[b] = im[a] - ti;
                re[a] += tr;
                im[a] += ti;
            }
        }
        len <<= 1;
    }
}
