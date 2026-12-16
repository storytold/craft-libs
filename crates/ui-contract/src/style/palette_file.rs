//! A user palette file: `$XDG_CONFIG_HOME/<app>/theme.json`, read in release builds as overrides on top of an app's
//! own tokens.
//!
//! The file maps token names (an app's own field names) to `"#rrggbb"`, `"#rrggbbaa"` or numbers:
//!
//! ```json
//! { "accent": "#5dffb0", "panel": "#050c0b", "corner_radius": 6 }
//! ```
//!
//! The helper owns the format, the parsing, the reports and the contrast guard. It knows no token names: an app
//! implements [`PaletteTokens`] for its own tokens struct (there is no shared token struct), lists the pairs that
//! must stay readable as [`ContrastPair`]s, and keeps a [`PaletteWatcher`] that hands back fresh tokens when the
//! file appears, changes or goes away.
//!
//! Rules:
//!
//! - A missing file, an empty file or `{}` change nothing.
//! - A file that is not a JSON object is ignored as a whole and reported in [`Report::file_error`].
//! - An unknown key is reported and ignored. A value of the wrong kind (a number for a colour, `#rgb`, a name, a
//!   boolean, `null`) is reported and ignored; the rest of the file still applies.
//! - A colour is `#rrggbb` or `#rrggbbaa`, upper or lower case. `#rgb` is not accepted.
//! - Contrast is checked per pair on the colours' RGB (alpha is ignored, as in WCAG). When an override makes a pair
//!   fall below its minimum and below the ratio the app's own tokens had, every override of that pair's colours is
//!   dropped (the app's value stays) and a [`WarningKind::Contrast`] names each one. Other keys still apply. A pair
//!   the app's own tokens already miss is only rejected when an override makes it worse.
//! - A file larger than [`MAX_BYTES`] is not read.
//!
//! Reading the file and watching it are not available on wasm32.

use craft_theme::{Rgba, contrast_ratio};
use serde_json::Value as Json;

/// The least contrast ratio of text on its background (WCAG 2 AA).
pub const TEXT_MIN: f64 = 4.5;
/// The least contrast ratio of a glyph or other non-text mark on its background (WCAG 2 non-text).
pub const GLYPH_MIN: f64 = 3.0;
/// The largest palette file read, in bytes. A larger file is reported and ignored.
pub const MAX_BYTES: u64 = 64 * 1024;

/// A value from the file, for the app to store in the token the key names.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Value {
    /// `"#rrggbb"` (opaque) or `"#rrggbbaa"`.
    Color(Rgba),
    /// A JSON number.
    Number(f64),
}

/// What an app's tokens did with one key and value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Set {
    /// The token took the value.
    Applied,
    /// The tokens have no token of that name.
    Unknown,
    /// The tokens have that token, but not of this kind (a number for a colour, or the reverse), or the value is out
    /// of its range.
    Invalid,
}

/// An app's tokens, as the palette file sees them. Implement it on the app's own struct; keys are its field names.
pub trait PaletteTokens {
    /// Stores `value` in the token named `key`, or says why it did not.
    fn set(&mut self, key: &str, value: Value) -> Set;

    /// The current value of the colour token `key`, or `None` when `key` is no colour token. It is read for the
    /// contrast pairs and to put an app's own value back when an override is rejected.
    fn color(&self, key: &str) -> Option<Rgba>;
}

/// Two colour tokens that must stay readable against each other.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ContrastPair {
    /// The foreground token (text or glyph).
    pub fg: &'static str,
    /// The background token it sits on.
    pub bg: &'static str,
    /// The least WCAG 2 contrast ratio: [`TEXT_MIN`] or [`GLYPH_MIN`], or another the app holds itself to.
    pub min: f64,
}

impl ContrastPair {
    /// Text on a background: at least [`TEXT_MIN`] (4.5:1).
    pub const fn text(fg: &'static str, bg: &'static str) -> Self {
        Self { fg, bg, min: TEXT_MIN }
    }

    /// A glyph or other mark on a background: at least [`GLYPH_MIN`] (3:1).
    pub const fn glyph(fg: &'static str, bg: &'static str) -> Self {
        Self { fg, bg, min: GLYPH_MIN }
    }
}

/// Why a key of the file was not applied.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum WarningKind {
    /// The tokens have no token of that name.
    UnknownKey,
    /// The value is not a colour or number, is not the kind the token takes, or is out of its range.
    InvalidValue,
    /// Applying the value would put the pair of `key` and `other` at `ratio`, below `min`, and worse than the app's
    /// own tokens; the app's value stays.
    Contrast {
        /// The other token of the pair.
        other: String,
        /// The ratio the override would give.
        ratio: f64,
        /// The pair's minimum.
        min: f64,
    },
}

/// A key of the file that was not applied, and why.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct Warning {
    /// The key as written in the file.
    pub key: String,
    /// Why it was not applied.
    pub kind: WarningKind,
}

impl std::fmt::Display for Warning {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match &self.kind {
            WarningKind::UnknownKey => write!(f, "unknown key \"{}\" ignored", self.key),
            WarningKind::InvalidValue => write!(f, "invalid value for \"{}\" ignored", self.key),
            WarningKind::Contrast { other, ratio, min } => {
                write!(f, "\"{}\" ignored: {ratio:.2}:1 against \"{other}\" is below {min}:1", self.key)
            }
        }
    }
}

/// What reading a palette file did.
#[derive(Clone, Debug, Default, PartialEq)]
#[non_exhaustive]
pub struct Report {
    /// The keys that were applied, in file order of the JSON object (sorted by key).
    pub applied: Vec<String>,
    /// The keys that were not applied.
    pub warnings: Vec<Warning>,
    /// Set when the whole file was ignored: it could not be read, was too large or was not a JSON object.
    pub file_error: Option<String>,
}

impl Report {
    /// Whether anything in the file was refused.
    pub fn has_problems(&self) -> bool {
        self.file_error.is_some() || !self.warnings.is_empty()
    }

    /// Writes each problem to the log as a warning. `source` names the file, for the reader of the log.
    pub fn log(&self, source: &str) {
        if let Some(error) = &self.file_error {
            log::warn!("palette file {source} ignored: {error}");
        }
        for warning in &self.warnings {
            log::warn!("palette file {source}: {warning}");
        }
    }
}

/// An override that was applied, with the value it replaced.
struct Applied {
    key: String,
    /// The colour the app's tokens held before, when `key` is a colour token.
    base: Option<Rgba>,
}

/// Applies the overrides in `text` (the contents of a palette file) to `tokens`, then drops those that break one of
/// `pairs`. Never fails: whatever cannot apply is in the report.
pub fn apply<T: PaletteTokens>(tokens: &mut T, text: &str, pairs: &[ContrastPair]) -> Report {
    let mut report = Report::default();
    let map = match serde_json::from_str::<Json>(text) {
        Ok(Json::Object(map)) => map,
        Ok(_) => {
            report.file_error = Some("the file is not a JSON object".to_owned());
            return report;
        }
        Err(error) => {
            report.file_error = Some(format!("not valid JSON: {error}"));
            return report;
        }
    };
    let mut applied: Vec<Applied> = Vec::new();
    for (key, json) in &map {
        let Some(value) = value_of(json) else {
            report.warnings.push(Warning { key: key.clone(), kind: WarningKind::InvalidValue });
            continue;
        };
        let base = tokens.color(key);
        match tokens.set(key, value) {
            Set::Applied => applied.push(Applied { key: key.clone(), base }),
            Set::Unknown => report.warnings.push(Warning { key: key.clone(), kind: WarningKind::UnknownKey }),
            Set::Invalid => report.warnings.push(Warning { key: key.clone(), kind: WarningKind::InvalidValue }),
        }
    }
    reject_low_contrast(tokens, pairs, &mut applied, &mut report);
    report.applied = applied.into_iter().map(|a| a.key).collect();
    report
}

/// A JSON value as a palette value, or `None` when it is neither a `#rrggbb[aa]` string nor a number.
fn value_of(json: &Json) -> Option<Value> {
    match json {
        // Hex digits only: the byte parser also takes a sign (`#+5+5+5`), which the format does not allow.
        Json::String(s) if s.strip_prefix('#').is_some_and(|hex| hex.bytes().all(|b| b.is_ascii_hexdigit())) => Rgba::from_hex(s).map(Value::Color),
        Json::String(_) => None,
        Json::Number(n) => n.as_f64().filter(|n| n.is_finite()).map(Value::Number),
        _ => None,
    }
}

/// Puts the app's own colour back for every override of a pair that the overrides pushed below its minimum, until
/// every pair holds. Each pass drops at least one override, so it ends.
fn reject_low_contrast<T: PaletteTokens>(tokens: &mut T, pairs: &[ContrastPair], applied: &mut Vec<Applied>, report: &mut Report) {
    loop {
        let base_of = |tokens: &T, applied: &[Applied], key: &str| match applied.iter().find(|a| a.key == key) {
            Some(a) => a.base,
            None => tokens.color(key),
        };
        let mut failing = None;
        for pair in pairs {
            if !applied.iter().any(|a| a.key == pair.fg || a.key == pair.bg) {
                continue;
            }
            let (Some(fg), Some(bg)) = (tokens.color(pair.fg), tokens.color(pair.bg)) else { continue };
            let ratio = contrast_ratio(fg, bg);
            if ratio >= pair.min {
                continue;
            }
            let was = match (base_of(tokens, applied, pair.fg), base_of(tokens, applied, pair.bg)) {
                (Some(f), Some(b)) => contrast_ratio(f, b),
                _ => f64::INFINITY,
            };
            if ratio < was {
                failing = Some((*pair, ratio));
                break;
            }
        }
        let Some((pair, ratio)) = failing else { return };
        for (key, other) in [(pair.fg, pair.bg), (pair.bg, pair.fg)] {
            let Some(at) = applied.iter().position(|a| a.key == key) else { continue };
            let entry = applied.remove(at);
            if let Some(base) = entry.base {
                tokens.set(key, Value::Color(base));
            }
            report.warnings.push(Warning { key: entry.key, kind: WarningKind::Contrast { other: other.to_owned(), ratio, min: pair.min } });
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
pub use watch::{PaletteWatcher, Source, config_home, palette_path};

#[cfg(not(target_arch = "wasm32"))]
mod watch {
    use std::io::Read;
    use std::path::{Path, PathBuf};
    use std::time::{Duration, Instant, SystemTime};

    use super::{ContrastPair, MAX_BYTES, PaletteTokens, Report, apply};

    /// `$XDG_CONFIG_HOME`, or `~/.config` when it is unset, empty or not absolute.
    pub fn config_home() -> Option<PathBuf> {
        let xdg = std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).filter(|p| p.is_absolute());
        xdg.or_else(|| std::env::var_os("HOME").filter(|h| !h.is_empty()).map(|h| PathBuf::from(h).join(".config")))
    }

    /// `<config home>/<app>/theme.json`, where `app` is the folder the app keeps its preferences in (`wordcraft`).
    pub fn palette_path(app: &str) -> Option<PathBuf> {
        Some(config_home()?.join(app).join("theme.json"))
    }

    /// What the file holds now, after a change.
    #[derive(Clone, Debug, PartialEq, Eq)]
    pub enum Source {
        /// The file's text.
        Text(String),
        /// The file is gone (or never was, after it had been there).
        Missing,
        /// The file could not be read, or is larger than [`MAX_BYTES`]; the message says why.
        Unreadable(String),
    }

    /// Polls a palette file's modification time and size and says when it changed, at most once per interval.
    ///
    /// The first poll reports the file when it exists; a file that never exists is never reported.
    #[derive(Debug)]
    pub struct PaletteWatcher {
        path: PathBuf,
        interval: Duration,
        next_check: Option<Instant>,
        stamp: Option<(SystemTime, u64)>,
        /// The last problem reported (unreadable file or failed stat); the same problem is not reported again, and a
        /// file that failed to read is read again at the next check even when its stamp has not changed.
        error: Option<String>,
        /// Set by [`reapply`](Self::reapply): the next check ignores the interval and reports the file as changed.
        force: bool,
    }

    impl PaletteWatcher {
        /// The check interval: one stat of one file per second.
        pub const INTERVAL: Duration = Duration::from_secs(1);

        /// Watches `path`.
        pub fn new(path: impl Into<PathBuf>) -> Self {
            Self { path: path.into(), interval: Self::INTERVAL, next_check: None, stamp: None, error: None, force: false }
        }

        /// Watches the palette file of `app` (see [`palette_path`]), or `None` when there is no home folder.
        pub fn for_app(app: &str) -> Option<Self> {
            palette_path(app).map(Self::new)
        }

        /// The file watched.
        pub fn path(&self) -> &Path {
            &self.path
        }

        /// Checks the file when the interval since the last check has passed, and returns its new content when its
        /// modification time or size differs from the last check.
        pub fn poll_at(&mut self, now: Instant) -> Option<Source> {
            let force = std::mem::take(&mut self.force);
            if force {
                self.stamp = None;
                self.error = None;
            } else if self.next_check.is_some_and(|next| now < next) {
                return None;
            }
            self.next_check = Some(now + self.interval);
            let stamp = match std::fs::metadata(&self.path) {
                Ok(m) if m.is_file() => m.modified().ok().map(|modified| (modified, m.len())),
                Ok(_) => None,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
                Err(error) => {
                    let message = error.to_string();
                    if self.error.as_deref() == Some(message.as_str()) {
                        return None;
                    }
                    self.stamp = None;
                    self.error = Some(message.clone());
                    return Some(Source::Unreadable(message));
                }
            };
            let unchanged = stamp == self.stamp;
            if unchanged && self.error.is_none() && !force {
                return None;
            }
            self.stamp = stamp;
            let Some((_, len)) = stamp else {
                self.error = None;
                return Some(Source::Missing);
            };
            let source = read(&self.path, len);
            if let Source::Unreadable(message) = &source {
                if unchanged && self.error.as_deref() == Some(message.as_str()) {
                    return None;
                }
                self.error = Some(message.clone());
            } else {
                self.error = None;
            }
            Some(source)
        }

        /// Call after the app changes preset: the next [`update`](Self::update) (or [`reload`](Self::reload)) rebuilds
        /// the tokens from the given preset closure and re-applies the file, or returns the preset alone when there
        /// is no file, even when the file is unchanged. It does not wait for the check interval.
        pub fn reapply(&mut self) {
            self.force = true;
        }

        /// [`poll_at`](Self::poll_at) and, on a change, the tokens `preset` builds with the file's overrides applied.
        /// `preset` builds the app's own tokens for the selected preset and must not look at the file: a removed
        /// file, and a file with fewer overrides than before, give the preset back. A file that is unreadable gives
        /// the preset and a [`Report::file_error`].
        pub fn reload<T: PaletteTokens>(&mut self, now: Instant, preset: impl FnOnce() -> T, pairs: &[ContrastPair]) -> Option<(T, Report)> {
            let source = self.poll_at(now)?;
            let mut tokens = preset();
            let report = match source {
                Source::Text(text) => apply(&mut tokens, &text, pairs),
                Source::Missing => Report::default(),
                Source::Unreadable(error) => Report { file_error: Some(error), ..Report::default() },
            };
            Some((tokens, report))
        }

        /// [`reload`](Self::reload) once per frame: keeps the UI waking up for the next check, logs what the file
        /// got wrong and requests a repaint when the tokens changed. Store the tokens it returns.
        pub fn update<T: PaletteTokens>(&mut self, ctx: &egui::Context, preset: impl FnOnce() -> T, pairs: &[ContrastPair]) -> Option<(T, Report)> {
            ctx.request_repaint_after(self.interval);
            let (tokens, report) = self.reload(Instant::now(), preset, pairs)?;
            report.log(&self.path.display().to_string());
            ctx.request_repaint();
            Some((tokens, report))
        }
    }

    fn read(path: &Path, len: u64) -> Source {
        if len > MAX_BYTES {
            return Source::Unreadable(format!("larger than {MAX_BYTES} bytes"));
        }
        let mut text = String::new();
        let read = std::fs::File::open(path).and_then(|file| file.take(MAX_BYTES + 1).read_to_string(&mut text));
        match read {
            Err(error) => Source::Unreadable(error.to_string()),
            Ok(_) if text.len() as u64 > MAX_BYTES => Source::Unreadable(format!("larger than {MAX_BYTES} bytes")),
            Ok(_) => Source::Text(text),
        }
    }
}
