//! What the app asks the host to open: URLs, files and folders to reveal.

use std::path::PathBuf;

use egui::Context;

/// What the app asks the host to open. The framework's one route for opening: `Cx::open_url` and `request_open` push
/// it, and the host opens it through `run`.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum OpenRequest {
    /// A web address, in a new tab where the platform has tabs and `new_tab` is set.
    #[non_exhaustive]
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

impl OpenRequest {
    /// A web address, optionally opened in a new tab.
    pub fn url(url: impl Into<String>, new_tab: bool) -> Self {
        Self::Url { url: url.into(), new_tab }
    }
}

/// Appends the request to the frame output (`FrameOutput::opened`); the host gets it once, at the next `take_output`.
/// A measuring pass queues nothing.
pub fn request_open(ctx: &Context, request: OpenRequest) {
    if crate::runtime::measure::effect(ctx, "open_url") {
        crate::runtime::frame::push_opened(ctx, request);
    }
}

/// The one runner: opens the request through the platform. A late failure of a `Reveal` is pushed into
/// `FrameOutput::open_failures`; an immediate failure is the returned `Err`.
pub fn run(ctx: &Context, request: &OpenRequest) -> Result<(), String> {
    match request {
        OpenRequest::Url { url, new_tab } => {
            #[cfg(target_arch = "wasm32")]
            if !new_tab {
                ctx.open_url(egui::OpenUrl::same_tab(url));
                return Ok(());
            }
            #[cfg(not(target_arch = "wasm32"))]
            let _ = (ctx, new_tab);
            craft_platform::open::open_external(url)
        }
        OpenRequest::File(path) => {
            #[cfg(not(target_arch = "wasm32"))]
            {
                craft_platform::open::open_file(path)
            }
            #[cfg(target_arch = "wasm32")]
            {
                let _ = path;
                Err("Opening files is unavailable on this platform".to_owned())
            }
        }
        OpenRequest::Reveal(path) => {
            #[cfg(not(target_arch = "wasm32"))]
            {
                let ctx = ctx.clone();
                let request = request.clone();
                let path = path.clone();
                std::thread::Builder::new()
                    .name("reveal".to_owned())
                    .spawn(move || {
                        if let Err(error) = craft_platform::open::reveal(&path) {
                            crate::runtime::frame::push_open_failure(&ctx, request, error);
                            ctx.request_repaint();
                        }
                    })
                    .map(|_| ())
                    .map_err(|error| error.to_string())
            }
            #[cfg(target_arch = "wasm32")]
            {
                let _ = path;
                Err("Revealing files is unavailable on this platform".to_owned())
            }
        }
    }
}
