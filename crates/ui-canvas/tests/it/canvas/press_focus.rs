//! A press on the canvas background focuses the canvas, also while a control in its body holds the framework's focus:
//! a tool's claimed chords then reach the tool. A press that dismisses an asking popover is not the tool's, nor a canvas
//! control's.

use craft_behavior::kurbo::{Rect as DocRect, Size};
use craft_behavior::{CancelReason, PointerButton};
use craft_keymap::{Chord, Key as ChordKey, Mods};
use craft_ui::buttons::Button;
use craft_ui::canvas::{
    Canvas, CanvasTool, CanvasWords, CropOverlay, StandInKey, ToolAction, ToolClaims, ToolContext, ToolHost, ToolKey, ToolPath, ToolPointer,
    tool_pass,
};
use craft_ui::contract::overlay::{Dismiss, Outside};
use craft_ui::contract::{Bind, Show as _, ShowContainer as _};
use craft_ui::popover::Popover;
use craft_ui::primitives::Draw;
use craft_ui::testing::{Fixture, ToolFixture, trial};
use egui::{Key, Modifiers, vec2};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// A tool that claims plain Enter and takes every key it is offered.
#[derive(Default)]
struct EnterClaimer {
    seen: Vec<ToolKey>,
}

impl CanvasTool for EnterClaimer {
    fn claims(&self) -> ToolClaims {
        static KEYS: std::sync::OnceLock<[Chord; 1]> = std::sync::OnceLock::new();
        ToolClaims::NONE.keys(KEYS.get_or_init(|| [Chord::new(Mods::NONE, ChordKey::Enter)]))
    }

    fn press(&mut self, _: &ToolPointer, _: &mut ToolContext<'_>) -> ToolAction {
        ToolAction::Ignored
    }

    fn drag(&mut self, _: &ToolPointer, _: &mut ToolContext<'_>) {}

    fn release(&mut self, _: &ToolPointer, _: &mut ToolContext<'_>) {}

    fn cancel(&mut self, _: CancelReason, _: &mut ToolContext<'_>) {}

    fn key(&mut self, key: &ToolKey, _: &mut ToolContext<'_>) -> bool {
        self.seen.push(key.clone());
        true
    }

    fn paint(&self, _: &Draw<'_>, _: &ToolContext<'_>) {}

    fn command_form(&self) -> ToolPath {
        ToolPath::Command("the claimer's form")
    }
}

/// A tool that counts the presses it is offered and claims each. With `leaves_alt` it does not take a press made with
/// Alt held, which the host then offers to the Alt stand-in.
#[derive(Default)]
struct PressCounter {
    presses: usize,
    leaves_alt: bool,
}

impl CanvasTool for PressCounter {
    fn takes(&self, button: PointerButton, mods: Mods) -> bool {
        button == PointerButton::Primary && !(self.leaves_alt && mods.alt)
    }

    fn press(&mut self, _: &ToolPointer, _: &mut ToolContext<'_>) -> ToolAction {
        self.presses += 1;
        ToolAction::Claimed
    }

    fn drag(&mut self, _: &ToolPointer, _: &mut ToolContext<'_>) {}

    fn release(&mut self, _: &ToolPointer, _: &mut ToolContext<'_>) {}

    fn cancel(&mut self, _: CancelReason, _: &mut ToolContext<'_>) {}

    fn paint(&self, _: &Draw<'_>, _: &ToolContext<'_>) {}

    fn command_form(&self) -> ToolPath {
        ToolPath::Command("the counter's form")
    }
}

/// Guards a press that closes a colour popover painting a dab: while a popover that asks its owner about outside
/// presses (`Outside::Ask`) is open, a press on the canvas reaches its owner, which closes it, and not the tool; with
/// the popover closed, the next press reaches the tool.
#[trial]
fn a_press_that_dismisses_an_asking_popover_is_not_a_tool_press() {
    let open = Rc::new(Cell::new(false));
    let shown = Rc::clone(&open);
    let mut canvas = ToolFixture::with_body("Document", PressCounter::default(), move |ui, _| {
        let opener = Button::new("Colour").show(ui);
        let mut is_open = shown.get();
        let out = Popover::new("Colour picker", Bind::bound(&mut is_open)).opened_by(&opener).dismiss(Dismiss::new().outside(Outside::Ask)).show(
            ui,
            |ui, _| {
                let _ = Button::new("Swatch").show(ui);
            },
        );
        shown.set(is_open && !out.pressed_outside);
    });
    canvas.fixture().settle();
    open.set(true);
    canvas.fixture().idle(4);
    let background = canvas.canvas().rect.max - vec2(20.0, 20.0);
    canvas.fixture().click_at(background).settle();
    assert!(!open.get(), "the owner closed the popover on the press");
    assert_eq!(canvas.tool().presses, 0, "the press that closed it is not the tool's");
    canvas.fixture().idle(10);
    canvas.fixture().click_at(background).settle();
    assert_eq!(canvas.tool().presses, 1, "with the popover closed, a press reaches the tool");
}

/// Guards a press that closes a colour popover dragging a canvas control's handle (a projection gizmo sliding): while a
/// popover that asks its owner about outside presses is open, a drag that starts on a handle of a control in the
/// canvas's body only closes it; with the popover closed, the next drag moves the handle.
#[trial]
fn a_press_that_dismisses_an_asking_popover_does_not_drag_a_canvas_control() {
    let open = Rc::new(Cell::new(false));
    let crop = Rc::new(RefCell::new(craft_behavior::geometry::CropBox::upright(DocRect::new(140.0, 160.0, 240.0, 240.0))));
    let (shown, cropped) = (Rc::clone(&open), Rc::clone(&crop));
    let mut canvas = ToolFixture::with_body("Document", PressCounter::default(), move |ui, body| {
        let opener = Button::new("Colour").show(ui);
        let mut is_open = shown.get();
        let out = Popover::new("Colour picker", Bind::bound(&mut is_open)).opened_by(&opener).dismiss(Dismiss::new().outside(Outside::Ask)).show(
            ui,
            |ui, _| {
                let _ = Button::new("Swatch").show(ui);
            },
        );
        shown.set(is_open && !out.pressed_outside);
        let _ = CropOverlay::new("Crop", Bind::bound(&mut *cropped.borrow_mut())).show_at(ui, body.rect);
    });
    canvas.fixture().settle();
    open.set(true);
    canvas.fixture().idle(4);
    let words = CanvasWords::default();
    let corner = canvas.fixture().by_label(words.crop_top_left.as_str()).expect("the crop shows its corners").rect.center();
    let start = crop.borrow().rect;

    canvas.drag_from(corner, vec2(20.0, 12.0));
    canvas.fixture().settle();
    assert!(!open.get(), "the owner closed the popover on the press");
    assert_eq!(crop.borrow().rect, start, "the press that closed it dragged no handle");
    assert_eq!(canvas.tool().presses, 0, "nor reached the tool");

    canvas.fixture().idle(10);
    canvas.drag_from(corner, vec2(20.0, 12.0));
    canvas.fixture().settle();
    assert_ne!(crop.borrow().rect, start, "with the popover closed, a drag moves the handle");
}

/// A stand-in that only changes the view (an Alt orbit), counting the presses it takes.
#[derive(Default)]
struct Orbit {
    presses: usize,
}

impl CanvasTool for Orbit {
    fn view_only(&self) -> bool {
        true
    }

    fn press(&mut self, _: &ToolPointer, _: &mut ToolContext<'_>) -> ToolAction {
        self.presses += 1;
        ToolAction::Claimed
    }

    fn drag(&mut self, _: &ToolPointer, _: &mut ToolContext<'_>) {}

    fn release(&mut self, _: &ToolPointer, _: &mut ToolContext<'_>) {}

    fn cancel(&mut self, _: CancelReason, _: &mut ToolContext<'_>) {}

    fn paint(&self, _: &Draw<'_>, _: &ToolContext<'_>) {}

    fn command_form(&self) -> ToolPath {
        ToolPath::Command("the orbit's form")
    }
}

/// q189, L-160a: a popover that closes on a press beside it (`Outside::Close`) and when the focus leaves it, as every
/// popover does by default, stays open over a press navigation takes (the canvas's Alt stand-in orbit), a click or a
/// drag over many passes, as every popup stayed open on an Alt press; a plain press on the canvas still closes it. The
/// press focuses the canvas, and the passes of the orbit after its press see that focus outside the popover. The
/// selected tool leaves Alt presses to the stand-in, as a tool does under the app's Alt navigation: the host offers a
/// press to the selected tool first, and one it takes is no navigation.
#[trial]
fn a_press_navigation_takes_leaves_a_closing_popover_open() {
    let open = Rc::new(Cell::new(false));
    let selected = PressCounter { leaves_alt: true, ..PressCounter::default() };
    let (orbit, main) = (Rc::new(RefCell::new(Orbit::default())), Rc::new(RefCell::new(selected)));
    let (shown, orbiting, selected) = (Rc::clone(&open), Rc::clone(&orbit), Rc::clone(&main));
    let mut fixture = Fixture::new(move |ui| {
        let opener = Button::new("Colour").show(ui);
        let mut is_open = shown.get();
        let dismiss = Dismiss::new().outside(Outside::Close).focus_left(true);
        Popover::new("Colour picker", Bind::bound(&mut is_open)).opened_by(&opener).dismiss(dismiss).show(
            ui,
            |ui, _| {
                let _ = Button::new("Swatch").show(ui);
            },
        );
        shown.set(is_open);
        Canvas::new("Document").document(Size::new(800.0, 600.0)).show(ui, |ui, body| {
            if let Some(pass) = tool_pass(&body.env) {
                let mut stand_in = orbiting.borrow_mut();
                let _ = ToolHost::new().stand_in(StandInKey::Alt, &mut *stand_in).run(ui, &pass, &mut *selected.borrow_mut());
            }
        });
    });
    fixture.settle();
    open.set(true);
    fixture.idle(4);
    let background = fixture.by_label("Document").expect("the canvas is shown").rect.max - vec2(20.0, 20.0);

    fixture.hold(Modifiers::ALT).click_at(background).settle();
    assert_eq!(orbit.borrow().presses, 1, "the orbit took the Alt press");
    assert!(open.get(), "the popover stays open over the orbit");

    fixture.drag_at(background, vec2(-60.0, -40.0)).settle();
    assert_eq!(orbit.borrow().presses, 2, "the orbit took the Alt drag");
    assert!(open.get(), "the popover stays open over every pass of the orbit's drag");

    fixture.hold(Modifiers::NONE).click_at(background).settle();
    assert_eq!(main.borrow().presses, 1, "the plain press is the selected tool's");
    assert!(!open.get(), "a plain press beside the popover closes it");
}

#[trial]
fn a_press_on_the_background_focuses_the_canvas_from_a_body_control() {
    let open = Rc::new(Cell::new(false));
    let shown = Rc::clone(&open);
    let mut canvas = ToolFixture::with_body("Document", EnterClaimer::default(), move |ui, _| {
        let opener = Button::new("Options").show(ui);
        let mut is_open = shown.get();
        Popover::new("Options panel", Bind::bound(&mut is_open)).opened_by(&opener).show(ui, |ui, _| {
            let _ = Button::new("Item").show(ui);
        });
        shown.set(is_open);
    });
    canvas.fixture().settle();
    open.set(true);
    canvas.fixture().idle(4);
    canvas.fixture().key(Key::Escape, Modifiers::NONE).settle();
    assert!(!open.get(), "Escape closed the layer");
    canvas.fixture().idle(10);
    let canvas_id = canvas.canvas_id();
    let opener = canvas.fixture().focused_stop();
    assert!(opener.is_some_and(|(id, _)| id != canvas_id), "the opener in the canvas body has the focus: {opener:?}");
    // The background: the canvas's far corner, away from the opener at its start.
    let background = canvas.canvas().rect.max - vec2(20.0, 20.0);
    canvas.fixture().click_at(background).settle();
    assert_eq!(canvas.fixture().focused_stop().map(|(id, _)| id), Some(canvas_id), "the press on the background focuses the canvas");
    canvas.fixture().key(Key::Enter, Modifiers::NONE).settle();
    assert!(matches!(canvas.tool().seen.as_slice(), [ToolKey::Kept(_)]), "the tool's claimed Enter arrives: {:?}", canvas.tool().seen);
}
