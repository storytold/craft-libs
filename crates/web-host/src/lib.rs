//! The host messages between a Craft app's web build and the page that hosts it: one contract for
//! the whole family (storytold/craft-libs#358), so each app's bridge is a few calls instead of its
//! own copy.
//!
//! Messages are plain objects with a `type` of `<app>:<kind>` (`cadcraft:open`):
//!
//! | Kind | Direction | Fields |
//! |---|---|---|
//! | `ready` | app → host | `version`, `appVersion?`, `file?` (`true`: it reads a `File`/`Blob` in slices), `chrome?` (the [`ChromeValue`]s it honours) |
//! | `host` | host → app | `version`, `handoff?` (`true`: the host routes hand-offs), `export?` (`true`: it saves copies separately) |
//! | `open` | host → app | `name?`, and `bytes` or `file` + `size` |
//! | `attach-pdf` | host → app | `name`, `bytes`, `page` (from 1), `insertion` (`[x, y, z]`), `width`, `height` in drawing units |
//! | `fonts` | host → app | `indexes`: 1 to [`MAX_FONT_INDEXES`] entries, each `{bytes}` or `{url, sha256}` (see [`FontIndex`]) |
//! | `save` | app → host | `name`, `bytes`, `id?`, `saveAs?`, `export?` |
//! | `saved` | host → app | `id` |
//! | `dirty` | app → host | `dirty` |
//! | `failed` | app → host | `error`, `id?` |
//! | `handoff` | app → host | `name`, and `bytes` or `file` + `size` |
//! | `handoff-done` | host → app | `name`, `app` |
//!
//! `fonts` hands the app font indexes in craft-font-index format (RFC-0034, storytold/craft-libs#2331).
//! The host is trusted (RFC-0034 section 7). Its message is plain data, as structured clone gives in
//! parent mode: arrays, objects, strings, `ArrayBuffer`, `Uint8Array`. A page host that passes an
//! object with getters, a `Proxy`, a subclass or a view of the app's own memory is outside the
//! contract, and the bridge promises nothing for it. The host's sending `fonts` is its consent to
//! fetch from those indexes; a script able to run in the host page (page mode) or the app's frame
//! (parent mode) can dispatch one too, and a document and the app's command channel give no way to.
//! The bridge only catches honest mistakes, as it does for `open`, and does not parse an index or a
//! URL: the app checks each index itself (`craft-font-store`'s `Index::from_host_bytes`) and
//! takes the whole list or none of it. A list the bridge refuses is refused whole:
//! `web::Message::Fonts` carries the [`FontsProblem`] in place of the indexes, and the app reports it
//! with `failed` (no `id`; the error starts `fonts:`, and an app starts its own fonts refusals with
//! `fonts:` too) and keeps the set it had. An app that does not handle `fonts` ignores it, so silence
//! tells the host nothing. A host sends `fonts` after `ready`, and again after every `ready`: a
//! reloaded app starts with no host set, and a `fonts` sent before the app listens is lost.
//! Each `fonts` message replaces the host's set: a host adds an index by sending the whole set
//! again, and an index it leaves out is gone. An app applies sets in the order they arrive: a later
//! accepted set replaces an earlier one, and a refused one changes nothing. A host that transfers
//! `bytes` gives the buffer up, so it keeps its own copy if it may send the set again. In page mode
//! `bytes` come from the app page's own realm (an `ArrayBuffer` from another frame is not one).
//! An app's own errors about a document never start `fonts:`, so a host can tell the two apart.
//!
//! A host answers `saved` only for a `save` that carries an `id`; an app that sends none treats a
//! save as done once it is posted. Fields marked `?` are optional, so the bridges shipped before
//! this crate already speak version 1. Those bridges put the app's own release in `ready`'s
//! `version` (`"0.14.0"`): a host treats any `version` it doesn't know as `"1"`.
//!
//! The app is hosted when its URL has `?host=parent` (framed by a same-origin page: messages go
//! through `postMessage`) or its canvas has `data-host="page"` (the page runs it directly:
//! messages are `CustomEvent`s on the canvas, the fields in `detail`). This module is the contract
//! itself and builds everywhere; `link` carries bounded app text between windows on every target,
//! and `popup` (wasm32 only) connects windows over same-origin `postMessage`.
//! `web` (wasm32 only) is the bridge an app's web shell calls, and
//! `files` (wasm32 only) is the `craft_host::Files` service of a web build, whose Save and Save As go to
//! the page through that bridge when one hosts the app, and whose copies (Save a Copy, Export) and other non-Save intents go
//! to it only when the host advertised `export` in its `host` message, and download otherwise.
//! In page mode, each newly mounted canvas needs its own `host` reply with `export: true`.
//!
//! A host that owns the files can hide the app's title bar and File tab with `?chrome=none|notitlebar|nofiletab`
//! or `data-chrome` on the canvas ([`Chrome`]); the app lists the values it honours in `ready`'s `chrome`.

#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;

#[cfg(target_arch = "wasm32")]
pub mod files;
pub mod link;
#[cfg(target_arch = "wasm32")]
pub mod popup;
#[cfg(target_arch = "wasm32")]
pub mod web;

/// The contract version an app reports in `ready` and a host in `host`. It changes only when a
/// field changes meaning; new optional fields keep it.
pub const VERSION: &str = "1";

/// Longest file name taken from a host or put in a message, in characters.
pub const MAX_NAME_CHARS: usize = 255;

/// The most indexes one `fonts` message may carry.
pub const MAX_FONT_INDEXES: usize = 16;

/// The most bytes one index's `bytes` may hold (the size `craft-font-store` reads an index up to).
pub const MAX_FONT_INDEX_BYTES: usize = 32 << 20;

/// The longest index URL taken, in bytes: `craft-font-store`'s bound for a string (`MAX_STR`).
pub const MAX_FONT_INDEX_URL_BYTES: usize = 1024;

/// A font index a host gives: the constructors check the shape, and the app parses it and refuses a
/// bad one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FontIndex {
    /// An index in craft-font-index format (JSON or gzipped JSON), at most [`MAX_FONT_INDEX_BYTES`].
    Bytes(Vec<u8>),
    /// An index to fetch: an `https` URL and the lowercase hex sha256 of the file there.
    Url { url: String, sha256: String },
}

/// Why a `fonts` message is refused. The whole message is: nothing is taken from it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FontsProblem {
    /// `indexes` is missing or not an array.
    NotAList,
    /// `indexes` is empty: a host gives one or more indexes.
    NoIndexes,
    /// More than [`MAX_FONT_INDEXES`] entries.
    TooMany,
    /// An entry that is not an object with exactly one of `bytes` and `url`: neither, `{bytes, url}`,
    /// `{bytes, sha256}`, or a `bytes` that is neither an `ArrayBuffer` nor a `Uint8Array` (in page
    /// mode one from the app page's own realm). A field
    /// that is `undefined` or `null` counts as absent.
    BadEntry,
    /// `bytes` that are empty, were transferred away (a detached buffer reads as empty), or can no
    /// longer be read when the app copies them (a view its resizable buffer shrank past).
    NoBytes,
    /// `bytes` over [`MAX_FONT_INDEX_BYTES`], or more than the app's memory can hold.
    TooLarge,
    /// A `url` that is not a string, is not lowercase `https://` with something after it, is over
    /// [`MAX_FONT_INDEX_URL_BYTES`], or holds a control character, whitespace or `\`. The bridge does
    /// not parse the URL: one the browser refuses fails when the app fetches it, which the app
    /// reports as `failed`.
    BadUrl,
    /// A `sha256` that is missing (`{url}` alone: it is required with `url`), not a string, or not 64
    /// lowercase hex digits.
    BadSha256,
}

impl std::fmt::Display for FontsProblem {
    /// The reason, as an app puts it in `failed`: it starts `fonts:`, so a host can tell a refused
    /// list from a failed document.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "fonts: {}",
            match self {
                Self::NotAList => "`indexes` is missing or is not a list of font indexes".to_string(),
                Self::NoIndexes => "`indexes` is empty: give one or more font indexes".to_string(),
                Self::TooMany => format!("`indexes` has more than {MAX_FONT_INDEXES} entries"),
                Self::BadEntry => "an index is `{bytes}` or `{url, sha256}`, one of them, where `bytes` is an ArrayBuffer or Uint8Array".to_string(),
                Self::NoBytes => "an index's `bytes` are empty, were transferred away, or can no longer be read".to_string(),
                Self::TooLarge => format!("an index's `bytes` is over {} MiB, or more than the app's memory can hold", MAX_FONT_INDEX_BYTES >> 20),
                Self::BadUrl => format!(
                    "an index's `url` is a lowercase https:// URL string with something after https://, of at most {MAX_FONT_INDEX_URL_BYTES} bytes, without whitespace, control characters or backslashes"
                ),
                Self::BadSha256 => "an index's `sha256` is required with `url`: 64 lowercase hexadecimal digits".to_string(),
            }
        )
    }
}

impl FontIndex {
    /// An index by its bytes; refuses empty bytes and bytes over [`MAX_FONT_INDEX_BYTES`]. A caller
    /// checks the length before it copies them.
    pub fn from_bytes(bytes: Vec<u8>) -> Result<Self, FontsProblem> {
        check_font_index_len(bytes.len())?;
        Ok(Self::Bytes(bytes))
    }

    /// An index by its `https` URL and the sha256 of the file there; the URL is judged first.
    pub fn from_url(url: &str, sha256: &str) -> Result<Self, FontsProblem> {
        check_font_index_url(url, sha256)?;
        Ok(Self::Url { url: url.to_string(), sha256: sha256.to_string() })
    }
}

/// Refuse a URL and sha256 that [`FontIndex::from_url`] would refuse, without building the value.
pub(crate) fn check_font_index_url(url: &str, sha256: &str) -> Result<(), FontsProblem> {
    let lowercase_https = url.strip_prefix("https://").is_some_and(|rest| !rest.is_empty());
    if !lowercase_https || url.len() > MAX_FONT_INDEX_URL_BYTES || url.chars().any(|c| c.is_control() || c.is_whitespace() || c == '\\') {
        return Err(FontsProblem::BadUrl);
    }
    if sha256.len() != 64 || !sha256.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)) {
        return Err(FontsProblem::BadSha256);
    }
    Ok(())
}

/// Refuse an index of `len` bytes that is empty or over [`MAX_FONT_INDEX_BYTES`], before it is copied.
pub(crate) fn check_font_index_len(len: usize) -> Result<(), FontsProblem> {
    if len == 0 {
        Err(FontsProblem::NoBytes)
    } else if len > MAX_FONT_INDEX_BYTES {
        Err(FontsProblem::TooLarge)
    } else {
        Ok(())
    }
}

/// How a page hosts the app.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// `?host=parent`: a same-origin page frames the app; messages go through `postMessage`.
    Parent,
    /// `data-host="page"` on the app's canvas: the page runs the app itself; messages are
    /// `CustomEvent`s on the canvas.
    Page,
}

impl Mode {
    /// The mode for a page URL's query (with or without its leading `?`) and the canvas's
    /// `data-host` attribute. `?host=parent` wins; anything else is not hosted.
    pub fn detect(query: &str, data_host: Option<&str>) -> Option<Self> {
        let query = query.strip_prefix('?').unwrap_or(query);
        if query.split('&').any(|pair| pair == "host=parent") {
            Some(Self::Parent)
        } else if data_host == Some("page") {
            Some(Self::Page)
        } else {
            None
        }
    }
}

/// Which parts of its own frame the app draws, so a host that owns the file can hide its Open and Save As.
/// Ctrl/Cmd+S still saves to the host.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct Chrome {
    /// The app draws its title bar.
    pub title_bar: bool,
    /// The app draws its File tab. Without it, Backstage never opens and an open one closes.
    pub file_tab: bool,
}

impl Default for Chrome {
    fn default() -> Self {
        Self::FULL
    }
}

impl Chrome {
    /// Everything drawn, as without `chrome`.
    pub const FULL: Self = Self { title_bar: true, file_tab: true };

    /// The chrome from the URL query's first known `chrome=` value, else the canvas's `data-chrome`.
    /// Values are matched as written, not percent-decoded, like `?host=parent` in [`Mode::detect`].
    pub fn detect(query: &str, data_chrome: Option<&str>) -> Self {
        let from_query = Self::first_known_query_value(query);
        from_query.or_else(|| data_chrome.and_then(ChromeValue::parse)).map_or(Self::FULL, ChromeValue::chrome)
    }

    /// The first `chrome=` value in the query that is a known value; unknown ones are skipped.
    fn first_known_query_value(query: &str) -> Option<ChromeValue> {
        let query = query.strip_prefix('?').unwrap_or(query);
        query.split('&').filter_map(|pair| pair.strip_prefix("chrome=")).find_map(ChromeValue::parse)
    }

    /// The chrome for one `chrome` value. An unknown value keeps everything.
    pub fn from_value(value: &str) -> Self {
        ChromeValue::parse(value).map_or(Self::FULL, ChromeValue::chrome)
    }
}

/// A `chrome` value. An app lists the ones it honours in `ready`, so a host knows whether it still
/// has to cover the app's frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum ChromeValue {
    /// `none`: no title bar and no File tab.
    None,
    /// `notitlebar`: no title bar.
    NoTitleBar,
    /// `nofiletab`: no File tab.
    NoFileTab,
}

impl ChromeValue {
    /// The three values GridCraft reads. It never grows, so an app passing it to `ready` names only
    /// what it was written for.
    pub const GRIDCRAFT: [Self; 3] = [Self::None, Self::NoTitleBar, Self::NoFileTab];

    /// The value as it is written in the URL and in `ready`.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::NoTitleBar => "notitlebar",
            Self::NoFileTab => "nofiletab",
        }
    }

    /// The value written as `value`, or `None` when it is not one.
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "none" => Some(Self::None),
            "notitlebar" => Some(Self::NoTitleBar),
            "nofiletab" => Some(Self::NoFileTab),
            _ => None,
        }
    }

    /// What the app draws for this value.
    pub const fn chrome(self) -> Chrome {
        match self {
            Self::None => Chrome { title_bar: false, file_tab: false },
            Self::NoTitleBar => Chrome { title_bar: false, file_tab: true },
            Self::NoFileTab => Chrome { title_bar: true, file_tab: false },
        }
    }
}

/// What an app posts to its host.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outgoing {
    /// The app is ready to receive messages.
    Ready,
    /// The user asked to save the document.
    Save,
    /// The document's unsaved-changes state changed.
    Dirty,
    /// An operation failed.
    Failed,
    /// The app hands a file off to another app through the host.
    Handoff,
}

/// What a host sends to an app.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Incoming {
    /// The host's reply to `ready`: its contract version and options.
    Host,
    /// The host sends a file for the app to open.
    Open,
    /// The host sends a page of a PDF for the app to attach.
    AttachPdf,
    /// The host's font indexes.
    Fonts,
    /// The host confirms a save that carried an `id`.
    Saved,
    /// The host confirms a hand-off is complete.
    HandoffDone,
}

impl Outgoing {
    /// The message kind, the part of the `type` field after `<app>:`.
    pub const fn kind(self) -> &'static str {
        match self {
            Self::Ready => "ready",
            Self::Save => "save",
            Self::Dirty => "dirty",
            Self::Failed => "failed",
            Self::Handoff => "handoff",
        }
    }
}

impl Incoming {
    /// Every incoming kind.
    pub const ALL: [Self; 6] = [Self::Host, Self::Open, Self::AttachPdf, Self::Fonts, Self::Saved, Self::HandoffDone];

    /// The message kind, the part of the `type` field after `<app>:`.
    pub const fn kind(self) -> &'static str {
        match self {
            Self::Host => "host",
            Self::Open => "open",
            Self::AttachPdf => "attach-pdf",
            Self::Fonts => "fonts",
            Self::Saved => "saved",
            Self::HandoffDone => "handoff-done",
        }
    }

    /// The incoming kind a message `type` names for `app`, or `None` for another app's message or
    /// one this contract doesn't send to apps.
    pub fn parse(app: &str, message_type: &str) -> Option<Self> {
        let kind = message_type.strip_prefix(app)?.strip_prefix(':')?;
        Self::ALL.into_iter().find(|k| k.kind() == kind)
    }
}

/// The `type` of a message: `<app>:<kind>`.
pub fn message_type(app: &str, kind: &str) -> String {
    format!("{app}:{kind}")
}

/// A file name from a host, made safe to show and save under: path separators and control
/// characters dropped, surrounding space trimmed, at most [`MAX_NAME_CHARS`] characters, and
/// `fallback` when nothing is left.
pub fn file_name(raw: Option<&str>, fallback: &str) -> String {
    cleaned_name(raw).unwrap_or_else(|| fallback.to_string())
}

/// A file name from a host, cleaned as [`file_name`] cleans it, or `None` when nothing is left.
pub fn cleaned_name(raw: Option<&str>) -> Option<String> {
    let base = raw.unwrap_or_default().rsplit(['/', '\\']).next().unwrap_or_default();
    let cleaned: String = base.chars().filter(|c| !c.is_control()).collect();
    let trimmed = cleaned.trim();
    if trimmed.is_empty() || trimmed == "." || trimmed == ".." {
        return None;
    }
    Some(trimmed.chars().take(MAX_NAME_CHARS).collect())
}

/// Remember `next` before the send. A page host can, while that send is still
/// running, report a different state; that later report must win. A failed send
/// restores the previous state only when nothing else recorded one.
#[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
pub(crate) fn note_dirty(dirty: &Cell<Option<bool>>, next: bool, post: impl FnOnce() -> bool) {
    if dirty.get() == Some(next) {
        return;
    }
    let previous = dirty.replace(Some(next));
    if !post() && dirty.get() == Some(next) {
        dirty.set(previous);
    }
}

/// What a `save` message asks of the host, as `saveAs` and `export` say it.
///
/// | Kind | `saveAs` | `export` | The host |
/// |---|---|---|---|
/// | `Save` | `false` | `false` | writes the document's own file |
/// | `SaveAs` | `true` | `false` | stores a new file; the document is that file from now on |
/// | `Export` | `false` | `true` | stores a separate file; the document keeps its own |
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum SaveKind {
    /// Save to the file the document already has.
    Save,
    /// Save to a new file, which the document becomes.
    SaveAs,
    /// A copy or export: a file of its own, the document stays with its file (Save a Copy, Export as PDF).
    Export,
}

impl SaveKind {
    /// The `saveAs` field: the document takes this file.
    pub const fn save_as(self) -> bool {
        matches!(self, Self::SaveAs)
    }

    /// The `export` field: this file is not the document.
    pub const fn export(self) -> bool {
        matches!(self, Self::Export)
    }

    /// Whether a host that has (or has not) advertised export support can be sent this kind: a copy needs the host's
    /// `export` support, so without it the app downloads the copy; Save and Save As always go to a connected page.
    pub const fn deliverable(self, host_exports: bool) -> bool {
        !self.export() || host_exports
    }

    /// The kind a `saveAs` flag alone says, for callers that cannot tell an export.
    pub const fn from_save_as(save_as: bool) -> Self {
        if save_as { Self::SaveAs } else { Self::Save }
    }
}

/// Hands the host's messages to the app's handler one at a time. A page host dispatches its events
/// synchronously, so it can answer while the handler runs (a `saved` for the `save` the handler
/// just posted): that message waits here and is handled as soon as the running call returns, never
/// dropped and never given to a second, overlapping call.
#[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
pub(crate) struct Inbox<M, F> {
    handler: RefCell<F>,
    queue: RefCell<VecDeque<M>>,
}

#[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
impl<M, F: FnMut(M)> Inbox<M, F> {
    pub(crate) fn new(handler: F) -> Self {
        Self { handler: RefCell::new(handler), queue: RefCell::new(VecDeque::new()) }
    }

    pub(crate) fn deliver(&self, message: M) {
        self.queue.borrow_mut().push_back(message);
        // Already running: the outer call drains the queue.
        let Ok(mut handler) = self.handler.try_borrow_mut() else { return };
        loop {
            let next = self.queue.borrow_mut().pop_front();
            let Some(message) = next else { break };
            handler(message);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn save_kinds_set_save_as_and_export_apart() {
        let flags = |kind: SaveKind| (kind.save_as(), kind.export());
        assert_eq!(flags(SaveKind::Save), (false, false));
        assert_eq!(flags(SaveKind::SaveAs), (true, false));
        assert_eq!(flags(SaveKind::Export), (false, true), "a copy is never a Save As: the document keeps its file");
        assert_eq!(SaveKind::from_save_as(true), SaveKind::SaveAs);
        assert_eq!(SaveKind::from_save_as(false), SaveKind::Save);
    }

    /// The one native check of the copy/export truth table: it runs in every `cargo test`, while the wasm tests run
    /// only in CI.
    #[test]
    fn a_copy_goes_to_the_page_only_when_the_host_exports() {
        for exports in [false, true] {
            assert!(SaveKind::Save.deliverable(exports));
            assert!(SaveKind::SaveAs.deliverable(exports));
        }
        assert!(!SaveKind::Export.deliverable(false), "no advertised export: the copy downloads");
        assert!(SaveKind::Export.deliverable(true));
    }

    #[test]
    fn chrome_takes_gridcraft_values_and_keeps_everything_otherwise() {
        let none = Chrome { title_bar: false, file_tab: false };
        assert_eq!(Chrome::detect("?chrome=none", None), none);
        assert_eq!(Chrome::detect("host=parent&chrome=notitlebar", None), Chrome { title_bar: false, file_tab: true });
        assert_eq!(Chrome::detect("?a=1&chrome=nofiletab&host=parent", None), Chrome { title_bar: true, file_tab: false });
        for query in ["", "?", "?host=parent", "?chrome=", "?chrome=None", "?chrome=bogus", "?xchrome=none", "?chrome", "?chrome=n%6Fne"] {
            assert_eq!(Chrome::detect(query, None), Chrome::FULL, "{query:?}");
        }
        assert_eq!(Chrome::default(), Chrome::FULL);
        for value in ChromeValue::GRIDCRAFT {
            assert_eq!(ChromeValue::parse(value.as_str()), Some(value));
            assert_eq!(Chrome::from_value(value.as_str()), value.chrome());
            assert_ne!(value.chrome(), Chrome::FULL, "{value:?}");
        }
        assert_eq!(ChromeValue::parse("NONE"), None);
    }

    #[test]
    fn chrome_reads_the_first_known_query_value_then_the_canvas_attribute() {
        assert_eq!(Chrome::detect("?chrome=nofiletab&chrome=none", None), ChromeValue::NoFileTab.chrome());
        assert_eq!(Chrome::detect("?chrome=notitlebar", Some("none")), ChromeValue::NoTitleBar.chrome(), "the query wins");
        assert_eq!(Chrome::detect("?chrome=bogus", Some("none")), ChromeValue::None.chrome(), "an unknown query value masks nothing");
        assert_eq!(Chrome::detect("?chrome=bogus&chrome=none", None), ChromeValue::None.chrome(), "an unknown value is skipped");
        assert_eq!(Chrome::detect("?chrome=bogus&chrome=notitlebar", Some("none")), ChromeValue::NoTitleBar.chrome());
        assert_eq!(Chrome::detect("?host=parent", Some("none")), ChromeValue::None.chrome());
        assert_eq!(Chrome::detect("", Some("notitlebar")), ChromeValue::NoTitleBar.chrome());
        assert_eq!(Chrome::detect("", Some("")), Chrome::FULL);
    }

    #[test]
    fn a_fonts_message_is_an_incoming_kind() {
        assert_eq!(Incoming::parse("pdfcraft", "pdfcraft:fonts"), Some(Incoming::Fonts));
        assert!(Incoming::ALL.contains(&Incoming::Fonts), "page mode listens for every kind in ALL");
    }

    #[test]
    fn an_index_url_is_lowercase_https_within_its_bound_and_without_spaces() {
        let sha = "0123456789abcdef".repeat(4);
        let url = |len: usize| format!("https://a.example/{}", "x".repeat(len - "https://a.example/".len()));
        assert!(FontIndex::from_url("https://fonts.example:8443/index.json?v=2", &sha).is_ok());
        assert!(FontIndex::from_url(&url(MAX_FONT_INDEX_URL_BYTES), &sha).is_ok(), "the bound itself");
        for refused in [
            "http://fonts.example/i.json".to_string(),
            "HTTPS://fonts.example/i.json".to_string(),
            "https://".to_string(),
            url(MAX_FONT_INDEX_URL_BYTES + 1),
            "https://fonts.example/a b.json".to_string(),
            "https://fonts.example/a\u{0}b.json".to_string(),
            "https://fonts.example/a\nb.json".to_string(),
            "https://fonts.example\\i.json".to_string(),
        ] {
            assert_eq!(FontIndex::from_url(&refused, &sha), Err(FontsProblem::BadUrl), "{refused:?}");
        }
    }

    #[test]
    fn a_dirty_report_during_the_send_wins_and_a_failed_send_is_forgotten() {
        let dirty = Cell::new(Some(false));
        note_dirty(&dirty, true, || {
            note_dirty(&dirty, false, || true);
            true
        });
        assert_eq!(dirty.get(), Some(false));

        let dirty = Cell::new(None);
        note_dirty(&dirty, true, || false);
        assert_eq!(dirty.get(), None);

        let dirty = Cell::new(Some(true));
        let mut sent = false;
        note_dirty(&dirty, true, || {
            sent = true;
            true
        });
        assert!(!sent);
        assert_eq!(dirty.get(), Some(true));
    }

    #[test]
    fn host_file_names_with_hostile_parts_are_cleaned() {
        // Only control characters, or only separators: nothing is left, so the fallback.
        assert_eq!(file_name(Some("\u{0}\u{7}\n\t"), "Drawing.dxf"), "Drawing.dxf");
        assert_eq!(file_name(Some("///"), "Drawing.dxf"), "Drawing.dxf");
        assert_eq!(file_name(Some("   "), "Drawing.dxf"), "Drawing.dxf");
        // Mixed separators and a control character inside the last part.
        assert_eq!(file_name(Some("a/b\\c\u{1b}[31m.txt"), "x"), "c[31m.txt");
        // Exactly at the limit stays whole; one over is cut; the limit counts characters, not bytes.
        assert_eq!(file_name(Some(&"a".repeat(MAX_NAME_CHARS)), "x").chars().count(), MAX_NAME_CHARS);
        assert_eq!(file_name(Some(&"a".repeat(MAX_NAME_CHARS + 1)), "x").chars().count(), MAX_NAME_CHARS);
        assert_eq!(file_name(Some(&"\u{1F4C4}".repeat(300)), "x"), "\u{1F4C4}".repeat(MAX_NAME_CHARS));
    }

    #[test]
    fn messages_that_arrive_while_the_handler_runs_wait_their_turn() {
        use std::rc::Rc;
        type Shared = Rc<Inbox<&'static str, Box<dyn FnMut(&'static str)>>>;
        let seen = Rc::new(RefCell::new(Vec::new()));
        let inbox: Rc<RefCell<Option<Shared>>> = Rc::new(RefCell::new(None));
        let (log, me) = (seen.clone(), inbox.clone());
        let handler: Box<dyn FnMut(&'static str)> = Box::new(move |m: &'static str| {
            log.borrow_mut().push(format!("start {m}"));
            // The page answers inside the handler, as a synchronous dispatchEvent does.
            if m == "open"
                && let Some(inbox) = me.borrow().clone()
            {
                inbox.deliver("saved");
                inbox.deliver("handoff-done");
            }
            log.borrow_mut().push(format!("end {m}"));
        });
        let shared = Rc::new(Inbox::new(handler));
        *inbox.borrow_mut() = Some(shared.clone());
        shared.deliver("open");
        assert_eq!(*seen.borrow(), ["start open", "end open", "start saved", "end saved", "start handoff-done", "end handoff-done"]);
        shared.deliver("host");
        assert_eq!(seen.borrow().len(), 8, "the inbox is usable again after draining");
    }
}
