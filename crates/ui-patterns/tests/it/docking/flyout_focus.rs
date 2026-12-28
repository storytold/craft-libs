//! With `DockConfig::flyout_pointer_keeps_focus`, a collapsed column's flyout takes the key focus only when the keyboard
//! opens it: a pointer that opens it leaves the focus where its press put it, so a bare Tab after the click is not a
//! move inside the flyout. A flyout whose panel holds only text fields opens with the focus still on the icon, and the
//! next Tab goes into it.

use craft_behavior::dock::{Column, DockEdge, Group, Layout, Node, Workspace};
use craft_ui::buttons::Button;
use craft_ui::contract::{Bind, BodyCx, PlainData, Props as _, Show as _, Tracked};
use craft_ui::docking::{DockConfig, DockPanels, PanelSpec, PanelSpecs};
use craft_ui::patterns::dock::DockArea;
use craft_ui::runtime::focus::{FocusTarget, request};
use craft_ui::testing::pointer::{moved, press, release};
use craft_ui::testing::{Fixture, trial};
use craft_ui::text::TextField;
use craft_ui::value_drag::Slider;
use egui::{Key, Modifiers, Pos2, Rect, Ui, Vec2};
use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::rc::Rc;
use std::sync::Arc;

const PANEL: usize = 21;

#[derive(PlainData)]
struct Named;

impl PanelSpecs<usize> for Named {
    fn spec(&self, panel: &usize) -> PanelSpec {
        PanelSpec::new(format!("Panel {panel}"))
    }
}

/// The flyout's body: one button, a stop the flyout's focus can take.
struct Body;

impl DockPanels<usize> for Body {
    fn body(&mut self, _: &usize, ui: &mut Ui, _: &mut BodyCx<'_>) {
        Button::new("Inside").show(ui);
    }
}

/// A dock whose end column, collapsed to icons, holds one panel, settled with its flyout closed, its flyouts opted in to
/// `DockConfig::flyout_pointer_keeps_focus`; and the centre of the panel's icon.
fn dock() -> (Fixture, Pos2) {
    let mut iconic = Column::new(vec![Group::new(vec![PANEL], 0)]).with_width(240.0);
    iconic.iconic = true;
    let mut workspace = Arc::new(Workspace::new(Layout::new(Some(Node::dock(DockEdge::End, vec![iconic])), Vec::new())));
    let specs = Tracked::new(Named);
    let mut panels = Body;
    let mut fixture = Fixture::new(move |ui| {
        let config = DockConfig::default().flyout_pointer_keeps_focus(true);
        DockArea::new("Dock", Bind::bound(&mut workspace), &specs, &mut panels, config).show(ui);
    });
    fixture.room(Vec2::new(1200.0, 600.0)).settle();
    let icon = fixture.by_label(&format!("Panel {PANEL}")).expect("the iconic column's icon").rect.center();
    (fixture, icon)
}

/// The rect of the stop that holds the key focus.
fn focus_rect(fixture: &Fixture) -> Option<Rect> {
    let (owner, part) = fixture.focused_stop()?;
    match part {
        Some(part) => fixture.part_rect(owner, part),
        None => fixture.node_of(owner).map(|target| target.rect),
    }
}

/// Whether the key focus is on the icon at `icon`: a part stop of the column there, not a stop around it (a whole
/// column or area also holds the icon's centre).
fn on_icon(fixture: &Fixture, icon: Pos2) -> bool {
    let part = fixture.focused_stop().is_some_and(|(_, part)| part.is_some());
    part && focus_rect(fixture).is_some_and(|rect| rect.contains(icon))
}

/// A click on an icon opens its flyout and leaves the key focus on the icon the press focused; Enter on the focused
/// icon opens the flyout with the focus moved into it.
#[trial]
fn a_flyout_takes_the_key_focus_only_when_the_keyboard_opens_it() {
    let (mut fixture, icon) = dock();
    fixture.click_at(icon).settle();
    assert!(fixture.by_label("Inside").is_some(), "the click opens the flyout");
    let focus = focus_rect(&fixture);
    assert!(on_icon(&fixture, icon), "the click leaves the focus on the icon, not at {focus:?}");

    let (mut fixture, icon) = dock();
    for _ in 0..16 {
        if on_icon(&fixture, icon) {
            break;
        }
        fixture.key(Key::Tab, Modifiers::NONE).settle();
    }
    assert!(on_icon(&fixture, icon), "Tab reaches the icon");
    fixture.key(Key::Enter, Modifiers::NONE).settle();
    let inside = fixture.by_label("Inside").expect("Enter opens the flyout").rect;
    let focus = focus_rect(&fixture);
    assert!(
        focus.is_some_and(|rect| !rect.contains(icon)),
        "Enter moves the focus from the icon into the flyout around {inside:?}, not at {focus:?}"
    );
}

/// Collapsed panels, each a group of its own, whose icons follow each other in Tab order.
const PANELS: [usize; 3] = [PANEL, 22, 23];

/// What a test shares with a flyout's body.
#[derive(Default)]
struct Shared {
    /// The field's text.
    text: RefCell<String>,
    /// The stops the body asks to focus, in order, once it shows.
    asks: RefCell<VecDeque<FocusTarget>>,
    /// Whether the body shows a button before the field.
    button: Cell<bool>,
    /// Whether the body shows a slider before the field.
    slider: Cell<bool>,
    /// Whether the body leaves the field out.
    fieldless: Cell<bool>,
}

/// A flyout's body that holds only a text field over the shared text, until a test shows the button before it.
struct FieldBody(Rc<Shared>);

impl DockPanels<usize> for FieldBody {
    fn body(&mut self, _: &usize, ui: &mut Ui, _: &mut BodyCx<'_>) {
        let mut asks = self.0.asks.borrow_mut();
        // A run that only measures takes no request.
        while asks.front().is_some_and(|target| request(ui.ctx(), *target)) {
            asks.pop_front();
        }
        if self.0.button.get() {
            Button::new("Options").show(ui);
        }
        if self.0.slider.get() {
            Slider::new(Bind::given(5.0), 0.0..=10.0).label("Amount").show(ui);
        }
        if !self.0.fieldless.get() {
            TextField::new("Search", Bind::bound(&mut *self.0.text.borrow_mut())).show(ui);
        }
    }
}

/// A dock whose end column, collapsed to icons, holds `PANELS`, each only a text field: the fixture, the centres of the
/// icons in Tab order and what the bodies share.
fn field_dock(pointer_keeps_focus: bool) -> (Fixture, [Pos2; 3], Rc<Shared>) {
    let mut iconic = Column::new(PANELS.map(|panel| Group::new(vec![panel], 0)).to_vec()).with_width(240.0);
    iconic.iconic = true;
    let mut workspace = Arc::new(Workspace::new(Layout::new(Some(Node::dock(DockEdge::End, vec![iconic])), Vec::new())));
    let specs = Tracked::new(Named);
    let shared = Rc::new(Shared::default());
    let mut panels = FieldBody(Rc::clone(&shared));
    let mut fixture = Fixture::new(move |ui| {
        let config = DockConfig::default().flyout_pointer_keeps_focus(pointer_keeps_focus);
        DockArea::new("Dock", Bind::bound(&mut workspace), &specs, &mut panels, config).show(ui);
    });
    fixture.room(Vec2::new(1200.0, 600.0)).settle();
    let icons = PANELS.map(|panel| fixture.by_label(&format!("Panel {panel}")).expect("the panel's icon").rect.center());
    (fixture, icons, shared)
}

/// Moves the focus to the icon at `icon` with Tab.
fn tab_to(fixture: &mut Fixture, icon: Pos2) {
    for _ in 0..16 {
        if on_icon(fixture, icon) {
            break;
        }
        fixture.key(Key::Tab, Modifiers::NONE).settle();
    }
    assert!(on_icon(fixture, icon), "Tab reaches the icon");
}

/// Opens the flyout of the middle panel with Enter on its icon, which has the focus and keeps it.
fn open_by_enter(fixture: &mut Fixture, icon: Pos2) {
    fixture.key(Key::Enter, Modifiers::NONE).settle();
    assert!(fixture.by_label("Search").is_some(), "Enter opens the flyout");
    assert!(on_icon(fixture, icon), "no caret goes into the field as the flyout opens");
}

/// [`field_dock`] with the flyout of the middle panel opened by Enter on its icon, which keeps the focus.
fn opened_by_enter() -> (Fixture, [Pos2; 3], Rc<Shared>) {
    let (mut fixture, icons, shared) = field_dock(false);
    tab_to(&mut fixture, icons[1]);
    open_by_enter(&mut fixture, icons[1]);
    (fixture, icons, shared)
}

/// Tab after Enter opened a flyout of only a text field goes into the field, not to the next panel's icon.
#[trial]
fn tab_enters_a_flyout_that_holds_only_a_text_field() {
    let (mut fixture, icons, shared) = opened_by_enter();
    fixture.key(Key::Tab, Modifiers::NONE).idle(2);
    assert!(!on_icon(&fixture, icons[2]), "Tab does not go on to the next icon");
    fixture.type_text("x").idle(1);
    assert_eq!(*shared.text.borrow(), "x", "the field Tab reached takes the typed text");
}

/// A button the body shows before the field once the flyout is open is where Tab enters the flyout.
#[trial]
fn tab_enters_at_a_button_the_body_puts_before_its_field() {
    let (mut fixture, icons, shared) = opened_by_enter();
    shared.button.set(true);
    fixture.settle();
    let button = fixture.by_label("Options").expect("the body shows the button").rect;
    assert!(on_icon(&fixture, icons[1]), "the focus stays on the icon");
    fixture.key(Key::Tab, Modifiers::NONE).idle(2);
    let focus = focus_rect(&fixture);
    assert!(focus.is_some_and(|rect| button.contains(rect.center())), "Tab goes to the button at {button:?}, not to {focus:?}");
}

/// With the field gone again before the next Tab, Tab goes on to the next icon, not to the flyout's header.
#[trial]
fn tab_goes_on_from_the_icon_once_the_field_is_gone() {
    let (mut fixture, icons, shared) = opened_by_enter();
    shared.fieldless.set(true);
    fixture.settle();
    assert!(fixture.by_label("Search").is_none(), "the body shows no field");
    fixture.key(Key::Tab, Modifiers::NONE).idle(2);
    assert!(on_icon(&fixture, icons[2]), "Tab goes on to the next icon, not to {:?}", focus_rect(&fixture));
}

/// Once the focus has left the icon, Tab from it goes on to the next icon as in any open flyout.
#[trial]
fn tab_goes_on_from_an_icon_the_focus_came_back_to() {
    let (mut fixture, icons, shared) = opened_by_enter();
    fixture.key(Key::Tab, Modifiers::SHIFT).idle(2);
    assert!(on_icon(&fixture, icons[0]), "Shift+Tab goes back to the icon before");
    fixture.key(Key::Tab, Modifiers::NONE).idle(2);
    assert!(on_icon(&fixture, icons[1]), "Tab comes back to the flyout's icon");
    fixture.key(Key::Tab, Modifiers::NONE).idle(2);
    assert!(on_icon(&fixture, icons[2]), "and goes on to the next one");
    assert_eq!(*shared.text.borrow(), "", "nothing goes into the field");
}

/// The same holds where the flyout's body moves the focus to another icon and back as the flyout opens.
#[trial]
fn tab_goes_on_from_an_icon_the_body_gave_the_focus_back_to() {
    let (mut fixture, icons, shared) = field_dock(false);
    let targets = [icons[0], icons[1]].map(|icon| {
        tab_to(&mut fixture, icon);
        let (owner, part) = fixture.focused_stop().expect("the icon has the focus");
        FocusTarget::Part(owner, part.expect("the icon is a part of its column"))
    });
    shared.asks.borrow_mut().extend(targets);
    open_by_enter(&mut fixture, icons[1]);
    assert!(shared.asks.borrow().is_empty(), "the body asked for both icons");
    fixture.key(Key::Tab, Modifiers::NONE).idle(2);
    assert!(on_icon(&fixture, icons[2]), "Tab goes on to the next icon");
}

/// The flyout of [`opened_by_enter`] with a slider before its field, and the slider's rect.
fn opened_with_slider() -> (Fixture, [Pos2; 3], Rc<Shared>, Rect) {
    let (mut fixture, icons, shared) = opened_by_enter();
    shared.slider.set(true);
    fixture.settle();
    let slider = fixture.by_label("Amount").expect("the body shows the slider").rect;
    assert!(on_icon(&fixture, icons[1]), "the focus stays on the icon");
    fixture.frame(vec![moved(slider.center())]).idle(1);
    (fixture, icons, shared, slider)
}

/// A press on the slider whose focus move gives way to the body's request for the icon leaves the focus on the icon,
/// so the next Tab still goes into the flyout.
#[trial]
fn tab_enters_the_flyout_after_a_press_that_moved_no_focus() {
    let (mut fixture, icons, _, slider) = opened_with_slider();
    fixture.frame(vec![press(slider.center())]).frame(vec![release(slider.center())]).idle(2);
    assert!(!on_icon(&fixture, icons[1]), "a press on the slider alone takes the focus off the icon");

    let (mut fixture, icons, shared, slider) = opened_with_slider();
    let (owner, part) = fixture.focused_stop().expect("the icon has the focus");
    let icon = FocusTarget::Part(owner, part.expect("the icon is a part of its column"));
    shared.asks.borrow_mut().push_back(icon);
    fixture.frame(vec![press(slider.center())]);
    assert!(shared.asks.borrow().is_empty(), "the body asked for the icon in the pass of the press");
    fixture.frame(vec![release(slider.center())]).idle(2);
    assert!(on_icon(&fixture, icons[1]), "the focus stays on the icon, not at {:?}", focus_rect(&fixture));
    fixture.key(Key::Tab, Modifiers::NONE).idle(2);
    let focus = focus_rect(&fixture);
    assert!(focus.is_some_and(|rect| slider.contains(rect.center())), "Tab goes to the slider at {slider:?}, not to {focus:?}");
}

/// With `DockConfig::flyout_pointer_keeps_focus`, Tab after a click opened the flyout is no move into it either.
#[trial]
fn tab_stays_out_of_a_field_flyout_a_pointer_opened_beside_the_icon() {
    let (mut fixture, icons, _) = field_dock(true);
    fixture.click_at(icons[1]).settle();
    assert!(fixture.by_label("Search").is_some(), "the click opens the flyout");
    fixture.key(Key::Tab, Modifiers::NONE).idle(2);
    assert!(on_icon(&fixture, icons[2]), "Tab goes on to the next icon");
}
