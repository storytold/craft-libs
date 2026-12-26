//! Lexer and object parser (ISO 32000-2 §7.2–7.3), tolerant of common real-world damage.
//!
//! The parser works on a byte slice and a position; it never allocates for skipped data and
//! never panics on malformed input (every index is bounds-checked). Depth is limited to defend
//! against pathological nesting.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use crate::cos::object::{Dict, ObjRef, Object, PdfString, Stream};
use crate::cos::{Bytes, CosError};

const MAX_DEPTH: usize = 128;
/// Objects one top-level [`Lexer::object`] call may build. Real arrays (page trees, parent
/// trees, widths) stay far below; a decompressed object stream of `0 0 0 ...` does not.
const MAX_NODES: usize = 1 << 22;

/// One of the six PDF whitespace characters (ISO 32000-2 §7.2.3, Table 1).
pub fn is_whitespace(b: u8) -> bool {
    matches!(b, b'\0' | b'\t' | b'\n' | b'\x0C' | b'\r' | b' ')
}

pub(crate) fn is_delimiter(b: u8) -> bool {
    matches!(b, b'(' | b')' | b'<' | b'>' | b'[' | b']' | b'{' | b'}' | b'/' | b'%')
}

fn is_regular(b: u8) -> bool {
    !is_whitespace(b) && !is_delimiter(b)
}

/// A cursor over PDF bytes.
pub struct Lexer<'a> {
    pub data: &'a [u8],
    pub pos: usize,
    /// Objects built by the current top-level [`Lexer::object`] call.
    nodes: usize,
    /// Maximum objects one top-level [`Lexer::object`] call may build.
    max_nodes: usize,
    /// Whether the current top-level [`Lexer::object`] call reached [`MAX_DEPTH`].
    too_deep: bool,
    /// The document's large nested dictionaries, when objects are read from a document.
    shared: Option<&'a SharedDicts>,
    /// The dictionary being read holds one of [`SHARE_FROM`] bytes or more.
    large_child: bool,
}

impl<'a> Lexer<'a> {
    pub fn new(data: &'a [u8], pos: usize) -> Self {
        Self { data, pos: pos.min(data.len()), nodes: 0, max_nodes: MAX_NODES, too_deep: false, shared: None, large_child: false }
    }

    /// Read nested dictionaries through `shared`: one that recurs byte for byte is parsed once.
    pub(crate) fn sharing(mut self, shared: &'a SharedDicts) -> Self {
        self.shared = Some(shared);
        self
    }

    fn peek(&self) -> Option<u8> {
        self.data.get(self.pos).copied()
    }

    /// Skip whitespace and comments.
    pub fn skip_ws(&mut self) {
        while let Some(b) = self.peek() {
            if is_whitespace(b) {
                self.pos += 1;
            } else if b == b'%' {
                while let Some(c) = self.peek() {
                    if c == b'\n' || c == b'\r' {
                        break;
                    }
                    self.pos += 1;
                }
            } else {
                break;
            }
        }
    }

    /// Read a run of regular characters (a keyword or number).
    pub fn token(&mut self) -> &'a [u8] {
        let start = self.pos.min(self.data.len());
        while self.peek().is_some_and(is_regular) {
            self.pos += 1;
        }
        &self.data[start..self.pos]
    }

    /// `true` (and consumes it) if the next token is exactly `kw`.
    pub fn eat_keyword(&mut self, kw: &[u8]) -> bool {
        self.skip_ws();
        let end = self.pos + kw.len();
        if self.data.get(self.pos..end) == Some(kw) && self.data.get(end).is_none_or(|b| !is_regular(*b)) {
            self.pos = end;
            true
        } else {
            false
        }
    }

    fn err(&self, what: &str) -> CosError {
        CosError::Syntax { offset: self.pos, detail: what.to_string() }
    }

    /// Parse one direct object. References `N G R` are recognised.
    pub fn object(&mut self) -> Result<Object, CosError> {
        self.nodes = 0;
        self.too_deep = false;
        self.object_depth(0)
    }

    fn over_budget(&self) -> bool {
        self.nodes > self.max_nodes
    }

    /// Whether the last [`Lexer::object`] call failed because the object nests deeper than the
    /// parser follows. Such an object is refused as soon as it passes the limit, not skipped byte
    /// by byte as junk, so reading it costs at most the limit's worth of bytes.
    pub fn too_deep(&self) -> bool {
        self.too_deep
    }

    fn object_depth(&mut self, depth: usize) -> Result<Object, CosError> {
        if depth > MAX_DEPTH {
            self.too_deep = true;
            return Err(self.err("nesting too deep"));
        }
        self.nodes = self.nodes.saturating_add(1);
        if self.over_budget() {
            return Err(self.err("object too large"));
        }
        self.skip_ws();
        let Some(b) = self.peek() else { return Err(self.err("unexpected end of data")) };
        match b {
            b'/' => {
                self.pos += 1;
                Ok(Object::Name(self.name_body()))
            }
            b'(' => {
                self.pos += 1;
                Ok(Object::String(PdfString { bytes: self.literal_string()?, hex: false }))
            }
            b'<' if self.data.get(self.pos + 1) == Some(&b'<') => self.dict_at(depth),
            b'<' => {
                self.pos += 1;
                Ok(Object::String(PdfString { bytes: self.hex_string()?, hex: true }))
            }
            b'[' => {
                self.pos += 1;
                let mut items = Vec::new();
                loop {
                    self.skip_ws();
                    match self.peek() {
                        None => return Err(self.err("unterminated array")),
                        Some(b']') => {
                            self.pos += 1;
                            break;
                        }
                        _ => {
                            // A keyword that is no object, as the `R` of `[219 0 R 0 R << >>]`
                            // whose reference lost its object number, is left out and the rest
                            // of the array read (ISO 32000-2 §7.3.6: an array holds objects).
                            if let Some(end) = self.stray_keyword_end() {
                                self.pos = end;
                                note_syntax_repair(STRAY_KEYWORD);
                                continue;
                            }
                            let before = self.pos;
                            match self.object_depth(depth + 1) {
                                Ok(o) => items.push(o),
                                Err(e) if self.over_budget() || self.too_deep => return Err(e),
                                // Tolerate junk inside arrays by skipping one byte.
                                Err(_) if self.pos == before => self.pos += 1,
                                Err(e) => return Err(e),
                            }
                        }
                    }
                }
                Ok(Object::Array(items))
            }
            b'+' | b'-' | b'.' | b'0'..=b'9' => self.number_or_ref(),
            _ => {
                let start = self.pos;
                let tok = self.token();
                match tok {
                    b"true" => Ok(Object::Bool(true)),
                    b"false" => Ok(Object::Bool(false)),
                    b"null" => Ok(Object::Null),
                    b"" => {
                        self.pos = start + 1;
                        Err(CosError::Syntax { offset: start, detail: format!("unexpected byte 0x{b:02x}") })
                    }
                    other => Err(CosError::Syntax { offset: start, detail: format!("unexpected keyword {:?}", String::from_utf8_lossy(other)) }),
                }
            }
        }
    }

    fn name_body(&mut self) -> Vec<u8> {
        let mut out = Vec::new();
        while let Some(b) = self.peek() {
            if !is_regular(b) {
                break;
            }
            self.pos += 1;
            if b == b'#'
                && let (Some(h), Some(l)) = (self.data.get(self.pos).and_then(|c| hexval(*c)), self.data.get(self.pos + 1).and_then(|c| hexval(*c)))
            {
                out.push(h << 4 | l);
                self.pos += 2;
                continue;
            }
            out.push(b);
        }
        out
    }

    fn literal_string(&mut self) -> Result<Vec<u8>, CosError> {
        let mut out = Vec::new();
        let mut depth = 1usize;
        while let Some(b) = self.peek() {
            self.pos += 1;
            match b {
                b'(' => {
                    depth += 1;
                    out.push(b);
                }
                b')' => {
                    depth -= 1;
                    if depth == 0 {
                        return Ok(out);
                    }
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
                        b'(' | b')' | b'\\' => out.push(e),
                        b'\r' => {
                            if self.peek() == Some(b'\n') {
                                self.pos += 1;
                            }
                        }
                        b'\n' => {}
                        b'0'..=b'7' => {
                            let mut v = (e - b'0') as u32;
                            for _ in 0..2 {
                                match self.peek() {
                                    Some(d @ b'0'..=b'7') => {
                                        v = v * 8 + (d - b'0') as u32;
                                        self.pos += 1;
                                    }
                                    _ => break,
                                }
                            }
                            out.push((v & 0xFF) as u8);
                        }
                        other => out.push(other),
                    }
                }
                // End-of-line markers inside strings are normalised to \n (§7.3.4.2).
                b'\r' => {
                    if self.peek() == Some(b'\n') {
                        self.pos += 1;
                    }
                    out.push(b'\n');
                }
                other => out.push(other),
            }
        }
        Err(self.err("unterminated string"))
    }

    fn hex_string(&mut self) -> Result<Vec<u8>, CosError> {
        let mut out = Vec::new();
        let mut hi: Option<u8> = None;
        while let Some(b) = self.peek() {
            self.pos += 1;
            if b == b'>' {
                if let Some(h) = hi {
                    out.push(h << 4);
                }
                return Ok(out);
            }
            if is_whitespace(b) {
                continue;
            }
            let Some(v) = hexval(b) else { return Err(self.err("invalid hex digit")) };
            match hi.take() {
                None => hi = Some(v),
                Some(h) => out.push(h << 4 | v),
            }
        }
        Err(self.err("unterminated hex string"))
    }

    /// The dictionary starting at `<<`. A nested one that the document has met before, byte for
    /// byte at the same depth, is the earlier parse; it counts the same nodes against the budget
    /// and records the same syntax repairs.
    fn dict_at(&mut self, depth: usize) -> Result<Object, CosError> {
        let start = self.pos;
        let shared = self.shared.filter(|_| depth > 0);
        if let Some(found) = shared.and_then(|s| s.find(self.data, start, depth)) {
            self.pos = start.saturating_add(found.len).min(self.data.len());
            self.nodes = self.nodes.saturating_add(found.nodes);
            self.large_child = true;
            if self.over_budget() {
                return Err(self.err("object too large"));
            }
            note_syntax_repair(found.repairs);
            return Ok(Object::Dict(found.dict));
        }
        let (nodes, outer_large) = (self.nodes, std::mem::replace(&mut self.large_child, false));
        // The repairs of this dictionary's own parse, kept with it when it is offered for sharing.
        let outer_repairs = shared.map(|_| swap_syntax_repairs(0));
        self.pos += 2;
        let body = self.dict_body(depth);
        let repairs = outer_repairs.map_or(0, |outer| {
            let own = swap_syntax_repairs(outer);
            note_syntax_repair(own);
            own
        });
        let inner_large = std::mem::replace(&mut self.large_child, outer_large);
        let dict = body?;
        let span = self.data.get(start..self.pos).unwrap_or_default();
        // Only the innermost large dictionary is offered: the copies of one that encloses it
        // usually differ elsewhere (each page's /Resources names its own XObjects).
        if let Some(shared) = shared
            && !inner_large
        {
            shared.offer(span, depth, self.nodes.saturating_sub(nodes), repairs, &dict);
        }
        self.large_child = outer_large || inner_large || span.len() >= SHARE_FROM;
        Ok(Object::Dict(dict))
    }

    fn dict_body(&mut self, depth: usize) -> Result<Dict, CosError> {
        let mut d = Dict::new();
        loop {
            self.skip_ws();
            match self.peek() {
                None => return Err(self.err("unterminated dictionary")),
                Some(b'>') if self.data.get(self.pos + 1) == Some(&b'>') => {
                    self.pos += 2;
                    return Ok(d);
                }
                Some(b'/') => {
                    self.pos += 1;
                    let mut key = self.name_body();
                    self.skip_ws();
                    self.spaced_key_words(&mut key);
                    // A key directly followed by `>>` has no value: treat as null. (A following
                    // `/` is a name *value*, so it cannot signal a missing value.)
                    if self.peek() == Some(b'>') && self.data.get(self.pos + 1) == Some(&b'>') {
                        d.set(key, Object::Null);
                        continue;
                    }
                    let value = self.object_depth(depth + 1)?;
                    d.set(key, value);
                }
                Some(_) => {
                    // Tolerate garbage between entries (seen in damaged files): skip a token.
                    let before = self.pos;
                    let skipped = self.object_depth(depth + 1);
                    if self.over_budget() {
                        return Err(self.err("object too large"));
                    }
                    if let Err(e) = skipped
                        && self.too_deep
                    {
                        return Err(e);
                    }
                    if self.pos == before {
                        self.pos += 1;
                    }
                }
            }
        }
    }

    /// The rest of a key written with raw spaces, as in `/Universal PDF(...)` (seen in Info
    /// dictionaries). Bare words join the key only when a string follows them: before a name,
    /// number or keyword they are more likely a value missing its slash, and the dictionary
    /// fails as before. At most [`Self::KEY_WORDS`] words.
    fn spaced_key_words(&mut self, key: &mut Vec<u8>) {
        let start = self.pos;
        let mut words = Vec::new();
        while words.len() < Self::KEY_WORDS && self.peek().is_some_and(|b| is_regular(b) && !matches!(b, b'+' | b'-' | b'.' | b'0'..=b'9')) {
            let at = self.pos;
            if matches!(self.token(), b"true" | b"false" | b"null" | b"R" | b"obj" | b"endobj" | b"stream" | b"endstream") {
                self.pos = at;
                break;
            }
            self.pos = at;
            words.push(self.name_body());
            self.skip_ws();
        }
        if words.is_empty() || !matches!(self.peek(), Some(b'(' | b'<')) {
            self.pos = start;
            return;
        }
        for word in words {
            key.push(b' ');
            key.extend(word);
        }
        note_syntax_repair(SPACED_KEY);
    }

    /// Where a keyword at the cursor ends, when it is no PDF object (`true`, `false` and `null`
    /// are) and no keyword of the file's structure. `endobj`, `stream`, `obj`, `xref` and the
    /// like say the array was never closed: skipping them would read on into the next object, so
    /// the array fails as before. Nothing is consumed.
    fn stray_keyword_end(&self) -> Option<usize> {
        let first = self.peek()?;
        if !is_regular(first) || matches!(first, b'+' | b'-' | b'.' | b'0'..=b'9') {
            return None;
        }
        let rest = self.data.get(self.pos..)?;
        let len = rest.iter().position(|b| !is_regular(*b)).unwrap_or(rest.len());
        let keyword = rest.get(..len)?;
        let not_stray = [&b"true"[..], b"false", b"null", b"obj", b"endobj", b"stream", b"endstream", b"xref", b"trailer", b"startxref"];
        if not_stray.contains(&keyword) {
            return None;
        }
        self.pos.checked_add(len)
    }

    /// The most bare words [`Self::spaced_key_words`] joins to one key.
    const KEY_WORDS: usize = 8;

    fn number_or_ref(&mut self) -> Result<Object, CosError> {
        let start = self.pos;
        let first = self.number()?;
        // Look ahead for "G R" to form a reference.
        if let Object::Int(n) = first
            && n >= 0
        {
            let save = self.pos;
            self.skip_ws();
            if self.peek().is_some_and(|b| b.is_ascii_digit()) {
                let gstart = self.pos;
                let g = self.token();
                if g.iter().all(u8::is_ascii_digit) && self.eat_keyword(b"R") {
                    let generation = std::str::from_utf8(g).ok().and_then(|s| s.parse::<u32>().ok()).unwrap_or(0);
                    if n <= u32::MAX as i64 {
                        return Ok(Object::Ref(ObjRef::new(n as u32, generation.min(u16::MAX as u32) as u16)));
                    }
                }
                let _ = gstart;
            }
            self.pos = save;
        }
        let _ = start;
        Ok(first)
    }

    fn number(&mut self) -> Result<Object, CosError> {
        let start = self.pos;
        let tok = self.token();
        let s = std::str::from_utf8(tok).map_err(|_| self.err("bad number"))?;
        if s.contains('.') {
            // Tolerate forms like "--5", "5-" or "1.2.3" by parsing the longest valid prefix.
            // Only a doubled sign needs a cleaned copy: a page of InDesign `/PieceInfo` is
            // thousands of plain reals, and building a copy and a substring search for each
            // was a large part of reading one (#5873).
            let t = s.trim_start_matches('+');
            let cleaned = if t.as_bytes().windows(2).any(|w| w == b"--") { std::borrow::Cow::Owned(t.replacen("--", "-", 1)) } else { t.into() };
            let v = cleaned.get(..real_prefix_len(cleaned.as_bytes())).and_then(|p| parse_counted::<f64>(p).ok());
            return Ok(Object::Real(v.unwrap_or(0.0)));
        }
        // Tolerate a doubled sign ("--280") like the real branch does.
        let t = s.trim_start_matches('+');
        let cleaned = t.strip_prefix('-').filter(|r| r.starts_with('-')).unwrap_or(t);
        match cleaned.parse::<i64>() {
            Ok(v) => Ok(Object::Int(v)),
            Err(_) => {
                // Out-of-range integers are treated as reals (§7.3.3 allows implementation limits).
                cleaned.parse::<f64>().map(Object::Real).map_err(|_| CosError::Syntax { offset: start, detail: format!("bad number {s:?}") })
            }
        }
    }
}

/// Nested dictionaries of this many bytes or more are offered to [`SharedDicts`].
const SHARE_FROM: usize = 8 * 1024;
/// Dictionaries a document keeps for sharing, and what they hold together ([`weight`]).
const SHARED_MAX: usize = 16;
const SHARED_BYTES: usize = 16 << 20;

/// What a kept dictionary holds: its source bytes, and a parsed value for each node its parse
/// built. The table keeps the parsed entries alive after the objects that held them are evicted,
/// and the object cache charges a reused dictionary its node alone, so this is its only bound.
fn weight(bytes: usize, nodes: usize) -> usize {
    bytes.saturating_add(nodes.saturating_mul(std::mem::size_of::<Object>()))
}

/// Large nested dictionaries a document has parsed, kept so that a copy of one is not parsed
/// again. Producers repeat one inline resource dictionary in every page: a CAD plot rewritten by
/// a header-and-footer tool lists the same 10,816 shadings in each of its 3,753 pages, 730 MB of
/// dictionaries that would otherwise be parsed in full on every walk over the pages.
///
/// A dictionary is reused only where the same bytes start a dictionary at the same depth, so it
/// reads exactly as a fresh parse would. Bytes are compared, never hashed alone, and encrypted
/// strings stay as parsed: decryption happens after the parse, per object.
#[derive(Default)]
pub(crate) struct SharedDicts {
    entries: Mutex<Vec<Arc<SharedDict>>>,
    /// `entries.len()`, read without the lock: most documents never offer a dictionary.
    count: AtomicUsize,
}

struct SharedDict {
    bytes: Box<[u8]>,
    depth: usize,
    /// Nodes the dictionary's own parse built below it.
    nodes: usize,
    /// The syntax repairs its parse made (see [`swap_syntax_repairs`]), none for most.
    repairs: u8,
    dict: Dict,
    hits: AtomicUsize,
}

/// A kept dictionary found again ([`SharedDicts::find`]).
struct Reused {
    dict: Dict,
    /// Its length in bytes.
    len: usize,
    /// Nodes its parse built below it.
    nodes: usize,
    /// The syntax repairs its parse made.
    repairs: u8,
}

impl SharedDicts {
    /// The dictionary kept at `depth` whose bytes `data[at..]` starts with.
    fn find(&self, data: &[u8], at: usize, depth: usize) -> Option<Reused> {
        if self.count.load(Ordering::Relaxed) == 0 {
            return None;
        }
        let entries = self.entries.lock().ok()?;
        let rest = data.get(at..)?;
        let found = entries.iter().find(|e| {
            let n = e.bytes.len();
            // Copies of one dictionary that differ tend to differ in their last entries.
            let tail = n.saturating_sub(64);
            e.depth == depth && rest.get(tail..n).is_some_and(|t| e.bytes.get(tail..) == Some(t)) && rest.get(..n) == Some(&e.bytes[..])
        })?;
        found.hits.fetch_add(1, Ordering::Relaxed);
        Some(Reused { dict: found.dict.clone(), len: found.bytes.len(), nodes: found.nodes, repairs: found.repairs })
    }

    /// Keep `dict`, parsed from `bytes` at `depth` with the syntax repairs `repairs`, if it is large enough and there is room. When
    /// full, it replaces the oldest kept dictionaries that no copy has reused yet, and only when
    /// that makes room: a dictionary that would not fit beside the reused ones evicts nothing.
    fn offer(&self, bytes: &[u8], depth: usize, nodes: usize, repairs: u8, dict: &Dict) {
        let w = weight(bytes.len(), nodes);
        if bytes.len() < SHARE_FROM || w > SHARED_BYTES {
            return;
        }
        let Ok(mut entries) = self.entries.lock() else { return };
        if entries.iter().any(|e| e.depth == depth && *e.bytes == *bytes) {
            return;
        }
        let used = |entries: &[Arc<SharedDict>]| entries.iter().map(|e| weight(e.bytes.len(), e.nodes)).sum::<usize>();
        // `find` counts hits under the same lock, so the reused ones stay reused while this runs.
        let reused: Vec<&Arc<SharedDict>> = entries.iter().filter(|e| e.hits.load(Ordering::Relaxed) > 0).collect();
        let reused_weight = reused.iter().map(|e| weight(e.bytes.len(), e.nodes)).sum::<usize>();
        if reused.len() >= SHARED_MAX || reused_weight.saturating_add(w) > SHARED_BYTES {
            return;
        }
        while entries.len() >= SHARED_MAX || used(&entries).saturating_add(w) > SHARED_BYTES {
            let Some(unused) = entries.iter().position(|e| e.hits.load(Ordering::Relaxed) == 0) else { return };
            entries.remove(unused);
        }
        entries.push(Arc::new(SharedDict { bytes: bytes.into(), depth, nodes, repairs, dict: dict.clone(), hits: AtomicUsize::new(0) }));
        self.count.store(entries.len(), Ordering::Relaxed);
    }
}

/// Length of the longest prefix of `s` that reads as a decimal number: a sign, digits with at
/// most one `.`, and an exponent with digits. Zero when that prefix has no digit. Found in one
/// pass so a long damaged token is converted once, not once per shorter prefix.
fn real_prefix_len(s: &[u8]) -> usize {
    let digits = |from: usize| s.get(from..).map_or(0, |r| r.iter().take_while(|b| b.is_ascii_digit()).count());
    let mut at = usize::from(matches!(s.first(), Some(b'+' | b'-')));
    let int = digits(at);
    at += int;
    let mut frac = 0;
    if s.get(at) == Some(&b'.') {
        frac = digits(at + 1);
        at += 1 + frac;
    }
    if int + frac == 0 {
        return 0;
    }
    if matches!(s.get(at), Some(b'e' | b'E')) {
        let sign = usize::from(matches!(s.get(at + 1), Some(b'+' | b'-')));
        let exp = digits(at + 1 + sign);
        if exp > 0 {
            at += 1 + sign + exp;
        }
    }
    at
}

thread_local! {
    /// The syntax repairs [`Lexer`] made on this thread, a set of the repair bits such as
    /// [`SPACED_KEY`] (see [`swap_syntax_repairs`]).
    static SYNTAX_REPAIRS: std::cell::Cell<u8> = const { std::cell::Cell::new(0) };
}

/// A dictionary key written with raw spaces was joined into one key ([`Lexer::spaced_key_words`]).
pub(crate) const SPACED_KEY: u8 = 1;
/// A keyword in an array that is no object was left out ([`Lexer::stray_keyword_end`]).
pub(crate) const STRAY_KEYWORD: u8 = 2;

fn note_syntax_repair(repair: u8) {
    let _ = SYNTAX_REPAIRS.try_with(|c| c.set(c.get() | repair));
}

/// Set the syntax repairs made on this thread, returning the set it replaces: a reader swaps in
/// none before parsing an object and the old set back after, so the set it gets is that object's
/// alone, objects parsed meanwhile included only through their own swaps.
pub(crate) fn swap_syntax_repairs(repairs: u8) -> u8 {
    SYNTAX_REPAIRS.try_with(|c| c.replace(repairs)).unwrap_or(0)
}

/// What the repairs in `repairs` did, for a repaired-object note; empty for none.
pub(crate) fn syntax_repair_reasons(repairs: u8) -> String {
    let reasons = [
        (SPACED_KEY, "a dictionary key written with spaces was read as one key"),
        (STRAY_KEYWORD, "a keyword in an array that is no object was left out"),
    ];
    reasons.iter().filter(|(bit, _)| repairs & bit != 0).map(|(_, reason)| *reason).collect::<Vec<_>>().join("; ")
}

#[cfg(test)]
thread_local! {
    /// Bytes searched for `endstream` on this thread.
    pub(crate) static ENDSTREAM_SCAN: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// Bytes handed to number conversion on this thread.
    static NUMBER_BYTES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

fn parse_counted<T: std::str::FromStr>(s: &str) -> Result<T, T::Err> {
    #[cfg(test)]
    NUMBER_BYTES.with(|c| c.set(c.get() + s.len()));
    s.parse()
}

fn hexval(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

/// Parse an indirect object at `offset`: `N G obj <object> [stream…endstream] endobj`.
/// `resolve_length` resolves an indirect `/Length`. Returns the object and its (num, gen).
pub fn parse_indirect(data: &[u8], offset: usize, resolve_length: &dyn Fn(ObjRef) -> Option<i64>) -> Result<(ObjRef, Object), CosError> {
    parse_indirect_in(data, None, offset, resolve_length, None, None)
}

/// [`parse_indirect`] for a document's own bytes: stream data points into `data` instead of
/// being copied out of it.
/// `endstreams` is the document's [`EndstreamIndex`] for `data`.
pub(crate) fn parse_indirect_shared(
    data: &Arc<Vec<u8>>,
    offset: usize,
    resolve_length: &dyn Fn(ObjRef) -> Option<i64>,
    endstreams: &EndstreamIndex,
) -> Result<(ObjRef, Object), CosError> {
    parse_indirect_in(data, Some(data), offset, resolve_length, Some(endstreams), None)
}

/// [`parse_indirect_shared`] reading nested dictionaries through the document's `shared`.
pub(crate) fn parse_indirect_sharing(
    data: &Arc<Vec<u8>>,
    offset: usize,
    resolve_length: &dyn Fn(ObjRef) -> Option<i64>,
    endstreams: &EndstreamIndex,
    shared: &SharedDicts,
) -> Result<(ObjRef, Object), CosError> {
    parse_indirect_in(data, Some(data), offset, resolve_length, Some(endstreams), Some(shared))
}

/// Where `endstream` occurs in a document's bytes, found once, the first time a stream's
/// /Length is wrong or missing. Searching the rest of the file for each such stream instead
/// makes many of them ending at one late `endstream` quadratic to read.
pub(crate) type EndstreamIndex = std::sync::OnceLock<Vec<usize>>;

fn endstream_offsets(data: &[u8]) -> Vec<usize> {
    #[cfg(test)]
    ENDSTREAM_SCAN.with(|c| c.set(c.get() + data.len()));
    data.windows(9).enumerate().filter(|(i, w)| *w == b"endstream" && endstream_at(data, *i)).map(|(i, _)| i).collect()
}

fn parse_indirect_in(
    data: &[u8],
    shared: Option<&Arc<Vec<u8>>>,
    offset: usize,
    resolve_length: &dyn Fn(ObjRef) -> Option<i64>,
    endstreams: Option<&EndstreamIndex>,
    dicts: Option<&SharedDicts>,
) -> Result<(ObjRef, Object), CosError> {
    let mut lx = Lexer::new(data, offset);
    lx.shared = dicts;
    lx.skip_ws();
    let num_tok = lx.token();
    lx.skip_ws();
    let gen_tok = lx.token();
    let parse_u = |t: &[u8]| std::str::from_utf8(t).ok().and_then(|s| s.parse::<u64>().ok());
    let (Some(num), Some(generation)) = (parse_u(num_tok), parse_u(gen_tok)) else {
        return Err(CosError::Syntax { offset, detail: "expected object header".into() });
    };
    if !lx.eat_keyword(b"obj") {
        return Err(CosError::Syntax { offset: lx.pos, detail: "expected 'obj'".into() });
    }
    let id = ObjRef::new(num.min(u32::MAX as u64) as u32, generation.min(u16::MAX as u64) as u16);
    let obj = match lx.object() {
        Ok(o) => o,
        // "N G obj endobj" (empty) is treated as null.
        Err(_) if lx.eat_keyword(b"endobj") => return Ok((id, Object::Null)),
        Err(e) => return Err(e),
    };
    lx.skip_ws();
    if let Object::Dict(dict) = &obj
        && lx.eat_keyword(b"stream")
    {
        // The keyword is followed by CRLF or LF (a lone CR is tolerated). Microsoft Reporting
        // Services writes a space first (`stream \r\n`); spaces and tabs count only when a line
        // break follows, so they are never taken from the data.
        let mut eol = lx.pos;
        while matches!(data.get(eol), Some(b' ' | b'\t')) {
            eol += 1;
        }
        if matches!(data.get(eol), Some(b'\r' | b'\n')) {
            lx.pos = eol;
        }
        match (data.get(lx.pos), data.get(lx.pos + 1)) {
            (Some(b'\r'), Some(b'\n')) => lx.pos += 2,
            (Some(b'\n'), _) | (Some(b'\r'), _) => lx.pos += 1,
            _ => {}
        }
        let start = lx.pos;
        let declared = match dict.get(b"Length") {
            Some(Object::Int(n)) => Some(*n),
            Some(Object::Ref(r)) => resolve_length(*r),
            _ => None,
        };
        // A /Length that fits in the file (not negative, and no wrap on a 32-bit target).
        let fits = declared.and_then(|l| usize::try_from(l).ok()).filter(|l| start.checked_add(*l).is_some_and(|end| end <= data.len()));
        // What follows the /Length bytes, white space aside.
        let after = |len: usize| {
            let mut after = Lexer::new(data, start.saturating_add(len));
            after.skip_ws();
            data.get(after.pos..).unwrap_or_default()
        };
        let len = match fits {
            // The /Length ends at `endstream`, or where it would be: misspelt (`endstrea`), or
            // left out before `endobj` or the end of the file. The stream is the bytes its /Length
            // gives, "how many bytes of the PDF file are used for the stream's data" (ISO 32000-2
            // §7.3.8.2), as other readers take it. A producer that wrote `endstrea` after every
            // stream lost every font and every page's content, and searching on would run into a
            // later object's `endstream`.
            Some(l) if at_stream_end(after(l)) => l,
            // Wrong or missing /Length: search for "endstream" (§7.3.8.1 recovery). With none
            // left in the file, a /Length that fits is still the stream's extent.
            _ => match find_endstream(data, start, endstreams) {
                Some(end) => end - start,
                None => fits.ok_or_else(|| CosError::Syntax { offset: start, detail: "stream without endstream".into() })?,
            },
        };
        let range = start..start + len;
        let raw = match shared {
            Some(buf) => Bytes::view(buf, range),
            None => data.get(range).map(|r| Bytes::from(r.to_vec())),
        }
        .ok_or_else(|| CosError::Syntax { offset: start, detail: "stream data past the end of the file".into() })?;
        let mut dict = dict.clone();
        dict.set(b"Length".to_vec(), Object::Int(raw.len() as i64));
        return Ok((id, Object::Stream(Stream { dict, raw })));
    }
    Ok((id, obj))
}

/// Whether `rest`, what follows a stream's /Length bytes with white space skipped, is where the
/// stream ends. A whole `endstream` token is: a token runs on through regular characters (ISO
/// 32000-2 §7.2.3), so payload such as `endstreamer` is not one. A misspelt `endstream`
/// (`endstrea`), an `endobj` with the `endstream` left out, or both, end it only where the object
/// ends as well, before the end of the data, another object's `N G obj` header, or `xref`,
/// `trailer` or `startxref`: payload such as `endobj more` or `endobject`, where a wrong /Length
/// stops, is not, and the search for `endstream` runs instead. So does anything else but the end
/// of the data.
fn at_stream_end(rest: &[u8]) -> bool {
    let mut lx = Lexer::new(rest, 0);
    if lx.eat_keyword(b"endstream") {
        return true;
    }
    let misspelt = lx.eat_keyword(b"endstrea");
    let endobj = lx.eat_keyword(b"endobj");
    lx.skip_ws();
    if lx.pos >= rest.len() {
        return true;
    }
    if !(misspelt || endobj) {
        return false;
    }
    if [&b"xref"[..], b"trailer", b"startxref"].iter().any(|kw| Lexer::new(rest, lx.pos).eat_keyword(kw)) {
        return true;
    }
    let number = |lx: &mut Lexer| {
        lx.skip_ws();
        let t = lx.token();
        !t.is_empty() && t.iter().all(u8::is_ascii_digit)
    };
    number(&mut lx) && number(&mut lx) && lx.eat_keyword(b"obj")
}

/// Whether a whole `endstream` token starts at `at` in `data`: one followed by a regular
/// character (`endstreamer`) is payload (ISO 32000-2 §7.2.3).
fn endstream_at(data: &[u8], at: usize) -> bool {
    data.get(at..).is_some_and(|d| d.starts_with(b"endstream")) && !data.get(at.saturating_add(9)).copied().is_some_and(is_regular)
}

/// Offset where stream data ends (before the EOL preceding "endstream").
fn find_endstream(data: &[u8], from: usize, endstreams: Option<&EndstreamIndex>) -> Option<usize> {
    let at = match endstreams {
        Some(index) => {
            let index = index.get_or_init(|| endstream_offsets(data));
            index.get(index.partition_point(|&p| p < from)).copied()?
        }
        None => {
            let hay = data.get(from..)?;
            let found = hay.windows(9).enumerate().position(|(i, w)| w == b"endstream" && endstream_at(hay, i));
            #[cfg(test)]
            ENDSTREAM_SCAN.with(|c| c.set(c.get() + found.map_or(hay.len(), |p| p + 9)));
            found? + from
        }
    };
    let mut end = at;
    if end > from && data[end - 1] == b'\n' {
        end -= 1;
    }
    if end > from && data[end - 1] == b'\r' {
        end -= 1;
    }
    Some(end)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A key written with raw spaces reads as one key, and the rest of the dictionary reads.
    #[test]
    fn a_key_with_raw_spaces_keeps_the_dictionary() {
        let Ok(Object::Dict(d)) =
            Lexer::new(b"<< /Title (Report) /Universal PDF(Acme) /A B  C#41 <4B> /T x\n<< /K 1 >> /Author (Ken) /On true /Off null >>", 0).object()
        else {
            panic!("the dictionary did not parse")
        };
        let text = |k: &[u8]| d.get(k).and_then(|v| v.as_string().map(|s| s.to_text()));
        assert_eq!(text(b"Title").as_deref(), Some("Report"));
        assert_eq!(text(b"Universal PDF").as_deref(), Some("Acme"));
        assert_eq!(text(b"A B CA").as_deref(), Some("K"));
        assert!(matches!(d.get(b"T x"), Some(Object::Dict(_))), "a dictionary value");
        assert_eq!(text(b"Author").as_deref(), Some("Ken"));
        assert_eq!(d.get(b"On"), Some(&Object::Bool(true)), "true is a value");
        assert_eq!(d.get(b"Off"), Some(&Object::Null), "null is a value");
        assert_eq!(d.len(), 7);
    }

    /// A bare word before a name, a number or a keyword is a value missing its slash, not part of
    /// the key: the dictionary fails as before, for the file's own repair, rather than read
    /// with entries silently moved.
    #[test]
    fn a_bare_word_that_is_not_a_key_still_fails_the_dictionary() {
        for bad in [
            &b"<< /Type Catalog /Pages 2 0 R >>"[..],
            b"<< /Length 10 /Filter FlateDecode >>",
            b"<< /Contents endobj 4 0 obj (x) >>",
            b"<< /S Span >> BDC",
            b"<< /K a b c d e f g h i (x) >>",
        ] {
            assert!(Lexer::new(bad, 0).object().is_err(), "{}", String::from_utf8_lossy(bad));
        }
    }

    /// A keyword in an array that is no object, as the `R` of a reference that lost its object
    /// number, is left out and the rest of the array kept: before, the whole array failed.
    #[test]
    fn a_stray_keyword_in_an_array_is_left_out() {
        let _ = swap_syntax_repairs(0);
        let Ok(Object::Array(items)) = Lexer::new(b"[ 219 0 R 0 R << /Obj 12 0 R /Type /OBJR >> foo true null [1 R] ]", 0).object() else {
            panic!("the array did not parse")
        };
        assert_eq!(items.len(), 6, "{items:?}");
        assert_eq!(items[0], Object::Ref(ObjRef::new(219, 0)));
        assert_eq!(items[1], Object::Int(0));
        assert!(items[2].as_dict().is_some_and(|d| d.name(b"Type") == Some(&b"OBJR"[..])), "{items:?}");
        assert_eq!(items[3..5], [Object::Bool(true), Object::Null]);
        assert_eq!(items[5], Object::Array(vec![Object::Int(1)]));
        assert_eq!(swap_syntax_repairs(0), STRAY_KEYWORD, "the repair is recorded");
        assert_eq!(syntax_repair_reasons(STRAY_KEYWORD), "a keyword in an array that is no object was left out");
    }

    /// A keyword of the file's structure in an array says it was never closed: the array fails
    /// as before rather than reading on into the next object, even one a `]` ends. A sound array
    /// records no repair.
    #[test]
    fn a_structure_keyword_still_fails_an_unclosed_array() {
        for keyword in ["obj", "endobj", "stream", "endstream", "xref", "trailer", "startxref"] {
            let bad = format!("[1 2 {keyword}\n2 0 obj\n3 ]");
            assert!(Lexer::new(bad.as_bytes(), 0).object().is_err(), "{bad}");
        }
        let _ = swap_syntax_repairs(0);
        assert!(Lexer::new(b"[1 0 R true false null /R (R)]", 0).object().is_ok());
        assert_eq!(swap_syntax_repairs(0), 0);
    }

    #[test]
    fn numbers_with_multibyte_garbage_do_not_panic() {
        // From `cargo xtask fuzz`: "2 0 obj\n.\u{2014}" (an em dash after a dot).
        let doc = crate::cos::Document::open(std::sync::Arc::new("2 0 obj\n.\u{2014}\n".as_bytes().to_vec()));
        assert!(doc.is_err());
        for t in [".\u{2014}", "1.\u{e9}5", "-.\u{1F600}", "+.5\u{2014}"] {
            let _ = Lexer::new(t.as_bytes(), 0).object();
        }
        assert_eq!(Lexer::new("1.5\u{2014}".as_bytes(), 0).object().unwrap(), Object::Real(1.5));
    }

    #[test]
    fn a_damaged_real_is_converted_once() {
        let token = format!("1.{}{}", "5".repeat(2_000), "x".repeat(20_000));
        NUMBER_BYTES.with(|c| c.set(0));
        let Ok(Object::Real(v)) = Lexer::new(token.as_bytes(), 0).object() else { panic!("not a real") };
        let converted = NUMBER_BYTES.with(|c| c.get());
        assert!(converted <= token.len(), "{converted} bytes converted for a {}-byte token", token.len());
        assert!((v - 1.5555).abs() < 1e-3);
        // The longest numeric prefix wins, as before.
        for (t, want) in
            [("1.2.3", 1.2), ("--5.", -5.0), ("+.5x", 0.5), ("5.-", 5.0), ("1.5e3", 1500.0), ("1.5e+", 1.5), ("-.x", 0.0), (".", 0.0), ("-inf.", 0.0)]
        {
            assert_eq!(Lexer::new(t.as_bytes(), 0).object().ok(), Some(Object::Real(want)), "{t}");
        }
    }

    fn obj(s: &str) -> Object {
        Lexer::new(s.as_bytes(), 0).object().unwrap_or_else(|e| panic!("{s}: {e}"))
    }

    #[test]
    fn doubled_sign_integer_reads_like_the_real_form() {
        // Some writers emit a TJ kerning as "--280"; the real form "--280.0" is already read.
        assert_eq!(obj("--280.0"), Object::Real(-280.0));
        assert_eq!(obj("--280"), Object::Int(-280));
        match obj("[(Hello) --280 (World)]") {
            Object::Array(items) => {
                assert_eq!(items.len(), 3);
                assert_eq!(items[1], Object::Int(-280));
            }
            other => panic!("not an array: {other:?}"),
        }
    }

    #[test]
    fn scalars() {
        assert_eq!(obj("true"), Object::Bool(true));
        assert_eq!(obj("null"), Object::Null);
        assert_eq!(obj("  -17 "), Object::Int(-17));
        assert_eq!(obj("+42"), Object::Int(42));
        assert_eq!(obj("-.5"), Object::Real(-0.5));
        assert_eq!(obj("4."), Object::Real(4.0));
        assert_eq!(obj("99999999999999999999"), Object::Real(1e20));
        assert_eq!(obj("12 0 R"), Object::Ref(ObjRef::new(12, 0)));
        assert_eq!(obj("12 0 obj").as_int(), Some(12), "12 followed by 0 obj is not a reference");
    }

    #[test]
    fn names_decode_hex_escapes() {
        assert_eq!(obj("/A#20B"), Object::Name(b"A B".to_vec()));
        assert_eq!(obj("/Adobe#"), Object::Name(b"Adobe#".to_vec()));
        assert_eq!(obj("/"), Object::Name(Vec::new()));
    }

    #[test]
    fn literal_strings() {
        let s = |x: &str| obj(x).as_string().expect("string").bytes.clone();
        assert_eq!(s("(a (nested) b)"), b"a (nested) b");
        assert_eq!(s(r"(\n\t\\\(\))"), b"\n\t\\()");
        assert_eq!(s(r"(\101\1011)"), b"AA1");
        assert_eq!(s("(line\\\ncontinued)"), b"linecontinued");
        assert_eq!(s("(cr\r\nlf)"), b"cr\nlf");
    }

    #[test]
    fn hex_strings() {
        let s = obj("<48 65 6C6c6f7>");
        assert_eq!(s.as_string().unwrap().bytes, b"Hellop");
        assert!(s.as_string().unwrap().hex);
    }

    #[test]
    fn arrays_and_dicts() {
        let o = obj("<< /Type /Page /Kids [1 0 R 2 0 R] /Box [0 0 612.5 792] /Nested << /A true >> /Empty >>");
        let d = o.as_dict().unwrap();
        assert_eq!(d.name(b"Type"), Some(&b"Page"[..]));
        assert_eq!(d.get(b"Kids").unwrap().as_array().unwrap().len(), 2);
        assert_eq!(d.get(b"Box").unwrap().as_array().unwrap()[2], Object::Real(612.5));
        assert_eq!(d.get(b"Empty"), Some(&Object::Null));
    }

    #[test]
    fn comments_are_whitespace() {
        assert_eq!(obj("% hello\n  [1 % two\n 3]"), Object::Array(vec![Object::Int(1), Object::Int(3)]));
    }

    #[test]
    fn indirect_stream_with_wrong_length_recovers() {
        let data = b"7 0 obj\n<< /Length 999 >>\nstream\nHELLO\nendstream\nendobj\n";
        let (id, o) = parse_indirect(data, 0, &|_| None).unwrap();
        assert_eq!(id, ObjRef::new(7, 0));
        let Object::Stream(s) = o else { panic!("stream expected") };
        assert_eq!(&s.raw[..], b"HELLO");
        assert_eq!(s.dict.int(b"Length"), Some(5));
    }

    /// With no `endstream` left in the file, as a producer that writes `endstrea` leaves every
    /// stream, a stream is the bytes its /Length gives, "how many bytes of the PDF file are used
    /// for the stream's data" (ISO 32000-2 §7.3.8.2): it was an error, and the object null, so
    /// such a file lost every font and page content. A /Length past the file, or none, is still
    /// no stream.
    #[test]
    fn indirect_stream_without_endstream_is_its_length() {
        for end in [&b"\r\nendstrea\rendobj\r\n"[..], b"\nendobj\n", b""] {
            let mut data = b"7 0 obj\n<< /Length 5 >>\nstream\r\nHELLO".to_vec();
            data.extend_from_slice(end);
            let (_, o) = parse_indirect(&data, 0, &|_| None).unwrap();
            let Object::Stream(s) = o else { panic!("stream expected") };
            assert_eq!(&s.raw[..], b"HELLO", "{end:?}");
        }
        assert!(parse_indirect(b"7 0 obj\n<< /Length 6 >>\nstream\nHELLO", 0, &|_| None).is_err(), "past the file");
        assert!(parse_indirect(b"7 0 obj\n<< >>\nstream\nHELLO\nendstrea\nendobj\n", 0, &|_| None).is_err(), "no /Length");
    }

    /// A stream ending in `endstrea` is its /Length even when a later object does have an
    /// `endstream`: the search for one would otherwise run on into that object and take its
    /// header and data as this stream's.
    #[test]
    fn a_stream_without_endstream_is_not_read_into_a_later_one() {
        let data = b"7 0 obj\n<< /Length 5 >>\nstream\r\nHELLO\r\nendstrea\rendobj\r\n8 0 obj\n<< /Length 5 >>\nstream\nWORLD\nendstream\nendobj\n";
        let second = data.windows(7).position(|w| w == b"8 0 obj").unwrap();
        for (offset, want) in [(0, &b"HELLO"[..]), (second, b"WORLD")] {
            let (_, o) = parse_indirect(data, offset, &|_| None).unwrap();
            let Object::Stream(s) = o else { panic!("stream expected at {offset}") };
            assert_eq!(&s.raw[..], want, "at {offset}");
        }
        // Through the loader's shared index of `endstream` offsets as well.
        let index = EndstreamIndex::new();
        let (_, o) = parse_indirect_in(data, None, 0, &|_| None, Some(&index), None).unwrap();
        let Object::Stream(s) = o else { panic!("stream expected") };
        assert_eq!(&s.raw[..], b"HELLO");
    }

    /// The same for a stream whose `endstream` is left out before `endobj`: the later object's
    /// `endstream` is not this stream's end.
    #[test]
    fn a_stream_ending_at_endobj_is_not_read_into_a_later_one() {
        let data = b"7 0 obj\n<< /Length 5 >>\nstream\nHELLO\nendobj\n8 0 obj\n<< /Length 5 >>\nstream\nWORLD\nendstream\nendobj\n";
        let (_, o) = parse_indirect(data, 0, &|_| None).unwrap();
        let Object::Stream(s) = o else { panic!("stream expected") };
        assert_eq!(&s.raw[..], b"HELLO");
    }

    /// A wrong /Length that stops before payload bytes beginning like an end marker (`endobject`,
    /// `endstreak`, `endstreamer`) is not taken for the stream's end: a token runs on through
    /// regular characters (ISO 32000-2 §7.2.3), so the search for `endstream` finds the whole
    /// payload, and skips `endstreamer` too, by itself and through the loader's shared index.
    #[test]
    fn a_length_ending_inside_a_longer_word_is_not_an_end_marker() {
        for word in ["endobject", "endstreak", "endstreamer"] {
            let pdf = format!("7 0 obj\n<< /Length 5 >>\nstream\nHELLO {word} more\nendstream\nendobj\n");
            let (_, o) = parse_indirect(pdf.as_bytes(), 0, &|_| None).unwrap();
            let Object::Stream(s) = o else { panic!("stream expected") };
            assert_eq!(s.raw[..], *format!("HELLO {word} more").as_bytes(), "{word}");
            let index = EndstreamIndex::new();
            let (_, o) = parse_indirect_in(pdf.as_bytes(), None, 0, &|_| None, Some(&index), None).unwrap();
            let Object::Stream(s) = o else { panic!("stream expected") };
            assert_eq!(s.raw[..], *format!("HELLO {word} more").as_bytes(), "{word}, indexed");
        }
        // Whole markers still end it, followed by white space, a delimiter or the end of the data.
        for tail in ["endobj\n", "endstrea%", "endobj"] {
            let pdf = format!("7 0 obj\n<< /Length 5 >>\nstream\nHELLO\n{tail}");
            let (_, o) = parse_indirect(pdf.as_bytes(), 0, &|_| None).unwrap();
            let Object::Stream(s) = o else { panic!("stream expected") };
            assert_eq!(&s.raw[..], b"HELLO", "{tail:?}");
        }
    }

    /// A whole `endobj` or `endstrea` token where a wrong /Length stops is payload, not the
    /// stream's end, unless the object ends there too: what follows is the end of the data,
    /// another object's header, or `xref`, `trailer` or `startxref`. Otherwise the search for
    /// `endstream` finds the whole payload.
    #[test]
    fn an_end_marker_inside_the_payload_does_not_end_the_stream() {
        for payload in ["endobj more", "endstrea more", "endstrea endobj more", "endobj 12 more"] {
            let pdf = format!("7 0 obj\n<< /Length 5 >>\nstream\nHELLO {payload}\nendstream\nendobj\n");
            let (_, o) = parse_indirect(pdf.as_bytes(), 0, &|_| None).unwrap();
            let Object::Stream(s) = o else { panic!("stream expected") };
            assert_eq!(s.raw[..], *format!("HELLO {payload}").as_bytes(), "{payload}");
        }
        // Where the object does end, the /Length is the stream, also with an `endstream` later.
        for next in ["8 0 obj\n<< >>", "%c\n12 0 obj", "xref", "trailer", "startxref"] {
            for marker in ["endobj", "endstrea\nendobj", "endstrea"] {
                let pdf = format!("7 0 obj\n<< /Length 5 >>\nstream\nHELLO\n{marker}\n{next}\nstream\nWORLD\nendstream\nendobj\n");
                let (_, o) = parse_indirect(pdf.as_bytes(), 0, &|_| None).unwrap();
                let Object::Stream(s) = o else { panic!("stream expected") };
                assert_eq!(&s.raw[..], b"HELLO", "{marker:?} then {next:?}");
            }
        }
    }
    /// Without an `endstream`, the /Length is trusted as written when it fits, also when it is
    /// wrong, and an indirect one is resolved first; one that doesn't fit, a negative one and one
    /// too large for any file are errors rather than wrapped into a short read.
    #[test]
    fn a_stream_without_endstream_takes_its_length_only_when_it_fits() {
        let stream = |length: &str, tail: &str| format!("7 0 obj\n<< /Length {length} >>\nstream\nHELLO{tail}");
        let raw = |pdf: &str, lookup: &dyn Fn(ObjRef) -> Option<i64>| match parse_indirect(pdf.as_bytes(), 0, lookup) {
            Ok((_, Object::Stream(s))) => Ok(s.raw.to_vec()),
            Ok((_, other)) => panic!("{pdf:?} is {other:?}"),
            Err(e) => Err(e),
        };
        let none = |_: ObjRef| None;
        // Wrong but fitting: the bytes it gives, not the bytes up to `endstrea`.
        assert_eq!(raw(&stream("3", "\nendstrea\nendobj\n"), &none).unwrap(), b"HEL");
        // Exactly to the end of the file, and nothing at all.
        assert_eq!(raw(&stream("5", ""), &none).unwrap(), b"HELLO");
        assert_eq!(raw(&stream("0", "\nendstrea\nendobj\n"), &none).unwrap(), b"");
        // Indirect, resolved through the lookup.
        let lookup = |r: ObjRef| (r == ObjRef::new(9, 0)).then_some(4);
        assert_eq!(raw(&stream("9 0 R", "\nendstrea\nendobj\n"), &lookup).unwrap(), b"HELL");
        assert!(raw(&stream("9 0 R", "\nendstrea\nendobj\n"), &none).is_err(), "an unresolved /Length");
        // One past the end, negative, the largest integer and one beyond it.
        for length in ["6", "-1", "-9223372036854775808", "9223372036854775807", "18446744073709551621"] {
            assert!(raw(&stream(length, ""), &none).is_err(), "/Length {length}");
        }
    }

    #[test]
    fn indirect_stream_with_a_space_before_the_line_break() {
        // `stream \r\n` as Microsoft Reporting Services writes it: the data starts after the
        // line break, so the /Length is still right and the data keeps no leading space.
        for eol in [&b" \r\n"[..], b" \n", b"\t \r"] {
            let mut data = b"7 0 obj\n<< /Length 5 >>\nstream".to_vec();
            data.extend_from_slice(eol);
            data.extend_from_slice(b"HELLO\r\nendstream\nendobj\n");
            let (_, o) = parse_indirect(&data, 0, &|_| None).unwrap();
            let Object::Stream(s) = o else { panic!("stream expected") };
            assert_eq!(&s.raw[..], b"HELLO", "{eol:?}");
        }
        // Spaces with no line break after them are data, not a keyword terminator.
        let data = b"7 0 obj\n<< /Length 7 >>\nstream   HELLO\nendstream\nendobj\n";
        let (_, o) = parse_indirect(data, 0, &|_| None).unwrap();
        let Object::Stream(s) = o else { panic!("stream expected") };
        assert_eq!(&s.raw[..], b"   HELLO");
    }

    #[test]
    fn indirect_length_is_resolved() {
        let data = b"7 0 obj\n<< /Length 8 0 R >>\nstream\r\nAB\r\nendstream\nendobj\n";
        let (_, o) = parse_indirect(data, 0, &|r| (r.num == 8).then_some(2)).unwrap();
        let Object::Stream(s) = o else { panic!() };
        assert_eq!(&s.raw[..], b"AB");
    }

    #[test]
    fn garbage_never_panics() {
        for input in ["<<", "[", "(", "<", "<< /A", "[1 2", ")", "]", ">>", "<<>>>", "1 0", "\0\0", "/A#", "<zz>", "((("] {
            let _ = Lexer::new(input.as_bytes(), 0).object();
        }
        let deep = "[".repeat(10_000);
        assert!(Lexer::new(deep.as_bytes(), 0).object().is_err());
    }

    #[test]
    fn an_object_nested_past_the_limit_is_refused_where_it_passes_it() {
        // Not skipped byte by byte as junk to the end of the data: the bytes after it are unread.
        for (open, width) in [("[", 1), ("<<", 2), ("<< /A [", 7)] {
            let deep = open.repeat(10_000);
            let mut lx = Lexer::new(deep.as_bytes(), 0);
            assert!(lx.object().is_err());
            assert!(lx.too_deep(), "{open}");
            assert!(lx.pos <= (MAX_DEPTH + 2) * width, "{open}: read to {}", lx.pos);
        }
        // A new object starts with the flag clear.
        let mut lx = Lexer::new(b"[[1]]", 0);
        assert!(lx.object().is_ok());
        assert!(!lx.too_deep());
    }

    /// `<< /Sh0 0 0 R /Sh1 1 0 R … >>` of `n` entries: a resource list of plot shadings.
    fn shadings(n: usize) -> String {
        format!("<< {}>>", (0..n).map(|i| format!("/Sh{i} {i} 0 R ")).collect::<String>())
    }

    fn shared_obj(s: &str, dicts: &SharedDicts) -> Object {
        Lexer::new(s.as_bytes(), 0).sharing(dicts).object().unwrap_or_else(|e| panic!("{e}"))
    }

    fn at<'a>(o: &'a Object, path: &[&[u8]]) -> &'a Dict {
        path.iter().fold(o.as_dict().expect("a dictionary"), |d, key| d.get(key).and_then(Object::as_dict).expect("a dictionary"))
    }

    #[test]
    fn a_large_nested_dictionary_is_parsed_once_for_all_its_copies() {
        let big = shadings(1000);
        assert!(big.len() >= SHARE_FROM);
        let dicts = SharedDicts::default();
        // Each page's /Resources differs (its own XObject); the /Shading list in it does not.
        let page = |n: usize| format!("<< /Type /Page /Resources << /Shading {big} /XObject << /Fm1 {n} 0 R >> >> >>");
        let pages: Vec<Object> = (1..4).map(|n| shared_obj(&page(n), &dicts)).collect();
        let shading = |o: &Object| at(o, &[b"Resources", b"Shading"]).clone();
        assert!(shading(&pages[0]).shares(&shading(&pages[1])) && shading(&pages[1]).shares(&shading(&pages[2])));
        assert!(!at(&pages[0], &[b"Resources"]).shares(at(&pages[1], &[b"Resources"])));
        // Read as a fresh parse reads it, and only the innermost large dictionary is kept.
        for (n, p) in (1..4).zip(&pages) {
            assert_eq!(*p, obj(&page(n)));
        }
        assert_eq!(dicts.count.load(Ordering::Relaxed), 1);
    }

    #[test]
    fn a_kept_dictionary_is_reused_only_for_the_same_bytes_at_the_same_depth() {
        let big = shadings(1000);
        let dicts = SharedDicts::default();
        let first = shared_obj(&format!("<< /S {big} >>"), &dicts);
        // The last entry differs: compared byte for byte, not by its start.
        let changed = big.replacen("/Sh999 999 0 R", "/Sh999 998 0 R", 1);
        let other = shared_obj(&format!("<< /S {changed} >>"), &dicts);
        assert!(!at(&other, &[b"S"]).shares(at(&first, &[b"S"])));
        assert_eq!(at(&other, &[b"S"]).get(b"Sh999"), Some(&Object::Ref(ObjRef::new(998, 0))));
        // One level deeper the same bytes are read afresh, so nesting limits apply there as before.
        let deeper = shared_obj(&format!("<< /A << /S {big} >> >>"), &dicts);
        assert!(!at(&deeper, &[b"A", b"S"]).shares(at(&first, &[b"S"])));
        assert_eq!(deeper, obj(&format!("<< /A << /S {big} >> >>")));
        // A top-level dictionary is never taken from the table.
        let top = shared_obj(&big, &dicts);
        assert!(!at(&top, &[]).shares(at(&first, &[b"S"])));
    }

    #[test]
    fn a_shared_dictionary_counts_its_nodes_against_the_budget() {
        let big = shadings(1000);
        let copies = |n: usize| format!("[{}]", format!("{big} ").repeat(n));
        let nodes = |text: &str, dicts: Option<&SharedDicts>| {
            let mut lx = Lexer::new(text.as_bytes(), 0);
            lx.shared = dicts;
            lx.object().unwrap();
            lx.nodes
        };
        let dicts = SharedDicts::default();
        assert_eq!(nodes(&copies(3), Some(&dicts)), nodes(&copies(3), None));
        // Copies past the budget fail as they do without sharing: 5,002 nodes in 10 kB each.
        let wide = format!("<< /A [{}] >>", "0 ".repeat(5000));
        let past = format!("[{}]", format!("{wide} ").repeat(MAX_NODES / 5002 + 1));
        assert!(Lexer::new(past.as_bytes(), 0).object().is_err());
        assert!(Lexer::new(past.as_bytes(), 0).sharing(&dicts).object().is_err());
        let below = format!("[{}]", format!("{wide} ").repeat(MAX_NODES / 5002 - 1));
        assert!(Lexer::new(below.as_bytes(), 0).sharing(&dicts).object().is_ok());
    }

    #[test]
    fn the_kept_dictionaries_are_bounded_and_reused_ones_stay() {
        let dicts = SharedDicts::default();
        let reused = shadings(1000);
        for _ in 0..2 {
            shared_obj(&format!("[{reused}]"), &dicts);
        }
        for i in 0..2 * SHARED_MAX {
            shared_obj(&format!("[{}]", shadings(1000 + i)), &dicts);
            assert!(dicts.count.load(Ordering::Relaxed) <= SHARED_MAX);
        }
        let entries = dicts.entries.lock().unwrap();
        assert!(entries.iter().any(|e| *e.bytes == *reused.as_bytes()), "the dictionary read twice is still kept");
        assert!(entries.iter().map(|e| weight(e.bytes.len(), e.nodes)).sum::<usize>() <= SHARED_BYTES);
        // A list of shadings holds more than its source: a parsed value for every entry.
        assert!(entries.iter().all(|e| weight(e.bytes.len(), e.nodes) >= e.bytes.len() + 1000 * std::mem::size_of::<Object>()));
    }

    /// `<< /K tag >>` padded with spaces to exactly `len` bytes: large in bytes, few nodes.
    fn padded(len: usize, tag: usize) -> String {
        let pad = len.checked_sub(format!("<< /K {tag} >>").len()).expect("room for the padding");
        format!("<< /K {tag} {}>>", " ".repeat(pad))
    }

    fn kept(dicts: &SharedDicts) -> Vec<Vec<u8>> {
        dicts.entries.lock().unwrap().iter().map(|e| e.bytes.to_vec()).collect()
    }

    #[test]
    fn a_dictionary_of_exactly_the_sharing_size_is_kept_and_one_byte_less_is_not() {
        let (at_size, below) = (padded(SHARE_FROM, 1), padded(SHARE_FROM - 1, 2));
        assert_eq!((at_size.len(), below.len()), (SHARE_FROM, SHARE_FROM - 1));
        let dicts = SharedDicts::default();
        let read = |d: &str| shared_obj(&format!("<< /S {d} >>"), &dicts);
        let (first, second) = (read(&below), read(&below));
        assert!(kept(&dicts).is_empty());
        assert!(!at(&second, &[b"S"]).shares(at(&first, &[b"S"])));
        let (first, second) = (read(&at_size), read(&at_size));
        assert_eq!(kept(&dicts), [at_size.as_bytes()]);
        assert!(at(&second, &[b"S"]).shares(at(&first, &[b"S"])));
        assert_eq!(second, obj(&format!("<< /S {at_size} >>")));
    }

    #[test]
    fn the_kept_dictionaries_stay_within_their_byte_budget() {
        // Few entries but many bytes each, so the byte budget is reached before the entry count.
        let half = SHARED_BYTES / 2 + 1;
        let (a, b, c) = (padded(half, 1), padded(half, 2), padded(half, 3));
        let dicts = SharedDicts::default();
        let read = |d: &str, dicts: &SharedDicts| shared_obj(&format!("<< /S {d} >>"), dicts);
        // Two halves don't fit together: the second replaces the first, which no copy reused.
        read(&a, &dicts);
        read(&b, &dicts);
        assert_eq!(kept(&dicts), [b.as_bytes()]);
        // A kept dictionary that a copy reused stays; the one that does not fit beside it is not kept.
        let again = read(&b, &dicts);
        read(&c, &dicts);
        assert_eq!(kept(&dicts), [b.as_bytes()]);
        assert_eq!(again, obj(&format!("<< /S {b} >>")));
        // A dictionary that holds exactly the budget, its bytes and its parsed nodes, is kept; one
        // byte more never is.
        let nodes = {
            let probe = SharedDicts::default();
            read(&padded(SHARE_FROM, 6), &probe);
            probe.entries.lock().unwrap()[0].nodes
        };
        let size = SHARED_BYTES - weight(0, nodes);
        let fresh = SharedDicts::default();
        read(&padded(size + 1, 4), &fresh);
        assert!(kept(&fresh).is_empty());
        let whole = padded(size, 5);
        read(&whole, &fresh);
        assert_eq!(kept(&fresh), [whole.as_bytes()]);
    }

    #[test]
    fn a_dictionary_that_cannot_fit_beside_the_reused_ones_evicts_nothing() {
        let half = SHARED_BYTES / 2 + 1;
        let (reused, unused, newcomer) = (padded(half, 1), padded(SHARE_FROM, 2), padded(half, 3));
        let dicts = SharedDicts::default();
        let read = |d: &str| shared_obj(&format!("<< /S {d} >>"), &dicts);
        read(&reused);
        read(&reused);
        read(&unused);
        assert_eq!(kept(&dicts), [reused.as_bytes(), unused.as_bytes()]);
        // Evicting the unused one would not make room beside the reused one: both stay, and the
        // count still says how many are kept.
        read(&newcomer);
        assert_eq!(kept(&dicts), [reused.as_bytes(), unused.as_bytes()]);
        assert_eq!(dicts.count.load(Ordering::Relaxed), 2);
    }

    #[test]
    fn a_repeated_key_reads_through_a_kept_dictionary_as_it_reads_afresh() {
        // The same name twice in one large dictionary: the copy taken from the table keeps
        // whichever entry a fresh parse keeps.
        let text = format!("<< /S {} >>", shadings(1000).replacen(">>", "/Sh5 777 0 R >>", 1));
        let dicts = SharedDicts::default();
        let (first, second) = (shared_obj(&text, &dicts), shared_obj(&text, &dicts));
        assert!(at(&second, &[b"S"]).shares(at(&first, &[b"S"])));
        let fresh = obj(&text);
        assert_eq!(at(&second, &[b"S"]).get(b"Sh5"), at(&fresh, &[b"S"]).get(b"Sh5"));
        assert_eq!(at(&second, &[b"S"]).len(), at(&fresh, &[b"S"]).len());
        assert_eq!(second, fresh);
    }

    #[test]
    fn a_damaged_large_dictionary_reads_through_sharing_as_it_reads_without() {
        let big = shadings(1000);
        let damaged = [
            big.replacen("/Sh500 500 0 R", "/Sh500 500 0 R ) ]", 1),       // stray tokens among the entries
            big.replacen(">>", "/Last >>", 1),                             // a key without a value
            big.replacen("/Sh500 500 0 R", "(key) 500 /Sh500 500 0 R", 1), // a string where a key belongs
            big.replacen(">>", "", 1),                                     // no end of its own
        ];
        for (n, d) in damaged.iter().enumerate() {
            for text in [format!("<< /S {d} >>"), format!("[{d}]"), format!("[{d}")] {
                let fresh = Lexer::new(text.as_bytes(), 0).object().ok();
                let dicts = SharedDicts::default();
                // The second read can take what the first one kept; both read as a fresh parse.
                for read in 0..2 {
                    assert_eq!(Lexer::new(text.as_bytes(), 0).sharing(&dicts).object().ok(), fresh, "case {n}, read {read}: {}", &text[..40]);
                }
                // Whatever was kept reads, from its own bytes, as the dictionary kept for them.
                for e in dicts.entries.lock().unwrap().iter() {
                    let alone = obj(&format!("<< /S {} >>", String::from_utf8_lossy(&e.bytes)));
                    assert_eq!(at(&alone, &[b"S"]), &e.dict, "case {n}");
                }
            }
        }
        // A copy cut short by the end of the data is not taken for the kept dictionary.
        let dicts = SharedDicts::default();
        shared_obj(&format!("<< /S {big} >>"), &dicts);
        let cut = format!("<< /S {}", &big[..big.len() - 1]);
        assert!(Lexer::new(cut.as_bytes(), 0).object().is_err());
        assert!(Lexer::new(cut.as_bytes(), 0).sharing(&dicts).object().is_err());
    }

    #[test]
    fn one_object_has_a_node_budget() {
        fn capped(data: &[u8], max: usize) -> Lexer<'_> {
            let mut lx = Lexer::new(data, 0);
            if max != MAX_NODES {
                lx.max_nodes = max;
            }
            lx
        }

        assert_eq!(MAX_NODES, 1 << 22);
        // Exercise every budget path with small inputs in the gate; nightly also keeps the real cap.
        // wasm32 has no divisor and always runs the gate's part.
        #[cfg(not(target_arch = "wasm32"))]
        let full = craft_testkit::hostile::divisor() == 1;
        #[cfg(target_arch = "wasm32")]
        let full = false;
        let caps = [1000].into_iter().chain(full.then_some(MAX_NODES));
        for max in caps {
            // A wide array (from a tiny compressed object stream) must not grow without bound.
            let wide = |n: usize| format!("[{}]", "0 ".repeat(n));
            let at_cap = capped(wide(max - 1).as_bytes(), max).object();
            assert!(matches!(at_cap, Ok(Object::Array(ref items)) if items.len() == max - 1));
            assert!(capped(wide(max).as_bytes(), max).object().is_err());
            // The same inside a dictionary value and a nested array.
            assert!(capped(format!("<< /A {} >>", wide(max)).as_bytes(), max).object().is_err());
            assert!(capped(format!("[[{}] ]", "0 ".repeat(max)).as_bytes(), max).object().is_err());
            // The budget is per top-level object: a lexer reused for many operands keeps working.
            let two = wide(max - 1).repeat(2);
            let mut lx = capped(two.as_bytes(), max);
            assert!(lx.object().is_ok() && lx.object().is_ok());
        }
    }

    /// A plain real is read without a cleaned copy of its token; the forms that need one read
    /// as they did (#5873).
    #[test]
    fn reals_read_the_same_with_and_without_a_doubled_sign() {
        for (token, want) in [("1.5", 1.5), ("-375.993", -375.993), ("+2.25", 2.25), ("--5.5", -5.5), ("1.2.3", 1.2), ("-.5", -0.5), ("0.0", 0.0)] {
            assert_eq!(Lexer::new(token.as_bytes(), 0).object().unwrap(), Object::Real(want), "{token}");
        }
    }
}
