//! `TextField`: the search form's clear part empties the text; a multi-line field grows to `max_lines` or fills its
//! room and scrolls its text inside; a bound caret goes both ways; the wheel over a focused field or check box scrolls
//! the form around it, and a focused number field or range still takes it.

use craft_behavior::PartKey;
use craft_host::target::Os;
use craft_ui::contract::{Bind, Props as _, Scroll, Show as _, ShowContainer as _, Sizing};
use craft_ui::layout_components::Stack;
use craft_ui::testing::{Fixture, pointer, trial};
use craft_ui::text::{NumberField, TextField};
use craft_ui_contract::testing::input;
use egui::{Event, Id, Key, Modifiers, Rect, Ui, Vec2};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

const CLEAR: PartKey = PartKey::new("clear");

/// Real deletions keep reaching the text part, and an empty-field request is consumed only by an opted-in field.
#[trial]
fn a_reporting_field_takes_backspace_only_while_empty() {
    let text = Rc::new(RefCell::new(String::new()));
    let reports = Rc::new(Cell::new(0usize));
    let enabled = Rc::new(Cell::new(true));
    let left = Rc::new(Cell::new(false));
    let (value, seen, option, remaining) = (text.clone(), reports.clone(), enabled.clone(), left.clone());
    let mut fixture = Fixture::new(move |ui| {
        let mut text = value.borrow_mut();
        let field = TextField::new("Text", Bind::bound(&mut *text));
        let out = if option.get() { field.reports_empty_backspace() } else { field }.show(ui);
        let backspace = craft_behavior::Intent::delete(false, craft_behavior::Granularity::Unit);
        if craft_ui::runtime::keys::intents_of(ui.ctx(), Some(out.response.id), false).untaken(&backspace) {
            remaining.set(true);
        }
        if out.empty_backspace {
            seen.set(seen.get() + 1);
            craft_ui::runtime::frame::discard_pass(ui.ctx(), "show the enclosing editor after an empty Backspace");
        }
    });
    fixture.settle().key(Key::Tab, Modifiers::NONE).type_text("ab");
    let typed = text.borrow().clone();
    fixture.key(Key::Backspace, Modifiers::NONE);
    assert!(text.borrow().len() < typed.len(), "the first press deletes text");
    assert_eq!(reports.get(), 0, "a deletion does not request an enclosing edit");
    fixture.key(Key::Backspace, Modifiers::NONE);
    assert!(text.borrow().is_empty());
    assert_eq!(reports.get(), 0, "deleting the final character is still a text edit");
    left.set(false);
    fixture.key(Key::Backspace, Modifiers::NONE).settle();
    assert_eq!(reports.get(), 1, "an empty press reports once, including a second pass inside the frame");
    assert!(!left.get(), "the reporting field consumed the intent");
    enabled.set(false);
    fixture.settle();
    fixture.key(Key::Backspace, Modifiers::NONE).settle();
    assert_eq!(reports.get(), 1, "the ordinary field reports nothing");
    assert!(left.get(), "the ordinary field leaves the empty Backspace intent");
}

/// A value the host sets over typing starts the field's Undo history again at the host's text, whether the typing had
/// rested or was still too fresh for the widget to have recorded it: Undo and Redo do not bring the typed text back.
#[trial]
fn an_ordinary_text_field_starts_a_new_undo_history_at_a_host_refresh() {
    for rest in [2.0, 0.0] {
        let text = Rc::new(RefCell::new("starting note".to_owned()));
        let shown = text.clone();
        let mut fixture = Fixture::new(move |ui| {
            TextField::new("Note", Bind::bound(&mut *shown.borrow_mut())).show(ui);
        });
        fixture.settle();
        let field = fixture.by_label("Note").expect("the note field");
        fixture.click(&field).key(Key::A, Modifiers::COMMAND).type_text("typed note").advance(rest).settle();
        assert_eq!(&*text.borrow(), "typed note");

        *text.borrow_mut() = "host refresh".to_owned();
        fixture.settle().advance(2.0).settle();
        assert_eq!(&*text.borrow(), "host refresh", "the host's value shows");
        fixture.key(Key::Z, Modifiers::COMMAND).settle();
        assert_eq!(&*text.borrow(), "host refresh", "Undo does not bring the typed text back (rest {rest})");
        fixture.key(Key::Z, Modifiers::COMMAND | Modifiers::SHIFT).settle();
        assert_eq!(&*text.borrow(), "host refresh", "nor does Redo (rest {rest})");

        // Typing after the refresh is the field's to undo, back to the host's text.
        fixture.key(Key::A, Modifiers::COMMAND).type_text("later note").advance(2.0).settle();
        assert_eq!(&*text.borrow(), "later note");
        fixture.key(Key::Z, Modifiers::COMMAND).settle();
        assert_eq!(&*text.borrow(), "host refresh", "Undo steps back to the text the new history starts at (rest {rest})");
    }
}

/// With nothing typed there is nothing of the field's to keep: Undo does not put the host's old value back.
#[trial]
fn a_host_refresh_of_an_untyped_text_field_leaves_nothing_to_undo() {
    let text = Rc::new(RefCell::new("starting note".to_owned()));
    let shown = text.clone();
    let mut fixture = Fixture::new(move |ui| {
        TextField::new("Note", Bind::bound(&mut *shown.borrow_mut())).show(ui);
    });
    fixture.settle();
    let field = fixture.by_label("Note").expect("the note field");
    fixture.click(&field).advance(2.0).settle();
    *text.borrow_mut() = "host refresh".to_owned();
    fixture.advance(2.0).settle();
    fixture.key(Key::Z, Modifiers::COMMAND).settle();
    assert_eq!(&*text.borrow(), "host refresh", "Undo does not put back the text the host replaced");
    fixture.key(Key::A, Modifiers::COMMAND).type_text("later note").advance(2.0).settle();
    assert_eq!(&*text.borrow(), "later note");
    fixture.key(Key::Z, Modifiers::COMMAND).settle();
    assert_eq!(&*text.borrow(), "host refresh", "Undo steps back through typing made after the refresh");
}

/// Half a point: rects compared across passes may round apart by that much.
const SNAP: f32 = 0.5;

/// The room a filling field is shown in.
const ROOM: Vec2 = Vec2::new(320.0, 240.0);

#[derive(Clone, Debug, Default, PartialEq, craft_ui::style::ComponentStyle)]
struct DialogTrialStyle {
    #[style(metrics)]
    metrics: craft_behavior::Metrics,
}

#[derive(craft_ui::contract::Component)]
#[component(overlay, sample = KeepingDialog::sample)]
struct KeepingDialog {
    #[common]
    common: craft_ui::contract::Common,
    text: Rc<RefCell<String>>,
    open: bool,
    keeps: bool,
}

impl KeepingDialog {
    fn sample() -> Self {
        Self { common: craft_ui::contract::Common::new(), text: Rc::new(RefCell::new(String::new())), open: false, keeps: false }
    }
}

impl craft_ui::contract::Component for KeepingDialog {
    const ROLE: craft_ui::contract::Role = craft_ui::contract::Role::BUTTON;
    type Style = DialogTrialStyle;
    type Output = egui::Response;

    fn style(cx: &craft_ui::style::StyleCx<'_>, _: KeepingDialogStyleKey) -> Self::Style {
        let control = cx.control();
        DialogTrialStyle { metrics: craft_behavior::Metrics::new().min_size(Vec2::new(control.field, control.height)) }
    }

    fn measure(&mut self, cx: &craft_ui::contract::MeasureCx<'_, Self>) -> Vec2 {
        cx.style.metrics.min_size
    }

    fn sense(&self) -> craft_behavior::Sense {
        craft_behavior::Sense::CLICK | craft_behavior::Sense::FOCUS
    }

    fn update(&mut self, cx: &mut craft_ui::contract::Cx<'_, Self>) {
        use craft_ui::contract::Overlays as _;
        let popup = cx.popup("dialog");
        popup.trigger(craft_ui::contract::Trigger::Manual, cx);
        if self.open {
            popup.open(cx);
        }
    }

    fn overlay(&mut self, ui: &mut craft_ui::contract::OverlayUi<'_>, cx: &mut craft_ui::contract::Cx<'_, Self>) {
        use craft_ui::contract::Overlays as _;
        let popup = cx.popup("dialog");
        let text = &self.text;
        let _ = ui.show(popup, craft_ui::contract::Overlay::dialog(), |ui, _| {
            let mut value = text.borrow_mut();
            let field = TextField::new("Name", Bind::bound(&mut *value));
            if self.keeps {
                field.escape_keeps().show(ui);
            } else {
                field.show(ui);
            }
        });
    }

    fn finish(self, cx: craft_ui::contract::Cx<'_, Self>) -> Self::Output {
        cx.response.clone()
    }
}

#[trial]
fn a_drag_into_a_select_on_focus_field_keeps_its_drag_selection() {
    let text = Rc::new(RefCell::new("Lisbon Portugal Europe Atlantic Ocean".to_owned()));
    let shown = text.clone();
    let mut fixture = Fixture::new(move |ui| {
        TextField::new("City", Bind::bound(&mut *shown.borrow_mut())).select_on_focus().show(ui);
    });
    fixture.settle();
    let field = fixture.by_label("City").expect("the field").rect;
    let from = field.center();
    let to = egui::pos2(field.right() + 40.0, field.center().y);
    fixture.drag_at(from, to - from).settle();
    fixture.type_text("X").settle();
    let result = text.borrow();
    assert!(result.starts_with("Lisbon") && result.ends_with('X') && *result != "X", "typing replaced the drag selection: {result:?}");
}

#[trial]
fn a_one_row_field_with_max_lines_grows_with_its_text_to_the_cap() {
    let text = Rc::new(RefCell::new(String::new()));
    let rect = Rc::new(Cell::new(Rect::NOTHING));
    let (shown, seen) = (text.clone(), rect.clone());
    let mut fixture = Fixture::new(move |ui| {
        seen.set(TextField::new("Notes", Bind::bound(&mut *shown.borrow_mut())).lines(1).max_lines(3).show(ui).response.rect);
    });
    fixture.settle();
    let initial = rect.get().height();
    fixture.key(Key::Tab, Modifiers::NONE).type_text("one");
    fixture.key(Key::Enter, Modifiers::NONE).type_text("two").settle();
    let grown = rect.get().height();
    fixture.key(Key::Enter, Modifiers::NONE).type_text("three").settle();
    let cap = rect.get().height();
    fixture.key(Key::Enter, Modifiers::NONE).type_text("four").settle();
    assert!(grown > initial && cap > grown);
    assert!((rect.get().height() - cap).abs() <= SNAP);

    let wrapped = Rc::new(RefCell::new(String::new()));
    let wrapped_rect = Rc::new(Cell::new(Rect::NOTHING));
    let (shown, seen) = (wrapped.clone(), wrapped_rect.clone());
    let mut narrow = Fixture::new(move |ui| {
        seen.set(TextField::new("Notes", Bind::bound(&mut *shown.borrow_mut())).lines(1).max_lines(3).show(ui).response.rect);
    });
    narrow.room(Vec2::new(140.0, 240.0)).settle();
    let empty = wrapped_rect.get().height();
    narrow.key(Key::Tab, Modifiers::NONE).type_text("A line of words long enough to wrap over several rows in this narrow field.").settle();
    assert!(wrapped_rect.get().height() > empty, "wrapped text grows a one-row field");
    assert!(wrapped_rect.get().height() <= cap + SNAP, "wrapping stays within the line cap");
}

#[trial]
fn escape_keeps_the_typing_in_a_keeping_field() {
    let text = Rc::new(RefCell::new(String::new()));
    let shown = text.clone();
    let mut fixture = Fixture::new(move |ui| {
        TextField::new("Name", Bind::bound(&mut *shown.borrow_mut())).escape_keeps().show(ui);
    });
    fixture.settle();
    fixture.key(Key::Tab, Modifiers::NONE).type_text("draft").settle();
    fixture.key(Key::Escape, Modifiers::NONE).settle();
    assert_eq!(*text.borrow(), "draft", "Escape commits the draft");
    assert!(fixture.focused_stop().is_none(), "Escape leaves the field");

    let plain_text = Rc::new(RefCell::new(String::new()));
    let plain_open = Rc::new(Cell::new(false));
    let (shown, request) = (plain_text.clone(), plain_open.clone());
    let mut plain = Fixture::new(move |ui| {
        KeepingDialog { common: craft_ui::contract::Common::new(), text: shown.clone(), open: request.replace(false), keeps: false }.show(ui);
    });
    plain.settle();
    plain_open.set(true);
    plain.idle(30);
    assert!(plain.by_label("Name").is_some(), "the plain dialog opened");
    plain.key(Key::Escape, Modifiers::NONE).idle(30);
    assert!(plain.by_label("Name").is_none(), "Escape closes the dialog with a plain field");

    let text = Rc::new(RefCell::new(String::new()));
    let open = Rc::new(Cell::new(false));
    let (shown, request) = (text.clone(), open.clone());
    let mut dialog = Fixture::new(move |ui| {
        KeepingDialog { common: craft_ui::contract::Common::new(), text: shown.clone(), open: request.replace(false), keeps: true }.show(ui);
    });
    dialog.settle();
    open.set(true);
    dialog.idle(30);
    assert!(dialog.by_label("Name").is_some(), "the dialog opened with its field");
    assert!(dialog.focused_stop().is_some(), "the dialog focused its field");
    dialog.type_text("dialog draft").settle();
    dialog.key(Key::Escape, Modifiers::NONE).idle(30);
    assert_eq!(*text.borrow(), "dialog draft", "the dialog's Escape keeps this field's typing");
    assert!(dialog.by_label("Name").is_none(), "Escape closed the dialog and left the field");
}

/// A field reused for a second object with the same text drops the first object's unfinished draft when its edit
/// target changes, so leaving the field commits nothing; without an edit target the draft stays and commits there.
#[trial]
fn changing_a_multiline_edit_target_retires_its_draft_without_moving_focus() {
    for configured in [true, false] {
        let active = Rc::new(Cell::new(0usize));
        let values = Rc::new(RefCell::new(["starting note".to_owned(), "starting note".to_owned()]));
        let id = Rc::new(Cell::new(Id::NULL));
        let (shown_target, shown_values, shown_id) = (active.clone(), values.clone(), id.clone());
        let mut fixture = Fixture::new(move |ui| {
            let target = shown_target.get();
            let mut values = shown_values.borrow_mut();
            let field = TextField::new("Note", Bind::given(values[target].clone())).lines(3);
            let field = if configured { field.edit_target(target) } else { field };
            let out = field.show(ui);
            shown_id.set(out.response.id);
            if let Some(value) = out.events.committed() {
                values[target] = value.clone();
            }
            TextField::new("Other", Bind::given(String::new())).id_salt("other").show(ui);
        });
        fixture.settle();
        let field = fixture.by_label("Note").expect("the note field");
        fixture.click(&field).key(Key::A, Modifiers::COMMAND).type_text("unfinished note").settle();
        let focus = fixture.focused_stop().expect("the note has focus");
        assert!(fixture.texts().iter().any(|text| text.text == "unfinished note"));
        assert_eq!(&*values.borrow(), &["starting note", "starting note"]);

        active.set(1);
        fixture.settle();
        assert_eq!(fixture.focused_stop(), Some(focus), "switching edit targets keeps keyboard focus");
        let retained = fixture.texts().iter().any(|text| text.text == "unfinished note");
        assert_eq!(retained, !configured, "the previous TextField target's draft still shows");
        if configured {
            assert_eq!(fixture.tree().value(id.get()), Some("starting note"), "the field's node reads the new target's text");
        }
        let other = fixture.by_label("Other").expect("the other field");
        fixture.click(&other).settle();
        if configured {
            assert_eq!(&*values.borrow(), &["starting note", "starting note"]);
            fixture.click(&field).key(Key::A, Modifiers::COMMAND).type_text("new note").settle();
            fixture.click(&other).settle();
            assert_eq!(&*values.borrow(), &["starting note", "new note"]);
        } else {
            assert_eq!(&*values.borrow(), &["starting note", "unfinished note"]);
        }
    }
}

/// Switching a running proposal to a mixed target retires its draft, history and composition before the editor returns.
#[trial]
fn a_text_target_switch_that_removes_the_editor_clears_its_state() {
    use craft_behavior::{Mixed, PlainText};
    use egui::{Event, ImeEvent};

    for composing in [false, true] {
        let phase = Rc::new(Cell::new(0));
        let commits = Rc::new(RefCell::new(Vec::new()));
        let (shown_phase, shown_commits) = (phase.clone(), commits.clone());
        let mut fixture = Fixture::new(move |ui| {
            let phase = shown_phase.get();
            let value = match phase {
                1 => Mixed::Mixed,
                _ => Mixed::Same("starting note".to_owned()),
            };
            let out = TextField::with_codec("Note", Bind::given(value), PlainText).id_salt("note").edit_target(usize::from(phase == 1)).show(ui);
            if let Some(value) = out.events.committed() {
                shown_commits.borrow_mut().push(value.clone());
            }
        });
        fixture.settle();
        let field = fixture.by_label("Note").expect("the note field");
        fixture.click(&field).key(Key::A, Modifiers::COMMAND).type_text("unfinished note").advance(2.0).settle();
        assert!(fixture.texts().iter().any(|text| text.text == "unfinished note"), "the first target has a draft");
        if composing {
            fixture.frame(vec![Event::Ime(ImeEvent::Preedit { text: "marked".into(), active_range_chars: None })]).settle();
            assert!(fixture.texts().iter().any(|text| text.text.contains("marked")), "the first target has a composition");
        }

        // The running proposal initially keeps an editor declared despite the mixed binding. Its new target cancels
        // the gesture and rebuilds the parts without an editor. Returning to the original target must keep that reset.
        phase.set(1);
        fixture.frame(Vec::new()).settle();
        assert!(
            !fixture.texts().iter().any(|text| text.text.contains("unfinished") || text.text.contains("marked")),
            "the mixed target has no editor"
        );
        phase.set(2);
        fixture.frame(Vec::new()).settle();
        assert!(
            fixture.texts().iter().any(|text| text.text == "starting note"),
            "the returning editor shows the binding before input can end a stale draft"
        );
        assert!(!fixture.texts().iter().any(|text| text.text.contains("marked")), "the returning editor cannot restore the old composition");
        fixture.key(Key::Enter, Modifiers::NONE).settle();
        assert!(commits.borrow().is_empty(), "the returning editor cannot commit the old draft");
        let field = fixture.by_label("Note").expect("the returning note field");
        fixture.click(&field).settle();
        assert!(fixture.focused_stop().is_some(), "the returning editor has focus for Undo and Redo");
        for modifiers in [Modifiers::COMMAND, Modifiers::COMMAND | Modifiers::SHIFT, Modifiers::COMMAND] {
            fixture.key(Key::Z, modifiers).settle();
            assert!(fixture.texts().iter().any(|text| text.text == "starting note"), "Undo and Redo cannot restore the removed editor's history");
        }
        fixture.click(&field).key(Key::A, Modifiers::COMMAND).type_text("fresh note").key(Key::Enter, Modifiers::NONE).settle();
        assert_eq!(commits.borrow().last().map(String::as_str), Some("fresh note"), "the returning editor accepts fresh typing");
    }
}

/// A capped row keeps a field's layout when a target switch reloads text with the same natural field width.
#[trial]
fn a_capped_text_field_switches_targets_without_discarding_an_unchanged_natural_size() {
    use craft_ui::layout_components::Row;

    let target = Rc::new(Cell::new(0));
    let width = Rc::new(Cell::new(600.0));
    let discards = Rc::new(Cell::new(0));
    let (shown_target, shown_width, shown_discards) = (target.clone(), width.clone(), discards.clone());
    let mut fixture = Fixture::new(move |ui| {
        let rect = Rect::from_min_size(ui.cursor().min, Vec2::new(shown_width.get(), 100.0));
        Row::new().show_at(ui, rect, |ui, _| {
            TextField::new("Note", Bind::given("starting note".to_owned()))
                .id_salt("note")
                .edit_target(shown_target.get())
                .placeholder("A note placeholder wide enough to be capped by the row")
                .sizing(Sizing::Content)
                .show(ui);
        });
        if !ui.is_sizing_pass() && !craft_ui::testing::is_measuring(ui.ctx()) {
            shown_discards.set(shown_discards.get() + ui.ctx().output(|output| output.request_discard_reasons.len()));
        }
    });
    fixture.settle();
    let natural = fixture.by_label("Note").expect("the note field").rect.width();
    width.set(natural * 0.75);
    fixture.settle();
    let field = fixture.by_label("Note").expect("the capped note field");
    assert!(field.rect.width() < natural, "the row caps the field below its natural width");
    fixture.click(&field).key(Key::A, Modifiers::COMMAND).type_text("unfinished note").settle();
    assert_eq!(fixture.tree().value_of(field.node), Some("unfinished note"), "the field has a different live preview");
    width.set(600.0);
    fixture.settle();
    let preview = fixture.by_label("Note").expect("the uncapped preview");
    assert!((preview.rect.width() - natural).abs() <= SNAP, "the draft and the binding have the same natural field width");
    width.set(natural * 0.75);
    fixture.settle();
    fixture.idle(3);
    assert_eq!(fixture.passes(), 1, "the capped preview has settled");

    target.set(1);
    discards.set(0);
    fixture.frame(Vec::new());
    assert_eq!(discards.get(), 0, "reloading an equal natural width under a row cap requests no discarded pass");
    assert_eq!(fixture.passes(), 1, "reloading an equal natural width under a row cap needs no discarded pass");
    let switched = fixture.by_label("Note").expect("the reloaded note field");
    assert_eq!(fixture.tree().value_of(switched.node), Some("starting note"), "the target switch reloads the binding");
    assert_eq!(switched.rect.size(), field.rect.size(), "the capped field keeps its size");
}

/// Switching a text field's target under a held press leaves scrub tracking absent.
#[trial]
fn a_text_field_target_switch_allocates_no_scrub_tracking_memory() {
    use craft_ui::testing::memory::{slot_records_at, sub};

    let target = Rc::new(Cell::new(0));
    let id = Rc::new(Cell::new(Id::NULL));
    let (shown_target, shown_id) = (target.clone(), id.clone());
    let mut fixture = Fixture::new(move |ui| {
        let out = TextField::new("Note", Bind::given("starting note".to_owned())).id_salt("note").edit_target(shown_target.get()).show(ui);
        shown_id.set(out.response.id);
    });
    fixture.settle();
    let scrub_ids = [sub(id.get(), "scrub_seen"), sub(id.get(), "scrub_blocked")];
    let text_press_id = sub(id.get(), "text_press");
    let part_press_id = sub(id.get(), "part_presses");
    assert_eq!(slot_records_at(fixture.ctx(), part_press_id), 0, "an unpressed text field stores no part-press slot");
    assert_eq!(slot_records_at(fixture.ctx(), text_press_id), 0, "an unpressed text field stores no text-press slot");
    for scrub_id in scrub_ids {
        assert_eq!(slot_records_at(fixture.ctx(), scrub_id), 0, "an idle text field stores no scrub-tracking slot");
    }
    target.set(1);
    fixture.frame(Vec::new()).settle();
    assert_eq!(slot_records_at(fixture.ctx(), text_press_id), 0, "an unpressed target switch stores no text-press slot");
    assert_eq!(slot_records_at(fixture.ctx(), part_press_id), 0, "an unpressed target switch stores no part-press slot");
    let field = fixture.by_label("Note").expect("the text field");
    fixture.press(&field).settle();
    target.set(2);
    fixture.frame(Vec::new()).settle();
    for scrub_id in scrub_ids {
        assert_eq!(slot_records_at(fixture.ctx(), scrub_id), 0, "a text field target switch under a held press stores no scrub-tracking slot");
    }
    fixture.release(&field).settle();
    for scrub_id in scrub_ids {
        assert_eq!(slot_records_at(fixture.ctx(), scrub_id), 0, "a released text field stores no scrub-tracking slot");
    }
}

/// A text field retires its press slot after release, with or without an edit target.
#[trial]
fn a_text_field_retires_text_press_memory_after_release() {
    use craft_ui::testing::memory::{slot_records_at, sub};

    for configured in [true, false] {
        let id = Rc::new(Cell::new(Id::NULL));
        let shown_id = id.clone();
        let mut fixture = Fixture::new(move |ui| {
            let field = TextField::new("Note", Bind::given("starting note".to_owned())).id_salt("note");
            let field = if configured { field.edit_target(0usize) } else { field };
            shown_id.set(field.show(ui).response.id);
        });
        fixture.settle();
        let field = fixture.by_label("Note").expect("the text field");
        fixture.click(&field).idle(3).settle();
        assert_eq!(
            slot_records_at(fixture.ctx(), sub(id.get(), "text_press")),
            0,
            "a text field retires its text-press slot after release replay (edit target: {configured})"
        );
    }
}

/// A search clear press belongs to its original target through release, without allocating scrub tracking.
#[trial]
fn changing_a_search_fields_edit_target_blocks_a_held_clear_button() {
    use craft_ui::testing::memory::{slot_records_at, sub};

    let target = Rc::new(Cell::new(0));
    let values = Rc::new(RefCell::new(["first query".to_owned(), "second query".to_owned()]));
    let id = Rc::new(Cell::new(Id::NULL));
    let (shown_target, shown_values, shown_id) = (target.clone(), values.clone(), id.clone());
    let mut fixture = Fixture::new(move |ui| {
        let mut values = shown_values.borrow_mut();
        let out =
            TextField::search("Search", Bind::bound(&mut values[shown_target.get()])).id_salt("search").edit_target(shown_target.get()).show(ui);
        shown_id.set(out.response.id);
    });
    fixture.settle();
    let part_press_id = sub(id.get(), "part_presses");
    assert_eq!(slot_records_at(fixture.ctx(), part_press_id), 0, "an unpressed search field stores no part-press slot");
    let clear = fixture.part(id.get(), CLEAR).expect("the first nonempty target has a clear button");
    fixture.press(&clear).settle();
    assert_eq!(values.borrow()[0], "first query", "pressing clear waits for release");
    assert!(slot_records_at(fixture.ctx(), part_press_id) > 0, "the held clear press has a part-press slot");
    target.set(1);
    fixture.frame(Vec::new()).settle();
    fixture.release(&clear).settle();
    assert_eq!(values.borrow()[1], "second query", "the old clear press cannot erase the new target's text");
    for scrub_id in [sub(id.get(), "scrub_seen"), sub(id.get(), "scrub_blocked")] {
        assert_eq!(slot_records_at(fixture.ctx(), scrub_id), 0, "a search clear press allocates no scrub-tracking slot");
    }
    fixture.idle(1).settle();
    assert_eq!(slot_records_at(fixture.ctx(), part_press_id), 0, "the released clear press retires its part-press slot");
    let clear = fixture.part(id.get(), CLEAR).expect("the new target still has its clear button");
    fixture.click(&clear).settle();
    assert!(values.borrow()[1].is_empty(), "a fresh clear click empties the new target");
    assert_eq!(values.borrow()[0], "first query", "the old target keeps its text");
}

/// Where a field's text is painted, found by a piece of it no label holds: the whole text, scrolled past the field's
/// edges when it is taller.
fn run_with(fixture: &Fixture, piece: &str) -> Rect {
    fixture
        .texts()
        .iter()
        .find(|run| run.text.contains(piece))
        .map(|run| run.rect)
        .unwrap_or_else(|| panic!("the field paints its text holding {piece:?}"))
}

/// Clearing a search field that has an open typing run empties it for good: the clear part goes, and leaving the
/// field commits nothing back.
#[trial]
fn clearing_a_search_field_with_a_draft_leaves_it_empty_after_blur() {
    let (text, other) = (Rc::new(RefCell::new(String::new())), Rc::new(RefCell::new(String::new())));
    let id = Rc::new(Cell::new(Id::NULL));
    let (shown, beside, field) = (text.clone(), other.clone(), id.clone());
    let mut fixture = Fixture::new(move |ui| {
        field.set(TextField::search("Search", Bind::bound(&mut *shown.borrow_mut())).show(ui).response.id);
        TextField::new("Other", Bind::bound(&mut *beside.borrow_mut())).id_salt("other").show(ui);
    });
    fixture.settle();
    fixture.key(Key::Tab, Modifiers::NONE);
    fixture.type_text("abc");
    fixture.idle(2);
    assert_eq!(*text.borrow(), "abc");
    let clear = fixture.part(id.get(), CLEAR).expect("a search field with text shows the clear part");
    fixture.click(&clear);
    fixture.idle(3);
    assert_eq!(*text.borrow(), "");
    assert!(fixture.part(id.get(), CLEAR).is_none(), "an empty search field shows no clear part");
    assert!(fixture.texts().iter().all(|run| !run.text.contains("abc")), "the field shows the cleared text");
    fixture.key(Key::Tab, Modifiers::NONE);
    fixture.idle(3);
    assert_eq!(*text.borrow(), "", "leaving the field commits nothing back");
}

#[trial]
fn select_all_after_typing_selects_the_complete_new_draft() {
    let text = Rc::new(RefCell::new("4".to_owned()));
    let request = Rc::new(Cell::new(false));
    let (shown, select) = (text.clone(), request.clone());
    let mut fixture = Fixture::new(move |ui| {
        TextField::new("Name", Bind::bound(&mut *shown.borrow_mut())).select_on_focus().select_all(select.replace(false)).show(ui);
    });
    fixture.settle();
    fixture.key(Key::Tab, Modifiers::NONE).settle();
    *text.borrow_mut() = "iv".to_owned();
    request.set(true);
    fixture.type_text("2");
    assert_eq!(*text.borrow(), "2", "typing replaces the replacement value");
    fixture.type_text("x").settle();
    assert_eq!(*text.borrow(), "2x", "the next input appends to the new draft");
}

/// A letter typed into a text field is the field's own: the field gets the text, the app reads no press of it, and
/// `focus_holds` names the letter, and Space, before they are typed.
#[trial]
fn a_letter_typed_into_a_field_is_its_own() {
    let text = Rc::new(RefCell::new(String::new()));
    let app_read = Rc::new(RefCell::new(Vec::new()));
    let (shown, read) = (text.clone(), app_read.clone());
    let mut fixture = Fixture::new(move |ui| {
        read.borrow_mut().extend(ui.input(|input| {
            input
                .events
                .iter()
                .filter_map(|event| match event {
                    egui::Event::Key { key, pressed: true, .. } => Some(*key),
                    _ => None,
                })
                .collect::<Vec<_>>()
        }));
        TextField::new("Name", Bind::bound(&mut *shown.borrow_mut())).show(ui);
    });
    fixture.settle();
    fixture.key(Key::Tab, Modifiers::NONE);
    fixture.settle();
    let holds = |key| craft_ui::runtime::keys::focus_holds(fixture.ctx(), craft_keymap::Chord::plain(key));
    assert!(holds(craft_keymap::Key::T) && holds(craft_keymap::Key::Space), "the field names a letter and Space as its own");
    fixture.frame(vec![craft_ui::testing::input::key_press(Key::T, Modifiers::NONE), craft_ui::testing::input::text("t")]);
    fixture.frame(vec![craft_ui::testing::focus::key_release(Key::T, Modifiers::NONE)]);
    fixture.idle(2);
    assert_eq!(*text.borrow(), "t", "the field gets the text");
    assert!(!app_read.borrow().contains(&Key::T), "and the app reads no press of it");
}

/// A field a click opens with a `Take` request, sent in that one pass, takes the typed keys at once: the press on
/// the opening button does not take the focus back. A field shown later with a `WhenNone` request leaves the focus
/// where it is.
#[trial]
fn a_one_shot_focus_request_takes_the_keys_and_when_none_leaves_a_held_focus() {
    use craft_ui::buttons::Button;
    use craft_ui::runtime::focus::FocusRequest;
    let (inline, search) = (Rc::new(RefCell::new(String::new())), Rc::new(RefCell::new(String::new())));
    let (open, show_search) = (Rc::new(Cell::new(false)), Rc::new(Cell::new(false)));
    let (typed, found, opened, searching) = (inline.clone(), search.clone(), open.clone(), show_search.clone());
    let search_sent = Rc::new(Cell::new(false));
    let mut fixture = Fixture::new(move |ui| {
        let clicked = Button::new("Edit").show(ui).clicks > 0;
        if opened.get() || clicked {
            let mut typed = typed.borrow_mut();
            let field = TextField::new("Inline", Bind::bound(&mut *typed)).id_salt("inline");
            let field = if clicked && !opened.get() { field.request_focus(FocusRequest::Take) } else { field };
            field.show(ui);
            opened.set(true);
        }
        if searching.get() {
            let mut found = found.borrow_mut();
            let field = TextField::new("Search", Bind::bound(&mut *found)).id_salt("search");
            let field = if search_sent.replace(true) { field } else { field.request_focus(FocusRequest::WhenNone) };
            field.show(ui);
        }
    });
    fixture.settle();
    let edit = fixture.by_label("Edit").expect("the button shows");
    fixture.click(&edit).settle();
    assert!(open.get(), "the click opened the field");
    fixture.type_text("abc");
    fixture.idle(2);
    assert_eq!(*inline.borrow(), "abc", "the opened field takes the keys at once");

    show_search.set(true);
    fixture.settle();
    fixture.type_text("d");
    fixture.idle(2);
    assert_eq!(*inline.borrow(), "abcd", "the focused field keeps the keys");
    assert_eq!(*search.borrow(), "", "a `WhenNone` request takes no focus a field holds");
}

/// A two-line field capped at four grows with each typed line past its two up to four, then keeps its height: the
/// text scrolls inside it with the caret's line, the last, in view, and the wheel over it scrolls the text back.
#[trial]
fn a_capped_field_grows_to_its_lines_then_scrolls_with_the_caret_in_view() {
    let text = Rc::new(RefCell::new(String::new()));
    let rect = Rc::new(Cell::new(Rect::NOTHING));
    let (shown, seen) = (text.clone(), rect.clone());
    let mut fixture = Fixture::new(move |ui| {
        seen.set(TextField::new("Notes", Bind::bound(&mut *shown.borrow_mut())).lines(2).max_lines(4).show(ui).response.rect);
    });
    fixture.settle();
    fixture.key(Key::Tab, Modifiers::NONE);
    fixture.settle();
    let mut heights = Vec::new();
    for line in 1..=7 {
        if line > 1 {
            fixture.key(Key::Enter, Modifiers::NONE);
        }
        fixture.type_text(&line.to_string());
        fixture.idle(3);
        heights.push(rect.get().height());
    }
    assert_eq!(text.borrow().lines().count(), 7, "Enter breaks lines in a multi-line field: {:?}", text.borrow());
    assert!((heights[1] - heights[0]).abs() <= SNAP, "one and two lines fit the field's two lines: {heights:?}");
    assert!(heights[2] > heights[1] + 1.0 && heights[3] > heights[2] + 1.0, "the field grows with its third and fourth lines: {heights:?}");
    assert!(heights[4..].iter().all(|height| (height - heights[3]).abs() <= SNAP), "past four lines the field keeps its height: {heights:?}");

    let field = rect.get();
    let run = run_with(&fixture, "\n7");
    assert!(run.height() > field.height(), "the text {run:?} is taller than the capped field {field:?}");
    assert!(run.top() < field.top(), "the text scrolls inside the field: {run:?} in {field:?}");
    assert!(run.bottom() <= field.bottom() + SNAP, "the caret's line, the last, stays in view: {run:?} in {field:?}");

    // The text part is the wheel's scroll owner over the field; a wheel up scrolls its text back down.
    fixture.frame(vec![pointer::moved(field.center())]);
    fixture.frame(vec![pointer::wheel_lines(1.0)]);
    fixture.idle(3);
    let back = run_with(&fixture, "\n7");
    assert!(back.top() > run.top() + 1.0, "the wheel scrolls the text inside the field: {run:?} to {back:?}");
    assert!((rect.get().height() - field.height()).abs() <= SNAP, "the wheel leaves the field's height alone");
}

/// A wrapping field (`wraps`) holds one paragraph at one line and grows as its text wraps at its width, where a
/// one-line field keeps its one line and cuts the text; Enter breaks its line.
#[trial]
fn a_wrapping_field_grows_from_one_line_with_its_wrapped_text() {
    let long = "Charged particles from the sun meet the magnetic field and glow green and red high over the poles. ".repeat(3);
    let height = |text: &str, wraps: bool| {
        let rect = Rc::new(Cell::new(Rect::NOTHING));
        let (seen, text) = (rect.clone(), text.to_owned());
        let mut fixture = Fixture::new(move |ui| {
            let field = TextField::new("Slide text", Bind::given(text.clone()));
            seen.set(if wraps { field.wraps() } else { field.lines(1) }.show(ui).response.rect);
        });
        fixture.settle();
        rect.get().height()
    };
    let (short, tall, cut) = (height("Aurora", true), height(&long, true), height(&long, false));
    assert!(tall > 2.0 * short, "the wrapping field grows with its wrapped lines: {short} to {tall}");
    assert!((cut - height("Aurora", false)).abs() <= SNAP, "a one-line field keeps its height: {cut}");

    let text = Rc::new(RefCell::new(String::from("One")));
    let shown = text.clone();
    let mut fixture = Fixture::new(move |ui| {
        TextField::new("Slide text", Bind::bound(&mut *shown.borrow_mut())).wraps().show(ui);
    });
    fixture.settle();
    fixture.key(Key::Tab, Modifiers::NONE);
    fixture.settle();
    fixture.key(Key::End, Modifiers::NONE);
    fixture.key(Key::Enter, Modifiers::NONE);
    fixture.type_text("Two");
    fixture.key(Key::Tab, Modifiers::NONE);
    fixture.idle(3);
    assert_eq!(text.borrow().lines().count(), 2, "Enter breaks the line of a wrapping field: {:?}", text.borrow());
}

/// A multi-line field sized `Sizing::Fill` takes the room it is offered, with no regard for `max_lines` or its text's
/// height, and its text scrolls inside it with the caret's line in view.
#[trial]
fn a_filling_field_takes_the_proposal_and_ignores_max_lines() {
    const LINES: usize = 30;
    let text = Rc::new(RefCell::new((1..=LINES).map(|line| line.to_string()).collect::<Vec<_>>().join("\n")));
    let (rect, room) = (Rc::new(Cell::new(Rect::NOTHING)), Rc::new(Cell::new(Rect::NOTHING)));
    let (shown, seen, given) = (text.clone(), rect.clone(), room.clone());
    let mut fixture = Fixture::new(move |ui| {
        let at = Rect::from_min_size(ui.max_rect().min, ROOM);
        given.set(at);
        let mut held = shown.borrow_mut();
        Stack::new().fill().show_at(ui, at, |ui, _| {
            let field = TextField::new("Notes", Bind::bound(&mut *held)).lines(2).max_lines(3).sizing(Sizing::Fill);
            seen.set(field.show(ui).response.rect);
        });
    });
    fixture.settle();
    fixture.key(Key::Tab, Modifiers::NONE);
    fixture.type_text("!");
    fixture.idle(3);
    assert!(text.borrow().ends_with("30!"), "the typing lands at the end: {:?}", text.borrow());

    let (field, room) = (rect.get(), room.get());
    let run = run_with(&fixture, "\n30");
    let line = run.height() / LINES as f32;
    assert!(room.expand(SNAP).contains_rect(field), "the filling field {field:?} stays in its room {room:?}");
    assert!(field.height() > room.height() * 0.75 && field.width() > room.width() * 0.75, "the field takes the room: {field:?} in {room:?}");
    assert!(field.height() > 4.0 * line, "the field is taller than its three `max_lines`: {field:?}, a line {line}");
    assert!(run.height() > field.height(), "the text {run:?} is taller than the room it was given {field:?}");
    assert!(run.top() < field.top(), "the text scrolls inside the field: {run:?} in {field:?}");
    assert!(run.bottom() <= field.bottom() + SNAP, "the caret's line, the last, stays in view: {run:?} in {field:?}");
}

/// A caret the app writes lands at the character boundary at or before its byte offset, collapses the selection and
/// scrolls into view; the user moving the caret writes its byte offset back to the binding.
#[trial]
fn a_bound_caret_moves_the_caret_and_follows_it() {
    // Six lines in a two-line field; "é" takes bytes 1 and 2.
    const TEXT: &str = "aé\nb\nc\nd\ne\nf";
    let text = Rc::new(RefCell::new(TEXT.to_owned()));
    let caret = Rc::new(Cell::new(0usize));
    let rect = Rc::new(Cell::new(Rect::NOTHING));
    let (shown, bound, seen) = (text.clone(), caret.clone(), rect.clone());
    let mut fixture = Fixture::new(move |ui| {
        let mut at = bound.get();
        let mut held = shown.borrow_mut();
        let field = TextField::new("Notes", Bind::bound(&mut *held)).lines(2).max_lines(2).tab_inserts(true).caret(Bind::bound(&mut at));
        seen.set(field.show(ui).response.rect);
        drop(held);
        bound.set(at);
    });
    fixture.settle();
    fixture.key(Key::Tab, Modifiers::NONE);
    fixture.settle();
    let top = run_with(&fixture, "\nf");
    assert!(top.top() >= rect.get().top() - SNAP, "focus arriving keeps the bound caret at the start, the first line in view");

    caret.set(TEXT.len());
    fixture.idle(3);
    let (field, end) = (rect.get(), run_with(&fixture, "\nf"));
    assert!(
        end.top() < field.top() && end.bottom() <= field.bottom() + SNAP,
        "an app caret at the end scrolls the last line into view: {end:?} in {field:?}"
    );
    assert_eq!(caret.get(), TEXT.len(), "the caret the app wrote stays");

    // Everything selected; the app's caret, inside "é", collapses the selection at the boundary before it.
    fixture.key(Key::A, Modifiers::COMMAND);
    fixture.settle();
    caret.set(2);
    fixture.idle(3);
    assert_eq!(caret.get(), 1, "the caret lands on the character boundary before the offset and is written back");
    let back = run_with(&fixture, "\nf");
    assert!(back.top() >= rect.get().top() - SNAP, "the caret's line, the first, scrolls back into view: {back:?} in {:?}", rect.get());
    fixture.type_text("X");
    fixture.idle(2);
    assert_eq!(*text.borrow(), "aXé\nb\nc\nd\ne\nf", "the typing goes in at the caret and replaces no selection");
    assert_eq!(caret.get(), 2, "the caret after the typing is written back as a byte offset");

    fixture.key(Key::ArrowRight, Modifiers::NONE);
    fixture.idle(2);
    assert_eq!(caret.get(), 4, "the user's caret move past the two-byte \"é\" writes its byte offset back");

    // Tab still inserts into a field that keeps the arrows.
    fixture.key(Key::Tab, Modifiers::NONE);
    fixture.idle(2);
    assert_eq!(*text.borrow(), "aXé\t\nb\nc\nd\ne\nf", "Tab inserts a tab at the caret and changes nothing else");
    assert_eq!(caret.get(), 5, "the caret advances past the inserted tab");

    // Page keys move the caret to the framework editor's ends and change no text.
    let before = text.borrow().clone();
    fixture.key(Key::PageDown, Modifiers::NONE);
    fixture.idle(2);
    assert_eq!(caret.get(), text.borrow().len(), "PageDown moves the caret to the end");
    let field = rect.get();
    let last = run_with(&fixture, "\nf");
    assert!(last.bottom() <= field.bottom() + SNAP, "PageDown scrolls the last line into view: {last:?} in {field:?}");
    fixture.key(Key::PageUp, Modifiers::NONE);
    fixture.idle(2);
    assert_eq!(caret.get(), 0, "PageUp moves the caret to the start");
    let first = run_with(&fixture, "aX");
    assert!(first.top() >= field.top() - SNAP, "PageUp scrolls the first line into view: {first:?} in {field:?}");
    assert_eq!(*text.borrow(), before, "the Page keys change no text");

    // A Page keeps its place among the pass's other caret keys: a caret move before it is erased by the
    // Page, and the last Page in one pass wins.
    fixture.frame(vec![input::key_press(Key::ArrowLeft, Modifiers::NONE), input::key_press(Key::PageDown, Modifiers::NONE)]);
    fixture.idle(2);
    assert_eq!(caret.get(), text.borrow().len(), "PageDown after ArrowLeft ends at the text end, not one character before");

    fixture.frame(vec![input::key_press(Key::PageDown, Modifiers::NONE), input::key_press(Key::PageUp, Modifiers::NONE)]);
    fixture.idle(2);
    assert_eq!(caret.get(), 0, "the last Page in one pass wins");

    fixture.frame(vec![input::key_press(Key::PageDown, Modifiers::NONE), input::key_press(Key::ArrowLeft, Modifiers::NONE)]);
    fixture.idle(2);
    assert_eq!(caret.get(), text.borrow().len() - 1, "an arrow after a Page continues from the Page's end");

    fixture.frame(vec![input::key_press(Key::ArrowRight, Modifiers::NONE), input::key_press(Key::PageUp, Modifiers::NONE)]);
    fixture.idle(2);
    assert_eq!(caret.get(), 0, "PageUp after ArrowRight ends at the text start, not one character in");
    assert_eq!(*text.borrow(), before, "the Page keys and arrows change no text");

    // A modified Page belongs to the app or the framework, not to the field.
    fixture.key(Key::PageDown, Modifiers::COMMAND);
    fixture.idle(2);
    assert_eq!(caret.get(), 0, "a modified PageDown leaves the caret alone");

    // The modifier's release can follow the Page in the same pass, so the pass reports no modifier held while the
    // Page's own event still carries one: that Page was modified, whatever the frame reports.
    fixture.frame(vec![input::key_press(Key::PageDown, Modifiers::COMMAND), Event::ModifiersChanged(Modifiers::NONE)]);
    fixture.idle(2);
    assert_eq!(caret.get(), 0, "a PageDown event carrying Cmd leaves the caret alone when the pass reports no modifier");

    // The modifier can go down after the Page in the same pass: the Page's own event still carries none,
    // so the field moves the caret even though the frame now reports Shift.
    fixture.frame(vec![input::key_press(Key::PageDown, Modifiers::NONE), Event::ModifiersChanged(Modifiers::SHIFT)]);
    fixture.idle(2);
    assert_eq!(caret.get(), text.borrow().len(), "a plain PageDown moves to the end when Shift goes down after it");
}

#[trial]
fn page_keys_reach_the_text_bounds_on_macos() {
    let text = Rc::new(RefCell::new("a\nb\nc".to_owned()));
    let caret = Rc::new(Cell::new(0usize));
    let (shown, bound) = (text.clone(), caret.clone());
    let mut fixture = Fixture::new(move |ui| {
        let mut at = bound.get();
        let mut held = shown.borrow_mut();
        TextField::new("Notes", Bind::bound(&mut *held)).lines(2).caret(Bind::bound(&mut at)).show(ui);
        drop(held);
        bound.set(at);
    });
    fixture.os(Os::Mac);
    fixture.settle();
    fixture.key(Key::Tab, Modifiers::NONE);
    fixture.settle();

    fixture.key(Key::PageDown, Modifiers::NONE);
    fixture.idle(2);
    assert_eq!(caret.get(), text.borrow().len(), "PageDown reaches the end on macOS");

    fixture.key(Key::PageUp, Modifiers::NONE);
    fixture.idle(2);
    assert_eq!(caret.get(), 0, "PageUp reaches the start on macOS");
}

/// The clear part empties the field in the pass that takes its click: the field's node reads empty after that one pass,
/// as an agent's click reply comes with it (the control channel answers with the pass that ran the input).
#[trial]
fn the_clear_part_empties_the_field_in_the_pass_of_its_click() {
    use craft_ui::testing::focus::AccessActionKind;
    let id = Rc::new(Cell::new(Id::NULL));
    let field = id.clone();
    // The app's own text, as a search panel's query is.
    let text = Rc::new(RefCell::new(String::from("abc")));
    let held = text.clone();
    let mut fixture = Fixture::new(move |ui| {
        let mut query = held.borrow_mut();
        field.set(TextField::search("Search", Bind::bound(&mut *query)).show(ui).response.id);
    });
    fixture.settle();
    assert_eq!(fixture.tree().value(id.get()), Some("abc"));
    let clear = fixture.part(id.get(), CLEAR).expect("a search field with text shows the clear part");
    fixture.access(AccessActionKind::Click, &clear);
    assert_eq!(text.borrow().as_str(), "", "the click emptied the text");
    assert_eq!(fixture.tree().value(id.get()), Some(""), "the field reads empty in the pass of the click");
}

/// A 200 × 120 form: `first`, then twenty text fields, in a scrolling stack a 100-point room caps, so the fields
/// overflow it.
fn scrolling_form(mut first: impl FnMut(&mut Ui) + 'static) -> Fixture {
    let texts = Rc::new(RefCell::new(vec![String::new(); 20]));
    let mut fixture = Fixture::new(move |ui| {
        Stack::new().fill_width().room_height(100.0).show(ui, |ui, _| {
            Stack::new().fill().scroll(Scroll::vertical()).show(ui, |ui, _| {
                first(ui);
                for (row, text) in texts.borrow_mut().iter_mut().enumerate() {
                    TextField::new(format!("Field {row}"), Bind::bound(text)).id_salt(row).show(ui);
                }
            });
        });
    });
    fixture.room(Vec2::new(200.0, 120.0)).settle();
    fixture
}

/// Home and End move the caret of a text field, so they leave the form around it where it is. Page Down scrolls the form.
#[trial]
fn end_in_a_text_field_keeps_the_form_still_and_page_down_scrolls_it() {
    let mut fixture = scrolling_form(|_| {});
    let field = fixture.by_label("Field 0").expect("the first field");
    fixture.click(&field).settle();
    let top = |fixture: &Fixture| fixture.by_label("Field 0").expect("the first field").rect.top();
    let before = top(&fixture);
    fixture.key(Key::End, Modifiers::NONE).settle();
    assert!((top(&fixture) - before).abs() <= SNAP, "End keeps the form still");
    fixture.key(Key::PageDown, Modifiers::NONE).settle();
    assert!(top(&fixture) < before - 1.0, "Page Down scrolls the form");
}

#[trial]
fn end_in_the_pass_that_tabs_into_a_text_field_keeps_the_form_still() {
    use craft_ui::buttons::Button;
    use craft_ui::testing::focus::AccessActionKind;

    let mut fixture = scrolling_form(|ui| {
        Button::new("Before").show(ui);
    });
    let button = fixture.by_label("Before").expect("the button shows");
    fixture.access(AccessActionKind::Focus, &button).settle();
    assert_eq!(fixture.tree().focused_key(), button.node);
    let top = |fixture: &Fixture| fixture.by_label("Field 0").expect("the first field").rect.top();
    let before = top(&fixture);
    fixture.frame(vec![input::key_press(Key::Tab, Modifiers::NONE), input::key_press(Key::End, Modifiers::NONE)]).settle();
    assert_eq!(fixture.tree().focused_key(), fixture.by_label("Field 0").expect("the first field").node);
    assert!((top(&fixture) - before).abs() <= SNAP, "End keeps the form still after Tab enters the field");
}

#[trial]
fn page_keys_move_the_multiline_caret_and_keep_the_form_still() {
    let text = Rc::new(RefCell::new("a\nb\nc".to_owned()));
    let caret = Rc::new(Cell::new(0usize));
    let (shown, bound) = (text.clone(), caret.clone());
    let mut fixture = scrolling_form(move |ui| {
        let mut at = bound.get();
        TextField::new("Notes", Bind::bound(&mut *shown.borrow_mut())).lines(2).max_lines(2).caret(Bind::bound(&mut at)).show(ui);
        bound.set(at);
    });
    let field = fixture.by_label("Notes").expect("the Notes field");
    fixture.click(&field).settle();
    let top = |fixture: &Fixture| fixture.by_label("Notes").expect("the Notes field").rect.top();
    let before = top(&fixture);
    fixture.key(Key::PageDown, Modifiers::NONE).settle();
    assert_eq!(caret.get(), text.borrow().len(), "Page Down moves the caret to the end");
    assert!((top(&fixture) - before).abs() <= SNAP, "Page Down keeps the form still");
    fixture.key(Key::PageUp, Modifiers::NONE).settle();
    assert_eq!(caret.get(), 0, "Page Up moves the caret to the start");
    assert!((top(&fixture) - before).abs() <= SNAP, "Page Up keeps the form still");
}

/// The wheel over a focused single-line text field, which has nothing to scroll or step, scrolls the form around it,
/// as native fields do; a focused number field under the pointer still steps by the wheel and keeps the form still.
#[trial]
fn the_wheel_over_a_focused_text_field_scrolls_the_form_around_it() {
    let name = Rc::new(RefCell::new(String::new()));
    let shown = Rc::clone(&name);
    let mut fixture = scrolling_form(move |ui| {
        TextField::new("Name", Bind::bound(&mut *shown.borrow_mut())).id_salt("name").show(ui);
    });
    let field = fixture.by_label("Name").expect("the Name field");
    fixture.click(&field).settle();
    assert!(fixture.focused_stop().is_some(), "the click focuses the Name field");
    fixture.frame(vec![pointer::moved(field.center())]);
    fixture.frame(vec![pointer::wheel(-40.0)]);
    fixture.idle(3);
    let moved = fixture.by_label("Name").expect("the Name field").rect;
    assert!(moved.top() < field.rect.top() - 1.0, "the wheel scrolls the form, moving the Name field up: {:?} to {moved:?}", field.rect);

    let value = Rc::new(Cell::new(Some(10.0)));
    let held = Rc::clone(&value);
    let mut fixture = scrolling_form(move |ui| {
        let mut current = held.get();
        NumberField::new("Size", Bind::bound(&mut current)).id_salt("size").range(0.0..=100.0).show(ui);
        held.set(current);
    });
    let field = fixture.by_label("Size").expect("the Size field");
    fixture.click(&field).settle();
    fixture.frame(vec![pointer::moved(field.center())]);
    fixture.frame(vec![pointer::wheel_lines(1.0)]);
    fixture.idle(3);
    assert_ne!(value.get(), Some(10.0), "the wheel steps the focused number field");
    let still = fixture.by_label("Size").expect("the Size field").rect;
    assert!((still.top() - field.rect.top()).abs() <= SNAP, "and the form stays put: {:?} to {still:?}", field.rect);
}

/// The wheel over a focused check box, which neither senses nor reads the wheel, scrolls the form around it; a range
/// slider, which senses the wheel only while focused (`Sense::WHEEL_Y_FOCUSED`), still steps its focused thumb and
/// keeps the form still.
#[trial]
fn the_wheel_over_a_focused_check_box_scrolls_the_form_and_a_focused_range_steps() {
    use craft_behavior::Mixed;
    use craft_ui::choice::Checkbox;
    use craft_ui::testing::focus::AccessActionKind;
    use craft_ui::value_drag::RangeSlider;

    let agreed = Rc::new(Cell::new(false));
    let shown = Rc::clone(&agreed);
    let mut fixture = scrolling_form(move |ui| {
        let mut on = shown.get();
        Checkbox::new(Bind::bound(&mut on)).label("Agree").id_salt("agree").show(ui);
        shown.set(on);
    });
    let check = fixture.by_label("Agree").expect("the Agree check box");
    fixture.access(AccessActionKind::Focus, &check).settle();
    assert!(fixture.focused_stop().is_some(), "the check box holds focus");
    fixture.frame(vec![pointer::moved(check.center())]);
    fixture.frame(vec![pointer::wheel(-40.0)]);
    fixture.idle(3);
    let moved = fixture.by_label("Agree").expect("the Agree check box").rect;
    assert!(moved.top() < check.rect.top() - 1.0, "the wheel scrolls the form, moving the check box up: {:?} to {moved:?}", check.rect);
    assert!(!agreed.get(), "the wheel leaves the check box's value alone");

    let start = (Mixed::Same(20.0), Mixed::Same(80.0));
    let range = Rc::new(Cell::new(start));
    let rect = Rc::new(Cell::new(Rect::NOTHING));
    let (held, seen) = (Rc::clone(&range), Rc::clone(&rect));
    let mut fixture = scrolling_form(move |ui| {
        let mut pair = held.get();
        seen.set(RangeSlider::new(Bind::bound(&mut pair), 0.0..=100.0).label("Hue").id_salt("hue").show(ui).response.rect);
        held.set(pair);
    });
    let slider = rect.get();
    // A click on the span between the thumbs focuses the nearer one and moves neither.
    fixture.click_at(slider.center()).settle();
    assert!(fixture.focused_stop().is_some_and(|(_, part)| part.is_some()), "the click focuses a thumb");
    assert_eq!(range.get(), start, "the click moves neither thumb");
    fixture.frame(vec![pointer::moved(slider.center())]);
    fixture.frame(vec![pointer::wheel_lines(1.0)]);
    fixture.idle(3);
    assert_ne!(range.get(), start, "the wheel steps the focused thumb");
    assert!((rect.get().top() - slider.top()).abs() <= SNAP, "and the form stays put: {slider:?} to {:?}", rect.get());
}

/// A field that keeps its text on Escape (`keeps_on_escape`, a live filter's query) commits the typing, lets focus
/// go and leaves the same Escape to its enclosing scope; it reports the focus loss as `text_lost_focus`.
#[trial]
fn a_field_that_keeps_its_text_on_escape_commits_leaves_focus_and_passes_the_escape_on() {
    let text = Rc::new(RefCell::new(String::new()));
    let (passed, lost, id) = (Rc::new(Cell::new(0_u32)), Rc::new(Cell::new(false)), Rc::new(Cell::new(Id::NULL)));
    // What the field reported: the commits and cancels of its events and the passes that reported a submit.
    let (commits, cancels, submits) = (Rc::new(Cell::new(0_u32)), Rc::new(Cell::new(0_u32)), Rc::new(Cell::new(0_u32)));
    let (shown, scope_saw, lost_seen, field) = (text.clone(), passed.clone(), lost.clone(), id.clone());
    let (seen_commits, seen_cancels, seen_submits) = (commits.clone(), cancels.clone(), submits.clone());
    let mut fixture = Fixture::new(move |ui| {
        let mut held = shown.borrow_mut();
        Stack::new().show(ui, |ui, body| {
            let out = TextField::new("Filter", Bind::bound(&mut *held)).keeps_on_escape().show(ui);
            field.set(out.response.id);
            lost_seen.set(lost_seen.get() || out.text_lost_focus);
            for event in out.events.iter() {
                match event {
                    craft_behavior::EditEvent::Commit { .. } => seen_commits.set(seen_commits.get() + 1),
                    craft_behavior::EditEvent::Cancel { .. } => seen_cancels.set(seen_cancels.get() + 1),
                    _ => {}
                }
            }
            seen_submits.set(seen_submits.get() + u32::from(out.submitted));
            if body.take_cancel() {
                scope_saw.set(scope_saw.get() + 1);
            }
        });
    });
    fixture.settle();
    fixture.key(Key::Tab, Modifiers::NONE);
    fixture.type_text("abc");
    fixture.idle(2);
    assert!(!lost.get(), "typing loses no focus");
    let (commits_before, cancels_before) = (commits.get(), cancels.get());
    fixture.key(Key::Escape, Modifiers::NONE);
    fixture.idle(3);
    assert_eq!(*text.borrow(), "abc", "Escape keeps the typed text");
    assert_eq!(commits.get() - commits_before, 1, "the open typing run commits exactly once");
    assert_eq!(cancels.get() - cancels_before, 0, "and nothing is cancelled");
    assert_eq!(submits.get(), 0, "the Escape submits nothing");
    assert_eq!(passed.get(), 1, "the enclosing scope gets the one Escape");
    assert_ne!(fixture.focused(), Some(id.get()), "the field lets focus go");
    assert!(lost.get(), "and reports the focus loss");
}

/// Without `keeps_on_escape` a plain field keeps its default: Escape over a typing run restores the text from before
/// it and the field takes that Escape; a search field still clears.
#[trial]
fn without_keeps_on_escape_plain_and_search_fields_keep_their_escape() {
    let (plain, search) = (Rc::new(RefCell::new(String::from("old"))), Rc::new(RefCell::new(String::new())));
    let passed = Rc::new(Cell::new(0_u32));
    let (a, b, scope_saw) = (plain.clone(), search.clone(), passed.clone());
    let mut fixture = Fixture::new(move |ui| {
        let (mut first, mut second) = (a.borrow_mut(), b.borrow_mut());
        Stack::new().show(ui, |ui, body| {
            TextField::new("Plain", Bind::bound(&mut *first)).id_salt("plain").select_on_focus().show(ui);
            TextField::search("Search", Bind::bound(&mut *second)).id_salt("search").show(ui);
            if body.take_cancel() {
                scope_saw.set(scope_saw.get() + 1);
            }
        });
    });
    fixture.settle();
    fixture.key(Key::Tab, Modifiers::NONE);
    fixture.type_text("new");
    fixture.idle(1);
    fixture.key(Key::Escape, Modifiers::NONE);
    fixture.idle(2);
    assert_eq!(*plain.borrow(), "old", "a plain field's Escape restores the text from before the run");
    assert_eq!(passed.get(), 0, "and the field takes that Escape");
    fixture.key(Key::Tab, Modifiers::NONE);
    fixture.idle(1);
    fixture.key(Key::Tab, Modifiers::NONE);
    fixture.type_text("q");
    fixture.idle(1);
    fixture.key(Key::Escape, Modifiers::NONE);
    fixture.idle(2);
    assert_eq!(*search.borrow(), "", "a search field's Escape still clears");
}

/// Escape in an empty search field with no popup or dialog over it gives up the focus, so the window's keys reach the
/// window again; with a query typed, the first Escape only clears it and the field keeps the focus for the next one.
#[trial]
fn escape_in_an_empty_search_field_gives_up_the_focus() {
    let query = Rc::new(RefCell::new(String::new()));
    let shown = query.clone();
    let mut fixture = Fixture::new(move |ui| {
        TextField::search("Search", Bind::bound(&mut *shown.borrow_mut())).show(ui);
    });
    fixture.settle();
    let field = fixture.by_label("Search").expect("the search field");
    fixture.click(&field).settle();
    assert!(fixture.focused_stop().is_some(), "the click focuses the empty search field");
    fixture.key(Key::Escape, Modifiers::NONE).settle();
    assert!(fixture.focused_stop().is_none(), "Escape in the empty field gives up the focus");

    let field = fixture.by_label("Search").expect("the search field");
    fixture.click(&field).type_text("abc").settle();
    assert_eq!(*query.borrow(), "abc", "the typing reached the query");
    fixture.key(Key::Escape, Modifiers::NONE).settle();
    assert_eq!(*query.borrow(), "", "the first Escape clears the query");
    assert!(fixture.focused_stop().is_some(), "and the field keeps the focus");
    fixture.key(Key::Escape, Modifiers::NONE).settle();
    assert!(fixture.focused_stop().is_none(), "the next Escape, on the empty field, gives it up");
}

/// `text_lost_focus` reports a real focus loss without an edit, and nothing while the field keeps focus.
#[trial]
fn text_lost_focus_reports_a_focus_loss_without_an_edit() {
    let (first, second) = (Rc::new(RefCell::new(String::from("one"))), Rc::new(RefCell::new(String::from("two"))));
    let lost = Rc::new(Cell::new(0_u32));
    let (a, b, seen) = (first.clone(), second.clone(), lost.clone());
    let mut fixture = Fixture::new(move |ui| {
        let out = TextField::new("First", Bind::bound(&mut *a.borrow_mut())).id_salt("first").show(ui);
        if out.text_lost_focus {
            seen.set(seen.get() + 1);
        }
        TextField::new("Second", Bind::bound(&mut *b.borrow_mut())).id_salt("second").show(ui);
    });
    fixture.settle();
    fixture.key(Key::Tab, Modifiers::NONE);
    fixture.idle(3);
    assert_eq!(lost.get(), 0, "a focused field reports no loss");
    fixture.key(Key::Tab, Modifiers::NONE);
    fixture.idle(3);
    assert_eq!(lost.get(), 1, "Tab off the unedited field reports one loss");
    assert_eq!(*first.borrow(), "one", "and edits nothing");
}

/// A field that keeps its text on Escape does so only while it can be edited: one that went read-only in the middle of
/// a typing run takes Escape as a plain field does, so the run is cancelled, not committed. (A read-only component
/// refuses every event that carries a value, so the cancel reaches the app as an event and writes nothing back.)
#[trial]
fn a_field_that_went_read_only_mid_run_cancels_its_run_on_escape() {
    let text = Rc::new(RefCell::new(String::from("old")));
    let read_only = Rc::new(Cell::new(false));
    let events = Rc::new(RefCell::new(Vec::new()));
    let id = Rc::new(Cell::new(Id::NULL));
    let (shown, locked, log, field) = (text.clone(), read_only.clone(), events.clone(), id.clone());
    let mut fixture = Fixture::new(move |ui| {
        let mut held = shown.borrow_mut();
        let out = TextField::new("Filter", Bind::bound(&mut *held)).keeps_on_escape().select_on_focus().read_only(locked.get()).show(ui);
        field.set(out.response.id);
        log.borrow_mut().extend(out.events.iter().map(|event| match event {
            craft_behavior::EditEvent::Commit { .. } => "commit",
            craft_behavior::EditEvent::Cancel { .. } => "cancel",
            _ => "other",
        }));
    });
    fixture.settle();
    fixture.key(Key::Tab, Modifiers::NONE);
    fixture.type_text("new");
    fixture.idle(2);
    assert_eq!(*text.borrow(), "new", "the typing reached the binding");
    read_only.set(true);
    fixture.idle(2);
    events.borrow_mut().clear();
    fixture.key(Key::Escape, Modifiers::NONE);
    fixture.idle(3);
    assert!(!events.borrow().contains(&"commit"), "the run is not committed: {:?}", events.borrow());
    assert!(events.borrow().contains(&"cancel"), "the run is cancelled: {:?}", events.borrow());
    // The draft is gone: the field shows the host's value again, not the text typed before the run ended.
    *text.borrow_mut() = String::from("host");
    fixture.idle(3);
    assert_eq!(fixture.tree().value(id.get()), Some("host"), "the field shows the host's value");
}

/// A kept Escape that closes the popover the field sits in hands focus back to the popover's opener, as any Escape that
/// closes it does: the field is let go only after the popover's focus restoration has found it holding the focus.
#[trial]
fn a_kept_escape_that_closes_its_popover_returns_focus_to_the_opener() {
    use craft_ui::buttons::Button;
    use craft_ui::popover::Popover;
    use craft_ui::testing::contract::clicked;
    let open = Rc::new(Cell::new(false));
    let text = Rc::new(RefCell::new(String::new()));
    let opener_id = Rc::new(Cell::new(Id::NULL));
    let (shown, held, opener_seen) = (open.clone(), text.clone(), opener_id.clone());
    let mut fixture = Fixture::new(move |ui| {
        let opener = Button::new("Filter options").show(ui);
        opener_seen.set(opener.response.id);
        let mut is_open = shown.get();
        if clicked(&opener) {
            is_open = !is_open;
        }
        Popover::new("Filter", Bind::bound(&mut is_open)).opened_by(&opener).show(ui, |ui, _| {
            let mut query = held.borrow_mut();
            TextField::new("Query", Bind::bound(&mut *query)).keeps_on_escape().show(ui);
        });
        shown.set(is_open);
    });
    fixture.settle();
    let button = fixture.by_label("Filter options").expect("the opener");
    fixture.click(&button);
    fixture.idle(4);
    assert!(open.get() && fixture.by_label("Query").is_some(), "the popover opened on its field");
    fixture.type_text("ab");
    fixture.idle(2);
    fixture.key(Key::Escape, Modifiers::NONE);
    fixture.idle(6);
    assert_eq!(*text.borrow(), "ab", "the kept Escape keeps the text");
    assert!(!open.get(), "the Escape closed the popover");
    assert_eq!(fixture.focused(), Some(opener_id.get()), "focus returned to the opener");
}

/// The placeholder colour and the fill under it that an empty field paints, in either look.
fn placeholder_on_fill(mode: craft_theme::Mode, look: craft_ui::style::FieldLook) -> (egui::Color32, egui::Color32) {
    let mut fixture = Fixture::new(move |ui| {
        TextField::search("Search", Bind::given(String::new())).look(look).placeholder("Find a command").show(ui);
    });
    fixture.theme(mode, craft_theme::Contrast::Standard).settle();
    let shapes = fixture.frame_shapes();
    let hint = shapes
        .iter()
        .find_map(|shape| match shape {
            egui::Shape::Text(text) if text.galley.text() == "Find a command" => {
                Some((text.visual_bounding_rect(), text.galley.rows.iter().flat_map(|row| row.row.visuals.mesh.vertices.iter()).next()?.color))
            }
            _ => None,
        })
        .expect("the empty field paints its placeholder");
    let fill = shapes
        .iter()
        .filter_map(|shape| match shape {
            egui::Shape::Rect(rect) if rect.fill.a() == 255 && rect.rect.contains_rect(hint.0) => Some(rect),
            _ => None,
        })
        .min_by(|a, b| a.rect.area().total_cmp(&b.rect.area()))
        .expect("the field paints its fill under the placeholder")
        .fill;
    (hint.1, fill)
}

/// A quiet field (a bar's search box) sits on the bar's fill, where the faint placeholder of other fields falls under
/// the 4.5:1 text contrast: its placeholder reads at 4.5:1 on its own fill in light and dark, and other fields keep
/// theirs.
#[trial]
fn a_quiet_field_placeholder_reads_on_its_fill_and_other_fields_keep_theirs() {
    use craft_ui::style::FieldLook;
    let ratio = |a: egui::Color32, b: egui::Color32| {
        craft_theme::contrast_ratio(craft_theme::Rgba::rgb(a.r(), a.g(), a.b()), craft_theme::Rgba::rgb(b.r(), b.g(), b.b()))
    };
    for mode in [craft_theme::Mode::Light, craft_theme::Mode::Dark] {
        let (quiet, fill) = placeholder_on_fill(mode, FieldLook::Quiet);
        let (plain, _) = placeholder_on_fill(mode, FieldLook::Normal);
        assert!(ratio(quiet, fill) >= 4.5, "{mode:?}: the quiet placeholder reads at {:.2}:1 on its fill", ratio(quiet, fill));
        assert_ne!(plain, quiet, "{mode:?}: other fields keep their own placeholder colour");
    }
}

/// An inline field (an outline's line) paints no box of its own at rest, so its text reads as the text around it; a
/// normal field paints its fill and edge, and the inline one shows its edge once it holds focus.
#[trial]
fn an_inline_field_paints_no_box_until_it_holds_focus() {
    use craft_ui::style::FieldLook;
    let boxed = |look: FieldLook, focus: bool| {
        let rect = Rc::new(Cell::new(Rect::NOTHING));
        let seen = rect.clone();
        let mut fixture = Fixture::new(move |ui| {
            seen.set(TextField::new("Slide title", Bind::given(String::from("Aurora"))).look(look).show(ui).response.rect);
        });
        fixture.settle();
        if focus {
            fixture.key(Key::Tab, Modifiers::NONE);
            fixture.settle();
        }
        let field = rect.get();
        fixture.frame_shapes().iter().any(|shape| match shape {
            egui::Shape::Rect(painted) => {
                let near = (painted.rect.min - field.min).length() <= 2.0 && (painted.rect.max - field.max).length() <= 2.0;
                near && (painted.fill.a() > 0 || (painted.stroke.width > 0.0 && painted.stroke.color.a() > 0))
            }
            _ => false,
        })
    };
    assert!(boxed(FieldLook::Normal, false), "a normal field paints its box");
    assert!(!boxed(FieldLook::Inline, false), "an inline field paints no box at rest");
    assert!(boxed(FieldLook::Inline, true), "a focused inline field shows its edge");
}

/// Replacement spends only the selected UTF-16 units and leaves both suffix and caret intact.
#[trial]
fn utf16_budget_preserves_selected_replacement_and_caret() {
    let text = Rc::new(RefCell::new("abTAIL".to_owned()));
    let value = text.clone();
    let mut fixture = Fixture::new(move |ui| {
        TextField::new("Name", Bind::bound(&mut *value.borrow_mut())).max_utf16_units(6).show(ui);
    });
    fixture.settle().key(Key::Tab, Modifiers::NONE).key(Key::Home, Modifiers::NONE);
    fixture.key(Key::ArrowRight, Modifiers::NONE).key(Key::ArrowRight, Modifiers::NONE);
    fixture.key(Key::ArrowRight, Modifiers::SHIFT).key(Key::ArrowRight, Modifiers::SHIFT);
    fixture.frame(vec![egui::Event::Paste("😀Z".to_owned())]);
    assert_eq!(&*text.borrow(), "ab😀IL");
    fixture.type_text("Q");
    assert_eq!(&*text.borrow(), "ab😀IL");
    fixture.key(Key::Backspace, Modifiers::NONE).type_text("x");
    assert_eq!(&*text.borrow(), "abxIL");
}

/// Selected text in a field lies on the theme's selected-text fill, the one the editor, notes and tables read, and the
/// field's soft accent stays out of it.
#[trial]
fn a_fields_selection_paints_the_selected_text_fill() {
    let fills = Rc::new(Cell::new((craft_theme::Rgba::TRANSPARENT, craft_theme::Rgba::TRANSPARENT)));
    let seen = fills.clone();
    let text = Rc::new(RefCell::new(String::from("Selected words")));
    let mut fixture = Fixture::new(move |ui| {
        let env = craft_ui::runtime::env::Env::of(ui);
        let color = &env.tokens.tokens().color;
        seen.set((color.state.text_selection, color.accent.soft));
        TextField::new("Text", Bind::bound(&mut *text.borrow_mut())).show(ui);
    });
    fixture.settle().key(Key::Tab, Modifiers::NONE).key(Key::A, Modifiers::COMMAND);
    let (selection, soft) = fills.get();
    assert_ne!(selection, soft, "the theme tells the two fills apart");
    let galleys: Vec<_> = fixture
        .frame_shapes()
        .into_iter()
        .filter_map(|shape| match shape {
            egui::Shape::Text(text) => Some(text.galley),
            _ => None,
        })
        .collect();
    let colors: Vec<egui::Color32> =
        galleys.iter().flat_map(|galley| galley.rows.iter().flat_map(|row| row.row.visuals.mesh.vertices.iter().map(|v| v.color))).collect();
    let (selection, soft) = (craft_ui::style::rgba_color(selection), craft_ui::style::rgba_color(soft));
    assert!(colors.contains(&selection), "the selection lies on state.text_selection {selection:?}");
    assert!(!colors.contains(&soft), "and not on accent.soft {soft:?}");
}

/// A search field over a kept value empties it on its clear part, as one over the app's own text does: the field's
/// shown value is the query a panel filters by (PdfCraft's Bookmarks search). Retyping starts a fresh query.
#[trial]
fn a_kept_search_field_empties_on_its_clear_part() {
    let shown = Rc::new(RefCell::new(None::<String>));
    let id = Rc::new(Cell::new(Id::NULL));
    let (seen, field) = (shown.clone(), id.clone());
    let mut fixture = Fixture::new(move |ui| {
        let out = TextField::search("Search", Bind::<String>::kept()).show(ui);
        field.set(out.response.id);
        *seen.borrow_mut() = match out.shown {
            Some(craft_behavior::Mixed::Same(text)) => Some(text.as_str().to_owned()),
            _ => None,
        };
    });
    fixture.settle();
    let node = fixture.node_of(id.get()).expect("the field's node");
    fixture.click(&node);
    fixture.type_text("child B");
    fixture.idle(3);
    assert_eq!(shown.borrow().as_deref(), Some("child B"));
    let clear = fixture.part(id.get(), CLEAR).expect("a search field with text shows the clear part");
    fixture.click(&clear);
    fixture.idle(3);
    assert_eq!(shown.borrow().as_deref(), Some(""), "the clear part empties the kept value");
    assert_eq!(fixture.tree().value(id.get()), Some(""), "the field reads empty");
    fixture.type_text("other");
    fixture.idle(3);
    assert_eq!(shown.borrow().as_deref(), Some("other"), "retyping starts a new query");
}
