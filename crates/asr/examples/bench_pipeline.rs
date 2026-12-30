//! Reproducible local speech-to-text, VAD, alignment, and diarization benchmark harness.
//!
//! Run offline synthetic benchmarks (CPU):
//! ```bash
//! cargo run --release -p craft-asr --features candle --example bench_pipeline -- --seconds 120
//! ```
//!
//! Run with downloaded models on a 16 kHz PCM WAV (GPU acceleration activates automatically when
//! a downstream binary enables `candle-core/cuda` or macOS `candle-core/metal`):
//! ```powershell
//! cargo run --release -p craft-asr --features candle --example bench_pipeline -- `
//!   --models-dir "$env:APPDATA\FilmCraft\models" --model whisper-large-v3-turbo --device auto --wav sample.wav
//! ```

#![forbid(unsafe_code)]

use std::path::PathBuf;
use std::time::Instant;

use craft_asr::ComputeDevice;
#[cfg(feature = "candle")]
use craft_asr::transcribe::Options;
use craft_asr::transcribe::forced_align::{AcousticOnsetAligner, ForcedAligner};
use craft_asr::transcribe::{SAMPLE_RATE, TICKS_PER_SAMPLE, Transcript, Word, diarize, seconds_tick};

fn synthesize_two_voice_dialogue(seconds: u32) -> (Vec<f32>, Transcript, Vec<(f64, f64)>) {
    let total_samples = (seconds as usize) * (SAMPLE_RATE as usize);
    let mut audio = vec![0.0f32; total_samples];
    let mut words = Vec::new();
    let mut truth = Vec::new();

    // Alternate two distinct harmonic voices every 1.2 s with 0.35 s silence gaps so both
    // alignment accuracy and speaker diarization can be timed & verified deterministically.
    let max_turns = ((seconds as usize) * 1000).saturating_sub(1100) / 1050;
    for turn in 0..max_turns {
        let t_sec = 0.25 + (turn as f64) * 1.05;
        let f0 = if turn.is_multiple_of(2) { 130.0f32 } else { 235.0f32 };
        let start_s = (t_sec * f64::from(SAMPLE_RATE)) as usize;
        let dur_s = (0.70 * f64::from(SAMPLE_RATE)) as usize;
        let end_s = (start_s + dur_s).min(total_samples);
        for (i, sample) in audio[start_s..end_s].iter_mut().enumerate() {
            let t = i as f32 / SAMPLE_RATE as f32;
            let env = (t / 0.015).min(1.0) * (((dur_s - i) as f32 / (0.015 * SAMPLE_RATE as f32)).min(1.0));
            let sig = 0.35 * (2.0 * std::f32::consts::PI * f0 * t).sin() + 0.15 * (2.0 * std::f32::consts::PI * (f0 * 2.0) * t).sin();
            *sample = sig * env;
        }
        // Intentionally jitter initial word bounds by +/-30 ms to benchmark alignment precision.
        let jitter_start = (t_sec - 0.030).max(0.0);
        let jitter_end = (t_sec + 0.70 + 0.030).min(f64::from(seconds));
        words.push(Word::new(format!("word{turn}"), seconds_tick(jitter_start), seconds_tick(jitter_end)));
        truth.push((t_sec, t_sec + 0.70));
    }

    let tr = Transcript { language: "en".into(), source: "synthetic".into(), speakers: Vec::new(), words };
    (audio, tr, truth)
}

fn read_pcm16_wav_mono(path: &std::path::Path) -> Result<Vec<f32>, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("read {}: {e}", path.display()))?;
    if bytes.len() < 44 || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return Err("expected uncompressed 16-bit PCM WAV".into());
    }
    let mut pos = 12usize;
    let mut fmt_seen = false;
    let mut audio_format = 0u16;
    let mut channels = 0u16;
    let mut sample_rate = 0u32;
    let mut bits_per_sample = 0u16;
    let mut data_slice: Option<&[u8]> = None;
    while pos + 8 <= bytes.len() {
        let id = &bytes[pos..pos + 4];
        let size = u32::from_le_bytes([bytes[pos + 4], bytes[pos + 5], bytes[pos + 6], bytes[pos + 7]]) as usize;
        pos += 8;
        if pos + size > bytes.len() {
            break;
        }
        if id == b"fmt " && size >= 16 {
            fmt_seen = true;
            audio_format = u16::from_le_bytes([bytes[pos], bytes[pos + 1]]);
            channels = u16::from_le_bytes([bytes[pos + 2], bytes[pos + 3]]);
            sample_rate = u32::from_le_bytes([bytes[pos + 4], bytes[pos + 5], bytes[pos + 6], bytes[pos + 7]]);
            bits_per_sample = u16::from_le_bytes([bytes[pos + 14], bytes[pos + 15]]);
        } else if id == b"data" {
            data_slice = Some(&bytes[pos..pos + size]);
        }
        pos += size + (size & 1);
    }
    if !fmt_seen {
        return Err("WAV missing fmt chunk".into());
    }
    if audio_format != 1 || bits_per_sample != 16 {
        return Err(format!("unsupported WAV encoding (format={audio_format}, bits_per_sample={bits_per_sample}); expected 16-bit PCM"));
    }
    if channels == 0 || sample_rate == 0 || sample_rate > craft_asr::MAX_SAMPLE_RATE {
        return Err(format!("invalid WAV stream parameters (channels={channels}, sample_rate={sample_rate})"));
    }
    let data = data_slice.ok_or_else(|| "WAV missing data chunk".to_string())?;
    let ch = usize::from(channels);
    let frames = data.len() / (2 * ch);
    let out_samples = (frames as u64).saturating_mul(u64::from(SAMPLE_RATE)).div_ceil(u64::from(sample_rate));
    if out_samples > craft_asr::MAX_SAMPLES as u64 {
        return Err(format!("WAV duration exceeds supported limit ({} s max at {SAMPLE_RATE} Hz)", craft_asr::MAX_AUDIO_SECONDS));
    }
    let mut mono = Vec::with_capacity(frames);
    for f in 0..frames {
        let mut sum = 0.0f32;
        for c in 0..ch {
            let off = (f * ch + c) * 2;
            let s = i16::from_le_bytes([data[off], data[off + 1]]);
            sum += f32::from(s) / 32768.0;
        }
        mono.push(sum / ch as f32);
    }
    if sample_rate == SAMPLE_RATE { Ok(mono) } else { Ok(craft_asr::resample_linear(&mono, sample_rate, SAMPLE_RATE)) }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let arg_val = |flag: &str| args.windows(2).find(|w| w[0] == flag).map(|w| w[1].clone());

    let seconds: u32 = arg_val("--seconds").and_then(|s| s.parse().ok()).unwrap_or(60).clamp(5, 3600);
    let device = arg_val("--device").and_then(|s| ComputeDevice::parse(&s)).unwrap_or(ComputeDevice::Auto);
    #[cfg(feature = "candle")]
    let models_dir = arg_val("--models-dir").map(PathBuf::from);
    #[cfg(feature = "candle")]
    let model_id = arg_val("--model").unwrap_or_else(|| "whisper-large-v3-turbo".into());
    let wav_path = arg_val("--wav").map(PathBuf::from);

    let probe = craft_asr::compute::probe(device);
    println!("# FilmCraft Local AI Pipeline Benchmark\n");
    println!("- **Hardware probe:** {} ({})", probe.active.label(), probe.device_label);
    println!("- **Requested device:** {}\n", device.as_str());

    let (audio, mut synth_tr, truth) = if let Some(wav) = wav_path {
        match read_pcm16_wav_mono(&wav) {
            Ok(pcm) => {
                let secs = pcm.len() as f64 / f64::from(SAMPLE_RATE);
                println!("- **Audio input:** `{}` ({secs:.1} s at 16 kHz)\n", wav.display());
                (pcm, Transcript::default(), Vec::new())
            }
            Err(e) => {
                eprintln!("Failed to load WAV: {e}");
                std::process::exit(1);
            }
        }
    } else {
        println!("- **Audio input:** synthetic two-voice dialogue ({seconds} s at 16 kHz)\n");
        synthesize_two_voice_dialogue(seconds)
    };
    let audio_secs = (audio.len() as f64 / f64::from(SAMPLE_RATE)).max(0.001);

    println!("| Stage | Elapsed (s) | RTF (lower = faster) | Details |");
    println!("|---|---:|---:|---|");

    // 1. 5 ms Forced Alignment benchmark (offline)
    if !synth_tr.words.is_empty() {
        let mut aligned = synth_tr.words.clone();
        let t0 = Instant::now();
        let _ = AcousticOnsetAligner::default().align(&audio, "en", &mut aligned, &mut |_, _| true);
        let dt = t0.elapsed().as_secs_f64();
        let mut errs_ms: Vec<f64> = aligned
            .iter()
            .zip(&truth)
            .flat_map(|(w, &(ts, te))| {
                let es = ((w.start.0 - seconds_tick(ts).0).abs() as f64) / (TICKS_PER_SAMPLE as f64 * 16.0);
                let ee = ((w.end.0 - seconds_tick(te).0).abs() as f64) / (TICKS_PER_SAMPLE as f64 * 16.0);
                [es, ee]
            })
            .collect();
        errs_ms.sort_by(f64::total_cmp);
        let med = errs_ms.get(errs_ms.len() / 2).copied().unwrap_or(0.0);
        println!(
            "| Forced Alignment (5 ms acoustic onset) | {dt:.3} | {:.4}x | median boundary error = {med:.2} ms (target <= 25 ms) |",
            dt / audio_secs
        );
    }

    // 2. Classical MFCC diarization benchmark (offline)
    if !synth_tr.words.is_empty() {
        let t0 = Instant::now();
        let label = diarize::diarize(&audio, &mut synth_tr, &diarize::Params::default());
        let dt = t0.elapsed().as_secs_f64();
        println!("| Diarization (classical MFCC baseline) | {dt:.3} | {:.4}x | {} speakers found |", dt / audio_secs, label.speakers);
    }

    // 3. Optional neural models when --models-dir is supplied
    #[cfg(feature = "candle")]
    if let Some(dir) = models_dir.as_deref() {
        if let Ok(vad) = craft_asr::transcribe::vad_neural::SileroVad::load(dir, device) {
            let t0 = Instant::now();
            if let Ok(probs) = vad.probabilities(&audio, &mut |_, _| true) {
                let dt = t0.elapsed().as_secs_f64();
                let segs = craft_asr::transcribe::vad_neural::collect_speech_segments(
                    &probs,
                    audio.len(),
                    craft_asr::transcribe::vad_neural::CHUNK_SAMPLES,
                    &Default::default(),
                );
                println!("| Neural VAD (silero-vad-v5) | {dt:.3} | {:.4}x | {} speech segments |", dt / audio_secs, segs.len());
            }
        } else {
            println!("| Neural VAD (silero-vad-v5) | — | — | not installed in `{}` |", dir.display());
        }

        let mut asr_tr: Option<Transcript> = None;
        match craft_asr::transcribe::load_on_device(dir, &model_id, device) {
            Ok(asr) => {
                let opts = Options { device, models_dir: Some(dir.to_path_buf()), ..Default::default() };
                let t0 = Instant::now();
                match asr.transcribe(&audio, &opts, &mut |_, _| true) {
                    Ok(t) => {
                        let dt = t0.elapsed().as_secs_f64();
                        println!(
                            "| ASR (`{model_id}`) | {dt:.3} | {:.4}x | {} words, {} speakers |",
                            dt / audio_secs,
                            t.words.len(),
                            t.speakers.len()
                        );
                        asr_tr = Some(t);
                    }
                    Err(e) => println!("| ASR (`{model_id}`) | — | — | error: {e} |"),
                }
            }
            Err(e) => println!("| ASR (`{model_id}`) | — | — | skipped: {e} |"),
        }

        let diarize_src = asr_tr.as_ref().or((!synth_tr.words.is_empty()).then_some(&synth_tr));
        if let Ok(ecapa) = craft_asr::transcribe::diarize_neural::EcapaDiarizer::load(dir, device)
            && let Some(src) = diarize_src
            && !src.words.is_empty()
        {
            let mut tr_copy = src.clone();
            let t0 = Instant::now();
            if let Ok(label) = ecapa.diarize(&audio, &mut tr_copy, &diarize::Params::default(), &mut |_, _| true) {
                let dt = t0.elapsed().as_secs_f64();
                println!("| Neural Diarization (ecapa-tdnn-voxceleb) | {dt:.3} | {:.4}x | {} speakers found |", dt / audio_secs, label.speakers);
            }
        }
        if let Some(t) = asr_tr.as_ref()
            && !t.words.is_empty()
        {
            let preview: String = t.words.iter().take(24).map(|w| w.text.as_str()).collect::<Vec<_>>().join(" ");
            println!("\n- **Transcript preview (first 24 words):** {preview}");
        }
    }
}
