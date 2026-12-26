//! A renderer submits finished premultiplied images to the host GPU. The compositor owns
//! the video and the GPU resources used to place the finished foreground.
#![cfg(not(target_arch = "wasm32"))]

pub mod budget;
#[cfg(feature = "host")]
mod client;
#[cfg(feature = "host")]
mod composite;
#[cfg(feature = "host")]
mod effects;
mod protocol;
#[cfg(feature = "host")]
mod timing;
#[cfg(feature = "host")]
mod wait;

#[cfg(feature = "host")]
pub use client::{Client, FrameSource, Host, OpenRenderer, OpenSnapshot, Renderer, Source};
#[cfg(feature = "host")]
pub use effects::BufferEffects;
pub use protocol::{serve, serve_verified};
use serde::{Deserialize, Serialize};
pub type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

/// A per-frame setting for one of the compositor's point effects.
#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum BufferEffect {
    /// `ec.channel.invert` on all RGB channels. Mix ranges from 0 (original) to 1 (inverted).
    InvertRgb { mix: f32 },
    /// `ec.color.brightnesscontrast`. Brightness ranges from −150 to 150, contrast from
    /// −100 to 100. Legacy selects the linear operation instead of the modern tone curves.
    BrightnessContrast { brightness: f32, contrast: f32, legacy: bool },
}

/// Successful image handoffs. Control messages and timestamps are separate.
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Transfers {
    pub ipc_image_bytes: u64,
    pub host_upload_bytes: u64,
    pub renderer_readback_bytes: u64,
    pub renderer_upload_bytes: u64,
    pub renderer_gpu_frames: u64,
    pub renderer_cpu_frames: u64,
    pub frame_cache_hits: u64,
}
impl Transfers {
    #[cfg(feature = "host")]
    /// Accumulate the counters from another independent lane.
    pub fn add(&mut self, n: Self) {
        self.ipc_image_bytes += n.ipc_image_bytes;
        self.host_upload_bytes += n.host_upload_bytes;
        self.renderer_readback_bytes += n.renderer_readback_bytes;
        self.renderer_upload_bytes += n.renderer_upload_bytes;
        self.renderer_gpu_frames += n.renderer_gpu_frames;
        self.renderer_cpu_frames += n.renderer_cpu_frames;
        self.frame_cache_hits += n.frame_cache_hits;
    }
}
