# craft-asr

Shared speech recognition for the Craft apps: a streaming recognizer protocol, bounded
microphone audio, pinned Whisper and Parakeet model manifests with verification, a consent-gated
download loop, and whole-file transcription with word timings (`transcribe`). The icons,
live-caption layout, slide-show timing and transcript panels stay with the app.

```rust
use craft_asr::{AudioBuffer, FakeRecognizer, Recognizer, TARGET_RATE};

let mut recognizer = FakeRecognizer::scripted(&["Hello there"]);
recognizer.start()?;
let audio = AudioBuffer::new(vec![0.1; TARGET_RATE as usize], TARGET_RATE, 1);
recognizer.feed(&audio)?;
let partial = recognizer.poll();          // "Hello there", final == false
recognizer.feed(&audio)?;
let final_line = recognizer.poll();       // "Hello there", final == true
recognizer.finish()?;
# Ok::<(), craft_asr::AsrError>(())
```

- `Recognizer` is `start` / `feed` / `finish` / `poll` / `status`. `Segment` carries `start`,
  `end`, `text` and the `final` flag (written `r#final` in Rust, because `final` is a reserved
  keyword); a partial line is still changing, a final line replaces it. Segments keep at most 500
  characters' newest text and drop control characters and bidi overrides.
- `AudioBuffer` is interleaved `f32`; `validate` checks the caller's `Limits` and rejects a zero
  or oversized sample rate, a zero or oversized channel count and a partial frame. The default
  limits allow 57,600,000 samples (230,400,000 bytes) and an hour of audio; a caller that raises
  them gets what it asks for. `mono()` averages channels, `mono_16k()` resamples linearly to
  16 kHz. Non-finite samples become silence and every sample is clamped to `-1.0..=1.0`. The
  streaming resampler a recognizer uses keeps its own hard bound (`MAX_SAMPLES`) on the 16 kHz
  output it will produce, whatever `Limits` say.
- `ModelManifest` is data: id, name, repository, revision, SPDX licence, source URL and one entry
  per file with its byte size, SHA-256 and HTTPS URL. `validate` bounds every field; file names
  are one safe, portable (ASCII, no trailing period or space) path component, and URLs must be
  `https://` on `huggingface.co` / `hf.co`.
  `verify_file` checks the size first and the digest second. `whisper_tiny()` is
  `openai/whisper-tiny` at a pinned revision (with the three files streaming reads), and
  `parakeet_tdt_v3()` is `nvidia/parakeet-tdt-0.6b-v3` at a pinned revision.
- `Consent` is a three-state machine: `Pending` → `Accepted(manifest fingerprint)` or `Declined`.
  `permits` is true only for the exact manifest that was accepted — changing one digest, size,
  URL, revision or licence invalidates it. `download` refuses with `ConsentRequired` before it
  creates a directory or calls the transport.
- `download_with` writes each file to a hidden, per-call temporary file beside its final name,
  refuses a body past the manifest's size, verifies size and digest, then renames. A failure
  removes its own temporary file and writes no provenance sidecar; files that finished stay
  installed for a retry. One install owns a model directory at a time: an operating-system lock on
  a hidden file makes a concurrent call return `Busy` instead of letting two manifests interleave
  their files, and the kernel releases it if the holder dies, so no stale lock can block a retry.
  `Transport` is injectable, so tests never touch the network; the `download` feature adds an
  HTTPS-only `HttpTransport` with connect, read and body timeouts.

## Features

- Default: the protocol, audio bounds, manifest verification, consent and the download loop
  against a caller-supplied `Transport`, plus the deterministic `FakeRecognizer`. No network and
  no model runtime.
- `candle`: Whisper and Parakeet inference on the CPU through
  [candle](https://github.com/huggingface/candle) (`WhisperEngine`, `WhisperRecognizer`,
  `transcribe::whisper`, and `transcribe::parakeet`). Whisper follows Radford et al., *Robust
  Speech Recognition via Large-Scale Weak Supervision*
  ([arXiv:2212.04356](https://arxiv.org/abs/2212.04356)); Parakeet follows Rekesh et al. (2023)
  and Xu et al. (2023). Weights are never shipped. Capture devices and worker threads stay with
  the app. It needs only `candle-core` and `candle-nn`: see [One Whisper engine](#one-whisper-engine).
- `download`: the HTTPS transport for model files.

`transcribe` builds without `candle`; only `transcribe::whisper` and `transcribe::parakeet` need
it, and `transcribe::available()` says whether this build can transcribe. wasm builds use neither
feature.

## One Whisper engine

The streaming recognizer and whole-file transcription share one Whisper engine: the network in
`transcribe::whisper` (written against candle-core and candle-nn), its byte-level BPE token
decoder, and the log-mel front end in `transcribe::mel`.

- The network is ours rather than candle-transformers', because word timings read the
  decoder's cross-attention weights, and candle-transformers keeps its attention private.
- Whisper only turns tokens into text, so decoding `tokenizer.json`'s byte-level vocabulary is
  enough. craft-asr depends on neither `candle-transformers` nor `tokenizers`, so the
  Oniguruma C library that `tokenizers`' `onig` feature builds is gone. (candle-core 0.11.1
  still brings `tokenizers` on native targets, with its pure-Rust regex.)
- `WhisperEngine::load` reads each file once into a buffer bounded by its manifest size,
  verifies those bytes, and checks `config.json`'s dimensions before they size anything.
  `transcribe::whisper::Whisper::load` does the same. `WhisperEngine::load_manifest` loads any
  catalogue model the same way.
- Streaming decodes the last 30 seconds as text only, with the silence test on the start token's
  no-speech probability. Whole-file transcription moves through the recording window by window
  with timestamps, then aligns words.
- The front end follows OpenAI's recipe, with frames centred on their time. Before the two
  engines merged, the streaming engine used candle-transformers' `pcm_to_mel` (whisper.cpp's
  framing), which starts each frame at its time instead.

## Whole-file transcription

`craft_asr::transcribe` turns a whole recording into words with media-time bounds, for
transcript panels and text-based editing. It came from FilmCraft (see
[Origin and credits](#origin-and-credits)).

- `Transcriber` takes mono 16 kHz samples and returns a `Transcript`; `FixedTranscriber`
  returns a scripted one for tests and agents. Times are `craft_time::Tick`s, and one 16 kHz
  sample is exactly 15,876,000 ticks.
- `transcript`: the app-neutral `Transcript` (language, source, speakers, words), `Word` (text,
  start and end, optional speaker, confidence) and `Speaker`. `normalize` sorts words by time,
  drops empty ones, removes overlaps and keeps speaker indices in range; `check` reports the
  first word that breaks those rules (one that ends before it starts, overlaps the word before,
  or names a speaker with no label).
- `models`: the catalogue of speech models a transcriber can use (`whisper-tiny`, `whisper-base`,
  `whisper-small`, and `parakeet-tdt-0.6b-v3`, all multilingual), each file pinned to a revision
  with its size and SHA-256, and where each lives in a models folder. `ModelInfo::manifest` turns
  an entry into a `ModelManifest`, so the same consent and `download_with` path installs it.
  Whisper catalogue entries also list `generation_config.json`, which holds the alignment heads
  that word timings use.
- `whisper` (feature `candle`): Whisper inference on the CPU with timestamp decoding, language
  detection and word timings from cross-attention alignment (dynamic time warping).
- `parakeet` (feature `candle`): NVIDIA Parakeet TDT 0.6B v3 inference on the CPU, whose duration
  decoder emits per-token timings directly (suited to word-by-word captions).
- `mel`: the log-mel front end shared by Whisper (streaming and whole-file), Parakeet (filterbank),
  and diarization.
- `vad`: energy-based tightening of word bounds, which keeps pauses out of words.
- `diarize`: speaker labels from clustering per-chunk MFCC statistics. It is classical signal
  processing and needs no model.

`examples/transcribe.rs` (feature `candle`) transcribes raw mono 16 kHz `f32` files with an
installed model and reports the word error rate against a `.txt` reference beside each file.

## Model evidence

The `whisper_tiny` manifest records three files from
`openai/whisper-tiny@169d4a4341b33bc18d8881c4b69c2e104e1cc0af`:

| file | bytes | SHA-256 |
| --- | ---: | --- |
| `model.safetensors` | 151,061,672 | `7ebd0e69e78190ffe1438491fa05cc1f5c1aa3a4c4db3bc1723adbb551ea2395` |
| `config.json` | 1,983 | `ffdccec4f3211f4c63310f2b7098f309fe70f3952cedc5e4d11e43f5b2379b98` |
| `tokenizer.json` | 2,480,466 | `27fc476bfe7f17299480be2273fc0608e4d5a99aba2ab5dec5374b4482d1a566` |

The licence is Apache-2.0; the source page is <https://huggingface.co/openai/whisper-tiny>.
Whole-file transcription also needs `generation_config.json`, for word timings, so the catalogue's
`whisper-tiny` lists four files. One directory serves both: `download_with` skips the files that
already verify.

The `transcribe::models` catalogue pins these revisions:

| model | engine | revision | total bytes | licence |
| --- | --- | --- | ---: | --- |
| `whisper-tiny` | Whisper | `169d4a4341b33bc18d8881c4b69c2e104e1cc0af` | 153,547,868 | Apache-2.0 (MIT weights) |
| `whisper-base` | Whisper | `e37978b90ca9030d5170a5c07aadb050351a65bb` | 292,890,192 | Apache-2.0 (MIT weights) |
| `whisper-small` | Whisper | `973afd24965f72e36ca33b3055d56a652f456b4d` | 969,481,381 | Apache-2.0 (MIT weights) |
| `parakeet-tdt-0.6b-v3` | Parakeet | `541d1f99c6b0c3cd0b11a95167540bb8edefd82b` | 2,509,472,233 | CC-BY-4.0 |

The three Whisper models share one multilingual `tokenizer.json` and include `config.json`,
`generation_config.json`, `tokenizer.json`, and `model.safetensors`. OpenAI released the Whisper
code and weights under the MIT licence (<https://github.com/openai/whisper/blob/main/LICENSE>);
the safetensors conversions OpenAI publishes on Hugging Face are labelled Apache-2.0.

The `parakeet_tdt_v3` manifest records three files from
`nvidia/parakeet-tdt-0.6b-v3@541d1f99c6b0c3cd0b11a95167540bb8edefd82b` (CC-BY-4.0,
<https://huggingface.co/nvidia/parakeet-tdt-0.6b-v3>):

| file | bytes | SHA-256 |
| --- | ---: | --- |
| `config.json` | 1,153 | `e747b85e1bdfd300c8b8ac63bac8dd5221f8fe9bc275b48d06c735fcd6971b6e` |
| `tokenizer.json` | 1,159,960 | `bd321b096832a3f270bd3b2a88823957920f1a5c5ada71114a26ea729d0cbe91` |
| `model.safetensors` | 2,508,311,120 | `3a2026366188c8c68598edbbff92f8d11590a08e0ae2e6775544e7b07d6a5e11` |

## Known limitations of Parakeet

- **Memory:** about 4 GB while transcribing (3.8 GB peak measured; weights are streamed
  tensor-by-tensor in a single verified pass). It runs on the CPU only; there is no GPU path.
- **Accuracy is measured only on synthesized English speech** (5.5 % WER over 799 words). Recorded
  dialogue, accents, noise and the other 24 languages are untested.
- **Numbers come out as digits** ("nine thirty" → "9 30"), which counts against it in WER and may
  not match a script.
- **Language:** the model does not report what it heard. `guess_language` recognises common words
  of only 10 of the 25 languages (en, es, fr, de, it, pt, nl, ru, pl, uk) and labels anything else
  `en`. `Options.language` only sets `Transcript.language`; it does not steer recognition.
- **Long clips** (over 120 s) are cut into chunks of at most 90 s at the quietest point of each
  chunk's last 30 s, and the prediction network starts afresh at every cut, so speech with no
  pause near a cut can lose or misread the word at the cut.
- **Same-frame words:** the decoder can emit two words on one 80 ms frame; the later word then
  starts halfway through its own span, so such word times are approximate.

## Limits

No function panics on hostile input. An unusable audio *format* is an error — a zero or
too-high sample rate, a zero or too-many channel count, a partial frame, an over-long buffer —
and so are damaged manifests, unsafe names, wrong sizes and digests, and hostile `config.json`
dimensions. A non-finite *sample* is not an error: conversion sanitizes it (NaN becomes silence,
an infinity the nearest bound), so one bad sample cannot discard a block.
Model files are at most 4 GiB each and 64 per model. A streaming transcript keeps at most the
configured number of segments (`Limits::max_segments`, 100,000 by default). A whole-file
`Transcript` has no word cap of its own: decoding stops at 224 tokens per 30-second window,
so its size follows the length of the audio the caller passes in. It labels at most 1,024
speakers,
and speaker clustering keeps a single speaker when a recording splits into more than 256
chunks (stretches of speech between pauses), because its work grows with the cube of that count.

## Origin and credits

The streaming recognizer (`Recognizer`, `WhisperRecognizer`, `WhisperEngine`, the bounded audio,
the manifest, consent and download) came from DeckCraft's live subtitles, by alosslessdev
(storytold/craft-libs#3229). Its verified loading, streaming loop and silence test run unchanged
on the shared engine.

`transcribe` moved here from FilmCraft's `crates/speech` (`filmcraft-speech`) at
storytold/filmcraft@8a88f547, with its history. Its authors there were Brandon Thomas, Earl Co,
Dylan M. Taylor, tdog37, aiongg, MarekSpodBiedry, Manuel Camacho and .CooCoo.

It was implemented from the published description of the model: A. Radford et al., *Robust
Speech Recognition via Large-Scale Weak Supervision* (OpenAI, 2022), the model cards and
configuration files published with the weights (`config.json`, `generation_config.json`,
`tokenizer.json`), and the candle tensor library's public API.

Parakeet is implemented from D. Rekesh et al., *Fast Conformer with Linearly Scalable Attention
for Efficient Speech Recognition* (2023), H. Xu et al., *Efficient Sequence Transduction by
Jointly Predicting Tokens and Durations* (2023), Z. Dai et al., *Transformer-XL* (2019,
relative-position attention), and the configuration files and tensor names published with the
weights (`nvidia/parakeet-tdt-0.6b-v3`: `config.json`, `processor_config.json`, `tokenizer.json`,
CC-BY-4.0).
