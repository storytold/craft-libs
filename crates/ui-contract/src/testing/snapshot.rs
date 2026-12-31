//! Stories rendered to images offscreen: egui's wgpu test renderer over what [`Frames`](super::Frames) recorded with
//! `record_paint`. The renderer prefers a software adapter, so it runs without a display or a GPU.

use crate::runtime::egui::fixture::FullOutput;
use crate::runtime::overlay;
use egui::{Context, Rect, TextureId, TexturesDelta};
use egui_kittest::TestRenderer;
use egui_kittest::wgpu::WgpuTestRenderer;
use std::collections::HashSet;

pub use image::RgbaImage;

/// A wgpu device and egui renderer that renders one context's frames after another's.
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
    /// A renderer on the preferred adapter.
    ///
    /// # Panics
    /// When wgpu finds no adapter.
    pub fn new() -> Self {
        Renderer { inner: WgpuTestRenderer::new(), textures: HashSet::new() }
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
        free_now(&mut self.inner, std::mem::take(&mut self.textures));
    }
}

/// Frees `textures` and the ones freed by the last step. A renderer keeps what one step frees until the next, so the
/// second, empty step frees them.
fn free_now(renderer: &mut impl TestRenderer, textures: HashSet<TextureId>) {
    renderer.handle_delta(&mut TexturesDelta { set: Default::default(), free: textures.into_iter().collect() });
    renderer.handle_delta(&mut TexturesDelta::default());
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

#[cfg(feature = "suite")]
pub(crate) mod trials {
    use super::{Context, FullOutput, HashSet, RgbaImage, TestRenderer, TextureId, TexturesDelta, free_now};
    use crate::testing::trial;

    /// The textures of a renderer that frees what one step names at the next step, as [`TestRenderer`] asks.
    #[derive(Default)]
    struct Held {
        textures: HashSet<TextureId>,
        to_free: HashSet<TextureId>,
    }

    impl TestRenderer for Held {
        fn handle_delta(&mut self, delta: &mut TexturesDelta) {
            for id in self.to_free.drain() {
                self.textures.remove(&id);
            }
            self.textures.extend(delta.set.drain().map(|(id, _)| id));
            self.to_free.extend(delta.free.drain());
        }

        fn render(&mut self, _ctx: &Context, _output: &FullOutput) -> Result<RgbaImage, String> {
            Err("nothing is drawn".to_owned())
        }
    }

    /// A finished context leaves no texture in the renderer: neither the ones it still used nor the ones its last
    /// step freed.
    #[trial]
    fn a_finished_context_leaves_no_texture_in_the_renderer() {
        let [used, freed] = [TextureId::Managed(1), TextureId::Managed(2)];
        for in_use in [HashSet::from([used]), HashSet::new()] {
            let mut renderer = Held { textures: in_use.iter().copied().chain([freed]).collect(), to_free: HashSet::from([freed]) };
            free_now(&mut renderer, in_use);
            assert!(renderer.textures.is_empty(), "still held: {:?}", renderer.textures);
        }
    }
}
