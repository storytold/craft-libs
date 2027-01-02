//! `TextureCache`, the icon texture path, and beside it the keyed `TextureStore` with its background
//! `TextureLoader`.

mod asset_revision;
pub use asset_revision::AssetRevision;
mod limits;
mod loader;
mod store;
mod words;

pub use limits::{MAX_TEXTURE, average_image, fit_image, reduce_image, texture_factor, texture_side};
pub use loader::{LoadFailure, LoadResult, LoadedPicture, LoaderOptions, Priority, TextureLoader};
pub use store::{
    CachedTexture, Revision, Serials, TextureBudget, TextureKey, TextureLedger, TextureState, TextureStatistics, TextureStore, TextureStoreOptions,
};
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
use std::sync::atomic::{AtomicU64, Ordering};

/// One cached texture and the frame that last asked for it.
#[derive(Clone)]
struct Entry {
    /// `None` for a key whose image had nothing to draw.
    handle: Option<Arc<TextureHandle>>,
    used: SeenFrame,
}

impl Entry {
    fn texture_id(self, ctx: &Context) -> Option<TextureId> {
        let handle = self.handle?;
        let id = handle.id();
        crate::runtime::replay::journal_distinct(
            ctx,
            || RecordedPicture { handle: (*handle).clone(), seen: self.used, page: None },
            |ctx, picture| picture.mark_seen(ctx),
        );
        Some(id)
    }
}

/// The last frame a stored picture or a shared page was seen, shared with the recordings that draw it: a replay marks it
/// without the store, its key or its lock.
type SeenFrame = Arc<AtomicU64>;

/// A cached picture given to a run being recorded. The replayed paint names it by `(TextureId, uv)`, so the
/// recording holds the texture, and the lease of the shared page when it is on one: no eviction, `retain`, `forget` or
/// `clear` frees or overwrites what a replay draws. Each replay marks the entry seen, as the run did.
#[derive(Clone)]
struct RecordedPicture {
    handle: TextureHandle,
    seen: SeenFrame,
    /// The shared page's lease, which is also its own seen frame.
    page: Option<SeenFrame>,
}

impl RecordedPicture {
    fn mark_seen(&self, ctx: &Context) {
        let frame = pass::root_frame_nr(ctx);
        for seen in std::iter::once(&self.seen).chain(&self.page) {
            seen.store(frame, Ordering::Relaxed);
        }
    }
}

impl PartialEq for RecordedPicture {
    fn eq(&self, other: &Self) -> bool {
        self.handle.id() == other.handle.id() && Arc::ptr_eq(&self.seen, &other.seen)
    }
}

impl std::fmt::Debug for RecordedPicture {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RecordedPicture").field("texture", &self.handle.id()).field("packed", &self.page.is_some()).finish_non_exhaustive()
    }
}

impl crate::runtime::Shift for RecordedPicture {
    fn shifted(&self, _: &egui::RecordShift) -> Self {
        self.clone()
    }

    fn snapped(&self, _: &Self, _: f32) -> Self {
        self.clone()
    }
}

/// The textures of one context by key hash. A handle that is dropped frees its texture, so the cache owns them.
#[derive(Default)]
struct Loaded {
    handles: HashMap<u64, Entry>,
}

impl Loaded {
    /// Drops the entries no frame asked for lately, oldest first, until the cache is within `CAPACITY`. An entry
    /// that `frame` or the one before it asked for stays: a view later in this frame can still draw it.
    fn evict(&mut self, frame: u64) {
        let excess = self.handles.len().saturating_sub(TextureCache::CAPACITY);
        if excess == 0 {
            return;
        }
        let mut stale: Vec<(u64, u64)> = self
            .handles
            .iter()
            .filter_map(|(hash, entry)| {
                let used = entry.used.load(Ordering::Relaxed);
                (used < frame.saturating_sub(1)).then_some((used, *hash))
            })
            .collect();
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
            loaded.handles.get(&hash).map(|entry| {
                entry.used.store(frame, Ordering::Relaxed);
                entry.clone()
            })
        });
        if let Some(entry) = known {
            return entry.texture_id(ctx);
        }
        // The image is built and uploaded outside the service lock: neither calls back into the cache.
        let handle = image().map(|image| Arc::new(textures::load(ctx, format!("craft_ui/{hash:016x}"), image, options)));
        let entry = memory::with(ctx, |loaded: &mut Loaded| {
            let entry = loaded.handles.entry(hash).or_insert_with(|| Entry { handle, used: SeenFrame::default() });
            entry.used.store(frame, Ordering::Relaxed);
            let entry = entry.clone();
            loaded.evict(frame);
            entry
        });
        entry.texture_id(ctx)
    }

    /// The number of textures the context holds.
    pub fn len(ctx: &Context) -> usize {
        memory::with(ctx, |loaded: &mut Loaded| loaded.handles.len()) + Self::packed_store(ctx).statistics(ctx).entries
    }

    /// Whether the context holds no texture.
    pub fn is_empty(ctx: &Context) -> bool {
        Self::len(ctx) == 0
    }

    /// Drops every texture of the context; the next request loads again.
    pub fn clear(ctx: &Context) {
        memory::with(ctx, |loaded: &mut Loaded| loaded.handles.clear());
        Self::packed_store(ctx).purge(ctx);
    }

    /// Packed icon atlas store: small icons share 512×512 (1 MiB) pages instead of allocating
    /// hundreds of standalone GPU textures.
    fn packed_store(ctx: &Context) -> TextureStore<u64> {
        TextureStore::in_context(
            ctx,
            "craft_ui/atlas",
            TextureStoreOptions::thumbnails().budget(TextureBudget::new(8 * 1024 * 1024, 512)).packed(256),
        )
    }

    /// Like [`Self::texture_if`], but packs small `TextureOptions::LINEAR` images (such as UI
    /// icons) onto shared atlas pages and returns a [`CachedTexture`] carrying its `uv()`.
    pub fn packed_if<K: Hash + 'static>(ctx: &Context, key: K, image: impl FnOnce() -> Option<ColorImage>) -> Option<CachedTexture> {
        let mut hasher = DefaultHasher::new();
        TypeId::of::<K>().hash(&mut hasher);
        key.hash(&mut hasher);
        let hash = hasher.finish();
        let texture = Self::packed_store(ctx).get_or_put_if(ctx, hash, Revision::new(1), image)?;
        crate::runtime::replay::journal_distinct(ctx, || (), |ctx, _| Self::packed_store(ctx).evict_once_per_frame(ctx));
        Some(texture)
    }
}
