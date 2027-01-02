//! Measure craft-audio's MP3 encoder: encode generated reference inputs at several bit rates,
//! decode them with craft-audio's own decoder, and score each against its input (noise-to-mask,
//! pre-echo, stereo image, cut-off). When `lame` is on `PATH` (or `--lame <path>` names it), the
//! same inputs are also encoded by it, run as a separate process, and scored the same way, so
//! the report shows the gap. Nothing from that encoder is linked or kept: its files go to a
//! temporary folder that is removed afterwards. When a PEAQ tool is found (`peaq` from GstPEAQ on
//! `PATH`, or `--peaq <path>`), each file at 48 kHz, the rate PEAQ is defined for, also gets an
//! Objective Difference Grade (ODG, 0 = no audible difference, -4 = very annoying) against its
//! input, again from a separate process. GstPEAQ loads as a GStreamer plugin: point
//! `GST_PLUGIN_PATH` at the folder it was installed to.
//!
//! ```text
//! cargo run --release -p craft-audio --example mp3_quality --features mp3-encode,mp3-decode -- \
//!     [--rates 44100,48000] [--bitrates 96,128,192,320] [--lame <path> | --no-lame]
//!     [--peaq <path> | --no-peaq] [--out report.md]
//! ```
//!
//! The report is Markdown, on standard output unless `--out` names a file. Each input carries a
//! hash of its quantized samples and each craft-audio row a hash of the encoded bytes, so a later
//! run, or another platform, can tell whether the input or the output changed.

mod metrics;
mod signals;

use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::Command;

use craft_audio::mp3::{Config, Decoder, Encoder, InfoTag, bitrates};

type Res<T> = Result<T, Box<dyn std::error::Error>>;

struct Args {
    rates: Vec<u32>,
    bitrates: Vec<u32>,
    lame: Option<PathBuf>,
    peaq: Option<PathBuf>,
    out: Option<PathBuf>,
}

fn main() -> Res<()> {
    let args = parse_args()?;
    let tmp = own_temp_dir()?;
    let report = run(&args, &tmp);
    let _ = std::fs::remove_dir_all(&tmp);
    let report = report?;
    match &args.out {
        Some(path) => std::fs::write(path, report)?,
        None => print!("{report}"),
    }
    Ok(())
}

/// A temporary folder that this run created itself, so removing it afterwards removes nothing
/// else.
fn own_temp_dir() -> Res<PathBuf> {
    for n in 0..1000 {
        let dir = std::env::temp_dir().join(format!("craft-mp3-quality-{}-{n}", std::process::id()));
        match std::fs::create_dir(&dir) {
            Ok(()) => return Ok(dir),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e.into()),
        }
    }
    Err("no free temporary folder name".into())
}

/// A comparison tool: one asked for by path must run, a default one is used only if it runs.
enum Tool {
    Default(&'static str),
    Given(PathBuf),
    Off,
}

impl Tool {
    /// The command to run, after checking that it launches (`--version`, which LAME and GstPEAQ's
    /// `peaq` both accept). The platform's own lookup finds it on `PATH`, with `.exe` on Windows.
    fn resolve(self) -> Res<Option<PathBuf>> {
        let (cmd, given) = match self {
            Tool::Default(name) => (PathBuf::from(name), false),
            Tool::Given(path) => (path, true),
            Tool::Off => return Ok(None),
        };
        match Command::new(&cmd).arg("--version").output() {
            Ok(o) if o.status.success() => Ok(Some(cmd)),
            _ if !given => Ok(None),
            Ok(o) => Err(format!("{} --version failed: {}", cmd.display(), String::from_utf8_lossy(&o.stderr).trim()).into()),
            Err(e) => Err(format!("cannot run {}: {e}", cmd.display()).into()),
        }
    }
}

fn parse_args() -> Res<Args> {
    let (mut rates, mut brs, mut out) = (vec![44_100, 48_000], vec![96, 128, 192, 320], None);
    let (mut lame, mut peaq) = (Tool::Default("lame"), Tool::Default("peaq"));
    let mut it = std::env::args().skip(1);
    while let Some(a) = it.next() {
        let mut value = || it.next().ok_or_else(|| format!("{a} needs a value"));
        match a.as_str() {
            "--rates" => rates = numbers(&value()?)?,
            "--bitrates" => brs = numbers(&value()?)?,
            "--lame" => lame = Tool::Given(PathBuf::from(value()?)),
            "--no-lame" => lame = Tool::Off,
            "--peaq" => peaq = Tool::Given(PathBuf::from(value()?)),
            "--no-peaq" => peaq = Tool::Off,
            "--out" => out = Some(PathBuf::from(value()?)),
            _ => return Err(format!("unknown argument {a}").into()),
        }
    }
    check_matrix(&rates, &brs)?;
    Ok(Args { rates, bitrates: brs, lame: lame.resolve()?, peaq: peaq.resolve()?, out })
}

/// Refuse a sample rate or a rate and bit rate pair the encoder does not support before any
/// audio is generated, naming every one.
fn check_matrix(rates: &[u32], brs: &[u32]) -> Res<()> {
    let mut bad = Vec::new();
    for &rate in rates {
        let allowed = bitrates(rate);
        if allowed.is_empty() {
            bad.push(format!("{rate} Hz is not an MP3 sample rate"));
            continue;
        }
        bad.extend(brs.iter().filter(|b| !allowed.contains(b)).map(|b| format!("{b} kbit/s is not available at {rate} Hz (allowed: {allowed:?})")));
    }
    if bad.is_empty() { Ok(()) } else { Err(bad.join("; ").into()) }
}

fn numbers(s: &str) -> Res<Vec<u32>> {
    Ok(s.split(',').map(|n| n.trim().parse()).collect::<Result<_, _>>()?)
}

/// One encoded and scored file.
struct Row {
    signal: &'static str,
    bitrate: u32,
    encoder: &'static str,
    scores: metrics::Scores,
    hash: Option<u64>,
    /// PEAQ's Objective Difference Grade, when a PEAQ tool ran.
    odg: Option<f64>,
}

fn run(args: &Args, tmp: &Path) -> Res<String> {
    let mut out = String::new();
    writeln!(out, "# MP3 encoder measurements\n")?;
    writeln!(
        out,
        "craft-audio {} against {}.\n",
        env!("CARGO_PKG_VERSION"),
        args.lame.as_ref().map_or("no reference encoder".into(), |p| lame_version(p))
    )?;
    if args.peaq.is_none() {
        writeln!(out, "No PEAQ tool was found, so there is no ODG column.\n")?;
    }
    writeln!(out, "{}", LEGEND)?;
    let mut all: Vec<(u32, Row)> = Vec::new();
    for &rate in &args.rates {
        for signal in signals::all(rate) {
            let reference = quantize(&signal.channels);
            writeln!(
                out,
                "\n## {} at {} Hz, {}\n\n{} Input hash `{:016x}`.\n",
                signal.name,
                rate,
                if reference.len() == 2 { "stereo" } else { "mono" },
                signal.about,
                fnv1a(&wav16(&reference, rate)[44..])
            )?;
            writeln!(
                out,
                "| kbit/s | encoder | ODG | SNR dB | NMR dB | bands over mask | pre-echo dB | side SNR dB | mid / side change dB | L/R correlation | within 10 dB up to | output hash |"
            )?;
            writeln!(out, "|---:|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---|")?;
            for &br in &args.bitrates {
                let mut rows = vec![craft_row(&reference, rate, br, &signal)?];
                if let Some(lame) = &args.lame {
                    rows.push(lame_row(lame, tmp, &reference, rate, br, &signal)?);
                }
                for (mut row, decoded) in rows {
                    if let (Some(peaq), 48_000) = (&args.peaq, rate) {
                        row.odg = odg(peaq, tmp, &reference, &decoded, rate)?;
                    }
                    write_row(&mut out, &row)?;
                    all.push((rate, row));
                }
            }
        }
    }
    write_summary(&mut out, &all, &args.bitrates)?;
    Ok(out)
}

const LEGEND: &str = "Each input is generated (see `signals.rs`), quantized to 16 bits, encoded at a constant bit rate and decoded with craft-audio's decoder, then aligned to the input. *NMR*: noise-to-mask ratio over the frames and critical bands that carry signal, averaged as power, against a rough masking estimate whose offset follows each band's tonality (lower is better; above 0 dB the noise is likely audible). *Bands over mask*: the share of those bands with NMR above 0 dB. A missing top end counts as noise in both, so they do not compare encoders with different low-passes (see *within 10 dB up to*). *Pre-echo*: decoded energy in the 40 ms before each transient relative to the 40 ms after it (lower is better). *Side SNR*: how well the side signal survives. *Mid / side change*: decoded over input energy of mid and side (below 0 dB the image narrowed or lost level). *L/R correlation*: input → decoded (towards 1 means narrower). *Within 10 dB up to*: the highest twelfth-octave band whose decoded level is within 10 dB of the input's (the encoder's effective low-pass), counting only bands where the input has energy; ≥ means every such band passed, < that the first one failed. These are objective proxies, not a listening test, and not PEAQ: only the *ODG* column is PEAQ (basic version, ITU-R BS.1387, from GstPEAQ, which does not claim conformance), and only at 48 kHz.";

fn quantize(channels: &[Vec<f32>]) -> Vec<Vec<f32>> {
    channels.iter().map(|c| c.iter().map(|s| (s * 32_768.0).round().clamp(-32_768.0, 32_767.0) / 32_768.0).collect()).collect()
}

fn craft_row(reference: &[Vec<f32>], rate: u32, br: u32, signal: &signals::Signal) -> Res<(Row, Vec<Vec<f32>>)> {
    let mut enc = Encoder::new(Config::cbr(rate, reference.len(), br))?;
    let planes: Vec<&[f32]> = reference.iter().map(Vec::as_slice).collect();
    let mut mp3 = enc.encode(&planes);
    mp3.extend(enc.flush());
    let hash = fnv1a(&mp3);
    let (scores, decoded) = score(reference, &mp3, rate, signal)?;
    Ok((Row { signal: signal.name, bitrate: br, encoder: "craft-audio", scores, hash: Some(hash), odg: None }, decoded))
}

fn lame_row(lame: &Path, tmp: &Path, reference: &[Vec<f32>], rate: u32, br: u32, signal: &signals::Signal) -> Res<(Row, Vec<Vec<f32>>)> {
    let wav = tmp.join("in.wav");
    let mp3 = tmp.join("out.mp3");
    std::fs::write(&wav, wav16(reference, rate))?;
    let mode = if reference.len() == 2 { "j" } else { "m" };
    let status = Command::new(lame)
        .args(["--quiet", "--noreplaygain", "--cbr", "-b", &br.to_string(), "-m", mode, "--resample", &format!("{}", f64::from(rate) / 1000.0)])
        .arg(&wav)
        .arg(&mp3)
        .status()?;
    if !status.success() {
        return Err(format!("{} failed on {} at {br} kbit/s", lame.display(), signal.name).into());
    }
    let bytes = std::fs::read(&mp3)?;
    let (scores, decoded) = score(reference, &bytes, rate, signal)?;
    Ok((Row { signal: signal.name, bitrate: br, encoder: "lame", scores, hash: None, odg: None }, decoded))
}

fn lame_version(lame: &Path) -> String {
    Command::new(lame)
        .arg("--version")
        .output()
        .ok()
        .and_then(|o| String::from_utf8(o.stdout).ok())
        .and_then(|s| s.lines().next().map(|l| l.split(" (").next().unwrap_or(l).trim().to_string()))
        .unwrap_or_else(|| "lame".into())
}

/// Decode `mp3`, align it to `reference` and score it; also returns the aligned decoded audio.
fn score(reference: &[Vec<f32>], mp3: &[u8], rate: u32, signal: &signals::Signal) -> Res<(metrics::Scores, Vec<Vec<f32>>)> {
    let decoded = decode(mp3)?;
    if decoded.len() != reference.len() {
        return Err(format!("decoded {} channels, expected {}", decoded.len(), reference.len()).into());
    }
    let mono = |c: &[Vec<f32>]| -> Vec<f32> { (0..c[0].len()).map(|i| c.iter().map(|ch| ch.get(i).copied().unwrap_or(0.0)).sum()).collect() };
    let lag = metrics::best_lag(&mono(reference), &mono(&decoded), 4_096);
    let aligned: Vec<Vec<f32>> =
        decoded.iter().map(|c| c.iter().skip(lag).copied().chain(std::iter::repeat(0.0)).take(reference[0].len()).collect()).collect();
    let cutoff = matches!(signal.name, "pink" | "sweep");
    Ok((metrics::score(reference, &aligned, rate, &signal.onsets, cutoff), aligned))
}

/// PEAQ's Objective Difference Grade of `decoded` (aligned) against `reference`, from the PEAQ
/// tool run on two 16-bit WAV files; `None` when it gives no number (PEAQ is undefined when the
/// two files are identical).
fn odg(peaq: &Path, tmp: &Path, reference: &[Vec<f32>], decoded: &[Vec<f32>], rate: u32) -> Res<Option<f64>> {
    let (r, t) = (tmp.join("ref.wav"), tmp.join("test.wav"));
    std::fs::write(&r, wav16(reference, rate))?;
    std::fs::write(&t, wav16(decoded, rate))?;
    let out = Command::new(peaq).arg(&r).arg(&t).output()?;
    if !out.status.success() {
        return Err(format!("{} failed: {}", peaq.display(), String::from_utf8_lossy(&out.stderr).trim()).into());
    }
    let text = String::from_utf8_lossy(&out.stdout);
    Ok(text.lines().find_map(|l| l.strip_prefix("Objective Difference Grade:")).and_then(|v| v.trim().parse::<f64>().ok()).filter(|v| v.is_finite()))
}

/// Decode a whole MP3 stream: skip an ID3v2 tag and an Info/Xing frame, resynchronise on a bad
/// byte.
fn decode(mp3: &[u8]) -> Res<Vec<Vec<f32>>> {
    let mut at = id3_len(mp3);
    let mut dec = Decoder::new();
    let mut out: Vec<Vec<f32>> = Vec::new();
    let mut first = true;
    while at + 4 <= mp3.len() {
        let rest = &mp3[at..];
        if first && InfoTag::parse(rest).is_some() {
            first = false;
            let frame = Decoder::new().decode(rest)?;
            at += frame.header.frame_bytes;
            continue;
        }
        match dec.decode(rest) {
            Ok(frame) => {
                first = false;
                out.resize(frame.channels.len(), Vec::new());
                for (o, c) in out.iter_mut().zip(&frame.channels) {
                    o.extend_from_slice(c);
                }
                at += frame.header.frame_bytes.max(1);
            }
            Err(_) => at += 1,
        }
    }
    Ok(out)
}

fn id3_len(b: &[u8]) -> usize {
    match b {
        [b'I', b'D', b'3', _, _, flags, s0, s1, s2, s3, ..] => {
            let size = [s0, s1, s2, s3].iter().fold(0usize, |acc, &&v| (acc << 7) | usize::from(v & 0x7f));
            10 + size + if flags & 0x10 != 0 { 10 } else { 0 }
        }
        _ => 0,
    }
}

/// 16-bit PCM WAV of already-quantized samples.
fn wav16(channels: &[Vec<f32>], rate: u32) -> Vec<u8> {
    let ch = channels.len() as u16;
    let frames = channels[0].len();
    let data = (frames * usize::from(ch) * 2) as u32;
    let mut w = Vec::with_capacity(44 + data as usize);
    w.extend_from_slice(b"RIFF");
    w.extend_from_slice(&(36 + data).to_le_bytes());
    w.extend_from_slice(b"WAVEfmt ");
    w.extend_from_slice(&16u32.to_le_bytes());
    w.extend_from_slice(&1u16.to_le_bytes());
    w.extend_from_slice(&ch.to_le_bytes());
    w.extend_from_slice(&rate.to_le_bytes());
    w.extend_from_slice(&(rate * u32::from(ch) * 2).to_le_bytes());
    w.extend_from_slice(&(ch * 2).to_le_bytes());
    w.extend_from_slice(&16u16.to_le_bytes());
    w.extend_from_slice(b"data");
    w.extend_from_slice(&data.to_le_bytes());
    for i in 0..frames {
        for c in channels {
            w.extend_from_slice(&((c[i] * 32_768.0).round().clamp(-32_768.0, 32_767.0) as i16).to_le_bytes());
        }
    }
    w
}

fn fnv1a(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |h, &b| (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3))
}

fn opt(v: Option<f64>, f: impl Fn(f64) -> String) -> String {
    v.map_or_else(|| "–".into(), f)
}

fn write_row(out: &mut String, r: &Row) -> std::fmt::Result {
    let s = &r.scores;
    writeln!(
        out,
        "| {} | {} | {} | {:.1} | {:.1} | {:.0} % | {} | {} | {} | {} | {} | {} |",
        r.bitrate,
        r.encoder,
        opt(r.odg, |v| format!("{v:.2}")),
        s.snr_db,
        s.nmr_db,
        s.audible * 100.0,
        opt(s.pre_echo_db, |v| format!("{v:.1}")),
        opt(s.side_snr_db, |v| format!("{v:.1}")),
        s.stereo.as_ref().map_or_else(|| "–".into(), |st| format!("{:+.1} / {:+.1}", st.mid_change_db, st.side_change_db)),
        s.stereo.as_ref().map_or_else(|| "–".into(), |st| format!("{:.2} → {:.2}", st.corr_reference, st.corr_decoded)),
        s.cutoff.as_ref().map_or_else(
            || "–".into(),
            |c| match c {
                metrics::Cutoff::At(f) => format!("{:.1} kHz", f / 1000.0),
                metrics::Cutoff::AtLeast(f) => format!("≥ {:.1} kHz", f / 1000.0),
                metrics::Cutoff::Below(f) => format!("< {:.1} kHz", f / 1000.0),
            }
        ),
        r.hash.map_or_else(|| "–".into(), |h| format!("`{h:016x}`")),
    )
}

/// The ODG of each encoder per bit rate, over the inputs where every encoder that ran has a
/// grade (so a grade missing for one encoder does not move the other's mean), and how many.
fn matched_odg(all: &[(u32, Row)], br: u32, enc: &str) -> Option<(f64, usize)> {
    let encoders: Vec<&str> = ["craft-audio", "lame"].into_iter().filter(|e| all.iter().any(|(_, r)| r.encoder == *e)).collect();
    let graded = |rate: u32, signal: &str, e: &str| {
        all.iter().find(|(ra, r)| *ra == rate && r.signal == signal && r.bitrate == br && r.encoder == e).and_then(|(_, r)| r.odg)
    };
    let v: Vec<f64> = all
        .iter()
        .filter(|(_, r)| r.bitrate == br && r.encoder == enc)
        .filter(|(rate, r)| encoders.iter().all(|e| graded(*rate, r.signal, e).is_some()))
        .filter_map(|(_, r)| r.odg)
        .collect();
    (!v.is_empty()).then(|| (v.iter().sum::<f64>() / v.len() as f64, v.len()))
}

/// Means over every input and sample rate, per encoder and bit rate.
fn write_summary(out: &mut String, all: &[(u32, Row)], bitrates: &[u32]) -> std::fmt::Result {
    writeln!(
        out,
        "\n## Summary\n\nMeans over every input and sample rate. The ODG mean covers only the inputs that every encoder got a grade for (their count in brackets).\n"
    )?;
    writeln!(out, "| kbit/s | encoder | ODG (48 kHz) | NMR dB | bands over mask | pre-echo dB |")?;
    writeln!(out, "|---:|---|---:|---:|---:|---:|")?;
    for &br in bitrates {
        for enc in ["craft-audio", "lame"] {
            let rows: Vec<&Row> = all.iter().map(|(_, r)| r).filter(|r| r.bitrate == br && r.encoder == enc).collect();
            if rows.is_empty() {
                continue;
            }
            let mean = |f: &dyn Fn(&Row) -> Option<f64>| {
                let v: Vec<f64> = rows.iter().filter_map(|r| f(r)).filter(|v| v.is_finite()).collect();
                (!v.is_empty()).then(|| v.iter().sum::<f64>() / v.len() as f64)
            };
            let odg = matched_odg(all, br, enc);
            let nmr = mean(&|r| Some(r.scores.nmr_db));
            let over = mean(&|r| Some(r.scores.audible));
            let pre = mean(&|r| r.scores.pre_echo_db);
            writeln!(
                out,
                "| {br} | {enc} | {} | {} | {} | {} |",
                odg.map_or_else(|| "–".into(), |(v, n)| format!("{v:.2} ({n})")),
                opt(nmr, |v| format!("{v:.1}")),
                opt(over, |v| format!("{:.0} %", v * 100.0)),
                opt(pre, |v| format!("{v:.1}"))
            )?;
        }
    }
    Ok(())
}
