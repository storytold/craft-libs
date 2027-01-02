//! ID3v2 tags to edit and write: the metadata, cover and chapters at the start of an MP3 file.
//!
//! [`Tag::read`] takes the tag off the front of a file, [`Tag::set`] and [`Tag::remove`] change
//! single frames, and [`Tag::encode`] gives the bytes to put back in its place. Every frame that
//! is not named stays as it was, bytes and flags included, and a tag keeps its version (2.3 or
//! 2.4). A tag that can't be carried over whole is an error, never a smaller tag. To read lyrics
//! and markers, use [`crate::tags`]; both share one frame parser.
//!
//! ```
//! use craft_audio::id3::{Frame, Tag, Version};
//!
//! let mut file = b"\xff\xfb\x90\x00 the MPEG frames".to_vec();
//! let (mut tag, len) = Tag::read(&file)?.unwrap_or((Tag::new(Version::V2_4), 0));
//! tag.set(&Frame::Text { id: *b"TIT2", text: "Episode 1".into() })?;
//! file.splice(..len, tag.encode());
//!
//! let (tag, _) = Tag::read(&file)?.unwrap();
//! assert_eq!(tag.text(b"TIT2").as_deref(), Some("Episode 1"));
//! # Ok::<(), craft_audio::AudioError>(())
//! ```
//!
//! Not written: unsynchronisation, extended headers (a CRC in one would no longer match), footers
//! and padding. An ID3v1 tag at the end of the file and further ID3v2 tags behind the first are
//! part of what follows the tag, so they stay as they are.
//!
//! Written from the public ID3v2.3.0 and ID3v2.4.0 documents and the ID3v2 Chapter Frame Addendum
//! (id3.org).

use std::borrow::Cow;

use crate::tags::{self, decode, split, unsync};
use crate::{AudioError, Result};

/// Largest tag body the header's size field can describe (2^28 - 1 bytes).
pub const MAX_TAG_BYTES: usize = (1 << 28) - 1;

/// Frames in the ID3v2.3 and 2.4 documents besides the text (`T`) and link (`W`) frames.
const KNOWN: [&[u8; 4]; 33] = [
    b"AENC", b"APIC", b"ASPI", b"CHAP", b"COMM", b"COMR", b"CTOC", b"ENCR", b"EQU2", b"EQUA", b"ETCO", b"GEOB", b"GRID", b"IPLS", b"LINK", b"MCDI",
    b"MLLT", b"OWNE", b"PCNT", b"POPM", b"POSS", b"PRIV", b"RBUF", b"RVA2", b"RVAD", b"RVRB", b"SEEK", b"SIGN", b"SYLT", b"SYTC", b"UFID", b"USER",
    b"USLT",
];

/// The recording date: `TDRC` in 2.4, spread over the others in 2.3.
const DATE: [&[u8; 4]; 5] = [b"TDRC", b"TYER", b"TDAT", b"TIME", b"TRDA"];

/// The ID3v2 versions [`Tag`] reads and writes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Version {
    /// ID3v2.3: text as ISO-8859-1 or UTF-16.
    V2_3,
    /// ID3v2.4: text as UTF-8.
    V2_4,
}

impl Version {
    fn major(self) -> u8 {
        match self {
            Self::V2_3 => 3,
            Self::V2_4 => 4,
        }
    }
}

/// A frame to write.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Frame {
    /// A text frame such as `TIT2` (title), `TALB` (album), `TPE1` (artist), `TRCK` or `TLAN`.
    /// `TDRC` takes a date (`2026`, `2026-05-31`, `2026-05-31T18:30`) in either version; in 2.3 it
    /// is written as `TYER`, `TDAT` and `TIME`.
    Text {
        /// The frame id, `T` and three capitals or digits.
        id: [u8; 4],
        /// The text.
        text: String,
    },
    /// `TXXX`: user-defined text.
    UserText {
        /// What the text is; one frame is kept per description.
        description: String,
        /// The text.
        value: String,
    },
    /// `COMM`: a comment.
    Comment {
        /// ISO 639-2 language code (`eng`, `deu`; `und` when not known).
        language: [u8; 3],
        /// Tells comments apart; empty for the main one.
        description: String,
        /// The comment.
        text: String,
    },
    /// A link frame such as `WOAS` (source) or `WORS` (station).
    Url {
        /// The frame id, `W` and three capitals or digits.
        id: [u8; 4],
        /// The link; characters outside ASCII are percent-encoded.
        url: String,
    },
    /// `WXXX`: a user-defined link.
    UserUrl {
        /// What the link is; one frame is kept per description.
        description: String,
        /// The link; characters outside ASCII are percent-encoded.
        url: String,
    },
    /// `APIC`: an embedded picture.
    Picture {
        /// `image/jpeg` or `image/png`; the caller checks that `data` is that.
        mime: String,
        /// The picture type: 3 is the front cover, 4 the back cover, 0 anything else.
        kind: u8,
        /// A description; may be empty.
        description: String,
        /// The image file.
        data: Vec<u8>,
    },
    /// `CHAP`: a chapter.
    Chapter {
        /// Printable ASCII name a [`Frame::TableOfContents`] refers to; unique in the tag.
        element_id: String,
        /// Start in milliseconds from the start of the audio.
        start_ms: u32,
        /// End in milliseconds.
        end_ms: u32,
        /// The chapter's own frames: title (`TIT2`), link, picture.
        frames: Vec<Frame>,
    },
    /// `CTOC`: the list of chapters.
    TableOfContents {
        /// Printable ASCII name, unique in the tag.
        element_id: String,
        /// The one list that is not inside another.
        top_level: bool,
        /// The children play in this order.
        ordered: bool,
        /// Element ids of the chapters, at most 255.
        children: Vec<String>,
        /// The list's own frames, such as a title.
        frames: Vec<Frame>,
    },
}

/// A frame as the tag stores it: flags and the data they describe.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Stored {
    id: [u8; 4],
    flags: [u8; 2],
    data: Vec<u8>,
}

/// An ID3v2 tag being edited.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tag {
    version: Version,
    frames: Vec<Stored>,
    discarded: Vec<String>,
}

impl Tag {
    /// An empty tag.
    pub fn new(version: Version) -> Self {
        Self { version, frames: Vec::new(), discarded: Vec::new() }
    }

    /// The tag at the start of `bytes` and the number of bytes it takes there; `None` when `bytes`
    /// does not start with one. Only the tag has to be in `bytes`, not the audio.
    ///
    /// # Errors
    /// [`AudioError::Unsupported`] for ID3v2.2 and unknown versions, [`AudioError::Malformed`] for a
    /// tag that is cut off or has anything but frames and padding in it: writing such a tag again
    /// would lose the part that can't be read.
    pub fn read(bytes: &[u8]) -> Result<Option<(Self, usize)>> {
        if !bytes.starts_with(b"ID3") {
            return Ok(None);
        }
        let cut = || AudioError::Malformed("the ID3 tag is cut off".into());
        let &[_, _, _, major, _, flags, ..] = bytes else { return Err(cut()) };
        let (version, known_flags) = match major {
            3 => (Version::V2_3, 0xE0),
            4 => (Version::V2_4, 0xF0),
            _ => return Err(AudioError::Unsupported(format!("editing an ID3v2.{major} tag"))),
        };
        if flags & !known_flags != 0 {
            return Err(AudioError::Unsupported("an ID3 tag with unknown flags".into()));
        }
        let size = bytes.get(6..10).ok_or_else(cut)?;
        let size = tags::syncsafe(size).ok_or_else(|| AudioError::Malformed("ID3 tag size".into()))?;
        let end = size.saturating_add(10);
        let raw = bytes.get(10..end).ok_or_else(cut)?;
        let total = if major == 4 && flags & 0x10 != 0 { end.saturating_add(10) } else { end };
        if total > bytes.len() {
            return Err(cut());
        }
        // 2.3 applies unsynchronisation to the tag as a whole, 2.4 to each frame.
        let unsynced = flags & 0x80 != 0;
        let body = if major == 3 && unsynced { Cow::Owned(unsync(raw)) } else { Cow::Borrowed(raw) };
        let frames = tags::frames_offset(&body, major, flags)
            .and_then(|at| body.get(at..))
            .ok_or_else(|| AudioError::Malformed("ID3 extended header".into()))?;
        let mut tag = Self::new(version);
        tag.read_frames(frames, major == 4 && unsynced)?;
        Ok(Some((tag, total)))
    }

    fn read_frames(&mut self, body: &[u8], all_unsync: bool) -> Result<()> {
        let major = self.version.major();
        let mut at = 0usize;
        while let Some(rest) = body.get(at..)
            && !rest.is_empty()
        {
            if rest.iter().all(|&b| b == 0) {
                break; // padding
            }
            let raw = tags::frame_at(body, at, major).ok_or_else(|| AudioError::Malformed("an ID3 frame can't be read".into()))?;
            if self.frames.len() >= tags::MAX_FRAMES {
                return Err(AudioError::TooLarge("too many frames in the ID3 tag".into()));
            }
            at = raw.end;
            // "Discard this frame if the tag is altered and you don't know it."
            let discard = if major == 3 { 0x80 } else { 0x40 };
            if raw.flags[0] & discard != 0 && !is_known(&raw.id) {
                self.discarded.push(name(&raw.id));
                continue;
            }
            let mut flags = raw.flags;
            if all_unsync {
                flags[1] |= 0x02;
            }
            let mut frame = Stored { id: raw.id, flags, data: raw.data.to_vec() };
            self.forget_byte_offsets(&mut frame);
            self.frames.push(frame);
        }
        Ok(())
    }

    /// A chapter can also give its place as byte offsets in the file, which win over its times. They
    /// are wrong once the tag in front of the audio changes size, so they are marked unused.
    fn forget_byte_offsets(&self, frame: &mut Stored) {
        if &frame.id != b"CHAP" {
            return;
        }
        let Some(data) = self.data(frame) else { return };
        let at = data.len() - split(0, &data).1.len() + 8;
        if data.get(at..at + 8).is_none_or(|offsets| offsets == [0xFF; 8]) {
            return;
        }
        let mut data = data.into_owned();
        if let Some(offsets) = data.get_mut(at..at + 8) {
            offsets.fill(0xFF);
        }
        frame.data = data;
        frame.flags[1] = 0;
    }

    /// The version the tag is written in.
    pub fn version(&self) -> Version {
        self.version
    }

    /// Frame ids in order, repeated ones included.
    pub fn ids(&self) -> impl Iterator<Item = String> + '_ {
        self.frames.iter().map(|f| name(&f.id))
    }

    /// Frames [`Tag::read`] left out: ones no ID3 document describes, whose flags ask to be dropped
    /// when a program that doesn't know them changes the tag.
    pub fn discarded(&self) -> &[String] {
        &self.discarded
    }

    /// The text of the first `id` frame, a `T` frame other than `TXXX`; `None` without a readable one.
    pub fn text(&self, id: &[u8; 4]) -> Option<String> {
        if id[0] != b'T' || id == b"TXXX" {
            return None;
        }
        let data = self.data(self.frames.iter().find(|f| &f.id == id)?)?;
        let (&enc, text) = data.split_first()?;
        Some(decode(enc, text))
    }

    /// How many bytes of frames, each with a 10-byte header, still fit. Check it before loading a
    /// picture; [`Tag::set`] refuses what doesn't fit.
    pub fn room(&self) -> usize {
        MAX_TAG_BYTES.saturating_sub(self.body_len())
    }

    fn body_len(&self) -> usize {
        self.frames.iter().map(Stored::len).sum()
    }

    /// Puts `frame` in the tag, in place of the one it updates: the same id for text and links, the
    /// same description for `TXXX`, `WXXX` and `COMM` (in any language), the same type for pictures
    /// and the same element id for chapters and lists of chapters.
    ///
    /// # Errors
    /// [`AudioError::Unsupported`] for a bad id, a date 2.3 has no frames for, or when an existing
    /// frame is compressed or encrypted so that it can't be told whether this one updates it;
    /// [`AudioError::TooLarge`] when the tag would outgrow the format. The tag is unchanged then.
    pub fn set(&mut self, frame: &Frame) -> Result<()> {
        self.set_within(frame, MAX_TAG_BYTES)
    }

    fn set_within(&mut self, frame: &Frame, max: usize) -> Result<()> {
        let new = to_stored(self.version, frame)?;
        let old = self.frames.iter().map(|f| self.updates(frame, f)).collect::<Result<Vec<bool>>>()?;
        let kept: usize = self.frames.iter().zip(&old).filter(|(_, old)| !**old).map(|(f, _)| f.len()).sum();
        let len = new.iter().map(Stored::len).fold(kept, usize::saturating_add);
        if len > max {
            return Err(AudioError::TooLarge(format!("ID3 tag of {len} bytes")));
        }
        let at = old.iter().position(|old| *old).unwrap_or(self.frames.len());
        let mut old = old.into_iter();
        self.frames.retain(|_| !old.next().unwrap_or(false));
        self.frames.splice(at..at, new);
        Ok(())
    }

    /// Takes every `id` frame out of the tag; for `TDRC` also the frames 2.3 has for the date.
    pub fn remove(&mut self, id: &[u8; 4]) {
        self.frames.retain(|f| !same_id(id, &f.id));
    }

    /// Takes out what [`Tag::set`] with `frame` would replace, and leaves its place empty: only the
    /// front cover, say, or only the comment without a description.
    ///
    /// # Errors
    /// As [`Tag::set`] when an existing frame is compressed or encrypted.
    pub fn remove_counterpart(&mut self, frame: &Frame) -> Result<()> {
        let old = self.frames.iter().map(|f| self.updates(frame, f)).collect::<Result<Vec<bool>>>()?;
        let mut old = old.into_iter();
        self.frames.retain(|_| !old.next().unwrap_or(false));
        Ok(())
    }

    /// The whole tag, to go in front of the audio in place of the old one. Empty when the tag has no
    /// frames, as the format doesn't allow an empty tag.
    pub fn encode(&self) -> Vec<u8> {
        if self.frames.is_empty() {
            return Vec::new();
        }
        let len = self.body_len();
        let mut out = Vec::with_capacity(len.saturating_add(10));
        out.extend_from_slice(b"ID3");
        out.extend_from_slice(&[self.version.major(), 0, 0]);
        out.extend_from_slice(&syncsafe(len));
        for f in &self.frames {
            f.write(&mut out, self.version);
        }
        out
    }

    /// The frame's data without what its flags add; `None` when it is compressed or encrypted.
    fn data<'a>(&self, frame: &'a Stored) -> Option<Cow<'a, [u8]>> {
        tags::frame_data(frame.flags, &frame.data, self.version.major(), false)
    }

    /// Whether `new` takes the place of `old`.
    fn updates(&self, new: &Frame, old: &Stored) -> Result<bool> {
        let id = new.id();
        if !same_id(&id, &old.id) {
            return Ok(false);
        }
        if matches!(new, Frame::Text { .. } | Frame::Url { .. }) {
            return Ok(true);
        }
        let data = self
            .data(old)
            .ok_or_else(|| AudioError::Unsupported(format!("changing `{}` in an ID3 tag that has it compressed or encrypted", name(&id))))?;
        let (enc, rest) = data.split_first().map_or((0, &[][..]), |(&enc, rest)| (enc, rest));
        let described = |rest: &[u8], description: &str| decode(enc, split(enc, rest).0) == description;
        Ok(match new {
            Frame::Text { .. } | Frame::Url { .. } => true,
            Frame::UserText { description, .. } | Frame::UserUrl { description, .. } => described(rest, description),
            Frame::Comment { description, .. } => described(rest.get(3..).unwrap_or_default(), description),
            Frame::Picture { kind, .. } => split(0, rest).1.first() == Some(kind),
            Frame::Chapter { element_id, .. } | Frame::TableOfContents { element_id, .. } => split(0, &data).0 == element_id.as_bytes(),
        })
    }
}

impl Stored {
    /// Bytes in the tag, frame header included.
    fn len(&self) -> usize {
        self.data.len().saturating_add(10)
    }

    /// The caller has checked that the frame fits in a tag.
    fn write(&self, out: &mut Vec<u8>, version: Version) {
        out.extend_from_slice(&self.id);
        out.extend_from_slice(&match version {
            Version::V2_3 => (self.data.len() as u32).to_be_bytes(),
            Version::V2_4 => syncsafe(self.data.len()),
        });
        out.extend_from_slice(&self.flags);
        out.extend_from_slice(&self.data);
    }
}

impl Frame {
    fn id(&self) -> [u8; 4] {
        match self {
            Self::Text { id, .. } | Self::Url { id, .. } => *id,
            Self::UserText { .. } => *b"TXXX",
            Self::Comment { .. } => *b"COMM",
            Self::UserUrl { .. } => *b"WXXX",
            Self::Picture { .. } => *b"APIC",
            Self::Chapter { .. } => *b"CHAP",
            Self::TableOfContents { .. } => *b"CTOC",
        }
    }
}

fn is_known(id: &[u8; 4]) -> bool {
    matches!(id[0], b'T' | b'W') || KNOWN.contains(&id)
}

/// Whether setting or removing `id` concerns a frame `old`.
fn same_id(id: &[u8; 4], old: &[u8; 4]) -> bool {
    id == old || (id == b"TDRC" && DATE.contains(&old))
}

fn name(id: &[u8; 4]) -> String {
    String::from_utf8_lossy(id).into_owned()
}

/// `frame` as the frames that store it: one, but for a date in 2.3.
fn to_stored(version: Version, frame: &Frame) -> Result<Vec<Stored>> {
    let id = frame.id();
    let mut b = Vec::new();
    match frame {
        Frame::Text { text, .. } => {
            check_id(&id, b'T')?;
            if version == Version::V2_3 && &id == b"TDRC" {
                return date_v23(text);
            }
            push_text(&mut b, version, "", None, text);
        }
        Frame::UserText { description, value } => push_text(&mut b, version, "", Some(description), value),
        Frame::Comment { language, description, text } => {
            if !language.iter().all(u8::is_ascii_alphabetic) {
                return Err(AudioError::Unsupported("an ID3 language is three letters".into()));
            }
            push_text(&mut b, version, &String::from_utf8_lossy(language), Some(description), text);
        }
        Frame::Url { url, .. } => {
            check_id(&id, b'W')?;
            b = ascii_url(url);
        }
        Frame::UserUrl { description, url } => {
            let enc = encoding(version, &[description]);
            b.push(enc);
            push_terminated(&mut b, enc, description);
            b.extend(ascii_url(url));
        }
        Frame::Picture { mime, kind, description, data } => {
            let enc = encoding(version, &[description]);
            b.push(enc);
            b.extend(ascii_url(mime));
            b.extend_from_slice(&[0, *kind]);
            push_terminated(&mut b, enc, description);
            b.extend_from_slice(data);
        }
        Frame::Chapter { element_id, start_ms, end_ms, frames } => {
            push_element_id(&mut b, element_id)?;
            b.extend_from_slice(&start_ms.to_be_bytes());
            b.extend_from_slice(&end_ms.to_be_bytes());
            b.extend_from_slice(&[0xFF; 8]); // no byte offsets
            push_frames(&mut b, version, frames)?;
        }
        Frame::TableOfContents { element_id, top_level, ordered, children, frames } => {
            push_element_id(&mut b, element_id)?;
            b.push(u8::from(*top_level) << 1 | u8::from(*ordered));
            b.push(u8::try_from(children.len()).map_err(|_| AudioError::TooLarge("more than 255 chapters in one table of contents".into()))?);
            for c in children {
                push_element_id(&mut b, c)?;
            }
            push_frames(&mut b, version, frames)?;
        }
    }
    Ok(vec![Stored { id, flags: [0, 0], data: b }])
}

/// The frames inside a chapter or a list of chapters.
fn push_frames(b: &mut Vec<u8>, version: Version, frames: &[Frame]) -> Result<()> {
    for f in frames {
        for stored in to_stored(version, f)? {
            if stored.len().saturating_add(b.len()) > MAX_TAG_BYTES {
                return Err(AudioError::TooLarge("ID3 chapter".into()));
            }
            stored.write(b, version);
        }
    }
    Ok(())
}

/// 2.3 has a frame for the year, one for day and month and one for hour and minute.
fn date_v23(text: &str) -> Result<Vec<Stored>> {
    let unsupported = || AudioError::Unsupported(format!("the date `{text}` in an ID3v2.3 tag; use YYYY, YYYY-MM-DD or YYYY-MM-DDTHH:MM"));
    // The digits of `text` where `shape` has a `0`; everything else has to be the same.
    let digits = |shape: &str| -> Option<String> {
        let same = text.len() == shape.len() && text.bytes().zip(shape.bytes()).all(|(t, s)| if s == b'0' { t.is_ascii_digit() } else { t == s });
        same.then(|| text.chars().filter(char::is_ascii_digit).collect())
    };
    let d = ["0000", "0000-00-00", "0000-00-00T00:00"].iter().find_map(|shape| digits(shape)).ok_or_else(unsupported)?;
    let part = |from: usize, to: usize| d.get(from..to).unwrap_or_default();
    let mut out = Vec::new();
    for (id, text) in [(b"TYER", part(0, 4).to_owned()), (b"TDAT", format!("{}{}", part(6, 8), part(4, 6))), (b"TIME", part(8, 12).to_owned())] {
        if !text.is_empty() {
            out.extend(to_stored(Version::V2_3, &Frame::Text { id: *id, text })?);
        }
    }
    Ok(out)
}

fn check_id(id: &[u8; 4], first: u8) -> Result<()> {
    let user_defined = &id[1..] == b"XXX";
    if id[0] == first && !user_defined && id.iter().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit()) {
        Ok(())
    } else {
        Err(AudioError::Unsupported(format!("`{}` is not a {} frame id", name(id), char::from(first))))
    }
}

/// The encoding byte to use for all of `texts`: UTF-8 in 2.4, and in 2.3 ISO-8859-1, or UTF-16 for
/// what that can't hold.
fn encoding(version: Version, texts: &[&str]) -> u8 {
    match version {
        Version::V2_4 => 3,
        Version::V2_3 => u8::from(texts.iter().any(|t| t.chars().any(|c| u32::from(c) > 0xFF))),
    }
}

/// Encoding byte, language, description and text, as far as the frame has them.
fn push_text(b: &mut Vec<u8>, version: Version, language: &str, description: Option<&str>, text: &str) {
    let enc = encoding(version, &[description.unwrap_or_default(), text]);
    b.push(enc);
    b.extend_from_slice(language.as_bytes());
    if let Some(description) = description {
        push_terminated(b, enc, description);
    }
    push_encoded(b, enc, text);
}

fn push_encoded(b: &mut Vec<u8>, enc: u8, s: &str) {
    match enc {
        0 => b.extend(s.chars().map(|c| u8::try_from(u32::from(c)).unwrap_or(b'?'))),
        1 => {
            b.extend_from_slice(&[0xFF, 0xFE]);
            b.extend(s.encode_utf16().flat_map(u16::to_le_bytes));
        }
        _ => b.extend_from_slice(s.as_bytes()),
    }
}

fn push_terminated(b: &mut Vec<u8>, enc: u8, s: &str) {
    push_encoded(b, enc, &s.replace('\0', ""));
    b.extend_from_slice(if enc == 1 { &[0, 0] } else { &[0] });
}

/// Element ids are NUL-terminated ISO-8859-1; ASCII without spaces is safe with every reader.
fn push_element_id(b: &mut Vec<u8>, id: &str) -> Result<()> {
    if id.is_empty() || !id.bytes().all(|c| c.is_ascii_graphic()) {
        return Err(AudioError::Unsupported(format!("bad ID3 element id `{id}`")));
    }
    b.extend_from_slice(id.as_bytes());
    b.push(0);
    Ok(())
}

/// Links are ISO-8859-1 in ID3; anything outside ASCII is percent-encoded.
fn ascii_url(s: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(s.len());
    for c in s.bytes() {
        if c.is_ascii() && c != 0 {
            out.push(c);
        } else {
            out.extend_from_slice(format!("%{c:02X}").as_bytes());
        }
    }
    out
}

/// `n` in four bytes of seven bits; callers keep it within [`MAX_TAG_BYTES`].
fn syncsafe(n: usize) -> [u8; 4] {
    [21, 14, 7, 0].map(|shift| ((n >> shift) & 0x7F) as u8)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(id: &[u8; 4], text: &str) -> Frame {
        Frame::Text { id: *id, text: text.into() }
    }

    fn picture(kind: u8, data: &[u8]) -> Frame {
        Frame::Picture { mime: "image/png".into(), kind, description: String::new(), data: data.into() }
    }

    fn chapter(n: u32, title: &str) -> Frame {
        Frame::Chapter { element_id: format!("chp{n}"), start_ms: n * 1000, end_ms: n * 1000 + 1000, frames: vec![text(b"TIT2", title)] }
    }

    fn with(version: Version, frames: &[Frame]) -> Tag {
        let mut tag = Tag::new(version);
        for f in frames {
            tag.set(f).unwrap();
        }
        tag
    }

    fn reread(tag: &Tag) -> Tag {
        Tag::read(&tag.encode()).unwrap().unwrap().0
    }

    /// A tag around frames written by hand.
    fn raw_tag(major: u8, flags: u8, body: &[u8]) -> Vec<u8> {
        [b"ID3", &[major, 0, flags][..], &syncsafe(body.len()), body].concat()
    }

    /// Short enough that both versions write the size the same way.
    fn raw_frame(id: &[u8; 4], flags: [u8; 2], data: &[u8]) -> Vec<u8> {
        [&id[..], &[0, 0, 0, data.len() as u8], &flags, data].concat()
    }

    #[test]
    fn both_versions_read_back() {
        for version in [Version::V2_3, Version::V2_4] {
            let tag = with(
                version,
                &[
                    text(b"TIT2", "Gr\u{fc}\u{df}e"),
                    text(b"TPE1", "\u{41f}\u{440}\u{438}\u{432}\u{435}\u{442}"),
                    Frame::TableOfContents {
                        element_id: "toc".into(),
                        top_level: true,
                        ordered: true,
                        children: vec!["chp0".into(), "chp1".into()],
                        frames: vec![],
                    },
                    chapter(0, "Intro"),
                    chapter(1, "\u{4e3b}\u{984c}"),
                ],
            );
            let back = reread(&tag);
            assert_eq!(back, tag);
            assert_eq!(back.text(b"TIT2").unwrap(), "Gr\u{fc}\u{df}e");
            assert_eq!(back.text(b"TPE1").unwrap(), "\u{41f}\u{440}\u{438}\u{432}\u{435}\u{442}");
            // "toc", top level and ordered, two children.
            assert_eq!(tag.frames[2].data, b"toc\0\x03\x02chp0\0chp1\0");
            let markers = crate::tags::read(&tag.encode()).markers;
            let names: Vec<&str> = markers.iter().map(|m| m.name.as_str()).collect();
            assert_eq!(names, ["Intro", "\u{4e3b}\u{984c}"]);
            assert_eq!((markers[1].start, markers[1].duration), (1000.0, 1000.0));
        }
    }

    #[test]
    fn a_change_keeps_every_other_frame_as_it_was() {
        // Flags: compressed in 2.3, compressed with a data length in 2.4.
        for (major, compressed) in [(3, 0x80), (4, 0x09)] {
            let private = raw_frame(b"PRIV", [0, compressed], b"\0\0\0\x09squeezed");
            let unknown = raw_frame(b"XYZW", [0, 0], b"?");
            let body = [raw_frame(b"TIT2", [0, 0], b"\0Old"), private.clone(), raw_frame(b"TPE1", [0, 0], b"\0Host"), unknown.clone(), vec![0; 40]];
            let file = [raw_tag(major, 0, &body.concat()), b"audio".to_vec()].concat();
            let (mut tag, len) = Tag::read(&file).unwrap().unwrap();
            assert_eq!(&file[len..], b"audio");
            tag.set(&text(b"TIT2", "New")).unwrap();
            tag.set(&chapter(0, "Intro")).unwrap();
            let out = tag.encode();
            assert_eq!(out[3], major, "the version stays");
            assert!(out.windows(private.len()).any(|w| w == private) && out.windows(unknown.len()).any(|w| w == unknown));
            let back = reread(&tag);
            assert_eq!(back.ids().collect::<Vec<_>>(), ["TIT2", "PRIV", "TPE1", "XYZW", "CHAP"]);
            assert_eq!((back.text(b"TIT2").as_deref(), back.text(b"TPE1").as_deref()), (Some("New"), Some("Host")));
        }
    }

    #[test]
    fn unsynchronised_tags_and_extended_headers_carry_over() {
        // FF 00 E0 stands for FF E0. 2.3 frame sizes count the bytes before that was done.
        let v23 = [&[0, 0, 0, 6, 0, 0, 0, 0, 0, 0][..], b"TIT2", &[0, 0, 0, 3, 0, 0], b"\0\xff\0\xe0"].concat();
        let v24 = [&[0, 0, 0, 6, 1, 0][..], &raw_frame(b"TIT2", [0, 0], b"\0\xff\0\xe0")].concat();
        for (major, body) in [(3, v23), (4, v24)] {
            let (mut tag, _) = Tag::read(&raw_tag(major, 0xC0, &body)).unwrap().unwrap();
            assert_eq!(tag.text(b"TIT2").unwrap(), "\u{ff}\u{e0}");
            tag.set(&text(b"TPE1", "Host")).unwrap();
            assert_eq!(reread(&tag).text(b"TIT2").unwrap(), "\u{ff}\u{e0}");
        }
    }

    #[test]
    fn a_frame_replaces_only_its_counterpart() {
        let comment = |description: &str, text: &str| Frame::Comment { language: *b"eng", description: description.into(), text: text.into() };
        for version in [Version::V2_3, Version::V2_4] {
            let mut tag = with(version, &[picture(3, b"front"), picture(4, b"back"), comment("", "old"), comment("iTunNORM", "0000")]);
            tag.set(&picture(3, b"new front")).unwrap();
            tag.set(&comment("", "new")).unwrap();
            let same = with(version, &[picture(3, b"new front"), picture(4, b"back"), comment("", "new"), comment("iTunNORM", "0000")]);
            assert_eq!(tag, same);
            tag.remove_counterpart(&picture(3, b"")).unwrap();
            assert_eq!(tag, with(version, &[picture(4, b"back"), comment("", "new"), comment("iTunNORM", "0000")]));
        }
        // Can't tell which picture this is.
        let (mut tag, _) = Tag::read(&raw_tag(4, 0, &raw_frame(b"APIC", [0, 0x08], b"??"))).unwrap().unwrap();
        assert!(tag.set(&picture(3, b"front")).is_err());
    }

    #[test]
    fn a_date_replaces_the_old_one_in_either_version() {
        let mut tag = with(Version::V2_3, &[text(b"TDRC", "2025-12-24T18:30")]);
        assert_eq!(["TYER", "TDAT", "TIME"].map(|id| tag.text(id.as_bytes().try_into().unwrap()).unwrap()), ["2025", "2412", "1830"]);
        assert!(tag.set(&text(b"TDRC", "2025-12")).is_err(), "2.3 has no frame for a month alone");
        tag.set(&text(b"TDRC", "2026")).unwrap();
        assert_eq!(tag.ids().collect::<Vec<_>>(), ["TYER"]);
        tag.remove(b"TDRC");
        assert!(tag.encode().is_empty(), "no frames, no tag");
    }

    #[test]
    fn stale_byte_offsets_and_frames_that_ask_for_it_are_dropped() {
        let chap = b"c\0\0\0\0\x01\0\0\0\x02\0\0\x10\0\0\0\x20\0";
        for (major, discard) in [(3, 0x80), (4, 0x40)] {
            let frames = [raw_frame(b"CHAP", [0, 0], chap), raw_frame(b"XYZW", [discard, 0], b"?"), raw_frame(b"TIT2", [discard, 0], b"\0T")];
            let (tag, _) = Tag::read(&raw_tag(major, 0, &frames.concat())).unwrap().unwrap();
            assert_eq!(tag.frames[0].data, b"c\0\0\0\0\x01\0\0\0\x02\xff\xff\xff\xff\xff\xff\xff\xff");
            assert_eq!(tag.ids().collect::<Vec<_>>(), ["CHAP", "TIT2"]);
            assert_eq!(tag.discarded(), ["XYZW"]);
        }
    }

    #[test]
    fn frames_the_format_cannot_hold_are_errors_and_change_nothing() {
        let mut tag = with(Version::V2_4, &[text(b"TIT2", "Title")]);
        let before = tag.clone();
        let children = (0..256).map(|i| format!("c{i}")).collect();
        for bad in [
            text(b"WXYZ", ""),
            text(b"TXXX", ""),
            Frame::Url { id: *b"TIT2", url: String::new() },
            Frame::Comment { language: *b"e\0g", description: String::new(), text: String::new() },
            Frame::Chapter { element_id: "a b".into(), start_ms: 0, end_ms: 1, frames: vec![] },
            Frame::TableOfContents { element_id: "t".into(), top_level: true, ordered: true, children, frames: vec![] },
        ] {
            assert!(tag.set(&bad).is_err(), "{bad:?}");
        }
        let full = tag.body_len() + 100;
        assert!(matches!(tag.set_within(&picture(3, &[1; 100]), full), Err(AudioError::TooLarge(_))));
        assert!(tag.set_within(&text(b"TIT2", &"x".repeat(100)), full).is_ok(), "what it replaces makes room");
        tag.set(&text(b"TIT2", "Title")).unwrap();
        assert_eq!(tag, before);
    }

    #[test]
    fn tags_that_would_lose_something_are_refused_and_never_panic() {
        assert_eq!(Tag::read(b"\xff\xfb\x90\x00").unwrap(), None);
        let mut whole = with(Version::V2_4, &[text(b"TIT2", "Title"), chapter(0, "Intro"), picture(3, b"front")]).encode();
        for cut in 3..whole.len() {
            assert!(Tag::read(&whole[..cut]).is_err(), "cut at {cut}");
        }
        for major in [2, 5] {
            assert!(Tag::read(&raw_tag(major, 0, &[0; 20])).is_err());
        }
        let frame = raw_frame(b"TIT2", [0, 0], b"\0T");
        for junk in [&b"junk"[..], b"\0\0\0junk", b"TPE1\0\0\0\x7f\0\0\0"] {
            assert!(Tag::read(&raw_tag(4, 0, &[&frame, junk].concat())).is_err());
        }
        for at in 0..whole.len() {
            for value in [0, 1, 0x40, 0x7F, 0x80, 0xFF] {
                let was = std::mem::replace(&mut whole[at], value);
                if let Ok(Some((mut tag, _))) = Tag::read(&whole) {
                    let _ = (tag.text(b"TIT2"), tag.set(&picture(3, b"")), tag.set(&chapter(0, "")), tag.encode());
                }
                whole[at] = was;
            }
        }
    }
}
