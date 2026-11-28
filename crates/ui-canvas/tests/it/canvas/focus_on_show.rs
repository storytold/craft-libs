//! `Canvas::focus_on_show`: the canvas takes the keyboard when what it shows changes, once no modal covers it, and
//! leaves it with a text field.

use craft_ui::buttons::Button;
use craft_ui::canvas::Canvas;
use craft_ui::contract::{Bind, Common, Component, Container, ContainerProps, Cx, Mount, Overlay, Props as _, Role, Show as _, ShowContainer as _};
use craft_ui::runtime::access::Role as AccessRole;
use craft_ui::runtime::focus;
use craft_ui::style::StyleCx;
use craft_ui::testing::{Fixture, trial};
use craft_ui::text::TextField;
use craft_ui_test_kit::contract::PlainStyle;
use egui::{Id, Response, Vec2};
use std::cell::Cell;
use std::rc::Rc;

/// A modal layer with an empty body.
#[derive(craft_ui::contract::Component)]
#[component(container, unregistered)]
struct Modal {
    #[common]
    common: Common,
    #[container]
    props: ContainerProps,
}

impl Component for Modal {
    const ROLE: Role = Role::GROUP;
    type Style = PlainStyle;
    type Output = Response;

    fn style(_: &StyleCx<'_>, _: ModalStyleKey) -> PlainStyle {
        PlainStyle::min(Vec2::new(120.0, 60.0))
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}

impl Container for Modal {}

/// What the trial's window shows: the canvas's key, whether the modal is open, and the canvas's id.
#[derive(Default)]
struct Window {
    key: Cell<u64>,
    modal: Cell<bool>,
    canvas: Cell<Option<Id>>,
}

/// Guards the waits of `focus_on_show`: a new key moves the keyboard to the canvas from a button, but not while a modal
/// is open (the dialog that opened the document), only once it closed; and never from a text field.
#[trial]
fn a_canvas_takes_the_keyboard_for_what_it_newly_shows_once_no_modal_covers_it() {
    let window = Rc::new(Window::default());
    let shown = Rc::clone(&window);
    let mut fixture = Fixture::new(move |ui| {
        let _ = Button::new("Before").show(ui);
        let mut notes = String::new();
        let _ = TextField::new("Notes", Bind::bound(&mut notes)).show(ui);
        let canvas = Canvas::new("Document").focus_on_show(shown.key.get()).show(ui, |_, _| {});
        shown.canvas.set(Some(canvas.output.response.id));
        if shown.modal.get() {
            let props = ContainerProps::new().mount(Mount::Layer(Overlay::modal()));
            Modal { common: Common::new(), props }.id_salt("modal").show(ui, |_, _| {});
        }
    });
    fixture.settle();
    let canvas = window.canvas.get().expect("the canvas showed");
    assert!(focus::has(fixture.ctx(), canvas), "the first document shown has the keyboard");

    let button = fixture.by_role(AccessRole::BUTTON).into_iter().next().expect("the button").rect;
    fixture.click_at(button.center()).settle();
    assert!(!focus::has(fixture.ctx(), canvas), "precondition: the button took the keyboard");

    window.modal.set(true);
    fixture.idle(3);
    window.key.set(1);
    fixture.idle(3);
    assert!(!focus::has(fixture.ctx(), canvas), "a new document under an open modal waits");
    window.modal.set(false);
    fixture.idle(4);
    assert!(focus::has(fixture.ctx(), canvas), "and takes the keyboard once the modal closed");

    let field = fixture.by_role(AccessRole::TEXT_INPUT).into_iter().next().expect("the field").rect;
    fixture.click_at(field.center()).settle();
    window.key.set(2);
    fixture.idle(3);
    assert!(!focus::has(fixture.ctx(), canvas), "a text field keeps the keyboard");
}
