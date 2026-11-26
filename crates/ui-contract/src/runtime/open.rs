//! What the app asks the host to open: URLs, files and folders to reveal.

use std::path::PathBuf;

use egui::Context;

/// What the app asks the host to open. The framework's one route for opening: `Cx::open_url` and `request_open` push
/// it, and the host opens it through `run`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OpenRequest {
    /// A web address, in a new tab where the platform has tabs and `new_tab` is set.
    Url {
        /// The address to open.
        url: String,
        /// Whether to open it in a new tab.
        new_tab: bool,
    },
    /// A file, in the system's default application for it.
    File(PathBuf),
    /// A file or folder, shown in the system's file manager.
    Reveal(PathBuf),
}

/// Appends the request to the frame output (`FrameOutput::opened`); the host gets it once, at the next `take_output`.
/// A measuring pass queues nothing.
// owed by platform-w6: pf.C11b (the pilot app batch reaches it; platform-w6 writes the behaviour)
pub fn request_open(ctx: &Context, request: OpenRequest) {
    let _ = (ctx, request);
}

/// The one runner: opens the request through the platform. A late failure of a `Reveal` is pushed into
/// `FrameOutput::open_failures`; an immediate failure is the returned `Err`.
// owed by platform-w6: pf.C11c (the pilot app batch reaches it; platform-w6 writes the behaviour)
pub fn run(ctx: &Context, request: &OpenRequest) -> Result<(), String> {
    let _ = (ctx, request);
    Err("opening is not available yet".to_owned())
}
