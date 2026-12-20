//! A disabled component reports its effective state on the response it returns, without disabling its native parent.

use craft_ui::buttons::Button;
use craft_ui::contract::overlay::{Anchor, Dismiss};
use craft_ui::contract::{Bind, Props as _, Role, Show as _, ShowContainer as _};
use craft_ui::display::Text;
use craft_ui::popover::Popover;
use craft_ui::runtime::overlay::CloseReason;
use craft_ui::testing::{Fixture, pointer, trial};
use egui::{Pos2, Rect};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

#[trial]
fn a_button_reports_explicit_and_inherited_disabled_state_on_its_response() {
    let enabled = Rc::new(Cell::new(false));
    let parent_enabled = Rc::new(Cell::new(true));
    let clicks = Rc::new(Cell::new(0usize));
    let observed = Rc::new(RefCell::new(None));
    let (shown_enabled, shown_parent, seen_clicks, seen) = (enabled.clone(), parent_enabled.clone(), clicks.clone(), observed.clone());
    let mut fixture = Fixture::new(move |ui| {
        ui.add_enabled_ui(shown_parent.get(), |ui| {
            let parent = ui.is_enabled();
            let out = Button::new("Use Library Folder").enabled(shown_enabled.get()).show(ui);
            if out.clicked() {
                seen_clicks.set(seen_clicks.get() + 1);
            }
            *seen.borrow_mut() = Some((out.response.id, out.response.enabled(), parent));
        });
    });
    fixture.settle();
    let (id, reported, parent) = observed.borrow().as_ref().copied().expect("the button's output");
    assert!(parent, "the native parent is enabled");
    assert_eq!(fixture.tree().role(id), Some(Role::BUTTON), "the response addresses the button's own node");
    assert_eq!(fixture.tree().name(id), Some("Use Library Folder"));
    assert!(fixture.tree().is_disabled(id));
    assert!(!reported, "Button::enabled(false) reports false on its response under an enabled parent");

    enabled.set(true);
    fixture.idle(2);
    let (current, reported, parent) = observed.borrow().as_ref().copied().expect("the enabled output");
    assert_eq!(current, id);
    assert!(parent && reported && !fixture.tree().is_disabled(id), "an enabled button reports enabled");

    parent_enabled.set(false);
    fixture.idle(2);
    let (current, reported, parent) = observed.borrow().as_ref().copied().expect("the inherited-disabled output");
    assert_eq!(current, id);
    assert!(!parent && !reported && fixture.tree().is_disabled(id), "a disabled parent disables the button");

    parent_enabled.set(true);
    enabled.set(false);
    fixture.idle(2);
    let (current, reported, parent) = observed.borrow().as_ref().copied().expect("the disabled output again");
    assert_eq!(current, id);
    assert!(parent && !reported && fixture.tree().is_disabled(id));
    let target = *fixture.by_role(Role::BUTTON).first().expect("the disabled button");
    fixture.click(&target).settle();
    assert_eq!(clicks.get(), 0, "a disabled button does not activate");

    enabled.set(true);
    fixture.idle(2);
    let target = *fixture.by_role(Role::BUTTON).first().expect("the re-enabled button");
    fixture.click(&target).settle();
    assert_eq!(clicks.get(), 1, "the re-enabled button activates once");
}

#[trial]
fn a_disabled_opener_closes_its_popover_by_the_anchor_gone_rule() {
    let enabled = Rc::new(Cell::new(true));
    let closes = Rc::new(RefCell::new(Vec::new()));
    let opens = Rc::new(Cell::new(false));
    let (opener_enabled, seen_closes, seen_open) = (enabled.clone(), closes.clone(), opens.clone());
    let mut fixture = Fixture::new(move |ui| {
        let opener = Button::new("Options").enabled(opener_enabled.get()).show(ui);
        let mut is_open = seen_open.get();
        let shown = Popover::new("Options card", Bind::bound(&mut is_open)).opened_by(&opener.response).show(ui, |ui, _| {
            Text::new("Body").show(ui);
        });
        seen_open.set(is_open);
        if let Some(why) = shown.output.closed {
            seen_closes.borrow_mut().push(why);
        }
    });
    fixture.settle();
    opens.set(true);
    fixture.idle(3);
    assert!(opens.get(), "the popover stays open while its opener is enabled");
    assert!(closes.borrow().is_empty(), "nothing closes it: {:?}", closes.borrow());
    enabled.set(false);
    fixture.idle(3);
    assert_eq!(closes.borrow().first(), Some(&CloseReason::AnchorGone), "the disabled opener's popover closes: {:?}", closes.borrow());
}

/// A rect beside the 100-point view, apart from the opener wherever a scroll puts it.
const APART: Rect = Rect { min: Pos2::new(400.0, 20.0), max: Pos2::new(480.0, 60.0) };

/// The close reasons of a popover opened by a button in a 100-point view whose scroll offset the test sets, with
/// `dismiss`; it hangs from the button, or from [`APART`] when `apart` holds. The opener is enabled while `enabled`
/// holds.
struct ScrolledOpener {
    fixture: Fixture,
    offset: Rc<Cell<f32>>,
    enabled: Rc<Cell<bool>>,
    open: Rc<Cell<bool>>,
    shown: Rc<Cell<bool>>,
    closes: Rc<RefCell<Vec<CloseReason>>>,
}

fn scrolled_opener(dismiss: Dismiss, apart: bool) -> ScrolledOpener {
    let (offset, enabled, open, shown) =
        (Rc::new(Cell::new(0.0_f32)), Rc::new(Cell::new(true)), Rc::new(Cell::new(false)), Rc::new(Cell::new(false)));
    let closes = Rc::new(RefCell::new(Vec::new()));
    let (scroll, on, is_open, seen, seen_closes) = (offset.clone(), enabled.clone(), open.clone(), shown.clone(), closes.clone());
    let fixture = Fixture::new(move |ui| {
        let view = egui::ScrollArea::vertical().max_height(100.0).vertical_scroll_offset(scroll.get()).show(ui, |ui| {
            let opener = Button::new("Options").enabled(on.get()).show(ui).response;
            ui.add_space(1000.0);
            opener
        });
        let opener = view.inner;
        seen.set(opener.interact_rect.is_positive());
        let mut open = is_open.get();
        let mut popover = Popover::new("Options card", Bind::bound(&mut open)).opened_by(&opener).dismiss(dismiss);
        if apart {
            popover = popover.overlay(|overlay| overlay.opener_anchor(Anchor::Rect(APART)));
        }
        let out = popover.show(ui, |ui, _| {
            Text::new("Body").show(ui);
        });
        is_open.set(open);
        if let Some(why) = out.output.closed {
            seen_closes.borrow_mut().push(why);
        }
    });
    ScrolledOpener { fixture, offset, enabled, open, shown, closes }
}

impl ScrolledOpener {
    /// Opens the popover, then scrolls its opener out of the view.
    fn open_and_scroll_away(&mut self) {
        self.fixture.settle();
        self.open.set(true);
        self.fixture.idle(3);
        assert!(self.open.get() && self.closes.borrow().is_empty(), "premise: the popover opened: {:?}", self.closes.borrow());
        assert!(self.fixture.by_label("Body").is_some(), "premise: the popover shows its body");
        self.offset.set(500.0);
        self.fixture.idle(3);
        assert!(!self.shown.get(), "premise: the scroll moved the opener out of the view");
    }
}

#[trial]
fn a_popover_hung_from_its_opener_closes_when_a_scroll_hides_the_opener() {
    let mut case = scrolled_opener(Dismiss::new(), false);
    case.open_and_scroll_away();
    assert_eq!(case.closes.borrow().first(), Some(&CloseReason::AnchorGone), "the hidden opener's popover closes: {:?}", case.closes.borrow());
    assert!(!case.open.get(), "its open binding is off");
}

#[trial]
fn a_popover_hung_apart_from_its_opener_stays_open_when_a_scroll_hides_the_opener() {
    let mut case = scrolled_opener(Dismiss::new(), true);
    case.open_and_scroll_away();
    assert!(case.open.get() && case.closes.borrow().is_empty(), "the popover stays open: {:?}", case.closes.borrow());
    assert!(case.fixture.by_label("Body").is_some(), "its body is still shown");
}

#[trial]
fn a_popover_that_leaves_out_the_opener_out_of_view_stays_open_and_closes_when_the_opener_is_disabled() {
    let mut case = scrolled_opener(Dismiss::new().opener_out_of_view(false), false);
    case.open_and_scroll_away();
    assert!(case.open.get() && case.closes.borrow().is_empty(), "the popover stays open: {:?}", case.closes.borrow());
    assert!(case.fixture.by_label("Body").is_some(), "its body is still shown");
    case.enabled.set(false);
    case.fixture.idle(3);
    assert_eq!(case.closes.borrow().first(), Some(&CloseReason::AnchorGone), "the disabled opener's popover closes: {:?}", case.closes.borrow());
    assert!(!case.open.get(), "its open binding is off");
}

const FIELD: Rect = Rect { min: Pos2::new(20.0, 140.0), max: Pos2::new(200.0, 180.0) };

#[trial]
fn a_disabled_root_contains_the_pointer_without_reporting_hover() {
    let enabled = Rc::new(Cell::new(false));
    let seen = Rc::new(RefCell::new(None));
    let (shown, out) = (enabled.clone(), seen.clone());
    let mut fixture = Fixture::new(move |ui| {
        let shown = Button::new("Use Library Folder").enabled(shown.get()).show_at(ui, FIELD);
        *out.borrow_mut() = Some((shown.response.enabled(), shown.response.contains_pointer(), shown.response.hovered()));
    });
    fixture.frame(vec![pointer::moved(FIELD.center())]);
    fixture.frame(Vec::new());
    let (is_enabled, contains, hovered) = seen.borrow().expect("the button ran");
    assert!(!is_enabled, "the button reports itself disabled");
    assert!(contains, "a disabled root still reports that it contains the pointer");
    assert!(!hovered, "egui's rule: a disabled response is not hovered, though the pointer is over it");
    enabled.set(true);
    fixture.frame(vec![pointer::moved(FIELD.center())]);
    fixture.frame(Vec::new());
    let (is_enabled, contains, hovered) = seen.borrow().expect("the button ran");
    assert!(is_enabled && contains && hovered, "an enabled root is hovered under the pointer");
}
