//! The Word Paragraph dialog's pages: a check box whose paragraphs differ stays mixed across page switches until clicked;
//! the contextual spacing box.

use craft_behavior::{Mixed, Proposal};
use craft_text::ui::character::{
    AsianTypography, LineBreakOptions, ParagraphControls, ParagraphDialog, ParagraphFormat, ParagraphTab, ParagraphValues,
};
use craft_text::ui::tabs_dialog::TabStopsDialog;
use craft_ui::buttons::Button;
use craft_ui::contract::{Props as _, Show as _, ShowContainer as _};
use craft_ui::dialog::{DialogStack, StackDialog as _};
use craft_ui::layout_components::Stack;
use craft_ui::testing::{Fixture, trial};
use egui::{Rect, Ui, Vec2};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

fn toggled(fixture: &Fixture, label: &str) -> Option<Mixed<bool>> {
    let target = fixture.by_label(label).unwrap_or_else(|| panic!("{label} is shown"));
    fixture.tree().toggled_of(target.node)
}

/// The app's reason for refusing OK still shows after a refused list, which leaves the page; a taken list ends it.
#[trial]
fn a_refused_list_leaves_the_page_and_the_shown_refusal_of_ok() {
    let dialog = Rc::new(RefCell::new(ParagraphDialog::new(ParagraphFormat::default()).word(true).held_ok()));
    let shown = Rc::clone(&dialog);
    let mut fixture = Fixture::new(move |ui| {
        let _ = shown.borrow_mut().show(ui, &DialogStack::default());
    });
    fixture.idle(30);
    let ctx = fixture.ctx().clone();
    assert!(dialog.borrow_mut().confirm(&ctx).is_none(), "a held OK files its answer");
    assert!(dialog.borrow_mut().take_ok().is_some());
    dialog.borrow_mut().answer_ok(Err("Not allowed".into()));
    fixture.idle(4);
    assert!(fixture.by_label("Not allowed").is_some(), "the refusal is shown");
    let before = dialog.borrow().json_fields();
    let page = serde_json::to_value(ParagraphTab::LineAndPageBreaks).expect("a page's name");
    let list = [("tab", page), ("noSuchField", serde_json::json!(1))].map(|(field, value)| (field.to_owned(), value));
    let refused = dialog.borrow_mut().set_json_fields(&ctx, &list);
    assert!(refused.as_ref().is_err_and(|message| message.contains("noSuchField")), "the unknown field refuses the list: {refused:?}");
    fixture.idle(4);
    assert_eq!(dialog.borrow().json_fields(), before);
    assert!(fixture.by_label("Not allowed").is_some(), "the refusal is still shown");
    assert_eq!(dialog.borrow_mut().set_json_fields(&ctx, &list[..1]), Ok(()));
    fixture.idle(4);
    assert!(fixture.by_label("Not allowed").is_none(), "a taken list ends the refusal");
}

#[trial]
fn word_paragraph_tabs_leave_mixed_boxes_unset_until_clicked() {
    let format = ParagraphFormat { breaks: Some(LineBreakOptions::default()), asian: Some(AsianTypography::default()), ..ParagraphFormat::default() };
    let dialog = Rc::new(RefCell::new(ParagraphDialog::new(format).word(true).held_ok().tab(ParagraphTab::LineAndPageBreaks)));
    let shown = dialog.clone();
    let mut fixture = Fixture::new(move |ui| {
        let _ = shown.borrow_mut().show(ui, &DialogStack::default());
    });
    fixture.idle(30);
    assert!(matches!(toggled(&fixture, "Keep with next"), Some(Mixed::Mixed)), "a box whose paragraphs differ is shown mixed");

    let asian = fixture.by_label("Asian Typography").expect("the Asian Typography tab is shown");
    fixture.click(&asian).idle(4);
    assert!(matches!(toggled(&fixture, "Apply Asian line-breaking rules (kinsoku)"), Some(Mixed::Mixed)), "the other page's box is mixed too");
    let breaks = fixture.by_label("Line and Page Breaks").expect("the Line and Page Breaks tab is shown");
    fixture.click(&breaks).idle(4);
    assert!(matches!(toggled(&fixture, "Keep with next"), Some(Mixed::Mixed)), "switching pages does not decide a mixed box");

    let keep = fixture.by_label("Keep with next").expect("the box is shown");
    fixture.click(&keep).idle(4);
    assert!(matches!(toggled(&fixture, "Keep with next"), Some(Mixed::Same(true))), "a click checks the box");

    let ok = fixture.by_label("OK").expect("OK is shown");
    fixture.click(&ok).idle(4);
    let answer = dialog.borrow_mut().take_ok().expect("OK filed its answer");
    let breaks = answer.format.breaks.expect("the page is answered");
    assert_eq!(breaks.keep_with_next, Some(true));
    assert_eq!(breaks.widow_control, None, "a box left alone stays unset");
    assert_eq!(answer.format.asian.expect("the page is answered").kinsoku, None);
}

/// "Don't add space between paragraphs of the same style" under the spacing rows: shown mixed for paragraphs that
/// differ, a click turns it on, and the answer carries it.
#[trial]
fn a_mixed_contextual_spacing_box_clicked_is_on_in_the_answer() {
    const LABEL: &str = "Don't add space between paragraphs of the same style";
    let format = ParagraphFormat { contextual_spacing: Some(None), ..ParagraphFormat::default() };
    let dialog = Rc::new(RefCell::new(ParagraphDialog::new(format).word(true).held_ok()));
    let shown = dialog.clone();
    let mut fixture = Fixture::new(move |ui| {
        let _ = shown.borrow_mut().show(ui, &DialogStack::default());
    });
    fixture.idle(30);
    assert!(matches!(toggled(&fixture, LABEL), Some(Mixed::Mixed)), "paragraphs that differ show the box mixed");
    let boxed = fixture.by_label(LABEL).expect("the box is shown");
    fixture.click(&boxed).idle(4);
    assert!(matches!(toggled(&fixture, LABEL), Some(Mixed::Same(true))), "a click turns the mixed box on");

    let ok = fixture.by_label("OK").expect("OK is shown");
    fixture.click(&ok).idle(4);
    let answer = dialog.borrow_mut().take_ok().expect("OK filed its answer");
    assert_eq!(answer.format.contextual_spacing, Some(Some(true)), "the answer carries the box");
}

/// Drawn bare, for a window of its own that has the title and close button, the dialog shows its pages and its OK,
/// Cancel and Tabs… without its own close box, and OK still files the answer.
#[trial]
fn a_bare_dialog_has_no_close_box_of_its_own_and_ok_answers() {
    let shown_with = |bare: bool| {
        let format =
            ParagraphFormat { breaks: Some(LineBreakOptions::default()), asian: Some(AsianTypography::default()), ..ParagraphFormat::default() };
        let dialog = Rc::new(RefCell::new(ParagraphDialog::new(format).word(true).held_ok().bare(bare)));
        let shown = dialog.clone();
        let mut fixture = Fixture::new(move |ui| {
            let _ = shown.borrow_mut().show(ui, &DialogStack::default());
        });
        fixture.idle(30);
        (dialog, fixture)
    };
    let (_, framed) = shown_with(false);
    assert!(framed.by_label("Close").is_some(), "the dialog over a window has its own close box");

    let (dialog, mut fixture) = shown_with(true);
    assert!(fixture.by_label("Close").is_none(), "the bare dialog leaves the close box to its window");
    for label in ["Line and Page Breaks", "Asian Typography", "OK", "Cancel"] {
        assert!(fixture.by_label(label).is_some(), "{label} is shown");
    }
    let ok = fixture.by_label("OK").expect("OK is shown");
    fixture.click(&ok).idle(4);
    assert!(dialog.borrow_mut().take_ok().is_some(), "OK filed its answer");
}

/// With a Tabs page (the dialog in a window of its own), Tabs is a fourth page instead of the Tabs… button: a stop
/// set there comes back in OK's answer with the paragraph's format.
#[trial]
fn a_tabs_page_replaces_the_button_and_ok_answers_its_stops() {
    let format = ParagraphFormat { breaks: Some(LineBreakOptions::default()), asian: Some(AsianTypography::default()), ..ParagraphFormat::default() };
    let dialog = ParagraphDialog::new(format).word(true).held_ok().bare(true).tabs_page(TabStopsDialog::new(Vec::new(), 36.0));
    let dialog = Rc::new(RefCell::new(dialog));
    let shown = dialog.clone();
    let mut fixture = Fixture::new(move |ui| {
        let _ = shown.borrow_mut().show(ui, &DialogStack::default());
    });
    fixture.idle(30);
    assert!(fixture.by_label("Tabs…").is_none(), "the page takes the button's place");
    let page = fixture.by_label("Tabs").expect("the Tabs page's tab is shown");
    fixture.click(&page).idle(4);
    let set = fixture.by_label("Set").expect("the Tabs page shows the stops' buttons");
    fixture.click(&set).idle(4);
    let ok = fixture.by_label("OK").expect("OK is shown");
    fixture.click(&ok).idle(4);
    let answer = dialog.borrow_mut().take_ok().expect("OK filed its answer");
    let tabs = answer.tabs.expect("the answer carries the Tabs page");
    assert!(!tabs.stops.is_empty(), "the stop set on the page is in the answer");
    assert!(!answer.open_tabs, "no second dialog is asked for");
}

/// A Tabs page on a dialog without Word's pages has no strip to reach it, so the Tabs… button stays.
#[trial]
fn a_tabs_page_without_the_word_pages_keeps_the_tabs_button() {
    let dialog = ParagraphDialog::new(ParagraphFormat::default()).held_ok().bare(true).tabs_page(TabStopsDialog::new(Vec::new(), 36.0));
    let dialog = Rc::new(RefCell::new(dialog));
    let shown = dialog.clone();
    let mut fixture = Fixture::new(move |ui| {
        let _ = shown.borrow_mut().show(ui, &DialogStack::default());
    });
    fixture.idle(30);
    let tabs = fixture.by_label("Tabs…").expect("the Tabs… button stays");
    fixture.click(&tabs).idle(4);
    assert!(dialog.borrow_mut().take_ok().expect("Tabs… filed its answer").open_tabs, "Tabs… asks for the Tabs dialog");
}

/// A bare dialog's refused answer shows its reason until a field changes; a stop set on the Tabs page is a change.
#[trial]
fn a_bare_dialog_shows_a_refusal_until_a_stop_changes() {
    let format = ParagraphFormat { breaks: Some(LineBreakOptions::default()), asian: Some(AsianTypography::default()), ..ParagraphFormat::default() };
    let dialog = ParagraphDialog::new(format).word(true).held_ok().bare(true).tabs_page(TabStopsDialog::new(Vec::new(), 36.0));
    let dialog = Rc::new(RefCell::new(dialog));
    let shown = dialog.clone();
    let mut fixture = Fixture::new(move |ui| {
        let _ = shown.borrow_mut().show(ui, &DialogStack::default());
    });
    fixture.idle(30);
    let ok = fixture.by_label("OK").expect("OK is shown");
    fixture.click(&ok).idle(4);
    assert!(dialog.borrow_mut().take_ok().is_some(), "OK filed its answer");
    dialog.borrow_mut().answer_ok(Err("Not allowed".into()));
    fixture.idle(4);
    assert!(fixture.by_label("Not allowed").is_some(), "the refusal is shown");
    let page = fixture.by_label("Tabs").expect("the Tabs page's tab is shown");
    fixture.click(&page).idle(4);
    let set = fixture.by_label("Set").expect("the Tabs page shows the stops' buttons");
    fixture.click(&set).idle(4);
    assert!(fixture.by_label("Not allowed").is_none(), "a stop set on the page ends the refusal");
}

/// The Paragraph panel's Tabs page over a paragraph without stops: the Enter that ends typing in Default tab stops takes
/// the value and leaves the dialog open (the reported bug: it answered OK).
#[trial]
fn enter_in_default_tab_stops_on_the_tabs_page_leaves_the_dialog_open() {
    let format = ParagraphFormat { breaks: Some(LineBreakOptions::default()), asian: Some(AsianTypography::default()), ..ParagraphFormat::default() };
    let dialog = ParagraphDialog::new(format).word(true).held_ok().bare(true).tabs_page(TabStopsDialog::new(Vec::new(), 36.0));
    let dialog = Rc::new(RefCell::new(dialog));
    let shown = dialog.clone();
    let mut fixture = Fixture::new(move |ui| {
        let _ = shown.borrow_mut().show(ui, &DialogStack::default());
    });
    fixture.idle(30);
    let page = fixture.by_label("Tabs").expect("the Tabs page's tab is shown");
    fixture.click(&page).idle(4);
    let field = fixture.by_label("Default tab stops:").expect("the default interval's field");
    fixture.click(&field).idle(4);
    fixture.key(egui::Key::A, egui::Modifiers::COMMAND).type_text("50").key(egui::Key::Enter, egui::Modifiers::NONE).idle(4);
    assert!(dialog.borrow_mut().take_ok().is_none(), "the Enter that ends the edit files no answer");
    fixture.key(egui::Key::Enter, egui::Modifiers::NONE).idle(4);
    assert!(dialog.borrow_mut().take_ok().is_some(), "the next Enter is OK");
}

/// The Paragraph panel's Tabs page, on the Default tab stops field. `typed` is typed there after a click; `rerun` makes
/// egui run the frame of the first Enter twice (a layout change asks for it). Returns whether that Enter answered, and
/// whether the Enter after it did.
fn enters_in_default_tab_stops(typed: Option<&str>, rerun: bool) -> (bool, bool) {
    let format = ParagraphFormat { breaks: Some(LineBreakOptions::default()), asian: Some(AsianTypography::default()), ..ParagraphFormat::default() };
    let dialog = ParagraphDialog::new(format).word(true).held_ok().bare(true).tabs_page(TabStopsDialog::new(Vec::new(), 36.0));
    let dialog = Rc::new(RefCell::new(dialog));
    let discard = Rc::new(std::cell::Cell::new(false));
    let (shown, again) = (dialog.clone(), discard.clone());
    let mut fixture = Fixture::new(move |ui| {
        if again.take() {
            ui.ctx().request_discard("the frame runs twice");
        }
        let _ = shown.borrow_mut().show(ui, &DialogStack::default());
    });
    fixture.idle(30);
    let page = fixture.by_label("Tabs").expect("the Tabs page's tab is shown");
    fixture.click(&page).idle(4);
    let field = fixture.by_label("Default tab stops:").expect("the default interval's field");
    fixture.click(&field).idle(4);
    if let Some(text) = typed {
        fixture.key(egui::Key::A, egui::Modifiers::COMMAND).type_text(text);
    }
    discard.set(rerun);
    fixture.key(egui::Key::Enter, egui::Modifiers::NONE).idle(4);
    let first = dialog.borrow_mut().take_ok().is_some();
    fixture.key(egui::Key::Enter, egui::Modifiers::NONE).idle(4);
    (first, dialog.borrow_mut().take_ok().is_some())
}

/// Clicked into without an edit, the field still holds the first Enter (Set is the default button meanwhile); the next
/// Enter is OK. Also when egui runs the first Enter's frame twice.
#[trial]
fn enter_in_a_field_only_clicked_into_or_in_a_rerun_frame_leaves_the_dialog_open() {
    assert_eq!(enters_in_default_tab_stops(None, false), (false, true), "clicked into, not edited");
    assert_eq!(enters_in_default_tab_stops(Some("50"), true), (false, true), "edited, the Enter's frame run twice");
}

/// The command key follows the host's result path even on cancellation, which has no typed answer to carry it.
#[trial]
fn text_dialog_results_keep_the_opt_in_command_key_on_cancel_and_accept() {
    use craft_text::ui::hyperlink::{CurrentLink, HyperlinkDialog};
    use craft_text::ui::spelling::CheckSpellingDialog;
    use craft_text::ui::tabs_dialog::TabStopsDialog;
    use craft_ui::dialog::{DialogHost, DialogResult, StackDialog};

    fn canceled<D: StackDialog>(plain: D, keyed: D, ctx: &egui::Context, expected: &str) {
        let mut host = DialogHost::new();
        host.open(plain);
        assert!(host.cancel::<D>(ctx));
        let (result, key) = host.take_keyed::<D>().expect("the cancellation is retained");
        assert!(matches!(result, DialogResult::Cancel));
        assert!(key.is_none(), "existing callers stay unkeyed");
        host.open(keyed);
        assert!(host.cancel::<D>(ctx));
        let (result, key) = host.take_keyed::<D>().expect("the keyed cancellation is retained");
        assert!(matches!(result, DialogResult::Cancel));
        assert_eq!(key.as_deref(), Some(expected));
    }

    let ctx = egui::Context::default();
    let key = String::from("text-command");
    canceled(ParagraphDialog::new(ParagraphFormat::default()), ParagraphDialog::new(ParagraphFormat::default()).key(key.clone()), &ctx, &key);
    canceled(TabStopsDialog::new(Vec::new(), 36.0), TabStopsDialog::new(Vec::new(), 36.0).key(key.clone()), &ctx, &key);
    canceled(HyperlinkDialog::new(CurrentLink::None, None), HyperlinkDialog::new(CurrentLink::None, None).key(key.clone()), &ctx, &key);
    canceled(CheckSpellingDialog::new(Vec::new()), CheckSpellingDialog::new(Vec::new()).key(key.clone()), &ctx, &key);
    #[cfg(feature = "find")]
    {
        use craft_text::ui::find::{FindReplaceDialog, FindTab};
        canceled(FindReplaceDialog::new("", FindTab::Find), FindReplaceDialog::new("", FindTab::Find).key(key.clone()), &ctx, &key);
    }
    let mut host = DialogHost::new();
    host.open(ParagraphDialog::new(ParagraphFormat::default()).key(key.clone()));
    assert!(host.confirm::<ParagraphDialog>(&ctx));
    let (result, accepted_key) = host.take_keyed::<ParagraphDialog>().expect("the acceptance is retained");
    assert!(matches!(result, DialogResult::Ok(_)));
    assert_eq!(accepted_key.as_deref(), Some(key.as_str()));
}

/// A container measured around the controls and then shown at the measured width, as a pop-out shows its body: the
/// controls' group spans the room, so the indent and spacing fields that fill it are inside the group and not cut at
/// its edge.
#[trial]
fn paragraph_fields_stay_inside_the_controls_in_a_measured_container() {
    const WIDTH: f32 = 290.0;
    const EDGE: f32 = 0.5;
    let values = ParagraphValues::default();
    let mut fixture = Fixture::new(move |ui| {
        let controls = |ui: &mut Ui| {
            ParagraphControls::new("Paragraph", &values).show(ui);
        };
        let _ = Stack::new().id_salt("measured").measure_in(ui, Proposal::Width(WIDTH), |ui, _| controls(ui));
        let room = Rect::from_min_size(ui.max_rect().min, Vec2::new(WIDTH, 2000.0));
        Stack::new().id_salt("measured").fill_width().show_at(ui, room, |ui, _| controls(ui));
    });
    fixture.room(Vec2::new(800.0, 2000.0)).settle();
    let group = fixture.by_label("Paragraph").expect("the controls' group is shown").rect;
    assert!(group.width() >= WIDTH - EDGE, "the controls span the {WIDTH} pt room: {group:?}");
    for label in ["Indent left margin", "Indent right margin", "Indent first line", "Add space before paragraph", "Add space after paragraph"] {
        let field = fixture.by_label(label).unwrap_or_else(|| panic!("{label} is shown"));
        assert!(group.expand(EDGE).contains_rect(field.rect), "{label} {:?} is inside the controls {group:?}", field.rect);
        let chevron = craft_ui::testing::pointer::part_rect_of_node(fixture.ctx(), field.node.into(), craft_behavior::PartKey::new("presets"));
        assert!(chevron.is_none(), "{label} has no empty preset dropdown");
    }
    assert!(fixture.by_label("Presets").is_none(), "the empty preset buttons are also absent from accessibility");
}

/// The host's rows between the alignment rows and the indents count in the controls' measured height: a container
/// measured around the controls is as tall as it shows, so a flyout sized by that measure reaches Hyphenate.
#[trial]
fn the_rows_between_count_in_the_measured_height_of_the_paragraph_controls() {
    const WIDTH: f32 = 290.0;
    let values = ParagraphValues::default();
    let seen = Rc::new(Cell::new((Vec2::ZERO, Rect::NOTHING)));
    let out = Rc::clone(&seen);
    let mut fixture = Fixture::new(move |ui| {
        let controls = |ui: &mut Ui| {
            ParagraphControls::new("Paragraph", &values).show_with(ui, |ui| {
                Button::new("Host row").show(ui);
            });
        };
        let measured = Stack::new().id_salt("measured").measure_in(ui, Proposal::Width(WIDTH), |ui, _| controls(ui));
        let room = Rect::from_min_size(ui.max_rect().min, Vec2::new(WIDTH, 2000.0));
        let shown = Stack::new().id_salt("measured").show_at(ui, room, |ui, _| controls(ui));
        out.set((measured, shown.output.rect));
    });
    fixture.room(Vec2::new(800.0, 2000.0)).settle();
    let (measured, shown) = seen.get();
    let host = fixture.by_label("Host row").expect("the host's row is shown");
    let hyphenate = fixture.by_label("Hyphenate").expect("Hyphenate is shown");
    assert!(host.rect.bottom() < hyphenate.rect.top(), "the host's row is above Hyphenate: {host:?}, {hyphenate:?}");
    let reach = hyphenate.rect.bottom() - shown.top();
    assert!(measured.y >= reach - 0.5, "the measure ({}) reaches Hyphenate's foot ({reach}) in {shown:?}", measured.y);
}

/// The pointer resting on the icon or on the value of an indent or space field shows the field's name, and a press that
/// starts typing hides it (photocraft#31467).
#[trial]
fn every_paragraph_number_field_shows_its_name_over_its_icon_and_its_value() {
    use craft_ui::contract::tooltip::DELAY;
    use craft_ui::testing::pointer::moved;

    let values = ParagraphValues { start_indent: Some(12.0), ..ParagraphValues::default() };
    let mut fixture = Fixture::new(move |ui| {
        let _ = ParagraphControls::new("Paragraph", &values).show(ui);
    });
    fixture.room(Vec2::new(402.0, 800.0)).idle(10);
    let shown = |fixture: &Fixture, name: &str| fixture.texts().iter().any(|run| run.text == name);
    let names = ["Indent left margin", "Indent right margin", "Indent first line", "Add space before paragraph", "Add space after paragraph"];
    for name in names {
        let rect = fixture.by_label(name).unwrap_or_else(|| panic!("{name} is shown")).rect;
        for (place, at) in [("icon", rect.left_center() + egui::vec2(8.0, 0.0)), ("value", rect.center())] {
            fixture.frame(vec![moved(egui::pos2(1.0, 799.0))]);
            fixture.advance(DELAY);
            fixture.settle();
            assert!(!shown(&fixture, name), "{name} is not painted without the pointer");
            fixture.frame(vec![moved(at)]);
            fixture.advance(DELAY);
            fixture.settle();
            assert!(shown(&fixture, name), "{name} shows over its {place}");
        }
    }
    let field = fixture.by_label(names[0]).expect("the left indent field");
    fixture.click(&field).type_text("5");
    fixture.advance(DELAY);
    fixture.settle();
    assert!(!shown(&fixture, names[0]), "no tooltip shows while a value is typed");
}

/// A value typed into a number field and not yet committed belongs to the edit target it was typed for: when the
/// target changes, the controls drop it, though the new target has the same values, and Enter commits nothing.
#[trial]
fn changing_the_edit_target_drops_an_unfinished_value_in_every_paragraph_number_field() {
    use craft_text::ui::character::ParagraphChange;
    use egui::{Key, Modifiers};

    let values = ParagraphValues {
        start_indent: Some(10.0),
        end_indent: Some(10.0),
        first_line_indent: Some(10.0),
        space_before: Some(10.0),
        space_after: Some(10.0),
        ..ParagraphValues::default()
    };
    let labels = ["Indent left margin", "Indent right margin", "Indent first line", "Add space before paragraph", "Add space after paragraph"];
    for label in labels {
        let target = Rc::new(Cell::new(0_u32));
        let edits: Rc<RefCell<Vec<(u32, ParagraphChange)>>> = Rc::new(RefCell::new(Vec::new()));
        let (shown_target, sink, shown_values) = (target.clone(), edits.clone(), values.clone());
        let mut fixture = Fixture::new(move |ui| {
            let current = shown_target.get();
            let out = ParagraphControls::new("Paragraph", &shown_values).edit_target(current).show(ui);
            sink.borrow_mut().extend(out.edits.iter().filter_map(|event| event.value().copied()).map(|change| (current, change)));
        });
        fixture.room(Vec2::new(402.0, 1200.0)).settle();
        let field = fixture.by_label(label).unwrap_or_else(|| panic!("{label} is shown"));
        fixture.click(&field).settle();
        fixture.key(Key::A, Modifiers::COMMAND).type_text("3+").settle();
        assert!(fixture.texts().iter().any(|text| text.text == "3+"), "{label}: the typed value is shown");

        target.set(1);
        fixture.settle();
        assert!(!fixture.texts().iter().any(|text| text.text == "3+"), "{label}: the new target drops the typed value");
        fixture.key(Key::Enter, Modifiers::NONE).settle();
        assert_eq!(*edits.borrow(), [], "{label}: Enter commits nothing to the new target");

        fixture.key(Key::A, Modifiers::COMMAND).type_text("3+1").key(Key::Enter, Modifiers::NONE).settle();
        assert_eq!(edits.borrow().iter().map(|(at, _)| *at).collect::<Vec<_>>(), [1], "{label}: a value typed for the new target commits to it");
    }
}

#[trial]
fn position_enter_on_the_tabs_page_sets_once_in_the_first_edit_frame() {
    use craft_ui::testing::{
        focus::key_release,
        input::{key_press, text},
        pointer,
    };
    use egui::{Key, Modifiers};
    for bare in [true, false] {
        let format =
            ParagraphFormat { breaks: Some(LineBreakOptions::default()), asian: Some(AsianTypography::default()), ..ParagraphFormat::default() };
        let dialog =
            ParagraphDialog::new(format).word(true).held_ok().bare(bare).tabs_page(TabStopsDialog::new(Vec::new(), 36.0)).tab(ParagraphTab::Tabs);
        let dialog = Rc::new(RefCell::new(dialog));
        let discard = Rc::new(std::cell::Cell::new(false));
        let (shown, again) = (dialog.clone(), discard.clone());
        let mut fixture = Fixture::new(move |ui| {
            if again.take() {
                ui.ctx().request_discard("the frame runs twice");
            }
            let _ = shown.borrow_mut().show(ui, &DialogStack::default());
        });
        fixture.idle(30);
        let pos = fixture.by_label("Tab stop position:").unwrap().center();
        fixture.frame(vec![pointer::moved(pos)]);
        discard.set(true);
        fixture.frame(vec![
            pointer::press(pos),
            pointer::release(pos),
            key_press(Key::A, Modifiers::COMMAND),
            text("100"),
            key_press(Key::Enter, Modifiers::NONE),
        ]);
        assert!(fixture.passes() > 1);
        assert!(dialog.borrow_mut().take_ok().is_none());
        // The click takes the first frame. Rerun the frame that receives the held keys too.
        discard.set(true);
        fixture.frame(Vec::new());
        assert!(fixture.passes() > 1);
        assert!(dialog.borrow_mut().take_ok().is_none());
        fixture.frame(vec![key_release(Key::A, Modifiers::COMMAND), key_release(Key::Enter, Modifiers::NONE)]).idle(3);
        assert!(dialog.borrow_mut().take_ok().is_none());
        fixture.key(Key::Enter, Modifiers::NONE);
        let stops = dialog.borrow_mut().take_ok().expect("next Enter is OK").tabs.unwrap().stops;
        assert_eq!(stops.len(), 1);
        assert_eq!(stops[0].position, 100.0);
    }
}

/// A clamped indent or space commits the nearest limit and comes back as a report naming it. Text that is no number commits
/// nothing, and is reported only to a host that asks with `invalid_entries`; without that, Enter leaves the text in the field
/// (photocraft#31463).
#[trial]
fn each_number_field_reports_a_clamped_value_and_on_request_text_that_is_no_number() {
    use craft_behavior::EditEvent;
    use craft_text::ui::character::ParagraphChange;
    use craft_ui::runtime::env::UnitKind;
    use egui::{Key, Modifiers};

    type Change = fn(f32) -> ParagraphChange;
    let cases: [(&str, Change); 5] = [
        ("Indent left margin", ParagraphChange::StartIndent),
        ("Indent right margin", ParagraphChange::EndIndent),
        ("Indent first line", ParagraphChange::FirstLineIndent),
        ("Add space before paragraph", ParagraphChange::SpaceBefore),
        ("Add space after paragraph", ParagraphChange::SpaceAfter),
    ];
    for (label, change) in cases {
        for (typed, asks) in [("5000", false), ("-5000", false), ("abc", true), ("abc", false)] {
            let case = format!("{label} {typed}, asked {asks}");
            let seen = Rc::new(RefCell::new((Vec::new(), Vec::new(), Vec::new())));
            let sink = Rc::clone(&seen);
            let mut fixture = Fixture::new(move |ui| {
                let values = ParagraphValues {
                    start_indent: Some(12.0),
                    end_indent: Some(12.0),
                    first_line_indent: Some(12.0),
                    space_before: Some(12.0),
                    space_after: Some(12.0),
                    ..ParagraphValues::default()
                };
                let out = ParagraphControls::new("Paragraph", &values).invalid_entries(asks).show(ui);
                let mut sink = sink.borrow_mut();
                // The typed number is proposed live (`Update`) before Enter commits it.
                sink.0.extend(out.edits.iter().filter_map(|event| match event {
                    EditEvent::Commit { after, .. } | EditEvent::Set { after, .. } => Some(*after),
                    _ => None,
                }));
                sink.1.extend(out.out_of_range);
                sink.2.extend(out.invalid_entry);
            });
            fixture.room(Vec2::new(402.0, 800.0)).idle(10);
            let field = fixture.by_label(label).unwrap_or_else(|| panic!("{label} is shown"));
            fixture.click(&field).settle();
            fixture.key(Key::A, Modifiers::COMMAND).type_text(typed).key(Key::Enter, Modifiers::NONE).settle();
            let seen = seen.borrow();
            let (edits, clamped, invalid) = &*seen;
            if let Ok(number) = typed.parse::<f64>() {
                let [report] = clamped.as_slice() else { panic!("{case}: one report, got {clamped:?}") };
                let limit = if number > 0.0 { *report.range.end() } else { *report.range.start() };
                assert_eq!((report.typed, report.kept), (number, limit), "{case}: the report names the entry and the nearest limit");
                assert_eq!(report.unit_kind, Some(UnitKind::Points), "{case}: the report names the field's unit");
                assert_eq!(*edits, [change(limit as f32)], "{case}: the limit commits, once");
                assert!(invalid.is_empty(), "{case}: a number is no invalid entry: {invalid:?}");
            } else {
                assert_eq!(*edits, [], "{case}: nothing commits");
                assert!(clamped.is_empty(), "{case}: nothing was clamped: {clamped:?}");
                assert_eq!(invalid.len(), usize::from(asks), "{case}: {invalid:?}");
                if let [report] = invalid.as_slice() {
                    assert_eq!((report.typed, report.kept), (12.0, 12.0), "{case}: the report names the number the field holds");
                    assert_eq!(report.unit_kind, Some(UnitKind::Points), "{case}: the report names the field's unit");
                }
            }
            let kept = fixture.texts().iter().any(|text| text.text == "abc");
            assert_eq!(kept, typed == "abc" && !asks, "{case}: whether the text stays in the field");
        }
    }
}

/// storytold/photocraft#31462: the space fields take negative values and stop a typed value where the indents do.
#[trial]
fn the_space_fields_take_negative_values_down_to_the_indent_limit() {
    use craft_text::ui::character::ParagraphChange;
    use egui::{Key, Modifiers};

    let values = ParagraphValues { start_indent: Some(0.0), space_before: Some(0.0), space_after: Some(0.0), ..ParagraphValues::default() };
    let edits: Rc<RefCell<Vec<ParagraphChange>>> = Rc::new(RefCell::new(Vec::new()));
    let sink = Rc::clone(&edits);
    let mut fixture = Fixture::new(move |ui| {
        let out = ParagraphControls::new("Paragraph", &values).show(ui);
        sink.borrow_mut().extend(out.edits.iter().filter_map(|event| event.value().copied()));
    });
    fixture.room(Vec2::new(402.0, 1200.0)).settle();
    let mut typed = |label: &str, text: &str| {
        let field = fixture.by_label(label).unwrap_or_else(|| panic!("{label} is shown"));
        edits.borrow_mut().clear();
        fixture.click(&field).key(Key::A, Modifiers::COMMAND).type_text(text).key(Key::Enter, Modifiers::NONE).settle();
        match edits.borrow().last() {
            Some(ParagraphChange::StartIndent(points) | ParagraphChange::SpaceBefore(points) | ParagraphChange::SpaceAfter(points)) => *points,
            other => panic!("{label} commits {text}: {other:?}"),
        }
    };
    for label in ["Add space before paragraph", "Add space after paragraph"] {
        assert_eq!(typed(label, "-10"), -10.0, "{label} keeps a negative value as typed");
        for beyond in ["-5000", "5000"] {
            assert_eq!(typed(label, beyond), typed("Indent left margin", beyond), "{label} stops {beyond} where the indent does");
        }
    }
}
