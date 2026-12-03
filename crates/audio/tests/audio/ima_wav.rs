use craft_audio::adpcm::ima;
use craft_audio::{CodecId, Container, DecodeOptions, Decoder, SampleFormat, decode};

fn signal(channels: usize, frames: usize) -> Vec<i16> {
    let mut out = Vec::with_capacity(channels * frames);
    for i in 0..frames {
        for ch in 0..channels {
            let t = i as f64;
            let v = (t * (0.031 + 0.007 * ch as f64)).sin() * 12000.0 + ((i * 17 + ch * 31) % 101) as f64 * 23.0;
            out.push(v as i16);
        }
    }
    out
}

fn wav(channels: u16, rate: u32, block_align: u16, samples_per_block: u16, fact: u32, data: &[u8]) -> Vec<u8> {
    let mut fmt = Vec::new();
    fmt.extend(0x11u16.to_le_bytes());
    fmt.extend(channels.to_le_bytes());
    fmt.extend(rate.to_le_bytes());
    fmt.extend((rate * u32::from(block_align) / 500).to_le_bytes());
    fmt.extend(block_align.to_le_bytes());
    fmt.extend(4u16.to_le_bytes());
    fmt.extend(2u16.to_le_bytes());
    fmt.extend(samples_per_block.to_le_bytes());
    let mut fact_chunk = b"fact".to_vec();
    fact_chunk.extend(4u32.to_le_bytes());
    fact_chunk.extend(fact.to_le_bytes());
    let riff_len = 4 + (8 + fmt.len()) + fact_chunk.len() + 8 + data.len();
    let mut out = b"RIFF".to_vec();
    out.extend((riff_len as u32).to_le_bytes());
    out.extend(b"WAVEfmt ");
    out.extend((fmt.len() as u32).to_le_bytes());
    out.extend(fmt);
    out.extend(fact_chunk);
    out.extend(b"data");
    out.extend((data.len() as u32).to_le_bytes());
    out.extend(data);
    out
}

#[test]
fn ima_adpcm_wav_decodes_with_the_native_decoder() {
    let (channels, frames, align) = (2usize, 1200usize, 512usize);
    let input = signal(channels, frames);
    let data = ima::encode(&input, channels, align).unwrap();
    let per = ima::samples_per_block(align, channels).unwrap();
    let file = wav(channels as u16, 22_050, align as u16, per as u16, frames as u32, &data);
    let direct = ima::decode(&data, channels, align).unwrap();
    assert!(direct.len() / channels > frames, "the coded final block is padded");

    let (info, buf) = decode(&file, None).unwrap();
    assert_eq!((info.container, info.codec, info.sample_format), (Container::Wav, CodecId::Adpcm, SampleFormat::Compressed));
    assert_eq!(buf.frames(), frames, "the fact chunk trims encoder padding");
    for ch in 0..channels {
        for (i, &got) in buf.channels[ch].iter().enumerate() {
            let want = f32::from(direct[i * channels + ch]) / 32768.0;
            assert_eq!(got, want, "channel {ch}, frame {i}");
        }
    }

    let mut dec = Decoder::from_bytes(&file, Some("wav"), &DecodeOptions::default()).unwrap();
    assert_eq!(dec.seek(700).unwrap(), 700);
    let mut streamed = vec![Vec::<f32>::new(); channels];
    while let Some(block) = dec.next_block().unwrap() {
        for (dst, src) in streamed.iter_mut().zip(&block.channels) {
            dst.extend(src);
        }
    }
    assert_eq!(streamed[0].len(), frames - 700);
    for ch in 0..channels {
        for (i, &got) in streamed[ch].iter().enumerate() {
            let want = f32::from(direct[(700 + i) * channels + ch]) / 32768.0;
            assert_eq!(got, want, "after seek: channel {ch}, frame {i}");
        }
    }
}
