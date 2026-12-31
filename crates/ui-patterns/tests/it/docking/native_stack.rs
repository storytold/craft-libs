//! Two palettes in OS windows of their own over the main window: a panel's tab dragged out of one palette and let go
//! over the other lands in that palette, not in the main window under it.

use craft_behavior::dock::{Action, DockEdge, Floating, Layout, Node, Permissions, Workspace};
use craft_behavior::placement::Placement;
use craft_host::target::{Caps, Os, ShellInfo};
use craft_ui::contract::{Bind, BodyCx, DropMark, PlainData, Role, Tracked};
use craft_ui::docking::{DockConfig, DockPanels, PanelSpec, PanelSpecs};
use craft_ui::patterns::dock::DockArea;
use craft_ui::runtime::InstallSpec;
use craft_ui::runtime::windows::WindowHost;
use craft_ui::testing::pointer::{moved, press, release};
use craft_ui::testing::trial;
use craft_ui::testing::windows::FakeSystem;
use craft_ui_test_kit::windows::{Out, Windows};
use egui::{Event, Modifiers, Pos2, Rect, Ui, Vec2, ViewportCommand, ViewportId, ViewportInfo};
use std::sync::Arc;

/// The systems with palettes in OS windows. Windows keeps a palette above the main window by owning it, the others by
/// its level.
const SYSTEMS: [Os; 3] = [Os::Linux, Os::Mac, Os::Windows];
const DOCKED: usize = 1;
const LEFT: usize = 2;
const RIGHT: usize = 3;
/// The main window on the desktop; both palettes lie over it.
const MAIN_AT: Rect = Rect { min: Pos2::new(100.0, 100.0), max: Pos2::new(1100.0, 800.0) };
/// The palettes on the desktop.
const LEFT_AT: Rect = Rect { min: Pos2::new(200.0, 200.0), max: Pos2::new(450.0, 500.0) };
const RIGHT_AT: Rect = Rect { min: Pos2::new(600.0, 200.0), max: Pos2::new(850.0, 500.0) };

/// Panels named by their number, of which the left palette's stays in the app window if `keeps_left` and the right one's takes
/// no other panel if `right_alone`.
#[derive(PlainData)]
struct Specs {
    keeps_left: bool,
    right_alone: bool,
}

impl PanelSpecs<usize> for Specs {
    fn spec(&self, panel: &usize) -> PanelSpec {
        PanelSpec::new(format!("Panel {panel}")).allow_native(!(self.keeps_left && *panel == LEFT))
    }

    fn permissions(&self, panel: &usize) -> Permissions {
        let takes = !(self.right_alone && *panel == RIGHT);
        Permissions::ALL.accepts_tabs(takes).accepts_splits(takes).shares_column(takes)
    }
}

struct Empty;

impl DockPanels<usize> for Empty {
    fn body(&mut self, _: &usize, _: &mut Ui, _: &mut BodyCx<'_>) {}
}

fn info(rect: Rect) -> ViewportInfo {
    framed(rect, rect)
}

/// A window whose OS frame, `outer`, reaches beyond its content, `inner`.
fn framed(inner: Rect, outer: Rect) -> ViewportInfo {
    ViewportInfo {
        focused: Some(true),
        inner_rect: Some(inner),
        outer_rect: Some(outer),
        native_pixels_per_point: Some(1.0),
        ..ViewportInfo::default()
    }
}

/// The scales of the monitors the windows are on.
#[derive(Clone, Copy, Debug)]
struct Scales {
    main: f32,
    left: f32,
    right: f32,
}

impl Scales {
    const ONE: Self = Self { main: 1.0, left: 1.0, right: 1.0 };
}

/// How many of the units the rects here are in make a point of a window at `scale`: a window reports its place in points
/// of its own scale, except on macOS.
fn points(os: Os, scale: f32) -> f32 {
    if os == Os::Mac { 1.0 } else { scale }
}

fn over(rect: Rect, by: f32) -> Rect {
    Rect::from_min_max(rect.min / by, rect.max / by)
}

fn at_scale(os: Os, info: ViewportInfo, scale: f32) -> ViewportInfo {
    let by = |rect: Rect| over(rect, points(os, scale));
    ViewportInfo { inner_rect: info.inner_rect.map(by), outer_rect: info.outer_rect.map(by), native_pixels_per_point: Some(scale), ..info }
}

/// A dock that floats a release no spot takes, as DesignCraft's does, with the two palettes open where they lie.
struct Desk {
    windows: Windows,
    workspace: Arc<Workspace<usize>>,
    specs: Tracked<Specs>,
    /// The window the left palette shows in: the main one while it is kept in the app window.
    left: ViewportId,
    right: ViewportId,
    /// Whether the main window got the pointer of a drag from a palette in the last frame.
    main_reached: bool,
    /// The keys held in every window from the next frame on.
    held: Modifiers,
}

/// The key that floats a dragged panel wherever it is let go.
const FLOATS: Modifiers = Modifiers { ctrl: true, command: true, ..Modifiers::NONE };

impl Desk {
    /// The desk on `os`, with the right palette's window reporting `right` once it opens.
    fn on(os: Os, right: ViewportInfo) -> Self {
        Self::scaled(os, right, Scales::ONE)
    }

    /// [`Self::on`], with the windows on monitors of `scales`.
    fn scaled(os: Os, right: ViewportInfo, scales: Scales) -> Self {
        Self::open(os, right, scales, |_| false)
    }

    /// [`Self::scaled`], with the left palette's window as `left` changes it, which tells whether it stays in the app window.
    fn open(os: Os, right: ViewportInfo, scales: Scales, left: impl FnOnce(&mut Floating<usize>) -> bool) -> Self {
        let shell = ShellInfo::default().os(os).caps(Caps::native(os));
        let windows = Windows::with(InstallSpec::new(shell, Arc::new(FakeSystem::new())));
        windows.root_info(at_scale(os, info(MAIN_AT), scales.main));
        let in_main = |rect: Rect| over(rect.translate(-MAIN_AT.min.to_vec2()), points(os, scales.main));
        let mut palette = Floating::single(100, vec![LEFT], 0, in_main(LEFT_AT));
        let specs = Tracked::new(Specs { keeps_left: left(&mut palette), right_alone: false });
        let floating = vec![palette, Floating::single(101, vec![RIGHT], 0, in_main(RIGHT_AT))];
        let workspace = Arc::new(Workspace::new(Layout::new(Some(Node::tabs(vec![DOCKED], 0)), floating)));
        let mut desk =
            Desk { windows, workspace, specs, left: ViewportId::ROOT, right: ViewportId::ROOT, main_reached: false, held: Modifiers::NONE };
        let mut opened = Vec::new();
        for _ in 0..3 {
            let out = desk.frame(vec![]);
            opened.extend(
                out.builders
                    .iter()
                    .filter(|(viewport, _)| *viewport != ViewportId::ROOT)
                    .filter_map(|(viewport, builder)| builder.position.map(|at| (*viewport, at))),
            );
        }
        let at = |rect: Rect| opened.iter().find(|(_, at)| rect.expand(2.0).contains(*at * points(os, scales.main))).map(|(viewport, _)| *viewport);
        desk.right = at(RIGHT_AT).expect("the right palette opens its OS window where it lies");
        if !desk.specs.keeps_left {
            // A collapsed one opens at one side of its rect.
            let other = opened.iter().find(|(viewport, _)| *viewport != desk.right).map(|(viewport, _)| *viewport);
            desk.left = other.expect("the left palette opens its OS window");
            desk.windows.own_info(desk.left, at_scale(os, info(LEFT_AT), scales.left));
        }
        desk.windows.own_info(desk.right, at_scale(os, right, scales.right));
        for _ in 0..3 {
            desk.frame(vec![]);
        }
        desk
    }

    /// One frame; `left` events go to the window the left palette shows in.
    fn frame(&mut self, mut left: Vec<Event>) -> Out {
        self.windows.child_modifiers(self.held);
        for event in &mut left {
            if let Event::PointerButton { modifiers, .. } = event {
                *modifiers = self.held;
            }
        }
        let mut root = vec![Event::ModifiersChanged(self.held)];
        if self.left == ViewportId::ROOT {
            root.append(&mut left);
        }
        if !left.is_empty() {
            self.windows.send(self.left, left);
        }
        let Desk { windows, workspace, specs, main_reached, .. } = self;
        windows.frame(root, vec![], |ui| {
            *main_reached = craft_ui::runtime::drag::cross_window_pointer(ui.ctx(), ViewportId::ROOT).is_some();
            let mut panels = Empty;
            let config = DockConfig::default().float_on_empty_drop(true);
            DockArea::new("Dock", Bind::bound(&mut *workspace), &*specs, &mut panels, config).show(ui);
        })
    }

    /// The tab the palette `viewport` shows, in its window's points.
    fn tab_of(&mut self, viewport: ViewportId) -> Rect {
        let out = self.frame(vec![]);
        let tree = &out.trees.iter().find(|(shown, _)| *shown == viewport).expect("the palette ran a pass").1;
        tree.with_role(Role::TAB).into_iter().find_map(|key| tree.bounds_of(key)).expect("the palette shows its tab")
    }

    /// The tab or icon named after the left palette's panel, in the points of the window it shows in.
    fn left_handle(&mut self, role: Role) -> Rect {
        let out = self.frame(vec![]);
        let tree = &out.trees.iter().find(|(shown, _)| *shown == self.left).expect("the window ran a pass").1;
        let named = tree.with_role(role).into_iter().filter(|key| tree.name_of(*key) == Some("Panel 2"));
        named.filter_map(|key| tree.bounds_of(key)).next().expect("the palette shows its panel's handle")
    }

    /// Drags from `from` to `to`, both in the points of the left palette's window, and lets go there.
    fn drag(&mut self, from: Pos2, to: Pos2) {
        self.hover(from, to);
        for events in [vec![release(to)], vec![], vec![], vec![]] {
            self.frame(events);
        }
    }

    /// The first part of [`Self::drag`], up to the release: the area marked then, in the points of the window that marks it.
    fn hover(&mut self, from: Pos2, to: Pos2) -> Option<Rect> {
        self.frame(vec![moved(from)]);
        self.frame(vec![press(from)]);
        for step in 1..=4 {
            self.frame(vec![moved(from + (to - from) * (step as f32 / 4.0))]);
        }
        for _ in 0..3 {
            self.frame(vec![]);
        }
        match craft_ui::runtime::drag::mark(&self.windows.ctx) {
            Some(DropMark::Region { area, .. }) => Some(area),
            _ => None,
        }
    }

    fn left_floating(&self) -> &Floating<usize> {
        self.workspace.layout().floating.iter().find(|window| window.contains(&LEFT)).expect("the left palette floats")
    }
}

/// A tab dragged from one palette and let go on the other palette's tab joins that palette's group, though the main
/// window, which floats a release no spot takes, lies under the pointer too.
#[trial]
fn a_tab_dragged_from_one_palette_onto_another_joins_it_and_not_the_main_window_under_it() {
    for os in SYSTEMS {
        let mut desk = Desk::on(os, info(RIGHT_AT));
        let from = desk.tab_of(desk.left).center();
        let target = desk.tab_of(desk.right);
        // The left window holds the pointer while its button is down: it sees the pointer in its own points, outside it.
        let over = RIGHT_AT.min + Vec2::new(target.right() - 4.0, target.center().y) - LEFT_AT.min.to_vec2();
        desk.frame(vec![moved(from)]);
        desk.frame(vec![press(from)]);
        for step in 1..=4 {
            desk.frame(vec![moved(from + (over - from) * (step as f32 / 4.0))]);
        }
        desk.frame(vec![]);
        desk.frame(vec![release(over)]);
        for _ in 0..3 {
            desk.frame(vec![]);
        }
        let layout = desk.workspace.layout();
        let holding: Vec<_> = layout.floating.iter().filter(|window| window.contains(&LEFT)).collect();
        assert!(
            holding.len() == 1 && holding[0].column.groups.iter().any(|group| group.panels.contains(&LEFT) && group.panels.contains(&RIGHT)),
            "{os:?}: the tab joins the right palette's group: {:?}",
            layout.floating
        );
    }
}

/// A palette in an OS window takes a tab as a group on top at its title row. One that takes no other panel keeps the drop from
/// the main window under it: nothing floats or docks there.
#[trial]
fn a_tab_let_go_over_another_palette_goes_on_top_at_its_title_row_and_stays_where_the_palette_takes_none() {
    for os in SYSTEMS {
        for right_alone in [false, true] {
            let mut desk = Desk::on(os, info(RIGHT_AT));
            desk.specs = Tracked::new(Specs { keeps_left: false, right_alone });
            let before = desk.workspace.layout().clone();
            let from = desk.tab_of(desk.left).center();
            let at = if right_alone { RIGHT_AT.center() } else { Pos2::new(RIGHT_AT.center().x, RIGHT_AT.min.y + 6.0) };
            let mark = desk.hover(from, at - LEFT_AT.min.to_vec2());
            assert_eq!(mark.is_some(), !right_alone, "{os:?}, right_alone {right_alone}: only a palette that takes the tab marks it");
            for events in [vec![release(at - LEFT_AT.min.to_vec2())], vec![], vec![], vec![]] {
                desk.frame(events);
            }
            let layout = desk.workspace.layout();
            if right_alone {
                assert_eq!(*layout, before, "{os:?}: the tab stays in its palette");
                continue;
            }
            let window = layout.floating.iter().find(|window| window.contains(&LEFT)).expect("the tab floats");
            let groups: Vec<_> = window.column.groups.iter().map(|group| group.panels.clone()).collect();
            assert_eq!(groups, [vec![LEFT], vec![RIGHT]], "{os:?}: a group above the palette's own");
        }
    }
}

/// The right palette's OS title bar lies outside its content and over the main window's dock. A tab dragged onto it and
/// let go there never reaches the main window, which neither docks it nor floats it: no window takes it, so the palette
/// it came from tears it off where it was let go. Beside the title bar the main window gets the same drag.
#[trial]
fn a_tab_let_go_over_a_palettes_title_bar_does_not_reach_the_main_window_under_it() {
    for os in SYSTEMS {
        let title = Rect::from_min_max(Pos2::new(RIGHT_AT.min.x, RIGHT_AT.min.y - 30.0), RIGHT_AT.max);
        let mut desk = Desk::on(os, framed(RIGHT_AT, title));
        let from = desk.tab_of(desk.left).center();
        let over = Pos2::new(RIGHT_AT.center().x, RIGHT_AT.min.y - 15.0) - LEFT_AT.min.to_vec2();
        desk.frame(vec![moved(from)]);
        desk.frame(vec![press(from)]);
        for step in 1..=4 {
            desk.frame(vec![moved(from + (over - from) * (step as f32 / 4.0))]);
        }
        desk.frame(vec![moved(over - Vec2::new(0.0, 40.0))]);
        desk.frame(vec![]);
        assert!(desk.main_reached, "{os:?}: the main window gets the drag above the title bar");
        desk.frame(vec![moved(over)]);
        desk.frame(vec![]);
        assert!(!desk.main_reached, "{os:?}: the title bar keeps the drag from the main window");
        desk.frame(vec![release(over)]);
        for _ in 0..3 {
            desk.frame(vec![]);
            assert!(!desk.main_reached, "{os:?}: the title bar keeps the release from the main window");
        }
        let layout = desk.workspace.layout();
        let holding: Vec<_> = layout.floating.iter().filter(|window| window.contains(&LEFT)).map(|window| window.id).collect();
        assert_eq!(holding, [100], "{os:?}: the tab floats from its own palette and is not docked: {layout:?}");
    }
}

/// A panel alone in its palette, let go by its tab where it floats, moves its OS window under the pointer: over its own title
/// row, over the bare desktop and, with the key that floats it, over another palette's title row, on the main window or off
/// it, on monitors of any scales.
#[trial]
fn a_lone_tab_let_go_where_it_floats_moves_its_window_there() {
    let off_main = Rect::from_min_size(Pos2::new(1300.0, 900.0), RIGHT_AT.size());
    let low = Rect::from_min_size(Pos2::new(600.0, 760.0), RIGHT_AT.size());
    let title_of = |rect: Rect| Pos2::new(rect.center().x, rect.min.y + 6.0);
    let places = [
        (RIGHT_AT, title_of(RIGHT_AT), FLOATS),
        (off_main, title_of(off_main), FLOATS),
        (low, title_of(low), FLOATS),
        (RIGHT_AT, title_of(LEFT_AT), Modifiers::NONE),
        (RIGHT_AT, Pos2::new(1500.0, 300.0), Modifiers::NONE),
    ];
    let scales = [
        Scales::ONE,
        Scales { right: 2.0, ..Scales::ONE },
        Scales { left: 2.0, ..Scales::ONE },
        Scales { main: 2.0, ..Scales::ONE },
        Scales { left: 1.5, right: 2.0, ..Scales::ONE },
    ];
    let mut wrong = Vec::new();
    for os in SYSTEMS {
        for ((right_at, at, held), scales) in places.into_iter().flat_map(|place| scales.map(|scales| (place, scales))) {
            let mut desk = Desk::scaled(os, info(right_at), scales);
            desk.held = held;
            let own = points(os, scales.left);
            let from = desk.tab_of(desk.left).center();
            let over = Pos2::ZERO + (at - LEFT_AT.min) / own;
            desk.frame(vec![moved(from)]);
            desk.frame(vec![press(from)]);
            for step in 1..=4 {
                desk.frame(vec![moved(from + (over - from) * (step as f32 / 4.0))]);
            }
            desk.frame(vec![]);
            let left = desk.left;
            let mut to = None;
            for events in [vec![release(over)], vec![], vec![], vec![]] {
                for (viewport, command) in desk.frame(events).commands {
                    if let (true, ViewportCommand::OuterPosition(position)) = (viewport == left, command) {
                        to = Some(position);
                    }
                }
            }
            let layout = desk.workspace.layout();
            let kept = layout.floating.iter().find(|window| window.contains(&LEFT)).map(|window| window.rect);
            let main = points(os, scales.main);
            // The layout keeps an open palette's rect from the main window's corner, in the palette's own points.
            let place = kept.map(|rect| Pos2::ZERO + (rect.min.to_vec2() + MAIN_AT.min.to_vec2() / main) * own);
            let window = to.map(|to| Rect::from_min_size(Pos2::ZERO + to.to_vec2() * own, LEFT_AT.size()));
            let under = window.is_some_and(|window| window.contains(at) && at.y < window.min.y + 30.0 * own);
            let same = window.zip(place).is_some_and(|(window, place)| (window.min - place).length() < 2.0 * own);
            if !under || !same {
                wrong.push(format!("{os:?}, let go at {at:?}, right palette at {right_at:?}, {scales:?}: sent to {window:?}, kept at {place:?}"));
            }
        }
    }
    assert!(wrong.is_empty(), "the title row is under the pointer and the layout keeps that place:\n{}", wrong.join("\n"));
}

/// A lone panel kept in the app window, which has a placement of an OS window from before, floated over another palette's
/// title row lands in the main window under the pointer, whatever the scales of the placement and the monitors.
#[trial]
fn a_lone_tab_kept_in_the_app_window_lands_under_the_pointer_whatever_its_saved_scale() {
    let at = Pos2::new(RIGHT_AT.center().x, RIGHT_AT.min.y + 6.0);
    let mut wrong = Vec::new();
    for os in SYSTEMS {
        for (main, saved, right) in [(1.0, 2.0, 1.0), (2.0, 1.0, 1.0), (1.0, 1.5, 2.0)] {
            let mut desk = Desk::open(os, info(RIGHT_AT), Scales { main, right, ..Scales::ONE }, |palette| {
                palette.native = Some(Placement::new(palette.rect.size().into(), saved));
                true
            });
            desk.held = FLOATS;
            let from = desk.left_handle(Role::TAB).center();
            let to = Pos2::ZERO + (at - MAIN_AT.min) / points(os, main);
            desk.drag(from, to);
            let rect = desk.left_floating().rect;
            if !(rect.contains(to) && to.y < rect.min.y + 30.0) {
                wrong.push(format!("{os:?}, main window at {main}, saved at {saved}, right palette at {right}: let go at {to:?}, lies at {rect:?}"));
            }
        }
    }
    assert!(wrong.is_empty(), "the title row is under the pointer:\n{}", wrong.join("\n"));
}

/// A lone panel kept in the app window, floated over a palette beside the main window's content, goes to the place the mark in
/// that palette covers on the screen, inside the main window. A placement of an OS window from before then has that place,
/// whatever scale it was saved at.
#[trial]
fn a_lone_tab_kept_in_the_app_window_goes_inside_it_where_the_mark_showed() {
    let mut wrong = Vec::new();
    for os in SYSTEMS {
        for (main, saved, right) in [(1.0, 1.0, 1.0), (1.0, 2.0, 1.0), (2.0, 1.0, 1.0), (1.0, 1.5, 2.0)] {
            // The main window's content is 800 points wide.
            let to = Pos2::new(900.0, 100.0);
            let at = MAIN_AT.min + to.to_vec2() * points(os, main);
            let right_at = Rect::from_min_size(at - Vec2::new(125.0, 6.0), RIGHT_AT.size());
            let mut desk = Desk::open(os, info(right_at), Scales { main, right, ..Scales::ONE }, |palette| {
                palette.native = Some(Placement::new(palette.rect.size().into(), saved));
                true
            });
            desk.held = FLOATS;
            let from = desk.left_handle(Role::TAB).center();
            let mark = desk.hover(from, to).expect("the other palette marks the place");
            for events in [vec![release(to)], vec![], vec![]] {
                desk.frame(events);
            }
            let window = desk.left_floating().clone();
            let on_screen = |corner: Pos2, from: Rect, scale: f32| from.min + corner.to_vec2() * points(os, scale);
            let marked = [mark.min, mark.max].map(|corner| on_screen(corner, right_at, right));
            let lies = [window.rect.min, window.rect.max].map(|corner| on_screen(corner, MAIN_AT, main));
            let native = window.native.as_ref().expect("the placement stays");
            let recorded = Pos2::from(native.position().expect("it has a place")) * points(os, native.scale);
            let near = |a: Pos2, b: Pos2| (a - b).length() < 2.0;
            let inside = window.rect.min.x >= 0.0 && window.rect.max.x <= 800.0;
            if !(inside && near(marked[0], lies[0]) && near(marked[1], lies[1]) && near(recorded, lies[0])) {
                wrong.push(format!(
                    "{os:?}, main window at {main}, saved at {saved}, right palette at {right}: marked {marked:?}, lies at {lies:?}, recorded at {recorded:?}"
                ));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// The mark in another palette of a palette in an OS window that floats over it starts where that window goes, and is as wide in the other
/// palette's points as the window in its own, expanded or collapsed: a window keeps its size in points on a monitor of
/// another scale.
#[trial]
fn the_mark_of_a_palette_over_another_starts_where_its_window_goes_and_is_as_wide_at_every_scale() {
    let at = Pos2::new(RIGHT_AT.center().x, RIGHT_AT.min.y + 6.0);
    let mut wrong = Vec::new();
    for os in SYSTEMS {
        for ((left, right), collapsed) in
            [(1.0, 1.0), (1.0, 2.0), (2.0, 1.0), (1.5, 2.0)].into_iter().flat_map(|scales| [(scales, false), (scales, true)])
        {
            let mut desk = Desk::open(os, info(RIGHT_AT), Scales { left, right, ..Scales::ONE }, |palette| {
                palette.column.iconic = collapsed;
                false
            });
            desk.held = FLOATS;
            let own = points(os, left);
            let from = desk.left_handle(if collapsed { Role::BUTTON } else { Role::TAB }).center();
            let window = |desk: &Desk| desk.windows.facts(desk.left).inner_rect.expect("the palette's window reports its place");
            let to = at / own - window(&desk).min.to_vec2();
            let mark = desk.hover(from, to).expect("the other palette marks the place");
            for events in [vec![release(to)], vec![], vec![], vec![]] {
                desk.frame(events);
            }
            let marked = RIGHT_AT.min + mark.min.to_vec2() * points(os, right);
            let goes = window(&desk);
            if (marked - goes.min * own).length() > 2.0 || (mark.width() - goes.width()).abs() > 1.0 {
                let state = if collapsed { "collapsed" } else { "expanded" };
                wrong.push(format!(
                    "{os:?}, {state} palette at {left}, over one at {right}: marked at {marked:?}, {} wide, goes to {:?}, {} wide",
                    mark.width(),
                    goes.min * own,
                    goes.width()
                ));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// A palette floated over another palette's title row keeps to the edge of the main window nearer the pointer when it is
/// collapsed, before the drag or after it, also where a point of its own scale is larger or smaller than one of the main
/// window's.
#[trial]
fn a_collapsed_palette_keeps_to_the_main_windows_nearer_edge_at_every_scale() {
    let mut wrong = Vec::new();
    // Where the pointer lets go from the main window's left side, in the units of the rects here.
    let places = [(1.0, 2.0, 300.0), (1.0, 2.0, 700.0), (2.0, 1.0, 600.0), (2.0, 1.0, 1000.0)];
    for os in SYSTEMS {
        for ((main, left, x), collapsed) in places.into_iter().flat_map(|place| [true, false].map(|collapsed| (place, collapsed))) {
            // The dock is as wide as the main window's content, 800 points at every scale.
            let edge = if x / points(os, main) < 400.0 { DockEdge::Start } else { DockEdge::End };
            let right_at = Rect::from_min_size(Pos2::new(MAIN_AT.min.x + x - 125.0, 520.0), RIGHT_AT.size());
            let mut desk = Desk::open(os, info(right_at), Scales { main, left, right: 1.0 }, |palette| {
                palette.column.iconic = collapsed;
                palette.edge = collapsed.then_some(if edge == DockEdge::End { DockEdge::Start } else { DockEdge::End });
                false
            });
            desk.held = FLOATS;
            let from = desk.left_handle(if collapsed { Role::BUTTON } else { Role::TAB }).center();
            let at = Pos2::new(MAIN_AT.min.x + x, right_at.min.y + 6.0);
            // A collapsed window is as wide as the strip, at the side of its rect the strip keeps to.
            let window = |desk: &Desk| WindowHost::of(&desk.windows.ctx).facts(desk.left).expect("the palette's window reports its place").inner;
            desk.drag(from, at / points(os, left) - window(&desk).min.to_vec2());
            if !collapsed {
                let workspace = Arc::make_mut(&mut desk.workspace);
                workspace.apply(Action::set_iconic(LEFT, true), false, |_| Permissions::ALL).expect("the column collapses");
                for _ in 0..3 {
                    desk.frame(vec![]);
                }
            }
            let (kept, strip) = (desk.left_floating(), window(&desk));
            let rect = kept.rect.translate(MAIN_AT.min.to_vec2() / points(os, main));
            let shown = if (strip.left() - rect.left()).abs() < (strip.right() - rect.right()).abs() { DockEdge::Start } else { DockEdge::End };
            if !kept.column.iconic || shown != edge || kept.edge.is_some_and(|kept| kept != edge) {
                let state = if collapsed { "collapsed" } else { "expanded" };
                wrong.push(format!(
                    "{os:?}, main window at {main}, {state} palette at {left}, let go at {x}: {:?}, shown at {shown:?}, not {edge:?}",
                    kept.edge
                ));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// A collapsed palette saved at a place of its own, with no edge kept, opens with its strip at the edge of the main window
/// nearer it, and once its window reports itself the dock neither moves it nor keeps another edge, on monitors of any
/// scales.
#[trial]
fn a_collapsed_palette_opens_at_its_saved_place_and_stays_there_at_every_scale() {
    let mut wrong = Vec::new();
    for os in SYSTEMS {
        // The scales of the main window and the palette, and where its rect lies on the desktop.
        for (main, scale, x) in [(1.0, 2.0, 700.0), (2.0, 1.0, 600.0), (1.0, 1.0, 700.0), (1.5, 1.0, 500.0)] {
            let shell = ShellInfo::default().os(os).caps(Caps::native(os));
            let windows = Windows::with(InstallSpec::new(shell, Arc::new(FakeSystem::new())));
            windows.root_info(at_scale(os, info(MAIN_AT), main));
            let size = Vec2::new(250.0, 300.0);
            let at = Pos2::new(x, 200.0) / points(os, scale);
            let corner = MAIN_AT.min.to_vec2() / points(os, main);
            let mut palette = Floating::single(100, vec![LEFT], 0, Rect::from_min_size(at - corner, size));
            palette.column.iconic = true;
            let mut native = Placement::new(size.into(), scale);
            (native.normal.pos, native.position_px) = (at.into(), Some([(at.x * scale) as i32, (at.y * scale) as i32]));
            palette.native = Some(native);
            let workspace = Arc::new(Workspace::new(Layout::new(Some(Node::tabs(vec![DOCKED], 0)), vec![palette])));
            let specs = Tracked::new(Specs { keeps_left: false, right_alone: false });
            let mut desk =
                Desk { windows, workspace, specs, left: ViewportId::ROOT, right: ViewportId::ROOT, main_reached: false, held: Modifiers::NONE };
            let first = desk.frame(vec![]);
            let (palette, builder) = first.builders.iter().find(|(viewport, _)| *viewport != ViewportId::ROOT).expect("the palette opens");
            let strip = Rect::from_min_size(builder.position.expect("at a place"), builder.inner_size.expect("with a size"));
            let middle = (at.x + size.x / 2.0) * points(os, scale) - MAIN_AT.min.x;
            let left = if middle < 400.0 * points(os, main) { at.x } else { at.x + size.x - strip.width() };
            let reported = ViewportInfo { native_pixels_per_point: Some(scale), ..info(strip) };
            desk.windows.own_info(*palette, reported);
            let mut moves = Vec::new();
            for _ in 0..4 {
                let commands = desk.frame(vec![]).commands.into_iter().filter(|(viewport, _)| viewport == palette);
                moves.extend(commands.map(|(_, command)| command).filter(|command| matches!(command, ViewportCommand::OuterPosition(_))));
            }
            let edge = desk.left_floating().edge;
            if (strip.left() - left).abs() > 1.0 || !moves.is_empty() || edge.is_some() {
                wrong.push(format!(
                    "{os:?}, main window at {main}, palette at {scale}: opens at {strip:?}, not at x {left}, then {moves:?}, {edge:?}"
                ));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// A palette's tab let go on a spot of the main window in the frame in which the pointer leaves that palette docks there: the
/// palette covered the main window until then. One let go beside every window floats there, as before.
#[trial]
fn a_tab_that_leaves_its_palette_as_it_is_let_go_docks_on_the_main_windows_spot() {
    let mut wrong = Vec::new();
    for os in SYSTEMS {
        // Desktop points: at the bottom of the main window's area, below both palettes, and right of the main window.
        for (released, docks) in [(Pos2::new(500.0, 680.0), true), (Pos2::new(1400.0, 600.0), false)] {
            let mut desk = Desk::on(os, info(RIGHT_AT));
            let from = desk.tab_of(desk.left).center();
            let inside = LEFT_AT.size().to_pos2() - Vec2::splat(40.0);
            for events in [vec![moved(from)], vec![press(from)], vec![moved(from.lerp(inside, 0.5))], vec![moved(inside)], vec![], vec![]] {
                desk.frame(events);
            }
            let to = released - LEFT_AT.min.to_vec2();
            desk.frame(vec![moved(to), release(to)]);
            for _ in 0..5 {
                desk.frame(vec![]);
            }
            let layout = desk.workspace.layout();
            let docked = layout.contains(&LEFT) && layout.floating.iter().all(|window| !window.contains(&LEFT));
            let there = docks || desk.left_floating().native.as_ref().and_then(|native| native.position()).is_some_and(|at| at[0] > MAIN_AT.max.x);
            if docked != docks || !there {
                wrong.push(format!("{os:?}, let go at {released:?}: {layout:?}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// A lone panel floated over another palette's title row lands where the button went up, though that palette's window moves
/// before the drop is delivered.
#[trial]
fn a_tab_let_go_over_a_palette_that_then_moves_floats_where_it_was_let_go() {
    let at = Pos2::new(RIGHT_AT.center().x, RIGHT_AT.min.y + 6.0);
    let mut wrong = Vec::new();
    for os in SYSTEMS {
        for scales in [Scales::ONE, Scales { right: 2.0, ..Scales::ONE }] {
            let float = |moves: bool| {
                let mut desk = Desk::scaled(os, info(RIGHT_AT), scales);
                desk.held = FLOATS;
                let from = desk.tab_of(desk.left).center();
                let to = Pos2::ZERO + (at - LEFT_AT.min);
                for events in [vec![moved(from)], vec![press(from)], vec![moved(from.lerp(to, 0.5))], vec![moved(to)], vec![], vec![release(to)]] {
                    desk.frame(events);
                }
                if moves {
                    // Along its title row, which stays under the release.
                    let there = RIGHT_AT.translate(Vec2::new(-60.0, 0.0));
                    desk.windows.own_info(desk.right, at_scale(os, info(there), scales.right));
                }
                for _ in 0..3 {
                    desk.frame(vec![]);
                }
                desk.left_floating().rect
            };
            let (still, moving) = (float(false), float(true));
            if (still.min - moving.min).length() > 0.5 {
                wrong.push(format!("{os:?}, {scales:?}: at {moving:?}, not {still:?}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}
