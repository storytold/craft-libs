//! Scanner for Adobe Illustrator editing-data streams: PostScript-like tokens read line by line.
//!
//! - A line starting with `%_` holds tokens like any other line (they are marked [`Token::hidden`]:
//!   readers of the printed format skip them as comments).
//! - Any other line starting with `%` is a [`Tok::Comment`] (the section markers).
//! - `%_` later in a line starts tokens too, hidden (a pseudo-comment operator after its
//!   operands, as a gradient stop's `… 50 100 %_Bs`: AI7 spec §1.4.3); any other `%` later in a
//!   line starts a comment that is skipped, but for these right after a line's first `%_`, each a
//!   hidden [`Tok::Comment`]: the markers of a placed file, its relative folder and an embedded image, a
//!   path's note, and a line of hex digits (a hidden blend's record).
//! - The binary image data after `%%BeginData:` is one [`Tok::Data`], also when the count is smaller
//!   than the size the image's `XI` operands give and `%%EndData` follows there; the binary preview
//!   of a placed file is one [`Tok::Preview`].
//! - A document included whole (`%%BeginDocument:` … `%%EndDocument` lines, DSC 3.0 p. 68, nested
//!   ones counted, the counted payloads of `%%BeginData:` and `%%BeginBinary:` inside skipped) is
//!   one [`Tok::Document`].

/// A token from an Illustrator editing-data stream.
#[derive(Clone, Debug, PartialEq)]
pub enum Tok<'a> {
    Num(f64),
    /// A literal `(…)` string, escapes undone.
    Str(Vec<u8>),
    /// A hexadecimal `<…>` string.
    Hex(Vec<u8>),
    /// A literal `/name`.
    Name(&'a [u8]),
    /// An operator (any other word, `[` and `]` included).
    Word(&'a [u8]),
    /// A comment line, without its first `%`.
    Comment(&'a [u8]),
    /// An image's samples: what follows `XI` in a `%%BeginData:` section.
    Data(&'a [u8]),
    /// A placed file's preview: what is between `%AI26_BeginPlacedObjectPreview` and its end.
    Preview(&'a [u8]),
    /// A document included whole: what is between `%%BeginDocument:`'s line and the line of the
    /// `%%EndDocument` that ends it, or `None` when none does (the rest of the data is skipped).
    Document(Option<&'a [u8]>),
}

/// A scanned token together with whether it came from a hidden `%_` line or suffix.
#[derive(Clone, Debug, PartialEq)]
pub struct Token<'a> {
    pub tok: Tok<'a>,
    /// Read from a `%_` line.
    pub hidden: bool,
}

/// A placed file's preview (binary): (begin, end) markers.
pub(crate) const PREVIEW: (&[u8], &[u8]) = (b"%AI26_BeginPlacedObjectPreview", b"%AI26_EndPlacedObjectPreview");
/// A placed file's markers, which a hidden one has on `%_` lines.
const PLACE: [&[u8]; 2] = [b"%AI5_BeginPlace", b"%AI5_EndPlace"];
/// An embedded image's markers, which a hidden one (in an opacity mask, say) has on `%_` lines.
const RASTER: [&[u8]; 2] = [b"%AI5_BeginRaster", b"%AI5_EndRaster"];
/// A path's note comments, also read on `%_` lines.
const NOTES: [&[u8]; 3] = [b"%AI3_Note:", b"%%Note:", b"%AI5_NoteMore:"];
/// The markers around a placed file's relative folder, which a hidden one has on `%_` lines too.
const RELATIVE: [&[u8]; 2] = [b"%AI28_BeginPlacedRelativePath", b"%AI28_EndPlacedRelativePath"];
/// A document included whole: (begin, end) markers.
pub(crate) const DOCUMENT: (&[u8], &[u8]) = (b"%%BeginDocument", b"%%EndDocument");

/// Whether `line`, a comment right after `%_`, is one of the markers of a hidden object that are
/// read as a hidden [`Tok::Comment`]: a placed file's, an image's, a path's note or the relative
/// folder of a placed file.
pub(crate) fn hidden_marker(line: &[u8]) -> bool {
    PLACE.iter().chain(&RASTER).chain(&NOTES).chain(&RELATIVE).any(|m| line.starts_with(m))
}

pub(crate) fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() {
        return Some(0);
    }
    hay.windows(needle.len()).position(|w| w == needle)
}

pub(crate) fn hex_decode(bytes: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(bytes.len() / 2);
    let mut high: Option<u8> = None;
    for &b in bytes {
        if is_space(b) {
            continue;
        }
        let v = char::from(b).to_digit(16)? as u8;
        match high.take() {
            Some(h) => out.push((h << 4) | v),
            None => high = Some(v),
        }
    }
    if let Some(h) = high {
        out.push(h << 4);
    }
    Some(out)
}

/// The line of `src` before the one that starts at `at`, without its line end, when it ends within
/// [`OPERAND_LINE`] bytes of `at` and is no longer than that.
pub(crate) fn previous_line(src: &[u8], at: usize) -> Option<&[u8]> {
    let before = src.get(at.saturating_sub(OPERAND_LINE)..at)?;
    let end = before.iter().rposition(|b| !is_eol(*b))? + 1;
    let start = before.get(..end)?.iter().rposition(|b| is_eol(*b))? + 1;
    before.get(start..end)
}

/// The longest line of an image's `XI` operands looked at.
pub(crate) const OPERAND_LINE: usize = 1024;

/// The first nine numbers of an image's `XI` operands on `line`, after the `]` that ends the matrix
/// (`[matrix] llx lly urx ury w h bits type alpha …`); fewer when the line has fewer, and none
/// without a `]`.
fn image_operands(line: &[u8]) -> Vec<f64> {
    let after = line.iter().rposition(|b| *b == b']').and_then(|i| line.get(i + 1..)).unwrap_or_default();
    after.split(|b| is_space(*b)).filter(|w| !w.is_empty()).take(9).map_while(number).collect()
}

/// How many bytes the alpha channel of an image whose `XI` operands are on `line` takes: a byte a
/// pixel when the alpha count is more than 0, else none (or when the operands aren't of the shape
/// [`image_operands`] reads).
pub(crate) fn alpha_bytes(line: &[u8]) -> usize {
    let nums = image_operands(line);
    match (nums.get(4), nums.get(5), nums.get(8)) {
        // At most the pixels the reader reads an image with.
        (Some(&w), Some(&h), Some(&a)) if a > 0.0 && w >= 1.0 && h >= 1.0 && w * h <= (1u64 << 25) as f64 => (w * h) as usize,
        _ => 0,
    }
}

/// How many bytes the samples of an image whose `XI` operands are on `line` take, and how many the
/// alpha channel after them: rows of `w` pixels of 1 (type 1), 3 (type 3) or 4 (type 4) channels of
/// 1, 2, 4, 8 or 16 bits, each row padded to a whole byte, then a byte a pixel when the alpha count is
/// more than 0. A size too large for a `usize` is `usize::MAX`, which no data holds. `None` when the
/// operands aren't of that shape.
fn image_bytes(line: &[u8]) -> Option<(usize, usize)> {
    let nums = image_operands(line);
    let [_, _, _, _, w, h, bits, kind, alpha] = nums[..] else { return None };
    let whole = |v: f64| (v >= 1.0 && v.fract() == 0.0).then_some(u128::from(v as u64));
    let (w, h, bits) = (whole(w)?, whole(h)?, whole(bits).filter(|b| matches!(b, 1 | 2 | 4 | 8 | 16))?);
    let channels = whole(kind).filter(|k| matches!(k, 1 | 3 | 4))?;
    // A row's bits fit: each side is at most 64 bits wide.
    let samples = (w * bits * channels).div_ceil(8).saturating_mul(h);
    let alpha = if alpha > 0.0 { w.saturating_mul(h) } else { 0 };
    let bytes = |n: u128| usize::try_from(n).unwrap_or(usize::MAX);
    Some((bytes(samples), bytes(alpha)))
}

/// Where the samples of an image, which start at `data`, and its alpha channel end by its `XI`
/// operands on `line`, when the `declared` end is before the samples' (a count that covers only the
/// `XI` line, say). `None` when the count holds the samples or the operands don't give their size.
/// The end is not bounded by the length of the data.
pub(crate) fn sized_end(line: &[u8], declared: usize, data: usize) -> Option<usize> {
    let (samples, alpha) = image_bytes(line)?;
    let end = data.saturating_add(samples);
    (declared < end).then(|| end.saturating_add(alpha))
}

/// An image's `samples`, up to its `%%EndData`, without the `%_` that starts that marker's line in a
/// `hidden` object. The `%_` is the marker's only when both its bytes are among the last `uncounted`
/// ones, those past the counted samples and the alpha channel; else it is samples.
pub(crate) fn without_marker_prefix(samples: &[u8], hidden: bool, uncounted: usize) -> &[u8] {
    if hidden && uncounted >= 2 { samples.strip_suffix(b"%_").unwrap_or(samples) } else { samples }
}

/// What the bytes at a [`sized_end`] make of it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AtSizedEnd {
    /// `%%EndData` ends the samples: `gap` bytes of a line end (0 to 2) are before it, and then the
    /// `prefix` bytes of a hidden object's `%_` (0 or 2).
    Marker { gap: usize, prefix: usize },
    /// Something else is there.
    Other,
    /// The bytes held so far can still become [`Self::Marker`].
    Undecided,
}

/// What `rest`, the bytes from a [`sized_end`] on, makes of it: only a line end, then `%_` in a
/// `hidden` object, can be before the `%%EndData`, and a line end or the end of the data is after
/// it. `complete` is whether no more bytes than `rest` will come.
pub(crate) fn at_sized_end(rest: &[u8], hidden: bool, complete: bool) -> AtSizedEnd {
    let gap = if rest.starts_with(b"\r\n") { 2 } else { usize::from(rest.first().is_some_and(|b| is_eol(*b))) };
    let marker = rest.get(gap..).unwrap_or_default();
    let prefix = if hidden && marker.starts_with(b"%_") { 2 } else { 0 };
    let marker = marker.get(prefix..).unwrap_or_default();
    match marker.strip_prefix(END_DATA).map(<[u8]>::first) {
        Some(Some(b)) if is_eol(*b) => AtSizedEnd::Marker { gap, prefix },
        Some(None) if complete => AtSizedEnd::Marker { gap, prefix },
        Some(None) => AtSizedEnd::Undecided,
        None if !complete && END_DATA.starts_with(marker) => AtSizedEnd::Undecided,
        Some(Some(_)) | None => AtSizedEnd::Other,
    }
}

/// The marker that ends an image's samples.
pub(crate) const END_DATA: &[u8] = b"%%EndData";

/// What the bytes after a `%%EndData` make of it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AfterEndData {
    /// `XH` (or `%_XH`) is on the next line: it ends the samples.
    Ends,
    /// Only a line end, or the end of the bytes looked at, follows: it ends them when no marker
    /// that `XH` follows does.
    LineEnd,
    /// Other text follows on its line.
    Other,
    /// The bytes held so far can still become [`Self::Ends`] or [`Self::LineEnd`].
    Undecided,
}

/// What `rest`, the bytes after a `%%EndData` to the end of those looked at, makes of the marker.
/// `complete` is whether `rest` ends where the bytes looked at end (no more of them will come).
pub(crate) fn after_end_data(rest: &[u8], complete: bool) -> AfterEndData {
    const NEXT: [&[u8]; 6] = [b"\r\nXH", b"\r\n%_XH", b"\rXH", b"\r%_XH", b"\nXH", b"\n%_XH"];
    match rest.first() {
        None if complete => AfterEndData::LineEnd,
        None => AfterEndData::Undecided,
        Some(b) if !is_eol(*b) => AfterEndData::Other,
        Some(_) if NEXT.iter().any(|n| rest.starts_with(n)) => AfterEndData::Ends,
        Some(_) if !complete && NEXT.iter().any(|n| n.starts_with(rest)) => AfterEndData::Undecided,
        Some(_) => AfterEndData::LineEnd,
    }
}

/// Where in `w` the `%%EndData` that ends an image's samples starts: the first one on a line whose
/// next line is `XH` (`%_XH` in a hidden object), as an image's is; else the first one that a line
/// end, or the end of `w`, follows.
fn end_data(w: &[u8]) -> Option<usize> {
    let mut first = None;
    let mut at = 0;
    while let Some(i) = w.get(at..).and_then(|r| find(r, END_DATA)) {
        let i = at + i;
        match after_end_data(w.get(i + END_DATA.len()..).unwrap_or_default(), true) {
            AfterEndData::Ends => return Some(i),
            AfterEndData::LineEnd => first = first.or(Some(i)),
            AfterEndData::Other | AfterEndData::Undecided => {}
        }
        at = i + 1;
    }
    first
}

/// The count a `%%BeginData:` comment line gives.
pub(crate) fn data_count(line: &[u8]) -> Option<usize> {
    count(std::str::from_utf8(line.strip_prefix(b"%%BeginData:")?).ok()?.split_whitespace().next()?)
}

/// A comment's decimal count. One too large for a `usize` reads as `usize::MAX`, which no data
/// holds, so the section is still counted and refused by a limit instead of read as tokens.
fn count(word: &str) -> Option<usize> {
    let digits = word.strip_prefix('+').unwrap_or(word);
    match word.parse() {
        Ok(n) => Some(n),
        Err(_) if !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()) => Some(usize::MAX),
        Err(_) => None,
    }
}

/// What a `%%BeginData:` or `%%BeginBinary:` comment counts (`n`, its text after the colon,
/// `count [type [Bytes|Lines]]`): the count, and whether it counts lines rather than bytes.
pub(crate) fn counted(n: &[u8]) -> Option<(usize, bool)> {
    let mut words = std::str::from_utf8(n).unwrap_or_default().split_whitespace();
    let count = count(words.next()?)?;
    Some((count, words.nth(1).is_some_and(|unit| unit.eq_ignore_ascii_case("lines"))))
}

/// The window `%%EndData` is looked for in after an image's samples, which start at `data`: from
/// before the `declared` end of the `n` counted bytes (past an `alpha` channel's bytes after them)
/// to well past it. The end is not bounded by the length of the data.
pub(crate) fn samples_window(declared: usize, n: usize, alpha: usize, data: usize) -> (usize, usize) {
    let start = if alpha > 0 { declared.saturating_add(alpha).saturating_sub(2) } else { declared.saturating_sub(4) }.max(data);
    let stop = declared.saturating_add(n.saturating_mul(2)).saturating_add(64).max(start.saturating_add(64));
    (start, stop)
}

/// The hidden flag after `skipped` is passed over without reading tokens, and how much of a `%_`
/// the line it ends in starts with when the skip ends before that is decided. The line is the one
/// after the last line end in `skipped`; with none, it is the line a skip just before left
/// undecided (`carried`, the bytes of `%_` it had), or the line `skipped` starts when it starts
/// one (`at_line_start`). The flag is whether that line starts with `%_`, and it stays as it was
/// (`hidden`) when `skipped` is empty or starts no line.
pub(crate) fn hidden_after(skipped: &[u8], at_line_start: bool, carried: Option<usize>, hidden: bool) -> (bool, Option<usize>) {
    const PSEUDO: &[u8] = b"%_";
    if skipped.is_empty() {
        return (hidden, carried);
    }
    let (had, line) = match (skipped.iter().rposition(|b| is_eol(*b)), carried) {
        (Some(i), _) => (0, skipped.get(i + 1..).unwrap_or_default()),
        (None, Some(had)) => (had, skipped),
        (None, None) if at_line_start => (0, skipped),
        (None, None) => return (hidden, None),
    };
    let need = PSEUDO.get(had..).unwrap_or_default();
    if line.len() >= need.len() { (line.starts_with(need), None) } else { (false, need.starts_with(line).then_some(had + line.len())) }
}

pub(crate) fn is_space(b: u8) -> bool {
    matches!(b, b' ' | b'\t' | b'\r' | b'\n' | b'\x0c' | b'\0')
}

pub(crate) fn is_delim(b: u8) -> bool {
    matches!(b, b'(' | b')' | b'<' | b'>' | b'[' | b']' | b'{' | b'}' | b'/' | b'%')
}

pub(crate) fn is_eol(b: u8) -> bool {
    matches!(b, b'\r' | b'\n')
}

/// Scanner for Illustrator editing-data byte slices.
pub struct Lexer<'a> {
    src: &'a [u8],
    pos: usize,
    /// The current line started with `%_`.
    hidden: bool,
    /// Where the last `skip_past` ended when it left its line's `%_` undecided, and the bytes of
    /// `%_` the line had.
    carried: Option<(usize, usize)>,
}

impl<'a> Lexer<'a> {
    pub fn new(src: &'a [u8]) -> Self {
        Self { src, pos: 0, hidden: false, carried: None }
    }

    fn peek(&self) -> Option<u8> {
        self.src.get(self.pos).copied()
    }

    /// The data from where the next token is looked for.
    pub fn rest(&self) -> &'a [u8] {
        self.src.get(self.pos..).unwrap_or_default()
    }

    fn at_line_start(&self) -> bool {
        self.pos == 0 || self.src.get(self.pos - 1).is_some_and(|b| is_eol(*b))
    }

    /// The rest of the current line (without its end), the position moved past it.
    fn line(&mut self) -> &'a [u8] {
        let rest = self.rest();
        let n = rest.iter().position(|b| is_eol(*b)).unwrap_or(rest.len());
        self.pos += n;
        rest.get(..n).unwrap_or_default()
    }

    /// [`Self::line`], the position moved past its end too (`\r`, `\n` or `\r\n`).
    fn whole_line(&mut self) -> &'a [u8] {
        let line = self.line();
        if self.peek() == Some(b'\r') {
            self.pos += 1;
        }
        if self.peek() == Some(b'\n') {
            self.pos += 1;
        }
        line
    }

    /// Where the next token is looked for.
    pub fn offset(&self) -> usize {
        self.pos
    }

    /// Look for the next token at `pos` again (the end of the data at most).
    ///
    /// The line state starts over at `pos`, whatever an earlier read or skip left: tokens are read
    /// as hidden only after a `%_` at or after `pos`. Seek to a line's start to read its `%_`.
    pub fn seek(&mut self, pos: usize) {
        self.pos = pos.min(self.src.len());
        self.hidden = false;
        self.carried = None;
    }

    /// The data from `from` to `to` (empty where that isn't in it).
    pub fn slice(&self, from: usize, to: usize) -> &'a [u8] {
        self.src.get(from..to).unwrap_or_default()
    }

    /// Skip past the next `needle` (the end of data that isn't tokens) → what was skipped.
    pub fn skip_past(&mut self, needle: &[u8]) -> &'a [u8] {
        let from = self.pos;
        let rest = self.rest();
        let n = find(rest, needle).map_or(rest.len(), |i| i + needle.len());
        self.pos += n;
        let skipped = rest.get(..n).unwrap_or_default();
        let carried = self.carried.take().filter(|(to, _)| *to == from).map(|(_, had)| had);
        let at_line_start = from == 0 || self.src.get(from - 1).is_some_and(|b| is_eol(*b));
        let (hidden, carried) = hidden_after(skipped, at_line_start, carried, self.hidden);
        self.hidden = hidden;
        self.carried = carried.map(|had| (self.pos, had));
        skipped
    }

    /// The next token; `None` at the end.
    pub fn next_token(&mut self) -> Option<Token<'a>> {
        loop {
            let b = self.peek()?;
            if is_eol(b) {
                self.pos += 1;
                self.hidden = false;
                continue;
            }
            if is_space(b) {
                self.pos += 1;
                continue;
            }
            if b == b'%' {
                let start = self.at_line_start();
                // A pseudo-comment: `%_` at the line's start, or after operands.
                if self.rest().starts_with(b"%_") && (start || self.rest().get(2).is_some_and(|b| b.is_ascii_alphabetic())) {
                    self.pos += 2;
                    self.hidden = true;
                    continue;
                }
                // Right after `%_` a section still starts (a hidden image's data, #1264).
                let prefixed = self.hidden && self.pos >= 2 && self.src.get(self.pos - 2..self.pos) == Some(b"%_");
                let line = self.line();
                if (start || prefixed)
                    && let Some(t) = self.special(line)
                {
                    return Some(Token { hidden: prefixed, ..t });
                }
                if start {
                    return Some(Token { tok: Tok::Comment(line.get(1..).unwrap_or_default()), hidden: false });
                }
                // So does a hidden placed file: its `~` ends what `%_%AI5_BeginPlace` begins. And a
                // hidden image, whose color space and ink are between its markers, and a hidden
                // path's note.
                if prefixed && hidden_marker(line) {
                    return Some(Token { tok: Tok::Comment(line.get(1..).unwrap_or_default()), hidden: true });
                }
                // And a line of hex digits, as a hidden blend's record is written (`%_%4443…`
                // after its `XP`), like the plain one on `%` lines.
                let digits = line.get(1..).unwrap_or_default();
                if prefixed && !digits.trim_ascii_end().is_empty() && digits.trim_ascii_end().iter().all(u8::is_ascii_hexdigit) {
                    return Some(Token { tok: Tok::Comment(digits), hidden: true });
                }
                // A comment later in a line.
                continue;
            }
            let hidden = self.hidden;
            self.pos += 1;
            let tok = match b {
                b'(' => Tok::Str(self.string()),
                b'<' => {
                    let rest = self.rest();
                    let end = rest.iter().position(|b| *b == b'>').unwrap_or(rest.len());
                    self.pos += (end + 1).min(rest.len());
                    // Malformed digits read as an empty string.
                    Tok::Hex(rest.get(..end).and_then(hex_decode).unwrap_or_default())
                }
                b'[' | b']' | b'{' | b'}' | b')' | b'>' => Tok::Word(self.src.get(self.pos - 1..self.pos).unwrap_or_default()),
                b'/' => Tok::Name(self.word()),
                _ => {
                    self.pos -= 1;
                    let w = self.word();
                    match number(w) {
                        Some(v) => Tok::Num(v),
                        None => Tok::Word(w),
                    }
                }
            };
            return Some(Token { tok, hidden });
        }
    }

    /// The token a comment line stands for when it starts a section read differently: image data
    /// (`%%BeginData:` followed by `XI`), a placed file's preview and skipped binary sections.
    fn special(&mut self, line: &'a [u8]) -> Option<Token<'a>> {
        if line.starts_with(PREVIEW.0) {
            let from = self.pos;
            let after = find(self.rest(), PREVIEW.1).map_or(self.src.len(), |i| self.pos + i);
            self.pos = after;
            self.line();
            return Some(Token { tok: Tok::Preview(self.slice(from, after)), hidden: false });
        }
        if line.starts_with(DOCUMENT.0) {
            return Some(Token { tok: Tok::Document(self.document()), hidden: false });
        }
        let n = data_count(line)?;
        // The count starts after the comment's line end character (a following `\n` counts).
        let from = self.pos + 1;
        let region = self.src.get(from..)?;
        let mut skip = region.iter().take_while(|b| is_space(**b)).count();
        // A hidden object's section is on `%_` lines, except that `XI` and the `%%EndData` after the
        // samples can be without the `%_`.
        let hidden_xi = region.get(skip..)?.starts_with(b"%_XI");
        if hidden_xi {
            skip += 2;
        } else if !region.get(skip..)?.starts_with(b"XI") {
            return None;
        }
        let mut data = from + skip + 2;
        match (self.src.get(data), self.src.get(data + 1)) {
            (Some(b'\r'), Some(b'\n')) => data += 2,
            (Some(b'\r' | b'\n'), _) => data += 1,
            _ => {}
        }
        // The count leaves out an alpha channel: the data ends where `%%EndData` starts, the first one
        // that a line end or the end of the data follows (samples can hold the marker's bytes).
        let declared = from.saturating_add(n).min(self.src.len()).max(data);
        // The alpha channel the line before gives the image (its `XI` operands) follows the counted
        // samples: the marker is looked for after it.
        let line_start = self.pos.saturating_sub(line.len());
        let hidden_line = line_start >= 2 && self.src.get(line_start - 2..line_start) == Some(b"%_");
        let line_start = if hidden_line { line_start - 2 } else { line_start };
        let hidden = hidden_xi || hidden_line;
        let operands = previous_line(self.src, line_start).unwrap_or_default();
        // A count too small for the image's samples: the marker is where its size puts it, or else
        // where the count does.
        if let Some(at) = sized_end(operands, declared, data)
            && let AtSizedEnd::Marker { gap, prefix } = self.src.get(at..).map_or(AtSizedEnd::Other, |rest| at_sized_end(rest, hidden, true))
        {
            self.pos = at + gap + prefix;
            return Some(Token { tok: Tok::Data(self.slice(data, at + gap)), hidden: false });
        }
        let alpha = alpha_bytes(operands);
        let (start, stop) = samples_window(declared, n, alpha, data);
        let stop = stop.min(self.src.len());
        let end = match self.src.get(start..stop).and_then(end_data) {
            Some(i) => start + i,
            None => declared,
        };
        self.pos = end;
        let samples = self.src.get(data..end).unwrap_or_default();
        let uncounted = end.saturating_sub(declared.saturating_add(alpha));
        let samples = without_marker_prefix(samples, hidden, uncounted);
        Some(Token { tok: Tok::Data(samples), hidden: false })
    }

    /// After a `%%BeginDocument:` line: the document up to the start of the `%%EndDocument` line
    /// that ends it, the position moved past that line. A `%%BeginDocument:` line inside starts a
    /// nested document, and the bytes a `%%BeginData:` or `%%BeginBinary:` line inside counts are
    /// skipped (DSC 3.0 pp. 68 and 72): a marker in them ends nothing. `None` when no line ends it:
    /// the position moves to the end of the data.
    fn document(&mut self) -> Option<&'a [u8]> {
        // The rest of the `%%BeginDocument:` line is its end; the line after the document starts
        // tokens afresh (not hidden unless it starts with `%_`).
        self.whole_line();
        self.hidden = false;
        let from = self.pos;
        let mut depth = 0usize;
        while self.pos < self.src.len() {
            let start = self.pos;
            // A hidden object's document is on `%_` lines.
            let line = self.whole_line();
            let line = line.strip_prefix(b"%_").unwrap_or(line);
            if line.starts_with(DOCUMENT.1) {
                if depth == 0 {
                    return Some(self.slice(from, start));
                }
                depth -= 1;
            } else if line.starts_with(DOCUMENT.0) {
                depth = depth.saturating_add(1);
            } else if let Some(n) = line.strip_prefix(b"%%BeginData:").or_else(|| line.strip_prefix(b"%%BeginBinary:")) {
                self.skip_counted(n);
            }
        }
        None
    }

    /// Skip what a `%%BeginData:` or `%%BeginBinary:` comment counts (`n`, its text after the
    /// colon): `count [type [Bytes|Lines]]`, bytes unless it says `Lines`.
    fn skip_counted(&mut self, n: &[u8]) {
        let Some((count, lines)) = counted(n) else { return };
        if lines {
            for _ in 0..count {
                if self.pos >= self.src.len() {
                    break;
                }
                self.whole_line();
            }
        } else {
            // The count starts after the comment's line end, which `document` has passed.
            self.pos = self.pos.saturating_add(count).min(self.src.len());
        }
    }

    /// A regular token's characters.
    fn word(&mut self) -> &'a [u8] {
        let start = self.pos;
        while let Some(b) = self.peek() {
            if is_space(b) || is_delim(b) {
                break;
            }
            self.pos += 1;
        }
        self.src.get(start..self.pos).unwrap_or_default()
    }

    /// A literal string after its `(` (an unterminated one ends with the data).
    fn string(&mut self) -> Vec<u8> {
        let mut out = vec![];
        let mut depth = 0usize;
        while let Some(b) = self.peek() {
            self.pos += 1;
            match b {
                b'(' => {
                    depth += 1;
                    out.push(b);
                }
                b')' if depth == 0 => break,
                b')' => {
                    depth -= 1;
                    out.push(b);
                }
                b'\\' => {
                    let Some(e) = self.peek() else { break };
                    self.pos += 1;
                    match e {
                        b'n' => out.push(b'\n'),
                        b'r' => out.push(b'\r'),
                        b't' => out.push(b'\t'),
                        b'b' => out.push(8),
                        b'f' => out.push(12),
                        b'\r' => {
                            if self.peek() == Some(b'\n') {
                                self.pos += 1;
                            }
                        }
                        b'\n' => {}
                        b'0'..=b'7' => {
                            let mut v = u32::from(e - b'0');
                            for _ in 0..2 {
                                match self.peek() {
                                    Some(d @ b'0'..=b'7') => {
                                        v = v * 8 + u32::from(d - b'0');
                                        self.pos += 1;
                                    }
                                    _ => break,
                                }
                            }
                            out.push((v & 0xff) as u8);
                        }
                        other => out.push(other),
                    }
                }
                _ => out.push(b),
            }
        }
        out
    }
}

/// A finite number token (`12`, `-3.5`, `.5`, `1e-3`), or `None`.
pub fn number(w: &[u8]) -> Option<f64> {
    let first = *w.first()?;
    if !(first.is_ascii_digit() || matches!(first, b'+' | b'-' | b'.')) {
        return None;
    }
    if w.iter().any(|b| b.is_ascii_alphabetic() && !matches!(b, b'e' | b'E')) {
        return None;
    }
    let v: f64 = std::str::from_utf8(w).ok()?.parse().ok()?;
    v.is_finite().then_some(v)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all(src: &[u8]) -> Vec<Token<'_>> {
        let mut l = Lexer::new(src);
        std::iter::from_fn(|| l.next_token()).collect()
    }

    fn t(tok: Tok<'_>, hidden: bool) -> Token<'_> {
        Token { tok, hidden }
    }

    #[test]
    fn hidden_lines_and_comments() {
        let toks = all(b"%AI5_BeginLayer\r\n1 (a\\)b) Ln\r%_/X : ;\n0 %_BS\n<4142>\n");
        assert_eq!(
            toks,
            vec![
                t(Tok::Comment(b"AI5_BeginLayer"), false),
                t(Tok::Num(1.0), false),
                t(Tok::Str(b"a)b".to_vec()), false),
                t(Tok::Word(b"Ln"), false),
                t(Tok::Name(b"X"), true),
                t(Tok::Word(b":"), true),
                t(Tok::Word(b";"), true),
                t(Tok::Num(0.0), false),
                // A pseudo-comment operator after its operands.
                t(Tok::Word(b"BS"), true),
                t(Tok::Hex(b"AB".to_vec()), false),
            ]
        );
    }

    #[test]
    fn a_percent_later_in_a_line_is_a_comment_unless_an_operator_follows_it() {
        let toks = all(b"1 % a note (\n2 %_Bs\n3 %_ 4\n");
        let words: Vec<_> = toks.iter().map(|t| (t.tok.clone(), t.hidden)).collect();
        assert_eq!(words, [(Tok::Num(1.0), false), (Tok::Num(2.0), false), (Tok::Word(b"Bs"), true), (Tok::Num(3.0), false)]);
        // A hidden line of hex digits (a hidden blend's record) is a comment; other text after
        // `%_%` stays skipped.
        let toks = all(b"%_%44434241\n%_% not hex\n%_%\n1\n");
        assert_eq!(toks, [t(Tok::Comment(b"44434241"), true), t(Tok::Num(1.0), false)]);
    }

    #[test]
    fn image_data_is_one_token() {
        // The count starts after the comment's `\r`: `\nXI\n` and 3 samples; an alpha channel
        // after them isn't counted.
        let src = b"[1 0 0 1 0 0] XI\r\n%%BeginData: 7\r\nXI\n(%)A%%EndData\r\nXH\r\n";
        let toks = all(src);
        assert!(toks.contains(&t(Tok::Data(b"(%)A"), false)), "{toks:?}");
        assert_eq!(toks.last(), Some(&t(Tok::Word(b"XH"), false)));
        // #1264: on `%_` lines too, where the samples would otherwise be read as tokens.
        let toks = all(b"%_[1 0 0 1 0 0] XI\r%_%%BeginData: 7\rXI\n(U)A%%EndData\r%_XH\ru\r");
        assert!(toks.contains(&t(Tok::Data(b"(U)A"), true)), "{toks:?}");
        assert_eq!(toks.last(), Some(&t(Tok::Word(b"u"), false)), "{toks:?}");
        // A section of hex lines is comments.
        let toks = all(b"%%BeginData: 9 Hex Bytes\r\n%00FF\r\n%%EndData\r\n1\r\n");
        assert_eq!(toks.last(), Some(&t(Tok::Num(1.0), false)));
        // On `%_` lines (an opacity mask's image, say) too: a `(` in the samples starts no string.
        let toks = all(b"%_XI\r%_%%BeginData: 4\r%_XI\r(\x00\x00\x00%_%%EndData\r%_XH\r1\r");
        assert!(toks.contains(&t(Tok::Data(b"(\x00\x00\x00"), true)), "{toks:?}");
        assert_eq!(toks.last(), Some(&t(Tok::Num(1.0), false)));
    }

    #[test]
    fn an_images_markers_are_comments_on_hidden_lines_too() {
        let image = |p: &str| {
            format!(
                "{p}%AI5_File:\n{p}%AI5_BeginRaster\n{p}() 1 XG\n{p}1 [0 1 0 0 /DeviceCMYK (Ink) /Separation] XC\n\
                 {p}[ 1 0 0 1 0 0 ] 0 0 2 1 2 1 8 1 0 0 1 0 4 4 0 0\n{p}%%BeginData: 5\nXI\n(%{p}%%EndData\n{p}XH\n{p}%AI5_EndRaster\n{p}N\nu\n"
            )
        };
        // Each marker's place among the image's operators and samples, and whether it is hidden.
        let shown = |src: &str| -> Vec<(String, bool)> {
            all(src.as_bytes())
                .into_iter()
                .filter_map(|t| match t.tok {
                    Tok::Comment(c) if c.starts_with(b"AI5_File") => None,
                    Tok::Comment(c) => Some((format!("%{}", String::from_utf8_lossy(c)), t.hidden)),
                    Tok::Word(w) if w.first().is_some_and(u8::is_ascii_alphabetic) => Some((String::from_utf8_lossy(w).into_owned(), t.hidden)),
                    Tok::Data(d) => Some((format!("data {}", String::from_utf8_lossy(d)), t.hidden)),
                    _ => None,
                })
                .collect()
        };
        for (prefix, hidden) in [("", false), ("%_", true)] {
            let mut want: Vec<_> =
                ["%AI5_BeginRaster", "XG", "XC", "data (%", "XH", "%AI5_EndRaster", "N"].iter().map(|s| ((*s).to_owned(), hidden)).collect();
            want.push(("u".to_owned(), false));
            assert_eq!(shown(&image(prefix)), want);
        }
        // Not right after the `%_` that starts the line, a marker is part of a skipped comment.
        let toks = all(b"1 %AI5_BeginRaster\n2 %_%AI5_BeginRaster\n%_ %AI5_EndRaster\n%_%AI5_File:\n3\n");
        assert_eq!(toks, [1.0, 2.0, 3.0].map(|n| t(Tok::Num(n), false)));
    }

    #[test]
    fn a_line_end_and_a_hidden_objects_prefix_can_be_before_the_marker_at_the_images_size() {
        let at = |rest: &[u8], hidden| at_sized_end(rest, hidden, false);
        let marker = |gap, prefix| AtSizedEnd::Marker { gap, prefix };
        assert_eq!(at(b"%%EndData\n", false), marker(0, 0));
        assert_eq!(at(b"\r\n%%EndData\r", false), marker(2, 0));
        assert_eq!(at(b"\r%_%%EndData\r", true), marker(1, 2));
        assert_eq!(at(b"%%EndData\r", true), marker(0, 0));
        // The first marker counts, whatever follows its line.
        assert_eq!(at(b"%%EndData\n%%EndData\nXH\n", false), marker(0, 0));
        // `%_` before the marker of an image that isn't hidden, another byte before the marker or
        // after it, and a second line end.
        for rest in [&b"%_%%EndData\n"[..], b"x%%EndData\n", b"%%EndDatas\n", b"\n\n%%EndData\n"] {
            assert_eq!(at(rest, false), AtSizedEnd::Other, "{:?}", String::from_utf8_lossy(rest));
        }
        // Bytes cut short decide once no more will come.
        for (rest, complete) in
            [(&b""[..], AtSizedEnd::Other), (b"\r", AtSizedEnd::Other), (b"%_%%End", AtSizedEnd::Other), (b"%%EndData", marker(0, 0))]
        {
            assert_eq!(at(rest, true), AtSizedEnd::Undecided, "{:?}", String::from_utf8_lossy(rest));
            assert_eq!(at_sized_end(rest, true, true), complete, "{:?}", String::from_utf8_lossy(rest));
        }
    }

    #[test]
    fn an_images_size_past_a_usize_is_the_largest_one() {
        let side = 1u64 << 63;
        // A row of 2^64 bytes.
        let row = format!("[1 0 0 1 0 0] 0 0 {side} 1 {side} 1 16 1 0");
        assert_eq!(image_bytes(row.as_bytes()), Some((usize::MAX, 0)));
        let square = format!("[1 0 0 1 0 0] 0 0 {side} {side} {side} {side} 8 4 1");
        assert_eq!(image_bytes(square.as_bytes()), Some((usize::MAX, usize::MAX)));
    }

    #[test]
    fn binary_sections_are_one_token() {
        let toks = all(b"%AI26_BeginPlacedObjectPreview\r\n2 1 (\x00\xff\r\n%AI26_EndPlacedObjectPreview\r\nN\r\n");
        assert_eq!(toks, vec![t(Tok::Preview(b"\r\n2 1 (\x00\xff\r\n"), false), t(Tok::Word(b"N"), false)]);
        let toks = all(b"%%BeginDocument: a.eps\n(\x00 frobnicate\n%%EndDocument\nN\n");
        assert_eq!(toks, vec![t(Tok::Document(Some(b"(\x00 frobnicate\n")), false), t(Tok::Word(b"N"), false)]);
        // One that doesn't end takes the rest.
        assert_eq!(all(b"%AI26_BeginPlacedObjectPreview\r1 (").len(), 1);
    }

    #[test]
    fn an_included_document_ends_at_its_own_end_line() {
        // A nested document, `%%EndDocument` later in a line and in counted data end nothing; `\r\n`,
        // `\r` and `\n` lines alike.
        let body = b"1 0 0 setrgbcolor\r\n%%BeginDocument: inner.eps\r(%%EndDocument) pop\r%%EndDocument\r\n\
            %%BeginData: 14 Binary Bytes\n%%EndDocument\n%%BeginBinary: 14\n%%EndDocument\n\
            %%BeginData: 1 Hex Lines\n%%EndDocument\n";
        let mut src = b"%%BeginDocument: outer.eps\r\n".to_vec();
        src.extend_from_slice(body);
        src.extend_from_slice(b"%%EndDocument\r\n~\r\n");
        assert_eq!(all(&src), vec![t(Tok::Document(Some(body)), false), t(Tok::Word(b"~"), false)]);
        // On a hidden object's `%_` lines.
        let toks = all(b"%_%%BeginDocument: a.eps\r%_1 0 0 setrgbcolor\r%_%%EndDocument\r%_~\r");
        assert_eq!(toks, vec![t(Tok::Document(Some(b"%_1 0 0 setrgbcolor\r")), true), t(Tok::Word(b"~"), true)]);
        // The line after it is hidden only when it starts with `%_`.
        let toks = all(b"%_%%BeginDocument: a.eps\r%_%%EndDocument\rN\r");
        assert_eq!(toks, vec![t(Tok::Document(Some(b"")), true), t(Tok::Word(b"N"), false)]);
    }

    #[test]
    fn an_included_document_that_doesnt_end_takes_the_rest() {
        for src in [&b"%%BeginDocument: a.eps\n%%BeginDocument: b.eps\n%%EndDocument\n~\n"[..], b"%%BeginDocument: a.eps\n%%BeginData: 99999999999\n"]
        {
            assert_eq!(all(src), vec![t(Tok::Document(None), false)]);
        }
    }

    #[test]
    fn skip_past_data() {
        let mut l = Lexer::new(b"/Binary : /ASCII85Decode ,\r\n%_(abc[%\r\n%x~>\r\n%_; 1");
        for _ in 0..4 {
            l.next_token();
        }
        assert_eq!(l.skip_past(b"~>"), b"\r\n%_(abc[%\r\n%x~>");
        assert_eq!(l.next_token().map(|t| t.tok), Some(Tok::Word(b";")));
        assert_eq!(l.next_token().map(|t| t.tok), Some(Tok::Num(1.0)));
    }

    #[test]
    fn seek_starts_the_line_state_over() {
        let mut l = Lexer::new(b"1\n%_blob~>2");
        l.skip_past(b"~>");
        l.seek(0);
        assert!(l.next_token().is_some_and(|t| t.tok == Tok::Num(1.0) && !t.hidden));
        assert!(l.next_token().is_some_and(|t| t.tok == Tok::Word(b"blob~") && t.hidden), "the line's `%_` is read again");
        l.seek(4);
        assert!(l.next_token().is_some_and(|t| t.tok == Tok::Word(b"blob~") && !t.hidden));
    }

    #[test]
    fn hostile_input_ends() {
        for src in [&b"(unterminated \\"[..], b"<12", b"%%BeginData: 99999999999\r\nXI", b"%%BeginData: 5\rXI\r", b"/", b"1e999 nan"] {
            let toks = all(src);
            assert!(toks.len() < 10);
        }
    }
}
