#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]
#![warn(missing_docs)]
// The docs link items of every feature; built with fewer features, those links have no target.
// CI and docs.rs build the docs with all features, where every link must resolve.
#![cfg_attr(not(all(feature = "decode", feature = "encode", feature = "peaks", feature = "dsd")), allow(rustdoc::broken_intra_doc_links))]
//! Audio file I/O and codecs for the Craft apps. Input and output are byte slices or a
//! [`craft_media::ByteSource`] (no filesystem access of its own); builds for
//! `wasm32-unknown-unknown`.
//!
//! - [`decode`], [`probe`], [`Decoder`] (streaming, seekable), [`tracks`], [`detect_container`]
//!   (feature `decode`): WAV and AIFF are read natively; AAC, ALAC, Opus, AC-3/E-AC-3,
//!   MP1/MP2/MP3 and PCM in MP4/MOV, Matroska/WebM, Ogg or raw streams, and Vorbis in Ogg, go
//!   through craft-media's demuxers and [`TrackDecoder`]; everything else (FLAC, Vorbis in
//!   Matroska, CAF, ADPCM, A-law, µ-law) through `symphonia`, which is to be replaced by native
//!   decoders. Feature `decode-native` is the same without symphonia.
//! - [`vorbis::decoder`] (feature `vorbis-decode`): the pure-Rust Vorbis I decoder, packets and Ogg files.
//! - [`encode_ogg_vorbis`] and [`vorbis::encoder`] (feature `vorbis-encode`): Ogg Vorbis files
//!   and Vorbis packets from a pure-Rust encoder, 1 to 8 channels, quality -1 to 10, with tags.
//! - [`TrackDecoder`] (any decoder feature): one track's packets from any demuxer to planar
//!   `f32` in WAV channel order.
//! - [`encode`], [`FileEncoder`]: WAV/BWF/RF64 and AIFF/AIFF-C (feature `pcm-encode`, which also
//!   gives [`wav_float_header`], [`wav_float_header_with_bwf`] and [`repair_wav`]), FLAC (feature
//!   `flac-encode`), AAC-LC and ALAC in M4A (`aac-encode`, `alac-encode`) and MP3, AC-3 and E-AC-3
//!   streams (`mp3-encode`, `ac3-encode`, `eac3-encode`), whole-buffer or incremental into any `Write + Seek`. Feature
//!   `lossless-encode` turns on WAV, AIFF and FLAC; feature `encode` turns on every format and encoder.
//! - [`PacketEncoder`] (any of `aac-encode`, `alac-encode`, `mp3-encode`, `ac3-encode`,
//!   `eac3-encode`, `opus-encode`): planar `f32` in WAV channel order to packets of AAC-LC, ALAC,
//!   MP3, AC-3, E-AC-3 or Opus, with their timing and codec configuration, for an app's own muxer.
//! - [`wav_pcm`], [`aiff_pcm`] (feature `decode-native`) and [`pcm_wav_file`], [`pcm_wav_header`],
//!   [`pcm_aiff_file`], [`pcm_aiff_header`] (feature `pcm-encode`): the integer PCM of a WAV or AIFF
//!   file bit for bit, and minimal files around such PCM, for essence embedded in other containers.
//! - [`peaks`] (feature `peaks`): min/max/RMS pyramid for waveform drawing.
//! - Codec modules for packet-level use, each with its own features: [`aac`] (`aac-decode`,
//!   `aac-encode`), [`alac`] (`alac-decode`, `alac-encode`), [`opus`] (`opus-decode`, and
//!   [`opus::encoder`] with `opus-encode`), [`ac3`] (`ac3-decode`), [`mpa`] (`mpa-decode`; `mpa-encode`: the Layer II encoder), [`mp3`]
//!   (`mp3-decode`, `mp3-encode`), [`flac`] (`flac-decode`: the frame and file decoder;
//!   `flac-encode`: the packet encoder), [`qoa`] (`qoa-decode`, `qoa-encode`: whole QOA files), [`adpcm`]
//!   (`adpcm`: IMA WAV, Microsoft, Yamaha and Flash ADPCM), [`s302m`] (`s302m`: SMPTE 302M packets),
//!   [`dsd`] (`dsd`: DSF and DSDIFF files to PCM),
//!   [`gsm`] (`gsm-decode`, `gsm-encode`: GSM 06.10 full-rate speech), [`vmd`] (`vmd-decode`:
//!   Sierra VMD sound).
//!
//! The shared types below build with no features.

#[cfg(any(feature = "aac-decode", feature = "aac-encode"))]
pub mod aac;
#[cfg(any(feature = "ac3-decode", feature = "ac3-encode", feature = "eac3-encode"))]
pub mod ac3;
#[cfg(feature = "adpcm")]
pub mod adpcm;
#[cfg(any(feature = "alac-decode", feature = "alac-encode"))]
pub mod alac;
mod buffer;
#[cfg(feature = "dsd")]
pub mod dsd;
#[cfg(any(feature = "flac-decode", feature = "symphonia"))]
mod flac_layout;
#[cfg(feature = "g722")]
pub mod g722;
#[cfg(feature = "g726")]
pub mod g726;
#[cfg(any(feature = "gsm-decode", feature = "gsm-encode"))]
pub mod gsm;
mod layout;
#[cfg(any(feature = "mp3-encode", feature = "mp3-decode"))]
pub mod mp3;
#[cfg(feature = "mpa-decode")]
pub mod mpa;
#[cfg(any(feature = "opus-decode", feature = "opus-encode"))]
pub mod opus;
#[cfg(any(
    feature = "aac-encode",
    feature = "alac-encode",
    feature = "mp3-encode",
    feature = "ac3-encode",
    feature = "eac3-encode",
    feature = "opus-encode"
))]
mod packet;
#[cfg(any(
    feature = "aac-decode",
    feature = "alac-decode",
    feature = "opus-decode",
    feature = "ac3-decode",
    feature = "mpa-decode",
    feature = "vorbis-decode",
    feature = "flac-decode"
))]
mod pcm;
#[cfg(feature = "peaks")]
pub mod peak_file;
#[cfg(feature = "peaks")]
pub mod peaks;
#[cfg(any(feature = "qoa-decode", feature = "qoa-encode"))]
pub mod qoa;
#[cfg(feature = "decode-native")]
mod read;
#[cfg(feature = "s302m")]
pub mod s302m;
#[cfg(feature = "sbc")]
pub mod sbc;
#[cfg(any(
    feature = "aac-decode",
    feature = "alac-decode",
    feature = "opus-decode",
    feature = "ac3-decode",
    feature = "mpa-decode",
    feature = "vorbis-decode",
    feature = "flac-decode"
))]
mod track;
#[cfg(feature = "ui")]
pub mod ui;
#[cfg(feature = "vmd-decode")]
pub mod vmd;
#[cfg(any(feature = "vorbis-decode", feature = "vorbis-encode"))]
pub mod vorbis;
#[cfg(any(feature = "decode-native", feature = "pcm-encode"))]
mod wav;
/// Bounded WAV/RF64 cue, adtl and XMP marker metadata, without audio decoding.
pub mod wav_markers;
#[cfg(any(
    feature = "pcm-encode",
    feature = "flac-encode",
    feature = "aac-encode",
    feature = "alac-encode",
    feature = "mp3-encode",
    feature = "ac3-encode",
    feature = "eac3-encode",
    feature = "vorbis-encode"
))]
mod write;

/// PCM WAVE and AIFF wrappers for interchange essence.
#[cfg(feature = "pcm-encode")]
pub mod essence_pcm;
/// Streaming WAVE and AIFF headers and sample packing.
pub mod pcm_export;
/// Interleaved PCM packet decoding.
pub mod pcm_interleaved;
/// Range-backed PCM WAVE access and a 16-bit PCM writer.
pub mod wav_range;
#[cfg(feature = "vorbis-encode")]
pub use write::{OGG_BITRATES, OggVorbisOptions, encode_ogg, encode_ogg_vorbis, quality_for_bitrate};

/// The FLAC packet encoder (RFC 9639), for a caller that muxes FLAC itself (into MP4, Matroska or
/// its own `.flac` writer): planar integer samples in, frames out, and the STREAMINFO to patch in
/// at the end. [`FileEncoder`] and [`encode`] write whole `.flac` files from `f32` instead.
///
/// ```
/// use craft_audio::flac::{Encoder, EncoderConfig, STREAMINFO_OFFSET};
///
/// let left: Vec<i32> = (0..48_000).map(|i| ((i as f64 * 0.05).sin() * 20_000.0) as i32).collect();
/// let right = left.clone();
/// let mut enc = Encoder::new(EncoderConfig::new(48_000, 2, 16))?;
/// let mut file = enc.header(&[]);
/// file.extend(enc.encode(&[&left, &right])?);
/// file.extend(enc.finish());
/// let at = STREAMINFO_OFFSET as usize;
/// file[at..at + 34].copy_from_slice(&enc.streaminfo());
/// assert_eq!(&file[..4], b"fLaC");
/// assert!(file.len() < 48_000 * 2 * 2 / 2); // well under half of 16-bit PCM
/// # Ok::<(), craft_audio::flac::Error>(())
/// ```
#[cfg(any(feature = "flac-encode", feature = "flac-decode"))]
pub mod flac {
    #[cfg(feature = "flac-decode")]
    pub use crate::flac_decode::{DEFAULT_MAX_VALUES, DecodeError, Decoded, Decoder, Frame, StreamInfo, decode, decode_with_limit};
    #[cfg(feature = "flac-encode")]
    pub use crate::write::flac::encoder::{Encoder, EncoderConfig, Error, STREAMINFO_OFFSET};
}
#[cfg(feature = "flac-decode")]
mod flac_decode;

pub use buffer::AudioBuffer;
/// The craft-media this crate is built with, for its containers: using it rather than a separate
/// dependency keeps the types the two crates share identical.
pub use craft_media;
pub use craft_media::{ByteSource, CodecId, CodecParams, Container, PcmFormat, ReadSeekSource};
pub use layout::{ChannelLayout, Speaker};
#[cfg(any(
    feature = "aac-encode",
    feature = "alac-encode",
    feature = "mp3-encode",
    feature = "ac3-encode",
    feature = "eac3-encode",
    feature = "opus-encode"
))]
pub use packet::{EncodedPacket, PacketEncoder};
#[cfg(feature = "decode-native")]
pub use read::SharedSource;
#[cfg(feature = "decode-native")]
pub use read::{
    DECODE_EXTENSIONS, DEFAULT_MAX_SAMPLES, DecodeOptions, Decoder, TrackInfo, decode, decode_with, detect_container, probe, probe_with, tracks,
    tracks_of,
};
#[cfg(feature = "decode-native")]
pub use read::{RawPcm, aiff_pcm, wav_pcm};
#[cfg(any(
    feature = "aac-decode",
    feature = "alac-decode",
    feature = "opus-decode",
    feature = "ac3-decode",
    feature = "mpa-decode",
    feature = "vorbis-decode",
    feature = "flac-decode"
))]
pub use track::{LOOKAHEAD_PACKETS, TrackDecoder};
#[cfg(any(
    feature = "pcm-encode",
    feature = "flac-encode",
    feature = "aac-encode",
    feature = "alac-encode",
    feature = "mp3-encode",
    feature = "ac3-encode",
    feature = "eac3-encode"
))]
pub use write::FileEncoder;
#[cfg(any(
    feature = "pcm-encode",
    feature = "flac-encode",
    feature = "aac-encode",
    feature = "alac-encode",
    feature = "mp3-encode",
    feature = "ac3-encode",
    feature = "eac3-encode",
    feature = "vorbis-encode"
))]
pub use write::{ENCODE_EXTENSIONS, encode, encode_format_for};
#[cfg(feature = "pcm-encode")]
pub use write::{WavRepair, repair_wav, wav_float_header, wav_float_header_with_bwf};
#[cfg(feature = "pcm-encode")]
pub use write::{pcm_aiff_file, pcm_aiff_header, pcm_wav_file, pcm_wav_header};

/// Errors from probing, decoding and encoding.
#[non_exhaustive]
#[derive(Debug, thiserror::Error)]
pub enum AudioError {
    /// The format, codec or option is valid but not supported.
    #[error("unsupported audio: {0}")]
    Unsupported(String),
    /// The input is corrupt or not what it claims to be.
    #[error("malformed audio: {0}")]
    Malformed(String),
    /// The input (or requested output) exceeds a size limit.
    #[error("audio too large: {0}")]
    TooLarge(String),
    /// Encoding failed (e.g. an empty buffer).
    #[error("audio encode failed: {0}")]
    Encode(String),
    /// Reading the input or writing the output failed (a source that stopped serving reads, a
    /// full disk). Bytes missing because the input is truncated are [`AudioError::Malformed`].
    #[error("audio I/O failed: {0}")]
    Io(#[from] std::io::Error),
}

/// Result alias for this module.
pub type Result<T> = std::result::Result<T, AudioError>;

// Codec errors convert into `AudioError`, so code mixing the file API with the codec modules can
// use `?` throughout: a codec's "unsupported" stays `Unsupported`, anything else in the input is
// `Malformed`, and an encoder's refusal is `Encode`.

#[cfg(any(feature = "aac-decode", feature = "aac-encode"))]
impl From<aac::Error> for AudioError {
    fn from(e: aac::Error) -> Self {
        match e {
            aac::Error::Unsupported(_) => AudioError::Unsupported(e.to_string()),
            aac::Error::InvalidSettings(_) => AudioError::Encode(e.to_string()),
            _ => AudioError::Malformed(e.to_string()),
        }
    }
}

#[cfg(feature = "opus-decode")]
impl From<opus::Error> for AudioError {
    fn from(e: opus::Error) -> Self {
        match e {
            opus::Error::Unsupported(_) => AudioError::Unsupported(e.to_string()),
            _ => AudioError::Malformed(e.to_string()),
        }
    }
}

#[cfg(feature = "ac3-decode")]
impl From<ac3::Error> for AudioError {
    fn from(e: ac3::Error) -> Self {
        match e {
            ac3::Error::Unsupported(_) => AudioError::Unsupported(e.to_string()),
            _ => AudioError::Malformed(e.to_string()),
        }
    }
}

#[cfg(any(feature = "ac3-encode", feature = "eac3-encode"))]
impl From<ac3::encoder::Error> for AudioError {
    fn from(e: ac3::encoder::Error) -> Self {
        AudioError::Encode(e.to_string())
    }
}

#[cfg(feature = "mp3-encode")]
impl From<mp3::Error> for AudioError {
    fn from(e: mp3::Error) -> Self {
        AudioError::Encode(e.to_string())
    }
}

#[cfg(feature = "flac-encode")]
impl From<flac::Error> for AudioError {
    fn from(e: flac::Error) -> Self {
        AudioError::Encode(format!("FLAC: {e}"))
    }
}

#[cfg(feature = "mpa-decode")]
impl From<mpa::Error> for AudioError {
    fn from(e: mpa::Error) -> Self {
        match e {
            mpa::Error::Unsupported(_) => AudioError::Unsupported(e.to_string()),
            _ => AudioError::Malformed(e.to_string()),
        }
    }
}

#[cfg(any(feature = "alac-decode", feature = "alac-encode"))]
impl From<alac::Error> for AudioError {
    fn from(e: alac::Error) -> Self {
        match e {
            alac::Error::Unsupported(_) => AudioError::Unsupported(e.to_string()),
            alac::Error::InvalidInput(_) => AudioError::Encode(e.to_string()),
            _ => AudioError::Malformed(e.to_string()),
        }
    }
}

#[cfg(feature = "vmd-decode")]
impl From<vmd::Error> for AudioError {
    fn from(e: vmd::Error) -> Self {
        match e {
            vmd::Error::Unsupported(_) => AudioError::Unsupported(e.to_string()),
            _ => AudioError::Malformed(e.to_string()),
        }
    }
}

#[cfg(feature = "vorbis-decode")]
impl From<vorbis::decoder::Error> for AudioError {
    fn from(e: vorbis::decoder::Error) -> Self {
        match e {
            vorbis::decoder::Error::Limit(_) => AudioError::TooLarge(e.to_string()),
            _ => AudioError::Malformed(e.to_string()),
        }
    }
}

#[cfg(feature = "opus-encode")]
impl From<opus::encoder::Error> for AudioError {
    fn from(e: opus::encoder::Error) -> Self {
        AudioError::Encode(e.to_string())
    }
}

/// The file formats [`encode`] writes. Each needs its feature: WAV and AIFF `pcm-encode`, FLAC
/// `flac-encode`, AAC `aac-encode`, ALAC `alac-encode`, MP3 `mp3-encode`, AC-3 `ac3-encode` and
/// E-AC-3 `eac3-encode`; asking for one that is not built returns [`AudioError::Unsupported`].
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum EncodeFormat {
    /// WAV / BWF, RF64 above 4 GiB.
    Wav,
    /// AIFF (integer depths) or AIFF-C `fl32` (float).
    Aiff,
    /// FLAC (integer depths).
    Flac,
    /// AAC-LC in an M4A (MP4) file, 1–8 channels at one of the 13 AAC sample rates. The edit list
    /// skips the encoder's priming and ends at the last frame, so the file decodes to the length
    /// that was written.
    Aac,
    /// Apple Lossless in an M4A (MP4) file (integer depths), 1–8 channels.
    Alac,
    /// An MP3 stream: mono or stereo at 32, 44.1 or 48 kHz, or 16, 22.05 or 24 kHz.
    Mp3,
    /// An AC-3 stream: up to 5.1 at 32, 44.1 or 48 kHz.
    Ac3,
    /// An E-AC-3 stream: up to 7.1 at 32, 44.1 or 48 kHz.
    Eac3,
    /// Ogg Vorbis, 1–8 channels at any sample rate, whole-buffer encoding only. Variable bit
    /// rate: a [`RateControl::Bitrate`] picks the quality whose nominal rate it is
    /// ([`quality_for_bitrate`]), [`RateControl::Quality`] sets it directly.
    Ogg,
}

impl EncodeFormat {
    /// Every format, in the order menus list them. Whether [`encode`] writes one depends on its
    /// feature ([`EncodeFormat::is_built`]).
    pub const ALL: &[EncodeFormat] = &[
        EncodeFormat::Wav,
        EncodeFormat::Aiff,
        EncodeFormat::Flac,
        EncodeFormat::Alac,
        EncodeFormat::Aac,
        EncodeFormat::Mp3,
        EncodeFormat::Ac3,
        EncodeFormat::Eac3,
        EncodeFormat::Ogg,
    ];

    /// The extension a new file of this format gets, lower case and without the dot: `"wav"`,
    /// `"aif"`, `"flac"`, `"m4a"` (AAC and ALAC), `"mp3"`, `"ac3"`, `"eac3"`.
    /// [`encode_format_for`] maps it back, `"m4a"` to AAC.
    pub fn extension(self) -> &'static str {
        match self {
            EncodeFormat::Wav => "wav",
            EncodeFormat::Aiff => "aif",
            EncodeFormat::Flac => "flac",
            EncodeFormat::Aac | EncodeFormat::Alac => "m4a",
            EncodeFormat::Mp3 => "mp3",
            EncodeFormat::Ac3 => "ac3",
            EncodeFormat::Eac3 => "eac3",
            EncodeFormat::Ogg => "ogg",
        }
    }

    /// The media type a file of this format is served or downloaded as.
    pub fn mime_type(self) -> &'static str {
        match self {
            EncodeFormat::Wav => "audio/wav",
            EncodeFormat::Aiff => "audio/aiff",
            EncodeFormat::Flac => "audio/flac",
            EncodeFormat::Aac | EncodeFormat::Alac => "audio/mp4",
            EncodeFormat::Mp3 => "audio/mpeg",
            EncodeFormat::Ac3 => "audio/ac3",
            EncodeFormat::Eac3 => "audio/eac3",
            EncodeFormat::Ogg => "audio/ogg",
        }
    }

    /// The container this format writes.
    pub fn container(self) -> Container {
        match self {
            EncodeFormat::Wav => Container::Wav,
            EncodeFormat::Aiff => Container::Aiff,
            EncodeFormat::Flac => Container::Flac,
            EncodeFormat::Aac | EncodeFormat::Alac => Container::Mp4,
            EncodeFormat::Mp3 => Container::MpegAudio,
            EncodeFormat::Ac3 | EncodeFormat::Eac3 => Container::Ac3,
            EncodeFormat::Ogg => Container::Ogg,
        }
    }

    /// The codec of the audio this format writes.
    pub fn codec(self) -> CodecId {
        match self {
            EncodeFormat::Wav | EncodeFormat::Aiff => CodecId::Pcm,
            EncodeFormat::Flac => CodecId::Flac,
            EncodeFormat::Aac => CodecId::Aac,
            EncodeFormat::Alac => CodecId::Alac,
            EncodeFormat::Mp3 => CodecId::Mp3,
            EncodeFormat::Ac3 => CodecId::Ac3,
            EncodeFormat::Eac3 => CodecId::Eac3,
            EncodeFormat::Ogg => CodecId::Vorbis,
        }
    }

    /// The feature that builds this format's writer.
    pub fn feature(self) -> &'static str {
        match self {
            EncodeFormat::Wav | EncodeFormat::Aiff => "pcm-encode",
            EncodeFormat::Flac => "flac-encode",
            EncodeFormat::Aac => "aac-encode",
            EncodeFormat::Alac => "alac-encode",
            EncodeFormat::Mp3 => "mp3-encode",
            EncodeFormat::Ac3 => "ac3-encode",
            EncodeFormat::Eac3 => "eac3-encode",
            EncodeFormat::Ogg => "vorbis-encode",
        }
    }

    /// Whether [`encode`] writes this format in this build (its
    /// [`feature`](Self::feature) is on): what to filter [`EncodeFormat::ALL`] by for a menu.
    pub fn is_built(self) -> bool {
        match self {
            EncodeFormat::Wav | EncodeFormat::Aiff => cfg!(feature = "pcm-encode"),
            EncodeFormat::Flac => cfg!(feature = "flac-encode"),
            EncodeFormat::Aac => cfg!(feature = "aac-encode"),
            EncodeFormat::Alac => cfg!(feature = "alac-encode"),
            EncodeFormat::Mp3 => cfg!(feature = "mp3-encode"),
            EncodeFormat::Ac3 => cfg!(feature = "ac3-encode"),
            EncodeFormat::Eac3 => cfg!(feature = "eac3-encode"),
            EncodeFormat::Ogg => cfg!(feature = "vorbis-encode"),
        }
    }

    /// The sample rates the format takes, ascending, or `None` when it has no fixed list (WAV,
    /// AIFF, FLAC and ALAC take any rate their headers can hold).
    pub fn sample_rates(self) -> Option<&'static [u32]> {
        match self {
            EncodeFormat::Aac => Some(&[7350, 8000, 11_025, 12_000, 16_000, 22_050, 24_000, 32_000, 44_100, 48_000, 64_000, 88_200, 96_000]),
            EncodeFormat::Mp3 => Some(&[16_000, 22_050, 24_000, 32_000, 44_100, 48_000]),
            EncodeFormat::Ac3 | EncodeFormat::Eac3 => Some(&[32_000, 44_100, 48_000]),
            EncodeFormat::Wav | EncodeFormat::Aiff | EncodeFormat::Flac | EncodeFormat::Alac | EncodeFormat::Ogg => None,
        }
    }

    /// The most channels a file of this format holds. A WAV's frame size is a 16-bit field, so it
    /// holds 65535 / bytes per sample: 32767 at 16 bits (the count given here), 21845 at 24 and
    /// 16383 at 32; [`EncodeOptions::check`] answers for the depth chosen.
    pub fn max_channels(self) -> u16 {
        match self {
            EncodeFormat::Wav | EncodeFormat::Aiff => 32_767,
            EncodeFormat::Flac | EncodeFormat::Aac | EncodeFormat::Alac | EncodeFormat::Eac3 | EncodeFormat::Ogg => 8,
            EncodeFormat::Ac3 => 6,
            EncodeFormat::Mp3 => 2,
        }
    }

    /// The speaker layouts of a format that has a fixed set of them, as WAV masks, for a channel
    /// count: one each for AAC, ALAC and MP3, one per coding mode for AC-3 and E-AC-3. Empty for a
    /// count the format has not, and for WAV, AIFF and FLAC, which have no such set.
    pub(crate) fn layout_masks(self, channels: u16) -> &'static [u32] {
        let per_count: &[&[u32]] = match self {
            // Channel configurations 1–6, the 6.1 program config element, and configuration 7
            // (7.1 with a front pair left and right of centre).
            EncodeFormat::Aac => &[&[0x4], &[0x3], &[0x7], &[0x107], &[0x607], &[0x60F], &[0x70F], &[0xFF]],
            // Apple's layout tags for 1–8 channels, surrounds as back speakers.
            EncodeFormat::Alac => &[&[0x4], &[0x3], &[0x7], &[0x107], &[0x37], &[0x3F], &[0x13F], &[0xFF]],
            EncodeFormat::Mp3 => &[&[0x4], &[0x3]],
            // The Vorbis I §4.3.9 layouts for 1–8 channels (6.1 with a back centre and sides, 7.1
            // with sides and backs), written in Vorbis order.
            EncodeFormat::Ogg => &[&[0x4], &[0x3], &[0x7], &[0x33], &[0x37], &[0x3F], &[0x70F], &[0x63F]],
            // The coding modes 1/0 to 3/2 with and without an LFE, by channel count.
            EncodeFormat::Ac3 => &[&[0x4], &[0x3, 0xC], &[0x7, 0x103, 0xB], &[0x107, 0x603, 0xF, 0x10B], &[0x607, 0x10F, 0x60B], &[0x60F]],
            // The same, and 7.1 with backs and sides.
            EncodeFormat::Eac3 => {
                &[&[0x4], &[0x3, 0xC], &[0x7, 0x103, 0xB], &[0x107, 0x603, 0xF, 0x10B], &[0x607, 0x10F, 0x60B], &[0x60F], &[], &[0x63F]]
            }
            EncodeFormat::Wav | EncodeFormat::Aiff | EncodeFormat::Flac => &[],
        };
        usize::from(channels).checked_sub(1).and_then(|i| per_count.get(i)).copied().unwrap_or_default()
    }

    /// The speaker layouts a format with a fixed set of them has for `channels` channels: one for
    /// AAC, ALAC and MP3, one per coding mode for AC-3 and E-AC-3; empty when the format cannot
    /// hold that many channels. `None` for WAV, AIFF and FLAC, which take any layout. Audio in
    /// another layout has to be rearranged into one of these before it is written.
    ///
    /// ```
    /// use craft_audio::{ChannelLayout, EncodeFormat};
    ///
    /// assert_eq!(EncodeFormat::Aac.fixed_layouts(6), Some(vec![ChannelLayout::SURROUND_5_1_SIDE]));
    /// assert_eq!(EncodeFormat::Mp3.fixed_layouts(6), Some(vec![]));
    /// assert_eq!(EncodeFormat::Wav.fixed_layouts(6), None);
    /// ```
    pub fn fixed_layouts(self, channels: u16) -> Option<Vec<ChannelLayout>> {
        match self {
            EncodeFormat::Wav | EncodeFormat::Aiff | EncodeFormat::Flac => None,
            _ => Some(self.layout_masks(channels).iter().map(|&mask| ChannelLayout::from_mask(mask)).collect()),
        }
    }

    /// Whether the format holds audio with `layout`: for WAV, AIFF and FLAC any layout of up to
    /// [`max_channels`](Self::max_channels) channels, for the others one of
    /// [`fixed_layouts`](Self::fixed_layouts), where side and back surrounds stand for each other
    /// in a layout with one surround pair.
    pub fn supports_layout(self, layout: &ChannelLayout) -> bool {
        match self {
            EncodeFormat::Wav | EncodeFormat::Aiff | EncodeFormat::Flac => (1..=self.max_channels()).contains(&layout.channels()),
            _ => self.layout_masks(layout.channels()).iter().any(|&mask| layout::channel_map(mask, None, layout).is_some()),
        }
    }

    /// Whether the format takes [`RateControl::Quality`]: AAC and Ogg Vorbis. The other lossy
    /// formats are written at a constant bit rate only.
    pub fn supports_quality(self) -> bool {
        matches!(self, EncodeFormat::Aac | EncodeFormat::Ogg)
    }

    /// Whether the format loses audio: AAC, MP3, AC-3 and E-AC-3. These take
    /// [`EncodeOptions::rate_control`] and ignore the bit depth and dither.
    pub fn is_lossy(self) -> bool {
        matches!(self, EncodeFormat::Aac | EncodeFormat::Mp3 | EncodeFormat::Ac3 | EncodeFormat::Eac3 | EncodeFormat::Ogg)
    }
}

/// How a lossy format spends bits ([`EncodeOptions::rate_control`]).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum RateControl {
    /// A constant bit rate in bits per second, for all channels together. A format with a fixed
    /// set of rates (MP3, AC-3) uses the highest one not above it; a rate outside what the
    /// stream can carry is moved to the nearest one inside. AAC is written at 6 kbit/s or a
    /// quarter of the sample rate per channel at least: from about half of that down its encoder
    /// codes silence. Vorbis takes 64–500 kbit/s and writes the quality whose nominal rate that is
    /// ([`quality_for_bitrate`]); its rate varies with the audio.
    Bitrate(u32),
    /// A constant quality from 0.0 (smallest) to 1.0 (best), at whatever bit rate each frame
    /// needs. AAC and Vorbis (0.0 is Vorbis quality -1, 1.0 quality 10); values outside the range
    /// are clamped, and NaN is an error.
    Quality(f32),
}

/// Stored sample representation.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum SampleFormat {
    /// Integer PCM, 1-8 bits.
    Int8,
    /// Integer PCM, 9-16 bits.
    Int16,
    /// Integer PCM, 17-24 bits.
    Int24,
    /// Integer PCM, 25-32 bits.
    Int32,
    /// 32-bit IEEE float.
    Float32,
    /// 64-bit IEEE float.
    Float64,
    /// A lossy codec (MP3, AAC, Vorbis, ...): no fixed bit depth.
    Compressed,
}

/// The 64-byte EBU Tech 3285 UMID field, in SMPTE wire order.
/// A basic identifier uses a zero source pack. Extended identifiers retain all 64 bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct BwfUmid {
    /// The first 32 bytes, including the UMID label, length, instance and material number.
    pub identifier: [u8; 32],
    /// The extended UMID's source pack, or zero padding for a basic identifier.
    pub source_pack: [u8; 32],
}

impl BwfUmid {
    /// Wrap a newly assigned UUID (network byte order) in a basic SMPTE ST 330 UMID.
    /// The caller supplies a fresh material UUID for each new managed representation.
    pub fn from_material_uuid(uuid: [u8; 16]) -> Self {
        let mut identifier = [0; 32];
        identifier[..16].copy_from_slice(&[6, 10, 43, 52, 1, 1, 1, 5, 1, 1, 15, 0x20, 0x13, 0, 0, 0]);
        identifier[16..].copy_from_slice(&uuid);
        Self { identifier, source_pack: [0; 32] }
    }
}

/// Broadcast Wave (`bext`) metadata.
///
/// `#[non_exhaustive]`: build it with `BwfInfo::default()` and the `with_*` methods.
#[non_exhaustive]
#[derive(Debug, Clone, Default, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct BwfInfo {
    /// Embedded UMID when supplied by the originator (BWF version 1 and later).
    #[cfg_attr(feature = "serde", serde(default, skip_serializing_if = "Option::is_none"))]
    pub umid: Option<Box<BwfUmid>>,
    /// `Description` (up to 256 bytes).
    pub description: String,
    /// `Originator` (up to 32 bytes).
    pub originator: String,
    /// `OriginatorReference` (up to 32 bytes).
    pub originator_reference: String,
    /// `yyyy-mm-dd`.
    pub origination_date: String,
    /// `hh:mm:ss`.
    pub origination_time: String,
    /// Sample count since midnight of the first sample (the timestamp Pro Tools spots to).
    pub time_reference: u64,
}

impl BwfInfo {
    /// Set a basic or extended UMID for the managed output file.
    pub fn with_umid(mut self, umid: BwfUmid) -> Self {
        self.umid = Some(Box::new(umid));
        self
    }

    /// Sets `description`.
    pub fn with_description(mut self, description: impl Into<String>) -> Self {
        self.description = description.into();
        self
    }

    /// Sets `originator`.
    pub fn with_originator(mut self, originator: impl Into<String>) -> Self {
        self.originator = originator.into();
        self
    }

    /// Sets `originator_reference`.
    pub fn with_originator_reference(mut self, reference: impl Into<String>) -> Self {
        self.originator_reference = reference.into();
        self
    }

    /// `date` as `yyyy-mm-dd`, `time` as `hh:mm:ss`.
    pub fn with_origination(mut self, date: impl Into<String>, time: impl Into<String>) -> Self {
        (self.origination_date, self.origination_time) = (date.into(), time.into());
        self
    }

    /// Sets `time_reference`.
    pub fn with_time_reference(mut self, time_reference: u64) -> Self {
        self.time_reference = time_reference;
        self
    }
}

/// What `probe` learns about a file without decoding all of it.
///
/// `#[non_exhaustive]`: fields may be added, so it is only built by this crate.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct AudioInfo {
    /// The file format around the audio.
    pub container: Container,
    /// The codec of the audio track ([`CodecId::Pcm`] for uncompressed audio).
    pub codec: CodecId,
    /// The stored sample representation.
    pub sample_format: SampleFormat,
    /// The decoded sample rate (for HE-AAC, the rate after spectral band replication).
    pub sample_rate: u32,
    /// Decoded channel count.
    pub channels: u16,
    /// Which speaker each decoded channel feeds. Decoded audio is in WAV channel order when the
    /// layout is ordered.
    pub layout: ChannelLayout,
    /// Length in frames (samples per channel), after container trimming.
    pub frames: u64,
    /// Broadcast Wave metadata from a WAV `bext` chunk.
    pub bwf: Option<BwfInfo>,
    /// Packets that were damaged or failed to decode and were replaced by concealment (silence of
    /// their length), and runs of FLAC frames lost to a failed checksum, counted as audio is decoded: by [`decode`] for the whole file, and so far by
    /// a [`Decoder`]. 0 from [`probe`] when it read only headers.
    pub damaged: u64,
    /// How a raw stream of self-delimiting frames (MP1, MP2 or MP3, ADTS AAC, AC-3 or E-AC-3)
    /// ends after its last whole frame, for callers that check files: playback, `frames` and
    /// `damaged` do not depend on it. `None` for other containers, for streams decoded through
    /// symphonia, and when reading the end of the file failed.
    pub stream_end: Option<StreamEnd>,
}

/// Where a raw stream's last whole frame ends, and what the bytes after it hold. The bytes after
/// the last whole frame are not decoded, except when the tags after a frame cut short are long
/// enough to stand in for its missing bytes: that frame still plays and counts.
///
/// `#[non_exhaustive]`: fields may be added, so it is only built by this crate.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct StreamEnd {
    /// The byte offset just past the last whole frame.
    pub frames_end: u64,
    /// What the bytes from `frames_end` to `tags_start` hold.
    pub tail: StreamTail,
    /// The byte offset where the tags recognized at the end of the file start (an APEv2 tag, then
    /// an ID3v1 tag); the file's length when there are none.
    pub tags_start: u64,
}

/// What lies between a raw stream's last whole frame and the tags at the end of the file.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum StreamTail {
    /// Nothing: the last whole frame ends where the tags, or the file, do.
    Empty,
    /// A frame header at [`StreamEnd::frames_end`] that declares `declared` bytes, of which only
    /// `available` are left: the stream was cut short.
    CutShortFrame {
        /// The frame's length, as its header gives it.
        declared: u64,
        /// The bytes left for it.
        available: u64,
    },
    /// Only zero bytes, as padding.
    Zeros,
    /// Bytes that are none of these.
    Unknown,
}

impl AudioInfo {
    /// Info for a stream with `layout`'s channels and no BWF metadata.
    #[cfg(feature = "decode-native")]
    pub(crate) fn new(
        container: Container,
        codec: CodecId,
        sample_format: SampleFormat,
        sample_rate: u32,
        layout: ChannelLayout,
        frames: u64,
    ) -> AudioInfo {
        let channels = layout.channels();
        AudioInfo { container, codec, sample_format, sample_rate, channels, layout, frames, bwf: None, damaged: 0, stream_end: None }
    }

    /// Duration in seconds.
    pub fn duration_secs(&self) -> f64 {
        if self.sample_rate == 0 { 0.0 } else { self.frames as f64 / f64::from(self.sample_rate) }
    }
}

/// Bit depth for `encode`.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum BitDepth {
    /// 16-bit integer.
    Int16,
    /// 24-bit integer.
    Int24,
    /// 32-bit integer.
    Int32,
    /// Preserve finite samples, including values above full scale; map NaN to 0 and infinities to ±1.
    Float32,
}

/// Options for `encode` and `FileEncoder`.
///
/// `#[non_exhaustive]`: build it with [`EncodeOptions::new`] and the `with_*` methods.
///
/// ```
/// use craft_audio::{BitDepth, EncodeFormat, EncodeOptions};
///
/// let opts = EncodeOptions::new(EncodeFormat::Flac).with_bit_depth(BitDepth::Int16).with_dither(true);
/// assert_eq!(opts.format, EncodeFormat::Flac);
/// ```
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct EncodeOptions {
    /// Output file format.
    pub format: EncodeFormat,
    /// Sample depth to write (ignored by the lossy formats).
    pub bit_depth: BitDepth,
    /// Add TPDF dither when quantizing to an integer depth (ignored by the lossy formats).
    pub dither: bool,
    /// Write a BWF `bext` chunk (WAV only; ignored for other formats).
    pub bwf: Option<BwfInfo>,
    /// The speaker layout to record, for layouts a channel count alone cannot identify (5.1 with
    /// side vs back surrounds, 7.0 vs 6.1, Ambisonics as [`ChannelLayout::unordered`]). `None` is
    /// the usual layout for the channel count. WAV stores it as `dwChannelMask`, FLAC as a
    /// `WAVEFORMATEXTENSIBLE_CHANNEL_MASK` comment when decoders would assume another layout for
    /// the count (they read 5 and 6 channels with side surrounds and 7 as 6.1 with sides, so the
    /// usual layouts for those counts get one; see the README's limits); AIFF has a fixed channel
    /// order and ignores it. It must have as many channels as the audio.
    ///
    /// AAC, ALAC, MP3, AC-3 and E-AC-3 store channels in their own order, so here the layout says
    /// which speaker each channel of the audio (in WAV order) is, and the channels are reordered
    /// to match. Each of these formats has a fixed set of layouts (AAC and ALAC one per channel
    /// count, AC-3 one per coding mode); a layout outside it is [`AudioError::Unsupported`]. Side
    /// and back surrounds are taken as the same pair where the format has only one.
    pub layout: Option<ChannelLayout>,
    /// Write WAV in the RF64 layout even below 4 GiB (WAV only; ignored for other formats).
    pub force_rf64: bool,
    /// The bit rate or quality of a lossy format (ignored by the others). `None` is a constant
    /// 64 kbit/s per channel for AAC, 96 kbit/s per channel for MP3, and 96 kbit/s per
    /// full-bandwidth channel (the LFE not counted) for AC-3 and E-AC-3, moved to the nearest rate
    /// the stream can carry.
    pub rate_control: Option<RateControl>,
}

impl EncodeOptions {
    /// Options for `format`: 24-bit, no dither, no BWF chunk, the usual layout, the format's
    /// default bit rate.
    pub fn new(format: EncodeFormat) -> Self {
        Self { format, bit_depth: BitDepth::Int24, dither: false, bwf: None, layout: None, force_rf64: false, rate_control: None }
    }

    /// Sets `format`.
    pub fn with_format(mut self, format: EncodeFormat) -> Self {
        self.format = format;
        self
    }

    /// Sets `bit_depth`.
    pub fn with_bit_depth(mut self, bit_depth: BitDepth) -> Self {
        self.bit_depth = bit_depth;
        self
    }

    /// Sets `dither`.
    pub fn with_dither(mut self, dither: bool) -> Self {
        self.dither = dither;
        self
    }

    /// Sets `bwf`.
    pub fn with_bwf(mut self, bwf: BwfInfo) -> Self {
        self.bwf = Some(bwf);
        self
    }

    /// Sets `layout`.
    pub fn with_layout(mut self, layout: ChannelLayout) -> Self {
        self.layout = Some(layout);
        self
    }

    /// Sets `force_rf64`.
    pub fn with_force_rf64(mut self, force_rf64: bool) -> Self {
        self.force_rf64 = force_rf64;
        self
    }

    /// Sets `rate_control` to a constant bit rate in bits per second ([`RateControl::Bitrate`]).
    pub fn with_bitrate(mut self, bits_per_second: u32) -> Self {
        self.rate_control = Some(RateControl::Bitrate(bits_per_second));
        self
    }

    /// Sets `rate_control` to a constant quality from 0.0 to 1.0 ([`RateControl::Quality`]).
    pub fn with_quality(mut self, quality: f32) -> Self {
        self.rate_control = Some(RateControl::Quality(quality));
        self
    }
}

impl Default for EncodeOptions {
    /// 24-bit WAV.
    fn default() -> Self {
        Self::new(EncodeFormat::Wav)
    }
}

/// The stories and trials this crate registers.
#[cfg(feature = "screen-testing")]
pub mod testing {

    #[cfg(feature = "suite")]
    craft_ui::registry!();
}

#[cfg(test)]
extern crate self as craft_audio;

#[cfg(test)]
#[path = "../tests/main.rs"]
mod integration;

// An encoder refusing its settings is an encode error, not damaged input.
#[cfg(all(test, feature = "aac-encode"))]
mod tests {
    use super::*;

    #[test]
    fn aac_encoder_settings_are_encode_errors() {
        let e = match aac::Encoder::new(aac::EncoderConfig::cbr(44_000, 2, 128_000)) {
            Err(e) => AudioError::from(e),
            Ok(_) => panic!("44 kHz is not an AAC rate"),
        };
        assert!(matches!(e, AudioError::Encode(_)), "{e}");
    }
}

/// DVD and Blu-ray LPCM packet decoding.
pub mod lpcm;

/// Non-seeking canonical WAV streaming primitives.
#[cfg(feature = "pcm-encode")]
pub mod wav_stream;
