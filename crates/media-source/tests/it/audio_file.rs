//! The streaming audio-file source against `craft_audio::decode` of the same file, read whole.
//! Every fixture is made here with craft-audio's own encoders from a generated signal.

use std::f32::consts::TAU;
use std::io;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};

use craft_audio::aac::{Encoder as AacEncoder, EncoderConfig};
use craft_audio::mpa::encoder::{Config as Mp2Config, Encoder as Mp2Encoder};
use craft_audio::{AudioBuffer, BitDepth, EncodeFormat, EncodeOptions, OggVorbisOptions, encode, encode_ogg_vorbis};
use craft_media::ByteSource;
use craft_media_source::audio_file::{AudioFileSource, reader_opener};
use craft_media_source::{HEAD_LEN, MediaKind, MediaSource, SharedBytes, SharedSource, open_reader};
use craft_time::Tick;

/// Two tones and a little noise, different in each channel.
fn signal(rate: u32, channels: usize, frames: usize) -> AudioBuffer {
    let mut state = 0x2545_F491_4F6C_DD1Du64;
    let channels = (0..channels)
        .map(|c| {
            (0..frames)
                .map(|i| {
                    state ^= state << 13;
                    state ^= state >> 7;
                    state ^= state << 17;
                    let noise = (state >> 40) as f32 / (1u64 << 24) as f32 - 0.5;
                    let t = i as f32 / rate as f32;
                    0.4 * (t * 440.0 * (c + 1) as f32 * TAU).sin() + 0.2 * (t * 3_100.0 * TAU).sin() + 0.05 * noise
                })
                .collect()
        })
        .collect();
    AudioBuffer { sample_rate: rate, channels }
}

fn adts(rate: u32, channels: usize, frames: usize) -> Vec<u8> {
    let buf = signal(rate, channels, frames);
    let mut enc = AacEncoder::new(EncoderConfig::cbr(rate, channels, 32_000 * channels as u32).with_adts(true)).unwrap();
    let planar: Vec<&[f32]> = buf.channels.iter().map(Vec::as_slice).collect();
    let mut units = enc.encode(&planar);
    units.extend(enc.flush());
    units.concat()
}

fn mp2(rate: u32, channels: usize, frames: usize, kbps: u32) -> Vec<u8> {
    let buf = signal(rate, channels, frames);
    let mut enc = Mp2Encoder::new(Mp2Config::cbr(rate, channels, kbps)).unwrap();
    let planar: Vec<&[f32]> = buf.channels.iter().map(Vec::as_slice).collect();
    [enc.encode(&planar), enc.flush()].concat()
}

fn coded(format: EncodeFormat, rate: u32, channels: usize, frames: usize) -> Vec<u8> {
    encode(&signal(rate, channels, frames), &EncodeOptions::new(format)).unwrap()
}

fn pcm(format: EncodeFormat, depth: BitDepth, rate: u32, channels: usize, frames: usize) -> Vec<u8> {
    encode(&signal(rate, channels, frames), &EncodeOptions::new(format).with_bit_depth(depth)).unwrap()
}

struct Fixture {
    name: &'static str,
    bytes: Vec<u8>,
    /// A seek lands on the same samples as a decode from the start (not Opus or Vorbis).
    exact_seek: bool,
}

/// About half a second of each format, made once for every test: the encoders take most of a
/// second for all of them in a debug build.
fn fixtures() -> &'static [Fixture] {
    static FIXTURES: OnceLock<Vec<Fixture>> = OnceLock::new();
    FIXTURES.get_or_init(|| {
        let ogg = encode_ogg_vorbis(&signal(44_100, 1, 22_050), &OggVorbisOptions::new(2.0)).unwrap();
        vec![
            Fixture { name: "tone.wav", bytes: pcm(EncodeFormat::Wav, BitDepth::Int16, 44_100, 2, 33_075), exact_seek: true },
            Fixture { name: "tone.aiff", bytes: pcm(EncodeFormat::Aiff, BitDepth::Int24, 48_000, 1, 24_000), exact_seek: true },
            // No Xing frame: the length is counted when the file is opened.
            Fixture { name: "tone.mp3", bytes: coded(EncodeFormat::Mp3, 48_000, 2, 24_000), exact_seek: true },
            Fixture { name: "tone.mp2", bytes: mp2(48_000, 2, 24_000, 192), exact_seek: true },
            Fixture { name: "tone.aac", bytes: adts(48_000, 2, 24_000), exact_seek: true },
            Fixture { name: "tone.ac3", bytes: coded(EncodeFormat::Ac3, 48_000, 2, 24_000), exact_seek: true },
            // Read whole by craft-audio (symphonia).
            Fixture { name: "tone.flac", bytes: pcm(EncodeFormat::Flac, BitDepth::Int24, 44_100, 2, 22_050), exact_seek: true },
            Fixture { name: "tone.ogg", bytes: ogg, exact_seek: false },
        ]
    })
}

fn fixture(name: &str) -> &'static Fixture {
    fixtures().iter().find(|f| f.name == name).unwrap()
}

/// The source the registry opens for `f`, through `reader_opener`.
fn open(f: &Fixture) -> SharedSource {
    let reader: SharedBytes = Arc::new(f.bytes.clone());
    open_reader(f.name, reader, &[reader_opener], &[]).unwrap()
}

/// The decoded file whole, as `craft_audio::decode` gives it, and its rate.
fn whole(f: &Fixture) -> (u32, Vec<Vec<f32>>) {
    let ext = f.name.rsplit('.').next();
    let (info, buf) = craft_audio::decode(&f.bytes, ext).unwrap();
    (info.sample_rate, buf.channels)
}

/// `frames` frames of `whole` from `start` (negative: before the file), silence outside it.
fn window(whole: &[Vec<f32>], start: i64, frames: usize) -> Vec<Vec<f32>> {
    whole
        .iter()
        .map(|c| (0..frames as i64).map(|i| usize::try_from(start + i).ok().and_then(|j| c.get(j)).copied().unwrap_or(0.0)).collect())
        .collect()
}

/// Frames `start .. start + frames` at `rate`, read in requests of `sizes` in turn.
fn read_in(source: &dyn MediaSource, start: i64, frames: usize, rate: u32, sizes: &[usize]) -> Vec<Vec<f32>> {
    let channels = source.info().audio().unwrap().channels as usize;
    let mut out = vec![Vec::new(); channels];
    let mut at = 0;
    for &size in sizes.iter().cycle() {
        if at >= frames {
            break;
        }
        let n = size.min(frames - at);
        let block = source.audio(start + at as i64, n, rate).unwrap();
        assert_eq!((block.sample_rate, block.channels.len(), block.frames()), (rate, channels, n));
        for (o, c) in out.iter_mut().zip(block.channels) {
            o.extend(c);
        }
        at += n;
    }
    out
}

fn bits(channels: &[Vec<f32>]) -> Vec<Vec<u32>> {
    channels.iter().map(|c| c.iter().map(|s| s.to_bits()).collect()).collect()
}

/// A deterministic generator for read positions.
struct Lcg(u64);

impl Lcg {
    fn below(&mut self, n: u64) -> u64 {
        self.0 = self.0.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        (self.0 >> 33) % n.max(1)
    }
}

#[test]
fn reads_in_small_requests_give_the_whole_file_decode_bit_for_bit() {
    for f in fixtures() {
        let (rate, whole) = whole(f);
        let frames = whole[0].len();
        let source = open(f);
        let info = source.info();
        let stream = info.audio().unwrap();
        assert_eq!(info.kind, MediaKind::AudioOnly, "{}", f.name);
        assert_eq!(info.duration, Tick::from_units(frames as i64, i64::from(rate)), "{}", f.name);
        assert_eq!((stream.sample_rate, stream.channels as usize), (rate, whole.len()), "{}", f.name);
        // From before the start to past the end, in requests of every size from 1 frame up.
        let got = read_in(&*source, -300, frames + 600, rate, &[1, 7, 333, 4097, 1000, 64]);
        assert!(bits(&got) == bits(&window(&whole, -300, frames + 600)), "{}", f.name);
    }
}

#[test]
fn reads_in_any_order_give_the_samples_of_a_read_from_the_start() {
    for f in fixtures().iter().filter(|f| f.exact_seek) {
        let (rate, whole) = whole(f);
        let frames = whole[0].len() as u64;
        let source = open(f);
        let mut rng = Lcg(7);
        for _ in 0..40 {
            let start = rng.below(frames + 4000) as i64 - 2000;
            let n = 1 + rng.below(6000) as usize;
            let got = source.audio(start, n, rate).unwrap();
            assert!(bits(&got.channels) == bits(&window(&whole, start, n)), "{}: {n} frames from {start}", f.name);
        }
    }
}

#[test]
fn readers_on_several_threads_each_get_the_files_samples() {
    for name in ["tone.wav", "tone.mp3", "tone.aac"] {
        let f = fixture(name);
        let (rate, whole) = whole(f);
        let frames = whole[0].len();
        let source = open(f);
        // More readers than the source keeps decoders, each from its own place.
        let readers: [(usize, &[usize]); 5] =
            [(0, &[64, 1000]), (frames / 2, &[7, 333]), (frames / 3, &[4097, 2]), (100, &[128]), (frames - 900, &[50, 1500])];
        std::thread::scope(|s| {
            for (start, sizes) in readers {
                let (source, whole) = (&source, &whole);
                s.spawn(move || {
                    let n = frames - start + 100;
                    let got = read_in(&**source, start as i64, n, rate, sizes);
                    assert!(bits(&got) == bits(&window(whole, start as i64, n)), "{name}: a reader from {start}");
                });
            }
        });
    }
}

/// A file read in place that counts the bytes read from it and notes the largest single read.
struct Counted {
    bytes: Vec<u8>,
    read: AtomicU64,
    largest: AtomicU64,
}

impl Counted {
    fn new(bytes: Vec<u8>) -> Arc<Counted> {
        Arc::new(Counted { bytes, read: AtomicU64::new(0), largest: AtomicU64::new(0) })
    }

    fn read(&self) -> u64 {
        self.read.load(Ordering::SeqCst)
    }
}

impl ByteSource for Counted {
    fn len(&self) -> u64 {
        self.bytes.len() as u64
    }

    fn read_at(&self, offset: u64, buf: &mut [u8]) -> io::Result<()> {
        self.read.fetch_add(buf.len() as u64, Ordering::SeqCst);
        self.largest.fetch_max(buf.len() as u64, Ordering::SeqCst);
        self.bytes.read_at(offset, buf)
    }
}

/// Ten seconds of 48 kHz 16-bit stereo: 1.9 MB.
fn long_wav() -> Vec<u8> {
    pcm(EncodeFormat::Wav, BitDepth::Int16, 48_000, 2, 480_000)
}

#[test]
fn a_long_file_is_read_only_where_it_is_asked_for() {
    let file = Counted::new(long_wav());
    let size = file.len();
    let reader: SharedBytes = file.clone();
    let source = open_reader("long.wav", reader, &[reader_opener], &[]).unwrap();
    assert!(file.read() < size / 4, "opening read {} of {size} bytes", file.read());
    // Far from the first decoder: another one opens, which reads the file's head again.
    let before = file.read();
    source.audio(240_000, 1000, 48_000).unwrap();
    assert!(file.read() - before < size / 8, "a 1000-frame read read {} bytes", file.read() - before);
    assert!(file.largest.load(Ordering::SeqCst) <= HEAD_LEN as u64, "no read of the whole file");
}

#[test]
fn readers_that_take_turns_each_continue_without_seeking() {
    let file = Counted::new(long_wav());
    let reader: SharedBytes = file.clone();
    let source = AudioFileSource::open("long.wav", reader).unwrap();
    let before = file.read();
    let (mut a, mut b) = (0i64, 240_000i64);
    for _ in 0..400 {
        source.audio(a, 256, 48_000).unwrap();
        source.audio(b, 256, 48_000).unwrap();
        a += 256;
        b += 256;
    }
    // Each reader's frames are read from the file about once; a seek at every read would read a
    // whole packet of the file for each request of 256 frames.
    let asked = 2 * 400 * 256 * 4;
    assert!(file.read() - before < 2 * asked, "{} bytes read for {asked} bytes of audio", file.read() - before);
}

#[test]
fn a_file_its_decoder_reads_whole_is_read_once() {
    // FLAC goes through symphonia, which reads the whole file into memory for each decoder.
    let file = Counted::new(pcm(EncodeFormat::Flac, BitDepth::Int16, 48_000, 2, 72_000));
    assert!(file.len() > HEAD_LEN as u64);
    let reader: SharedBytes = file.clone();
    let source = AudioFileSource::open("long.flac", reader).unwrap();
    let opened = file.read();
    let (mut a, mut b) = (0i64, 36_000i64);
    for _ in 0..20 {
        source.audio(a, 512, 48_000).unwrap();
        source.audio(b, 512, 48_000).unwrap();
        a += 512;
        b += 512;
    }
    assert_eq!(file.read(), opened, "readers that take turns open no second copy of the file");
}

#[test]
fn reads_at_another_rate_are_the_same_however_the_span_is_cut() {
    // Rate conversion is the same over every decoder; PCM keeps the decoding quick.
    for name in ["tone.wav"] {
        let (file_rate, whole) = whole(fixture(name));
        let source = open(fixture(name));
        for rate in [48_000, 96_000, 32_000, 44_099, 22_050] {
            if rate == file_rate {
                continue;
            }
            let n = whole[0].len() * rate as usize / file_rate as usize + 50;
            let once = source.audio(-20, n, rate).unwrap();
            let pieces = read_in(&*source, -20, n, rate, &[1, 5, 129, 1000, 3]);
            assert!(bits(&once.channels) == bits(&pieces), "{name} at {rate} Hz, in pieces");
            // Backwards: a read that starts before what a decoder holds seeks.
            let mut backwards: Vec<Vec<f32>> = vec![vec![0.0; n]; once.channels.len()];
            for at in (0..n).step_by(777).rev() {
                let len = 777.min(n - at);
                let block = source.audio(at as i64 - 20, len, rate).unwrap();
                for (o, c) in backwards.iter_mut().zip(block.channels) {
                    o[at..at + len].copy_from_slice(&c);
                }
            }
            assert!(bits(&once.channels) == bits(&backwards), "{name} at {rate} Hz, backwards");
        }
    }
}

#[test]
fn another_rate_keeps_the_files_timing() {
    let f = fixture("tone.wav");
    let (rate, whole) = whole(f);
    assert_eq!(rate, 44_100);
    let frames = whole[0].len();
    let source = open(f);
    // At twice the rate every other output frame is a file frame, with no delay.
    let doubled = source.audio(0, 2 * frames + 10, 88_200).unwrap();
    // At 48 kHz, output frame 160 m is file frame 147 m.
    let at48 = source.audio(0, frames * 160 / 147 + 10, 48_000).unwrap();
    for (c, file) in whole.iter().enumerate() {
        for (k, s) in file.iter().enumerate() {
            assert_eq!(doubled.channels[c][2 * k].to_bits(), s.to_bits(), "channel {c}, file frame {k} at 88.2 kHz");
        }
        for m in 0..frames / 147 {
            assert_eq!(at48.channels[c][160 * m].to_bits(), file[147 * m].to_bits(), "channel {c}, file frame {} at 48 kHz", 147 * m);
        }
    }
    // Output frames before the start and from the end of the file on are silent.
    let end = (frames * 48_000).div_ceil(44_100);
    assert!(source.audio(-10, 10, 48_000).unwrap().channels.iter().flatten().all(|&s| s == 0.0));
    assert!(at48.channels.iter().all(|c| c[end..].iter().all(|&s| s == 0.0)));
    assert!(at48.channels.iter().any(|c| c[end - 1] != 0.0), "the last output frame inside the file is audio");
}

/// The first page of an Ogg stream whose first packet starts with `id`.
fn ogg_first_page(id: &[u8]) -> Vec<u8> {
    let mut page = b"OggS\x00\x02".to_vec();
    page.extend([0; 20]);
    page.push(1);
    page.push(42);
    page.extend(id);
    page.resize(27 + 1 + 42, 0);
    page
}

#[test]
fn the_opener_goes_by_the_first_bytes_and_leaves_other_files_to_other_openers() {
    let try_open = |name: &str, bytes: &[u8]| {
        let reader: SharedBytes = Arc::new(bytes.to_vec());
        reader_opener(name, &bytes[..bytes.len().min(HEAD_LEN)], &reader)
    };
    let wav = &fixture("tone.wav").bytes;
    // The bytes decide over the name.
    for name in ["take.bin", "take.mp3", "take"] {
        let source = try_open(name, wav).unwrap().unwrap();
        assert_eq!(source.info().container, "WAV", "{name}");
    }
    // A raw stream with no tag is found by its frames, whatever its name.
    assert!(matches!(try_open("tone.bin", &fixture("tone.aac").bytes), Some(Ok(_))));
    // A file that says it is a WAV but is damaged is an error, not another opener's.
    assert!(matches!(try_open("cut.wav", &wav[..12]), Some(Err(_))));
    // Not standalone audio: containers with video, data with an audio name, a frame sync followed
    // by nothing that decodes.
    let mp4 = [&[0, 0, 0, 0x18][..], b"ftypisom", &[0; 12]].concat();
    let mkv = [&[0x1A, 0x45, 0xDF, 0xA3][..], &[0; 60]].concat();
    let theora = [ogg_first_page(b"\x80theora"), ogg_first_page(b"\x01vorbis")].concat();
    let text = b"not audio at all ".repeat(100);
    let sync = [&[0x0B, 0x77][..], &[0; 400]].concat();
    for (name, bytes) in
        [("clip.m4a", &mp4[..]), ("clip.mka", &mkv[..]), ("clip.ogg", &theora[..]), ("notes.mp3", &text[..]), ("sync.ac3", &sync[..])]
    {
        assert!(try_open(name, bytes).is_none(), "{name}");
    }
}

#[test]
fn damaged_audio_files_are_errors_not_panics() {
    // Small seeds: the sweep runs every truncation of each.
    let ogg = encode_ogg_vorbis(&signal(8_000, 1, 800), &OggVorbisOptions::new(-1.0)).unwrap();
    let seeds = [
        ("seed.wav", pcm(EncodeFormat::Wav, BitDepth::Int16, 8_000, 2, 300)),
        ("seed.mp3", coded(EncodeFormat::Mp3, 16_000, 1, 1_600)),
        ("seed.aac", adts(8_000, 1, 2_500)),
        ("seed.ac3", coded(EncodeFormat::Ac3, 32_000, 1, 3_000)),
        ("seed.flac", pcm(EncodeFormat::Flac, BitDepth::Int16, 8_000, 1, 600)),
        ("seed.ogg", ogg),
    ];
    for (name, seed) in seeds {
        craft_media_testkit::hostile::hammer(&format!("audio file {name}"), &seed, 300, move |bytes| {
            let reader: SharedBytes = Arc::new(bytes.to_vec());
            let Some(Ok(source)) = reader_opener(name, &bytes[..bytes.len().min(HEAD_LEN)], &reader) else { return };
            let rate = source.info().audio().map_or(48_000, |a| a.sample_rate);
            for (start, frames) in [(0, 700), (-50, 100), (5_000, 300), (100, 1)] {
                let _ = source.audio(start, frames, rate);
                let _ = source.audio(start, frames, 44_100);
            }
            let _ = source.audio_stream(1, 0, 10, rate);
        });
    }
}
