//! Export preset metadata: the settings an export was made with, stored with (or beside) the
//! exported file so dropping a finished video back into an export dialog restores its preset.
//!
//! [`ExportPresetMetadata`] is a small versioned JSON block. It travels two ways:
//!
//! - as a container metadata entry under [`EXPORT_PRESET_METADATA_KEY`], for muxers that store
//!   arbitrary text keys ([`ExportPresetMetadata::metadata_entry`] builds the entry,
//!   [`ExportPresetMetadata::from_mp4_file`] reads it back from an MP4/MOV);
//! - as a sidecar file `<name>.craft-export.json` next to the video
//!   ([`ExportPresetMetadata::write_sidecar`] / [`read_sidecar`](ExportPresetMetadata::read_sidecar)),
//!   which needs nothing from the container.
//!
//! This crate's own MP4 writer stores only `©xxx` text atoms, so it cannot embed the entry itself;
//! the sidecar is the path that works with every container this crate writes. The JSON reader is
//! hand-written, strict, and bounded; unknown keys are skipped so newer minor revisions stay
//! readable.

use std::fmt;
use std::path::{Path, PathBuf};

/// Metadata key the preset JSON is stored under in containers that hold named text entries.
pub const EXPORT_PRESET_METADATA_KEY: &str = "com.craft.export-preset";
/// Suffix of the sidecar file written next to an exported video.
pub const EXPORT_PRESET_SIDECAR_SUFFIX: &str = ".craft-export.json";
/// The preset JSON schema version this build writes and reads.
pub const EXPORT_PRESET_VERSION: u32 = 1;

/// Largest preset block a reader will parse.
const MAX_PRESET_BYTES: usize = 1 << 20;

/// The settings one export was made with.
#[derive(Clone, Debug, Default, PartialEq)]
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
}

/// Preset metadata errors.
#[derive(Debug)]
pub enum Error {
    /// Reading or writing the sidecar failed.
    Io(std::io::Error),
    /// The preset block is malformed.
    Invalid(String),
    /// The block was written by a newer schema.
    UnsupportedVersion(u32),
    /// No preset metadata is stored with (or beside) the file.
    Missing,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Io(e) => write!(f, "export preset I/O error: {e}"),
            Error::Invalid(s) => write!(f, "invalid export preset metadata: {s}"),
            Error::UnsupportedVersion(v) => write!(f, "unsupported export preset version {v}"),
            Error::Missing => write!(f, "no export preset metadata found"),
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

    /// The `(key, value)` pair to store in a container's named text metadata.
    pub fn metadata_entry(&self) -> (String, String) {
        (EXPORT_PRESET_METADATA_KEY.to_string(), self.to_json())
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

    /// The sidecar path for a video file: `<stem>.craft-export.json` beside it.
    pub fn sidecar_path_for(video_path: &Path) -> PathBuf {
        match video_path.file_stem() {
            Some(stem) => video_path.with_file_name(format!("{}.craft-export.json", stem.to_string_lossy())),
            None => {
                let mut s = video_path.as_os_str().to_os_string();
                s.push(EXPORT_PRESET_SIDECAR_SUFFIX);
                PathBuf::from(s)
            }
        }
    }

    /// Write this preset to the sidecar path of `video_path`, through a temporary sibling.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn write_sidecar(&self, video_path: &Path) -> Result<PathBuf> {
        use std::io::Write;
        let path = Self::sidecar_path_for(video_path);
        let tmp = path.with_file_name(format!("{}.tmp", path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()));
        {
            let mut f = std::fs::File::create(&tmp)?;
            f.write_all(self.to_json().as_bytes())?;
            f.sync_all()?;
        }
        match std::fs::rename(&tmp, &path) {
            Ok(()) => Ok(path),
            Err(e) => {
                // Windows cannot rename over an existing file.
                if path.exists() {
                    let _ = std::fs::remove_file(&path);
                    std::fs::rename(&tmp, &path)?;
                    Ok(path)
                } else {
                    Err(e.into())
                }
            }
        }
    }

    /// Read the sidecar preset belonging to `video_path`.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn read_sidecar(video_path: &Path) -> Result<Self> {
        let path = Self::sidecar_path_for(video_path);
        let bytes = std::fs::read(&path)?;
        let text = String::from_utf8(bytes).map_err(|_| Error::Invalid("sidecar is not UTF-8".into()))?;
        Self::from_json(&text)
    }

    /// Recover the preset for an exported video file: the container metadata entry when the
    /// container carries one (MP4/MOV), otherwise the sidecar. [`Error::Missing`] when neither
    /// exists (a genuine I/O failure to open the file is still an I/O error).
    #[cfg(not(target_arch = "wasm32"))]
    pub fn read_for_video(video_path: &Path) -> Result<Self> {
        #[cfg(feature = "isobmff")]
        {
            if let Ok(file) = std::fs::File::open(video_path)
                && let Ok(parsed) = crate::isobmff::open(&file)
                && let Some(preset) = Self::from_mp4_file(&parsed)?
            {
                return Ok(preset);
            }
        }
        match Self::read_sidecar(video_path) {
            Ok(preset) => Ok(preset),
            Err(Error::Io(e)) if e.kind() == std::io::ErrorKind::NotFound => Err(Error::Missing),
            Err(e) => Err(e),
        }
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

    fn number_token(&mut self) -> Result<&'a [u8]> {
        self.skip_ws();
        let start = self.pos;
        if self.bytes.get(self.pos) == Some(&b'-') {
            self.pos += 1;
        }
        let mut any = false;
        while self.bytes.get(self.pos).is_some_and(|b| matches!(b, b'0'..=b'9' | b'.' | b'e' | b'E' | b'+' | b'-')) {
            any = true;
            self.pos += 1;
        }
        if !any {
            return Err(Error::Invalid(format!("expected a value at byte {start}")));
        }
        Ok(self.bytes.get(start..self.pos).unwrap_or(&[]))
    }

    fn f64_value(&mut self) -> Result<f64> {
        let tok = self.number_token()?;
        let text = std::str::from_utf8(tok).map_err(|_| Error::Invalid("bad number".into()))?;
        text.parse::<f64>().map_err(|_| Error::Invalid(format!("bad number {text:?}")))
    }

    fn u64_value(&mut self) -> Result<u64> {
        let tok = self.number_token()?;
        let text = std::str::from_utf8(tok).map_err(|_| Error::Invalid("bad number".into()))?;
        if let Ok(v) = text.parse::<u64>() {
            return Ok(v);
        }
        let v: f64 = text.parse().map_err(|_| Error::Invalid(format!("bad number {text:?}")))?;
        if v < 0.0 || v.fract() != 0.0 || v > u64::MAX as f64 {
            return Err(Error::Invalid(format!("number {text:?} is not a whole unsigned value")));
        }
        #[allow(clippy::cast_possible_truncation)]
        Ok(v as u64)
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

    fn preset(&mut self) -> Result<ExportPresetMetadata> {
        let mut p = ExportPresetMetadata::default();
        let mut seen: Vec<String> = Vec::new();
        let mut version_seen = false;
        self.eat(b'{')?;
        if self.peek()? == b'}' {
            return invalid("empty export preset object".to_string());
        }
        loop {
            let key = self.string()?;
            if seen.iter().any(|k| k == &key) {
                return Err(Error::Invalid(format!("duplicate preset key {key:?}")));
            }
            seen.push(key.clone());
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
        ];
        for text in cases {
            assert!(ExportPresetMetadata::from_json(text).is_err(), "accepted hostile preset: {text:?}");
        }
        assert!(matches!(
            ExportPresetMetadata::from_json("{\"version\":2,\"container\":\"mp4\",\"video_codec\":\"h264\"}"),
            Err(Error::UnsupportedVersion(2))
        ));
    }

    #[test]
    fn sidecar_path_and_round_trip() {
        assert_eq!(ExportPresetMetadata::sidecar_path_for(Path::new("movie.mp4")), Path::new("movie.craft-export.json"));
        assert_eq!(ExportPresetMetadata::sidecar_path_for(Path::new("a.b.mkv")), Path::new("a.b.craft-export.json"));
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
