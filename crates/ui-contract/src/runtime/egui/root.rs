//! The windowless logical root: eframe's `RootViewportMode::Windowless` runs the app's logic as `ViewportId::ROOT`
//! with no OS window, so every document is a child viewport and nothing the root asks of a window or the platform
//! reaches one. This module sends it to the document that has the user's focus instead.
//!
//! eframe discards the root's platform output (clipboard, URLs, IME, cursor) and every root viewport command except
//! `Close` and `CancelClose`. A copy or an open-URL asked in a root pass is held and sent in the next pass of a
//! document viewport; window commands go to the document straight away. IME and cursor are not held: they describe
//! the pointer and focus of one window, and the root has neither.

use super::{memory, viewports};
use egui::{ColorImage, Context, Id, ViewportId};

/// A platform effect asked in a root pass, held for a document's pass.
#[derive(Clone)]
enum Held {
    Text(String),
    Image(ColorImage),
    Url(String, bool),
}

fn flag() -> Id {
    memory::unique("craft_ui.root.windowless")
}

fn last() -> Id {
    memory::unique("craft_ui.root.owner")
}

fn queue() -> Id {
    memory::unique("craft_ui.root.held")
}

/// Declares that the root of `ctx` has no OS window (`InstallSpec::windowless_root`).
pub(crate) fn declare(ctx: &Context) {
    memory::put(ctx, flag(), true);
}

/// Whether the root of `ctx` has no OS window.
pub(crate) fn windowless(ctx: &Context) -> bool {
    memory::peek_copy::<bool>(ctx, flag()).unwrap_or(false)
}

/// The viewport that takes what is asked of the root: the root itself with a window; else the child that reports
/// focus, else the document focused last, else the first document, else (no window is open) the root.
pub(crate) fn owner(ctx: &Context) -> ViewportId {
    if !windowless(ctx) {
        return ViewportId::ROOT;
    }
    let open: Vec<(ViewportId, bool)> =
        viewports::reported(ctx).into_iter().filter(|(id, _)| *id != ViewportId::ROOT).map(|(id, facts)| (id, facts.focus_reported)).collect();
    if let Some((id, _)) = open.iter().find(|(_, focused)| *focused) {
        if crate::runtime::windows::is_document(ctx, *id) {
            memory::put(ctx, last(), *id);
        }
        return *id;
    }
    let remembered = memory::peek_copy::<ViewportId>(ctx, last()).filter(|last| open.iter().any(|(id, _)| id == last));
    remembered.or_else(|| open.iter().map(|(id, _)| *id).find(|id| crate::runtime::windows::is_document(ctx, *id))).unwrap_or(ViewportId::ROOT)
}

/// Where a command or request for `viewport` goes: a windowless root's goes to [`owner`].
pub(crate) fn target(ctx: &Context, viewport: ViewportId) -> ViewportId {
    if viewport == ViewportId::ROOT { owner(ctx) } else { viewport }
}

/// Holds `item` when the running pass is a windowless root's, and asks the owner for a pass to send it in.
fn hold(ctx: &Context, item: Held) -> Option<Held> {
    if !windowless(ctx) || ctx.viewport_id() != ViewportId::ROOT {
        return Some(item);
    }
    let mut held = memory::take::<Vec<Held>>(ctx, queue()).unwrap_or_default();
    held.push(item);
    memory::put(ctx, queue(), held);
    crate::runtime::egui::repaint::request_of(ctx, owner(ctx));
    None
}

/// Copies `text` to the system clipboard through the running pass's output.
pub(crate) fn copy_text(ctx: &Context, text: String) {
    if let Some(Held::Text(text)) = hold(ctx, Held::Text(text)) {
        ctx.copy_text(text);
    }
}

/// Copies `image` to the system clipboard through the running pass's output.
pub(crate) fn copy_image(ctx: &Context, image: ColorImage) {
    if let Some(Held::Image(image)) = hold(ctx, Held::Image(image)) {
        ctx.copy_image(image);
    }
}

/// Asks the platform to open `url` through the running pass's output.
pub(crate) fn open_url(ctx: &Context, url: &str, new_tab: bool) {
    if let Some(Held::Url(url, new_tab)) = hold(ctx, Held::Url(url.to_owned(), new_tab)) {
        ctx.open_url(if new_tab { egui::OpenUrl::new_tab(url) } else { egui::OpenUrl::same_tab(url) });
    }
}

/// At the start of a document's pass: sends what a root pass held.
pub(crate) fn flush(ctx: &Context) {
    if !windowless(ctx) || ctx.viewport_id() == ViewportId::ROOT {
        return;
    }
    for item in memory::take::<Vec<Held>>(ctx, queue()).unwrap_or_default() {
        match item {
            Held::Text(text) => ctx.copy_text(text),
            Held::Image(image) => ctx.copy_image(image),
            Held::Url(url, new_tab) => ctx.open_url(if new_tab { egui::OpenUrl::new_tab(url) } else { egui::OpenUrl::same_tab(url) }),
        }
    }
}
