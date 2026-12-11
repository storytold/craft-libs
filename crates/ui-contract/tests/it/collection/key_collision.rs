//! Item keys that are not equal but hash the same.

use super::kit::{Dismissed, ROW_H, RowOut};
use craft_behavior::{DisplayOrder, ItemSource, ScrollPos, SpanLayout};
use craft_ui::contract::{
    Bind, BindMut, Collection, CollectionEvent, CollectionProps, CollectionResponse, Common, Component, ContainerProps, Cx, MeasureCx, Props as _,
    Role, SelectMode, ShowCollection as _,
};
use craft_ui::runtime::memory::fork_into;
use craft_ui::style::StyleCx;
use craft_ui::testing::layout::in_region;
use craft_ui::testing::memory::dispose_evicted;
use craft_ui::testing::{Frames, trial};
use craft_ui_test_kit::contract::PlainStyle;
use egui::Event;
use egui::accesskit::{Action, ActionRequest, TreeId};
use egui::{Id, Pos2, Rect, Ui, Vec2};
use std::cell::{Cell, RefCell};
use std::hash::{Hash, Hasher};
use std::sync::Arc;

/// Keys below [`OWN_HASH`] hash the same. Larger values hash separately.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Colliding(u32, Arc<()>);

/// The first key value that hashes separately.
const OWN_HASH: u32 = 100;

impl Hash for Colliding {
    fn hash<H: Hasher>(&self, state: &mut H) {
        if self.0 >= OWN_HASH { self.0.hash(state) } else { 0_u32.hash(state) }
    }
}

thread_local! {
    /// The key and component id of each row built, in build order.
    static BUILT: RefCell<Vec<(u32, Id)>> = const { RefCell::new(Vec::new()) };
    static MEASURED: RefCell<Vec<u32>> = const { RefCell::new(Vec::new()) };
}

/// The key that measures three rows high in an auto-height list.
const TALL_KEY: u32 = 2;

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

    fn measure(&mut self, _: &MeasureCx<'_, Self>) -> Vec2 {
        MEASURED.with(|measured| measured.borrow_mut().push(self.key));
        Vec2::new(10.0, if self.key == TALL_KEY { ROW_H * 3.0 } else { ROW_H })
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
struct CollidingList<'a> {
    #[common]
    common: Common,
    #[container]
    props: ContainerProps,
    items: CollectionProps,
    /// Whether rows take the heights they measure.
    auto: bool,
    scroll: Option<Bind<'a, ScrollPos>>,
}

impl Component for CollidingList<'_> {
    const ROLE: Role = Role::LIST;
    type Style = PlainStyle;
    type Output = CollectionResponse<Colliding, Dismissed>;

    fn style(_: &StyleCx<'_>, _: CollidingListStyleKey) -> PlainStyle {
        PlainStyle::default()
    }

    fn scroll(&mut self) -> Option<BindMut<'_, ScrollPos>> {
        self.scroll.as_mut().map(Bind::reborrow)
    }

    fn finish(self, mut cx: Cx<'_, Self>) -> Self::Output {
        cx.collection_response()
    }
}

impl Collection for CollidingList<'_> {
    type Key = Colliding;
    type ItemLayout = SpanLayout;
    type Selection = craft_behavior::Selection<Colliding>;
    type Item<'r> = ProbeRow;
    type ItemEvent = Dismissed;

    fn items(&self) -> &CollectionProps {
        &self.items
    }

    fn item_layout(&self, source: &dyn ItemSource<Colliding>, width: f32, _: &StyleCx<'_>) -> SpanLayout {
        if self.auto { SpanLayout::sized(source, width, ROW_H) } else { SpanLayout::new(source, width, ROW_H) }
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
        show_list(ui, keys, false, None);
    });
    let mut built: Vec<(u32, Id)> = BUILT.with(|built| built.borrow_mut().drain(..).collect());
    built.sort_by_key(|(key, _)| *key);
    built.dedup();
    built
}

/// Shows the list over `keys`, its rows taking the heights they measure when `auto`, scrolled by `scroll` when given.
fn show_list(ui: &mut Ui, keys: &Keys, auto: bool, scroll: Option<&mut ScrollPos>) -> CollectionResponse<Colliding, Dismissed> {
    in_region(ui, Rect::from_min_size(Pos2::new(10.0, 10.0), Vec2::new(200.0, 200.0)), |ui| {
        let list = CollidingList {
            common: Common::new(),
            props: ContainerProps::new().sizing(craft_ui::contract::Sizing::Fill),
            items: CollectionProps::new().select(SelectMode::Single),
            auto,
            scroll: scroll.map(Bind::bound),
        };
        list.id_salt("colliding").show_items(ui, keys, &mut |key, _| ProbeRow { common: Common::new(), key: key.0 })
    })
}

fn colliding(keys: &[u32]) -> Keys {
    Keys(keys.iter().map(|&key| Colliding(key, Arc::default())).collect())
}

/// Auto rows whose keys hash the same keep their own measured heights. The tall row is taller than the short ones, and
/// once it is scrolled out of view the rows below it stay where they were: the list places the tall row by the height
/// it measured, not by a short row's.
#[trial]
fn auto_rows_whose_keys_hash_the_same_keep_their_own_heights() {
    let keys = colliding(&(1..=30).collect::<Vec<_>>());
    let mut frames = Frames::new();
    let scroll = Cell::new(ScrollPos::default());
    let last = RefCell::new(Vec::new());
    let mut show = |ui: &mut Ui| {
        let mut held = scroll.get();
        *last.borrow_mut() = show_list(ui, &keys, true, Some(&mut held)).shown.iter().map(|row| (row.key.0, row.rect)).collect();
        scroll.set(held);
    };
    frames.idle(4, &mut show);
    let rows: Vec<(u32, Rect)> = last.borrow().clone();
    let rect = |rows: &[(u32, Rect)], key: u32| rows.iter().find(|(held, _)| *held == key).map(|(_, rect)| *rect);
    let tall = rect(&rows, TALL_KEY).expect("the tall row is shown");
    let short = rect(&rows, 1).expect("the first row is shown");
    assert!(tall.height() > short.height(), "the tall row keeps its own height: {rows:?}");
    // The first row shown in both views: below the tall row, in the view before the scroll.
    let probe = TALL_KEY + 3;
    let before = rect(&rows, probe).expect("the probe row is shown before the scroll");
    let by = f64::from(before.min.y - short.min.y) - f64::from(short.height());
    scroll.set(ScrollPos { x: 0.0, y: by });
    frames.idle(4, &mut show);
    let rows: Vec<(u32, Rect)> = last.borrow().clone();
    BUILT.with(|built| built.borrow_mut().clear());
    assert!(rect(&rows, TALL_KEY).is_none(), "the tall row is scrolled out of view: {rows:?}");
    let moved = scroll.get().y - ScrollPos::default().y;
    let after = rect(&rows, probe).expect("the probe row is shown after the scroll");
    let shift = f64::from(before.min.y - after.min.y);
    assert!((shift - moved).abs() < 0.5, "the probe row moves by the scroll alone, {moved}, not {shift}: {rows:?}");
}

#[trial]
fn an_offscreen_auto_row_keeps_its_height_after_sixty_passes_and_a_new_collision() {
    let keys = RefCell::new(colliding(&std::iter::once(TALL_KEY).chain(OWN_HASH..OWN_HASH + 40).collect::<Vec<_>>()));
    let mut frames = Frames::new();
    let scroll = Cell::new(ScrollPos::default());
    let last = RefCell::new(Vec::new());
    let mut show = |ui: &mut Ui| {
        let mut held = scroll.get();
        *last.borrow_mut() = show_list(ui, &keys.borrow(), true, Some(&mut held)).shown.iter().map(|row| (row.key.0, row.rect)).collect();
        scroll.set(held);
    };
    let rect = |rows: &[(u32, Rect)], key: u32| rows.iter().find(|(held, _)| *held == key).map(|(_, rect)| *rect);
    frames.idle(4, &mut show);
    let rows: Vec<(u32, Rect)> = last.borrow().clone();
    let tall = rect(&rows, TALL_KEY).expect("the tall row is measured before scrolling");
    let short = rect(&rows, OWN_HASH).expect("a short row is shown before scrolling");
    assert!(tall.height() > short.height(), "the first row measures taller than the other rows: {rows:?}");
    BUILT.with(|built| built.borrow_mut().clear());
    MEASURED.with(|measured| measured.borrow_mut().clear());

    scroll.set(ScrollPos { x: 0.0, y: f64::from(ROW_H * 20.0) });
    frames.idle(61, &mut show);
    let built = BUILT.with(|built| built.borrow_mut().drain(..).collect::<Vec<_>>());
    assert!(built.iter().all(|(key, _)| *key != TALL_KEY), "the tall row stays offscreen for more than sixty passes");
    let measured = MEASURED.with(|measured| measured.borrow_mut().drain(..).collect::<Vec<_>>());
    assert!(!measured.contains(&TALL_KEY), "the tall row is not measured during the offscreen interval");
    let rows: Vec<(u32, Rect)> = last.borrow().clone();
    let probe = OWN_HASH + 21;
    let before = rect(&rows, probe).expect("the probe row is shown after scrolling");
    let before_content_y = f64::from(before.min.y) + scroll.get().y;

    keys.borrow_mut().0[20] = Colliding(1, Arc::default());
    frames.idle(4, &mut show);
    let rows: Vec<(u32, Rect)> = last.borrow().clone();
    let built = BUILT.with(|built| built.borrow_mut().drain(..).collect::<Vec<_>>());
    assert!(built.iter().any(|(key, _)| *key == 1), "the new colliding row is built");
    assert!(built.iter().all(|(key, _)| *key != TALL_KEY), "the tall row is not measured again");
    let measured = MEASURED.with(|measured| measured.borrow_mut().drain(..).collect::<Vec<_>>());
    assert!(!measured.contains(&TALL_KEY), "the tall row is not measured after the new collision");
    let after = rect(&rows, probe).expect("the probe row stays shown after the collision");
    let after_content_y = f64::from(after.min.y) + scroll.get().y;
    assert!((after_content_y - before_content_y).abs() < 0.5, "the cached tall height keeps the probe at its content position: {rows:?}");
}

/// An AccessKit click on the node of a row whose key hashes the same as an earlier row's moves the lead to that row,
/// not to the earlier one.
#[trial]
fn an_access_click_reaches_the_row_whose_key_hashes_the_same_as_another() {
    let keys = colliding(&[1, 2]);
    let mut frames = Frames::new();
    let shown = RefCell::new(Vec::new());
    let events = RefCell::new(Vec::new());
    let mut show = |ui: &mut Ui| {
        let response = show_list(ui, &keys, false, None);
        *shown.borrow_mut() = response.shown.iter().map(|row| (row.key.0, row.id)).collect::<Vec<_>>();
        events.borrow_mut().extend(response.events);
    };
    frames.idle(3, &mut show);
    let second = shown.borrow().iter().find(|(key, _)| *key == 2).map(|(_, id)| *id).expect("row 2 is shown");
    events.borrow_mut().clear();
    let request = ActionRequest { action: Action::Click, target_tree: TreeId::ROOT, target_node: second.accesskit_id(), data: None };
    frames.frame(vec![Event::AccessKitActionRequest(request)], &mut show);
    frames.idle(2, &mut show);
    BUILT.with(|built| built.borrow_mut().clear());
    let leads: Vec<u32> = events
        .borrow()
        .iter()
        .filter_map(|event| match event {
            CollectionEvent::LeadMoved { key, .. } => Some(key.0),
            _ => None,
        })
        .collect();
    assert_eq!(leads, vec![2], "the click moves the lead to row 2 alone");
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

/// A key that either hashes the same as every other `Shared` key or writes the same bytes as a raw hash and a place.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Crafted {
    Shared(u32),
    Raw(u64, usize),
}

impl Hash for Crafted {
    fn hash<H: Hasher>(&self, state: &mut H) {
        match self {
            Crafted::Shared(_) => 0_u8.hash(state),
            Crafted::Raw(hash, place) => (*hash, *place).hash(state),
        }
    }
}

struct CraftedKeys(Vec<Crafted>);

impl DisplayOrder<Crafted> for CraftedKeys {
    fn len(&self) -> usize {
        self.0.len()
    }

    fn key(&self, at: usize) -> Crafted {
        self.0[at].clone()
    }

    fn index_of(&self, key: &Crafted) -> Option<usize> {
        self.0.iter().position(|held| held == key)
    }
}

impl ItemSource<Crafted> for CraftedKeys {}

#[derive(craft_ui::contract::Component)]
#[component(collection)]
struct CraftedList {
    #[common]
    common: Common,
    #[container]
    props: ContainerProps,
    items: CollectionProps,
}

impl Component for CraftedList {
    const ROLE: Role = Role::LIST;
    type Style = PlainStyle;
    type Output = CollectionResponse<Crafted, Dismissed>;

    fn style(_: &StyleCx<'_>, _: CraftedListStyleKey) -> PlainStyle {
        PlainStyle::default()
    }

    fn finish(self, mut cx: Cx<'_, Self>) -> Self::Output {
        cx.collection_response()
    }
}

impl Collection for CraftedList {
    type Key = Crafted;
    type ItemLayout = SpanLayout;
    type Selection = craft_behavior::Selection<Crafted>;
    type Item<'r> = ProbeRow;
    type ItemEvent = Dismissed;

    const MEMBERS: bool = true;

    fn items(&self) -> &CollectionProps {
        &self.items
    }

    fn item_layout(&self, source: &dyn ItemSource<Crafted>, width: f32, _: &StyleCx<'_>) -> SpanLayout {
        SpanLayout::new(source, width, ROW_H)
    }

    fn empty_height(&self, _: f32, _: &Ui, _: &StyleCx<'_>) -> f32 {
        ROW_H
    }
}

/// The second key of a shared hash and a key whose own hash is that of the shared hash and place 1 get separate
/// access nodes, and the members collection reports each row at the node `item_node_in` gives for its key.
#[trial]
fn a_key_that_hashes_as_another_keys_place_keeps_its_own_node() {
    let mut frames = Frames::new();
    let nodes = RefCell::new(Vec::new());
    let reported = RefCell::new(Vec::new());
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    Crafted::Shared(0).hash(&mut hasher);
    let shared = hasher.finish();
    let keys = CraftedKeys(vec![Crafted::Shared(1), Crafted::Shared(2), Crafted::Raw(shared, 1)]);
    frames.idle(2, |ui: &mut Ui| {
        let list = CraftedList { common: Common::new(), props: ContainerProps::new(), items: CollectionProps::new() };
        let response = in_region(ui, Rect::from_min_size(Pos2::new(10.0, 10.0), Vec2::new(200.0, 200.0)), |ui| {
            list.id_salt("crafted").show_items(ui, &keys, &mut |_, _| ProbeRow { common: Common::new(), key: 0 })
        });
        let id = response.response.id;
        *reported.borrow_mut() = response.shown.iter().map(|row| (row.key.clone(), row.id)).collect::<Vec<_>>();
        *nodes.borrow_mut() = keys.0.iter().map(|key| craft_ui::contract::item_node_in(ui.ctx(), id, key)).collect::<Vec<_>>();
    });
    BUILT.with(|built| built.borrow_mut().clear());
    let nodes = nodes.into_inner();
    let reported = reported.into_inner();
    let expected = keys.0.iter().cloned().zip(nodes.iter().copied()).collect::<Vec<_>>();
    assert_eq!(reported, expected, "the collection reports each row at its key's node");
    assert_eq!(nodes.len(), 3, "every key has a node: {nodes:?}");
    assert_ne!(nodes[0], nodes[1], "the shared keys have their own nodes: {nodes:?}");
    assert_ne!(nodes[1], nodes[2], "the second shared key and the crafted key have their own nodes: {nodes:?}");
}

/// Asking for the access node of a key the collection does not show leaves the places of the keys it shows later
/// alone: a colliding key shown after the read takes the place it takes without the read.
#[trial]
fn reading_the_node_of_an_unshown_key_does_not_record_it() {
    let mut read = Frames::new();
    let mut control = Frames::new();
    frame(&mut read, &[1]);
    frame(&mut control, &[1]);
    read.idle(1, |ui: &mut Ui| {
        let id = show_list(ui, &colliding(&[1]), false, None).response.id;
        craft_ui::contract::item_node_in(ui.ctx(), id, &Colliding(3, Arc::default()));
    });
    frame(&mut control, &[1]);
    assert_eq!(frame(&mut read, &[1, 2]), frame(&mut control, &[1, 2]), "key 2 takes the same place with and without the read");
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
