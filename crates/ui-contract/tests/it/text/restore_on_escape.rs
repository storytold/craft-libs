//! `TextOptions::restore_on_escape`: Escape puts back the value the part had when it took the focus. A part that took
//! the focus while mixed has no such value, and a value typed after that is not one.

use craft_behavior::{Mixed, PartKey, PlainText, Sense};
use craft_ui::contract::{Bind, BindMut, Common, Component, Edit as _, EditResponse, Input, MeasureCx, PartsCx, Role, Show as _};
use craft_ui::primitives::{TextKey, TextOptions};
use craft_ui::style::StyleCx;
use craft_ui::testing::{Fixture, trial};
use craft_ui_test_kit::contract::PlainStyle;
use egui::{Key, Modifiers, Rect, Vec2};
use std::cell::RefCell;
use std::rc::Rc;

const TEXT: PartKey = PartKey::new("text");

/// One text part over a string that may be mixed, restoring its focus-time value on Escape.
#[derive(craft_ui::contract::Component)]
struct Restoring<'a> {
    #[common]
    common: Common,
    value: Bind<'a, String>,
}

impl Component for Restoring<'_> {
    const ROLE: Role = Role::TEXT_INPUT;
    const INPUT: Input = Input::Text;
    type Style = PlainStyle;
    type Output = EditResponse<String>;

    fn style(_: &StyleCx<'_>, _: RestoringStyleKey) -> PlainStyle {
        PlainStyle::default()
    }

    fn sense(&self) -> Sense {
        Sense::CLICK | Sense::FOCUS | Sense::TAKE_FOCUS
    }

    fn measure(&mut self, _: &MeasureCx<'_, Self>) -> Vec2 {
        Vec2::new(120.0, 24.0)
    }

    fn parts(&mut self, _: Rect, cx: &mut PartsCx<'_, Self>) {
        let mixed = cx.value().is_none();
        let options = TextOptions { restore_on_escape: true, mixed, ..TextOptions::default() };
        let (shown, rect) = (cx.value().cloned().unwrap_or_default(), cx.content_rect);
        cx.text(TextKey::<String>::new(TEXT), rect, &PlainText, &shown, &options);
    }

    fn bind(&mut self) -> Option<BindMut<'_, String>> {
        Some(self.value.reborrow())
    }

    fn finish(self, cx: craft_ui::contract::Cx<'_, Self>) -> EditResponse<String> {
        cx.edit_response()
    }
}

/// A part that took the focus while mixed: text typed after that applies as it is typed, and Escape does not commit
/// the first of it as if it had been the focus-time value; the part drops the typing as a plain part does.
#[trial]
fn escape_does_not_commit_text_typed_after_the_part_took_the_focus_mixed() {
    let value = Rc::new(RefCell::new(Mixed::<String>::Mixed));
    let held = Rc::clone(&value);
    let mut fixture = Fixture::new(move |ui| {
        Restoring { common: Common::new(), value: Bind::bound_mixed(&mut *held.borrow_mut()) }.show(ui);
    });
    fixture.settle();
    fixture.key(Key::Tab, Modifiers::NONE).settle();
    fixture.type_text("a").settle();
    fixture.type_text("b").settle();
    assert_eq!(*value.borrow(), Mixed::Same("ab".to_owned()), "typed text applies as it is typed");
    fixture.key(Key::Escape, Modifiers::NONE).settle();
    assert_eq!(*value.borrow(), Mixed::Mixed, "Escape drops the typing, back to mixed");
}
