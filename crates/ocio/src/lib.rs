//! Custom OpenColorIO configuration files (`.ocio`) from EffectCraft, read from the
//! published configuration format (a YAML document) and the OpenColorIO v2 documentation of its
//! transforms, not from OpenColorIO's source.
//!
//! Supported subset:
//!
//! * `search_path` (a string with `:`-separated entries or a list), resolved against the
//!   config's folder, for `FileTransform` sources;
//! * `roles` (any role name can stand for its colour space);
//! * `colorspaces` (scene-referred) and `display_colorspaces` (display-referred): `name`,
//!   `aliases`, `isdata`, and the transforms to / from their reference space —
//!   `to_reference` / `from_reference` (OCIO v1), `to_scene_reference` / `from_scene_reference`
//!   and `to_display_reference` / `from_display_reference` (v2); a space with only one direction
//!   is inverted for the other;
//! * the two reference spaces of v2: a conversion between a scene-referred and a
//!   display-referred space goes through the default view transform (`default_view_transform`,
//!   else the first scene-referred one in `view_transforms`), as OCIO documents;
//! * `displays`: display → views, either `!<View> {name, colorspace, looks}` or
//!   `!<View> {name, view_transform, display_colorspace, looks}` (`<USE_DISPLAY_NAME>` too);
//! * `looks` (`name`, `process_space`, `transform`, `inverse_transform`) and look strings
//!   (`+A, -B`, `A | B` = the first one the config has);
//! * transforms: `MatrixTransform` (`matrix` 4×4 row-major, `offset`), `FileTransform` (the LUT,
//!   CDL and matrix files supplied by the host; `interpolation`, `ccc_id`),
//!   `ExponentTransform` (`value`), `ExponentWithLinearTransform` (`gamma`, `offset`, `style:
//!   mirror`; the power curve with a linear toe that the Academy CLF specification calls
//!   "moncurve"), `LogTransform` (`base`), `LogAffineTransform` (`base`, `log_side_slope`,
//!   `log_side_offset`, `lin_side_slope`, `lin_side_offset`, also accepted in camel case), `CDLTransform` (`slope`, `offset`,
//!   `power`, `sat`, `style`, unclamped by default in v2), `RangeTransform` (`min_in_value` with
//!   `min_out_value`, `max_in_value` with `max_out_value`, or both pairs; a single pair must have
//!   equal values, two pairs increasing inputs and nondecreasing outputs; clamping unless `style: noClamp`), `AllocationTransform`
//!   (`allocation: uniform | lg2`, `vars`), `ColorSpaceTransform` (`src`, `dst`, `data_bypass`),
//!   `LookTransform` (`src`, `dst`, `looks`), `DisplayViewTransform` (`src`, `display`, `view`,
//!   `looks_bypass`, `data_bypass`), `BuiltinTransform` (the styles [`builtin`] lists) and
//!   `GroupTransform` (`children`), each with `direction: inverse`.
//!
//! Other transforms (`GradingPrimaryTransform`, `GradingToneTransform`, the ACES output
//! transforms…) pass colours through; [`Config::unsupported`] lists them for a config and
//! [`Xf::unsupported_list`] for one conversion, and callers should report or reject these steps.
//! `unsupported_list` checks the forward direction (`apply(c, false)`); a caller that applies a
//! conversion in reverse (`apply(c, true)`) checks it with
//! [`Xf::unsupported_list_in`]`(true)`, which also names the inverses that don't exist.
//!
//! The YAML reader covers what configs use: block mappings and sequences, flow `{}` / `[]`
//! collections (also spanning lines), `!<Tag>` tags, quoted scalars, `|` / `>` block scalars
//! and comments. Nesting deeper than [`MAX_YAML_DEPTH`] is cut off, and a conversion stops
//! resolving named transforms [`MAX_NAMED_DEPTH`] levels down or past [`MAX_OPS`] steps
//! (a config that refers to itself in a loop), so a hostile config can't exhaust the stack.

use std::path::Path;
use std::sync::Arc;

mod cdl;
pub mod space;
pub use cdl::{Cdl, parse_cdl_xml};
use space::{ACES_CG, ACES2065_1, D65, P3, REC709, REC2020, Space, Tf, matrix, sp};

/// The host controls access to files named by a configuration, including its
/// search paths, cache and decoding limits. A missing file is reported in
/// [`Xf::unsupported_list`] and [`Config::unsupported`].
pub trait FileTransform: Clone + std::fmt::Debug {
    fn load(src: &str, dir: &Path, search: &[String]) -> Option<Arc<Self>>;
    fn apply(&self, rgb: [f32; 3], interpolation: u32, inverse: bool, ccc_id: &str) -> [f32; 3];

    /// Like [`load`](Self::load), but says why a file was not loaded. Only
    /// [`FileLoad::Missing`] lets a look alternative (`A | B`) fall back to the next one; a
    /// refusal is reported and the alternative is kept. The default calls `load` and treats
    /// `None` as a refusal.
    fn load_file(src: &str, dir: &Path, search: &[String]) -> FileLoad<Self> {
        match Self::load(src, dir, search) {
            Some(xf) => FileLoad::Loaded(xf),
            None => FileLoad::Refused(String::new()),
        }
    }
}

/// What [`FileTransform::load_file`] found for a file a configuration names.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub enum FileLoad<F> {
    Loaded(Arc<F>),
    /// The file is not there: a look alternative that needs it falls back to the next one.
    Missing,
    /// The host did not load the file (its policy, a decoding error, a limit…), with the reason
    /// if it has one: reported, never a reason to fall back.
    Refused(String),
}

/// Use for self-contained configs. External file steps are reported as not loaded.
#[derive(Debug, Clone)]
pub enum NoFiles {}

impl FileTransform for NoFiles {
    fn load(_: &str, _: &Path, _: &[String]) -> Option<Arc<Self>> {
        None
    }
    fn apply(&self, _: [f32; 3], _: u32, _: bool, _: &str) -> [f32; 3] {
        match *self {}
    }
}

/// Deepest YAML nesting read (configs use about ten levels).
pub const MAX_YAML_DEPTH: usize = 64;
/// Deepest chain of named transforms (a ColorSpaceTransform naming a space whose transform
/// names another…) one conversion resolves.
pub const MAX_NAMED_DEPTH: usize = 16;
/// Most steps one conversion has.
pub const MAX_OPS: usize = 4096;

// ---------------------------------------------------------------- YAML subset

/// A parsed YAML node.
#[derive(Clone, Debug, PartialEq)]
pub enum Yaml {
    Str(String),
    Seq(Vec<Yaml>),
    Map(Vec<(String, Yaml)>),
    /// A `!<Tag>` node.
    Tagged(String, Box<Yaml>),
    Null,
}

impl Yaml {
    pub fn get(&self, k: &str) -> Option<&Yaml> {
        match self {
            Yaml::Map(m) => m.iter().find(|(key, _)| key == k).map(|(_, v)| v),
            Yaml::Tagged(_, v) => v.get(k),
            _ => None,
        }
    }
    pub fn str(&self) -> Option<&str> {
        match self {
            Yaml::Str(s) => Some(s),
            Yaml::Tagged(_, v) => v.str(),
            _ => None,
        }
    }
    pub fn seq(&self) -> &[Yaml] {
        match self {
            Yaml::Seq(v) => v,
            Yaml::Tagged(_, v) => v.seq(),
            _ => &[],
        }
    }
    pub fn tag(&self) -> Option<&str> {
        match self {
            Yaml::Tagged(t, _) => Some(t),
            _ => None,
        }
    }
    pub fn f(&self) -> Option<f64> {
        self.str()?.trim().parse().ok()
    }
    pub fn nums(&self) -> Vec<f64> {
        match self {
            Yaml::Seq(v) => v.iter().filter_map(Yaml::f).collect(),
            Yaml::Str(_) => self.f().into_iter().collect(),
            Yaml::Tagged(_, v) => v.nums(),
            _ => vec![],
        }
    }
    /// A string value of key `k` (`""` when missing).
    pub fn text(&self, k: &str) -> &str {
        self.get(k).and_then(Yaml::str).unwrap_or("")
    }
    /// A boolean value of key `k` (`true` / `false`), `default` when missing.
    pub fn flag(&self, k: &str, default: bool) -> bool {
        match self.text(k).trim().to_ascii_lowercase().as_str() {
            "true" | "yes" => true,
            "false" | "no" => false,
            _ => default,
        }
    }
}

// An apostrophe within a plain scalar (Camera's Log) does not open a quoted value.
fn quote_start(bytes: &[u8], i: usize) -> bool {
    i == 0 || bytes[i - 1].is_ascii_whitespace() || matches!(bytes[i - 1], b'[' | b'{' | b',' | b':')
}

fn yaml_escape(c: char) -> Option<char> {
    Some(match c {
        '0' => '\0',
        'a' => '\x07',
        'b' => '\x08',
        't' | '\t' => '\t',
        'n' => '\n',
        'v' => '\x0b',
        'f' => '\x0c',
        'r' => '\r',
        'e' => '\x1b',
        ' ' | '"' | '/' | '\\' => c,
        'N' => '\u{85}',
        '_' => '\u{a0}',
        'L' => '\u{2028}',
        'P' => '\u{2029}',
        _ => return None,
    })
}

fn unquote(s: &str) -> String {
    let t = s.trim();
    if t.len() >= 2 {
        if t.starts_with('\'') && t.ends_with('\'') {
            return t[1..t.len() - 1].replace("''", "'");
        }
        if t.starts_with('"') && t.ends_with('"') {
            let mut chars = t[1..t.len() - 1].chars().peekable();
            let mut out = String::new();
            while let Some(c) = chars.next() {
                if c == '\\'
                    && let Some(&esc @ ('x' | 'u' | 'U')) = chars.peek()
                {
                    let mut probe = chars.clone();
                    probe.next();
                    let digits = match esc {
                        'x' => 2,
                        'u' => 4,
                        _ => 8,
                    };
                    let code = (0..digits).try_fold(0u32, |v, _| Some((v << 4) | probe.next()?.to_digit(16)?));
                    if let Some(ch) = code.and_then(char::from_u32) {
                        out.push(ch);
                        chars = probe;
                    } else {
                        out.push(c);
                    }
                } else if c == '\\'
                    && let Some(next) = chars.peek().copied().and_then(yaml_escape)
                {
                    out.push(next);
                    chars.next();
                } else {
                    out.push(c);
                }
            }
            return out;
        }
    }
    t.to_string()
}

/// Split `key: value` at the first `:` followed by a space or the end (outside quotes/brackets).
fn split_key(s: &str) -> Option<(String, &str)> {
    let b = s.as_bytes();
    let mut escaped = false;
    let (mut sq, mut dq, mut depth) = (false, false, 0i32);
    for (i, &c) in b.iter().enumerate() {
        if escaped {
            escaped = false;
            continue;
        }
        match c {
            b'\\' if dq => escaped = true,
            b'\'' if sq && b.get(i + 1) == Some(&b'\'') => escaped = true,
            b'\'' if !dq && (sq || quote_start(b, i)) => sq = !sq,
            b'"' if !sq => dq = !dq,
            b'{' | b'[' if !sq && !dq => depth += 1,
            b'}' | b']' if !sq && !dq => depth -= 1,
            b':' if !sq && !dq && depth == 0 && (i + 1 == b.len() || b[i + 1] == b' ' || b[i + 1] == b'\t') => {
                let k = s[..i].trim();
                if k.is_empty() || k.starts_with('!') || k.starts_with('{') || k.starts_with('[') {
                    return None;
                }
                return Some((unquote(k), s[i + 1..].trim()));
            }
            _ => {}
        }
    }
    None
}

/// Bracket balance of a flow fragment (outside quotes), kept as lines are appended so each
/// character is looked at once however many lines a collection spans.
#[derive(Default)]
struct Balance {
    sq: bool,
    dq: bool,
    d: i32,
    escaped_break: bool,
}

impl Balance {
    /// Remove trailing comments with the same quote state used to count brackets.
    fn content<'a>(&mut self, s: &'a str) -> &'a str {
        let mut escaped = false;
        for (i, c) in s.char_indices() {
            if escaped {
                escaped = false;
                continue;
            }
            match c {
                '\\' if self.dq => escaped = true,
                '\'' if self.sq && s.as_bytes().get(i + 1) == Some(&b'\'') => escaped = true,
                '\'' if !self.dq && (self.sq || quote_start(s.as_bytes(), i)) => self.sq = !self.sq,
                '#' if !self.sq && !self.dq && (i == 0 || s.as_bytes()[i - 1].is_ascii_whitespace()) => return &s[..i],
                '"' if !self.sq => self.dq = !self.dq,
                '{' | '[' if !self.sq && !self.dq => self.d = self.d.saturating_add(1),
                '}' | ']' if !self.sq && !self.dq => self.d = self.d.saturating_sub(1),
                _ => {}
            }
        }
        s
    }

    fn feed(&mut self, s: &str) -> i32 {
        self.content(s);
        self.escaped_break = self.dq && s.bytes().rev().take_while(|&b| b == b'\\').count() % 2 == 1;
        self.d
    }
}

struct Flow<'a> {
    s: &'a [u8],
    i: usize,
    depth: usize,
    invalid: bool,
}

impl Flow<'_> {
    fn ws(&mut self) {
        while self.i < self.s.len() && (self.s[self.i] as char).is_whitespace() {
            self.i += 1;
        }
    }
    fn peek(&self) -> Option<u8> {
        self.s.get(self.i).copied()
    }
    /// A nested value (cut off past [`MAX_YAML_DEPTH`]: the rest of the text is skipped).
    fn nested(&mut self) -> Yaml {
        if self.depth >= MAX_YAML_DEPTH {
            self.invalid = true;
            self.i = self.s.len();
            return Yaml::Null;
        }
        self.depth += 1;
        let v = self.value();
        self.depth -= 1;
        v
    }
    // A trailing comma is allowed, but a separator between entries is mandatory.
    fn next_entry(&mut self, close: u8, first: bool) -> bool {
        self.ws();
        if !first && self.peek() == Some(b',') {
            self.i += 1;
            self.ws();
        } else if !first && self.peek() != Some(close) {
            self.invalid = true;
            return false;
        }
        match self.peek() {
            Some(c) if c == close => {
                self.i += 1;
                false
            }
            None | Some(b',' | b']' | b'}') => {
                self.invalid = true;
                false
            }
            _ => true,
        }
    }

    fn value(&mut self) -> Yaml {
        self.ws();
        match self.peek() {
            Some(b'{') => {
                self.i += 1;
                let mut m = vec![];
                while self.next_entry(b'}', m.is_empty()) {
                    let k = self.scalar(true);
                    self.ws();
                    if k.is_empty() || self.peek() != Some(b':') {
                        self.invalid = true;
                        break;
                    }
                    self.i += 1;
                    m.push((unquote(&k), self.nested()));
                }
                self.invalid |= duplicate_keys(&m);
                Yaml::Map(m)
            }
            Some(b'[') => {
                self.i += 1;
                let mut v = vec![];
                while self.next_entry(b']', v.is_empty()) {
                    v.push(self.nested());
                }
                Yaml::Seq(v)
            }
            Some(b'!') => {
                let start = self.i;
                while self.i < self.s.len() && !(self.s[self.i] as char).is_whitespace() && self.s[self.i] != b'{' && self.s[self.i] != b'[' {
                    self.i += 1;
                }
                let tag = tag_name(std::str::from_utf8(&self.s[start..self.i]).unwrap_or(""));
                self.ws();
                let inner = match self.peek() {
                    Some(b'{') | Some(b'[') => self.nested(),
                    _ => Yaml::Null,
                };
                Yaml::Tagged(tag, Box::new(inner))
            }
            _ => {
                let s = self.scalar(false);
                if s.is_empty() { Yaml::Null } else { Yaml::Str(unquote(&s)) }
            }
        }
    }
    /// A plain or quoted scalar, ending at `,` `}` `]` (and `:` + space for keys).
    fn scalar(&mut self, key: bool) -> String {
        self.ws();
        let start = self.i;
        if let Some(q @ (b'"' | b'\'')) = self.peek() {
            self.i += 1;
            while let Some(c) = self.peek() {
                self.i += 1;
                if (q == b'"' && c == b'\\') || (q == b'\'' && c == q && self.peek() == Some(q)) {
                    self.i = (self.i + 1).min(self.s.len());
                } else if c == q {
                    break;
                }
            }
            return String::from_utf8_lossy(&self.s[start..self.i]).into_owned();
        }
        while self.i < self.s.len() {
            let c = self.s[self.i];
            if c == b',' || c == b'}' || c == b']' {
                break;
            }
            if key && c == b':' {
                break;
            }
            self.i += 1;
        }
        String::from_utf8_lossy(&self.s[start..self.i]).trim().to_string()
    }
}

fn tag_name(t: &str) -> String {
    t.trim().trim_start_matches('!').trim_start_matches('<').trim_end_matches('>').to_string()
}

fn block_marker(s: &str) -> bool {
    matches!(s, "|" | "|-" | "|+" | ">" | ">-" | ">+")
}

fn flow_value(s: &str) -> bool {
    s.starts_with(['{', '[']) || (s.starts_with('!') && s.contains(['{', '[']))
}

// Read before stripping comments. An indented '#' or '%' is part of the text.
fn block_text(lines: &mut std::iter::Peekable<std::str::Lines<'_>>, parent: usize, marker: &str, ends_in_break: bool) -> String {
    let mut out = String::new();
    let mut base = None;
    let mut blanks = 0;
    let mut previous_plain = false;
    while let Some(&raw) = lines.peek() {
        if raw.trim().is_empty() {
            blanks += 1;
            lines.next();
            continue;
        }
        let indent = raw.len() - raw.trim_start_matches(' ').len();
        if indent <= parent || indent < *base.get_or_insert(indent) {
            break;
        }
        lines.next();
        let line = &raw[base.unwrap_or(indent)..];
        let plain = !line.starts_with([' ', '\t']);
        if marker.starts_with('>') && previous_plain && plain {
            if blanks == 0 {
                out.push(' ');
            }
        } else if !out.is_empty() {
            out.push('\n');
        }
        out.extend(std::iter::repeat_n('\n', blanks));
        blanks = 0;
        out.push_str(line);
        previous_plain = plain;
    }
    // str::lines strips the terminator. At EOF only keep a break that was actually there.
    if !marker.ends_with('-') && !out.is_empty() && (lines.peek().is_some() || ends_in_break || blanks > 0) {
        out.push('\n');
    }
    if marker.ends_with('+') {
        out.extend(std::iter::repeat_n('\n', blanks));
    }
    out
}

struct Lines {
    invalid: std::cell::Cell<bool>,
    /// (indent, content without comment), retaining blank lines in quoted flow scalars.
    v: Vec<(usize, String)>,
}

impl Lines {
    fn new(text: &str) -> Lines {
        let mut v = Vec::new();
        let (mut started, mut ended, mut invalid) = (false, false, false);
        let mut lines = text.lines().peekable();
        let mut balance = Balance::default();
        while let Some(raw) = lines.next() {
            let continuation = balance.d > 0;
            if !continuation {
                balance = Balance::default();
            }
            let line = balance.content(raw).trim_end();
            if line.is_empty() {
                if continuation && (balance.sq || balance.dq) {
                    v.push((0, String::new()));
                }
                continue;
            }
            if !continuation && line.trim_start().starts_with('%') {
                continue;
            }
            if ended || (line == "---" && (started || !v.is_empty())) {
                invalid = true;
                break;
            }
            match line {
                "---" => started = true,
                "..." => ended = true,
                _ => {
                    let c = line.trim_start();
                    let indent = line.len() - c.len();
                    v.push((indent, c.to_string()));
                    if !continuation && (balance.d > 0 || c.ends_with(['|', '>', '-', '+'])) {
                        let entry = c.strip_prefix("- ").map(str::trim_start).unwrap_or(c);
                        let (parent, marker) = split_key(entry).map_or((indent, entry), |(_, value)| (line.len() - entry.len(), value));
                        // A bracket inside a plain scalar belongs to the scalar.
                        if !flow_value(marker) {
                            balance = Balance::default();
                        }
                        if block_marker(marker) {
                            v.push((parent + 1, block_text(&mut lines, parent, marker, text.ends_with('\n'))));
                        }
                    }
                }
            }
        }
        Lines { v, invalid: std::cell::Cell::new(invalid) }
    }

    /// The value of a `key:` / `- ` remainder `rest` whose children are indented more than
    /// `indent` (from line `*i`), `depth` levels down.
    fn value(&self, rest: &str, indent: usize, i: &mut usize, depth: usize) -> Yaml {
        let rest = rest.trim();
        if rest.is_empty() {
            return match self.v.get(*i) {
                // A sequence may sit at the key's own indent.
                Some((ind, c)) if *ind > indent || (*ind == indent && (c == "-" || c.starts_with("- "))) => self.block(*ind, i, depth + 1),
                _ => Yaml::Null,
            };
        }
        if block_marker(rest) {
            if let Some((ind, text)) = self.v.get(*i)
                && *ind > indent
            {
                *i += 1;
                return Yaml::Str(text.clone());
            }
            return Yaml::Str(String::new());
        }
        if rest.starts_with('!') && !rest.contains('{') && !rest.contains('[') {
            let tag = tag_name(rest);
            let inner = match self.v.get(*i) {
                Some((ind, _)) if *ind > indent => self.block(*ind, i, depth + 1),
                _ => Yaml::Null,
            };
            return Yaml::Tagged(tag, Box::new(inner));
        }
        if flow_value(rest) {
            // Flow collections may continue on the next lines.
            let mut text = rest.to_string();
            let mut bal = Balance::default();
            let mut open = bal.feed(&text);
            while open > 0
                && let Some((_, next)) = self.v.get(*i)
            {
                // A single break folds to a space (or nothing after a backslash).
                // Each extra blank line contributes one newline instead.
                if bal.escaped_break {
                    text.pop();
                } else if !next.is_empty() && !text.ends_with('\n') {
                    text.push(' ');
                }
                if next.is_empty() {
                    text.push('\n');
                }
                text.push_str(next);
                open = bal.feed(next);
                *i += 1;
            }
            let mut flow = Flow { s: text.as_bytes(), i: 0, depth, invalid: false };
            let value = flow.value();
            flow.ws();
            if flow.invalid || flow.i != text.len() || open != 0 {
                self.invalid.set(true);
            }
            return value;
        }
        Yaml::Str(unquote(rest))
    }

    /// A block node whose lines start at `indent`, `depth` levels down (cut off past
    /// [`MAX_YAML_DEPTH`]: the rest of the document is skipped).
    fn block(&self, indent: usize, i: &mut usize, depth: usize) -> Yaml {
        if depth >= MAX_YAML_DEPTH {
            self.invalid.set(true);
            *i = self.v.len();
            return Yaml::Null;
        }
        let Some((_, first)) = self.v.get(*i) else { return Yaml::Null };
        if first == "-" || first.starts_with("- ") {
            let mut items = vec![];
            while let Some((ind, c)) = self.v.get(*i) {
                if *ind != indent || !(c == "-" || c.starts_with("- ")) {
                    break;
                }
                *i += 1;
                let rest = c[1..].trim_start().to_string();
                // `- key: value` opens a mapping whose keys are indented to the key.
                if split_key(&rest).is_some() && !rest.starts_with('{') && !rest.starts_with('!') {
                    let inner = indent + 1 + (c.len() - 1 - c[1..].trim_start().len());
                    items.push(self.map_from(Some(rest), inner.max(indent + 2), i, depth + 1));
                } else if rest.is_empty() && self.v.get(*i).is_none_or(|(next, _)| *next <= indent) {
                    items.push(Yaml::Null);
                } else {
                    items.push(self.value(&rest, indent, i, depth));
                }
            }
            return Yaml::Seq(items);
        }
        if split_key(first).is_some() {
            return self.map_from(None, indent, i, depth);
        }
        *i += 1;
        self.value(first, indent, i, depth)
    }

    /// A block mapping at `indent`; `first` is an entry already taken from a `- ` line.
    fn map_from(&self, first: Option<String>, indent: usize, i: &mut usize, depth: usize) -> Yaml {
        let mut m = vec![];
        if let Some(f) = first
            && let Some((k, rest)) = split_key(&f)
        {
            let v = self.value(rest, indent, i, depth);
            m.push((k, v));
        }
        while let Some((ind, c)) = self.v.get(*i) {
            if *ind != indent {
                if *ind < indent {
                    break;
                }
                // Never accept a partial mapping after dropping a misplaced transform.
                self.invalid.set(true);
                break;
            }
            let Some((k, rest)) = split_key(c) else { break };
            *i += 1;
            let v = self.value(rest, indent, i, depth);
            m.push((k, v));
        }
        if duplicate_keys(&m) {
            self.invalid.set(true);
        }
        Yaml::Map(m)
    }
}

// Both mapping readers have decoded the keys by this point.
fn duplicate_keys(entries: &[(String, Yaml)]) -> bool {
    let mut seen = std::collections::HashSet::new();
    entries.iter().any(|(key, _)| !seen.insert(key))
}

/// Parse a YAML document (the subset described in the module docs).
pub fn parse_yaml(text: &str) -> Yaml {
    document(text).0
}

fn document(text: &str) -> (Yaml, bool) {
    let l = Lines::new(text);
    let mut i = 0;
    let indent = l.v.first().map_or(0, |(ind, _)| *ind);
    let root = l.block(indent, &mut i, 0);
    (root, !l.invalid.get() && i == l.v.len())
}

// ---------------------------------------------------------------- transforms

/// A colour transform of a config. As in OCIO, the forward direction of ExponentTransform,
/// ExponentWithLinearTransform and [`Xf::Curve`] decodes (encoded → linear).
#[derive(Clone, Debug)]
pub enum Xf<F: FileTransform = NoFiles> {
    /// 4×4 row-major matrix (RGB of the first three rows/columns) plus offset.
    Matrix {
        m: [f64; 16],
        offset: [f64; 4],
    },
    File {
        src: String,
        xf: Option<Arc<F>>,
        interp: u32,
        ccc: String,
    },
    Exponent([f64; 3]),
    /// ExponentWithLinearTransform ([`moncurve`]); `mirror` = `style: mirror` (else negative
    /// values continue the linear segment).
    ExponentLinear {
        gamma: [f64; 3],
        offset: [f64; 3],
        mirror: bool,
    },
    Log {
        base: f64,
    },
    LogAffine {
        base: f64,
        log_slope: [f64; 3],
        log_offset: [f64; 3],
        lin_slope: [f64; 3],
        lin_offset: [f64; 3],
    },
    Cdl {
        cdl: Cdl,
        clamp: bool,
    },
    Range(RangeXf),
    /// A transfer function of the built-in configuration (BuiltinTransform), forward = decode.
    Curve(Tf),
    Group(Vec<Xf<F>>),
    Inverse(Box<Xf<F>>),
    /// A transform that names other parts of the config, replaced by their transforms when a
    /// conversion is built ([`Config::path`]).
    Named(Box<Named>),
    /// The host declined this file. Keep the outcome distinct from an absent file
    /// until look selection is complete, independent of how the message is worded.
    RefusedFile {
        src: String,
        reason: String,
    },
    /// An unsupported transform (by tag): identity.
    Unsupported(String),
}

/// A transform naming parts of the config (see [`Xf::Named`]).
#[derive(Clone, Debug)]
pub enum Named {
    /// ColorSpaceTransform: `src` → `dst`.
    Space { src: String, dst: String, data_bypass: bool },
    /// LookTransform: `src` → the looks → `dst`.
    Look { src: String, dst: String, looks: String },
    /// DisplayViewTransform: `src` through a display's view.
    DisplayView { src: String, display: String, view: String, looks_bypass: bool, data_bypass: bool },
}

/// RangeTransform: each bound pair is optional (`min_in` with `min_out`, `max_in` with
/// `max_out`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RangeXf {
    pub min_in: Option<f64>,
    pub max_in: Option<f64>,
    pub min_out: Option<f64>,
    pub max_out: Option<f64>,
    /// Clamp to the output range (`style: Clamp`, the default).
    pub clamp: bool,
}

impl RangeXf {
    /// Whether a config may state these bounds: each one with its input / output partner, at
    /// least one pair, the same value on both sides when there is only one pair, and an input
    /// range that is not empty when there are both.
    fn has_valid_bounds(&self) -> bool {
        match (self.min_in.zip(self.min_out), self.max_in.zip(self.max_out)) {
            (Some((a0, b0)), Some((a1, b1))) => {
                let (input, output) = (a1 - a0, b1 - b0);
                input.is_finite() && input > 1e-12 && output.is_finite() && output >= 0.0
            }
            (Some((a, b)), None) => a == b && self.max_in.is_none() && self.max_out.is_none(),
            (None, Some((a, b))) => a == b && self.min_in.is_none() && self.min_out.is_none(),
            (None, None) => false,
        }
    }

    /// Whether the inverse is defined: false for both pairs with equal output values (a constant
    /// mapping), whose inverse would have to divide by the empty output range.
    fn invertible(&self) -> bool {
        match (self.min_in, self.max_in, self.min_out, self.max_out) {
            (Some(_), Some(_), Some(b0), Some(b1)) => (b1 - b0).abs() > 1e-12,
            _ => true,
        }
    }

    /// (scale, offset, low, high) of the forward (or inverse) range: `v · scale + offset`
    /// clamped to `low..=high` (±∞ = unbounded). Both pairs map the input range onto the
    /// output range; one pair only shifts (and clamps on that side).
    pub fn parts(&self, inverse: bool) -> (f64, f64, f64, f64) {
        let (lo_in, hi_in, lo_out, hi_out) =
            if inverse { (self.min_out, self.max_out, self.min_in, self.max_in) } else { (self.min_in, self.max_in, self.min_out, self.max_out) };
        let lo = lo_in.and(lo_out);
        let hi = hi_in.and(hi_out);
        let (k, off) = match (lo_in, hi_in, lo_out, hi_out) {
            (Some(a0), Some(a1), Some(b0), Some(b1)) if (a1 - a0).abs() > 1e-12 => {
                let k = (b1 - b0) / (a1 - a0);
                (k, b0 - a0 * k)
            }
            (Some(a0), _, Some(b0), _) => (1.0, b0 - a0),
            (_, Some(a1), _, Some(b1)) => (1.0, b1 - a1),
            _ => (1.0, 0.0),
        };
        let bound = |v: Option<f64>, unbounded: f64| v.filter(|_| self.clamp).filter(|v| v.is_finite()).unwrap_or(unbounded);
        (k, off, bound(lo, f64::NEG_INFINITY), bound(hi, f64::INFINITY))
    }

    /// The lower endpoint (input, output) of the forward (or inverse) remap when both pairs set
    /// its scale, under the same condition as [`Self::parts`].
    fn remap_origin(&self, inverse: bool) -> Option<(f64, f64)> {
        let (input, output) = (self.min_in.zip(self.max_in)?, self.min_out.zip(self.max_out)?);
        let ((a0, a1), (b0, _)) = if inverse { (output, input) } else { (input, output) };
        ((a1 - a0).abs() > 1e-12).then_some((a0, b0))
    }

    fn apply(&self, c: [f64; 3], inverse: bool) -> [f64; 3] {
        let (k, off, lo, hi) = self.parts(inverse);
        let origin = self.remap_origin(inverse);
        // Comparisons, not `clamp`: never panics on a reversed range and keeps NaN.
        c.map(|v| {
            let v = match origin {
                // Measured from the endpoint, a narrow range far from zero keeps the digits that
                // `off` rounds away. A value nearer to zero than to the endpoint would lose its
                // own digits that way, so it keeps the affine form, as do NaN and infinities.
                Some((a0, b0)) if (v - a0).abs() < v.abs() => (v - a0) * k + b0,
                _ => v * k + off,
            };
            if v < lo {
                lo
            } else if v > hi {
                hi
            } else {
                v
            }
        })
    }
}

/// A missing parameter takes the default. Reject a partial vector instead of shifting channels.
fn checked_vec3_of(y: Option<&Yaml>, d: f64) -> Option<[f64; 3]> {
    fn entries(y: &Yaml) -> Option<Vec<f64>> {
        let num = |y: &Yaml| y.f().filter(|v| v.is_finite());
        match y {
            Yaml::Seq(v) => v.iter().map(num).collect(),
            Yaml::Str(_) => num(y).map(|v| vec![v]),
            Yaml::Tagged(_, v) => entries(v),
            _ => None,
        }
    }
    let Some(y) = y else { return Some([d; 3]) };
    match entries(y)?.as_slice() {
        [a] => Some([*a; 3]),
        [a, b, c] | [a, b, c, _] => Some([*a, *b, *c]),
        _ => None,
    }
}

/// A matrix-and-offset transform (MatrixTransform, `.spimtx`) applied forward or inverse.
pub fn matrix_apply(m: &[f64; 16], off: &[f64; 4], c: [f64; 3], inverse: bool) -> [f64; 3] {
    if !inverse {
        return [0, 1, 2].map(|r| m[r * 4] * c[0] + m[r * 4 + 1] * c[1] + m[r * 4 + 2] * c[2] + off[r]);
    }
    match mat3_inverse(m) {
        Some(inv) => craft_cms::math::apply(&inv, [c[0] - off[0], c[1] - off[1], c[2] - off[2]]),
        None => c,
    }
}

pub fn mat3_inverse(m: &[f64; 16]) -> Option<[[f64; 3]; 3]> {
    let a = [[m[0], m[1], m[2]], [m[4], m[5], m[6]], [m[8], m[9], m[10]]];
    craft_cms::math::inverse(&a)
}

fn log_base(v: f64, base: f64) -> f64 {
    v.max(f64::MIN_POSITIVE).ln() / base.ln()
}

/// ExponentWithLinearTransform (the Academy CLF "moncurve"): forward decodes, `((v + offset) /
/// (1 + offset))^gamma` above the break point `offset / (gamma − 1)` and a straight line through
/// 0 that meets it below; inverse encodes. `mirror` mirrors negative values instead of
/// continuing the line. A gamma of at most 1 or a non-positive offset is a plain power curve.
pub fn moncurve(v: f64, gamma: f64, offset: f64, inverse: bool, mirror: bool) -> f64 {
    if mirror && v < 0.0 {
        return -moncurve(-v, gamma, offset, inverse, false);
    }
    if gamma <= 1.0 || offset <= 0.0 {
        let p = if inverse { 1.0 / gamma.max(1e-9) } else { gamma };
        return v.max(0.0).powf(p);
    }
    let x_break = offset / (gamma - 1.0);
    let y_break = ((x_break + offset) / (1.0 + offset)).powf(gamma);
    // Slope of the linear segment (y = x · slope).
    let slope = y_break / x_break;
    if !inverse {
        if v >= x_break { ((v + offset) / (1.0 + offset)).powf(gamma) } else { v * slope }
    } else if v >= y_break {
        (1.0 + offset) * v.powf(1.0 / gamma) - offset
    } else {
        v / slope
    }
}

/// A 3×3 matrix as a MatrixTransform.
fn m3<F: FileTransform>(m: [[f64; 3]; 3]) -> Xf<F> {
    Xf::Matrix {
        m: [m[0][0], m[0][1], m[0][2], 0.0, m[1][0], m[1][1], m[1][2], 0.0, m[2][0], m[2][1], m[2][2], 0.0, 0.0, 0.0, 0.0, 1.0],
        offset: [0.0; 4],
    }
}

/// The sRGB curve as OCIO defines it: ExponentWithLinearTransform with gamma 2.4, offset 0.055.
fn srgb_curve<F: FileTransform>(mirror: bool) -> Xf<F> {
    Xf::ExponentLinear { gamma: [2.4; 3], offset: [0.055; 3], mirror }
}

/// A BuiltinTransform by its documented `style` (case-insensitive), built from the published
/// primaries and curves (Bradford adaptation where the name says `BFD`; PQ with 1.0 = 100 nits).
/// `None` for the styles not implemented (the ACES output transforms and gamut compression,
/// camera log curves, HLG).
pub fn builtin<F: FileTransform>(style: &str) -> Option<Xf<F>> {
    let xyz = Space { name: "XYZ", prims: None, tf: Tf::Linear, raw: false };
    let lin = |prims| sp("linear", prims, D65, Tf::Linear);
    // CIE XYZ D65 → a display's linear RGB, then its encoding (inverse = encode).
    let display = |prims, curve: Xf<F>| Some(Xf::Group(vec![m3(matrix(&xyz, &lin(prims))), Xf::Inverse(Box::new(curve))]));
    let gamma = |g: f64| Xf::Exponent([g; 3]);
    let s = style.trim().to_ascii_uppercase();
    match s.as_str() {
        "IDENTITY" => Some(Xf::Group(vec![])),
        "UTILITY - ACES-AP0_TO_CIE-XYZ-D65_BFD" => Some(m3(ACES2065_1.to_ref(true))),
        "UTILITY - ACES-AP1_TO_CIE-XYZ-D65_BFD" => Some(m3(ACES_CG.to_ref(true))),
        "UTILITY - ACES-AP1_TO_LINEAR-REC709_BFD" => Some(m3(matrix(&ACES_CG, &lin(REC709)))),
        "ACESCCT_TO_ACES2065-1" => Some(Xf::Group(vec![Xf::Curve(Tf::AcesCct), m3(matrix(&ACES_CG, &ACES2065_1))])),
        "ACESCC_TO_ACES2065-1" => Some(Xf::Group(vec![Xf::Curve(Tf::AcesCc), m3(matrix(&ACES_CG, &ACES2065_1))])),
        // The two OCIO display styles differ below black.
        "DISPLAY - CIE-XYZ-D65_TO_SRGB" => display(REC709, srgb_curve(false)),
        "DISPLAY - CIE-XYZ-D65_TO_DISPLAYP3" => display(P3, srgb_curve(true)),
        "DISPLAY - CIE-XYZ-D65_TO_REC.1886-REC.709" => display(REC709, gamma(2.4)),
        "DISPLAY - CIE-XYZ-D65_TO_REC.1886-REC.2020" => display(REC2020, gamma(2.4)),
        "DISPLAY - CIE-XYZ-D65_TO_G2.2-REC.709" => display(REC709, gamma(2.2)),
        "DISPLAY - CIE-XYZ-D65_TO_G2.6-P3-D65" => display(P3, gamma(2.6)),
        "DISPLAY - CIE-XYZ-D65_TO_REC.2100-PQ" => display(REC2020, Xf::Curve(Tf::Pq)),
        "DISPLAY - CIE-XYZ-D65_TO_ST2084-P3-D65" => display(P3, Xf::Curve(Tf::Pq)),
        _ => None,
    }
}

/// The transform tags [`Xf::from_yaml`] reads.
const TRANSFORM_TAGS: [&str; 14] = [
    "MatrixTransform",
    "FileTransform",
    "ExponentTransform",
    "ExponentWithLinearTransform",
    "LogTransform",
    "LogAffineTransform",
    "CDLTransform",
    "RangeTransform",
    "AllocationTransform",
    "BuiltinTransform",
    "ColorSpaceTransform",
    "LookTransform",
    "DisplayViewTransform",
    "GroupTransform",
];

impl<F: FileTransform> Xf<F> {
    fn from_yaml(y: &Yaml, dir: &Path, search: &[String], v2: bool) -> Xf<F> {
        let tag = y.tag().unwrap_or("");
        let body = match y {
            Yaml::Tagged(_, b) => b.as_ref(),
            other => other,
        };
        // A known transform takes its parameters from a mapping (or an omitted body, which
        // keeps every default); a sequence or scalar in its place is not read as defaults.
        if TRANSFORM_TAGS.contains(&tag) && !matches!(body, Yaml::Map(_) | Yaml::Null) {
            return Xf::Unsupported(format!("{tag} (body is not a mapping)"));
        }
        // Keep the default only for absent keys. An unexpected string or value
        // shape must not silently select a different transform.
        let choice = |key, default: &str, alternative: &str| match body.get(key) {
            None => Some(false),
            Some(y) if y.str()?.eq_ignore_ascii_case(default) => Some(false),
            Some(y) if y.str()?.eq_ignore_ascii_case(alternative) => Some(true),
            _ => None,
        };
        let Some(inverse) = choice("direction", "forward", "inverse") else {
            return Xf::Unsupported(format!("{tag} (invalid direction)"));
        };
        // Only an omitted parameter gets the default.
        let number = |key, default| match body.get(key) {
            None => Some(default),
            Some(y) => y.f().filter(|v| v.is_finite()),
        };
        let base = || number("base", 2.0).filter(|&v| v > 0.0 && v != 1.0);
        let xf = match tag {
            "MatrixTransform" => {
                let numbers = |key: &str, sizes: [usize; 2]| -> Option<Vec<f64>> {
                    let Some(node) = body.get(key) else { return Some(Vec::new()) };
                    let Yaml::Seq(entries) = node else { return None };
                    if !sizes.contains(&entries.len()) {
                        return None;
                    }
                    entries.iter().map(|x| x.f().filter(|v| v.is_finite())).collect()
                };
                let (Some(v), Some(o)) = (numbers("matrix", [9, 16]), numbers("offset", [3, 4])) else {
                    return Xf::Unsupported("MatrixTransform (invalid matrix or offset)".into());
                };
                let mut m = [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0];
                if v.len() == 16 {
                    m.copy_from_slice(&v);
                } else if v.len() == 9 {
                    for r in 0..3 {
                        for c in 0..3 {
                            m[r * 4 + c] = v[r * 3 + c];
                        }
                    }
                }
                let mut offset = [0.0; 4];
                for (k, v) in o.iter().take(4).enumerate() {
                    offset[k] = *v;
                }
                Xf::Matrix { m, offset }
            }
            "FileTransform" => {
                let src = body.text("src").to_string();
                let interp = match body.get("interpolation").and_then(Yaml::str).unwrap_or("linear").to_ascii_lowercase().as_str() {
                    "nearest" => 0,
                    "tetrahedral" | "best" => 2,
                    _ => 1,
                };
                let ccc = body.get("cccid").or_else(|| body.get("ccc_id")).and_then(Yaml::str).unwrap_or("").to_string();
                let xf = match F::load_file(&src, dir, search) {
                    FileLoad::Loaded(xf) => Some(xf),
                    FileLoad::Missing => None,
                    FileLoad::Refused(reason) => return Xf::RefusedFile { src, reason },
                };
                Xf::File { src, xf, interp, ccc }
            }
            "ExponentTransform" => match checked_vec3_of(body.get("value"), 1.0) {
                Some(value) => Xf::Exponent(value),
                None => return Xf::Unsupported("ExponentTransform (invalid value)".into()),
            },
            "ExponentWithLinearTransform" => {
                let (Some(gamma), Some(offset)) = (checked_vec3_of(body.get("gamma"), 1.0), checked_vec3_of(body.get("offset"), 0.0)) else {
                    return Xf::Unsupported("ExponentWithLinearTransform (invalid gamma or offset)".into());
                };
                Xf::ExponentLinear { gamma, offset, mirror: body.text("style").eq_ignore_ascii_case("mirror") }
            }
            "LogTransform" => match base() {
                Some(base) => Xf::Log { base },
                None => return Xf::Unsupported("LogTransform (invalid base)".into()),
            },
            "LogAffineTransform" => {
                let param = |key, alias, d| checked_vec3_of(body.get(key).or_else(|| body.get(alias)), d);
                let (Some(log_slope), Some(log_offset), Some(lin_slope), Some(lin_offset)) = (
                    param("log_side_slope", "logSideSlope", 1.0),
                    param("log_side_offset", "logSideOffset", 0.0),
                    param("lin_side_slope", "linSideSlope", 1.0),
                    param("lin_side_offset", "linSideOffset", 0.0),
                ) else {
                    return Xf::Unsupported("LogAffineTransform (invalid slope or offset)".into());
                };
                let Some(base) = base() else { return Xf::Unsupported("LogAffineTransform (invalid base)".into()) };
                if log_slope.contains(&0.0) || lin_slope.contains(&0.0) {
                    return Xf::Unsupported("LogAffineTransform (zero slope)".into());
                }
                Xf::LogAffine { base, log_slope, log_offset, lin_slope, lin_offset }
            }
            "CDLTransform" => {
                let clamp = match body.text("style").to_ascii_lowercase().as_str() {
                    "" => false,
                    "asc" | "cdl_asc" => true,
                    "noclamp" | "no_clamp" | "cdl_no_clamp" => false,
                    style => return Xf::Unsupported(format!("CDLTransform (unknown style {style})")),
                };
                let (Some(slope), Some(offset), Some(power)) =
                    (checked_vec3_of(body.get("slope"), 1.0), checked_vec3_of(body.get("offset"), 0.0), checked_vec3_of(body.get("power"), 1.0))
                else {
                    return Xf::Unsupported("CDLTransform (invalid slope, offset or power)".into());
                };
                let Some(sat) = number("sat", 1.0) else { return Xf::Unsupported("CDLTransform (invalid saturation)".into()) };
                if sat < 0.0 || slope.iter().any(|&s| s < 0.0) || power.iter().any(|&p| p <= 0.0) {
                    return Xf::Unsupported("CDLTransform (negative slope or saturation, or nonpositive power)".into());
                }
                let cdl = Cdl { slope, offset, power, sat };
                if !v2 && body.text("style").is_empty() && cdl.power != [1.0; 3] {
                    // OCIO v1 only clips negatives entering a non-identity power.
                    // Keeping the stages separate also reverses them in the right order.
                    Xf::Group(vec![
                        Xf::Cdl { cdl: Cdl { slope: cdl.slope, offset: cdl.offset, ..Cdl::default() }, clamp: false },
                        Xf::Exponent(cdl.power),
                        Xf::Cdl { cdl: Cdl { sat: cdl.sat, ..Cdl::default() }, clamp: false },
                    ])
                } else {
                    Xf::Cdl { cdl, clamp }
                }
            }
            "RangeTransform" => {
                // `Some(None)`: the key is there but its value is not a finite number.
                let bound = |key: &str| body.get(key).map(|y| y.f().filter(|v| v.is_finite()));
                let bounds = ["min_in_value", "max_in_value", "min_out_value", "max_out_value"].map(bound);
                if bounds.iter().any(|b| matches!(b, Some(None))) {
                    return Xf::Unsupported("RangeTransform (invalid bound value)".into());
                }
                let [min_in, max_in, min_out, max_out] = bounds.map(Option::flatten);
                let Some(no_clamp) = choice("style", "clamp", "noClamp") else {
                    return Xf::Unsupported("RangeTransform (invalid style)".into());
                };
                let range = RangeXf { min_in, max_in, min_out, max_out, clamp: !no_clamp };
                if range.has_valid_bounds() { Xf::Range(range) } else { Xf::Unsupported("RangeTransform (invalid bounds)".into()) }
            }
            // Uniform: the `vars` range onto 0..1; lg2: its log₂ (after adding the optional
            // third var) onto 0..1.
            "AllocationTransform" => {
                let Some(lg2) = choice("allocation", "uniform", "lg2") else {
                    return Xf::Unsupported("AllocationTransform (invalid allocation)".into());
                };
                // Only an omitted `vars` gets the defaults. A supplied one must be a list of
                // finite numbers, two (or three for lg2), so no value moves into another's place.
                let vars = match body.get("vars") {
                    None => Vec::new(),
                    Some(Yaml::Seq(entries)) => match entries.iter().map(|y| y.f().filter(|v| v.is_finite())).collect::<Option<Vec<_>>>() {
                        Some(v) if v.len() == 2 || (lg2 && v.len() == 3) => v,
                        _ => return Xf::Unsupported("AllocationTransform (invalid vars)".into()),
                    },
                    Some(_) => return Xf::Unsupported("AllocationTransform (vars is not a list)".into()),
                };
                let (lo, hi) = match vars.as_slice() {
                    [lo, hi, ..] => (*lo, *hi),
                    _ if lg2 => (-15.0, 6.0),
                    _ => (0.0, 1.0),
                };
                let span = hi - lo;
                if !span.is_finite() || span.abs() <= 1e-12 {
                    Xf::Unsupported("AllocationTransform (empty range)".into())
                } else if lg2 {
                    let off = vars.get(2).copied().unwrap_or(0.0);
                    Xf::LogAffine { base: 2.0, log_slope: [1.0 / span; 3], log_offset: [-lo / span; 3], lin_slope: [1.0; 3], lin_offset: [off; 3] }
                } else {
                    Xf::Range(RangeXf { min_in: Some(lo), max_in: Some(hi), min_out: Some(0.0), max_out: Some(1.0), clamp: false })
                }
            }
            "BuiltinTransform" => {
                let style = body.text("style");
                builtin(style).unwrap_or_else(|| Xf::Unsupported(format!("BuiltinTransform `{style}`")))
            }
            "ColorSpaceTransform" => Xf::Named(Box::new(Named::Space {
                src: body.text("src").to_string(),
                dst: body.text("dst").to_string(),
                data_bypass: body.flag("data_bypass", true),
            })),
            "LookTransform" => Xf::Named(Box::new(Named::Look {
                src: body.text("src").to_string(),
                dst: body.text("dst").to_string(),
                looks: body.text("looks").to_string(),
            })),
            "DisplayViewTransform" => Xf::Named(Box::new(Named::DisplayView {
                src: body.text("src").to_string(),
                display: body.text("display").to_string(),
                view: body.text("view").to_string(),
                looks_bypass: body.flag("looks_bypass", false),
                data_bypass: body.flag("data_bypass", true),
            })),
            "GroupTransform" => {
                // A missing `children` is an empty group; one that is not a list is malformed.
                fn list(y: &Yaml) -> Option<&[Yaml]> {
                    match y {
                        Yaml::Seq(v) => Some(v),
                        Yaml::Tagged(_, v) => list(v),
                        _ => None,
                    }
                }
                let children = match body.get("children").map(list) {
                    None => &[][..],
                    Some(Some(c)) => c,
                    Some(None) => return Xf::Unsupported("GroupTransform (children is not a list)".into()),
                };
                Xf::Group(children.iter().map(|t| Xf::from_yaml(t, dir, search, v2)).collect())
            }
            other => Xf::Unsupported(other.to_string()),
        };
        if inverse { Xf::Inverse(Box::new(xf)) } else { xf }
    }

    /// Apply forward (or inverse) to linear-or-encoded RGB. Named transforms pass through:
    /// apply the conversions [`Config::path`] builds, where they are resolved.
    pub fn apply(&self, c: [f64; 3], inverse: bool) -> [f64; 3] {
        match self {
            Xf::Inverse(x) => x.apply(c, !inverse),
            Xf::Matrix { m, offset } => matrix_apply(m, offset, c, inverse),
            Xf::File { xf, interp, ccc, .. } => match xf {
                Some(x) => x.apply(c.map(|v| v as f32), *interp, inverse, ccc).map(|v| v as f64),
                None => c,
            },
            Xf::Exponent(e) => [0, 1, 2].map(|k| {
                let p = if inverse { 1.0 / e[k].max(1e-9) } else { e[k] };
                c[k].max(0.0).powf(p)
            }),
            Xf::ExponentLinear { gamma, offset, mirror } => [0, 1, 2].map(|k| moncurve(c[k], gamma[k], offset[k], inverse, *mirror)),
            Xf::Log { base } => {
                if inverse {
                    c.map(|v| base.powf(v))
                } else {
                    c.map(|v| log_base(v, *base))
                }
            }
            Xf::LogAffine { base, log_slope, log_offset, lin_slope, lin_offset } => [0, 1, 2].map(|k| {
                if inverse {
                    (base.powf((c[k] - log_offset[k]) / log_slope[k]) - lin_offset[k]) / lin_slope[k]
                } else {
                    log_slope[k] * log_base(lin_slope[k] * c[k] + lin_offset[k], *base) + log_offset[k]
                }
            }),
            Xf::Cdl { cdl, clamp } => {
                if inverse {
                    cdl.invert(c, *clamp)
                } else {
                    cdl.apply(c, *clamp)
                }
            }
            // Like a singular matrix: an inverse that does not exist passes colours through.
            Xf::Range(r) if inverse && !r.invertible() => c,
            Xf::Range(r) => r.apply(c, inverse),
            Xf::Curve(tf) => {
                if inverse {
                    c.map(|v| tf.encode(v))
                } else {
                    c.map(|v| tf.decode(v))
                }
            }
            Xf::Group(list) => {
                let mut v = c;
                if inverse {
                    for x in list.iter().rev() {
                        v = x.apply(v, true);
                    }
                } else {
                    for x in list {
                        v = x.apply(v, false);
                    }
                }
                v
            }
            Xf::Named(_) | Xf::Unsupported(_) | Xf::RefusedFile { .. } => c,
        }
    }

    /// Whether a step needs a file the host reported missing ([`FileLoad::Missing`]).
    fn needs_missing_file(&self) -> bool {
        match self {
            Xf::File { xf: None, .. } => true,
            Xf::Inverse(x) => x.needs_missing_file(),
            Xf::Group(v) => v.iter().any(Xf::needs_missing_file),
            _ => false,
        }
    }

    /// Whether a step needs a file the host did not load ([`FileLoad::Refused`], or `None`
    /// from [`FileTransform::load`]).
    fn needs_refused_file(&self) -> bool {
        match self {
            Xf::RefusedFile { .. } => true,
            Xf::Inverse(x) => x.needs_refused_file(),
            Xf::Group(v) => v.iter().any(Xf::needs_refused_file),
            _ => false,
        }
    }

    fn unsupported(&self, out: &mut Vec<String>, inverse: bool) {
        match self {
            Xf::Unsupported(t) => out.push(t.clone()),
            Xf::RefusedFile { src, reason } => {
                let separator = if reason.is_empty() { "" } else { ": " };
                out.push(format!("FileTransform (could not load `{src}`{separator}{reason})"));
            }
            Xf::Inverse(x) => x.unsupported(out, !inverse),
            Xf::Group(v) => v.iter().for_each(|x| x.unsupported(out, inverse)),
            Xf::Matrix { m, .. } if inverse && mat3_inverse(m).is_none() => {
                out.push("inverse of a singular RGB matrix".into());
            }
            Xf::Range(r) if inverse && !r.invertible() => out.push("inverse of a constant RangeTransform".into()),
            Xf::Cdl { cdl, .. } if inverse && cdl.sat == 0.0 => out.push("inverse of a zero-saturation CDLTransform".into()),
            Xf::Cdl { cdl, .. } if inverse && cdl.slope.contains(&0.0) => out.push("inverse of a zero-slope CDLTransform".into()),
            Xf::File { src, xf: None, .. } => out.push(format!("FileTransform (missing `{src}`)")),
            _ => {}
        }
    }

    /// The transforms of this one that can't be applied (and pass colours through), sorted and
    /// without repeats: for warnings. This is the forward direction, `apply(c, false)`; use
    /// [`unsupported_list_in`](Self::unsupported_list_in) for a path applied in reverse.
    pub fn unsupported_list(&self) -> Vec<String> {
        self.unsupported_list_in(false)
    }

    /// Like [`unsupported_list`](Self::unsupported_list), for the direction the caller passes to
    /// [`apply`](Self::apply): `inverse: true` also names the steps without an inverse (a
    /// singular matrix, a constant RangeTransform, a CDLTransform with zero slope or saturation) that pass
    /// colours through when this path is applied in reverse.
    pub fn unsupported_list_in(&self, inverse: bool) -> Vec<String> {
        let mut out = vec![];
        self.unsupported(&mut out, inverse);
        out.sort();
        out.dedup();
        out
    }
}

/// A colour space of a config.
#[derive(Clone, Debug)]
pub struct ConfigSpace<F: FileTransform = NoFiles> {
    pub name: String,
    pub aliases: Vec<String>,
    pub family: String,
    pub is_data: bool,
    /// Display-referred (`display_colorspaces`): its reference is the display reference space.
    pub display: bool,
    pub to_ref: Option<Xf<F>>,
    pub from_ref: Option<Xf<F>>,
}

/// A view of a display: a colour space (OCIO v1 style), or a view transform and a display
/// colour space (v2); either with looks.
#[derive(Clone, Debug, Default)]
pub struct View {
    pub name: String,
    pub colorspace: String,
    pub view_transform: String,
    pub display_colorspace: String,
    pub looks: String,
}

/// A view transform: scene reference → display reference (or display → display).
#[derive(Clone, Debug)]
pub struct ViewTransform<F: FileTransform = NoFiles> {
    pub name: String,
    pub from_scene: Option<Xf<F>>,
    pub to_scene: Option<Xf<F>>,
    pub from_display: Option<Xf<F>>,
    pub to_display: Option<Xf<F>>,
}

impl<F: FileTransform> ViewTransform<F> {
    fn scene(&self) -> bool {
        self.from_scene.is_some() || self.to_scene.is_some()
    }
}

/// A look: a transform applied in its process space.
#[derive(Clone, Debug)]
pub struct Look<F: FileTransform = NoFiles> {
    pub name: String,
    pub process_space: String,
    pub transform: Option<Xf<F>>,
    pub inverse_transform: Option<Xf<F>>,
}

/// A parsed `.ocio` configuration.
#[derive(Clone, Debug, Default)]
pub struct Config<F: FileTransform = NoFiles> {
    pub name: String,
    pub search_path: Vec<String>,
    pub roles: Vec<(String, String)>,
    pub spaces: Vec<ConfigSpace<F>>,
    /// Display → views.
    pub displays: Vec<(String, Vec<View>)>,
    pub view_transforms: Vec<ViewTransform<F>>,
    pub default_view_transform: String,
    pub looks: Vec<Look<F>>,
}

impl<F: FileTransform> Config<F> {
    /// Parse config text; FileTransform sources resolve against `dir`.
    pub fn parse(text: &str, dir: &Path) -> Result<Config<F>, String> {
        let (y, complete) = document(text);
        if !complete {
            return Err("incomplete, malformed or too deeply nested OCIO config".into());
        }
        if !matches!(y, Yaml::Map(_)) {
            return Err("not an OCIO config (expected a YAML mapping)".into());
        }
        let search_path: Vec<String> = match y.get("search_path") {
            Some(Yaml::Seq(v)) => v.iter().filter_map(|s| s.str().map(str::to_string)).collect(),
            Some(s) => s.str().map(|s| s.split(':').map(|p| p.trim().to_string()).filter(|p| !p.is_empty()).collect()).unwrap_or_default(),
            None => vec![],
        };
        let roles = match y.get("roles") {
            Some(Yaml::Map(m)) => m.iter().filter_map(|(k, v)| v.str().map(|s| (k.clone(), s.to_string()))).collect(),
            _ => vec![],
        };
        let v2 = y.text("ocio_profile_version").split('.').next().and_then(|s| s.trim().parse::<u32>().ok()).is_some_and(|v| v >= 2);
        // The first of `keys` an entry has, as a transform.
        let xf = |entry: &Yaml, keys: &[&str]| {
            keys.iter().find_map(|k| entry.get(k)).filter(|v| !matches!(v, Yaml::Null)).map(|v| Xf::from_yaml(v, dir, &search_path, v2))
        };
        let mut spaces = vec![];
        for (list, display) in [("colorspaces", false), ("display_colorspaces", true)] {
            for cs in y.get(list).map(Yaml::seq).unwrap_or(&[]) {
                let Some(name) = cs.get("name").and_then(Yaml::str) else { continue };
                spaces.push(ConfigSpace {
                    name: name.to_string(),
                    aliases: cs.get("aliases").map(|a| a.seq().iter().filter_map(|s| s.str().map(str::to_string)).collect()).unwrap_or_default(),
                    family: cs.text("family").to_string(),
                    is_data: cs.flag("isdata", false),
                    display,
                    to_ref: xf(cs, &["to_reference", "to_scene_reference", "to_display_reference"]),
                    from_ref: xf(cs, &["from_reference", "from_scene_reference", "from_display_reference"]),
                });
            }
        }
        if spaces.is_empty() {
            return Err("the config has no colorspaces".into());
        }
        let displays = match y.get("displays") {
            Some(Yaml::Map(m)) => m
                .iter()
                .map(|(d, views)| {
                    let v = views
                        .seq()
                        .iter()
                        .filter(|v| !v.text("name").is_empty())
                        .map(|v| View {
                            name: v.text("name").to_string(),
                            colorspace: v.text("colorspace").to_string(),
                            view_transform: v.text("view_transform").to_string(),
                            display_colorspace: v.text("display_colorspace").to_string(),
                            looks: v.text("looks").to_string(),
                        })
                        .collect();
                    (d.clone(), v)
                })
                .collect(),
            _ => vec![],
        };
        let view_transforms = y
            .get("view_transforms")
            .map(Yaml::seq)
            .unwrap_or(&[])
            .iter()
            .filter(|v| !v.text("name").is_empty())
            .map(|v| ViewTransform {
                name: v.text("name").to_string(),
                from_scene: xf(v, &["from_scene_reference", "from_reference"]),
                to_scene: xf(v, &["to_scene_reference", "to_reference"]),
                from_display: xf(v, &["from_display_reference"]),
                to_display: xf(v, &["to_display_reference"]),
            })
            .collect();
        let looks = y
            .get("looks")
            .map(Yaml::seq)
            .unwrap_or(&[])
            .iter()
            .filter(|l| !l.text("name").is_empty())
            .map(|l| Look {
                name: l.text("name").to_string(),
                process_space: l.text("process_space").to_string(),
                transform: xf(l, &["transform"]),
                inverse_transform: xf(l, &["inverse_transform"]),
            })
            .collect();
        Ok(Config {
            name: y.text("name").to_string(),
            search_path,
            roles,
            spaces,
            displays,
            view_transforms,
            default_view_transform: y.text("default_view_transform").to_string(),
            looks,
        })
    }

    pub fn space_names(&self) -> Vec<&str> {
        self.spaces.iter().map(|s| s.name.as_str()).collect()
    }

    /// A colour space by name, alias or role (case-insensitive).
    pub fn space(&self, name: &str) -> Option<&ConfigSpace<F>> {
        let n = name.trim();
        let by = |n: &str| self.spaces.iter().find(|s| s.name.eq_ignore_ascii_case(n) || s.aliases.iter().any(|a| a.eq_ignore_ascii_case(n)));
        by(n).or_else(|| self.roles.iter().find(|(r, _)| r.eq_ignore_ascii_case(n)).and_then(|(_, s)| by(s)))
    }

    /// A display's view (case-insensitive): the display named (else the first) and its view
    /// named (else its first).
    pub fn view(&self, display: &str, view: &str) -> Option<(&str, &View)> {
        let (d, views) = self.displays.iter().find(|(d, _)| d.eq_ignore_ascii_case(display.trim())).or(self.displays.first())?;
        let v = views.iter().find(|v| v.name.eq_ignore_ascii_case(view.trim())).or(views.first())?;
        Some((d.as_str(), v))
    }

    fn look(&self, name: &str) -> Option<&Look<F>> {
        self.looks.iter().find(|l| l.name.eq_ignore_ascii_case(name.trim()))
    }

    fn view_transform(&self, name: &str) -> Option<&ViewTransform<F>> {
        self.view_transforms.iter().find(|v| v.name.eq_ignore_ascii_case(name.trim()))
    }

    /// The view transform between the scene and display references: `default_view_transform`,
    /// else the first scene-referred one.
    fn default_view_transform(&self) -> Option<&ViewTransform<F>> {
        self.view_transform(&self.default_view_transform).filter(|v| v.scene()).or_else(|| self.view_transforms.iter().find(|v| v.scene()))
    }

    /// Choose the requested working space or the scene_linear role. Data
    /// channels and display spaces cannot serve as a scene working space.
    pub fn working_space(&self, requested: Option<&str>) -> Result<&ConfigSpace<F>, String> {
        let name = match requested {
            Some(name) => name,
            None => self
                .roles
                .iter()
                .find(|(role, _)| role.eq_ignore_ascii_case("scene_linear"))
                .map(|(_, name)| name.as_str())
                .ok_or("No scene_linear role")?,
        };
        self.space(name).filter(|s| !s.is_data && !s.display).ok_or_else(|| format!("No scene working space named {name}"))
    }

    /// The conversion from space `a` to space `b` as one flat group of steps (named transforms
    /// resolved; data spaces pass through).
    pub fn path(&self, a: &ConfigSpace<F>, b: &ConfigSpace<F>) -> Xf<F> {
        let mut p = Build::new(self);
        p.path(a, b, 0);
        p.done()
    }

    /// Space `input` shown on `display` through `view` ([`Config::view`]): its looks, then the
    /// view's colour space, or its view transform and display colour space.
    pub fn display_path<'a>(&'a self, input: &'a ConfigSpace<F>, display: &str, view: &str) -> Xf<F> {
        let mut p = Build::new(self);
        p.display_view(input, display, view, false, true, 0);
        p.done()
    }

    /// Convert one colour from space `a` to space `b` (through the reference space; data
    /// spaces pass through). For many colours, build the [`Config::path`] once.
    pub fn convert(&self, a: &ConfigSpace<F>, b: &ConfigSpace<F>, c: [f64; 3]) -> [f64; 3] {
        self.path(a, b).apply(c, false)
    }

    /// Transforms this module can't apply anywhere in the config (by tag), for warnings.
    pub fn unsupported(&self) -> Vec<String> {
        let mut out = vec![];
        let spaces = self.spaces.iter().flat_map(|s| [&s.to_ref, &s.from_ref]);
        let views = self.view_transforms.iter().flat_map(|v| [&v.from_scene, &v.to_scene, &v.from_display, &v.to_display]);
        let looks = self.looks.iter().flat_map(|l| [&l.transform, &l.inverse_transform]);
        for x in spaces.chain(views).chain(looks).flatten() {
            x.unsupported(&mut out, false);
        }
        out.sort();
        out.dedup();
        out
    }
}

/// Builds one conversion of a config as a flat list of steps, resolving named transforms
/// (limited: [`MAX_NAMED_DEPTH`] levels, [`MAX_OPS`] steps and as many resolutions).
struct Build<'c, F: FileTransform> {
    cfg: &'c Config<F>,
    out: Vec<Xf<F>>,
    /// Named transforms still allowed to resolve.
    budget: usize,
    // Includes groups that produce no output steps.
    visits: usize,
    /// Set when a limit cut the conversion short.
    full: bool,
}

impl<'c, F: FileTransform> Build<'c, F> {
    fn new(cfg: &'c Config<F>) -> Self {
        Build { cfg, out: vec![], budget: MAX_OPS, visits: MAX_OPS * 4, full: false }
    }

    fn done(mut self) -> Xf<F> {
        if self.full {
            self.out.push(Xf::Unsupported("conversion expansion limit exceeded".into()));
        }
        Xf::Group(self.out)
    }

    fn push(&mut self, x: Xf<F>) {
        if self.out.len() < MAX_OPS {
            self.out.push(x);
        } else {
            self.full = true;
        }
    }

    /// Transform `x` forward, or inverse (its steps reversed and each inverted).
    fn xf(&mut self, x: &Xf<F>, inverse: bool, depth: usize) {
        if self.full {
            return;
        }
        if self.visits == 0 {
            self.full = true;
            return;
        }
        self.visits -= 1;
        let start = self.out.len();
        match x {
            Xf::Group(list) => {
                for i in 0..list.len() {
                    if self.full {
                        break;
                    }
                    self.xf(&list[if inverse { list.len() - 1 - i } else { i }], inverse, depth);
                }
                return;
            }
            Xf::Inverse(x) => return self.xf(x, !inverse, depth),
            Xf::Named(n) => {
                self.named(n, inverse, depth);
                if matches!(**n, Named::Look { .. } | Named::Space { .. }) {
                    return;
                }
            }
            leaf => self.push(leaf.clone()),
        }
        if inverse && let Some(steps) = self.out.get_mut(start..) {
            steps.reverse();
            for s in steps.iter_mut() {
                *s = match std::mem::replace(s, Xf::Group(vec![])) {
                    Xf::Inverse(x) => *x,
                    x @ (Xf::Unsupported(_) | Xf::RefusedFile { .. }) => x,
                    x => Xf::Inverse(Box::new(x)),
                };
            }
        }
    }

    fn space(&mut self, name: &str, what: &str) -> Option<&'c ConfigSpace<F>> {
        let s = self.cfg.space(name);
        if s.is_none() {
            self.push(Xf::Unsupported(format!("{what} (no color space `{name}`)")));
        }
        s
    }

    fn named(&mut self, n: &Named, inverse: bool, depth: usize) {
        if depth >= MAX_NAMED_DEPTH {
            self.push(Xf::Unsupported(format!("transforms nested more than {MAX_NAMED_DEPTH} deep")));
            return;
        }
        let Some(budget) = self.budget.checked_sub(1) else {
            self.full = true;
            return;
        };
        self.budget = budget;
        let depth = depth + 1;
        match n {
            Named::Space { src, dst, data_bypass } => {
                let (Some(a), Some(b)) = (self.space(src, "ColorSpaceTransform"), self.space(dst, "ColorSpaceTransform")) else { return };
                // Choose the return transforms authored for these spaces before building the path.
                let (a, b) = if inverse { (b, a) } else { (a, b) };
                if *data_bypass {
                    self.path(a, b, depth);
                } else {
                    self.convert(a, b, depth);
                }
            }
            Named::Look { src, dst, looks } => {
                let (Some(a), Some(b)) = (self.space(src, "LookTransform"), self.space(dst, "LookTransform")) else { return };
                let (a, b) = if inverse { (b, a) } else { (a, b) };
                let cur = self.look_sequence(a, looks, inverse, depth);
                self.path(cur, b, depth);
            }
            Named::DisplayView { src, display, view, looks_bypass, data_bypass } => {
                let Some(a) = self.space(src, "DisplayViewTransform") else { return };
                if !self
                    .cfg
                    .view(display, view)
                    .is_some_and(|(d, v)| d.eq_ignore_ascii_case(display.trim()) && v.name.eq_ignore_ascii_case(view.trim()))
                {
                    self.push(Xf::Unsupported(format!("DisplayViewTransform (unknown display or view {display}/{view})")));
                    return;
                }
                self.display_view(a, display, view, *looks_bypass, *data_bypass, depth);
            }
        }
    }

    /// Space `s` → its reference space.
    fn space_to_ref(&mut self, s: &ConfigSpace<F>, depth: usize) {
        match (&s.to_ref, &s.from_ref) {
            (Some(x), _) => self.xf(x, false, depth),
            (None, Some(x)) => self.xf(x, true, depth),
            _ => {}
        }
    }

    /// Its reference space → space `s`.
    fn ref_to_space(&mut self, s: &ConfigSpace<F>, depth: usize) {
        match (&s.from_ref, &s.to_ref) {
            (Some(x), _) => self.xf(x, false, depth),
            (None, Some(x)) => self.xf(x, true, depth),
            _ => {}
        }
    }

    /// Between the reference spaces: scene → display through the default view transform, or
    /// back (nothing when they are the same).
    fn bridge(&mut self, from_display: bool, to_display: bool, depth: usize) {
        if from_display == to_display {
            return;
        }
        let Some(vt) = self.cfg.default_view_transform() else {
            self.push(Xf::Unsupported("the scene ↔ display reference conversion (the config has no view transform)".into()));
            return;
        };
        let (fwd, back) = (&vt.from_scene, &vt.to_scene);
        match (to_display, fwd, back) {
            (true, Some(x), _) | (false, _, Some(x)) => self.xf(x, false, depth),
            (true, None, Some(x)) | (false, Some(x), None) => self.xf(x, true, depth),
            _ => {}
        }
    }

    /// Space `a` → space `b`, whatever `isdata` says.
    fn convert(&mut self, a: &ConfigSpace<F>, b: &ConfigSpace<F>, depth: usize) {
        if a.name == b.name {
            return;
        }
        self.space_to_ref(a, depth);
        self.bridge(a.display, b.display, depth);
        self.ref_to_space(b, depth);
    }

    /// Space `a` → space `b`; data spaces pass through.
    fn path(&mut self, a: &ConfigSpace<F>, b: &ConfigSpace<F>, depth: usize) {
        if !(a.is_data || b.is_data) {
            self.convert(a, b, depth);
        }
    }

    /// Apply a look string from space `cur`, each look in its process space; the space the
    /// colours end in.
    fn looks(&mut self, cur: &'c ConfigSpace<F>, spec: &str, depth: usize) -> &'c ConfigSpace<F> {
        self.look_sequence(cur, spec, false, depth)
    }

    fn look_sequence(&mut self, cur: &'c ConfigSpace<F>, spec: &str, reverse: bool, depth: usize) -> &'c ConfigSpace<F> {
        if spec.trim().is_empty() {
            return cur;
        }
        // Resolve a complete alternative before emitting any steps. Never keep half a grade.
        // An alternative whose steps need a file the host reported missing is taken back, and
        // the next one is tried; when none works, the first one with all its looks stays.
        let start = self.out.len();
        let mut first_missing: Option<(Vec<Xf<F>>, &'c ConfigSpace<F>)> = None;
        let mut selected = Vec::new();
        'alternatives: for sequence in spec.split('|') {
            selected.clear();
            // Even an empty alternative has one token and costs a resolution.
            for token in sequence.split([',', ':']).map(str::trim) {
                let Some(left) = self.budget.checked_sub(1) else {
                    self.full = true;
                    break 'alternatives;
                };
                self.budget = left;
                if token.is_empty() {
                    continue;
                }
                let Some(look) = self.cfg.look(token.trim_start_matches(['-', '+'])) else {
                    selected.clear();
                    continue 'alternatives;
                };
                selected.push((token.starts_with('-') ^ reverse, look));
            }
            if selected.is_empty() {
                continue;
            }
            if reverse {
                selected.reverse();
            }
            let (end, missing_space) = self.sequence(cur, &selected, depth);
            // A missing file must not hide a bad process space or a host refusal.
            let steps = &self.out[start..];
            if self.full || missing_space || !steps.iter().any(Xf::needs_missing_file) || steps.iter().any(Xf::needs_refused_file) {
                return end;
            }
            let steps = self.out.split_off(start);
            first_missing.get_or_insert((steps, end));
        }
        match first_missing {
            Some((steps, end)) => {
                self.out.truncate(start);
                self.out.extend(steps);
                end
            }
            None if self.full => cur,
            None => {
                self.push(Xf::Unsupported(format!("Look `{spec}` (not in the config)")));
                cur
            }
        }
    }

    /// Apply the looks of one alternative from space `cur`, each in its process space; the
    /// space the colours end in and whether any process space was missing.
    fn sequence(&mut self, mut cur: &'c ConfigSpace<F>, selected: &[(bool, &'c Look<F>)], depth: usize) -> (&'c ConfigSpace<F>, bool) {
        let mut missing_space = false;
        for &(inverse, look) in selected {
            if self.full {
                break;
            }
            let Some(ps) = self.space(&look.process_space, "Look process space") else {
                missing_space = true;
                continue;
            };
            self.path(cur, ps, depth);
            cur = ps;
            match (inverse, &look.transform, &look.inverse_transform) {
                (false, Some(x), _) | (true, _, Some(x)) => self.xf(x, false, depth),
                (false, None, Some(x)) | (true, Some(x), None) => self.xf(x, true, depth),
                _ => {}
            }
        }
        (cur, missing_space)
    }

    fn display_view(&mut self, input: &'c ConfigSpace<F>, display: &str, view: &str, looks_bypass: bool, data_bypass: bool, depth: usize) {
        if input.is_data && data_bypass {
            return;
        }
        let cfg = self.cfg;
        let Some((dname, v)) = cfg.view(display, view) else {
            self.push(Xf::Unsupported(format!("display `{display}` (the config has no displays)")));
            return;
        };
        let name = if v.view_transform.is_empty() {
            &v.colorspace
        } else if v.display_colorspace == "<USE_DISPLAY_NAME>" {
            dname
        } else {
            &v.display_colorspace
        };
        let Some(dcs) = self.space(name, "View") else { return };
        if data_bypass && dcs.is_data {
            return;
        }
        let cur = if looks_bypass { input } else { self.looks(input, &v.looks, depth) };
        if v.view_transform.is_empty() {
            if data_bypass {
                self.path(cur, dcs, depth);
            } else {
                self.convert(cur, dcs, depth);
            }
            return;
        }
        let Some(vt) = cfg.view_transform(&v.view_transform) else {
            self.push(Xf::Unsupported(format!("View (no view transform `{}`)", v.view_transform)));
            return;
        };
        // To the view transform's input reference, through it to the display reference, then
        // to the display colour space.
        let scene = vt.scene();
        self.space_to_ref(cur, depth);
        self.bridge(cur.display, !scene, depth);
        let (fwd, back) = if scene { (&vt.from_scene, &vt.to_scene) } else { (&vt.from_display, &vt.to_display) };
        match (fwd, back) {
            (Some(x), _) => self.xf(x, false, depth),
            (None, Some(x)) => self.xf(x, true, depth),
            (None, None) => self.push(Xf::Unsupported(format!("View transform `{}` has no direction", v.view_transform))),
        }
        self.bridge(true, dcs.display, depth);
        self.ref_to_space(dcs, depth);
    }
}

#[cfg(test)]
mod tests;
