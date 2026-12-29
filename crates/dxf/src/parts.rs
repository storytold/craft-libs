//! A DXF file read in parts, so a large drawing is never held as one tag list.
//!
//! [`crate::parse`] takes a whole file as bytes and returns every group code at once. A
//! [`PartReader`] takes a source it can seek in and returns the drawing piece by piece: first
//! everything except the blocks and the entities (header, classes, tables, objects), then the
//! blocks in batches, then the entities in batches. Each [`Part`] is a tag list of its own that
//! [`crate::model::Document::read`] reads, and the caller can free it before it asks for the next.
//!
//! The source is read twice: once to find where the sections are and how the text is encoded, and
//! once for the tags. When the words that name or end its sections are not plain ASCII, or a binary
//! file must be decoded again from its code page, the sections are looked for a second time.
//!
//! ```
//! use std::io::Cursor;
//! use std::ops::ControlFlow;
//! use craft_dxf::model::Document;
//! use craft_dxf::parts::{Part, PartOptions, PartReader};
//!
//! # fn main() -> Result<(), craft_dxf::parts::PartError> {
//! let file = Cursor::new("0\nSECTION\n2\nENTITIES\n0\nLINE\n8\nWalls\n0\nENDSEC\n0\nEOF\n");
//! let mut parts = PartReader::open(file, PartOptions::default(), |_progress| ControlFlow::Continue(()))?;
//! let mut entities = 0;
//! while let Some(part) = parts.next_part()? {
//!     if let Part::Entities(tags) = &part {
//!         entities += Document::read(tags).entities.len();
//!     }
//! }
//! assert_eq!(entities, 1);
//! # Ok(())
//! # }
//! ```

use std::borrow::Cow;
use std::io::{ErrorKind, Read, Seek, SeekFrom};
use std::ops::ControlFlow;

use crate::codepage::{AsciiScan, AsciiText, BinaryText, CODE_PAGE_NAME, CodePagePlace};
use crate::{
    BINARY_SENTINEL, Cur, DxfError, Kind, Tag, UTF8_BOM, Value, ascii_value, binary_value, is_eof, kind_of, legacy_binary_layout, reserve_tags,
};

/// How much a [`PartReader`] reads into one part.
#[derive(Clone, Copy, Debug)]
#[non_exhaustive]
pub struct PartOptions {
    /// About how much memory a batch of blocks or entities takes, in bytes: each group code counts
    /// as one [`Tag`] and the length of its value in the file. A batch ends at the first block or
    /// entity after this size, so one that is larger is still returned whole.
    pub batch_bytes: u64,
    /// The most bytes of the file one part may hold. A part that needs more is an error
    /// ([`PartError::TooLarge`]).
    pub max_bytes: u64,
    /// The most group codes one part may hold. A part that needs more is an error
    /// ([`DxfError::TooLarge`]). The file as a whole may have any number.
    pub max_tags: usize,
}

impl Default for PartOptions {
    /// Batches of 64 MiB, and at most 1 GiB of the file and [`crate::max_tags`] group codes in one
    /// part.
    fn default() -> Self {
        Self { batch_bytes: 64 << 20, max_bytes: 1 << 30, max_tags: crate::max_tags() }
    }
}

/// How far a [`PartReader`] is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct PartProgress {
    /// The bytes read so far, over both readings of the file. It never goes down. It stays at half
    /// of `total` while the sections are looked for a second time.
    pub done: u64,
    /// Twice the length of the file. `done` can end below it, because the reading stops at the
    /// `EOF` record.
    pub total: u64,
}

/// A piece of a drawing, as a tag list that [`crate::model::Document::read`] reads on its own.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum Part {
    /// The first part: the whole file without the records of its BLOCKS and ENTITIES sections,
    /// which are there but empty.
    Drawing(Vec<Tag>),
    /// A BLOCKS section with some of the drawing's blocks, each of them whole.
    Blocks(Vec<Tag>),
    /// An ENTITIES section with some of the drawing's entities, each with its followers (the
    /// vertices of a POLYLINE, the attributes of an INSERT).
    Entities(Vec<Tag>),
}

impl Part {
    /// The part's tags, whichever part it is.
    pub fn tags(&self) -> &[Tag] {
        match self {
            Part::Drawing(tags) | Part::Blocks(tags) | Part::Entities(tags) => tags,
        }
    }
}

/// Why a file can't be read in parts.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum PartError {
    /// The file is not a DXF file, is damaged, or needs too many group codes in one part.
    #[error(transparent)]
    Dxf(#[from] DxfError),
    /// The source failed.
    #[error("the drawing can't be read: {0}")]
    Io(#[from] std::io::Error),
    /// A line, value, or part exceeds the byte limit. A batch of small records can exceed it together.
    #[error("one part of this drawing takes more than {limit} bytes of the file")]
    TooLarge {
        /// The limit in bytes, from [`PartOptions::max_bytes`].
        limit: u64,
    },
    /// The caller's `watch` answered [`ControlFlow::Break`].
    #[error("the reading was canceled")]
    Canceled,
}

type Result<T> = std::result::Result<T, PartError>;

/// How much is read from the source at a time.
const CHUNK: usize = 1 << 20;

/// The source with a buffer, its place in the file, and the caller's `watch`.
struct Input<R, W> {
    source: R,
    watch: W,
    buf: Vec<u8>,
    /// The part of `buf` not consumed yet.
    at: usize,
    len: usize,
    /// The offset in the file of `buf[at]`.
    pos: u64,
    /// The bytes consumed before the last seek, and where that seek went.
    passed: u64,
    from: u64,
    total: u64,
    /// The most that is reported as done: half of `total` until the sections are known.
    most: u64,
    /// The most bytes one line or string may take.
    longest: u64,
}

impl<R: Read + Seek, W: FnMut(PartProgress) -> ControlFlow<()>> Input<R, W> {
    fn new(mut source: R, watch: W, longest: u64) -> Result<Self> {
        let length = source.seek(SeekFrom::End(0))?;
        source.seek(SeekFrom::Start(0))?;
        let total = length.saturating_mul(2);
        Ok(Self { source, watch, buf: vec![0; CHUNK], at: 0, len: 0, pos: 0, passed: 0, from: 0, total, most: total / 2, longest })
    }

    /// The bytes in the buffer, read from the source when there are none. Empty at the end of the file.
    fn chunk(&mut self) -> Result<&[u8]> {
        if self.at >= self.len {
            (self.at, self.len) = (0, 0);
            self.read_more()?;
        }
        Ok(self.buf.get(self.at..self.len).unwrap_or(&[]))
    }

    fn check_progress(&mut self) -> Result<()> {
        let done = self.passed.saturating_add(self.pos.saturating_sub(self.from)).min(self.most);
        if (self.watch)(PartProgress { done, total: self.total }).is_break() {
            return Err(PartError::Canceled);
        }
        Ok(())
    }

    /// Reads once into the free end of the buffer; false at the end of the file.
    fn read_more(&mut self) -> Result<bool> {
        self.check_progress()?;
        loop {
            match self.source.read(self.buf.get_mut(self.len..).unwrap_or(&mut [])) {
                Ok(n) => {
                    self.len += n;
                    return Ok(n > 0);
                }
                Err(e) if e.kind() == ErrorKind::Interrupted => {}
                Err(e) => return Err(e.into()),
            }
        }
    }

    /// The first `n` bytes of the file, or as many as it has. Only before anything is consumed.
    fn head(&mut self, n: usize) -> Result<&[u8]> {
        while self.len < n && self.read_more()? {}
        Ok(self.buf.get(..self.len.min(n)).unwrap_or(&[]))
    }

    fn consume(&mut self, n: usize) {
        self.at += n;
        self.pos += n as u64;
    }

    /// Goes on at `offset`, within the buffer when it holds that place.
    fn seek_to(&mut self, offset: u64) -> Result<()> {
        self.passed = self.passed.saturating_add(self.pos.saturating_sub(self.from));
        self.from = offset;
        let start = self.pos.saturating_sub(self.at as u64);
        match offset.checked_sub(start).and_then(|n| usize::try_from(n).ok()).filter(|n| *n <= self.len) {
            Some(at) => self.at = at,
            None => {
                self.source.seek(SeekFrom::Start(offset))?;
                (self.at, self.len) = (0, 0);
            }
        }
        self.pos = offset;
        Ok(())
    }

    /// Starts another reading at `offset`: the first one counts as done to the end of the file.
    fn read_again(&mut self, offset: u64) -> Result<()> {
        self.seek_to(offset)?;
        self.passed = self.total / 2;
        Ok(())
    }

    /// Adds the bytes up to the first one `ends` names to `out` and leaves that byte. False when
    /// the file ends first.
    fn until(&mut self, ends: impl Fn(u8) -> bool, out: &mut Vec<u8>) -> Result<bool> {
        let limit = self.longest;
        loop {
            let chunk = self.chunk()?;
            if chunk.is_empty() {
                return Ok(false);
            }
            let end = chunk.iter().position(|b| ends(*b));
            let more = chunk.get(..end.unwrap_or(chunk.len())).unwrap_or(&[]);
            if (out.len() as u64).saturating_add(more.len() as u64) > limit || out.try_reserve(more.len()).is_err() {
                return Err(PartError::TooLarge { limit });
            }
            out.extend_from_slice(more);
            let n = more.len();
            self.consume(n);
            if end.is_some() {
                return Ok(true);
            }
        }
    }

    /// The next line without its end (LF, CRLF or a lone CR) into `out`; false at the end of the file.
    fn line(&mut self, out: &mut Vec<u8>) -> Result<bool> {
        out.clear();
        if self.chunk()?.is_empty() {
            return Ok(false);
        }
        if self.until(|b| b == b'\r' || b == b'\n', out)? {
            let cr = self.chunk()?.first() == Some(&b'\r');
            self.consume(1);
            if cr && self.chunk()?.first() == Some(&b'\n') {
                self.consume(1);
            }
        }
        Ok(true)
    }

    /// Whether the rest of the file is valid UTF-8. Reads up to the first bytes that are not, and keeps
    /// no more than one buffer of them.
    fn rest_is_utf8(&mut self) -> Result<bool> {
        // The bytes not checked yet, after a character that the end of the buffer cut.
        let mut bytes = Vec::new();
        loop {
            let chunk = self.chunk()?;
            if chunk.is_empty() {
                return Ok(bytes.is_empty());
            }
            bytes.extend_from_slice(chunk);
            let n = chunk.len();
            self.consume(n);
            match std::str::from_utf8(&bytes) {
                Ok(_) => bytes.clear(),
                Err(cut) if cut.error_len().is_none() => {
                    bytes.drain(..cut.valid_up_to());
                }
                Err(_) => return Ok(false),
            }
        }
    }

    /// Whether the rest of the file has `name`, in any case. Keeps no more than one buffer of it.
    fn rest_has(&mut self, name: &[u8]) -> Result<bool> {
        let mut bytes = Vec::new();
        loop {
            let chunk = self.chunk()?;
            if chunk.is_empty() {
                return Ok(false);
            }
            bytes.extend_from_slice(chunk);
            let n = chunk.len();
            self.consume(n);
            if bytes.windows(name.len()).any(|part| part.eq_ignore_ascii_case(name)) {
                return Ok(true);
            }
            // The end of the buffer can cut the name.
            bytes.drain(..bytes.len().saturating_sub(name.len()));
        }
    }

    /// Adds `n` bytes to `out`; [`DxfError::Eof`] when the file has fewer.
    fn bytes(&mut self, mut n: usize, out: &mut Vec<u8>) -> Result<()> {
        while n > 0 {
            let chunk = self.chunk()?;
            let more = chunk.get(..n.min(chunk.len())).unwrap_or(&[]);
            if more.is_empty() {
                return Err(DxfError::Eof.into());
            }
            out.extend_from_slice(more);
            let taken = more.len();
            self.consume(taken);
            n -= taken;
        }
        Ok(())
    }
}

/// What the next group of an ASCII file is.
enum Pair {
    Group(i32),
    /// A blank line before a group code. It is skipped, but its bytes, in [`Lines::code`], count for
    /// how the file is encoded.
    Blank,
    /// No group code is left.
    End,
    /// The file is damaged at this line.
    Damaged(DxfError, usize),
}

/// The two lines of the group an ASCII file is at, and how many lines came before it.
#[derive(Default)]
struct Lines {
    code: Vec<u8>,
    value: Vec<u8>,
    read: usize,
}

impl Lines {
    /// Reads the next group code and its value, or one blank line before the code.
    fn next<R: Read + Seek, W: FnMut(PartProgress) -> ControlFlow<()>>(
        &mut self,
        input: &mut Input<R, W>,
        mut decode: impl for<'a> FnMut(&'a [u8], u64) -> Cow<'a, str>,
    ) -> Result<Pair> {
        let start = input.pos;
        if !input.line(&mut self.code)? {
            return Ok(Pair::End);
        }
        self.read += 1;
        let text = decode(&self.code, start);
        let text = text.trim();
        if text.is_empty() {
            return Ok(Pair::Blank);
        }
        let Ok(code) = text.parse::<i32>() else {
            return Ok(Pair::Damaged(DxfError::BadCode { line: self.read, text: text.chars().take(40).collect() }, self.read));
        };
        if !input.line(&mut self.value)? {
            return Ok(Pair::Damaged(DxfError::Eof, self.read));
        }
        self.read += 1;
        Ok(Pair::Group(code))
    }
}

/// Reads one group of a binary file: its code, and the bytes of its value into `raw`. `None` at the
/// end of the file.
fn binary_group<R: Read + Seek, W: FnMut(PartProgress) -> ControlFlow<()>>(
    input: &mut Input<R, W>,
    legacy: bool,
    raw: &mut Vec<u8>,
) -> Result<Option<i32>> {
    if input.chunk()?.is_empty() {
        return Ok(None);
    }
    raw.clear();
    input.bytes(if legacy { 1 } else { 2 }, raw)?;
    // 255 escapes a 2-byte code in the 1-byte layout.
    if legacy && raw.first() == Some(&255) {
        raw.clear();
        input.bytes(2, raw)?;
    }
    let code = match raw[..] {
        [lo, hi] => i32::from(i16::from_le_bytes([lo, hi])),
        [code] => i32::from(code),
        _ => return Err(DxfError::Eof.into()),
    };
    raw.clear();
    match kind_of(code) {
        Kind::Str => {
            if !input.until(|b| b == 0, raw)? {
                return Err(DxfError::Eof.into());
            }
            input.bytes(1, raw)?;
        }
        Kind::Real | Kind::Int64 => input.bytes(8, raw)?,
        Kind::Int32 => input.bytes(4, raw)?,
        Kind::Int16 => input.bytes(2, raw)?,
        Kind::Bool => input.bytes(1, raw)?,
        Kind::Hex => {
            input.bytes(1, raw)?;
            let n = raw.first().copied().map_or(0, usize::from);
            input.bytes(n, raw)?;
        }
    }
    Ok(Some(code))
}

/// How the file's groups are read.
enum Form {
    Ascii { text: AsciiText, lines: Lines },
    Binary { legacy: bool, text: BinaryText },
}

/// The sections that are returned in batches.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Body {
    Blocks,
    Entities,
}

impl Body {
    fn named(section: &str) -> Option<Body> {
        match section {
            "BLOCKS" => Some(Body::Blocks),
            "ENTITIES" => Some(Body::Entities),
            _ => None,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Body::Blocks => "BLOCKS",
            Body::Entities => "ENTITIES",
        }
    }

    /// Whether a batch may end before this tag: it starts a block, or an entity that does not
    /// belong to the one before it.
    fn starts_with(self, tag: &Tag) -> bool {
        let Some(kind) = tag.str_ref().filter(|_| tag.code == 0).map(str::trim) else { return false };
        match self {
            Body::Blocks => kind == "BLOCK",
            Body::Entities => !matches!(kind, "VERTEX" | "ATTRIB" | "SEQEND"),
        }
    }
}

/// Where the records of one BLOCKS or ENTITIES section are in the file.
#[derive(Clone, Copy)]
struct Span {
    body: Body,
    start: u64,
    end: u64,
    /// How a binary file's text is decoded from `start`, and from `end`: a later HEADER section can
    /// change it.
    text: [BinaryText; 2],
}

/// Where the first reading is, by the rules of [`crate::section_slices`].
#[derive(Clone, Copy)]
enum Place {
    Outside,
    /// After `0 SECTION`: the next tag names the section.
    Naming,
    /// In a section that goes into the first part.
    Section,
    Body(Body, u64, BinaryText),
}

/// Finds the [`Span`]s of a file from its tags, and holds the tags outside them to the limits of the
/// part they go into. That also bounds the spans, since each one has tags around it.
struct Sections {
    place: Place,
    spans: Vec<Span>,
    /// How a binary file's text is decoded after the last tag.
    text: BinaryText,
    drawing: Size,
}

impl Sections {
    fn new(options: PartOptions) -> Self {
        Self { place: Place::Outside, spans: Vec::new(), text: BinaryText::default(), drawing: Size::new(options) }
    }

    /// Forgets the tags so far, to take the file from its start again.
    fn restart(&mut self) {
        *self = Self::new(self.drawing.options);
    }

    /// Whether the value of a group of this code matters here.
    fn reads(&self, code: i32) -> bool {
        code == 0 || matches!(self.place, Place::Naming)
    }

    /// Takes the next tag, from `start` to `end` in the file; `text` is its value when that is a
    /// string and [`Self::reads`] it.
    fn tag(&mut self, code: i32, text: Option<&str>, start: u64, end: u64) -> Result<()> {
        self.step(code, text, start, end);
        if !matches!(self.place, Place::Body(_, first, _) if first < end) {
            self.drawing.add(end.saturating_sub(start))?;
        }
        Ok(())
    }

    fn step(&mut self, code: i32, text: Option<&str>, start: u64, end: u64) {
        let word = text.filter(|_| code == 0).map(str::trim_end);
        match self.place {
            Place::Outside if word == Some("SECTION") => self.place = Place::Naming,
            Place::Outside => {}
            Place::Naming => {
                let body = text.filter(|_| code == 2).and_then(|name| Body::named(name.trim_end()));
                self.place = body.map_or(Place::Section, |body| Place::Body(body, end, self.text));
            }
            Place::Section | Place::Body(..) if matches!(word, Some("ENDSEC" | "EOF")) => {
                self.close(start);
                self.place = Place::Outside;
            }
            Place::Section | Place::Body(..) => {}
        }
    }

    /// Ends the section that is open at `end`.
    fn close(&mut self, end: u64) {
        if let Place::Body(body, start, text) = self.place
            && start < end
        {
            self.spans.push(Span { body, start, end, text: [text, self.text] });
        }
    }
}

/// Which part comes next.
#[derive(Clone, Copy)]
enum Next {
    Drawing,
    /// From this span of `PartReader::spans`; `true` when a batch of it was returned already.
    Batch(usize, bool),
    Done,
}

/// Reads a DXF file (ASCII or binary) in parts.
pub struct PartReader<R, W> {
    input: Input<R, W>,
    options: PartOptions,
    form: Form,
    /// The bytes of a binary value.
    raw: Vec<u8>,
    /// Where the tags start (after a byte order mark or the binary sentinel) and end.
    start: u64,
    end: u64,
    /// In file order until the first part is read, then the blocks before the entities.
    spans: Vec<Span>,
    next: Next,
    /// The tag that ended the last batch and starts the next one, with its length in the file.
    held: Option<(Tag, u64)>,
    damaged: Option<usize>,
}

impl<R: Read + Seek, W: FnMut(PartProgress) -> ControlFlow<()>> PartReader<R, W> {
    /// Reads `source` from its start to find its sections, and once more when they depend on a text
    /// encoding that only the whole file tells. No tags are kept.
    /// The source must stay unchanged until the last part is read. Only some changes are detected
    /// and returned as errors.
    ///
    /// `watch` receives progress before each buffer refill and at the start of each part read by
    /// [`Self::next_part`]. When it answers [`ControlFlow::Break`] the reading stops with
    /// [`PartError::Canceled`].
    ///
    /// A damaged ASCII file is read up to the damage ([`Self::damaged`]). Text decoding is based
    /// on the lines read up to that point or through the `EOF` record. The reading for it goes on
    /// after an `EOF` record that is not plain ASCII, since another encoding can read it differently.
    /// From a line over the limit after such a word, every byte to the end of the file counts.
    /// A group code padded with a space that needs a code page the header has yet to declare
    /// counts as damage or returns [`DxfError::BadCode`].
    ///
    /// # Errors
    ///
    /// Returns an error when `source` fails, when it is not a DXF file, when a binary file is cut
    /// short, when one value or the first part is over a limit of the [`PartOptions`], or when
    /// `watch` stops it.
    pub fn open(source: R, options: PartOptions, watch: W) -> Result<Self> {
        let mut input = Input::new(source, watch, options.max_bytes)?;
        let head = input.head(BINARY_SENTINEL.len() + 3)?;
        let binary = head.strip_prefix(BINARY_SENTINEL).map(legacy_binary_layout);
        let skip = if binary.is_some() {
            BINARY_SENTINEL.len()
        } else if head.starts_with(UTF8_BOM) {
            UTF8_BOM.len()
        } else {
            0
        };
        input.consume(skip);
        let start = input.pos;
        let mut sections = Sections::new(options);
        let mut raw = Vec::new();
        let (form, end, damaged) = match binary {
            Some(legacy) => {
                let (text, end) = scan_binary(&mut input, legacy, &mut sections, &mut raw)?;
                (Form::Binary { legacy, text }, end, None)
            }
            None => {
                let (text, end, damaged) = scan_ascii(&mut input, &mut sections)?;
                (Form::Ascii { text, lines: Lines::default() }, end, damaged)
            }
        };
        sections.close(end);
        input.read_again(start)?;
        input.most = input.total;
        Ok(Self { input, options, form, raw, start, end, spans: sections.spans, next: Next::Drawing, held: None, damaged })
    }

    /// The line (from 1) at which a damaged or cut-short ASCII file stops being readable; the parts
    /// hold what came before it. `None` for a file read to its end.
    pub fn damaged(&self) -> Option<usize> {
        self.damaged
    }

    /// The next part, or `None` after the last one. The first is always [`Part::Drawing`], then come
    /// the [`Part::Blocks`] and then the [`Part::Entities`], each in file order. A drawing without
    /// blocks or entities has no parts of that kind.
    /// The source must stay unchanged until the last part is read. Only some changes are detected
    /// and returned as errors.
    ///
    /// # Errors
    ///
    /// Returns an error when the source fails or a change is detected, when the part is
    /// over a limit of the [`PartOptions`], when there is no memory for it, or when `watch` stops
    /// the reading. No more parts follow an error.
    pub fn next_part(&mut self) -> Result<Option<Part>> {
        match std::mem::replace(&mut self.next, Next::Done) {
            Next::Drawing => {
                self.input.check_progress()?;
                let tags = self.drawing()?;
                // Stable, so each kind stays in file order.
                self.spans.sort_by_key(|span| span.body == Body::Entities);
                self.next = Next::Batch(0, false);
                Ok(Some(Part::Drawing(tags)))
            }
            Next::Batch(index, entered) => {
                let Some(span) = self.spans.get(index).copied() else { return Ok(None) };
                self.input.check_progress()?;
                if !entered {
                    self.go_to(span.start, span.text[0])?;
                }
                let tags = self.batch(span)?;
                self.next = if self.held.is_some() { Next::Batch(index, true) } else { Next::Batch(index + 1, false) };
                Ok(Some(match span.body {
                    Body::Blocks => Part::Blocks(tags),
                    Body::Entities => Part::Entities(tags),
                }))
            }
            Next::Done => Ok(None),
        }
    }

    /// Everything outside the spans.
    fn drawing(&mut self) -> Result<Vec<Tag>> {
        let mut part = Collected::new(self.options);
        self.input.seek_to(self.start)?;
        for index in 0..=self.spans.len() {
            let span = self.spans.get(index).copied();
            let end = span.map_or(self.end, |span| span.start);
            while self.input.pos < end {
                let (tag, bytes) = self.tag()?;
                part.push(tag, bytes)?;
            }
            if let Some(span) = span {
                self.go_to(span.end, span.text[1])?;
            }
        }
        Ok(part.tags)
    }

    /// Goes to an end of a span; `at` is how a binary file's text is decoded there.
    fn go_to(&mut self, offset: u64, at: BinaryText) -> Result<()> {
        if let Form::Binary { text, .. } = &mut self.form {
            text.go_to(at);
        }
        self.input.seek_to(offset)
    }

    /// Blocks or entities of `span` from the current place, as a section of their own.
    fn batch(&mut self, span: Span) -> Result<Vec<Tag>> {
        let mut part = Collected::new(self.options);
        part.push(Tag::s(0, "SECTION"), 0)?;
        part.push(Tag::s(2, span.body.name()), 0)?;
        let empty = part.tags.len();
        if let Some((tag, bytes)) = self.held.take() {
            part.push(tag, bytes)?;
        }
        while self.input.pos < span.end {
            let (tag, bytes) = self.tag()?;
            if part.tags.len() > empty && part.memory() >= self.options.batch_bytes && span.body.starts_with(&tag) {
                self.held = Some((tag, bytes));
                break;
            }
            part.push(tag, bytes)?;
        }
        part.push(Tag::s(0, "ENDSEC"), 0)?;
        Ok(part.tags)
    }

    /// The next tag and its length in the file. The first reading found one here, so the end of
    /// the file or damage means the source has changed.
    fn tag(&mut self) -> Result<(Tag, u64)> {
        let start = self.input.pos;
        let tag = match &mut self.form {
            Form::Ascii { text, lines } => loop {
                match lines.next(&mut self.input, |bytes, start| text.word(bytes, start))? {
                    Pair::Group(code) => break Tag { code, value: ascii_value(code, &text.line(&lines.value)) },
                    Pair::Blank => {}
                    Pair::End => return Err(DxfError::Eof.into()),
                    Pair::Damaged(error, _) => return Err(error.into()),
                }
            },
            Form::Binary { legacy, text } => {
                let code = binary_group(&mut self.input, *legacy, &mut self.raw)?.ok_or(DxfError::Eof)?;
                Tag { code, value: binary_value(code, &mut Cur { b: &self.raw, p: 0 }, text)? }
            }
        };
        Ok((tag, self.input.pos.saturating_sub(start)))
    }
}

/// How many tags and bytes of the file a part has, held to its limits.
struct Size {
    tags: usize,
    bytes: u64,
    options: PartOptions,
}

impl Size {
    fn new(options: PartOptions) -> Self {
        Self { tags: 0, bytes: 0, options }
    }

    /// Counts one more tag that takes `bytes` of the file.
    fn add(&mut self, bytes: u64) -> Result<()> {
        let PartOptions { max_bytes, max_tags, .. } = self.options;
        self.bytes = self.bytes.saturating_add(bytes);
        if self.bytes > max_bytes {
            return Err(PartError::TooLarge { limit: max_bytes });
        }
        self.tags = self.tags.saturating_add(1);
        if self.tags > max_tags {
            return Err(DxfError::TooLarge { tags: self.tags, limit: max_tags }.into());
        }
        Ok(())
    }
}

/// The tags of a part, held to its limits.
struct Collected {
    tags: Vec<Tag>,
    size: Size,
}

impl Collected {
    fn new(options: PartOptions) -> Self {
        Self { tags: Vec::new(), size: Size::new(options) }
    }

    /// About how much memory the tags take ([`PartOptions::batch_bytes`]).
    fn memory(&self) -> u64 {
        (self.tags.len() as u64).saturating_mul(size_of::<Tag>() as u64).saturating_add(self.size.bytes)
    }

    fn push(&mut self, tag: Tag, bytes: u64) -> Result<()> {
        self.size.add(bytes)?;
        reserve_tags(&mut self.tags, 1)?;
        self.tags.push(tag);
        Ok(())
    }
}

/// The first reading of an ASCII file: how its text is encoded, where its tags end, and the line at
/// which it is damaged.
fn scan_ascii<R: Read + Seek, W: FnMut(PartProgress) -> ControlFlow<()>>(
    input: &mut Input<R, W>,
    sections: &mut Sections,
) -> Result<(AsciiText, u64, Option<usize>)> {
    let begin = input.pos;
    let mut scan = AsciiScan::default();
    let mut lines = Lines::default();
    let (mut end, mut any, mut damaged) = (begin, false, None);
    // Until a word that is not plain ASCII: what it says depends on the encoding of the whole file.
    let mut certain = true;
    loop {
        let start = input.pos;
        let pair = match lines.next(input, |bytes, _| scan.word(bytes)) {
            // The line can be after the end of the drawing. If not, the next search returns the error.
            // Its bytes and those after it still count for how the file is encoded.
            Err(error @ PartError::TooLarge { .. }) if !certain => {
                if scan.is_utf8() {
                    input.seek_to(start)?;
                    if !input.rest_is_utf8()? {
                        scan.leave_utf8();
                    }
                }
                // The text now depends on the code page, which this line or a later one can name.
                if !scan.is_utf8() {
                    let named = match scan.code_page_place() {
                        CodePagePlace::Settled => false,
                        CodePagePlace::Next => true,
                        CodePagePlace::Unnamed => {
                            input.seek_to(start)?;
                            input.rest_has(CODE_PAGE_NAME)?
                        }
                    };
                    if named {
                        return Err(error);
                    }
                }
                break;
            }
            next => next?,
        };
        let code = match pair {
            Pair::Group(code) => code,
            Pair::Blank => {
                scan.line(&lines.code, input.pos);
                continue;
            }
            Pair::End => break,
            Pair::Damaged(_, line) if any => {
                damaged = Some(line);
                break;
            }
            Pair::Damaged(error, _) => return Err(error.into()),
        };
        any = true;
        scan.line(&lines.code, input.pos);
        scan.line(&lines.value, input.pos);
        let start = std::mem::replace(&mut end, input.pos);
        let (reads, plain) = (sections.reads(code), lines.value.is_ascii());
        certain = certain && (plain || !reads);
        let value = (reads && plain).then(|| ascii_value(code, &scan.word(&lines.value)));
        if certain {
            sections.tag(code, value.as_ref().and_then(value_text), start, end)?;
        }
        if value.is_some_and(|value| is_eof(code, &value)) {
            break;
        }
    }
    if !any {
        return Err(DxfError::NotDxf.into());
    }
    let text = scan.text();
    if !certain {
        input.read_again(begin)?;
        sections.restart();
        (end, damaged) = place_ascii(input, &text, sections)?;
    }
    Ok((text, end, damaged))
}

/// Finds the sections of an ASCII file whose encoding is known: where its tags end, and the line at
/// which it is damaged.
fn place_ascii<R: Read + Seek, W: FnMut(PartProgress) -> ControlFlow<()>>(
    input: &mut Input<R, W>,
    text: &AsciiText,
    sections: &mut Sections,
) -> Result<(u64, Option<usize>)> {
    let mut lines = Lines::default();
    let mut end = input.pos;
    loop {
        let code = match lines.next(input, |bytes, start| text.word(bytes, start))? {
            Pair::Group(code) => code,
            Pair::Blank => continue,
            Pair::End => return Ok((end, None)),
            Pair::Damaged(_, line) => return Ok((end, Some(line))),
        };
        let start = std::mem::replace(&mut end, input.pos);
        let value = sections.reads(code).then(|| ascii_value(code, &text.line(&lines.value)));
        sections.tag(code, value.as_ref().and_then(value_text), start, end)?;
        if value.is_some_and(|value| is_eof(code, &value)) {
            return Ok((end, None));
        }
    }
}

/// The first reading of a binary file: how its text is decoded, and where its tags end.
fn scan_binary<R: Read + Seek, W: FnMut(PartProgress) -> ControlFlow<()>>(
    input: &mut Input<R, W>,
    legacy: bool,
    sections: &mut Sections,
    raw: &mut Vec<u8>,
) -> Result<(BinaryText, u64)> {
    let begin = input.pos;
    let mut learned = BinaryText::default();
    let (mut end, certain) = place_binary(input, legacy, &mut learned, false, sections, raw)?;
    let again = learned.needs_code_page_pass();
    let text = if again { BinaryText::code_page_pass() } else { BinaryText::default() };
    // The code page can read an `EOF` record or a section's name differently.
    if again || !certain {
        input.read_again(begin)?;
        sections.restart();
        let mut pass = text;
        (end, _) = place_binary(input, legacy, &mut pass, true, sections, raw)?;
    }
    Ok((text, end))
}

/// Finds the sections of a binary file and where its tags end. `settled` tells that `text` is known
/// to decode the whole file right. Without it, `sections` takes no tag from the first word on that
/// is not plain ASCII, only `text` learns from the rest, and the second answer is false.
fn place_binary<R: Read + Seek, W: FnMut(PartProgress) -> ControlFlow<()>>(
    input: &mut Input<R, W>,
    legacy: bool,
    text: &mut BinaryText,
    settled: bool,
    sections: &mut Sections,
    raw: &mut Vec<u8>,
) -> Result<(u64, bool)> {
    let (mut end, mut any, mut certain) = (input.pos, false, true);
    while let Some(code) = binary_group(input, legacy, raw)? {
        any = true;
        let start = std::mem::replace(&mut end, input.pos);
        certain = certain && (settled || raw.is_ascii() || !sections.reads(code));
        // Every string is decoded: together they tell which code page the file really uses.
        let value = if kind_of(code) == Kind::Str { Some(binary_value(code, &mut Cur { b: raw, p: 0 }, text)?) } else { None };
        sections.text = *text;
        if certain {
            sections.tag(code, value.as_ref().and_then(value_text), start, end)?;
        }
        if value.is_some_and(|value| is_eof(code, &value)) {
            break;
        }
    }
    if any { Ok((end, certain)) } else { Err(DxfError::NotDxf.into()) }
}

fn value_text(value: &Value) -> Option<&str> {
    match value {
        Value::Str(text) => Some(text),
        _ => None,
    }
}
