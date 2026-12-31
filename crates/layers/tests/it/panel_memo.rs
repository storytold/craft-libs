//! `LayersPanel` in a host's memoized view: what the panel derives from its tracked tree, and when.

use craft_layers::ui::filter::{FilterBy, FilterKind, LayerFilter};
use craft_layers::ui::mock::FakeLayers;
use craft_layers::ui::panel::{LayersEvent, LayersPanel};
use craft_layers::ui::rows::LayerPropertyEdit;
use craft_layers::ui::tree::{LayerPart, LayerSelection, LockKind};
use craft_ui::contract::{Bind, MemoProps, MemoView, Outbox, Tracked};
use craft_ui::testing::{Fixture, MemoRun, last_frame_derived_builds, last_frame_memo_runs, last_pass_memo_runs, pointer, trial};
use egui::{Ui, Vec2};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// The panel's room: wide enough for a row's parts, tall enough for the sample tree and the footer.
const PANEL: Vec2 = Vec2::new(420.0, 560.0);

type Shared<T> = Rc<RefCell<T>>;

#[trial]
fn the_header_and_lock_buttons_can_be_disabled_without_disabling_layer_rows() {
    let mut layers = FakeLayers::sample();
    layers.layers[0].info.blend_key = "multiply".into();
    let tree = Tracked::new(layers);
    let availability = Rc::new(Cell::new((true, true, true)));
    let filter = Rc::new(RefCell::new(LayerFilter::default()));
    let events = Rc::new(RefCell::new(Vec::new()));
    let (enabled, criteria, seen) = (Rc::clone(&availability), Rc::clone(&filter), Rc::clone(&events));
    let mut fixture = Fixture::new(move |ui| {
        let (blend, filter, locks) = enabled.get();
        let panel = LayersPanel::new(&tree)
            .filter(Bind::bound(&mut *criteria.borrow_mut()))
            .blend_controls_enabled(blend)
            .filter_controls_enabled(filter)
            .lock_buttons_enabled(locks)
            .show(ui);
        seen.borrow_mut().extend(panel.events);
    });
    fixture.room(PANEL).settle();

    let disabled = |fixture: &Fixture, label| fixture.tree().is_disabled_key(fixture.by_label(label).unwrap().node);
    let lock = "Lock transparent pixels";
    let pixel = "Filter for pixel layers";
    for label in [lock, pixel, "Blend Mode", "Opacity", "Fill"] {
        assert!(!disabled(&fixture, label), "{label} starts enabled");
    }
    availability.set((true, true, false));
    fixture.settle();
    assert!(disabled(&fixture, lock));
    assert!(!disabled(&fixture, pixel));
    assert!(!disabled(&fixture, "Fill"));
    let lock_button = fixture.by_label(lock).unwrap();
    fixture.click_at(lock_button.center()).settle();
    assert!(!events.borrow().iter().any(|event| matches!(event, LayersEvent::Properties(_))));

    availability.set((false, false, true));
    fixture.settle();
    for label in [lock, pixel, "Blend Mode", "Opacity", "Fill"] {
        assert!(disabled(&fixture, label), "{label} is disabled with its value visible");
    }
    assert!(fixture.texts().iter().any(|run| run.text == "Multiply"), "the stored mode remains visible when disabled");
    let pixel_button = fixture.by_label(pixel).unwrap();
    fixture.click_at(pixel_button.center()).settle();
    assert!(filter.borrow().kinds.is_empty());
    assert!(!disabled(&fixture, "Title"), "the body remains interactive");
    let row = fixture.by_label("Title").unwrap();
    fixture.click(&row).settle();
    assert!(events.borrow().iter().any(|event| matches!(event, LayersEvent::Select(_))));

    availability.set((true, false, true));
    fixture.settle();
    let lock_button = fixture.by_label(lock).unwrap();
    fixture.click(&lock_button).settle();
    assert!(
        events
            .borrow()
            .iter()
            .any(|event| matches!(event, LayersEvent::Properties(LayerPropertyEdit::Lock { kind: LockKind::Transparency, on: true, .. })))
    );
    assert!(disabled(&fixture, pixel));
    availability.set((true, true, true));
    fixture.settle();
    let pixel_button = fixture.by_label(pixel).unwrap();
    fixture.click(&pixel_button).settle();
    assert!(filter.borrow().kinds.contains(&FilterKind::Pixel));
}

/// What a host's view of the panel reads: the tracked tree, the filter the app stores, and an outbox for the events.
#[derive(MemoProps)]
struct Host<'a> {
    tree: &'a Tracked<FakeLayers>,
    filter: Bind<'a, LayerFilter>,
    events: Outbox<'a, LayersEvent<u32>>,
}

fn host(props: &mut Host<'_>, ui: &mut Ui) {
    let out = LayersPanel::new(props.tree).filter(props.filter.reborrowed()).show(ui);
    for event in out.events {
        props.events.send(event);
    }
}

/// A fixture showing the panel over `tree` in a host view, with the shared tree, filter and delivered events.
struct Rig {
    fixture: Fixture,
    tree: Shared<Tracked<FakeLayers>>,
    filter: Shared<LayerFilter>,
    seen: Shared<Vec<LayersEvent<u32>>>,
}

fn rig(tree: FakeLayers) -> Rig {
    let tree = Rc::new(RefCell::new(Tracked::new(tree)));
    let filter: Shared<LayerFilter> = Rc::default();
    let seen: Shared<Vec<LayersEvent<u32>>> = Rc::default();
    let (shown, by, sink) = (Rc::clone(&tree), Rc::clone(&filter), Rc::clone(&seen));
    let mut fixture = Fixture::new(move |ui| {
        let tree = shown.borrow();
        let mut filter = by.borrow_mut();
        let mut events = sink.borrow_mut();
        MemoView::new("layers", Host { tree: &tree, filter: Bind::bound(&mut filter), events: Outbox::new(&mut events) }, host).show(ui);
    });
    fixture.room(PANEL);
    fixture.settle().idle(2);
    Rig { fixture, tree, filter, seen }
}

impl Rig {
    /// The builds of every pass of the last frame.
    fn builds(&self) -> u32 {
        last_frame_derived_builds(self.fixture.ctx()).iter().map(|(_, builds)| builds).sum()
    }

    /// The host view's runs and replays in the last frame.
    fn host_runs(&self) -> (u32, u32) {
        let runs = last_frame_memo_runs(self.fixture.ctx());
        let count = |wanted: MemoRun| runs.iter().filter(|(name, _, run)| name.contains("Host") && *run == wanted).count() as u32;
        (count(MemoRun::Ran), count(MemoRun::Replayed))
    }

    /// The runs and replays in the last frame of the memoized views whose type name holds `name`.
    fn view_runs(&self, name: &str) -> (u32, u32) {
        let runs = last_frame_memo_runs(self.fixture.ctx());
        let count = |wanted: MemoRun| runs.iter().filter(|(ty, _, run)| ty.contains(name) && *run == wanted).count() as u32;
        (count(MemoRun::Ran), count(MemoRun::Replayed))
    }

    /// The real runs in the last pass of the memoized views whose type name holds `name`.
    fn real_runs(&self, name: &str) -> u32 {
        last_pass_memo_runs(self.fixture.ctx()).iter().filter(|(ty, _, run)| ty.contains(name) && *run == MemoRun::Ran).count() as u32
    }

    /// One frame with no input, after the edit of the trial.
    fn frame(&mut self) -> &mut Self {
        self.fixture.frame(Vec::new());
        self
    }
}

/// An idle panel of 50 layers builds nothing and replays; so do the frames after it.
#[trial]
fn an_idle_panel_builds_nothing_and_replays() {
    let mut rig = rig(FakeLayers::fifty());
    for _ in 0..3 {
        rig.frame();
        assert_eq!(rig.builds(), 0, "an idle frame builds no display order");
        assert_eq!(rig.host_runs(), (0, 1), "the host view replays");
    }
}

/// One layer edit through the `Tracked` builds the display order once and runs the view once, then it replays.
#[trial]
fn one_layer_edit_builds_once() {
    let mut rig = rig(FakeLayers::fifty());
    rig.tree.borrow_mut().layers[3].info.name = String::from("Renamed");
    rig.frame();
    assert_eq!(rig.builds(), 1, "the edit builds the display order once");
    assert_eq!(rig.host_runs().0, 1, "and runs the view once");
    rig.frame();
    assert_eq!(rig.builds(), 0, "the next pass builds nothing");
    assert_eq!(rig.host_runs(), (0, 1), "and replays");
}

/// A tree that reports an order revision keeps its display order through a selection change: the view runs for the new
/// selection and builds no rows.
#[trial]
fn a_selection_change_keeps_the_display_order_of_a_tree_with_an_order_revision() {
    let mut tree = FakeLayers::fifty();
    tree.order = Some(1);
    let mut rig = rig(tree);
    let title = rig.tree.borrow().layers.iter().find(|layer| layer.info.name == "Title").map(|layer| layer.id).expect("Title is in the tree");
    rig.tree.borrow_mut().selection = LayerSelection::new(vec![title], Some(title), LayerPart::Pixels);
    rig.frame();
    assert_eq!(rig.host_runs().0, 1, "the selection runs the view");
    assert_eq!(rig.builds(), 0, "and keeps the display order");
}

/// A change of the order revision builds the display order once, and the rows follow the new structure.
#[trial]
fn an_order_revision_change_builds_once() {
    let mut tree = FakeLayers::fifty();
    tree.order = Some(1);
    let mut rig = rig(tree);
    assert!(rig.fixture.by_label("Title").is_some(), "the open Header group shows Title");
    {
        let mut tree = rig.tree.borrow_mut();
        let header = tree.layers.iter_mut().find(|layer| layer.info.name == "Header").expect("Header is in the tree");
        header.open = false;
        tree.order = Some(2);
    }
    rig.frame();
    assert_eq!(rig.builds(), 1, "the new order revision builds the display order once");
    rig.fixture.idle(2);
    assert!(rig.fixture.by_label("Title").is_none(), "the closed Header group hides Title");
}

/// Another tree in the panel builds its own display order, even when it reports the same order revision.
#[trial]
fn another_tree_with_the_same_order_revision_builds_its_own_rows() {
    let mut tree = FakeLayers::fifty();
    tree.order = Some(1);
    let mut rig = rig(tree);
    assert!(rig.fixture.by_label("Tagline").is_some(), "the first tree shows Tagline");
    let mut other = FakeLayers::sample();
    other.order = Some(1);
    *rig.tree.borrow_mut() = Tracked::new(other);
    rig.frame();
    assert_eq!(rig.builds(), 1, "the other tree builds its display order once");
    rig.fixture.idle(2);
    assert!(rig.fixture.by_label("Levels 1").is_some(), "the other tree's rows show");
    assert!(rig.fixture.by_label("Tagline").is_none(), "and the first tree's rows are gone");
}

/// While the filter is active the display order follows the tracked revision too: a selection change builds it again,
/// as the filter reads what the rows show.
#[trial]
fn an_active_filter_builds_on_every_tracked_edit_of_a_tree_with_an_order_revision() {
    let mut tree = FakeLayers::fifty();
    tree.order = Some(1);
    let mut rig = rig(tree);
    {
        let mut filter = rig.filter.borrow_mut();
        filter.by = FilterBy::Name;
        filter.name = String::from("mark");
    }
    rig.frame();
    rig.frame();
    assert_eq!(rig.builds(), 0, "the filtered order is kept while nothing changes");
    let title = rig.tree.borrow().layers.iter().find(|layer| layer.info.name == "Title").map(|layer| layer.id).expect("Title is in the tree");
    rig.tree.borrow_mut().selection = LayerSelection::new(vec![title], Some(title), LayerPart::Pixels);
    rig.frame();
    assert_eq!(rig.builds(), 1, "an edit under the filter builds the display order once");
}

/// A filter change builds the display order once.
#[trial]
fn a_filter_change_builds_once() {
    let mut rig = rig(FakeLayers::fifty());
    {
        let mut filter = rig.filter.borrow_mut();
        filter.by = FilterBy::Name;
        filter.name = String::from("mark");
    }
    rig.frame();
    assert_eq!(rig.builds(), 1, "the filter builds the display order once");
    rig.frame();
    assert_eq!(rig.builds(), 0, "the next pass builds nothing");
    assert_eq!(rig.host_runs(), (0, 1), "and the view replays");
}

/// A pass that runs the view for another reason, the pointer over it, keeps the display order.
#[trial]
fn a_pass_that_runs_the_view_for_the_pointer_builds_nothing() {
    let mut rig = rig(FakeLayers::fifty());
    rig.fixture.frame(vec![pointer::moved(egui::Pos2::new(100.0, 200.0))]);
    assert_eq!(rig.host_runs().0, 1, "the pointer over the panel runs the view");
    assert_eq!(rig.builds(), 0, "and the display order is kept");
}

/// An event from a click reaches the host once, in the run that produced it, and not again while the view replays.
#[trial]
fn a_clicks_event_is_delivered_once_across_the_run_and_the_replays() {
    let mut rig = rig(FakeLayers::sample());
    let row = rig.fixture.by_label("Title").expect("the Title row shows");
    rig.seen.borrow_mut().clear();
    rig.fixture.click(&row).idle(4);
    let selects = rig.seen.borrow().iter().filter(|event| matches!(event, LayersEvent::Select(_))).count();
    assert_eq!(selects, 1, "{:?}", rig.seen.borrow());
}

/// A pointer move beside the panel replays its view: the panel reads the modifiers it shows its rows with, not the
/// pointer, so only a modifier change runs it (#2812). Before, every pointer move in the window ran it.
#[trial]
fn a_pointer_move_beside_the_panel_replays_it_and_a_modifier_runs_it() {
    let tree = Tracked::new(FakeLayers::fifty());
    let mut fixture = Fixture::new(move |ui| {
        let mut filter = LayerFilter::default();
        let mut events = Vec::new();
        let at = egui::Rect::from_min_size(ui.max_rect().min, PANEL);
        ui.scope_builder(egui::UiBuilder::new().max_rect(at), |ui| {
            MemoView::new("layers", Host { tree: &tree, filter: Bind::bound(&mut filter), events: Outbox::new(&mut events) }, host).show(ui);
        });
    });
    fixture.room(Vec2::new(PANEL.x + 400.0, PANEL.y));
    fixture.settle().idle(2);
    let runs = |fixture: &Fixture| {
        let runs = last_frame_memo_runs(fixture.ctx());
        let count = |wanted: MemoRun| runs.iter().filter(|(name, _, run)| name.contains("Host") && *run == wanted).count();
        (count(MemoRun::Ran), count(MemoRun::Replayed))
    };
    // The pointer enters the window beside the panel; in an app it is already there.
    fixture.frame(vec![pointer::moved(egui::Pos2::new(PANEL.x + 200.0, 90.0))]);
    for step in 0..3 {
        fixture.frame(vec![pointer::moved(egui::Pos2::new(PANEL.x + 200.0, 100.0 + step as f32 * 10.0))]);
        assert_eq!(runs(&fixture), (0, 1), "pointer move {step} beside the panel replays its view");
    }
    fixture.hold(egui::Modifiers::ALT).frame(Vec::new());
    assert_eq!(runs(&fixture).0, 1, "Alt held runs the view");
    fixture.frame(Vec::new());
    assert_eq!(runs(&fixture), (0, 1), "and it replays while Alt stays held");
}

/// The pointer moving over the rows runs the panel but replays its blend, Opacity, Fill and lock rows: they show only the
/// active layer's properties, and running them was about half of the panel's time in such a frame (photocraft#17131).
#[trial]
fn a_pointer_over_the_rows_replays_the_blend_rows() {
    let mut rig = rig(FakeLayers::fifty());
    for step in 0..3 {
        rig.fixture.frame(vec![pointer::moved(egui::Pos2::new(100.0, 300.0 + step as f32))]);
        assert_eq!(rig.host_runs().0, 1, "step {step}: the pointer runs the panel");
        assert_eq!(rig.view_runs("BlendProps"), (0, 1), "step {step}: the blend rows replay");
    }
}

/// A new blend mode on the active layer runs the blend rows, so they never show a stale value. The edit is a new
/// version of the panel's view, so the header measures its content afresh in the frame's one pass: the blend rows run
/// in that measuring run and once more in the real run.
#[trial]
fn the_active_layers_blend_mode_runs_the_blend_rows() {
    let mut rig = rig(FakeLayers::fifty());
    {
        let mut tree = rig.tree.borrow_mut();
        let active = tree.selection.active.expect("the sample has an active layer");
        let layer = tree.layers.iter_mut().find(|layer| layer.id == active).expect("the active layer is listed");
        layer.info.blend_key = String::from("multiply");
    }
    rig.frame();
    assert_eq!(rig.fixture.passes(), 1, "the edit runs one pass");
    assert_eq!(rig.real_runs("BlendProps"), 1, "the edit runs the blend rows in the real run");
    assert!(rig.view_runs("BlendProps").0 <= 2, "and at most once more, in the header's measuring run");
    rig.frame();
    assert_eq!(rig.host_runs(), (0, 1), "and the panel replays after it");
}

/// The pointer moving over the layer rows runs the panel's list but replays its filter bar and footer alongside the
/// blend rows, under the replay audit (photocraft#17131).
#[trial]
fn a_pointer_over_the_rows_replays_the_filter_bar_and_the_footer() {
    let mut rig = rig(FakeLayers::fifty());
    craft_ui::testing::audit_replays(rig.fixture.ctx(), true);
    for step in 0..3 {
        rig.fixture.frame(vec![pointer::moved(egui::Pos2::new(100.0, 300.0 + step as f32))]);
        assert_eq!(rig.host_runs().0, 1, "step {step}: the pointer runs the panel");
        assert_eq!(rig.view_runs("FilterProps"), (0, 1), "step {step}: the filter bar replays");
        assert_eq!(rig.view_runs("BlendProps"), (0, 1), "step {step}: the blend rows replay");
        assert_eq!(rig.view_runs("FooterProps"), (0, 1), "step {step}: the footer replays");
    }
    craft_ui::testing::audit_replays(rig.fixture.ctx(), false);
}

/// Editing the filter criteria runs the filter bar while replaying the footer, and changing the selection's footer
/// state runs the footer while replaying the filter bar; clicking a footer button still delivers its event once.
#[trial]
fn filter_and_footer_changes_run_only_their_own_views() {
    let mut rig = rig(FakeLayers::fifty());
    craft_ui::testing::audit_replays(rig.fixture.ctx(), true);
    {
        let mut filter = rig.filter.borrow_mut();
        filter.by = FilterBy::Name;
        filter.name = String::from("mark");
    }
    rig.frame();
    assert_eq!(rig.real_runs("FilterProps"), 1, "the filter edit runs the filter bar");
    assert_eq!(rig.view_runs("FooterProps").0, 0, "and never runs the footer");
    assert!(rig.view_runs("FooterProps").1 >= 1, "the footer replays");
    rig.frame();
    assert_eq!(rig.host_runs(), (0, 1), "the panel settles after the filter edit");

    {
        let mut tree = rig.tree.borrow_mut();
        let ids: Vec<u32> = tree.layers.iter().take(2).map(|layer| layer.id).collect();
        tree.selection = LayerSelection::new(ids.clone(), ids.first().copied(), LayerPart::Pixels);
    }
    rig.frame();
    assert_eq!(rig.real_runs("FooterProps"), 1, "selecting two layers updates Link Layers and runs the footer");
    assert_eq!(rig.view_runs("FilterProps").0, 0, "while never running the filter bar");
    assert!(rig.view_runs("FilterProps").1 >= 1, "the filter bar replays");
    rig.frame();
    assert_eq!(rig.host_runs(), (0, 1), "the panel settles after the selection edit");

    let new_layer = rig.fixture.by_label("Create a new layer").expect("the footer's New Layer button is in the access tree");
    rig.seen.borrow_mut().clear();
    rig.fixture.click(&new_layer).idle(2);
    let footers = rig.seen.borrow().iter().filter(|event| matches!(event, LayersEvent::Footer(_))).count();
    assert_eq!(footers, 1, "clicking a memoized footer button delivers its footer event once: {:?}", rig.seen.borrow());
    craft_ui::testing::audit_replays(rig.fixture.ctx(), false);
}
