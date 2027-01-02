//! A popover that leaves the focus on its opener (`Initial::Keep`, no focus trap) and hangs from an opener inside
//! another layer (a dialog's or a popover's button) closes on an Escape at that opener only when its dismissal asks for
//! it (`Dismiss::opener_escape`): with the focus in the outer layer, the inner popover is the top layer but holds no
//! focus, so without the rule the Escape closes nothing. `Close` keeps the opener focused; `CloseAndBlur` also gives
//! up the opener's focus. An opener in the window (no layer) needs no rule: a popup already takes an Escape while the
//! focus is in no layer.

use craft_ui::buttons::Button;
use craft_ui::contract::overlay::OpenerEscape;
use craft_ui::contract::{Bind, Overlay, Show as _, ShowContainer as _, clicked};
use craft_ui::popover::Popover;
use craft_ui::runtime::focus::{self, FocusTarget, Initial};
use craft_ui::testing::{Fixture, trial};
use craft_ui::text::TextField;
use egui::{Id, Key, Modifiers, Ui};
use std::cell::Cell;
use std::cell::RefCell;
use std::rc::Rc;

/// The group choices popover hanging from a "Group" button, which keeps the focus while the popover is open.
fn choices(ui: &mut Ui, open: &Cell<bool>, opener: &Cell<Option<Id>>, rule: OpenerEscape) {
    let picker = Button::new("Group").show(ui);
    opener.set(Some(picker.id));
    let mut is_open = open.get();
    if clicked(&picker) {
        is_open = !is_open;
    }
    Popover::new("Groups", Bind::bound(&mut is_open))
        .opened_by(&picker)
        .initial_focus(Initial::Keep)
        .overlay(|mut overlay| {
            overlay.focus = overlay.focus.trap(false);
            overlay.dismiss = overlay.dismiss.focus_left(false).opener_escape(rule);
            overlay
        })
        .show(ui, |ui, _| {
            Button::new("Portraits").show(ui);
            Button::new("Landscapes").show(ui);
        });
    open.set(is_open);
}

struct Rig {
    fixture: Fixture,
    open: Rc<Cell<bool>>,
    /// The outer popover's open state, kept outside the fixture: a settle pass cannot reopen it and hide a wrong close.
    outer: Rc<Cell<bool>>,
    opener: Rc<Cell<Option<Id>>>,
}

/// The choices, with their opener inside an outer popover ("Save effect") when `nested`, else in the window.
fn rig(rule: OpenerEscape, nested: bool) -> Rig {
    let open = Rc::new(Cell::new(false));
    let opener = Rc::new(Cell::new(None));
    let outer_open = Rc::new(Cell::new(true));
    let (shown_open, shown_opener, shown_outer) = (open.clone(), opener.clone(), outer_open.clone());
    let mut fixture = Fixture::new(move |ui| {
        let save = Button::new("Save effect").show(ui);
        if nested {
            let mut outer = shown_outer.get();
            Popover::new("Save effect", Bind::bound(&mut outer)).opened_by(&save).show(ui, |ui, _| {
                Button::new("Name").show(ui);
                choices(ui, &shown_open, &shown_opener, rule);
            });
            shown_outer.set(outer);
        } else {
            choices(ui, &shown_open, &shown_opener, rule);
        }
    });
    fixture.settle();
    let id = opener.get().expect("the opener ran");
    focus::request(fixture.ctx(), FocusTarget::Id(id));
    fixture.settle();
    fixture.key(Key::Enter, Modifiers::NONE);
    fixture.settle();
    assert!(open.get(), "Enter on the focused opener opens the popover");
    assert!(fixture.by_label("Portraits").is_some(), "the popover shows its choices");
    assert_eq!(fixture.focused_stop().map(|(id, _)| id), Some(id), "the opener keeps the focus (Initial::Keep)");
    Rig { fixture, open, outer: outer_open, opener }
}

impl Rig {
    fn escape(&mut self) {
        self.fixture.key(Key::Escape, Modifiers::NONE);
        self.fixture.settle();
    }

    fn opener_focused(&self) -> bool {
        self.fixture.focused_stop().map(|(id, _)| id) == self.opener.get()
    }

    fn outer_open(&self) -> bool {
        self.outer.get() && self.fixture.by_label("Name").is_some()
    }
}

#[trial]
fn escape_at_an_opener_in_another_layer_leaves_the_popover_open_by_default() {
    let mut rig = rig(OpenerEscape::Default, true);
    rig.escape();
    assert!(rig.open.get() && rig.fixture.by_label("Portraits").is_some(), "without the rule the popover stays open");
    assert!(rig.outer_open(), "and so does the layer around the opener");
}

#[trial]
fn opener_escape_close_closes_the_popover_and_keeps_the_opener_focused() {
    let mut rig = rig(OpenerEscape::Close, true);
    rig.escape();
    assert!(!rig.open.get(), "the Escape at the opener closes the popover");
    assert!(rig.fixture.by_label("Portraits").is_none(), "the choices are gone");
    assert!(rig.outer_open(), "the layer around the opener stays open");
    assert!(rig.opener_focused(), "the opener keeps the focus");
}

#[trial]
fn opener_escape_close_and_blur_closes_the_popover_and_leaves_the_opener() {
    let mut rig = rig(OpenerEscape::CloseAndBlur, true);
    rig.escape();
    assert!(!rig.open.get(), "the Escape at the opener closes the popover");
    assert!(rig.outer_open(), "the layer around the opener stays open");
    assert!(!rig.opener_focused(), "the opener gives up the focus");
}

#[trial]
fn escape_at_an_opener_in_the_window_closes_the_popover_without_the_rule() {
    let mut rig = rig(OpenerEscape::Default, false);
    rig.escape();
    assert!(!rig.open.get(), "a popup takes the Escape while the focus is in no layer");
    assert!(rig.opener_focused(), "and the opener keeps the focus");
}

/// A popover shown from inside another layer with no opener control, which leaves the focus where it was and holds
/// none of it (a callout a palette shows beside a control), is not where the keys go: an Escape with the focus in the
/// layer that showed it closes that layer, callout and all.
#[trial]
fn escape_in_a_layer_showing_a_focusless_callout_closes_that_layer() {
    let outer = Rc::new(Cell::new(true));
    let name = Rc::new(Cell::new(None));
    let (shown_outer, shown_name) = (outer.clone(), name.clone());
    let mut fixture = Fixture::new(move |ui| {
        let save = Button::new("Save effect").show(ui);
        let mut is_open = shown_outer.get();
        Popover::new("Save effect", Bind::bound(&mut is_open)).opened_by(&save).show(ui, |ui, _| {
            shown_name.set(Some(Button::new("Name").show(ui).id));
            Popover::new("Callout", Bind::given(true)).initial_focus(Initial::Keep).show(ui, |ui, _| {
                Button::new("Note").show(ui);
            });
        });
        shown_outer.set(is_open);
    });
    fixture.settle();
    let id = name.get().expect("the outer popover ran");
    focus::request(fixture.ctx(), FocusTarget::Id(id));
    fixture.settle();
    assert!(fixture.by_label("Note").is_some(), "the callout shows");
    assert_eq!(fixture.focused_stop().map(|(id, _)| id), Some(id), "the focus stays in the outer popover");
    fixture.key(Key::Escape, Modifiers::NONE);
    fixture.settle();
    assert!(!outer.get(), "the Escape closes the layer that showed the callout");
    assert!(fixture.by_label("Name").is_none(), "its body is gone");
    fixture.advance(1.0).settle();
    assert!(fixture.by_label("Note").is_none(), "and the callout with it once it has faded out");
}

/// A dialog whose Escape keeps the focused field's typing (`FocusPolicy::escape_keeps_typing`) and which shows a
/// focusless callout (no opener, `Initial::Keep`): the Escape that closes the dialog past the callout commits the
/// field's draft, as it does with no callout shown. Off (the default), the typing goes with the dialog.
#[trial]
fn escape_closing_a_keep_typing_dialog_past_a_focusless_callout_commits_the_draft() {
    for callout in [false, true] {
        assert_eq!(keep_typing_dialog(true, callout), (true, vec![EditEventKind::Commit]), "callout shown: {callout}");
    }
}

#[trial]
fn escape_closing_a_dialog_past_a_focusless_callout_discards_the_draft_by_default() {
    for callout in [false, true] {
        assert_eq!(keep_typing_dialog(false, callout), (true, vec![EditEventKind::Cancel]), "callout shown: {callout}");
    }
}

fn keep_typing_dialog(keeps: bool, callout: bool) -> (bool, Vec<EditEventKind>) {
    let open = Rc::new(Cell::new(true));
    let text = Rc::new(RefCell::new(String::new()));
    let edits = Rc::new(RefCell::new(Vec::new()));
    let field = Rc::new(Cell::new(None));
    let (shown_open, shown_text, shown_field, shown_edits) = (open.clone(), text.clone(), field.clone(), edits.clone());
    let mut fixture = Fixture::new(move |ui| {
        let mut is_open = shown_open.get();
        Popover::new("Details", Bind::bound(&mut is_open))
            .overlay(|_| {
                let mut dialog = Overlay::dialog();
                dialog.focus = dialog.focus.escape_keeps_typing(keeps);
                dialog
            })
            .show(ui, |ui, _| {
                let mut value = shown_text.borrow_mut();
                let out = TextField::new("Name", Bind::bound(&mut *value)).show(ui);
                shown_field.set(Some(out.response.id));
                shown_edits.borrow_mut().extend(out.events.iter().map(EditEventKind::of));
                if callout {
                    Popover::new("Callout", Bind::given(true)).initial_focus(Initial::Keep).show(ui, |ui, _| {
                        Button::new("Note").show(ui);
                    });
                }
            });
        shown_open.set(is_open);
    });
    fixture.settle();
    let id = field.get().expect("the dialog ran");
    focus::request(fixture.ctx(), FocusTarget::Id(id));
    fixture.settle();
    fixture.type_text("Ada").settle();
    assert_eq!(fixture.by_label("Note").is_some(), callout, "the callout shows when asked");
    edits.borrow_mut().clear();
    fixture.key(Key::Escape, Modifiers::NONE);
    fixture.settle();
    fixture.advance(1.0).settle();
    (!open.get(), edits.borrow().clone())
}

/// The end of an edit a trial cares about.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum EditEventKind {
    Commit,
    Cancel,
    Other,
}

impl EditEventKind {
    fn of<T>(event: &craft_behavior::EditEvent<T>) -> Self {
        match event {
            craft_behavior::EditEvent::Commit { .. } => Self::Commit,
            craft_behavior::EditEvent::Cancel { .. } => Self::Cancel,
            _ => Self::Other,
        }
    }
}
