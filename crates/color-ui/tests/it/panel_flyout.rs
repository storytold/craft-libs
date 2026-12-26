//! The Color panel in an open dock flyout, which measures its group and then shows it in the same pass.

use craft_behavior::dock::{Column, DockEdge, Group, Layout, Node, Workspace};
use craft_color_ui::ui::{ColorPanel, ColorPanelLayout, ColorPanelMode, ColorPanelShown, ColorPanelState, PairWell, Well};
use craft_theme::Srgba;
use craft_ui::contract::{Bind, BodyCx, PlainData, Tracked};
use craft_ui::docking::{DockConfig, DockPanels, PanelSpec, PanelSpecs};
use craft_ui::patterns::dock::DockArea;
use craft_ui::runtime::env::{Env, Scale};
use craft_ui::tabs::PanelTabLook;
use craft_ui::testing::pointer::moved;
use craft_ui::testing::{Fixture, trial};
use egui::{Pos2, Rect, Ui, Vec2, pos2};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

const PANEL: usize = 0;
const FILL: Srgba = Srgba::rgb(0.5, 0.8, 0.3);
const STROKE: Srgba = Srgba::rgb(0.0, 0.0, 0.0);
const RED: Srgba = Srgba::rgb(1.0, 0.0, 0.0);
/// The most recent colors the host keeps.
const KEPT: usize = 30;

/// The Color panel's dock spec, with how much taller than its content its flyout may be made.
#[derive(PlainData)]
struct Named(f32);

impl PanelSpecs<usize> for Named {
    fn spec(&self, _: &usize) -> PanelSpec {
        PanelSpec::new("Color").flyout_growth(self.0)
    }
}

/// The Color panel with the fill and stroke wells, the RGB sliders and the host's recent colors: each color picked goes
/// to the front of the list.
struct ColorBody {
    state: ColorPanelState,
    active: Well,
    recent: Rc<RefCell<Vec<Srgba>>>,
}

impl DockPanels<usize> for ColorBody {
    fn body(&mut self, _: &usize, ui: &mut Ui, _: &mut BodyCx<'_>) {
        let wells = [PairWell::new("Fill", FILL), PairWell::new("Stroke", STROKE)];
        let recent = self.recent.borrow().clone();
        let out = ColorPanel::new(Bind::bound(&mut self.state), [FILL, STROKE])
            .layout(ColorPanelLayout::FillStroke)
            .wells(wells, Bind::bound(&mut self.active))
            .shown(ColorPanelShown::Mode(ColorPanelMode::RgbSliders))
            .recent(&recent)
            .recent_room(KEPT)
            .show(ui);
        for picked in out.edits.iter().filter_map(|(_, event)| event.value()) {
            let mut recent = self.recent.borrow_mut();
            recent.retain(|kept| kept.to_rgba() != picked.color.to_rgba());
            recent.insert(0, picked.color);
            recent.truncate(KEPT);
        }
    }
}

/// A window with the Color panel in a column collapsed to icons, its flyout open.
struct OpenFlyout {
    fixture: Fixture,
    recent: Rc<RefCell<Vec<Srgba>>>,
    workspace: Rc<RefCell<Arc<Workspace<usize>>>>,
}

impl OpenFlyout {
    /// The flyout of a panel with the colors `recent`, at `scale`.
    fn new(recent: Vec<Srgba>, scale: f32) -> Self {
        Self::saved_as(recent, scale, |_| ())
    }

    /// [`OpenFlyout::new`] with the placement `save` gives the panel's group.
    fn saved_as(recent: Vec<Srgba>, scale: f32, save: impl FnOnce(&mut Group<usize>)) -> Self {
        let mut group = Group::new(vec![PANEL], 0);
        save(&mut group);
        let mut iconic = Column::new(vec![group]).with_width(300.0);
        iconic.iconic = true;
        let layout = Layout::new(Some(Node::dock(DockEdge::End, vec![iconic])), Vec::new());
        let (recent, workspace) = (Rc::new(RefCell::new(recent)), Rc::new(RefCell::new(Arc::new(Workspace::new(layout)))));
        let state = ColorPanelState { mode: ColorPanelMode::RgbSliders, ..Default::default() };
        let mut panels = ColorBody { state, active: Well::Primary, recent: Rc::clone(&recent) };
        let held = Rc::clone(&workspace);
        let mut specs = None;
        let mut fixture = Fixture::new(move |ui| {
            let specs = specs.get_or_insert_with(|| Tracked::new(Named(ColorPanel::growth(Env::of(ui).tokens.tokens()))));
            let mut workspace = held.borrow_mut();
            // Block tabs give the icons an active look of their own, which the flyout's group does not take.
            let config = DockConfig::default().flush_docks(true).tab_look(PanelTabLook::Block);
            DockArea::new("Dock", Bind::bound(&mut *workspace), specs, &mut panels, config).show(ui);
        });
        fixture.scale(Scale::new(scale)).room(Vec2::new(1600.0, 1400.0)).settle();
        let icon = fixture.by_label("Color").expect("the iconic column's icon").rect.center();
        fixture.click_at(icon).settle();
        OpenFlyout { fixture, recent, workspace }
    }

    fn named(&self, label: &str) -> Rect {
        self.fixture.by_label(label).unwrap_or_else(|| panic!("{label} shows")).rect
    }

    fn ramp(&self) -> Rect {
        self.named("Color Ramp")
    }

    /// The rect of the flyout's layer.
    fn rect(&self) -> Rect {
        let ctx = self.fixture.ctx();
        let layer = ctx.layer_id_at(self.ramp().center()).expect("the ramp's layer");
        ctx.memory(|memory| memory.area_rect(layer.id)).expect("the flyout's layer has a rect")
    }

    /// The rects of the chips, in the order of the host's list.
    fn chips(&self) -> Vec<Rect> {
        self.recent.borrow().iter().map(|color| self.named(&color.to_hex())).collect()
    }

    fn drag(&mut self, from: Pos2, by: Vec2) {
        self.fixture.drag_at(from, by).settle();
    }

    /// The group's saved flyout width and height.
    fn saved(&self) -> (Option<f32>, Option<f32>) {
        let workspace = self.workspace.borrow();
        let layout = workspace.layout();
        let group = layout.group(&layout.place(&PANEL).expect("the panel's place")).expect("the panel's group");
        (group.flyout_width, group.flyout_height)
    }
}

/// Each slider row is a held child of the panel's content-sized column and sweeps again at the column's width. The
/// flyout's measure keeps that run's transcript, and its show runs the column again from it: the column sweeps again
/// as the transcript did, and every frame at rest runs one pass.
#[trial]
fn the_color_panel_in_an_open_flyout_runs_one_pass_a_frame() {
    let mut open = OpenFlyout::new(vec![RED], 1.0);
    open.fixture.frame(vec![moved(Pos2::new(10.0, 790.0))]).settle();
    let passes: Vec<usize> = (0..10).map(|_| open.fixture.frame(Vec::new()).passes()).collect();
    assert_eq!(passes, vec![1; 10], "each frame at rest runs one pass");
}

/// Each click on the ramp puts its color first in the Recent Colors. The flyout keeps the size it opened with, and
/// every chip shows in it, side by side, where a click reaches it.
#[trial]
fn a_flyout_keeps_its_size_while_picked_colors_fill_the_recent_colors() {
    let mut open = OpenFlyout::new(Vec::new(), 1.0);
    let opened = open.rect();
    for pick in 0..12 {
        let ramp = open.ramp();
        open.fixture.click_at(pos2(ramp.left() + ramp.width() * (0.04 + 0.07 * pick as f32), ramp.center().y)).settle();
        assert_eq!(open.recent.borrow().len(), pick + 1, "the click on the ramp picks a new color");
        assert_eq!(open.rect(), opened, "the flyout after {} colors", pick + 1);
    }
    let chips = open.chips();
    assert!(chips.iter().all(|chip| opened.contains_rect(*chip)), "every chip in {opened:?}: {chips:?}");
    assert!(chips[0].right() <= chips[1].left() && chips[0].top() == chips[1].top(), "the chips lie in a row: {chips:?}");
    let last = *open.recent.borrow().last().expect("the color picked first");
    open.fixture.click_at(chips[11].center()).settle();
    assert_eq!(open.recent.borrow()[0].to_rgba(), last.to_rgba(), "a click on the last chip picks its color");
}

/// A full list wraps in the room kept for it: the flyout opens as tall as with an empty one.
#[trial]
fn a_full_list_of_recent_colors_fits_the_room_kept_for_it() {
    let colors: Vec<Srgba> = (0..KEPT).map(|at| Srgba::rgb(at as f32 / KEPT as f32, 0.3, 0.6)).collect();
    for scale in [1.0, 2.0] {
        let (empty, full) = (OpenFlyout::new(Vec::new(), scale), OpenFlyout::new(colors.clone(), scale));
        assert_eq!(full.rect(), empty.rect(), "x{scale}: the flyout of a full list and of an empty one");
        let chips = full.chips();
        assert!(chips.iter().all(|chip| full.rect().contains_rect(*chip)), "x{scale}: every chip shows in the flyout: {chips:?}");
    }
}

/// A drag of the flyout's side edge gives it a width and no height, so it stays as tall as its panel: the chips' rows
/// need more height in a narrower one.
#[trial]
fn a_side_drag_of_the_flyout_saves_no_height() {
    let mut open = OpenFlyout::new(vec![RED], 1.0);
    let before = open.rect();
    open.drag(before.left_center() + Vec2::new(0.5, 0.0), Vec2::new(70.0, 0.0));
    let narrow = open.rect();
    assert!((before.width() - narrow.width() - 70.0).abs() < 1.0, "the flyout takes the width: {before:?} then {narrow:?}");
    assert!(narrow.height() > before.height(), "the flyout follows its panel's height: {before:?} then {narrow:?}");
    let (width, height) = open.saved();
    assert!(width.is_some() && height.is_none(), "the width alone is saved: {width:?}, {height:?}");
}

/// A drag of the bottom edge gives the flyout the height it was dragged to, again and again.
#[trial]
fn a_bottom_drag_gives_the_flyout_the_height_asked_for() {
    let mut open = OpenFlyout::new(vec![RED], 1.0);
    let before = open.rect();
    for by in [40.0, 20.0, -60.0] {
        let shown = open.rect();
        open.drag(shown.center_bottom() - Vec2::new(0.0, 0.5), Vec2::new(0.0, by));
        assert!((open.rect().height() - shown.height() - by).abs() < 1.0, "by {by}: {shown:?} then {:?}", open.rect());
    }
    assert!((open.rect().height() - before.height()).abs() < 1.0, "back to the height it opened with: {before:?} then {:?}", open.rect());
}

/// The ramp grows with a flyout made taller up to its limit, the rows under it stay next to it, and the flyout stops
/// where the ramp does. A taller height saved before shows within the same limit.
#[trial]
fn a_flyout_made_taller_stops_at_the_ramps_limit() {
    let mut open = OpenFlyout::new(vec![RED], 1.0);
    let (opened, ramp) = (open.rect(), open.ramp());
    let under = open.chips()[0].top() - ramp.bottom();
    open.drag(opened.center_bottom() - Vec2::new(0.0, 0.5), Vec2::new(0.0, 900.0));
    let (tall, grown) = (open.rect(), open.ramp());
    assert!(grown.height() > ramp.height() * 2.0, "the ramp grows with the flyout: {ramp:?} then {grown:?}");
    let growth = |now: Rect, was: Rect| now.height() - was.height();
    assert!((growth(tall, opened) - growth(grown, ramp)).abs() < 1.0, "the flyout grows by what its ramp does: {opened:?} then {tall:?}");
    assert!(growth(tall, opened) < 900.0, "the flyout stops before the pointer: {tall:?}");
    let chip = open.chips()[0];
    assert!((chip.top() - grown.bottom() - under).abs() < 1.0, "the Recent Colors stay next to the ramp: {chip:?} under {grown:?}");

    // Taller than the window, so nothing but its limit leaves its top at its icon.
    let saved = OpenFlyout::saved_as(vec![RED], 1.0, |group| group.flyout_height = Some(2000.0));
    assert!((saved.rect().height() - tall.height()).abs() < 1.0, "a taller saved height: {:?} for {tall:?}", saved.rect());
    assert!((saved.rect().top() - opened.top()).abs() < 1.0, "its top stays at its icon: {:?} for {opened:?}", saved.rect());
}

/// A drag of the top edge past the limit stops where the flyout is at its limit, with its bottom edge in place.
#[trial]
fn a_top_drag_past_the_limit_keeps_the_flyouts_bottom() {
    let mut open = OpenFlyout::saved_as(vec![RED], 1.0, |group| group.flyout_offset = Some(800.0));
    let low = open.rect();
    open.drag(low.center_top() + Vec2::new(0.0, 0.5), Vec2::new(0.0, -700.0));
    let tall = open.rect();
    assert!((tall.bottom() - low.bottom()).abs() < 1.0, "the bottom edge stays: {low:?} then {tall:?}");
    assert!(tall.top() < low.top() && tall.height() < low.height() + 700.0, "the top edge stops at the limit: {low:?} then {tall:?}");
}
