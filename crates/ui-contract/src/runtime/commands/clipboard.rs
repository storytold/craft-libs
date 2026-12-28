//! The clipboard handle `Commands::clipboard` returns, over the clipboard `runtime::egui::clipboard` keeps installed.

use crate::runtime::egui::clipboard;
use crate::runtime::keys;
use crate::runtime::pending::Pending;
use craft_platform::clipboard::{ClipCopy, ClipboardError, ClipboardImage, CopyPart, Flavor, HTML, MATHML, RTF, Render, Written};
use egui::{ColorImage, Context, Id};
use std::any::Any;
use std::path::PathBuf;
use std::sync::Arc;

/// One clipboard item.
#[derive(Clone)]
#[non_exhaustive]
pub enum ClipItem {
    /// Plain text.
    Text(Arc<str>),
    /// HTML.
    Html(Arc<str>),
    /// An image.
    Image(Arc<ColorImage>),
    /// Rich text.
    Rtf(Arc<str>),
    /// MathML.
    MathMl(Arc<str>),
    /// An item of an app-defined type.
    #[non_exhaustive]
    Custom {
        /// The MIME type.
        mime: Arc<str>,
        /// The content.
        bytes: Arc<[u8]>,
    },
    /// An item of type `mime` that `render` makes when the copy is written; one that renders `None` is left out.
    #[non_exhaustive]
    Later {
        /// The MIME type.
        mime: Arc<str>,
        /// Makes the content.
        render: Render,
    },
}

impl std::fmt::Debug for ClipItem {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ClipItem::Text(text) => f.debug_tuple("Text").field(text).finish(),
            ClipItem::Html(html) => f.debug_tuple("Html").field(html).finish(),
            ClipItem::Image(image) => f.debug_tuple("Image").field(image).finish(),
            ClipItem::Rtf(rtf) => f.debug_tuple("Rtf").field(rtf).finish(),
            ClipItem::MathMl(mathml) => f.debug_tuple("MathMl").field(mathml).finish(),
            ClipItem::Custom { mime, bytes } => f.debug_struct("Custom").field("mime", mime).field("bytes", bytes).finish(),
            ClipItem::Later { mime, .. } => f.debug_struct("Later").field("mime", mime).finish_non_exhaustive(),
        }
    }
}

impl ClipItem {
    /// An item of an app-defined type: `bytes` under the MIME type `mime`.
    pub fn custom(mime: impl Into<Arc<str>>, bytes: impl Into<Arc<[u8]>>) -> ClipItem {
        ClipItem::Custom { mime: mime.into(), bytes: bytes.into() }
    }

    /// An item of type `mime` that `render` makes when the copy is written.
    pub fn later(mime: impl Into<Arc<str>>, render: impl Fn() -> Option<Vec<u8>> + Send + Sync + 'static) -> ClipItem {
        ClipItem::Later { mime: mime.into(), render: Arc::new(render) }
    }

    /// The copy part the clipboard carries this item as; an image goes as straight-alpha `RGBA8`, and a
    /// [`Later`](ClipItem::Later) item is rendered here. One that renders nothing stays a part that renders nothing,
    /// so [`Clipboard::copy`](craft_platform::clipboard::Clipboard::copy) tells a copy that rendered nothing from an
    /// empty one.
    fn part(&self) -> Result<CopyPart, ClipboardError> {
        Ok(CopyPart::Now(match self {
            ClipItem::Text(text) => Flavor::text(text),
            ClipItem::Html(html) => Flavor::new(HTML, html.as_bytes().to_vec()),
            ClipItem::Rtf(rtf) => Flavor::new(RTF, rtf.as_bytes().to_vec()),
            ClipItem::MathMl(mathml) => Flavor::new(MATHML, mathml.as_bytes().to_vec()),
            ClipItem::Custom { mime, bytes } => Flavor::new(mime.to_string(), bytes.to_vec()),
            ClipItem::Image(image) => {
                let image = clipboard::clipboard_image(image);
                if !image.is_whole() {
                    return Err(ClipboardError::BadImage);
                }
                Flavor::rgba8(&image)
            }
            ClipItem::Later { mime, render } => match render() {
                Some(data) => Flavor::new(mime.to_string(), data),
                None => return Ok(CopyPart::later(mime.to_string(), || None)),
            },
        }))
    }
}

/// What a paste delivers.
#[derive(Clone, Debug, Default, PartialEq)]
#[non_exhaustive]
pub struct ClipContent {
    /// The clipboard's text, when it holds any.
    pub text: Option<Arc<str>>,
    /// The clipboard's image, when it holds one.
    pub image: Option<Arc<ColorImage>>,
}

/// Why a paste has no content.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct ClipError(pub String);

/// The component's paste slot over the installed clipboard (the host's, else egui's). Every call goes to the
/// clipboard installed in the context; the handle holds nothing else.
pub struct ClipboardHandle {
    ctx: Context,
    slot: Pending<ClipContent, ClipError>,
}

impl ClipboardHandle {
    pub(crate) fn new(ctx: &Context, owner: Option<Id>) -> Self {
        let slot = match owner.and_then(|id| keys::pasted(ctx, id)) {
            Some(content) => Pending::Ready(content),
            None => Pending::Loading { progress: None },
        };
        ClipboardHandle { ctx: ctx.clone(), slot }
    }

    /// The clipboard handle of `ctx`, over the installed clipboard, for code outside a component; its paste slot
    /// stays loading, as no component takes the paste.
    pub fn of(ctx: &Context) -> ClipboardHandle {
        ClipboardHandle::new(ctx, None)
    }

    /// Offers `items` in the caller's order, as one offer: a [`copy`](Self::copy) with no snapshot. No items empty the
    /// clipboard. A measuring run writes nothing and answers `Written::Fenced`.
    pub fn offer(&self, items: &[ClipItem]) -> Result<Written, ClipboardError> {
        self.copy(None, items)
    }

    /// Copies `items` in the caller's order, as one offer, with `local`, the app's own snapshot of what was copied,
    /// which [`own_copy`](Self::own_copy) gives back while the clipboard holds this copy. Each
    /// [`ClipItem::Later`] is rendered now, before the installed clipboard is taken, so a render may use this handle.
    /// An app item over the clipboard's app limit is left out and the rest is written. A copy with nothing left to
    /// write leaves the clipboard as it was and is [`ClipboardError::TooLarge`] when an item was over the limit, else
    /// [`ClipboardError::NoFormat`]; no items empty the clipboard. A measuring run, or a frame of synthetic input
    /// ([`Clipboard::set_synthetic`](craft_platform::clipboard::Clipboard::set_synthetic)), renders and writes nothing
    /// and answers `Written::Fenced`.
    pub fn copy(&self, local: Option<Arc<dyn Any + Send + Sync>>, items: &[ClipItem]) -> Result<Written, ClipboardError> {
        if !crate::runtime::measure::effect(&self.ctx, "clipboard::copy") || clipboard::with(&self.ctx, |clipboard| clipboard.is_synthetic()) {
            return Ok(Written::Fenced);
        }
        let parts = items.iter().map(ClipItem::part).collect::<Result<Vec<_>, _>>()?;
        let mut copy = ClipCopy::new(parts);
        if let Some(local) = local {
            copy = copy.local(local);
        }
        clipboard::with(&self.ctx, |clipboard| clipboard.copy(copy))
    }

    /// Whether writes through this handle only queue an egui output command rather than writing synchronously to
    /// a host clipboard (so completion cannot be confirmed here).
    pub fn is_queued(&self) -> bool {
        clipboard::is_queued(&self.ctx)
    }

    /// The snapshot of this process's last [`copy`](Self::copy) while the clipboard still holds it, if it is a `T`
    /// ([`Clipboard::own_copy`](craft_platform::clipboard::Clipboard::own_copy)); none over egui's own clipboard,
    /// which can't be read back to tell the copy is still there.
    pub fn own_copy<T: Any + Send + Sync>(&self) -> Option<Arc<T>> {
        clipboard::with(&self.ctx, |clipboard| clipboard.own_copy::<T>())
    }

    /// The first of `mimes` the installed clipboard holds.
    pub fn read(&self, mimes: &[&str]) -> Result<Option<Flavor>, ClipboardError> {
        clipboard::with(&self.ctx, |clipboard| clipboard.read(mimes))
    }

    /// The clipboard's text.
    pub fn read_text(&self) -> Result<Option<String>, ClipboardError> {
        clipboard::with(&self.ctx, |clipboard| clipboard.read_text())
    }

    /// The clipboard's image as straight-alpha RGBA8 pixels; `ColorImage::from_rgba_unmultiplied` turns them back.
    pub fn read_image(&self) -> Result<Option<ClipboardImage>, ClipboardError> {
        clipboard::with(&self.ctx, |clipboard| clipboard.read_image())
    }

    /// The files the clipboard holds.
    pub fn read_files(&self) -> Result<Option<Vec<PathBuf>>, ClipboardError> {
        clipboard::with(&self.ctx, |clipboard| clipboard.read_files())
    }

    /// Whether the clipboard holds one of `mimes`.
    pub fn has(&self, mimes: &[&str]) -> bool {
        clipboard::with(&self.ctx, |clipboard| clipboard.has(mimes))
    }

    /// Whether the clipboard still holds what this app last offered.
    pub fn holds_ours(&self) -> bool {
        clipboard::with(&self.ctx, |clipboard| clipboard.holds_ours())
    }

    /// The MIME names of the formats on the clipboard.
    pub fn formats(&self) -> Vec<String> {
        clipboard::with(&self.ctx, |clipboard| clipboard.formats())
    }

    /// Whether a late paste offer arrived this frame; true in every pass of that frame.
    pub fn arrived(&self) -> bool {
        clipboard::arrived(&self.ctx)
    }

    /// Offers `items` as one offer ([`offer`](Self::offer)), for a caller that does not ask what was kept.
    pub fn put(&self, items: &[ClipItem]) {
        let _ = self.offer(items);
    }

    /// The pasted content: ready in the pass that delivers the paste to the focused component that lists Paste.
    pub fn paste(&self) -> &Pending<ClipContent, ClipError> {
        &self.slot
    }
}
