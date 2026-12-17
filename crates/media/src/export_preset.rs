//! Export preset metadata: the settings an export was made with, stored with (or beside) the
//! exported file so dropping a finished video back into an export dialog restores its preset.
//!
//! [`ExportPresetMetadata`] is a small versioned JSON block. It travels two ways:
//!
//! - as a container metadata entry under [`EXPORT_PRESET_METADATA_KEY`], for muxers that store
//!   arbitrary text keys ([`ExportPresetMetadata::metadata_entry`] builds the entry,
//!   [`ExportPresetMetadata::from_mp4_file`] reads it back from an MP4/MOV);
//! - as a sidecar file `<video file name>.craft-export.json` next to the video (the suffix
//!   follows the complete name, extension included, so `clip.mp4` and `clip.mov` never share a
//!   sidecar)
//!   ([`ExportPresetMetadata::write_sidecar`] / [`read_sidecar`](ExportPresetMetadata::read_sidecar)),
//!   which needs nothing from the container.
//!
//! This crate's own MP4 writer stores only `©xxx` text atoms, so it cannot embed the entry itself;
//! the sidecar is the path that works with every container this crate writes. The JSON reader is
//! hand-written, strict, and bounded; unknown keys are skipped so newer minor revisions stay
//! readable.
//!
//! # Publication contract
//!
//! A sidecar may record the identity of the video it was written for ([`SourceBinding`],
//! recorded by [`ExportPresetMetadata::write_sidecar_for`]). In that case
//! [`read_for_video`](ExportPresetMetadata::read_for_video) verifies the video now at the path
//! and refuses the sidecar with [`Error::Mismatch`] when it differs, instead of returning the
//! previous export's settings for a replacement file.
//!
//! A sidecar without a binding keeps the legacy contract: the sidecar path name alone is the
//! identity, and whoever publishes the sidecar is responsible for it describing the video at
//! that path. The binding is optional so the schema version stays 1.

use std::collections::HashSet;
use std::fmt;
use std::path::{Path, PathBuf};

/// Metadata key the preset JSON is stored under in containers that hold named text entries.
pub const EXPORT_PRESET_METADATA_KEY: &str = "com.craft.export-preset";
/// Suffix of the sidecar file written next to an exported video.
pub const EXPORT_PRESET_SIDECAR_SUFFIX: &str = ".craft-export.json";

/// Serializes sidecar verification-and-publication within the process: a paused save resuming
/// while a newer save runs must not slip its rename between the other's check and its own.
/// Across processes the rename stays atomic (last writer wins).
#[cfg(not(target_arch = "wasm32"))]
fn publish_gate() -> &'static std::sync::Mutex<()> {
    static GATE: std::sync::Mutex<()> = std::sync::Mutex::new(());
    &GATE
}
/// The preset JSON schema version this build writes and reads.
pub const EXPORT_PRESET_VERSION: u32 = 1;

/// Largest preset block a reader will parse.
const MAX_PRESET_BYTES: usize = 1 << 20;

/// Bytes sampled from each end of a video when binding a preset to it.
#[cfg(not(target_arch = "wasm32"))]
const SOURCE_SAMPLE_BYTES: u64 = 1 << 20;

/// FNV-1a offset basis, used for the cheap source fingerprint.
#[cfg(not(target_arch = "wasm32"))]
const FNV_OFFSET_BASIS: u64 = 0xcbf2_9ce4_8422_2325;
/// FNV-1a prime, used for the cheap source fingerprint.
#[cfg(not(target_arch = "wasm32"))]
const FNV_PRIME: u64 = 0x0000_0100_0000_01b3;

#[cfg(not(target_arch = "wasm32"))]
fn fnv1a(mut hash: u64, bytes: &[u8]) -> u64 {
    for &b in bytes {
        hash ^= u64::from(b);
        hash = hash.wrapping_mul(FNV_PRIME);
    }
    hash
}

/// Identity of the video an export preset describes: its size and a cheap fingerprint over its
/// first and last MiB.
///
/// This catches a replaced or rewritten file at the same path; it is not a cryptographic
/// digest, so a deliberate collision is possible.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct SourceBinding {
    /// Size of the video file in bytes.
    pub size: u64,
    /// Fingerprint over the first and last MiB (the whole file when it is smaller).
    pub fingerprint: u64,
}

impl SourceBinding {
    /// A binding with the given file size and fingerprint.
    pub const fn new(size: u64, fingerprint: u64) -> Self {
        Self { size, fingerprint }
    }

    /// Bind to the video file at `path`, reading at most its first and last MiB.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn for_file(path: &Path) -> Result<Self> {
        use std::io::{Read, Seek, SeekFrom};
        let mut file = std::fs::File::open(path)?;
        let size = file.metadata()?.len();
        let sample = size.min(SOURCE_SAMPLE_BYTES);
        let mut bytes = vec![0u8; sample as usize];
        file.read_exact(&mut bytes)?;
        let mut fingerprint = fnv1a(FNV_OFFSET_BASIS, &bytes);
        file.seek(SeekFrom::Start(size - sample))?;
        file.read_exact(&mut bytes)?;
        fingerprint = fnv1a(fingerprint, &bytes);
        Ok(Self { size, fingerprint })
    }

    /// Check this binding against the video now at `path`: [`Error::Mismatch`] when the file
    /// differs or no longer exists, other I/O failures as [`Error::Io`].
    #[cfg(not(target_arch = "wasm32"))]
    fn verify(&self, path: &Path) -> Result<()> {
        match Self::for_file(path) {
            Ok(current) if current == *self => Ok(()),
            Ok(_) => Err(Error::Mismatch),
            Err(Error::Io(e)) if e.kind() == std::io::ErrorKind::NotFound => Err(Error::Mismatch),
            Err(e) => Err(e),
        }
    }
}

/// The settings one export was made with.
#[derive(Clone, Debug, Default, PartialEq)]
#[non_exhaustive]
pub struct ExportPresetMetadata {
    /// Schema version ([`EXPORT_PRESET_VERSION`]).
    pub version: u32,
    /// Human name of the preset, when it has one.
    pub name: Option<String>,
    /// Container the file was written in, for example `"mp4"` or `"matroska"`.
    pub container: String,
    /// Video codec, for example `"h264"`.
    pub video_codec: String,
    /// Coded picture width in pixels (0 when unknown).
    pub width: u32,
    /// Coded picture height in pixels (0 when unknown).
    pub height: u32,
    /// Frame rate, when constant and known.
    pub frame_rate: Option<f64>,
    /// Video bitrate the export was made at, when fixed.
    pub video_bitrate_bps: Option<u32>,
    /// Audio codec, when the export has audio.
    pub audio_codec: Option<String>,
    /// Audio bitrate, when fixed.
    pub audio_bitrate_bps: Option<u32>,
    /// Target file size, when the export was made to hit one.
    pub target_bytes: Option<u64>,
    /// Loudness target the output was normalized to, in LUFS.
    pub loudness_target_lufs: Option<f64>,
    /// Identity of the video this preset was written for, when recorded (see
    /// [`ExportPresetMetadata::write_sidecar_for`]).
    pub source: Option<SourceBinding>,
}

/// Preset metadata errors.
#[derive(Debug)]
#[non_exhaustive]
pub enum Error {
    /// Reading or writing the sidecar failed.
    Io(std::io::Error),
    /// The preset block is malformed.
    Invalid(String),
    /// The block was written by a newer schema.
    UnsupportedVersion(u32),
    /// No preset metadata is stored with (or beside) the file.
    Missing,
    /// The sidecar preset was written for a different video than the one at the path.
    Mismatch,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Io(e) => write!(f, "export preset I/O error: {e}"),
            Error::Invalid(s) => write!(f, "invalid export preset metadata: {s}"),
            Error::UnsupportedVersion(v) => write!(f, "unsupported export preset version {v}"),
            Error::Missing => write!(f, "no export preset metadata found"),
            Error::Mismatch => write!(f, "export preset sidecar was written for a different video"),
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Error::Io(e) => Some(e),
            _ => None,
        }
    }
}

impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self {
        Error::Io(e)
    }
}

/// Result alias for this module.
pub type Result<T> = std::result::Result<T, Error>;

fn invalid<T>(msg: impl Into<String>) -> Result<T> {
    Err(Error::Invalid(msg.into()))
}

impl ExportPresetMetadata {
    /// A preset for `container`/`video_codec` at the current schema version.
    pub fn new(container: impl Into<String>, video_codec: impl Into<String>) -> Self {
        Self { version: EXPORT_PRESET_VERSION, container: container.into(), video_codec: video_codec.into(), ..Self::default() }
    }

    /// Sets `name`.
    pub fn with_name(mut self, name: impl Into<String>) -> Self {
        self.name = Some(name.into());
        self
    }

    /// Sets the picture size.
    pub fn with_size(mut self, width: u32, height: u32) -> Self {
        self.width = width;
        self.height = height;
        self
    }

    /// Sets `frame_rate`.
    pub fn with_frame_rate(mut self, frame_rate: f64) -> Self {
        self.frame_rate = Some(frame_rate);
        self
    }

    /// Sets `video_bitrate_bps`.
    pub fn with_video_bitrate(mut self, bps: u32) -> Self {
        self.video_bitrate_bps = Some(bps);
        self
    }

    /// Sets `audio_codec`.
    pub fn with_audio_codec(mut self, codec: impl Into<String>) -> Self {
        self.audio_codec = Some(codec.into());
        self
    }

    /// Sets `audio_bitrate_bps`.
    pub fn with_audio_bitrate(mut self, bps: u32) -> Self {
        self.audio_bitrate_bps = Some(bps);
        self
    }

    /// Sets `target_bytes`.
    pub fn with_target_bytes(mut self, bytes: u64) -> Self {
        self.target_bytes = Some(bytes);
        self
    }

    /// Sets `loudness_target_lufs`.
    pub fn with_loudness_target(mut self, lufs: f64) -> Self {
        self.loudness_target_lufs = Some(lufs);
        self
    }

    /// Sets `source`.
    pub fn with_source(mut self, source: SourceBinding) -> Self {
        self.source = Some(source);
        self
    }

    /// The `(key, value)` pair to store in a container's named text metadata.
    pub fn metadata_entry(&self) -> (String, String) {
        (EXPORT_PRESET_METADATA_KEY.to_string(), self.to_json())
    }

    /// Serialize for persistent storage, rejecting a preset a reader would refuse: an
    /// unsupported version, a non-finite `frame_rate`/`loudness_target_lufs`, or a serialized
    /// block over [`MAX_PRESET_BYTES`]. Checked before any file is touched, so a rejected save
    /// never replaces a readable sidecar.
    #[cfg(not(target_arch = "wasm32"))]
    fn validated_json(&self) -> Result<String> {
        if self.version != EXPORT_PRESET_VERSION {
            return Err(Error::UnsupportedVersion(self.version));
        }
        if self.frame_rate.is_some_and(|v| !v.is_finite()) || self.loudness_target_lufs.is_some_and(|v| !v.is_finite()) {
            return Err(Error::Invalid("export preset has a non-finite numeric setting".into()));
        }
        let json = self.to_json();
        if json.len() > MAX_PRESET_BYTES {
            return Err(Error::Invalid("export preset metadata is too large".into()));
        }
        Ok(json)
    }

    /// This preset as its JSON block.
    pub fn to_json(&self) -> String {
        let mut out = String::from("{\"version\":");
        out.push_str(&self.version.to_string());
        if let Some(name) = &self.name {
            out.push_str(",\"name\":");
            push_json_string(&mut out, name);
        }
        out.push_str(",\"container\":");
        push_json_string(&mut out, &self.container);
        out.push_str(",\"video_codec\":");
        push_json_string(&mut out, &self.video_codec);
        out.push_str(&format!(",\"width\":{},\"height\":{}", self.width, self.height));
        push_opt_f64(&mut out, "frame_rate", self.frame_rate);
        push_opt_u32(&mut out, "video_bitrate_bps", self.video_bitrate_bps);
        if let Some(codec) = &self.audio_codec {
            out.push_str(",\"audio_codec\":");
            push_json_string(&mut out, codec);
        }
        push_opt_u32(&mut out, "audio_bitrate_bps", self.audio_bitrate_bps);
        if let Some(bytes) = self.target_bytes {
            out.push_str(&format!(",\"target_bytes\":{bytes}"));
        }
        push_opt_f64(&mut out, "loudness_target_lufs", self.loudness_target_lufs);
        if let Some(source) = &self.source {
            out.push_str(&format!(",\"source\":{{\"size\":{},\"fingerprint\":{}}}", source.size, source.fingerprint));
        }
        out.push('}');
        out
    }

    /// Parse a preset JSON block. Strict about structure (one flat object, no duplicates, no
    /// trailing data); unknown keys are skipped so later minor revisions remain readable.
    pub fn from_json(text: &str) -> Result<Self> {
        if text.len() > MAX_PRESET_BYTES {
            return invalid("export preset metadata is too large".to_string());
        }
        let mut p = Parser::new(text.as_bytes());
        let preset = p.preset()?;
        p.finish()?;
        if preset.version != EXPORT_PRESET_VERSION {
            return Err(Error::UnsupportedVersion(preset.version));
        }
        Ok(preset)
    }

    /// The preset stored in an MP4/MOV file's metadata under
    /// [`EXPORT_PRESET_METADATA_KEY`]: `Ok(None)` when the file carries none.
    #[cfg(feature = "isobmff")]
    pub fn from_mp4_file(file: &crate::isobmff::Mp4File) -> Result<Option<Self>> {
        match file.metadata.get(EXPORT_PRESET_METADATA_KEY) {
            Some(value) => Self::from_json(value).map(Some),
            None => Ok(None),
        }
    }

    /// The sidecar path for a video file: the complete file name (extension included) plus
    /// [`EXPORT_PRESET_SIDECAR_SUFFIX`] beside it, so distinct videos never share a sidecar.
    pub fn sidecar_path_for(video_path: &Path) -> PathBuf {
        match video_path.file_name() {
            Some(name) => {
                // Append on the OsStr itself: a lossy conversion could merge distinct
                // non-UTF-8 file names into one sidecar path.
                let mut s = name.to_os_string();
                s.push(EXPORT_PRESET_SIDECAR_SUFFIX);
                video_path.with_file_name(s)
            }
            None => {
                let mut s = video_path.as_os_str().to_os_string();
                s.push(EXPORT_PRESET_SIDECAR_SUFFIX);
                PathBuf::from(s)
            }
        }
    }

    /// Write this preset to the sidecar path of `video_path`, through a temporary sibling.
    /// The payload is validated before anything is written, each save stages through its own
    /// exclusively-created sibling (concurrent saves cannot commit each other's bytes), and
    /// publication is a single rename — a failed rename cleans up only the staging file and
    /// never deletes an already-committed sidecar. The staging name is a short fixed prefix plus
    /// the process id and a counter, independent of the destination name, so a valid sidecar
    /// name at the filesystem's component limit still publishes.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn write_sidecar(&self, video_path: &Path) -> Result<PathBuf> {
        self.publish_sidecar(video_path, None)
    }

    /// Shared publication path for [`write_sidecar`](Self::write_sidecar): stages `self` beside
    /// the sidecar and renames it into place. When `expected` is given, the video at
    /// `video_path` is re-checked against it immediately before the rename: a save that sampled
    /// the video and then paused must not displace a successor's already-committed sidecar after
    /// the video was replaced.
    #[cfg(not(target_arch = "wasm32"))]
    fn publish_sidecar(&self, video_path: &Path, expected: Option<&SourceBinding>) -> Result<PathBuf> {
        use std::io::Write;
        use std::sync::atomic::{AtomicUsize, Ordering};
        static STAGING_COUNTER: AtomicUsize = AtomicUsize::new(0);
        let payload = self.validated_json()?;
        let path = Self::sidecar_path_for(video_path);
        let (tmp, mut file) = loop {
            let n = STAGING_COUNTER.fetch_add(1, Ordering::Relaxed);
            let candidate = path.with_file_name(format!(".craft-export-{}-{n}.tmp", std::process::id()));
            match std::fs::OpenOptions::new().write(true).create_new(true).open(&candidate) {
                Ok(f) => break (candidate, f),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(e.into()),
            }
        };
        let write_result = (|| {
            file.write_all(payload.as_bytes())?;
            file.sync_all()?;
            Ok::<(), std::io::Error>(())
        })();
        drop(file);
        if let Err(e) = write_result {
            let _ = std::fs::remove_file(&tmp);
            return Err(e.into());
        }
        // Verification and publication are one critical section per process: a paused save
        // resuming while a newer save runs must not slip its rename between the other's
        // check and its own. Across processes the rename stays atomic (last writer wins).
        let gate = publish_gate().lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(expected) = expected
            && let Err(e) = expected.verify(video_path)
        {
            drop(gate);
            let _ = std::fs::remove_file(&tmp);
            return Err(e);
        }
        let renamed = std::fs::rename(&tmp, &path);
        drop(gate);
        match renamed {
            Ok(()) => Ok(path),
            Err(e) => {
                let _ = std::fs::remove_file(&tmp);
                Err(e.into())
            }
        }
    }

    /// Record the identity of the video at `video_path` in this preset and write its sidecar
    /// ([`write_sidecar`](Self::write_sidecar)). Only the video's first and last MiB are read,
    /// so call this once the file is complete: a later rewrite makes
    /// [`read_for_video`](Self::read_for_video) reject the sidecar with [`Error::Mismatch`].
    /// The identity is checked again just before publication, so a save that resumes after the
    /// video and sidecar were replaced fails instead of overwriting the successor's preset.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn write_sidecar_for(&self, video_path: &Path) -> Result<PathBuf> {
        let source = SourceBinding::for_file(video_path)?;
        self.clone().with_source(source).publish_sidecar(video_path, Some(&source))
    }

    /// Read the sidecar preset belonging to `video_path`. At most
    /// `MAX_PRESET_BYTES + 1` bytes are read, so an oversized sidecar is rejected without
    /// allocating for its full size (and a file growing during the read still hits the limit).
    #[cfg(not(target_arch = "wasm32"))]
    pub fn read_sidecar(video_path: &Path) -> Result<Self> {
        use std::io::Read;
        let path = Self::sidecar_path_for(video_path);
        let mut file = std::fs::File::open(&path)?;
        let mut bytes = Vec::new();
        file.by_ref().take((MAX_PRESET_BYTES as u64) + 1).read_to_end(&mut bytes)?;
        if bytes.len() > MAX_PRESET_BYTES {
            return Err(Error::Invalid("export preset metadata is too large".into()));
        }
        let text = String::from_utf8(bytes).map_err(|_| Error::Invalid("sidecar is not UTF-8".into()))?;
        Self::from_json(&text)
    }

    /// Choose between the embedded entry and the sidecar: a readable embedded preset wins;
    /// an embedded entry that cannot be used (unsupported version, malformed) falls back to a
    /// readable sidecar, and its error surfaces when no usable sidecar exists — including when
    /// the sidecar is present but unreadable or malformed. With no embedded entry, a missing
    /// sidecar is [`Error::Missing`].
    #[cfg(not(target_arch = "wasm32"))]
    fn recover_preset(embedded: Result<Option<Self>>, sidecar: Result<Self>) -> Result<Self> {
        match embedded {
            Ok(Some(preset)) => Ok(preset),
            Ok(None) => match sidecar {
                Ok(preset) => Ok(preset),
                Err(Error::Io(e)) if e.kind() == std::io::ErrorKind::NotFound => Err(Error::Missing),
                Err(e) => Err(e),
            },
            Err(embedded_err) => match sidecar {
                Ok(preset) => Ok(preset),
                // Documented precedence: the embedded entry's error is the one reported when
                // no usable sidecar exists, whatever failed the sidecar.
                Err(_) => Err(embedded_err),
            },
        }
    }

    /// Recover the preset for an exported video file: the container metadata entry when the
    /// container carries a readable one (MP4/MOV), otherwise the sidecar (an unreadable
    /// embedded entry falls back to a readable sidecar). [`Error::Missing`] when neither
    /// exists; a missing video file still allows the sidecar-only path, but any other failure
    /// to open the video is an I/O error.
    ///
    /// A sidecar that records a [`SourceBinding`] is only accepted when the video now at the
    /// path matches it; otherwise this returns [`Error::Mismatch`]. A sidecar without a
    /// binding keeps the legacy publication contract (the path name is the identity).
    #[cfg(not(target_arch = "wasm32"))]
    pub fn read_for_video(video_path: &Path) -> Result<Self> {
        #[cfg(feature = "isobmff")]
        let embedded = match std::fs::File::open(video_path) {
            Ok(file) => match crate::isobmff::open(&file) {
                Ok(parsed) => Self::from_mp4_file(&parsed),
                Err(_) => Ok(None),
            },
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => return Err(Error::Io(e)),
        };
        #[cfg(not(feature = "isobmff"))]
        let embedded: Result<Option<Self>> = Ok(None);
        let sidecar = Self::read_sidecar(video_path).and_then(|preset| {
            if let Some(source) = preset.source {
                source.verify(video_path)?;
            }
            Ok(preset)
        });
        Self::recover_preset(embedded, sidecar)
    }
}

fn push_opt_u32(out: &mut String, key: &str, value: Option<u32>) {
    if let Some(v) = value {
        out.push_str(&format!(",\"{key}\":{v}"));
    }
}

fn push_opt_f64(out: &mut String, key: &str, value: Option<f64>) {
    if let Some(v) = value
        && v.is_finite()
    {
        out.push_str(&format!(",\"{key}\":{v}"));
    }
}

fn push_json_string(out: &mut String, s: &str) {
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
}

/// Flat-object JSON reader for the preset schema.
struct Parser<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> Parser<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, pos: 0 }
    }

    fn skip_ws(&mut self) {
        while self.bytes.get(self.pos).is_some_and(|b| matches!(b, b' ' | b'\t' | b'\r' | b'\n')) {
            self.pos += 1;
        }
    }

    fn peek(&mut self) -> Result<u8> {
        self.skip_ws();
        self.bytes.get(self.pos).copied().ok_or_else(|| Error::Invalid("unexpected end of preset metadata".into()))
    }

    fn eat(&mut self, want: u8) -> Result<()> {
        if self.peek()? == want {
            self.pos += 1;
            Ok(())
        } else {
            Err(Error::Invalid(format!("expected `{}` at byte {}", want as char, self.pos)))
        }
    }

    fn finish(&mut self) -> Result<()> {
        self.skip_ws();
        if self.pos == self.bytes.len() { Ok(()) } else { Err(Error::Invalid("trailing data after export preset".into())) }
    }

    fn string(&mut self) -> Result<String> {
        self.eat(b'"')?;
        let mut out = String::new();
        loop {
            let b = *self.bytes.get(self.pos).ok_or_else(|| Error::Invalid("unterminated string".into()))?;
            self.pos += 1;
            match b {
                b'"' => return Ok(out),
                b'\\' => out.push(self.escape()?),
                0x00..=0x1F => return Err(Error::Invalid("control character in string".into())),
                _ => {
                    // Copy the full UTF-8 sequence starting at this byte.
                    let start = self.pos - 1;
                    let len = utf8_len(b).ok_or_else(|| Error::Invalid("invalid UTF-8 in string".into()))?;
                    let end = start.checked_add(len).ok_or_else(|| Error::Invalid("invalid UTF-8 in string".into()))?;
                    let chunk = self.bytes.get(start..end).ok_or_else(|| Error::Invalid("invalid UTF-8 in string".into()))?;
                    out.push_str(std::str::from_utf8(chunk).map_err(|_| Error::Invalid("invalid UTF-8 in string".into()))?);
                    self.pos = end;
                }
            }
        }
    }

    fn escape(&mut self) -> Result<char> {
        let e = *self.bytes.get(self.pos).ok_or_else(|| Error::Invalid("unterminated escape".into()))?;
        self.pos += 1;
        match e {
            b'"' => Ok('"'),
            b'\\' => Ok('\\'),
            b'/' => Ok('/'),
            b'b' => Ok('\u{8}'),
            b'f' => Ok('\u{c}'),
            b'n' => Ok('\n'),
            b'r' => Ok('\r'),
            b't' => Ok('\t'),
            b'u' => self.unicode_escape(),
            _ => Err(Error::Invalid("unknown string escape".into())),
        }
    }

    fn hex4(&mut self) -> Result<u32> {
        let mut v: u32 = 0;
        for _ in 0..4 {
            let b = *self.bytes.get(self.pos).ok_or_else(|| Error::Invalid("truncated unicode escape".into()))?;
            self.pos += 1;
            let d = (b as char).to_digit(16).ok_or_else(|| Error::Invalid("bad hex digit in unicode escape".into()))?;
            v = (v << 4) | d;
        }
        Ok(v)
    }

    fn unicode_escape(&mut self) -> Result<char> {
        let first = self.hex4()?;
        if (0xD800..0xDC00).contains(&first) {
            // High surrogate: a low-surrogate escape must follow.
            if self.bytes.get(self.pos) == Some(&b'\\') && self.bytes.get(self.pos + 1) == Some(&b'u') {
                self.pos += 2;
                let second = self.hex4()?;
                if !(0xDC00..0xE000).contains(&second) {
                    return Err(Error::Invalid("high surrogate not followed by a low surrogate".into()));
                }
                let combined = 0x1_0000 + ((first - 0xD800) << 10) + (second - 0xDC00);
                return char::from_u32(combined).ok_or_else(|| Error::Invalid("invalid unicode escape".into()));
            }
            return Err(Error::Invalid("lone high surrogate".into()));
        }
        if (0xDC00..0xE000).contains(&first) {
            return Err(Error::Invalid("lone low surrogate".into()));
        }
        char::from_u32(first).ok_or_else(|| Error::Invalid("invalid unicode escape".into()))
    }

    /// One JSON number token, validated against the JSON grammar (`-?(0|[1-9][0-9]*)(\.[0-9]+)?([eE][+-]?[0-9]+)?`)
    /// so malformed forms (`1e`, `1.`, `-`, `+1`, leading zeros) are rejected whether the
    /// number is a known field or a skipped unknown value.
    fn number_token(&mut self) -> Result<&'a [u8]> {
        self.skip_ws();
        let start = self.pos;
        let bad = || Error::Invalid(format!("bad number at byte {start}"));
        if self.bytes.get(self.pos) == Some(&b'-') {
            self.pos += 1;
        }
        match self.bytes.get(self.pos) {
            Some(b'0') => {
                self.pos += 1;
                if self.bytes.get(self.pos).is_some_and(|b| b.is_ascii_digit()) {
                    return Err(bad());
                }
            }
            Some(b'1'..=b'9') => {
                while self.bytes.get(self.pos).is_some_and(|b| b.is_ascii_digit()) {
                    self.pos += 1;
                }
            }
            _ => return Err(Error::Invalid(format!("expected a value at byte {start}"))),
        }
        if self.bytes.get(self.pos) == Some(&b'.') {
            self.pos += 1;
            if !self.bytes.get(self.pos).is_some_and(|b| b.is_ascii_digit()) {
                return Err(bad());
            }
            while self.bytes.get(self.pos).is_some_and(|b| b.is_ascii_digit()) {
                self.pos += 1;
            }
        }
        if matches!(self.bytes.get(self.pos), Some(b'e' | b'E')) {
            self.pos += 1;
            if matches!(self.bytes.get(self.pos), Some(b'+' | b'-')) {
                self.pos += 1;
            }
            if !self.bytes.get(self.pos).is_some_and(|b| b.is_ascii_digit()) {
                return Err(bad());
            }
            while self.bytes.get(self.pos).is_some_and(|b| b.is_ascii_digit()) {
                self.pos += 1;
            }
        }
        Ok(self.bytes.get(start..self.pos).unwrap_or(&[]))
    }

    fn f64_value(&mut self) -> Result<f64> {
        let tok = self.number_token()?;
        let text = std::str::from_utf8(tok).map_err(|_| Error::Invalid("bad number".into()))?;
        let value: f64 = text.parse().map_err(|_| Error::Invalid(format!("bad number {text:?}")))?;
        if !value.is_finite() {
            return Err(Error::Invalid(format!("non-finite number {text:?}")));
        }
        Ok(value)
    }

    fn u64_value(&mut self) -> Result<u64> {
        let tok = self.number_token()?;
        let text = std::str::from_utf8(tok).map_err(|_| Error::Invalid("bad number".into()))?;
        exact_u64(text).ok_or_else(|| Error::Invalid(format!("number {text:?} is not a whole unsigned value")))
    }

    fn u32_value(&mut self) -> Result<u32> {
        u32::try_from(self.u64_value()?).map_err(|_| Error::Invalid("number out of range".into()))
    }

    /// Skip any one JSON value (for unknown keys), nesting at most 8 deep.
    fn skip_value(&mut self, depth: usize) -> Result<()> {
        if depth > 8 {
            return Err(Error::Invalid("preset metadata nests too deeply".into()));
        }
        match self.peek()? {
            b'"' => {
                self.string()?;
                Ok(())
            }
            b'{' => {
                self.pos += 1;
                if self.peek()? == b'}' {
                    self.pos += 1;
                    return Ok(());
                }
                loop {
                    self.string()?;
                    self.eat(b':')?;
                    self.skip_value(depth + 1)?;
                    match self.peek()? {
                        b',' => self.pos += 1,
                        b'}' => {
                            self.pos += 1;
                            return Ok(());
                        }
                        _ => return Err(Error::Invalid("expected `,` or `}` in object".into())),
                    }
                }
            }
            b'[' => {
                self.pos += 1;
                if self.peek()? == b']' {
                    self.pos += 1;
                    return Ok(());
                }
                loop {
                    self.skip_value(depth + 1)?;
                    match self.peek()? {
                        b',' => self.pos += 1,
                        b']' => {
                            self.pos += 1;
                            return Ok(());
                        }
                        _ => return Err(Error::Invalid("expected `,` or `]` in array".into())),
                    }
                }
            }
            b't' => self.eat_word("true"),
            b'f' => self.eat_word("false"),
            b'n' => self.eat_word("null"),
            _ => {
                self.number_token()?;
                Ok(())
            }
        }
    }

    fn eat_word(&mut self, word: &str) -> Result<()> {
        self.skip_ws();
        if self.bytes.get(self.pos..).is_some_and(|r| r.starts_with(word.as_bytes())) {
            self.pos += word.len();
            Ok(())
        } else {
            Err(Error::Invalid(format!("expected {word}")))
        }
    }

    fn optional_string(&mut self) -> Result<Option<String>> {
        if self.peek()? == b'n' {
            self.eat_word("null")?;
            Ok(None)
        } else {
            Ok(Some(self.string()?))
        }
    }

    /// Parse a `source` binding object: `size` and `fingerprint` are each required once;
    /// unknown keys are skipped.
    fn source_binding(&mut self) -> Result<SourceBinding> {
        let mut size = None;
        let mut fingerprint = None;
        let mut seen: HashSet<String> = HashSet::new();
        self.eat(b'{')?;
        if self.peek()? == b'}' {
            return invalid("empty source binding".to_string());
        }
        loop {
            let key = self.string()?;
            if !seen.insert(key.clone()) {
                return Err(Error::Invalid(format!("duplicate source key {key:?}")));
            }
            self.eat(b':')?;
            match key.as_str() {
                "size" => size = Some(self.u64_value()?),
                "fingerprint" => fingerprint = Some(self.u64_value()?),
                _ => self.skip_value(0)?,
            }
            match self.peek()? {
                b',' => self.pos += 1,
                b'}' => {
                    self.pos += 1;
                    break;
                }
                _ => return Err(Error::Invalid("expected `,` or `}` in source binding".into())),
            }
        }
        match (size, fingerprint) {
            (Some(size), Some(fingerprint)) => Ok(SourceBinding { size, fingerprint }),
            (None, _) => invalid("source binding has no size".to_string()),
            (_, None) => invalid("source binding has no fingerprint".to_string()),
        }
    }

    fn preset(&mut self) -> Result<ExportPresetMetadata> {
        let mut p = ExportPresetMetadata::default();
        let mut seen: HashSet<String> = HashSet::new();
        let mut version_seen = false;
        self.eat(b'{')?;
        if self.peek()? == b'}' {
            return invalid("empty export preset object".to_string());
        }
        loop {
            let key = self.string()?;
            if !seen.insert(key.clone()) {
                return Err(Error::Invalid(format!("duplicate preset key {key:?}")));
            }
            self.eat(b':')?;
            match key.as_str() {
                "version" => {
                    p.version = self.u32_value()?;
                    version_seen = true;
                }
                "name" => p.name = self.optional_string()?,
                "container" => p.container = self.string()?,
                "video_codec" => p.video_codec = self.string()?,
                "width" => p.width = self.u32_value()?,
                "height" => p.height = self.u32_value()?,
                "frame_rate" => p.frame_rate = Some(self.f64_value()?),
                "video_bitrate_bps" => p.video_bitrate_bps = Some(self.u32_value()?),
                "audio_codec" => p.audio_codec = self.optional_string()?,
                "audio_bitrate_bps" => p.audio_bitrate_bps = Some(self.u32_value()?),
                "target_bytes" => p.target_bytes = Some(self.u64_value()?),
                "loudness_target_lufs" => p.loudness_target_lufs = Some(self.f64_value()?),
                "source" => p.source = Some(self.source_binding()?),
                _ => self.skip_value(0)?,
            }
            match self.peek()? {
                b',' => self.pos += 1,
                b'}' => {
                    self.pos += 1;
                    break;
                }
                _ => return Err(Error::Invalid("expected `,` or `}` in export preset".into())),
            }
        }
        if !version_seen {
            return Err(Error::Invalid("export preset has no version".into()));
        }
        Ok(p)
    }
}

/// The exact `u64` value of a grammar-valid JSON number token, or `None` when it is negative,
/// fractional, or out of range. Decimal/exponent forms are converted exactly (`1.0`, `1e2`,
/// `12300e-2` are whole; `1.0000000000000001` and `18446744073709551616` are not) instead of
/// rounding through `f64`, which would silently accept both of the latter. `u64::MAX` itself
/// is accepted.
fn exact_u64(text: &str) -> Option<u64> {
    let bytes = text.as_bytes();
    let (negative, mut idx) = match bytes.first() {
        Some(b'-') => (true, 1),
        _ => (false, 0),
    };
    let int_start = idx;
    while bytes.get(idx).is_some_and(|b| b.is_ascii_digit()) {
        idx += 1;
    }
    if int_start == idx {
        return None;
    }
    let int_part = text.get(int_start..idx)?;
    let mut frac_part = "";
    if bytes.get(idx) == Some(&b'.') {
        idx += 1;
        let frac_start = idx;
        while bytes.get(idx).is_some_and(|b| b.is_ascii_digit()) {
            idx += 1;
        }
        if frac_start == idx {
            return None;
        }
        frac_part = text.get(frac_start..idx)?;
    }
    // Exponent, clamped: any magnitude past ~1e6 already decides overflow/underflow.
    let mut exp: i64 = 0;
    if matches!(bytes.get(idx), Some(b'e' | b'E')) {
        idx += 1;
        let exp_sign: i64 = match bytes.get(idx) {
            Some(b'-') => {
                idx += 1;
                -1
            }
            Some(b'+') => {
                idx += 1;
                1
            }
            _ => 1,
        };
        let exp_start = idx;
        while bytes.get(idx).is_some_and(|b| b.is_ascii_digit()) {
            exp = exp.saturating_mul(10).saturating_add(i64::from(bytes.get(idx).copied()? - b'0'));
            if exp > 1_000_000 {
                exp = 1_000_000;
            }
            idx += 1;
        }
        if exp_start == idx {
            return None;
        }
        exp *= exp_sign;
    }
    if idx != bytes.len() {
        return None;
    }
    let mut digits = String::with_capacity(int_part.len() + frac_part.len());
    digits.push_str(int_part);
    digits.push_str(frac_part);
    let significant = digits.trim_start_matches('0');
    if significant.is_empty() {
        return Some(0);
    }
    if negative {
        return None;
    }
    let shift = exp.saturating_sub(frac_part.len() as i64);
    let parse_digits = |digits: &str| -> Option<u128> {
        let mut value: u128 = 0;
        for b in digits.bytes() {
            value = value.checked_mul(10)?.checked_add(u128::from(b - b'0'))?;
        }
        Some(value)
    };
    if shift >= 0 {
        let total = significant.len().checked_add(shift as usize)?;
        if total > 20 {
            return None;
        }
        let mut value = parse_digits(significant)?;
        for _ in 0..shift {
            value *= 10;
        }
        u64::try_from(value).ok()
    } else {
        let k = (usize::try_from(-shift).ok())?;
        if k >= significant.len() {
            return None;
        }
        let (int_digits, tail) = significant.split_at(significant.len() - k);
        if !tail.bytes().all(|b| b == b'0') {
            return None;
        }
        if int_digits.len() > 20 {
            return None;
        }
        u64::try_from(parse_digits(int_digits)?).ok()
    }
}

fn utf8_len(first: u8) -> Option<usize> {
    match first {
        0x00..=0x7F => Some(1),
        0xC2..=0xDF => Some(2),
        0xE0..=0xEF => Some(3),
        0xF0..=0xF4 => Some(4),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn full() -> ExportPresetMetadata {
        ExportPresetMetadata::new("mp4", "h264")
            .with_name("Web \"HD\" — déjà vu")
            .with_size(1920, 1080)
            .with_frame_rate(29.97)
            .with_video_bitrate(8_000_000)
            .with_audio_codec("aac")
            .with_audio_bitrate(192_000)
            .with_target_bytes(25_000_000)
            .with_loudness_target(-14.0)
    }

    #[test]
    fn json_round_trip_covers_every_field() {
        let p = full();
        assert_eq!(ExportPresetMetadata::from_json(&p.to_json()).unwrap(), p);
        let minimal = ExportPresetMetadata::new("matroska", "av1");
        assert_eq!(ExportPresetMetadata::from_json(&minimal.to_json()).unwrap(), minimal);
    }

    #[test]
    fn string_escapes_round_trip() {
        let p = ExportPresetMetadata::new("mp4", "h264").with_name("tab\tnewline\nquote\"backslash\\emoji\u{1F600}");
        let json = p.to_json();
        let back = ExportPresetMetadata::from_json(&json).unwrap();
        assert_eq!(back.name, p.name);
        // And the reader handles escapes a foreign writer might emit.
        let foreign = "{\"version\":1,\"container\":\"mp4\",\"video_codec\":\"h264\",\"name\":\"\\u0041\\ud83d\\ude00\\u00e9\"}";
        let parsed = ExportPresetMetadata::from_json(foreign).unwrap();
        assert_eq!(parsed.name.as_deref(), Some("A\u{1F600}\u{e9}"));
    }

    #[test]
    fn unknown_keys_are_skipped_including_nested_ones() {
        let text =
            "{\"version\":1,\"future\":{\"deep\":[1,2,{\"x\":true}]},\"container\":\"mp4\",\"video_codec\":\"vp9\",\"later\":null,\"count\":3}";
        let p = ExportPresetMetadata::from_json(text).unwrap();
        assert_eq!(p.container, "mp4");
        assert_eq!(p.video_codec, "vp9");
    }

    #[test]
    fn hostile_preset_blocks_are_errors() {
        let cases: &[&str] = &[
            "",
            "not json",
            "{\"version\":1",
            "{\"version\":1} trailing",
            "{}",
            "{\"container\":\"mp4\",\"video_codec\":\"h264\"}",
            "{\"version\":1,\"version\":1,\"container\":\"mp4\",\"video_codec\":\"h264\"}",
            "{\"version\":1,\"container\":\"mp4",
            "{\"version\":1,\"container\":\"mp\\x\",\"video_codec\":\"h264\"}",
            "{\"version\":1,\"container\":\"mp\\ud83d\",\"video_codec\":\"h264\"}",
            "{\"version\":1,\"container\":\"mp\\ude00\",\"video_codec\":\"h264\"}",
            "{\"version\":1,\"container\":5,\"video_codec\":\"h264\"}",
            "{\"version\":1,\"container\":\"mp4\",\"video_codec\":\"h264\",\"width\":99999999999999999999}",
            "{\"version\":1,\"container\":\"mp4\",\"video_codec\":\"h264\",\"width\":-3}",
            "{\"version\":1,\"container\":\"mp4\",\"video_codec\":\"h264\",\"width\":1.5}",
            "{\"version\":-1,\"container\":\"mp4\",\"video_codec\":\"h264\"}",
            "{\"version\":1,\"future\":1e,\"container\":\"mp4\",\"video_codec\":\"h264\"}",
            "{\"version\":1,\"container\":\"mp4\",\"video_codec\":\"h264\",\"frame_rate\":1.}",
            "{\"version\":1,\"container\":\"mp4\",\"video_codec\":\"h264\",\"frame_rate\":1e400}",
            "{\"version\":1,\"container\":\"mp4\",\"video_codec\":\"h264\",\"loudness_target_lufs\":1e400}",
            "{\"version\":1.0000000000000001,\"container\":\"mp4\",\"video_codec\":\"h264\"}",
            "{\"version\":1,\"container\":\"mp4\",\"video_codec\":\"h264\",\"target_bytes\":18446744073709551616}",
            "{\"version\":1,\"container\":\"mp4\",\"video_codec\":\"h264\",\"width\":01}",
        ];
        for text in cases {
            assert!(ExportPresetMetadata::from_json(text).is_err(), "accepted hostile preset: {text:?}");
        }
        assert!(matches!(
            ExportPresetMetadata::from_json("{\"version\":2,\"container\":\"mp4\",\"video_codec\":\"h264\"}"),
            Err(Error::UnsupportedVersion(2))
        ));
        // Valid exponent notation and exact whole-number forms are accepted; `u64::MAX` too.
        let p = ExportPresetMetadata::from_json(
            "{\"version\":1,\"container\":\"mp4\",\"video_codec\":\"h264\",\"frame_rate\":1e2,\"target_bytes\":18446744073709551615}",
        )
        .unwrap();
        assert_eq!(p.frame_rate, Some(100.0));
        assert_eq!(p.target_bytes, Some(u64::MAX));
        let p = ExportPresetMetadata::from_json("{\"version\":1.0,\"container\":\"mp4\",\"video_codec\":\"h264\",\"width\":12300e-2}").unwrap();
        assert_eq!(p.version, 1);
        assert_eq!(p.width, 123);
    }

    #[test]
    fn sidecar_path_uses_the_complete_file_name() {
        // The suffix follows the whole file name, so `clip.mp4` and `clip.mov` keep separate
        // presets instead of overwriting one shared `clip.craft-export.json`.
        assert_eq!(ExportPresetMetadata::sidecar_path_for(Path::new("movie.mp4")), Path::new("movie.mp4.craft-export.json"));
        assert_eq!(ExportPresetMetadata::sidecar_path_for(Path::new("a.b.mkv")), Path::new("a.b.mkv.craft-export.json"));
        assert_ne!(ExportPresetMetadata::sidecar_path_for(Path::new("clip.mp4")), ExportPresetMetadata::sidecar_path_for(Path::new("clip.mov")));
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn sidecar_round_trip() {
        let dir = craft_media_testkit::private_dir("preset-sidecar");
        let video = dir.join("clip.mp4");
        let p = full();
        let written = p.write_sidecar(&video).unwrap();
        assert_eq!(written, ExportPresetMetadata::sidecar_path_for(&video));
        assert!(written.exists());
        assert_eq!(ExportPresetMetadata::read_sidecar(&video).unwrap(), p);
        assert_eq!(ExportPresetMetadata::read_for_video(&video).unwrap(), p, "falls back to the sidecar");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn source_binding_round_trips_through_json_only_when_present() {
        let p = full();
        assert!(!p.to_json().contains("\"source\""), "an unbound preset writes no source");
        let bound = p.clone().with_source(SourceBinding { size: 3, fingerprint: 7 });
        let json = bound.to_json();
        assert!(json.contains("\"source\""));
        assert_eq!(ExportPresetMetadata::from_json(&json).unwrap(), bound);
        // Unknown binding keys are skipped and the known ones may come in any order.
        let parsed = ExportPresetMetadata::from_json(
            "{\"version\":1,\"container\":\"mp4\",\"video_codec\":\"h264\",\"source\":{\"future\":true,\"fingerprint\":3,\"size\":1}}",
        )
        .unwrap();
        assert_eq!(parsed.source, Some(SourceBinding { size: 1, fingerprint: 3 }));
        for bad in [
            "{\"version\":1,\"container\":\"mp4\",\"video_codec\":\"h264\",\"source\":5}",
            "{\"version\":1,\"container\":\"mp4\",\"video_codec\":\"h264\",\"source\":{}}",
            "{\"version\":1,\"container\":\"mp4\",\"video_codec\":\"h264\",\"source\":{\"size\":1}}",
            "{\"version\":1,\"container\":\"mp4\",\"video_codec\":\"h264\",\"source\":{\"fingerprint\":1}}",
            "{\"version\":1,\"container\":\"mp4\",\"video_codec\":\"h264\",\"source\":{\"size\":1,\"size\":2,\"fingerprint\":3}}",
            "{\"version\":1,\"container\":\"mp4\",\"video_codec\":\"h264\",\"source\":{\"size\":-1,\"fingerprint\":3}}",
        ] {
            assert!(ExportPresetMetadata::from_json(bad).is_err(), "accepted hostile source: {bad:?}");
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn bound_sidecar_reads_only_for_the_video_it_was_written_for() {
        let dir = craft_media_testkit::private_dir("preset-source-binding");
        let video = dir.join("clip.mp4");
        std::fs::write(&video, b"first export bytes").unwrap();
        let p = full();
        p.write_sidecar_for(&video).unwrap();
        let bound = ExportPresetMetadata::read_sidecar(&video).unwrap();
        assert_eq!(bound.source.map(|s| s.size), Some(std::fs::metadata(&video).unwrap().len()), "records the video size");
        let mut back = ExportPresetMetadata::read_for_video(&video).unwrap();
        assert_eq!(back, bound, "a matching binding reads");
        back.source = None;
        assert_eq!(back, p, "the recorded binding does not change the preset");

        // Same path, same-length replacement: the fingerprint catches it.
        std::fs::write(&video, b"second export byte").unwrap();
        assert!(matches!(ExportPresetMetadata::read_for_video(&video), Err(Error::Mismatch)));
        // A different size is also a mismatch.
        std::fs::write(&video, b"changed").unwrap();
        assert!(matches!(ExportPresetMetadata::read_for_video(&video), Err(Error::Mismatch)));
        // A bound sidecar whose video is gone cannot be verified.
        std::fs::remove_file(&video).unwrap();
        assert!(matches!(ExportPresetMetadata::read_for_video(&video), Err(Error::Mismatch)));

        // A legacy sidecar (no binding) keeps the old contract: the path name is the identity.
        std::fs::write(&video, b"whatever is here now").unwrap();
        let legacy = full().with_name("legacy");
        legacy.write_sidecar(&video).unwrap();
        assert!(ExportPresetMetadata::read_sidecar(&video).unwrap().source.is_none());
        assert_eq!(ExportPresetMetadata::read_for_video(&video).unwrap(), legacy);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_bound_save_does_not_displace_a_successors_sidecar() {
        let dir = craft_media_testkit::private_dir("preset-bound-publication");
        let video = dir.join("clip.mp4");
        std::fs::write(&video, b"first export").unwrap();
        let stale_binding = SourceBinding::for_file(&video).unwrap();
        let stale = full().with_name("stale");
        // A successor replaces the video and publishes a sidecar matching it.
        std::fs::write(&video, b"second export").unwrap();
        let successor = full().with_name("successor");
        successor.write_sidecar_for(&video).unwrap();
        // The first save resumes with the binding it sampled before the replacement; publishing
        // it would leave a sidecar recovery refuses in place of the successor's valid one.
        let err = stale.publish_sidecar(&video, Some(&stale_binding)).unwrap_err();
        assert!(matches!(err, Error::Mismatch), "{err:?}");
        assert_eq!(ExportPresetMetadata::read_sidecar(&video).unwrap().name.as_deref(), Some("successor"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn source_binding_samples_only_the_ends_of_a_large_video() {
        let dir = craft_media_testkit::private_dir("preset-source-sample");
        let video = dir.join("big.mp4");
        let len = 3 * (1 << 20);
        let mut bytes = vec![0u8; len];
        std::fs::write(&video, &bytes).unwrap();
        let before = SourceBinding::for_file(&video).unwrap();
        assert_eq!(before.size, len as u64);
        bytes[len / 2] = 0xFF;
        std::fs::write(&video, &bytes).unwrap();
        assert_eq!(SourceBinding::for_file(&video).unwrap(), before, "the middle is not sampled");
        bytes[0] = 0xFF;
        std::fs::write(&video, &bytes).unwrap();
        assert_ne!(SourceBinding::for_file(&video).unwrap(), before, "the first MiB is sampled");
        bytes[0] = 0;
        bytes[len - 1] = 0xFF;
        std::fs::write(&video, &bytes).unwrap();
        assert_ne!(SourceBinding::for_file(&video).unwrap(), before, "the last MiB is sampled");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn write_sidecar_validates_before_replacing_a_readable_sidecar() {
        let dir = craft_media_testkit::private_dir("preset-sidecar-validate");
        let video = dir.join("clip.mp4");
        let p = full();
        p.write_sidecar(&video).unwrap();
        // Unsupported version, non-finite setting, and oversized payload are all rejected
        // without touching the committed sidecar.
        let mut bad_version = full();
        bad_version.version = 2;
        assert!(matches!(bad_version.write_sidecar(&video), Err(Error::UnsupportedVersion(2))));
        assert_eq!(ExportPresetMetadata::read_sidecar(&video).unwrap(), p);
        let bad_finite = full().with_frame_rate(f64::INFINITY);
        assert!(bad_finite.write_sidecar(&video).is_err());
        assert_eq!(ExportPresetMetadata::read_sidecar(&video).unwrap(), p);
        let oversized = full().with_name("a".repeat(MAX_PRESET_BYTES));
        assert!(oversized.write_sidecar(&video).is_err());
        assert_eq!(ExportPresetMetadata::read_sidecar(&video).unwrap(), p);
        // A valid payload at exactly the reader's limit is still writable and readable.
        let base_len = full().with_name("").to_json().len();
        let exact = full().with_name("a".repeat(MAX_PRESET_BYTES - base_len));
        assert_eq!(exact.to_json().len(), MAX_PRESET_BYTES);
        exact.write_sidecar(&video).unwrap();
        assert_eq!(ExportPresetMetadata::read_sidecar(&video).unwrap(), exact);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn write_sidecar_publishes_a_destination_name_at_the_component_limit() {
        let dir = craft_media_testkit::private_dir("preset-sidecar-long");
        // The sidecar name is the video name plus the suffix, and 250 bytes is still a valid
        // file name on the common filesystems while leaving no room for a staging suffix
        // appended to it (the staging name must be independent of the destination name).
        let video = dir.join(format!("{}.mp4", "a".repeat(250 - EXPORT_PRESET_SIDECAR_SUFFIX.len() - 4)));
        let sidecar = ExportPresetMetadata::sidecar_path_for(&video);
        assert_eq!(sidecar.file_name().map(|n| n.len()), Some(250));
        let p = full();
        let written = p.write_sidecar(&video).unwrap();
        assert_eq!(written, sidecar);
        assert_eq!(ExportPresetMetadata::read_sidecar(&video).unwrap(), p);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn embedded_errors_fall_back_to_a_readable_sidecar() {
        let sidecar = full();
        // Both sources present, embedded entry unsupported: the sidecar recovers the preset.
        let recovered = ExportPresetMetadata::recover_preset(Err(Error::UnsupportedVersion(2)), Ok(sidecar.clone())).unwrap();
        assert_eq!(recovered, sidecar);
        // No usable sidecar: the embedded error surfaces instead of a plain Missing.
        let missing_sidecar = Err(Error::Io(std::io::Error::new(std::io::ErrorKind::NotFound, "no sidecar")));
        assert!(matches!(
            ExportPresetMetadata::recover_preset(Err(Error::UnsupportedVersion(2)), missing_sidecar),
            Err(Error::UnsupportedVersion(2))
        ));
        // Both sources fail: the documented precedence keeps the embedded error, so a
        // malformed sidecar never hides an unsupported embedded schema.
        let malformed_sidecar = Err(Error::Invalid("sidecar is not UTF-8".into()));
        assert!(matches!(
            ExportPresetMetadata::recover_preset(Err(Error::UnsupportedVersion(2)), malformed_sidecar),
            Err(Error::UnsupportedVersion(2))
        ));
        // A readable embedded preset wins; no embedded entry + no sidecar is Missing.
        let embedded = full().with_name("embedded");
        assert_eq!(ExportPresetMetadata::recover_preset(Ok(Some(embedded.clone())), Ok(sidecar.clone())).unwrap(), embedded);
        let missing_sidecar = Err(Error::Io(std::io::Error::new(std::io::ErrorKind::NotFound, "no sidecar")));
        assert!(matches!(ExportPresetMetadata::recover_preset(Ok(None), missing_sidecar), Err(Error::Missing)));
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn embedded_error_wins_over_a_malformed_sidecar_file() {
        let dir = craft_media_testkit::private_dir("preset-sidecar-malformed");
        let video = dir.join("clip.mp4");
        std::fs::write(ExportPresetMetadata::sidecar_path_for(&video), b"not a preset").unwrap();
        let sidecar = ExportPresetMetadata::read_sidecar(&video);
        assert!(sidecar.is_err(), "the sidecar really is malformed");
        assert!(matches!(ExportPresetMetadata::recover_preset(Err(Error::UnsupportedVersion(2)), sidecar), Err(Error::UnsupportedVersion(2))));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn read_for_video_without_any_preset_is_missing_not_an_io_error() {
        let dir = craft_media_testkit::private_dir("preset-missing");
        let video = dir.join("nothing.mp4");
        assert!(matches!(ExportPresetMetadata::read_for_video(&video), Err(Error::Missing)));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn metadata_entry_uses_the_documented_key() {
        let p = full();
        let (key, value) = p.metadata_entry();
        assert_eq!(key, EXPORT_PRESET_METADATA_KEY);
        assert_eq!(ExportPresetMetadata::from_json(&value).unwrap(), p);
    }

    #[cfg(feature = "isobmff")]
    #[test]
    fn preset_is_read_from_mp4_metadata() {
        use crate::isobmff::{FourCc, Metadata, Mp4File};
        let p = full();
        let (key, value) = p.metadata_entry();
        let file = Mp4File {
            major_brand: FourCc(*b"isom"),
            minor_version: 512,
            compatible_brands: Vec::new(),
            is_quicktime: false,
            timescale: 1000,
            duration: 0,
            tracks: Vec::new(),
            metadata: Metadata { entries: vec![("©nam".into(), "x".into()), (key, value)] },
            fragmented: false,
            moov_offset: 0,
            fragment_count: 0,
            chpl_chapters: Vec::new(),
        };
        assert_eq!(ExportPresetMetadata::from_mp4_file(&file).unwrap(), Some(p));
        let bare = Mp4File { metadata: Metadata::default(), ..file };
        assert_eq!(ExportPresetMetadata::from_mp4_file(&bare).unwrap(), None);
    }
}
