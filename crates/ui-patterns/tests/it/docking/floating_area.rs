//! Floating windows of a `DockArea`: a drop over a window lands on it.

use super::Numbered;
use craft_behavior::Axis;
use craft_behavior::dock::{Action, Column, DockEdge, Floating, Group, Layout, Node, Permissions, SplitSize, Workspace};
use craft_theme::Size;
use craft_ui::contract::{Bind, BodyCx, Pad, Role, Show as _, ShowContainer as _, SizeLimits, Tracked};
use craft_ui::display::Text;
use craft_ui::docking::{
    DockConfig, DockGrid, DockPanels, DockSizes, GroupAt, GroupDrag, IconicSizes, PanelSpec, PanelSpecs, SourceKind, request_actions,
};
use craft_ui::layout_components::Stack;
use craft_ui::patterns::dock::DockArea;
use craft_ui::runtime::drag::{self, DropMark};
use craft_ui::runtime::env::{ThemeScope, with_env};
use craft_ui::style::{StyleCx, TokenAdjust};
use craft_ui::testing::internals::flyout_records;
use craft_ui::testing::pointer::{moved, press, release, secondary};
use craft_ui::testing::snapshot::layer_rects;
use craft_ui::testing::{Fixture, trial};
use egui::{Event, Modifiers, MouseWheelSource, MouseWheelUnit, Pos2, Rect, TouchPhase, Ui, UiBuilder, Vec2};
use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::rc::Rc;
use std::sync::Arc;

const DOCKED: usize = 1;
const WINDOW: usize = 2;
const SECOND: usize = 3;
/// A panel whose content is two lines of text.
const SHORT: usize = 4;
/// A panel whose content fills its body.
const FILL: usize = 5;
/// A panel whose floating window cannot be resized by its edges.
const FIXED: usize = 6;
/// Panels whose floating window is their content's size: a line wider than `WINDOW_AT`, and a short one.
const WIDE: usize = 7;
const NARROW: usize = 8;
/// Panels whose body fills its group without padding: one with a least height, one with a most height, and one whose
/// floating window is its content's size, lower than any group's least body.
const TALL: usize = 9;
const CAPPED: usize = 10;
const THIN: usize = 11;
/// Panels laid out in steps of 100 points: one in the dock's group, and one the host shows in its own view.
const STEPPED: usize = 12;
const HOSTED: usize = 13;
/// A panel with a higher most height than `CAPPED`.
const ROOMY: usize = 14;
const TALL_LEAST: f32 = 100.0;
const CAPPED_MOST: f32 = 120.0;
const ROOMY_MOST: f32 = 240.0;
const THIN_CONTENT: Vec2 = Vec2::new(200.0, 1.0);
const WIDE_LINE: &str = "A row of controls laid out once, wider than its rect";
const NARROW_LINE: &str = "One";
/// Inside the fixture's room, so the area's bounds clamp neither the window nor the moves and resizes made of it.
const WINDOW_AT: Rect = Rect { min: Pos2::new(130.0, 90.0), max: Pos2::new(330.0, 210.0) };
const SLACK: f32 = 1.5;

fn title(panel: usize) -> String {
    format!("Panel {panel}")
}

#[derive(craft_ui::contract::PlainData)]
struct FloatingSpecs;

impl PanelSpecs<usize> for FloatingSpecs {
    fn spec(&self, panel: &usize) -> PanelSpec {
        let spec = Numbered.spec(panel);
        match *panel {
            FIXED => spec.allow_float_resize(false),
            WIDE | NARROW => spec.float_fits_content(),
            TALL => spec.limits(SizeLimits::at_least(Vec2::new(0.0, TALL_LEAST))).body_pad(Pad::None),
            CAPPED => spec.limits(SizeLimits::at_most(Vec2::new(SizeLimits::BOUND, CAPPED_MOST))).body_pad(Pad::None),
            ROOMY => spec.limits(SizeLimits::at_most(Vec2::new(SizeLimits::BOUND, ROOMY_MOST))).body_pad(Pad::None),
            THIN => spec.float_fits_content().body_pad(Pad::None),
            STEPPED | HOSTED => spec.grid(DockGrid::new(100.0, 100.0, 4)).body_pad(Pad::None),
            _ => spec,
        }
    }
}

#[derive(Default)]
struct Panels {
    /// Where each panel's body showed last.
    bodies: Rc<RefCell<BTreeMap<usize, Rect>>>,
}

impl DockPanels<usize> for Panels {
    fn group_view(&mut self, panels: &[usize], _: usize, ui: &mut Ui, at: GroupAt, _: &mut BodyCx<'_>) -> Option<f32> {
        if panels != [HOSTED] {
            return None;
        }
        Some(match at {
            GroupAt::Measure(_) => 100.0,
            GroupAt::Show(rect) => {
                if !ui.is_sizing_pass() {
                    self.bodies.borrow_mut().insert(HOSTED, rect);
                }
                rect.height()
            }
        })
    }

    fn body(&mut self, panel: &usize, ui: &mut Ui, _: &mut BodyCx<'_>) {
        if !ui.is_sizing_pass() {
            self.bodies.borrow_mut().insert(*panel, ui.max_rect());
        }
        match *panel {
            SHORT => {
                Text::new("One").show(ui);
                Text::new("Two").show(ui);
            }
            FILL => {
                Stack::new().fill().show(ui, |ui, _| {
                    Text::new("Fills").show(ui);
                });
            }
            WIDE => {
                Text::new(WIDE_LINE).show(ui);
            }
            NARROW => {
                Text::new(NARROW_LINE).show(ui);
            }
            THIN => {
                ui.allocate_space(THIN_CONTENT);
            }
            _ => {}
        }
    }
}

/// A dock area over a bound workspace; the area applies its actions. A second area over its own workspace shows
/// while `second` is set.
struct Bed {
    fixture: Fixture,
    workspace: Rc<RefCell<Arc<Workspace<usize>>>>,
    actions: Rc<RefCell<Vec<Action<usize>>>>,
    second: Rc<Cell<bool>>,
    /// The tallest a floated panel opens (`FloatSpace::default_size`), as the area reported it.
    float_height: Rc<Cell<f32>>,
    /// The height above a floating window's body (`FloatSpace::chrome`), as the area reported it.
    chrome: Rc<Cell<f32>>,
    /// The panel whose window the next pass asks to continue the held press, with its grab point.
    hand_over: Rc<Cell<Option<(usize, Vec2)>>>,
    /// Where an egui area above the dock shows, whose plain egui drag floats `WINDOW` at `WINDOW_AT` and hands the press
    /// to its window with the grab point `HOST_GRAB`, as an app's own popup does when its title is dragged out.
    popup: Rc<Cell<Option<Rect>>>,
    /// Where each panel's body showed last ([`Panels::bodies`]).
    bodies: Rc<RefCell<BTreeMap<usize, Rect>>>,
}

impl Bed {
    /// The rect of the floating window whose title row is at the top left of `at`.
    fn window(&self, at: Pos2) -> Rect {
        let title = at + Vec2::new(40.0, 12.0);
        let layers = layer_rects(self.fixture.ctx());
        let over = layers.iter().filter(|rect| rect.contains(title)).min_by(|a, b| a.area().total_cmp(&b.area()));
        *over.unwrap_or_else(|| panic!("a window's layer holds its title row at {title}: {layers:?}"))
    }

    /// Drags the bottom edge of the floating window at `at` by `by` points.
    fn drag_bottom(&mut self, at: Pos2, by: f32) {
        let window = self.window(at);
        let (from, by) = (Pos2::new(window.center().x, window.bottom() - 1.0), Vec2::new(0.0, by));
        press_and_move(&mut self.fixture, from, by);
        self.fixture.frame(vec![release(from + by)]).settle();
    }

    /// Where the body of `panel` showed last.
    fn body(&self, panel: usize) -> Rect {
        self.bodies.borrow().get(&panel).copied().expect("the panel's body shows")
    }
}

/// The grab point inside the window a host's own drag hands its press to.
const HOST_GRAB: Vec2 = Vec2::new(40.0, 12.0);

fn bed(layout: Layout<usize>) -> Bed {
    bed_with(layout, DockConfig::default())
}

fn bed_with(layout: Layout<usize>, config: DockConfig) -> Bed {
    let workspace = Rc::new(RefCell::new(Arc::new(Workspace::new(layout))));
    let actions: Rc<RefCell<Vec<Action<usize>>>> = Rc::default();
    let second = Rc::new(Cell::new(false));
    let float_height = Rc::new(Cell::new(0.0));
    let chrome = Rc::new(Cell::new(0.0));
    let (held, seen_actions, shows_second, seen_height) = (Rc::clone(&workspace), Rc::clone(&actions), Rc::clone(&second), Rc::clone(&float_height));
    let seen_chrome = Rc::clone(&chrome);
    let hand_over: Rc<Cell<Option<(usize, Vec2)>>> = Rc::default();
    let asked = Rc::clone(&hand_over);
    let popup: Rc<Cell<Option<Rect>>> = Rc::default();
    let (shown_popup, hands_over) = (Rc::clone(&popup), Rc::clone(&hand_over));
    let mut other = Arc::new(Workspace::new(Layout::new(Some(Node::tabs(vec![SECOND], 0)), Vec::new())));
    let specs = Tracked::new(FloatingSpecs);
    let bodies: Rc<RefCell<BTreeMap<usize, Rect>>> = Rc::default();
    let seen_bodies = Rc::clone(&bodies);
    let mut fixture = Fixture::new(move |ui| {
        let mut workspace = held.borrow().clone();
        let mut panels = Panels { bodies: Rc::clone(&seen_bodies) };
        let mut area = DockArea::new("Floating dock", Bind::bound(&mut workspace), &specs, &mut panels, config.clone());
        if let Some((panel, grab)) = asked.take() {
            area = area.continue_move((panel, grab));
        }
        let out = area.show(ui);
        *held.borrow_mut() = workspace;
        seen_actions.borrow_mut().extend(out.actions);
        if let Some(space) = out.float_space {
            seen_height.set(space.default_size.y);
            seen_chrome.set(space.chrome);
        }
        if shows_second.get() {
            DockArea::new("Second dock", Bind::bound(&mut other), &specs, &mut panels, DockConfig::default()).show(ui);
        }
        if let Some(rect) = shown_popup.get() {
            egui::Area::new(egui::Id::unique("host popup")).order(egui::Order::Foreground).fixed_pos(rect.min).show(ui.ctx(), |ui| {
                let (_, drag) = ui.allocate_exact_size(rect.size(), egui::Sense::drag());
                if drag.drag_started() {
                    shown_popup.set(None);
                    let mut floated = held.borrow().layout().clone();
                    floated.floating.push(Floating::single(100, vec![WINDOW], 0, WINDOW_AT));
                    *held.borrow_mut() = Arc::new(Workspace::new(floated));
                    hands_over.set(Some((WINDOW, HOST_GRAB)));
                }
            });
        }
    });
    fixture.settle();
    Bed { fixture, workspace, actions, second, float_height, chrome, hand_over, popup, bodies }
}

/// A point on the floating window's title row, on its band: clear of the actions and the double arrow at its end.
fn window_title() -> Pos2 {
    Pos2::new(WINDOW_AT.min.x + 40.0, WINDOW_AT.min.y + 12.0)
}

fn dragging(bed: &Bed) -> bool {
    drag::active::<GroupDrag<usize>>(bed.fixture.ctx()).is_some()
}

fn with_window(root: Option<Node<usize>>) -> Layout<usize> {
    Layout::new(root, vec![Floating::single(100, vec![WINDOW], 0, WINDOW_AT)])
}

fn press_and_move(fixture: &mut Fixture, from: Pos2, by: Vec2) {
    fixture.frame(vec![moved(from)]);
    fixture.frame(vec![press(from)]);
    for step in 1..=4 {
        fixture.frame(vec![moved(from + by * (step as f32 / 4.0))]);
    }
}

#[trial]
fn a_fixed_floating_window_ignores_edge_drags_and_still_moves_by_its_title() {
    let window = Floating::single(100, vec![FIXED], 0, WINDOW_AT);
    let layout = Layout::new(Some(Node::tabs(vec![DOCKED], 0)), vec![window]);
    let mut bed = bed_with(layout, DockConfig::default().title_bar_docks(false));
    let right = Pos2::new(WINDOW_AT.right() - 1.0, WINDOW_AT.center().y);
    let bottom = Pos2::new(WINDOW_AT.center().x, WINDOW_AT.bottom() - 1.0);
    for (from, by) in [(right, Vec2::new(40.0, 0.0)), (bottom, Vec2::new(0.0, 40.0))] {
        press_and_move(&mut bed.fixture, from, by);
        bed.fixture.frame(vec![release(from + by)]).settle();
        assert_eq!(bed.workspace.borrow().layout().floating[0].rect, WINDOW_AT, "edge drag at {from:?} moves and resizes nothing");
    }

    let by = Vec2::new(-35.0, 20.0);
    let from = window_title();
    press_and_move(&mut bed.fixture, from, by);
    assert!(dragging(&bed));
    bed.fixture.frame(vec![release(from + by)]).settle();
    let rect = bed.workspace.borrow().layout().floating.first().expect("the window stays floating").rect;
    assert_ne!(rect.min, WINDOW_AT.min, "title drag moves the fixed window");
    assert_eq!(rect.size(), WINDOW_AT.size(), "title drag keeps the fixed window's size");
}

/// Where the windows of the least-height trials are, with a height lower than any window shows at.
const LOW_AT: Rect = Rect { min: Pos2::new(20.0, 20.0), max: Pos2::new(320.0, 30.0) };

/// A group of `panels` that shows the first one, changed by `change`.
fn group_with(panels: &[usize], change: fn(&mut Group<usize>)) -> Group<usize> {
    let mut group = Group::new(panels.to_vec(), 0);
    change(&mut group);
    group
}

/// The least height of a floating window holds every group of its column: each open group's strip, if it shows one,
/// over the tallest minimum of its tabs, and each minimized group's strip. A window with a lower rect opens at that
/// height, and a drag of its bottom edge stops there. The panel's least body is whole then, as wide as in a taller
/// window, so no scroll bar stands beside it.
#[trial]
fn a_floating_window_at_its_least_height_shows_the_whole_least_body_of_its_panel() {
    type LeastOf = fn(&DockSizes) -> f32;
    let cases: [(&str, Vec<Group<usize>>, LeastOf); 5] = [
        ("one panel", vec![group_with(&[TALL], |_| {})], |sizes| sizes.open_strip() + TALL_LEAST),
        ("beside a tab behind it", vec![group_with(&[TALL, WINDOW], |_| {})], |sizes| sizes.open_strip() + TALL_LEAST),
        ("hidden tabs", vec![group_with(&[TALL], |group| group.tabs_hidden = true)], |_| TALL_LEAST),
        ("under a minimized group", vec![group_with(&[WINDOW], |group| group.minimized = true), group_with(&[TALL], |_| {})], |sizes| {
            sizes.strip + sizes.open_strip() + TALL_LEAST
        }),
        ("under an open group", vec![group_with(&[WINDOW], |_| {}), group_with(&[TALL], |_| {})], |sizes| {
            2.0 * sizes.open_strip() + sizes.least + TALL_LEAST
        }),
    ];
    for (name, groups, least_of) in cases {
        let mut bed = bed(Layout::new(None, vec![Floating::new(100, Column::new(groups), LOW_AT)]));
        bed.fixture.window(Vec2::new(900.0, 800.0)).settle();
        let least = bed.chrome.get() + least_of(&DockSizes::of(bed.fixture.ctx()));
        let opened = bed.window(LOW_AT.min);
        assert!((opened.height() - least).abs() <= SLACK, "{name}: a lower rect opens at the least height {least}: {opened:?}");
        bed.drag_bottom(LOW_AT.min, 200.0);
        let (tall, wide) = (bed.window(LOW_AT.min), bed.body(TALL).width());
        assert!((tall.height() - least - 200.0).abs() <= SLACK, "{name}: the window grows: {tall:?}");
        bed.drag_bottom(LOW_AT.min, -180.0);
        let above = bed.window(LOW_AT.min);
        assert!((above.height() - least - 20.0).abs() <= SLACK, "{name}: a drag that ends above the least height counts: {above:?}");
        bed.drag_bottom(LOW_AT.min, -2000.0);
        let (small, body) = (bed.window(LOW_AT.min), bed.body(TALL));
        assert!((small.height() - least).abs() <= SLACK, "{name}: a drag stops at the least height {least}: {small:?}");
        assert!((body.height() - TALL_LEAST).abs() <= SLACK, "{name}: the panel keeps its least body: {body:?}");
        assert!(small.expand(SLACK).contains_rect(body), "{name}: the whole body shows: {body:?} in {small:?}");
        assert!((body.width() - wide).abs() <= SLACK, "{name}: nothing scrolls: {body:?}, {wide} wide when tall");
    }
}

/// A tab behind the shown one counts in the least height of its window, so a click on it needs no taller window.
#[trial]
fn a_tab_behind_the_shown_one_counts_in_the_least_height_of_its_window() {
    let bed = bed(Layout::new(None, vec![Floating::single(100, vec![WINDOW, TALL], 0, LOW_AT)]));
    let least = bed.chrome.get() + DockSizes::of(bed.fixture.ctx()).open_strip() + TALL_LEAST;
    let window = bed.window(LOW_AT.min);
    assert!((window.height() - least).abs() <= SLACK, "the window holds the tall tab, {least}: {window:?}");
}

/// The height the user gave a group by the divider under it does not keep its window tall: the window shrinks to the
/// minimums of its panels.
#[trial]
fn a_height_the_user_gave_a_group_does_not_count_in_the_least_height_of_its_window() {
    let groups = vec![group_with(&[WINDOW], |group| group.height = Some(300.0)), group_with(&[TALL], |_| {})];
    let tall = LOW_AT.with_max_y(LOW_AT.min.y + 600.0);
    let mut bed = bed(Layout::new(None, vec![Floating::new(100, Column::new(groups), tall)]));
    bed.fixture.window(Vec2::new(900.0, 800.0)).settle();
    bed.drag_bottom(LOW_AT.min, -2000.0);
    let sizes = DockSizes::of(bed.fixture.ctx());
    let least = bed.chrome.get() + 2.0 * sizes.open_strip() + sizes.least + TALL_LEAST;
    let small = bed.window(LOW_AT.min);
    assert!((small.height() - least).abs() <= SLACK, "the window shrinks to the minimums, {least}: {small:?}");
}

/// A window whose groups need more height than the float area has is as tall as the area and stays inside it. In an area
/// lower than the window's title row, the window is that row.
#[trial]
fn a_window_of_more_groups_than_its_area_holds_is_as_tall_as_the_area() {
    for height in [300.0, 10.0] {
        let area = Rect::from_min_size(Pos2::ZERO, Vec2::new(900.0, height));
        let groups = (20..30).map(|panel| group_with(&[panel], |_| {})).collect();
        let mut bed = bed(Layout::new(None, vec![Floating::new(100, Column::new(groups), LOW_AT.translate(-LOW_AT.min.to_vec2()))]));
        bed.fixture.window(area.size()).settle();
        let (sizes, row) = (DockSizes::of(bed.fixture.ctx()), bed.chrome.get());
        assert!(10.0 * (sizes.open_strip() + sizes.least) > area.height(), "the groups need more than the area has");
        let window = bed.window(Pos2::ZERO);
        assert!((window.height() - height.max(row)).abs() <= SLACK, "the window takes the area's height, {height}, over its title row: {window:?}");
        assert!(height < row || area.expand(SLACK).contains_rect(window), "the window stays inside: {window:?} in {area:?}");
    }
}

/// A window whose rect is lower than its least height opens whole inside its area, also where the rect is at the area's
/// foot.
#[trial]
fn a_low_window_at_the_foot_of_its_area_opens_whole_inside_it() {
    let area = Rect::from_min_size(Pos2::ZERO, Vec2::new(400.0, 300.0));
    let foot = Rect::from_min_max(Pos2::new(20.0, 280.0), Pos2::new(320.0, 295.0));
    let bed = bed(Layout::new(None, vec![Floating::single(100, vec![TALL], 0, foot)]));
    let least = bed.chrome.get() + DockSizes::of(bed.fixture.ctx()).open_strip() + TALL_LEAST;
    let window = bed.window(Pos2::new(foot.left(), area.bottom() - least));
    assert!((window.height() - least).abs() <= SLACK, "the window opens at its least height {least}: {window:?}");
    assert!(area.expand(SLACK).contains_rect(window), "the window stays inside: {window:?} in {area:?}");
}

/// The most height of a floating window holds every group of its column as its least height does: a drag of its bottom
/// edge stops where the panel with a most height shows all of it, also under a minimized group whose panel has none. An
/// open group whose panel has no most height takes the window's away, and takes the room the other group leaves at its
/// own most height.
#[trial]
fn a_floating_window_at_its_most_height_shows_the_whole_most_body_of_its_panel() {
    type MostOf = fn(&DockSizes) -> Option<f32>;
    let cases: [(&str, Vec<Group<usize>>, MostOf); 4] = [
        ("one panel", vec![group_with(&[CAPPED], |_| {})], |sizes| Some(sizes.open_strip() + CAPPED_MOST)),
        ("under a minimized group", vec![group_with(&[WINDOW], |group| group.minimized = true), group_with(&[CAPPED], |_| {})], |sizes| {
            Some(sizes.strip + sizes.open_strip() + CAPPED_MOST)
        }),
        ("over a group with a higher one", vec![group_with(&[CAPPED], |_| {}), group_with(&[ROOMY], |_| {})], |sizes| {
            Some(2.0 * sizes.open_strip() + CAPPED_MOST + ROOMY_MOST)
        }),
        ("over an open group without a most height", vec![group_with(&[CAPPED], |_| {}), group_with(&[WINDOW], |_| {})], |_| None),
    ];
    for (name, groups, most_of) in cases {
        let mut bed = bed(Layout::new(None, vec![Floating::new(100, Column::new(groups), LOW_AT)]));
        bed.fixture.window(Vec2::new(900.0, 800.0)).settle();
        let most = most_of(&DockSizes::of(bed.fixture.ctx())).map(|most| bed.chrome.get() + most);
        let grown = bed.window(LOW_AT.min).height() + 500.0;
        bed.drag_bottom(LOW_AT.min, 500.0);
        let (window, body, height) = (bed.window(LOW_AT.min), bed.body(CAPPED), most.unwrap_or(grown));
        assert!((window.height() - height).abs() <= SLACK, "{name}: the window grows to {height}: {window:?}");
        assert!((body.height() - CAPPED_MOST).abs() <= SLACK, "{name}: the body has its most height: {body:?} in {window:?}");
        assert!(window.expand(SLACK).contains_rect(body), "{name}: the whole body shows: {body:?} in {window:?}");
    }
}

/// A window whose title row names its one panel is that row alone while its group is minimized, as it shows no tab strip,
/// and is as tall as before once the group is restored: a window of the user's size, and one whose column has steps.
#[trial]
fn a_window_that_names_its_panel_is_its_title_row_while_minimized() {
    let column = |panel: usize| Column::new(vec![Group::new(vec![panel], 0)]);
    for (panel, column) in [(TALL, column(TALL)), (STEPPED, column(STEPPED).with_steps(2)), (HOSTED, column(HOSTED).with_steps(2))] {
        let layout = Layout::new(None, vec![Floating::new(100, column, WINDOW_AT)]);
        let mut bed = bed_with(layout, DockConfig::default().titled_headers(true));
        let open = bed.window(WINDOW_AT.min);
        let row =
            if panel == HOSTED { DockSizes::of(bed.fixture.ctx()).titled(true).window_chrome(true) } else { bed.body(panel).top() - WINDOW_AT.top() };
        for minimized in [true, false] {
            Arc::make_mut(&mut bed.workspace.borrow_mut())
                .apply(Action::set_minimized(panel, minimized), false, |_| Permissions::ALL)
                .expect("the group takes the state");
            bed.fixture.settle();
            let (case, height) = (format!("panel {panel}, minimized {minimized}"), if minimized { row } else { open.height() });
            let shown = bed.window(WINDOW_AT.min);
            assert!((shown.height() - height).abs() <= SLACK, "{case}: the window is {height} tall: {shown:?}");
            assert!((shown.min - open.min).length() <= SLACK, "{case}: the window stays in place: {open:?}, {shown:?}");
            assert!((shown.width() - open.width()).abs() <= SLACK, "{case}: the window is as wide as before: {open:?}, {shown:?}");
        }
    }
}

/// A minimized window is as tall at any number of steps, so a drag of its bottom edge leaves its column's steps alone.
#[trial]
fn a_bottom_edge_drag_keeps_the_steps_of_a_minimized_window() {
    for titled in [false, true] {
        let column = Column::new(vec![group_with(&[STEPPED], |group| group.minimized = true)]).with_steps(2);
        let layout = Layout::new(None, vec![Floating::new(100, column, WINDOW_AT)]);
        let mut bed = bed_with(layout, DockConfig::default().titled_headers(titled));
        bed.drag_bottom(WINDOW_AT.min, 150.0);
        assert_eq!(bed.workspace.borrow().layout().floating[0].column.steps, Some(2), "titled headers {titled}");
    }
}

/// A window whose title row names its one panel (`DockConfig::titled_headers`) shows no tab strip, and its height counts
/// none: the panel's least body fills the window from the title row to its foot, in a window of the user's size and in
/// one that fits its content.
#[trial]
fn a_window_that_names_its_panel_counts_no_strip_in_its_height() {
    for panel in [TALL, THIN] {
        let config = DockConfig::default().titled_headers(true);
        let bed = bed_with(Layout::new(None, vec![Floating::single(100, vec![panel], 0, LOW_AT)]), config);
        let least = if panel == TALL { TALL_LEAST } else { DockSizes::of(bed.fixture.ctx()).least };
        let (window, body) = (bed.window(LOW_AT.min), bed.body(panel));
        assert!((body.height() - least).abs() <= SLACK, "panel {panel}: the body is {least} tall: {body:?}");
        assert!((window.bottom() - body.bottom()).abs() <= SLACK, "panel {panel}: the body ends at the window's foot: {body:?} in {window:?}");
        assert!((window.width() - body.width()).abs() <= SLACK, "panel {panel}: nothing scrolls: {body:?} in {window:?}");
    }
}

/// A window whose panel fits its content (`PanelSpec::float_fits_content`) takes its body's size in both dimensions
/// whatever its rect says, stays inside the float area, and its edges do not resize it (q241: a plugin editor).
#[trial]
fn a_window_that_fits_its_content_takes_its_size_inside_the_area_and_does_not_resize() {
    let room = Rect::from_min_size(Pos2::ZERO, Vec2::new(400.0, 300.0));
    let tall = Rect::from_min_size(Pos2::new(20.0, 20.0), Vec2::new(300.0, 260.0));
    let window_of = |bed: &Bed, line: &str| {
        let text = bed.fixture.by_label(line).expect("the window's content shows").rect;
        let layers = layer_rects(bed.fixture.ctx()).into_iter().filter(|rect| rect.contains_rect(text));
        (layers.min_by(|a, b| a.area().total_cmp(&b.area())).expect("a layer holds the content"), text)
    };

    let mut short = bed(Layout::new(None, vec![Floating::single(100, vec![NARROW], 0, tall)]));
    let (narrow, _) = window_of(&short, NARROW_LINE);
    assert!(narrow.width() < tall.width() && narrow.height() < tall.height(), "a short body shrinks the window: {narrow:?} in {tall:?}");
    assert!((narrow.min - tall.min).length() <= SLACK, "the window keeps its place: {narrow:?}");
    let side = Pos2::new(narrow.right() - 1.0, narrow.center().y);
    let by = Vec2::new(60.0, 30.0);
    press_and_move(&mut short.fixture, side, by);
    short.fixture.frame(vec![release(side + by)]).settle();
    let (dragged, _) = window_of(&short, NARROW_LINE);
    assert!((dragged.size() - narrow.size()).length() <= SLACK, "an edge drag does not resize it: {narrow:?}, then {dragged:?}");

    // At `WINDOW_AT`, the wide window would cross the area's right edge.
    let long = bed(Layout::new(None, vec![Floating::single(100, vec![WIDE], 0, WINDOW_AT)]));
    let (wide, text) = window_of(&long, WIDE_LINE);
    assert!(text.width() > WINDOW_AT.width() + SLACK, "the line does not wrap to the window's rect: {text:?}");
    assert!(wide.width() > WINDOW_AT.width() + SLACK, "a wide body widens the window past its rect: {wide:?}, {WINDOW_AT:?}");
    assert!(room.expand(SLACK).contains_rect(wide), "the window stays inside the area: {wide:?}");

    // A rect with no size gives only the place.
    let placed = bed(Layout::new(None, vec![Floating::single(100, vec![NARROW], 0, Rect::from_min_size(tall.min, Vec2::ZERO))]));
    let (at_place, _) = window_of(&placed, NARROW_LINE);
    assert!((at_place.size() - narrow.size()).length() <= SLACK, "a sizeless rect shows at the body's size: {at_place:?}, {narrow:?}");
    assert!((at_place.min - tall.min).length() <= SLACK, "and at its place: {at_place:?}");
}

/// The divider between two groups of a window that fits its content goes up and back down in one drag: the last group
/// takes the height the group above gives up, so the window keeps its height and the divider has room to go back.
#[trial]
fn a_divider_in_a_window_that_fits_its_content_goes_back_down() {
    let mut groups = vec![Group::new(vec![NARROW], 0), Group::new(vec![WIDE], 0)];
    groups[0].height = Some(300.0);
    let at = Rect::from_min_size(Pos2::new(20.0, 20.0), Vec2::ZERO);
    let mut bed = bed(Layout::new(None, vec![Floating::new(100, Column::new(groups), at)]));
    bed.fixture.window(Vec2::new(900.0, 800.0)).settle();
    let workspace = Rc::clone(&bed.workspace);
    let above = || workspace.borrow().layout().floating[0].column.groups[0].height.expect("the group above has a height");
    let dividers = bed.fixture.by_role(Role::SPLITTER);
    let grip = dividers.iter().find(|divider| divider.rect.width() > divider.rect.height()).expect("the divider between the groups").center();
    let up = Vec2::new(0.0, -100.0);
    press_and_move(&mut bed.fixture, grip, up);
    bed.fixture.idle(4);
    assert!((above() - 200.0).abs() < SLACK, "the divider goes up: {}", above());
    bed.fixture.frame(vec![moved(grip)]).idle(4);
    assert!((above() - 300.0).abs() < SLACK, "and back down: {}", above());
    bed.fixture.frame(vec![release(grip)]).settle();
}

/// A window that fits its content in an area too low for it scrolls its groups. Its divider goes up in one drag and back
/// down in the next: the height the last group took is saved, so the window does not shrink at the release.
#[trial]
fn a_divider_in_a_window_that_scrolls_goes_back_down_in_the_next_drag() {
    let mut groups = vec![Group::new(vec![NARROW], 0), Group::new(vec![WIDE], 0)];
    groups[0].height = Some(500.0);
    let at = Rect::from_min_size(Pos2::new(20.0, 20.0), Vec2::ZERO);
    let mut bed = bed(Layout::new(None, vec![Floating::new(100, Column::new(groups), at)]));
    bed.fixture.window(Vec2::new(900.0, 560.0)).settle();
    let workspace = Rc::clone(&bed.workspace);
    let height = |group: usize| workspace.borrow().layout().floating[0].column.groups[group].height;
    let grip = |bed: &Bed| {
        let dividers = bed.fixture.by_role(Role::SPLITTER);
        dividers.iter().find(|divider| divider.rect.width() > divider.rect.height()).expect("the divider between the groups").center()
    };
    let (from, up) = (grip(&bed), Vec2::new(0.0, -200.0));
    press_and_move(&mut bed.fixture, from, up);
    bed.fixture.idle(2).frame(vec![release(from + up)]).settle();
    assert!((height(0).unwrap_or(0.0) - 300.0).abs() < SLACK, "the divider goes up: {:?}", height(0));
    assert!(height(1).is_some_and(|last| last > 200.0), "the last group keeps the height it took: {:?}", height(1));
    let (from, down) = (grip(&bed), Vec2::new(0.0, 100.0));
    press_and_move(&mut bed.fixture, from, down);
    bed.fixture.idle(2).frame(vec![release(from + down)]).settle();
    assert!((height(0).unwrap_or(0.0) - 400.0).abs() < SLACK, "and back down: {:?}", height(0));
}

/// An area too low for a window that fits its content shows the last group shorter than its saved height. Where the
/// groups still fit without a scroll, a divider drag changes the saved height by what it moves, so the window keeps the
/// height it takes once the area has room.
#[trial]
fn a_drag_in_a_window_its_area_makes_shorter_keeps_the_windows_height() {
    let mut groups = vec![Group::new(vec![NARROW], 0), Group::new(vec![WIDE], 0)];
    (groups[0].height, groups[1].height) = (Some(300.0), Some(500.0));
    let at = Rect::from_min_size(Pos2::new(20.0, 20.0), Vec2::ZERO);
    let mut bed = bed(Layout::new(None, vec![Floating::new(100, Column::new(groups), at)]));
    bed.fixture.window(Vec2::new(900.0, 560.0)).settle();
    let dividers = bed.fixture.by_role(Role::SPLITTER);
    let grip = dividers.iter().find(|divider| divider.rect.width() > divider.rect.height()).expect("the divider between the groups").center();
    let up = Vec2::new(0.0, -100.0);
    press_and_move(&mut bed.fixture, grip, up);
    bed.fixture.idle(2).frame(vec![release(grip + up)]).settle();
    let workspace = bed.workspace.borrow();
    let groups = &workspace.layout().floating[0].column.groups;
    let heights = [groups[0].height, groups[1].height].map(|height| height.expect("each group has a height"));
    assert!((heights[0] - 200.0).abs() < SLACK, "the divider goes up: {heights:?}");
    assert!((heights[0] + heights[1] - 800.0).abs() < SLACK, "the window keeps its height: {heights:?}");
}

/// A window the user sizes is not sized to its groups: a divider drag saves the height its last group shows, not one
/// that adds to a height saved when the window was taller.
#[trial]
fn a_drag_in_a_window_the_user_sizes_saves_the_height_its_last_group_shows() {
    let mut groups = vec![Group::new(vec![DOCKED], 0), Group::new(vec![WINDOW], 0)];
    (groups[0].height, groups[1].height) = (Some(200.0), Some(900.0));
    let at = Rect::from_min_size(Pos2::new(20.0, 20.0), Vec2::new(300.0, 500.0));
    let mut bed = bed(Layout::new(None, vec![Floating::new(100, Column::new(groups), at)]));
    bed.fixture.window(Vec2::new(900.0, 800.0)).settle();
    // The window's own edges are splitters too.
    let inside = at.shrink(40.0);
    let dividers = bed.fixture.by_role(Role::SPLITTER);
    let grip = dividers.iter().map(|divider| divider.center()).find(|grip| inside.contains(*grip)).expect("the divider between the groups");
    let up = Vec2::new(0.0, -50.0);
    press_and_move(&mut bed.fixture, grip, up);
    bed.fixture.idle(2).frame(vec![release(grip + up)]).settle();
    let workspace = bed.workspace.borrow();
    let groups = &workspace.layout().floating[0].column.groups;
    let heights = [groups[0].height, groups[1].height].map(|height| height.expect("each group has a height"));
    assert!((heights[0] - 150.0).abs() < SLACK, "the divider goes up: {heights:?}");
    assert!(heights[0] + heights[1] <= at.height() + SLACK, "the groups' heights are inside the window: {heights:?}");
}

/// A divider that goes down and back up in one drag leaves a scrolling window as it was: the room the drag added under
/// the groups is not saved for the last one, so the window is no taller once the area has room for it. A last group with
/// a saved height above its minimum gives that height on the way down and takes it back on the way up.
#[trial]
fn a_drag_down_and_back_in_a_window_that_scrolls_adds_no_height() {
    let down = Vec2::new(0.0, 200.0);
    for (last, grows) in [(None, down.y), (Some(400.0), 0.0)] {
        let mut groups = vec![Group::new(vec![NARROW], 0), Group::new(vec![WIDE], 0)];
        (groups[0].height, groups[1].height) = (Some(500.0), last);
        let at = Rect::from_min_size(Pos2::new(20.0, 20.0), Vec2::ZERO);
        let mut bed = bed(Layout::new(None, vec![Floating::new(100, Column::new(groups), at)]));
        let specs = |panel: &usize| FloatingSpecs.spec(panel);
        let workspace = Rc::clone(&bed.workspace);
        let first = || workspace.borrow().layout().floating[0].column.groups[0].height.expect("the first group has a height");
        let sizes = craft_ui::docking::DockSizes::of(bed.fixture.ctx());
        let window = || craft_ui::docking::stacked_saved_height(&workspace.borrow().layout().floating[0].column, &specs, &sizes);
        let before = window();
        bed.fixture.window(Vec2::new(900.0, 560.0)).settle();
        let dividers = bed.fixture.by_role(Role::SPLITTER);
        let grip = dividers.iter().find(|divider| divider.rect.width() > divider.rect.height()).expect("the divider between the groups").center();
        press_and_move(&mut bed.fixture, grip, down);
        bed.fixture.idle(2);
        assert!((first() - 700.0).abs() < SLACK, "{last:?}: the divider goes down: {}", first());
        assert!((window() - before - grows).abs() < SLACK, "{last:?}: the last group gives what it has: {} for {before}", window());
        bed.fixture.frame(vec![moved(grip)]).idle(2).frame(vec![release(grip)]).settle();
        assert!((first() - 500.0).abs() < SLACK, "{last:?}: and back up: {}", first());
        assert!((window() - before).abs() < SLACK, "{last:?}: the window keeps its height: {} for {before}", window());
    }
}

/// A window that fits its content keeps its place but shows whole inside the float area: one opened at a corner the
/// area no longer reaches (a place remembered from a larger window), and one the area shrinks past (q246, journey 18).
#[trial]
fn a_window_that_fits_its_content_shows_whole_inside_a_smaller_area() {
    let whole = |bed: &Bed| {
        let text = bed.fixture.by_label(NARROW_LINE).expect("the window's content shows").rect;
        let layers = layer_rects(bed.fixture.ctx()).into_iter().filter(|rect| rect.contains_rect(text));
        layers.min_by(|a, b| a.area().total_cmp(&b.area())).expect("a layer holds the content")
    };
    let far = bed(Layout::new(None, vec![Floating::single(100, vec![NARROW], 0, Rect::from_min_size(Pos2::new(1200.0, 900.0), Vec2::ZERO))]));
    let room = Rect::from_min_size(Pos2::ZERO, Vec2::new(400.0, 300.0));
    let shown = whole(&far);
    assert!(room.expand(SLACK).contains_rect(shown), "a place past the area shows the window inside it: {shown:?} in {room:?}");

    let at = Rect::from_min_size(room.max - Vec2::new(120.0, 80.0), Vec2::ZERO);
    let mut shrunk = bed(Layout::new(None, vec![Floating::single(100, vec![NARROW], 0, at)]));
    let before = whole(&shrunk);
    let smaller = room.size() * 0.6;
    shrunk.fixture.window(smaller).settle();
    let after = whole(&shrunk);
    let room = Rect::from_min_size(Pos2::ZERO, smaller);
    assert!(!room.contains_rect(before), "the window starts outside the smaller area: {before:?}");
    assert!(room.expand(SLACK).contains_rect(after), "a shrunk area keeps the window inside it: {after:?} in {room:?}");

    let mut scaled = bed(Layout::new(None, vec![Floating::single(100, vec![NARROW], 0, at)]));
    scaled.fixture.scale(craft_ui::runtime::env::Scale::new(2.0)).settle();
    let room = scaled.fixture.ctx().content_rect();
    let after = whole(&scaled);
    assert!(room.expand(SLACK).contains_rect(after), "a larger interface scale keeps the window inside the area: {after:?} in {room:?}");
}

#[trial]
fn a_tab_dragged_over_a_floating_window_marks_and_joins_the_window() {
    let mut bed = bed(with_window(Some(Node::tabs(vec![DOCKED, SECOND], 0))));
    let tabs = bed.fixture.by_role(Role::TAB);
    let mut docked: Vec<_> = tabs.iter().filter(|tab| !WINDOW_AT.contains(tab.center())).copied().collect();
    docked.sort_by(|a, b| a.rect.min.x.total_cmp(&b.rect.min.x));
    let second = *docked.last().expect("the second docked tab shows");
    let window_tab = tabs.iter().find(|tab| WINDOW_AT.contains(tab.center())).copied().expect("the window's tab shows");
    let over = Pos2::new(window_tab.rect.right() + 20.0, window_tab.center().y);
    press_and_move(&mut bed.fixture, second.center(), over - second.center());
    bed.fixture.frame(Vec::new());
    let mark = drag::mark(bed.fixture.ctx()).expect("the window takes the drop");
    let points = match mark {
        DropMark::Line { from, to, .. } => vec![from, to],
        DropMark::Into(rect) | DropMark::Region { area: rect, .. } => vec![rect.center()],
        _ => Vec::new(),
    };
    assert!(!points.is_empty() && points.iter().all(|point| WINDOW_AT.expand(SLACK).contains(*point)), "the mark is the window's: {mark:?}");
    bed.fixture.frame(vec![release(over)]);
    bed.fixture.settle();
    let layout = bed.workspace.borrow().layout().clone();
    let window = layout.floating.first().expect("the window stays");
    assert!(window.panels().any(|panel| *panel == SECOND), "the tab joined the window: {:?}", bed.actions.borrow());
}

/// A host that replaces the workspace while a window's move runs ends the drag, and the release drops nothing.
#[trial]
fn a_replaced_workspace_ends_a_window_drag() {
    let mut bed = bed(with_window(Some(Node::tabs(vec![DOCKED], 0))));
    let by = Vec2::new(-40.0, 30.0);
    press_and_move(&mut bed.fixture, window_title(), by);
    assert!(dragging(&bed), "the window's drag runs");
    Arc::make_mut(&mut bed.workspace.borrow_mut()).replace(Workspace::new(with_window(Some(Node::tabs(vec![DOCKED, SECOND], 0)))));
    bed.fixture.frame(vec![moved(window_title() + by * 1.25)]);
    assert!(!dragging(&bed), "the replacement ended the drag");
    bed.fixture.frame(vec![release(window_title() + by * 1.25)]);
    bed.fixture.settle();
    let dropped = bed.actions.borrow().iter().any(|action| !matches!(action, Action::MoveFloating { .. }));
    assert!(!dropped, "nothing dropped, only the window moved: {:?}", bed.actions.borrow());
}

/// A body that asks the running pass to bring its own panel forward, every pass.
struct Requesting;

impl DockPanels<usize> for Requesting {
    fn body(&mut self, panel: &usize, ui: &mut Ui, _: &mut BodyCx<'_>) {
        assert!(request_actions(ui.ctx(), vec![Action::activate(*panel)]).is_ok(), "the running pass takes the request");
    }
}

/// A given workspace is never written: the host gets every change of the pass as actions, a window's move included,
/// and its bodies' requests unapplied beside them.
#[trial]
fn a_given_workspace_gets_the_window_move_and_the_bodies_requests_as_actions() {
    let workspace = Rc::new(RefCell::new(Arc::new(Workspace::new(with_window(Some(Node::tabs(vec![DOCKED], 0)))))));
    let requested: Rc<RefCell<Vec<Action<usize>>>> = Rc::default();
    let (held, seen, specs) = (Rc::clone(&workspace), Rc::clone(&requested), Tracked::new(Numbered));
    let mut fixture = Fixture::new(move |ui| {
        let given = held.borrow().clone();
        let mut panels = Requesting;
        let out = DockArea::new("Given dock", Bind::given(given), &specs, &mut panels, DockConfig::default().title_bar_docks(false)).show(ui);
        Arc::make_mut(&mut held.borrow_mut()).apply_all(out.actions, false, |_| Permissions::ALL).expect("the area's actions apply");
        seen.borrow_mut().extend(out.requested);
    });
    fixture.settle();
    assert!(request_actions(fixture.ctx(), vec![Action::activate(DOCKED)]).is_err(), "no pass runs between frames");
    let asked = requested.borrow().clone();
    let own = |action: &Action<usize>| *action == Action::activate(DOCKED) || *action == Action::activate(WINDOW);
    assert!(!asked.is_empty() && asked.iter().all(own), "each body's request came back: {asked:?}");
    assert_eq!(workspace.borrow().layout().floating[0].rect, WINDOW_AT, "nothing moved yet");
    let by = Vec2::new(-40.0, 30.0);
    press_and_move(&mut fixture, window_title(), by);
    fixture.frame(vec![release(window_title() + by)]);
    fixture.settle();
    let moved_to = workspace.borrow().layout().floating[0].rect;
    assert!(moved_to != WINDOW_AT, "the host's copy took the window's move: {moved_to:?}");
}

/// A drag of a floating window's title row shows the window under the pointer in the frame of each step, in one pass;
/// the workspace takes the move once, on the drop.
#[trial]
fn a_dragged_floating_window_stands_under_the_pointer_in_each_frame_and_moves_on_the_drop() {
    let mut bed = bed(with_window(None));
    let from = window_title();
    let step = Vec2::new(-10.0, 8.0);
    bed.fixture.frame(vec![moved(from)]);
    bed.fixture.frame(vec![press(from)]);
    for n in 1..=4 {
        let to = WINDOW_AT.translate(step * n as f32);
        bed.fixture.frame(vec![moved(from + step * n as f32)]);
        let shown = layer_rects(bed.fixture.ctx());
        assert!(
            shown.iter().any(|rect| (rect.min - to.min).length() < SLACK && (rect.size() - to.size()).length() < SLACK),
            "step {n}: the window stands under the pointer in its frame: {shown:?}, wanted {to:?}"
        );
        assert_eq!(bed.fixture.passes(), 1, "step {n}: the frame runs one pass");
        assert_eq!(bed.workspace.borrow().layout().floating[0].rect, WINDOW_AT, "step {n}: the workspace is not written while the move runs");
    }
    bed.fixture.frame(vec![release(from + step * 4.0)]);
    bed.fixture.settle();
    let rect = bed.workspace.borrow().layout().floating.first().map(|window| window.rect);
    assert!(rect.is_some_and(|rect| (rect.min - (WINDOW_AT.min + step * 4.0)).length() < SLACK), "the drop moves the window: {rect:?}");
}

/// A floating window the host asks to continue the held press takes it over from the tab it went down on: the window
/// follows the pointer at the grab point with its dock drag running, and the release lands it. Asked for a panel no
/// window holds, no window takes the press.
#[trial]
fn a_window_asked_to_continue_the_held_press_follows_the_pointer() {
    let grab = Vec2::new(40.0, 12.0);
    let follows = |panel: usize| {
        let mut bed = bed(with_window(Some(Node::tabs(vec![DOCKED], 0))));
        let tab = bed.fixture.by_role(Role::TAB).into_iter().find(|tab| !WINDOW_AT.contains(tab.center())).expect("the docked tab shows");
        let from = tab.center();
        bed.fixture.frame(vec![moved(from)]);
        bed.fixture.frame(vec![press(from)]);
        bed.hand_over.set(Some((panel, grab)));
        bed.fixture.frame(Vec::new());
        let to = from + Vec2::new(60.0, 120.0);
        for step in 1..=4 {
            bed.fixture.frame(vec![moved(from + (to - from) * (step as f32 / 4.0))]);
        }
        let follows = layer_rects(bed.fixture.ctx()).iter().any(|rect| (rect.min + grab - to).length() < SLACK);
        (bed, follows, to)
    };
    let (mut bed, followed, to) = follows(WINDOW);
    assert!(followed, "the window holds the pointer at its grab point: {:?}", layer_rects(bed.fixture.ctx()));
    assert!(dragging(&bed), "the move runs the window's dock drag");
    let before = bed.workspace.borrow().layout().clone();
    bed.fixture.frame(vec![release(to)]).settle();
    assert!(*bed.workspace.borrow().layout() != before, "the release lands the window: {:?}", bed.actions.borrow());

    let (_, followed, _) = follows(DOCKED);
    assert!(!followed, "no window holds the docked panel, so none takes the press");
}

/// A floating window that took over a panel's drag docks on release as that drag would, though the window's title row
/// does not dock (`title_bar_docks(false)`): dropped on the docked group's tab strip, the panel joins the group. Its own
/// title row dragged there only moves the window.
#[trial]
fn a_window_that_took_over_a_panel_drag_docks_on_a_tab_strip_though_its_title_row_does_not() {
    let config = DockConfig::default().title_bar_docks(false);
    let joins = |handed_over: bool| {
        let mut bed = bed_with(with_window(Some(Node::tabs(vec![DOCKED], 0))), config.clone());
        let tab = bed.fixture.by_role(Role::TAB).into_iter().find(|tab| !WINDOW_AT.contains(tab.center())).expect("the docked tab shows");
        let over = Pos2::new(tab.rect.right() + 20.0, tab.center().y);
        let from = if handed_over { tab.center() } else { window_title() };
        bed.fixture.frame(vec![moved(from)]);
        bed.fixture.frame(vec![press(from)]);
        if handed_over {
            bed.hand_over.set(Some((WINDOW, Vec2::new(40.0, 12.0))));
            bed.fixture.frame(Vec::new());
        }
        for step in 1..=4 {
            bed.fixture.frame(vec![moved(from + (over - from) * (step as f32 / 4.0))]);
        }
        bed.fixture.frame(vec![release(over)]).settle();
        let layout = bed.workspace.borrow().layout().clone();
        layout.floating.is_empty() && layout.place(&WINDOW).is_some_and(|place| layout.place(&DOCKED).is_some_and(|docked| docked == place))
    };
    assert!(joins(true), "the handed-over drag joins the docked group");
    assert!(!joins(false), "the title row only moves the window");
}

/// A press a host's own egui widget holds (a popup's title, which no framework part senses) carries on as the drag of
/// the window the host floats in that pass and hands the press to: the window follows the pointer and docks on the
/// docked group's tab strip. The window shows first in the pass its drag starts, before its layer is recorded; the
/// drop targets still look through it, so its own target does not take the drop and refuse it.
#[trial]
fn a_window_takes_over_a_press_a_plain_egui_widget_holds() {
    let mut bed = bed_with(Layout::new(Some(Node::tabs(vec![DOCKED], 0)), Vec::new()), DockConfig::default().title_bar_docks(false));
    let tab = bed.fixture.by_role(Role::TAB).into_iter().next().expect("the docked tab shows");
    let over = Pos2::new(tab.rect.right() + 20.0, tab.center().y);
    let popup = Rect::from_min_size(Pos2::new(WINDOW_AT.min.x, WINDOW_AT.max.y + 20.0), Vec2::new(160.0, 24.0));
    bed.popup.set(Some(popup));
    bed.fixture.frame(Vec::new());
    let from = popup.center();
    bed.fixture.frame(vec![moved(from)]);
    bed.fixture.frame(vec![press(from)]);
    for step in 1..=4 {
        bed.fixture.frame(vec![moved(from + (over - from) * (step as f32 / 4.0))]);
    }
    assert!(dragging(&bed), "the window runs the handed-over drag");
    let mark = drag::mark(bed.fixture.ctx()).expect("a target under the dragged window takes the drop");
    let points = match mark {
        DropMark::Line { from, to, .. } | DropMark::Region { line: Some([from, to]), .. } => vec![from, to],
        DropMark::Into(rect) | DropMark::Region { area: rect, .. } => vec![rect.center()],
        _ => Vec::new(),
    };
    let strip = tab.rect.expand(SLACK);
    assert!(
        !points.is_empty() && points.iter().all(|point| point.y >= strip.top() && point.y <= strip.bottom()),
        "the mark is the tab strip's: {mark:?}"
    );
    bed.fixture.frame(vec![release(over)]).settle();
    let layout = bed.workspace.borrow().layout().clone();
    let joined = layout.floating.is_empty() && layout.place(&WINDOW).is_some_and(|place| layout.place(&DOCKED) == Some(place));
    assert!(joined, "the window's panel joins the docked group: {layout:?}");
}

/// A dock area's first pass leaves a drag running in another area alone.
#[trial]
fn an_areas_first_pass_keeps_a_running_drag() {
    let mut bed = bed(with_window(Some(Node::tabs(vec![DOCKED], 0))));
    press_and_move(&mut bed.fixture, window_title(), Vec2::new(-40.0, 30.0));
    assert!(dragging(&bed), "the window drag runs");
    bed.second.set(true);
    bed.fixture.frame(Vec::new());
    assert!(dragging(&bed), "the second area's first pass kept the drag");
}

/// A floating window takes no room in the area: the docked tree reaches as far down as it does without the window.
#[trial]
fn a_floating_window_leaves_the_docked_tree_its_room() {
    let docked_bottom = |layout: Layout<usize>| {
        let bed = bed(layout);
        let panels = bed.fixture.by_role(Role::TAB_PANEL);
        let docked: Vec<f32> =
            panels.iter().filter(|panel| !WINDOW_AT.expand(SLACK).contains_rect(panel.rect)).map(|panel| panel.rect.bottom()).collect();
        assert_eq!(docked.len(), 1, "one docked group shows: {panels:?}");
        docked[0]
    };
    let alone = docked_bottom(Layout::new(Some(Node::tabs(vec![DOCKED], 0)), Vec::new()));
    let beside = docked_bottom(with_window(Some(Node::tabs(vec![DOCKED], 0))));
    assert!((beside - alone).abs() <= SLACK, "the docked group ends at {beside} beside the window, at {alone} without it");
}

/// A floating window's drag bar shows no title: its tab is the one place the panel's name shows in the window.
#[trial]
fn a_floating_windows_drag_bar_shows_no_title() {
    let bed = bed(with_window(Some(Node::tabs(vec![DOCKED], 0))));
    let named = bed.fixture.texts().iter().filter(|text| text.text == title(WINDOW) && WINDOW_AT.contains_rect(text.rect)).count();
    assert_eq!(named, 1, "only the tab names the panel: {:?}", bed.fixture.texts());
}

/// The chrome the area keeps a dropped window's under the pointer and adds to a floated unit's height is the one the
/// window draws: the window's group starts right under it.
#[trial]
fn a_floating_windows_group_starts_under_the_chrome_the_area_sizes_windows_by() {
    let bed = bed(with_window(Some(Node::tabs(vec![DOCKED], 0))));
    let group = bed
        .fixture
        .by_role(Role::TAB_PANEL)
        .into_iter()
        .find(|group| WINDOW_AT.expand(SLACK).contains_rect(group.rect))
        .expect("the window shows its group")
        .rect;
    let chrome = bed.chrome.get();
    assert!(chrome > 0.0, "the area reported its float space");
    assert!(
        (group.top() - WINDOW_AT.top() - chrome).abs() <= SLACK,
        "the group starts at {} in a window from {} with a chrome of {chrome}",
        group.top(),
        WINDOW_AT.top()
    );
}

/// The window's rect after a press at `from` drags by `by` and releases, in an area whose title-row drags only move a
/// window, so the release docks nothing.
fn dragged_from(from: Pos2, by: Vec2) -> Rect {
    let config = DockConfig::default().title_bar_docks(false);
    let mut bed = bed_with(with_window(Some(Node::tabs(vec![DOCKED], 0))), config);
    press_and_move(&mut bed.fixture, from, by);
    bed.fixture.frame(vec![release(from + by)]);
    bed.fixture.settle();
    bed.workspace.borrow().layout().floating[0].rect
}

/// A floating window's title row is a drag bar, shorter than the panel header of the tab strip under it, as
/// production's 18 pt bar over its tabs was.
#[trial]
fn a_floating_windows_title_row_is_shorter_than_its_tab_strip() {
    let bed = bed(with_window(Some(Node::tabs(vec![DOCKED], 0))));
    let in_window = |role| bed.fixture.by_role(role).into_iter().find(|node| WINDOW_AT.expand(SLACK).contains_rect(node.rect)).map(|node| node.rect);
    let row = in_window(Role::HEADING).expect("the window shows its title row");
    let tab = in_window(Role::TAB).expect("the window shows its tab");
    assert!(row.height() < tab.height(), "the title row ({row:?}) is shorter than the tab strip ({tab:?})");
}

/// The grips of a floating window lie inside its frame and reach at least as far as production's: a corner 12 pt
/// along each of its edges, an edge 4 pt in from it.
#[trial]
fn a_floating_windows_corner_and_edge_grips_reach_as_far_in_as_productions() {
    let corner = dragged_from(Pos2::new(WINDOW_AT.right() - 11.0, WINDOW_AT.bottom() - 11.0), Vec2::new(20.0, 20.0));
    assert!(
        corner.width() > WINDOW_AT.width() + SLACK && corner.height() > WINDOW_AT.height() + SLACK && corner.min == WINDOW_AT.min,
        "a press 11 pt in from the corner resizes from the corner: {corner:?}"
    );
    let edge = dragged_from(Pos2::new(WINDOW_AT.left() + 3.5, WINDOW_AT.center().y), Vec2::new(-20.0, 0.0));
    assert!(
        edge.width() > WINDOW_AT.width() + SLACK && (edge.height() - WINDOW_AT.height()).abs() <= SLACK && edge.right() == WINDOW_AT.right(),
        "a press 3.5 pt in from the left edge resizes from that edge: {edge:?}"
    );
}

/// The top grip never lies over the title row: a press just inside the row's top moves the window, at its size.
#[trial]
fn the_top_of_a_floating_windows_title_row_moves_it_and_never_resizes_it() {
    let bed = bed(with_window(Some(Node::tabs(vec![DOCKED], 0))));
    let row =
        bed.fixture.by_role(Role::HEADING).into_iter().find(|node| WINDOW_AT.expand(SLACK).contains_rect(node.rect)).expect("the title row").rect;
    let by = Vec2::new(-30.0, 20.0);
    let rect = dragged_from(Pos2::new(WINDOW_AT.min.x + 40.0, row.top() + 1.0), by);
    assert!((rect.size() - WINDOW_AT.size()).length() <= SLACK, "the press on the row at {row:?} resizes nothing: {rect:?}");
    assert!((rect.min - (WINDOW_AT.min + by)).length() <= SLACK, "it moves the window: {rect:?}");
}

/// A click on the title row neither moves nor docks the window; a press-drag on it moves the window. A guard of
/// production's behaviour, which the move already had.
#[trial]
fn a_click_on_a_floating_windows_bar_neither_moves_nor_docks_it_and_a_drag_moves_it() {
    let mut bed = bed(with_window(Some(Node::tabs(vec![DOCKED], 0))));
    let at = window_title();
    bed.fixture.frame(vec![moved(at)]);
    bed.fixture.frame(vec![press(at)]);
    bed.fixture.frame(vec![release(at)]);
    bed.fixture.settle();
    assert_eq!(bed.workspace.borrow().layout().floating.first().map(|window| window.rect), Some(WINDOW_AT), "a click moves nothing");
    assert_eq!(bed.workspace.borrow().layout().floating.len(), 1, "and docks nothing");
    let by = Vec2::new(-40.0, 30.0);
    let rect = dragged_from(at, by);
    assert!((rect.min - (WINDOW_AT.min + by)).length() <= SLACK, "a drag moves the window: {rect:?}");
}

/// A tab dragged out of the window floats at the width its group had where it was docked, not a default size.
#[trial]
fn a_floated_panel_fits_its_content_up_to_the_float_height() {
    let floated = |bed: &Bed, panel: usize| {
        let layout = bed.workspace.borrow().layout().clone();
        let window = layout.floating.iter().find(|window| window.contains(&panel)).map(|window| window.rect);
        window.unwrap_or_else(|| panic!("panel {panel} floats: {:?}", bed.actions.borrow()))
    };

    // Torn out of the window: the filling panel floats at the group's width and the cap, which a measure of its
    // content alone would not reach.
    let mut torn = bed(Layout::new(Some(Node::tabs(vec![FILL, SHORT], 0)), Vec::new()));
    let group = torn.fixture.by_role(Role::TAB_PANEL).first().expect("the docked group shows").rect;
    let tab = torn.fixture.by_role(Role::TAB).into_iter().min_by(|a, b| a.rect.min.x.total_cmp(&b.rect.min.x)).expect("FILL's tab shows").rect;
    let outside = Pos2::new(group.center().x, -40.0);
    press_and_move(&mut torn.fixture, tab.center(), outside - tab.center());
    torn.fixture.frame(vec![release(outside)]);
    torn.fixture.settle();
    let fill = floated(&torn, FILL);
    let cap = torn.float_height.get();
    assert!(cap < group.height() - SLACK, "the cap {cap} is below the docked group {group:?}");
    assert!((fill.width() - group.width()).abs() <= SLACK, "floated {fill:?}, docked group {group:?}");
    assert!((fill.height() - cap).abs() <= SLACK, "filling content floats at the cap: {fill:?}, cap {cap}");

    // The group dragged by its strip's empty room into its own body and released with the key that floats: the
    // drag carries the measure the area added in the pass it started, and the short panel floats at its content's
    // height.
    let root = Node::split(Axis::X, SplitSize::Ratio(0.5), Node::tabs(vec![SHORT], 0), Node::tabs(vec![DOCKED], 0));
    let mut dragged = bed(Layout::new(Some(root), Vec::new()));
    let tab = dragged.fixture.by_role(Role::TAB).into_iter().min_by(|a, b| a.rect.min.x.total_cmp(&b.rect.min.x)).expect("the tab shows").rect;
    let group = dragged.fixture.by_role(Role::TAB_PANEL).into_iter().find(|group| group.rect.contains(tab.center())).expect("its group shows").rect;
    assert!(cap < group.height() - SLACK, "the cap {cap} is below the docked group {group:?}");
    let grip = Pos2::new(group.center().x + group.width() / 4.0, tab.center().y);
    let inside = group.center();
    press_and_move(&mut dragged.fixture, grip, inside - grip);
    assert!(dragging(&dragged), "the strip's empty room drags the group");
    // The key goes down while the pointer still moves, so the drop target marks the float before the release.
    dragged.fixture.hold(Modifiers::COMMAND);
    dragged.fixture.frame(vec![moved(inside)]);
    dragged.fixture.frame_held(vec![release(inside)]);
    dragged.fixture.hold(Modifiers::NONE);
    dragged.fixture.settle();
    let short = floated(&dragged, SHORT);
    assert!((short.width() - group.width()).abs() <= SLACK, "floated {short:?}, docked group {group:?}");
    assert!(short.height() < cap - SLACK, "short content floats at its height: {short:?}, cap {cap}");
}

/// A floating window's title row is its column's bar: its double arrow collapses the column to icons, which show in
/// the window in place of the groups, and expands it again; the window keeps its expanded rect throughout.
#[trial]
fn a_floating_windows_double_arrow_collapses_its_column_to_icons_and_expands_it() {
    let mut bed = bed(with_window(Some(Node::tabs(vec![DOCKED], 0))));
    let button = |bed: &Bed, name: &str| {
        let tree = bed.fixture.tree();
        bed.fixture
            .by_role(Role::BUTTON)
            .into_iter()
            .find(|button| WINDOW_AT.expand(SLACK).contains_rect(button.rect) && craft_ui::testing::access::name(tree, button.node) == Some(name))
    };
    let in_window =
        |bed: &Bed| bed.fixture.by_role(Role::TAB_PANEL).into_iter().filter(|panel| WINDOW_AT.expand(SLACK).contains_rect(panel.rect)).count();
    assert_eq!(in_window(&bed), 1, "the expanded window shows its group");
    let collapse = button(&bed, "Collapse column to icons").expect("the title row shows the column's double arrow");
    bed.fixture.click(&collapse);
    bed.fixture.settle();
    let window = bed.workspace.borrow().layout().floating[0].clone();
    assert!(window.column.iconic, "the window's column collapsed: {:?}", bed.actions.borrow());
    assert_eq!(window.rect, WINDOW_AT, "the window keeps its expanded rect");
    assert_eq!(in_window(&bed), 0, "the collapsed window shows no group");
    let icon = button(&bed, &title(WINDOW)).expect("the collapsed window shows the panel's icon");
    assert!(icon.rect.width() < WINDOW_AT.width() / 2.0, "the window shows as a strip of icons: {:?}", icon.rect);
    let expand = button(&bed, "Expand column").expect("the collapsed window's title row shows the double arrow");
    bed.fixture.click(&expand);
    bed.fixture.settle();
    let window = bed.workspace.borrow().layout().floating[0].clone();
    assert!(!window.column.iconic && window.rect == WINDOW_AT, "the column expanded at its rect: {window:?}");
    assert_eq!(in_window(&bed), 1, "the expanded window shows its group again");
}

/// A floating window shows its double arrow at the right end of its title row on either half of the area.
#[trial]
fn a_floating_windows_double_arrow_is_at_the_right_end_on_both_halves_of_the_area() {
    // In the end half of the area, then in the start half.
    for rect in [WINDOW_AT, WINDOW_AT.translate(Vec2::new(-110.0, 0.0))] {
        let mut layout = with_window(None);
        layout.floating[0].rect = rect;
        let bed = bed(layout);
        let arrow = button_rect(&bed, "Collapse column to icons").expect("the title row shows the double arrow");
        assert!(arrow.center().x > rect.center().x, "window at {rect:?}: the double arrow is at the right end: {arrow:?}");
    }
}

/// The window of `with_window` at `rect` with its column collapsed to icons, and no docked tree under it.
fn collapsed_at(rect: Rect) -> Layout<usize> {
    let mut window = Floating::single(101, vec![WINDOW], 0, rect);
    window.column.iconic = true;
    Layout::new(None, vec![window])
}

/// The rect of the button named `name`.
fn button_rect(bed: &Bed, name: &str) -> Option<Rect> {
    named_rect(bed, Role::BUTTON, name)
}

/// The rect of the node of `role` named `name`.
fn named_rect(bed: &Bed, role: Role, name: &str) -> Option<Rect> {
    rect_in(&bed.fixture, role, name)
}

/// The rect of the node of `role` named `name` in `fixture`.
fn rect_in(fixture: &Fixture, role: Role, name: &str) -> Option<Rect> {
    let tree = fixture.tree();
    fixture.by_role(role).into_iter().find(|node| craft_ui::testing::access::name(tree, node.node) == Some(name)).map(|node| node.rect)
}

/// The record a collapsed window's column keeps of its open flyout goes with the window when it closes.
#[trial]
fn a_closed_window_leaves_no_flyout_record() {
    let mut bed = bed(collapsed_at(WINDOW_AT));
    let icon = button_rect(&bed, &title(WINDOW)).expect("the collapsed window shows its icon");
    bed.fixture.click_at(icon.center()).settle();
    assert_eq!(flyout_records(bed.fixture.ctx()), 1, "the window's column has a record of its open flyout");
    let closed = Workspace::new(Layout::new(Some(Node::tabs(vec![DOCKED], 0)), Vec::new()));
    Arc::make_mut(&mut bed.workspace.borrow_mut()).replace(closed);
    bed.fixture.settle();
    assert_eq!(flyout_records(bed.fixture.ctx()), 0, "the record goes with the window");
}

/// The record a docked collapsed column keeps of its open flyout goes with the column when it leaves the layout, also when
/// an expanded column takes its place.
#[trial]
fn a_docked_column_that_is_gone_leaves_no_flyout_record() {
    let docked = |columns: Vec<Column<usize>>| {
        let root = Node::split(Axis::X, SplitSize::Ratio(0.8), Node::tabs(vec![DOCKED], 0), Node::dock(DockEdge::End, columns));
        Layout::new(Some(root), Vec::new())
    };
    let expanded = Column::new(vec![Group::new(vec![SHORT], 0)]);
    for after in [Vec::new(), vec![expanded]] {
        let left = after.len();
        let mut column = Column::new(vec![Group::new(vec![WINDOW], 0)]);
        column.iconic = true;
        let mut bed = bed(docked(vec![column]));
        let icon = button_rect(&bed, &title(WINDOW)).expect("the docked collapsed column shows its icon");
        bed.fixture.click_at(icon.center()).settle();
        assert_eq!(flyout_records(bed.fixture.ctx()), 1, "{left} columns after: the column has a record of its open flyout");
        Arc::make_mut(&mut bed.workspace.borrow_mut()).replace(Workspace::new(docked(after)));
        bed.fixture.settle();
        assert_eq!(flyout_records(bed.fixture.ctx()), 0, "{left} columns after: the record goes with the column");
    }
}

/// A collapsed window keeps to the edge it kept when its move began: dragged across the middle of the float area,
/// its strip stays under the pointer, and it stays where it is dropped. So does a strip dropped in the middle band,
/// where the strip is nearer one edge and its window's expanded rect the other.
#[trial]
fn a_collapsed_window_dragged_across_the_middle_keeps_its_strip_under_the_pointer() {
    // Across the middle; then to the strip's centre just past the middle of the 400-point room, on the end side,
    // while the expanded rect hanging from it reaches past the middle to the start side.
    for middle in [None, Some(210.0)] {
        let mut bed = bed(collapsed_at(WINDOW_AT));
        let icon = button_rect(&bed, &title(WINDOW)).expect("the collapsed window shows its icon");
        let by = Vec2::new(middle.map_or(-250.0, |x: f32| x - icon.center().x), 0.0);
        let band = strip_band(icon);
        bed.fixture.drag_hold_at(band, by);
        let held = button_rect(&bed, &title(WINDOW)).expect("the icon shows while the window moves");
        assert!((held.left() - (icon.left() + by.x)).abs() <= SLACK, "by {by:?}: the strip follows the pointer: {icon:?}, then {held:?}");
        bed.fixture.release_at(band + by).settle();
        bed.fixture.idle(3);
        let dropped = button_rect(&bed, &title(WINDOW)).expect("the icon shows after the move");
        assert!((dropped.left() - held.left()).abs() <= SLACK, "by {by:?}: the strip stays where it was dropped: {held:?}, then {dropped:?}");
        let window = bed.workspace.borrow().layout().floating[0].clone();
        assert!(window.column.iconic && window.edge.is_some(), "by {by:?}: the window stays collapsed and keeps its edge: {window:?}");
    }
}

/// An icon dragged out of a docked collapsed column and floated in the middle band of the float area floats
/// collapsed, its strip under the pointer, and stays there.
#[trial]
fn an_icon_floated_in_the_middle_band_lands_collapsed_under_the_pointer() {
    let mut column = Column::new(vec![Group::new(vec![WINDOW], 0)]);
    column.iconic = true;
    let root = Node::split(Axis::X, SplitSize::Ratio(0.8), Node::tabs(vec![DOCKED], 0), Node::dock(DockEdge::End, vec![column]));
    let mut bed = bed(Layout::new(Some(root), Vec::new()));
    let icon = button_rect(&bed, &title(WINDOW)).expect("the docked collapsed column shows its icon");
    // Just past the middle of the 400-point room: the strip is nearer the end edge, a window of the float width
    // around it the start edge.
    let at = Pos2::new(210.0, 150.0);
    press_and_move(&mut bed.fixture, icon.center(), at - icon.center());
    // The key that floats goes down while the pointer still moves, so the drop target marks the float.
    bed.fixture.hold(Modifiers::COMMAND);
    bed.fixture.frame(vec![moved(at)]);
    bed.fixture.frame_held(vec![release(at)]);
    bed.fixture.hold(Modifiers::NONE);
    bed.fixture.settle();
    let window = bed.workspace.borrow().layout().floating.first().cloned();
    let window = window.unwrap_or_else(|| panic!("the icon floats: {:?}", bed.actions.borrow()));
    assert!(window.column.iconic && window.edge.is_some(), "it floats collapsed, keeping to the edge its strip was dropped near: {window:?}");
    let floated = button_rect(&bed, &title(WINDOW)).expect("the floating window shows its icon");
    assert!(floated.x_range().contains(at.x), "the strip lands under the pointer: {floated:?}, released at {at:?}");
    bed.fixture.idle(3);
    let settled = button_rect(&bed, &title(WINDOW)).expect("the icon still shows");
    assert!((settled.left() - floated.left()).abs() <= SLACK, "the strip stays: {floated:?}, then {settled:?}");
}

/// The rect of the collapsed window's layer: the smallest layer around its icon.
fn strip_window(bed: &Bed) -> Rect {
    strip_window_for(bed, WINDOW)
}

fn strip_window_for(bed: &Bed, panel: usize) -> Rect {
    let icon = button_rect(bed, &title(panel)).expect("the collapsed window shows its icon");
    let layers = layer_rects(bed.fixture.ctx()).into_iter().filter(|rect| rect.contains(icon.center()));
    layers.min_by(|a, b| a.area().total_cmp(&b.area())).expect("the window's layer holds its icon")
}

/// A point of a collapsed window's title band: the band's start, clear of the side grip (`size.handle.sm` deep) and
/// of the double arrow at the row's end.
fn strip_band(icon: Rect) -> Pos2 {
    Pos2::new(icon.left() + 10.0, window_title().y)
}

/// A collapsed window's sides resize its width, and only its width, as a docked collapsed column's inner edge does:
/// the column's iconic width follows, names show beside the icons from the docked column's labels width on, the
/// column stays as tall as its icons, and the expanded rect keeps its size. The width stays across expanding and
/// collapsing again.
#[trial]
fn a_collapsed_windows_sides_resize_its_width_and_show_names_from_the_docked_columns_step() {
    let mut bed = bed(collapsed_at(WINDOW_AT));
    let sizes = IconicSizes::of(bed.fixture.ctx());
    let height = sizes.icons_height(&bed.workspace.borrow().layout().floating[0].column);
    let named = |bed: &Bed| bed.fixture.texts().iter().any(|run| run.text == title(WINDOW));
    let height = height + bed.chrome.get();
    let strip = strip_window(&bed);
    assert!(!named(&bed), "a rail-wide strip shows no names");
    assert!((strip.height() - height).abs() <= SLACK, "the window is as tall as its icons and its chrome: {strip:?}, {height}");
    assert!((strip.right() - WINDOW_AT.right()).abs() <= SLACK, "the strip keeps to the end edge: {strip:?}");
    // The start side faces the room; a press just inside it holds the window's grip.
    let mut side = Pos2::new(strip.left() + 2.0, strip.center().y);
    for width in [sizes.labels - 10.0, sizes.labels + 20.0] {
        let by = Vec2::new(strip_window(&bed).width() - width, 0.0);
        press_and_move(&mut bed.fixture, side, by);
        bed.fixture.frame(vec![release(side + by)]);
        bed.fixture.settle();
        side += by;
        let window = bed.workspace.borrow().layout().floating[0].clone();
        let shown = strip_window(&bed);
        let kept = window.column.iconic_width;
        assert!(window.column.iconic && kept.is_some_and(|kept| (kept - width).abs() <= SLACK), "{width}: the column keeps the width: {window:?}");
        assert!((shown.width() - width).abs() <= SLACK, "{width}: the strip shows at it: {shown:?}");
        assert!((shown.height() - height).abs() <= SLACK, "{width}: the height stays its icons' and its chrome's: {shown:?}");
        assert!(
            (window.rect.min - WINDOW_AT.min).length() <= SLACK && window.rect.size() == WINDOW_AT.size(),
            "{width}: the expanded rect stays: {window:?}"
        );
        assert_eq!(named(&bed), width >= sizes.labels, "{width}: names show from the labels width ({}) on", sizes.labels);
    }
    let resized = strip_window(&bed);
    for iconic in [false, true] {
        Arc::make_mut(&mut bed.workspace.borrow_mut())
            .apply(Action::set_iconic(WINDOW, iconic), false, |_| Permissions::ALL)
            .expect("the column toggles");
        bed.fixture.settle();
    }
    let again = strip_window(&bed);
    assert!((again.width() - resized.width()).abs() <= SLACK, "collapsed again, the strip keeps its width: {resized:?}, then {again:?}");
    assert_eq!(bed.workspace.borrow().layout().floating[0].rect, WINDOW_AT, "the expanded rect is unchanged");
}

/// A dock of `layout` in an area of density `area`, in a window of density `window` with `room`.
fn dock_in_area(layout: Layout<usize>, area: Size, window: Size, room: Vec2) -> Fixture {
    let (mut workspace, specs) = (Arc::new(Workspace::new(layout)), Tracked::new(Numbered));
    let mut fixture = Fixture::new(move |ui| {
        Stack::new().theme(ThemeScope::new().density(area)).fill().show(ui, |ui, _| {
            DockArea::new("Dock", Bind::bound(&mut workspace), &specs, &mut Panels::default(), DockConfig::default()).show(ui);
        });
    });
    fixture.density(window).room(room).settle();
    fixture
}

/// A collapsed window of a dock in an area is as tall as in a window that has the area's density everywhere.
#[trial]
fn a_collapsed_window_takes_its_height_from_the_area_its_dock_is_in() {
    let height = |area, window| {
        let fixture = dock_in_area(collapsed_at(WINDOW_AT), area, window, Vec2::new(800.0, 600.0));
        let icon = rect_in(&fixture, Role::BUTTON, &title(WINDOW)).expect("the collapsed window shows its icon");
        let layers = layer_rects(fixture.ctx()).into_iter().filter(|rect| rect.contains(icon.center()));
        layers.map(|rect| rect.height()).min_by(f32::total_cmp).expect("the window's layer holds its icon")
    };
    let (compact, comfortable) = (height(Size::Compact, Size::Compact), height(Size::Comfortable, Size::Comfortable));
    assert!(compact + SLACK < comfortable, "the densities differ: {compact} and {comfortable}");
    for (area, window, wanted) in [(Size::Compact, Size::Comfortable, compact), (Size::Comfortable, Size::Compact, comfortable)] {
        let shown = height(area, window);
        assert!((shown - wanted).abs() <= SLACK, "{area:?} in a {window:?} window: {shown}, not {wanted}");
    }
}

/// A docked collapsed column whose icons fit at the window's density but not at its area's scrolls to its last icon.
#[trial]
fn a_collapsed_column_taller_than_the_room_only_in_its_area_scrolls_to_its_last_icon() {
    const LAST: usize = 16;
    let mut column = Column::new(vec![Group::new((2..=LAST).collect(), 0)]);
    column.iconic = true;
    let probe = Fixture::new(|_| {});
    let icons = |density| {
        let sizes = StyleCx::with_root_scoped(probe.ctx(), &ThemeScope::new().density(density), IconicSizes::style);
        sizes.icons_height(&column)
    };
    let (compact, comfortable) = (icons(Size::Compact), icons(Size::Comfortable));
    // Between the two heights, past the bar and the card's insets around the icons.
    let room = Vec2::new(800.0, comfortable - 4.0);
    assert!(compact + 60.0 < room.y, "the icons and the bar fit at the window's density: {compact} in {room:?}");
    let mut fixture = dock_in_area(beside_a_panel(column), Size::Comfortable, Size::Compact, room);
    scrolls_to_its_last_icon(&mut fixture, LAST, room);
}

/// A docked `column` beside a panel.
fn beside_a_panel(column: Column<usize>) -> Layout<usize> {
    let root = Node::split(Axis::X, SplitSize::FixedFirst(60.0), Node::dock(DockEdge::Start, vec![column]), Node::tabs(vec![1], 0));
    Layout::new(Some(root), Vec::new())
}

/// Scrolls the collapsed column of the panels 2 to `last` to its end, where it shows its last icon.
fn scrolls_to_its_last_icon(fixture: &mut Fixture, last: usize, room: Vec2) {
    let first = rect_in(fixture, Role::BUTTON, &title(2)).expect("the column shows its first icon");
    fixture.frame(vec![moved(first.center())]);
    fixture.frame(vec![Event::MouseWheel {
        unit: MouseWheelUnit::Point,
        delta: Vec2::new(0.0, -2000.0),
        modifiers: Modifiers::NONE,
        phase: TouchPhase::Move,
        source: MouseWheelSource::Wheel,
    }]);
    fixture.settle();
    let last = rect_in(fixture, Role::BUTTON, &title(last)).expect("the column shows its last icon");
    assert!(last.bottom() <= room.y, "the last icon {last:?} is inside {room:?} once scrolled");
}

/// Rail buttons twice as large.
static LARGE_BUTTONS: TokenAdjust = TokenAdjust::new("test.large-buttons", |tokens, _| tokens.size.rail.button *= 2.0);

/// A docked collapsed column whose icons fit at the window's tokens but not at those its area changes scrolls to its last
/// icon.
#[trial]
fn a_collapsed_column_taller_than_the_room_only_by_its_areas_tokens_scrolls_to_its_last_icon() {
    const LAST: usize = 11;
    let mut column = Column::new(vec![Group::new((2..=LAST).collect(), 0)]);
    column.iconic = true;
    let plain = IconicSizes::of(Fixture::new(|_| {}).ctx()).icons_height(&column);
    // Past the bar and the card's insets around the icons, and less than ten icons twice as large.
    let room = Vec2::new(800.0, plain + 60.0);
    let (mut workspace, specs) = (Arc::new(Workspace::new(beside_a_panel(column))), Tracked::new(Numbered));
    let mut fixture = Fixture::new(move |ui| {
        with_env(
            ui,
            |scope| _ = scope.adjust_tokens(&LARGE_BUTTONS),
            |ui| DockArea::new("Dock", Bind::bound(&mut workspace), &specs, &mut Panels::default(), DockConfig::default()).show(ui),
        );
    });
    fixture.room(room).settle();
    let last = rect_in(&fixture, Role::BUTTON, &title(LAST)).expect("the column shows its last icon");
    assert!(last.bottom() > room.y, "the icons do not fit in {room:?}: the last is at {last:?}");
    scrolls_to_its_last_icon(&mut fixture, LAST, room);
}

/// The same side drag that widens a default collapsed column leaves an opted-out column unchanged.
#[trial]
fn a_collapsed_windows_side_resizes_only_if_the_panel_allows_it() {
    for panel in [WINDOW, FIXED] {
        let mut window = Floating::single(101, vec![panel], 0, WINDOW_AT);
        window.column.iconic = true;
        let mut bed = bed(Layout::new(None, vec![window]));
        let before = strip_window_for(&bed, panel);
        let side = Pos2::new(before.left() + 2.0, before.center().y);
        let by = Vec2::new(-40.0, 0.0);
        press_and_move(&mut bed.fixture, side, by);
        bed.fixture.frame(vec![release(side + by)]).settle();

        let after = strip_window_for(&bed, panel);
        let active_width = bed.workspace.borrow().layout().floating[0].column.iconic_width;
        if panel == WINDOW {
            assert!(after.width() > before.width() + SLACK, "the default side grip widens the strip: {before:?}, {after:?}");
            assert!(active_width.is_some());
        } else {
            assert!((after.width() - before.width()).abs() <= SLACK, "the fixed strip keeps its width: {before:?}, {after:?}");
            assert!(active_width.is_none(), "the fixed strip did not record a resize");
        }
        assert!((after.height() - before.height()).abs() <= SLACK, "side drag preserves the collapsed height: {after:?}");
    }
}

/// A floating window whose every group is minimized shows its title row and tab strip at its place and width. Its free
/// side resizes its width and not its height, and its rect keeps the expanded height, which the window shows at again
/// once the group is restored.
#[trial]
fn a_window_whose_groups_are_all_minimized_shows_its_strip_and_comes_back_at_its_height() {
    let mut bed = bed(with_window(Some(Node::tabs(vec![DOCKED], 0))));
    let window_layer = |bed: &Bed| {
        let layers = layer_rects(bed.fixture.ctx()).into_iter().filter(|rect| rect.contains(window_title()));
        layers.min_by(|a, b| a.area().total_cmp(&b.area())).expect("the window's layer holds its title row")
    };
    let strip = |bed: &Bed| {
        let lists = bed.fixture.by_role(Role::TAB_LIST).into_iter().filter(|list| WINDOW_AT.expand(SLACK).contains_rect(list.rect));
        lists.map(|list| list.rect).next().expect("the window shows its tab strip")
    };
    Arc::make_mut(&mut bed.workspace.borrow_mut())
        .apply(Action::set_minimized(WINDOW, true), false, |_| Permissions::ALL)
        .expect("the group minimizes");
    bed.fixture.settle();
    let shown = window_layer(&bed);
    assert!((shown.bottom() - strip(&bed).bottom()).abs() <= SLACK, "the window ends at its strip: {shown:?}, {:?}", strip(&bed));
    assert!((shown.min - WINDOW_AT.min).length() <= SLACK && (shown.width() - WINDOW_AT.width()).abs() <= SLACK, "at its place and width: {shown:?}");

    // The window keeps to the end edge; its start side is free, and a press just inside it holds the side's grip.
    let side = Pos2::new(shown.left() + 2.0, shown.center().y);
    let by = Vec2::new(-40.0, 10.0);
    press_and_move(&mut bed.fixture, side, by);
    bed.fixture.frame(vec![release(side + by)]);
    bed.fixture.settle();
    let resized = window_layer(&bed);
    let rect = bed.workspace.borrow().layout().floating[0].rect;
    assert!((resized.width() - (shown.width() - by.x)).abs() <= SLACK, "the side resizes the width: {shown:?}, then {resized:?}");
    assert!((resized.height() - shown.height()).abs() <= SLACK, "the height stays the strip's: {resized:?}");
    assert!(
        (rect.width() - resized.width()).abs() <= SLACK && rect.height() == WINDOW_AT.height(),
        "the rect takes the width and keeps its height: {rect:?}"
    );

    Arc::make_mut(&mut bed.workspace.borrow_mut())
        .apply(Action::set_minimized(WINDOW, false), false, |_| Permissions::ALL)
        .expect("the group restores");
    bed.fixture.settle();
    let restored = window_layer(&bed);
    assert!((restored.height() - WINDOW_AT.height()).abs() <= SLACK, "restored, the window shows at its height: {restored:?}");
    assert!((restored.width() - resized.width()).abs() <= SLACK, "at the width the side gave it: {restored:?}");
}

/// A floating collapsed column opens its flyouts towards the room of the float area, away from the edge it keeps to.
#[trial]
fn a_floating_collapsed_columns_flyout_opens_towards_the_room() {
    // In the end half of the area, then in the start half.
    for (rect, opens_right) in [(WINDOW_AT, false), (WINDOW_AT.translate(Vec2::new(-110.0, 0.0)), true)] {
        let mut bed = bed(collapsed_at(rect));
        let icon = button_rect(&bed, &title(WINDOW)).expect("the collapsed window shows its icon");
        bed.fixture.click_at(icon.center()).settle();
        let flyout = bed.fixture.by_role(Role::TAB_PANEL).first().map(|group| group.rect).expect("the flyout shows the panel's group");
        let towards = if opens_right { flyout.left() >= icon.right() - SLACK } else { flyout.right() <= icon.left() + SLACK };
        assert!(towards, "window at {rect:?}: the flyout {flyout:?} opens on the side with room of the icon {icon:?}");
    }
}

/// The panel open in a collapsed window's flyout, dragged out by its tab or by the band beside the tabs, floats as the
/// open panel it was: its window goes under the pointer and shows the panel expanded, and no strip of icons moves along
/// with an open flyout. The mark shows the size the window lands at.
#[trial]
fn a_panel_dragged_out_of_a_collapsed_windows_flyout_floats_expanded_without_its_strip() {
    for grip in ["tab", "band beside the tabs"] {
        let mut bed = bed(collapsed_at(WINDOW_AT));
        let icon = button_rect(&bed, &title(WINDOW)).expect("the collapsed window shows its icon");
        bed.fixture.click_at(icon.center()).settle();
        let tab = named_rect(&bed, Role::TAB, &title(WINDOW)).expect("the flyout shows the panel's tab");
        let from = if grip == "tab" { tab.center() } else { tab.right_center() + Vec2::new(tab.height(), 0.0) };
        let to = Pos2::new(200.0, 40.0);
        press_and_move(&mut bed.fixture, from, to - from);
        // Held with the key that floats, so no spot of the dock takes the release.
        bed.fixture.hold(Modifiers::COMMAND);
        bed.fixture.frame(vec![moved(to)]).frame(vec![moved(to)]);
        let mark = drag::mark(bed.fixture.ctx());
        let Some(DropMark::Region { area, .. }) = mark else { panic!("{grip:?}: the drag marks where the window lands: {mark:?}") };
        bed.fixture.frame_held(vec![release(to)]);
        bed.fixture.hold(Modifiers::NONE);
        bed.fixture.settle();

        let floating = bed.workspace.borrow().layout().floating.clone();
        let [window] = floating.as_slice() else { panic!("{grip:?}: one window holds the panel: {floating:?}") };
        assert!(!window.column.iconic, "{grip:?}: the panel floats expanded: {window:?}");
        assert!(window.rect.contains(to), "{grip:?}: the window lands under the pointer at {to:?}: {window:?}");
        assert!((area.size() - window.rect.size()).length() <= SLACK, "{grip:?}: the mark {area:?} is the window's size: {window:?}");
        assert!(button_rect(&bed, &title(WINDOW)).is_none(), "{grip:?}: no strip of icons is left");
        assert_eq!(bed.fixture.by_role(Role::TAB_PANEL).len(), 1, "{grip:?}: the panel shows once, in its window");
    }
}

/// A double click on a floating window's title band collapses its column, as one on a dock column's bar does, and a
/// double click on the collapsed window's band expands it again; the groups keep their state.
#[trial]
fn a_double_click_on_a_floating_windows_band_collapses_and_expands_its_column() {
    let mut bed = bed(with_window(None));
    let band = Pos2::new(WINDOW_AT.left() + 40.0, window_title().y);
    bed.fixture.click_at(band).click_at(band).settle();
    let window = bed.workspace.borrow().layout().floating[0].clone();
    assert!(window.column.iconic, "the band's double click collapsed the column: {:?}", bed.actions.borrow());
    assert!(window.groups().iter().all(|group| !group.minimized), "no group minimized");
    let icon = button_rect(&bed, &title(WINDOW)).expect("the collapsed window shows its icon");
    let band = strip_band(icon);
    bed.fixture.click_at(band).click_at(band).settle();
    assert!(!bed.workspace.borrow().layout().floating[0].column.iconic, "a second double click expanded it: {:?}", bed.actions.borrow());
}

/// A quick double click can deliver the first release and the next down together, as an injected double click does.
#[trial]
fn a_double_click_across_a_shared_release_frame_collapses_a_titled_window() {
    let mut bed = bed_with(with_window(None), DockConfig::default().titled_headers(true).title_bar_docks(false));
    let at = window_title();
    bed.fixture.frame(vec![moved(at)]).frame(vec![press(at)]).frame(vec![release(at), press(at)]).frame(vec![release(at)]).settle();
    assert!(bed.workspace.borrow().layout().floating[0].column.iconic, "the window should collapse once: {:?}", bed.actions.borrow());
}

/// A floating window's title row is its column's bar, with the double arrow and Close and no menu button: a context
/// request on its band opens the window's menu, collapsed or expanded, and the menu's Close entry closes the window.
#[trial]
fn a_context_request_on_a_windows_band_opens_its_menu_and_close_closes_it() {
    for collapsed in [true, false] {
        let mut bed = if collapsed { bed(collapsed_at(WINDOW_AT)) } else { bed(with_window(None)) };
        let band = if collapsed {
            let icon = button_rect(&bed, &title(WINDOW)).expect("the collapsed window shows its icon");
            Pos2::new(icon.left() + 4.0, WINDOW_AT.top() + 6.0)
        } else {
            window_title()
        };
        bed.fixture.frame(vec![moved(band)]);
        bed.fixture.frame(vec![secondary(band, true)]);
        bed.fixture.frame(vec![secondary(band, false)]);
        bed.fixture.settle();
        let tree = bed.fixture.tree();
        let items: Vec<_> =
            bed.fixture.by_role(Role::MENU_ITEM).into_iter().map(|item| (craft_ui::testing::access::name(tree, item.node), item)).collect();
        let names: Vec<_> = items.iter().map(|(name, _)| *name).collect();
        let close = items.iter().find(|(name, _)| name.is_some_and(|name| name.starts_with("Close"))).map(|(_, item)| *item);
        let close = close.unwrap_or_else(|| panic!("collapsed {collapsed}: the band's context request opens the window's menu: {names:?}"));
        bed.fixture.click(&close);
        bed.fixture.settle();
        assert!(bed.workspace.borrow().layout().floating.is_empty(), "collapsed {collapsed}: Close closed the window: {:?}", bed.actions.borrow());
    }
}

/// Nothing goes beside a floating window: a tab dragged over the start side of its group marks the join of the
/// group, not a split; and a tab dropped on a collapsed window's icon joins its group, which stays collapsed.
#[trial]
fn a_drag_over_a_floating_window_joins_or_stacks_and_never_splits() {
    let docked_tab = |bed: &Bed| {
        let tabs = bed.fixture.by_role(Role::TAB);
        let mut docked: Vec<_> = tabs.iter().filter(|tab| !WINDOW_AT.contains(tab.center())).map(|tab| tab.rect).collect();
        docked.sort_by(|a, b| a.min.x.total_cmp(&b.min.x));
        docked.last().copied().expect("the second docked tab shows")
    };
    let mut expanded = bed(with_window(Some(Node::tabs(vec![DOCKED, SECOND], 0))));
    let tab = docked_tab(&expanded);
    let side = Pos2::new(WINDOW_AT.left() + 6.0, WINDOW_AT.center().y + 20.0);
    press_and_move(&mut expanded.fixture, tab.center(), side - tab.center());
    expanded.fixture.frame(Vec::new());
    let mark = drag::mark(expanded.fixture.ctx()).expect("the window takes the drop");
    assert!(matches!(mark, DropMark::Region { .. }), "the start side of a floating group joins it: {mark:?}");
    expanded.fixture.frame(vec![release(side)]).settle();

    let mut window = Floating::single(102, vec![WINDOW], 0, WINDOW_AT);
    window.column.iconic = true;
    let mut collapsed = bed(Layout::new(Some(Node::tabs(vec![DOCKED, SECOND], 0)), vec![window]));
    let tab = docked_tab(&collapsed);
    let icon = button_rect(&collapsed, &title(WINDOW)).expect("the collapsed window shows its icon");
    press_and_move(&mut collapsed.fixture, tab.center(), icon.center() - tab.center());
    collapsed.fixture.frame(Vec::new());
    collapsed.fixture.frame(vec![release(icon.center())]).settle();
    let window = collapsed.workspace.borrow().layout().floating[0].clone();
    assert!(window.groups().len() == 1 && window.contains(&SECOND), "the tab joined the icon's group: {:?}", collapsed.actions.borrow());
    assert!(window.column.iconic, "the window stays collapsed");
}

/// A settled collapsed window runs no more passes than a settled expanded one.
#[trial]
fn a_settled_collapsed_window_runs_no_more_passes_than_an_expanded_one() {
    let passes = |layout: Layout<usize>| {
        let mut bed = bed(layout);
        bed.fixture.idle(3);
        bed.fixture.passes()
    };
    let (collapsed, expanded) = (passes(collapsed_at(WINDOW_AT)), passes(with_window(None)));
    assert!(collapsed <= expanded, "a still frame runs {collapsed} passes collapsed, {expanded} expanded");
}

/// A floating window at the top of the area sits below the top inset (the notice bars it floats over), and goes back up
/// when the inset does.
#[trial]
fn a_floating_window_clears_the_top_inset_and_follows_it() {
    let inset = Rc::new(Cell::new(0.0_f32));
    let seen = Rc::clone(&inset);
    let layout = Layout::new(
        Some(Node::tabs(vec![DOCKED], 0)),
        vec![Floating::single(103, vec![WINDOW], 0, Rect::from_min_size(Pos2::new(130.0, 0.0), Vec2::new(200.0, 120.0)))],
    );
    let held = Rc::new(RefCell::new(Arc::new(Workspace::new(layout))));
    let (shown, specs) = (Rc::clone(&held), Tracked::new(Numbered));
    let mut fixture = Fixture::new(move |ui| {
        let given = shown.borrow().clone();
        let mut panels = Panels::default();
        let _ = DockArea::new("Inset dock", Bind::given(given), &specs, &mut panels, DockConfig::default()).top_inset(seen.get()).show(ui);
    });
    fixture.settle();
    let window_top = |fixture: &Fixture| {
        fixture.by_role(Role::TAB).iter().filter(|tab| tab.rect.left() >= 130.0).map(|tab| tab.rect.top()).fold(f32::INFINITY, f32::min)
    };
    let free = window_top(&fixture);
    assert!(free < 60.0, "without an inset the window is at the top: {free}");
    inset.set(60.0);
    fixture.settle();
    let clear = window_top(&fixture);
    assert!(clear >= free + 59.0, "the window moves down by the 60 point inset: {free} to {clear}");
    inset.set(0.0);
    fixture.settle();
    let back = window_top(&fixture);
    assert!((back - free).abs() < 1.0, "the window goes back up when the notices close: {back}");
}

/// One workspace shown by two areas that keep their windows in the app window, side by side as a theme editor's two
/// previews of one app: each shows the window at the same place in its own area, and moving it in one moves the other's
/// copy alike, never against an edge.
#[trial]
fn one_workspace_in_two_areas_shows_its_window_alike_in_each() {
    const AT: Rect = Rect { min: Pos2::new(40.0, 60.0), max: Pos2::new(240.0, 180.0) };
    let halves = [Rect::from_min_size(Pos2::ZERO, Vec2::new(450.0, 600.0)), Rect::from_min_size(Pos2::new(450.0, 0.0), Vec2::new(450.0, 600.0))];
    let layout = Layout::new(Some(Node::tabs(vec![DOCKED], 0)), vec![Floating::single(100, vec![WINDOW], 0, AT)]);
    let workspace = Rc::new(RefCell::new(Arc::new(Workspace::new(layout))));
    let grips: Rc<RefCell<[Option<Rect>; 2]>> = Rc::default();
    let (held, seen) = (Rc::clone(&workspace), Rc::clone(&grips));
    let specs = Tracked::new(FloatingSpecs);
    let mut fixture = Fixture::new(move |ui| {
        let mut shown = held.borrow().clone();
        for (side, (half, label)) in halves.into_iter().zip(["Left dock", "Right dock"]).enumerate() {
            let config = DockConfig::default().native_windows(false).title_bar_docks(false);
            let out = ui
                .scope_builder(UiBuilder::new().max_rect(half), |ui| {
                    DockArea::new(label, Bind::bound(&mut shown), &specs, &mut Panels::default(), config).show(ui)
                })
                .inner;
            seen.borrow_mut()[side] = out.sources.iter().find(|source| source.kind == SourceKind::WindowGrip(WINDOW)).map(|source| source.rect);
        }
        *held.borrow_mut() = shown;
    });
    fixture.room(Vec2::new(900.0, 600.0)).settle();
    let shown = |grips: &Rc<RefCell<[Option<Rect>; 2]>>| grips.borrow().map(|grip| grip.expect("each area shows the window"));
    let near = |a: Vec2, b: Vec2| (a - b).length() <= SLACK;
    let alike = |[left, right]: [Rect; 2], when: &str| {
        assert!(near(right.min - left.min, halves[1].min - halves[0].min), "{when}: the window shows at one place in each area: {left:?}, {right:?}");
        for (grip, half) in [(left, halves[0]), (right, halves[1])] {
            assert!(
                grip.left() > half.left() + SLACK && grip.right() < half.right() - SLACK && grip.top() > half.top() + SLACK,
                "{when}: the window keeps clear of its area's edges: {grip:?} in {half:?}"
            );
        }
    };
    let before = shown(&grips);
    alike(before, "as shown");

    let by = Vec2::new(60.0, 40.0);
    let from = Pos2::new(before[0].left() + 40.0, before[0].center().y);
    press_and_move(&mut fixture, from, by);
    fixture.frame(vec![release(from + by)]).settle();
    let rect = workspace.borrow().layout().floating.first().expect("the window stays floating").rect;
    assert!(near(rect.min - AT.min, by), "the layout keeps the move from the area's corner: {rect:?}");
    let after = shown(&grips);
    alike(after, "after the move");
    assert!(near(after[0].min - before[0].min, by) && near(after[1].min - before[1].min, by), "both copies moved alike: {before:?} -> {after:?}");
}

/// Two floating windows of one panel each, side by side over the docked root.
const LEFT_AT: Rect = Rect { min: Pos2::new(10.0, 130.0), max: Pos2::new(180.0, 280.0) };
const RIGHT_AT: Rect = Rect { min: Pos2::new(210.0, 30.0), max: Pos2::new(390.0, 180.0) };

fn two_windows() -> Layout<usize> {
    Layout::new(
        Some(Node::tabs(vec![DOCKED], 0)),
        vec![Floating::single(100, vec![WINDOW], 0, LEFT_AT), Floating::single(101, vec![SECOND], 0, RIGHT_AT)],
    )
}

/// The rect of the tab shown inside `window`.
fn tab_inside(bed: &Bed, window: Rect) -> Rect {
    bed.fixture.by_role(Role::TAB).iter().find(|tab| window.contains(tab.center())).expect("the window's tab shows").rect
}

/// Drags the left window's tab to `over` and releases it there.
fn drop_left_tab(bed: &mut Bed, over: Pos2) {
    let from = tab_inside(bed, LEFT_AT).center();
    press_and_move(&mut bed.fixture, from, over - from);
    bed.fixture.frame(Vec::new());
    bed.fixture.frame(vec![release(over)]);
    bed.fixture.settle();
}

/// A floating window's tab dropped on another floating window's tab row joins its group, and dropped on the narrow
/// zone at the bottom of its body stacks below it, whether or not a release no spot takes floats.
#[trial]
fn a_floating_windows_tab_dropped_on_another_window_groups_or_stacks_with_it() {
    for float_on_empty in [true, false] {
        let config = DockConfig::default().float_on_empty_drop(float_on_empty);
        let mut bed = bed_with(two_windows(), config.clone());
        let target = tab_inside(&bed, RIGHT_AT);
        drop_left_tab(&mut bed, Pos2::new(target.right() - 4.0, target.center().y));
        let layout = bed.workspace.borrow().layout().clone();
        let joined: Vec<_> = layout.floating.iter().filter(|window| window.panels().any(|panel| *panel == WINDOW)).collect();
        assert!(
            joined.len() == 1 && joined[0].column.groups.iter().any(|group| group.panels.contains(&WINDOW) && group.panels.contains(&SECOND)),
            "float_on_empty {float_on_empty}: the tab joined the other window's group: {:?} {:?}",
            layout.floating,
            bed.actions.borrow()
        );

        let mut bed = bed_with(two_windows(), config);
        drop_left_tab(&mut bed, Pos2::new(RIGHT_AT.center().x, RIGHT_AT.bottom() - 3.0));
        let layout = bed.workspace.borrow().layout().clone();
        let stacked: Vec<_> = layout.floating.iter().filter(|window| window.panels().any(|panel| *panel == WINDOW)).collect();
        assert!(
            stacked.len() == 1 && stacked[0].panels().any(|panel| *panel == SECOND) && stacked[0].column.groups.len() == 2,
            "float_on_empty {float_on_empty}: the tab stacked below the other window's group: {:?} {:?}",
            layout.floating,
            bed.actions.borrow()
        );
    }
}
