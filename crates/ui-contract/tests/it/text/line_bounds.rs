//! A text field's AccessKit line lies where its text is painted, also when the field is taller than one line and
//! centres it.

use craft_behavior::{PartKey, PlainText, Sense};
use craft_ui::contract::{Bind, BindMut, Common, Component, Edit as _, EditResponse, Input, MeasureCx, PartsCx, Role, Show as _};
use craft_ui::primitives::{TextKey, TextOptions};
use craft_ui::style::StyleCx;
use craft_ui::testing::{Fixture, trial};
use craft_ui_test_kit::contract::PlainStyle;
use egui::{Rect, Vec2};
use std::cell::RefCell;
use std::rc::Rc;

const TEXT: PartKey = PartKey::new("text");

/// One single-line text part over a string, in a field several lines tall.
#[derive(craft_ui::contract::Component)]
struct Tall<'a> {
    #[common]
    common: Common,
    value: Bind<'a, String>,
}

impl Component for Tall<'_> {
    const ROLE: Role = Role::TEXT_INPUT;
    const INPUT: Input = Input::Text;
    type Style = PlainStyle;
    type Output = EditResponse<String>;

    fn style(_: &StyleCx<'_>, _: TallStyleKey) -> PlainStyle {
        PlainStyle::default()
    }

    fn sense(&self) -> Sense {
        Sense::CLICK | Sense::FOCUS | Sense::TAKE_FOCUS
    }

    fn measure(&mut self, _: &MeasureCx<'_, Self>) -> Vec2 {
        Vec2::new(160.0, 64.0)
    }

    fn parts(&mut self, _: Rect, cx: &mut PartsCx<'_, Self>) {
        let (shown, rect) = (cx.value().cloned().unwrap_or_default(), cx.content_rect);
        cx.text(TextKey::<String>::new(TEXT), rect, &PlainText, &shown, &TextOptions::default());
    }

    fn bind(&mut self) -> Option<BindMut<'_, String>> {
        Some(self.value.reborrow())
    }

    fn finish(self, cx: craft_ui::contract::Cx<'_, Self>) -> EditResponse<String> {
        cx.edit_response()
    }
}

/// The text run node of a centred single-line field covers the painted text, not the top of the field.
#[trial]
fn a_centred_single_line_reports_its_line_where_it_is_painted() {
    let value = Rc::new(RefCell::new(String::from("qzq")));
    let held = value.clone();
    let mut fixture = Fixture::new(move |ui| {
        let mut text = held.borrow_mut();
        Tall { common: Common::new(), value: Bind::bound(&mut *text) }.show(ui);
    });
    fixture.settle();
    let painted = fixture.texts().iter().find(|run| run.text.contains("qzq")).map(|run| run.rect).expect("the field paints its text");
    let tree = fixture.tree();
    let line = tree
        .with_role(Role::TEXT_RUN)
        .into_iter()
        .filter(|key| tree.value_of(*key).is_some_and(|text| text.contains("qzq")))
        .find_map(|key| tree.bounds_of(key))
        .expect("the field reports its text as a run");
    assert!(painted.contains(line.center()), "the reported line {line:?} lies on the painted text {painted:?}");
    assert!(line.contains(painted.center()), "the painted text {painted:?} lies on the reported line {line:?}");
}
