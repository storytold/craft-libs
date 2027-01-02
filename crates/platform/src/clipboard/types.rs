//! Clipboard flavors, images, limits and errors.

use crate::PlatformText;
use std::any::Any;
use std::borrow::Cow;
use std::sync::Arc;

/// `text/plain`, UTF-8.
pub const TEXT: &str = "text/plain";
/// `text/html`, a rich-text fragment.
pub const HTML: &str = "text/html";
/// `text/rtf`.
pub const RTF: &str = "text/rtf";
/// `application/mathml+xml`: one equation as MathML.
pub const MATHML: &str = "application/mathml+xml";
/// `image/png`.
pub const PNG: &str = "image/png";
/// `image/svg+xml`.
pub const SVG: &str = "image/svg+xml";
/// `application/pdf`.
pub const PDF: &str = "application/pdf";
/// `image/emf`: an enhanced metafile, the vector art Windows programs copy (`CF_ENHMETAFILE`). A write offers it on Windows only.
pub const EMF: &str = "image/emf";
/// `application/postscript`: Encapsulated PostScript. Read only; a write does not offer it.
pub const EPS: &str = "application/postscript";
/// `text/uri-list`: copied files, one `file://` URI per line (CRLF line ends, RFC 2483).
pub const URI_LIST: &str = "text/uri-list";
/// `x-special/gnome-copied-files`: files copied in GNOME Files, a first line of `copy` or `cut`
/// and then one `file://` URI per line. Read as copied files when no `text/uri-list` names any.
pub const GNOME_COPIED_FILES: &str = "x-special/gnome-copied-files";
/// `application/vnd.portal.filetransfer`: XDG FileTransfer portal key offered across Flatpak sandboxes.
pub const PORTAL_FILE_TRANSFER: &str = "application/vnd.portal.filetransfer";
/// Any bitmap the clipboard holds (`image/png`, `image/bmp`, a TIFF on macOS…). A read returns it
/// as an [`RGBA8`] flavor, never PNG (a [`PNG`] read takes only encoded bytes the clipboard holds);
/// [`ClipboardBackend::read_image`](crate::clipboard::ClipboardBackend::read_image)
/// returns it as [`ClipboardImage`]. Also for [`ClipboardBackend::has`](crate::clipboard::ClipboardBackend::has) and [`Clipboard::has`](crate::clipboard::Clipboard::has).
pub const BITMAP: &str = "image/*";
/// A raw bitmap as [`EventClipboard`](crate::clipboard::EventClipboard) carries it: width and height as little-endian `u32`s, then
/// the straight RGBA8 pixels. The form an `RGBA8` flavour carries.
pub const RGBA8: &str = "image/x-rgba8";

/// A clipboard format an app or the suite owns (WordCraft's fragment, an app's private flavour, [`CRAFT_OBJECTS`]),
/// under each platform's name for it. Wayland and X11 name it by `mime`.
///
/// Apps declare their formats once at startup ([`register`](Self::register), or [`flavor`](Self::flavor) at the first
/// copy); every read and write then goes by `mime` through the usual calls (`write`, `read`, `try_read_later`, `has`,
/// `formats`). The registry is process-wide, so every `SystemClipboard`, the one a deferred read opens included, uses
/// the same names.
///
/// A registered format is an app type: it is written as given, on every desktop platform, beside the copy's other
/// flavours or alone, and is limited by [`ClipboardLimits::app_bytes`]. A flavour of a MIME type that is neither
/// registered nor one this crate names is left out of a system clipboard write. A Windows read may return zero bytes
/// past the data, so an app format must tolerate trailing NULs or carry its own length.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ClipFormat {
    /// The MIME type, such as `application/x-craft-objects-v1`.
    pub mime: &'static str,
    /// The macOS pasteboard type, a UTI-style name such as `com.storytold.craft-objects.v1`.
    pub macos: &'static str,
    /// The Windows registered clipboard format name, readable to people who list the clipboard's formats, such as
    /// `WordCraft Fragment`.
    pub windows: &'static str,
}

/// The Craft apps' shared format for copied objects. Always registered.
pub const CRAFT_OBJECTS: ClipFormat =
    ClipFormat { mime: "application/x-craft-objects-v1", macos: "com.storytold.craft-objects.v1", windows: "Craft Objects v1" };

/// The formats registered with [`ClipFormat::register`], besides [`CRAFT_OBJECTS`].
static REGISTERED: std::sync::Mutex<Vec<&'static ClipFormat>> = std::sync::Mutex::new(Vec::new());

impl ClipFormat {
    /// Adds this format to the process-wide registry, so the system clipboard writes and reads it under its native
    /// names, and says whether it is registered. Registering the same format again does nothing and answers `true`.
    /// A format is refused (logged, `false`) when one of its three names is empty, longer than 255 bytes, holds a
    /// control character, is a name this crate or a platform uses for its own types, or is the same name, in any
    /// letter case, as that of another registered format: two formats under one native name would read as each
    /// other.
    pub fn register(&'static self) -> bool {
        if *self == CRAFT_OBJECTS {
            return true;
        }
        let names = |format: &ClipFormat| [format.mime, format.macos, format.windows];
        if let Some(name) = names(self).into_iter().find(|name| !is_app_name(name)) {
            log::warn!("clipboard: the format {} can't be registered: {name:?} is not a name an app type can have", self.mime);
            return false;
        }
        let mut registered = REGISTERED.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if registered.contains(&self) {
            return true;
        }
        let clash = std::iter::once(&CRAFT_OBJECTS)
            .chain(registered.iter().copied())
            .find(|format| names(format).iter().zip(names(self)).any(|(held, name)| held.eq_ignore_ascii_case(name)));
        if let Some(clash) = clash {
            log::warn!("clipboard: the format {} can't be registered: it shares a name with {}", self.mime, clash.mime);
            return false;
        }
        registered.push(self);
        true
    }

    /// A flavour of `data` in this format, which is registered first ([`register`](Self::register)). A format that
    /// can't be registered gives a flavour the system clipboard leaves out of a write.
    pub fn flavor(&'static self, data: Vec<u8>) -> Flavor {
        self.register();
        Flavor::new(self.mime, data)
    }

    /// The registered format whose field `name` (one of the format's three names) equals `wanted`, matched in any
    /// letter case.
    fn find(wanted: &str, name: impl Fn(&ClipFormat) -> &'static str) -> Option<&'static ClipFormat> {
        if name(&CRAFT_OBJECTS).eq_ignore_ascii_case(wanted) {
            return Some(&CRAFT_OBJECTS);
        }
        let registered = REGISTERED.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        registered.iter().copied().find(|format| name(format).eq_ignore_ascii_case(wanted))
    }

    /// The registered format of the MIME type `mime`.
    pub(crate) fn named(mime: &str) -> Option<&'static ClipFormat> {
        Self::find(mime, |format| format.mime)
    }

    /// The registered format whose macOS pasteboard type is `name`.
    #[cfg(all(feature = "clipboard-system", not(target_arch = "wasm32"), any(target_os = "macos", test)))]
    pub(crate) fn of_macos(name: &str) -> Option<&'static ClipFormat> {
        Self::find(name, |format| format.macos)
    }

    /// The registered format whose Windows clipboard format name is `name`.
    #[cfg(all(feature = "clipboard-system", not(target_arch = "wasm32"), any(windows, test)))]
    pub(crate) fn of_windows(name: &str) -> Option<&'static ClipFormat> {
        Self::find(name, |format| format.windows)
    }
}

/// The types this crate names itself, and the names platforms give them or its own markers, none of which is an app
/// type.
const NOT_APP_TYPES: [&str; 50] = [
    TEXT,
    HTML,
    RTF,
    MATHML,
    PNG,
    SVG,
    PDF,
    EMF,
    EPS,
    URI_LIST,
    GNOME_COPIED_FILES,
    PORTAL_FILE_TRANSFER,
    BITMAP,
    RGBA8,
    // Plain text, HTML, RTF and bitmaps as Wayland and X11 offer them.
    "text/plain;charset=utf-8",
    "UTF8_STRING",
    "STRING",
    "TEXT",
    "text/html;charset=utf-8",
    "application/rtf",
    "text/richtext",
    "image/bmp",
    "image/x-bmp",
    // X11 selection protocol targets.
    "TARGETS",
    "MULTIPLE",
    "TIMESTAMP",
    "SAVE_TARGETS",
    "DELETE",
    "INCR",
    // Windows registered formats.
    "HTML Format",
    "Rich Text Format",
    "PNG",
    "Portable Document Format",
    "Encapsulated PostScript",
    "MathML",
    "MathML Presentation",
    // macOS pasteboard types.
    "public.utf8-plain-text",
    "public.html",
    "public.rtf",
    "public.png",
    "public.tiff",
    "public.svg-image",
    "com.adobe.pdf",
    "Apple PDF pasteboard type",
    "com.adobe.encapsulated-postscript",
    "public.mathml.presentation",
    "public.mathml",
    "public.file-url",
    // The owner markers: the Wayland MIME type and the Windows registered format.
    "application/x-craft-clipboard-owner",
    "Craft Clipboard Owner",
];

/// The longest app type: a Windows registered clipboard format name has at most 255 characters.
const MAX_APP_TYPE: usize = 255;

/// Whether `name` can name an app type ([`ClipFormat`]) on some platform: a name no platform's own formats or this
/// crate's types use, not empty, at most 255 bytes and without control characters.
fn is_app_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= MAX_APP_TYPE
        && !name.chars().any(char::is_control)
        && !NOT_APP_TYPES.iter().any(|held| held.eq_ignore_ascii_case(name))
}

/// Whether `mime` is an app type: the MIME type of a registered [`ClipFormat`], in any letter case.
pub(crate) fn is_app_type(mime: &str) -> bool {
    ClipFormat::named(mime).is_some()
}

/// The name the app type `mime` goes under where the platform's name comes from `name`: the registered format's.
/// `None` for a type that isn't registered.
#[cfg(any(
    all(feature = "clipboard-system", not(target_arch = "wasm32"), any(windows, target_os = "macos", test)),
    all(feature = "drag-out-system", target_os = "macos")
))]
pub(crate) fn app_type_name(mime: &str, name: impl Fn(&ClipFormat) -> &'static str) -> Option<&'static str> {
    ClipFormat::named(mime).map(name)
}

/// One representation of the clipboard's contents: its MIME type and bytes. A copy offers
/// several, best first (VectorCraft: SVG, PDF, PNG, then text).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Flavor {
    /// The MIME type, such as `text/plain` or [`RGBA8`].
    pub mime: Cow<'static, str>,
    /// The flavor's bytes, in the encoding the MIME type names.
    pub data: Vec<u8>,
}

impl Flavor {
    /// A [`URI_LIST`] flavor (RFC 2483) of the files `paths`, which a write puts on the system
    /// clipboard as copied files, the way a file manager's Copy does, and a drag to another app offers as files.
    /// A relative path is read from the current directory of this call. One that can't be made absolute, such as an
    /// empty path, is left out.
    #[cfg(all(any(feature = "clipboard-system", feature = "drag-out-system"), not(target_arch = "wasm32")))]
    pub fn files(paths: &[std::path::PathBuf]) -> Flavor {
        // A `file:` URI can't hold a relative path: its first folder would be read as a host.
        let absolute = |path: &std::path::PathBuf| {
            if path.is_absolute() {
                return Some(path.clone());
            }
            std::path::absolute(path).inspect_err(|error| log::warn!("clipboard: a relative path is left out of a file list: {error}")).ok()
        };
        let paths: Vec<_> = paths.iter().filter_map(absolute).collect();
        Self::new(URI_LIST, super::convert::uri_list(&paths, cfg!(windows)).into_bytes())
    }

    /// A flavor of `data` with the given MIME type.
    pub fn new(mime: impl Into<Cow<'static, str>>, data: Vec<u8>) -> Self {
        Self { mime: mime.into(), data }
    }

    /// `image` as an [`RGBA8`] flavor.
    pub fn rgba8(image: &ClipboardImage) -> Flavor {
        let mut data = Vec::with_capacity(8 + image.rgba.len());
        data.extend_from_slice(&image.width.to_le_bytes());
        data.extend_from_slice(&image.height.to_le_bytes());
        data.extend_from_slice(&image.rgba);
        Flavor::new(RGBA8, data)
    }

    /// `text/plain` with `text`.
    pub fn text(text: &str) -> Self {
        Self::new(TEXT, text.as_bytes().to_vec())
    }

    /// The image of an [`RGBA8`] flavor's bytes, or `None` without a complete header.
    pub fn rgba8_image(&self) -> Option<ClipboardImage> {
        super::convert::rgba8_image(&self.data)
    }
}

/// Makes a flavour's bytes when the copy is written; `None` leaves the flavour out of the copy.
pub type Render = Arc<dyn Fn() -> Option<Vec<u8>> + Send + Sync>;

/// One flavour of a [`ClipCopy`]: bytes the app already has, or a function that makes them.
#[derive(Clone)]
pub enum CopyPart {
    /// A flavour whose bytes are ready.
    Now(Flavor),
    /// A flavour of type `mime` that `render` makes. [`Clipboard::copy`](super::Clipboard::copy) renders it when it
    /// writes the copy.
    Later {
        /// The MIME type of the flavour `render` makes.
        mime: Cow<'static, str>,
        /// Makes the flavour's bytes.
        render: Render,
    },
}

impl CopyPart {
    /// A flavour of type `mime` that `render` makes when the copy is written. [`Clipboard::copy`](super::Clipboard::copy)
    /// calls `render` while it holds the `Clipboard`, so `render` must not use that same `Clipboard`.
    pub fn later(mime: impl Into<Cow<'static, str>>, render: impl Fn() -> Option<Vec<u8>> + Send + Sync + 'static) -> Self {
        CopyPart::Later { mime: mime.into(), render: Arc::new(render) }
    }

    /// The part's flavour, rendered if it is [`Later`](CopyPart::Later); `None` when the render made nothing.
    pub(crate) fn into_flavor(self) -> Option<Flavor> {
        match self {
            CopyPart::Now(flavor) => Some(flavor),
            CopyPart::Later { mime, render } => render().map(|data| Flavor { mime, data }),
        }
    }
}

impl From<Flavor> for CopyPart {
    fn from(flavor: Flavor) -> Self {
        CopyPart::Now(flavor)
    }
}

impl std::fmt::Debug for CopyPart {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            CopyPart::Now(flavor) => f.debug_tuple("Now").field(&flavor.mime).field(&flavor.data.len()).finish(),
            CopyPart::Later { mime, .. } => f.debug_struct("Later").field("mime", mime).finish_non_exhaustive(),
        }
    }
}

/// One copy: the app's own snapshot of what was copied and the flavours other apps read, best first. Paste in the
/// same process takes the snapshot back ([`Clipboard::own_copy`](super::Clipboard::own_copy)).
#[derive(Clone, Default)]
pub struct ClipCopy {
    pub(crate) local: Option<Arc<dyn Any + Send + Sync>>,
    pub(crate) parts: Vec<CopyPart>,
}

impl ClipCopy {
    /// A copy of `parts`, best first, with no snapshot.
    pub fn new(parts: impl IntoIterator<Item = CopyPart>) -> Self {
        ClipCopy { local: None, parts: parts.into_iter().collect() }
    }

    /// The copy with `snapshot`, the app's own value of what was copied (an `Arc` of the app's clipboard struct).
    pub fn local(mut self, snapshot: Arc<dyn Any + Send + Sync>) -> Self {
        self.local = Some(snapshot);
        self
    }
}

impl std::fmt::Debug for ClipCopy {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ClipCopy").field("local", &self.local.is_some()).field("parts", &self.parts).finish()
    }
}

/// A bitmap on the clipboard: straight (not premultiplied) RGBA8, rows top to bottom,
/// `rgba.len() == width * height * 4`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClipboardImage {
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
    /// Straight (non-premultiplied) RGBA8 samples, row by row, `width * height * 4` bytes.
    pub rgba: Vec<u8>,
}

impl ClipboardImage {
    /// True when the size is not zero and `rgba` holds exactly `width * height * 4` bytes.
    /// [`Clipboard::read_image`](crate::clipboard::Clipboard::read_image) drops images that fail this (PhotoCraft
    /// `import_os_clipboard`'s filter).
    // pc: crates/ui-egui/src/app/clipboard.rs:60 image.filter
    pub fn is_whole(&self) -> bool {
        super::convert::whole_pixels(self.width, self.height, self.rgba.len())
    }
}

/// The most a paste reads, so a broken or hostile clipboard source can't make the app allocate
/// without end. Over a limit, the read fails with [`ClipboardError::TooLarge`] (or
/// [`ClipboardError::TooManyFiles`] for a list of copied files) and nothing is pasted (owner question Q-S5S-3).
/// Outside this crate, start from [`DEFAULT`](Self::DEFAULT) and set the fields to change, so a later limit doesn't
/// break the code.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct ClipboardLimits {
    /// Bytes of one image's pixels or encoded data: 1 GiB, a 16K × 16K RGBA bitmap
    /// (PhotoCraft's `MAX_CLIPBOARD_IMAGE_BYTES = 4 * 16384 * 16384`), so no real screenshot is
    /// turned away.
    pub image_bytes: u64,
    /// Bytes of text, rich text and SVG markup: 128 MiB (PhotoCraft's `MAX_CLIPBOARD_SVG_BYTES`,
    /// the size an `.svgz` may inflate to).
    pub text_bytes: u64,
    /// Paths in one list of copied files: 10,000. A longer list reads as too large.
    pub files: usize,
    /// Bytes of one flavour of an app type ([`ClipFormat`]): 128 MiB, room for a 64 MiB fragment with its encoding
    /// overhead. A write leaves out a larger app flavour, so no reader meets it, and writes the rest; a write with
    /// nothing else is [`ClipboardError::TooLarge`] and leaves the clipboard as it was.
    pub app_bytes: u64,
}

impl ClipboardLimits {
    /// The limits used when none are set: 1 GiB of image data, 128 MiB of text, 10,000 files, 128 MiB of an app type.
    pub const DEFAULT: ClipboardLimits =
        ClipboardLimits { image_bytes: 4 * 16384 * 16384, text_bytes: 128 << 20, files: 10_000, app_bytes: 128 << 20 };
}

impl Default for ClipboardLimits {
    fn default() -> Self {
        Self::DEFAULT
    }
}

/// Why a clipboard read or write failed. "Nothing in that format" is not an error: reads
/// answer `Ok(None)` then.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum ClipboardError {
    /// No clipboard can be reached at all: a Flatpak on Wayland, where the sandbox hides the
    /// data-control protocol (storytold/photocraft#5031), or a headless session. Paste explains it with
    /// [`CLIPBOARD_UNAVAILABLE`].
    Unavailable,
    /// Another read or write holds the clipboard handle (a re-entrant call).
    Busy,
    /// The offer captured for this paste was replaced before it could be read.
    Changed,
    /// The clipboard owner didn't answer in time (an X11 client that never replies), or an earlier read that
    /// timed out is still waiting for it. The read gives up instead of freezing the app.
    TimedOut,
    /// The contents are larger than the limit for their kind, in bytes.
    TooLarge {
        /// The limit that was exceeded, in bytes.
        limit: u64,
    },
    /// A list of copied files names more files than the limit.
    TooManyFiles {
        /// The limit that was exceeded, in files.
        limit: usize,
    },
    /// None of the flavours written can be put on this clipboard: on the system clipboard, a copy of
    /// only EPS (read only), EMF anywhere but Windows, or MIME types that are neither registered as a
    /// [`ClipFormat`] nor named by this crate.
    NoFormat,
    /// A bitmap whose pixels don't match its size ([`ClipboardImage::is_whole`]).
    BadImage,
    /// The clipboard holds a bitmap that couldn't be decoded.
    Undecodable,
    /// What the operating system said (a broken pipe on Wayland, a clipboard owner that never
    /// answered): free text, in the system's language, not a [`PlatformText`].
    Other(String),
}

impl ClipboardError {
    /// The library's own reason as a [`PlatformText`] the app looks up in its catalog, for the
    /// `{error}` of [`CLIPBOARD_FAILED`]. `None` for [`Other`](Self::Other), whose text is the
    /// system's. [`TooLarge`](Self::TooLarge) and [`TooManyFiles`](Self::TooManyFiles) are
    /// [`CLIPBOARD_TOO_LARGE`] with their `{limit}`, in bytes or in files.
    pub fn text(&self) -> Option<PlatformText> {
        match self {
            Self::Unavailable => Some(CLIPBOARD_UNREACHABLE),
            Self::Busy => Some(CLIPBOARD_BUSY),
            Self::Changed => Some(CLIPBOARD_CHANGED),
            Self::TimedOut => Some(CLIPBOARD_TIMED_OUT),
            Self::TooLarge { .. } | Self::TooManyFiles { .. } => Some(CLIPBOARD_TOO_LARGE),
            Self::NoFormat => Some(CLIPBOARD_NO_FORMAT),
            Self::BadImage => Some(CLIPBOARD_BAD_IMAGE),
            Self::Undecodable => Some(CLIPBOARD_UNDECODABLE),
            Self::Other(_) => None,
        }
    }
}

impl std::fmt::Display for ClipboardError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Other(message) => f.write_str(message),
            Self::TooLarge { limit } => f.write_str(&CLIPBOARD_TOO_LARGE.english.replace("{limit}", &format!("{limit} bytes"))),
            Self::TooManyFiles { limit } => f.write_str(&CLIPBOARD_TOO_LARGE.english.replace("{limit}", &format!("{limit} files"))),
            other => f.write_str(other.text().map_or("", |text| text.english)),
        }
    }
}

impl std::error::Error for ClipboardError {}

/// "The clipboard can't be read here", for [`ClipboardError::Unavailable`] on paste.
pub const CLIPBOARD_UNAVAILABLE: PlatformText =
    PlatformText { id: "clipboard.unavailable", english: "The system clipboard can't be reached. Paste works with what was copied in this app." };
/// A paste over [`ClipboardLimits`]; `{limit}` is the limit as a file size ("1 GB").
pub const CLIPBOARD_TOO_LARGE: PlatformText =
    PlatformText { id: "clipboard.tooLarge", english: "What's on the clipboard is too large to paste (more than {limit})." };
/// [`ClipboardError::Unavailable`] as the `{error}` of [`CLIPBOARD_FAILED`].
pub const CLIPBOARD_UNREACHABLE: PlatformText = PlatformText { id: "clipboard.unreachable", english: "the system clipboard can't be reached" };
/// [`ClipboardError::Busy`] as the `{error}` of [`CLIPBOARD_FAILED`].
pub const CLIPBOARD_BUSY: PlatformText = PlatformText { id: "clipboard.busy", english: "the clipboard is busy" };
/// [`ClipboardError::Changed`] as the `{error}` of [`CLIPBOARD_FAILED`].
pub const CLIPBOARD_CHANGED: PlatformText = PlatformText { id: "clipboard.changed", english: "the clipboard changed before the paste could finish" };
/// [`ClipboardError::TimedOut`] as the `{error}` of [`CLIPBOARD_FAILED`].
pub const CLIPBOARD_TIMED_OUT: PlatformText = PlatformText { id: "clipboard.timedOut", english: "the app that copied it didn't answer in time" };
/// [`ClipboardError::NoFormat`] as the `{error}` of [`CLIPBOARD_FAILED`].
pub const CLIPBOARD_NO_FORMAT: PlatformText = PlatformText { id: "clipboard.noFormat", english: "none of the formats can be put on the clipboard" };
/// [`ClipboardError::BadImage`] as the `{error}` of [`CLIPBOARD_FAILED`].
pub const CLIPBOARD_BAD_IMAGE: PlatformText = PlatformText { id: "clipboard.badImage", english: "the image's pixels don't match its size" };
/// [`ClipboardError::Undecodable`] as the `{error}` of [`CLIPBOARD_FAILED`].
pub const CLIPBOARD_UNDECODABLE: PlatformText = PlatformText { id: "clipboard.undecodable", english: "the image on the clipboard couldn't be read" };
/// Any other failure; `{error}` is the reason: [`ClipboardError::text`] looked up in the catalog,
/// or the system's own text of [`ClipboardError::Other`].
pub const CLIPBOARD_FAILED: PlatformText = PlatformText { id: "clipboard.failed", english: "Couldn't use the clipboard: {error}" };
/// Every [`PlatformText`] of this module, for the missing-translation report ([`crate::texts`]).
pub const TEXTS: &[PlatformText] = &[
    CLIPBOARD_UNAVAILABLE,
    CLIPBOARD_TOO_LARGE,
    CLIPBOARD_UNREACHABLE,
    CLIPBOARD_BUSY,
    CLIPBOARD_CHANGED,
    CLIPBOARD_TIMED_OUT,
    CLIPBOARD_NO_FORMAT,
    CLIPBOARD_BAD_IMAGE,
    CLIPBOARD_UNDECODABLE,
    CLIPBOARD_FAILED,
];
