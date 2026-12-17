//! A canvas under a modal dialog (15.5, 8.3): the view navigation passes, and so do the gestures the dialog names;
//! every other press stays blocked. The dialog's body keeps the canvas open the way a dialog does, through `BodyCx`.

use super::kit::{Leaf, Opened, PlainStyle, Seen};
use craft_behavior::{PointerButton, Sense};
use craft_keymap::Mods;
use craft_ui::contract::{
    Bind, CanvasGesture, Common, Component, Cx, MeasureCx, Overlay, OverlayUi, Overlays as _, Pointer as _, Props as _, Role, Sampler as _,
    Show as _, Trigger,
};
use craft_ui::runtime::commands::{self, CommandRef};
use craft_ui::runtime::env::{Label, RootEnv};
use craft_ui::runtime::focus::Initial;
use craft_ui::runtime::frame::{FrameInput, set_input};
use craft_ui::runtime::sampler;
use craft_ui::style::StyleCx;
use craft_ui::testing::focus::{is_focused, key_release};
use craft_ui::testing::input::key_press;
use craft_ui::testing::pointer::{middle, moved, wheel, zoom_wheel};
use craft_ui::testing::{Frames, trial};
use craft_ui::text::NumberField;
use egui::{Event, Id, Key, Modifiers, Pos2, Rect, Response, Ui, Vec2};
use std::cell::{Cell, RefCell};
use std::sync::Arc;

const OPENER: Rect = Rect { min: Pos2::new(600.0, 100.0), max: Pos2::new(680.0, 120.0) };
const CANVAS: Rect = Rect { min: Pos2::new(20.0, 20.0), max: Pos2::new(320.0, 260.0) };
/// A holder's rect inside the canvas, and the command it holds.
const HELD: Rect = Rect { min: Pos2::new(40.0, 40.0), max: Pos2::new(60.0, 60.0) };
const HELD_COMMAND: &str = "test.held";

/// What the dialog's body asks of the canvas.
#[derive(Clone, Copy, PartialEq)]
enum Arm {
    Nothing,
    View,
    Gesture(CanvasGesture),
}

/// What reached the canvas.
#[derive(Default)]
struct Took {
    id: Option<Id>,
    /// The buttons of the presses it took.
    buttons: Vec<PointerButton>,
    dragged: bool,
    /// The passes that gave it a wheel share.
    wheels: u32,
    /// The passes whose wheel share zoomed.
    zooms: u32,
}

/// The canvas: a surface that takes presses of any button, their drags and the wheel. `outside` is a gesture it passes
/// as a control outside every modal body, as a picker armed in a panel does.
#[derive(Component)]
struct Surface<'a> {
    #[common]
    common: Common,
    took: &'a RefCell<Took>,
    outside: Option<CanvasGesture>,
    rect: Rect,
}

impl Component for Surface<'_> {
    const ROLE: Role = Role::GROUP;
    type Style = PlainStyle;
    type Output = Response;

    fn style(_: &StyleCx<'_>, _: SurfaceStyleKey) -> PlainStyle {
        PlainStyle::default()
    }

    fn measure(&mut self, _: &MeasureCx<'_, Self>) -> Vec2 {
        self.rect.size()
    }

    fn sense(&self) -> Sense {
        Sense::PRESS | Sense::WHEEL
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        if let Some(gesture) = self.outside {
            let id = cx.id;
            cx.pass_canvas_gesture(id, gesture);
        }
        let mut took = self.took.borrow_mut();
        took.id = Some(cx.id);
        let phase = cx.press().phase;
        if let Some(start) = phase.start()
            && !took.buttons.contains(&start.button)
        {
            took.buttons.push(start.button);
        }
        took.dragged |= phase.is_drag();
        if let Some(wheel) = cx.take_wheel() {
            took.wheels += 1;
            took.zooms += u32::from(wheel.zoom != 1.0);
        }
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}

/// A button that opens a modal dialog whose body arms the canvas, holds a focusable leaf.
#[derive(Component)]
#[component(overlay)]
struct Dialog<'a> {
    #[common]
    common: Common,
    scene: &'a Scene,
    canvas: Id,
}

impl Component for Dialog<'_> {
    const ROLE: Role = Role::BUTTON;
    type Style = PlainStyle;
    type Output = Response;

    fn style(_: &StyleCx<'_>, _: DialogStyleKey) -> PlainStyle {
        PlainStyle::default()
    }

    fn measure(&mut self, _: &MeasureCx<'_, Self>) -> Vec2 {
        Vec2::new(80.0, 20.0)
    }

    fn sense(&self) -> Sense {
        Sense::CLICK | Sense::FOCUS
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        let popup = cx.popup("popup");
        popup.trigger(Trigger::Manual, cx);
        if self.scene.open.get() {
            popup.open(cx);
        }
    }

    fn overlay(&mut self, ui: &mut OverlayUi<'_>, cx: &mut Cx<'_, Self>) {
        let popup = cx.popup("popup");
        let scene = self.scene;
        let canvas = self.canvas;
        // Focus starts on the armer: it is no field and no default button, where a dialog starts with nothing focused.
        let mut overlay = Overlay::modal();
        overlay.focus = overlay.focus.initial(Initial::First);
        let shown = ui.show(popup, overlay, |ui, body| {
            match scene.arm.get() {
                Arm::Nothing => {}
                Arm::View => body.keep_view_open(canvas),
                Arm::Gesture(gesture) => body.pass_canvas_gesture(canvas, gesture),
            }
            if let Some(value) = scene.field.borrow_mut().as_mut() {
                NumberField::new("Amount", Bind::bound(value)).show(ui);
            }
            let leaf = Leaf::new(&scene.leaf, Vec2::new(80.0, 30.0)).id_salt("armer").show(ui);
            scene.armer_id.set(leaf.id);
            if let Some(arm) = scene.child.get() {
                ChildDialog { common: Common::new(), scene, canvas, arm }.id_salt("child").show(ui);
            }
        });
        if shown.is_some() {
            self.scene.dialog.shown.set(true);
        }
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}

/// A button inside the dialog that opens a second modal dialog over it, as a color row opens a Color Picker; the
/// child's body asks `arm` of the canvas.
#[derive(Component)]
#[component(overlay)]
struct ChildDialog<'a> {
    #[common]
    common: Common,
    scene: &'a Scene,
    canvas: Id,
    arm: Arm,
}

impl Component for ChildDialog<'_> {
    const ROLE: Role = Role::BUTTON;
    type Style = PlainStyle;
    type Output = Response;

    fn style(_: &StyleCx<'_>, _: ChildDialogStyleKey) -> PlainStyle {
        PlainStyle::default()
    }

    fn measure(&mut self, _: &MeasureCx<'_, Self>) -> Vec2 {
        Vec2::new(80.0, 20.0)
    }

    fn sense(&self) -> Sense {
        Sense::CLICK | Sense::FOCUS
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        let popup = cx.popup("popup");
        popup.trigger(Trigger::Manual, cx);
        if self.scene.child_open.get() {
            popup.open(cx);
        }
    }

    fn overlay(&mut self, ui: &mut OverlayUi<'_>, cx: &mut Cx<'_, Self>) {
        let popup = cx.popup("popup");
        let (scene, canvas, arm) = (self.scene, self.canvas, self.arm);
        let shown = ui.show(popup, Overlay::modal(), |ui, body| {
            match arm {
                Arm::Nothing => {}
                Arm::View => body.keep_view_open(canvas),
                Arm::Gesture(gesture) => body.pass_canvas_gesture(canvas, gesture),
            }
            Leaf::new(&scene.child_leaf, Vec2::new(80.0, 30.0)).id_salt("child leaf").show(ui);
        });
        if shown.is_some() {
            scene.child_dialog.shown.set(true);
        }
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}

/// The scene: the canvas and the dialog's opener.
struct Scene {
    canvas: RefCell<Took>,
    /// Where the canvas lies.
    canvas_rect: Cell<Rect>,
    leaf: RefCell<Seen>,
    armer_id: Cell<Id>,
    open: Cell<bool>,
    arm: Cell<Arm>,
    /// The gesture the canvas passes as a control, outside the dialog's body.
    outside: Cell<Option<CanvasGesture>>,
    /// The gesture the canvas's host passes for its running tool.
    tool: Cell<Option<CanvasGesture>>,
    /// The value of a number field the dialog shows first, so it takes the dialog's first focus.
    field: RefCell<Option<Option<f64>>>,
    dialog: Opened,
    /// What a second modal dialog, opened from inside the first, asks of the canvas; `None` shows no opener for it.
    child: Cell<Option<Arm>>,
    child_open: Cell<bool>,
    child_leaf: RefCell<Seen>,
    child_dialog: Opened,
}

impl Scene {
    fn new(arm: Arm) -> Self {
        Scene {
            canvas: RefCell::default(),
            canvas_rect: Cell::new(CANVAS),
            leaf: RefCell::default(),
            armer_id: Cell::new(Id::NULL),
            open: Cell::new(false),
            arm: Cell::new(arm),
            outside: Cell::new(None),
            tool: Cell::new(None),
            field: RefCell::new(None),
            dialog: Opened::default(),
            child: Cell::new(None),
            child_open: Cell::new(false),
            child_leaf: RefCell::default(),
            child_dialog: Opened::default(),
        }
    }

    fn show(&self, ui: &mut Ui) {
        self.dialog.shown.set(false);
        self.child_dialog.shown.set(false);
        let canvas = self.canvas.borrow().id.unwrap_or(Id::NULL);
        let shown = Surface { common: Common::new(), took: &self.canvas, outside: self.outside.get(), rect: self.canvas_rect.get() }
            .id_salt("canvas")
            .show_at(ui, self.canvas_rect.get());
        // A holder on the canvas's layer, inside the canvas, as a tool slot drawn on the canvas holds its command.
        commands::holds(ui.ctx(), shown.layer_id, HELD, &Arc::from([CommandRef::new(HELD_COMMAND)]), Label::from("Slot"));
        // The host's entry for its running tool, as `ToolHost::run` calls it each pass.
        if let Some(gesture) = self.tool.get() {
            sampler::pass_tool_gesture(ui.ctx(), shown.id, gesture);
        }
        Dialog { common: Common::new(), scene: self, canvas }.id_salt("dialog").show_at(ui, OPENER);
    }

    /// A frame with `events`; the scene's flags are read as they stand.
    fn frame(&self, frames: &mut Frames, events: Vec<Event>) {
        frames.frame(events, &mut |ui: &mut Ui| self.show(ui));
    }

    fn settle(&self, frames: &mut Frames, count: usize) {
        frames.idle(count, &mut |ui: &mut Ui| self.show(ui));
    }

    /// Opens the dialog and settles it.
    fn open_dialog(&self, frames: &mut Frames) {
        self.settle(frames, 3);
        self.open.set(true);
        self.frame(frames, vec![]);
        self.open.set(false);
        self.settle(frames, 30);
        assert!(self.dialog.shown.get(), "the dialog shows");
    }

    /// Opens the second dialog from inside the open one and settles it.
    fn open_child(&self, frames: &mut Frames) {
        self.child_open.set(true);
        self.frame(frames, vec![]);
        self.child_open.set(false);
        self.settle(frames, 30);
        assert!(self.dialog.shown.get() && self.child_dialog.shown.get(), "both dialogs show");
    }

    /// The filled rects painted over the canvas at `at` in a frame: the scrims of the dialogs' covers there. The canvas
    /// paints nothing of its own and the dialogs stand clear of `at`, so the count is the scrims, whatever color the
    /// test theme gives them.
    fn scrims_at(&self, frames: &mut Frames, at: Pos2) -> usize {
        let shapes = frames.frame_shapes(|ui: &mut Ui| self.show(ui));
        shapes.iter().filter(|shape| matches!(shape, egui::Shape::Rect(rect) if rect.rect.contains(at))).count()
    }

    fn forget_canvas(&self) {
        let id = self.canvas.borrow().id;
        *self.canvas.borrow_mut() = Took { id, ..Took::default() };
    }

    fn took(&self, button: PointerButton) -> bool {
        self.canvas.borrow().buttons.contains(&button)
    }

    fn dragged_canvas(&self) -> bool {
        self.canvas.borrow().dragged
    }

    /// A press of `button` at `at` with `modifiers` held, a move by `by` and the release.
    fn drag_with(&self, frames: &mut Frames, button: egui::PointerButton, modifiers: Modifiers, at: Pos2, by: Vec2) {
        let event = |pos, pressed| Event::PointerButton { pos, button, pressed, modifiers };
        self.frame(frames, vec![moved(at)]);
        self.frame(frames, vec![event(at, true)]);
        self.frame(frames, vec![moved(at + by / 2.0)]);
        self.frame(frames, vec![moved(at + by)]);
        self.frame(frames, vec![event(at + by, false)]);
        self.settle(frames, 2);
    }

    /// A primary press at `at`, a move by `by` and the release.
    fn drag(&self, frames: &mut Frames, at: Pos2, by: Vec2) {
        self.drag_with(frames, egui::PointerButton::Primary, Modifiers::NONE, at, by);
    }

    /// The dialog is open and keeps key focus.
    fn assert_dialog_holds(&self, frames: &Frames) {
        assert!(self.dialog.shown.get(), "input on the canvas does not close the dialog");
        assert!(is_focused(&frames.ctx, self.armer_id.get()), "the dialog keeps key focus");
    }
}

/// With a gesture named, its press and drag on the canvas under the dialog reach it, the dialog keeps key focus and
/// Escape closes it; once it is closed the registration lapses, so a dialog that names nothing blocks the canvas again.
#[trial]
fn a_named_gesture_passes_its_press_and_drag_to_the_canvas_and_lapses_with_the_dialog() {
    let mut frames = Frames::new();
    let scene = Scene::new(Arm::Gesture(CanvasGesture::PRIMARY));
    scene.open_dialog(&mut frames);
    scene.drag(&mut frames, CANVAS.center(), Vec2::new(40.0, 10.0));
    assert!(scene.took(PointerButton::Primary), "the press reached the canvas");
    assert!(scene.dragged_canvas(), "the drag stayed the canvas's");
    scene.assert_dialog_holds(&frames);
    scene.frame(&mut frames, vec![key_press(Key::Escape, Modifiers::NONE)]);
    scene.settle(&mut frames, 30);
    assert!(!scene.dialog.shown.get(), "Escape closes the dialog");
    // A dialog that opens later and does not arm gets no press through.
    scene.arm.set(Arm::Nothing);
    scene.open_dialog(&mut frames);
    scene.forget_canvas();
    scene.drag(&mut frames, CANVAS.center(), Vec2::new(40.0, 10.0));
    assert!(!scene.took(PointerButton::Primary), "the old registration has lapsed");
}

/// A dialog that keeps the view open passes the wheel (scroll and zoom) and the middle-button pan to the canvas under
/// it, and blocks the primary press, which starts no gesture it named.
#[trial]
fn a_kept_view_passes_the_wheel_and_the_middle_pan_and_blocks_the_primary_press() {
    let mut frames = Frames::new();
    let scene = Scene::new(Arm::View);
    scene.open_dialog(&mut frames);
    scene.frame(&mut frames, vec![moved(CANVAS.center())]);
    scene.frame(&mut frames, vec![wheel(-40.0)]);
    scene.frame(&mut frames, vec![zoom_wheel(-40.0)]);
    scene.settle(&mut frames, 2);
    assert!(scene.canvas.borrow().wheels > scene.canvas.borrow().zooms, "the scroll reached the canvas");
    assert!(scene.canvas.borrow().zooms > 0, "the zoom reached the canvas");
    scene.drag_with(&mut frames, egui::PointerButton::Middle, Modifiers::NONE, CANVAS.center(), Vec2::new(40.0, 10.0));
    assert!(scene.took(PointerButton::Middle) && scene.dragged_canvas(), "the middle-button pan reached the canvas");
    scene.forget_canvas();
    scene.drag(&mut frames, CANVAS.center(), Vec2::new(40.0, 10.0));
    assert!(!scene.took(PointerButton::Primary), "the primary press stayed blocked");
    scene.assert_dialog_holds(&frames);
    // With nothing kept open the dialog blocks the view navigation as well.
    scene.arm.set(Arm::Nothing);
    scene.settle(&mut frames, 3);
    scene.forget_canvas();
    scene.frame(&mut frames, vec![wheel(-40.0)]);
    scene.frame(&mut frames, vec![middle(CANVAS.center(), true)]);
    scene.frame(&mut frames, vec![middle(CANVAS.center(), false)]);
    scene.settle(&mut frames, 2);
    assert!(scene.canvas.borrow().wheels == 0 && !scene.took(PointerButton::Middle), "the canvas is blocked");
}

/// Releasing Space while a system dialog takes input ends the canvas's temporary pan, even if its own dialog stays open.
#[trial]
fn releasing_space_behind_a_system_dialog_ends_the_canvas_pan_hold() {
    let mut frames = Frames::new();
    let scene = Scene::new(Arm::View);
    scene.open_dialog(&mut frames);
    let at = CANVAS.center();
    let by = Vec2::new(40.0, 10.0);

    scene.frame(&mut frames, vec![moved(at)]);
    scene.frame(&mut frames, vec![key_press(Key::Space, Modifiers::NONE)]);
    scene.drag(&mut frames, at, by);
    assert!(scene.took(PointerButton::Primary), "Space gives the canvas the primary press");
    scene.forget_canvas();

    set_input(&frames.ctx, FrameInput::new(RootEnv::default()).external_modal(true));
    frames.frame_without_input(vec![key_release(Key::Space, Modifiers::NONE)], |ui| scene.show(ui));
    scene.drag(&mut frames, at, by);
    scene.assert_dialog_holds(&frames);
    assert!(!scene.took(PointerButton::Primary), "a bare primary press stays blocked when the system dialog closes");

    set_input(&frames.ctx, FrameInput::new(RootEnv::default()).external_modal(true));
    frames.frame_without_input(vec![], |ui| scene.show(ui));
    scene.frame(&mut frames, vec![key_press(Key::Space, Modifiers::NONE)]);
    scene.drag(&mut frames, at, by);
    assert!(scene.took(PointerButton::Primary), "a fresh Space press works without moving the pointer");
    scene.frame(&mut frames, vec![key_release(Key::Space, Modifiers::NONE)]);
    scene.forget_canvas();

    set_input(&frames.ctx, FrameInput::new(RootEnv::default()).external_modal(true));
    frames.frame_without_input(vec![moved(OPENER.center())], |ui| scene.show(ui));
    scene.frame(&mut frames, vec![key_press(Key::Space, Modifiers::NONE)]);
    scene.drag(&mut frames, at, by);
    assert!(!scene.took(PointerButton::Primary), "Space pressed after the pointer left the canvas stays out of the canvas");
}

/// A modal opened from a dialog that keeps the canvas, and keeping the same canvas (a Color Picker opened from a color
/// row), leaves the canvas clear of both covers: no scrim dims it, and the wheel and the middle pan reach it. Once the
/// child keeps nothing, the canvas is dimmed and blocked again.
#[trial]
fn a_modal_over_a_dialog_that_keeps_the_same_canvas_leaves_it_clear_of_both_covers() {
    let mut frames = Frames::new();
    let scene = Scene::new(Arm::View);
    scene.child.set(Some(Arm::View));
    scene.open_dialog(&mut frames);
    scene.open_child(&mut frames);
    let spot = CANVAS.min + Vec2::new(30.0, 30.0);
    assert_eq!(scene.scrims_at(&mut frames, spot), 0, "neither dialog's scrim dims the canvas");
    scene.frame(&mut frames, vec![moved(spot)]);
    scene.frame(&mut frames, vec![wheel(-40.0)]);
    scene.settle(&mut frames, 2);
    assert!(scene.canvas.borrow().wheels > 0, "the wheel reached the canvas under both dialogs");
    scene.drag_with(&mut frames, egui::PointerButton::Middle, Modifiers::NONE, spot, Vec2::new(40.0, 10.0));
    assert!(scene.took(PointerButton::Middle) && scene.dragged_canvas(), "the middle-button pan reached the canvas");
    assert!(scene.dialog.shown.get() && scene.child_dialog.shown.get(), "both dialogs stay open");
    let held = CommandRef::new(HELD_COMMAND);
    assert!(commands::shown(&frames.ctx, &held).is_some(), "a holder inside the clear canvas is shown");
    // A child that keeps nothing (an alert) dims and blocks the canvas, though the dialog under it keeps it.
    scene.child.set(Some(Arm::Nothing));
    scene.settle(&mut frames, 3);
    scene.forget_canvas();
    assert!(scene.scrims_at(&mut frames, spot) > 0, "a scrim dims the canvas");
    assert!(commands::shown(&frames.ctx, &held).is_none(), "the dialog's cover hides the holder again");
    scene.frame(&mut frames, vec![moved(spot)]);
    scene.frame(&mut frames, vec![wheel(-40.0)]);
    scene.settle(&mut frames, 2);
    assert_eq!(scene.canvas.borrow().wheels, 0, "the wheel stays blocked");
}

/// A field the user focused in the dialog takes the wheel wherever the pointer is in the dialog, but over the canvas the
/// dialog keeps open the wheel goes by position: the canvas scrolls and the field keeps its value.
#[trial]
fn the_wheel_over_a_kept_canvas_scrolls_it_while_a_field_in_the_dialog_has_focus() {
    let mut frames = Frames::new();
    let scene = Scene::new(Arm::View);
    *scene.field.borrow_mut() = Some(Some(5.0));
    scene.open_dialog(&mut frames);
    // Tab away and back, so the field holds focus the user gave it, not the focus it got when the dialog opened.
    scene.frame(&mut frames, vec![key_press(Key::Tab, Modifiers::NONE)]);
    scene.settle(&mut frames, 2);
    scene.frame(&mut frames, vec![key_press(Key::Tab, Modifiers::SHIFT)]);
    scene.settle(&mut frames, 2);
    let in_dialog = frames.ctx.read_response(scene.armer_id.get()).expect("the armer shows").rect.center();
    scene.frame(&mut frames, vec![moved(in_dialog)]);
    scene.frame(&mut frames, vec![wheel(-40.0)]);
    scene.settle(&mut frames, 2);
    let stepped = *scene.field.borrow();
    assert_ne!(stepped, Some(Some(5.0)), "the focused field takes the wheel away from it");
    frames.advance(2.0);
    scene.settle(&mut frames, 2);
    scene.frame(&mut frames, vec![moved(CANVAS.center())]);
    scene.frame(&mut frames, vec![wheel(-40.0)]);
    scene.settle(&mut frames, 2);
    assert!(scene.canvas.borrow().wheels > 0, "the wheel over the canvas scrolls it");
    assert_eq!(*scene.field.borrow(), stepped, "and leaves the field");
}

/// A gesture that needs a modifier passes only with it held at the press: Curves' ⌘-click reaches the canvas, a plain
/// press does not.
#[trial]
fn a_gesture_with_a_modifier_passes_only_with_the_modifier_held() {
    let mut frames = Frames::new();
    let scene = Scene::new(Arm::Gesture(CanvasGesture::PRIMARY.with(Mods::CMD)));
    scene.open_dialog(&mut frames);
    scene.drag(&mut frames, CANVAS.center(), Vec2::new(40.0, 10.0));
    assert!(!scene.took(PointerButton::Primary), "a plain press stayed blocked");
    scene.drag_with(&mut frames, egui::PointerButton::Primary, Modifiers::SHIFT, CANVAS.center(), Vec2::new(40.0, 10.0));
    assert!(!scene.took(PointerButton::Primary), "a press with another modifier stayed blocked");
    scene.drag_with(&mut frames, egui::PointerButton::Primary, Modifiers::COMMAND, CANVAS.center(), Vec2::new(40.0, 10.0));
    assert!(scene.took(PointerButton::Primary) && scene.dragged_canvas(), "the ⌘-press and its drag reached the canvas");
    scene.assert_dialog_holds(&frames);
}

/// The gesture the canvas's host passes for its running tool joins the canvas a dialog keeps: the press and its drag
/// reach the canvas under the dialog, and once the dialog stops keeping the canvas the host's gesture lapses with it.
#[trial]
fn a_tool_gesture_the_host_passes_reaches_a_canvas_the_dialog_keeps_and_lapses_with_it() {
    let mut frames = Frames::new();
    let scene = Scene::new(Arm::View);
    scene.tool.set(Some(CanvasGesture::PRIMARY));
    scene.open_dialog(&mut frames);
    scene.drag(&mut frames, CANVAS.center(), Vec2::new(40.0, 10.0));
    assert!(scene.took(PointerButton::Primary) && scene.dragged_canvas(), "the press and its drag reached the canvas");
    scene.assert_dialog_holds(&frames);
    scene.arm.set(Arm::Nothing);
    scene.settle(&mut frames, 3);
    scene.forget_canvas();
    scene.drag(&mut frames, CANVAS.center(), Vec2::new(40.0, 10.0));
    assert!(!scene.took(PointerButton::Primary), "the host's gesture lapsed with the dialog's");
}

/// A dialog that keeps nothing (an alert) leaves the canvas blocked while the host goes on passing its tool's
/// gesture: no press and no wheel reach it.
#[trial]
fn a_tool_gesture_passes_nothing_under_a_dialog_that_keeps_no_canvas() {
    let mut frames = Frames::new();
    let scene = Scene::new(Arm::Nothing);
    scene.tool.set(Some(CanvasGesture::PRIMARY));
    scene.open_dialog(&mut frames);
    scene.forget_canvas();
    scene.drag(&mut frames, CANVAS.center(), Vec2::new(40.0, 10.0));
    scene.frame(&mut frames, vec![wheel(-40.0)]);
    scene.settle(&mut frames, 2);
    assert!(!scene.took(PointerButton::Primary), "the press stayed blocked");
    assert_eq!(scene.canvas.borrow().wheels, 0, "the wheel stayed blocked");
    scene.assert_dialog_holds(&frames);
}

/// A picker armed in a panel, outside every modal body, passes no press under a modal that opens while it stays armed.
#[trial]
fn a_picker_armed_outside_the_dialog_passes_no_press_under_it() {
    let mut frames = Frames::new();
    let scene = Scene::new(Arm::Nothing);
    scene.outside.set(Some(CanvasGesture::PRIMARY));
    scene.open_dialog(&mut frames);
    scene.forget_canvas();
    scene.drag(&mut frames, CANVAS.center(), Vec2::new(40.0, 10.0));
    assert!(!scene.took(PointerButton::Primary), "the panel's picker passed no press");
    scene.assert_dialog_holds(&frames);
}

/// A press on the canvas starts there with no dialog, and starts nothing from the first pass a modal dialog shows in:
/// egui's modal gate leaves the canvas with no press target before the dialog's cover takes the hits.
#[trial]
fn a_press_under_a_modal_starts_nothing_on_the_canvas() {
    let mut frames = Frames::new();
    let scene = Scene::new(Arm::Nothing);
    scene.settle(&mut frames, 3);
    scene.drag(&mut frames, CANVAS.center(), Vec2::new(40.0, 10.0));
    assert!(scene.took(PointerButton::Primary) && scene.dragged_canvas(), "with no dialog the press and drag start on the canvas");
    scene.forget_canvas();
    scene.open.set(true);
    while !scene.dialog.shown.get() {
        scene.frame(&mut frames, vec![]);
        scene.open.set(false);
    }
    let at = CANVAS.center();
    let press = |pos, pressed| Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
    scene.frame(&mut frames, vec![moved(at), press(at, true)]);
    scene.frame(&mut frames, vec![moved(at + Vec2::new(20.0, 5.0))]);
    scene.frame(&mut frames, vec![moved(at + Vec2::new(40.0, 10.0))]);
    scene.frame(&mut frames, vec![press(at + Vec2::new(40.0, 10.0), false)]);
    scene.settle(&mut frames, 2);
    assert!(!scene.took(PointerButton::Primary) && !scene.dragged_canvas(), "the press under the dialog started nothing");
    scene.drag(&mut frames, CANVAS.center(), Vec2::new(40.0, 10.0));
    assert!(!scene.took(PointerButton::Primary), "the press stays blocked while the dialog is open");
    assert!(scene.dialog.shown.get(), "the presses leave the dialog open");
}

/// A press on the canvas a modal dialog keeps open for its gesture is the canvas's (a colour sampled): it does not
/// nudge the dialog, which stays where it is. A press beside both the dialog and the canvas still nudges it.
#[trial]
fn a_press_the_kept_canvas_takes_does_not_nudge_the_dialog() {
    use craft_ui::testing::snapshot::layer_rects;
    let mut frames = Frames::new();
    frames.root(craft_ui::runtime::env::RootEnv::default().motion(craft_behavior::MotionMode::Full));
    let scene = Scene::new(Arm::Gesture(CanvasGesture::PRIMARY));
    scene.open_dialog(&mut frames);
    let rest = layer_rects(&frames.ctx);
    assert_eq!(rest.len(), 1, "the dialog's layer shows: {rest:?}");
    let press = |pos, pressed| Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
    // A press and release at `at`, then a few frames; whether the dialog's layer moved from its rest meanwhile.
    let moved_by_press = |frames: &mut Frames, at: Pos2| {
        let mut moved_away = false;
        for events in [vec![moved(at)], vec![press(at, true)], vec![press(at, false)], vec![], vec![], vec![]] {
            scene.frame(frames, events);
            moved_away |= layer_rects(&frames.ctx) != rest;
        }
        scene.settle(frames, 20);
        moved_away
    };

    assert!(!moved_by_press(&mut frames, CANVAS.center()), "a press the canvas takes does not nudge the dialog");
    assert!(scene.took(PointerButton::Primary), "the press reached the canvas");
    scene.assert_dialog_holds(&frames);

    let beside = Pos2::new(760.0, 560.0);
    assert!(!CANVAS.contains(beside) && !OPENER.contains(beside) && !rest[0].contains(beside), "the point lies beside dialog and canvas");
    assert!(moved_by_press(&mut frames, beside), "a press beside the dialog and the canvas nudges it");
    assert!(scene.dialog.shown.get(), "the press beside leaves the dialog open");
}

/// The first click on a dialog that keeps the canvas, over the canvas, reaches the dialog's control though no pass ran
/// between the one that first showed the dialog and the click: an app left idle after a dialog opened by shortcut.
#[trial]
fn the_first_click_on_a_dialog_over_its_kept_canvas_reaches_the_dialog() {
    let mut frames = Frames::new();
    let scene = Scene::new(Arm::View);
    // A canvas that fills the window, so the dialog stands over it.
    scene.canvas_rect.set(Rect::from_min_size(Pos2::ZERO, Vec2::splat(4000.0)));
    scene.settle(&mut frames, 3);
    scene.open.set(true);
    while !scene.dialog.shown.get() {
        scene.frame(&mut frames, vec![]);
        scene.open.set(false);
    }
    // The dialog's first pass measures its body; the next one is the first to keep the canvas, and the click follows it.
    scene.frame(&mut frames, vec![]);
    let at = frames.ctx.read_response(scene.armer_id.get()).expect("the armer shows").rect.center();
    assert!(scene.canvas_rect.get().contains(at), "the armer stands over the canvas");
    let press = |pressed| Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
    scene.frame(&mut frames, vec![press(true)]);
    scene.frame(&mut frames, vec![press(false)]);
    scene.settle(&mut frames, 2);
    assert!(scene.leaf.borrow().presses > 0, "the first press reached the dialog's control");
    assert!(!scene.took(PointerButton::Primary), "and not the canvas");
}
