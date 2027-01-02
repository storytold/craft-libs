//! `TextureStore` and `TextureLoader`: revisions, eviction, region updates and background jobs.

use craft_behavior::PixelSize;
use craft_host::ManualJobs;
use craft_host::queue::Cancel;
use craft_ui::primitives::{
    LoadResult, LoadedPicture, LoaderOptions, Priority, Revision, TextureBudget, TextureLoader, TextureState, TextureStore, TextureStoreOptions,
    average_image,
};
use craft_ui::testing::{Frames, trial};
use egui::{Color32, ColorImage, Context, Rect, TextureId, pos2};
use std::cell::Cell;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

const SMALL: usize = 4;

const LARGE: usize = 8;

const KEPT_ENTRIES: usize = 2;

const QUIET_FRAMES: usize = 3;

fn shade(level: u8) -> Color32 {
    Color32::from_gray(level)
}

fn square(side: usize, color: Color32) -> ColorImage {
    ColorImage::filled([side, side], color)
}

fn next_frame(frames: &mut Frames) {
    frames.idle(1, |_| {});
}

fn ready(state: &TextureState) -> bool {
    matches!(state, TextureState::Ready(_))
}

fn store_with(ctx: &Context, salt: &str, budget: TextureBudget) -> TextureStore<u32> {
    TextureStore::in_context(ctx, salt, TextureStoreOptions::thumbnails().budget(budget))
}

/// Each texel of a reduced image is the average of the area it covers, whole pixels or parts of them, in premultiplied
/// values. No side is enlarged or reduced to nothing.
#[trial]
fn an_averaged_image_holds_the_mean_of_the_area_each_texel_covers() {
    let clear_and_red = vec![Color32::TRANSPARENT, Color32::from_rgb(200, 0, 0)];
    let cases = [
        ("parts of a pixel", [3, 1], vec![shade(0), shade(90), shade(180)], [2, 1], [2, 1], vec![shade(30), shade(150)]),
        ("rows", [1, 4], vec![shade(10), shade(20), shade(100), shade(200)], [1, 2], [1, 2], vec![shade(15), shade(150)]),
        ("a transparent pixel", [2, 1], clear_and_red, [1, 1], [1, 1], vec![Color32::from_rgba_premultiplied(100, 0, 0, 128)]),
        ("one side larger", [2, 2], vec![shade(0), shade(100), shade(50), shade(150)], [1, 9], [1, 2], vec![shade(50), shade(100)]),
        ("no side left", [2, 1], vec![shade(40), shade(60)], [0, 0], [1, 1], vec![shade(50)]),
        ("no pixels", [0, 0], Vec::new(), [4, 4], [0, 0], Vec::new()),
    ];
    for (what, size, pixels, to, expected_size, expected) in cases {
        let averaged = average_image(&ColorImage::new(size, pixels), to);
        assert_eq!((averaged.size, averaged.pixels), (expected_size, expected), "{what}");
    }
}

#[trial]
fn over_budget_the_oldest_unseen_entry_goes_first_and_a_fresh_entry_stays() {
    let mut frames = Frames::new();
    let ctx = frames.ctx.clone();
    let by_count = store_with(&ctx, "by-count", TextureBudget::new(usize::MAX, KEPT_ENTRIES));
    for key in 0..4 {
        by_count.put(&ctx, key, Revision::new(1), square(2, shade(40)));
        frames.idle(QUIET_FRAMES, |_| {});
    }
    let stats = by_count.statistics(&ctx);
    assert_eq!((stats.entries, stats.evicted), (KEPT_ENTRIES, 2));
    assert_eq!(by_count.state(&ctx, &0, Revision::new(1)), TextureState::Missing);
    assert!(ready(&by_count.state(&ctx, &3, Revision::new(1))));

    let crowded = store_with(&ctx, "crowded", TextureBudget::new(1, 1));
    for key in 0..3 {
        crowded.put(&ctx, key, Revision::new(1), square(2, shade(40)));
    }
    assert_eq!(crowded.statistics(&ctx).entries, 3, "entries put in this frame stay past the budget");
    next_frame(&mut frames);
    crowded.put(&ctx, 3, Revision::new(1), square(2, shade(40)));
    assert_eq!(crowded.statistics(&ctx).entries, 4, "entries of the previous frame stay too");
}

/// A retained CPU source belongs to exactly the texture revision that produced it, including replacement by a
/// picture with no retained source. Packed pictures must obey the same lifetime as standalone textures.
#[trial]
fn retained_sources_follow_the_texture_revision_and_release_on_replacement() {
    for packed in [false, true] {
        let frames = Frames::new();
        let ctx = &frames.ctx;
        let options = TextureStoreOptions::thumbnails().budget(TextureBudget::new(usize::MAX, usize::MAX));
        let options = if packed { options.packed_small() } else { options };
        let store = TextureStore::<u32>::in_context(ctx, "retained-revisions", options);
        let (first_revision, next_revision) = (Revision::new(1), Revision::new(2));
        let first = Arc::new(vec![40u8; SMALL * SMALL]);
        let first_weak = Arc::downgrade(&first);
        let texture = store.put_with_source(ctx, 1, first_revision, square(SMALL, shade(40)), first.clone(), first.len());
        {
            let held = store.source::<Vec<u8>>(ctx, &1, first_revision).expect("the matching typed source");
            assert!(Arc::ptr_eq(&held, &first), "the store retains the render allocation");
        }
        drop(first);
        assert!(store.source::<String>(ctx, &1, first_revision).is_none(), "a different source type cannot read this entry");
        assert!(store.source::<Vec<u8>>(ctx, &1, next_revision).is_none(), "an old source cannot serve a new revision");
        assert!(first_weak.upgrade().is_some(), "an unlanded revision leaves the stand-in's source alive");

        let next = Arc::new(vec![80u8; LARGE * LARGE]);
        let next_weak = Arc::downgrade(&next);
        let replaced = store.put_with_source(ctx, 1, next_revision, square(LARGE, shade(80)), next.clone(), next.len());
        assert!(first_weak.upgrade().is_none(), "revision replacement releases the previous CPU render");
        assert!(store.source::<Vec<u8>>(ctx, &1, first_revision).is_none());
        assert!(Arc::ptr_eq(&store.source::<Vec<u8>>(ctx, &1, next_revision).expect("the replacement's source"), &next));
        assert!(ready(&store.state(ctx, &1, next_revision)), "the replacement also has a texture");
        assert!(replaced.size_vec2().x > texture.size_vec2().x, "the texture and source are replaced together");
        drop(next);

        store.put(ctx, 1, next_revision, square(SMALL, shade(120)));
        assert!(next_weak.upgrade().is_none(), "an ordinary put releases the source even at the same revision");
        assert!(store.source::<Vec<u8>>(ctx, &1, next_revision).is_none(), "ordinary puts retain no CPU render");
        assert!(ready(&store.state(ctx, &1, next_revision)), "dropping the source leaves the replacement picture available");

        let pixels = Arc::new(vec![160u8; SMALL * SMALL]);
        let pixels_weak = Arc::downgrade(&pixels);
        store.put_with_source(ctx, 1, next_revision, square(SMALL, shade(160)), pixels.clone(), pixels.len());
        drop(pixels);
        let before_region = store.statistics(ctx).bytes;
        let updated = store.put_region(ctx, &1, first_revision, [0, 0], square(SMALL, shade(200)));
        if packed {
            assert!(updated.is_none(), "a packed region cannot replace the retained picture");
            assert!(store.source::<Vec<u8>>(ctx, &1, next_revision).is_some(), "a refused update keeps its source");
        } else {
            assert!(updated.is_some(), "the real region upload replaces the picture");
            assert!(pixels_weak.upgrade().is_none(), "a region upload cannot leave a stale CPU source");
            assert!(store.source::<Vec<u8>>(ctx, &1, first_revision).is_none());
            assert!(store.statistics(ctx).bytes < before_region, "a region upload releases the retained source's budget");
        }
        store.put_empty(ctx, 1, first_revision);
        assert!(pixels_weak.upgrade().is_none(), "an empty revision releases a packed source too");
        assert!(store.source::<Vec<u8>>(ctx, &1, first_revision).is_none());
    }
}

/// Source bytes can force eviction even when the textures alone fit; reading a source protects the whole entry.
#[trial]
fn retained_source_bytes_share_the_budget_access_tracking_and_removal() {
    for packed in [false, true] {
        let mut frames = Frames::new();
        let ctx = frames.ctx.clone();
        let make_store = |salt: &str, budget| {
            let options = TextureStoreOptions::thumbnails().budget(budget);
            let options = if packed { options.packed_small() } else { options };
            TextureStore::<u32>::in_context(&ctx, salt, options)
        };
        let plain = make_store("retained-baseline", TextureBudget::new(usize::MAX, usize::MAX));
        plain.put(&ctx, 0, Revision::new(1), square(SMALL, shade(40)));
        let texture_bytes = plain.statistics(&ctx).bytes;
        let source_bytes = if packed { SMALL * SMALL } else { texture_bytes * 4 };
        let budget = if packed { texture_bytes + source_bytes } else { texture_bytes * 6 };
        let store = make_store("retained-budget", TextureBudget::new(budget, usize::MAX));
        let revision = Revision::new(1);
        let first = Arc::new(vec![40u8; source_bytes]);
        let first_weak = Arc::downgrade(&first);
        store.put_with_source(&ctx, 1, revision, square(SMALL, shade(40)), first, source_bytes);
        let second = Arc::new(vec![80u8; source_bytes]);
        let second_weak = Arc::downgrade(&second);
        store.put_with_source(&ctx, 2, revision, square(SMALL, shade(80)), second, source_bytes);
        assert!(store.statistics(&ctx).bytes > budget, "fresh sources are protected while their bytes count against the budget");

        frames.idle(QUIET_FRAMES, |_| {});
        assert!(store.source::<Vec<u8>>(&ctx, &1, revision).is_some(), "reading only the source marks its entry seen");
        store.put(&ctx, 3, revision, square(SMALL, shade(120)));
        assert!(first_weak.upgrade().is_some(), "a source read protects its texture and CPU allocation together");
        assert!(ready(&store.state(&ctx, &1, revision)));
        assert!(second_weak.upgrade().is_none(), "eviction releases the unseen CPU allocation");
        assert!(matches!(store.state(&ctx, &2, revision), TextureState::Missing), "eviction also removes its texture");
        assert!(store.statistics(&ctx).bytes <= budget, "evicting a source accounts for its bytes");
        assert!(store.source::<Vec<u8>>(&ctx, &3, revision).is_none(), "a default put has no retained source");

        let before = store.statistics(&ctx).bytes;
        store.forget(&ctx, &1);
        assert!(first_weak.upgrade().is_none(), "explicit removal releases the CPU allocation");
        assert!(matches!(store.state(&ctx, &1, revision), TextureState::Missing));
        assert!(store.source::<Vec<u8>>(&ctx, &1, revision).is_none());
        assert!(store.statistics(&ctx).bytes < before, "removal releases the source's budget as well as its texture");
    }
}

/// A side four of which fill a page: two to a row, two rows.
const TILE: usize = 1000;

/// The distinct textures of `textures`, in first-seen order.
fn distinct(textures: impl IntoIterator<Item = TextureId>) -> Vec<TextureId> {
    let mut ids = Vec::new();
    for id in textures {
        if !ids.contains(&id) {
            ids.push(id);
        }
    }
    ids
}

/// Pictures share pages; when every page is full and was drawn from in this frame no page starts over (the picture
/// takes a texture of its own); a later frame starts over only the page not drawn from, in place.
#[trial]
fn a_packed_store_shares_pages_and_a_full_store_never_restarts_a_page_drawn_this_pass() {
    let mut frames = Frames::new();
    let ctx = frames.ctx.clone();
    let unit = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
    let plain = store_with(&ctx, "plain", TextureBudget::new(usize::MAX, usize::MAX));
    assert_eq!(plain.put(&ctx, 0, Revision::new(1), square(SMALL, shade(40))).uv(), unit, "an unpacked texture is drawn whole");

    let budget = TextureBudget::new(usize::MAX, usize::MAX);
    let packed = TextureStore::<u32>::in_context(&ctx, "packed", TextureStoreOptions::thumbnails().packed(TILE as u32).budget(budget));
    let first: Vec<_> = (0..16).map(|key| packed.put(&ctx, key, Revision::new(1), square(TILE, shade(40 + key as u8)))).collect();
    let pages = distinct(first.iter().map(|texture| texture.id));
    assert!(pages.len() < first.len(), "pictures share pages: {} pages for {} pictures", pages.len(), first.len());
    let (a, b) = (first[0], first[1]);
    assert_eq!(a.id, b.id, "the first two pictures share a page");
    assert_ne!(a.uv(), b.uv());
    assert!(unit.contains_rect(a.uv()) && unit.contains_rect(b.uv()), "both lie in the page");
    assert!(!a.uv().intersects(b.uv()), "the two pictures do not overlap");
    assert_eq!(a.size_vec2(), egui::vec2(TILE as f32, TILE as f32), "a packed texture's size is the picture's own");

    // Every page is full and drawn from in this frame: the next picture takes a texture of its own.
    let own = packed.put(&ctx, 16, Revision::new(1), square(TILE, shade(200)));
    assert!(!pages.contains(&own.id), "no page started over while its pictures are on screen");
    assert_eq!(own.uv(), unit);
    assert!((0..16).all(|key| ready(&packed.state(&ctx, &key, Revision::new(1)))), "every picture drawn this pass stays");

    // A later frame draws from every page but the first one's: only that page starts over, in place.
    frames.idle(QUIET_FRAMES, |_| {});
    let page_of = |key: u32| first[key as usize].id;
    let kept: Vec<u32> = (0..16).filter(|key| page_of(*key) != a.id).collect();
    for key in &kept {
        assert!(ready(&packed.state(&ctx, key, Revision::new(1))));
    }
    let restarted = packed.put(&ctx, 17, Revision::new(1), square(TILE, shade(220)));
    assert_eq!(restarted.id, a.id, "the page drawn from longest ago starts over and keeps its texture");
    assert!((0..16).filter(|key| page_of(*key) == a.id).all(|key| packed.state(&ctx, &key, Revision::new(1)) == TextureState::Missing));
    assert!(kept.iter().all(|key| ready(&packed.state(&ctx, key, Revision::new(1)))), "pages drawn from this pass stay");
    assert_eq!(distinct(kept.iter().map(|key| page_of(*key)).chain([restarted.id])).len(), pages.len(), "no page was added");
}

/// A packed store can defer its first page while it holds only a handful of pictures.
#[trial]
fn a_packed_store_can_delay_the_first_page_until_it_grows() {
    let frames = Frames::new();
    let ctx = &frames.ctx;
    let unit = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
    let budget = TextureBudget::new(usize::MAX, usize::MAX);
    let picture_bytes = SMALL * SMALL * 4;
    let options = TextureStoreOptions::thumbnails().packed_small().pack_after(3).budget(budget);
    let store = TextureStore::<u32>::in_context(ctx, "unpacked", options);
    let own: Vec<_> = (0..3).map(|key| store.put(ctx, key, Revision::new(1), square(SMALL, shade(40 + key as u8)))).collect();
    assert_eq!(distinct(own.iter().map(|texture| texture.id)).len(), 3, "each picture before packing has a texture of its own");
    assert!(own.iter().all(|texture| texture.uv() == unit && texture.page == texture.size), "and is drawn whole: {own:?}");
    assert_eq!(store.statistics(ctx).bytes, 3 * picture_bytes, "the store holds its pictures' bytes and no page");

    let replaced = store.put(ctx, 0, Revision::new(2), square(SMALL, shade(70)));
    assert_eq!(replaced.uv(), unit, "replacing a picture at the limit does not open a page");
    let first_packed = store.put(ctx, 3, Revision::new(1), square(SMALL, shade(80)));
    assert_ne!(first_packed.uv(), unit, "past the initial entries, the next picture goes on a page");
    let next = store.put(ctx, 4, Revision::new(1), square(SMALL, shade(90)));
    assert_eq!(next.id, first_packed.id, "and the pictures after it share the page");
    assert!(ready(&store.state(ctx, &0, Revision::new(2))));
    assert!((1..5).all(|key| ready(&store.state(ctx, &key, Revision::new(1)))), "every picture stays");

    let plain = TextureStore::<u32>::in_context(ctx, "packed-first", TextureStoreOptions::thumbnails().packed_small().budget(budget));
    assert_ne!(plain.put(ctx, 0, Revision::new(1), square(SMALL, shade(40))).uv(), unit, "by default the first picture opens a page");
}

/// Packing remembers that the store grew, even when the last page is evicted and only a standalone entry remains.
#[trial]
fn a_store_keeps_packing_after_evicting_its_last_page() {
    let mut frames = Frames::new();
    let ctx = &frames.ctx.clone();
    let budget = TextureBudget::new(SMALL * SMALL * 4, usize::MAX);
    let options = TextureStoreOptions::thumbnails().packed_small().pack_after(2).budget(budget);
    let store = TextureStore::<u32>::in_context(ctx, "keep-packing", options);
    let revision = Revision::new(1);
    let put = |key| store.put(ctx, key, revision, square(SMALL, shade(40)));
    let first = put(0);
    put(1);
    assert_ne!(put(2).page, first.size, "the third picture opened a page");

    frames.idle(QUIET_FRAMES, |_| {});
    assert!(ready(&store.state(ctx, &0, revision)));
    assert_eq!(store.statistics(ctx).entries, 1, "only the refreshed standalone texture fits the budget");
    assert_eq!(store.state(ctx, &2, revision), TextureState::Missing);
    assert_ne!(put(3).page, first.size, "evicting the last page must not restart the packing delay");
}

fn loader_with(ctx: &Context, lanes: usize, uploads: usize) -> (TextureLoader<u32>, Arc<ManualJobs>) {
    let jobs = Arc::new(ManualJobs::new());
    let budget = TextureBudget::new(usize::MAX, usize::MAX).uploads(uploads, usize::MAX);
    let options = LoaderOptions::new().store(TextureStoreOptions::thumbnails().budget(budget)).lanes(lanes).jobs(jobs.clone());
    (TextureLoader::in_context(ctx, "loader", options), jobs)
}

fn counted(runs: &Arc<AtomicUsize>, side: usize) -> impl FnOnce(&Cancel) -> LoadResult + Send + 'static {
    let runs = Arc::clone(runs);
    move |_| {
        runs.fetch_add(1, Ordering::Relaxed);
        Ok(LoadedPicture::Image(ColorImage::filled([side, side], shade(40))))
    }
}

/// One frame in which `run` asks the loader.
fn frame(frames: &mut Frames, run: impl FnOnce()) {
    let mut run = Some(run);
    frames.frame(Vec::new(), |_| {
        if let Some(run) = run.take() {
            run();
        }
    });
}

/// A job that finishes after its key went unasked for two frames is discarded like a queued one; asked in the frame
/// before, its result is stored.
#[trial]
fn a_result_finishing_while_its_key_goes_unasked_is_not_stored() {
    for asked_again in [false, true] {
        let mut frames = Frames::new();
        let ctx = frames.ctx.clone();
        let (loader, jobs) = loader_with(&ctx, 1, 16);
        let runs = Arc::new(AtomicUsize::new(0));
        frame(&mut frames, || {
            loader.request(&ctx, &1, Revision::new(1), Priority::VISIBLE, || counted(&runs, SMALL));
        });
        frame(&mut frames, || {
            if asked_again {
                loader.ask(&ctx, &1, Revision::new(1), Priority::VISIBLE);
            }
            loader.request(&ctx, &2, Revision::new(1), Priority::VISIBLE, || counted(&runs, SMALL));
        });
        jobs.run_all();
        assert_eq!(runs.load(Ordering::Relaxed), 2, "both jobs ran");
        let (first, second) = (Cell::new(TextureState::Missing), Cell::new(TextureState::Missing));
        frame(&mut frames, || {
            second.set(loader.ask(&ctx, &2, Revision::new(1), Priority::VISIBLE).expect("settled"));
            first.set(loader.cache().state(&ctx, &1, Revision::new(1)));
        });
        assert!(ready(&second.into_inner()), "the asked key's result is stored");
        let first = first.into_inner();
        if asked_again {
            assert!(ready(&first), "asked in the frame before, the result is stored: {first:?}");
        } else {
            assert!(matches!(first, TextureState::Missing), "unasked for two frames, the result is dropped: {first:?}");
        }
    }
}

#[trial]
fn a_result_of_an_older_revision_is_discarded() {
    let mut frames = Frames::new();
    let ctx = frames.ctx.clone();
    // One upload per frame keeps key 2's finished revision-1 result waiting behind key 1's.
    let (loader, jobs) = loader_with(&ctx, 1, 1);
    let runs = Arc::new(AtomicUsize::new(0));
    frame(&mut frames, || {
        loader.request(&ctx, &1, Revision::new(1), Priority::VISIBLE, || counted(&runs, SMALL));
        loader.request(&ctx, &2, Revision::new(1), Priority::NEAR, || counted(&runs, SMALL));
    });
    jobs.run_all();
    frame(&mut frames, || {
        loader.ask(&ctx, &1, Revision::new(1), Priority::VISIBLE);
        loader.request(&ctx, &2, Revision::new(2), Priority::NEAR, || counted(&runs, LARGE));
    });
    frame(&mut frames, || {
        loader.ask(&ctx, &2, Revision::new(2), Priority::NEAR);
    });
    assert_eq!(loader.cache().statistics(&ctx).entries, 1, "the revision-1 result of key 2 was not stored");
    jobs.run_all();
    let state = Cell::new(TextureState::Missing);
    frame(&mut frames, || state.set(loader.ask(&ctx, &2, Revision::new(2), Priority::NEAR).expect("settled")));
    let size = PixelSize::new(LARGE as u32, LARGE as u32);
    assert!(matches!(state.into_inner(), TextureState::Ready(texture) if texture.size == size), "the revision-2 result is stored");
    assert_eq!(runs.load(Ordering::Relaxed), 3);
}

/// A job that finishes with no input after it still gets a pass, so its picture is drawn without waiting for the
/// pointer to move.
#[trial]
fn a_finished_render_asks_for_a_repaint() {
    let mut frames = Frames::new();
    let ctx = frames.ctx.clone();
    let (loader, jobs) = loader_with(&ctx, 1, 16);
    let runs = Arc::new(AtomicUsize::new(0));
    // egui's own first frames ask for follow-up passes; the job is asked for once they are over.
    frames.idle(QUIET_FRAMES, |_| {});
    frame(&mut frames, || {
        loader.request(&ctx, &1, Revision::new(1), Priority::VISIBLE, || counted(&runs, SMALL));
    });
    assert!(!frames.repaint_requested(), "a waiting job asks for no pass");
    jobs.run_all();
    assert_eq!(runs.load(Ordering::Relaxed), 1, "the job ran");
    assert!(frames.repaint_requested(), "the finished job asks for a pass");
    let state = Cell::new(TextureState::Missing);
    frame(&mut frames, || state.set(loader.ask(&ctx, &1, Revision::new(1), Priority::VISIBLE).expect("settled")));
    let state = state.into_inner();
    assert!(ready(&state), "the pass it asked for shows the picture: {state:?}");
}

#[trial]
fn packed_small_and_icon_stores_use_compact_pages() {
    let frames = Frames::new();
    let ctx = frames.ctx.clone();
    let small = TextureStore::<u32>::in_context(&ctx, "compact-small", TextureStoreOptions::thumbnails().packed_small());
    let tex_small = small.put(&ctx, 1, Revision::new(1), square(64, shade(90)));
    assert!(tex_small.page.width < 2048, "packed_small should allocate a smaller page than the full 2048px atlas: {:?}", tex_small.page);

    let icons = TextureStore::<u32>::in_context(&ctx, "compact-icons", TextureStoreOptions::thumbnails().packed(256));
    let tex_icon = icons.put(&ctx, 1, Revision::new(1), square(32, shade(120)));
    assert!(
        tex_icon.page.width < tex_small.page.width,
        "small packed icon stores should allocate smaller pages than packed_small: {:?} vs {:?}",
        tex_icon.page,
        tex_small.page
    );

    let a = craft_ui::primitives::TextureCache::packed_if(&ctx, "icon-a", || Some(square(32, shade(50)))).unwrap();
    let b = craft_ui::primitives::TextureCache::packed_if(&ctx, "icon-b", || Some(square(32, shade(60)))).unwrap();
    assert_eq!(a.id, b.id, "packed_if should pack icons onto a single shared atlas texture");
    assert_ne!(a.uv(), b.uv());
    assert!(craft_ui::primitives::TextureCache::packed_if(&ctx, "icon-empty", || None).is_none());
    craft_ui::primitives::TextureCache::clear(&ctx);
    assert!(craft_ui::primitives::TextureCache::is_empty(&ctx));
}

#[trial]
fn packed_if_evicts_unused_entries_past_capacity_and_reloads_evicted_keys() {
    let mut frames = Frames::new();
    let ctx = frames.ctx.clone();
    let unit = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));

    // Insert key 0 in frame 0, then 512 more entries (1..513) in frame 1 so the store holds 513 entries.
    frame(&mut frames, || {
        let tex = craft_ui::primitives::TextureCache::packed_if(&ctx, 0u32, || Some(square(16, shade(100)))).unwrap();
        assert_eq!(tex.size, PixelSize::new(16, 16));
    });
    frame(&mut frames, || {
        for key in 1u32..513 {
            let tex = craft_ui::primitives::TextureCache::packed_if(&ctx, key, || Some(square(16, shade(100)))).unwrap();
            assert_eq!(tex.size, PixelSize::new(16, 16));
        }
    });

    // Advance one frame so key 0 is older than the 1-frame grace period while keys 1..513 are still protected,
    // then perform a cache-hit-only lookup on key 1. Key 0 must be evicted.
    next_frame(&mut frames);
    frame(&mut frames, || {
        let tex = craft_ui::primitives::TextureCache::packed_if(&ctx, 1u32, || panic!("expected cache hit for key 1"));
        assert!(tex.is_some());
    });

    let mut reloaded = false;
    let tex = craft_ui::primitives::TextureCache::packed_if(&ctx, 0u32, || {
        reloaded = true;
        Some(square(16, shade(200)))
    })
    .expect("re-requesting an evicted key should reload a valid texture");
    assert!(reloaded, "key 0 should have been evicted on the cache-hit-only frame");
    assert_eq!(tex.size, PixelSize::new(16, 16));
    assert!(tex.uv().width() > 0.0 && tex.uv().height() > 0.0);
    assert!(unit.contains_rect(tex.uv()));

    // Repeated clear + repopulate cycles must keep page byte accounting bounded.
    let mut baseline_page = None;
    let icons_clear = TextureStore::<u32>::in_context(&ctx, "clear-bytes", TextureStoreOptions::thumbnails().packed(256));
    let _ = icons_clear.put(&ctx, 1, Revision::new(1), square(32, shade(120)));
    let expected_bytes = icons_clear.statistics(&ctx).bytes;
    assert!(expected_bytes > 0);
    for cycle in 0..10u32 {
        icons_clear.clear(&ctx);
        let _ = icons_clear.put(&ctx, cycle + 2, Revision::new(1), square(32, shade(120)));
        assert_eq!(icons_clear.statistics(&ctx).bytes, expected_bytes, "reused page after clear must not accumulate bytes");

        craft_ui::primitives::TextureCache::clear(&ctx);
        assert!(craft_ui::primitives::TextureCache::is_empty(&ctx));
        let tex = craft_ui::primitives::TextureCache::packed_if(&ctx, ("cycle", cycle), || Some(square(32, shade(120)))).unwrap();
        assert_eq!(craft_ui::primitives::TextureCache::len(&ctx), 1);
        match baseline_page {
            None => baseline_page = Some(tex.page),
            Some(page) => assert_eq!(tex.page, page, "repopulated page size must stay constant after clear"),
        }
    }
}
