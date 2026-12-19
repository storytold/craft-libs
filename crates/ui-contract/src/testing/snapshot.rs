//! Stories rendered to images offscreen: egui's wgpu test renderer over what [`Frames`](super::Frames) recorded with
//! `record_paint`. The renderers prefer a software adapter, so they run without a display or a GPU.

use crate::runtime::egui::fixture::FullOutput;
use crate::runtime::overlay;
use egui::{Context, Rect, TextureId, TexturesDelta};
use egui_kittest::TestRenderer as _;
use egui_kittest::wgpu::{WgpuTestRenderer, create_render_state, default_wgpu_setup};
use egui_wgpu::{RendererOptions, WgpuSetup, WgpuSetupExisting};
use std::collections::HashSet;
use std::sync::OnceLock;

pub use image::RgbaImage;

/// An egui renderer on the process's one wgpu device, which renders one context's frames after another's.
pub struct Renderer {
    inner: WgpuTestRenderer,
    /// The textures the current context has set, which [`Renderer::finish`] frees.
    textures: HashSet<TextureId>,
}

impl Default for Renderer {
    fn default() -> Self {
        Self::new()
    }
}

impl Renderer {
    /// A renderer on the process's wgpu device, which the first renderer makes on the preferred adapter.
    ///
    /// # Panics
    /// When wgpu finds no adapter.
    pub fn new() -> Self {
        Renderer { inner: WgpuTestRenderer::from_setup(WgpuSetup::Existing(shared_device().clone())), textures: HashSet::new() }
    }

    /// The image of `paint` (from [`Frames::take_paint`](super::Frames::take_paint)) at the context's pixels per point,
    /// over a transparent ground. The texture changes in `paint` are applied first.
    ///
    /// # Errors
    /// When wgpu fails to render or read back the image.
    pub fn render(&mut self, ctx: &Context, mut paint: FullOutput) -> Result<RgbaImage, String> {
        self.textures.extend(paint.textures_delta.set.keys().copied());
        for id in &paint.textures_delta.free {
            self.textures.remove(id);
        }
        self.inner.handle_delta(&mut paint.textures_delta);
        self.inner.render(ctx, &paint)
    }

    /// Frees the textures of the context rendered last, before the renderer takes another context's frames.
    pub fn finish(&mut self) {
        let mut delta = TexturesDelta { set: Default::default(), free: self.textures.drain().collect() };
        self.inner.handle_delta(&mut delta);
    }
}

/// The wgpu device every [`Renderer`] in the process draws with, made on first use and kept until the process exits.
///
/// Renderers with a device each crash the process now and then (SIGSEGV in libvulkan's `loader_get_icd_and_device`)
/// when they run on several threads, as story-render's workers and parallel tests do: the Vulkan loader adds and frees
/// its device records under one lock while other calls walk them under another (seen with libvulkan 1.4.341 and Mesa's
/// lavapipe). The walks also happen while a device renders, so a lock around creating and dropping renderers still
/// crashes. With one device that is never destroyed, the records do not change after the first renderer is made.
fn shared_device() -> &'static WgpuSetupExisting {
    static DEVICE: OnceLock<WgpuSetupExisting> = OnceLock::new();
    DEVICE.get_or_init(|| {
        let state = create_render_state(default_wgpu_setup(), RendererOptions::PREDICTABLE);
        WgpuSetupExisting {
            instance: state.instance.clone(),
            adapter: state.adapter.clone(),
            device: state.device.clone(),
            queue: state.queue.clone(),
        }
    })
}

/// The screen rects the layers shown last frame and not fading out paint in: popups, dialogs, windows shown as layers,
/// each within the region it is contained in. A layer's cover (a scrim) is not among them.
pub fn layer_rects(ctx: &Context) -> Vec<Rect> {
    overlay::open_entries(ctx).into_iter().map(|entry| entry.region.map_or(entry.rect, |region| entry.rect.intersect(region))).collect()
}

/// Whether a layer shown last frame and not fading out is modal (a dialog over the window).
pub fn modal_open(ctx: &Context) -> bool {
    overlay::open_entries(ctx).into_iter().any(|entry| entry.rank.is_modal())
}
