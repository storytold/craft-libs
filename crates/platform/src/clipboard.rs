//! The system clipboard for copy and paste of text, rich text, images and files (N10.01).
//!
//! - [`Clipboard`]: the one write and read path every copy and paste command goes through. It
//!   applies the size limits ([`ClipboardLimits`]), keeps input injected by automation from
//!   replacing what the user copied ([`Clipboard::set_synthetic`]), and remembers what it wrote
//!   last so the app can tell its own copy from one made in another app
//!   ([`Clipboard::holds_ours`]).
//! - A copy ([`ClipCopy`], written by [`Clipboard::copy`]) is the app's own snapshot of what was
//!   copied plus the flavours other apps read, best first; a flavour is bytes now or a function
//!   that makes them ([`CopyPart`]), rendered when the copy is written. Paste asks
//!   [`Clipboard::own_copy`] first: while the clipboard holds this process's last copy, it gives the
//!   snapshot back, in any window of the process on the OS clipboard.
//! - [`ClipboardBackend`]: where the bytes go. `SystemClipboard` is the OS clipboard on the
//!   desktop (feature `clipboard-system`, opened on first use); [`EventClipboard`] is the
//!   browser's, fed from paste events, with a queue for pastes that arrive between passes
//!   ([`LateOffers`]), and `BrowserWriter` (feature `browser`, in a page) writes its copies;
//!   [`MemoryClipboard`] holds flavours in memory for tests and hosts without a clipboard.
//! - [`ClipboardProbe`]: asks a second clipboard handle on a worker thread whether Paste has
//!   something to take, so a slow clipboard owner never stalls a frame.
#![cfg_attr(
    not(target_arch = "wasm32"),
    doc = "- [`Reopen`]: a clipboard handle that, after a failure to open, is tried again only after a",
    doc = "  wait that grows from [`FIRST_WAIT`] to [`MAX_WAIT`]; a Copy or Paste waits [`USER_RETRY`] at",
    doc = "  most. One outage is logged once."
)]
//!
//! No egui.

mod backend;
#[cfg(all(unix, not(target_os = "macos"), not(target_arch = "wasm32"), any(test, feature = "clipboard-system")))]
mod bounded;
#[cfg(any(test, all(feature = "browser", target_arch = "wasm32")))]
mod browser_copy;
#[cfg(all(feature = "browser", target_arch = "wasm32"))]
mod browser_writer;
mod convert;
#[cfg(all(feature = "clipboard-system", not(target_arch = "wasm32"), any(windows, test)))]
mod dib;
mod event;
mod facade;
mod memory;
#[cfg(all(feature = "clipboard-system", not(target_arch = "wasm32")))]
mod offer;
#[cfg(any(
    all(target_os = "macos", any(feature = "clipboard-system", feature = "drag-out-system")),
    all(test, feature = "clipboard-system", not(target_arch = "wasm32"))
))]
mod pasteboard;
#[cfg(all(feature = "drag-out-system", any(target_os = "macos", all(test, feature = "clipboard-system", not(target_arch = "wasm32")))))]
mod pasteboard_drag;
#[cfg(any(all(feature = "clipboard-system", not(target_arch = "wasm32")), all(feature = "drag-out-system", target_os = "macos")))]
mod plan;
mod probe;
#[cfg(not(target_arch = "wasm32"))]
mod reopen;
mod types;

pub use backend::*;
#[cfg(all(feature = "browser", target_arch = "wasm32"))]
pub use browser_writer::BrowserWriter;
#[cfg(feature = "drag-out")]
pub(crate) use convert::rgba8_is_whole;
pub use event::*;
pub use facade::*;
pub use memory::MemoryClipboard;
#[cfg(all(feature = "clipboard-system", windows))]
pub use offer::ClipboardSession;
#[cfg(all(feature = "drag-out-system", target_os = "macos"))]
pub(crate) use pasteboard_drag::PasteboardDrag;
pub use probe::*;
#[cfg(not(target_arch = "wasm32"))]
pub use reopen::*;
pub use types::*;

// The probe's backend lives on its worker.
const _: () = {
    const fn sendable<T: Send>() {}
    sendable::<EventClipboard>();
};
