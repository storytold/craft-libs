//! Two palettes in OS windows of their own over the main window: a panel's tab dragged out of one palette and let go
//! over the other lands in that palette, not in the main window under it.

use super::Numbered;
use craft_behavior::dock::{Floating, Layout, Node, Workspace};
use craft_host::target::{Caps, Os, ShellInfo};
use craft_ui::contract::{Bind, BodyCx, Role, Tracked};
use craft_ui::docking::{DockConfig, DockPanels};
use craft_ui::patterns::dock::DockArea;
use craft_ui::runtime::InstallSpec;
use craft_ui::testing::pointer::{moved, press, release};
use craft_ui::testing::trial;
use craft_ui::testing::windows::FakeSystem;
use craft_ui_test_kit::windows::{Out, Windows};
use egui::{Event, Pos2, Rect, Ui, Vec2, ViewportCommand, ViewportId, ViewportInfo};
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
    specs: Tracked<Numbered>,
    left: ViewportId,
    right: ViewportId,
    /// Whether the main window got the pointer of a drag from a palette in the last frame.
    main_reached: bool,
}

impl Desk {
    /// The desk on `os`, with the right palette's window reporting `right` once it opens.
    fn on(os: Os, right: ViewportInfo) -> Self {
        Self::scaled(os, right, Scales::ONE)
    }

    /// [`Self::on`], with the windows on monitors of `scales`.
    fn scaled(os: Os, right: ViewportInfo, scales: Scales) -> Self {
        let shell = ShellInfo::default().os(os).caps(Caps::native(os));
        let windows = Windows::with(InstallSpec::new(shell, Arc::new(FakeSystem::new())));
        windows.root_info(at_scale(os, info(MAIN_AT), scales.main));
        let in_main = |rect: Rect| over(rect.translate(-MAIN_AT.min.to_vec2()), points(os, scales.main));
        let floating = vec![Floating::single(100, vec![LEFT], 0, in_main(LEFT_AT)), Floating::single(101, vec![RIGHT], 0, in_main(RIGHT_AT))];
        let workspace = Arc::new(Workspace::new(Layout::new(Some(Node::tabs(vec![DOCKED], 0)), floating)));
        let mut desk =
            Desk { windows, workspace, specs: Tracked::new(Numbered), left: ViewportId::ROOT, right: ViewportId::ROOT, main_reached: false };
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
        desk.left = at(LEFT_AT).expect("the left palette opens its OS window where it lies");
        desk.right = at(RIGHT_AT).expect("the right palette opens its OS window where it lies");
        desk.windows.own_info(desk.left, at_scale(os, info(LEFT_AT), scales.left));
        desk.windows.own_info(desk.right, at_scale(os, right, scales.right));
        for _ in 0..3 {
            desk.frame(vec![]);
        }
        desk
    }

    /// One frame; `left` events go to the left palette's window.
    fn frame(&mut self, left: Vec<Event>) -> Out {
        if !left.is_empty() {
            self.windows.send(self.left, left);
        }
        let Desk { windows, workspace, specs, main_reached, .. } = self;
        windows.frame(vec![], vec![], |ui| {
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

/// A panel alone in its palette, let go by its tab where nothing takes it, moves its OS window under the pointer: over
/// another palette's own title row, on the main window or off it, over its own title row and over the bare desktop, on
/// monitors of any scales.
#[trial]
fn a_lone_tab_let_go_where_nothing_takes_it_moves_its_window_there() {
    let off_main = Rect::from_min_size(Pos2::new(1300.0, 900.0), RIGHT_AT.size());
    let low = Rect::from_min_size(Pos2::new(600.0, 760.0), RIGHT_AT.size());
    let title_of = |rect: Rect| Pos2::new(rect.center().x, rect.min.y + 6.0);
    let places = [
        (RIGHT_AT, title_of(RIGHT_AT)),
        (off_main, title_of(off_main)),
        (low, title_of(low)),
        (RIGHT_AT, title_of(LEFT_AT)),
        (RIGHT_AT, Pos2::new(1500.0, 300.0)),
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
        for ((right_at, at), scales) in places.into_iter().flat_map(|place| scales.map(|scales| (place, scales))) {
            let mut desk = Desk::scaled(os, info(right_at), scales);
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
