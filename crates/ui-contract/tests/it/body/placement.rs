//! Caller-owned placement: a layer whose overlay is `placed` shows at the caller's rect and reports the user's moves
//! and resizes as `PlacementChange`s, within the overlay's bounds and size limits; a viewport mount hands the move
//! and resize to the OS window.

use craft_behavior::overlay::{Align, Side};
use craft_behavior::{GesturePhase, Sense};
use craft_theme::{Contrast, Mode};
use craft_ui::contract::SaveKey;
use craft_ui::contract::overlay::{Anchor, DragBounds, FloatPlace, OverlayFit, Place, PlacementChange, PlacementKind, PopupRegion, ResizeEdges};
use craft_ui::contract::{
    BodyCx, Common, Component, Container, ContainerProps, Cx, DragBand, HeaderRegion, MemoProps, MemoView, Mount, Overlay, Props as _, Role, Scroll,
    Show as _, ShowCollection as _, ShowContainer as _, SizeLimits, Sizing,
};
use craft_ui::layout::BodyLayout;
use craft_ui::runtime::commands::{self, CommandSet, FireSource, WindowCommand};
use craft_ui::runtime::env::{Direction, Overrides, with_env};
use craft_ui::runtime::windows::{ResizeEdge, WindowHost};
use craft_ui::style::StyleCx;
use craft_ui::testing::input::key_press;
use craft_ui::testing::layout::{allocate, in_region};
use craft_ui::testing::{Frames, MemoRun, audit_replays, last_frame_memo_runs, pointer, trial};
use craft_ui_test_kit::contract::{PlainStyle, Probe, Seen};
use egui::{Align2, Id, Key, Modifiers, Pos2, Rect, Response, Ui, Vec2};
use std::cell::{Cell, RefCell};

use super::super::collection::kit::{Count, List, Row};

const SLACK: f32 = 1.5;
const MOVE: Vec2 = Vec2::new(40.0, 30.0);
const BODY: Vec2 = Vec2::new(120.0, 60.0);
const HEADER: Vec2 = Vec2::new(100.0, 24.0);
/// Where the caller places the layer, and the screen rect it keeps the layer in.
const START: Rect = Rect { min: Pos2::new(60.0, 70.0), max: Pos2::new(280.0, 210.0) };

/// A container that reports the placement changes it is given.
#[derive(craft_ui::contract::Component)]
#[component(container)]
struct Pane<'a> {
    #[common]
    common: Common,
    #[container]
    props: ContainerProps,
    log: &'a RefCell<Vec<PlacementChange>>,
}

#[derive(craft_ui::contract::Component)]
#[component(container)]
struct FocusPane<'a> {
    #[common]
    common: Common,
    #[container]
    props: ContainerProps,
    log: &'a RefCell<Vec<PlacementChange>>,
    focus_press: &'a RefCell<Vec<(bool, bool, Option<Id>)>>,
    grip: Option<(ResizeEdge, &'a Cell<Option<Rect>>)>,
}

impl Component for Pane<'_> {
    const ROLE: Role = Role::GROUP;
    type Style = PlainStyle;
    type Output = Response;

    fn style(_: &StyleCx<'_>, _: PaneStyleKey) -> PlainStyle {
        PlainStyle::default()
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}

impl Container for Pane<'_> {
    fn header(&mut self, ui: &mut Ui, _: &mut BodyCx<'_>) {
        allocate(ui, HEADER);
    }

    fn placement_changed(&mut self, change: &PlacementChange) {
        self.log.borrow_mut().push(*change);
    }
}

impl Component for FocusPane<'_> {
    const ROLE: Role = Role::GROUP;
    type Style = PlainStyle;
    type Output = Response;

    fn style(_: &StyleCx<'_>, _: FocusPaneStyleKey) -> PlainStyle {
        PlainStyle::default()
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        let (ctx, id) = (cx.core.ctx.clone(), cx.core.id);
        let focused = commands::focus_within(&ctx, id);
        let pressed = craft_ui::runtime::pointer::frame(&ctx).press.is_some();
        let stop = craft_ui::runtime::focus::focused_rec(&ctx).map(|record| record.stop.id);
        self.focus_press.borrow_mut().push((focused, pressed, stop));
        if let Some((wanted, grip)) = self.grip {
            grip.set(cx.resize_grips().into_iter().find_map(|(edge, rect, _)| (edge == wanted).then_some(rect)));
        }
        cx.response.clone()
    }
}

impl Container for FocusPane<'_> {
    fn header(&mut self, ui: &mut Ui, _: &mut BodyCx<'_>) {
        allocate(ui, HEADER);
    }

    fn placement_changed(&mut self, change: &PlacementChange) {
        self.log.borrow_mut().push(*change);
    }
}

/// Resetting an unbound end-anchored list on layer open starts at its leading row; after the user returns to the end,
/// ordinary end-follow resumes as new rows arrive.
#[trial]
fn a_reset_end_anchored_list_opens_at_its_start_and_follows_again_at_its_end() {
    use craft_ui::contract::{ContentAlign, ScrollAnchor, SelectMode};

    let open = Cell::new(true);
    let count = Cell::new(40);
    let shown = RefCell::new(Vec::<(usize, Rect)>::new());
    let rect = Cell::new(Rect::NOTHING);
    let log = RefCell::new(Vec::new());
    let mut frames = Frames::new();
    let mut show = |ui: &mut Ui| {
        if !open.get() {
            return;
        }
        let props = ContainerProps::new().mount(Mount::Layer(Overlay::floating().placed_at(START.min))).sizing(Sizing::Content);
        Pane { common: Common::new(), props, log: &log }.id_salt("reset end list").show(ui, |ui, _| {
            in_region(ui, Rect::from_min_size(START.min, Vec2::new(200.0, 120.0)), |ui| {
                let list = List::new(SelectMode::None)
                    .placed(ScrollAnchor::End, ContentAlign::Start, false)
                    .rows(0, Some(4))
                    .reset_scroll_on_open(true)
                    .id_salt("rows");
                let out = list.show_items(ui, &Count(count.get()), &mut |_, _| Row::new());
                rect.set(out.response.rect);
                *shown.borrow_mut() = out.shown.iter().map(|row| (row.key, row.rect)).collect();
            });
        });
    };
    let contains = |key| shown.borrow().iter().any(|(shown, _)| *shown == key);

    frames.idle(3, &mut show);
    assert!(contains(0), "reset-on-open shows the leading row instead of following the inherited end");

    frames.frame(vec![pointer::moved(rect.get().center())], &mut show);
    for _ in 0..3 {
        frames.frame(vec![pointer::wheel(-100_000.0)], &mut show);
    }
    assert!(contains(39), "the unbound list still scrolls to its end");

    open.set(false);
    frames.idle(2, &mut show);
    open.set(true);
    frames.idle(3, &mut show);
    assert!(contains(0), "reopening resets the list to its leading row");

    frames.frame(vec![pointer::moved(rect.get().center())], &mut show);
    for _ in 0..3 {
        frames.frame(vec![pointer::wheel(-100_000.0)], &mut show);
    }
    assert!(contains(39), "the user can return to the end after the reset");
    count.set(44);
    frames.idle(2, &mut show);
    assert!(contains(43), "the list follows newly added rows after the user returns to its end");
}

/// The caller of a `Pane`: it places the layer at the rect of the last change it was told of.
struct Caller {
    placed: Cell<Rect>,
    controlled: Cell<bool>,
    rect: Cell<Rect>,
    history: RefCell<Vec<PlacementChange>>,
    probe: RefCell<Seen>,
}

impl Caller {
    fn new() -> Self {
        Caller {
            placed: Cell::new(START),
            controlled: Cell::new(true),
            rect: Cell::new(Rect::NOTHING),
            history: RefCell::new(Vec::new()),
            probe: RefCell::new(Seen::default()),
        }
    }

    fn show(&self, overlay: &Overlay) -> impl FnMut(&mut Ui) + '_ {
        let base = overlay.clone();
        move |ui| {
            let overlay = if self.controlled.get() { base.clone().placed(self.placed.get()) } else { base.clone() };
            let props = ContainerProps::new()
                .mount(Mount::Layer(overlay))
                .sizing(Sizing::Content)
                .header(HeaderRegion::new().band(DragBand::Move))
                .command_scope(<WindowCommand as CommandSet>::SCOPE);
            let log = RefCell::new(Vec::new());
            let out = Pane { common: Common::new(), props, log: &log }.id_salt("pane").show(ui, |ui, _| {
                Probe::new(&self.probe).size(BODY).show(ui);
            });
            self.rect.set(out.output.rect);
            for change in log.into_inner() {
                self.placed.set(change.rect);
                self.history.borrow_mut().push(change);
            }
        }
    }

    fn phases(&self) -> Vec<GesturePhase> {
        self.history.borrow().iter().map(|change| change.phase).collect()
    }

    fn last(&self) -> PlacementChange {
        *self.history.borrow().last().expect("a change was reported")
    }
}

fn near(a: Rect, b: Rect) -> bool {
    (a.min - b.min).abs().max_elem() < SLACK && (a.size() - b.size()).abs().max_elem() < SLACK
}

fn assert_keyboard_size_began(changes: &[PlacementChange], fitted: Rect) {
    let began = *changes.last().expect("keyboard Size reports a phase");
    assert_eq!(
        began.phase,
        GesturePhase::Begin,
        "Size remains active after Menu activation: phases={:?}, rects={:?}, fitted={fitted:?}",
        changes.iter().map(|change| change.phase).collect::<Vec<_>>(),
        changes.iter().map(|change| change.rect).collect::<Vec<_>>()
    );
    assert!(near(began.rect, fitted), "Size begins at the displayed fitted geometry: {:?} vs {fitted:?}", began.rect);
}

fn assert_keyboard_size_focus_and_press(state: (bool, bool, Option<Id>), probe: Id, when: &str) {
    let (focused, pressed, stop) = state;
    assert!(focused, "{when}: focus remains within the Pane: {state:?}");
    assert!(!pressed, "{when}: no primary press remains: {state:?}");
    assert_eq!(stop, Some(probe), "{when}: the Probe owns the Tab focus stop");
}

fn assert_keyboard_size_committed(changes: &[PlacementChange], displayed: Rect, remembered: Rect) {
    let committed = *changes.last().expect("keyboard Size reports its Commit");
    assert_eq!(committed.phase, GesturePhase::Commit);
    assert!(
        near(committed.rect, displayed),
        "no-op Size commits current displayed geometry after room growth: {:?} vs {displayed:?}",
        committed.rect
    );
    assert!(
        near(displayed, remembered),
        "entering and leaving Size without an arrow preserves the remembered placement: {remembered:?} -> {displayed:?}"
    );
}

fn header_of(rect: Rect) -> Pos2 {
    Pos2::new(rect.center().x, rect.min.y + 8.0)
}

#[trial]
fn a_placed_layer_reports_its_move_and_keeps_no_placement_of_its_own() {
    let (caller, mut frames) = (Caller::new(), Frames::new());
    let overlay = Overlay::floating().movable(true);
    let mut show = caller.show(&overlay);
    frames.idle(4, &mut show);
    assert!(near(caller.rect.get(), START), "the layer shows at the placed rect: {:?}", caller.rect.get());
    pointer::drag(&mut frames, header_of(START), MOVE, &mut show);
    frames.idle(2, &mut show);
    let phases = caller.phases();
    assert_eq!(phases.first(), Some(&GesturePhase::Begin), "the drag began: {phases:?}");
    assert_eq!(phases.iter().filter(|phase| **phase == GesturePhase::Commit).count(), 1, "one commit: {phases:?}");
    assert_eq!(phases.last(), Some(&GesturePhase::Commit), "the commit ends the gesture: {phases:?}");
    assert!(phases.contains(&GesturePhase::Update), "the drag updated in between: {phases:?}");
    let commit = caller.last();
    assert_eq!(commit.kind, PlacementKind::Move);
    assert!(commit.pointer.is_some(), "a pointer gesture reports the pointer");
    assert!((commit.rect.min - (START.min + MOVE)).abs().max_elem() < SLACK, "the commit carries the moved rect: {:?}", commit.rect);
    assert!(near(caller.rect.get(), commit.rect), "the layer follows the caller's rect: {:?}", caller.rect.get());
    // Without the caller's rect the container has no placement of its own to fall back on.
    caller.controlled.set(false);
    frames.idle(3, &mut show);
    assert!((caller.rect.get().min - commit.rect.min).abs().max_elem() > SLACK, "no placement was stored: {:?}", caller.rect.get());
}

/// A movable float dragged by its header far toward the window's bottom right corner: under the default
/// `DragBounds::Inside` it stops with the whole of it inside the window. Under `DragBounds::TitleVisible` it goes past
/// the right and bottom edges at its own size with its header still inside, and a second drag of the header moves it
/// back by the pointer's travel.
#[trial]
fn a_layer_that_keeps_its_title_strip_inside_moves_past_the_window_edges() {
    for bounds in [DragBounds::Inside, DragBounds::TitleVisible] {
        let (shown, log, seen) = (Cell::new(Rect::NOTHING), RefCell::new(Vec::new()), RefCell::new(Seen::default()));
        let mut show = |ui: &mut Ui| {
            let overlay = Overlay::floating().movable(true).drag_bounds(bounds);
            let props = ContainerProps::new().mount(Mount::Layer(overlay)).sizing(Sizing::Content).header(HeaderRegion::new().band(DragBand::Move));
            let out = Pane { common: Common::new(), props, log: &log }.id_salt("aside").show(ui, |ui, _| {
                Probe::new(&seen).size(BODY).show(ui);
            });
            shown.set(out.output.rect);
        };
        let mut frames = Frames::new();
        frames.idle(4, &mut show);
        let window = frames.ctx.content_rect();
        let start = shown.get();
        assert!(start.is_positive() && window.contains_rect(start), "{bounds:?}: the layer opens inside {window:?}: {start:?}");
        // The pointer ends just inside the window's corner; the layer's own corner would end far past it.
        let grab = header_of(start);
        pointer::drag(&mut frames, grab, window.right_bottom() - Vec2::splat(4.0) - grab, &mut show);
        frames.idle(3, &mut show);
        let moved = shown.get();
        assert!((moved.size() - start.size()).abs().max_elem() < SLACK, "{bounds:?}: the layer keeps its size: {start:?} -> {moved:?}");
        if bounds == DragBounds::Inside {
            assert!(window.expand(SLACK).contains_rect(moved), "{bounds:?}: the layer stays inside {window:?}: {moved:?}");
            continue;
        }
        assert!(moved.right() > window.right() + SLACK, "the layer goes past the right edge of {window:?}: {moved:?}");
        assert!(moved.bottom() > window.bottom() + SLACK, "the layer goes past the bottom edge of {window:?}: {moved:?}");
        // The part of the header left inside the window takes the next drag.
        let title = Pos2::new((moved.left() + window.right()) / 2.0, moved.top() + 8.0);
        assert!(window.contains(title) && moved.contains(title), "the header stays inside {window:?}: {moved:?}");
        let back = Vec2::new(-200.0, -200.0);
        pointer::drag(&mut frames, title, back, &mut show);
        frames.idle(3, &mut show);
        let returned = shown.get();
        assert!((returned.min - (moved.min + back)).abs().max_elem() < SLACK, "a drag of the header moves it back: {moved:?} -> {returned:?}");
        assert!(window.contains_rect(returned), "the layer is back inside {window:?}: {returned:?}");
    }
}

/// A resizable dialog under `DragBounds::TitleVisible`, its placement kept in shown memory: the user resizes it by its
/// bottom right grip, which leaves a size in that placement, then drags it by its header far past the window's right
/// and bottom edges. It goes past them at its resized size, and the strip of its title the rule keeps stays inside: its
/// top left, where its title row starts, and the band there. A drag that pushes further leaves it where it is, so the
/// user takes it back by the band rather than losing it off the window.
#[trial]
fn a_resized_layer_keeps_its_title_strip_inside_a_drag_past_the_window_edges() {
    let tokens = craft_ui::testing::style::tokens(Mode::Dark, Contrast::Standard);
    let strip = Vec2::new(tokens.size.dialog.button, tokens.size.bar.title);
    let (shown, log, seen) = (Cell::new(Rect::NOTHING), RefCell::new(Vec::new()), RefCell::new(Seen::default()));
    let mut show = |ui: &mut Ui| {
        let overlay = Overlay::dialog().modeless().resizable(true).drag_bounds(DragBounds::TitleVisible);
        let props = ContainerProps::new().mount(Mount::Layer(overlay)).sizing(Sizing::Content).header(HeaderRegion::new().band(DragBand::Move));
        let out = Pane { common: Common::new(), props, log: &log }.id_salt("kept dialog").show(ui, |ui, _| {
            Probe::new(&seen).size(BODY).show(ui);
        });
        shown.set(out.output.rect);
    };
    let mut frames = Frames::new();
    frames.idle(4, &mut show);
    let window = frames.ctx.content_rect();
    let opened = shown.get();
    assert!(opened.is_positive() && window.contains_rect(opened), "the dialog opens inside {window:?}: {opened:?}");

    // The bottom right grip sizes it, so the placement keeps a size the user gave it.
    pointer::drag(&mut frames, opened.right_bottom() - Vec2::splat(3.0), Vec2::new(140.0, 80.0), &mut show);
    frames.idle(3, &mut show);
    let resized = shown.get();
    assert!(
        resized.width() > opened.width() + SLACK && resized.height() > opened.height() + SLACK,
        "the grip gives the dialog a size of its own: {opened:?} -> {resized:?}"
    );

    // The pointer ends well past the window's corner: without the keep, the title row's start ends outside the window.
    let grab = header_of(resized);
    pointer::drag(&mut frames, grab, window.right_bottom() + Vec2::splat(300.0) - grab, &mut show);
    frames.idle(3, &mut show);
    let moved = shown.get();
    assert!((moved.size() - resized.size()).abs().max_elem() < SLACK, "the move keeps the resized size: {resized:?} -> {moved:?}");
    assert!(window.contains(moved.min), "the title row's start stays inside {window:?}: {moved:?}");
    assert!(moved.left() + strip.x <= window.right() + SLACK, "the title strip ends inside {window:?}: {moved:?}");
    assert!(moved.top() + strip.y <= window.bottom() + SLACK, "the title strip reaches no lower than {window:?}: {moved:?}");
    assert!(
        moved.right() > window.right() + SLACK && moved.bottom() > window.bottom() + SLACK,
        "the dialog goes past the window's edges at its size: {moved:?} in {window:?}"
    );

    // The band is what the rule keeps: a drag from the part of the header still inside pushes no further.
    let again = Pos2::new(window.right() - 8.0, moved.top() + 8.0);
    pointer::drag(&mut frames, again, Vec2::new(300.0, 200.0), &mut show);
    frames.idle(3, &mut show);
    let further = shown.get();
    assert!((further.min - moved.min).abs().max_elem() < SLACK, "the dialog stays where the rule keeps it: {moved:?} -> {further:?}");
}

/// A resizable dialog under `DragBounds::TitleVisible` that hangs past the window's bottom edge keeps the part that
/// hangs when the user resizes it by its bottom grip: the edge is not pulled back to the window's edge.
#[trial]
fn a_resize_of_a_layer_hanging_past_the_window_keeps_the_part_that_hangs() {
    const HANG: f32 = 4.0;
    let (shown, log, seen) = (Cell::new(Rect::NOTHING), RefCell::new(Vec::new()), RefCell::new(Seen::default()));
    let mut show = |ui: &mut Ui| {
        let overlay = Overlay::dialog().modeless().resizable(true).drag_bounds(DragBounds::TitleVisible);
        let props = ContainerProps::new().mount(Mount::Layer(overlay)).sizing(Sizing::Content).header(HeaderRegion::new().band(DragBand::Move));
        let out = Pane { common: Common::new(), props, log: &log }.id_salt("hanging dialog").show(ui, |ui, _| {
            Probe::new(&seen).size(BODY).show(ui);
        });
        shown.set(out.output.rect);
    };
    let mut frames = Frames::new();
    frames.idle(4, &mut show);
    let window = frames.ctx.content_rect();
    let opened = shown.get();
    let grab = header_of(opened);
    pointer::drag(&mut frames, grab, Vec2::new(0.0, window.bottom() + HANG - opened.bottom()), &mut show);
    frames.idle(3, &mut show);
    let hanging = shown.get();
    assert!(hanging.bottom() > window.bottom() + HANG - SLACK, "the dialog hangs past {window:?}: {hanging:?}");

    // A grip press inside the window, on the part of the bottom grip the window shows; the drag goes out, past the room.
    let grip = Pos2::new(hanging.center().x, window.bottom() - 1.0);
    assert!(hanging.contains(grip), "the press is on the dialog: {hanging:?}");
    pointer::drag(&mut frames, grip, Vec2::new(0.0, 10.0), &mut show);
    frames.idle(3, &mut show);
    let after = shown.get();
    assert!(
        (after.bottom() - hanging.bottom()).abs() < SLACK,
        "the bottom edge is not pulled back to the window's edge: {hanging:?} -> {after:?} in {window:?}"
    );
}

/// Where the layers of the Size trial hang from: with room above it and before it.
const ANCHOR: Rect = Rect { min: Pos2::new(400.0, 300.0), max: Pos2::new(430.0, 320.0) };

/// Keyboard Size mode on a resizable layer hung from its anchor: the arrows move the edges its placement leaves free
/// and never the edge that faces the anchor or the one aligned with it; Escape puts the layer back.
#[trial]
fn keyboard_size_mode_moves_the_free_edges() {
    // Above its anchor the bottom faces it and the start (left) edge is aligned with it; beside it at the end under
    // right to left (to its left) the right edge faces it and the top is aligned with it.
    for (rtl, ltr_axis, side, grow) in [
        (false, false, Side::Above, [Key::ArrowRight, Key::ArrowUp]),
        (true, false, Side::End, [Key::ArrowLeft, Key::ArrowDown]),
        (true, true, Side::End, [Key::ArrowLeft, Key::ArrowDown]),
    ] {
        let (shown, log, seen) = (Cell::new(Rect::NOTHING), RefCell::new(Vec::new()), RefCell::new(Seen::default()));
        let axis_changes = RefCell::new(Vec::new());
        let pane = |ui: &mut Ui| {
            let overlay = Overlay::popover().place(Place::anchored(Anchor::Rect(ANCHOR), side, Align::Start)).resizable(true);
            let props =
                ContainerProps::new().mount(Mount::Layer(overlay)).sizing(Sizing::Content).command_scope(<WindowCommand as CommandSet>::SCOPE);
            let out = Pane { common: Common::new(), props, log: &log }.id_salt("sized").show(ui, |ui, _| {
                Probe::new(&seen).size(BODY).sense(Sense::CLICK | Sense::FOCUS).show(ui);
            });
            shown.set(out.output.rect);
        };
        let mut show = |ui: &mut Ui| {
            if rtl {
                with_env(
                    ui,
                    |o| o.direction = Some(Direction::Rtl),
                    |ui| {
                        if ltr_axis {
                            let axis = ContainerProps::new().layout(BodyLayout::row()).sizing(Sizing::Content);
                            Pane { common: Common::new(), props: axis, log: &axis_changes }.ltr_axis().id_salt("axis").show(ui, |ui, _| pane(ui));
                        } else {
                            pane(ui);
                        }
                    },
                );
            } else {
                pane(ui);
            }
        };
        let mut frames = Frames::new();
        frames.idle(4, &mut show);
        let start = shown.get();
        assert!(start.is_positive(), "rtl={rtl}, ltr_axis={ltr_axis}: the layer shows: {start:?}");
        if rtl {
            assert!(start.right() <= ANCHOR.left() + SLACK, "the layer lies before its anchor: {start:?}");
        } else {
            assert!(start.bottom() <= ANCHOR.top() + SLACK, "the layer lies above its anchor: {start:?}");
        }
        // The focus goes into the layer, where the mode needs it.
        pointer::click(&mut frames, start.center(), &mut show);
        assert!(commands::fire(&frames.ctx, WindowCommand::Size, FireSource::Menu), "rtl={rtl}, ltr_axis={ltr_axis}: the layer is a window instance");
        frames.idle(2, &mut show);
        for key in grow.iter().flat_map(|key| [*key, *key]) {
            frames.frame(vec![key_press(key, Modifiers::NONE)], &mut show);
            frames.idle(1, &mut show);
        }
        frames.idle(2, &mut show);
        let grown = shown.get();
        // The edges the placement holds: the one facing the anchor and the one aligned with it.
        let held = |rect: Rect| if rtl { Vec2::new(rect.right(), rect.top()) } else { Vec2::new(rect.left(), rect.bottom()) };
        assert!((held(grown) - held(start)).abs().max_elem() < SLACK, "rtl={rtl}, ltr_axis={ltr_axis}: the held edges stay: {start:?} -> {grown:?}");
        assert!(grown.width() > start.width() + SLACK, "rtl={rtl}, ltr_axis={ltr_axis}: the free side edge moved out: {start:?} -> {grown:?}");
        assert!(grown.height() > start.height() + SLACK, "rtl={rtl}, ltr_axis={ltr_axis}: the free end edge moved out: {start:?} -> {grown:?}");
        let changes = log.borrow().clone();
        assert!(
            changes.iter().all(|change| change.kind == PlacementKind::Keyboard),
            "rtl={rtl}, ltr_axis={ltr_axis}: keyboard steps only: {changes:?}"
        );
        assert!(
            changes.iter().any(|change| change.phase == GesturePhase::Update),
            "rtl={rtl}, ltr_axis={ltr_axis}: each arrow is a step: {changes:?}"
        );
        frames.frame(vec![key_press(Key::Escape, Modifiers::NONE)], &mut show);
        frames.idle(3, &mut show);
        assert!(near(shown.get(), start), "rtl={rtl}, ltr_axis={ltr_axis}: Escape puts the layer back: {start:?} -> {:?}", shown.get());
        assert_eq!(
            log.borrow().last().map(|change| change.phase),
            Some(GesturePhase::Cancel),
            "rtl={rtl}, ltr_axis={ltr_axis}: Escape cancels the mode"
        );
    }
}

/// Size mode needs a free resize edge. Losing it commits the size and clears the mode.
#[trial]
fn keyboard_size_mode_needs_an_edge_that_resizes() {
    for (unusable, movable, explicit_scope) in
        [(ResizeEdges::NONE, false, true), (ResizeEdges::BOTTOM, false, true), (ResizeEdges::NONE, true, false), (ResizeEdges::NONE, false, false)]
    {
        let (edges, shown) = (Cell::new(unusable), Cell::new(Rect::NOTHING));
        let (log, seen) = (RefCell::new(Vec::new()), RefCell::new(Seen::default()));
        let mut show = |ui: &mut Ui| {
            let overlay =
                Overlay::popover().place(Place::anchored(Anchor::Rect(ANCHOR), Side::Above, Align::Start)).movable(movable).resize_edges(edges.get());
            let props = ContainerProps::new().mount(Mount::Layer(overlay)).sizing(Sizing::Content);
            let props = if explicit_scope { props.command_scope(<WindowCommand as CommandSet>::SCOPE) } else { props };
            let out = Pane { common: Common::new(), props, log: &log }.id_salt("sized").show(ui, |ui, _| {
                Probe::new(&seen).size(BODY).sense(Sense::CLICK | Sense::FOCUS).show(ui);
            });
            shown.set(out.output.rect);
        };
        let phases = || log.borrow().iter().map(|change: &PlacementChange| change.phase).collect::<Vec<_>>();
        let mut frames = Frames::new();
        frames.idle(4, &mut show);
        pointer::click(&mut frames, shown.get().center(), &mut show);
        assert!(!commands::resolve(&frames.ctx, WindowCommand::Size).enabled, "Size is disabled with {unusable:?}");
        assert!(!commands::fire(&frames.ctx, WindowCommand::Size, FireSource::Menu), "Size cannot be queued with {unusable:?}");
        if movable {
            assert!(commands::resolve(&frames.ctx, WindowCommand::Move).enabled, "Move is still enabled in the implicit window scope");
        }
        frames.idle(2, &mut show);
        frames.frame(vec![key_press(Key::ArrowUp, Modifiers::NONE)], &mut show);
        frames.idle(2, &mut show);
        assert_eq!(phases(), Vec::new(), "no mode starts with {unusable:?}");

        edges.set(ResizeEdges::ALL);
        frames.idle(2, &mut show);
        assert!(commands::resolve(&frames.ctx, WindowCommand::Size).enabled, "Size is enabled with a free edge");
        assert!(commands::fire(&frames.ctx, WindowCommand::Size, FireSource::Menu), "the layer is a window instance");
        frames.idle(2, &mut show);
        frames.frame(vec![key_press(Key::ArrowUp, Modifiers::NONE)], &mut show);
        frames.idle(2, &mut show);
        let reached = phases();
        assert!(reached.contains(&GesturePhase::Update), "the arrow resizes the layer that resizes: {reached:?}");
        let resized = log.borrow().iter().rev().find(|change| change.phase == GesturePhase::Update).expect("the resize update").rect;
        edges.set(unusable);
        frames.idle(2, &mut show);
        let committed = *log.borrow().last().expect("the final placement");
        assert_eq!(committed.phase, GesturePhase::Commit, "losing the edge ends Size mode");
        assert_eq!(committed.rect, resized, "the commit keeps the rect reached by the arrow");
        let ended = phases().len();
        frames.frame(vec![key_press(Key::ArrowUp, Modifiers::NONE)], &mut show);
        frames.idle(2, &mut show);
        assert_eq!(phases().len(), ended, "no key resizes the layer after that");
        edges.set(ResizeEdges::ALL);
        frames.idle(2, &mut show);
        frames.frame(vec![key_press(Key::ArrowUp, Modifiers::NONE)], &mut show);
        frames.idle(2, &mut show);
        assert_eq!(phases().len(), ended, "restoring a free edge does not restart the mode");
        assert!(commands::fire(&frames.ctx, WindowCommand::Size, FireSource::Menu), "Size can be queued again");
        edges.set(unusable);
        frames.idle(2, &mut show);
        assert_eq!(phases().len(), ended, "a queued command cannot start Size after the free edges are gone");
    }
}

/// Size commands queued for the pass in which the layer loses its free edges end with that pass: none starts Size mode when
/// the edges return in the next one.
#[trial]
fn size_commands_queued_as_the_edges_go_start_nothing_when_they_return() {
    for (explicit_scope, queued) in [(false, 1), (false, 2), (true, 1), (true, 2)] {
        let case = format!("explicit_scope={explicit_scope}, queued={queued}");
        let (edges, shown) = (Cell::new(ResizeEdges::ALL), Cell::new(Rect::NOTHING));
        let (log, seen) = (RefCell::new(Vec::new()), RefCell::new(Seen::default()));
        let mut show = |ui: &mut Ui| {
            let place = Place::anchored(Anchor::Rect(ANCHOR), Side::Above, Align::Start);
            let overlay = Overlay::popover().place(place).movable(false).resize_edges(edges.get());
            let props = ContainerProps::new().mount(Mount::Layer(overlay)).sizing(Sizing::Content);
            let props = if explicit_scope { props.command_scope(<WindowCommand as CommandSet>::SCOPE) } else { props };
            let out = Pane { common: Common::new(), props, log: &log }.id_salt("queued size").show(ui, |ui, _| {
                Probe::new(&seen).size(BODY).sense(Sense::CLICK | Sense::FOCUS).show(ui);
            });
            shown.set(out.output.rect);
        };
        let phases = || log.borrow().iter().map(|change: &PlacementChange| change.phase).collect::<Vec<_>>();
        let mut frames = Frames::new();
        frames.idle(4, &mut show);
        pointer::click(&mut frames, shown.get().center(), &mut show);
        assert!(commands::fire(&frames.ctx, WindowCommand::Size, FireSource::Menu), "the layer takes Size: {case}");
        frames.idle(2, &mut show);
        assert_eq!(phases(), [GesturePhase::Begin], "Size mode runs: {case}");

        for _ in 0..queued {
            assert!(commands::fire(&frames.ctx, WindowCommand::Size, FireSource::Menu), "the layer takes another Size: {case}");
        }
        edges.set(ResizeEdges::NONE);
        frames.frame(Vec::new(), &mut show);
        assert_eq!(phases(), [GesturePhase::Begin, GesturePhase::Commit], "losing the edges ends the mode: {case}");
        edges.set(ResizeEdges::ALL);
        frames.idle(2, &mut show);
        frames.frame(vec![key_press(Key::ArrowUp, Modifiers::NONE)], &mut show);
        frames.idle(2, &mut show);
        assert_eq!(phases(), [GesturePhase::Begin, GesturePhase::Commit], "no queued Size starts a mode later: {case}");
    }
}

/// A Size command queued behind a Move ends with the pass in which the layer has no free edge: the Move runs on when the
/// edges return.
#[trial]
fn a_size_command_queued_behind_a_move_ends_with_the_edges() {
    let (edges, shown) = (Cell::new(ResizeEdges::ALL), Cell::new(Rect::NOTHING));
    let (log, seen) = (RefCell::new(Vec::new()), RefCell::new(Seen::default()));
    let mut show = |ui: &mut Ui| {
        let place = Place::anchored(Anchor::Rect(ANCHOR), Side::Above, Align::Start);
        let overlay = Overlay::popover().place(place).movable(true).resize_edges(edges.get());
        let props = ContainerProps::new().mount(Mount::Layer(overlay)).sizing(Sizing::Content);
        let out = Pane { common: Common::new(), props, log: &log }.id_salt("queued move").show(ui, |ui, _| {
            Probe::new(&seen).size(BODY).sense(Sense::CLICK | Sense::FOCUS).show(ui);
        });
        shown.set(out.output.rect);
    };
    let mut frames = Frames::new();
    frames.idle(4, &mut show);
    pointer::click(&mut frames, shown.get().center(), &mut show);
    for command in [WindowCommand::Move, WindowCommand::Size] {
        assert!(commands::fire(&frames.ctx, command, FireSource::Menu), "the layer takes {command:?}");
    }
    edges.set(ResizeEdges::NONE);
    frames.frame(Vec::new(), &mut show);
    edges.set(ResizeEdges::ALL);
    frames.idle(2, &mut show);
    let changes: Vec<_> = log.borrow().iter().map(|change: &PlacementChange| (change.phase, change.resizes)).collect();
    assert_eq!(changes, [(GesturePhase::Begin, false)], "only the Move starts");
    let delivered: Vec<_> = craft_ui::runtime::frame::take_output(&frames.ctx).delivered.into_iter().map(|fired| fired.command).collect();
    assert_eq!(delivered, [WindowCommand::Move.into()], "the dropped Size is not recorded as one that ran");
}

/// Keyboard Size mode keeps a layer inside its window where dialogs open as OS windows too: such a layer is no
/// window of its own.
#[trial]
fn keyboard_size_mode_keeps_a_layer_in_its_window() {
    keyboard_size_mode_keeps_a_layer_in(None);
}

/// Keyboard Size mode keeps a layer inside the part of its window that contains it.
#[trial]
fn keyboard_size_mode_keeps_a_contained_layer_in_its_region() {
    keyboard_size_mode_keeps_a_layer_in(Some(Rect::from_min_max(Pos2::new(200.0, 200.0), Pos2::new(700.0, 480.0))));
}

/// Keyboard Size mode keeps a popup inside `region`, or its window where no region contains it.
fn keyboard_size_mode_keeps_a_layer_in(region: Option<Rect>) {
    let (shown, log, seen) = (Cell::new(Rect::NOTHING), RefCell::new(Vec::new()), RefCell::new(Seen::default()));
    let pane = |ui: &mut Ui| {
        let overlay = Overlay::popover().place(Place::anchored(Anchor::Rect(ANCHOR), Side::Below, Align::Start)).resizable(true);
        let props = ContainerProps::new().mount(Mount::Layer(overlay)).sizing(Sizing::Content).command_scope(<WindowCommand as CommandSet>::SCOPE);
        let out = Pane { common: Common::new(), props, log: &log }.id_salt("sized").show(ui, |ui, _| {
            Probe::new(&seen).size(BODY).sense(Sense::CLICK | Sense::FOCUS).show(ui);
        });
        shown.set(out.output.rect);
    };
    let mut show = |ui: &mut Ui| {
        let contain = |overrides: &mut Overrides| {
            overrides.values.set(PopupRegion::new(region));
        };
        with_env(ui, contain, pane);
    };
    let mut frames = Frames::new();
    frames.ctx.set_embed_viewports(false);
    frames.idle(4, &mut show);
    assert!(WindowHost::of(&frames.ctx).viewports_available(), "dialogs open as OS windows here");
    pointer::click(&mut frames, shown.get().center(), &mut show);
    assert!(commands::fire(&frames.ctx, WindowCommand::Size, FireSource::Menu), "the layer is a window instance");
    frames.idle(2, &mut show);
    let room = region.unwrap_or(frames.ctx.content_rect());
    for _ in 0..40 {
        frames.frame(vec![key_press(Key::ArrowDown, Modifiers::SHIFT)], &mut show);
        frames.idle(1, &mut show);
    }
    let steps: Vec<Rect> = log.borrow().iter().filter(|change| change.phase == GesturePhase::Update).map(|change| change.rect).collect();
    assert!(steps.len() > 1, "the arrow steps the layer: {steps:?}");
    assert!(steps.iter().all(|rect| rect.bottom() <= room.bottom() + SLACK), "each step ends inside {room:?}: {steps:?}");
}

/// A layer hung below its anchor that grows by its right and bottom edges: by default a drag on either edge resizes
/// it, as the corner between them does; with `resize_corners_only` the edges keep the size and only the corner resizes.
#[trial]
fn a_corners_only_layer_resizes_by_its_corner_and_not_its_edges() {
    for corners_only in [false, true] {
        let (shown, log, seen) = (Cell::new(Rect::NOTHING), RefCell::new(Vec::new()), RefCell::new(Seen::default()));
        let mut show = |ui: &mut Ui| {
            let overlay = Overlay::popover()
                .place(Place::anchored(Anchor::Rect(ANCHOR), Side::Below, Align::Start))
                .resize_edges(ResizeEdges::RIGHT.union(ResizeEdges::BOTTOM));
            let overlay = if corners_only { overlay.resize_corners_only() } else { overlay };
            let props = ContainerProps::new().mount(Mount::Layer(overlay)).sizing(Sizing::Content);
            let out = Pane { common: Common::new(), props, log: &log }.id_salt("corner").show(ui, |ui, _| {
                Probe::new(&seen).size(BODY).show(ui);
            });
            shown.set(out.output.rect);
        };
        let mut frames = Frames::new();
        frames.idle(4, &mut show);
        let start = shown.get();
        assert!(start.is_positive(), "corners_only={corners_only}: the layer shows: {start:?}");

        pointer::drag(&mut frames, start.right_center() - Vec2::new(1.0, 0.0), Vec2::new(60.0, 0.0), &mut show);
        frames.idle(3, &mut show);
        let by_side = shown.get();
        assert_eq!(
            by_side.width() > start.width() + SLACK,
            !corners_only,
            "corners_only={corners_only}: the right edge resizes only without the option: {start:?} -> {by_side:?}"
        );

        pointer::drag(&mut frames, by_side.center_bottom() - Vec2::new(0.0, 1.0), Vec2::new(0.0, 60.0), &mut show);
        frames.idle(3, &mut show);
        let by_end = shown.get();
        assert_eq!(
            by_end.height() > by_side.height() + SLACK,
            !corners_only,
            "corners_only={corners_only}: the bottom edge resizes only without the option: {by_side:?} -> {by_end:?}"
        );

        pointer::drag(&mut frames, by_end.right_bottom() - Vec2::splat(3.0), Vec2::new(50.0, 40.0), &mut show);
        frames.idle(3, &mut show);
        let by_corner = shown.get();
        assert!(
            by_corner.width() > by_end.width() + SLACK && by_corner.height() > by_end.height() + SLACK,
            "corners_only={corners_only}: the corner resizes: {by_end:?} -> {by_corner:?}"
        );
        assert!((by_corner.min - start.min).abs().max_elem() < SLACK, "corners_only={corners_only}: the top left stays: {start:?} -> {by_corner:?}");
    }
}

/// A layer that asks for corner marks shows one in the corner that resizes it, the bottom corner away from its anchor's
/// start in either reading direction, and in no other corner; without the option nothing is painted (photocraft#31320).
#[trial]
fn a_corner_mark_shows_in_the_corner_that_resizes_the_layer() {
    for (rtl, marks) in [(false, true), (true, true), (false, false)] {
        let (shown, log, seen) = (Cell::new(Rect::NOTHING), RefCell::new(Vec::new()), RefCell::new(Seen::default()));
        let pane = |ui: &mut Ui| {
            let side = if rtl { ResizeEdges::LEFT } else { ResizeEdges::RIGHT };
            let overlay = Overlay::popover()
                .place(Place::anchored(Anchor::Rect(ANCHOR), Side::Below, Align::Start))
                .resize_edges(side.union(ResizeEdges::BOTTOM))
                .resize_corners_only();
            let overlay = if marks { overlay.resize_corner_marks() } else { overlay };
            let props = ContainerProps::new().mount(Mount::Layer(overlay)).sizing(Sizing::Content);
            let out = Pane { common: Common::new(), props, log: &log }.id_salt("mark").show(ui, |ui, _| {
                Probe::new(&seen).size(BODY).show(ui);
            });
            shown.set(out.output.rect);
        };
        let mut show = |ui: &mut Ui| {
            with_env(ui, |o| o.direction = Some(if rtl { Direction::Rtl } else { Direction::Ltr }), pane);
        };
        let mut frames = Frames::new();
        frames.idle(4, &mut show);
        let shapes = frames.frame_shapes(&mut show);
        let rect = shown.get();
        let lines: Vec<Rect> = shapes
            .iter()
            .filter_map(|shape| match shape {
                egui::Shape::LineSegment { points: [a, b], .. } if a.x != b.x && a.y != b.y => Some(Rect::from_two_pos(*a, *b)),
                _ => None,
            })
            .collect();
        assert_eq!(!lines.is_empty(), marks, "rtl={rtl}: diagonal lines only with the option: {lines:?}");
        let corner = if rtl { rect.left_bottom() } else { rect.right_bottom() };
        let near = Rect::from_center_size(corner, Vec2::splat(32.0)).intersect(rect);
        assert!(lines.iter().all(|line| near.contains_rect(*line)), "rtl={rtl}: the mark is in the resizing corner of {rect:?}: {lines:?}");
    }
}

/// A resizable layer hung centred below its anchor holds both side edges, so a drag on its right edge leaves it as it
/// is; with `resize_from_start` the drag widens it while its left edge stays under the pointer's start, and the next
/// opening centres it on its anchor again at the new width.
#[trial]
fn a_centred_layer_that_resizes_from_its_start_widens_by_its_end_edge_and_centres_on_reopening() {
    for from_start in [false, true] {
        let (shown, log, seen, open) = (Cell::new(Rect::NOTHING), RefCell::new(Vec::new()), RefCell::new(Seen::default()), Cell::new(true));
        let mut show = |ui: &mut Ui| {
            if !open.get() {
                return;
            }
            let overlay = Overlay::popover()
                .place(Place::anchored(Anchor::Rect(ANCHOR), Side::Below, Align::Center))
                .resizable(true)
                .fit(OverlayFit::Resizable)
                .resize_from_start(from_start);
            let props =
                ContainerProps::new().mount(Mount::Layer(overlay)).sizing(Sizing::Content).save(SaveKey::new("craft_ui_tests.centred_from_start"));
            let out = Pane { common: Common::new(), props, log: &log }.id_salt("centred").show(ui, |ui, _| {
                Probe::new(&seen).size(BODY).show(ui);
            });
            shown.set(out.output.rect);
        };
        let mut frames = Frames::new();
        frames.window(Vec2::new(900.0, 700.0));
        frames.idle(4, &mut show);
        let start = shown.get();
        assert!(start.is_positive(), "from_start={from_start}: the layer shows: {start:?}");
        assert!((start.center().x - ANCHOR.center().x).abs() < SLACK, "from_start={from_start}: it opens centred: {start:?}");

        pointer::drag(&mut frames, start.right_center() - Vec2::new(1.0, 0.0), Vec2::new(80.0, 0.0), &mut show);
        frames.idle(3, &mut show);
        let dragged = shown.get();
        if !from_start {
            assert!(near(dragged, start), "the centred layer holds its right edge: {start:?} -> {dragged:?}");
            continue;
        }
        assert!(dragged.width() > start.width() + 40.0, "the right edge widens it: {start:?} -> {dragged:?}");
        assert!((dragged.left() - start.left()).abs() < SLACK, "the left edge stays while it widens: {start:?} -> {dragged:?}");
        // Dragged past the window's bottom, it shows clamped there; a drag back up shrinks it from what it shows.
        pointer::drag(&mut frames, dragged.center_bottom() - Vec2::new(0.0, 1.0), Vec2::new(0.0, 4000.0), &mut show);
        frames.idle(3, &mut show);
        let past = shown.get();
        pointer::drag(&mut frames, past.center_bottom() - Vec2::new(0.0, 1.0), Vec2::new(0.0, -100.0), &mut show);
        frames.idle(3, &mut show);
        let shrunk = shown.get();
        assert!(shrunk.height() < past.height() - 50.0, "a drag up from the window's bottom shrinks it: {past:?} -> {shrunk:?}");
        let dragged = shrunk;

        open.set(false);
        frames.idle(3, &mut show);
        open.set(true);
        frames.idle(4, &mut show);
        let reopened = shown.get();
        assert!((reopened.width() - dragged.width()).abs() < SLACK, "it reopens at the new width: {dragged:?} -> {reopened:?}");
        assert!((reopened.center().x - ANCHOR.center().x).abs() < SLACK, "it reopens centred on its anchor: {reopened:?}");
    }
}

/// A layer that resizes from its start edge and flipped above its anchor for want of room below keeps the pins of the
/// side it stands on after a resize leaves it where it is: its top edge, away from the anchor, still resizes it, by its
/// grip and by keyboard Size.
#[trial]
fn a_centred_layer_that_flipped_above_keeps_its_top_grip_after_a_resize() {
    const LOW: Rect = Rect { min: Pos2::new(400.0, 640.0), max: Pos2::new(430.0, 660.0) };
    let (shown, log, seen) = (Cell::new(Rect::NOTHING), RefCell::new(Vec::new()), RefCell::new(Seen::default()));
    let mut show = |ui: &mut Ui| {
        let overlay = Overlay::popover()
            .place(Place::anchored(Anchor::Rect(LOW), Side::Below, Align::Center))
            .resizable(true)
            .fit(OverlayFit::Resizable)
            .resize_from_start(true);
        let props = ContainerProps::new().mount(Mount::Layer(overlay)).sizing(Sizing::Content).command_scope(<WindowCommand as CommandSet>::SCOPE);
        let out = Pane { common: Common::new(), props, log: &log }.id_salt("flipped").show(ui, |ui, _| {
            Probe::new(&seen).size(BODY).sense(Sense::CLICK | Sense::FOCUS).show(ui);
        });
        shown.set(out.output.rect);
    };
    let mut frames = Frames::new();
    frames.window(Vec2::new(900.0, 700.0));
    frames.idle(4, &mut show);
    let start = shown.get();
    assert!(start.bottom() <= LOW.top() + SLACK, "it flips above its anchor: {start:?}");
    pointer::drag(&mut frames, start.right_center() - Vec2::new(1.0, 0.0), Vec2::new(60.0, 0.0), &mut show);
    frames.idle(3, &mut show);
    let wider = shown.get();
    assert!(wider.width() > start.width() + 30.0, "the right edge widens it: {start:?} -> {wider:?}");
    pointer::drag(&mut frames, wider.center_top() + Vec2::new(0.0, 1.0), Vec2::new(0.0, -60.0), &mut show);
    frames.idle(3, &mut show);
    let taller = shown.get();
    assert!(taller.height() > wider.height() + 30.0, "its top edge still resizes it: {wider:?} -> {taller:?}");
    assert!((taller.bottom() - wider.bottom()).abs() < SLACK, "the edge facing the anchor stays: {wider:?} -> {taller:?}");

    // Keyboard Size moves the same edge: Up grows it upward and the bottom, facing the anchor, stays.
    pointer::click(&mut frames, taller.center(), &mut show);
    assert!(commands::fire(&frames.ctx, WindowCommand::Size, FireSource::Menu), "the layer is a window instance");
    frames.idle(2, &mut show);
    for _ in 0..2 {
        frames.frame(vec![key_press(Key::ArrowUp, Modifiers::NONE)], &mut show);
        frames.idle(1, &mut show);
    }
    frames.frame(vec![key_press(Key::Enter, Modifiers::NONE)], &mut show);
    frames.idle(2, &mut show);
    let stepped = shown.get();
    assert!(stepped.height() > taller.height() + SLACK, "Up grows it by its top edge: {taller:?} -> {stepped:?}");
    assert!((stepped.bottom() - taller.bottom()).abs() < SLACK, "the edge facing the anchor stays: {taller:?} -> {stepped:?}");
}

/// A layer that resizes from its start edge, left near the window's right edge at its least width: when the window
/// narrows below the room it needs from there, it shows moved inward, whole inside the window.
#[trial]
fn a_least_size_layer_left_near_the_edge_moves_inward_when_the_window_narrows() {
    const LEAST: Vec2 = Vec2::new(360.0, 60.0);
    let (shown, log, seen) = (Cell::new(Rect::NOTHING), RefCell::new(Vec::new()), RefCell::new(Seen::default()));
    let mut show = |ui: &mut Ui| {
        let overlay = Overlay::popover()
            .place(Place::anchored(Anchor::Rect(ANCHOR), Side::Below, Align::Center))
            .resizable(true)
            .fit(OverlayFit::Resizable)
            .min_size(LEAST)
            .resize_from_start(true);
        let props = ContainerProps::new().mount(Mount::Layer(overlay)).sizing(Sizing::Content);
        let out = Pane { common: Common::new(), props, log: &log }.id_salt("least").show(ui, |ui, _| {
            Probe::new(&seen).size(BODY).show(ui);
        });
        shown.set(out.output.rect);
    };
    let mut frames = Frames::new();
    frames.window(Vec2::new(900.0, 700.0));
    frames.idle(4, &mut show);
    let start = shown.get();
    pointer::drag(&mut frames, start.right_center() - Vec2::new(1.0, 0.0), Vec2::new(200.0, 0.0), &mut show);
    frames.idle(3, &mut show);
    let wider = shown.get();
    assert!(wider.width() > start.width() + 100.0, "the right edge widens it: {start:?} -> {wider:?}");
    // From its left edge the narrowed window leaves less than its least width.
    let narrow = wider.left() + LEAST.x - 100.0;
    frames.window(Vec2::new(narrow, 700.0));
    frames.idle(4, &mut show);
    let fitted = shown.get();
    assert!(fitted.width() >= LEAST.x - SLACK, "it keeps its least width: {fitted:?}");
    assert!(fitted.right() <= narrow + SLACK, "it shows inside the narrowed window ({narrow}): {fitted:?}");
    // A window narrower than its least width caps it at the window.
    let narrower = LEAST.x - 60.0;
    frames.window(Vec2::new(narrower, 700.0));
    frames.idle(4, &mut show);
    let capped = shown.get();
    assert!(capped.left() >= -SLACK && capped.right() <= narrower + SLACK, "it shows inside the window ({narrower}): {capped:?}");
}

/// Under right to left a centred layer that resizes from its start edge holds its right edge and resizes by its left
/// one; dragged past the window's left edge, it shows inside the window with its right edge where it was.
#[trial]
fn a_right_to_left_centred_layer_dragged_past_the_left_edge_shows_inside_the_window() {
    let (shown, log, seen) = (Cell::new(Rect::NOTHING), RefCell::new(Vec::new()), RefCell::new(Seen::default()));
    let pane = |ui: &mut Ui| {
        let overlay = Overlay::popover()
            .place(Place::anchored(Anchor::Rect(ANCHOR), Side::Below, Align::Center))
            .resizable(true)
            .fit(OverlayFit::Resizable)
            .resize_from_start(true);
        let props = ContainerProps::new().mount(Mount::Layer(overlay)).sizing(Sizing::Content);
        let out = Pane { common: Common::new(), props, log: &log }.id_salt("rtl").show(ui, |ui, _| {
            Probe::new(&seen).size(BODY).show(ui);
        });
        shown.set(out.output.rect);
    };
    let mut show = |ui: &mut Ui| with_env(ui, |o| o.direction = Some(Direction::Rtl), pane);
    let mut frames = Frames::new();
    frames.window(Vec2::new(900.0, 700.0));
    frames.idle(4, &mut show);
    let start = shown.get();
    pointer::drag(&mut frames, start.left_center() + Vec2::new(1.0, 0.0), Vec2::new(-4000.0, 0.0), &mut show);
    frames.idle(3, &mut show);
    let wide = shown.get();
    assert!(wide.width() > start.width() + 100.0, "the left edge widens it: {start:?} -> {wide:?}");
    assert!(wide.left() >= -SLACK, "it shows inside the window: {wide:?}");
    assert!((wide.right() - start.right()).abs() < SLACK, "the right edge stays: {start:?} -> {wide:?}");
}

/// Keyboard Size uses a fitted float's shifted displayed position even when its saved size already fits.
#[trial]
fn keyboard_size_on_a_position_fitted_saved_float_starts_at_its_displayed_rect() {
    let (shown, log, seen, focus_press) =
        (Cell::new(Rect::NOTHING), RefCell::new(Vec::new()), RefCell::new(Seen::default()), RefCell::new(Vec::new()));
    let overlay = Overlay::floating().movable(true).resizable(true).fit(OverlayFit::Resizable).fit_saved_layer_size_to_room(true);
    let probe_center = |rect: Rect| rect.min + Vec2::new(BODY.x / 2.0, HEADER.y + BODY.y / 2.0);
    let mut show = |ui: &mut Ui| {
        let props = ContainerProps::new()
            .mount(Mount::Layer(overlay.clone()))
            .sizing(Sizing::Content)
            .command_scope(<WindowCommand as CommandSet>::SCOPE)
            .header(HeaderRegion::new().band(DragBand::Move));
        let out = FocusPane { common: Common::new(), props, log: &log, focus_press: &focus_press, grip: None }
            .id_salt("keyboard-position-fitted-size")
            .show(ui, |ui, _| {
                Probe::new(&seen).size(BODY).sense(Sense::CLICK | Sense::FOCUS).show(ui);
            });
        shown.set(out.output.rect);
    };
    let mut frames = Frames::new();
    frames.window(Vec2::new(1200.0, 900.0));
    frames.idle(4, &mut show);
    let opened = shown.get();
    let opening_room = craft_ui::contract::overlay::layer_room(&frames.ctx);
    assert!(opening_room.contains_rect(opened), "the float opens inside the layer room: {opening_room:?}: {opened:?}");
    pointer::drag(&mut frames, opened.right_bottom() - Vec2::splat(1.0), Vec2::new(180.0, 0.0), &mut show);
    frames.idle(3, &mut show);
    let user_sized = shown.get();
    assert!(user_sized.width() > opened.width() + 120.0, "a grip resize creates explicit width above natural sizing: {opened:?} -> {user_sized:?}");
    assert!(user_sized.width() < 640.0, "the saved width remains below the narrower room: {user_sized:?}");
    let room = craft_ui::contract::overlay::layer_room(&frames.ctx);
    let move_to_right_edge = room.right() - user_sized.right() - SLACK;
    let move_press = header_of(user_sized);
    assert!(room.contains(move_press), "the move-band press starts inside the live layer room: {room:?}: {move_press:?}");
    pointer::drag(&mut frames, move_press, Vec2::new(move_to_right_edge, 0.0), &mut show);
    frames.idle(3, &mut show);
    let remembered = shown.get();
    assert!(
        (remembered.size() - user_sized.size()).abs().max_elem() < SLACK,
        "moving keeps the user-sized placement: {user_sized:?} -> {remembered:?}"
    );
    assert!(remembered.min.x > user_sized.min.x + SLACK, "the move-band drag changes the float origin: {user_sized:?} -> {remembered:?}");
    assert!(remembered.right() > room.right() - 4.0, "the moved float reaches the live room's right edge: {room:?}: {remembered:?}");

    frames.window(Vec2::new(640.0, 900.0));
    frames.idle(3, &mut show);
    let fitted = shown.get();
    assert!((fitted.size() - remembered.size()).abs().max_elem() < SLACK, "only position is fitted: {remembered:?} -> {fitted:?}");
    assert!(fitted.min.x < remembered.min.x - SLACK, "the displayed float shifts left into the narrower room: {remembered:?} -> {fitted:?}");
    log.borrow_mut().clear();
    focus_press.borrow_mut().clear();
    pointer::click(&mut frames, probe_center(fitted), &mut show);
    frames.frame(vec![key_press(Key::Tab, Modifiers::NONE)], &mut show);
    frames.idle(1, &mut show);
    let probe = seen.borrow().id.expect("the Probe has an instance id");
    let probe_rect = seen.borrow().rect;
    assert!(probe_rect.contains(probe_center(fitted)), "the click point is inside the fitted Probe: {:?} in {:?}", probe_center(fitted), probe_rect);
    let focused = *focus_press.borrow().last().expect("Tab focus reports the current focus");
    assert_keyboard_size_focus_and_press(focused, probe, "after the settled Tab focus step");
    assert!(commands::fire(&frames.ctx, WindowCommand::Size, FireSource::Menu), "the floating layer accepts keyboard Size");
    frames.idle(1, &mut show);
    let dispatched = *focus_press.borrow().last().expect("command consumption reports focus");
    assert_keyboard_size_focus_and_press(dispatched, probe, "after Menu command consumption");
    assert_keyboard_size_began(&log.borrow(), fitted);

    assert!(fitted.width() > BODY.x + SLACK, "the fitted width has room above its body minimum: {fitted:?}");
    frames.frame(vec![key_press(Key::ArrowLeft, Modifiers::NONE)], &mut show);
    frames.idle(2, &mut show);
    let resized = shown.get();
    assert!(resized.right() < fitted.right() - SLACK, "the first Size arrow shrinks from the displayed right edge: {fitted:?} -> {resized:?}");
    assert!((resized.min - fitted.min).abs().max_elem() < SLACK, "the first Size arrow preserves the displayed left edge: {fitted:?} -> {resized:?}");
    frames.frame(vec![key_press(Key::Escape, Modifiers::NONE)], &mut show);
    frames.idle(2, &mut show);
    let cancelled = *log.borrow().last().expect("Escape reports the Size cancellation");
    assert_eq!(cancelled.phase, GesturePhase::Cancel);
    assert!(near(shown.get(), fitted), "Escape restores the displayed pre-mode rectangle: {fitted:?} -> {:?}", shown.get());
    frames.window(Vec2::new(1200.0, 900.0));
    frames.idle(3, &mut show);
    assert!(near(shown.get(), remembered), "room growth restores the remembered placement: {remembered:?} -> {:?}", shown.get());
}
/// Keyboard Size starts at the fitted size the user can see, while Escape preserves the remembered oversized placement.
#[trial]
fn keyboard_size_on_a_fitted_saved_float_starts_at_its_displayed_size() {
    let (shown, log, seen, focus_press) =
        (Cell::new(Rect::NOTHING), RefCell::new(Vec::new()), RefCell::new(Seen::default()), RefCell::new(Vec::new()));
    let overlay = Overlay::floating().movable(true).resizable(true).fit(OverlayFit::Resizable).fit_saved_layer_size_to_room(true);
    let probe_center = |rect: Rect| rect.min + Vec2::new(BODY.x / 2.0, HEADER.y + BODY.y / 2.0);
    let mut show = |ui: &mut Ui| {
        let props =
            ContainerProps::new().mount(Mount::Layer(overlay.clone())).sizing(Sizing::Content).command_scope(<WindowCommand as CommandSet>::SCOPE);
        let out = FocusPane { common: Common::new(), props, log: &log, focus_press: &focus_press, grip: None }.id_salt("keyboard-fitted-size").show(
            ui,
            |ui, _| {
                Probe::new(&seen).size(BODY).sense(Sense::CLICK | Sense::FOCUS).show(ui);
            },
        );
        shown.set(out.output.rect);
    };
    let mut frames = Frames::new();
    frames.window(Vec2::new(1200.0, 900.0));
    frames.idle(4, &mut show);
    let opened = shown.get();
    pointer::drag(&mut frames, opened.right_bottom() - Vec2::splat(1.0), Vec2::new(600.0, 0.0), &mut show);
    frames.idle(3, &mut show);
    let remembered = shown.get();
    assert!(remembered.width() > opened.width() + 200.0, "the user has a genuinely oversized saved layer: {opened:?} -> {remembered:?}");

    frames.window(SMALL_WINDOW);
    frames.idle(3, &mut show);
    let fitted = shown.get();
    assert!(fitted.width() < remembered.width() - SLACK, "the saved width is fitted: {remembered:?} -> {fitted:?}");
    assert!((fitted.height() - remembered.height()).abs() < SLACK, "the saved height remains available: {remembered:?} -> {fitted:?}");
    log.borrow_mut().clear();
    focus_press.borrow_mut().clear();
    pointer::click(&mut frames, probe_center(fitted), &mut show);
    frames.frame(vec![key_press(Key::Tab, Modifiers::NONE)], &mut show);
    frames.idle(1, &mut show);
    let probe = seen.borrow().id.expect("the Probe has an instance id");
    let focused = *focus_press.borrow().last().expect("the Tab focus step reports focus and pointer state");
    assert_keyboard_size_focus_and_press(focused, probe, "after the settled Tab focus step");
    assert!(commands::fire(&frames.ctx, WindowCommand::Size, FireSource::Menu), "the floating layer accepts keyboard Size");
    frames.idle(1, &mut show);
    let dispatched = *focus_press.borrow().last().expect("the command-consumption pass reports focus and pointer state");
    assert_keyboard_size_focus_and_press(dispatched, probe, "after Menu command consumption");
    assert_keyboard_size_began(&log.borrow(), fitted);
    frames.window(Vec2::new(1200.0, 900.0));
    frames.idle(3, &mut show);
    let grown_during_size = shown.get();
    assert!(near(grown_during_size, remembered), "the displayed layer grows while Size is still active: {grown_during_size:?}");
    frames.frame(vec![key_press(Key::Enter, Modifiers::NONE)], &mut show);
    frames.idle(2, &mut show);
    assert_keyboard_size_committed(&log.borrow(), shown.get(), remembered);

    frames.window(SMALL_WINDOW);
    frames.idle(3, &mut show);
    let fitted = shown.get();
    log.borrow_mut().clear();
    pointer::click(&mut frames, probe_center(fitted), &mut show);
    assert!(commands::fire(&frames.ctx, WindowCommand::Move, FireSource::Menu), "the floating layer accepts keyboard Move");
    frames.idle(2, &mut show);
    let move_begin = *log.borrow().last().expect("keyboard Move reports its fitted Begin");
    assert_eq!(move_begin.phase, GesturePhase::Begin);
    assert!(near(move_begin.rect, fitted), "Move begins at the displayed fitted geometry: {:?} vs {fitted:?}", move_begin.rect);
    frames.frame(vec![key_press(Key::ArrowLeft, Modifiers::NONE), key_press(Key::ArrowUp, Modifiers::NONE)], &mut show);
    frames.idle(2, &mut show);
    let moved = shown.get();
    assert!(moved.min.x < fitted.min.x - 2.0, "keyboard Move nudges from the visible fitted rectangle: {fitted:?} -> {moved:?}");
    assert!(moved.min.y < fitted.min.y - 2.0, "same-frame upward Move accumulates after horizontal Move: {fitted:?} -> {moved:?}");
    assert_eq!(moved.size(), fitted.size(), "keyboard Move keeps the visible size during the fitted pass");
    frames.frame(vec![key_press(Key::Enter, Modifiers::NONE)], &mut show);
    frames.idle(2, &mut show);
    frames.window(Vec2::new(1200.0, 900.0));
    frames.idle(3, &mut show);
    assert_eq!(shown.get().size(), remembered.size(), "keyboard Move preserves the remembered size when the room grows");

    frames.window(SMALL_WINDOW);
    frames.idle(3, &mut show);
    let fitted = shown.get();
    log.borrow_mut().clear();
    pointer::click(&mut frames, probe_center(fitted), &mut show);
    assert!(commands::fire(&frames.ctx, WindowCommand::Move, FireSource::Menu), "keyboard Move restarts on the fitted float");
    frames.idle(2, &mut show);
    frames.frame(vec![key_press(Key::ArrowLeft, Modifiers::NONE)], &mut show);
    frames.idle(2, &mut show);
    let before_cancel = shown.get();
    assert!(before_cancel.min.x < fitted.min.x - 2.0, "the temporary Move changes the displayed position: {fitted:?} -> {before_cancel:?}");
    frames.frame(vec![key_press(Key::Escape, Modifiers::NONE)], &mut show);
    frames.idle(2, &mut show);
    let cancelled = *log.borrow().last().expect("keyboard Move reports its Cancel");
    assert_eq!(cancelled.phase, GesturePhase::Cancel);
    assert!(near(cancelled.rect, fitted), "Cancel reports the restored fitted geometry: {:?} vs {fitted:?}", cancelled.rect);
    assert!(near(shown.get(), fitted), "Escape restores the fitted position: {:?} vs {fitted:?}", shown.get());

    pointer::click(&mut frames, probe_center(fitted), &mut show);
    assert!(commands::fire(&frames.ctx, WindowCommand::Size, FireSource::Menu), "keyboard Size restarts on the fitted float");
    frames.idle(2, &mut show);
    frames.frame(vec![key_press(Key::ArrowLeft, Modifiers::NONE)], &mut show);
    frames.idle(2, &mut show);
    let resized = shown.get();
    assert!(resized.width() < fitted.width() - SLACK, "keyboard resize starts from the displayed fitted edge: {fitted:?} -> {resized:?}");
    assert!((resized.height() - fitted.height()).abs() < SLACK, "a horizontal Size step preserves fitted height: {fitted:?} -> {resized:?}");
    assert_eq!(log.borrow().last().map(|change| change.phase), Some(GesturePhase::Update), "a horizontal Size step reports Update");
    frames.window(Vec2::new(560.0, 400.0));
    frames.idle(3, &mut show);
    let clamped = shown.get();
    frames.frame(vec![key_press(Key::ArrowLeft, Modifiers::NONE)], &mut show);
    frames.idle(2, &mut show);
    let resized_after_room_change = shown.get();
    assert!(
        resized_after_room_change.width() < clamped.width() - SLACK,
        "Size rebases to the newly fitted rectangle after the room shrinks: {clamped:?} -> {resized_after_room_change:?}"
    );
    assert!((resized_after_room_change.height() - fitted.height()).abs() < SLACK, "a second horizontal step preserves height");
    frames.frame(vec![key_press(Key::Escape, Modifiers::NONE)], &mut show);
    frames.idle(3, &mut show);
    let size_cancel = *log.borrow().last().expect("keyboard Size reports its Cancel");
    assert_eq!(size_cancel.phase, GesturePhase::Cancel);
    assert!(near(size_cancel.rect, fitted), "Size Cancel reports the original fitted geometry: {:?} vs {fitted:?}", size_cancel.rect);
    frames.window(SMALL_WINDOW);
    frames.idle(3, &mut show);
    assert!(
        near(shown.get(), fitted),
        "Escape restores the original remembered placement after the temporary resize: {fitted:?} -> {:?}",
        shown.get()
    );
}

/// A fitted saved float whose minimum grows past the size the user left it at (a wider section) shows at the new
/// minimum, held to the room, and the remembered size comes back once the minimum drops again.
#[trial]
fn a_fitted_saved_float_rests_at_a_minimum_raised_past_its_saved_size() {
    let (shown, log, seen, limits) =
        (Cell::new(Rect::NOTHING), RefCell::new(Vec::new()), RefCell::new(Seen::default()), Cell::new(SizeLimits::default()));
    let mut show = |ui: &mut Ui| {
        let overlay =
            Overlay::floating().movable(true).resizable(true).fit(OverlayFit::Resizable).fit_saved_layer_size_to_room(true).size_limits(limits.get());
        let props = ContainerProps::new().mount(Mount::Layer(overlay)).sizing(Sizing::Content);
        let out = Pane { common: Common::new(), props, log: &log }.id_salt("raised-min").show(ui, |ui, _| {
            Probe::new(&seen).size(BODY).show(ui);
        });
        shown.set(out.output.rect);
    };
    let mut frames = Frames::new();
    frames.window(Vec2::new(1200.0, 900.0));
    frames.idle(4, &mut show);
    let opened = shown.get();
    pointer::drag(&mut frames, opened.right_bottom() - Vec2::splat(1.0), Vec2::new(200.0, 0.0), &mut show);
    frames.idle(3, &mut show);
    let remembered = shown.get();
    assert!(remembered.width() > opened.width() + 100.0, "the user gives the layer a size of its own: {opened:?} -> {remembered:?}");

    let wider = remembered.width() + 150.0;
    limits.set(SizeLimits::at_least(Vec2::new(wider, 0.0)));
    frames.idle(3, &mut show);
    let raised = shown.get();
    assert!((raised.width() - wider).abs() < SLACK, "the layer rests at the raised minimum width {wider}: {remembered:?} -> {raised:?}");
    assert!((raised.height() - remembered.height()).abs() < SLACK, "a raised minimum width keeps the saved height: {raised:?}");

    limits.set(SizeLimits::default());
    frames.idle(3, &mut show);
    assert!(near(shown.get(), remembered), "the remembered size comes back once the minimum drops: {:?} vs {remembered:?}", shown.get());

    limits.set(SizeLimits { min: Vec2::new(wider, 0.0), max: Some(Vec2::new(wider - 100.0, SizeLimits::BOUND)) });
    frames.idle(3, &mut show);
    let conflicting = shown.get();
    assert!((conflicting.width() - wider).abs() < SLACK, "the minimum wins over a smaller maximum, as a resize keeps it: {conflicting:?}");

    let room = craft_ui::contract::overlay::layer_room(&frames.ctx);
    limits.set(SizeLimits::at_least(Vec2::new(room.width() * 2.0, 0.0)));
    frames.idle(3, &mut show);
    let held = shown.get();
    assert!(held.width() > raised.width() + SLACK, "a minimum wider than the room still raises the layer: {held:?}");
    assert!(room.contains_rect(held.shrink(SLACK)), "a minimum wider than the room is held to it: {held:?} in {room:?}");

    limits.set(SizeLimits::at_least(Vec2::new(wider, 0.0)));
    frames.idle(3, &mut show);
    let raised = shown.get();
    pointer::drag(&mut frames, raised.right_bottom() - Vec2::splat(1.0), Vec2::new(40.0, 0.0), &mut show);
    frames.idle(3, &mut show);
    let grown = shown.get();
    assert!(
        (grown.width() - (raised.width() + 40.0)).abs() < SLACK,
        "a grip resize starts from the raised width the layer shows: {raised:?} -> {grown:?}"
    );
}

/// An inward keyboard resize cannot expand a saved float past the room when its minimum is larger.
#[trial]
fn keyboard_size_at_a_room_fitted_minimum_preserves_the_saved_float() {
    check_room_fitted_minimum_resize(None);
}

/// An inward low-edge grip drag at the same fitted floor keeps the remembered placement.
#[trial]
fn grip_resize_at_a_room_fitted_minimum_preserves_the_saved_float() {
    check_room_fitted_minimum_resize(Some(ResizeEdge::Left));
}

/// An inward horizontal and outward vertical corner drag can grow the float along the unconstrained axis.
#[trial]
fn corner_resize_at_a_room_fitted_minimum_saves_the_changed_size() {
    check_room_fitted_minimum_resize(Some(ResizeEdge::BottomLeft));
}

fn check_room_fitted_minimum_resize(edge: Option<ResizeEdge>) {
    let (shown, log, seen, focus_press) =
        (Cell::new(Rect::NOTHING), RefCell::new(Vec::new()), RefCell::new(Seen::default()), RefCell::new(Vec::new()));
    let (limits, grip) = (Cell::new(SizeLimits::default()), Cell::new(None));
    let mut show = |ui: &mut Ui| {
        let overlay =
            Overlay::floating().movable(true).resizable(true).fit(OverlayFit::Resizable).fit_saved_layer_size_to_room(true).size_limits(limits.get());
        let props = ContainerProps::new().mount(Mount::Layer(overlay)).sizing(Sizing::Content).command_scope(<WindowCommand as CommandSet>::SCOPE);
        let out = FocusPane { common: Common::new(), props, log: &log, focus_press: &focus_press, grip: edge.map(|edge| (edge, &grip)) }
            .id_salt("room-fitted-minimum")
            .show(ui, |ui, _| {
                Probe::new(&seen).size(BODY).sense(Sense::CLICK | Sense::FOCUS).show(ui);
            });
        shown.set(out.output.rect);
    };
    let mut frames = Frames::new();
    frames.window(Vec2::new(1200.0, 900.0));
    frames.idle(4, &mut show);
    let opened = shown.get();
    pointer::drag(&mut frames, opened.right_bottom() - Vec2::splat(1.0), Vec2::new(200.0, 0.0), &mut show);
    frames.idle(3, &mut show);
    let remembered = shown.get();
    assert!(remembered.width() > opened.width() + 100.0, "the user saved an explicit size: {opened:?} -> {remembered:?}");

    let room = craft_ui::contract::overlay::layer_room(&frames.ctx);
    let minimum = room.width() * 2.0;
    limits.set(SizeLimits::at_least(Vec2::new(minimum, 0.0)));
    frames.idle(3, &mut show);
    let fitted = shown.get();
    assert!(minimum > fitted.width() + SLACK, "the minimum exceeds the displayed width: {minimum} vs {fitted:?}");
    assert!(fitted.width() > remembered.width() + SLACK, "the fitted width differs from the remembered width: {remembered:?} -> {fitted:?}");
    assert!(room.contains_rect(fitted.shrink(SLACK)), "the starting float fits the room: {fitted:?} in {room:?}");
    log.borrow_mut().clear();

    let grow = if edge == Some(ResizeEdge::BottomLeft) { 60.0 } else { 0.0 };
    let kind = if let Some(edge) = edge {
        let grip = grip.get().expect("the requested live grip stands on the fitted float");
        let from = grip.center();
        assert!(fitted.contains(from) && room.contains(from), "the drag starts on the visible grip: {grip:?}");
        let by = Vec2::new(40.0, grow);
        assert!(room.contains(from + by), "the drag ends inside the room");
        if grow > 0.0 {
            assert!(fitted.bottom() + grow < room.bottom(), "the vertical axis has room to grow: {fitted:?} in {room:?}");
        }
        pointer::drag(&mut frames, from, by, &mut show);
        frames.idle(2, &mut show);
        PlacementKind::Size(edge)
    } else {
        let probe_center = seen.borrow().rect.center();
        assert!(fitted.contains(probe_center) && room.contains(probe_center), "the click targets the visible Probe");
        pointer::click(&mut frames, probe_center, &mut show);
        frames.frame(vec![key_press(Key::Tab, Modifiers::NONE)], &mut show);
        frames.idle(1, &mut show);
        let probe = seen.borrow().id.expect("the Probe has an instance id");
        let focused = *focus_press.borrow().last().expect("the Tab focus step reports focus and pointer state");
        assert_keyboard_size_focus_and_press(focused, probe, "after the settled Tab focus step");
        assert!(commands::fire(&frames.ctx, WindowCommand::Size, FireSource::Menu), "the floating layer accepts keyboard Size");
        frames.idle(1, &mut show);
        let dispatched = *focus_press.borrow().last().expect("the command-consumption pass reports focus and pointer state");
        assert_keyboard_size_focus_and_press(dispatched, probe, "after Menu command consumption");
        assert_keyboard_size_began(&log.borrow(), fitted);
        frames.frame(vec![key_press(Key::ArrowLeft, Modifiers::NONE)], &mut show);
        frames.idle(1, &mut show);
        frames.frame(vec![key_press(Key::Enter, Modifiers::NONE)], &mut show);
        frames.idle(2, &mut show);
        PlacementKind::Keyboard
    };
    let expected = {
        let changes = log.borrow();
        let began = changes.first().expect("the resize reports Begin");
        assert_eq!(began.kind, kind);
        assert_eq!(began.phase, GesturePhase::Begin);
        assert!(near(began.rect, fitted), "the resize begins at the visible fitted rect: {:?}", began.rect);
        assert!(changes.iter().any(|change| change.phase == GesturePhase::Update), "the inward resize reports Update: {changes:?}");
        let committed = changes.last().expect("the resize reports Commit");
        assert_eq!(committed.phase, GesturePhase::Commit);
        for change in changes.iter() {
            assert_eq!(change.kind, kind);
            if grow > 0.0 {
                assert!(
                    (change.rect.width() - fitted.width()).abs() < SLACK,
                    "the inward corner resize keeps the fitted width: {change:?} vs {fitted:?}"
                );
            } else {
                assert!(near(change.rect, fitted), "an inward resize at the fitted minimum keeps the visible rect: {change:?} vs {fitted:?}");
            }
        }
        if grow > 0.0 {
            let updates = &changes[1..changes.len() - 1];
            assert!(updates.iter().all(|change| change.phase == GesturePhase::Update), "only Updates occur between Begin and Commit");
            assert!(
                updates.iter().any(|change| change.rect.height() > fitted.height() + SLACK),
                "the corner drag grows the height during Update: {changes:?}"
            );
            let grown = Rect::from_min_max(fitted.min, fitted.max + Vec2::new(0.0, grow));
            assert!(near(committed.rect, grown), "the corner drag commits the increased height: {committed:?} vs {grown:?}");
            committed.rect
        } else {
            remembered
        }
    };
    limits.set(SizeLimits::default());
    frames.idle(3, &mut show);
    assert!(near(shown.get(), expected), "the resize preserves the expected saved placement: {expected:?} -> {:?}", shown.get());
}

/// The rect the layers of the bounds trial are kept inside, and an anchor at its bottom end corner.
const BOUNDS: Rect = Rect { min: Pos2::new(100.0, 100.0), max: Pos2::new(400.0, 360.0) };
const EDGE: Rect = Rect { min: Pos2::new(370.0, 320.0), max: Pos2::new(400.0, 340.0) };

/// A layer with bounds shows inside them however it is placed: hung from an anchor at their edge, it slides inside
/// them as it slides inside the screen; placed at a position outside them, it is kept inside.
#[trial]
fn a_layer_with_bounds_shows_inside_them_hung_or_placed() {
    let hung = Overlay::popover().place(Place::anchored(Anchor::Rect(EDGE), Side::Below, Align::Start));
    let placed_at = Overlay::floating().placed_at(Pos2::new(BOUNDS.right() - 20.0, BOUNDS.top() - 50.0));
    for (name, overlay) in [("hung", hung), ("placed_at", placed_at)] {
        let (shown, log, seen) = (Cell::new(Rect::NOTHING), RefCell::new(Vec::new()), RefCell::new(Seen::default()));
        let mut show = |ui: &mut Ui| {
            let props = ContainerProps::new().mount(Mount::Layer(overlay.clone().bounds(BOUNDS))).sizing(Sizing::Content);
            let out = Pane { common: Common::new(), props, log: &log }.id_salt(name).show(ui, |ui, _| {
                Probe::new(&seen).size(BODY).show(ui);
            });
            shown.set(out.output.rect);
        };
        let mut frames = Frames::new();
        frames.idle(4, &mut show);
        let rect = shown.get();
        assert!(rect.is_positive(), "{name}: the layer shows: {rect:?}");
        assert!(BOUNDS.expand(SLACK).contains_rect(rect), "{name}: the layer lies inside {BOUNDS:?}: {rect:?}");
    }
}

/// A float placed by its top share within bounds keeps its top at that share of the bounds' height, centered across
/// them, whether its scrolling body is short or taller than the bounds: the tall one is held to the room below the top
/// and scrolls. Guards against a room measured on the whole screen, where a tall body outgrew the bounds and the keep
/// rule pushed the layer's top up.
#[trial]
fn a_float_placed_by_its_top_share_keeps_its_top_within_bounds_as_its_body_grows() {
    let top = BOUNDS.top() + BOUNDS.height() * 0.2;
    for height in [40.0, BOUNDS.height() * 2.0] {
        let (shown, log, seen) = (Cell::new(Rect::NOTHING), RefCell::new(Vec::new()), RefCell::new(Seen::default()));
        let mut show = |ui: &mut Ui| {
            let overlay = Overlay::floating().place(Place::Float(FloatPlace::top_centered(0.2))).bounds(BOUNDS);
            let props = ContainerProps::new().mount(Mount::Layer(overlay)).sizing(Sizing::Content).scroll(Scroll::vertical());
            let out = Pane { common: Common::new(), props, log: &log }.id_salt("top-share").show(ui, |ui, _| {
                Probe::new(&seen).size(Vec2::new(BODY.x, height)).show(ui);
            });
            shown.set(out.output.rect);
        };
        let mut frames = Frames::new();
        frames.idle(4, &mut show);
        let rect = shown.get();
        assert!(rect.is_positive(), "body {height}: the layer shows: {rect:?}");
        assert!((rect.top() - top).abs() < SLACK, "body {height}: the top is 20% of the bounds' height down, at {top}: {rect:?}");
        assert!((rect.center().x - BOUNDS.center().x).abs() < SLACK, "body {height}: the layer is centered across {BOUNDS:?}: {rect:?}");
        assert!(rect.bottom() <= BOUNDS.bottom() + SLACK, "body {height}: the layer stays inside {BOUNDS:?}: {rect:?}");
    }
}

/// The windows a centered float shows in.
const WINDOW: Vec2 = Vec2::new(800.0, 600.0);
const SMALL_WINDOW: Vec2 = Vec2::new(640.0, 480.0);

/// Runs a centered float that holds a control and, below it, a row `row` tall (none at 0), until it rests, and returns
/// the float's rect and the control's.
fn centered_with_row(frames: &mut Frames, overlay: &Overlay, row: f32) -> (Rect, Rect) {
    let (shown, log) = (Cell::new(Rect::NOTHING), RefCell::new(Vec::new()));
    let (control, below) = (RefCell::new(Seen::default()), RefCell::new(Seen::default()));
    frames.idle(4, |ui: &mut Ui| {
        let props = ContainerProps::new().mount(Mount::Layer(overlay.clone())).sizing(Sizing::Content).scroll(Scroll::vertical());
        let out = Pane { common: Common::new(), props, log: &log }.id_salt("centered").show(ui, |ui, _| {
            Probe::new(&control).size(BODY).id_salt("control").show(ui);
            if row > 0.0 {
                Probe::new(&below).size(Vec2::new(BODY.x, row)).id_salt("row").show(ui);
            }
        });
        shown.set(out.output.rect);
    });
    (shown.get(), control.into_inner().rect)
}

/// A centered float keeps its top edge, its center across and its controls where they are when a row appears below them
/// and when it goes again. A row too tall for the room below moves the float up only as far as its bottom edge needs to
/// stay inside, and without the row it is back at the top it opened at.
#[trial]
fn a_centered_float_keeps_its_top_as_rows_appear_and_go() {
    for overlay in [
        Overlay::floating(),
        Overlay::floating().bounds(BOUNDS),
        Overlay::floating().movable(true).drag_bounds(DragBounds::TitleVisible),
        Overlay::floating().movable(true).drag_bounds(DragBounds::TitleVisible).bounds(BOUNDS),
    ] {
        let region = overlay.bounds.unwrap_or(Rect::from_min_size(Pos2::ZERO, WINDOW));
        let mut frames = Frames::new();
        frames.window(WINDOW);
        let (opened, control) = centered_with_row(&mut frames, &overlay, 0.0);
        assert!((opened.center() - region.center()).abs().max_elem() < SLACK, "it opens centered in {region:?}: {opened:?}");
        let (grown, below) = centered_with_row(&mut frames, &overlay, BODY.y);
        assert!(grown.height() > opened.height() + BODY.y - SLACK, "the row makes it taller: {opened:?}, {grown:?}");
        assert!((grown.top() - opened.top()).abs() < SLACK, "its top stays: {opened:?}, {grown:?}");
        assert!((grown.center().x - opened.center().x).abs() < SLACK, "it stays centered across: {opened:?}, {grown:?}");
        assert!(near(below, control), "the control stays: {control:?}, {below:?}");
        let (full, _) = centered_with_row(&mut frames, &overlay, region.height() * 0.6);
        assert!(full.top() < opened.top() - SLACK, "a row taller than the room below moves it up: {opened:?}, {full:?}");
        assert!((full.bottom() - region.bottom()).abs() < SLACK, "it moves up no further than it needs: {full:?} in {region:?}");
        let (oversized, _) = centered_with_row(&mut frames, &overlay, region.height() * 2.0);
        if oversized.height() > region.height() {
            assert!(
                (oversized.top() - region.top()).abs() < SLACK,
                "a float taller than its bounds starts at their top: {oversized:?} in {region:?}"
            );
        } else {
            assert!(region.expand(SLACK).contains_rect(oversized), "capped content stays inside the region: {oversized:?} in {region:?}");
        }
        let (back, control_back) = centered_with_row(&mut frames, &overlay, 0.0);
        assert!(near(back, opened) && near(control_back, control), "without the row it is where it opened: {opened:?}, {back:?}");
    }
}

/// Escape during a drag of a centered float whose content has grown puts it back at the top it had when the drag began,
/// not centered afresh by its taller height.
#[trial]
fn escape_during_a_drag_returns_a_grown_centered_float_to_its_top() {
    let (shown, log, seen) = (Cell::new(Rect::NOTHING), RefCell::new(Vec::new()), RefCell::new(Seen::default()));
    let row = Cell::new(0.0_f32);
    let overlay = Overlay::floating().movable(true);
    let mut show = |ui: &mut Ui| {
        let props =
            ContainerProps::new().mount(Mount::Layer(overlay.clone())).sizing(Sizing::Content).header(HeaderRegion::new().band(DragBand::Move));
        let out = Pane { common: Common::new(), props, log: &log }.id_salt("grown-drag").show(ui, |ui, _| {
            Probe::new(&seen).size(BODY).id_salt("control").show(ui);
            if row.get() > 0.0 {
                Probe::new(&seen).size(Vec2::new(BODY.x, row.get())).id_salt("row").show(ui);
            }
        });
        shown.set(out.output.rect);
    };
    let mut frames = Frames::new();
    frames.window(WINDOW);
    frames.idle(4, &mut show);
    row.set(80.0);
    frames.idle(4, &mut show);
    let grown = shown.get();
    let press = header_of(grown);
    frames.frame(vec![pointer::moved(press)], &mut show);
    frames.frame(vec![pointer::press(press)], &mut show);
    for step in 1..=3 {
        frames.frame(vec![pointer::moved(press + Vec2::new(10.0, 10.0) * step as f32)], &mut show);
    }
    assert!(shown.get().top() > grown.top() + SLACK, "the drag moves the float: {grown:?} -> {:?}", shown.get());
    frames.frame(vec![key_press(Key::Escape, Modifiers::NONE)], &mut show);
    frames.idle(3, &mut show);
    let back = shown.get();
    assert!((back.top() - grown.top()).abs() < SLACK, "Escape returns it to the top it had: {grown:?} -> {back:?}");
}

/// Escape in the keyboard Move mode of a centered float whose content has grown puts it back at the top it had when the
/// mode began, as Escape during a drag does.
#[trial]
fn escape_in_keyboard_move_returns_a_grown_centered_float_to_its_top() {
    let (shown, log, seen) = (Cell::new(Rect::NOTHING), RefCell::new(Vec::new()), RefCell::new(Seen::default()));
    let control = RefCell::new(Seen::default());
    let row = Cell::new(0.0_f32);
    let overlay = Overlay::floating().movable(true);
    let mut show = |ui: &mut Ui| {
        let props =
            ContainerProps::new().mount(Mount::Layer(overlay.clone())).sizing(Sizing::Content).command_scope(<WindowCommand as CommandSet>::SCOPE);
        let out = Pane { common: Common::new(), props, log: &log }.id_salt("grown-keys").show(ui, |ui, _| {
            Probe::new(&control).size(BODY).sense(Sense::CLICK | Sense::FOCUS).id_salt("control").show(ui);
            if row.get() > 0.0 {
                Probe::new(&seen).size(Vec2::new(BODY.x, row.get())).id_salt("row").show(ui);
            }
        });
        shown.set(out.output.rect);
    };
    let mut frames = Frames::new();
    frames.window(WINDOW);
    frames.idle(4, &mut show);
    row.set(80.0);
    frames.idle(4, &mut show);
    let grown = shown.get();
    // The focus goes into the layer (a click, then Tab), where the mode needs it.
    let target = control.borrow().rect.center();
    pointer::click(&mut frames, target, &mut show);
    frames.frame(vec![key_press(Key::Tab, Modifiers::NONE)], &mut show);
    frames.idle(1, &mut show);
    assert!(commands::fire(&frames.ctx, WindowCommand::Move, FireSource::Menu), "the float is a window instance");
    frames.idle(2, &mut show);
    for _ in 0..3 {
        frames.frame(vec![key_press(Key::ArrowDown, Modifiers::NONE)], &mut show);
        frames.idle(1, &mut show);
    }
    assert!(shown.get().top() > grown.top() + SLACK, "the arrows move the float: {grown:?} -> {:?}", shown.get());
    frames.frame(vec![key_press(Key::Escape, Modifiers::NONE)], &mut show);
    frames.idle(3, &mut show);
    let back = shown.get();
    assert!((back.top() - grown.top()).abs() < SLACK, "Escape returns it to the top it had: {grown:?} -> {back:?}");
}

/// A position the caller gives while the keyboard Move mode runs is not the gesture's: once the caller takes it back, the
/// grown float is centered afresh.
#[trial]
fn a_position_the_caller_takes_back_during_keyboard_move_centers_the_float_afresh() {
    let (shown, log, seen) = (Cell::new(Rect::NOTHING), RefCell::new(Vec::new()), RefCell::new(Seen::default()));
    let control = RefCell::new(Seen::default());
    let (row, placed) = (Cell::new(0.0_f32), Cell::new(false));
    let mut show = |ui: &mut Ui| {
        let mut overlay = Overlay::floating().movable(true);
        if placed.get() {
            overlay = overlay.placed_at(Pos2::new(100.0, 100.0));
        }
        let props = ContainerProps::new().mount(Mount::Layer(overlay)).sizing(Sizing::Content).command_scope(<WindowCommand as CommandSet>::SCOPE);
        let out = Pane { common: Common::new(), props, log: &log }.id_salt("grown-placed").show(ui, |ui, _| {
            Probe::new(&control).size(BODY).sense(Sense::CLICK | Sense::FOCUS).id_salt("control").show(ui);
            if row.get() > 0.0 {
                Probe::new(&seen).size(Vec2::new(BODY.x, row.get())).id_salt("row").show(ui);
            }
        });
        shown.set(out.output.rect);
    };
    let mut frames = Frames::new();
    frames.window(WINDOW);
    frames.idle(4, &mut show);
    row.set(80.0);
    frames.idle(4, &mut show);
    let grown = shown.get();
    let target = control.borrow().rect.center();
    pointer::click(&mut frames, target, &mut show);
    frames.frame(vec![key_press(Key::Tab, Modifiers::NONE)], &mut show);
    frames.idle(1, &mut show);
    assert!(commands::fire(&frames.ctx, WindowCommand::Move, FireSource::Menu), "the float is a window instance");
    frames.idle(2, &mut show);
    placed.set(true);
    frames.idle(2, &mut show);
    placed.set(false);
    frames.idle(3, &mut show);
    let back = shown.get();
    assert!(back.top() < grown.top() - SLACK, "it is centered by its height now: {grown:?} -> {back:?}");
}

/// An explicitly positioned float keeps the title-only rule when content grows below the window.
#[trial]
fn an_explicit_float_keeps_its_title_only_bounds_as_content_grows() {
    let mut frames = Frames::new();
    frames.window(WINDOW);
    let overlay = Overlay::floating().movable(true).drag_bounds(DragBounds::TitleVisible).placed_at(Pos2::new(200.0, 400.0));
    let (opened, _) = centered_with_row(&mut frames, &overlay, 0.0);
    let (grown, _) = centered_with_row(&mut frames, &overlay, 300.0);
    assert!(grown.height() > opened.height() + SLACK, "the content grows: {opened:?}, {grown:?}");
    assert!((grown.top() - opened.top()).abs() < SLACK, "explicit placement keeps its top: {opened:?}, {grown:?}");
    assert!(grown.bottom() > WINDOW.y + SLACK, "the title-only rule allows content below the window: {grown:?}");
    let (back, _) = centered_with_row(&mut frames, &overlay, 0.0);
    assert!(near(back, opened), "shrinking restores the opening size and position: {opened:?}, {back:?}");
}

/// A centered float is centered by its height at the time when its window changes size, when it opens again and when it
/// stops hanging from an anchor.
#[trial]
fn a_centered_float_centers_again_in_a_resized_window_and_when_it_reopens() {
    let centered = |rect: Rect, window: Vec2| (rect.center() - window.to_pos2() / 2.0).abs().max_elem() < SLACK;
    let mut frames = Frames::new();
    frames.window(WINDOW);
    let overlay = Overlay::floating();
    centered_with_row(&mut frames, &overlay, 0.0);
    let (grown, _) = centered_with_row(&mut frames, &overlay, BODY.y);
    assert!(!centered(grown, WINDOW), "the row grew it downward: {grown:?}");
    frames.window(SMALL_WINDOW);
    let (resized, _) = centered_with_row(&mut frames, &overlay, BODY.y);
    assert!(centered(resized, SMALL_WINDOW), "the resized window centers it: {resized:?}");
    let (shrunk, _) = centered_with_row(&mut frames, &overlay, 0.0);
    assert!(!centered(shrunk, SMALL_WINDOW), "it keeps the top the resize gave it: {shrunk:?}");
    let anchored = overlay.clone().place(Place::anchored(Anchor::Rect(START), Side::Below, Align::Start));
    centered_with_row(&mut frames, &anchored, 0.0);
    let (released, _) = centered_with_row(&mut frames, &overlay, 0.0);
    assert!(centered(released, SMALL_WINDOW), "off its anchor it centers: {released:?}");
    let fixed = overlay.clone().placed_at(Pos2::new(100.0, 100.0));
    centered_with_row(&mut frames, &fixed, BODY.y);
    let (unplaced, _) = centered_with_row(&mut frames, &overlay, BODY.y);
    assert!(centered(unplaced, SMALL_WINDOW), "after fixed placement it centers: {unplaced:?}");
    frames.idle(2, |_: &mut Ui| {});
    let (reopened, _) = centered_with_row(&mut frames, &overlay, BODY.y);
    assert!(centered(reopened, SMALL_WINDOW), "it opens centered again: {reopened:?}");
}

/// A resizable float placed by its top share within bounds, with a default size taller than the bounds, takes at most
/// the room below its top: its top stays at the share and it ends inside the bounds. Guards against a default size
/// held only to the screen, which the keep rule then pushed up past the share.
#[trial]
fn a_resizable_float_placed_by_its_top_share_holds_its_default_size_to_the_room_below_its_top() {
    let top = BOUNDS.top() + BOUNDS.height() * 0.2;
    let (shown, log, seen) = (Cell::new(Rect::NOTHING), RefCell::new(Vec::new()), RefCell::new(Seen::default()));
    let mut show = |ui: &mut Ui| {
        let overlay = Overlay::floating()
            .place(Place::Float(FloatPlace::top_centered(0.2)))
            .bounds(BOUNDS)
            .fit(OverlayFit::Resizable)
            .size(Vec2::new(BODY.x, BOUNDS.height() * 2.0));
        let props = ContainerProps::new().mount(Mount::Layer(overlay)).sizing(Sizing::Content).scroll(Scroll::vertical());
        let out = Pane { common: Common::new(), props, log: &log }.id_salt("top-share-sized").show(ui, |ui, _| {
            Probe::new(&seen).size(BODY).show(ui);
        });
        shown.set(out.output.rect);
    };
    let mut frames = Frames::new();
    frames.idle(4, &mut show);
    let rect = shown.get();
    assert!(rect.is_positive(), "the layer shows: {rect:?}");
    assert!((rect.top() - top).abs() < SLACK, "the top is 20% of the bounds' height down, at {top}: {rect:?}");
    assert!(rect.bottom() <= BOUNDS.bottom() + SLACK, "the layer stays inside {BOUNDS:?}: {rect:?}");
}

/// A resizable float's default size under a minimum above its maximum opens at the minimum, the size a resize of it
/// keeps to.
#[trial]
fn a_resizable_float_default_size_takes_a_minimum_above_its_maximum() {
    let least = Vec2::new(BODY.x * 3.0, BODY.y * 2.0);
    let (shown, log, seen) = (Cell::new(Rect::NOTHING), RefCell::new(Vec::new()), RefCell::new(Seen::default()));
    let mut show = |ui: &mut Ui| {
        let overlay = Overlay::floating()
            .fit(OverlayFit::Resizable)
            .size(Vec2::new(BODY.x * 2.0, BODY.y * 2.0))
            .size_limits(SizeLimits::new(least, Vec2::new(BODY.x * 2.0, SizeLimits::BOUND)));
        let props = ContainerProps::new().mount(Mount::Layer(overlay)).sizing(Sizing::Content);
        let out = Pane { common: Common::new(), props, log: &log }.id_salt("conflicting-limits").show(ui, |ui, _| {
            Probe::new(&seen).size(BODY).show(ui);
        });
        shown.set(out.output.rect);
    };
    let mut frames = Frames::new();
    frames.window(Vec2::new(1200.0, 900.0));
    frames.idle(4, &mut show);
    let rect = shown.get();
    assert!((rect.width() - least.x).abs() < SLACK, "the minimum wins over the smaller maximum: {rect:?} vs {least:?}");
}

/// A layer anchored `Parent` hangs from the placed panel of the layer whose body opened it, not from its own cursor.
#[trial]
fn a_layer_anchored_parent_hangs_on_the_parent_panel() {
    let (parent_rect, child_rect) = (Cell::new(Rect::NOTHING), Cell::new(Rect::NOTHING));
    let (log, seen, kid) = (RefCell::new(Vec::new()), RefCell::new(Seen::default()), RefCell::new(Seen::default()));
    let mut show = |ui: &mut Ui| {
        let props = ContainerProps::new().mount(Mount::Layer(Overlay::floating().placed(START))).sizing(Sizing::Content);
        let out = Pane { common: Common::new(), props, log: &log }.id_salt("parent").show(ui, |ui, _| {
            Probe::new(&seen).size(BODY).show(ui);
            let overlay = Overlay::popover().place(Place::anchored(Anchor::Parent, Side::Below, Align::Start));
            let props = ContainerProps::new().mount(Mount::Layer(overlay)).sizing(Sizing::Content);
            let inner = Pane { common: Common::new(), props, log: &log }.id_salt("child").show(ui, |ui, _| {
                Probe::new(&kid).size(Vec2::new(60.0, 20.0)).show(ui);
            });
            child_rect.set(inner.output.rect);
        });
        parent_rect.set(out.output.rect);
    };
    let mut frames = Frames::new();
    frames.idle(6, &mut show);
    let (parent, child) = (parent_rect.get(), child_rect.get());
    assert!(parent.is_positive() && child.is_positive(), "both layers show: {parent:?} {child:?}");
    assert!((child.left() - parent.left()).abs() < SLACK, "the child lines up with the parent panel's start: {parent:?} {child:?}");
    assert!((child.top() - parent.bottom()).abs() < SLACK, "the child hangs below the parent panel: {parent:?} {child:?}");
}

/// Under a right-to-left interface, a row inside a container whose axis keeps its left-to-right order (`ltr_axis`)
/// flows from the left, and a popover that container opens flows from the right: its first member is right of its
/// second.
#[trial]
fn a_layer_opened_inside_an_ltr_axis_flows_in_the_interface_direction() {
    let anchor = Rect::from_min_size(Pos2::new(200.0, 120.0), Vec2::new(40.0, 20.0));
    let log = RefCell::new(Vec::new());
    let seen = [(); 4].map(|()| RefCell::new(Seen::default()));
    let mut show = |ui: &mut Ui| {
        with_env(
            ui,
            |o| o.direction = Some(Direction::Rtl),
            |ui| {
                let axis = ContainerProps::new().layout(BodyLayout::row()).sizing(Sizing::Content);
                Pane { common: Common::new(), props: axis, log: &log }.ltr_axis().id_salt("axis").show(ui, |ui, _| {
                    Probe::new(&seen[0]).id_salt("axis first").show(ui);
                    Probe::new(&seen[1]).id_salt("axis second").show(ui);
                    let overlay = Overlay::popover().place(Place::anchored(Anchor::Rect(anchor), Side::Below, Align::Start));
                    let props = ContainerProps::new().mount(Mount::Layer(overlay)).layout(BodyLayout::row()).sizing(Sizing::Content);
                    Pane { common: Common::new(), props, log: &log }.id_salt("popover").show(ui, |ui, _| {
                        Probe::new(&seen[2]).id_salt("layer first").show(ui);
                        Probe::new(&seen[3]).id_salt("layer second").show(ui);
                    });
                });
            },
        );
    };
    let mut frames = Frames::new();
    frames.idle(4, &mut show);
    let [axis_first, axis_second, first, second] = seen.each_ref().map(|seen| seen.borrow().rect);
    assert!(axis_first.is_positive() && first.is_positive(), "the axis and the popover show: {axis_first:?} {first:?}");
    assert!(axis_first.center().x < axis_second.center().x, "the axis keeps its order: {axis_first:?} {axis_second:?}");
    assert!(first.center().x > second.center().x, "the popover flows from the right: {first:?} {second:?}");
}

/// Under a right-to-left interface, a start-aligned popover lines its right edge up with its anchor's right edge, and
/// one opened from inside a container whose axis keeps its left-to-right order (`ltr_axis`) is placed the same way.
#[trial]
fn a_layer_opened_inside_an_ltr_axis_aligns_to_its_anchor_in_the_interface_direction() {
    let anchor = Rect::from_min_size(Pos2::new(200.0, 120.0), Vec2::new(40.0, 20.0));
    let placed = |inside: bool| {
        let log = RefCell::new(Vec::new());
        let rect = Cell::new(Rect::NOTHING);
        let seen = RefCell::new(Seen::default());
        let popover = |ui: &mut Ui| {
            let overlay = Overlay::popover().place(Place::anchored(Anchor::Rect(anchor), Side::Below, Align::Start));
            let props = ContainerProps::new().mount(Mount::Layer(overlay)).layout(BodyLayout::row()).sizing(Sizing::Content);
            let out = Pane { common: Common::new(), props, log: &log }.id_salt("popover").show(ui, |ui, _| {
                Probe::new(&seen).size(Vec2::new(120.0, 30.0)).show(ui);
            });
            rect.set(out.output.rect);
        };
        let mut show = |ui: &mut Ui| {
            with_env(
                ui,
                |o| o.direction = Some(Direction::Rtl),
                |ui| {
                    if inside {
                        let axis = ContainerProps::new().layout(BodyLayout::row()).sizing(Sizing::Content);
                        Pane { common: Common::new(), props: axis, log: &log }.ltr_axis().id_salt("axis").show(ui, |ui, _| popover(ui));
                    } else {
                        popover(ui);
                    }
                },
            );
        };
        let mut frames = Frames::new();
        frames.idle(4, &mut show);
        rect.get()
    };
    let (outside, inside) = (placed(false), placed(true));
    assert!(outside.is_positive() && inside.is_positive(), "both popovers show: {outside:?} {inside:?}");
    assert!((outside.right() - anchor.right()).abs() < SLACK, "the popover's right edge is the anchor's: {outside:?} {anchor:?}");
    assert!(near(inside, outside), "the popover opened inside the axis is placed as the one outside it: {inside:?} {outside:?}");
}

/// A float placed by its right-top corner has that corner at the position, its width reaching back from it; near the
/// start edge of its bounds, where the corner's place would put the layer outside them, it is kept inside.
#[trial]
fn a_float_places_its_corner_at_the_position() {
    let free = Pos2::new(500.0, 120.0);
    let near_edge = Pos2::new(BOUNDS.left() + 20.0, BOUNDS.top() + 20.0);
    for (name, at, bounds) in [("free", free, None), ("kept", near_edge, Some(BOUNDS))] {
        let (shown, log, seen) = (Cell::new(Rect::NOTHING), RefCell::new(Vec::new()), RefCell::new(Seen::default()));
        let mut show = |ui: &mut Ui| {
            let overlay = Overlay::floating().place(Place::Float(FloatPlace::corner_at(at, Align2::RIGHT_TOP)));
            let overlay = match bounds {
                Some(bounds) => overlay.bounds(bounds),
                None => overlay,
            };
            let props = ContainerProps::new().mount(Mount::Layer(overlay)).sizing(Sizing::Content);
            let out = Pane { common: Common::new(), props, log: &log }.id_salt(name).show(ui, |ui, _| {
                Probe::new(&seen).size(BODY).show(ui);
            });
            shown.set(out.output.rect);
        };
        let mut frames = Frames::new();
        frames.idle(4, &mut show);
        let rect = shown.get();
        assert!(rect.width() >= BODY.x - SLACK, "{name}: the layer shows its body: {rect:?}");
        match bounds {
            None => {
                assert!((rect.right_top() - at).abs().max_elem() < SLACK, "{name}: the right-top corner sits at {at:?}: {rect:?}");
                assert!((rect.left() - (at.x - rect.width())).abs() < SLACK, "{name}: the layer reaches back its width: {rect:?}");
            }
            Some(bounds) => {
                assert!(bounds.expand(SLACK).contains_rect(rect), "{name}: the layer lies inside {bounds:?}: {rect:?}");
                assert!((rect.left() - bounds.left()).abs() < SLACK, "{name}: the layer is kept at the start edge: {rect:?}");
                assert!((rect.top() - at.y).abs() < SLACK, "{name}: the corner's top stays at {at:?}: {rect:?}");
            }
        }
    }
}

/// An anchored layer that stays open takes the side its host asks for now: asked for End after Above, it hangs at the
/// anchor's end; asked for Above again, it sits above. Guards against a layer that kept the side an earlier pass took
/// while it stayed open, whatever side the host asked for since.
#[trial]
fn an_open_layer_takes_the_side_its_host_asks_for_now() {
    let anchor = Rect::from_min_size(Pos2::new(200.0, 300.0), Vec2::new(40.0, 20.0));
    let (shown, asked, log, seen) = (Cell::new(Rect::NOTHING), Cell::new(Side::Above), RefCell::new(Vec::new()), RefCell::new(Seen::default()));
    let mut show = |ui: &mut Ui| {
        let overlay = Overlay::popover().place(Place::anchored(Anchor::Rect(anchor), asked.get(), Align::Start));
        let props = ContainerProps::new().mount(Mount::Layer(overlay)).sizing(Sizing::Content);
        let out = Pane { common: Common::new(), props, log: &log }.id_salt("bar").show(ui, |ui, _| {
            Probe::new(&seen).size(Vec2::new(60.0, 20.0)).show(ui);
        });
        shown.set(out.output.rect);
    };
    let mut frames = Frames::new();
    frames.idle(4, &mut show);
    assert!(shown.get().bottom() <= anchor.top() + SLACK, "asked for Above, the layer sits above: {:?}", shown.get());
    asked.set(Side::End);
    frames.idle(4, &mut show);
    assert!(shown.get().left() >= anchor.right() - SLACK, "asked for End, the layer hangs at the anchor's end: {:?}", shown.get());
    asked.set(Side::Above);
    frames.idle(4, &mut show);
    assert!(shown.get().bottom() <= anchor.top() + SLACK, "asked for Above again, the layer sits above: {:?}", shown.get());
}

/// A memoized view holding a layer whose body is `width` points wide.
#[derive(MemoProps)]
struct HeldLayer {
    width: f32,
}

fn held_layer(held: &mut HeldLayer, ui: &mut Ui) {
    let log = RefCell::new(Vec::new());
    let props = ContainerProps::new().mount(Mount::Layer(Overlay::floating().modeless().placed_at(START.min))).sizing(Sizing::Content);
    let width = held.width;
    Pane { common: Common::new(), props, log: &log }.id_salt("held").show(ui, |ui, _| allocate(ui, Vec2::new(width, BODY.y)));
}

/// A layer that grows inside a memoized view senses its background over the rect it shows from the run that grows it,
/// so that run's record is what the view replays: the replay audit finds the replay the same as a run. egui's `Area`
/// started each pass at the size it kept from the last one, so the run that grew the layer kept its background at the
/// old size (a canvas task bar showing new members).
#[trial]
fn a_memoized_layer_that_grows_replays_as_it_runs() {
    let width = Cell::new(BODY.x);
    let mut frames = Frames::new();
    audit_replays(&frames.ctx, true);
    let mut show = |ui: &mut Ui| {
        MemoView::new("held layer", HeldLayer { width: width.get() }, held_layer).show(ui);
    };
    frames.idle(4, &mut show);
    width.set(2.0 * BODY.x);
    frames.idle(4, &mut show);
    let runs = last_frame_memo_runs(&frames.ctx);
    assert!(runs.iter().any(|(name, _, run)| name.contains("HeldLayer") && *run == MemoRun::Replayed), "the grown layer's view replays: {runs:?}");
}

#[derive(MemoProps)]
struct Underneath {}

fn underneath(_: &mut Underneath, ui: &mut Ui) {
    allocate(ui, Vec2::new(400.0, 400.0));
}

/// Dragging a floating layer far enough that its area moves completely off the initial press origin keeps a settled
/// memoized view on the background layer underneath replaying instead of treating the exposed origin as a background press.
#[trial]
fn dragging_a_floating_layer_past_its_press_origin_replays_a_settled_background_view() {
    let (caller, mut frames) = (Caller::new(), Frames::new());
    audit_replays(&frames.ctx, true);
    let overlay = Overlay::floating().modeless().movable(true);
    let mut floating = caller.show(&overlay);
    let mut show = |ui: &mut Ui| {
        MemoView::new("underneath", Underneath {}, underneath).show(ui);
        floating(ui);
    };
    frames.idle(4, &mut show);

    let from = header_of(START);
    frames.frame(vec![pointer::moved(from), pointer::press(from)], &mut show);
    for dy in [40.0, 120.0, 200.0] {
        let at = from + Vec2::new(0.0, dy);
        frames.frame(vec![pointer::moved(at)], &mut show);
        let runs = last_frame_memo_runs(&frames.ctx);
        assert!(
            !runs.iter().any(|(name, _, run)| name.contains("Underneath") && *run == MemoRun::Ran),
            "background MemoView must not wake when the floating layer moves past the press origin (dy={dy}): {runs:?}"
        );
        assert!(
            runs.iter().any(|(name, _, run)| name.contains("Underneath") && *run == MemoRun::Replayed),
            "background MemoView replays at dy={dy}: {runs:?}"
        );
    }
    assert!(caller.rect.get().min.y > from.y + 100.0, "the floating layer moved well past the initial press origin: {:?}", caller.rect.get());
    let end = from + Vec2::new(0.0, 200.0);
    frames.frame(vec![pointer::release(end)], &mut show);
    let runs = last_frame_memo_runs(&frames.ctx);
    assert!(
        !runs.iter().any(|(name, _, run)| name.contains("Underneath") && *run == MemoRun::Ran),
        "releasing the floating drag leaves the background MemoView replayed: {runs:?}"
    );
}

/// A `TopRow` in a placed layer (the fixed floating options bar) stands its children on a line as tall as its room:
/// they sit on its middle, and once settled a frame runs one pass, the line asking for no discard.
#[trial]
fn a_top_row_centres_its_children_on_its_room_and_settles_to_one_pass() {
    let log = RefCell::new(Vec::new());
    let seen = [(); 2].map(|()| RefCell::new(Seen::default()));
    let body = Cell::new(Rect::NOTHING);
    let rect = Rect::from_min_size(Pos2::new(40.0, 60.0), Vec2::new(300.0, 80.0));
    let mut show = |ui: &mut Ui| {
        let overlay = Overlay::floating().modeless().placed(rect).body_scroll(false);
        let props = ContainerProps::new().mount(Mount::Layer(overlay)).layout(BodyLayout::TopRow).sizing(Sizing::Content);
        Pane { common: Common::new(), props, log: &log }.id_salt("top row").show(ui, |ui, _| {
            body.set(ui.max_rect());
            Probe::new(&seen[0]).id_salt("first").size(Vec2::new(40.0, 20.0)).show(ui);
            Probe::new(&seen[1]).id_salt("second").size(Vec2::new(40.0, 20.0)).show(ui);
        });
    };
    let mut frames = Frames::new();
    frames.idle(6, &mut show);
    let [first, second] = seen.each_ref().map(|seen| seen.borrow().rect);
    let room = body.get();
    assert!(first.is_positive() && first.right() <= second.left() + SLACK, "the children sit side by side: {first:?} {second:?}");
    assert!((first.center().y - room.center().y).abs() < SLACK, "a child sits on the room's middle: {first:?} in {room:?}");
    assert_eq!(frames.frame(Vec::new(), &mut show), 1, "a settled top row asks for no discard pass");
}

/// A `TopRow` in a body that scrolls along y starts its children at the top of the view: the room it is given there is
/// the scroll extent, not a view, so centring on it would put them far below what shows.
#[trial]
fn a_top_row_that_scrolls_down_starts_its_children_at_the_top() {
    let log = RefCell::new(Vec::new());
    let seen = RefCell::new(Seen::default());
    let rect = Rect::from_min_size(Pos2::new(40.0, 60.0), Vec2::new(300.0, 80.0));
    let mut show = |ui: &mut Ui| {
        let overlay = Overlay::floating().modeless().placed(rect);
        let props = ContainerProps::new().mount(Mount::Layer(overlay)).layout(BodyLayout::TopRow).scroll(Scroll::vertical());
        Pane { common: Common::new(), props, log: &log }.id_salt("scrolling top row").show(ui, |ui, _| {
            Probe::new(&seen).id_salt("child").size(Vec2::new(40.0, 20.0)).show(ui);
        });
    };
    let mut frames = Frames::new();
    frames.idle(6, &mut show);
    let child = seen.borrow().rect;
    assert!(child.is_positive() && rect.contains_rect(child), "the child shows inside the layer: {child:?} in {rect:?}");
    assert!(child.top() < rect.center().y, "the child starts in the top half, not on a far middle: {child:?} in {rect:?}");
}
