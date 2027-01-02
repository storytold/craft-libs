# craft-media

Media containers and bit-level I/O for the Craft apps: an MSB-first bit reader and writer,
clean-room ISO BMFF (MP4), QuickTime (MOV), Matroska (MKV, WebM), MXF and AVI demuxers and muxers,
an MPEG-2 Systems (transport and program stream) demuxer and muxers, and Ogg and
Sierra VMD demuxers, written from the public specifications. No `unsafe`, no panics on malformed
input, builds for `wasm32-unknown-unknown`. Dependencies: `thiserror` (for `isobmff`), `jiff`
(for `mxf`), `serde` (optional), and `libc` on Unix (for `FileReader`).

Codecs are in separate crates that depend on this one: [`craft-audio`](../audio/README.md) for
audio; `craft-video` for video. What both need lives here: the containers, the
bit I/O, one `ByteSource` trait, and the [shared identifiers](#containers-codecs-and-codec-parameters)
that codec crates use to describe a file and configure a decoder.

## Features

| Feature | Module | Enables |
|---|---|---|
| `bitstream` | `craft_media::bitstream` | none |
| `isobmff` | `craft_media::isobmff` | `bitstream`, `thiserror` |
| `matroska` | `craft_media::matroska` | none |
| `ogg` | `craft_media::ogg` | none |
| `avi` | `craft_media::avi` | none |
| `bink` | `craft_media::bink` | none |
| `mxf` | `craft_media::mxf` | `jiff` |
| `mpegts` | `craft_media::mpegts` | none |
| `vmd` | `craft_media::vmd` | none |
| (none) | `Container`, `CodecId`, `CodecParams`, `PcmFormat`, `xiph_lace`, `ByteSource`, `ReadSeekSource`, `craft_media::interleave`, `craft_media::timing`, `craft_media::dolby_vision` | none |
| `serde` | `Serialize`/`Deserialize` on `Container`, `CodecId`, `CodecParams`, `PcmFormat` and `DolbyVisionSummary` | `serde` |

`default = ["isobmff"]`, so `bitstream` and `isobmff` build. `matroska` is opt-in: it is about as
much code as `isobmff`, and most users of MP4/MOV (LightCraft, FigCraft, SoundCraft, EffectCraft)
do not read Matroska. `ogg`, `avi`, `bink`, `mxf`, `mpegts` and `vmd` are opt-in as well. The features are independent.

```toml
craft-media = { git = "https://github.com/storytold/craft-libs", rev = "<commit>", features = ["matroska"] }
```

A crate that needs only bit I/O (a codec) uses:

```toml
craft-media = { git = "https://github.com/storytold/craft-libs", rev = "<commit>", default-features = false, features = ["bitstream"] }
```

## Boundaries

- In scope: bit-level reading and writing, and container demuxing and muxing (boxes, sample
  tables, sample entries and codec configuration records) for audio and video tracks.
- Out of scope: codecs. Audio codecs are in `craft-audio`; video codecs (H.264, HEVC, ProRes,
  DNx, VP8, VP9, AV1, MPEG-4 Part 2) are in `craft-video`.
- Anything both the audio and the video codec crates need belongs here, so the two never depend
  on each other.

## Origin and API

The code comes from FilmCraft's `filmcraft-bitstream`, `filmcraft-isobmff` and
`filmcraft-matroska` crates at
[storytold/filmcraft@6c3948a](https://github.com/storytold/filmcraft/commit/6c3948a36c80e4996d924766ba7157eec4fca85e).
Public items keep their names and signatures, so FilmCraft can turn all three crates into
re-exports (`pub use craft_media::isobmff::*;`), except for the renames below. Our own names use
US spelling; names taken from a specification keep its spelling.

Renamed:

| FilmCraft | craft-media |
|---|---|
| `matroska::Colour` | `matroska::Color` |
| `matroska::VideoInfo::colour` | `matroska::VideoInfo::color` |
| `matroska::VideoInfo::colour_space` | `matroska::VideoInfo::color_space` |

The element IDs `element_ids::COLOUR` and `COLOUR_SPACE` and the field
`isobmff::VpcConfig::colour_primaries` keep the spellings of the Matroska and VP9 specifications.

Output that differs on valid input:

- Matroska lacing applies only to tracks with a `DefaultDuration`, and a lace ends at a timestamp
  gap. Readers space the frames of a lace by `DefaultDuration`, so FilmCraft's laces moved frames
  that followed a gap.
- The sample budget covers the whole file, so a multi-track file with more than 2²⁶ samples in
  total fails with `TooLarge` (ISO BMFF: all tracks and fragments; Matroska: all tracks, and at
  most 2¹⁶ TrackEntries). FilmCraft capped ISO BMFF per track and Matroska not at all.
- MOV and MP4 PCM chunks end at 1 MiB, as ffmpeg writes them; FilmCraft wrote
  each contiguous run of one track as one chunk. The reader splits a PCM chunk above 16 MiB into
  samples of at most 16 MiB; FilmCraft made it one sample, cut at 4 GiB.
- MOV PCM at 65,536 Hz and above, and unsigned 16-bit PCM, is written as `lpcm` (sound
  description v2), and signed 8-bit PCM as `twos`. FilmCraft wrote 0 Hz for the former and
  labeled the signedness wrongly for the latter two. `raw ` under a sound handler reads as PCM.
- Dolby Vision entries (`dvh1`, `dvhe`, `dva1`, `dvav`, `dav1`) read their base layer's codec
  configuration, where FilmCraft read `CodecConfig::Unknown`, and a `dvcC`, `dvvC` or `dvwC` box
  is read into the new `VideoParams::dolby_vision` and written back (see
  [Dolby Vision](#dolby-vision)).
- Matroska `BlockDuration` is rounded to the nearest tick; FilmCraft truncated it.
- A Matroska `TimestampScale` above 2³² is ignored, like a zero scale.
- `matroska::MkvWriter` writes `MuxingApp` = `craft-media`, and `MuxOptions::default()` has
  `writing_app` = `craft-media` (FilmCraft: `filmcraft-matroska` and `filmcraft`). Apps set
  `writing_app` to their own name.

Other differences:

- `bitstream::BitReader::read_ue_plus` (from DeckCraft's copy) is new.
- `isobmff::boxes` is new: FilmCraft's private box iterator and byte reader, made public (see
  [Box reader](#box-reader)).
- `BitReader::peek`, `BitReader::read_bits` and `BitWriter::write_bits` accept widths above 32
  without a debug assertion: `peek` and `read_bits` return the low 32 bits of the field (use
  `read_bits_u64` for wide fields), and `write_bits` writes leading zero bits, at most 64 bits in
  all.
- `bitstream::length_prefixed_nals` returns the new `BitError::InvalidNalLengthSize` for a
  `length_size` outside 1 to 4 (as FilmCraft does since filmcraft#2953) and cannot overflow on a
  hostile length prefix.
- `isobmff::PcmConfig::bytes_per_frame` saturates at `u32::MAX` for a hostile channel count.
- `matroska`: a cluster timestamp above `i64::MAX` saturates at `i64::MAX` (FilmCraft wraps it to
  a negative value), and adding a block's relative timestamp saturates instead of overflowing (a
  debug-build panic in FilmCraft).
- `matroska::Error::TooLarge` is new: indexing a file past the limits above returns it.
- `matroska::MuxOptions::max_lace_frames` is clamped to 1 to 256; FilmCraft wrote a corrupt
  frame count above 256.
- `isobmff::Mp4Writer::set_sample_entry` returns an error when the new entry changes the codec,
  the media type or the PCM frame size, and `Error::NoSuchTrack` for a bad index. FilmCraft
  accepted any entry.
- `isobmff::Mp4Writer::write_sample` returns an error when a track would pass 2³² − 1 samples
  (PCM: frames), the most `stsz` can count; FilmCraft clamped the count.
- `isobmff::ByteSource`, `matroska::ByteSource` and `ogg::ByteSource` are one trait,
  `craft_media::ByteSource` (with `ReadSeekSource`, which was Matroska's). A type FilmCraft
  implements both traits for keeps one of its two impls.
- `isobmff::Track`, `matroska::Track`, `ogg::Stream`, `avi::Stream`, `mxf::EssenceTrack` and `mpegts::Stream` have `codec_params()`, all returning a
  `CodecParams` (`CodecId::Unknown` for a codec without an identifier). The MP4 one describes
  the first sample's sample description; `codec_params_for(description_index)` gives any other,
  and `has_mixed_descriptions()` says whether the samples use more than one. `decoded_entry()`
  is the sample description `codec_params()` describes: describe the decoded stream (its size,
  colour, Dolby Vision configuration) from it, while `video()` and `codec()` read the first entry.
  A track whose samples use more than one description needs the entry per sample:
  `decoded_entry()` describes only the samples that name it, and another sample's is the entry
  its `description_index` names in `entries`.
  `isobmff::CodecConfig` has `codec_id()` and `extradata()`, and `OpusConfig::opus_head()`.
- `ogg::Codec` and `ogg::Error`, and the `ogg` structs, are `#[non_exhaustive]`.

## `bitstream`

- `BitReader`: MSB-first reader with Exp-Golomb (`ue(v)`, `se(v)`, `te(v)`), as used by
  H.264/HEVC/AV1 headers.
- `BitWriter`: the matching writer, for encoders and header rewriting.
- `unescape_rbsp` / `escape_rbsp`: remove or insert H.264/HEVC emulation-prevention bytes.
- `annexb_nals` / `length_prefixed_nals`: split Annex-B byte streams and AVCC/HVCC samples into
  NAL units.
- `crc32`: CRC-32 (IEEE), as used by Matroska and PNG.

## `isobmff`

### Demuxing

```rust
use craft_media::isobmff::{open, TrackKind};

let file = std::fs::File::open("clip.mov")?;
let mp4 = open(&file)?;                        // any ByteSource: &[u8], Vec<u8>, Arc<[u8]>, File, ...
let v = mp4.track_of_kind(TrackKind::Video).unwrap();
let track = &mp4.tracks[v];
let i = track.sample_at_presentation_time(1000).unwrap();   // track timescale, edit-adjusted
let key = track.sync_sample_before(i);          // decode from here
let bytes = mp4.read_sample(&file, v, key)?;    // raw sample (AVCC/HVCC length-prefixed NALs, ...)
```

- `ByteSource` (`len`, `read_at(offset, buf)`) is the input abstraction. Implementations exist for `[u8]`,
  `Vec<u8>`, `&T`, `Arc<T>`, `Box<T>`, and `std::fs::File` on non-wasm targets.
- `open` reads only top-level box headers, `ftyp`, `moov` and every `moof`. It never reads `mdat`.
  The one exception is the first sample of a `tmcd` track, which it reads (4 bytes) to get the timecode
  start frame.
- `Mp4File`: brands, `is_quicktime`, movie `timescale`/`duration`, `tracks`, `metadata`, `fragmented`,
  `fragment_count`, `chpl_chapters` (Nero `udta/chpl`). `read_chapters(src)` returns the chapter list:
  the QuickTime chapter track (`tref/chap`) when there is one, else `chpl`. `read_creation_time(src)`
  returns the movie's creation time (`mvhd`) in seconds since 1904, as stored; `None` for 0.
  `read_track_creation_time(src, track_id)` returns that of the track with this `id` (`mdhd`, else `tkhd`).
- `Track`: `id`, `kind` (Video/Audio/Timecode/Subtitle/Other), `handler`, `timescale`, `duration`,
  `language`, `tkhd` fields (size, matrix, volume, enabled), `entries: Vec<SampleEntry>`, `samples`,
  `edits`, `edit_offset`, `references` (`tref`), `sdtp`, `sample_groups` (`sbgp`+`sgpd`, raw), `pcm_chunked`.
  Helpers: `codec()`, `video()`, `audio()`, `presentation_pts(i)`, `sample_at_pts(pts)`,
  `sample_at_presentation_time(t)`, `sync_sample_before(i)`, `sync_samples()`.
- `Sample`: `offset`, `size`, `dts`, `pts` (dts + ctts), `duration`, `is_sync` (all samples are sync when
  `stss` is absent), `description_index`. All times are raw media time in the track timescale.
- **Edit lists:** `edits` holds the `elst` entries unchanged. `edit_offset` is
  `leading empty edits (rescaled to media timescale) − first non-empty edit's media_time`, so
  `presentation time = pts + edit_offset`. This matches ffprobe's timestamps for the common cases
  (B-frame delay, AAC priming, empty-edit offsets). Multi-segment edits, dwells and rate changes are exposed
  raw for the caller to interpret.
- **Uncompressed PCM** (`lpcm`, `sowt`, `twos`, `in24`, `in32`, `fl32`, `fl64`, `raw `, `ipcm`, `fpcm`) is
  merged to one `Sample` per chunk (`pcm_chunked = true`), with `duration` in frames. This avoids one
  table entry per audio frame. A chunk above 16 MiB becomes several samples of at most 16 MiB.

#### Parsed boxes
`ftyp`, `moov/mvhd`, `trak/tkhd`, `edts/elst` (v0/v1), `tref`, `mdia/mdhd` (v0/v1, ISO and Mac language
codes), `hdlr` (ISO and Pascal names), `minf/stbl`: `stsd`, `stts`, `ctts` (v0/v1, read as signed), `stss`,
`stsc`, `stsz`/`stz2` (4/8/16-bit), `stco`/`co64`, `sdtp`, `sbgp`/`sgpd`, `udta/chpl`. Also `mvex/trex`, `moof/traf/tfhd/tfdt/trun`
(every `tfhd` base-offset mode and multiple `moof`s), and `udta` metadata (QuickTime `©xxx` atoms,
`meta/ilst`, and `meta/keys` (mdta)). `uuid`, `free`, `skip`, `wide`, `sidx` and `mfra` are skipped.
Boxes with 64-bit sizes and with size 0 (runs to the end of the file) are supported.

#### Sample entries → `CodecConfig`
| Format | Config |
|---|---|
| `avc1`/`avc3` + `avcC` | `Avc(AvcConfig)`: profile, level, length size, SPS/PPS, extension bytes |
| `hvc1`/`hev1` + `hvcC` | `Hevc(HevcConfig)`: all header fields plus NAL arrays (`vps()/sps()/pps()`) |
| `av01` + `av1C` | `Av1(Av1Config)` |
| `dvh1`/`dvhe` + `hvcC` (Dolby Vision) | `Hevc(HevcConfig)`, as `hvc1`/`hev1` |
| `dva1`/`dvav` + `avcC` (Dolby Vision) | `Avc(AvcConfig)`, as `avc1`/`avc3` |
| `dav1` + `av1C` (Dolby Vision) | `Av1(Av1Config)`, as `av01` |
| `vp09` + `vpcC` | `Vp9(VpcConfig)` |
| `apch apcn apcs apco ap4h ap4x` | `ProRes { fourcc }` |
| `jpeg mjpa mjpb` | `Jpeg { fourcc }` |
| `AVdn AVdh` | `Dnx { fourcc }` |
| `mp4a` + `esds` (in `wave` too) | `Aac(AacConfig)`: ASC bytes + decoded object type/rate/channels; `Mp3` for OTI 0x69/0x6B |
| `.mp3`/`.mp2` | `Mp3`: MPEG-1/2 audio of any layer (each frame header names it; `Track::codec_params()` reports `Mp1`, `Mp2` or `Mp3` from the first frame) |
| PCM fourccs | `Pcm(PcmConfig)`: bits, float, endianness (`enda`, lpcm flags, `pcmC`), channels, rate |
| `alac` | `Alac { cookie }` |
| `Opus` + `dOps` | `Opus(OpusConfig)` |
| `fLaC` + `dfLa` | `Flac(FlacConfig)` (STREAMINFO decoded) |
| `ac-3`/`ec-3` | `Ac3 { dac3 }` / `Eac3 { dec3 }` |
| `tmcd` | `Timecode(TimecodeConfig)`: flags (drop frame), timescale, frame duration, fps, start frame, reel name; `format_frame()` |
| anything else | `Unknown { fourcc, raw }` |

An encoder's parameter sets give the `avcC` and `hvcC` records directly:
`AvcConfig::from_parameter_sets(sps, pps, length_size)` and
`HevcConfig::from_parameter_sets(vps, sps, pps, length_size)` read the profile, level and the other
fields the record repeats from the SPS, including the High-profile chroma format and bit depths of
`avcC`, and mark each `hvcC` array complete. `AvcSps::parse` and `HevcSps::parse` return those SPS
fields, and `HevcSps::picture_size` is the picture size inside the conformance window. A NAL unit of
the wrong type, an empty one, one longer than 65,535 bytes or a length size other than 1, 2 or 4 is
an error.

`avc_sps_with_colour(sps, colour)` returns an H.264 SPS with a `ColourDescription` (H.273 code points and
the range) in its VUI, for encoders that write none. A description the SPS already has is replaced, and
the rest of the SPS is kept. A NAL unit of another type, an SPS that is cut short, has data after its last
field or uses a reserved `pic_order_cnt_type`, and one of the withdrawn profile 144 are errors.

Video entries also parse `colr` (`nclx`/`nclc`/ICC), `pasp`, `clap`, `fiel`, `gama` and `btrt` into
`VideoParams`, and QuickTime's `logs` box into `VideoParams::log_transfer_function`: the CoreMedia log
transfer-function identifier (`com.apple.rec2020.apple-log` for Apple Log), kept as text whatever
curve it names. It is non-empty UTF-8 without NUL of at most 255 bytes; anything else, or a second
`logs` box, reads as unknown, and the writer refuses an identifier the reader would not accept. Audio entries parse QuickTime sound description v0/v1/v2 into `AudioParams`.

#### Stereoscopic 3D (`st3d`)

A video entry's `st3d` box, from the
[Spherical Video V2 RFC](https://github.com/google/spatial-media/blob/8ddbd944c709291422b5a79bcb10539ce8145c22/docs/spherical-video-v2-rfc.md#stereoscopic-3d-video-box-st3d),
is read into `VideoParams::stereo_mode`: the `stereo_mode` byte as the file holds it. The RFC
defines 0 monoscopic, 1 top-bottom (left eye on top), 2 left-right (left eye on the left), 3
stereo-custom (the layout is described elsewhere, for example one mesh per eye) and 4 right-left
(right eye on the left), and reserves the other values; a reserved value is kept as read, and
what it means is not guessed. Matroska's `StereoMode` is `matroska::VideoInfo::stereo_mode`, in
[RFC 9559](https://www.rfc-editor.org/rfc/rfc9559)'s numbering; craft-media does not convert one
numbering into the other.

- The box is a version 0 FullBox. A box of another version is ignored, flags are not read, and
  bytes after `stereo_mode` are skipped, as ISO/IEC 14496-12 (4.2.2) asks of a reader.
- A box too short to hold `stereo_mode`, or a second `st3d` box in the entry (the RFC allows
  zero or one), reads as `None`, never as an error.
- The box is read wherever it is among the entry's children; the RFC's placement (after the
  codec configuration, before `clap` and `pasp`) is a rule for writers.
- The writer puts it back as a version 0, flags 0 FullBox after the codec configuration (and the
  Dolby Vision configuration), before the descriptive boxes, where ffmpeg writes it too, so a
  remux keeps the mark. The `SampleEntry` constructors leave it `None`; an encode that copies a
  demuxed entry's `VideoParams` and changes how the frame holds the views must change it too.

#### Dolby Vision

A Dolby Vision entry (`dvh1`, `dvhe`, `dva1`, `dvav`, `dav1`) is read as the entry it is derived
from, so its codec is the base layer's (HEVC, H.264 or AV1) and decoders treat it as that codec.
Its `format` keeps the Dolby Vision type, which a remux writes back.

Any video entry, Dolby Vision or not (an iPhone recording stores Dolby Vision 8.4 under `hvc1`),
also reads a `dvcC`, `dvvC` or `dvwC` box into `VideoParams::dolby_vision`, a `DolbyVisionConfig`:

- It keeps the box type and the record byte for byte, and the writer puts the same box back right
  after the codec configuration, before `colr` and the other descriptive boxes, where the iPhone
  recording has it. A record of 5 to 24 bytes is read. A shorter or longer one, or a second
  configuration box, reads as `None`.
- `version_major()`, `version_minor()`, `profile()`, `level()`, `rpu_present()`, `el_present()`,
  `bl_present()` and `bl_signal_compatibility_id()` decode the record's first five bytes. The
  bits after the compatibility ID are kept verbatim and not interpreted.
- `summary()` gives the same fields as a `craft_media::dolby_vision::DolbyVisionSummary`, which
  also says what the base layer shows as (see [Dolby Vision summary](#dolby-vision-summary)). The
  accessors above read through it, and `base_layer_compatible()` is the summary's: true when
  there is a base layer and its compatibility ID is HDR10 (1), SDR (2), HLG (4) or Ultra HD
  Blu-ray HDR (6). Profile 5 (ID 0) has no such base layer.
- `DolbyVisionConfig::new` builds a version 1.0 record for a new stream: 24 bytes, zero after the
  compatibility ID, in `dvcC` for profiles 0 to 7, `dvvC` for 8 to 10 and 20, and `dvwC` for 11
  to 19, as the sources below assign them. Profiles no document assigns (21 and up) go in `dvwC`.
  Entries built with the `SampleEntry` constructors have no Dolby Vision configuration. An encode
  that copies a demuxed entry's `VideoParams` must set `dolby_vision` to `None`, or it claims
  metadata the new stream does not carry.

Sources: the profiles and compatibility IDs are from Dolby's public *Dolby Vision Profiles and
Levels* (version 1.5, December 2024). The box and sample entry types, and the entry each Dolby
Vision type is derived from, are from the MP4 registration authority (mp4ra.org). Dolby's
current specification of Dolby Vision in ISO BMFF was not publicly readable, so the fields read are
the ones confirmed by real files: an iPhone recording's 24-byte `dvvC` (profile 8, level 4, RPU
and base layer present, compatibility ID 4) and the records ffmpeg writes. Which box carries
which profiles is from the Matroska codec registry, draft-ietf-cellar-codec-21 (October 2026)
§6.2.7 to §6.2.9, citing Dolby's *Dolby Vision Streams Within the ISO Base Media File Format*
(7 November 2023): `dvcC` for profiles 0 to 7, `dvvC` "for Dolby Vision profiles 8 to 10
inclusive and 20" (§6.2.8), and `dvwC` for 11 to 19. Dolby's earlier version 2.0 (December
2017), §3.1, puts every profile above 7 in `dvvC`. ffmpeg differs for profile 20: it puts
profiles 4, 5 and 7 in `dvcC`, 8, 9 and 10 in `dvvC` and 11 and 20 in `dvwC`. The reader takes
any of the three boxes for any profile, so ffmpeg's files read too. RPU parsing and enhancement layers are not supported.
Matroska keeps the same record in a block addition mapping, which the Matroska reader reads and the Matroska writer writes
(see [`matroska`](#matroska)).

#### Robustness
The parser does not panic on malformed input; every error comes back as an `Error`. Table counts are
checked against the bytes in their box before anything is allocated. A constant-size `stsz` count is
clamped to what fits in the file. `trun` counts are checked, and the whole file (all tracks and
fragments) is capped at 2²⁶ samples.
`moov`/`moof` are capped at 1 GiB. Compressed movie headers (`cmov`) are rejected with
`Error::Unsupported`.

A file cut short (a recording that stopped, a download that did not finish) opens when its `moov` is
whole: the scan of top-level boxes ends at the box, or the box header, that the file ends inside. Four
zero bytes after the last box are the QuickTime terminator, not a cut; any other trailer shorter than
a box header is the start of a header the file ends inside.
In a fragmented file, a `moof` the file ends inside is left out, since the media data its runs point to
follows it (`fragment_count` counts only the `moof`s read). When the cut falls in the media data of the
last `moof`, each track ends at the last of its samples in that `moof` whose bytes are in the file.
A run there with no per-sample fields (all its samples of the default size) lists only the samples
whose bytes are in the file, as a constant-size `stsz` count is clamped to what fits in the file; the
samples it leaves out keep their place, so the runs after them start where they would, and the file
counts as cut short, also when it ends right after that `moof`.
Each track of a fragmented file cut short lasts from the decode time of its first sample until the
last of the samples it holds stops being shown, and at least as long as their summed durations: with
B-frames, the cut can lose pictures shown before one it holds. The movie lasts as long as its longest
track. Both hold even where `mdhd` and `mvhd` declare more, as they may for the fragments the cut
lost. A whole fragmented file lasts as long as the summed durations of its samples, or as long as
`mdhd` and `mvhd` declare where that is longer; a file that ends exactly where a fragment's media data
ends cannot be told from a whole one and is read the same way. Samples listed in `moov` (all of a progressive file's) are kept as listed: `read_sample` of
one the cut lost fails with `Truncated`.

### Muxing

```rust
use craft_media::isobmff::*;
let mut w = Mp4Writer::new(std::io::Cursor::new(Vec::new()), WriterOptions::new(Brand::Mp4))?;
let v = w.add_track(TrackConfig::new(SampleEntry::avc(avcc, 1920, 1080), 90_000))?;
let mut acfg = TrackConfig::new(SampleEntry::aac(asc, 2, 48_000), 48_000);
acfg.media_start = Some(1024);                 // AAC encoder delay → edit list
let a = w.add_track(acfg)?;
w.write_sample(v, WriteSample { data: &au, duration: 3000, composition_offset: 6000, is_sync: true })?;
// ... interleave samples in decode order ...
let bytes = w.finish_faststart()?.into_inner(); // or finish() for moov-at-end
```

- `Mp4Writer<W: Write + Seek>` streams samples into a single `mdat`. `finish()` appends `moov`.
  `finish_faststart()` (needs `W: Read + Write + Seek`) moves the media data forward in place and writes
  `moov` before it. If `mdat` goes past 4 GiB the header becomes a large-size header, and chunk offsets
  switch to `co64` when needed.
- Brands: `Brand::Mp4` writes `isom` with `isom iso2 avc1 mp41 mp42`. `Brand::Mov` writes `qt  `, uses
  QuickTime `hdlr`/Pascal names, and sets `wide` as the placeholder box.
- Tables written: `stts`, `ctts` (v1 when an offset is negative), `stss` (omitted when every sample is
  sync), `stsc`, `stsz` (constant or table), `stco`/`co64`. Consecutive samples of one track share a chunk;
  a PCM chunk ends at 1 MiB.
- Sample entries come from `SampleEntry` (`avc`, `hevc`, `prores`, `jpeg`, `aac`, `pcm`, or any demuxed
  entry). Remuxing copies codec config, the Dolby Vision configuration, `st3d`, `colr`, `pasp`,
  `clap`, `fiel`, `gama` and `btrt`.
  PCM is written as `sowt`/`twos` (16-bit) or `raw ` (8-bit) or sound description v2 `lpcm` in MOV, and as
  `ipcm`/`fpcm` + `pcmC` in MP4. A PCM `write_sample` call can hold any whole number of frames, and the
  track timescale must equal the sample rate.
- Edit lists: set `TrackConfig::edits` explicitly, or use `media_start` to get a single edit.
- Audio pre-roll: `TrackConfig::roll_distance` puts every sample in a `roll` sample group (`sgpd` +
  `sbgp`). Set -1 for AAC with `media_start` at the priming: Apple's decoders apply that edit only
  when the track has the group.
- A file starts at the writer's position: chunk offsets count from there.
- Timecode: `add_timecode_track(video, TimecodeConfig, start_frame)` adds a `tmcd` track (with `gmhd`)
  and a `tref/tmcd` link from the video track.
- `set_creation_time` on either writer sets the creation and modification times in `mvhd` and every
  `tkhd` and `mdhd`; on `FragmentedWriter`, before the first fragment. They are 0, unknown, without it.
- `WriterOptions::metadata` writes `©xxx` text atoms to `udta`.
- `WriterOptions::chapters` (`Chapter { start, title }`, starts in the movie timescale) writes a chapter
  list in both forms players read: a QuickTime chapter track (a disabled `text` track with `gmhd`,
  one length-prefixed UTF-8 sample plus `encd` atom per chapter, referenced by `tref/chap` from the first
  video or audio track; Apple's QuickTime File Format Specification, 2016 edition, "Chapter lists"
  and "Text media") for Apple players, and a Nero `udta/chpl` list (version 1, 100 ns units; there is
  no official specification, this is the publicly documented layout) for VLC and ffprobe. Chapters are
  sorted, one per start time, cut to the movie duration, at most 255 (`MAX_CHAPTERS`) with titles of at
  most 255 bytes (`MAX_CHAPTER_TITLE_BYTES`, cut at a character boundary). A first chapter after the
  start is placed with an empty edit. The fragmented writer writes only `chpl`.
- `FragmentedWriter<W: Write>` writes fMP4. The init segment is `ftyp` + `moov` with `mvex/trex`. Each
  `flush_fragment()` then writes `moof` (`mfhd`, `traf` with default-base-is-moof `tfhd`, `tfdt` v1,
  `trun` with per-sample duration, size, flags and composition offset) followed by `mdat`.

### Box reader

`isobmff::boxes` gives direct access to the box format, for files and boxes the demuxer does not
model: CR3 `uuid` boxes, HEIF `meta` items, JPEG 2000 (JP2, JPX, JPM, MJ2) boxes.

```rust
use craft_media::isobmff::boxes::{BoxIter, Reader};

for b in BoxIter::new(&bytes) {
    let b = b?;
    if b.kind == b"uuid" && b.user_type == Some(CANON_UUID) {
        for c in BoxIter::within(&bytes, b.payload_range()) { /* CMT1..CMT4, THMB */ }
    }
}
```

- `BoxIter::new(data)` yields the sibling boxes in `data`; `BoxIter::within(data, range)` yields
  those in `data[range]` with offsets relative to `data`, so a walker keeps file offsets as it
  descends. Each `BoxRef` has `kind`, `user_type` (the 16-byte extended type of a `uuid` box),
  `offset`, `header_len`, `payload`, `payload_range()`, `range()` and `end()`.
- 64-bit `largesize` and size 0 (runs to the end of the range) are handled. A malformed header or a
  box larger than the range yields one `Err` and ends the iteration; `allow_truncated()` instead
  yields that last box cut at the end of the range, with `truncated` set. A 32-bit zero terminator
  (QuickTime) ends the iteration.
- `BoxHeader::parse(buf)` reads one header (up to `BoxHeader::MAX_LEN` = 32 bytes), for scanning a
  file through `ByteSource` without loading it.
- `Reader` is the bounds-checked big-endian cursor the demuxer uses: `u8` to `u64`, `i16` to
  `i64`, `f64`, `u24`, `fourcc`, `full_header` (version and flags), `bytes`, `skip`, `rest` and
  `count` (an entry count checked against the bytes left, before allocating).
- The iterator does not recurse. The caller bounds nesting depth and box count.

### Limitations
- `presentation time = pts + edit_offset` only applies the leading empty edits and the first media
  edit. Multi-segment edit lists, dwell edits and non-unity rates are exposed raw. ffmpeg handles an edit
  that starts mid-frame differently: it snaps to the frame.
- Other data references (external `alis`/`url ` files), encrypted entries (`encv`/`enca`, `sinf`,
  `senc`), `cmov`, and QuickTime reference movies are not supported.
- `sidx`/`mfra` are ignored, because the demuxer scans every top-level box. `stsd` entries with a
  QuickTime color table are not decoded.
- Subtitle and text tracks (`tx3g`, `c608`, `wvtt`) and `mp4v` show up as `Unknown`.
- Muxer: one `mdat`, no chunk-size or duration limits outside PCM (the caller controls interleaving), no `sdtp`,
  `sgpd`/`sbgp` or `cslg` output, ISO-style `meta/ilst` metadata is not written, and the fragmented
  writer has no PCM, `sidx` or `mfra`.
- Chapters: at most 255 per file and 255 bytes per title (the `chpl` count and length fields are one
  byte each); chapters past the end of the movie are dropped. Only the first `tref/chap` reference is
  read, and chapter-track samples are read as titles only (`styl`/`hlit` atoms and per-chapter URLs or
  images are ignored). ffprobe ends the last chapter early by the empty edit when the first chapter
  starts after zero.

## `matroska`

A clean-room Matroska (MKV) and WebM demuxer, plus a minimal muxer, written from RFC 8794 (EBML),
RFC 9559 (Matroska), the Matroska codec mappings and the WebM container guidelines. No GPL or LGPL
code (FFmpeg, libmatroska, mkvtoolnix) was consulted; FFmpeg is a test oracle only.

### Demuxing

```rust
use craft_media::matroska::{Demuxer, TrackKind, open};

// Sample tables in the same shape as isobmff (any ByteSource: &[u8], Vec<u8>, Arc<[u8]>, File, ...)
let file = std::fs::File::open("clip.mkv")?;
let mkv = open(&file)?;
let v = mkv.track_of_kind(TrackKind::Video).unwrap();
let k = mkv.keyframe_before(v, 2_000_000_000).unwrap();   // sample index
let frame = mkv.read_sample(&file, v, k)?;

// Streaming packets and seeking (from a ByteSource, any Read + Seek, or a byte slice)
let mut d = Demuxer::from_reader(std::io::BufReader::new(std::fs::File::open("clip.webm")?))?;
let sp = d.seek(v, 2_000_000_000)?;          // lands on the keyframe with pts <= 2 s
while let Some(p) = d.next_packet()? {        // file order, all tracks
    // p.track, p.pts (ticks), p.pts_ns, p.duration, p.keyframe, p.data
}
```

- **Open** (`open`, `open_with(src, &OpenOptions { index, verify_crc, index_limit })`): EBML header (DocType
  `matroska` or `webm`), the first Segment, and its level-1 elements: SeekHead (followed for
  elements after the clusters), Info, Tracks, Cues, Chapters, Tags, Attachments (listed with offset
  and size; payloads are not read). With `index: true` (the default) every Cluster is scanned,
  element and block headers only, to build per-track `Sample` tables (`offset`, `size`, `pts`,
  `duration`, `keyframe`, cluster, block offset, lace index, `BlockAdditional` location) and
  keyframe lists. With `index: false`, `open` stops at the first Cluster.
- **Progressive index** (`index_limit: Some(offset)`): the scan stops at that byte offset, so a
  source that has loaded only the front of the file opens at once. The first Cluster is always
  scanned; later ones only if they end below the limit. `MkvFile::index_end` is `Some(offset)`
  while the index is incomplete (`indexed` is `false`; the tables are exact for everything before
  it; Cues after the scanned part are not read yet), and `MkvFile::extend_index(src, &opts)`
  continues from there with a larger limit (`None`: to the end, which completes the index)
  without rescanning. A read that fails part-way (data not loaded yet) can be retried.
- **Timestamps:** Matroska ticks are `TimestampScale` ns (usually 1 ms); `Track::timebase` is that
  as a reduced fraction of a second. `pts` is in ticks, `pts_ns` in exact nanoseconds. `CodecDelay`
  is subtracted (RFC 9559), as FFmpeg does, so Opus and Vorbis priming gives negative pts. Laced
  frames get `block ts + i × (BlockDuration or DefaultDuration) / n`; when neither is known, later
  laces repeat the block timestamp and have `duration == 0` (`Packet::lace` tells which).
- **Keyframes:** the SimpleBlock keyframe flag; a BlockGroup is a keyframe when it has no
  ReferenceBlock.
- **Lacing:** Xiph, fixed-size and EBML. **Unknown sizes:** a Segment (live or streamed output) and
  Clusters end at the next top-level element. **CRC-32:** optional verification of level-1
  elements and clusters; mismatches go to `MkvFile::crc_errors` and are not fatal.
- **Damage:** an undecodable or oversized element starts a byte scan for the next plausible level-1
  element (a Cluster whose first child is Timestamp, or a sized metadata element); a truncated final
  block is dropped. Problems are listed in `MkvFile::warnings`. An integer element over 8 bytes,
  which EBML does not allow, reads as absent: its field keeps the default, or what an earlier copy
  of the element set (a Cluster's `Timestamp` then stays 0, as when it has none).
- **Limits:** indexing stops with `Error::TooLarge` past 2²⁶ frames in the file, past one frame
  per file byte (each frame counts its stored size, and at least one byte), or past 2¹⁶
  TrackEntries. Level-1 elements read at most the file's length in all, so SeekHead entries that
  point into one another are skipped with a warning.
- **Seeking** (`Demuxer::seek(track, time_ns)`): uses the sample index when present, otherwise Cues
  (refined by scanning the cued cluster for the exact keyframe), otherwise builds the index by
  scanning all clusters. `Demuxer::keyframe_index(track)` returns the keyframe list.
- **Block additions:** `MkvFile::read_sample_addition` returns the `BlockAdditional` with
  `BlockAddID` 1 of an unlaced block (in WebM, the VP8/VP9 alpha layer).
- **Tracks:** number, UID, type, flags, `DefaultDuration`, name, language (and BCP 47), CodecID,
  CodecPrivate, CodecName, `CodecDelay`, `SeekPreRoll`; `VideoInfo` (pixel and display size, crop,
  interlacing, stereo, alpha mode, `pixel_aspect()`, `display_rotation()`), `Color` (matrix,
  range, transfer, primaries, subsampling and siting, MaxCLL/MaxFALL, SMPTE 2086 mastering
  metadata); `AudioInfo` (rate, output rate, channels, bit depth); `ContentEncoding`s; the Dolby
  Vision configuration.
- **Dolby Vision:** `Track::dolby_vision` is a video track's Dolby Vision configuration, as a
  `craft_media::dolby_vision::DolbyVisionSummary` (see [Dolby Vision summary](#dolby-vision-summary)).
  It is read from the `BlockAddIDExtraData` of the track's `BlockAdditionMapping` whose
  `BlockAddIDType` is `dvcC`, `dvvC` or `dvwC` (an unsigned integer, so at most 8 bytes), a record
  of 5 to 24 bytes as in ISO BMFF. It reads only when the track states one such configuration
  unambiguously: the track entry and the one mapping that could be a Dolby Vision one are each
  whole — they state a size and hold every byte they state — as is every child of that mapping,
  all of which decode and state a size, with its type and record each stated once; a sibling
  mapping is set aside as not a Dolby Vision one only when it is whole with children that all decode
  and state a size and a type that is whole and not one, or is cut short after holding 8 bytes — its
  whole then declares more than an unsigned integer holds (RFC 8794 §7.2). An element cut short, or
  stating no size (which EBML allows only for a master its schema marks for streaming, RFC 8794
  §6.2), doesn't say which bytes after it are its own, so what it lacks or takes in could be a
  second mapping, type or record; a header that doesn't decode hides what follows it for the same
  reason. Otherwise the track reads as without a Dolby Vision configuration.
  `BlockAdditionMapping::dolby_vision(&DolbyVisionConfig)` (with the `isobmff` feature) is the
  mapping `MkvWriter` writes for a configuration (see Muxing below), and it reads back as
  the configuration's `summary()`.
  Sources: RFC 9559 §5.1.4.1.17 for the elements, and the Block Additional Mappings of the
  Matroska codec specifications (draft-ietf-cellar-codec §6.2.7 to §6.2.9, and matroska.org) for
  the three types.
- **Content encodings:** header stripping is undone in every packet and in `read_sample`. zlib,
  bzlib and lzo compression and encryption are reported (`Track::frames_readable() == false`);
  packets are then returned as stored and `read_sample` fails with `Unsupported`.
- `matroska::ebml` (public) has the EBML primitives: variable-length integers, element headers,
  typed values, CRC-32 and lacing. Its integer readers `uint` and `int` return `None` for data over
  `MAX_INT_LEN` (8) bytes. `matroska::element_ids` lists the element IDs.

#### Codec mapping (`Codec`)

| CodecID | `Codec` | Payload |
|---|---|---|
| `V_MPEG4/ISO/AVC` | `Avc` | avcC (CodecPrivate) |
| `V_MPEGH/ISO/HEVC` | `Hevc` | hvcC |
| `V_VP8`, `V_VP9` | `Vp8`, `Vp9` | VP9 CodecPrivate features |
| `V_AV1` | `Av1` | av1C |
| `V_APV` | `Apv` | apvC |
| `V_PRORES` | `ProRes` | FourCC; frames get the 8-byte `size` + `icpf` header re-added |
| `V_MJPEG`, `V_MS/VFW/FOURCC` (MJPG) | `Mjpeg` | |
| `V_MS/VFW/FOURCC` (other) | `VfwFourcc` | BITMAPINFOHEADER |
| `A_AAC`, legacy `A_AAC/MPEG{2,4}/...` | `Aac` | AudioSpecificConfig (synthesized for legacy IDs, SBR included) |
| `A_OPUS` | `Opus` | OpusHead |
| `A_VORBIS` | `Vorbis` | three headers split from the Xiph-laced CodecPrivate |
| `A_FLAC` | `Flac` | `fLaC` + metadata blocks |
| `A_PCM/INT/LIT`, `A_PCM/INT/BIG`, `A_PCM/FLOAT/IEEE` | `Pcm` | bit depth from Audio |
| `A_AC3`, `A_EAC3`, `A_MPEG/L3`, `A_MPEG/L2`, `A_MPEG/L1` | `Ac3`, `Eac3`, `Mp3`, `Mp2`, `Mp1` | |
| `S_TEXT/UTF8` | `SubRip` | |
| `S_TEXT/WEBVTT`, `D_WEBVTT/*` (WebM) | `WebVtt` | WebM blocks keep `id\nsettings\npayload` |
| `S_TEXT/ASS`, `S_TEXT/SSA` | `Ass` | script header |
| anything else | `Other(id)` | `Track::codec_private` |

`Codec::name()` matches FFmpeg's `codec_name` for these.

### Muxing

`MkvWriter::new(w: Write + Seek, Vec<TrackSpec>, MuxOptions)`, then `write_frame(track, pts_ns,
keyframe, data, duration_ns)` per frame, then `finish()`. It writes the EBML header, Segment,
SeekHead, Info (with Duration), Tracks, Clusters of SimpleBlocks (a new cluster at a video keyframe
after `cluster_duration_ns`), BlockGroups for frames whose duration differs from the track's
`default_duration_ns`, optional audio lacing (Xiph, EBML, fixed-size; for tracks with a
`default_duration_ns`, at most 256 frames, ending at a timestamp gap), and Cues (video keyframes,
or the first frame of each track per cluster). `MuxOptions::doc_type` = `"webm"` writes WebM.
`TrackSpec::color` writes a video track's `Colour` element (matrix, range, transfer, primaries,
chroma layout, light levels and mastering metadata: the fields that are set), which is where a WebM
file says it is Rec. 2020, P3, PQ or HLG.
`TrackSpec::block_addition_mappings` (none by default) are written in the track's `TrackEntry`, in
order, as `BlockAdditionMapping` elements (RFC 9559 §5.1.4.1.17): `BlockAddIDType` and, when set,
`BlockAddIDValue`, `BlockAddIDName` and `BlockAddIDExtraData`. `MkvWriter::new` refuses a value
under 2, a value with type 0 (whose `BlockAddID` is 1, under the value's range) or a name that
isn't printable ASCII, which RFC 9559 doesn't allow, and a track with more than one Dolby Vision
mapping, which the reader reads as no configuration, since which one applies is unknown; a track
without mappings has no mapping element. `BlockAdditionMapping::dolby_vision(&config)` (with the
`isobmff` feature) carries an `isobmff::DolbyVisionConfig`: its box type (`dvcC`, `dvvC` or `dvwC`)
as a big-endian integer for the type and its record, byte for byte, for the extra data, which the
reader reads back as `Track::dolby_vision`.
CodecPrivate is fixed when the writer is created, so a codec whose configuration arrives with the
first frame (AV1 from `rav1e`) creates the writer after that frame.

### Limitations

- Only the first Segment is read (no linked or chained segments, no ordered-chapter playback).
- zlib, bzlib and lzo compressed and encrypted tracks are detected, but their frames are not
  decoded. `EncryptedBlock` is ignored.
- `TrackTimestampScale` (deprecated) is ignored.
- Lace timestamps without any duration information repeat the block timestamp (FFmpeg derives them
  from codec parsers).
- Muxer: no CRC-32, Chapters, Tags, Attachments, content encodings or block additions in blocks
  (a track's block addition mappings are written).

## `ogg`

A clean-room Ogg demuxer from FilmCraft's `filmcraft-ogg` (RFC 3533, RFC 7845 Ogg Opus, the Vorbis
I Ogg mapping). `open` reads every page (CRC-32 checked; damage is skipped by searching for the next
`OggS`), groups pages by logical stream and assembles packets across pages; codec headers are kept
apart from audio packets. A gap in a stream's page sequence numbers drops the packet the lost page
continued, and a beginning-of-stream page for a serial already seen starts a new stream (the next
link of a chained file), unless it carries on the page sequence of a stream with no end-of-stream
page yet. Damage recovery may read bytes again up to twice the file's length plus 1 MiB, so a file
is read at most about three times over; the packets kept and the header packets of a stream are
bounded too, with a warning when a bound is reached.
`probe` reads only the first pages: it stops once every stream that begins there has its header
packets, after `PROBE_PACKETS` data packets, or at the first page that would start after
`PROBE_BYTES` (128 MiB), a limit the search past damage keeps to as well. `PacketReader`
reads the same first pages, then returns the data packets of every stream in file order, one page
at a time, into a buffer the caller reuses. It keeps no packet list, so the cap on kept packets does
not apply to it; damage is skipped with the same budget and warnings as `open`. Header packets stay
in `streams()`, where a later link of a chained file appears as a new stream when its pages are
reached. `OggFile::read_packet_into` reads a packet into a reused buffer.
`OpusTiming` gives each Opus packet's start, the pre-skip and the end trimming of the final page.
`VorbisTiming` gives each Vorbis packet's start and duration (from the block sizes of the modes that
`VorbisModes` reads from the setup header), the samples to discard before a negative starting
position, the offset of a stream that starts after 0, and the end trimming of the final page
(Vorbis I §4.3.8 and §A.2). A first page whose granule position lies above the next page's is
placed to end where that page starts and is reported in `first_damaged`.
`VorbisTiming::of_with_durations` takes the packet durations from a decoder instead, as
`OpusTiming::of_with_durations` does.

The muxer side is `PageWriter`, from FilmCraft's `filmcraft-oggmux` by @JordyUSA
(storytold/filmcraft#4481): it laces the packets of one logical stream into pages (continued
packets, granule positions, BOS/EOS, CRC-32), puts each header packet on pages of its own, closes
audio pages at a byte or packet target, and can replace the final granule position for Ogg Opus
end trimming. `opus_tags` and `vorbis_comment` build the comment headers; tag names that are not
valid field names (Vorbis I §5.2.1) are left out.

## `bink`

A clean-room Bink 1 (`.bik`) demuxer. Bink has no published specification: the layout follows the
public description of the container on the MultimediaWiki (`wiki.multimedia.cx`, "Bink Container")
and was checked against ffprobe on real files. No FFmpeg or other Bink implementation was read;
ffprobe is a test oracle only. No muxer.

```rust
use craft_media::bink::open;

let file = open(&bytes)?; // any ByteSource
let video = file.video_params(); // CodecId::BinkVideo, signature as tag, size, flags as extradata
for i in 0..file.frames.len() {
    let frame = file.read_frame(&bytes, i)?;
    let packets = file.split_frame(&frame)?; // one optional packet per audio track, then video
}
```

| Part | |
|---|---|
| Header | signature and revision letter, frame count, picture size, frame rate, video flags (alpha, grayscale, scaling) |
| Audio tracks | sample rate, stereo flag, RDFT or DCT form (`CodecId::BinkAudioRdft` / `BinkAudioDct`), track ID |
| Index | one offset per frame; bit 0 marks a key frame |
| Frames | per audio track a length, decoded size and packet; the video packet is the rest |
| Damage | a truncated file opens with the frames that are whole |

Limits, each with a test: at most 256 audio tracks and a picture of at most 32767 by 32767 (more
is refused), and a frame table bounded by the index entries the file could hold. Bink 2 files
(`KB2`) are refused with `Error::Bink2`.

Tests: hand-built files, truncation, invalid headers and random damage (never a panic).
`tests/oracle_bink.rs` compares the stream, size and key flag of every packet with ffprobe's for the `.bik` files
under `CRAFT_BINK_SAMPLES`, and is skipped when that is not set: no tool here writes Bink
files, and existing ones are not ours to commit.

## `avi`

A clean-room AVI demuxer from FilmCraft's `filmcraft-avi` (storytold/filmcraft@4bec22b), and a
muxer, both written from Microsoft's published AVI RIFF file reference and the OpenDML AVI File
Format Extensions 1.02. No FFmpeg, libavformat or other AVI implementation was read; ffmpeg and
ffprobe are test oracles only.

```rust
use craft_media::avi::{open, StreamKind};

let file = open(&bytes)?; // any ByteSource
for (i, s) in file.streams.iter().enumerate() {
    let params = s.codec_params(); // CodecId, FourCC, size or sample rate and channels
    if s.kind == StreamKind::Video {
        println!("{} {} fps", params.codec.name(), s.rate as f64 / s.scale as f64);
    }
    let first = file.read_chunk(&bytes, i, 0)?; // frame data, on demand
}
```

| Part | |
|---|---|
| Headers | `avih`; per stream `strh`, `strf` (`BITMAPINFOHEADER`, `WAVEFORMATEX` / `WAVEFORMATEXTENSIBLE`), `strn` |
| Index | OpenDML `indx` super index → `ix##` standard indexes (field indexes too), else `idx1` (offsets relative to `movi` or absolute), else a scan of the `movi` lists |
| Large files | `RIFF AVIX` extensions: through the OpenDML index, or scanned after `idx1`, which only covers the first RIFF |
| Key frames | from the index; a scan marks every chunk and says so (`keyframes_known`) |
| Damage | sizes clamped to the file (a cut-off recording opens with what is there) |

Limits, each with a test: a header list of at most 16 MiB (larger is refused), at most 64 streams
(more are ignored), `rec ` lists nested at most 3 deep, at most 64 MiB of OpenDML standard indexes
(past that the file opens from `idx1` or a scan), and chunk tables bounded by what the file could
hold.

`Stream::codec_params()` maps `biCompression` and the `WAVEFORMATEX` format tag to a `CodecId`
(Motion JPEG, H.264, HEVC, MPEG-4 Part 2, MPEG-2, VP8/VP9, AV1, ProRes, DNxHD; PCM, ADPCM, A-law,
µ-law, MP2, MP3, AAC, AC-3, Vorbis, FLAC). `extradata` is the bytes after the format header
as stored. For H.264 and HEVC, `Stream::nal_framing()` says what they are: nothing (parameter sets in
the chunks), Annex B parameter sets (a file written with global headers) or an `avcC` / `hvcC` record
(a stream copied from MP4, whose chunks are then length-prefixed by the size it gives;
`bitstream::length_prefixed_nals` splits them). Uncompressed video
is `CodecId::Unknown` with the FourCC in `tag`.

Differences from `filmcraft-avi`: `ByteSource` is `craft_media::ByteSource`; `Error::Io` holds the
`io::Error` (FilmCraft: its text), so `Error` is no longer `Clone`/`PartialEq`, and is
`#[non_exhaustive]`; `Stream::codec_params()` is new.

Tests: hand-built files for every index path, truncation, every single-byte mutation and random
multi-byte damage (never a panic). `tests/oracle_avi.rs` checks ffmpeg-made files (Motion JPEG,
H.264 with B-frames, BGR24, YUY2; PCM and MP3) against ffprobe; the ignored `opendml_file_past_1_gb`
checks a 1.16 GB OpenDML file with `AVIX` extensions.

### Muxer

```rust
use craft_media::avi::{AudioSpec, AviWriter, MuxOptions, StreamSpec, VideoSpec};

let video = VideoSpec::new(*b"XVID", 640, 360, 25, 1); // or VideoSpec::for_codec(&encoder.codec_params(), 25, 1)
let audio = AudioSpec::pcm(48_000, 2, 16);
let mut w = AviWriter::new(file, vec![StreamSpec::Video(video), StreamSpec::Audio(audio)], MuxOptions::default())?;
w.write_chunk(0, &frame, keyframe)?; // chunks go in the order written: the caller interleaves
w.write_chunk(1, &pcm, true)?;
let file = w.finish()?; // Write + Seek: sizes and the header list are rewritten at the end
```

- Layout: `RIFF AVI ` with `hdrl` (`avih`; per stream `strh`, `strf`, `strn` and an OpenDML
  `indx`; `odml`/`dmlh`), `LIST movi`, `idx1`. Chunks are `NNdc` (video) and `NNwb` (audio) with
  decimal stream numbers, padded to even sizes. Empty video chunks (repeat the previous picture)
  are allowed.
- Large files: when a RIFF would pass `MuxOptions::riff_limit` (1 GiB by default, 16 KiB to
  2 GiB) the file continues in a `RIFF AVIX`. Every RIFF ends its `movi` with an `ix##` standard
  index per stream, listed in that stream's `indx`; `idx1` covers the first RIFF only, and
  `avih` counts the first RIFF's frames while `dmlh` and `strh` count all of them, as OpenDML
  asks. The `indx` has room for `MuxOptions::max_riffs` (256) RIFFs, reserved in the header.
- Streams: video with any `BITMAPINFOHEADER` (`VideoSpec::for_codec` picks the FourCC of an
  encoder's `CodecParams`: `FMP4`, `H264`, `HEVC`, `MJPG`, `MPG2`, `VP80`, `VP90`, `AV01`; `FMP4` and
  not `XVID` for MPEG-4 Part 2, which decoders take to name the encoder), and audio
  with any `WAVEFORMATEX`, timed by its bytes (`AudioTiming::Bytes`: PCM and other fixed-size
  sample frames) or a packet a chunk (`AudioTiming::Packets`: MP3, AAC, AC-3). Up to 100 streams.
- Errors, not panics: no streams, a zero rate, a chunk that does not fit in a RIFF, more RIFFs
  than `max_riffs` (what was written still closes into a readable file).

Tests: `mux_tests.rs` reads files back through the demuxer on every index path (OpenDML, `idx1`
with the `AVIX` extensions scanned, a scan), with odd and empty chunks, several `AVIX`
extensions, a file starting inside its output, packet-timed audio and the error cases.
`tests/oracle_avi_mux.rs` muxes an ffmpeg-made MPEG-4 Part 2 stream and PCM, in one RIFF and
across `AVIX` extensions: ffmpeg decodes the AVI to exactly the pictures and samples of the
sources, seeking through the index lands on the right picture, and ffprobe reads the codec,
FourCC, size, frame rate, packet count, audio format and duration.
## `mpegts`

A clean-room MPEG-2 Systems demuxer from FilmCraft's `filmcraft-mpegts`
(storytold/filmcraft@4bec22b): transport streams (188-byte, 192-byte BDAV / M2TS, 204-byte) and
program streams (MPEG-1/2 PS, VOB, MOD). No GPL/LGPL code (FFmpeg, libavformat) was consulted;
FFmpeg is a fixture generator and test oracle only. No decoding. The transport stream writer is
`mpegts::mux` ([below](#transport-stream-writer)) and the program stream writer is `mpegts::mux::ps`
([below](#program-stream-writer)).

```rust
use craft_media::mpegts::{Kind, open};

let file = open(&bytes)?; // any ByteSource
for s in &file.streams {
    println!("{:?} {} {} units", s.id, s.codec.name(), s.units.len());
}
let v = file.find(Kind::Video, |_| true).unwrap();
let au: Vec<u8> = file.read_unit(&bytes, v, 0)?; // the first access unit
```

- **Transport streams**: 188-byte packets, 192-byte BDAV packets (sync byte after a 4-byte
  arrival timestamp) and 204-byte packets; the packet size is sniffed from five consecutive sync
  bytes. Lost sync resynchronises on the next aligned run. PSI sections are reassembled across
  packets and checked with the MPEG CRC-32; the first program of the PAT is demuxed. Continuity
  counter errors, CRC errors and resyncs are reported as warnings.
- **Program streams**: MPEG-2 and MPEG-1 packs, system headers, the program stream map (stream
  types for elementary stream ids), padding, private stream 2 (DVD navigation) skipped, private
  stream 1 split by sub-stream id. Garbage resynchronises on the next pack or PES start code,
  and `read_unit` skips it the same way, so a unit whose packets lie on both sides of it reads
  whole (ffmpeg's VCD writer ends some packs with 20 zero bytes).
- **Streams**: MPEG-1/2 video, H.264, HEVC, MPEG-4 Part 2 (stream type 0x10), AV1 and Opus
  (stream type 0x06 with the `AV01` or `Opus` registration descriptor), MPEG audio, AAC (ADTS,
  LATM/LOAS), AC-3, E-AC-3, DTS, TrueHD, Blu-ray LPCM, DVD LPCM (format from the sub-stream
  header), PGS / DVB / teletext subtitles; ISO 639 language from the PMT.
- **Access units**, found while the file is scanned (one pass, streaming; only a few bytes of
  each stream are buffered):
  - MPEG-1/2 video: a coded frame — a frame picture, or two field pictures (paired by
    picture_structure) — with the sequence / GOP headers before it; picture type, temporal
    reference, field structure, top_field_first, repeat_first_field, progressive_frame, closed
    GOP / broken link. A PTS belongs to the unit whose picture start code is in that PES.
  - H.264 / HEVC: PES packets with a timestamp (a PES without one continues the previous unit);
    random access from IDR / IRAP NAL types; disposable when every slice is a non-reference.
  - Audio: one frame per unit from the frame headers (sync re-hunted after garbage; a header
    found while hunting is confirmed by the next one); a PTS belongs to the first frame starting
    in the PES.
  - MPEG-4 Part 2: PES packets with a timestamp, as for H.264; the first VOP's coding type
    gives the key (I-VOP) and disposable (B-VOP) flags.
  - Opus: one access unit per unit, cut by its control header's payload size; `read_unit`
    returns the Opus packet without the header, and the start and end trims are in
    `Stream::opus` (`OpusConfig::trims`). An access unit without a control header runs to the
    end of its PES packet; one whose size runs past its PES packet is dropped and counted in
    `skipped_bytes`.
  - AV1: one PES packet per unit, a key unit when the TS packet that starts it sets the random
    access indicator. `read_unit` returns the OBUs in the low overhead bitstream format (start
    codes, emulation prevention bytes and temporal delimiters removed, `obu_size` added where it
    is missing), as Matroska and ISOBMFF store them.
  - LPCM and everything else: one PES packet per unit.
- **Timestamps**: 33-bit PTS/DTS unwrapped across the wrap (and back, for B pictures shown
  before a wrap that came earlier); PCR / SCR range.
- **Reading**: a unit records only the position of its first packet and its offset in that
  packet's payload; `read_unit` re-reads from there (the index costs a few dozen bytes per
  unit, not per packet).

`frame_bytes`, `frame_info` and `sei_has_recovery_point` are public: other containers that store
MPEG audio or AC-3 frames in chunks that do not follow them (AVI) find the frames again with them.

`Codec::codec_id()` and `Stream::codec_params()` give the crate-wide `CodecId` / `CodecParams`.
MPEG-1 video reports `Mpeg2Video`; MPEG audio reports `Mp2` whatever its layer (the layer is in
each frame header: `frame_info(..).variant`); ADTS and LATM AAC both report `Aac`; DTS, TrueHD and
subtitles have no identifier (`Unknown`). Opus fills `sample_rate` (48 kHz), `channels` and an
`OpusHead` header in `extradata`, built from the PMT's Opus audio descriptor (`Stream::opus`) with
the start trims of the units that open the stream as its pre-skip. AV1 puts the first four bytes of an `av1C` record,
from the PMT's AV1 video descriptor (`Stream::av1c`), in `extradata`. The other streams carry
their configuration in band, so `extradata` is empty; DVD LPCM fills `sample_rate`, `channels`
and `pcm`.

Limits, each with a test: 2²³ access units per stream (the rest are not indexed, with a warning),
128 MiB per unit read (`MAX_UNIT_BYTES`), a PES header given up after 1024 bytes, 16 stuffing bytes
in an MPEG-1 packet header, a pack header sniffed behind at most 64 zero bytes, and E-AC-3 frames of
at least 8 bytes.

### Specifications

| Document | Edition | Used for |
|---|---|---|
| ITU-T H.222.0 \| ISO/IEC 13818-1 | 2000 (second edition) | TS packets, adaptation fields, PCR, PSI (PAT / PMT, CRC-32 of Annex A), PES headers, PTS/DTS, program streams (pack, system header, program stream map), stream types |
| ISO/IEC 11172-1 | 1993 | MPEG-1 system streams (pack header, PES header stuffing / STD buffer / timestamps) |
| Blu-ray / AVCHD BDAV MPEG-2 TS layout (192-byte source packets with a 4-byte TP_extra_header; registration `HDMV`; stream types 0x80-0x92) | public descriptions | `.m2ts` / `.mts` |
| DVD-Video private stream 1 sub-stream layout (AC-3 / DTS 0x80-0x8F with a 3-byte header, LPCM 0xA0-0xAF with a 6-byte header, sub-pictures 0x20-0x3F) | public descriptions | `.vob` |
| ETSI EN 300 468 (descriptors 0x56, 0x59, 0x6A, 0x7A, 0x7B), ATSC A/52 Annex A (AC-3 in TS) | — | identifying private PES streams |
| ISO/IEC 11172-3, 13818-3 (frame headers), ISO/IEC 13818-7 (ADTS), 14496-3 (LOAS), ATSC A/52 (syncinfo, E-AC-3 frmsiz) | — | audio frame lengths for splitting |
| ISO/IEC 14496-2 | any edition | MPEG-4 Part 2 VOP coding types |
| Opus Interactive Audio Codec Transport Multiplexing Standard | draft TS V0.1.3 (2015-10) | Opus control headers, the Opus audio descriptor and its channel configurations; RFC 7845 for the `OpusHead` header and the channel mapping families |
| Carriage of AV1 in MPEG-2 TS (Alliance for Open Media) | working draft | the AV1 video descriptor, start codes and emulation prevention; the AV1 Bitstream & Decoding Process Specification for OBU headers and `obu_size` |

### Gaps

- One program per TS (the first in the PAT); no program switching, no section-based
  metadata (SDT / EIT), no scrambled streams.
- H.264 / HEVC access units follow PES packets: streams that put several pictures in one PES
  packet (rare in practice; not seen in broadcast, AVCHD or FFmpeg output) would be indexed as
  one unit.
- DVD navigation (IFO / NAV packets), multiple VOB concatenation and angle interleaving are not
  handled; each file opens on its own.

Differences from `filmcraft-mpegts`: `ByteSource` is `craft_media::ByteSource`;
`Error` is written by hand, without `thiserror`, and is `#[non_exhaustive]`;
`Codec::codec_id()` and `Stream::codec_params()` are new.

Tests: a small TS muxer and PS writer (every access unit reads back byte-identical with its PTS,
key and disposable flags), 33-bit unwrap, truncation and mutation, streams of every codec filled
with random start codes and sync words, damaged PSI sections with valid CRCs, and the frame-header
helpers on arbitrary bytes. `tests/oracle_mpegts.rs` compares eleven ffmpeg-made files (MPEG-2,
H.264, HEVC and MPEG-4 Part 2 video; MP2, ADTS and LATM AAC, AC-3, E-AC-3, Opus, Blu-ray and DVD
LPCM; TS, M2TS, VOB and MPEG-1 system streams) with ffprobe's packets: unit counts, sizes,
timestamps and key flags.

### Transport stream writer

`mpegts::mux::Muxer` writes one program to any `std::io::Write` as frames arrive, so the same code
writes `.ts` files, HLS segments and SRT payloads. Its `Codec`, `Stream` and `Error` types are its
own, separate from the demuxer's.

```rust
use craft_media::mpegts::mux::{Codec, Config, Frame, Muxer, Stream};

let streams = [Stream::new(0x100, Codec::H264), Stream::new(0x101, Codec::AacAdts)];
let mut ts = Muxer::new(Vec::new(), Config::default(), &streams)?;
let idr = [0, 0, 0, 1, 0x65, 0x88, 0x84];
ts.write_frame(0, &Frame { data: &idr, pts: 90_000, dts: None, key: true })?;
let bytes = ts.finish()?;
assert_eq!(bytes.len() % 188, 0);
```

- A program association section and a program map section, each ending with its CRC-32. They are
  written at the start, every `Config::psi_interval`, before every video keyframe when
  `Config::psi_before_keyframes` is set, and before the first frame after `Muxer::replace_writer`
  or `Muxer::discontinuity`.
- One PES packet per frame, with PTS and, when it differs from the PTS, DTS:

  | `Codec` | stream_type | stream_id | Frames passed in |
  |---|---|---|---|
  | `H264` | 0x1B | 0xE0 | Annex B access units; an access unit delimiter is added when missing |
  | `Hevc` | 0x24 | 0xE0 | Annex B access units; an access unit delimiter is added when missing |
  | `Mpeg2Video` | 0x02 | 0xE0 | MPEG-2 pictures from their first start code |
  | `Mpeg1Video` | 0x01 | 0xE0 | MPEG-1 pictures from their first start code |
  | `Mpeg4Part2` | 0x10 | 0xE0 | MPEG-4 Part 2 visual frames from their first start code |
  | `Av1(Av1Config)` | 0x06 | 0xBD | temporal units in the low overhead format (every OBU has `obu_size`) |
  | `AacAdts` | 0x0F | 0xC0 | ADTS frames; their `frame_length` fields must tile the frame |
  | `Aac { .. }` | 0x0F | 0xC0 | raw AAC frames; the writer adds the ADTS header |
  | `Opus { channels }` | 0x06 | 0xBD | Opus access units, 1 to 8 channels; the writer adds the Opus control header |
  | `OpusMapped(OpusMapping)` | 0x06 | 0xBD | Opus multistream access units with an explicit channel mapping |
  | `Ac3` | 0x81 | 0xBD | AC-3 sync frames |
  | `Eac3` | 0x87 | 0xBD | E-AC-3 sync frames (bsid 11 to 16) |
  | `MpegAudio { low_sample_rate }` | 0x03 or 0x04 | 0xC0 | MPEG audio frames, layers I to III, whose version matches the stream type |

  `Codec::aac_from_asc` turns an AudioSpecificConfig into the `Aac` fields, and refuses one that
  an ADTS header cannot carry (frameLengthFlag 1, for one). An `Opus { channels }` access unit is
  one Opus packet for 1 or 2 channels. For 3 to 8 channels it holds the streams of mapping family 1
  in the order that table 4-3 of the Opus transport draft gives, and every stream but the last uses
  the self-delimited framing of RFC 6716 Appendix B. `OpusMapped` takes any other layout.
- Descriptors in the program map section: a registration descriptor `AC-3` or `EAC3` on AC-3 and
  E-AC-3 streams; a registration descriptor `Opus` and an extension descriptor (tag 0x7F,
  extension tag 0x80) on Opus streams, whose channel_config_code is the channel count for
  `Opus { channels }` and 0x81 with the mapping family, stream counts and channel mapping for
  `OpusMapped`; a registration descriptor `AV01` and the AV1 video descriptor (tag 0x80) built
  from `Av1Config` (`Av1Config::from_av1c` reads an AV1CodecConfigurationRecord); and an
  ISO 639 language descriptor on any stream that has a language.
- For AV1, each OBU follows the start code 0x000001 with emulation prevention bytes, temporal
  delimiters and padding OBUs that end with a zero byte are left out, and each PES packet holds
  one temporal unit. A keyframe must carry a
  sequence header, and tile list OBUs are refused.
- For Opus, `Muxer::write_frame_with_trim` writes the control header's start and end trims (each
  at most 8 191 samples, `MAX_OPUS_TRIM`). A start trim is allowed only while every earlier frame
  of the stream was trimmed whole, 65 535 samples in all.
- The PCR on `Config::pcr_pid`: one of the streams' PIDs, or a PID that carries only PCRs. PCRs
  are never more than `Config::pcr_interval` apart (at most 100 ms, H.222.0 §2.7.2). The PCR is
  the largest DTS so far minus `Config::pcr_delay`, 1 to 90 000 ticks (`MAX_PCR_DELAY`, the
  one-second limit of §2.4.2.6). A live output calls `Muxer::advance` while no frames arrive; its
  time is on the DTS scale, so the PCR it writes is that time minus `pcr_delay`.
- A continuity counter per PID, the random access indicator on keyframes, adaptation field
  stuffing, and timestamps written modulo 2^33. `Muxer::discontinuity` starts a new time base:
  the next packet of every stream PID and of the PCR PID sets the discontinuity_indicator
  (§2.4.3.5), and timestamps may then go back.

Packets go to the output in batches of `Config::batch_packets` (7 by default, 1 316 bytes, one UDP
datagram), each in one `write` call, and the rest of a batch at the end of every `write_frame` and
`advance` unless `Config::hold_packets` is set. The batch is allocated once, in `Muxer::new`. After
an `Error::Io` the output may hold part of a packet; `Stats::packets` counts only whole packets.
`Muxer::replace_writer` returns the old output in a `Segment` (packet and frame counts, first and
last PTS, whether it starts with a keyframe, any error from its last packets), and the new output
starts with the PAT, the PMT and a PCR. `Muxer::replace_writer_continuing` swaps the output
without adding them.

Frames are checked before anything is written. A stream's DTS must not go back, a video stream's
DTS must increase, a DTS may not be after its PTS, and a frame may be at most `pcr_delay` behind
the largest DTS written so far (`Error::Timestamp`). Audio frames must fit in one PES packet, and
video frames are at most `MAX_VIDEO_FRAME` (`MAX_UNIT_BYTES`, counting the start codes and escape
bytes the writer adds; `Error::FrameTooLarge`). A program has 1 to 32 streams on PIDs 0x0010 to
0x1FFE (`Error::BadPid`, `Error::DuplicatePid`), and its program map section is at most 1 021 bytes
(`Error::PsiTooLarge`). A gap in the timeline longer than `MAX_PCR_FILL` PCR intervals gets one PCR
at its end and is counted in `Stats::pcr_gaps`.

`Config::default()`: program 1 with its PMT on PID 0x1000, the PCR on the first video stream (or
the first stream) every 40 ms and 700 ms behind the DTS, the PAT and PMT every 100 ms and before
keyframes, and writes of 7 packets.

Gaps: one program per stream; no null packets (no constant bit rate); not written: LPCM (H.222.0
defines no LPCM stream type for transport streams), AAC in LATM, DTS, subtitles and teletext.

Specifications: the ones above, and Opus Interactive Audio Codec Transport Multiplexing Standard,
draft TS V0.1.3 (2015-10), for the Opus control header and descriptors; RFC 6716 for Opus packet
durations and self-delimited framing; Carriage of AV1 in MPEG-2 TS (Alliance for Open Media
working draft) and the AV1 Bitstream & Decoding Process Specification for AV1; ISO/IEC 14496-3
for the AudioSpecificConfig; ATSC A/52 for the AC-3 and E-AC-3 stream types and registration
descriptors.

Tests: `tests/mpegts_mux_readback.rs` reads the output back with the demuxer: streams, codecs,
languages, every frame's bytes, PTS and DTS, keyframes and the PCR range, with no continuity or
CRC warnings, including AV1 units as OBUs with their `av1C` fields, Opus packets with fixed
and explicit channel configurations and their start and end trims, MPEG-4 Part 2, both sides of a
discontinuity, and the output that follows an I/O error. `tests/mpegts_mux_fuzz.rs` muxes random
programs and timelines with idle gaps and output swaps and reads them back, and feeds random bytes
to every codec. Unit tests check every PES header's fixed bits, the sections' CRC, and that every
refused frame writes nothing.

### Program stream writer

`mpegts::mux::ps::Muxer` writes one MPEG-2 program stream (H.222.0 §2.5) to any `std::io::Write`:
`.mpg` files, and the packs of a DVD-Video VOB without its navigation data. Its `Codec`, `Stream`,
`Config` and `Error` types are its own.

```rust
use craft_media::mpegts::mux::ps::{Codec, Config, Frame, LpcmFormat, Muxer, Stream};

let streams = [
    Stream::new(Codec::Mpeg2Video, 0),                // stream id 0xE0
    Stream::new(Codec::Ac3, 0),                       // private stream 1, sub-stream 0x80
    Stream::new(Codec::Lpcm(LpcmFormat { sample_rate: 48_000, channels: 2, bits: 16 }), 0), // 0xA0
];
let mut ps = Muxer::new(Vec::new(), Config::default(), &streams)?;
// one coded MPEG-2 picture, from its first start code (here an I picture with its sequence header)
let picture = std::fs::read("first-picture.m2v")?;
ps.write_frame(0, &Frame { data: &picture, pts: 48_600, dts: Some(45_000), pack_before: None })?;
let bytes = ps.finish()?;
```

- **Streams**, each frame one access unit:

  | `Codec` | stream_id | Sub-stream | Frames passed in |
  |---|---|---|---|
  | `Mpeg1Video`, `Mpeg2Video` | 0xE0 + number (0-15) | | pictures from their first start code (sequence and GOP headers belong to the picture after them) |
  | `MpegAudio` | 0xC0 + number (0-31) | | MPEG-1/2 audio frames, layers I to III |
  | `Ac3` | 0xBD | 0x80 + number (0-7) | AC-3 sync frames |
  | `Dts` | 0xBD | 0x88 + number (0-7) | DTS core frames (sync word 0x7FFE8001) |
  | `Lpcm(LpcmFormat)` | 0xBD | 0xA0 + number (0-7) | big-endian DVD-Video LPCM, whole 1/600 s frames; 16, 20 or 24 bits, 48 or 96 kHz, 1 to 8 channels |
  | `Subpicture` | 0xBD | 0x20 + number (0-31) | DVD-Video sub-picture units, each starting with its own size |

  A private stream 1 packet starts with the sub-stream id. AC-3, DTS and LPCM packets then hold
  the number of frames that start in them and the first access unit pointer (counted from its own
  last byte; 0 when no frame starts), and LPCM packets the frame number (modulo 20) of that frame,
  the sample size, rate and channel count, and a dynamic range byte of 0x80. LPCM frames are
  1/600 s, and a packet holds whole pairs of samples.
- **Packs**: a pack header with the SCR and program_mux_rate (`Config::mux_rate`, 25 200 = 10.08
  Mbit/s by default), then one PES packet. `PackSize::Fixed(n)` packs (2048 bytes by default, one
  DVD sector) are filled with a padding packet, or with up to five stuffing bytes in the PES
  header; `PackSize::Max(n)` packs end where their packet ends. 512 to 65 536 bytes.
- **System header** in the first pack: rate_bound (the mux rate), audio_bound (the audio streams:
  MPEG audio, which §2.5.3.6 bounds, and also AC-3, DTS and LPCM; 32, the most the field allows,
  when there are more) and video_bound, the lock flags of `Config`, variable rate, not a CSPS, and a
  P-STD buffer bound for every stream id. `Config::bounds` gives the list instead: one bound for
  all video (0xB9) or all MPEG audio (0xB8), and stream ids that caller packs carry (0xBF).
- **PES headers**: the PTS (and the DTS when it differs) of the first access unit that starts in
  the packet; for a picture, the packet that holds the first byte of its picture start code
  (§2.4.3.7). An audio frame starts a packet of its own, with its PTS, unless it follows the
  frames before it in the packet without a gap: its PTS is theirs plus their durations, read from
  the MPEG audio, AC-3 and DTS frame headers (LPCM frames are 1/600 s), since a decoder derives
  the times of frames without a PTS that way (§2.5.2.3). The P-STD buffer size
  is in the first packet of every stream id (§2.7.7), and again in the first packet after each
  caller pack. data_alignment_indicator is set when a packet of video or MPEG audio starts with
  an access unit.
- **Caller packs**: `Frame::pack_before` carries a pack the caller fills (for example the
  navigation pack that starts a DVD-Video VOBU): the writer writes its pack header (and the
  system header when asked) and the caller's packets, right before the frame's first pack, and
  the frame starts a new PES packet, so the stream's previous packet ends with the frame before.
  Its packets must be whole, use the stream ids 0xBC, 0xBE (padding, all bytes 0xFF) and 0xFF,
  or 0xBF and 0xF0 to 0xFE when `Config::bounds` lists them, never private stream 1 or an audio
  or video stream id (the writer keeps those buffers, audio_bound and video_bound for its own
  streams), and fill the room `Muxer::caller_pack_room` gives with fixed-size packs. What the
  packets hold is not checked: a program stream map (0xBC) has to give the writer's video and MPEG
  audio streams their own stream types, since a reader goes by it, and has to leave out private
  stream 1 (0xBD), whose one id AC-3, DTS, LPCM and sub-pictures share: they are told apart by
  their sub-stream ids.
  With `Config::record_packs`, `Muxer::take_packs` and `Muxer::finish_with_packs` return a
  `PackInfo` per pack (offset, size, SCR, and the stream and frames it holds), so the caller can
  fill in addresses afterwards. The navigation data itself (PCI, DSI) is not written.
- The program end code ends the stream (`Config::end_code`). A stream without frames is one pack
  with the system header.

#### Multiplexing model

Frames are written in decoding order: a stream's DTS never goes back (for video it goes forward
with every frame), and a frame is at most `Config::max_delay` behind the largest DTS written
before it. The writer holds frames until no later frame can change the packs before them (about
twice `max_delay`), and chooses each pack from a model of the decoder of H.222.0 §2.5.2: bytes
enter the decoder at the mux rate from each pack's SCR (equation 2-21), the PES payload of each
stream id goes to its buffer of `Stream::buffer_size` bytes (the private stream 1 sub-streams
share one), and an access unit leaves its buffer at its DTS. Of the packets that can be sent
next, the one whose first access unit decodes first goes, unless the packet that can start first
fits before it and leaves in time every packet that decodes before its own. Every pack written
guarantees:

- packs do not overlap: each SCR is at least the previous one plus the time the previous pack
  takes at the mux rate, and at most 0.7 s after it (§2.7.1); padding packs fill longer gaps, the
  last one ending when the next pack is to start, and a caller pack goes early enough for the
  packet after it;
- every access unit is in its buffer by its DTS, and none of its bytes arrives more than
  `max_delay` (at most one second, §2.5.2.3) before it, each byte timed where it lies in its
  pack (equation 2-21), so padding after a packet does not count;
- no buffer holds more than its size, counting each packet's bytes from its SCR and the access
  units decoded by then; a sub-stream header leaves with the last access unit of its packet;
- the coded PTSs of an audio stream are at most 0.7 s apart (§2.7.4) when its frames are; every
  picture and sub-picture unit has its own.

A packet carries at most half of its stream's buffer, so the next one finds room while it is
decoded, unless only a packet of its first access unit alone, whole if the pack and buffer allow,
gets that unit in by its DTS. The packs are chosen one at a time: when the writer cannot meet the
model (a mux rate too low for the streams, a buffer too small for a burst), `write_frame` or
`finish` returns `Error::Late` with the stream and the DTS, and writes nothing of that pack; at
the very limit of the rate that can happen although another order of packs would fit. The model
covers the writer's own streams; the packets of caller packs only take their time at the mux
rate. Whether the elementary streams fit their decoders (the VBV of MPEG video) is the encoder's
to ensure. After an `Error::Io` the output may end inside a pack, so every later call returns
`Error::OutputFailed` and writes nothing.

Frames are checked before they are taken: how they start (a start code or the codec's sync word),
whole 1/600 s frames of LPCM, the size a sub-picture unit gives, a size that fits the stream's
buffer (`Error::FrameTooLarge`), timestamps from 0 to `MAX_TIMESTAMP` (2^48; written modulo 2^33),
a DTS at most `MAX_TIMESTAMP_JUMP` (ten minutes) after the largest one before it, and
`MAX_QUEUED_BYTES` (256 MiB) held at most (`Error::QueueFull`). A refused frame writes nothing.
That a coded video or audio frame is complete is not checked: the caller passes whole frames.
`Error::Late` and `Error::Io` from `write_frame` come after the frame was taken, and can be about
an earlier one: do not pass the frame again.

`Config::default()`: 10.08 Mbit/s, 2048-byte packs, 0.7 s of buffering, one bound per stream id,
no lock flags, the end code, no pack records. Default buffer sizes: 227 KiB for video (the VBV of
MPEG-2 Main Profile at Main Level and 1/750 s of its rate, §2.5.2.4), 4 KiB for MPEG audio (the
CSPS bound, §2.7.9), 64 KiB shared by the private stream 1 sub-streams.

Gaps: no program stream map or directory, so no H.264, HEVC or AAC; no MPEG-1 system streams;
no constant bit rate (fixed_flag 0); no CSPS (CSPS_flag 0); no navigation data; DTS frames may
span packets (DVD-Video keeps each in one); the demuxer reports the end code at the end of a file
as a resync (#4674).

Specifications: ITU-T H.222.0 | ISO/IEC 13818-1 (2000, second edition) §2.4.3.6-2.4.3.7 (PES
packets, P-STD_buffer_size, stuffing), §2.5.2 (P-STD), §2.5.3 (pack header, system header, end
code), §2.7.1, §2.7.4, §2.7.5, §2.7.7, §2.7.8 and §2.7.9; ITU-T H.262 (2000) Tables 8-13 and
8-14 for the default video buffer; for audio frame durations, ISO/IEC 11172-3 §2.4.2.3 and
ISO/IEC 13818-3 (MPEG audio), ATSC A/52 §5.3-5.4 (AC-3 fscod and bsid) and ETSI TS 102 114
§5.3.1 (DTS core NBLKS and SFREQ). DVD-Video conventions from public descriptions: the
sub-stream ids of private stream 1, the audio sub-stream header (frame count, first access unit
pointer) and the LPCM header (MPUCoder's "DVD-Video Information" pages and the DVD-Video
information pages of dvd.sourceforge.net), 2048-byte packs, and the 53 220-byte sub-picture
buffer.

Tests: `tests/mpegts_ps_mux.rs` reads the output back with the demuxer (every frame's bytes and
timestamps, the LPCM format, timestamps past the 33-bit wrap), checks every pack, system header
and PES header against the syntax with an independent reader (`tests/mpegts_mux/ps.rs`), and
replays the decoder model from the written bytes: SCRs against the mux rate and 0.7 s, each
access unit in by its DTS and not before `max_delay`, each buffer within its size. It checks the
sub-stream headers' frame counts, pointers and LPCM fields, caller packs before each GOP with
the pack records, a rate too low (`Error::Late`), programs that only just fit a low rate (padding
after a packet, a packet that goes first, a frame over half its buffer, two frames in one pack,
padding over a gap, a caller pack before its frame), an audio frame after a gap, padding packs
over gaps, refused settings, frames and caller packs, damaged caller packs (`hostile::hammer`,
with the output of those taken read back), no output after a failed write, and random programs,
rates, pack sizes and timelines (proptest). `tests/oracle_mpegts_ps_mux.rs` writes ffmpeg-made MPEG-2
video, AC-3 and MP2 with LPCM: ffprobe reads every stream, every picture's PTS and DTS and every
audio frame's PTS and size, and ffmpeg decodes the file, also with navigation-style caller packs,
without an error and the LPCM to the samples written.

## `mxf`

A clean-room MXF demuxer and writer from FilmCraft's `filmcraft-mxf` (storytold/filmcraft@4bec22b):
OP1a and OP-Atom, index tables, AVC / VC-3 / ProRes / MPEG-2 pictures and PCM sound. No GPL/LGPL
code (FFmpeg, libMXF, bmx, MXFLib) was consulted; FFmpeg is a fixture generator and test oracle
only. One dependency: `jiff`, for the calendar dates the writer stores.

### Specifications

Implemented from the SMPTE documents (editions used):

| Document | Edition | Used for |
|---|---|---|
| SMPTE ST 336 | 2017 | KLV coding: 16-byte UL keys, BER lengths |
| SMPTE ST 377-1 | 2011 (+ Amd 1:2012) | partitions, primer pack, header metadata sets and local tags, index table segments, random index pack, run-in |
| SMPTE ST 378 | 2004 | OP1a |
| SMPTE ST 390 | 2011 | OP-Atom |
| SMPTE ST 379-1 / 379-2 | 2009 / 2010 | generic container: content packages, element keys, frame / clip wrapping |
| SMPTE ST 381-1 | 2005 | MPEG video mapping (MPEG-2 identified, MPEG video descriptor) |
| SMPTE ST 381-3 | 2013 | AVC byte-stream mapping and AVC sub-descriptor |
| SMPTE ST 382 | 2007 | AES3 and Broadcast Wave audio mapping (wave / AES3 descriptors) |
| SMPTE ST 331 | 2011 | element data of 8-channel AES3 sound (D-10) |
| SMPTE ST 386 | 2004 | D-10 (IMX) mapping: container label, sound element type |
| SMPTE ST 2019-4 | 2009 | VC-3 (DNxHD / DNxHR) mapping |
| SMPTE RDD 44 | 2017 | Apple ProRes mapping |
| Adobe CinemaDNG Image Data Format Specification | 1.0.0.0 (September 2009), §7 | CinemaDNG in MXF: frame-wrapped DNG picture elements (element type 42h), the essence container labels for CFA / LinearRaw content, RGBA descriptor; the labels are the specification's **provisional** values from Adobe's experimental range (byte 9 = 0Fh), not SMPTE-registered |
| SMPTE RP 224 / RP 210 | registers | labels: data definitions, picture coding, essence containers, operational patterns; property labels of the primer pack (writer) |
| SMPTE ST 330 | 2011 | basic UMIDs of the written packages |

### Reading a file

```rust
use craft_media::mxf::{TrackKind, open};

let mxf = open(&file)?; // any ByteSource
println!("{} {:?}", mxf.operational_pattern.name(), mxf.timecode.map(|t| t.format()));
let v = mxf.track_of_kind(TrackKind::Picture).unwrap();
let t = &mxf.tracks[v];
let key = t.sync_before(t.sample_at(42).unwrap()); // stored index of the random-access picture
let bytes = mxf.read_sample(&file, v, key)?; // one edit unit's essence
let a = mxf.track_of_kind(TrackKind::Sound).unwrap();
let pcm = mxf.read_pcm(&file, a, 48_000, 1920)?; // planar f32, sample-exact
```

- **Open.** The header partition pack is found in the run-in (≤ 64 KiB). Every KLV packet is then
  walked (keys and lengths only; essence values are skipped, never read): partition packs, primer
  packs, header metadata local sets, index table segments, fill, and generic-container elements
  (system items are ignored). A lost KLV sync resynchronises on the next partition pack; a
  truncated file keeps everything before the cut (a truncated frame-wrapped picture is dropped,
  clip-wrapped essence keeps its whole edit units).
- **Metadata.** The header metadata of the most complete partition is used (closed complete >
  open complete > closed > open; later partitions win ties, so the footer's final durations are
  preferred). Dynamic local tags resolve through the primer pack (e.g. `SubDescriptors`).
- **Tracks.** Material package picture/sound tracks → source clip → file package track (track
  number, edit rate, origin) → descriptor (a multiple descriptor's sub-descriptor by
  `LinkedTrackID`). Without a usable material package the file packages' tracks are used directly.
  Elements are matched by track number, or — when the number is 0 or does not match (some OP-Atom
  writers) — the only unclaimed element stream of the right kind.
- **Pictures.** One `Sample` per edit unit in stored order: frame wrapping (one element each) or
  clip wrapping (one element split by the index: constant `EditUnitByteCount` or VBR entries).
  Random access from index flag bit 7 (intra-only codings: every picture); without an index the
  essence is scanned (AVC IDR, MPEG-2 sequence header). Presentation order from the index temporal
  offsets (display position *n* is stored at *n* + `TemporalOffset[n]`). When the index marks B
  pictures but has no temporal offsets (FFmpeg-written AVC), `needs_reorder` is set: the caller
  orders by the bitstream (the AVC picture order counts).
- **Codecs.** From the picture essence coding label, then the essence container label, then the
  essence bytes: AVC / AVC-Intra, VC-3, ProRes (profile from the label), MPEG-2,
  MPEG-4 visual, JPEG 2000, DV, uncompressed, CinemaDNG (the CinemaDNG container labels, the
  registered MXF-GC TIFF/EP container and TIFF/EP picture coding labels, a 42h picture element
  type, or a TIFF header with the DNGVersion tag at the start of the essence; the DNG pictures
  themselves are decoded by `craft-raw`).
- **Sound.** PCM chunks (frame- or clip-wrapped) with sample counts; `read_pcm` decodes
  little-endian 8/16/24/32-bit PCM (wave / AES3 descriptors) and ST 331 AES3 elements (D-10).
- **Timecode.** The material package timecode component (start frame count, rounded base,
  drop frame), falling back to the file package's; `Timecode::format` gives `HH:MM:SS:FF` /
  `HH:MM:SS;FF`.

Not supported: OP1b/OP2x+ edit lists beyond the first source clip, external essence (OP-Atom
material packages whose other tracks live in other files are opened track by track), partial or
encrypted essence (ST 429-6), and descriptive metadata (parsed sets are ignored).

`Codec::codec_id()` and `EssenceTrack::codec_params()` give the crate-wide `CodecId` /
`CodecParams`: AVC is `H264`, VC-3 is `Dnxhd`, PCM and AES3 element data are `Pcm`; JPEG 2000, DV
and uncompressed pictures have no identifier. The size is the displayed frame, sound gets its
sample rate, channels and (for plain PCM) the little-endian `PcmFormat`. MXF essence carries its
configuration in band, so `extradata` is empty.

Limits, each with a test: a run-in of at most 65 535 bytes before the header partition pack, a
metadata or index value of at most 64 MiB (larger is refused before it is read) and 256 MiB of
them in all, 16 MiB scanned
for the next partition pack after a lost KLV sync, an index position that cannot make a sparse
table, at most 256 sound channels (8 in an AES3 element), a PCM block alignment of at most 4096
bytes, and a sound request of at most 2²⁴ samples past the stored essence.

### Writing a file

```rust
use craft_media::mxf::*;

let ids = PackageIds::from_seed("unique seed (path + time)", "Clip name"); // material + file UMIDs
let mut cfg = WriterConfig::new(Pattern::Op1a, Rational::new(25, 1), ids);
cfg.picture = Some(PictureDesc::new(PictureCoding::Vc3 { cid: 1272 }, 1920, 1080));
cfg.sound = vec![SoundDesc { sample_rate: 48_000, channels: 2, bits: 24 }];
cfg.timecode = Some(StartTimecode { frames: 90_000, rate: Rational::new(25, 1), drop_frame: false });
cfg.company = "My company".into(); // `craft-media` unless set, like `product`
let mut w = MxfWriter::new(std::io::BufWriter::new(std::fs::File::create("out.mxf")?), cfg)?;
w.push_picture(&frame_bytes, FrameInfo::intra())?; // stored order; AVC: key / P / B + display position
w.push_sound(0, &interleaved_le_pcm)?; // any chunking: content packages are cut per edit unit
w.finish()?;
```

- **Streaming.** Any `Write + Seek` sink. `new` writes the header partition (open, incomplete,
  durations unknown) and a body partition; essence follows as it is pushed; `finish` writes the
  footer partition (closed, complete header metadata with the final durations and the index table
  segments), the random index pack, then rewrites the header partition pack and header metadata in
  place (the metadata's size does not depend on the durations; a reserved fill item absorbs any
  difference) and the body partition pack's footer offset. Only the index entries (11 bytes per
  edit unit, plus 4 per sound slice) are kept in memory.
- **OP1a** (ST 378): one content package per edit unit, frame wrapping (ST 379-1): the picture
  element then one element per sound track. Sound is buffered and cut into edit units exactly
  (`floor((n+1)·rate·den/num) − floor(n·rate·den/num)` samples: 1601/1602 at 29.97). Pictures
  without their sound yet wait; `finish` pads the last units' sound with silence. A multiple
  descriptor with one sub-descriptor per track (linked track ids), the "multiple wrappings"
  container label.
- **OP-Atom** (ST 390, Avid style): exactly one essence track per file, clip-wrapped (one element
  with a 9-byte BER length patched by `finish`). Several atom files of one clip can share the
  material package UMID with distinct track ids (`WriterConfig::first_track_id`). Sound files may
  use the sample rate as the edit rate (a constant-bytes index) or the frame rate (VBR entries).
- **Index tables** (ST 377-1 §11): VBR entries per edit unit — stream offset (from the first
  essence byte; clip-wrapped: from the element value), key-frame offset, flags (`0x80` random
  access, `0xC0` AVC IDR with its parameter sets, `0x22` P, `0x33` B) and temporal offsets from the
  display positions (`TO[d] = stored(d) − d`); a delta entry and a slice per sound element. Split
  into segments of at most ~60 KB (the entry array is a 2-byte-length local set item).
- **Metadata.** Preface, identification (company / product / version / modification date),
  content storage, essence container data (BodySID 1, IndexSID 2), material and file packages
  (`PackageIds`: UMIDs and names) with a timecode track (start, rounded base, drop frame) and one
  timeline track per essence (source clip → file package track; track numbers = element keys),
  CDCI picture descriptors (size, aspect ratio, depth, subsampling, black / white / range, BT.709 /
  BT.2020 PQ / HLG colour labels, coding label) and wave audio descriptors.
- **Mappings.** VC-3 (ST 2019-4: coding label `…71 cc` from the compression id, container `02 11`,
  element types 0x0C / 0x0D), ProRes (RDD 44: coding label profile byte, container `02 1C`),
  AVC byte stream (ST 381-3: container `02 10 60`, coding label from `profile_idc`; Annex B access
  units with in-band SPS / PPS — the AVC sub-descriptor is not written), Broadcast Wave PCM
  (ST 382: container `02 06 01/02`, element types 0x01 / 0x02), CinemaDNG (frame-wrapped DNG
  datasets, element type 0x42, the provisional container label `0F 0A 0D 0B 02 7F 01/02 00`, an
  RGBA descriptor with pixel layout and reference levels of the decoded 16-bit RGB picture and no
  coding label; OP-Atom is refused because it is clip-wrapped here and DNG datasets cannot be).
- `write_opatom_pcm(&OpAtomPcm, &[i32])` builds a complete in-memory OP-Atom PCM file (AAF media
  consolidation); `encode_pcm` interleaves planar f32 as little-endian PCM.

### Differences from `filmcraft-mxf`

- `ByteSource` is `craft_media::ByteSource`.
- `WriterConfig::new` sets `company` and `product` to `craft-media` (FilmCraft: `FilmCraft`) and
  `version` to this crate's. Apps set their own; `write_opatom_pcm_as` takes them for the
  in-memory OP-Atom PCM writer (`write_opatom_pcm` writes the defaults). The identification
  set's product UID is derived from `"<product> MXF writer"`, so `company` and `product` of
  `FilmCraft` with FilmCraft's version string write the bytes `filmcraft-mxf` wrote.
- Everything read while opening (partition packs, primers, metadata sets, index segments) shares
  a budget of 256 MiB; past it the file is refused. `filmcraft-mxf` bounded each value only.
- `EssenceTrack::sync_before` returns 0 for a track without picture samples (a sound track); it
  indexed an empty table and panicked.
- `Timecode::format` saturates for a drop-frame start near `i64::MAX`; it overflowed (a panic in
  a debug build).
- `Error` is `#[non_exhaustive]`; `Codec::codec_id()` and `EssenceTrack::codec_params()` are new.

### Tests

Synthetic OP1a files (temporal offsets, key flags, PCM, timecode), writer output read back (OP1a
with two sound tracks, 29.97 sound per edit unit, long-GOP AVC index, OP-Atom picture and PCM,
multi-segment index), truncation and mutation, and `hostile_tests.rs`: every metadata item, index
item and partition pack field set to extreme values, KLV lengths that lie, and the parsers on
arbitrary bytes. `tests/oracle_mxf.rs`: eight ffmpeg-written files (OP1a H.264 with and without B
pictures, DNxHR, ProRes, MPEG-2; OP-Atom DNxHR and PCM; D-10) compared with ffprobe's packets and
ffmpeg's decoded sound sample for sample; and files written by `MxfWriter` from the same essence,
which ffprobe must describe like their source and ffmpeg must decode to the same pictures and
sound.

## `vmd`

A clean-room demuxer for Sierra VMD (Video and Music Data), the video format of Sierra's and
Coktel Vision's 1990s games (Phantasmagoria, Gabriel Knight 2, Shivers, …). There is no official
specification; it is written from the public description at
<https://wiki.multimedia.cx/index.php/VMD>.

```rust
use craft_media::vmd::{FrameKind, open};

let file = open(&bytes)?;                    // header and table of contents
let (num, den) = file.frame_rate();          // pictures a second, as a fraction
for (i, frame) in file.frames.iter().enumerate() {
    let data = file.read_frame(&bytes, i)?;  // one frame's data, read on demand
    match frame.kind {
        FrameKind::Video { new_palette, .. } => { /* file.picture_rect(i), craft_video::vmd */ }
        FrameKind::Audio { flags } => { /* craft_audio::vmd */ }
        FrameKind::Other(_) => {}
    }
}
```

- A file is a sequence of blocks, one picture period each (`Frame::block`). A block holds the
  same number of frames in every block; a block with no picture has a frame of no data or of
  type 0 in its place, and the picture stays as it was.
- `frame_rate()`: a file with sound plays one block of sound a picture (sample rate over block
  length); a file without plays 10 pictures a second.
- Timing: the video frame of block `n` is shown at picture period `n`. Sound is one continuous
  stream from the first picture on: decode the sound frames in file order and play the samples
  end to end. The first sound frame holds many blocks (28 in most Phantasmagoria files), loaded
  ahead by the player, so a later sound frame is heard that much later than the block it is
  stored in, and the sound outlasts the pictures.
- `video_params()` and `audio_params()` return `CodecParams` with `CodecId::VmdVideo` and
  `CodecId::VmdAudio` and the 816-byte header as `extradata`, which is what
  `craft_video::vmd::Decoder::new` and `craft_audio::vmd::Decoder::new` take.
  `header_bytes()` is the same header.
- `picture_rect(index)` places a video frame's update in the picture. Frame coordinates are
  screen coordinates; a frame as large as the picture that is not at the screen's corner gives
  the picture's position from then on, as ffmpeg was seen to do. A frame with no rectangle in
  the picture can still carry a palette (`craft_video::vmd::Decoder::decode_palette`).

Gaps: only the 816-byte header is read. The later Coktel Vision revisions with a longer header
or one without a palette are refused (`Error::NotVmd`). Files with 16-bit, 24-bit or Indeo 3
pictures, or with IMA ADPCM sound, open, and report `CodecId::Unknown` for that stream. `sniff`
has only the two-byte header length to go by, so check the file extension too.

Tests: unit tests on files from the test kit's VMD writer (`craft_media_testkit::vmd`; ffmpeg
reads VMD but cannot write it), hostile input, and `tests/oracle_vmd.rs`, which compares the
streams and picture rate with ffprobe's.

## Containers, codecs and codec parameters

Always built, with no dependencies, so codec crates share them:

- `Container`: the file format (`Wav`, `Aiff`, `Flac`, `Mp4`, `QuickTime`, `Matroska`, `WebM`,
  `Ogg`, `Caf`, `Adts`, `MpegAudio`, `Ac3`, `Avi`, `Mxf`, `MpegTs`, `MpegPs`, `Vmd`), with `name()`.
- `CodecId`: audio and video codecs (`Aac`, `HeAac`, `Opus`, `Eac3`, `Speex`, …, `H264`, `Hevc`,
  `Av1`, `ProRes`, `Dnxhd`, `Apv`, `Theora`, `VmdVideo`, `VmdAudio`, …, `Unknown`), with `name()`, `is_audio()`,
  `is_video()`.
- `PcmFormat`: the layout of uncompressed samples, built with `PcmFormat::int(bits, signed,
  big_endian)` or `PcmFormat::float(bits, big_endian)`.
- `CodecParams`: what a decoder needs about a track, whatever its container: `codec`,
  `extradata`, `tag` (the container's four-character code, such as a ProRes profile), the audio
  fields `sample_rate`, `channels` and `pcm` (`PcmFormat`), and the video fields `width` and
  `height`. Built with `CodecParams::new(codec)` and the `with_*` methods, or by the demuxers'
  `codec_params()`, which every container returns in the same form. `extradata` follows
  Matroska's `CodecPrivate`, as ffmpeg's extradata does: the `AudioSpecificConfig` for AAC, the
  `OpusHead` for Opus (MP4's `dOps` is converted), Xiph-laced headers for Vorbis (`xiph_lace`,
  `None` for more than 256 packets), `fLaC` + metadata blocks for FLAC, the
  `avcC`/`hvcC`/`av1C`/`apvC` record for video, the 816-byte file header for VMD video and sound.

All are `#[non_exhaustive]`: new formats and fields are minor changes.

## Dolby Vision summary

`craft_media::dolby_vision` (always built) reads what a Dolby Vision decoder configuration record
says, whichever container carries it, so stream information can report it without the record or a
container feature:

- `DolbyVisionSummary::from_record(bytes)` gives the profile, level, the RPU, EL and BL present
  flags and the base layer's signal compatibility ID from a record of 5 to 24 bytes, the limits
  both container readers read with; a shorter or longer record gives `None`.
  `isobmff::DolbyVisionConfig::summary()` gives the summary of a sample entry's record, and
  `matroska::Track::dolby_vision` is that of a Matroska video track's block addition mapping (see
  [Matroska](#matroska)). It is `Copy`, with `Serialize`/`Deserialize` behind `serde`;
  craft-media-source's `VideoStreamInfo::dolby_vision` carries it.
- `base_layer()` says what the base layer shows as without the Dolby Vision metadata, as a
  `BaseLayer`: `None` (ID 0, as in profile 5, or no base layer), `Hdr10` (1), `Sdr` (2), `Hlg` (4),
  `UltraHdBlurayHdr` (6), `Reserved(id)` (3, 5, 7, 15) or `Unlisted(id)` (8 to 14).
- `base_layer_compatible()` is true only for an HDR10, SDR, HLG or Ultra HD Blu-ray HDR base
  layer. For a reserved or unlisted base layer it is false because its ID's meaning isn't published,
  not because the layer is known not to display. craft-media only reports it; refusing a stream,
  and the words an app refuses it with, are the application's.
- `BaseLayer::name()` is the base layer's English name ("HDR10 base layer", "SDR base layer",
  "HLG base layer", "Ultra HD Blu-ray HDR base layer", "no compatible base layer", "reserved base
  layer" or "unlisted base layer"), which an app uses as its translation key. Each kind has its own
  name, and every variant is named in craft-media, so an app needs no `_` arm to show one.
  `BaseLayer::NAMES` lists all seven, the keys a label can ask an app to translate, for its
  catalogue.
- `label(translate)` names the configuration the way Dolby numbers it, such as
  "8.4 (HLG base layer)": the profile, a dot, the compatibility ID, and the base layer's name in
  brackets as `translate` gives it (`String::from` keeps it English). The caption an app shows it
  under, such as "Dolby Vision", and the name's translations are the application's.

## `ByteSource`

`craft_media::ByteSource` (`len`, `read_at(offset, buf)`) is what every demuxer reads from. It is
always built, so a crate that uses only `bitstream` can name it too. `isobmff::ByteSource`,
`matroska::ByteSource`, `ogg::ByteSource`, `avi::ByteSource`, `mxf::ByteSource`, `mpegts::ByteSource` and `vmd::ByteSource` are the same trait. It is implemented for `[u8]`,
`Vec<u8>`, `&T`, `Arc<T>`, `Box<T>` and `std::fs::File` (not on wasm). `ReadSeekSource` adapts any
`Read + Seek`; it is `Send + Sync` when the reader is `Send`. Implement the trait once for a
custom source (a web `Blob`, a network range reader) to use every container with it.

`ByteSource::check_memory(bytes)` is asked before a reader allocates, and an error from it ends the
read. By default every allocation may go ahead. `craft-affinity` asks it; the containers of this crate
do not. A source that wraps another one passes the call on, as `&T`, `Arc<T>` and `Box<T>` do.

## Interleaving live streams

`craft_media::interleave::Interleaver` (always built) merges the packets of several live streams,
such as a video and an audio encoder, into the time order that `matroska::MkvWriter` and
`mpegts::mux` take. Each stream's packets are pushed with a non-decreasing `order` (a time shared
by every stream, for example the decoding time in nanoseconds), and `pop` releases them sorted by
`(order, stream)`. A packet waits only while a stream that has not ended could still send one that
sorts before it.

```rust
use craft_media::interleave::{InterleaveError, Interleaver};
use std::num::NonZeroUsize;

const MAX_HELD: NonZeroUsize = NonZeroUsize::new(4096).unwrap();
let mut il = Interleaver::new(2, 2_000_000_000).with_max_held(MAX_HELD); // 2 s of lag
il.push(0, video_dts_ns, video_packet)?;
il.push(1, audio_dts_ns, audio_packet)?;
loop {
    match il.pop() {
        Ok(Some(p)) => { /* write p.value to stream p.stream */ }
        Ok(None) => break,                             // wait for more packets
        Err(InterleaveError::Behind(stream)) => { /* that encoder is too slow: stop */ break }
        Err(e) => return Err(e.into()),
    }
}
il.end_all(); // at the end, pop releases every held packet in order
```

When the held packets span more than the lag limit, or reach the packet limit, while a stream has
nothing queued, `pop` returns `Behind` with that stream and keeps every packet. `push` refuses a
packet beyond the packet limit (`Full`), on an ended or unknown stream, or with an `order` earlier
than the stream's previous packet.

## Tests

- Unit tests cover the bit reader and writer, the box reader (64-bit, size-0, `uuid`, truncated and
  hostile sizes), hand-built `stbl` edge cases, codec configuration round trips and allocation
  guards. For Matroska: EBML integers, typed values, CRC-32, every lacing mode, codec mapping, a
  hand-built file (unknown-size Segment and Clusters, header stripping, BlockGroups, block
  additions, color and mastering metadata, Chapters, Tags, Attachments, CRC-32, Cue-less seek,
  hostile cluster timestamps, each integer element over 8 bytes) and mux-demux round trips. For Ogg (`src/ogg`): page parsing, CRC,
  packets across pages, damage resync and its read budget, lost pages, chained links and stray
  beginning-of-stream flags, the packet and header caps, the first-pages probe and its limits, the
  sequential reader against `open`, Opus timing (end trimming, hostile granules) and the codec parameters of each codec.
- `tests/roundtrip.rs`: property tests that write random multi-track files (progressive and
  fragmented) and read them back.
- `tests/fragment_cut.rs`: a fragmented file cut at every length after its `moov` opens and lists
  exactly the samples whose `moof` and bytes are in the file, also when its last `moof` gives them
  one default size, and lasts until the last of them stops being shown, also after B-frames the cut
  lost and even where `mdhd` and `mvhd` declare more; a whole file that ends with the four zero bytes
  of the QuickTime terminator keeps the durations they declare, while any other trailer shorter than
  a box header counts as a cut; damage before the end of the file still fails to open, or stays listed.
- `tests/oracle_demux.rs` and `tests/oracle_mux.rs` compare the demuxer and muxer with ffprobe and
  ffmpeg on generated fixtures in `target/fixtures/isobmff/` (`$CRAFT_MEDIA_FIXTURES_DIR`
  overrides it). Fixtures are never committed. `chapters_are_listed_by_ffprobe` checks that
  `ffprobe -show_chapters` lists the chapters the muxer writes (count, starts, ends, UTF-8 titles) in
  MP4 and MOV.
- `tests/oracle_matroska.rs` compares every packet (stream, size, keyframe flag, pts, duration),
  codec names, time bases, dimensions and audio parameters with ffprobe on fixtures in
  `target/fixtures/matroska/`: H.264+AAC, VP9+Opus WebM, FLAC, Vorbis, SRT+ASS, WebVTT WebM, Cues
  at the front, a streamed file without Cues, HEVC with HDR color, ProRes+PCM, MJPEG+AC-3, AV1.
  Seeks must land on the latest keyframe at or before the target. The muxer's laced output is read
  back by ffprobe. A damaged file must resync.
- `tests/fuzz.rs` and `tests/fuzz_matroska.rs`: deterministic mutation fuzzing; nothing may panic.
  `fuzz.rs` also walks every box of a mutated file as a container and checks that each payload
  range stays inside its parent.

ffmpeg and ffprobe are test oracles only, never linked. The helpers are in `craft-media-testkit`
(an unpublished crate, shared with craft-audio and the video crate to come). They are looked up in
`$CRAFT_MEDIA_FFMPEG` / `$CRAFT_MEDIA_FFPROBE`, then `PATH`, then common install directories. When
a tool is missing, the oracle tests print `SKIPPED` and pass; `CRAFT_MEDIA_REQUIRE_ORACLES=1` turns
a skip into a failure. CI (`.github/workflows/media.yml`) sets it and installs Ubuntu's ffmpeg.
craft-audio's oracle tests use the same variables. Generate every fixture ahead of time with
`cargo test -p craft-media --all-features -- --ignored generate_fixtures`.
