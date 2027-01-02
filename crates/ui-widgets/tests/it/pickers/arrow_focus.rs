//! The arrow of a field lends the field the focus while the list it opens is open. The list's keys then reach it, and
//! the focus goes back to where it was once the list is closed.

use super::combo_list::list_open;
use craft_behavior::kurbo::{Point, Size};
use craft_behavior::{CanvasView, PartKey};
use craft_ui::buttons::Button;
use craft_ui::contract::{Bind, Entry, Show as _, ShowContainer as _};
use craft_ui::pickers::ComboBox;
use craft_ui::popover::Popover;
use craft_ui::runtime::focus::{FocusTarget, Initial, give_back_bar, request, take_for_bar};
use craft_ui::testing::focus::{AccessActionKind, key_release};
use craft_ui::testing::input::{key_press, key_repeat};
use craft_ui::testing::pointer::{moved, press, release};
use craft_ui::testing::{Fixture, trial};
use craft_ui::text::{NumberField, NumberPick, TextField, ZoomField};
use egui::{Event, Id, ImeEvent, Key, Modifiers, Pos2, Rect};
use std::cell::RefCell;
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
    ids: [Id; 5],
    /// A popover that takes the focus, as an app's own dialog does; `alert_on_pick` opens it in the pass of a pick.
    alert: bool,
    alert_on_pick: bool,
    /// The button takes the keyboard as a menu bar does (`true`) or gives it back in the next pass.
    bar: Option<bool>,
    lender_clicks: usize,
    font_commits: usize,
}

const LENDER: usize = 0;
const FONT: usize = 1;
const NOTE: usize = 2;
const SIZE: usize = 3;
const ZOOM: usize = 4;

/// A button, a text field, a number field with presets, a zoom field and a combo box of `FAMILIES`, whose list opens
/// over none of the others; with `in_popover`, the combo box is in a popover of the button that leaves the focus where it is.
struct Scene {
    fixture: Fixture,
    held: Rc<RefCell<Held>>,
}

impl Scene {
    fn new(in_popover: bool) -> Self {
        let held = Held {
            font: "Arial".to_owned(),
            note: String::new(),
            size: Some(12.0),
            lender: true,
            popover: false,
            ids: [Id::NULL; 5],
            alert: false,
            alert_on_pick: false,
            bar: None,
            lender_clicks: 0,
            font_commits: 0,
        };
        let held = Rc::new(RefCell::new(held));
        let shown = Rc::clone(&held);
        let fixture = Fixture::new(move |ui| {
            let Held { font, note, size, lender, popover, ids, alert, alert_on_pick, bar, lender_clicks, font_commits } = &mut *shown.borrow_mut();
            let options: Vec<Entry<String>> = FAMILIES.iter().map(|family| Entry::new((*family).to_owned(), *family)).collect();
            if *lender {
                let button = Button::new("Lender").show(ui);
                ids[LENDER] = button.id;
                *lender_clicks += usize::from(button.clicked());
                match bar.take() {
                    Some(true) => take_for_bar(ui.ctx(), button.id, FocusTarget::Id(button.id)),
                    Some(false) => assert!(give_back_bar(ui.ctx()), "the bar took the keyboard from a stop"),
                    None => {}
                }
                if in_popover {
                    Popover::new("Type", Bind::bound(popover)).opened_by(&button).initial_focus(Initial::Keep).show(ui, |ui, _| {
                        ids[FONT] = ComboBox::new("Font", Bind::bound(font), &options).show(ui).edit.response.id;
                    });
                }
            }
            let presets = [8.0, 12.0, 24.0].map(|size| Entry::new(NumberPick::Number(size), format!("{size} pt")));
            ids[NOTE] = TextField::new("Note", Bind::bound(note)).show(ui).response.id;
            ids[SIZE] = NumberField::new("Size", Bind::bound(size)).presets(&presets).show(ui).response.id;
            let canvas = Rect::from_min_max(Pos2::ZERO, Pos2::new(800.0, 600.0));
            let view = CanvasView::new(canvas, Point::new(1000.0, 750.0), 1.0);
            ids[ZOOM] = ZoomField::new("Zoom", Some(view), Size::new(2000.0, 1500.0)).show(ui).response.id;
            if !in_popover {
                let out = ComboBox::new("Font", Bind::bound(font), &options).show(ui);
                ids[FONT] = out.edit.response.id;
                let committed = out.edit.events.committed().is_some();
                *font_commits += usize::from(committed);
                *alert |= committed && std::mem::take(alert_on_pick);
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

const CLOSES: [Close; 6] = [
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

/// A menu bar that takes the keyboard while the list is open gives it back to the lender.
#[trial]
fn a_menu_bar_gives_the_keyboard_back_to_the_lender() {
    let mut scene = Scene::new(false);
    scene.focus(Some(NOTE));
    scene.click_arrow(FONT, "chevron");
    for (takes, focused) in [(true, LENDER), (false, NOTE)] {
        scene.held.borrow_mut().bar = Some(takes);
        scene.fixture.settle();
        assert_eq!(scene.focused(), Some(focused), "the bar takes the keyboard: {takes}");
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

/// A pick is one commit, also where the keys put its text in the field before Enter picked it.
#[trial]
fn probe_commits_without_a_loan() {
    for (how, close, font) in CLOSES.into_iter().filter(|(.., font)| *font == "Georgia") {
        let mut scene = Scene::new(false);
        scene.focus(Some(FONT));
        scene.click_arrow(FONT, "chevron");
        close(&mut scene);
        scene.click(EMPTY);
        assert_eq!((scene.font().as_str(), scene.held.borrow().font_commits), (font, 1), "{how}");
    }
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
