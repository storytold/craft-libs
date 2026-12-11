//! A text part with nothing going on is drawn without running egui's text widget, where the widget drew it; the
//! widget runs again in the frame the pointer comes over the part, and while the part has the focus.

use craft_behavior::{PartKey, PlainText, Sense};
use craft_ui::contract::{Bind, BindMut, Common, Component, Edit as _, EditResponse, Input, MeasureCx, PartsCx, Props as _, Role, Show as _};
use craft_ui::primitives::{TextKey, TextOptions};
use craft_ui::style::StyleCx;
use craft_ui::testing::{Fixture, last_pass_text_edit_runs, pointer, trial};
use craft_ui_test_kit::contract::PlainStyle;
use egui::{CursorIcon, Pos2, Rect, Vec2};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

const TEXT: PartKey = PartKey::new("text");
const VALUE: &str = "1.25 in";

/// One single-line text part over a string.
#[derive(craft_ui::contract::Component)]
struct Field<'a> {
    #[common]
    common: Common,
    value: Bind<'a, String>,
    /// The text sits at the end of the part (`TextOptions::end_aligned`).
    end_aligned: bool,
}

impl Component for Field<'_> {
    const ROLE: Role = Role::TEXT_INPUT;
    const INPUT: Input = Input::Text;
    type Style = PlainStyle;
    type Output = EditResponse<String>;

    fn style(_: &StyleCx<'_>, _: FieldStyleKey) -> PlainStyle {
        PlainStyle::default()
    }

    fn sense(&self) -> Sense {
        Sense::CLICK | Sense::FOCUS | Sense::TAKE_FOCUS
    }

    fn measure(&mut self, _: &MeasureCx<'_, Self>) -> Vec2 {
        Vec2::new(120.0, 24.0)
    }

    fn parts(&mut self, _: Rect, cx: &mut PartsCx<'_, Self>) {
        let (shown, rect) = (cx.value().cloned().unwrap_or_default(), cx.content_rect);
        let options = TextOptions { end_aligned: self.end_aligned, ..TextOptions::default() };
        cx.text(TextKey::<String>::new(TEXT), rect, &PlainText, &shown, &options);
    }

    fn bind(&mut self) -> Option<BindMut<'_, String>> {
        Some(self.value.reborrow())
    }

    fn finish(self, cx: craft_ui::contract::Cx<'_, Self>) -> EditResponse<String> {
        cx.edit_response()
    }
}

/// A field over `value`, settled with AccessKit off, as an app runs without a screen reader.
fn field(value: &Rc<RefCell<String>>) -> Fixture {
    aligned_field(value, &Rc::new(Cell::new(false)))
}

/// A field over `value` whose text sits at its end while `end` is set, settled with AccessKit off.
fn aligned_field(value: &Rc<RefCell<String>>, end: &Rc<Cell<bool>>) -> Fixture {
    let (held, end) = (value.clone(), end.clone());
    let mut fixture = Fixture::new(move |ui| {
        let mut text = held.borrow_mut();
        Field { common: Common::new(), value: Bind::bound(&mut *text), end_aligned: end.get() }.id_salt("idle-field").show(ui);
    });
    fixture.ctx().disable_accesskit();
    fixture.settle();
    fixture
}

/// Where the latest frame painted `text`, and the clip it painted it under.
fn painted(fixture: &Fixture, text: &str) -> (Rect, Rect) {
    let run = fixture.texts().iter().find(|run| run.text == text);
    run.map(|run| (run.rect, run.clip)).unwrap_or_else(|| panic!("the frame painted {text:?}"))
}

/// Idle frames run no text widget, and draw the text where a frame that runs the widget (AccessKit on) draws it.
#[trial]
fn an_idle_field_draws_its_text_where_the_widget_does_without_running_it() {
    let value = Rc::new(RefCell::new(String::from(VALUE)));
    let mut fixture = field(&value);
    fixture.idle(2);
    assert_eq!(last_pass_text_edit_runs(fixture.ctx()), 0, "an idle field runs no text widget");
    let idle = painted(&fixture, VALUE);
    fixture.ctx().enable_accesskit();
    fixture.idle(1);
    assert!(last_pass_text_edit_runs(fixture.ctx()) > 0, "a pass that builds AccessKit nodes runs the widget");
    assert_eq!(painted(&fixture, VALUE), idle, "the idle frame drew the text where the widget draws it");
}

/// An idle field whose text moves to its end edge draws the text there in the next frame, with no pointer near it.
#[trial]
fn an_idle_field_follows_a_change_of_its_alignment() {
    let value = Rc::new(RefCell::new(String::from(VALUE)));
    let end = Rc::new(Cell::new(false));
    let mut fixture = aligned_field(&value, &end);
    fixture.idle(2);
    let (start, _) = painted(&fixture, VALUE);
    end.set(true);
    fixture.idle(1);
    let (moved, clip) = painted(&fixture, VALUE);
    assert!(moved.min.x > start.min.x, "the text moved toward the end edge: {start:?} to {moved:?}");
    assert!(moved.max.x <= clip.max.x + 0.5, "the text stays inside the part: {moved:?} in {clip:?}");
}

/// The frame the pointer moves over an idle field runs the widget, which shows the text cursor in that frame; a click
/// focuses the field, a focused field runs the widget every pass, and typing reaches the value.
#[trial]
fn the_pointer_and_the_focus_bring_the_widget_back() {
    let value = Rc::new(RefCell::new(String::from(VALUE)));
    let mut fixture = field(&value);
    fixture.idle(2);
    let at = painted(&fixture, VALUE).0.center();
    fixture.frame(vec![pointer::moved(at)]);
    assert!(last_pass_text_edit_runs(fixture.ctx()) > 0, "the pointer over the field runs the widget");
    assert_eq!(fixture.cursor_icon(), CursorIcon::Text, "the field shows the text cursor in the frame the pointer arrives");
    fixture.frame(vec![pointer::moved(Pos2::new(at.x, at.y + 200.0))]);
    fixture.click_at(at);
    fixture.frame(vec![pointer::moved(Pos2::new(at.x, at.y + 200.0))]);
    fixture.idle(1);
    assert!(last_pass_text_edit_runs(fixture.ctx()) > 0, "a focused field runs the widget with the pointer away");
    fixture.type_text("x");
    assert!(value.borrow().contains('x'), "typing after the click reached the value: {:?}", value.borrow());
}

/// With `WindowsTextCursor::Painted`, a field under the pointer in a native Windows window asks for the painted I-beam
/// and leaves the system text cursor off; with the default it asks for the system text cursor, as before.
#[trial]
fn a_field_shows_the_painted_i_beam_on_windows_when_the_app_asks() {
    use craft_behavior::{Cursor, CursorIcon as SystemIcon, PaintedCursor};
    use craft_host::target::Os;
    use craft_ui::runtime::cursor::{self, WindowsTextCursor};
    let hovered = |choice: WindowsTextCursor| {
        let value = Rc::new(RefCell::new(String::from(VALUE)));
        let held = value.clone();
        let mut fixture = Fixture::new(move |ui| {
            let mut text = held.borrow_mut();
            Field { common: Common::new(), value: Bind::bound(&mut *text), end_aligned: false }.id_salt("windows-field").show(ui);
        });
        fixture.os(Os::Windows).root_value(choice);
        fixture.ctx().disable_accesskit();
        fixture.settle();
        let at = painted(&fixture, VALUE).0.center();
        fixture.frame(vec![pointer::moved(at)]);
        (cursor::current(fixture.ctx()), fixture.cursor_icon())
    };
    let (chosen, icon) = hovered(WindowsTextCursor::Painted);
    assert_eq!(chosen, Some(Cursor::Painted(PaintedCursor::IBeam)), "the field asks for the painted I-beam");
    assert_ne!(icon, CursorIcon::Text, "the system text cursor is not shown under the painted beam");
    let (chosen, icon) = hovered(WindowsTextCursor::default());
    assert_eq!(chosen, Some(Cursor::System(SystemIcon::Text)), "by default the field asks for the system text cursor");
    assert_eq!(icon, CursorIcon::Text, "by default the system text cursor shows");
}
