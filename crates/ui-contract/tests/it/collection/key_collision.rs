//! Item keys that are not equal but hash the same.

use super::kit::{Dismissed, ROW_H, RowOut};
use craft_behavior::{DisplayOrder, ItemSource, SpanLayout};
use craft_ui::contract::{
    Collection, CollectionProps, CollectionResponse, Common, Component, ContainerProps, Cx, Props as _, Role, SelectMode, ShowCollection as _,
};
use craft_ui::runtime::memory::fork_into;
use craft_ui::style::StyleCx;
use craft_ui::testing::layout::in_region;
use craft_ui::testing::memory::dispose_evicted;
use craft_ui::testing::{Frames, trial};
use craft_ui_test_kit::contract::PlainStyle;
use egui::{Id, Pos2, Rect, Ui, Vec2};
use std::cell::RefCell;
use std::hash::{Hash, Hasher};
use std::sync::Arc;

/// A key whose hash leaves out its value, so every two keys hash the same, except [`OWN_HASH`].
#[derive(Clone, Debug, PartialEq, Eq)]
struct Colliding(u32, Arc<()>);

/// The one key value that hashes apart from the others.
const OWN_HASH: u32 = 100;

impl Hash for Colliding {
    fn hash<H: Hasher>(&self, state: &mut H) {
        u8::from(self.0 == OWN_HASH).hash(state);
    }
}

thread_local! {
    /// The key and component id of each row built, in build order.
    static BUILT: RefCell<Vec<(u32, Id)>> = const { RefCell::new(Vec::new()) };
}

/// A row that notes its key and its id when it updates.
#[derive(craft_ui::contract::Component)]
struct ProbeRow {
    #[common]
    common: Common,
    key: u32,
}

impl Component for ProbeRow {
    const ROLE: Role = Role::LIST_ITEM;
    type Style = PlainStyle;
    type Output = RowOut;

    fn style(_: &StyleCx<'_>, _: ProbeRowStyleKey) -> PlainStyle {
        PlainStyle::min(Vec2::new(10.0, 10.0))
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        BUILT.with(|built| built.borrow_mut().push((self.key, cx.id)));
    }

    fn finish(self, cx: Cx<'_, Self>) -> RowOut {
        RowOut { response: cx.response.clone(), event: None }
    }
}

struct Keys(Vec<Colliding>);

impl DisplayOrder<Colliding> for Keys {
    fn len(&self) -> usize {
        self.0.len()
    }

    fn key(&self, at: usize) -> Colliding {
        self.0[at].clone()
    }

    fn index_of(&self, key: &Colliding) -> Option<usize> {
        self.0.iter().position(|held| held == key)
    }
}

impl ItemSource<Colliding> for Keys {}

#[derive(craft_ui::contract::Component)]
#[component(collection)]
struct CollidingList {
    #[common]
    common: Common,
    #[container]
    props: ContainerProps,
    items: CollectionProps,
}

impl Component for CollidingList {
    const ROLE: Role = Role::LIST;
    type Style = PlainStyle;
    type Output = CollectionResponse<Colliding, Dismissed>;

    fn style(_: &StyleCx<'_>, _: CollidingListStyleKey) -> PlainStyle {
        PlainStyle::default()
    }

    fn finish(self, mut cx: Cx<'_, Self>) -> Self::Output {
        cx.collection_response()
    }
}

impl Collection for CollidingList {
    type Key = Colliding;
    type ItemLayout = SpanLayout;
    type Selection = craft_behavior::Selection<Colliding>;
    type Item<'r> = ProbeRow;
    type ItemEvent = Dismissed;

    fn items(&self) -> &CollectionProps {
        &self.items
    }

    fn item_layout(&self, source: &dyn ItemSource<Colliding>, width: f32, _: &StyleCx<'_>) -> SpanLayout {
        SpanLayout::new(source, width, ROW_H)
    }

    fn empty_height(&self, _: f32, _: &Ui, _: &StyleCx<'_>) -> f32 {
        ROW_H
    }
}

/// Shows the keys `shown` for one frame; returns each built key's item id, by key.
fn frame(frames: &mut Frames, shown: &[u32]) -> Vec<(u32, Id)> {
    let keys = Keys(shown.iter().map(|&key| Colliding(key, Arc::default())).collect());
    frame_keys(frames, &keys)
}

fn frame_keys(frames: &mut Frames, keys: &Keys) -> Vec<(u32, Id)> {
    frames.idle(1, |ui: &mut Ui| {
        in_region(ui, Rect::from_min_size(Pos2::new(10.0, 10.0), Vec2::new(200.0, 200.0)), |ui| {
            let list = CollidingList {
                common: Common::new(),
                props: ContainerProps::new().sizing(craft_ui::contract::Sizing::Fill),
                items: CollectionProps::new().select(SelectMode::Single),
            };
            list.id_salt("colliding").show_items(ui, keys, &mut |key, _| ProbeRow { common: Common::new(), key: key.0 });
        });
    });
    let mut built: Vec<(u32, Id)> = BUILT.with(|built| built.borrow_mut().drain(..).collect());
    built.sort_by_key(|(key, _)| *key);
    built.dedup();
    built
}

/// Rows whose keys hash the same are built as separate items with their own ids, and each key keeps its id while
/// the rows shown before it come and go.
#[trial]
fn rows_whose_keys_hash_the_same_are_built_as_separate_items() {
    let mut frames = Frames::new();
    let all = frame(&mut frames, &[1, 2, 3]);
    assert_eq!(all.iter().map(|(key, _)| *key).collect::<Vec<_>>(), vec![1, 2, 3], "every key is built once: {all:?}");
    let mut ids: Vec<u64> = all.iter().map(|(_, id)| id.value()).collect();
    ids.sort_unstable();
    ids.dedup();
    assert_eq!(ids.len(), 3, "each key has its own item id: {all:?}");
    let later = frame(&mut frames, &[3, 2]);
    assert!(later.iter().all(|row| all.contains(row)), "keys 2 and 3 keep their ids without key 1: {all:?} then {later:?}");
    let back = frame(&mut frames, &[1, 2, 3]);
    assert_eq!(back, all, "every key has its first id again");
}

/// A key keeps its id when it is absent for passes that build other keys, and a colliding key comes first after the gap.
#[trial]
fn a_key_keeps_its_id_after_passes_without_it() {
    let mut frames = Frames::new();
    let alone = frame(&mut frames, &[1]);
    frame(&mut frames, &[OWN_HASH]);
    let other = frame(&mut frames, &[2]);
    assert_ne!(other[0].1, alone[0].1, "key 2 does not take key 1's id: {alone:?} then {other:?}");
    let both = frame(&mut frames, &[1, 2]);
    assert!(both.contains(&alone[0]), "key 1 keeps its id: {alone:?} then {both:?}");
    assert!(both.contains(&other[0]), "key 2 keeps its id: {other:?} then {both:?}");
}

/// The collection forgets a first key after 60 passes that build other keys without it, so a list that stays shown
/// while its keys change holds only the recent ones: a colliding key asked for after that takes the forgotten key's id.
#[trial]
fn a_first_key_is_forgotten_after_sixty_passes_without_it() {
    let mut frames = Frames::new();
    let alone = frame(&mut frames, &[1]);
    for _ in 0..61 {
        frame(&mut frames, &[OWN_HASH]);
    }
    let other = frame(&mut frames, &[2]);
    assert_eq!(other[0].1, alone[0].1, "key 1 was forgotten, so key 2 takes the first id: {alone:?} then {other:?}");
}

/// A key shown alone keeps its id when a key that hashes the same comes before it in the next pass.
#[trial]
fn a_shown_key_keeps_its_id_when_a_colliding_key_comes_before_it() {
    let mut frames = Frames::new();
    let alone = frame(&mut frames, &[1]);
    let both = frame(&mut frames, &[2, 1]);
    assert!(both.contains(&alone[0]), "key 1 keeps its id: {alone:?} then {both:?}");
    assert_eq!(both.len(), 2, "both keys are built: {both:?}");
    assert_ne!(both[0].1, both[1].1, "the keys have their own ids: {both:?}");
}

/// A fork inherits assigned ids, but its order of encountering new collisions cannot assign the original's ids.
#[trial]
fn a_forks_collision_assignments_leave_the_originals_ids_alone() {
    let mut original = Frames::new();
    let mut control = Frames::new();
    let mut fork = Frames::new();
    let first = frame(&mut original, &[1]);
    assert_eq!(frame(&mut control, &[1]), first);
    fork_into(&original.ctx, &fork.ctx).expect("the fork runs outside a pass");

    let forked = frame(&mut fork, &[3, 2, 1]);
    assert!(forked.contains(&first[0]), "the fork inherits key 1's id");
    let expected = frame(&mut control, &[1, 2, 3]);
    let actual = frame(&mut original, &[1, 2, 3]);
    assert_eq!(actual, expected, "the original assigns ids independently of the fork's encounter order");
    assert_eq!(frame(&mut original, &[3, 2, 1]), expected, "the original's ids stay stable after reordering");
    assert_eq!(frame(&mut fork, &[1, 2, 3]), forked, "the fork keeps its own collision assignments");
}

/// Collision assignments survive an empty collection, then release their keys when the collection is evicted.
#[trial]
fn colliding_keys_are_released_when_the_collection_is_evicted() {
    let mut frames = Frames::new();
    let held = Arc::new(());
    let keys = Keys(vec![Colliding(1, held.clone()), Colliding(2, held.clone())]);
    let all = frame_keys(&mut frames, &keys);
    drop(keys);
    for _ in 0..60 {
        frame(&mut frames, &[]);
    }
    dispose_evicted(&frames.ctx);
    assert!(Arc::strong_count(&held) > 1, "the shown collection retains its colliding keys even with no rows");
    assert_eq!(frame(&mut frames, &[2, 1]), all, "an empty collection preserves its collision assignments");

    frames.idle(60, |_| {});
    dispose_evicted(&frames.ctx);
    assert_eq!(Arc::strong_count(&held), 1, "evicting the collection releases its retained keys in a still-open window");
}
