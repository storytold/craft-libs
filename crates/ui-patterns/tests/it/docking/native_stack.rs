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
        let shell = ShellInfo::default().os(os).caps(Caps::native(os));
        let windows = Windows::with(InstallSpec::new(shell, Arc::new(FakeSystem::new())));
        windows.root_info(info(MAIN_AT));
        let in_main = |rect: Rect| rect.translate(-MAIN_AT.min.to_vec2());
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
        let at = |rect: Rect| opened.iter().find(|(_, at)| rect.expand(2.0).contains(*at)).map(|(viewport, _)| *viewport);
        desk.left = at(LEFT_AT).expect("the left palette opens its OS window where it lies");
        desk.right = at(RIGHT_AT).expect("the right palette opens its OS window where it lies");
        desk.windows.own_info(desk.left, info(LEFT_AT));
        desk.windows.own_info(desk.right, right);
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

/// A tab let go over another palette's own title row, which takes no panel, floats its panel where it was let go: the
/// OS window of a palette it was alone in moves under the pointer. The same holds for a palette that lies off the main
/// window and one on a monitor of another scale.
#[trial]
fn a_lone_tab_let_go_over_a_palettes_title_row_moves_its_window_there() {
    let off_main = Rect::from_min_size(Pos2::new(1300.0, 900.0), RIGHT_AT.size());
    for os in SYSTEMS {
        for (right_px, scale) in [(RIGHT_AT, 1.0), (off_main, 1.0), (RIGHT_AT, 2.0)] {
            // A window reports its place in points of its own scale, except on macOS.
            let points = if os == Os::Mac { 1.0 } else { scale };
            let rect = Rect::from_min_max(right_px.min / points, right_px.max / points);
            let mut desk = Desk::on(os, ViewportInfo { native_pixels_per_point: Some(scale), ..info(rect) });
            let from = desk.tab_of(desk.left).center();
            let at = Pos2::new(right_px.center().x, right_px.min.y + 6.0);
            let over = at - LEFT_AT.min.to_vec2();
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
            let case = format!("{os:?}, palette at {right_px:?}, scale {scale}");
            let window = Rect::from_min_size(to.unwrap_or_else(|| panic!("the window moves: {case}")), LEFT_AT.size());
            assert!(window.contains(at) && at.y < window.min.y + 30.0, "the title row is under the pointer at {at:?}: {window:?}, {case}");
            let layout = desk.workspace.layout();
            let kept = layout.floating.iter().find(|window| window.contains(&LEFT)).expect("the panel floats");
            let place = Rect::from_min_size(kept.rect.min + MAIN_AT.min.to_vec2(), kept.rect.size());
            assert!(
                (place.min - window.min).length() < 2.0 && place.size() == window.size(),
                "the layout keeps that place: {place:?}, {window:?}, {case}"
            );
        }
    }
}
