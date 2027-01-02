//! The arrow of a field lends the field the focus while the list it opens is open. The list's keys then reach it, and
//! the focus goes back to where it was once the list is closed.

use super::combo_list::list_open;
use craft_behavior::kurbo::{Point, Size};
use craft_behavior::{CanvasView, Mixed, PartKey};
use craft_host::target::{Caps, Os, Runtime, ShellInfo};
use craft_ui::buttons::Button;
use craft_ui::contract::{Bind, CommandSet, Entry, MemoProps, MemoView, Overlay, Props as _, Show as _, ShowContainer as _, Tracked, bind_tracked};
use craft_ui::layout_components::Stack;
use craft_ui::pickers::ComboBox;
use craft_ui::popover::Popover;
use craft_ui::runtime::commands::{
    AppCatalog, Binding, CommandDef, CommandInput, Commands as _, Dispatch, FirePhase, FireSource, ModalRule, Scope, fire,
};
use craft_ui::runtime::env::RootEnv;
use craft_ui::runtime::focus::{FocusPolicy, FocusTarget, Initial, give_back_bar, release_keyboard, request, resting, take_for_bar};
use craft_ui::runtime::frame::take_output;
use craft_ui::testing::focus::{AccessActionKind, key_release, pop_scope, push_scope};
use craft_ui::testing::input::{key_press, key_repeat};
use craft_ui::testing::pointer::{moved, press, release};
use craft_ui::testing::{Fixture, Frames, MemoRun, install_spec, last_frame_memo_runs, trial};
use craft_ui::text::{NumberField, NumberPick, StepArrows, TextField, ZoomField};
use egui::{Event, Id, ImeEvent, Key, Modifiers, Pos2, Rect, Ui};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

const FAMILIES: [&str; 3] = ["Garamond", "Georgia", "Arial"];
/// A place in the window with nothing on it.
const EMPTY: Pos2 = Pos2::new(620.0, 460.0);

/// What the scene shows and holds.
struct Held {
    font: String,
    note: String,
    size: Option<f64>,
    lender: bool,
    popover: bool,
    ids: [Id; 6],
    /// A panel with a button, which takes the focus only when it is asked to or as its policy says.
    panel: Option<FocusPolicy>,
    size_in: SizeIn,
    /// A popover that leaves the focus on the zoom field it opens from, as a list an app hangs from it does.
    zoom_list: bool,
    /// A popover that takes the focus, as an app's own dialog does; `alert_on_pick` opens it in the pass of a pick.
    alert: bool,
    alert_on_pick: bool,
    /// The button takes the keyboard as a menu bar does (`true`) or gives it back in the next pass.
    bar: Option<bool>,
    lender_clicks: usize,
}

const LENDER: usize = 0;
const FONT: usize = 1;
const NOTE: usize = 2;
const SIZE: usize = 3;
const ZOOM: usize = 4;
const PANEL: usize = 5;

/// Where the number field is.
#[derive(Clone, Copy, PartialEq)]
enum SizeIn {
    Window,
    /// With a button in a panel that gives the focus back when it goes away.
    Panel,
    /// Nowhere: its panel is closed.
    Closed,
}

/// A button, a text field, a number field with presets, a zoom field and a combo box of `FAMILIES`, whose list opens
/// over none of the others; with `in_popover`, the combo box is in a popover of the button, which takes the focus as that says.
struct Scene {
    fixture: Fixture,
    held: Rc<RefCell<Held>>,
}

impl Scene {
    fn new(in_popover: bool) -> Self {
        Self::with(in_popover.then_some(Initial::Keep))
    }

    fn with(in_popover: Option<Initial>) -> Self {
        let held = Held {
            font: "Arial".to_owned(),
            note: String::new(),
            size: Some(12.0),
            lender: true,
            popover: false,
            ids: [Id::NULL; 6],
            panel: None,
            size_in: SizeIn::Window,
            zoom_list: false,
            alert: false,
            alert_on_pick: false,
            bar: None,
            lender_clicks: 0,
        };
        let held = Rc::new(RefCell::new(held));
        let shown = Rc::clone(&held);
        let fixture = Fixture::new(move |ui| {
            let Held { font, note, size, lender, popover, ids, panel, size_in, zoom_list, alert, alert_on_pick, bar, lender_clicks } =
                &mut *shown.borrow_mut();
            let options: Vec<Entry<String>> = FAMILIES.iter().map(|family| Entry::new((*family).to_owned(), *family)).collect();
            let button = lender.then(|| Button::new("Lender").show(ui));
            if let Some(button) = &button {
                ids[LENDER] = button.id;
                *lender_clicks += usize::from(button.clicked());
                match bar.take() {
                    Some(true) => take_for_bar(ui.ctx(), button.id, FocusTarget::Id(button.id)),
                    Some(false) => {
                        give_back_bar(ui.ctx());
                    }
                    None => {}
                }
            }
            let presets = [8.0, 12.0, 24.0].map(|size| Entry::new(NumberPick::Number(size), format!("{size} pt")));
            ids[NOTE] = TextField::new("Note", Bind::bound(note)).show(ui).response.id;
            if *size_in == SizeIn::Panel {
                push_scope(ui.ctx(), Id::unique("size panel"), FocusPolicy::PANE.restore(true), None);
            }
            if *size_in != SizeIn::Closed {
                ids[SIZE] = NumberField::new("Size", Bind::bound(size)).presets(&presets).show(ui).response.id;
            }
            if *size_in == SizeIn::Panel {
                ids[PANEL] = Button::new("Reset").show(ui).id;
                pop_scope(ui.ctx());
            }
            let canvas = Rect::from_min_max(Pos2::ZERO, Pos2::new(800.0, 600.0));
            let view = CanvasView::new(canvas, Point::new(1000.0, 750.0), 1.0);
            let zoom = ZoomField::new("Zoom", Some(view), Size::new(2000.0, 1500.0)).show(ui).response;
            ids[ZOOM] = zoom.id;
            Popover::new("Zooms", Bind::bound(zoom_list)).opened_by(&zoom).initial_focus(Initial::KeepAnchor).show(ui, |ui, _| {
                Button::new("Fit").show(ui);
            });
            // After the other controls: a Tab from the button comes into it only because the button opened it.
            if let (Some(initial), Some(button)) = (in_popover, &button) {
                Popover::new("Type", Bind::bound(popover)).opened_by(button).initial_focus(initial).show(ui, |ui, _| {
                    ids[FONT] = ComboBox::new("Font", Bind::bound(font), &options).show(ui).edit.response.id;
                });
            }
            if in_popover.is_none() {
                let out = ComboBox::new("Font", Bind::bound(font), &options).show(ui);
                ids[FONT] = out.edit.response.id;
                let committed = out.edit.events.committed().is_some();
                *alert |= committed && std::mem::take(alert_on_pick);
            }
            if let Some(policy) = *panel {
                push_scope(ui.ctx(), Id::unique("panel"), policy, None);
                ids[PANEL] = Button::new("Apply").show(ui).id;
                pop_scope(ui.ctx());
            }
            Popover::new("Alert", Bind::bound(alert)).at_point(Pos2::new(560.0, 300.0)).show(ui, |ui, _| {
                Button::new("OK").show(ui);
            });
        });
        let mut scene = Scene { fixture, held };
        scene.fixture.settle();
        scene
    }

    fn id(&self, of: usize) -> Id {
        self.held.borrow().ids[of]
    }

    /// Moves the focus to `to` with Tab, or leaves nothing focused.
    fn focus(&mut self, to: Option<usize>) {
        for _ in 0..8 {
            if self.focused() == to {
                return;
            }
            self.fixture.key(Key::Tab, Modifiers::NONE).settle();
        }
        assert_eq!(self.focused(), to, "Tab reaches the stop");
    }

    /// Which of the scene's controls has the focus.
    fn focused(&self) -> Option<usize> {
        let (focused, _) = self.fixture.focused_stop()?;
        Some(self.held.borrow().ids.iter().position(|id| *id == focused).expect("one of the scene's controls has the focus"))
    }

    fn click(&mut self, at: Pos2) {
        for event in [moved(at), press(at), release(at)] {
            self.fixture.frame(vec![event]);
        }
        self.fixture.settle();
    }

    fn click_arrow(&mut self, of: usize, part: &'static str) {
        let arrow = self.fixture.part_rect(self.id(of), PartKey::new(part)).expect("the field's arrow");
        self.click(arrow.center());
    }

    fn access_arrow(&mut self, kind: AccessActionKind) {
        let arrow = self.fixture.by_label("Options").expect("the arrow's node");
        self.fixture.access(kind, &arrow).settle();
    }

    fn click_text(&mut self, label: &str) {
        let at = self.fixture.by_label(label).expect("the text is shown").center();
        self.click(at);
    }

    fn key(&mut self, key: Key) {
        self.fixture.key(key, Modifiers::NONE).settle();
    }

    fn type_text(&mut self, text: &str) {
        self.fixture.type_text(text).settle();
    }

    fn font(&self) -> String {
        self.held.borrow().font.clone()
    }
}

/// A way to close the list, what it leaves in the field that held "Arial".
type Close = (&'static str, fn(&mut Scene), &'static str);

const CLOSES: [Close; 7] = [
    ("a click on a row", |scene| scene.click_text("Georgia"), "Georgia"),
    (
        "the keys and Enter",
        |scene| {
            scene.key(Key::ArrowUp);
            scene.key(Key::Enter);
        },
        "Georgia",
    ),
    ("Escape", |scene| scene.key(Key::Escape), "Arial"),
    (
        "the keys and Escape",
        |scene| {
            scene.key(Key::ArrowUp);
            scene.key(Key::Escape);
        },
        "Arial",
    ),
    ("a click beside it", |scene| scene.click(EMPTY), "Arial"),
    ("the arrow again", |scene| scene.click_arrow(FONT, "chevron"), "Arial"),
    (
        "the keys and the arrow again",
        |scene| {
            scene.key(Key::ArrowUp);
            scene.click_arrow(FONT, "chevron");
        },
        "Georgia",
    ),
];

/// The keys of a list opened with the arrow reach it, and however it closes, the focus is back where it was before the
/// press: on another control, or on none.
#[trial]
fn the_arrow_lends_the_focus_while_the_list_is_open() {
    for (how, close, font) in CLOSES {
        for lender in [None, Some(LENDER)] {
            let mut scene = Scene::new(false);
            scene.focus(lender);
            scene.click_arrow(FONT, "chevron");
            assert!(list_open(&mut scene.fixture), "{how}, {lender:?}: the arrow opens the list");
            assert_eq!(scene.focused(), Some(FONT), "{how}, {lender:?}: the field has the focus while the list is open");
            close(&mut scene);
            assert!(!list_open(&mut scene.fixture), "{how}, {lender:?}: closes the list");
            assert_eq!((scene.font().as_str(), scene.focused()), (font, lender), "{how}, {lender:?}: the focus is back");
        }
    }
}

/// A field that had the focus before the press on its arrow borrowed nothing, and keeps it after a pick or Escape.
#[trial]
fn a_focused_field_keeps_the_focus_after_its_list() {
    for (how, close, font) in CLOSES.into_iter().filter(|(how, ..)| *how != "a click beside it") {
        let mut scene = Scene::new(false);
        scene.focus(Some(FONT));
        scene.click_arrow(FONT, "chevron");
        close(&mut scene);
        assert_eq!((scene.font().as_str(), scene.focused()), (font, Some(FONT)), "{how}");
    }
}

/// A letter typed after a pick with the mouse is no text of the field.
#[trial]
fn a_letter_after_a_mouse_pick_stays_out_of_the_field() {
    for lender in [None, Some(LENDER)] {
        let mut scene = Scene::new(false);
        scene.focus(lender);
        scene.click_arrow(FONT, "chevron");
        scene.click_text("Georgia");
        scene.type_text("v");
        scene.click(EMPTY);
        assert_eq!(scene.font(), "Georgia", "{lender:?}: the field keeps the pick");
    }
}

/// A press that closes the list and takes the focus for its own control wins over the lender.
#[trial]
fn a_press_on_another_field_takes_the_focus_from_the_list() {
    let mut scene = Scene::new(false);
    scene.focus(Some(LENDER));
    scene.click_arrow(FONT, "chevron");
    let note = scene.fixture.by_label("Note").expect("the text field").center();
    scene.click(note);
    assert!(!list_open(&mut scene.fixture), "the press closes the list");
    assert_eq!(scene.focused(), Some(NOTE));
}

/// Typed text keeps the focus in the field, also after the list closed for want of a match, until Enter takes it or an
/// Escape drops it. The letters after the first one without a match are text too.
#[trial]
fn typed_text_keeps_the_loan_until_it_ends() {
    for in_popover in [false, true] {
        for (end, font) in [(Key::Enter, "Arialxyz"), (Key::Escape, "Arial")] {
            let mut scene = Scene::new(in_popover);
            scene.focus(Some(LENDER));
            scene.held.borrow_mut().popover = in_popover;
            scene.fixture.settle();
            scene.click_arrow(FONT, "chevron");
            for letter in ["x", "y", "z"] {
                scene.type_text(letter);
            }
            assert!(!list_open(&mut scene.fixture), "nothing matches");
            assert_eq!(scene.focused(), Some(FONT), "the field is still typed in, in a popover {in_popover}");
            scene.key(end);
            assert_eq!((scene.font().as_str(), scene.focused()), (font, Some(LENDER)), "{end:?} ends the typing and the loan");
            assert_eq!(scene.held.borrow().popover, in_popover, "{end:?} is the field's, and the popover stays open");
        }
    }
}

/// The list's Escape puts typed text back that its keys had replaced, and the field is typed in again: the next Escape
/// drops the text and ends the loan.
#[trial]
fn typed_text_the_lists_escape_puts_back_keeps_the_loan() {
    for lender in [None, Some(LENDER)] {
        let mut scene = Scene::new(false);
        scene.focus(lender);
        scene.click_arrow(FONT, "chevron");
        scene.fixture.key(Key::A, Modifiers::COMMAND).settle();
        scene.type_text("G");
        scene.key(Key::ArrowDown);
        scene.key(Key::Escape);
        assert!(!list_open(&mut scene.fixture), "{lender:?}: the Escape closes the list");
        assert_eq!((scene.font().as_str(), scene.focused()), ("G", Some(FONT)), "{lender:?}: the field holds the typed text");
        scene.key(Key::Escape);
        assert_eq!((scene.font().as_str(), scene.focused()), ("Arial", lender), "{lender:?}: the typing is over");
    }
}

/// A way to put the focus on a field: its name, and how it goes to the scene's control of that index and label.
type Entering = (&'static str, fn(&mut Scene, usize, &str));

const ENTERS: [Entering; 3] = [
    ("a click into it", |scene, _, label| scene.click_text(label)),
    ("a request", |scene, of, _| {
        request(scene.fixture.ctx(), FocusTarget::Id(scene.id(of)));
        scene.fixture.settle();
    }),
    ("an assistive technology's focus", |scene, _, label| {
        let field = scene.fixture.by_label(label).expect("the field's node");
        scene.fixture.access(AccessActionKind::Focus, &field).settle();
    }),
];

/// The user or the app puts the focus on the field while it has it on loan: it is the field's own then, and stays there
/// once the list is closed, with text typed in it or without.
#[trial]
fn a_field_entered_during_the_loan_keeps_the_focus() {
    let mut wrong = Vec::new();
    for (how, enter) in ENTERS {
        for (of, part, label) in [(FONT, "chevron", "Font"), (SIZE, "presets", "Size")] {
            for (lender, typed) in [(None, false), (Some(LENDER), false), (Some(LENDER), true)] {
                let what = format!("{how}, {label}, {lender:?}, typed {typed}");
                let mut scene = Scene::new(false);
                scene.focus(lender);
                scene.click_arrow(of, part);
                assert_eq!(scene.focused(), Some(of), "{what}: the field has the focus");
                if typed {
                    scene.type_text("9");
                }
                enter(&mut scene, of, label);
                if list_open(&mut scene.fixture) {
                    scene.key(Key::Escape);
                }
                assert!(!list_open(&mut scene.fixture), "{what}: the list is closed");
                if scene.focused() != Some(of) {
                    wrong.push(format!("{what}: {:?}", scene.focused()));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// The font that the view of [`a_field_in_a_settled_view_keeps_its_typed_text`] edits.
#[derive(MemoProps)]
struct FontView<'a> {
    value: Bind<'a, String>,
}

/// A field in a view that has settled, so the framework adds its last run again instead of running it, holds its typed
/// text over such frames too: the focus stays in it, and what takes the focus gives it back to it. Text the list's keys
/// put in gives the focus back to the lender there as well.
#[trial]
fn a_field_in_a_settled_view_keeps_its_typed_text() {
    for (hold, typed) in [("xyz", true), ("G", true), ("", false)] {
        let value = Rc::new(RefCell::new(Tracked::new("Arial".to_owned())));
        let state = Rc::new(RefCell::new((None::<bool>, [Id::NULL; 2])));
        let (held, shown) = (Rc::clone(&value), Rc::clone(&state));
        let mut fixture = Fixture::new(move |ui| {
            let (bar, ids) = &mut *shown.borrow_mut();
            let button = Button::new("Lender").show(ui);
            ids[0] = button.id;
            match bar.take() {
                Some(true) => take_for_bar(ui.ctx(), button.id, FocusTarget::Id(button.id)),
                Some(false) => {
                    give_back_bar(ui.ctx());
                }
                None => {}
            }
            ids[1] = TextField::new("Note", Bind::bound(&mut String::new())).show(ui).response.id;
            let mut value = held.borrow_mut();
            MemoView::new("font", FontView { value: bind_tracked!(value) }, |props, ui| {
                let options = FAMILIES.map(|family| Entry::new(family.to_owned(), family));
                ComboBox::new("Font", props.value.reborrowed(), &options).show(ui);
            })
            .show(ui);
        });
        fixture.settle();
        let note = state.borrow().1[1];
        request(fixture.ctx(), FocusTarget::Id(note));
        fixture.settle();
        let arrow = fixture.by_label("Options").expect("the arrow's node").center();
        fixture.click_at(arrow).settle();
        let field = fixture.focused_stop().expect("the field has the focus on loan");
        assert_ne!(field.0, note, "{hold:?}");
        if typed {
            fixture.key(Key::A, Modifiers::COMMAND).type_text(hold).settle();
        } else {
            fixture.key(Key::ArrowUp, Modifiers::NONE).settle();
        }
        fixture.frame(vec![moved(EMPTY)]);
        for _ in 0..8 {
            fixture.frame(Vec::new());
        }
        let replays = last_frame_memo_runs(fixture.ctx()).iter().any(|(_, _, run)| *run == MemoRun::Replayed);
        assert!(replays, "{hold:?}: the view has settled");
        assert_eq!(fixture.focused_stop(), Some(field), "{hold:?}: the field is still typed in");
        for takes in [true, false] {
            state.borrow_mut().0 = Some(takes);
            fixture.settle();
        }
        let back = if typed { field.0 } else { note };
        assert_eq!(fixture.focused_stop().map(|(id, _)| id), Some(back), "{hold:?}: after the bar");
    }
}

/// The second of two arrows pressed in a row takes the loan over: the focus goes back to the control that had it first.
#[trial]
fn a_second_arrow_gives_the_focus_back_to_the_first_lender() {
    let mut scene = Scene::new(false);
    scene.focus(Some(LENDER));
    scene.click_arrow(FONT, "chevron");
    scene.click_arrow(SIZE, "presets");
    assert_eq!(scene.focused(), Some(SIZE), "the number field has the focus for its presets");
    scene.key(Key::ArrowDown);
    scene.key(Key::Enter);
    assert_eq!((scene.held.borrow().size, scene.focused()), (Some(24.0), Some(LENDER)));
}

/// A lender that went away while the list was open gets nothing back, and neither does any other control.
#[trial]
fn a_lender_that_is_gone_leaves_the_focus_nowhere() {
    let mut scene = Scene::new(false);
    scene.focus(Some(LENDER));
    scene.click_arrow(FONT, "chevron");
    scene.held.borrow_mut().lender = false;
    scene.fixture.settle();
    scene.click_text("Georgia");
    assert_eq!((scene.font().as_str(), scene.focused()), ("Georgia", None));
}

/// A letter typed in the same frame as the click that picks, or in the next one, is a letter after the pick: the field
/// has lent the focus back by then, also where the letter would match an option.
#[trial]
fn a_letter_right_behind_a_pick_stays_out_of_the_field() {
    for letter in ["v", "a"] {
        for same_frame in [true, false] {
            let mut scene = Scene::new(false);
            scene.click_arrow(FONT, "chevron");
            let at = scene.fixture.by_label("Georgia").expect("the row").center();
            scene.fixture.frame(vec![moved(at)]).frame(vec![press(at)]);
            let typed = Event::Text(letter.to_owned());
            if same_frame {
                scene.fixture.frame(vec![release(at), typed]);
            } else {
                scene.fixture.frame(vec![release(at)]).frame(vec![typed]);
            }
            scene.fixture.settle();
            assert!(!list_open(&mut scene.fixture), "{letter}, in the same frame {same_frame}: the list stays closed");
            scene.click(EMPTY);
            assert_eq!((scene.font().as_str(), scene.focused()), ("Georgia", None), "{letter}, in the same frame {same_frame}");
        }
    }
}

/// A letter in the frame of the key that picks a row is none of the field's: Enter and Tab both take the row.
#[trial]
fn a_letter_right_behind_a_key_that_picks_stays_out_of_the_field() {
    for key in [Key::Enter, Key::Tab] {
        let mut scene = Scene::new(false);
        scene.click_arrow(FONT, "chevron");
        scene.key(Key::ArrowUp);
        let (picks, types) = ([key_press, key_release].map(|event| event(key, Modifiers::NONE)), key_press(Key::V, Modifiers::NONE));
        let typed = [types, Event::Text("v".to_owned()), key_release(Key::V, Modifiers::NONE)];
        scene.fixture.frame(picks.into_iter().chain(typed).collect()).settle();
        assert!(!list_open(&mut scene.fixture), "{key:?}: the list stays closed");
        scene.click(EMPTY);
        assert_eq!((scene.font().as_str(), scene.focused()), ("Georgia", None), "{key:?}");
    }
}

/// A released keyboard goes to nothing: an arrow pressed in the same frame lends the focus to its field, and once the list
/// is closed neither the field nor what had the focus before the release has it. The same with a loan running before.
#[trial]
fn a_field_that_borrows_a_released_focus_gives_it_back_to_none() {
    for first in [None, Some(SIZE)] {
        let mut scene = Scene::new(false);
        scene.focus(Some(LENDER));
        if let Some(first) = first {
            scene.click_arrow(first, "presets");
        }
        assert_eq!(scene.focused(), first.or(Some(LENDER)), "{first:?}: what the release takes the focus from");
        let arrow = scene.fixture.part_rect(scene.id(FONT), PartKey::new("chevron")).expect("the arrow").center();
        scene.fixture.frame(vec![moved(arrow)]);
        release_keyboard(scene.fixture.ctx());
        scene.fixture.frame(vec![press(arrow)]).frame(vec![release(arrow)]).settle();
        assert!(list_open(&mut scene.fixture), "{first:?}: the list is open");
        assert_eq!(scene.focused(), Some(FONT), "{first:?}: the field has the focus while its list is open");
        scene.key(Key::Escape);
        assert_eq!(scene.focused(), None, "{first:?}");
    }
}

/// How the number field of [`sized`] takes typed text, and how its host takes values.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Sizes {
    Plain,
    OnCommit,
    CommitTyped,
    /// A plain field whose host applies only what is committed.
    HostCommits,
}

/// The number the host of [`sized`] gives its choice "Auto".
const AUTO: f64 = 14.0;

/// A number field with the presets 8, 12, 24 and "Auto" over `value`, and its id.
fn sized(value: &Rc<RefCell<Mixed<Option<f64>>>>, sizes: Sizes) -> (Fixture, Id) {
    let (held, id) = (Rc::clone(value), Rc::new(Cell::new(Id::NULL)));
    let shown = Rc::clone(&id);
    let mut fixture = Fixture::new(move |ui| {
        let presets = [8.0, 12.0, 24.0].map(|size| Entry::new(NumberPick::Number(size), format!("{size} pt")));
        let presets: Vec<_> = presets.into_iter().chain([Entry::new(NumberPick::Choice(0), "Auto")]).collect();
        let value = &mut *held.borrow_mut();
        let bind = if sizes == Sizes::HostCommits { Bind::given(*value) } else { Bind::bound_mixed(value) };
        let field = NumberField::new("Size", bind).presets(&presets);
        let field = match sizes {
            Sizes::Plain | Sizes::HostCommits => field,
            Sizes::OnCommit => field.applies_on_commit(),
            Sizes::CommitTyped => field.commit_typed(true),
        };
        let out = field.show(ui);
        shown.set(out.response.id);
        if let Some(size) = out.events.committed().filter(|_| sizes == Sizes::HostCommits) {
            *value = Mixed::Same(*size);
        }
        if out.preset == Some(NumberPick::Choice(0)) {
            *value = Mixed::Same(Some(AUTO));
        }
    });
    fixture.settle();
    let id = id.get();
    (fixture, id)
}

/// A preset picked over typed text is the value, however much of the text applied as it was typed and also where the
/// preset is the value the field has already: the text goes, and neither the focus that goes back nor a later Enter
/// commits it.
#[trial]
fn a_preset_picked_over_typed_text_is_the_value() {
    // A plain field applies a number as it is typed. A sum, and any number over a mixed value, waits for the commit, and
    // text that is no number commits nothing.
    let twelve = Mixed::Same(Some(12.0));
    let cases = [
        (twelve, "20", 12.0),
        (twelve, "20", 24.0),
        (twelve, "+8", 12.0),
        (twelve, "6*3", 12.0),
        (twelve, "", 12.0),
        (twelve, "24", 24.0),
        (twelve, "24--", 24.0),
        (Mixed::Mixed, "20", 12.0),
    ];
    for sizes in [Sizes::Plain, Sizes::OnCommit, Sizes::CommitTyped, Sizes::HostCommits] {
        for (before, typed, preset) in &cases {
            for (focused_before, by_keys) in [(false, false), (false, true), (true, false)] {
                // The keys pick the row of the value the field has. A list over a mixed value has no such row, and typed
                // text that applied moves it.
                if by_keys && (*preset != 12.0 || *before == Mixed::Mixed || sizes != Sizes::OnCommit) {
                    continue;
                }
                let case = format!("{sizes:?}, {typed:?} over {before:?}, {preset} picked, by keys {by_keys}, focused before {focused_before}");
                let value = Rc::new(RefCell::new(*before));
                let (mut fixture, field) = sized(&value, sizes);
                if focused_before {
                    request(fixture.ctx(), FocusTarget::Id(field));
                    fixture.settle();
                }
                let arrow = fixture.part_rect(field, PartKey::new("presets")).expect("the field's arrow").center();
                fixture.click_at(arrow).settle();
                fixture.key(Key::A, Modifiers::COMMAND).key(Key::Backspace, Modifiers::NONE).type_text(typed).settle();
                if by_keys {
                    fixture.key(Key::Enter, Modifiers::NONE).settle();
                } else {
                    let row = fixture.by_label(&format!("{preset} pt")).expect("the preset's row").center();
                    fixture.click_at(row).settle();
                }
                assert!(fixture.by_label("8 pt").is_none(), "{case}: the list is closed");
                assert_eq!(*value.borrow(), Mixed::Same(Some(*preset)), "{case}");
                assert_eq!(fixture.focused_stop().map(|(stop, _)| stop), focused_before.then_some(field), "{case}: the focus");
                fixture.key(Key::Enter, Modifiers::NONE).settle();
                fixture.click_at(EMPTY).settle();
                assert_eq!(*value.borrow(), Mixed::Same(Some(*preset)), "{case}: after Enter and a click elsewhere");
            }
        }
    }
}

/// Composes `text` in the focused field, as an input method does before the user confirms it.
fn compose(fixture: &mut Fixture, text: &str) {
    fixture.frame(vec![Event::Ime(ImeEvent::Preedit { text: text.to_owned(), active_range_chars: None })]).settle();
}

/// Text that an input method still composes as a row is picked goes as typed text does, with the field's focus on loan or its
/// own, and so does the commit that the input method makes of it after the pick.
#[trial]
fn a_pick_ends_the_composition_in_the_field() {
    for focused_before in [false, true] {
        for over_all in [false, true] {
            let case = format!("focused before {focused_before}, over the whole text {over_all}");
            let select = |fixture: &mut Fixture| {
                if over_all {
                    fixture.key(Key::A, Modifiers::COMMAND).settle();
                }
            };
            let mut scene = Scene::new(false);
            if focused_before {
                request(scene.fixture.ctx(), FocusTarget::Id(scene.id(FONT)));
                scene.fixture.settle();
            }
            scene.click_arrow(FONT, "chevron");
            select(&mut scene.fixture);
            compose(&mut scene.fixture, "か");
            assert!(list_open(&mut scene.fixture), "{case}: the list stays open");
            scene.click_text("Georgia");
            assert_eq!((scene.font().as_str(), scene.focused()), ("Georgia", focused_before.then_some(FONT)), "{case}");
            scene.fixture.frame(vec![Event::Ime(ImeEvent::Commit("か".to_owned()))]).settle();
            scene.click(EMPTY);
            assert_eq!(scene.font(), "Georgia", "{case}: after the late commit and a click elsewhere");

            let value = Rc::new(RefCell::new(Mixed::Same(Some(12.0))));
            let (mut fixture, field) = sized(&value, Sizes::Plain);
            if focused_before {
                request(fixture.ctx(), FocusTarget::Id(field));
                fixture.settle();
            }
            let arrow = fixture.part_rect(field, PartKey::new("presets")).expect("the field's arrow").center();
            fixture.click_at(arrow).settle();
            select(&mut fixture);
            compose(&mut fixture, "99");
            let row = fixture.by_label("24 pt").expect("the preset's row").center();
            fixture.click_at(row).settle();
            fixture.click_at(EMPTY).settle();
            assert_eq!(*value.borrow(), Mixed::Same(Some(24.0)), "{case}: the number");
        }
    }
}

/// The commit an input method makes of the composing text in the frame right behind the click that picks stays out of a
/// field that keeps the focus.
#[trial]
fn a_commit_right_behind_a_pick_stays_out_of_the_field() {
    let mut scene = Scene::new(false);
    request(scene.fixture.ctx(), FocusTarget::Id(scene.id(FONT)));
    scene.fixture.settle();
    scene.click_arrow(FONT, "chevron");
    compose(&mut scene.fixture, "か");
    let row = scene.fixture.by_label("Georgia").expect("the option's row").center();
    scene.fixture.frame(vec![moved(row)]).frame(vec![press(row)]).frame(vec![release(row)]);
    scene.fixture.frame(vec![Event::Ime(ImeEvent::Commit("か".to_owned()))]).settle();
    assert_eq!((scene.font().as_str(), scene.focused()), ("Georgia", Some(FONT)));
    scene.click(EMPTY);
    assert_eq!(scene.font(), "Georgia", "after a click elsewhere");
}

/// Input in the frame after a pick over typed text finds the picked value in a field that had the focus already: Enter
/// commits nothing of the old text, and a letter starts new typing.
#[trial]
fn input_right_after_a_pick_finds_the_picked_value() {
    for (typed, preset, then, committed) in [("+8", "12 pt", None, 12.0), ("20", "24 pt", Some("5"), 245.0)] {
        let value = Rc::new(RefCell::new(Mixed::Same(Some(12.0))));
        let (mut fixture, field) = sized(&value, Sizes::Plain);
        request(fixture.ctx(), FocusTarget::Id(field));
        fixture.settle();
        let arrow = fixture.part_rect(field, PartKey::new("presets")).expect("the field's arrow").center();
        fixture.click_at(arrow).settle();
        fixture.key(Key::A, Modifiers::COMMAND).type_text(typed).settle();
        let row = fixture.by_label(preset).expect("the preset's row").center();
        fixture.frame(vec![moved(row)]).frame(vec![press(row)]).frame(vec![release(row)]);
        if let Some(text) = then {
            fixture.frame(vec![Event::Text(text.to_owned())]).settle();
            let texts: Vec<_> = fixture.texts().iter().map(|shown| shown.text.clone()).collect();
            assert!(texts.iter().any(|shown| *shown == committed.to_string()), "{typed:?}: {text:?} goes behind the pick: {texts:?}");
        }
        fixture.frame(vec![key_press(Key::Enter, Modifiers::NONE), key_release(Key::Enter, Modifiers::NONE)]).settle();
        assert_eq!(*value.borrow(), Mixed::Same(Some(committed)), "{typed:?}: after Enter");
    }
}

/// A preset that no number stands for, whose value the host gives, ends the typing too: nothing of the text comes back over
/// the host's value.
#[trial]
fn a_choice_picked_over_typed_text_leaves_the_hosts_value() {
    for typed in ["20", "+8", "14"] {
        let value = Rc::new(RefCell::new(Mixed::Same(Some(12.0))));
        let (mut fixture, field) = sized(&value, Sizes::Plain);
        let arrow = fixture.part_rect(field, PartKey::new("presets")).expect("the field's arrow").center();
        fixture.click_at(arrow).settle();
        fixture.key(Key::A, Modifiers::COMMAND).type_text(typed).settle();
        let row = fixture.by_label("Auto").expect("the choice's row").center();
        fixture.click_at(row).settle();
        assert_eq!((*value.borrow(), fixture.focused_stop()), (Mixed::Same(Some(AUTO)), None), "{typed:?}");
        fixture.click_at(EMPTY).settle();
        assert_eq!(*value.borrow(), Mixed::Same(Some(AUTO)), "{typed:?}: after a click elsewhere");
    }
}

/// The option picked over typed text is the text, also where the field had it before the typing and its host applies only
/// what is committed.
#[trial]
fn an_option_picked_over_typed_text_is_the_text() {
    for host_commits in [false, true] {
        for typed in ["Ari", "arial", "Arial", "G"] {
            let (held, id) = (Rc::new(RefCell::new("Arial".to_owned())), Rc::new(Cell::new(Id::NULL)));
            let commits = Rc::new(Cell::new(0));
            let (font, shown, counted) = (Rc::clone(&held), Rc::clone(&id), Rc::clone(&commits));
            let mut fixture = Fixture::new(move |ui| {
                let options = FAMILIES.map(|family| Entry::new(family.to_owned(), family));
                let font = &mut *font.borrow_mut();
                let bind = if host_commits { Bind::given(font.clone()) } else { Bind::bound(font) };
                let out = ComboBox::new("Font", bind, &options).show(ui);
                shown.set(out.edit.response.id);
                if let Some(committed) = out.edit.events.committed() {
                    counted.set(counted.get() + 1);
                    if host_commits {
                        font.clone_from(committed);
                    }
                }
            });
            fixture.settle();
            let picked = if typed == "G" { "Georgia" } else { "Arial" };
            let case = format!("{typed:?}, the host takes commits only: {host_commits}");
            let arrow = fixture.part_rect(id.get(), PartKey::new("chevron")).expect("the field's arrow").center();
            fixture.click_at(arrow).settle();
            fixture.key(Key::A, Modifiers::COMMAND).type_text(typed).settle();
            assert!(list_open(&mut fixture), "{case}: the list is open");
            let row = fixture.by_label(picked).expect("the option's row").center();
            fixture.click_at(row).settle();
            assert_eq!((held.borrow().as_str(), fixture.focused_stop()), (picked, None), "{case}");
            fixture.click_at(EMPTY).settle();
            assert_eq!((held.borrow().as_str(), commits.get()), (picked, 1), "{case}: after a click elsewhere, with one commit");
        }
    }
}

/// A text field that lent its focus gets it back with its caret where it was, so typing goes on there.
#[trial]
fn a_text_field_gets_its_caret_back() {
    let mut scene = Scene::new(false);
    scene.focus(Some(NOTE));
    scene.type_text("abc");
    scene.key(Key::ArrowLeft);
    scene.click_arrow(FONT, "chevron");
    scene.key(Key::Escape);
    scene.type_text("X");
    assert_eq!((scene.held.borrow().note.as_str(), scene.focused()), ("abXc", Some(NOTE)));
}

/// A number field that lends its focus ends its typing, as when another field is pressed: a number is applied, and text
/// that is none leaves the value as it was.
#[trial]
fn a_lending_number_field_ends_its_draft() {
    for (typed, size) in [("36", 36.0), ("abc", 12.0)] {
        let mut scene = Scene::new(false);
        scene.focus(Some(SIZE));
        scene.type_text(typed);
        scene.click_arrow(FONT, "chevron");
        assert_eq!((scene.focused(), scene.held.borrow().size), (Some(FONT), Some(size)), "{typed}: with the list open");
        scene.click_text("Georgia");
        assert_eq!((scene.focused(), scene.held.borrow().size), (Some(SIZE), Some(size)), "{typed}: after the pick");
    }
}

/// A text stop that keeps its focus and its draft from presses in a panel lends nothing, to a press or to an assistive
/// technology's click.
#[trial]
fn a_stop_that_holds_its_draft_lends_nothing() {
    for by_access in [false, true] {
        let mut scene = Scene::new(false);
        scene.focus(Some(ZOOM));
        if by_access {
            scene.access_arrow(AccessActionKind::Click);
        } else {
            scene.click_arrow(FONT, "chevron");
        }
        assert!(list_open(&mut scene.fixture), "by access {by_access}: the arrow opens the list");
        assert_eq!(scene.focused(), Some(ZOOM), "by access {by_access}");
    }
}

/// An assistive technology that opens the list with the arrow's Click or Expand lends the field the focus too.
#[trial]
fn an_access_request_on_the_arrow_lends_the_focus() {
    for kind in [AccessActionKind::Click, AccessActionKind::Expand] {
        let mut scene = Scene::new(false);
        scene.focus(Some(LENDER));
        scene.access_arrow(kind);
        assert!(list_open(&mut scene.fixture), "{kind:?} opens the list");
        scene.key(Key::ArrowUp);
        scene.key(Key::Enter);
        assert_eq!((scene.font().as_str(), scene.focused()), ("Georgia", Some(LENDER)), "{kind:?}");
    }
}

/// A popover that leaves the focus on its opener stays open when a field inside it gives the focus back there.
#[trial]
fn a_popover_stays_open_when_its_field_gives_the_focus_back() {
    for (how, close, font) in CLOSES.into_iter().filter(|(how, ..)| *how != "a click beside it") {
        let mut scene = Scene::new(true);
        scene.focus(Some(LENDER));
        scene.held.borrow_mut().popover = true;
        scene.fixture.settle();
        scene.click_arrow(FONT, "chevron");
        assert_eq!(scene.focused(), Some(FONT), "{how}: the field has the focus");
        close(&mut scene);
        scene.fixture.settle();
        assert!(scene.held.borrow().popover, "{how}: the popover stays open");
        assert_eq!((scene.font().as_str(), scene.focused()), (font, Some(LENDER)), "{how}");
    }
}

/// A click beside a popover closes it and the list in it, and the focus goes back to where it was outside the popover, not
/// to the popover's opener.
#[trial]
fn a_click_beside_a_popover_gives_the_focus_back() {
    for lender in [None, Some(NOTE)] {
        let mut scene = Scene::new(true);
        scene.focus(lender);
        scene.held.borrow_mut().popover = true;
        scene.fixture.settle();
        scene.click_arrow(FONT, "chevron");
        assert_eq!(scene.focused(), Some(FONT), "{lender:?}: the field has the focus");
        scene.click(EMPTY);
        assert!(!list_open(&mut scene.fixture), "{lender:?}: the click closes the list");
        assert_eq!(scene.focused(), lender, "{lender:?}");
    }
}

/// A borrowed focus is none a popover had: after the loan, a focus that moves outside it does not close the popover.
#[trial]
fn a_popover_forgets_a_borrowed_focus() {
    let mut scene = Scene::new(true);
    scene.held.borrow_mut().popover = true;
    scene.fixture.settle();
    scene.click_arrow(FONT, "chevron");
    scene.key(Key::Escape);
    assert_eq!((scene.focused(), scene.held.borrow().popover), (None, true), "the list closes, the popover stays");
    request(scene.fixture.ctx(), FocusTarget::Id(scene.id(NOTE)));
    scene.fixture.settle();
    assert_eq!((scene.focused(), scene.held.borrow().popover), (Some(NOTE), true));
}

/// A layer that takes the focus while it is on loan, opened by the app in the pass of a pick or while the list is open,
/// gives it back to where it was before the press on the arrow, not to the field.
#[trial]
fn a_layer_that_opens_during_the_loan_gives_the_focus_back_to_the_lender() {
    for lender in [None, Some(NOTE)] {
        for by_pick in [true, false] {
            let mut scene = Scene::new(false);
            scene.focus(lender);
            scene.click_arrow(FONT, "chevron");
            if by_pick {
                scene.held.borrow_mut().alert_on_pick = true;
                scene.click_text("Georgia");
            } else {
                scene.held.borrow_mut().alert = true;
                scene.fixture.settle();
            }
            assert!(scene.held.borrow().alert, "{lender:?}, by a pick {by_pick}: the popover is open");
            assert!(!list_open(&mut scene.fixture), "{lender:?}, by a pick {by_pick}: the list is closed");
            scene.key(Key::Escape);
            assert!(!scene.held.borrow().alert, "{lender:?}, by a pick {by_pick}: Escape closes the popover");
            assert_eq!(scene.focused(), lender, "{lender:?}, by a pick {by_pick}");
        }
    }
}

/// What the field holds when something else takes the focus from it: its name, how it comes there and whether it is typed.
type Hold = (&'static str, fn(&mut Scene), bool);

const HOLDS: [Hold; 4] = [
    ("the open list", |_| {}, false),
    ("text the keys put in", |scene| scene.key(Key::ArrowUp), false),
    ("typed text", |scene| scene.type_text("xyz"), true),
    (
        "text typed behind the keys'",
        |scene| {
            scene.key(Key::ArrowUp);
            scene.type_text("xyz");
        },
        true,
    ),
];

/// What takes the focus from the field: its name, how it takes it and how it goes away.
type Taker = (&'static str, fn(&mut Scene), fn(&mut Scene));

fn enter_panel(scene: &mut Scene, policy: FocusPolicy) {
    scene.held.borrow_mut().panel = Some(policy.restore(true));
    scene.fixture.settle();
    request(scene.fixture.ctx(), FocusTarget::Id(scene.id(PANEL)));
    scene.fixture.settle();
    assert_eq!(scene.focused(), Some(PANEL));
}

fn close_panel(scene: &mut Scene) {
    scene.held.borrow_mut().panel = None;
    scene.fixture.settle();
}

fn bar(scene: &mut Scene, takes: bool) {
    scene.held.borrow_mut().bar = Some(takes);
    scene.fixture.settle();
}

const TAKERS: [Taker; 5] = [
    (
        "a popover that keeps Tab inside",
        |scene| {
            scene.held.borrow_mut().alert = true;
            scene.fixture.settle();
        },
        |scene| scene.key(Key::Escape),
    ),
    ("a floating panel", |scene| enter_panel(scene, FocusPolicy::PANE), close_panel),
    ("a panel the keyboard opens", |scene| enter_panel(scene, FocusPolicy::PANE.initial(Initial::KeyboardControl)), close_panel),
    ("a layer that Tab reaches", |scene| enter_panel(scene, FocusPolicy::TAB_LAYER), close_panel),
    ("a menu bar", |scene| bar(scene, true), |scene| bar(scene, false)),
];

/// Whatever takes the focus during the loan gives it back to the lender, or to none, and to the field only where that
/// holds typed text.
#[trial]
fn what_takes_a_borrowed_focus_gives_it_back_to_the_lender() {
    let mut wrong = Vec::new();
    for (taker, take, go) in TAKERS {
        for (holds, hold, typed) in HOLDS {
            for lender in [None, Some(NOTE)] {
                let what = format!("{taker}, {holds}, {lender:?}");
                let mut scene = Scene::new(false);
                scene.focus(lender);
                scene.click_arrow(FONT, "chevron");
                hold(&mut scene);
                assert_eq!(scene.focused(), Some(FONT), "{what}: the field has the focus");
                take(&mut scene);
                go(&mut scene);
                assert!(!scene.held.borrow().alert, "{what}: the popover is closed");
                // A bar that took the keyboard from nothing has nothing to give it back to, and keeps it.
                let nothing = if taker == "a menu bar" { Some(LENDER) } else { None };
                let back = if typed { Some(FONT) } else { lender.or(nothing) };
                let now = scene.focused();
                if now != back {
                    wrong.push(format!("{what}: {now:?}, not {back:?}"));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// A popover that opens in the pass of the Enter that takes the typed text gives the focus to the lender: the typing is over.
#[trial]
fn a_popover_opened_by_the_end_of_the_typing_gives_the_focus_back_to_the_lender() {
    for lender in [None, Some(NOTE)] {
        let mut scene = Scene::new(false);
        scene.focus(lender);
        scene.click_arrow(FONT, "chevron");
        scene.type_text("xyz");
        scene.held.borrow_mut().alert_on_pick = true;
        scene.key(Key::Enter);
        assert!(scene.held.borrow().alert, "{lender:?}: the popover is open");
        scene.key(Key::Escape);
        assert_eq!((scene.font().as_str(), scene.focused()), ("Arialxyz", lender), "{lender:?}");
    }
}

/// A second arrow, in a panel, leaves the panel the opener it had, not the field of the first arrow.
#[trial]
fn a_panel_entered_by_a_second_loan_does_not_return_to_the_first_field() {
    let mut scene = Scene::new(false);
    scene.held.borrow_mut().size_in = SizeIn::Panel;
    scene.fixture.settle();
    scene.click_arrow(FONT, "chevron");
    scene.click_arrow(SIZE, "presets");
    scene.key(Key::Escape);
    assert_eq!(scene.focused(), None, "the loan is over");
    request(scene.fixture.ctx(), FocusTarget::Id(scene.id(PANEL)));
    scene.fixture.settle();
    assert_eq!(scene.focused(), Some(PANEL));
    scene.held.borrow_mut().size_in = SizeIn::Closed;
    scene.fixture.settle();
    assert_eq!(scene.focused(), None);
}

/// Where the press on the arrow closes the popover the lender is in, the focus goes where the popover gives it back to.
#[trial]
fn a_lender_in_a_popover_the_press_closes_hands_the_loan_to_its_opener() {
    let mut scene = Scene::new(false);
    scene.focus(Some(NOTE));
    scene.held.borrow_mut().alert = true;
    scene.fixture.settle();
    scene.click_arrow(FONT, "chevron");
    assert!(!scene.held.borrow().alert, "the press closes the popover");
    assert!(list_open(&mut scene.fixture), "and opens the list");
    assert_eq!(scene.focused(), Some(FONT));
    // The popover's exit is over, and it is no longer shown.
    scene.fixture.advance(2.0).settle();
    scene.fixture.settle();
    scene.key(Key::Escape);
    assert_eq!(scene.focused(), Some(NOTE));
}

/// A stop that holds its draft lends nothing either where an app hangs a list of its own from it.
#[trial]
fn a_stop_that_holds_its_draft_lends_nothing_under_an_apps_list() {
    let mut scene = Scene::new(false);
    scene.focus(Some(ZOOM));
    scene.held.borrow_mut().zoom_list = true;
    scene.fixture.settle();
    assert_eq!(scene.focused(), Some(ZOOM), "the app's list leaves the focus on the zoom field");
    scene.click_arrow(FONT, "chevron");
    assert_eq!(scene.focused(), Some(ZOOM));
}

/// Tab goes from a button into the fields of the popover it opened, also after one of them had the focus on loan.
#[trial]
fn tab_enters_the_openers_popover_after_a_loan() {
    for borrows in [false, true] {
        let mut scene = Scene::with(Some(Initial::Control));
        scene.focus(Some(LENDER));
        scene.held.borrow_mut().popover = true;
        scene.fixture.settle();
        if borrows {
            scene.click_arrow(FONT, "chevron");
            scene.key(Key::Escape);
        }
        assert_eq!(scene.focused(), Some(LENDER), "borrows {borrows}");
        scene.key(Key::Tab);
        assert_eq!(scene.focused(), Some(FONT), "borrows {borrows}");
    }
}

/// The repeats of an Enter that ended the typing in the field are none of the lender's: a button is not pressed by them.
#[trial]
fn a_held_enter_that_ends_the_typing_presses_no_lender() {
    let mut scene = Scene::new(false);
    scene.focus(Some(LENDER));
    scene.click_arrow(FONT, "chevron");
    scene.type_text("xyz");
    scene.fixture.frame(vec![key_press(Key::Enter, Modifiers::NONE)]);
    for _ in 0..4 {
        scene.fixture.frame(vec![key_repeat(Key::Enter, Modifiers::NONE)]);
    }
    scene.fixture.frame(vec![key_release(Key::Enter, Modifiers::NONE)]).settle();
    assert_eq!((scene.font().as_str(), scene.focused()), ("Arialxyz", Some(LENDER)));
    assert_eq!(scene.held.borrow().lender_clicks, 0, "the held Enter presses nothing");
    scene.key(Key::Enter);
    assert_eq!(scene.held.borrow().lender_clicks, 1, "a fresh one does");
}

/// Text an input method commits in the frame of the pick is none of the field's.
#[trial]
fn an_input_methods_text_behind_a_pick_stays_out_of_the_field() {
    let mut scene = Scene::new(false);
    scene.click_arrow(FONT, "chevron");
    let at = scene.fixture.by_label("Georgia").expect("the row").center();
    scene.fixture.frame(vec![moved(at)]).frame(vec![press(at)]);
    scene.fixture.frame(vec![release(at), Event::Ime(ImeEvent::Commit("v".to_owned()))]).settle();
    scene.click(EMPTY);
    assert_eq!((scene.font().as_str(), scene.focused()), ("Georgia", None));
}

/// A field in a table's cell that goes away while its list is open gives the focus back to the lender, not to the table.
#[trial]
fn a_field_that_leaves_its_row_gives_the_focus_back() {
    use craft_behavior::{ColumnKey, ColumnWidth, keyed};
    use craft_ui::contract::{ColumnSpec, ShowCollection as _};
    use craft_ui::list::ListRow;
    use craft_ui::table::Table;
    use egui::Vec2;
    const SIZES: ColumnKey = ColumnKey::new("size");
    let shown = Rc::new(RefCell::new((true, [Id::NULL; 2])));
    let held = Rc::clone(&shown);
    let mut fixture = Fixture::new(move |ui| {
        let (with_field, ids) = &mut *held.borrow_mut();
        let (with_field, field) = (*with_field, Rc::new(RefCell::new(ids[1])));
        ids[0] = Button::new("Lender").show(ui).id;
        let columns = vec![ColumnSpec::new(SIZES, "Size", ColumnWidth::fill(1.0))];
        let presets = [8.0, 24.0].map(|size| Entry::new(NumberPick::Number(size), format!("{size} pt")));
        let source = keyed(&[0_usize], |key: &usize| *key);
        let cell = Rc::clone(&field);
        Table::<usize>::new("Styles", columns).show_items(ui, &source, &mut |_, icx| {
            let row = ListRow::new("Caption").cells(icx.cells());
            if !with_field {
                return row;
            }
            let cell = Rc::clone(&cell);
            let size = NumberField::new("Size", Bind::given(Some(12.0))).presets(&presets);
            row.cell_field(SIZES, size, move |out| *cell.borrow_mut() = out.edit.response.id)
        });
        ids[1] = *field.borrow();
    });
    fixture.room(Vec2::new(400.0, 300.0)).settle();
    let [lender, field] = shown.borrow().1;
    request(fixture.ctx(), FocusTarget::Id(lender));
    fixture.settle();
    let arrow = fixture.part_rect(field, PartKey::new("presets")).expect("the field's arrow").center();
    fixture.click_at(arrow).settle();
    assert_eq!(fixture.focused_stop().map(|(id, _)| id), Some(field), "the field has the focus");
    shown.borrow_mut().0 = false;
    fixture.settle();
    assert_eq!(fixture.focused_stop().map(|(id, _)| id), Some(lender));
}

/// A step half of a field that applies on commit sets the value at once while the field has the focus only for its open
/// list, as without the focus: nobody edits the field. With text typed in it, the step changes the text, which waits for
/// Enter.
#[trial]
fn a_step_on_a_borrowing_field_applies_at_once() {
    // The first Escape closes the list, whose Enter would pick a row.
    let ends: [(&str, f64, &[Key], f64); 2] = [("", 13.0, &[Key::Escape], 13.0), ("20", 12.0, &[Key::Escape, Key::Enter], 21.0)];
    for (typed, stepped, keys, size) in ends {
        let held = Rc::new(RefCell::new((Some(12.0), Id::NULL)));
        let shown = Rc::clone(&held);
        let mut fixture = Fixture::new(move |ui| {
            let (size, id) = &mut *shown.borrow_mut();
            let presets = [8.0, 24.0].map(|size| Entry::new(NumberPick::Number(size), format!("{size} pt")));
            let field = NumberField::new("Size", Bind::bound(size)).presets(&presets).applies_on_commit().step_arrows(StepArrows::Trailing);
            *id = field.show(ui).response.id;
        });
        fixture.settle();
        let field = held.borrow().1;
        let arrow = fixture.part_rect(field, PartKey::new("presets")).expect("the field's arrow").center();
        fixture.click_at(arrow).settle();
        assert_eq!(fixture.focused_stop().map(|(id, _)| id), Some(field), "{typed:?}: the field has the focus on loan");
        if !typed.is_empty() {
            fixture.key(Key::A, Modifiers::COMMAND).type_text(typed).settle();
        }
        let up = fixture.part_rect(field, NumberField::STEP_UP).expect("the upper step half").center();
        fixture.click_at(up).settle();
        assert_eq!(held.borrow().0, Some(stepped), "{typed:?}: after the step");
        for key in keys {
            fixture.key(*key, Modifiers::NONE).settle();
        }
        assert_eq!((held.borrow().0, fixture.focused_stop()), (Some(size), None), "{typed:?}: after {keys:?}");
    }
}

/// The repeats of a key held since before the press on the arrow, such as the Space of the Hand or the arrow key of a nudge,
/// reach neither the field nor its list: the text and the lead row stay, the list stays open, and the focus goes back once
/// it is closed. A fresh press of the key is the field's.
#[trial]
fn a_key_held_from_before_the_press_reaches_neither_the_field_nor_its_list() {
    let keys = [
        (Key::Space, " "),
        (Key::V, "v"),
        (Key::Backspace, ""),
        (Key::Delete, ""),
        (Key::ArrowDown, ""),
        (Key::ArrowUp, ""),
        (Key::PageUp, ""),
        (Key::Home, ""),
        (Key::Enter, ""),
        (Key::Tab, ""),
    ];
    for (key, text) in keys {
        let mut scene = Scene::new(false);
        let down = |event: Event| {
            let typed = (!text.is_empty()).then(|| Event::Text(text.to_owned()));
            std::iter::once(event).chain(typed).collect::<Vec<_>>()
        };
        scene.fixture.frame(down(key_press(key, Modifiers::NONE)));
        let lender = scene.focused();
        scene.click_arrow(FONT, "chevron");
        for _ in 0..4 {
            scene.fixture.frame(down(key_repeat(key, Modifiers::NONE)));
        }
        assert_eq!((scene.font().as_str(), scene.focused()), ("Arial", Some(FONT)), "{key:?}: with its repeats");
        assert!(list_open(&mut scene.fixture), "{key:?}: the list is open");
        scene.fixture.frame(vec![key_release(key, Modifiers::NONE)]).settle();
        scene.type_text("v");
        assert_eq!(scene.font(), "Arialv", "{key:?}: the field's text and its caret are as they were");
        scene.key(Key::Backspace);
        assert_eq!(scene.font(), "Arial", "{key:?}: a fresh Backspace is the field's");
        for _ in 0..2 {
            scene.key(Key::Escape);
        }
        assert_eq!((scene.font().as_str(), scene.focused()), ("Arial", lender), "{key:?}: after Escape");
    }
}

/// A Backspace or Delete held since before the press on the arrow of a number field, which selects its text as it gets the
/// focus, leaves the number.
#[trial]
fn a_delete_held_from_before_the_press_leaves_the_number() {
    for key in [Key::Backspace, Key::Delete] {
        let mut scene = Scene::new(false);
        scene.fixture.frame(vec![key_press(key, Modifiers::NONE)]);
        scene.click_arrow(SIZE, "presets");
        for _ in 0..3 {
            scene.fixture.frame(vec![key_repeat(key, Modifiers::NONE)]);
        }
        scene.fixture.frame(vec![key_release(key, Modifiers::NONE)]);
        scene.click(EMPTY);
        assert_eq!((scene.held.borrow().size, scene.focused()), (Some(12.0), None), "{key:?}");
    }
}

/// A key held in the list past a pick with the mouse is not for the control that gets the focus back.
#[trial]
fn a_key_held_past_the_end_of_the_list_leaves_the_lender() {
    let mut scene = Scene::new(false);
    scene.focus(Some(SIZE));
    scene.click_arrow(FONT, "chevron");
    scene.fixture.frame(vec![key_press(Key::ArrowUp, Modifiers::NONE)]);
    scene.click_text("Georgia");
    assert_eq!((scene.font().as_str(), scene.focused()), ("Georgia", Some(SIZE)), "the pick gives the focus back");
    for _ in 0..3 {
        scene.fixture.frame(vec![key_repeat(Key::ArrowUp, Modifiers::NONE)]);
    }
    assert_eq!(scene.held.borrow().size, Some(12.0), "the repeats step no number");
    scene.fixture.frame(vec![key_release(Key::ArrowUp, Modifiers::NONE)]);
    scene.key(Key::ArrowUp);
    assert_eq!(scene.held.borrow().size, Some(13.0), "a fresh press does");
}

/// The chord of a command that repeats while it is held, such as Zoom In, goes on over the press on the arrow.
#[trial]
fn a_held_commands_chord_repeats_over_the_press() {
    let mut scene = Scene::new(false);
    let mut root = RootEnv::new();
    root.shortcuts_repeat = true;
    scene.fixture.root(root);
    let zoom = CommandDef::new("arrowTrial.zoom", "Zoom In", Scope::app()).with_default(Binding::parse("Cmd+J").expect("the trial's chord parses"));
    scene.fixture.commands(CommandInput::new().catalog(AppCatalog::new(vec![zoom], 1).expect("the trial's catalog is taken")));
    scene.fixture.settle();
    scene.fixture.hold(Modifiers::COMMAND).frame_held(vec![key_press(Key::J, Modifiers::COMMAND)]);
    let arrow = scene.fixture.part_rect(scene.id(FONT), PartKey::new("chevron")).expect("the arrow").center();
    for event in [moved(arrow), press(arrow), release(arrow)] {
        scene.fixture.frame_held(vec![event]);
    }
    assert_eq!(scene.focused(), Some(FONT), "the field has the focus on loan");
    take_output(scene.fixture.ctx());
    let mut phases = Vec::new();
    for _ in 0..2 {
        scene.fixture.frame_held(vec![key_repeat(Key::J, Modifiers::COMMAND)]);
        phases.extend(take_output(scene.fixture.ctx()).fired.into_iter().map(|fired| fired.phase));
    }
    assert_eq!(phases, [FirePhase::Repeat, FirePhase::Repeat]);
    assert_eq!(scene.font(), "Arial");
}

/// Holds `key` with Ctrl on Windows, presses the arrow of the field `of` and repeats the key; `then` comes behind each press.
fn hold_ctrl_over_the_arrow(scene: &mut Scene, key: Key, then: Option<&Event>, (of, part): (usize, &'static str)) {
    let ctrl = Modifiers::CTRL | Modifiers::COMMAND;
    let with = |event: Event| std::iter::once(event).chain(then.cloned()).collect::<Vec<_>>();
    scene.fixture.hold(ctrl).frame_held(with(key_press(key, ctrl)));
    let arrow = scene.fixture.part_rect(scene.id(of), PartKey::new(part)).expect("the arrow").center();
    for event in [moved(arrow), press(arrow), release(arrow)] {
        scene.fixture.frame_held(vec![event]);
    }
    assert_eq!(scene.focused(), Some(of), "{key:?}: the field has the focus on loan");
    for _ in 0..3 {
        scene.fixture.frame_held(with(key_repeat(key, ctrl)));
    }
    scene.fixture.frame_held(vec![key_release(key, ctrl)]);
    scene.fixture.hold(Modifiers::NONE).settle();
}

/// A held chord that the app runs itself edits nothing in the field, though a text field deletes with it: the app's command
/// was pressed before the field had the focus.
#[trial]
fn a_held_chord_of_an_apps_own_command_edits_nothing() {
    for (key, name) in [
        (Key::H, "Cmd+H"),
        (Key::K, "Cmd+K"),
        (Key::U, "Cmd+U"),
        (Key::W, "Cmd+W"),
        (Key::ArrowLeft, "Cmd+Left"),
        (Key::Home, "Cmd+Home"),
        (Key::Backspace, "Cmd+Backspace"),
        (Key::Delete, "Cmd+Delete"),
    ] {
        let mut scene = Scene::new(false);
        scene.fixture.os(Os::Windows);
        let own = CommandDef::new("arrowTrial.own", "Own", Scope::app())
            .with_default(Binding::parse(name).expect("the trial's chord parses"))
            .with_dispatch(Dispatch::App);
        scene.fixture.commands(CommandInput::new().catalog(AppCatalog::new(vec![own], 1).expect("the trial's catalog is taken")));
        scene.fixture.settle();
        hold_ctrl_over_the_arrow(&mut scene, key, None, (FONT, "chevron"));
        scene.type_text("v");
        assert_eq!(scene.font(), "Arialv", "{name}: the field's text and its caret are as they were");
        for _ in 0..2 {
            scene.key(Key::Escape);
        }
        assert_eq!((scene.font().as_str(), scene.focused()), ("Arial", None), "{name}: after Escape");
        hold_ctrl_over_the_arrow(&mut scene, key, None, (SIZE, "presets"));
        scene.click(EMPTY);
        assert_eq!((scene.held.borrow().size, scene.focused()), (Some(12.0), None), "{name}: the number");
    }
}

/// The web sends a clipboard event behind each repeat of a held Ctrl+V or Ctrl+X: none reaches the field. A fresh Ctrl+V
/// pastes into it.
#[trial]
fn a_held_clipboard_chord_edits_nothing() {
    let paste = Event::Paste("7".to_owned());
    for (key, event) in [(Key::X, Event::Cut), (Key::V, paste.clone())] {
        let mut scene = Scene::new(false);
        scene.fixture.os(Os::Windows);
        hold_ctrl_over_the_arrow(&mut scene, key, Some(&event), (SIZE, "presets"));
        scene.click(EMPTY);
        assert_eq!((scene.held.borrow().size, scene.focused()), (Some(12.0), None), "{key:?}: the number");
        hold_ctrl_over_the_arrow(&mut scene, key, Some(&event), (FONT, "chevron"));
        assert_eq!(scene.font(), "Arial", "{key:?}: the font");
        let ctrl = Modifiers::CTRL | Modifiers::COMMAND;
        scene.fixture.hold(ctrl).frame_held(vec![key_press(Key::V, ctrl), paste.clone()]);
        scene.fixture.frame_held(vec![key_release(Key::V, ctrl)]);
        scene.fixture.hold(Modifiers::NONE).settle();
        assert_eq!(scene.font(), "Arial7", "{key:?}: a fresh Ctrl+V is the field's");
    }
}

/// A browser on a Mac sends no release of the V of Cmd+V. A later paste from the browser's menu, which comes without a key,
/// still reaches the field that has the focus on loan, and the lender after it.
#[trial]
fn a_menu_paste_after_cmd_v_in_a_mac_browser_reaches_the_field() {
    let mut frames = Frames::uninstalled();
    let mut spec = install_spec();
    spec.shell_info = ShellInfo::default().os(Os::Mac).runtime(Runtime::Web).caps(Caps::web());
    craft_ui::install(&frames.ctx, spec).expect("the runtime installs");
    let held = Rc::new(RefCell::new((String::new(), "Arial".to_owned(), [Rect::NOTHING; 2])));
    let shown = Rc::clone(&held);
    let mut show = move |ui: &mut Ui| {
        let (note, font, at) = &mut *shown.borrow_mut();
        at[0] = TextField::new("Note", Bind::bound(note)).show(ui).response.rect;
        let options = FAMILIES.map(|family| Entry::new(family.to_owned(), family));
        at[1] = ComboBox::new("Font", Bind::bound(font), &options).show(ui).edit.response.rect;
    };
    let text = || (held.borrow().0.clone(), held.borrow().1.clone());
    let paste = |text: &str| Event::Paste(text.to_owned());
    frames.idle(3, &mut show);
    let [note, font] = held.borrow().2;
    let cmd = Modifiers::MAC_CMD | Modifiers::COMMAND;
    let mut send = |frames: &mut Frames, events: Vec<Event>| {
        frames.frame(events, &mut show);
        frames.idle(3, &mut show);
    };
    for event in [moved(note.center()), press(note.center()), release(note.center())] {
        send(&mut frames, vec![event]);
    }
    frames.hold(cmd);
    send(&mut frames, vec![key_press(Key::V, cmd), paste("a")]);
    frames.hold(Modifiers::NONE);
    send(&mut frames, vec![]);
    assert_eq!(text(), ("a".to_owned(), "Arial".to_owned()), "Cmd+V");
    let arrow = Pos2::new(font.right() - 8.0, font.center().y);
    for event in [moved(arrow), press(arrow), release(arrow), paste("7")] {
        send(&mut frames, vec![event]);
    }
    assert_eq!(text().1, "Arial7", "the field takes the paste");
    for _ in 0..2 {
        send(&mut frames, vec![key_press(Key::Escape, Modifiers::NONE), key_release(Key::Escape, Modifiers::NONE)]);
    }
    send(&mut frames, vec![paste("b")]);
    assert_eq!(text(), ("ab".to_owned(), "Arial".to_owned()), "the lender takes the next one");
}

/// A command whose chord is pressed while the list is open, and which opens a dialog, does not run again in the dialog while
/// the chord is held.
#[trial]
fn a_held_chord_stops_at_the_dialog_its_command_opens() {
    let mut font = "Arial".to_owned();
    let dialog = Rc::new(Cell::new(false));
    let shown = Rc::clone(&dialog);
    let mut fixture = Fixture::new(move |ui| {
        let options = FAMILIES.map(|family| Entry::new(family.to_owned(), family));
        ComboBox::new("Font", Bind::bound(&mut font), &options).show(ui);
        Popover::new("Ask", Bind::given(shown.get())).overlay(|_| Overlay::dialog()).show(ui, |ui, _| {
            Button::new("OK").show(ui);
        });
    });
    let mut root = RootEnv::new();
    root.shortcuts_repeat = true;
    fixture.root(root);
    let ask = CommandDef::new("arrowTrial.ask", "Ask", Scope::app())
        .with_default(Binding::parse("Cmd+J").expect("the trial's chord parses"))
        .with_modal(ModalRule::Always);
    fixture.commands(CommandInput::new().catalog(AppCatalog::new(vec![ask], 1).expect("the trial's catalog is taken")));
    fixture.settle();
    let arrow = fixture.by_label("Options").expect("the arrow's node").center();
    fixture.click_at(arrow).settle();
    assert!(list_open(&mut fixture), "the arrow opens the list");
    take_output(fixture.ctx());
    fixture.hold(Modifiers::COMMAND).frame_held(vec![key_press(Key::J, Modifiers::COMMAND)]);
    let mut phases: Vec<FirePhase> = take_output(fixture.ctx()).fired.into_iter().map(|fired| fired.phase).collect();
    dialog.set(true);
    for _ in 0..3 {
        fixture.frame_held(vec![]);
    }
    assert!(fixture.by_label("OK").is_some(), "the dialog is open");
    for _ in 0..2 {
        fixture.frame_held(vec![key_repeat(Key::J, Modifiers::COMMAND)]);
        phases.extend(take_output(fixture.ctx()).fired.into_iter().map(|fired| fired.phase));
    }
    assert_eq!(phases, [FirePhase::Press]);
}

/// The command of a view that an app shows twice.
#[derive(Clone, Copy, Debug, PartialEq, Eq, CommandSet)]
#[command(prefix = "arrowView", scope = "arrowTrial.view")]
#[non_exhaustive]
pub enum ViewCommand {
    #[command(label = "Flip")]
    Flip,
}

/// A command picked from a menu with nothing focused goes to the view that last had the focus, which a view whose field
/// had it only for its list did not.
#[trial]
fn a_menu_command_after_a_loan_goes_to_the_view_used_before() {
    let mut font = "Arial".to_owned();
    let flipped = Rc::new(RefCell::new(Vec::new()));
    let taken = Rc::clone(&flipped);
    let mut fixture = Fixture::new(move |ui| {
        let options = FAMILIES.map(|family| Entry::new(family.to_owned(), family));
        for view in ["First", "Second", "Third"] {
            Stack::new().command_scope(ViewCommand::SCOPE).id_salt(view).show(ui, |ui, cx| {
                while cx.take_command::<ViewCommand>().is_some() {
                    taken.borrow_mut().push(view);
                }
                TextField::new(view, Bind::bound(&mut String::new())).show(ui);
                if view == "Third" {
                    ComboBox::new("Font", Bind::bound(&mut font), &options).show(ui);
                }
            });
        }
    });
    fixture.settle();
    for _ in 0..2 {
        fixture.key(Key::Tab, Modifiers::NONE).settle();
    }
    fixture.click_at(EMPTY).settle();
    assert_eq!(fixture.focused_stop(), None, "a click on empty space ends the focus");
    let arrow = fixture.by_label("Options").expect("the arrow's node").center();
    fixture.click_at(arrow).settle();
    assert!(list_open(&mut fixture), "the arrow opens the list");
    fixture.key(Key::Escape, Modifiers::NONE).settle();
    assert_eq!(fixture.focused_stop(), None, "the loan is over");
    fire(fixture.ctx(), ViewCommand::Flip, FireSource::Menu);
    fixture.settle();
    assert_eq!(*flipped.borrow(), ["Second"]);
}

thread_local! {
    /// What the view of [`a_settled_view_learns_where_a_borrowed_focus_belongs`] was told in its last run.
    static ASKED: Cell<Option<FocusTarget>> = const { Cell::new(None) };
}

/// A settled view that asks where the focus belongs runs again when the field's text becomes typed text.
#[trial]
fn a_settled_view_learns_where_a_borrowed_focus_belongs() {
    let mut font = "Arial".to_owned();
    let mut fixture = Fixture::new(move |ui| {
        MemoView::new("bar", 1_u32, |_, ui| ASKED.set(resting(ui.ctx()))).show(ui);
        let options = FAMILIES.map(|family| Entry::new(family.to_owned(), family));
        ComboBox::new("Font", Bind::bound(&mut font), &options).show(ui);
    });
    fixture.settle();
    let arrow = fixture.by_label("Options").expect("the arrow's node").center();
    fixture.click_at(arrow).settle();
    let (field, _) = fixture.focused_stop().expect("the field has the focus on loan");
    assert_eq!(ASKED.get(), None, "nothing lent the focus");
    for text in ["x", "y"] {
        fixture.type_text(text);
    }
    fixture.settle();
    assert_eq!(ASKED.get(), Some(FocusTarget::Id(field)), "the typed text makes it the field's");
}

/// An app's own widget that takes the focus and gives it back later asks where it belongs: to the lender, or to the field
/// while that holds typed text.
#[trial]
fn an_app_reads_where_a_borrowed_focus_belongs() {
    for lender in [None, Some(NOTE)] {
        let mut scene = Scene::new(false);
        scene.focus(lender);
        let before = format!("{:?}", resting(scene.fixture.ctx()));
        scene.click_arrow(FONT, "chevron");
        assert_eq!(format!("{:?}", resting(scene.fixture.ctx())), before, "{lender:?}: with the list open");
        scene.type_text("x");
        assert_ne!(format!("{:?}", resting(scene.fixture.ctx())), before, "{lender:?}: with typed text");
    }
}
