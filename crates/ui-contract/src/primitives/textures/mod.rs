//! `TextureCache`, the icon texture path, and beside it the keyed `TextureStore` with its background
//! `TextureLoader`.

mod limits;
mod loader;
mod store;
mod words;

pub use limits::{MAX_TEXTURE, fit_image, reduce_image, texture_factor, texture_side};
pub use loader::{LoadFailure, LoadResult, LoadedPicture, LoaderOptions, Priority, TextureLoader};
pub use store::{CachedTexture, Revision, Serials, TextureBudget, TextureKey, TextureState, TextureStatistics, TextureStore, TextureStoreOptions};
pub use words::TextureWords;

/// The tint that leaves a texture's own colours as they are: every texel is multiplied by white.
#[doc(hidden)]
pub const UNTINTED: Color32 = Color32::from_gray(u8::MAX);

mod thumbnails;
#[cfg(feature = "testing")]
pub use thumbnails::FakeThumbSource;
#[cfg(feature = "testing")]
pub(crate) use thumbnails::fake_thumb_image;
pub use thumbnails::{
    StateLook, ThumbFit, ThumbJob, ThumbPaint, ThumbRender, ThumbRequest, ThumbSource, ThumbnailOptions, Thumbnails, fit_rect, thumb_image,
};

use crate::runtime::egui::{memory, pass, textures};
use egui::{Color32, ColorImage, Context, TextureHandle, TextureId, TextureOptions};
use std::any::TypeId;
use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::Arc;

/// One cached texture and the frame that last asked for it.
struct Entry {
    /// `None` for a key whose image had nothing to draw.
    handle: Option<Arc<TextureHandle>>,
    used: u64,
}

/// A replayed mesh refers to its texture by ID. Keep the image alive for the lifetime of the
/// recorded paint, even when new icons evict its entry from the lookup cache.
#[derive(Clone, PartialEq)]
struct RecordedTexture(Arc<TextureHandle>);

impl std::fmt::Debug for RecordedTexture {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        std::fmt::Debug::fmt(&self.0.id(), f)
    }
}

impl crate::runtime::Shift for RecordedTexture {
    fn shifted(&self, _: &egui::RecordShift) -> Self {
        self.clone()
    }

    fn snapped(&self, _: &Self, _: f32) -> Self {
        self.clone()
    }
}

fn texture_id(ctx: &Context, handle: Arc<TextureHandle>) -> TextureId {
    let id = handle.id();
    crate::runtime::replay::journal_distinct(ctx, || RecordedTexture(handle), |_, _| {});
    id
}

/// The textures of one context by key hash. A handle that is dropped frees its texture, so the cache owns them.
#[derive(Default)]
struct Loaded {
    handles: HashMap<u64, Entry>,
}

impl Loaded {
    /// Drops the entries no frame asked for lately, oldest first, until the cache is within `CAPACITY`. An entry
    /// that `frame` asked for stays: its texture is in this frame's shapes.
    fn evict(&mut self, frame: u64) {
        let excess = self.handles.len().saturating_sub(TextureCache::CAPACITY);
        if excess == 0 {
            return;
        }
        let mut stale: Vec<(u64, u64)> =
            self.handles.iter().filter(|(_, entry)| entry.used < frame).map(|(hash, entry)| (entry.used, *hash)).collect();
        stale.sort_unstable();
        for (_, hash) in stale.into_iter().take(excess) {
            self.handles.remove(&hash);
        }
    }
}

/// The texture cache of a context: components keep a cache key and ask for the texture when they paint.
pub struct TextureCache;

impl TextureCache {
    /// The number of textures above which the cache drops those no frame asked for lately.
    pub const CAPACITY: usize = 256;

    /// The texture for `key`: loads `image()` on the first request and returns the same texture afterwards. A key
    /// names everything the image depends on (icon, pixel size, stroke, mirroring), so a changed input is a
    /// different key. Keys of different types never meet. A component asks again in every frame it paints the
    /// texture; a texture nobody asks for while the cache is over `CAPACITY` is freed.
    pub fn texture<K: Hash + 'static>(ctx: &Context, key: K, image: impl FnOnce() -> ColorImage) -> TextureId {
        Self::texture_with(ctx, key, TextureOptions::LINEAR, image)
    }

    /// The texture for `key` sampled with `options` (a repeating pattern, nearest filtering); see [`Self::texture`].
    /// The options are part of the key.
    pub fn texture_with<K: Hash + 'static>(ctx: &Context, key: K, options: TextureOptions, image: impl FnOnce() -> ColorImage) -> TextureId {
        // The image is always made, so the lookup always answers.
        Self::lookup(ctx, key, options, || Some(image())).unwrap_or_default()
    }

    /// The texture for `key`, or `None` when `image` has nothing to draw; the answer is kept like a texture, so
    /// `image` runs once per key. An icon layer with no part is not painted.
    pub fn texture_if<K: Hash + 'static>(ctx: &Context, key: K, image: impl FnOnce() -> Option<ColorImage>) -> Option<TextureId> {
        Self::lookup(ctx, key, TextureOptions::LINEAR, image)
    }

    fn lookup<K: Hash + 'static>(ctx: &Context, key: K, options: TextureOptions, image: impl FnOnce() -> Option<ColorImage>) -> Option<TextureId> {
        let mut hasher = DefaultHasher::new();
        TypeId::of::<K>().hash(&mut hasher);
        key.hash(&mut hasher);
        options.hash(&mut hasher);
        let hash = hasher.finish();
        let frame = pass::root_frame_nr(ctx);
        let known = memory::with(ctx, |loaded: &mut Loaded| {
            loaded.handles.get_mut(&hash).map(|entry| {
                entry.used = frame;
                entry.handle.clone()
            })
        });
        if let Some(handle) = known {
            return handle.map(|handle| texture_id(ctx, handle));
        }
        // The image is built and uploaded outside the service lock: neither calls back into the cache.
        let handle = image().map(|image| Arc::new(textures::load(ctx, format!("craft_ui/{hash:016x}"), image, options)));
        let handle = memory::with(ctx, |loaded: &mut Loaded| {
            let handle = loaded.handles.entry(hash).or_insert(Entry { handle, used: frame }).handle.clone();
            loaded.evict(frame);
            handle
        });
        handle.map(|handle| texture_id(ctx, handle))
    }

    /// The number of textures the context holds.
    pub fn len(ctx: &Context) -> usize {
        memory::with(ctx, |loaded: &mut Loaded| loaded.handles.len())
    }

    /// Whether the context holds no texture.
    pub fn is_empty(ctx: &Context) -> bool {
        Self::len(ctx) == 0
    }

    /// Drops every texture of the context; the next request loads again.
    pub fn clear(ctx: &Context) {
        memory::with(ctx, |loaded: &mut Loaded| loaded.handles.clear());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recorded_icon_texture_survives_cache_eviction_until_the_record_drops() {
        let ctx = Context::default();
        let mut output = ctx.run_ui(Default::default(), |ui| {
            crate::runtime::replay::open(&ctx);
            let id = TextureCache::texture(&ctx, "recorded", || ColorImage::filled([2, 2], Color32::WHITE));
            let record = crate::runtime::replay::close(&ctx, ui.layer_id());
            TextureCache::clear(&ctx);
            assert!(ctx.tex_manager().read().meta(id).is_some());
            drop(record);
            assert!(ctx.tex_manager().read().meta(id).is_none());
        });
        output.textures_delta.clear();
    }
}
