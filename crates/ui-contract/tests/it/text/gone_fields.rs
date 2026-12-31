//! What stays of a text field after it left the screen: a tab that shows again has its caret, and the fields of documents
//! that never show again do not add up.

use craft_behavior::{PartKey, PlainText, Sense};
use craft_ui::contract::{
    Bind, BindMut, Common, Component, Cx, Edit as _, EditResponse, Input, MeasureCx, PaintUi, PartsCx, Props as _, Role, Show as _,
};
use craft_ui::primitives::{TextKey, TextOptions, TextRun};
use craft_ui::runtime::focus::{FocusTarget, request};
use craft_ui::runtime::memory::fork_into;
use craft_ui::style::StyleCx;
use craft_ui::testing::memory::kept_by_id;
use craft_ui::testing::text::{caret, widget_id};
use craft_ui::testing::{Fixture, trial};
use craft_ui_test_kit::contract::PlainStyle;
use egui::{Id, Rect, Response, Vec2};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

const TEXT: PartKey = PartKey::new("text");
const VALUE: &str = "12";

/// One single-line text part over a string.
#[derive(craft_ui::contract::Component)]
struct Field<'a> {
    #[common]
    common: Common,
    value: Bind<'a, String>,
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
        cx.text(TextKey::<String>::new(TEXT), rect, &PlainText, &shown, &TextOptions::default());
    }

    fn bind(&mut self) -> Option<BindMut<'_, String>> {
        Some(self.value.reborrow())
    }

    fn finish(self, cx: craft_ui::contract::Cx<'_, Self>) -> EditResponse<String> {
        cx.edit_response()
    }
}

/// An app that shows the fields of one document at a time.
struct App {
    fixture: Fixture,
    shown: Rc<Cell<Option<usize>>>,
    /// The first field of the document shown last.
    id: Rc<Cell<Option<Id>>>,
}

impl App {
    /// An app whose documents show `fields` fields each. The first field of document 0 keeps what is typed.
    fn new(fields: usize) -> App {
        let (shown, id) = (Rc::new(Cell::new(None)), Rc::new(Cell::new(None)));
        let (document, seen) = (Rc::clone(&shown), Rc::clone(&id));
        let typed = RefCell::new(String::from(VALUE));
        let mut fixture = Fixture::new(move |ui| {
            let Some(document) = document.get() else { return };
            for field in 0..fields {
                let (mut typed, mut other) = (typed.borrow_mut(), String::from(VALUE));
                let text = if (document, field) == (0, 0) { &mut *typed } else { &mut other };
                let out = Field { common: Common::new(), value: Bind::bound(text) }.id_salt((document, field)).show(ui);
                if field == 0 {
                    seen.set(Some(out.response.id));
                }
            }
        });
        // An idle field is drawn without its text widget only while no access nodes are built.
        fixture.ctx().disable_accesskit();
        fixture.settle();
        App { fixture, shown, id }
    }

    /// Shows document 0 and types in its first field. Gives the field's text widget and its caret.
    fn type_in_first(&mut self) -> (Id, usize) {
        self.shown.set(Some(0));
        self.fixture.idle(2);
        let field = self.id.get().expect("the document showed a field");
        request(self.fixture.ctx(), FocusTarget::Id(field));
        self.fixture.idle(2);
        self.fixture.type_text("3");
        let widget = widget_id(field, TEXT);
        (widget, self.caret(widget).expect("the field that is typed in has a caret"))
    }

    /// Shows `document`, then nothing until the shown lives of its fields have ended. Gives how many text widgets have
    /// state then.
    fn open_and_close(&mut self, document: usize) -> usize {
        self.shown.set(Some(document));
        self.fixture.idle(2);
        self.shown.set(None);
        self.fixture.idle(4);
        self.fixture.advance(1.0);
        self.fixture.idle(4);
        kept_by_id(self.fixture.ctx()).text_fields
    }

    fn caret(&self, widget: Id) -> Option<usize> {
        caret(self.fixture.ctx(), widget)
    }
}

/// The fields of the last 32 closed documents stay, and those of the documents before go with their carets.
#[trial]
fn closed_documents_leave_a_level_number_of_fields() {
    let mut app = App::new(10);
    let (first, _) = app.type_in_first();
    let kept: Vec<usize> = (0..70).map(|document| app.open_and_close(document)).collect();
    assert_eq!(kept[31..], [320; 39], "from the 32nd document on, each one that closes takes the place of the oldest");
    assert_eq!(app.caret(first), None, "the caret of the first document is gone");
}

/// Four lines of selectable text, the first of them line `first` of a log.
#[derive(craft_ui::contract::Component)]
struct Lines {
    #[common]
    common: Common,
    first: u64,
}

impl Component for Lines {
    const ROLE: Role = Role::LABEL;
    type Style = PlainStyle;
    type Output = Response;

    fn style(_: &StyleCx<'_>, _: LinesStyleKey) -> PlainStyle {
        PlainStyle::default()
    }

    fn measure(&mut self, _: &MeasureCx<'_, Self>) -> Vec2 {
        Vec2::new(120.0, 96.0)
    }

    fn parts(&mut self, _: Rect, cx: &mut PartsCx<'_, Self>) {
        for line in 0..4 {
            cx.selectable_text(TEXT.at(self.first + line), &TextRun::new("line"));
        }
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        for line in 0..4 {
            let rect = Rect::from_min_size(cx.rect.min + Vec2::new(0.0, 24.0 * line as f32), Vec2::new(120.0, 24.0));
            ui.selectable_text(TEXT.at(self.first + line), rect, &TextRun::new("line"));
        }
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}

/// The lines that a component no longer shows go by the same limits while the component stays.
#[trial]
fn a_component_that_stays_drops_the_lines_it_no_longer_shows() {
    let first = Rc::new(Cell::new(0));
    let shown = Rc::clone(&first);
    let mut fixture = Fixture::new(move |ui| {
        Lines { common: Common::new(), first: shown.get() }.show(ui);
    });
    let mut kept = |at: u64| {
        first.set(at);
        fixture.idle(2);
        kept_by_id(fixture.ctx()).text_fields
    };
    let kept: Vec<usize> = (0..200).map(|at| kept(at * 4)).collect();
    assert_eq!(kept[0], 4, "the lines that show");
    assert_eq!(kept[100..], [4 + 256; 100], "and the last 256 that left");
}

/// The lines that many components drop in one frame are one place: only the longest gone place makes room for them.
#[trial]
fn lines_that_leave_in_one_frame_are_one_place() {
    let first = Rc::new(Cell::new(0));
    let shown = Rc::clone(&first);
    let mut fixture = Fixture::new(move |ui| {
        for log in 0..40 {
            Lines { common: Common::new(), first: shown.get() }.id_salt(log).show(ui);
        }
    });
    let kept: Vec<usize> = (0..50)
        .map(|at| {
            first.set(at * 4);
            fixture.idle(2);
            kept_by_id(fixture.ctx()).text_fields
        })
        .collect();
    assert_eq!(kept[40..], [160 + 32 * 160; 10], "the lines that show and the last 32 places of 160 lines");
}

/// Discards one pass in its output hook, which runs after the runtime's, once `armed`, and says so in `discarded`.
#[derive(Clone, Default)]
struct DiscardsLate {
    armed: Arc<AtomicBool>,
    discarded: Arc<AtomicBool>,
}

impl egui::Plugin for DiscardsLate {
    fn debug_name(&self) -> &'static str {
        "discard one output"
    }

    fn output_hook(&mut self, _: &egui::Context, output: &mut egui::FullOutput) {
        if self.armed.swap(false, Ordering::Relaxed) {
            output.platform_output.request_discard_reasons.push(egui::RepaintCause::new_reason(self.debug_name()));
            self.discarded.store(true, Ordering::Relaxed);
        }
    }
}

/// The oldest place that still has state comes back in the frame another place leaves in: it keeps its caret, although
/// it is drawn after the component whose lines leave, or only in the pass that egui runs in place of the first one.
#[trial]
fn a_field_that_returns_as_others_leave_keeps_its_caret() {
    for in_second_pass in [false, true] {
        field_returns_as_others_leave(in_second_pass);
    }
}

fn field_returns_as_others_leave(in_second_pass: bool) {
    let (first, tab) = (Rc::new(Cell::new(0)), Rc::new(Cell::new(true)));
    let (line, open) = (Rc::clone(&first), Rc::clone(&tab));
    let id = Rc::new(Cell::new(None));
    let seen = Rc::clone(&id);
    let late = DiscardsLate::default();
    let again = Arc::clone(&late.discarded);
    let mut fixture = Fixture::new(move |ui| {
        for log in 0..16 {
            Lines { common: Common::new(), first: line.get() }.id_salt(log).show(ui);
        }
        if open.get() || again.load(Ordering::Relaxed) {
            let mut text = String::from(VALUE);
            let out = Field { common: Common::new(), value: Bind::bound(&mut text) }.id_salt("field").show(ui);
            seen.set(Some(out.response.id));
        }
    });
    fixture.settle();
    let field = id.get().expect("the field showed");
    request(fixture.ctx(), FocusTarget::Id(field));
    fixture.idle(2);
    let widget = widget_id(field, TEXT);
    let at = caret(fixture.ctx(), widget);
    assert!(at.is_some(), "the focused field has a caret");
    tab.set(false);
    fixture.idle(4);
    fixture.advance(1.0);
    fixture.idle(4);
    for step in 1..32 {
        first.set(step * 4);
        fixture.idle(2);
    }
    assert_eq!(caret(fixture.ctx(), widget), at, "31 places left after the field");
    // A component's lines count as gone in the first frame after one without them.
    first.set(32 * 4);
    fixture.idle(1);
    fixture.ctx().add_plugin(late.clone());
    tab.set(!in_second_pass);
    late.armed.store(in_second_pass, Ordering::Relaxed);
    fixture.idle(1);
    assert_eq!(late.discarded.load(Ordering::Relaxed), in_second_pass);
    assert_eq!(caret(fixture.ctx(), widget), at, "the field came back as the 32nd left, in the second pass: {in_second_pass}");
}

/// A context that got a copy of another one's memory drops the copied fields too.
#[trial]
fn a_forked_context_drops_the_fields_it_copied() {
    let (mut window, mut shadow) = (App::new(10), App::new(10));
    let (first, at) = window.type_in_first();
    fork_into(window.fixture.ctx(), shadow.fixture.ctx()).expect("the shadow runs no pass");
    assert_eq!(shadow.caret(first), Some(at), "the caret is copied");
    let kept = (1..70).map(|document| shadow.open_and_close(document)).last();
    assert_eq!(kept, Some(320), "the fields of the last 32 documents stay");
    assert_eq!(shadow.caret(first), None, "the copied caret is gone");
    assert_eq!(window.caret(first), Some(at), "the window keeps its own");
}

/// A tab with a caret has it again after many tabs of one field each: a few fields in many places drop no other.
#[trial]
fn a_tab_shown_again_has_its_caret() {
    let mut app = App::new(1);
    let (widget, at) = app.type_in_first();
    let kept: Vec<usize> = (1..100).map(|tab| app.open_and_close(tab)).collect();
    assert_eq!(kept.last(), Some(&100), "every tab's field stays");
    app.shown.set(Some(0));
    app.fixture.idle(2);
    assert_eq!(app.caret(widget), Some(at), "the caret is where it was");
    app.open_and_close(0);
    assert_eq!(app.caret(widget), Some(at), "and stays when the tab leaves again");
    assert_eq!(kept_by_id(app.fixture.ctx()).text_fields, 100, "a field that came back counts once");
}
