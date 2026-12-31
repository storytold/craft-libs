//! A settled memoized view replays shapes that name a stored texture without asking its store: the texture, or the shared
//! page it is on, stays until the recording goes, and each replay marks the entry seen.

use craft_host::ManualJobs;
use craft_ui::contract::{MemoProps, MemoView};
use craft_ui::primitives::textures::{FakeThumbSource, TextureLedger, ThumbRequest, ThumbnailOptions, Thumbnails};
use craft_ui::primitives::{
    CachedTexture, LoadFailure, LoadedPicture, LoaderOptions, Priority, Revision, TextureBudget, TextureCache, TextureLoader, TextureState,
    TextureStore, TextureStoreOptions,
};
use craft_ui::testing::{Frames, MemoRun, audit_replays, last_frame_memo_runs, trial};
use egui::{Color32, ColorImage, Context, Rect, TextureId, Ui, pos2, vec2};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

const SALT: &str = "recorded-pictures";

/// The key the memoized view draws.
const DRAWN: u32 = 0;

/// More entries than the stores here may hold.
const CROWD: std::ops::Range<u32> = 1..8;

fn image() -> ColorImage {
    ColorImage::filled([4, 4], Color32::WHITE)
}

/// How the view gets its picture.
#[derive(Clone, Copy, Debug, PartialEq, MemoProps)]
enum Way {
    State,
    Put,
    PutWithSource,
    GetOrPut,
    GetOrPutIf,
    PutRegion,
    Ready,
    /// The caller got the texture before the view ran.
    KeptFromBefore,
    /// The same on a shared page.
    KeptPageFromBefore,
    Loader,
    /// Asked for ahead of time, so not drawn; not one of `ALL`.
    LoaderAhead,
    Thumbnails,
    /// Rendered in the run that asks for it ahead of time; not one of `ALL`.
    ThumbnailsAhead,
    /// On a shared page.
    Packed,
}

impl Way {
    const ALL: [Way; 12] = [
        Way::Ready,
        Way::KeptPageFromBefore,
        Way::State,
        Way::Put,
        Way::PutWithSource,
        Way::GetOrPut,
        Way::GetOrPutIf,
        Way::PutRegion,
        Way::KeptFromBefore,
        Way::Loader,
        Way::Thumbnails,
        Way::Packed,
    ];

    fn options(self) -> TextureStoreOptions {
        let options = TextureStoreOptions::thumbnails().budget(TextureBudget::new(usize::MAX, 2));
        if matches!(self, Way::Packed | Way::KeptPageFromBefore) { options.packed(256) } else { options }
    }

    fn loader(self, ctx: &Context) -> TextureLoader<u32> {
        TextureLoader::in_context(ctx, SALT, LoaderOptions::new().store(self.options()))
    }

    fn thumbnails(self, ctx: &Context) -> Thumbnails<u32> {
        Thumbnails::in_context(ctx, SALT, ThumbnailOptions::new().store(self.options()))
    }

    fn store(self, ctx: &Context) -> TextureStore<u32> {
        match self {
            Way::Loader | Way::LoaderAhead => self.loader(ctx).cache().clone(),
            Way::Thumbnails | Way::ThumbnailsAhead => self.thumbnails(ctx).cache().clone(),
            _ => TextureStore::in_context(ctx, SALT, self.options()),
        }
    }

    /// What the view's run does to get the picture.
    fn ask(self, ctx: &Context) {
        let (store, revision) = (self.store(ctx), Revision::new(1));
        match self {
            Way::State => {
                store.state(ctx, &DRAWN, revision);
            }
            Way::Put => {
                store.put(ctx, DRAWN, revision, image());
            }
            Way::PutWithSource => {
                let source = Arc::new(image());
                let bytes = source.pixels.len() * size_of::<Color32>();
                store.put_with_source(ctx, DRAWN, revision, (*source).clone(), source, bytes);
            }
            Way::GetOrPut | Way::Packed => {
                store.get_or_put(ctx, DRAWN, revision, image);
            }
            Way::GetOrPutIf => {
                store.get_or_put_if(ctx, DRAWN, revision, || Some(image()));
            }
            Way::PutRegion => {
                store.put_region(ctx, &DRAWN, revision, [0, 0], image());
            }
            Way::Ready => {
                store.ready(ctx, &DRAWN, revision);
            }
            Way::KeptFromBefore | Way::KeptPageFromBefore => store.keep_for_replay(ctx, &DRAWN),
            Way::Loader | Way::LoaderAhead => {
                let priority = if self == Way::Loader { Priority::VISIBLE } else { Priority::NEAR };
                self.loader(ctx).ask(ctx, &DRAWN, revision, priority);
            }
            Way::Thumbnails | Way::ThumbnailsAhead => {
                let priority = if self == Way::Thumbnails { Priority::VISIBLE } else { Priority::NEAR };
                self.thumbnails(ctx).state(ctx, &FakeThumbSource::new(), &DRAWN, &ThumbRequest::for_cell(16.0, 1.0), priority);
            }
        }
    }
}

#[derive(MemoProps)]
struct Pictured {
    way: Way,
    /// Off, the view asks for nothing, so its next recording replaces the one that holds the picture.
    on: bool,
}

fn pictured(props: &mut Pictured, ui: &mut Ui) {
    // The view has a room, so it is laid out in view.
    ui.allocate_rect(Rect::from_min_size(pos2(10.0, 10.0), vec2(16.0, 16.0)), egui::Sense::hover());
    if props.on {
        props.way.ask(ui.ctx());
    }
}

/// `count` frames of the view, with what `beside` does next to it.
fn show(frames: &mut Frames, count: usize, way: Way, on: bool, mut beside: impl FnMut(&Context)) {
    frames.idle(count, |ui| {
        MemoView::new("view", Pictured { way, on }, pictured).show(ui);
        beside(ui.ctx());
    });
}

fn replayed(ctx: &Context) -> bool {
    last_frame_memo_runs(ctx).iter().any(|(name, _, run)| name.contains("Pictured") && *run == MemoRun::Replayed)
}

fn allocated(ctx: &Context, texture: TextureId) -> bool {
    ctx.tex_manager().read().meta(texture).is_some()
}

/// The picture of `DRAWN` whatever its revision, asked outside the view.
fn drawn(ctx: &Context, way: Way) -> Option<CachedTexture> {
    way.store(ctx).state(ctx, &DRAWN, Revision::new(1)).shown()
}

#[trial]
fn a_replayed_view_keeps_the_picture_it_got_from_a_store() {
    for way in Way::ALL {
        let mut frames = Frames::new();
        let ctx = frames.ctx.clone();
        // The runs are counted, and an audit run would ask the store again.
        audit_replays(&ctx, false);
        if !matches!(way, Way::Put | Way::PutWithSource | Way::Thumbnails) {
            way.store(&ctx).put(&ctx, DRAWN, Revision::new(1), image());
        }
        show(&mut frames, 4, way, true, |_| {});
        assert!(replayed(&ctx), "{way:?}: the view settled");
        let before = drawn(&ctx, way).expect("the view's picture is stored");

        // Other keys fill the store past its budget in every frame, while the view only replays.
        let mut next = CROWD.start;
        show(&mut frames, 6, way, true, |ctx| {
            for _ in CROWD {
                way.store(ctx).put(ctx, next, Revision::new(1), image());
                next += 1;
            }
        });
        assert!(replayed(&ctx), "{way:?}: the view replays beside the crowd");
        assert_eq!(drawn(&ctx, way), Some(before), "{way:?}: a replay marks its picture seen, so it is not evicted");

        // The app drops every entry: the recording alone holds the texture, and nothing is written over it.
        let store = way.store(&ctx);
        let source = (way == Way::PutWithSource).then(|| {
            let source = store.source::<ColorImage>(&ctx, &DRAWN, Revision::new(1)).expect("the CPU source is cached");
            Arc::downgrade(&source)
        });
        store.clear(&ctx);
        if let Some(source) = source {
            assert!(source.upgrade().is_none(), "clearing releases the CPU source while the recording still holds the texture");
        }
        let mut after = None;
        show(&mut frames, 4, way, true, |ctx| after = Some(way.store(ctx).put(ctx, CROWD.start, Revision::new(1), image())));
        assert!(replayed(&ctx), "{way:?}: the view replays after the clear");
        assert!(allocated(&ctx, before.id), "{way:?}: the texture the replay draws is still allocated");
        assert_ne!(after.map(|texture| texture.id), Some(before.id), "{way:?}: a new picture is not written over the replayed one");

        show(&mut frames, 4, way, false, |_| {});
        assert!(!allocated(&ctx, before.id), "{way:?}: the texture is freed with the recording");
    }
}

/// A picture asked for ahead of time is not drawn: the recording neither holds it nor keeps it in the store.
#[trial]
fn a_recorded_view_does_not_hold_what_it_asks_for_ahead_of_time() {
    for way in [Way::LoaderAhead, Way::ThumbnailsAhead] {
        let mut frames = Frames::new();
        let ctx = frames.ctx.clone();
        audit_replays(&ctx, false);
        if way == Way::LoaderAhead {
            way.store(&ctx).put(&ctx, DRAWN, Revision::new(1), image());
        }
        show(&mut frames, 4, way, true, |_| {});
        assert!(replayed(&ctx), "{way:?}: the view settled");
        let texture = drawn(&ctx, way).expect("the picture is stored").id;
        way.store(&ctx).clear(&ctx);
        show(&mut frames, 2, way, true, |_| {});
        assert!(replayed(&ctx), "{way:?}: the view replays after the clear");
        assert!(!allocated(&ctx, texture), "{way:?}: the texture is freed with its entry");
    }
}

/// `ready` answers for its own revision only, and a recorded view that is told no keeps nothing.
#[trial]
fn ready_neither_returns_nor_holds_a_picture_of_another_revision() {
    #[derive(MemoProps)]
    struct Probing {}
    fn probing(_: &mut Probing, ui: &mut Ui) -> bool {
        ui.allocate_rect(Rect::from_min_size(pos2(10.0, 10.0), vec2(16.0, 16.0)), egui::Sense::hover());
        Way::Ready.store(ui.ctx()).ready(ui.ctx(), &DRAWN, Revision::new(2)).is_some()
    }
    let mut frames = Frames::new();
    let ctx = frames.ctx.clone();
    audit_replays(&ctx, false);
    let store = Way::Ready.store(&ctx);
    let texture = store.put(&ctx, DRAWN, Revision::new(1), image()).id;
    let mut found = None;
    frames.idle(4, |ui| found = MemoView::new("probing", Probing {}, probing).show(ui));
    assert_eq!(found, Some(false), "the store has only the older revision");
    store.clear(&ctx);
    assert!(!allocated(&ctx, texture), "the recording does not hold the older picture");
}

#[trial]
fn a_recorded_view_keeps_stand_ins_at_visible_priority() {
    #[derive(MemoProps)]
    struct StandIn {
        way: Way,
        queued: bool,
        visible: bool,
    }

    fn stand_in(props: &mut StandIn, ui: &mut Ui) -> bool {
        ui.allocate_rect(Rect::from_min_size(pos2(10.0, 10.0), vec2(16.0, 16.0)), egui::Sense::hover());
        let ctx = ui.ctx();
        let revision = Revision::new(2);
        let priority = if props.visible { Priority::VISIBLE } else { Priority::BACKGROUND };
        let state = if props.way == Way::Thumbnails {
            let mut source = FakeThumbSource::new();
            source.bump();
            props.way.thumbnails(ctx).state(ctx, &source, &DRAWN, &ThumbRequest::for_cell(16.0, 1.0), priority)
        } else if props.queued {
            props.way.loader(ctx).ask(ctx, &DRAWN, revision, priority).expect("the job is still queued")
        } else {
            props.way.loader(ctx).submit(ctx, DRAWN, revision, priority, |_| Ok(LoadedPicture::Blank))
        };
        assert!(matches!(state, TextureState::Loading { .. }), "the new picture is still pending");
        let texture = state.shown().expect("the pending request returns the older picture");
        props.way.store(ctx).clear(ctx);
        allocated(ctx, texture.id)
    }

    for (way, queued) in [(Way::Loader, false), (Way::Loader, true), (Way::Thumbnails, false)] {
        for visible in [true, false] {
            let mut frames = Frames::new();
            let ctx = frames.ctx.clone();
            audit_replays(&ctx, false);
            let jobs = Arc::new(ManualJobs::new());
            if way == Way::Loader {
                let options = LoaderOptions::new().store(way.options()).lanes(1).jobs(jobs.clone());
                let loader = TextureLoader::<u32>::in_context(&ctx, SALT, options);
                loader.cache().put(&ctx, DRAWN, Revision::new(1), image());
                if queued {
                    frames.idle(1, |ui| {
                        loader.submit(ui.ctx(), DRAWN, Revision::new(2), Priority::VISIBLE, |_| Ok(LoadedPicture::Blank));
                    });
                }
            } else {
                frames.idle(1, |ui| way.ask(ui.ctx()));
                way.thumbnails(&ctx).hold(true);
            }
            let mut kept = None;
            frames.idle(1, |ui| {
                if kept.is_none() {
                    kept = MemoView::new("stand-in", StandIn { way, queued, visible }, stand_in).show(ui);
                }
            });
            assert_eq!(kept, Some(visible), "{way:?}, queued before recording: {queued}, visible: {visible}: allocation after clearing");
            if way == Way::Loader {
                assert!(jobs.run_all() > 0, "the loader job waited until the test released it");
            }
        }
    }
}

#[trial]
fn a_replay_refreshes_a_replacement_only_when_it_uses_the_same_texture() {
    for way in [Way::State, Way::Packed] {
        let mut frames = Frames::new();
        let ctx = frames.ctx.clone();
        audit_replays(&ctx, false);
        let store = way.store(&ctx);
        let before = store.put(&ctx, DRAWN, Revision::new(1), image());
        show(&mut frames, 4, way, true, |_| {});
        assert!(replayed(&ctx), "{way:?}: the view settled");
        // A 300-pixel image needs its own texture in a packed store.
        let revision = Revision::new(2);
        let replacement = store.put(&ctx, DRAWN, revision, ColorImage::filled([300, 300], Color32::WHITE));
        let same_texture = way == Way::State;
        assert_eq!(replacement.id == before.id, same_texture, "{way:?}: texture reuse depends on whether the original was packed");
        let mut next = CROWD.start;
        show(&mut frames, 6, way, true, |ctx| {
            for _ in CROWD {
                store.put(ctx, next, Revision::new(1), image());
                next += 1;
            }
        });
        assert!(replayed(&ctx), "{way:?}: the view replays beside the crowd");
        let expected = if same_texture { TextureState::Ready(replacement) } else { TextureState::Missing };
        assert_eq!(store.state(&ctx, &DRAWN, revision), expected, "{way:?}: only the texture being replayed keeps its entry under pressure");
        if !same_texture {
            assert!(!allocated(&ctx, replacement.id), "eviction frees the unused replacement");
        }
    }
}

/// `keep_for_replay` counts as seeing the key: the frame that draws a texture got before does not evict it.
#[trial]
fn a_texture_kept_from_before_is_seen_in_the_frame_that_records_it() {
    let way = Way::KeptFromBefore;
    let mut frames = Frames::new();
    let ctx = frames.ctx.clone();
    audit_replays(&ctx, false);
    let store = way.store(&ctx);
    let texture = store.put(&ctx, DRAWN, Revision::new(1), image());
    frames.idle(4, |_| {});
    show(&mut frames, 1, way, true, |ctx| {
        for key in CROWD {
            store.put(ctx, key, Revision::new(1), image());
        }
    });
    assert_eq!(drawn(&ctx, way), Some(texture), "the entry outlives the puts of its frame");
}

#[trial]
fn a_replayed_view_keeps_its_standalone_cache_entry() {
    #[derive(MemoProps)]
    struct Standalone {}

    fn standalone(_: &mut Standalone, ui: &mut Ui) {
        let rect = Rect::from_min_size(pos2(10.0, 10.0), vec2(16.0, 16.0));
        ui.allocate_rect(rect, egui::Sense::hover());
        let id = TextureCache::texture(ui.ctx(), "standalone", image);
        ui.painter().image(id, rect, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
    }

    let mut frames = Frames::new();
    let ctx = frames.ctx.clone();
    audit_replays(&ctx, false);
    let show = |ui: &mut Ui| {
        MemoView::new("standalone", Standalone {}, standalone).show(ui);
    };
    frames.idle(4, show);
    let before = TextureCache::texture(&ctx, "standalone", || panic!("the view cached its texture"));
    let mut next = 0usize;
    for crowd_first in [false, false, false, true, true, true] {
        frames.idle(1, |ui| {
            if !crowd_first {
                show(ui);
            }
            for _ in 0..=TextureCache::CAPACITY {
                TextureCache::texture(ui.ctx(), next, image);
                next += 1;
            }
            if crowd_first {
                show(ui);
            }
        });
        assert!(
            last_frame_memo_runs(&ctx).iter().any(|(name, _, run)| name.contains("Standalone") && *run == MemoRun::Replayed),
            "the view replays while the cache fills"
        );
    }
    let after = TextureCache::texture(&ctx, "standalone", || panic!("the replay kept the cache entry"));
    assert_eq!(after, before, "the cache returns the texture drawn by the replay");
}

/// The icon cache's shared pages are held the same way.
#[trial]
fn a_replayed_view_keeps_the_page_of_a_packed_icon() {
    #[derive(MemoProps)]
    struct Icon {
        on: bool,
    }
    fn icon(props: &mut Icon, ui: &mut Ui) {
        ui.allocate_rect(Rect::from_min_size(pos2(10.0, 10.0), vec2(16.0, 16.0)), egui::Sense::hover());
        if props.on {
            TextureCache::packed_if(ui.ctx(), "icon", || Some(image()));
        }
    }
    let mut frames = Frames::new();
    let ctx = frames.ctx.clone();
    audit_replays(&ctx, false);
    let mut show = |on: bool| {
        frames.idle(4, |ui| {
            MemoView::new("icon", Icon { on }, icon).show(ui);
        });
    };
    show(true);
    let page = TextureCache::packed_if(&ctx, "icon", || panic!("the view stored the icon")).expect("an icon").id;
    TextureCache::clear(&ctx);
    show(true);
    assert!(allocated(&ctx, page), "the page the replay draws is still allocated");
    show(false);
    assert!(!allocated(&ctx, page), "the page is freed with the recording");
}

#[trial]
fn a_replayed_view_trims_the_packed_icon_cache() {
    #[derive(MemoProps)]
    struct PackedIcon {}

    fn icon(_: &mut PackedIcon, ui: &mut Ui) {
        let rect = Rect::from_min_size(pos2(10.0, 10.0), vec2(16.0, 16.0));
        ui.allocate_rect(rect, egui::Sense::hover());
        let texture = TextureCache::packed_if(ui.ctx(), "icon", || Some(image())).expect("an icon");
        ui.painter().image(texture.id, rect, texture.uv(), Color32::WHITE);
    }

    let mut frames = Frames::new();
    let ctx = frames.ctx.clone();
    audit_replays(&ctx, false);
    let show = |ui: &mut Ui| {
        MemoView::new("icon", PackedIcon {}, icon).show(ui);
    };
    let replayed = || last_frame_memo_runs(&ctx).iter().any(|(name, _, run)| name.contains("PackedIcon") && *run == MemoRun::Replayed);

    frames.idle(4, show);
    assert!(replayed(), "the view settled");
    frames.idle(1, |ui| {
        show(ui);
        for key in 0..513u32 {
            TextureCache::packed_if(ui.ctx(), key, || Some(image()));
        }
    });
    assert!(TextureCache::len(&ctx) > 512, "the cache is over budget");

    for _ in 0..3 {
        frames.idle(1, show);
        assert!(replayed(), "the view still replays");
    }
    assert!(TextureCache::len(&ctx) <= 512, "replay trims the cache");
}

#[trial]
fn get_or_put_if_reuses_cached_answers_and_keeps_the_replacement() {
    #[derive(MemoProps)]
    struct Replaced {}
    fn store(ctx: &Context) -> TextureStore<u32> {
        TextureStore::in_context(ctx, SALT, TextureStoreOptions::thumbnails().packed(4))
    }
    fn replaced(_: &mut Replaced, ui: &mut Ui) {
        ui.allocate_rect(Rect::from_min_size(pos2(10.0, 10.0), vec2(16.0, 16.0)), egui::Sense::hover());
        // Too large for a page, so the new revision takes a texture of its own.
        let large = || Some(ColorImage::filled([8, 8], Color32::WHITE));
        store(ui.ctx()).get_or_put_if(ui.ctx(), DRAWN, Revision::new(2), large);
    }
    let mut frames = Frames::new();
    let ctx = frames.ctx.clone();
    audit_replays(&ctx, false);
    let store = store(&ctx);
    let (first, key) = (Revision::new(1), CROWD.start);
    assert_eq!(store.get_or_put_if(&ctx, key, first, || None), None, "an empty result is cached");
    assert_eq!(store.get_or_put_if(&ctx, key, first, || panic!("the empty revision was cached")), None, "a cached empty result stays empty");
    store.put_failure(&ctx, key, first, LoadFailure::Unreadable);
    assert_eq!(store.get_or_put_if(&ctx, key, first, || panic!("the failed revision was cached")), None, "a cached failure returns no picture");
    assert!(
        matches!(store.state(&ctx, &key, first), TextureState::Failed { failure: LoadFailure::Unreadable, .. }),
        "the cached failure is unchanged"
    );
    let page = store.get_or_put_if(&ctx, DRAWN, first, || Some(image())).expect("a picture").id;

    frames.idle(4, |ui| {
        MemoView::new("replaced", Replaced {}, replaced).show(ui);
    });
    let own = store.get_or_put_if(&ctx, DRAWN, Revision::new(2), || panic!("the view made this revision")).expect("a picture").id;
    assert_ne!(own, page, "the replacement uses its own texture");
    store.clear(&ctx);
    assert_eq!(store.put(&ctx, key, first, image()).id, page, "no recording holds the page, so it starts over in place");
    assert!(allocated(&ctx, own), "the recording holds the picture the view draws");
}

#[trial]
fn get_or_put_if_releases_the_old_page_before_make() {
    #[derive(MemoProps)]
    struct ClearsStore {}

    fn replace(_: &mut ClearsStore, ui: &mut Ui) {
        ui.allocate_rect(Rect::from_min_size(pos2(10.0, 10.0), vec2(16.0, 16.0)), egui::Sense::hover());
        let ctx = ui.ctx();
        let store = Way::Packed.store(ctx);
        store.get_or_put_if(ctx, DRAWN, Revision::new(2), || {
            store.clear(ctx);
            Some(image())
        });
    }

    let mut frames = Frames::new();
    let ctx = frames.ctx.clone();
    let store = Way::Packed.store(&ctx);
    let before = store.put(&ctx, DRAWN, Revision::new(1), image());
    frames.idle(1, |ui| {
        MemoView::new("clears-store", ClearsStore {}, replace).show(ui);
    });
    assert_eq!(store.state(&ctx, &DRAWN, Revision::new(2)), TextureState::Ready(before), "the page starts over in place");
}

/// A ledger that drops every picture of the store when it hears of the first one while armed.
struct Clearing {
    ctx: Context,
    armed: AtomicBool,
}

impl TextureLedger for Clearing {
    fn held(&self, bytes: usize) {
        if bytes > 0 && self.armed.swap(false, Ordering::Relaxed) {
            Way::Put.store(&self.ctx).clear(&self.ctx);
        }
    }

    fn evict_requested(&self) -> bool {
        false
    }
}

/// The ledger hears of a put before the put returns: what it does to the store takes nothing from the recording.
#[trial]
fn a_picture_the_ledger_drops_during_its_put_stays_with_the_recording() {
    let mut frames = Frames::new();
    let ctx = frames.ctx.clone();
    audit_replays(&ctx, false);
    let ledger = Arc::new(Clearing { ctx: ctx.clone(), armed: AtomicBool::new(true) });
    let _loader = TextureLoader::<u32>::in_context(&ctx, SALT, LoaderOptions::new().store(Way::Put.options()).ledger(ledger.clone()));
    let before = ctx.tex_manager().read().num_allocated();
    show(&mut frames, 1, Way::Put, true, |_| {});
    assert!(!ledger.armed.load(Ordering::Relaxed), "the ledger heard of the put");
    assert_eq!(Way::Put.store(&ctx).statistics(&ctx).entries, 0, "the ledger dropped the entry");
    show(&mut frames, 3, Way::Put, true, |_| {});
    assert!(replayed(&ctx), "the view replays");
    assert_eq!(ctx.tex_manager().read().num_allocated(), before + 1, "the recording holds the picture's texture");
}

/// The first request of a frame stores the results of other keys' jobs. The recorded view that made the request does not
/// draw them, so it does not hold them.
#[trial]
fn a_recorded_view_does_not_hold_the_results_of_other_keys() {
    let mut frames = Frames::new();
    let ctx = frames.ctx.clone();
    audit_replays(&ctx, false);
    let revision = Revision::new(1);
    let jobs = Arc::new(ManualJobs::new());
    let options = LoaderOptions::new().store(TextureStoreOptions::thumbnails()).lanes(1).jobs(jobs.clone());
    let loader = TextureLoader::<u32>::in_context(&ctx, SALT, options);
    let own = loader.cache().put(&ctx, DRAWN, revision, image()).id;
    let other = CROWD.start;
    let request = |ctx: &Context| {
        loader.request(ctx, &other, revision, Priority::VISIBLE, || |_: &craft_host::queue::Cancel| Ok(LoadedPicture::Image(image())));
    };
    show(&mut frames, 1, Way::Loader, false, request);
    assert_eq!(jobs.run_all(), 1, "the other key's job ran");
    show(&mut frames, 4, Way::Loader, true, request);
    assert!(replayed(&ctx), "the view settled");
    let result = loader.cache().state(&ctx, &other, revision).shown().expect("the result is stored").id;

    loader.cache().clear(&ctx);
    show(&mut frames, 3, Way::Loader, true, |_| {});
    assert!(replayed(&ctx), "the view replays after the clear");
    assert!(allocated(&ctx, own), "the view holds the picture it asked for");
    assert!(!allocated(&ctx, result), "the view does not hold the other key's picture");
}
