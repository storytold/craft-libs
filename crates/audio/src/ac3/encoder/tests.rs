use super::*;

fn config(codec: Codec, mode: CodingMode, lfe: bool) -> Config {
    Config { codec, sample_rate: 48_000, bitrate_kbps: 448, mode, lfe }
}

#[test]
fn long_short_transitions_reconstruct_without_gain_or_phase_steps() {
    let mut seed = 23u32;
    let input: Vec<f32> = (0..2048)
        .map(|_| {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            (seed as f32 / u32::MAX as f32 - 0.5) * 0.8
        })
        .collect();
    for switches in [[false; 6], [true; 6], [false, true, false, true, true, false]] {
        let mut overlap = [0.0; 256];
        for (block, short) in switches.into_iter().enumerate() {
            let offset = block * 256;
            let mut samples = [0.0; 512];
            samples.copy_from_slice(&input[offset..offset + 512]);
            let coefficients = transform::analysis(&samples, short);
            let mut decoded = [0.0; 512];
            super::super::imdct(&coefficients, short, &mut decoded);
            if block > 0 {
                for i in 0..256 {
                    assert!((2.0 * (decoded[i] + overlap[i]) - input[offset + i]).abs() < 1e-5);
                }
            }
            overlap.copy_from_slice(&decoded[256..]);
        }
    }
}

#[test]
fn lfe_lowpass_preserves_bass_and_rejects_full_bandwidth_content() {
    for rate in [32000, 44100, 48000] {
        for (frequency, minimum, maximum) in [(60.0, 0.98, 1.01), (120.0, 0.69, 0.72), (1000.0, 0.0, 0.00001)] {
            let mut filter = transform::LowPass::new(rate);
            let mut power = 0.0;
            let mut source_power = 0.0;
            for n in 0..rate {
                let input = (n as f32 * std::f32::consts::TAU * frequency / rate as f32).sin() * 0.5;
                let output = filter.process(input);
                if n > rate / 2 {
                    power += f64::from(output).powi(2);
                    source_power += f64::from(input).powi(2);
                }
            }
            let gain = (power / source_power).sqrt();
            assert!((minimum..=maximum).contains(&gain), "rate={rate} frequency={frequency} gain={gain}");
        }
    }
}

#[test]
fn chunk_boundaries_and_exact_trim_counts() -> Result<(), Box<dyn std::error::Error>> {
    for codec in [Codec::Ac3, Codec::Eac3] {
        for length in [1, 255, 256, 1280, 1535, 1536, 1537, 3071] {
            let cfg = config(codec, CodingMode::Stereo, false);
            let input: Vec<f32> = (0..length).map(|n| (n as f32 * 0.071).sin() * 0.2).collect();
            let mut contiguous = Encoder::new(cfg)?;
            let mut whole = contiguous.push(&[&input, &input])?;
            let finish = contiguous.finish()?;
            whole.extend(finish.packets);
            assert_eq!(whole.len() as u64 * 1536, length as u64 + u64::from(finish.priming_samples) + u64::from(finish.padding_samples));
            let mut chunked = Encoder::new(cfg)?;
            let mut pieces = Vec::new();
            for chunk in input.chunks(37) {
                pieces.extend(chunked.push(&[chunk, chunk])?);
            }
            let end = chunked.finish()?;
            pieces.extend(end.packets);
            assert_eq!(whole.iter().map(|p| &p.data).collect::<Vec<_>>(), pieces.iter().map(|p| &p.data).collect::<Vec<_>>());
            assert_eq!(finish.padding_samples, end.padding_samples);
        }
    }
    Ok(())
}

#[test]
fn dec3_describes_dependent_rear_pair_and_aggregate_rate() -> Result<(), Box<dyn std::error::Error>> {
    // Independently verified against a Dolby-hosted 48k/768k 7.1 sample's
    // six-byte dec3 descriptor and ETSI Annex F; media is not redistributed.
    let encoder = Encoder::new(Config { codec: Codec::Eac3, sample_rate: 48000, bitrate_kbps: 768, mode: CodingMode::Surround71, lfe: true })?;
    assert_eq!(encoder.codec_configuration(), [0x18, 0x00, 0x20, 0x0f, 0x02, 0x02]);
    for rate in [32000, 44100, 48000] {
        let cfg = Config { codec: Codec::Eac3, sample_rate: rate, bitrate_kbps: 640, mode: CodingMode::Surround71, lfe: true };
        let mut encoder = Encoder::new(cfg)?;
        let meta = encoder.codec_configuration();
        let declared = (u32::from(meta[0]) << 5) | (u32::from(meta[1]) >> 3);
        let pcm = vec![vec![0.0; 3072]; 8];
        for packet in encoder.push(&pcm.iter().map(Vec::as_slice).collect::<Vec<_>>())? {
            let actual = (packet.data.len() as u64 * 8 * u64::from(rate)).div_ceil(1_536_000);
            assert!(u64::from(declared) >= actual);
            let first = super::super::parse_header(&packet.data)?;
            let second = super::super::parse_header(&packet.data[first.frame_bytes..])?;
            assert_eq!((first.strmtyp, first.acmod, first.lfeon), (0, 7, true));
            assert_eq!((second.strmtyp, second.acmod, second.lfeon), (1, 6, false));
            assert_eq!(first.frame_bytes + second.frame_bytes, packet.data.len());
        }
    }
    Ok(())
}

#[test]
fn actual_decoder_positions_satisfy_all_three_ac3_bit_budgets() -> Result<(), Box<dyn std::error::Error>> {
    // CRAFT_HOSTILE_DIVISOR=N (pull requests) runs every N-th bit rate, from a different offset for
    // each sample rate, so the rates together still reach every bit rate.
    let step = craft_media_testkit::hostile::divisor();
    for (ri, rate) in [32000, 44100, 48000].into_iter().enumerate() {
        for (bi, bitrate) in super::super::BITRATES.into_iter().enumerate() {
            if !(bi + ri).is_multiple_of(step) {
                continue;
            }
            for mode in [CodingMode::Mono, CodingMode::ThreeFrontTwoSurround] {
                let cfg =
                    Config { codec: Codec::Ac3, sample_rate: rate, bitrate_kbps: bitrate, mode, lfe: mode == CodingMode::ThreeFrontTwoSurround };
                if cfg.validate().is_err() {
                    continue;
                }
                for stimulus in 0..3 {
                    let mut seed = 17u32;
                    let input: Vec<Vec<f32>> = (0..cfg.channels())
                        .map(|_| {
                            (0..1536)
                                .map(|n| {
                                    seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                                    match stimulus {
                                        0 => 0.0,
                                        1 => {
                                            if n == 513 {
                                                0.8
                                            } else {
                                                0.0
                                            }
                                        }
                                        _ => ((seed >> 8) as f32 / 16777216.0 - 0.5) * 0.9,
                                    }
                                })
                                .collect()
                        })
                        .collect();
                    let mut encoder = Encoder::new(cfg)?;
                    for packet in encoder.push(&input.iter().map(Vec::as_slice).collect::<Vec<_>>())? {
                        let mut decoder = super::super::Decoder::new();
                        decoder.decode(&packet.data)?;
                        assert_eq!(decoder.block_bit_positions.len(), 6);
                        let words = packet.data.len() / 2;
                        let split = (words / 2 + words / 8) * 16;
                        assert!(decoder.block_bit_positions[1].1 <= split, "first5/8: {cfg:?} stimulus{stimulus}");
                        assert!(decoder.block_bit_positions[5].0 >= split, "final3/8: {cfg:?} stimulus{stimulus}");
                        assert!(decoder.block_bit_positions[5].1 + 18 <= words * 16, "wholeframe: {cfg:?} stimulus{stimulus}");
                        assert_eq!(bitstream::crc(&packet.data[2..split / 8]), 0);
                        assert_eq!(bitstream::crc(&packet.data[2..]), 0);
                    }
                }
            }
        }
    }
    Ok(())
}

#[test]
fn transient_adjacent_tone_refreshes_exponents_within_the_frame() -> Result<(), Box<dyn std::error::Error>> {
    // Independent QC localized a previous shared-six-block exponent envelope's
    // degradation to the first 32 ms after this onset. Preserve that regression.
    let rate = 32000u32;
    let input: Vec<f32> = (0..rate)
        .map(|n| {
            if n == 3200 || n == 1535 {
                0.85
            } else if (4800..11200).contains(&n) {
                (std::f32::consts::TAU * 301.0 * n as f32 / rate as f32).sin() * 0.4
            } else {
                0.0
            }
        })
        .collect();
    let mut encoder = Encoder::new(Config { codec: Codec::Ac3, sample_rate: rate, bitrate_kbps: 96, mode: CodingMode::Mono, lfe: false })?;
    let mut packets = encoder.push(&[&input])?;
    packets.extend(encoder.finish()?.packets);
    let mut decoder = super::super::Decoder::new();
    let mut decoded = Vec::new();
    for packet in packets {
        decoded.extend(decoder.decode(&packet.data)?.channels.remove(0));
    }
    let mut signal = 0.0f64;
    let mut error = 0.0f64;
    for n in 5440..10560 {
        signal += f64::from(input[n]).powi(2);
        error += f64::from(input[n] - decoded[n + 256]).powi(2);
    }
    let snr = 10.0 * (signal / error).log10();
    assert!(snr > 55.0, "transient-adjacent tone SNR {snr} dB");
    Ok(())
}

#[test]
fn surround_compatibility_downmix_retains_correlated_signal_headroom() -> Result<(), Box<dyn std::error::Error>> {
    let cfg = Config { codec: Codec::Eac3, sample_rate: 48000, bitrate_kbps: 640, mode: CodingMode::Surround71, lfe: true };
    let mut pcm = vec![vec![0.0; 3072]; 8];
    for ch in [4, 5, 6, 7] {
        for n in 0..3072 {
            pcm[ch][n] = (n as f32 * std::f32::consts::TAU * 440.0 / 48000.0).sin() * 0.99;
        }
    }
    let mut encoder = Encoder::new(cfg)?;
    let mut packets = encoder.push(&pcm.iter().map(Vec::as_slice).collect::<Vec<_>>())?;
    packets.extend(encoder.finish()?.packets);
    let mut decoder = super::super::Decoder::new();
    let mut left = Vec::new();
    for packet in packets {
        let h = super::super::parse_header(&packet.data)?;
        let frame = decoder.decode(&packet.data[..h.frame_bytes])?;
        left.extend_from_slice(&frame.channels[4]);
    }
    let mse = (256..3072).map(|n| (left[n + 256] - pcm[6][n]).powi(2)).sum::<f32>() / (3072 - 256) as f32;
    assert!(mse < 0.0002, "compatibility downmix mse={mse}");
    assert!(left.iter().all(|v| v.abs() < 1.05));
    Ok(())
}

/// Encode planar PCM, decode it with this crate's decoder and return the SNR in dB of each
/// channel over `range` (input sample positions; the decoded stream is 256 samples late).
/// Encode and decode with the crate's own decoder; the output lags the input by 256 samples.
fn round_trip(cfg: Config, input: &[Vec<f32>]) -> Result<Vec<Vec<f32>>, Box<dyn std::error::Error>> {
    let mut encoder = Encoder::new(cfg)?;
    let mut packets = encoder.push(&input.iter().map(Vec::as_slice).collect::<Vec<_>>())?;
    packets.extend(encoder.finish()?.packets);
    let mut decoder = super::super::Decoder::new();
    // a 7.1 packet is two syncframes, which only the programme decoder puts together
    let mut programme = super::super::program::ProgrammeDecoder::new(cfg.channel_layout());
    let mut decoded = vec![Vec::new(); input.len()];
    for packet in packets {
        let channels =
            if cfg.mode == CodingMode::Surround71 { programme.decode(&packet.data)?.channels } else { decoder.decode(&packet.data)?.channels };
        for (out, channel) in decoded.iter_mut().zip(channels) {
            out.extend(channel);
        }
    }
    Ok(decoded)
}

fn round_trip_snr(cfg: Config, input: &[Vec<f32>], range: std::ops::Range<usize>) -> Result<Vec<f64>, Box<dyn std::error::Error>> {
    let decoded = round_trip(cfg, input)?;
    Ok(input
        .iter()
        .zip(&decoded)
        .map(|(source, output)| {
            let signal: f64 = range.clone().map(|n| f64::from(source[n]).powi(2)).sum();
            let error: f64 = range.clone().map(|n| f64::from(source[n] - output[n + 256]).powi(2)).sum();
            10.0 * (signal / error).log10()
        })
        .collect())
}

#[test]
fn steady_low_frequency_tones_keep_long_transform_precision() -> Result<(), Box<dyn std::error::Error>> {
    // Bass waveforms swing from near zero to their peak within a few milliseconds, which is no
    // onset: they must not be coded with the short transforms, whose leakage costs most of the
    // frame's bits.
    let rate = 48_000.0;
    let tone = |phase: f32| -> Vec<f32> {
        (0..48_000)
            .map(|n| {
                let t = n as f32 / rate;
                [55.0, 110.0, 165.0, 247.0].iter().map(|f| (std::f32::consts::TAU * f * t + phase).sin() * 0.2).sum::<f32>()
            })
            .collect()
    };
    let input = [tone(0.0), tone(1.0)];
    for (mode, bitrate, planes) in [(CodingMode::Stereo, 192, &input[..]), (CodingMode::Mono, 96, &input[..1])] {
        let cfg = Config { codec: Codec::Ac3, sample_rate: 48_000, bitrate_kbps: bitrate, mode, lfe: false };
        for snr in round_trip_snr(cfg, planes, 4096..44_000)? {
            assert!(snr > 42.0, "{mode:?} {bitrate} kbit/s: SNR {snr:.1} dB");
        }
    }
    Ok(())
}

#[test]
fn onsets_after_silence_keep_pre_echo_short() -> Result<(), Box<dyn std::error::Error>> {
    // A decaying burst after near-silence: short transforms keep the quantization noise of the
    // onset block from spreading into the quiet samples before it.
    let onset = 10_000 + 77;
    let mut seed = 3u32;
    let input: Vec<f32> = (0..24_000)
        .map(|n| {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            let white = (seed >> 8) as f32 / 16_777_216.0 - 0.5;
            if n < onset { white * 0.0002 } else { white * 1.6 * (-((n - onset) as f32) / 600.0).exp() }
        })
        .collect();
    let cfg = Config { codec: Codec::Ac3, sample_rate: 48_000, bitrate_kbps: 96, mode: CodingMode::Mono, lfe: false };
    let mut encoder = Encoder::new(cfg)?;
    let mut packets = encoder.push(&[&input])?;
    packets.extend(encoder.finish()?.packets);
    let mut decoder = super::super::Decoder::new();
    let mut decoded = Vec::new();
    for packet in packets {
        decoded.extend(decoder.decode(&packet.data)?.channels.remove(0));
    }
    let energy = |range: std::ops::Range<usize>, signal: &dyn Fn(usize) -> f32| range.map(|n| f64::from(signal(n)).powi(2)).sum::<f64>();
    let burst = energy(onset..onset + 1024, &|n| input[n]);
    let pre_echo = energy(onset - 512..onset - 128, &|n| decoded[n + 256] - input[n]);
    let ratio = 10.0 * (pre_echo / burst).log10();
    assert!(ratio < -60.0, "pre-echo {ratio:.1} dB below the burst");
    Ok(())
}

#[test]
fn centred_stereo_spends_its_bits_on_the_sum() -> Result<(), Box<dyn std::error::Error>> {
    // The same programme on both sides: coded as sum and difference, the difference costs
    // little, so each side must come out well above the same programme coded as mono at half
    // the rate.
    // Above the lowest rematrixing band (1.2 kHz at 48 kHz): tones and high-passed noise.
    let mut seed = 5u32;
    let mut previous = 0.0f32;
    let programme: Vec<f32> = (0..48_000)
        .map(|n| {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            let white = (seed >> 8) as f32 / 16_777_216.0 - 0.5;
            let noise = (white - previous) * 0.02;
            previous = white;
            let t = n as f32 / 48_000.0;
            noise + [2500.0, 3700.0, 6100.0].iter().map(|f| (std::f32::consts::TAU * f * t).sin() * 0.2).sum::<f32>()
        })
        .collect();
    let mono = Config { codec: Codec::Ac3, sample_rate: 48_000, bitrate_kbps: 96, mode: CodingMode::Mono, lfe: false };
    let reference = round_trip_snr(mono, std::slice::from_ref(&programme), 4096..44_000)?[0];
    // With an LFE channel (silent here) the pair is still rematrixed.
    for (codec, lfe) in [(Codec::Ac3, false), (Codec::Ac3, true), (Codec::Eac3, true)] {
        let stereo = Config { codec, bitrate_kbps: 192, mode: CodingMode::Stereo, lfe, ..mono };
        let mut input = vec![programme.clone(), programme.clone()];
        if lfe {
            input.push(vec![0.0; programme.len()]);
        }
        for snr in &round_trip_snr(stereo, &input, 4096..44_000)?[..2] {
            assert!(*snr > reference + 3.0, "{codec:?} LFE {lfe}: stereo SNR {snr:.1} dB, mono at half the rate {reference:.1} dB");
        }
    }
    Ok(())
}

#[test]
fn zero_bit_bands_come_back_as_noise_not_silence() -> Result<(), Box<dyn std::error::Error>> {
    // White noise leaves much of its top octave below the allocation's threshold at this rate;
    // those coefficients must come back as noise within a few dB of their level, not as silence.
    let mut seed = 99u32;
    let mut noise = || -> Vec<f32> {
        (0..48_000)
            .map(|_| {
                seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                ((seed >> 8) as f32 / 16_777_216.0 - 0.5) * 0.1
            })
            .collect()
    };
    let input = [noise(), noise()];
    let cfg = Config { codec: Codec::Ac3, sample_rate: 48_000, bitrate_kbps: 192, mode: CodingMode::Stereo, lfe: false };
    let decoded = round_trip(cfg, &input)?;
    let ratio = 10.0 * (energy_above_16k(&decoded[0][256..], 4096..44_000) / energy_above_16k(&input[0], 4096..44_000)).log10();
    assert!((-4.5..1.5).contains(&ratio), "energy above 16 kHz changed by {ratio:.1} dB");
    Ok(())
}

/// Energy above 16 kHz (48 kHz sampling) within `range`: an eighth-order Butterworth high-pass as
/// four biquads.
fn energy_above_16k(signal: &[f32], range: std::ops::Range<usize>) -> f64 {
    let omega = std::f64::consts::TAU * 16_000.0 / 48_000.0;
    let mut sections: Vec<([f64; 3], [f64; 2], [f64; 2])> =
        [0.509_795_579_104_159, 0.601_344_886_935_045, 0.899_976_223_136_415_6, 2.562_915_447_741_505]
            .iter()
            .map(|q| {
                let alpha = omega.sin() / (2.0 * q);
                let a0 = 1.0 + alpha;
                let b0 = (1.0 + omega.cos()) * 0.5 / a0;
                ([b0, -2.0 * b0, b0], [-2.0 * omega.cos() / a0, (1.0 - alpha) / a0], [0.0; 2])
            })
            .collect();
    signal
        .iter()
        .enumerate()
        .map(|(n, &x)| {
            let mut v = f64::from(x);
            for (b, a, z) in &mut sections {
                let out = b[0] * v + z[0];
                z[0] = b[1] * v - a[0] * out + z[1];
                z[1] = b[2] * v - a[1] * out;
                v = out;
            }
            if range.contains(&n) { v * v } else { 0.0 }
        })
        .sum()
}

#[test]
fn short_blocks_keep_the_step_at_their_middle() -> Result<(), Box<dyn std::error::Error>> {
    // A steady low tone with bursts of a high one (attack over 32 samples, nothing above 11 kHz):
    // each burst onset switches its block to short transforms, whose second transform starts
    // mid-block at full window gain. The tone's step there is carried by the highest
    // coefficients; dropped, it comes back as a click of energy above 16 kHz.
    let input: Vec<f32> = (0..48_000)
        .map(|n| {
            let t = n as f32 / 48_000.0;
            let since = (n + 4_723) % 4_800;
            let attack = if since < 32 { 0.5 - 0.5 * (std::f32::consts::PI * since as f32 / 32.0).cos() } else { 1.0 };
            let burst =
                if since < 2_048 { (std::f32::consts::TAU * 9_000.0 * t).sin() * 0.2 * attack * (-(since as f32) / 300.0).exp() } else { 0.0 };
            (std::f32::consts::TAU * 440.0 * t).sin() * 0.5 + burst
        })
        .collect();
    let signal: f64 = (4_096..44_000).map(|n| f64::from(input[n]).powi(2)).sum();
    for (mode, bitrate) in [(CodingMode::Mono, 96), (CodingMode::Stereo, 192)] {
        for codec in [Codec::Ac3, Codec::Eac3] {
            let cfg = Config { codec, sample_rate: 48_000, bitrate_kbps: bitrate, mode, lfe: false };
            let decoded = round_trip(cfg, &vec![input.clone(); cfg.mode.channels()])?;
            let error: Vec<f32> = input.iter().zip(&decoded[0][256..]).map(|(a, b)| b - a).collect();
            let ratio = 10.0 * (energy_above_16k(&error, 4_096..44_000) / signal).log10();
            // about -49 dB with the step dropped, -59 dB with it coded
            assert!(ratio < -55.0, "{codec:?} {mode:?} {bitrate} kbit/s: error above 16 kHz {ratio:.1} dB below the signal");
        }
    }
    Ok(())
}

#[test]
fn short_blocks_fit_the_lowest_rates() -> Result<(), Box<dyn std::error::Error>> {
    // An impulse in every block, loud and quiet in turn: every block is short and has exponents of
    // its own. Coded to the top of the band, those exponents alone take most of a 32 kbit/s mono
    // frame, at 48 kHz the smallest there is. Such frames must still be coded, and decode.
    let input: Vec<f32> = (0..6 * 1536)
        .map(|n| match (n % 256, n / 256 % 2) {
            (192, 0) => 0.8,
            (192, _) => 0.0125,
            _ => 0.0,
        })
        .collect();
    for codec in [Codec::Ac3, Codec::Eac3] {
        for (mode, lfe, bitrate) in [(CodingMode::Mono, false, 32), (CodingMode::DualMono, false, 64), (CodingMode::ThreeFrontTwoSurround, true, 160)]
        {
            let cfg = Config { codec, sample_rate: 48_000, bitrate_kbps: bitrate, mode, lfe };
            let decoded = round_trip(cfg, &vec![input.clone(); cfg.channels()])?;
            assert!(decoded.iter().all(|channel| channel.len() >= input.len() + 256), "{codec:?} {mode:?} {bitrate} kbit/s");
        }
    }
    Ok(())
}

#[test]
fn transients_beside_an_lfe_fit_the_lowest_rates() -> Result<(), Box<dyn std::error::Error>> {
    // The impulses of `short_blocks_fit_the_lowest_rates` in every full-bandwidth channel beside a
    // steady 40 Hz tone in the LFE channel, in every layout that has one, each at its lowest rate.
    // Coded to the top of the band, the short blocks do not fit the frame in any of these layouts
    // but stereo and 7.1: the frame must be coded with a lower band, and decode.
    let impulses: Vec<f32> = (0..5 * 1536).map(|n| if n % 256 == 192 { [0.8, 0.0125][n / 256 % 2] } else { 0.0 }).collect();
    let tone: Vec<f32> = (0..impulses.len()).map(|n| (std::f32::consts::TAU * 40.0 * n as f32 / 48_000.0).sin() * 0.5).collect();
    let energy = |signal: &[f32]| signal[1536..4 * 1536].iter().map(|&x| f64::from(x).powi(2)).sum::<f64>();
    for codec in [Codec::Ac3, Codec::Eac3] {
        for (mode, lfe, bitrate) in [
            (CodingMode::Mono, 1, 32),
            (CodingMode::Stereo, 2, 64),
            (CodingMode::ThreeFront, 3, 96),
            (CodingMode::StereoSurround, 2, 96),
            (CodingMode::ThreeFrontSurround, 3, 128),
            (CodingMode::StereoTwoSurround, 2, 128),
            (CodingMode::ThreeFrontTwoSurround, 3, 160),
            (CodingMode::Surround71, 3, 384),
        ] {
            if codec == Codec::Ac3 && mode == CodingMode::Surround71 {
                continue;
            }
            let cfg = Config { codec, sample_rate: 48_000, bitrate_kbps: bitrate, mode, lfe: true };
            let mut input = vec![impulses.clone(); cfg.channels()];
            input[lfe] = tone.clone();
            let decoded = round_trip(cfg, &input).map_err(|e| format!("{codec:?} {mode:?} {bitrate} kbit/s: {e}"))?;
            for (index, output) in decoded.iter().enumerate() {
                let complete = output.len() >= impulses.len() + 256 && output.iter().all(|x| x.is_finite());
                assert!(complete, "{codec:?} {mode:?} {bitrate} kbit/s, channel {index}");
            }
            // the other rates leave the LFE channel of such frames few bits or none
            if (96..=160).contains(&bitrate) {
                let level = 10.0 * (energy(&decoded[lfe][256..]) / energy(&tone)).log10();
                assert!(level.abs() < 3.0, "{codec:?} {mode:?} {bitrate} kbit/s: the tone comes back at {level:.1} dB");
            }
        }
    }
    Ok(())
}

/// Energy of `signal` (48 kHz) between `low` and `high` Hz: Hann-windowed DFTs of 2048-sample
/// frames over 4096..45056.
fn band_energy(signal: &[f32], low: f64, high: f64) -> f64 {
    let window: Vec<f64> = (0..2048).map(|n| 0.5 - 0.5 * (std::f64::consts::TAU * n as f64 / 2048.0).cos()).collect();
    let bins = (low * 2048.0 / 48_000.0).ceil() as usize..(high * 2048.0 / 48_000.0).floor() as usize;
    (4096..45_056)
        .step_by(2048)
        .map(|start| {
            bins.clone()
                .map(|bin| {
                    let (mut re, mut im) = (0.0, 0.0);
                    for (n, w) in window.iter().enumerate() {
                        let phase = std::f64::consts::TAU * (bin * n) as f64 / 2048.0;
                        let x = f64::from(signal[start + n]) * w;
                        re += x * phase.cos();
                        im -= x * phase.sin();
                    }
                    re * re + im * im
                })
                .sum::<f64>()
        })
        .sum()
}

#[test]
fn bandwidth_follows_the_bit_rate() -> Result<(), Box<dyn std::error::Error>> {
    // White noise: the coded band ends near 20 kHz below 96 kbit/s per channel, near 22 kHz below
    // 160 kbit/s per channel and at the top of the format (23.7 kHz) above.
    let mut seed = 7u32;
    let mut noise = || -> Vec<f32> {
        (0..48_000)
            .map(|_| {
                seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                ((seed >> 8) as f32 / 16_777_216.0 - 0.5) * 0.3
            })
            .collect()
    };
    let input = [noise(), noise()];
    for (bitrate, kept, dropped) in
        [(160, 19_000.0..19_800.0, Some(20_600.0..21_400.0)), (192, 21_000.0..21_800.0, Some(22_600.0..23_400.0)), (448, 22_600.0..23_400.0, None)]
    {
        let cfg = Config { codec: Codec::Ac3, sample_rate: 48_000, bitrate_kbps: bitrate, mode: CodingMode::Stereo, lfe: false };
        let decoded = round_trip(cfg, &input)?;
        let level = |band: &std::ops::Range<f64>| {
            10.0 * (band_energy(&decoded[0][256..], band.start, band.end) / band_energy(&input[0], band.start, band.end)).log10()
        };
        assert!(level(&kept) > -6.0, "{bitrate} kbit/s: {:.1} dB at {kept:?} Hz", level(&kept));
        if let Some(dropped) = dropped {
            assert!(level(&dropped) < -60.0, "{bitrate} kbit/s: {:.1} dB at {dropped:?} Hz", level(&dropped));
        }
    }
    Ok(())
}
