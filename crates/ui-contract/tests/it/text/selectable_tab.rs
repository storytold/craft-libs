//! A selection part made a Tab stop (`SelectablePart::tab_stop`): Tab and Shift+Tab reach it between the controls
//! around it, its component's node reports the focus, and Select All then Copy copy its text. Without the opt-in Tab
//! passes over it.

use craft_behavior::{PartKey, Sense};
use craft_ui::contract::{Access, Common, Component, Cx, Input, MeasureCx, PaintUi, PartsCx, Props as _, Role, Show as _};
use craft_ui::primitives::TextRun;
use craft_ui::style::StyleCx;
use craft_ui::testing::{Fixture, trial};
use craft_ui_test_kit::contract::{PlainStyle, Probe, Seen};
use egui::{Event, Id, Key, Modifiers, Rect, Response, Vec2};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

const TEXT: PartKey = PartKey::new("text");
const QUOTE: &str = "Check the bleed on page 4";

/// Read-only text named by its label, whose one selection part is a Tab stop when `tab_stop` says so.
#[derive(craft_ui::contract::Component)]
struct Quote {
    #[common]
    common: Common,
    tab_stop: bool,
}

impl Component for Quote {
    const ROLE: Role = Role::LABEL;
    const INPUT: Input = Input::Display;
    type Style = PlainStyle;
    type Output = Response;

    fn style(_: &StyleCx<'_>, _: QuoteStyleKey) -> PlainStyle {
        PlainStyle::default()
    }

    fn sense(&self) -> Sense {
        Sense::HOVER
    }

    fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
        cx.layout(&TextRun::new(QUOTE)).size()
    }

    fn parts(&mut self, _: Rect, cx: &mut PartsCx<'_, Self>) {
        let part = cx.selectable_text(TEXT, &TextRun::new(QUOTE));
        if self.tab_stop {
            part.tab_stop();
        }
    }

    fn access(&self, access: &mut Access, _: &Cx<'_, Self>) {
        access.value(QUOTE.to_owned());
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        ui.selectable_text(TEXT, cx.content_rect, &TextRun::new(QUOTE));
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}

/// A control, the quote and a control, with the ids each showed under.
fn between(tab_stop: bool) -> (Fixture, Rc<[Cell<Id>; 3]>) {
    let ids = Rc::new([Cell::new(Id::NULL), Cell::new(Id::NULL), Cell::new(Id::NULL)]);
    let seen = ids.clone();
    let probes = Rc::new([RefCell::new(Seen::default()), RefCell::new(Seen::default())]);
    let mut fixture = Fixture::new(move |ui| {
        seen[0].set(Probe::new(&probes[0]).label("Before").id_salt("before").show(ui).id);
        seen[1].set(Quote { common: Common::new(), tab_stop }.label("Comment").show(ui).id);
        seen[2].set(Probe::new(&probes[1]).label("After").id_salt("after").show(ui).id);
    });
    fixture.settle();
    (fixture, ids)
}

fn stop(fixture: &Fixture) -> Option<(Id, Option<craft_behavior::PartRef>)> {
    fixture.focused_stop()
}

/// Tab goes from the control before the text to the text and on to the control after it, and Shift+Tab comes back to
/// it: the text holds egui's focus, and its component's node, a label named by its visible label, is the focused node.
/// Select All then Copy copy the whole text.
#[trial]
fn tab_reaches_a_selection_part_made_a_tab_stop_and_copy_takes_its_text() {
    let (mut fixture, ids) = between(true);
    fixture.key(Key::Tab, Modifiers::NONE);
    assert_eq!(stop(&fixture), Some((ids[0].get(), None)));
    fixture.key(Key::Tab, Modifiers::NONE);
    assert_eq!(stop(&fixture), Some((ids[1].get(), Some(TEXT.into()))), "Tab reaches the text");
    let focused = fixture.focused().expect("egui focus moved");
    assert_ne!(focused, ids[0].get(), "egui's focus left the control before");
    let node = fixture.node_of(ids[1].get()).expect("the text's component has a node");
    let tree = fixture.tree();
    assert_eq!(tree.focused_key(), node.node, "the text's node reports the focus");
    assert_eq!(tree.role_of(node.node), Some(Role::LABEL), "read-only text, not an editable field");
    assert!(tree.name_of(node.node).is_some_and(|name| name.starts_with("Comment")), "named by its label");
    let text = fixture.texts().iter().find(|painted| painted.text == QUOTE).expect("the text is painted").rect;
    let ringed = fixture.frame_shapes().iter().any(|shape| match shape {
        egui::Shape::Rect(rect) => rect.stroke.width > 0.0 && rect.rect.contains_rect(text),
        _ => false,
    });
    assert!(ringed, "a focus ring goes round the text");

    fixture.key(Key::A, Modifiers::COMMAND);
    fixture.frame(vec![Event::Copy]);
    assert_eq!(fixture.copied(), [QUOTE], "Select All then Copy copy the whole text");

    fixture.key(Key::Tab, Modifiers::NONE);
    assert_eq!(stop(&fixture), Some((ids[2].get(), None)), "Tab moves on from the text");
    fixture.key(Key::Tab, Modifiers::SHIFT);
    assert_eq!(stop(&fixture), Some((ids[1].get(), Some(TEXT.into()))), "Shift+Tab comes back to the text");
}

/// Reached by Tab with nothing selected, Copy copies the whole text: no caret shows where a selection would start.
#[trial]
fn copy_with_nothing_selected_takes_a_tab_stops_whole_text() {
    let (mut fixture, ids) = between(true);
    fixture.key(Key::Tab, Modifiers::NONE).key(Key::Tab, Modifiers::NONE);
    assert_eq!(stop(&fixture), Some((ids[1].get(), Some(TEXT.into()))));
    fixture.frame(vec![Event::Copy]);
    assert_eq!(fixture.copied(), [QUOTE]);
}

/// Without the opt-in the selection part stays press-only: Tab goes from the control before it to the one after.
#[trial]
fn tab_passes_over_a_selection_part_by_default() {
    let (mut fixture, ids) = between(false);
    fixture.key(Key::Tab, Modifiers::NONE);
    assert_eq!(stop(&fixture), Some((ids[0].get(), None)));
    fixture.key(Key::Tab, Modifiers::NONE);
    assert_eq!(stop(&fixture), Some((ids[2].get(), None)), "Tab passes over the text");
}
