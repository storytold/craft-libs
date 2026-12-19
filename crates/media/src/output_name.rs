//! Output file name templates: `{project}_{seq}_{res}_{fps}_{counter}` and friends, rendered into
//! a single file name that is safe on Windows, macOS and Linux.
//!
//! A template is literal text with `{token}` placeholders ([`OutputNameTemplate::parse`] validates
//! it once). [`render`](OutputNameTemplate::render) substitutes values from an
//! [`OutputNameContext`] and sanitizes the result as *one file name*: path separators become
//! underscores, characters illegal in file names on any of the three systems are replaced, leading
//! and trailing dots/spaces are trimmed (so `..` can never traverse), and Windows reserved device
//! names (`CON`, `COM1`, …) are prefixed. A rendered name is therefore always a plain file name —
//! never a path — and can be joined onto a directory without escaping it.
//!
//! `{counter}` takes an optional zero-pad width: `{counter:03}` renders `7` as `007`.

use std::fmt;
#[cfg(not(target_arch = "wasm32"))]
use std::path::{Path, PathBuf};

/// The default export name pattern.
pub const DEFAULT_OUTPUT_NAME_TEMPLATE: &str = "{project}_{seq}_{res}_{fps}_{counter:03}";

/// Longest rendered file name, in bytes. Below every common filesystem limit (255).
const MAX_NAME_BYTES: usize = 200;

/// The values a template can substitute. All fields are optional except `counter`; a template
/// token whose value is missing is an error at render time, never an empty hole in the name.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct OutputNameContext {
    /// `{project}` — project or composition name.
    pub project: Option<String>,
    /// `{seq}` — sequence or episode name/number.
    pub seq: Option<String>,
    /// `{res}` — resolution label, e.g. `1920x1080` or `4K`.
    pub res: Option<String>,
    /// `{fps}` — frame rate label, e.g. `30` or `29.97`.
    pub fps: Option<String>,
    /// `{codec}` — video codec label, e.g. `h264`.
    pub codec: Option<String>,
    /// `{date}` — export date as `(year, month, day)`, rendered `YYYY-MM-DD`.
    pub date: Option<(i32, u32, u32)>,
    /// `{time}` — export time as `(hour, minute, second)`, rendered `HH-MM-SS` (the colon-free
    /// form is the one legal in file names everywhere).
    pub time: Option<(u32, u32, u32)>,
    /// `{counter}` — caller-chosen sequence number (batch index, version, …).
    pub counter: u64,
}

impl OutputNameContext {
    /// Sets `project`.
    pub fn with_project(mut self, value: impl Into<String>) -> Self {
        self.project = Some(value.into());
        self
    }

    /// Sets `seq`.
    pub fn with_seq(mut self, value: impl Into<String>) -> Self {
        self.seq = Some(value.into());
        self
    }

    /// Sets `res` from a picture size, e.g. `1920x1080`.
    pub fn with_resolution(mut self, width: u32, height: u32) -> Self {
        self.res = Some(format!("{width}x{height}"));
        self
    }

    /// Sets `fps` from a (numerator, denominator) rate: whole rates render plain, fractional
    /// rates render rounded to two decimals (`30000/1001` → `29.97`).
    pub fn with_frame_rate(mut self, numerator: u32, denominator: u32) -> Self {
        self.fps = Some(format_frame_rate(numerator, denominator));
        self
    }

    /// Sets `codec`.
    pub fn with_codec(mut self, value: impl Into<String>) -> Self {
        self.codec = Some(value.into());
        self
    }

    /// Sets `date`.
    pub fn with_date(mut self, year: i32, month: u32, day: u32) -> Self {
        self.date = Some((year, month, day));
        self
    }

    /// Sets `time`.
    pub fn with_time(mut self, hour: u32, minute: u32, second: u32) -> Self {
        self.time = Some((hour, minute, second));
        self
    }

    /// Sets `counter`.
    pub fn with_counter(mut self, counter: u64) -> Self {
        self.counter = counter;
        self
    }
}

fn format_frame_rate(numerator: u32, denominator: u32) -> String {
    if denominator == 0 || numerator == 0 {
        return String::new();
    }
    if numerator.is_multiple_of(denominator) {
        return (numerator / denominator).to_string();
    }
    let v = f64::from(numerator) / f64::from(denominator);
    let text = format!("{v:.2}");
    text.trim_end_matches('0').trim_end_matches('.').to_string()
}

/// Template errors.
#[derive(Debug)]
pub enum Error {
    /// The template itself is malformed (unbalanced braces, unknown token).
    InvalidTemplate(String),
    /// A token has no value in the context.
    MissingValue(&'static str),
    /// The rendered name is empty after sanitizing, or over the length cap.
    InvalidName(String),
    /// Resolving a collision failed: a candidate could not be inspected, or no unique name
    /// fits the component limit.
    Io(std::io::Error),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::InvalidTemplate(s) => write!(f, "invalid output name template: {s}"),
            Error::MissingValue(t) => write!(f, "no value for output name token {{{t}}}"),
            Error::InvalidName(s) => write!(f, "invalid output file name: {s}"),
            Error::Io(e) => write!(f, "could not resolve the output file name: {e}"),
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

/// Result alias for this module.
pub type Result<T> = std::result::Result<T, Error>;

fn invalid_template<T>(msg: impl Into<String>) -> Result<T> {
    Err(Error::InvalidTemplate(msg.into()))
}

/// One parsed piece of a template.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Part {
    Literal(String),
    Token { name: &'static str, pad_width: usize },
}

const SIMPLE_TOKENS: &[&str] = &["project", "seq", "res", "fps", "codec", "date", "time"];
const KNOWN_TOKENS: &[&str] = &["project", "seq", "res", "fps", "codec", "date", "time", "counter"];

/// Windows reserved device basenames (matched case-insensitively, before any extension).
/// The superscript spellings (`COM¹`, `LPT²`, …) are reserved device names too.
const RESERVED: &[&str] = &[
    "CON",
    "PRN",
    "AUX",
    "NUL",
    "COM1",
    "COM2",
    "COM3",
    "COM4",
    "COM5",
    "COM6",
    "COM7",
    "COM8",
    "COM9",
    "LPT1",
    "LPT2",
    "LPT3",
    "LPT4",
    "LPT5",
    "LPT6",
    "LPT7",
    "LPT8",
    "LPT9",
    "COM\u{00B9}",
    "COM\u{00B2}",
    "COM\u{00B3}",
    "LPT\u{00B9}",
    "LPT\u{00B2}",
    "LPT\u{00B3}",
];

/// Longest single file name component, in bytes, on the filesystems we target.
#[cfg(not(target_arch = "wasm32"))]
const MAX_COMPONENT_BYTES: usize = 255;

/// Sanitize `raw` into one safe file name component (no extension handling): illegal characters
/// and path separators become `_`, leading/trailing dots and spaces are trimmed, a Windows
/// reserved base name is prefixed with `_`, and an all-punctuation result collapses to `_`.
/// The result is never empty, never `.`/`..`, and never contains a separator.
pub fn sanitize_file_name(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for c in raw.chars() {
        out.push(sanitize_char(c));
    }
    let trimmed = out.trim_matches(['.', ' ']);
    let name = if trimmed.is_empty() { "_".to_string() } else { trimmed.to_string() };
    cap_component(name, MAX_NAME_BYTES)
}

/// Whether the part of `name` before the first dot is a Windows reserved device name.
/// Windows ignores trailing spaces when it recognizes a device (`CON .txt` names `CON`), so
/// the base is trimmed before the comparison.
fn is_reserved_name(name: &str) -> bool {
    let base = name.split('.').next().unwrap_or(name).trim_end_matches(' ');
    RESERVED.iter().any(|r| r.eq_ignore_ascii_case(base))
}

/// `s` shortened to at most `max_bytes` bytes, ending on a char boundary (`truncate` panics on a
/// non-boundary index, so the cut is walked back first).
fn truncate_str_to_boundary(s: &str, max_bytes: usize) -> &str {
    if s.len() <= max_bytes {
        return s;
    }
    let mut cut = max_bytes;
    while cut > 0 && !s.is_char_boundary(cut) {
        cut -= 1;
    }
    s.get(..cut).unwrap_or("")
}

/// Cap `name` at `max_bytes`: truncate on a char boundary, trim trailing dots/spaces that the
/// cut may expose, and re-check the Windows reserved names on the final result (truncation plus
/// trimming can expose one, e.g. `CON` + padding + a tail character). A needed `_` prefix counts
/// against the cap. `max_bytes` must be at least 1.
fn cap_component(mut name: String, max_bytes: usize) -> String {
    if name.len() > max_bytes {
        let keep = truncate_str_to_boundary(&name, max_bytes).len();
        name.truncate(keep);
        let cut = name.trim_end_matches(['.', ' ']).to_string();
        name = if cut.is_empty() { "_".to_string() } else { cut };
    }
    if is_reserved_name(&name) {
        name.insert(0, '_');
        if name.len() > max_bytes {
            let keep = truncate_str_to_boundary(&name, max_bytes).len();
            name.truncate(keep);
            let cut = name.trim_end_matches(['.', ' ']).to_string();
            name = if cut.is_empty() { "_".to_string() } else { cut };
        }
    }
    name
}

fn sanitize_char(c: char) -> char {
    // Illegal in file names on at least one of Windows/macOS/Linux, plus both separators and the
    // control range. Everything else (including non-ASCII letters) survives.
    if matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') || (c as u32) < 0x20 || c == '\u{7f}' { '_' } else { c }
}

/// A parsed output name template. Build with [`parse`](Self::parse), render with
/// [`render`](Self::render).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OutputNameTemplate {
    parts: Vec<Part>,
    source: String,
}

impl OutputNameTemplate {
    /// Parse and validate a template. Unknown tokens and unbalanced braces are errors here, so a
    /// bad pattern is caught in the dialog, not at export time.
    pub fn parse(template: &str) -> Result<Self> {
        if template.trim().is_empty() {
            return invalid_template("the template is empty".to_string());
        }
        let mut parts = Vec::new();
        let mut literal = String::new();
        let mut chars = template.char_indices().peekable();
        while let Some((_, c)) = chars.next() {
            match c {
                '{' => {
                    if chars.peek().is_some_and(|&(_, n)| n == '{') {
                        chars.next();
                        literal.push('{');
                        continue;
                    }
                    if !literal.is_empty() {
                        parts.push(Part::Literal(std::mem::take(&mut literal)));
                    }
                    parts.push(Self::parse_token(&mut chars, template)?);
                }
                '}' => {
                    if chars.peek().is_some_and(|&(_, n)| n == '}') {
                        chars.next();
                        literal.push('}');
                    } else {
                        return invalid_template(format!("unbalanced `}}` in {template:?}"));
                    }
                }
                _ => literal.push(c),
            }
        }
        if !literal.is_empty() {
            parts.push(Part::Literal(literal));
        }
        Ok(Self { parts, source: template.to_string() })
    }

    fn parse_token(chars: &mut std::iter::Peekable<std::str::CharIndices<'_>>, template: &str) -> Result<Part> {
        let mut inner = String::new();
        for (_, c) in chars.by_ref() {
            match c {
                '}' => {
                    let (name, width) = split_token(&inner, template)?;
                    return Ok(Part::Token { name, pad_width: width });
                }
                '{' => return invalid_template(format!("nested `{{` in {template:?}")),
                _ => inner.push(c),
            }
        }
        invalid_template(format!("unterminated token in {template:?}"))
    }

    /// The template text this was parsed from.
    pub fn source(&self) -> &str {
        &self.source
    }

    /// Render with `context` and sanitize into one safe file name (no extension appended — the
    /// caller's container decides it; see [`render_with_extension`](Self::render_with_extension)).
    pub fn render(&self, context: &OutputNameContext) -> Result<String> {
        let mut out = String::new();
        for part in &self.parts {
            match part {
                Part::Literal(text) => out.push_str(text),
                Part::Token { name, pad_width } => {
                    out.push_str(&token_value(name, *pad_width, context)?);
                }
            }
        }
        let name = sanitize_file_name(&out);
        if name == "_" && out.trim_matches(['.', ' ', '_']).is_empty() {
            return Err(Error::InvalidName("the rendered name has no usable characters".into()));
        }
        Ok(name)
    }

    /// Render a full file name: sanitized base from [`render`](Self::render) plus a sanitized
    /// extension (`"mp4"` or `".mp4"` both work; an empty extension adds nothing). The length cap
    /// applies to the complete name: the base is shortened to make room for `.` + extension, and
    /// an extension that cannot fit alongside any base is an error.
    pub fn render_with_extension(&self, context: &OutputNameContext, extension: &str) -> Result<String> {
        let base = self.render(context)?;
        if extension.trim().is_empty() {
            return Ok(base);
        }
        let ext = sanitize_file_name(extension.trim().trim_start_matches('.'));
        let Some(avail) = MAX_NAME_BYTES.checked_sub(ext.len() + 1) else {
            return Err(Error::InvalidName(format!("extension {ext:?} does not fit within the {MAX_NAME_BYTES}-byte name limit")));
        };
        if avail == 0 {
            return Err(Error::InvalidName(format!("extension {ext:?} does not fit within the {MAX_NAME_BYTES}-byte name limit")));
        }
        let base = cap_component(base, avail);
        Ok(format!("{base}.{ext}"))
    }

    /// Join a rendered name onto `dir`. The rendered name is a single component by construction,
    /// so the result always stays inside `dir`.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn render_path(&self, context: &OutputNameContext, dir: &Path, extension: &str) -> Result<PathBuf> {
        Ok(dir.join(self.render_with_extension(context, extension)?))
    }

    /// [`render_path`](Self::render_path), then resolve collisions: if the file exists, `_1`,
    /// `_2`, … is inserted before the extension until a free name is found.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn render_unique_path(&self, context: &OutputNameContext, dir: &Path, extension: &str) -> Result<PathBuf> {
        let path = self.render_path(context, dir, extension)?;
        resolve_collision(&path).map_err(Error::Io)
    }
}

fn split_token(inner: &str, template: &str) -> Result<(&'static str, usize)> {
    let (name, width_text) = match inner.split_once(':') {
        Some((n, w)) => (n, Some(w)),
        None => (inner, None),
    };
    let Some(&known) = KNOWN_TOKENS.iter().find(|&&t| t == name) else {
        return invalid_template(format!("unknown token {{{inner}}} in {template:?}"));
    };
    let width = match width_text {
        None => 0,
        Some(w) => {
            let digits = w.strip_prefix('0').unwrap_or(w);
            if digits.is_empty() || !digits.chars().all(|c| c.is_ascii_digit()) || w.len() > 3 {
                return invalid_template(format!("bad width in {{{inner}}} in {template:?}"));
            }
            w.parse::<usize>().map_err(|_| Error::InvalidTemplate(format!("bad width in {{{inner}}}")))?
        }
    };
    if width_text.is_some() && known != "counter" {
        return invalid_template(format!("only {{counter}} takes a width, in {template:?}"));
    }
    Ok((known, width))
}

fn token_value(name: &str, pad_width: usize, ctx: &OutputNameContext) -> Result<String> {
    let value = match name {
        "project" => ctx.project.clone(),
        "seq" => ctx.seq.clone(),
        "res" => ctx.res.clone(),
        "fps" => ctx.fps.clone(),
        "codec" => ctx.codec.clone(),
        "date" => ctx.date.map(|(y, m, d)| format!("{y:04}-{m:02}-{d:02}")),
        "time" => ctx.time.map(|(h, m, s)| format!("{h:02}-{m:02}-{s:02}")),
        "counter" => {
            let text = ctx.counter.to_string();
            let width = pad_width.max(text.len());
            return Ok(format!("{text:0>width$}"));
        }
        _ => None,
    };
    match value {
        Some(v) if !v.is_empty() => Ok(v),
        _ => {
            let known: &'static str = SIMPLE_TOKENS.iter().copied().find(|&t| t == name).unwrap_or("counter");
            Err(Error::MissingValue(known))
        }
    }
}

/// Whether `path` names something, including a dangling symlink (`Path::exists` follows links
/// and reports a broken link as absent, but the name is still occupied). `Ok(true)`/`Ok(false)`
/// when the filesystem answered; `Err` with its own error when it could not tell us (for
/// example a component over the length limit, or one we may not inspect): callers must not
/// treat that as a free name. A path through a regular file is an error too: Windows reports it
/// as `NotFound`, the same kind a free name gets, so the ancestors are checked to tell them
/// apart.
#[cfg(not(target_arch = "wasm32"))]
fn path_occupied(path: &Path) -> std::io::Result<bool> {
    match path.symlink_metadata() {
        Ok(_) => Ok(true),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => match non_dir_ancestor(path) {
            Some(ancestor) => Err(std::io::Error::new(
                std::io::ErrorKind::NotADirectory,
                format!("cannot inspect whether {} exists: {} is not a directory", path.display(), ancestor.display()),
            )),
            None => Ok(false),
        },
        Err(e) => Err(e),
    }
}

/// The nearest existing ancestor of `path` when it is not a directory: nothing below a regular
/// file (or other non-directory) can exist, and on Windows inspecting such a path fails with
/// `NotFound`, indistinguishable from a free name.
#[cfg(not(target_arch = "wasm32"))]
fn non_dir_ancestor(path: &Path) -> Option<PathBuf> {
    let mut ancestor = path.parent();
    while let Some(dir) = ancestor {
        match dir.metadata() {
            Ok(meta) => {
                return if meta.is_dir() { None } else { Some(dir.to_path_buf()) };
            }
            // A missing (or unreadable) ancestor does not block by itself: keep looking up.
            Err(_) => ancestor = dir.parent(),
        }
    }
    None
}

/// The first free variant of `path`: itself when it does not exist, otherwise `stem_1.ext`,
/// `stem_2.ext`, … (the extension, if any, stays last). The stem is shortened so the complete
/// candidate stays within 255 bytes, the common filesystem component limit.
///
/// A name the filesystem cannot inspect is never reported as free: `Err` comes back instead,
/// carrying the filesystem's own error for the candidate that could not be inspected, and for a
/// path whose extension alone leaves no room for a stem and suffix (no unique name can be made
/// to fit). An original path that cannot be inspected does not stop the search by itself: its
/// first numbered candidate is tried, and returned when that one is inspected and absent.
#[cfg(not(target_arch = "wasm32"))]
pub fn resolve_collision(path: &Path) -> std::io::Result<PathBuf> {
    if matches!(path_occupied(path), Ok(false)) {
        return Ok(path.to_path_buf());
    }
    let stem = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let ext = path.extension().map(|e| e.to_string_lossy().into_owned());
    for n in 1..=u32::MAX {
        let suffix = format!("_{n}");
        let ext_part = match &ext {
            Some(e) => format!(".{e}"),
            None => String::new(),
        };
        let avail = MAX_COMPONENT_BYTES
            .checked_sub(suffix.len() + ext_part.len())
            .filter(|&avail| avail > 0)
            .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::InvalidInput, "no unique name fits the component limit"))?;
        let stem = truncate_str_to_boundary(&stem, avail);
        let candidate = path.with_file_name(format!("{stem}{suffix}{ext_part}"));
        match path_occupied(&candidate) {
            Ok(false) => return Ok(candidate),
            Ok(true) => continue,
            // Cannot tell whether it exists: do not claim it is free, and stop instead of
            // retrying every number against an unreadable name. Hand back the filesystem's
            // own error rather than inventing a different failure.
            Err(e) => return Err(e),
        }
    }
    Err(std::io::Error::new(std::io::ErrorKind::AlreadyExists, "no free name among 2^32 candidates"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ctx() -> OutputNameContext {
        OutputNameContext {
            project: Some("My Project".into()),
            seq: Some("EP01".into()),
            res: Some("1920x1080".into()),
            fps: Some("30".into()),
            codec: Some("h264".into()),
            date: Some((2026, 12, 15)),
            time: Some((9, 5, 3)),
            counter: 7,
        }
    }

    #[test]
    fn every_token_renders() {
        let t = OutputNameTemplate::parse("{project}|{seq}|{res}|{fps}|{codec}|{date}|{time}|{counter}").unwrap();
        assert_eq!(t.render(&ctx()).unwrap(), "My Project_EP01_1920x1080_30_h264_2026-12-15_09-05-03_7");
        let t = OutputNameTemplate::parse(DEFAULT_OUTPUT_NAME_TEMPLATE).unwrap();
        assert_eq!(t.render(&ctx()).unwrap(), "My Project_EP01_1920x1080_30_007");
    }

    #[test]
    fn counter_padding_widths() {
        let c = ctx();
        assert_eq!(OutputNameTemplate::parse("{counter}").unwrap().render(&c).unwrap(), "7");
        assert_eq!(OutputNameTemplate::parse("{counter:03}").unwrap().render(&c).unwrap(), "007");
        assert_eq!(OutputNameTemplate::parse("{counter:05}").unwrap().render(&c).unwrap(), "00007");
        let big = OutputNameContext { counter: 12345, ..ctx() };
        assert_eq!(OutputNameTemplate::parse("{counter:03}").unwrap().render(&big).unwrap(), "12345", "width never truncates");
    }

    #[test]
    fn frame_rate_formatting() {
        let c = OutputNameContext::default().with_frame_rate(30, 1);
        assert_eq!(c.fps.as_deref(), Some("30"));
        let c = OutputNameContext::default().with_frame_rate(30000, 1001);
        assert_eq!(c.fps.as_deref(), Some("29.97"));
        let c = OutputNameContext::default().with_frame_rate(24000, 1001);
        assert_eq!(c.fps.as_deref(), Some("23.98"));
        let c = OutputNameContext::default().with_resolution(3840, 2160);
        assert_eq!(c.res.as_deref(), Some("3840x2160"));
    }

    #[test]
    fn illegal_characters_and_separators_are_sanitized() {
        let c = OutputNameContext { project: Some("a<b>c:d\"e/f\\g|h?i*j\u{1}k".into()), ..ctx() };
        let t = OutputNameTemplate::parse("{project}").unwrap();
        assert_eq!(t.render(&c).unwrap(), "a_b_c_d_e_f_g_h_i_j_k");
        // Non-ASCII names survive untouched.
        let c = OutputNameContext { project: Some("Ünïcodé プロジェクト".into()), ..ctx() };
        assert_eq!(t.render(&c).unwrap(), "Ünïcodé プロジェクト");
    }

    #[test]
    fn traversal_and_dot_names_cannot_escape() {
        assert_eq!(sanitize_file_name("../../etc/passwd"), "_.._etc_passwd");
        assert_eq!(sanitize_file_name(".."), "_");
        assert_eq!(sanitize_file_name("."), "_");
        assert_eq!(sanitize_file_name("..."), "_");
        assert_eq!(sanitize_file_name(" ..hidden.. "), "hidden");
        assert_eq!(sanitize_file_name("name."), "name");
        // Through a template, too: separators in values become underscores.
        let c = OutputNameContext { project: Some("../evil".into()), ..ctx() };
        let t = OutputNameTemplate::parse("{project}").unwrap();
        let name = t.render(&c).unwrap();
        assert!(!name.contains(['/', '\\']) && !name.starts_with('.'), "{name}");
        #[cfg(not(target_arch = "wasm32"))]
        {
            let dir = craft_media_testkit::private_dir("name-tokens-path");
            let path = t.render_path(&c, &dir, "mp4").unwrap();
            assert_eq!(path.parent(), Some(dir.as_path()));
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    #[test]
    fn windows_reserved_names_are_prefixed() {
        assert_eq!(sanitize_file_name("CON"), "_CON");
        assert_eq!(sanitize_file_name("con.txt"), "_con.txt");
        assert_eq!(sanitize_file_name("COM1"), "_COM1");
        assert_eq!(sanitize_file_name("lpt9"), "_lpt9");
        assert_eq!(sanitize_file_name("console"), "console", "only the exact base name is reserved");
        // Windows ignores trailing spaces before the extension when recognizing a device.
        assert_eq!(sanitize_file_name("CON .txt"), "_CON .txt");
        assert_eq!(sanitize_file_name("con .mp4"), "_con .mp4");
        assert_eq!(sanitize_file_name("CONN .txt"), "CONN .txt", "trimming does not invent a reserved base");
        // The superscript device names are reserved too, extensions included.
        assert_eq!(sanitize_file_name("COM\u{00B9}"), "_COM\u{00B9}");
        assert_eq!(sanitize_file_name("com\u{00B2}.txt"), "_com\u{00B2}.txt");
        assert_eq!(sanitize_file_name("LPT\u{00B3}"), "_LPT\u{00B3}");
    }

    #[test]
    fn reserved_names_are_rechecked_after_truncation_and_trimming() {
        // 201 bytes: the trailing `x` keeps this from reading as `CON` at first; truncation
        // removes it and the trailing-space trim then exposes the reserved name.
        let raw = format!("CON{}x", " ".repeat(197));
        assert_eq!(sanitize_file_name(&raw), "_CON");
    }

    #[test]
    fn missing_and_empty_values_are_errors() {
        let t = OutputNameTemplate::parse("{project}_{codec}").unwrap();
        let c = OutputNameContext { project: Some("x".into()), ..Default::default() };
        assert!(matches!(t.render(&c), Err(Error::MissingValue("codec"))));
        let c = OutputNameContext { project: Some(String::new()), codec: Some("h264".into()), ..Default::default() };
        assert!(matches!(t.render(&c), Err(Error::MissingValue("project"))));
    }

    #[test]
    fn malformed_templates_are_rejected_at_parse_time() {
        for bad in [
            "",
            "  ",
            "{unknown}",
            "{project",
            "project}",
            "{}",
            "{counter:}",
            "{counter:0000}",
            "{counter:x}",
            "{project:03}",
            "{project:00}",
            "{project:000}",
            "{pro{ject}",
            "{ counter}",
        ] {
            assert!(OutputNameTemplate::parse(bad).is_err(), "accepted {bad:?}");
        }
        // Escaped braces are literal.
        let t = OutputNameTemplate::parse("{{project}}").unwrap();
        assert_eq!(t.render(&ctx()).unwrap(), "{project}");
    }

    #[test]
    fn extension_handling() {
        let t = OutputNameTemplate::parse("{project}").unwrap();
        let c = OutputNameContext { project: Some("clip".into()), ..Default::default() };
        assert_eq!(t.render_with_extension(&c, "mp4").unwrap(), "clip.mp4");
        assert_eq!(t.render_with_extension(&c, ".mp4").unwrap(), "clip.mp4");
        assert_eq!(t.render_with_extension(&c, "").unwrap(), "clip");
        assert_eq!(t.render_with_extension(&c, "m/p4").unwrap(), "clip.m_p4");
        // The length cap applies to the complete name: a max-length base is shortened to make
        // room for the extension, and an extension that leaves no room at all is an error.
        let long_c = OutputNameContext { project: Some("a".repeat(MAX_NAME_BYTES)), ..Default::default() };
        let ext = "b".repeat(60);
        let name = t.render_with_extension(&long_c, &ext).unwrap();
        assert_eq!(name.len(), MAX_NAME_BYTES, "{name}");
        assert!(name.ends_with(&ext), "{name}");
        assert!(t.render_with_extension(&long_c, &"b".repeat(MAX_NAME_BYTES)).is_err(), "extension alone busts the cap");
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn collisions_get_a_numeric_suffix_before_the_extension() {
        let dir = craft_media_testkit::private_dir("name-tokens-collision");
        let path = dir.join("clip.mp4");
        assert_eq!(resolve_collision(&path).unwrap(), path);
        std::fs::write(&path, b"x").unwrap();
        assert_eq!(resolve_collision(&path).unwrap(), dir.join("clip_1.mp4"));
        std::fs::write(dir.join("clip_1.mp4"), b"x").unwrap();
        assert_eq!(resolve_collision(&path).unwrap(), dir.join("clip_2.mp4"));
        // No extension: the suffix goes at the end.
        let bare = dir.join("clip");
        std::fs::write(&bare, b"x").unwrap();
        assert_eq!(resolve_collision(&bare).unwrap(), dir.join("clip_1"));
        // Through the template API.
        let t = OutputNameTemplate::parse("{project}").unwrap();
        let c = OutputNameContext { project: Some("clip".into()), ..Default::default() };
        assert_eq!(t.render_unique_path(&c, &dir, "mp4").unwrap(), dir.join("clip_2.mp4"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn long_names_are_capped_without_splitting_characters() {
        let long = "é".repeat(300);
        let name = sanitize_file_name(&long);
        assert!(name.len() <= MAX_NAME_BYTES, "{}", name.len());
        assert!(name.is_char_boundary(name.len()));
        // Unaligned cut: byte 200 falls inside an `é` here, so truncating at the cap must walk
        // back to a boundary instead of panicking.
        let unaligned = format!("a{}", "é".repeat(300));
        let name = sanitize_file_name(&unaligned);
        assert!(name.len() <= MAX_NAME_BYTES, "{}", name.len());
        assert!(name.is_char_boundary(name.len()));
        assert_eq!(name.len(), MAX_NAME_BYTES - 1, "cut walked back one byte: {}", name.len());
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn dangling_symlinks_and_long_stems_collide_safely() {
        let dir = craft_media_testkit::private_dir("name-tokens-collision-long");
        // A dangling symlink occupies its name even though following it finds nothing.
        #[cfg(windows)]
        let created = std::os::windows::fs::symlink_file(dir.join("missing-target"), dir.join("clip.mp4"));
        #[cfg(unix)]
        let created = std::os::unix::fs::symlink(dir.join("missing-target"), dir.join("clip.mp4"));
        if created.is_ok() {
            assert_eq!(resolve_collision(&dir.join("clip.mp4")).unwrap(), dir.join("clip_1.mp4"), "dangling symlink counts as occupied");
        }
        // A 255-byte component still gets a usable numbered candidate within the limit.
        let long_stem = "a".repeat(251);
        let long_path = dir.join(format!("{long_stem}.mp4"));
        std::fs::write(&long_path, b"x").unwrap();
        let resolved = resolve_collision(&long_path).unwrap();
        let component = resolved.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        assert!(component.len() <= 255, "{} bytes: {component}", component.len());
        assert_eq!(resolved, dir.join(format!("{}_1.mp4", "a".repeat(249))));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn collision_candidates_respect_the_component_limit() {
        let dir = craft_media_testkit::private_dir("name-tokens-collision-limit");
        // stem_1.mp4 is exactly 255 bytes: the stem keeps just enough room for the suffix
        // and the extension.
        let stem = "a".repeat(249);
        let path = dir.join(format!("{stem}.mp4"));
        std::fs::write(&path, b"x").unwrap();
        let resolved = resolve_collision(&path).unwrap();
        let component = resolved.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        assert_eq!(component.len(), 255, "{} bytes: {component}", component.len());
        assert_eq!(resolved, dir.join(format!("{stem}_1.mp4")));
        // A 255-byte component whose extension leaves no room for the stem and suffix is
        // refused: the base path comes back instead of an uncreatable candidate.
        let ext = "x".repeat(253);
        let huge = dir.join(format!("a.{ext}"));
        std::fs::write(&huge, b"x").unwrap();
        assert!(resolve_collision(&huge).is_err(), "no candidate can fit");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn unreadable_names_are_not_reported_free() {
        let dir = craft_media_testkit::private_dir("name-tokens-collision-unreadable");
        // A component over the filesystem limit cannot be inspected (ENAMETOOLONG on Unix,
        // an invalid-name error on Windows): that is not "free", so the path must not come
        // back as if it were available.
        let overlong = dir.join(format!("{}.mp4", "a".repeat(300)));
        // The original cannot be inspected, but its shortened first candidate can, and is
        // absent: that candidate is returned (not the overlong path as if it were free).
        let resolved = resolve_collision(&overlong).unwrap();
        assert_ne!(resolved, overlong);
        assert!(resolved.file_name().map(|n| n.len() <= 255).unwrap_or(false), "{resolved:?}");
        let meta = resolved.symlink_metadata();
        assert!(
            matches!(&meta, Err(e) if e.kind() == std::io::ErrorKind::NotFound),
            "the returned candidate must be inspectable and absent: {resolved:?} {meta:?}"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A path through a regular file can never exist, and Windows reports its leaf as
    /// `NotFound` just like a free name: the resolver must not hand it back as available.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_file_ancestor_is_not_a_free_name() {
        let dir = craft_media_testkit::private_dir("name-tokens-ancestor-file");
        let blocker = dir.join("blocker.txt");
        std::fs::write(&blocker, b"x").unwrap();
        let path = blocker.join("clip.mp4");
        let err = resolve_collision(&path).expect_err("a path through a file is never free");
        assert_eq!(err.kind(), std::io::ErrorKind::NotADirectory, "the failure category is kept: {err}");
        let t = OutputNameTemplate::parse("{project}").unwrap();
        let c = OutputNameContext { project: Some("clip".into()), ..Default::default() };
        assert!(t.render_unique_path(&c, &blocker, "mp4").is_err(), "the template API propagates the failure");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A numbered candidate that cannot be inspected is an error, not a resolved name: neither
    /// the plain resolver nor the template API may hand it back as available. The directory
    /// itself is uninspectable, so shortening the file's stem cannot make a candidate readable.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn an_uninspectable_candidate_is_an_error_not_a_resolved_name() {
        let dir = craft_media_testkit::private_dir("name-tokens-candidate-unreadable");
        // An invalid name character on Windows; over the component limit on Unix.
        #[cfg(windows)]
        let unreadable_dir = dir.join("<locked>");
        #[cfg(unix)]
        let unreadable_dir = dir.join("a".repeat(300));
        let path = unreadable_dir.join("clip.mp4");
        assert!(path.symlink_metadata().is_err());
        assert!(resolve_collision(&path).is_err(), "an uninspectable candidate is never reported as free");
        let t = OutputNameTemplate::parse("{project}").unwrap();
        let c = OutputNameContext { project: Some("clip".into()), ..Default::default() };
        assert!(t.render_unique_path(&c, &unreadable_dir, "mp4").is_err(), "the template API propagates the failure");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
