//! `ParamDialog` and `HostedParamDialog`: the dialog's own undo history, the Preview box's hold-to-compare, Enter in
//! a multi-line row and on a focused Cancel, Alt+Reset to `reset_to`, the held OK, the host's notes, OK state and row
//! labels and shown states, reopening under the same key, the
//! request slots, the rows an edit changed and the fields a set named, disabled options and the remembered values a row refuses.

use super::preset_list::{delete, open_list, open_row_menu, rename};
use craft_host::target::Os;
use craft_ui::buttons::Button;
use craft_ui::choice::Checkbox;
use craft_ui::contract::tooltip::DELAY;
use craft_ui::contract::{Bind, FormControls, Outcome as _, Props as _, Role, SaveKey, Show as _, clicked};
use craft_ui::dialog::{ButtonPlace, DialogHost, DialogResult, HeldAnswer, HeldOk, dialog_id};
use craft_ui::patterns::form_dialogs::{
    DialogFields, FieldValue, FormButtons, FormDialog, HostRequests, HostedParamDialog, HostedReport, NumberUnit, PagerStep, PanePager, Param,
    ParamDialog, ParamKind, ParamLayout, ParamResult, ParamRows, ParamTab, PreviewState, PreviewView, ResetFooter, ResetPick, set_param_field,
};
use craft_ui::patterns::presets::{NamedPresetEvent, PresetFns, PresetRow, PresetSource, PresetWords};
use craft_ui::runtime::env::{Label, UnitKind};
use craft_ui::runtime::memory::{Lifetime, saved_value};
use craft_ui::runtime::overlay::CloseReason;
use craft_ui::runtime::requests::PathKind;
use craft_ui::sections::{DialogFooterLook, DialogRole, FooterButton};
use craft_ui::testing::focus::AccessActionKind;
use craft_ui::testing::relations::{above, left_of};
use craft_ui::testing::{Fixture, pointer, trial};
use craft_ui::value_drag::SliderScale;
use egui::load::SizedTexture;
use egui::{Key, Modifiers, TextureId, Vec2, vec2};
use serde_json::json;
use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;

const SPEC: &str = r#"{"radius":0..100=10,"smooth":bool}"#;

// The automation's `access_method` is in craft-automation, which this crate's tests do not depend on, so this resolves
// the same reported key and sends a pointer click through the fixture's input path.
fn click_script_key(fixture: &mut Fixture, key: &str) {
    let node = fixture.tree().keys().into_iter().find(|node| fixture.tree().key_of(*node) == Some(key)).expect("script key is reported");
    let target = fixture.target(node).expect("script target has bounds");
    fixture.click(&target).idle(2);
}

fn keyed_form(fields: &mut DialogFields) -> ParamDialog<'_> {
    let options = || vec![("first".into(), "First".into()), ("second".into(), "Second".into())];
    let custom = Param::custom("custom", "Custom", |ui, _, cx| {
        let mut button = Button::new("Run custom");
        if let Some(key) = cx.part_key("customAction") {
            button = button.automation_key(key);
        }
        let shown = button.show(ui);
        if clicked(&shown) {
            cx.request_action("customAction");
        }
        shown.response().clone()
    });
    let rows = vec![
        Param::new("enabled", "Enabled", ParamKind::bool(false)),
        Param::new("radio", "Radio", ParamKind::radio(options(), Some("first".into()))),
        Param::new("choice", "Choice", ParamKind::choice(options(), Some("first".into()))),
        Param::new("path", "Path", ParamKind::text("")).browse(PathKind::Folder),
        custom,
    ];
    ParamDialog::new("keyed", "Keyed", rows)
        .tabs(vec![ParamTab::new("General", Vec::new()).key("general"), ParamTab::new("Other", Vec::new())])
        // An extra that stays open reports its action; a closing one accepts (`ParamDialogOutput::accepting_button`).
        .extra_buttons(vec![("extra".into(), FooterButton::new("Extra", DialogRole::Other).stays_open(true))])
        .values(Bind::bound(fields))
}

const ROW_HINT: &str = "Explains the row";
const OK_HINT: &str = "Changes the notes";
const CANCEL_HINT: &str = "Leaves the notes as they are";

fn hinted_form(fields: &mut DialogFields) -> ParamDialog<'_> {
    let options = vec![("up".into(), "Up".into()), ("down".into(), "Down".into())];
    let rows = vec![
        Param::new("amount", "Amount", ParamKind::number(Some(0.0), Some(9.0), 1.0, 1.0, 0)).tooltip(ROW_HINT),
        Param::new("direction", "Direction", ParamKind::choice(options, Some("up".into()))).tooltip(ROW_HINT),
        Param::new("mute", "Mute", ParamKind::bool(false)).tooltip(ROW_HINT),
    ];
    ParamDialog::new("hinted", "Hinted", rows).ok_hint(OK_HINT).cancel_hint(CANCEL_HINT).values(Bind::bound(fields))
}

/// A row's tooltip reaches the control inside its field, and OK and Cancel take hints of their own: each reports itself
/// hinted to an agent and shows its text under the pointer.
#[trial]
fn a_forms_controls_and_its_buttons_show_their_hints() {
    let (host, twice) = (Rc::new(RefCell::new(DialogHost::new())), Rc::new(Cell::new(false)));
    let mut fixture = host_fixture(&host, &twice);
    host.borrow_mut().open(HostedParamDialog::new(fixture.ctx(), "hinted", DialogFields::new(), hinted_form).modeless().held_ok());
    fixture.idle(4);
    for (key, hint) in [
        ("hinted.amount", ROW_HINT),
        ("hinted.direction", ROW_HINT),
        ("hinted.mute", ROW_HINT),
        ("hinted.ok", OK_HINT),
        ("hinted.cancel", CANCEL_HINT),
    ] {
        let tree = fixture.tree();
        let node = tree.keys().into_iter().find(|node| tree.key_of(*node) == Some(key)).unwrap_or_else(|| panic!("{key} is reported"));
        assert!(tree.hinted(node), "{key} reports itself hinted");
        let at = fixture.target(node).expect("the control has bounds").center();
        fixture.frame(vec![pointer::moved(at)]);
        fixture.advance(DELAY).settle();
        assert!(fixture.texts().iter().any(|run| run.text == hint), "a rest on {key} shows {hint:?}");
        fixture.frame(vec![pointer::gone()]).settle();
    }
}

#[trial]
fn a_hosted_forms_rows_options_and_buttons_answer_to_their_script_names() {
    let (host, twice) = (Rc::new(RefCell::new(DialogHost::new())), Rc::new(Cell::new(false)));
    let mut fixture = host_fixture(&host, &twice);
    host.borrow_mut().open(HostedParamDialog::new(fixture.ctx(), "keyed", DialogFields::new(), keyed_form).held_ok());
    fixture.idle(4);
    click_script_key(&mut fixture, "keyed.enabled");
    assert_eq!(on_dialog(&host, |dialog| dialog.fields().bool("enabled")), Some(Some(true)));
    click_script_key(&mut fixture, "keyed.radio.second");
    assert_eq!(on_dialog(&host, |dialog| dialog.fields().text("radio").map(str::to_owned)).flatten().as_deref(), Some("second"));
    click_script_key(&mut fixture, "keyed.choice");
    click_script_key(&mut fixture, "keyed.choice.second");
    assert_eq!(on_dialog(&host, |dialog| dialog.fields().text("choice").map(str::to_owned)).flatten().as_deref(), Some("second"));
    click_script_key(&mut fixture, "keyed.customAction");
    assert_eq!(on_dialog(&host, HostedParamDialog::take_action).flatten().as_deref(), Some("customAction"));
    click_script_key(&mut fixture, "keyed.path.browse");
    assert!(on_dialog(&host, HostedParamDialog::pick_path).flatten().is_some());
    click_script_key(&mut fixture, "keyed.tab.1");
    assert_eq!(on_dialog(&host, |dialog| dialog.shown_tab()), Some(1));
    click_script_key(&mut fixture, "keyed.tab.general");
    assert_eq!(on_dialog(&host, |dialog| dialog.shown_tab()), Some(0));
    click_script_key(&mut fixture, "keyed.extra");
    assert_eq!(on_dialog(&host, HostedParamDialog::take_action).flatten().as_deref(), Some("extra"));
    click_script_key(&mut fixture, "keyed.ok");
    assert!(on_dialog(&host, HostedParamDialog::take_ok).flatten().is_some());
    on_dialog(&host, HostedParamDialog::withdraw_ok);
    fixture.idle(2);
    click_script_key(&mut fixture, "keyed.cancel");
    assert!(!host.borrow().is_open::<HostedParamDialog>());

    host.borrow_mut().open(HostedReport::new("Report", "Checked", vec!["Details".into()]).automation_key("report"));
    fixture.idle(4);
    click_script_key(&mut fixture, "report.copy");
    assert!(host.borrow_mut().get_mut::<HostedReport>().and_then(HostedReport::take_copied).is_some());
    click_script_key(&mut fixture, "report.ok");
    assert!(!host.borrow().is_open::<HostedReport>());
}

#[trial]
fn escape_during_a_value_drag_in_a_form_dialog_restores_the_value_and_keeps_the_dialog() {
    let values = Rc::new(RefCell::new(DialogFields::new()));
    let open = Rc::new(Cell::new(true));
    let (shown, state) = (values.clone(), open.clone());
    let mut fixture = Fixture::new(move |ui| {
        let mut is_open = state.get();
        ParamDialog::new("blur", "Blur", Param::parse_list(SPEC))
            .values(Bind::bound(&mut *shown.borrow_mut()))
            .opened(Bind::bound(&mut is_open))
            .show(ui);
        state.set(is_open);
    });
    fixture.settle();
    let before = values.borrow().number("radius");
    let slider = fixture.by_role(Role::SLIDER).into_iter().next().expect("radius slider");
    fixture.drag_hold_at(slider.rect.center(), vec2(60.0, 0.0));
    assert_ne!(values.borrow().number("radius"), before);
    fixture.key(Key::Escape, Modifiers::NONE).idle(2);
    assert_eq!(values.borrow().number("radius"), before);
    assert!(open.get());
    fixture.release_at(slider.rect.center() + vec2(60.0, 0.0)).idle(2);
    fixture.key(Key::Escape, Modifiers::NONE).idle(2);
    assert!(!open.get());
}

fn named_form(fields: &mut DialogFields) -> ParamDialog<'_> {
    ParamDialog::new("named", "Export", vec![Param::new("name", "Name", ParamKind::text("Clip"))]).values(Bind::bound(fields))
}

/// A hosted form holds its rows until OK, so one Escape in its typed-in field cancels it, modeless or modal, with OK
/// off for an emptied field too: the typing is the form's draft, not the app's edit (`FocusPolicy::holds_edits`), and
/// nothing is answered.
#[trial]
fn one_escape_in_a_typed_field_cancels_a_modeless_hosted_form() {
    for (typed, modeless) in [("", true), ("x", true), ("", false)] {
        let (host, twice) = (Rc::new(RefCell::new(DialogHost::new())), Rc::new(Cell::new(false)));
        let mut fixture = host_fixture(&host, &twice);
        let form = HostedParamDialog::new(fixture.ctx(), "named", DialogFields::new(), named_form).held_ok();
        host.borrow_mut().open(if modeless { form.modeless() } else { form });
        fixture.idle(4);
        let field = fixture.by_label("Name").expect("the field");
        fixture.click(&field).idle(2);
        fixture.key(Key::A, Modifiers::COMMAND).key(Key::Backspace, Modifiers::NONE).type_text(typed).idle(2);
        assert!(fixture.by_label("Name").is_some(), "typed {typed:?}, modeless {modeless}: the form is open while typing");
        fixture.key(Key::Escape, Modifiers::NONE).idle(4);
        assert!(fixture.by_label("Name").is_none(), "typed {typed:?}, modeless {modeless}: one Escape cancelled the form");
        let answer = host.borrow_mut().take::<HostedParamDialog>();
        assert!(!matches!(answer, Some(DialogResult::Ok(_))), "typed {typed:?}, modeless {modeless}: nothing was accepted");
    }
}

#[trial]
fn a_withdrawn_ok_keeps_the_form_open_with_its_values_and_enables_ok_again() {
    let (host, twice) = (Rc::new(RefCell::new(DialogHost::new())), Rc::new(Cell::new(false)));
    let mut fixture = host_fixture(&host, &twice);
    host.borrow_mut().open(HostedParamDialog::new(fixture.ctx(), "blur", DialogFields::new(), blur).held_ok());
    fixture.idle(4);
    let smooth = fixture.by_label("Smooth").expect("the checkbox");
    fixture.click(&smooth).idle(2);
    let ok = fixture.by_label("OK").expect("OK");
    fixture.click(&ok).idle(2);
    let first = on_dialog(&host, HostedParamDialog::take_ok).flatten().expect("first answer");
    on_dialog(&host, HostedParamDialog::withdraw_ok);
    fixture.idle(2);
    assert!(host.borrow().is_open::<HostedParamDialog>());
    let ok = fixture.by_label("OK").expect("OK remains");
    assert!(!fixture.tree().is_disabled_key(ok.node));
    fixture.click(&ok).idle(2);
    let second = on_dialog(&host, HostedParamDialog::take_ok).flatten().expect("second answer");
    assert_eq!(first.fields, second.fields);
}

#[trial]
fn an_extra_button_the_host_hides_is_not_shown_and_has_no_key() {
    let (host, twice) = (Rc::new(RefCell::new(DialogHost::new())), Rc::new(Cell::new(false)));
    let mut fixture = host_fixture(&host, &twice);
    host.borrow_mut().open(HostedParamDialog::new(fixture.ctx(), "blur", DialogFields::new(), |fields| {
        blur(fields).extra_buttons(vec![("discard".to_owned(), FooterButton::new("Discard", DialogRole::Other))])
    }));
    fixture.idle(4);
    let discard = fixture.by_label("Discard").expect("Discard is shown").node;
    assert!(fixture.tree().keys().into_iter().any(|node| fixture.tree().key_of(node) == Some("blur.discard")));
    on_dialog(&host, |dialog| dialog.set_action_shown("discard", false));
    fixture.idle(2);
    assert!(fixture.by_label("Discard").is_none());
    assert!(!fixture.tree().keys().into_iter().any(|node| fixture.tree().key_of(node) == Some("blur.discard")));
    let mut reached_another_stop = false;
    for _ in 0..16 {
        fixture.key(Key::Tab, Modifiers::NONE);
        let focused = craft_ui::testing::access::focused_key(fixture.tree());
        assert_ne!(focused, discard, "the hidden action is not a Tab stop");
        reached_another_stop |= fixture.focused().is_some();
    }
    assert!(reached_another_stop, "Tab still reaches the visible controls");
    on_dialog(&host, |dialog| dialog.set_action_shown("discard", true));
    fixture.idle(2);
    assert!(fixture.by_label("Discard").is_some());
}

fn accepting_extra_form(fields: &mut DialogFields) -> ParamDialog<'_> {
    use craft_ui::patterns::form_dialogs::ParamTab;
    ParamDialog::new("apply", "Apply settings", Param::parse_list(SPEC))
        .values(Bind::bound(fields))
        .tabs(vec![ParamTab::new("First", Vec::new()), ParamTab::new("Second", Vec::new())])
        .extra_buttons(vec![("all".to_owned(), FooterButton::new("Apply to All", DialogRole::Alternative))])
}

/// Closing alternatives preserve their semantic identity and the tab and values present at acceptance.
#[trial]
fn an_accepting_extra_button_closes_with_the_values_and_names_itself() {
    for held in [false, true] {
        let (host, twice) = (Rc::new(RefCell::new(DialogHost::new())), Rc::new(Cell::new(false)));
        let mut fixture = host_fixture(&host, &twice);
        let dialog = HostedParamDialog::new(fixture.ctx(), "apply", DialogFields::new(), accepting_extra_form).tab(1);
        let id = host.borrow_mut().open(if held { dialog.held_ok() } else { dialog });
        fixture.settle();
        let smooth = fixture.by_label("Smooth").expect("the edited row");
        fixture.click(&smooth).settle();
        let (fields, tab) = {
            let host = host.borrow();
            let dialog = host.get_by_id::<HostedParamDialog>(id).expect("open");
            (dialog.fields().clone(), dialog.shown_tab())
        };
        twice.set(true);
        let apply = fixture.by_label("Apply to All").expect("the closing alternative");
        fixture.click(&apply);
        twice.set(false);
        let result = if held {
            let filed = on_dialog(&host, HostedParamDialog::take_ok).flatten().expect("the alternative files its answer");
            assert_eq!(filed.button.as_deref(), Some("all"));
            assert_eq!(filed.fields, fields);
            assert_eq!(filed.tab, tab);
            on_dialog(&host, |dialog| {
                assert!(dialog.take_action().is_none(), "a closing button uses the result channel");
                dialog.set_tab(0);
                dialog.answer_ok(Ok(()));
            });
            fixture.settle();
            host.borrow_mut().take_by_id::<HostedParamDialog>(id).and_then(DialogResult::ok).expect("the accepted held answer closes")
        } else {
            host.borrow_mut().take_by_id::<HostedParamDialog>(id).and_then(DialogResult::ok).expect("the alternative accepts")
        };
        assert_eq!(result.button.as_deref(), Some("all"));
        assert_eq!(result.fields, fields);
        assert_eq!(result.tab, tab, "settlement preserves the accepted tab");
        assert!(host.borrow().is_empty());
    }

    for automation in [false, true] {
        let (host, twice) = (Rc::new(RefCell::new(DialogHost::new())), Rc::new(Cell::new(false)));
        let mut fixture = host_fixture(&host, &twice);
        let id = host.borrow_mut().open(HostedParamDialog::new(fixture.ctx(), "apply", DialogFields::new(), accepting_extra_form).tab(1));
        fixture.settle();
        let tab = host.borrow().get_by_id::<HostedParamDialog>(id).expect("open").shown_tab();
        if automation {
            assert!(host.borrow_mut().confirm_by_id(fixture.ctx(), id));
        } else {
            let ok = fixture.by_label("OK").expect("OK");
            fixture.click(&ok).settle();
        }
        let result = host.borrow_mut().take_by_id::<HostedParamDialog>(id).and_then(DialogResult::ok).expect("accepted");
        assert!(result.button.is_none(), "OK does not identify an extra button");
        assert_eq!(result.tab, tab);
    }
}

fn extra_form(fields: &mut DialogFields, role: DialogRole) -> ParamDialog<'_> {
    ParamDialog::new("copy", "Move", Param::parse_list(SPEC))
        .values(Bind::bound(fields))
        .extra_buttons(vec![("copy".to_owned(), FooterButton::new("Copy", role))])
}

fn other_extra_form(fields: &mut DialogFields) -> ParamDialog<'_> {
    extra_form(fields, DialogRole::Other)
}

fn accept_extra_form(fields: &mut DialogFields) -> ParamDialog<'_> {
    extra_form(fields, DialogRole::Accept)
}

/// An extra button that does not set `stays_open` keeps the dialog open and reports its id as an action, whether its
/// role is `Other` or `Accept`; only an `Alternative` extra closes.
#[trial]
fn an_extra_button_without_stays_open_keeps_the_dialog_open_and_reports_an_action() {
    let forms: [fn(&mut DialogFields) -> ParamDialog<'_>; 2] = [other_extra_form, accept_extra_form];
    for form in forms {
        let (host, twice) = (Rc::new(RefCell::new(DialogHost::new())), Rc::new(Cell::new(false)));
        let mut fixture = host_fixture(&host, &twice);
        host.borrow_mut().open(HostedParamDialog::new(fixture.ctx(), "copy", DialogFields::new(), form));
        fixture.settle();
        for press in 0..2 {
            let copy = fixture.by_label("Copy").expect("the extra button");
            fixture.click(&copy).settle();
            assert!(host.borrow().is_open::<HostedParamDialog>(), "press {press} keeps the dialog open");
            let action = on_dialog(&host, HostedParamDialog::take_action).flatten();
            assert_eq!(action.as_deref(), Some("copy"), "press {press} is reported by its id");
        }
    }

    let (picked, closed) = (Rc::new(RefCell::new(Vec::new())), Rc::new(Cell::new(false)));
    let (picks, ended) = (Rc::clone(&picked), Rc::clone(&closed));
    let mut fixture = Fixture::new(move |ui| {
        let form = FormDialog::own("Find Fonts").extra_buttons([FooterButton::new("Find", DialogRole::Other)]);
        let shown = form.show(ui, |ui, _, value: &mut bool| {
            Checkbox::new(Bind::bound(value)).label("Bold").show(ui);
            true
        });
        picks.borrow_mut().extend(shown.picked);
        if shown.closed.is_some() {
            ended.set(true);
        }
    });
    fixture.idle(10);
    let find = fixture.by_label("Find").expect("the form's extra button");
    fixture.click(&find).idle(4);
    assert_eq!(*picked.borrow(), [2], "the form reports the extra's pick");
    assert!(!closed.get(), "the form's extra keeps it open");
}

/// An `Accept` extra button is disabled with OK, so Enter does not pick it while OK is disabled.
#[trial]
fn an_accept_extra_button_is_disabled_with_ok_and_enter_does_not_pick_it() {
    let (picked, closed) = (Rc::new(RefCell::new(Vec::new())), Rc::new(Cell::new(false)));
    let (picks, ended) = (Rc::clone(&picked), Rc::clone(&closed));
    let mut fixture = Fixture::new(move |ui| {
        let form = FormDialog::own("Find Fonts").extra_buttons([FooterButton::new("Copy", DialogRole::Accept)]);
        let shown = form.show(ui, |ui, _, value: &mut bool| {
            Checkbox::new(Bind::bound(value)).label("Bold").show(ui);
            false
        });
        picks.borrow_mut().extend(shown.picked);
        if shown.closed.is_some() {
            ended.set(true);
        }
    });
    fixture.idle(10);
    fixture.key(Key::Enter, Modifiers::NONE).idle(4);
    assert!(picked.borrow().is_empty(), "Enter does not pick an Accept extra while OK is disabled: {:?}", picked.borrow());
    let copy = fixture.by_label("Copy").expect("the extra button");
    fixture.click(&copy).idle(4);
    assert!(picked.borrow().is_empty(), "an Accept extra does not act while OK is disabled: {:?}", picked.borrow());
    assert!(!closed.get(), "the form stays open");
}

fn cancel_extra_form(fields: &mut DialogFields) -> ParamDialog<'_> {
    extra_form(fields, DialogRole::Cancel)
}

/// A `Cancel` extra button closes the dialog as a cancel and reports no action.
#[trial]
fn a_cancel_extra_button_closes_and_cancels_without_an_action() {
    let (host, twice) = (Rc::new(RefCell::new(DialogHost::new())), Rc::new(Cell::new(false)));
    let mut fixture = host_fixture(&host, &twice);
    let id = host.borrow_mut().open(HostedParamDialog::new(fixture.ctx(), "copy", DialogFields::new(), cancel_extra_form));
    fixture.settle();
    let copy = fixture.by_label("Copy").expect("the extra button");
    fixture.click(&copy).settle();
    assert!(!host.borrow().is_open::<HostedParamDialog>(), "a Cancel extra closes the dialog");
    let result = host.borrow_mut().take_by_id::<HostedParamDialog>(id).expect("a closed dialog leaves a result");
    assert!(result.ok().is_none(), "a Cancel extra cancels");

    let (actions, closes) = (Rc::new(RefCell::new(Vec::new())), Rc::new(RefCell::new(Vec::new())));
    let (acted, ended) = (Rc::clone(&actions), Rc::clone(&closes));
    let mut fixture = Fixture::new(move |ui| {
        let mut fields = DialogFields::new();
        let shown = cancel_extra_form(&mut fields).show(ui);
        acted.borrow_mut().extend(shown.action);
        ended.borrow_mut().extend(shown.closed);
    });
    fixture.settle();
    let copy = fixture.by_label("Copy").expect("the extra button");
    fixture.click(&copy).settle();
    assert_eq!(*closes.borrow(), [CloseReason::Requested], "the Cancel extra closes the dialog as a cancel");
    assert!(actions.borrow().is_empty(), "the Cancel extra reports no action: {:?}", actions.borrow());
}

// A slider drag is one step and a check box click another: Undo takes them back one by one, Redo brings the drag
// back.
#[trial]
fn undo_steps_the_dialog_values_and_a_drag_is_one_step() {
    let values = Rc::new(RefCell::new(DialogFields::new()));
    let shown = values.clone();
    let mut fixture = Fixture::new(move |ui| {
        ParamDialog::new("blur", "Blur", Param::parse_list(SPEC)).values(Bind::bound(&mut *shown.borrow_mut())).history(true).show(ui);
    });
    fixture.settle();
    let radius = || values.borrow().number("radius");
    let smooth = || values.borrow().bool("smooth").unwrap_or(false);
    let opened = radius();

    let slider = fixture.by_role(Role::SLIDER).into_iter().next().expect("the radius row has a slider");
    fixture.drag(&slider, vec2(60.0, 0.0)).settle();
    let dragged = radius();
    assert_ne!(dragged, opened, "the drag moved the radius");
    let tree = fixture.tree();
    assert_eq!(tree.role_of(tree.focused_key()), Some(Role::SPIN_BUTTON), "the slider handed focus to its number field");
    let check = fixture.by_label("Smooth").expect("the smooth row has a check box");
    fixture.click(&check).settle();
    assert!(smooth());

    fixture.key(Key::Z, Modifiers::COMMAND).settle();
    assert_eq!((radius(), smooth()), (dragged, false), "the first Undo takes back the click");
    fixture.key(Key::Z, Modifiers::COMMAND).settle();
    assert_eq!(radius(), opened, "the second Undo takes back the whole drag");
    fixture.key(Key::Z, Modifiers::COMMAND | Modifiers::SHIFT).settle();
    assert_eq!(radius(), dragged, "Redo brings the drag back");
}

#[trial]
fn dialog_history_keeps_stepping_with_the_slider_number_field_focused() {
    let values = Rc::new(RefCell::new(DialogFields::new()));
    let shown = values.clone();
    let mut fixture = Fixture::new(move |ui| {
        ParamDialog::new("blur", "Blur", Param::parse_list(SPEC)).values(Bind::bound(&mut *shown.borrow_mut())).history(true).show(ui);
    });
    fixture.settle();
    let radius = || values.borrow().number("radius");
    let opened = radius();
    let slider = fixture.by_role(Role::SLIDER).into_iter().next().expect("the radius row has a slider");
    fixture.drag(&slider, vec2(45.0, 0.0)).settle();
    let first = radius();
    fixture.drag(&slider, vec2(110.0, 0.0)).settle();
    let second = radius();
    assert_ne!(first, opened);
    assert_ne!(second, first);

    let undo = Modifiers::COMMAND;
    let redo = Modifiers::COMMAND | Modifiers::SHIFT;
    for (modifiers, expected) in [(undo, first), (undo, opened), (redo, first), (redo, second)] {
        fixture.key(Key::Z, modifiers).settle();
        assert_eq!(radius(), expected);
        let tree = fixture.tree();
        assert_eq!(tree.role_of(tree.focused_key()), Some(Role::SPIN_BUTTON));
    }
}

/// Typing into the number field a slider handed focus to is the field's to undo first. Once the dialog's own Undo steps
/// the values, Undo and Redo stay with the dialog's steps and never bring the typed text back, and focus stays in the
/// field.
#[trial]
fn dialog_undo_and_redo_pass_over_text_typed_after_a_slider_handoff() {
    let values = Rc::new(RefCell::new(DialogFields::new()));
    let shown = values.clone();
    let mut fixture = Fixture::new(move |ui| {
        ParamDialog::new("blur", "Blur", Param::parse_list(SPEC)).values(Bind::bound(&mut *shown.borrow_mut())).history(true).show(ui);
    });
    fixture.settle();
    let radius = || values.borrow().number("radius");
    let opened = radius();
    let slider = fixture.by_role(Role::SLIDER).into_iter().next().expect("the radius row has a slider");
    fixture.drag(&slider, vec2(45.0, 0.0)).settle();
    let dragged = radius();
    assert_ne!(dragged, opened, "the drag moved the radius");
    fixture.type_text("3+3").advance(2.0).settle();
    assert!(fixture.texts().iter().any(|text| text.text == "3+3"), "the typed text shows in the number field");

    let undo = Modifiers::COMMAND;
    let redo = Modifiers::COMMAND | Modifiers::SHIFT;
    // The first Undo takes back the typing, to the dragged value as the field writes it.
    fixture.key(Key::Z, undo).settle();
    assert!(!fixture.texts().iter().any(|text| text.text == "3+3"), "Undo takes back the typing first");
    let kept = radius();
    assert_ne!(kept, opened, "the dialog's drag still stands");
    // The rest are the dialog's.
    for (modifiers, expected) in [(undo, opened), (redo, kept), (undo, opened)] {
        fixture.key(Key::Z, modifiers).settle();
        assert_eq!(radius(), expected);
        assert!(!fixture.texts().iter().any(|text| text.text == "3+3"), "the typed text stays gone");
        let tree = fixture.tree();
        assert_eq!(tree.role_of(tree.focused_key()), Some(Role::SPIN_BUTTON), "focus stays in the number field");
    }
}

/// After the dialog's own Undo, a plain number row starts a fresh text session: its editor Undo cannot step through
/// text typed before that step, so the next Cmd+Z in it is the dialog's.
#[trial]
fn a_dialog_undo_starts_a_fresh_text_session_in_a_plain_number_row() {
    let values = Rc::new(RefCell::new(DialogFields::new()));
    let shown = values.clone();
    let mut params = Param::parse_list(SPEC);
    params.push(Param::new("count", "Count", ParamKind::number(Some(0.0), Some(100.0), 5.0, 1.0, 0)));
    let mut fixture = Fixture::new(move |ui| {
        ParamDialog::new("blur", "Blur", params.clone()).values(Bind::bound(&mut *shown.borrow_mut())).history(true).show(ui);
    });
    fixture.settle();
    let count = || values.borrow().number("count");
    let radius = || values.borrow().number("radius");
    let field = |fixture: &Fixture| {
        let tree = fixture.tree();
        let key = tree.keys().into_iter().find(|key| tree.name_of(*key) == Some("Count") && tree.role_of(*key) == Some(Role::SPIN_BUTTON));
        key.and_then(|key| fixture.target(key)).expect("the count row has a number field")
    };
    let opened = count();
    // Type into the number field, sealing two groups in its editor history, and commit with Tab.
    fixture.click(&field(&fixture)).key(Key::A, Modifiers::COMMAND).type_text("3+3").settle();
    fixture.advance(2.0).settle();
    fixture.type_text("+1").advance(2.0).settle();
    fixture.key(Key::Tab, Modifiers::NONE).settle();
    let typed = count();
    assert_ne!(typed, opened, "the typed value was committed");
    // A slider drag is the dialog's next step; its Undo then takes the drag back.
    let slider = fixture.by_role(Role::SLIDER).into_iter().next().expect("the radius row has a slider");
    let before = radius();
    fixture.drag(&slider, vec2(60.0, 0.0)).settle();
    assert_ne!(radius(), before, "the drag moved the radius");
    fixture.key(Key::Z, Modifiers::COMMAND).settle();
    assert_eq!(radius(), before, "the dialog's Undo took the drag back");
    // The count row's editor session is fresh: Cmd+Z in it is the dialog's Undo of the commit, not an editor step
    // through the text typed before.
    fixture.click(&field(&fixture)).key(Key::Z, Modifiers::COMMAND).settle();
    assert_eq!(count(), opened, "Undo in the number row undoes the dialog's commit");
}

/// The same fresh text session after the dialog's Undo holds in a grid row's cells.
#[trial]
fn a_dialog_undo_starts_a_fresh_text_session_in_a_grid_cell() {
    let values = Rc::new(RefCell::new(DialogFields::new()));
    let shown = values.clone();
    let mut params = Param::parse_list(SPEC);
    params.push(Param::new("kernel", "Kernel", ParamKind::grid(4, 0)));
    let mut fixture = Fixture::new(move |ui| {
        ParamDialog::new("blur", "Blur", params.clone()).values(Bind::bound(&mut *shown.borrow_mut())).history(true).show(ui);
    });
    fixture.settle();
    let first = || values.borrow().grid("kernel").and_then(|cells| cells.first().copied());
    let radius = || values.borrow().number("radius");
    let cell = |fixture: &Fixture| {
        let tree = fixture.tree();
        let key = tree.keys().into_iter().find(|key| tree.name_of(*key) == Some("Kernel 1, 1") && tree.role_of(*key) == Some(Role::SPIN_BUTTON));
        key.and_then(|key| fixture.target(key)).expect("the kernel row has a first cell")
    };
    let opened = first();
    fixture.click(&cell(&fixture)).key(Key::A, Modifiers::COMMAND).type_text("3+3").settle();
    fixture.advance(2.0).settle();
    fixture.type_text("+1").advance(2.0).settle();
    fixture.key(Key::Tab, Modifiers::NONE).settle();
    assert_ne!(first(), opened, "the typed cell value was committed");
    let slider = fixture.by_role(Role::SLIDER).into_iter().next().expect("the radius row has a slider");
    let before = radius();
    fixture.drag(&slider, vec2(60.0, 0.0)).settle();
    assert_ne!(radius(), before, "the drag moved the radius");
    fixture.key(Key::Z, Modifiers::COMMAND).settle();
    assert_eq!(radius(), before, "the dialog's Undo took the drag back");
    fixture.click(&cell(&fixture)).key(Key::Z, Modifiers::COMMAND).settle();
    assert_eq!(first(), opened, "Undo in the grid cell undoes the dialog's commit");
}

// Holding the Preview box compares and leaves the preview on; the release turns it off.
#[trial]
fn holding_the_preview_box_compares_and_the_release_toggles_it() {
    let seen = Rc::new(Cell::new((false, false)));
    let out = seen.clone();
    let mut fixture = Fixture::new(move |ui| {
        let picture = SizedTexture::new(TextureId::default(), vec2(64.0, 48.0));
        let shown = ParamDialog::new("blur", "Blur", Param::parse_list(SPEC)).previews(true).preview(PreviewState::Ready(picture)).show(ui);
        out.set((shown.preview_on, shown.comparing));
    });
    fixture.settle();
    assert_eq!(seen.get(), (true, false));
    let preview = fixture
        .by_role(Role::CHECK_BOX)
        .into_iter()
        .find(|target| fixture.tree().name_of(target.node) == Some("Preview"))
        .expect("the footer has the Preview box");
    fixture.press(&preview);
    fixture.idle(1);
    assert_eq!(seen.get(), (true, true), "held: the preview stays on and the pane compares");
    fixture.release(&preview).settle();
    assert_eq!(seen.get(), (false, false), "the release turns the preview off");
}

/// The preview pane's rect and the zoom the zoom row shows before and after a press of its zoom-in button, in a
/// previewing blur dialog laid out as `layout` that `shape` adds its preview settings to.
fn preview_pane(layout: ParamLayout, shape: fn(ParamDialog<'_>) -> ParamDialog<'_>) -> (egui::Rect, String, String) {
    let mut fixture = Fixture::new(move |ui| {
        let picture = SizedTexture::new(TextureId::default(), vec2(640.0, 480.0));
        let dialog = ParamDialog::new("blur", "Blur", Param::parse_list(SPEC)).previews(true).preview(PreviewState::Ready(picture)).layout(layout);
        shape(dialog).show(ui);
    });
    fixture.room(vec2(1200.0, 900.0)).settle();
    let zoom = |fixture: &Fixture| {
        let field = fixture.by_label("Zoom").expect("the dialog has a zoom row");
        fixture.tree().value_of(field.node).unwrap_or_default().to_owned()
    };
    let pane = fixture
        .by_role(Role::GROUP)
        .into_iter()
        .find(|target| fixture.tree().name_of(target.node) == Some("Preview"))
        .expect("the dialog has a preview pane")
        .rect;
    let opened = zoom(&fixture);
    let zoom_in = fixture.by_label("Zoom in").expect("the zoom row has a zoom-in button");
    fixture.click(&zoom_in).settle();
    (pane, opened, zoom(&fixture))
}

// A dialog that gives its preview a size has a pane of that size in every layout with a well, whatever the dialog's
// width; the view it opens the pane with carries the zoom it opens at and the levels the zoom buttons step through.
#[trial]
fn a_dialog_fixes_its_preview_size_and_names_the_view_it_opens_with() {
    let side = 206.0;
    for layout in [ParamLayout::Below, ParamLayout::Stacked, ParamLayout::Beside] {
        let (plain, opened, stepped) = preview_pane(layout, |dialog| dialog);
        let (sized, _, _) = preview_pane(layout, |dialog| dialog.preview_size(vec2(206.0, 206.0)));
        assert!((sized.width() - side).abs() <= 0.5 && (sized.height() - side).abs() <= 0.5, "{layout:?}: the pane is the size given: {sized:?}");
        assert!((plain.size() - sized.size()).length() > 1.0, "{layout:?}: without a size the pane takes the dialog's: {plain:?}");
        let (capped, _, _) = preview_pane(layout, |dialog| dialog.preview_size(vec2(2000.0, 2000.0)));
        assert!(capped.width() <= 1200.5 && capped.height() <= 900.5, "{layout:?}: a size past the window stops at the window: {capped:?}");
        assert!(capped.width() > side && capped.height() > side, "{layout:?}: and is still the larger pane: {capped:?}");

        let (_, named_opened, named_stepped) =
            preview_pane(layout, |dialog| dialog.preview_view(PreviewView::default().zoom_levels([0.67, 1.0, 2.0, 3.0])));
        assert_eq!(named_opened, opened, "{layout:?}: both open at the same zoom");
        assert_ne!(named_stepped, stepped, "{layout:?}: the named levels step past the pane's own next level");
        let (_, at_two, at_three) = preview_pane(layout, |dialog| {
            dialog.preview_view(PreviewView::default().zoomed_to(2.0).zoom_levels([0.67, 1.0, 2.0, 3.0]).zoom_range(0.67..=3.0))
        });
        assert_eq!(at_two, named_stepped, "{layout:?}: the pane opens at the view's zoom, the level after 100 %");
        assert_ne!(at_three, at_two, "{layout:?}: and steps on from there");
    }
}

// A dialog that gets its picture and its view only after it opened with neither opens the pane with that view: the
// passes without a pane keep no view of their own.
#[trial]
fn a_view_given_with_the_first_picture_opens_the_pane() {
    let zooms = |late: bool| {
        let ready = Rc::new(Cell::new(!late));
        let seen = ready.clone();
        let mut fixture = Fixture::new(move |ui| {
            let mut dialog = ParamDialog::new("blur", "Blur", Param::parse_list(SPEC)).previews(true);
            if seen.get() {
                let picture = SizedTexture::new(TextureId::default(), vec2(640.0, 480.0));
                let view = PreviewView::default().zoomed_to(2.0).zoom_levels([0.67, 1.0, 2.0, 3.0]).zoom_range(0.67..=3.0);
                dialog = dialog.preview(PreviewState::Ready(picture)).preview_view(view);
            }
            dialog.show(ui);
        });
        fixture.room(vec2(1200.0, 900.0)).settle();
        ready.set(true);
        fixture.idle(2);
        fixture.settle();
        let zoom = |fixture: &Fixture| {
            let field = fixture.by_label("Zoom").expect("the dialog has a zoom row");
            fixture.tree().value_of(field.node).unwrap_or_default().to_owned()
        };
        let opened = zoom(&fixture);
        let zoom_in = fixture.by_label("Zoom in").expect("the zoom row has a zoom-in button");
        fixture.click(&zoom_in).settle();
        (opened, zoom(&fixture))
    };
    let (opened, stepped) = zooms(false);
    assert_ne!(opened, stepped, "the zoom button steps the view");
    assert_eq!(zooms(true), (opened, stepped), "a view that arrives with the picture opens the pane as one given from the start");
}

/// The rects of the radius slider, its number field, the Preview box and OK in a previewing blur dialog laid out as
/// `layout`.
fn laid_out(layout: ParamLayout) -> [egui::Rect; 4] {
    let mut fixture = Fixture::new(move |ui| {
        let picture = SizedTexture::new(TextureId::default(), vec2(64.0, 48.0));
        ParamDialog::new("blur", "Blur", Param::parse_list(SPEC)).previews(true).preview(PreviewState::Ready(picture)).layout(layout).show(ui);
    });
    fixture.settle();
    let slider = fixture.by_role(Role::SLIDER).into_iter().next().expect("the radius row has a slider");
    let field = fixture.by_role(Role::SPIN_BUTTON).into_iter().next().expect("the radius row has a number field");
    let preview = fixture
        .by_role(Role::CHECK_BOX)
        .into_iter()
        .find(|target| fixture.tree().name_of(target.node) == Some("Preview"))
        .expect("the footer has the Preview box");
    let ok = fixture.by_label("OK").expect("the footer has OK");
    [slider.rect, field.rect, preview.rect, ok.rect]
}

// Stacked puts each slider under its number field and the buttons across the foot, the Preview box before them;
// Below stands the buttons beside the body.
#[trial]
fn the_stacked_layout_stacks_sliders_and_puts_the_buttons_across_the_foot() {
    let [slider, field, preview, ok] = laid_out(ParamLayout::Stacked);
    assert!(above(field, slider), "the number field stands over the slider");
    assert!(above(slider, ok) && above(slider, preview), "the footer is under the rows");
    assert!(left_of(preview, ok), "the Preview box comes before OK on the footer line");
    let [slider, _, preview, ok] = laid_out(ParamLayout::Below);
    assert!(left_of(slider, ok), "the buttons stand beside the body");
    assert!(above(ok, preview), "the Preview box is under the buttons");
}

/// A form dialog with a radio row whose options follow its caption, then a number row captioned `caption`. Returns the
/// tops of the radio options, the number field's rect and OK's rect.
fn radio_then_number(caption: &'static str) -> (Vec<f32>, egui::Rect, egui::Rect) {
    let mut fixture = Fixture::new(move |ui| {
        let options = vec![("mono".to_owned(), Label::from("Mono")), ("stereo".to_owned(), Label::from("Stereo"))];
        let rows = vec![
            Param::new("format", "Channel Format:", ParamKind::radio(options, Some("mono".to_owned()))).options_after_caption(),
            Param::new("count", caption, ParamKind::int(Some(1), Some(4), 1)),
        ];
        ParamDialog::new("channels", "Audio Channels", rows).show(ui);
    });
    fixture.room(Vec2::new(1200.0, 900.0));
    fixture.settle();
    let radios = fixture.by_role(Role::RADIO_BUTTON).into_iter().map(|target| target.rect.top()).collect();
    let field = fixture.by_role(Role::SPIN_BUTTON).into_iter().next().expect("the count row has a number field").rect;
    let ok = fixture.by_label("OK").expect("the footer has OK").rect;
    (radios, field, ok)
}

// A row measured before the widest caption of its form measured beside a narrower caption column: the dialog's
// content column takes the width the rows need at the widest caption, so a radio row that shows on one line was not
// measured wrapped, and the dialog leaves no band above its footer (production's Audio Channels dialog has none).
#[trial]
fn a_radio_row_before_a_wider_caption_leaves_no_band_over_the_footer() {
    let (_, field, ok) = radio_then_number("Clips:");
    let gap = ok.top() - field.bottom();
    let (radios, field, ok) = radio_then_number("Number of Audio Clips:");
    assert!(radios.iter().all(|top| (top - radios[0]).abs() <= 1.0), "the options show on one line: {radios:?}");
    assert!(ok.top() - field.bottom() <= gap + 1.0, "no band over the footer: {field:?} {ok:?}, against a gap of {gap}");
}

/// A form dialog whose fields fill their rows, with a name row, a radio group and a four-line description holding
/// `description`. Returns the description field's rect, OK's rect and the passes a frame runs once it has settled.
fn described(description: &'static str) -> (egui::Rect, egui::Rect, usize) {
    let fields = Rc::new(RefCell::new(DialogFields::from_pairs([("name", "Motion"), ("type", "scale"), ("notes", description)])));
    let mut fixture = Fixture::new(move |ui| {
        let options = vec![("scale".to_owned(), Label::from("Scale")), ("none".to_owned(), Label::from("Without keyframes"))];
        let rows = vec![
            Param::new("name", "Name", ParamKind::text("")),
            Param::new("type", "Type", ParamKind::radio(options, Some("scale".to_owned()))),
            Param::new("notes", "Description", ParamKind::text("")).multiline(4),
        ];
        ParamDialog::new("preset", "Save Preset", rows).values(Bind::bound(&mut *fields.borrow_mut())).show(ui);
    });
    fixture.root_value(FormControls::Fill);
    fixture.room(Vec2::new(1440.0, 900.0));
    fixture.settle();
    let field = fixture.by_label("Description").expect("the description row has a field").rect;
    let ok = fixture.by_label("OK").expect("the footer has OK").rect;
    let passes = fixture.frame(Vec::new()).passes();
    (field, ok, passes)
}

// A multi-line field that fills its row grows with its text at the width it shows at: the dialog is as tall as the
// field at that width, so a long description leaves no band above the footer (production's Save Preset has none).
#[trial]
fn a_long_multi_line_row_leaves_no_band_over_the_footer() {
    let (field, ok, _) = described("Short.");
    let gap = ok.top() - field.bottom();
    let long = "A long description of this preset that runs well past one line so the multi-line description field has to \
                wrap and grow or scroll: it keeps going with more words about scale, position and opacity keyframes, the \
                feel of the move, where it works best, and what it should be paired with.";
    let (field, ok, _) = described(long);
    assert!(ok.top() - field.bottom() <= gap + 1.0, "no band over the footer: {field:?} {ok:?}, against a gap of {gap}");
}

// A settled form dialog with a long multi-line description runs one pass a frame: a layout that changes a value it
// measured every frame asks egui for a rerun each frame, and hides what it paints behind the rerun warning.
#[trial]
fn a_settled_dialog_with_a_long_description_runs_one_pass_a_frame() {
    let long = "A long description of this preset that runs well past one line so the multi-line description field has to \
                wrap and grow or scroll: it keeps going with more words about scale, position and opacity keyframes.";
    let (_, _, passes) = described(long);
    assert_eq!(passes, 1, "a settled dialog asks for no rerun");
}

/// The notes and whether the dialog answered OK after typing "a", Enter, "b" in a Notes row of `lines` lines.
fn enter_in_notes(lines: Option<usize>) -> (String, bool) {
    let values = Rc::new(RefCell::new(DialogFields::new()));
    let accepted = Rc::new(Cell::new(false));
    let (shown, ok) = (values.clone(), accepted.clone());
    let mut fixture = Fixture::new(move |ui| {
        let notes = Param::new("notes", "Notes", ParamKind::text(""));
        let params = vec![lines.map_or(notes.clone(), |lines| notes.multiline(lines))];
        let out = ParamDialog::new("info", "Info", params).values(Bind::bound(&mut *shown.borrow_mut())).show(ui);
        if out.result.is_some() {
            ok.set(true);
        }
    });
    fixture.settle();
    let field = fixture.by_label("Notes").expect("the notes row has a field");
    fixture.click(&field).settle();
    fixture.type_text("a");
    fixture.key(Key::Enter, Modifiers::NONE).settle();
    if !accepted.get() {
        fixture.type_text("b").settle();
    }
    let notes = values.borrow().text("notes").unwrap_or_default().to_owned();
    (notes, accepted.get())
}

// Enter in a multi-line row starts a new line and leaves the dialog open; in a single-line row it is the OK.
#[trial]
fn enter_in_a_multi_line_row_inserts_a_line_and_the_dialog_stays_open() {
    let (notes, accepted) = enter_in_notes(Some(3));
    assert_eq!((notes.as_str(), accepted), ("a\nb", false));
    let (_, accepted) = enter_in_notes(None);
    assert!(accepted, "Enter in a single-line row answers OK");
}

/// A Blur dialog over the host's values.
fn blur(fields: &mut DialogFields) -> ParamDialog<'_> {
    ParamDialog::new("blur", "Blur", Param::parse_list(SPEC)).values(Bind::bound(fields))
}

/// A fixture that runs `host` every pass. While `twice` is on, egui runs each frame twice and gives the frame's input
/// to its first pass only.
fn host_fixture(host: &Rc<RefCell<DialogHost>>, twice: &Rc<Cell<bool>>) -> Fixture {
    let (shown, twice) = (Rc::clone(host), Rc::clone(twice));
    let mut fixture = Fixture::new(move |ui| {
        shown.borrow_mut().run(ui);
        if twice.get() && ui.ctx().current_pass_index() == 0 {
            ui.ctx().request_discard("the frame runs twice");
        }
    });
    fixture.room(Vec2::new(1200.0, 900.0));
    fixture
}

/// `act` on the open `HostedParamDialog`; `None` when none is open.
fn on_dialog<T>(host: &Rc<RefCell<DialogHost>>, act: impl FnOnce(&mut HostedParamDialog) -> T) -> Option<T> {
    host.borrow_mut().get_mut::<HostedParamDialog>().map(act)
}

// A step dialog opened with recorded fields lists them, and a host set of one, before its first pass: an Actions step
// reads and fills its dialog in the call that opens it.
#[trial]
fn a_hosted_param_dialog_lists_its_opening_fields_and_takes_a_set_before_its_first_pass() {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let fixture = Fixture::new(|_| {});
    let fields = DialogFields::from_pairs([("radius".to_owned(), FieldValue::Number(2.0))]);
    let id = host.borrow_mut().open(HostedParamDialog::new(fixture.ctx(), "blur", fields, blur));
    let listed =
        |host: &Rc<RefCell<DialogHost>>| host.borrow().open_dialogs().into_iter().find(|dialog| dialog.id == id).and_then(|dialog| dialog.fields);
    let fields = listed(&host).expect("the dialog lists its fields");
    assert_eq!((fields["radius"].as_f64(), fields["smooth"].clone()), (Some(2.0), json!(false)), "the opening field and the defaults: {fields}");
    assert_eq!(host.borrow_mut().set_json_field(fixture.ctx(), id, "radius", json!(4)), Ok(()));
    assert_eq!(listed(&host).and_then(|fields| fields["radius"].as_f64()), Some(4.0), "the set lists before any pass");
}

// A hosted dialog that previews is previewing from the call that opens it, before any pass and without a picture
// (a canvas-only preview); its Preview box turns it off. A dialog that does not preview has no box.
#[trial]
fn a_hosted_dialog_that_previews_is_previewing_before_its_first_pass() {
    let (host, twice) = (Rc::new(RefCell::new(DialogHost::new())), Rc::new(Cell::new(false)));
    let mut fixture = host_fixture(&host, &twice);
    host.borrow_mut().open(HostedParamDialog::new(fixture.ctx(), "blur", DialogFields::new(), |fields| blur(fields).previews(true)));
    assert_eq!(on_dialog(&host, |dialog| dialog.is_previewing()), Some(true), "previewing before the first pass");
    fixture.idle(4);
    let preview = fixture.by_label("Preview").expect("the Preview box without a picture");
    fixture.click(&preview).idle(4);
    assert_eq!(on_dialog(&host, |dialog| dialog.is_previewing()), Some(false), "the box turns the preview off");

    let host = Rc::new(RefCell::new(DialogHost::new()));
    let mut fixture = host_fixture(&host, &twice);
    host.borrow_mut().open(HostedParamDialog::new(fixture.ctx(), "blur", DialogFields::new(), blur));
    fixture.idle(4);
    assert_eq!(on_dialog(&host, |dialog| dialog.is_previewing()), Some(false), "a dialog that does not preview");
    assert!(fixture.by_label("Preview").is_none(), "has no Preview box");
}

#[trial]
fn a_host_can_remember_the_preview_choice_when_a_dialog_is_cancelled() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};

    let chosen = Arc::new(AtomicBool::new(true));
    let (host, twice) = (Rc::new(RefCell::new(DialogHost::new())), Rc::new(Cell::new(false)));
    let mut fixture = host_fixture(&host, &twice);
    let reported = Arc::clone(&chosen);
    host.borrow_mut().open(
        HostedParamDialog::new(fixture.ctx(), "blur", DialogFields::new(), |fields| blur(fields).previews(true))
            .on_preview_changed(move |on| reported.store(on, Ordering::Relaxed)),
    );
    fixture.idle(4);
    let preview = fixture.by_label("Preview").expect("Preview check box");
    fixture.click(&preview).idle(4);
    assert!(host.borrow_mut().cancel::<HostedParamDialog>(fixture.ctx()));
    assert!(!chosen.load(Ordering::Relaxed));

    let dialog = HostedParamDialog::new(fixture.ctx(), "blur", DialogFields::new(), |fields| blur(fields).previews(true));
    let dialog = if chosen.load(Ordering::Relaxed) { dialog } else { dialog.preview_off() };
    host.borrow_mut().open(dialog);
    assert_eq!(on_dialog(&host, |dialog| dialog.is_previewing()), Some(false));
}

/// Why the host refuses the held OK.
const REFUSED: &str = "The radius is too large for this layer.";

// OK of a held dialog files its answer once, in a frame that runs twice too, and waits with OK disabled; a refusal
// shows under the rows until a value changes; `confirm` files like the button, and the accepted answer closes the
// dialog with the held values.
#[trial]
fn a_held_ok_refused_keeps_the_dialog_open_and_an_accepted_one_closes() {
    let (host, twice) = (Rc::new(RefCell::new(DialogHost::new())), Rc::new(Cell::new(false)));
    let mut fixture = host_fixture(&host, &twice);
    host.borrow_mut().open(HostedParamDialog::new(fixture.ctx(), "blur", DialogFields::new(), blur).held_ok());
    fixture.idle(10);

    twice.set(true);
    fixture.key(Key::Enter, Modifiers::NONE);
    assert_eq!(fixture.passes(), 2, "the frame ran a second pass");
    twice.set(false);
    fixture.idle(4);
    let filed = on_dialog(&host, HostedParamDialog::take_ok).flatten().expect("Enter files the held OK");
    assert_eq!(filed.id, dialog_id("blur"), "the answer names the dialog that filed it");
    assert_eq!(on_dialog(&host, HostedParamDialog::take_ok).flatten(), None, "the OK is filed once");
    assert!(host.borrow().is_open::<HostedParamDialog>(), "a held OK keeps the dialog open");
    let ok = fixture.by_label("OK").expect("the OK button");
    assert!(fixture.tree().is_disabled_key(ok.node), "OK waits disabled for the host's answer");

    assert_eq!(host.borrow().held_state(dialog_id("blur")), Some(HeldOk::Waiting), "the filed OK waits for the host");
    on_dialog(&host, |dialog| dialog.answer_ok(Err(Label::from(REFUSED))));
    assert_eq!(host.borrow().held_state(dialog_id("blur")), Some(HeldOk::Refused(Label::from(REFUSED))));
    fixture.idle(4);
    assert!(fixture.by_label(REFUSED).is_some(), "the refusal shows under the rows");
    let ok = fixture.by_label("OK").expect("the OK button");
    assert!(!fixture.tree().is_disabled_key(ok.node), "a refusal enables OK again");
    let smooth = fixture.by_label("Smooth").expect("the smooth row has a check box");
    fixture.click(&smooth).idle(4);
    assert!(fixture.by_label(REFUSED).is_none(), "a changed value clears the refusal");

    let ctx = fixture.ctx().clone();
    assert!(!host.borrow_mut().confirm::<HostedParamDialog>(&ctx), "confirm on a held dialog answers nothing yet");
    let filed = on_dialog(&host, HostedParamDialog::take_ok).flatten().expect("confirm files the held OK as the button does");
    assert_eq!(filed.fields.bool("smooth"), Some(true), "the held answer has the values confirmed");
    on_dialog(&host, |dialog| dialog.answer_ok(Ok(())));
    assert_eq!(host.borrow().held_state(dialog_id("blur")), Some(HeldOk::Accepted), "the accepted OK closes at the next pass");
    fixture.idle(4);
    let answered = host.borrow_mut().take_keyed::<HostedParamDialog>().map(|(result, _)| result).and_then(DialogResult::ok);
    assert_eq!(answered.map(|result| result.fields), Some(filed.fields), "the accepted OK closes the dialog with the held values");

    // A form that stays open after an accepted answer (Symbol Insert): the accepted OK hands the values out once, the
    // held state returns to idle and the dialog is still open with OK enabled.
    let held = Rc::new(RefCell::new(HeldAnswer::<bool>::new()));
    let (state, accepted, closed) = (Rc::clone(&held), Rc::new(Cell::new(0)), Rc::new(Cell::new(false)));
    let (count, ended) = (Rc::clone(&accepted), Rc::clone(&closed));
    let mut fixture = Fixture::new(move |ui| {
        let mut held = state.borrow_mut();
        let shown = FormDialog::own("Insert").held(&mut held).accept_stays_open(true).show(ui, |ui, _, value: &mut bool| {
            Checkbox::new(Bind::bound(value)).label("Wide").show(ui);
            true
        });
        if shown.accepted.is_some() {
            count.set(count.get() + 1);
        }
        if shown.closed.is_some() {
            ended.set(true);
        }
    });
    fixture.idle(10);
    fixture.key(Key::Enter, Modifiers::NONE);
    fixture.idle(4);
    assert!(held.borrow().is_waiting(), "Enter files the values and waits");
    let ok = fixture.by_label("OK").expect("the OK button");
    assert!(fixture.tree().is_disabled_key(ok.node), "OK waits disabled while the answer is out");
    assert!(held.borrow_mut().answer(Ok(())), "an answer was filed");
    fixture.idle(4);
    assert_eq!(accepted.get(), 1, "the accepted answer comes out once");
    assert!(!closed.get(), "an accepted answer leaves the dialog open");
    assert_eq!(held.borrow().state(), None, "the held state is idle again");
    let ok = fixture.by_label("OK").expect("the dialog is still open");
    assert!(!fixture.tree().is_disabled_key(ok.node), "OK is enabled again");
}

// The body's activation is the OK press: under `held`, a double click on a cell that calls `FormCx::accept` files the
// values once, in a frame that runs twice too, and the dialog stays open waiting with OK disabled.
#[trial]
fn a_body_accept_files_a_held_ok_once_and_waits() {
    let (held, twice, filed, closed) =
        (Rc::new(RefCell::new(HeldAnswer::<String>::new())), Rc::new(Cell::new(false)), Rc::new(RefCell::new(Vec::new())), Rc::new(Cell::new(false)));
    let (state, again, files, ended) = (Rc::clone(&held), Rc::clone(&twice), Rc::clone(&filed), Rc::clone(&closed));
    let mut fixture = Fixture::new(move |ui| {
        let mut held = state.borrow_mut();
        let shown = FormDialog::own("Insert Symbol").held(&mut held).show(ui, |ui, cx, value: &mut String| {
            let cell = Button::new("Sun").show(ui);
            if clicked(&cell) {
                *value = "Sun".to_owned();
            }
            if cell.clicks == 2 {
                cx.accept();
            }
            !value.is_empty()
        });
        if let Some(values) = held.take() {
            files.borrow_mut().push(values);
        }
        if shown.closed.is_some() {
            ended.set(true);
        }
        if again.get() && ui.ctx().current_pass_index() == 0 {
            ui.ctx().request_discard("the frame runs twice");
        }
    });
    fixture.idle(10);
    let cell = fixture.by_label("Sun").expect("the body's cell");
    fixture.click(&cell);
    assert!(filed.borrow().is_empty(), "a single click files nothing");
    twice.set(true);
    fixture.click(&cell);
    assert_eq!(fixture.passes(), 2, "the frame ran a second pass");
    twice.set(false);
    fixture.idle(4);
    assert_eq!(*filed.borrow(), ["Sun"], "the double click files the values once");
    assert!(held.borrow().is_waiting(), "the filed values wait for the app's answer");
    assert!(!closed.get(), "a held accept keeps the dialog open");
    let ok = fixture.by_label("OK").expect("the OK button");
    assert!(fixture.tree().is_disabled_key(ok.node), "OK waits disabled for the answer");
}

// A form without OK shows none, and Enter picks its one Accept-role extra, which keeps its index after Close.
#[trial]
fn a_form_without_ok_shows_none_and_enter_picks_its_accept_extra() {
    let (picked, closed) = (Rc::new(RefCell::new(Vec::new())), Rc::new(Cell::new(false)));
    let (picks, ended) = (Rc::clone(&picked), Rc::clone(&closed));
    let mut fixture = Fixture::new(move |ui| {
        let shown = FormDialog::own("Mark Entry")
            .buttons(FormButtons::Close)
            .extra_buttons([
                FooterButton::new("Mark All", DialogRole::Other).stays_open(true),
                FooterButton::new("Mark", DialogRole::Accept).stays_open(true),
            ])
            .show(ui, |ui, _, value: &mut bool| {
                Checkbox::new(Bind::bound(value)).label("Bold").show(ui);
                true
            });
        picks.borrow_mut().extend(shown.picked);
        if shown.closed.is_some() {
            ended.set(true);
        }
    });
    fixture.idle(10);
    assert!(fixture.by_label("OK").is_none(), "a form without OK shows none");
    assert!(fixture.by_label("Close").is_some(), "its one closing button is Close");
    // Focus on the check box, so Enter goes to the footer's default button rather than a focused one.
    let bold = fixture.by_label("Bold").expect("the body's check box");
    fixture.click(&bold).idle(2);
    fixture.key(Key::Enter, Modifiers::NONE).idle(4);
    assert_eq!(*picked.borrow(), [3], "Enter picks Mark, the second extra");
    assert!(!closed.get(), "the extra keeps the dialog open");
}

// In a form without OK, an Accept extra that stays open is disabled while the body reports its values invalid.
#[trial]
fn a_form_without_ok_disables_its_accept_extra_while_the_values_are_invalid() {
    let picked = Rc::new(RefCell::new(Vec::new()));
    let picks = Rc::clone(&picked);
    let mut fixture = Fixture::new(move |ui| {
        let form = FormDialog::own("Mark Entry").buttons(FormButtons::Close).extra_buttons([FooterButton::new("Mark", DialogRole::Accept)]);
        let shown = form.show(ui, |ui, _, value: &mut bool| {
            Checkbox::new(Bind::bound(value)).label("Bold").show(ui);
            false
        });
        picks.borrow_mut().extend(shown.picked);
    });
    fixture.idle(10);
    let mark = fixture.by_label("Mark").expect("the extra button");
    assert!(fixture.tree().is_disabled_key(mark.node), "Mark is disabled while the values are invalid");
    fixture.click(&mark).idle(4);
    assert!(picked.borrow().is_empty(), "a disabled Mark is not picked: {:?}", picked.borrow());
}

/// A note the host's job gives the dialog.
const CHECKING: &str = "Checking pages…";

/// Why the host holds OK back.
const NOT_READY: &str = "The pages are still being checked.";

// The notes and the OK state the host sets between passes show in the next pass: the note under the rows and OK
// disabled, with `confirm` refused too; `Ok` and an empty list put OK and the rows back in the pass after.
#[trial]
fn notes_and_the_ok_state_the_host_sets_show_in_the_next_pass() {
    let (host, twice) = (Rc::new(RefCell::new(DialogHost::new())), Rc::new(Cell::new(false)));
    let mut fixture = host_fixture(&host, &twice);
    host.borrow_mut().open(HostedParamDialog::new(fixture.ctx(), "blur", DialogFields::new(), blur));
    fixture.idle(4);
    on_dialog(&host, |dialog| {
        dialog.set_notes(vec![Label::from(CHECKING)]);
        dialog.set_ready(Err(Label::from(NOT_READY)));
    });
    fixture.idle(1);
    assert!(fixture.by_label(CHECKING).is_some(), "the note shows in the next pass");
    let ok = fixture.by_label("OK").expect("the OK button");
    assert!(fixture.tree().is_disabled_key(ok.node), "OK is disabled in the next pass");
    let ctx = fixture.ctx().clone();
    assert!(!host.borrow_mut().confirm::<HostedParamDialog>(&ctx), "confirm answers nothing while the host holds OK");
    assert!(host.borrow().is_open::<HostedParamDialog>(), "the dialog stays open");

    on_dialog(&host, |dialog| {
        dialog.set_notes(Vec::new());
        dialog.set_ready(Ok(()));
    });
    fixture.idle(1);
    assert!(fixture.by_label(CHECKING).is_none(), "an empty list shows no note");
    let ok = fixture.by_label("OK").expect("the OK button");
    assert!(!fixture.tree().is_disabled_key(ok.node), "`Ok` leaves OK to the build again");
}

/// A note the host keys carries the host's whole key, and the notes it does not key carry none of it.
#[trial]
fn a_keyed_note_carries_the_hosts_key() {
    let (host, twice) = (Rc::new(RefCell::new(DialogHost::new())), Rc::new(Cell::new(false)));
    let mut fixture = host_fixture(&host, &twice);
    host.borrow_mut().open(HostedParamDialog::new(fixture.ctx(), "blur", DialogFields::new(), blur));
    fixture.idle(4);
    on_dialog(&host, |dialog| {
        dialog.set_notes(vec![Label::from("Size: 1920 × 1080"), Label::from("Format: PNG"), Label::from("At 00:00:01:00")]);
        dialog.set_note_key(2, "exportFrame.timecode");
    });
    fixture.idle(1);
    let keyed = fixture.tree().find_key("exportFrame.timecode");
    assert_eq!(keyed.len(), 1, "the keyed note is found by the host's key");
    let timecode = fixture.by_label("At 00:00:01:00").expect("the third note");
    assert_eq!(keyed[0], timecode.node, "the key names the third note");
}

/// A row label the host's job words.
const PAGES_3_TO_5: &str = "Smooth pages 3–5";

// A row label and a hidden row the host sets between passes show in the next pass, over what `build` gives: the row
// takes the host's words, and a hidden row is gone and refuses a set through automation until the host shows it.
#[trial]
fn a_row_label_and_shown_state_the_host_sets_show_in_the_next_pass() {
    let (host, twice) = (Rc::new(RefCell::new(DialogHost::new())), Rc::new(Cell::new(false)));
    let mut fixture = host_fixture(&host, &twice);
    host.borrow_mut().open(HostedParamDialog::new(fixture.ctx(), "blur", DialogFields::new(), blur));
    fixture.idle(4);
    on_dialog(&host, |dialog| dialog.set_param_label("smooth", PAGES_3_TO_5));
    fixture.idle(1);
    assert!(fixture.by_label(PAGES_3_TO_5).is_some(), "the row shows the host's label");
    assert!(fixture.by_label("Smooth").is_none(), "the build's label is replaced");

    on_dialog(&host, |dialog| dialog.set_param_shown("smooth", false));
    fixture.idle(1);
    assert!(fixture.by_label(PAGES_3_TO_5).is_none(), "the hidden row is gone");
    let ctx = fixture.ctx().clone();
    assert!(host.borrow_mut().set_json_field(&ctx, dialog_id("blur"), "smooth", json!(true)).is_err(), "a hidden row refuses a set");
    assert!(fixture.by_label("Radius").is_some(), "the other rows stay");

    on_dialog(&host, |dialog| dialog.set_param_shown("smooth", true));
    fixture.idle(1);
    assert!(fixture.by_label(PAGES_3_TO_5).is_some(), "the row shows again");
    assert_eq!(host.borrow_mut().set_json_field(&ctx, dialog_id("blur"), "smooth", json!(true)), Ok(()));
}

// A dialog the app opens again under the same key, in the pass it takes the first one's Cancel, shows and answers.
#[trial]
fn a_hosted_dialog_reopened_under_the_same_key_opens() {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let reopen = Rc::new(Cell::new(true));
    let answered = Rc::new(RefCell::new(None::<DialogResult<ParamResult>>));
    let (shown, again, out) = (Rc::clone(&host), Rc::clone(&reopen), Rc::clone(&answered));
    let mut fixture = Fixture::new(move |ui| {
        let mut host = shown.borrow_mut();
        host.run(ui);
        if let Some(result) = host.take_keyed::<HostedParamDialog>().map(|(result, _)| result) {
            if again.replace(false) {
                host.open(HostedParamDialog::new(ui.ctx(), "blur", DialogFields::new(), blur));
            } else {
                *out.borrow_mut() = Some(result);
            }
        }
    });
    fixture.room(Vec2::new(1200.0, 900.0));
    host.borrow_mut().open(HostedParamDialog::new(fixture.ctx(), "blur", DialogFields::new(), blur));
    fixture.idle(10);
    fixture.key(Key::Escape, Modifiers::NONE).idle(10);
    assert!(!reopen.get(), "Escape closed the first dialog");
    assert!(fixture.by_label("Blur").is_some(), "the dialog opened again under the same key shows");
    fixture.key(Key::Enter, Modifiers::NONE).idle(4);
    assert!(matches!(*answered.borrow(), Some(DialogResult::Ok(_))), "the reopened dialog answers OK");
}

/// A previewing dialog with a files row, a custom row whose button asks for the `reload` action and two footer
/// buttons that keep it open.
fn stack_dialog(fields: &mut DialogFields) -> ParamDialog<'_> {
    let reload = Param::custom("reload", "Reload Sources", |ui, _, cx| {
        let shown = Button::new("Reload Sources").show(ui);
        if clicked(&shown) {
            cx.request_action("reload");
        }
        shown.response().clone()
    });
    ParamDialog::new("stack", "Load Files into Stack", vec![Param::files("sources", "Source Files").folder_mode(true), reload])
        .values(Bind::bound(fields))
        .extra_buttons(vec![
            ("load".to_owned(), FooterButton::new(Label::from("Load…"), DialogRole::Other).stays_open(true)),
            ("save".to_owned(), FooterButton::new(Label::from("Save…"), DialogRole::Other).stays_open(true)),
        ])
        .previews(true)
}

/// The `{files, folder, useFolder}` value of a files row that lists `folder`.
fn folder_value(folder: &str) -> serde_json::Value {
    json!({ "files": [], "folder": folder, "useFolder": true })
}

// A footer button and a custom row's button that keep the dialog open are reported once by their id on the one
// action channel, and a press on the preview pager once as its step, in a frame that runs twice too; a folder listing
// is asked for once; `cancel_requests` drops them all.
#[trial]
fn a_hosted_dialogs_new_requests_come_once_and_a_cancel_drops_them() {
    let (host, twice) = (Rc::new(RefCell::new(DialogHost::new())), Rc::new(Cell::new(false)));
    let mut fixture = host_fixture(&host, &twice);
    host.borrow_mut().open(HostedParamDialog::new(fixture.ctx(), "stack", DialogFields::new(), stack_dialog));
    let picture = SizedTexture::new(TextureId::default(), vec2(64.0, 48.0));
    let pager = PanePager { shown: 1, count: 3, back: false, next: true, ..PanePager::default() };
    on_dialog(&host, |dialog| {
        dialog.set_preview(Some(PreviewState::Ready(picture)));
        dialog.set_preview_pager(Some(pager));
    });
    fixture.idle(10);
    let press_twice = |fixture: &mut Fixture, label: &str| {
        let target = fixture.by_label(label).unwrap_or_else(|| panic!("the {label} button"));
        twice.set(true);
        fixture.click(&target);
        assert_eq!(fixture.passes(), 2, "the frame ran a second pass");
        twice.set(false);
        fixture.idle(4);
    };

    press_twice(&mut fixture, "Save…");
    assert_eq!(on_dialog(&host, HostedParamDialog::take_action).flatten().as_deref(), Some("save"), "the footer press is reported by its id");
    assert_eq!(on_dialog(&host, HostedParamDialog::take_action).flatten(), None, "the footer press is reported once");
    assert!(host.borrow().is_open::<HostedParamDialog>(), "the button keeps the dialog open");
    press_twice(&mut fixture, "Reload Sources");
    assert_eq!(on_dialog(&host, HostedParamDialog::take_action).flatten().as_deref(), Some("reload"), "the row's press is reported by its id");
    assert_eq!(on_dialog(&host, HostedParamDialog::take_action).flatten(), None, "the row's press is reported once");
    press_twice(&mut fixture, "Next");
    assert_eq!(on_dialog(&host, HostedParamDialog::take_preview_step).flatten(), Some(PagerStep::Next), "the pager press is its step");
    assert_eq!(on_dialog(&host, HostedParamDialog::take_preview_step).flatten(), None, "the step is reported once");

    let ctx = fixture.ctx().clone();
    host.borrow_mut().set_json_field(&ctx, dialog_id("stack"), "sources", folder_value("/photos/shoot")).expect("the files row takes a folder");
    fixture.idle(4);
    let listing = on_dialog(&host, HostedParamDialog::take_listing).flatten().expect("a new folder asks for its files");
    assert_eq!((listing.key.as_str(), listing.folder), ("sources", PathBuf::from("/photos/shoot")));
    assert_eq!(on_dialog(&host, HostedParamDialog::take_listing).flatten(), None, "the listing is asked for once");

    let load = fixture.by_label("Load…").expect("the Load… button");
    fixture.click(&load).idle(2);
    let next = fixture.by_label("Next").expect("the pager's Next button");
    fixture.click(&next).idle(2);
    host.borrow_mut().set_json_field(&ctx, dialog_id("stack"), "sources", folder_value("/photos/other")).expect("the files row takes a folder");
    fixture.idle(4);
    on_dialog(&host, HostedParamDialog::cancel_requests);
    assert_eq!(on_dialog(&host, HostedParamDialog::take_action).flatten(), None, "a cancel drops the footer press");
    assert_eq!(on_dialog(&host, HostedParamDialog::take_preview_step).flatten(), None, "a cancel drops the pager step");
    assert_eq!(on_dialog(&host, HostedParamDialog::take_listing).flatten(), None, "a cancel drops the listing request");
}

/// A dialog with a custom row whose button asks the host to run the action `pen`.
fn pen_dialog(fields: &mut DialogFields) -> ParamDialog<'_> {
    let pen = Param::custom("pen", "Pen", |ui, _, cx| {
        let pressed = Button::new("Pen…").show(ui);
        if clicked(&pressed) {
            cx.request_action("pen");
        }
        pressed.response().clone()
    });
    ParamDialog::new("pens", "Pens", vec![pen]).values(Bind::bound(fields))
}

// A custom row's action request reaches the host once, in a frame that runs twice too.
#[trial]
fn a_custom_rows_action_request_reaches_the_host_once() {
    let (host, twice) = (Rc::new(RefCell::new(DialogHost::new())), Rc::new(Cell::new(false)));
    let mut fixture = host_fixture(&host, &twice);
    host.borrow_mut().open(HostedParamDialog::new(fixture.ctx(), "pens", DialogFields::new(), pen_dialog));
    fixture.idle(10);
    let pen = fixture.by_label("Pen").expect("the row's button, named by the row");
    twice.set(true);
    fixture.click(&pen);
    twice.set(false);
    fixture.idle(4);
    assert_eq!(on_dialog(&host, HostedParamDialog::take_actions), Some(vec!["pen".to_owned()]), "the press asks for the action");
    assert_eq!(on_dialog(&host, HostedParamDialog::take_actions), Some(Vec::new()), "the request is taken once");
}

// An edit of a row reports its key once, in a frame that runs twice too, and a set through automation reports its
// key; passes with no edit report none.
#[trial]
fn a_hosted_dialog_reports_the_rows_an_edit_changed_once() {
    let (host, twice) = (Rc::new(RefCell::new(DialogHost::new())), Rc::new(Cell::new(false)));
    let mut fixture = host_fixture(&host, &twice);
    host.borrow_mut().open(HostedParamDialog::new(fixture.ctx(), "blur", DialogFields::new(), blur));
    fixture.idle(10);
    let edited = || on_dialog(&host, HostedParamDialog::take_edited).unwrap_or_default();
    assert_eq!(edited(), Vec::<String>::new(), "opening and passes with no edit report none");

    let smooth = fixture.by_label("Smooth").expect("the smooth row has a check box");
    twice.set(true);
    fixture.click(&smooth);
    assert_eq!(fixture.passes(), 2, "the frame ran a second pass");
    twice.set(false);
    fixture.idle(4);
    assert_eq!(edited(), ["smooth"], "the edit reports its row");
    fixture.idle(4);
    assert_eq!(edited(), Vec::<String>::new(), "the edit is reported once");

    let ctx = fixture.ctx().clone();
    host.borrow_mut().set_json_field(&ctx, dialog_id("blur"), "radius", json!(40)).expect("the radius row takes a number");
    assert_eq!(edited(), ["radius"], "a set through automation reports its row");
}

// A set through automation reports every field it named, a field it left at its value included, once each; a user's
// edit and a refused set name none.
#[trial]
fn a_hosted_dialog_reports_the_fields_a_set_named() {
    let (host, twice) = (Rc::new(RefCell::new(DialogHost::new())), Rc::new(Cell::new(false)));
    let mut fixture = host_fixture(&host, &twice);
    host.borrow_mut().open(HostedParamDialog::new(fixture.ctx(), "blur", DialogFields::new(), blur));
    fixture.idle(10);
    let ctx = fixture.ctx().clone();
    let edited = || on_dialog(&host, HostedParamDialog::take_edited).unwrap_or_default();
    let named = || on_dialog(&host, HostedParamDialog::take_named).unwrap_or_default();

    host.borrow_mut().set_json_field(&ctx, dialog_id("blur"), "radius", json!(40)).expect("the radius row takes a number");
    assert_eq!(edited(), ["radius"], "the first set changes the radius");
    assert_eq!(named(), ["radius"], "the first set names the radius");

    let set = [("smooth".to_owned(), json!(true)), ("radius".to_owned(), json!(40))];
    host.borrow_mut().set_json_fields(&ctx, dialog_id("blur"), &set).expect("both rows take the values");
    assert_eq!(edited(), ["smooth"], "the unchanged radius is no edit");
    assert_eq!(named(), ["smooth", "radius"], "the set names both fields, the unchanged radius included, in order");
    assert_eq!(named(), Vec::<String>::new(), "the named fields are reported once");

    let refused = [("radius".to_owned(), json!(20)), ("smooth".to_owned(), json!("no"))];
    assert!(host.borrow_mut().set_json_fields(&ctx, dialog_id("blur"), &refused).is_err(), "a text is no check box value");
    assert_eq!(named(), Vec::<String>::new(), "a refused set names nothing");

    fixture.idle(4);
    let smooth = fixture.by_label("Smooth").expect("the smooth row has a check box");
    fixture.click(&smooth).idle(4);
    assert_eq!(edited(), ["smooth"], "the click edits the row");
    assert_eq!(named(), Vec::<String>::new(), "a user's edit names nothing");
}

// `HostRequests::set_field` names its field when the value does not change, and `extend` keeps each named field once.
#[trial]
fn host_requests_name_a_field_set_to_its_value() {
    let params = Param::parse_list(SPEC);
    let mut fields = DialogFields::new();
    let mut requests = HostRequests::new();
    requests.set_field(&params, &mut fields, "radius", json!(30)).expect("the radius row takes a number");
    let _ = (requests.take_edited(), requests.take_named());

    requests.set_field(&params, &mut fields, "radius", json!(30)).expect("the radius row takes a number");
    assert_eq!(requests.take_edited(), Vec::<String>::new(), "the same value is no edit");
    fields.set("radius", FieldValue::Int(30));
    requests.set_field(&params, &mut fields, "radius", json!(30.0)).expect("the radius row takes a number");
    assert_eq!(requests.take_edited(), Vec::<String>::new(), "a whole number written as a number over the same int is no edit");
    let mut other = HostRequests::new();
    other.set_field(&params, &mut fields, "smooth", json!(true)).expect("the smooth row takes a bool");
    other.request_named(["radius".to_owned()]);
    requests.extend(other);
    assert_eq!(requests.take_named(), ["radius", "smooth"], "the radius is named once, then the smooth row");

    assert!(requests.set_field(&params, &mut fields, "radius", json!("wide")).is_err(), "a text is no radius");
    assert_eq!(requests.take_named(), Vec::<String>::new(), "a refused set names nothing");
}

/// A dialog with a radio row whose second option is disabled.
fn brush_tip(fields: &mut DialogFields) -> ParamDialog<'_> {
    let options = vec![("round".to_owned(), Label::from("Round")), ("square".to_owned(), Label::from("Square"))];
    let shape = Param::new("shape", "Shape", ParamKind::radio(options, Some("round".to_owned()))).disabled_options(["square"]);
    ParamDialog::new("brush", "Brush Tip", vec![shape]).values(Bind::bound(fields))
}

// A disabled radio option is a disabled node, a click on it changes nothing, and the control surface is refused it.
#[trial]
fn a_disabled_radio_option_is_greyed_and_refused() {
    let (host, twice) = (Rc::new(RefCell::new(DialogHost::new())), Rc::new(Cell::new(false)));
    let mut fixture = host_fixture(&host, &twice);
    host.borrow_mut().open(HostedParamDialog::new(fixture.ctx(), "brush", DialogFields::new(), brush_tip));
    fixture.idle(10);
    let shape = || on_dialog(&host, |dialog| dialog.fields().text("shape").map(str::to_owned)).flatten();

    let square = fixture.by_label("Square").expect("the disabled option shows");
    assert!(fixture.tree().is_disabled_key(square.node), "the disabled option is a disabled node");
    fixture.click(&square).idle(4);
    assert_eq!(shape().as_deref(), Some("round"), "a click on the disabled option changes nothing");

    let ctx = fixture.ctx().clone();
    let refused = host.borrow_mut().set_json_field(&ctx, dialog_id("brush"), "shape", json!("square"));
    assert!(refused.as_ref().is_err_and(|message| message.contains("`shape` can't take")), "the disabled option is refused: {refused:?}");
    assert_eq!(shape().as_deref(), Some("round"), "the refused value is not set");
}

/// The filter's parameters; `narrow` is the next version, whose rows take less.
fn filter_params(narrow: bool) -> Vec<Param> {
    let spec = if narrow {
        r#"{"radius":0..50=10,"method":"spin|zoom","smooth":bool}"#
    } else {
        r#"{"radius":0..100=10,"method":"spin|zoom|twist","smooth":bool}"#
    };
    let edges = vec![("wrap".to_owned(), Label::from("Wrap")), ("repeat".to_owned(), Label::from("Repeat"))];
    let edge = Param::new("edge", "Edge", ParamKind::radio(edges, Some("wrap".to_owned())));
    let mut params = Param::parse_list(spec);
    params.push(if narrow { edge.disabled_options(["repeat"]) } else { edge });
    params.push(Param::new("pattern", "Pattern", ParamKind::pattern(Some("dots".to_owned()))));
    params
}

/// A remembering filter dialog; `narrow` offers fewer patterns.
fn filter(fields: &mut DialogFields, narrow: bool) -> ParamDialog<'_> {
    let ids: &'static [&'static str] = if narrow { &["dots"] } else { &["dots", "stripes"] };
    ParamDialog::new("filter", "Filter", filter_params(narrow))
        .values(Bind::bound(fields))
        .remember(SaveKey::new("trial.filter"))
        .patterns(PresetSource::new(ids, PresetFns::new(|ids, _| ids.iter().map(|id| PresetRow::item((*id).to_owned(), *id, 0)).collect())))
}

fn wide_filter(fields: &mut DialogFields) -> ParamDialog<'_> {
    filter(fields, false)
}

fn narrow_filter(fields: &mut DialogFields) -> ParamDialog<'_> {
    filter(fields, true)
}

// The open path keeps a remembered value only where its row takes it: a value past a range that shrank, an option no
// longer offered, a disabled option and a pattern the dialog no longer offers open as the row's default, and a value
// the row still takes opens as remembered.
#[trial]
fn a_remembered_value_its_row_refuses_opens_as_the_default() {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let shown = Rc::clone(&host);
    let mut fixture = Fixture::new(move |ui| {
        let mut host = shown.borrow_mut();
        host.run(ui);
        // The app remembers an answer where it takes it, after its command ran.
        if let Some(DialogResult::Ok(result)) = host.take_keyed::<HostedParamDialog>().map(|(result, _)| result) {
            result.remember(ui.ctx());
        }
    });
    fixture.room(Vec2::new(1200.0, 900.0));
    let ctx = fixture.ctx().clone();

    host.borrow_mut().open(HostedParamDialog::new(fixture.ctx(), "filter", DialogFields::new(), wide_filter));
    fixture.idle(4);
    let values =
        [("radius", json!(80.0)), ("method", json!("twist")), ("edge", json!("repeat")), ("pattern", json!("stripes")), ("smooth", json!(true))];
    for (field, value) in values {
        host.borrow_mut().set_json_field(&ctx, dialog_id("filter"), field, value).expect("the first version takes each value");
    }
    assert!(host.borrow_mut().confirm::<HostedParamDialog>(&ctx), "OK answers");
    fixture.idle(2);

    host.borrow_mut().open(HostedParamDialog::new(fixture.ctx(), "filter", DialogFields::new(), narrow_filter));
    fixture.idle(4);
    let fields = host.borrow().get::<HostedParamDialog>().map(|dialog| dialog.fields().clone()).expect("the next version is open");
    assert_eq!(fields.bool("smooth"), Some(true), "a value its row still takes opens as remembered");
    assert_eq!(fields.number("radius"), Some(10.0), "a value past the shrunk range opens as the default");
    assert_eq!(fields.text("method"), Some("spin"), "an option no longer offered opens as the default");
    assert_eq!(fields.text("edge"), Some("wrap"), "a disabled option opens as the default");
    assert_eq!(fields.text("pattern"), Some("dots"), "a pattern no longer offered opens as the default");
}

fn radius_rows(whole: bool) -> Vec<Param> {
    let range = |key: &str, label: &'static str, low: f64, high: f64| Param::new(key, label, ParamKind::range(low, high, 1.0, SliderScale::Linear));
    let rows = [
        range("radius", "Radius", 1.0, 2000.0),
        range("amount", "Amount", 0.0, 100.0),
        range("detail", "Detail", 1.0, 500.0),
        range("edge", "Edge", 0.5, 10.5),
    ];
    if !whole {
        return rows.into();
    }
    let [radius, amount, detail, edge] = rows;
    vec![
        radius.decimals(0).unit(UnitKind::Pixels),
        amount.decimals(2),
        detail.decimals(0).truncated_range_display(0),
        edge.decimals(0).arrow_step(1.0),
    ]
}

fn radius_dialog(fields: &mut DialogFields, whole: bool) -> ParamDialog<'_> {
    ParamDialog::new("radius", "Radius", radius_rows(whole)).values(Bind::bound(fields)).remember(SaveKey::new("trial.radius"))
}

// A number remembered before its row took fewer decimals opens as the row shows it, so OK sends what the user saw.
// A truncated readout and an exact arrow-step endpoint keep their remembered values.
#[trial]
fn a_remembered_number_opens_at_its_rows_decimals() {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let sent = Rc::new(RefCell::new(None::<DialogFields>));
    let (shown, answered) = (Rc::clone(&host), Rc::clone(&sent));
    let mut fixture = Fixture::new(move |ui| {
        let mut host = shown.borrow_mut();
        host.run(ui);
        if let Some(DialogResult::Ok(result)) = host.take_keyed::<HostedParamDialog>().map(|(result, _)| result) {
            result.remember(ui.ctx());
            *answered.borrow_mut() = Some(result.fields.clone());
        }
    });
    fixture.room(Vec2::new(1200.0, 900.0));
    let ctx = fixture.ctx().clone();
    for radius in [6.687, 6.5] {
        host.borrow_mut().open(HostedParamDialog::new(&ctx, "radius", DialogFields::new(), |fields| radius_dialog(fields, false)));
        fixture.idle(4);
        let older = [("radius", json!(radius)), ("amount", json!(12.3456)), ("detail", json!(7.68)), ("edge", json!(10.5))];
        for (field, value) in older {
            host.borrow_mut().set_json_field(&ctx, dialog_id("radius"), field, value).expect("the older rows take fractions");
        }
        assert!(host.borrow_mut().confirm::<HostedParamDialog>(&ctx), "OK answers");
        fixture.idle(2);

        host.borrow_mut().open(HostedParamDialog::new(&ctx, "radius", DialogFields::new(), |fields| radius_dialog(fields, true)));
        fixture.idle(4);
        let shown_radius = spin_text(&fixture, "Radius");
        let shown_radius = shown_radius.trim_end_matches(" px");
        assert!(host.borrow_mut().confirm::<HostedParamDialog>(&ctx), "OK answers");
        fixture.idle(2);
        let sent = sent.borrow().clone().expect("OK sent the fields");
        assert_eq!(sent.number("radius").map(|radius| radius.to_string()).as_deref(), Some(shown_radius), "{radius}: OK sends the shown radius");
        assert_eq!(sent.number("amount"), Some(12.35), "{radius}: two decimals open rounded to two");
        assert_eq!(sent.number("detail"), Some(7.68), "{radius}: a truncated readout keeps the remembered value");
        assert_eq!(sent.number("edge"), Some(10.5), "{radius}: an arrow-step endpoint stays exact");
    }
}

// Automation writes a number as an edit of the row stores it, and a value the row refuses is still refused.
#[trial]
fn automation_stores_a_number_at_its_rows_decimals() {
    let params = radius_rows(true);
    let mut fields = DialogFields::new();
    for (field, value, stored) in [("radius", 6.687, 7.0), ("amount", 12.3456, 12.35), ("detail", 7.68, 7.68), ("edge", 10.5, 10.5)] {
        set_param_field(&params, &mut fields, field, json!(value)).expect("the row takes the number");
        assert_eq!(fields.number(field), Some(stored), "{field}");
    }
    assert!(set_param_field(&params, &mut fields, "radius", json!(2000.4)).is_err(), "a number past the range is refused, not rounded in");
    assert_eq!(fields.number("radius"), Some(7.0), "a refused write leaves the value");

    // Setting the number a row already holds is no change, so the rows it resets keep their values.
    let params: Vec<Param> = radius_rows(true).into_iter().map(|row| if row.key == "radius" { row.resets(["amount"]) } else { row }).collect();
    let mut fields = DialogFields::from_pairs([("radius", 7.0), ("amount", 42.0)]);
    set_param_field(&params, &mut fields, "radius", json!(7.0)).expect("the row takes its own number");
    assert_eq!(fields.get("radius"), Some(&FieldValue::Number(7.0)), "a whole number keeps its stored form");
    assert_eq!(fields.number("amount"), Some(42.0), "an unchanged radius resets nothing");

    // A whole row's edit stores an int; the same number read back and written is no change either.
    fields.set("radius", FieldValue::Int(7));
    set_param_field(&params, &mut fields, "radius", json!(7)).expect("the row takes its own number");
    assert_eq!(fields.number("amount"), Some(42.0), "a radius written back as it reads resets nothing");

    // A number that already fits the decimals is kept, never rescaled into a float error.
    let params = [Param::new("span", "Span", ParamKind::range(0.0, 200_000_000.0, 1.0, SliderScale::Linear)).decimals(12)];
    for value in [100_000_002.0, 100_000_001.5] {
        set_param_field(&params, &mut fields, "span", json!(value)).expect("the row takes the number");
        assert_eq!(fields.number("span"), Some(value), "{value}");
    }
}

// Proposes a name when the destination changes, as a dialog that remembers what it last proposed for does.
fn destination_dialog<'a>(fields: &'a mut DialogFields, proposed_for: &Cell<&'static str>) -> ParamDialog<'a> {
    let destination = if fields.text("destination") == Some("new") { "new" } else { "same" };
    if proposed_for.replace(destination) != destination {
        fields.set("name", FieldValue::Text(format!("copy for {destination}")));
    }
    let destinations = vec![("same".into(), "Same".into()), ("new".into(), "New".into())];
    let rows = vec![
        Param::new("destination", "Destination", ParamKind::choice(destinations, Some("same".into()))),
        Param::new("name", "Name", ParamKind::text("")),
        Param::new("title", "Title", ParamKind::text("")),
    ];
    ParamDialog::new("destination", "Destination", rows).values(Bind::bound(fields))
}

// Automation keeps what the dialog's build writes while it sets the next field, as a pass keeps it, also before the
// dialog's first pass.
#[trial]
fn automation_keeps_what_the_build_writes_between_fields() {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let shown = Rc::clone(&host);
    let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
    let ctx = fixture.ctx().clone();
    let proposed_for = Cell::new("same");
    let dialog = HostedParamDialog::new(&ctx, "destination", DialogFields::new(), move |fields| destination_dialog(fields, &proposed_for));
    let id = host.borrow_mut().open(dialog);
    host.borrow_mut().set_json_field(&ctx, id, "destination", json!("new")).expect("the choice takes New");
    host.borrow_mut().set_json_field(&ctx, id, "title", json!("Card")).expect("the text row takes a title");
    fixture.settle();
    let host = host.borrow();
    let fields = host.get_by_id::<HostedParamDialog>(id).expect("open").fields();
    assert_eq!(fields.text("name"), Some("copy for new"));
    assert_eq!(fields.text("title"), Some("Card"));
}

// Reading the fields, the current preset with them, leaves what the next pass's build writes to that pass.
#[trial]
fn reading_the_current_preset_leaves_the_build_to_the_pass() {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let shown = Rc::clone(&host);
    let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
    let ctx = fixture.ctx().clone();
    let proposed_for = Cell::new("same");
    let dialog = HostedParamDialog::new(&ctx, "destination", DialogFields::new(), move |fields| destination_dialog(fields, &proposed_for));
    let id = host.borrow_mut().open(dialog);
    let rows = vec![PresetRow::item("titled".to_owned(), "Titled", 0)];
    on_dialog(&host, |dialog| dialog.set_presets(rows, vec![("titled".to_owned(), DialogFields::from_pairs([("title", "Card")]))], Vec::new()));
    host.borrow_mut().set_json_field(&ctx, id, "destination", json!("new")).expect("the choice takes New");
    let read = host.borrow().open_dialogs().into_iter().find(|dialog| dialog.id == id).and_then(|dialog| dialog.fields);
    assert_eq!(read.map(|fields| fields["preset"].clone()), Some(json!(null)));
    fixture.settle();
    assert_eq!(on_dialog(&host, |dialog| dialog.fields().text("name").map(str::to_owned)).flatten().as_deref(), Some("copy for new"));
}

// With Cancel focused, Enter cancels: the footer's Enter goes to the focused button, not to OK.
#[trial]
fn enter_on_a_focused_cancel_cancels_the_form() {
    let seen = Rc::new(Cell::new(None::<(CloseReason, bool)>));
    let out = seen.clone();
    let mut fixture = Fixture::new(move |ui| {
        let shown = ParamDialog::new("blur", "Blur", Param::parse_list(SPEC)).show(ui);
        if let Some(closed) = shown.closed {
            out.set(Some((closed, shown.result.is_some())));
        }
    });
    fixture.settle();
    let cancel = fixture.by_label("Cancel").expect("the Cancel button");
    let on_cancel = |fixture: &Fixture| craft_ui::testing::access::focused_key(fixture.tree()) == cancel.node;
    for _ in 0..16 {
        if on_cancel(&fixture) {
            break;
        }
        fixture.key(Key::Tab, Modifiers::NONE);
    }
    assert!(on_cancel(&fixture), "Tab reaches Cancel");
    fixture.key(Key::Enter, Modifiers::NONE).settle();
    let closed = seen.get();
    assert!(matches!(closed, Some((reason, false)) if !matches!(reason, CloseReason::Activated | CloseReason::Enter)), "Enter cancels: {closed:?}");
}

#[trial]
fn enter_closes_an_opted_in_slider_before_it_accepts_the_form() {
    use craft_ui::testing::focus::key_release;
    use craft_ui::testing::input::key_press;
    use craft_ui::value_drag::SliderScale;

    let values = Rc::new(RefCell::new(DialogFields::new()));
    let accepted = Rc::new(Cell::new(None));
    let (shown, result) = (Rc::clone(&values), Rc::clone(&accepted));
    let mut fixture = Fixture::new(move |ui| {
        if result.get().is_some() {
            return;
        }
        let opacity = Param::new("opacity", "Opacity", ParamKind::range(0.0, 100.0, 50.0, SliderScale::Linear))
            .decimals(0)
            .step(1.0)
            .popup_slider()
            .popup_slider_close_on_enter();
        let dialog = ParamDialog::new("layer", "New Layer", vec![opacity]).values(Bind::bound(&mut *shown.borrow_mut())).show(ui);
        if let Some(ok) = dialog.result {
            result.set(ok.fields.number("opacity"));
        }
    });
    fixture.settle();
    let arrow = fixture.by_label("Slider").expect("opacity slider arrow");
    fixture.click(&arrow).settle();
    let slider = fixture.by_role(Role::SLIDER).into_iter().next().expect("the open slider");
    fixture.click_at(egui::pos2(slider.rect.left() + slider.rect.width() * 0.38, slider.center().y)).settle();
    let opacity = values.borrow().number("opacity").expect("the edited opacity");
    assert!((10.0..50.0).contains(&opacity), "the slider changed opacity to {opacity}");
    assert!(!fixture.by_role(Role::SLIDER).is_empty(), "the slider stays open after changing the value");

    fixture.frame(vec![key_press(Key::Enter, Modifiers::NONE)]);
    assert!(fixture.next_frame_asked(), "closing the slider schedules the focus-restoration pass");
    fixture.frame(vec![key_release(Key::Enter, Modifiers::NONE)]);
    assert_eq!(accepted.get(), None, "the first Enter only closes the slider");
    assert!(fixture.by_role(Role::SLIDER).is_empty());
    assert_eq!(values.borrow().number("opacity"), Some(opacity));
    let field = fixture.by_role(Role::SPIN_BUTTON).into_iter().next().expect("the opacity field remains");
    assert_eq!(craft_ui::testing::access::focused_key(fixture.tree()), field.node, "focus returns to Opacity");
    let id = fixture.focused_stop().expect("the field's focus stop").0;
    let selected = fixture.tree().text_selection(id).map(|(anchor, focus)| anchor.1.abs_diff(focus.1));
    assert_eq!(selected, Some(2), "both digits are selected");

    fixture.key(Key::Enter, Modifiers::NONE).settle();
    assert_eq!(accepted.get(), Some(opacity), "the second Enter confirms the retained opacity");
}

#[trial]
fn enter_during_an_opted_in_slider_drag_commits_once_before_accepting_the_form() {
    use craft_behavior::{EditEvent, EditPolicy};
    use craft_ui::testing::focus::key_release;
    use craft_ui::testing::input::key_press;
    use craft_ui::testing::pointer::moved;
    use craft_ui::text::NumberField;

    let mut final_proposal = None;
    for same_frame in [false, true] {
        let value = Rc::new(Cell::new(Some(50.0)));
        let proposal = Rc::new(Cell::new(None));
        let commits = Rc::new(RefCell::new(Vec::new()));
        let accepted = Rc::new(Cell::new(None));
        let (bound, live, observed, result) = (value.clone(), proposal.clone(), commits.clone(), accepted.clone());
        let mut fixture = Fixture::new(move |ui| {
            if result.get().is_some() {
                return;
            }
            let mut value = bound.get();
            let out = FormDialog::new("New Layer", Bind::bound(&mut value)).show(ui, |ui, _, value| {
                let out = NumberField::new("Opacity", Bind::bound(value).policy(EditPolicy::OnCommit))
                    .range(0.0..=100.0)
                    .popup_slider(0.0..=100.0)
                    .popup_slider_close_on_enter(true)
                    .show(ui);
                for event in &out.edit.events {
                    match event {
                        EditEvent::Update { value, .. } => live.set(*value),
                        EditEvent::Commit { after, .. } => observed.borrow_mut().push(*after),
                        _ => {}
                    }
                }
                true
            });
            bound.set(value);
            if let Some(ok) = out.accepted {
                result.set(ok);
            }
        });
        fixture.settle();
        let arrow = fixture.by_label("Slider").expect("opacity slider arrow");
        fixture.click(&arrow).settle();
        let slider = fixture.by_role(Role::SLIDER).into_iter().next().expect("the open slider");
        let width = slider.rect.width();
        let end = slider.center() - vec2(width * 0.28, 0.0);
        fixture.drag_hold_at(slider.center(), -vec2(width * 0.14, 0.0));
        let first_proposal = proposal.get().expect("the held drag proposes a value");
        assert!((0.0..50.0).contains(&first_proposal));
        assert_eq!(value.get(), Some(50.0), "a proposal leaves the commit-only binding unchanged");
        assert!(commits.borrow().is_empty());

        if same_frame {
            fixture.frame(vec![moved(end), key_press(Key::Enter, Modifiers::NONE)]);
            fixture.frame(vec![key_release(Key::Enter, Modifiers::NONE)]);
        } else {
            fixture.frame(vec![moved(end)]);
            final_proposal = proposal.get();
            assert!(final_proposal.is_some_and(|value| value < first_proposal), "the last movement changes the proposal");
            assert!(commits.borrow().is_empty());
            fixture.key(Key::Enter, Modifiers::NONE);
        }
        assert_eq!(commits.borrow().as_slice(), &[final_proposal], "the first Enter commits the final proposal once, same_frame={same_frame}");
        assert_eq!(value.get(), final_proposal);
        fixture.settle();
        assert_eq!(accepted.get(), None, "the first Enter only closes the slider");
        assert!(fixture.by_role(Role::SLIDER).is_empty());

        fixture.release_at(end).settle();
        assert_eq!(commits.borrow().as_slice(), &[final_proposal], "release after Enter must not commit again");
        fixture.key(Key::Enter, Modifiers::NONE).settle();
        assert_eq!(accepted.get(), final_proposal, "the second Enter accepts the retained opacity");
        assert_eq!(commits.borrow().as_slice(), &[final_proposal]);
    }
}

// One Escape in a number field holding typed text cancels the dialog, as in Word and the old apps: the draft does
// not take the Escape first, and the dialog answers no OK, so the typing goes with it. A field with nothing typed
// leaves the Escape to the dialog too, also where Escape otherwise takes a field's focus (`escape_leaves_fields`).
#[trial]
fn one_escape_over_a_typed_draft_cancels_the_dialog() {
    for leaves in [false, true] {
        for typed in [true, false] {
            let seen = Rc::new(Cell::new(None::<(CloseReason, bool)>));
            let out = seen.clone();
            let mut fixture = Fixture::new(move |ui| {
                let dialog = ParamDialog::new("blur", "Blur", Param::parse_list(SPEC)).show(ui);
                if let Some(closed) = dialog.closed {
                    out.set(Some((closed, dialog.result.is_some())));
                }
            });
            let mut root = craft_ui::runtime::env::RootEnv::new();
            root.escape_leaves_fields = leaves;
            fixture.root(root).settle();
            let field = fixture.by_role(Role::SPIN_BUTTON).into_iter().next().expect("the radius row has a number field");
            fixture.click(&field).settle();
            if typed {
                fixture.key(Key::A, Modifiers::COMMAND);
                fixture.type_text("55").settle();
                let draft =
                    fixture.by_role(Role::SPIN_BUTTON).into_iter().next().and_then(|field| fixture.tree().value_of(field.node).map(str::to_owned));
                assert_eq!(draft.as_deref(), Some("55"), "the field shows the typing as a draft");
            }
            fixture.key(Key::Escape, Modifiers::NONE).settle();
            assert!(
                matches!(seen.get(), Some((CloseReason::Escape, false))),
                "leaves {leaves}, typed {typed}: one Escape cancels the dialog: {:?}",
                seen.get()
            );
        }
    }
}

// Alt turns Cancel into Reset, which restores the opening values with the `reset_to` ones over them: a key `reset_to`
// lacks returns to its opening value, and a key without a row added since the open goes.
#[trial]
fn alt_reset_restores_the_opening_values_with_the_reset_to_values_over_them() {
    let values = Rc::new(RefCell::new(DialogFields::new()));
    let shown = values.clone();
    let mut fixture = Fixture::new(move |ui| {
        ParamDialog::new("blur", "Blur", Param::parse_list(SPEC))
            .values(Bind::bound(&mut *shown.borrow_mut()))
            .reset_to(DialogFields::from_pairs([("radius", 50.0)]))
            .show(ui);
    });
    fixture.settle();
    let opening = values.borrow().bool("smooth");
    let smooth = fixture.by_label("Smooth").expect("the smooth row has a check box");
    fixture.click(&smooth).settle();
    assert_ne!(values.borrow().bool("smooth"), opening);
    values.borrow_mut().set("points", FieldValue::Int(3));
    fixture.settle();

    fixture.hold(Modifiers::ALT).idle(2);
    let reset = fixture.by_label("Reset").expect("Alt turns Cancel into Reset");
    fixture.click(&reset).idle(2);
    fixture.hold(Modifiers::NONE).settle();
    assert_eq!(values.borrow().number("radius"), Some(50.0), "Reset sets the reset_to value");
    assert_eq!(values.borrow().bool("smooth"), opening, "a key reset_to lacks returns to its opening value");
    assert!(!values.borrow().contains("points"), "a key without a row set since the open goes");
    assert!(fixture.by_label("Blur").is_some(), "Reset keeps the dialog open");
}

/// Alt's Reset is enabled while the values differ from the ones it sets, which need not be the opening values: when the
/// dialog opens off them, after an edit back to the opening values, and no more once Reset ran or an edit set them.
#[trial]
fn alts_reset_is_enabled_while_it_would_change_the_values() {
    let values = Rc::new(RefCell::new(DialogFields::new()));
    let shown = values.clone();
    let mut fixture = Fixture::new(move |ui| {
        ParamDialog::new("blur", "Blur", Param::parse_list(SPEC))
            .values(Bind::bound(&mut *shown.borrow_mut()))
            .reset_to(DialogFields::from_pairs([("radius", 50.0)]))
            .show(ui);
    });
    fixture.settle().hold(Modifiers::ALT).idle(2);
    let enabled = |fixture: &Fixture| {
        let reset = fixture.by_label("Reset").expect("Alt turns Cancel into Reset");
        !fixture.tree().is_disabled_key(reset.node)
    };
    assert_eq!((values.borrow().number("radius"), enabled(&fixture)), (Some(10.0), true), "opened off the reset value");
    for (radius, expected) in [(50.0, false), (20.0, true), (10.0, true)] {
        values.borrow_mut().set("radius", radius);
        fixture.idle(2);
        assert_eq!(enabled(&fixture), expected, "{radius}");
    }
    let reset = fixture.by_label("Reset").expect("Alt turns Cancel into Reset");
    fixture.click(&reset).idle(2);
    assert_eq!((values.borrow().number("radius"), enabled(&fixture)), (Some(50.0), false), "once Reset ran");
}

/// Editable parameter dialogs can opt into Reset and apply its reported values. Read-only and Close-only dialogs
/// keep their closing buttons when Reset is requested.
#[trial]
fn the_reset_button_respects_footer_mode_and_reports_restored_values() {
    let values = Rc::new(RefCell::new(DialogFields::from_pairs([("radius", 9.0)])));
    let actions = Rc::new(RefCell::new(Vec::new()));
    let (button, restored) = (Rc::new(Cell::new(false)), Rc::new(Cell::new(None)));
    let (shown, reported, asked, emitted) = (values.clone(), actions.clone(), button.clone(), restored.clone());
    let mut fixture = Fixture::new(move |ui| {
        let given = shown.borrow().clone();
        let out = ParamDialog::new("blur", "Blur", Param::parse_list(SPEC))
            .values(Bind::given(given))
            .reset_to(DialogFields::from_pairs([("radius", 50.0)]))
            .extra_buttons(vec![("copy".to_owned(), FooterButton::new("Copy", DialogRole::Other))])
            .reset_button(asked.get())
            .show(ui);
        if let Some(values) = out.values {
            emitted.set(values.number("radius"));
            *shown.borrow_mut() = values;
        }
        reported.borrow_mut().extend(out.action);
    });
    fixture.settle();
    assert!(fixture.by_label("Reset").is_none(), "no Reset button unless the dialog asks for it");
    button.set(true);
    fixture.idle(2);
    assert_eq!(values.borrow().number("radius"), Some(9.0));

    let reset = fixture.by_label("Reset").expect("the Reset button");
    fixture.click(&reset).settle();
    assert_eq!(values.borrow().number("radius"), Some(50.0), "Reset sets the reset_to value");
    restored.set(None);
    let reset = fixture.by_label("Reset").expect("Reset keeps the dialog open");
    fixture.click(&reset).settle();
    assert_eq!(restored.get(), Some(50.0), "Reset reports the restored value even when the binding already has it");
    assert!(actions.borrow().is_empty(), "Reset reports no host action");
    let copy = fixture.by_label("Copy").expect("Reset keeps the dialog open");
    fixture.click(&copy).settle();
    assert_eq!(*actions.borrow(), ["copy"], "the extra button keeps its id");

    for (closing_label, expected) in [("OK", CloseReason::Activated), ("Close", CloseReason::Requested)] {
        let closed = Rc::new(Cell::new(None));
        let seen = closed.clone();
        let mut fixture = Fixture::new(move |ui| {
            let reason = if closing_label == "OK" {
                ParamDialog::new("read-only", "Read-only blur", Param::parse_list(SPEC)).read_only(true).reset_button(true).show(ui).closed
            } else {
                FormDialog::<bool>::own("Close only").buttons(FormButtons::Close).reset_button(true).show(ui, |_, _, _| true).closed
            };
            if reason.is_some() {
                seen.set(reason);
            }
        });
        fixture.settle();
        assert!(fixture.by_label("Reset").is_none(), "the {closing_label}-only footer suppresses Reset");
        let close = fixture.by_label(closing_label).expect("the closing button");
        fixture.click(&close).settle();
        assert_eq!(closed.get(), Some(expected));
    }
}

/// The explicit Reset works while Alt is held. The Alt replacement is enabled when the body reports an edit.
#[trial]
fn the_explicit_reset_works_with_and_without_the_alt_replacement() {
    for alt_resets in [false, true] {
        let (draft, restores) = (Rc::new(Cell::new(false)), Rc::new(Cell::new(0)));
        let (edited, cleared, counted) = (draft.clone(), draft.clone(), restores.clone());
        let mut fixture = Fixture::new(move |ui| {
            FormDialog::<bool>::own("Body draft")
                .automation_key("body_draft")
                .alt_resets(alt_resets)
                .reset_button(true)
                .kept_edited(|_| edited.get())
                .on_reset(|_| {
                    cleared.set(false);
                    counted.set(counted.get() + 1);
                })
                .show(ui, |_, _, _| true);
        });
        fixture.settle().hold(Modifiers::ALT).idle(2);
        let resets = |fixture: &Fixture| {
            fixture.by_role(Role::BUTTON).into_iter().filter(|target| fixture.tree().name_of(target.node) == Some("Reset")).collect::<Vec<_>>()
        };
        let buttons = resets(&fixture);
        assert_eq!(buttons.len(), if alt_resets { 2 } else { 1 });
        let explicit =
            buttons.iter().find(|target| fixture.tree().key_of(target.node) == Some("body_draft.reset_button")).expect("the explicit Reset");
        assert!(!fixture.tree().is_disabled_key(explicit.node));
        if alt_resets {
            let alt = buttons.iter().find(|target| target.node != explicit.node).expect("the Alt replacement");
            assert!(fixture.tree().is_disabled_key(alt.node));
            fixture.click(alt).settle();
            assert_eq!(restores.get(), 0, "the disabled Alt replacement does not restore");
        } else {
            assert!(fixture.by_label("Cancel").is_some());
        }
        fixture.click(explicit).settle();
        assert_eq!(restores.get(), 1, "the explicit Reset restores with Alt held and no edits");

        draft.set(true);
        fixture.idle(2);
        let reset =
            resets(&fixture).into_iter().find(|target| (target.node == explicit.node) != alt_resets).expect("the available Reset for a body edit");
        assert!(!fixture.tree().is_disabled_key(reset.node));
        fixture.click(&reset).settle();
        assert_eq!(restores.get(), 2);
        assert!(!draft.get(), "Reset clears the body draft with the bound value unchanged");
        assert!(fixture.by_label("Body draft").is_some(), "Reset keeps the form open");
    }
}

/// Display order follows the row's start places and platform tie order or the column's last-button rule.
/// The extra and Reset keep their pick classifications in each layout.
#[trial]
fn the_reset_button_follows_footer_placement_and_keeps_its_pick() {
    for (place, ok_place, os) in [
        (ButtonPlace::Foot, 0, Os::Linux),
        (ButtonPlace::Foot, u8::MAX, Os::Linux),
        (ButtonPlace::Foot, u8::MAX, Os::Mac),
        (ButtonPlace::Foot, u8::MAX, Os::Windows),
        (ButtonPlace::Side, 0, Os::Linux),
    ] {
        let picked = Rc::new(RefCell::new(Vec::new()));
        let seen = picked.clone();
        let mut fixture = Fixture::new(move |ui| {
            let extra = FooterButton::new("Copy", DialogRole::Other).start_place(2).last();
            let footer = ResetFooter::new(ui, None, false).extra([extra.clone()]).reset_button(true);
            let out =
                FormDialog::<bool>::own("Placement").button_place(place).button_places(ok_place, 1).extra_buttons([extra]).reset_button(true).show(
                    ui,
                    |ui, _, _| {
                        ui.label("A body wide enough to show all four footer buttons in one row.");
                        true
                    },
                );
            seen.borrow_mut().extend(footer.pick(out.picked));
        });
        fixture.room(vec2(900.0, 600.0)).os(os).root_value(DialogFooterLook::End).settle();
        let button = |label| fixture.by_label(label).unwrap_or_else(|| panic!("the {label} button"));
        let (ok, cancel, copy, reset) = (button("OK"), button("Cancel"), button("Copy"), button("Reset"));
        if place == ButtonPlace::Side {
            assert!(reset.rect.bottom() <= copy.rect.top(), "Copy is last in the side column");
        } else {
            assert!(cancel.rect.right() <= copy.rect.left() && copy.rect.right() <= reset.rect.left());
            if ok_place == 0 {
                assert!(ok.rect.right() <= cancel.rect.left());
            } else if os == Os::Windows {
                assert!(copy.rect.right() <= ok.rect.left() && ok.rect.right() <= reset.rect.left());
            } else {
                assert!(reset.rect.right() <= ok.rect.left(), "{os:?} puts OK after Reset at the same start place");
            }
        }
        fixture.click(&copy).settle().click(&reset).settle();
        assert_eq!(*picked.borrow(), [ResetPick::Extra(0), ResetPick::Reset]);
    }
}

/// An unchanged form that shows Close keeps the Reset it was asked for beside it, and both keep their pick indexes. A
/// reset to another value than the opening one is an edit, so OK and Cancel come back.
#[trial]
fn the_reset_button_stays_beside_close_in_an_unchanged_form() {
    for resets in [false, true] {
        let (value, picks, closed) = (Rc::new(Cell::new(true)), Rc::new(RefCell::new(Vec::new())), Rc::new(Cell::new(None)));
        let (held, seen, ended) = (value.clone(), picks.clone(), closed.clone());
        let mut fixture = Fixture::new(move |ui| {
            let mut on = held.get();
            let out = FormDialog::new("Properties", Bind::bound(&mut on))
                .automation_key("properties")
                .extra_buttons([FooterButton::new("Copy", DialogRole::Other)])
                .reset_button(true)
                .close_unchanged(true)
                .reset_with(|_, _, _| false)
                .show(ui, |_, _, _| true);
            held.set(on);
            seen.borrow_mut().extend(out.picked);
            if out.closed.is_some() {
                ended.set(out.closed);
            }
        });
        fixture.settle();
        let labels = |fixture: &Fixture| ["OK", "Cancel", "Copy", "Reset"].map(|label| fixture.by_label(label).is_some());
        assert_eq!(labels(&fixture), [false, false, false, true], "unchanged: only Reset stays beside Close");
        let close = fixture
            .by_role(Role::BUTTON)
            .into_iter()
            .find(|target| fixture.tree().key_of(target.node) == Some("properties.cancel"))
            .expect("the footer's Close");
        assert_eq!(fixture.tree().name_of(close.node), Some("Close"));
        if resets {
            let reset = fixture.by_label("Reset").expect("Reset beside Close");
            fixture.click(&reset).settle();
            assert!(!value.get(), "Reset sets its own value over the unchanged one");
            assert_eq!(labels(&fixture), [true; 4], "the reset value differs from the opening one");
            let reset = fixture.by_label("Reset").expect("Reset beside OK and Cancel");
            fixture.click(&reset).settle();
            assert_eq!(*picks.borrow(), [3, 3], "Reset has one pick index in both footers");
            assert_eq!(closed.get(), None);
        } else {
            fixture.click(&close).settle();
            assert_eq!(*picks.borrow(), [1], "Close answers as Cancel");
            assert_eq!(closed.get(), Some(CloseReason::Requested));
            assert!(value.get());
        }
    }
}

/// Both Reset buttons report the value the binding's check accepts, for a binding the form writes and for a given one: a
/// replaced value is reported as the check leaves it, and a refused one is not reported.
#[trial]
fn a_reset_reports_the_value_the_check_accepts() {
    use craft_ui::contract::Validity;
    use craft_ui::runtime::env::Message;

    for (alt, given) in [(false, false), (false, true), (true, false), (true, true)] {
        for (target, expected, left) in [(50, &[40][..], 40), (7, &[][..], 1), (20, &[20][..], 20)] {
            let (value, reports) = (Rc::new(Cell::new(1_i32)), Rc::new(RefCell::new(Vec::new())));
            let (held, seen) = (value.clone(), reports.clone());
            let mut fixture = Fixture::new(move |ui| {
                let mut number = held.get();
                let bind = if given { Bind::given(number) } else { Bind::bound(&mut number) };
                let bind = bind.check(|value| match *value {
                    7 => Validity::Refuse(Message::new("Not seven")),
                    over if over > 40 => Validity::Fix(40),
                    _ => Validity::Ok,
                });
                let out =
                    FormDialog::new("Checked", bind).reset_button(!alt).kept_edited(|_| true).reset_with(|_, _, _| target).show(ui, |_, _, _| true);
                if let Some(reported) = out.value.filter(|_| given) {
                    number = reported;
                }
                held.set(number);
                seen.borrow_mut().extend(out.value);
            });
            fixture.settle();
            if alt {
                fixture.hold(Modifiers::ALT).idle(2);
            }
            reports.borrow_mut().clear();
            let reset = fixture.by_label("Reset").expect("the Reset button");
            fixture.click(&reset).settle();
            assert_eq!(reports.borrow().as_slice(), expected, "alt {alt}, given {given}: the report of a reset to {target}");
            assert_eq!(value.get(), left, "alt {alt}, given {given}: the value after a reset to {target}");
        }
    }
}

/// Alt's Reset requires an accepted target and a change to the bound value or the body's own state.
#[trial]
fn alts_reset_is_disabled_while_the_check_keeps_the_value() {
    use craft_ui::contract::Validity;
    use craft_ui::runtime::env::Message;

    for (value, target, kept, enabled) in [
        (1_i32, 20, false, true),
        (20, 20, false, false),
        (1, 50, false, true),
        (40, 50, false, false),
        (1, 7, false, false),
        (20, 20, true, true),
        (40, 50, true, true),
        (1, 7, true, false),
    ] {
        let mut fixture = Fixture::new(move |ui| {
            let mut number = value;
            let bind = Bind::bound(&mut number).check(|value| match *value {
                7 => Validity::Refuse(Message::new("Not seven")),
                over if over > 40 => Validity::Fix(40),
                _ => Validity::Ok,
            });
            FormDialog::new("Checked", bind).kept_edited(|_| kept).reset_with(|_, _, _| target).show(ui, |_, _, _| true);
        });
        fixture.settle().hold(Modifiers::ALT).idle(2);
        let reset = fixture.by_label("Reset").expect("Alt turns Cancel into Reset");
        assert_eq!(!fixture.tree().is_disabled_key(reset.node), enabled, "{value} with a Reset to {target}, kept edits: {kept}");
    }
}

/// The explicit Reset runs the body's hook once for each accepted or replaced target.
#[trial]
fn explicit_reset_runs_the_hook_only_for_an_accepted_target() {
    use craft_ui::contract::Validity;
    use craft_ui::runtime::env::Message;

    for (target, expected) in [(20_i32, 1), (50, 1), (7, 0)] {
        let calls = Rc::new(Cell::new(0));
        let counted = Rc::clone(&calls);
        let mut fixture = Fixture::new(move |ui| {
            let mut number = 1;
            let bind = Bind::bound(&mut number).check(|value| match *value {
                7 => Validity::Refuse(Message::new("Not seven")),
                over if over > 40 => Validity::Fix(40),
                _ => Validity::Ok,
            });
            FormDialog::new("Checked", bind)
                .reset_button(true)
                .reset_with(|_, _, _| target)
                .on_reset(|_| counted.set(counted.get() + 1))
                .show(ui, |_, _, _| true);
        });
        fixture.settle();
        let reset = fixture.by_label("Reset").expect("the explicit Reset button");
        assert!(!fixture.tree().is_disabled_key(reset.node));
        assert_eq!(calls.get(), 0, "the hook waits for a press");
        fixture.click(&reset).settle();
        assert_eq!(calls.get(), expected, "the hook count for a Reset to {target}");
    }
}

/// A blur dialog that previews, over `canvas`, whose pane centres on clicks when `centres`.
fn locating(canvas: egui::Id, centres: bool) -> impl for<'b> Fn(&'b mut DialogFields) -> ParamDialog<'b> + Send + 'static {
    move |fields| blur(fields).previews(true).canvas(canvas).click_centres(centres)
}

// The image under a dialog whose preview pane centres on clicks is the pane's locator: a primary press on the canvas
// passes the modal layer while the pane shows. Before the pane has a picture, or with a pane that does not centre on
// clicks, the press stays blocked.
#[trial]
fn a_preview_that_centres_on_clicks_passes_a_press_on_the_canvas_under_it() {
    let (host, canvas, presses) = (Rc::new(RefCell::new(DialogHost::new())), Rc::new(Cell::new(None)), Rc::new(Cell::new(0)));
    let (shown, seen, counted) = (Rc::clone(&host), Rc::clone(&canvas), Rc::clone(&presses));
    let mut fixture = Fixture::new(move |ui| {
        let surface = Button::new("Canvas").show(ui);
        seen.set(Some((surface.response().id, surface.response().rect.center())));
        if clicked(&surface) {
            counted.set(counted.get() + 1);
        }
        shown.borrow_mut().run(ui);
    });
    fixture.room(Vec2::new(1200.0, 900.0));
    fixture.settle();
    let (id, at) = canvas.get().expect("the canvas showed");
    let picture = SizedTexture::new(TextureId::default(), vec2(64.0, 48.0));
    // The modal layer takes the canvas out of the access tree: the press goes to the canvas's point.
    let press = |fixture: &mut Fixture| {
        fixture.click_at(at).settle();
    };

    host.borrow_mut().open(HostedParamDialog::new(fixture.ctx(), "blur", DialogFields::new(), locating(id, true)));
    fixture.idle(4);
    press(&mut fixture);
    assert_eq!(presses.get(), 0, "no pane yet: the modal layer blocks the press");
    on_dialog(&host, |dialog| dialog.set_preview(Some(PreviewState::Ready(picture))));
    fixture.idle(4);
    press(&mut fixture);
    assert_eq!(presses.get(), 1, "with the pane shown the press reaches the canvas");

    host.borrow_mut().open(HostedParamDialog::new(fixture.ctx(), "blur", DialogFields::new(), locating(id, false)));
    on_dialog(&host, |dialog| dialog.set_preview(Some(PreviewState::Ready(picture))));
    fixture.idle(4);
    press(&mut fixture);
    assert_eq!(presses.get(), 1, "a pane that does not centre on clicks leaves the press blocked");
}

/// A dialog with one colour row.
fn tint(fields: &mut DialogFields) -> ParamDialog<'_> {
    ParamDialog::new("tint", "Tint", vec![Param::new("tint", "Tint", ParamKind::color(None))]).values(Bind::bound(fields))
}

/// Whether any rectangle of `shapes` is filled with `color`.
fn paints(shapes: &[egui::Shape], color: egui::Color32) -> bool {
    paint_count(shapes, color) > 0
}

fn paint_count(shapes: &[egui::Shape], color: egui::Color32) -> usize {
    shapes
        .iter()
        .map(|shape| match shape {
            egui::Shape::Rect(rect) => usize::from(rect.fill == color),
            egui::Shape::Vec(inner) => paint_count(inner, color),
            _ => 0,
        })
        .sum()
}

// A colour the host previews (a child picker's live colour) shows in its row and leaves the dialog's values alone;
// ending the preview shows the stored colour again.
#[trial]
fn a_previewed_colour_shows_in_its_row_and_leaves_the_fields() {
    let (host, twice) = (Rc::new(RefCell::new(DialogHost::new())), Rc::new(Cell::new(false)));
    let mut fixture = host_fixture(&host, &twice);
    let (red, blue) = (craft_theme::Srgba::new(1.0, 0.0, 0.0, 1.0), craft_theme::Srgba::new(0.0, 0.0, 1.0, 1.0));
    host.borrow_mut().open(HostedParamDialog::new(
        fixture.ctx(),
        "tint",
        DialogFields::from_pairs([("tint", FieldValue::Color([0.0, 0.0, 1.0]))]),
        tint,
    ));
    fixture.idle(10);
    let before = on_dialog(&host, |dialog| dialog.fields().clone()).expect("the dialog is open");
    assert!(paints(&fixture.frame_shapes(), blue.into()), "the swatch shows the stored colour");

    on_dialog(&host, |dialog| dialog.preview_color("tint", Some(red)));
    fixture.idle(4);
    assert!(paints(&fixture.frame_shapes(), red.into()), "the swatch shows the previewed colour");
    assert_eq!(on_dialog(&host, |dialog| dialog.fields().clone()), Some(before), "the preview leaves the fields");

    on_dialog(&host, |dialog| dialog.preview_color("tint", None));
    fixture.idle(4);
    assert!(paints(&fixture.frame_shapes(), blue.into()), "ending the preview shows the stored colour again");
}

// The host's drawn color stands in for a color row's stored and previewed colors, each mapped from the color it
// stands for, and leaves the dialog's values alone; taking it away draws the stored color again.
#[trial]
fn a_color_row_draws_the_hosts_drawn_color() {
    let (host, twice) = (Rc::new(RefCell::new(DialogHost::new())), Rc::new(Cell::new(false)));
    let mut fixture = host_fixture(&host, &twice);
    let (red, blue) = (craft_theme::Srgba::new(1.0, 0.0, 0.0, 1.0), craft_theme::Srgba::new(0.0, 0.0, 1.0, 1.0));
    let (cyan, yellow) = (craft_theme::Srgba::new(0.0, 1.0, 1.0, 1.0), craft_theme::Srgba::new(1.0, 1.0, 0.0, 1.0));
    host.borrow_mut().open(HostedParamDialog::new(
        fixture.ctx(),
        "tint",
        DialogFields::from_pairs([("tint", FieldValue::Color([0.0, 0.0, 1.0]))]),
        tint,
    ));
    fixture.idle(10);
    let before = on_dialog(&host, |dialog| dialog.fields().clone()).expect("the dialog is open");

    host.borrow_mut().drawn_colors(dialog_id("tint"), Some(inverted()));
    fixture.idle(4);
    let shapes = fixture.frame_shapes();
    assert!(paints(&shapes, yellow.into()), "the swatch draws the host's color for the stored blue");
    assert!(!paints(&shapes, blue.into()), "the stored blue is not drawn");
    assert_eq!(on_dialog(&host, |dialog| dialog.fields().clone()), Some(before.clone()), "the drawn color leaves the fields");

    on_dialog(&host, |dialog| dialog.preview_color("tint", Some(red)));
    fixture.idle(4);
    assert!(paints(&fixture.frame_shapes(), cyan.into()), "a previewed red draws the host's color for red");

    host.borrow_mut().drawn_colors(dialog_id("tint"), None);
    fixture.idle(4);
    assert!(paints(&fixture.frame_shapes(), red.into()), "without the host's color the previewed red draws as it is");

    on_dialog(&host, |dialog| dialog.preview_color("tint", None));
    fixture.idle(4);
    assert!(paints(&fixture.frame_shapes(), blue.into()), "without the host's color the swatch draws the stored blue");
    assert_eq!(on_dialog(&host, |dialog| dialog.fields().clone()), Some(before), "the fields stay as they opened");
}

// A custom row draws the host's color for each color it passes to `drawn_color`, keeping its opacity, and passes the
// mapping on to its nested rows; a color it paints without `drawn_color` draws as stored.
#[trial]
fn a_custom_row_and_its_nested_rows_draw_the_hosts_drawn_color() {
    use craft_theme::Srgba;

    let (host, twice) = (Rc::new(RefCell::new(DialogHost::new())), Rc::new(Cell::new(false)));
    let mut fixture = host_fixture(&host, &twice);
    let blue = Srgba::rgb(0.0, 0.0, 1.0);
    let green = Srgba::new(0.0, 1.0, 0.0, 0.5);
    let yellow = Srgba::rgb(1.0, 1.0, 0.0);
    let magenta = Srgba::new(1.0, 0.0, 1.0, green.a);
    let initial = DialogFields::from_pairs([
        ("tint", FieldValue::Color([blue.r, blue.g, blue.b])),
        ("green", FieldValue::Rgba([green.r, green.g, green.b, green.a])),
    ]);
    // Whether the custom row's context held a mapping in its last pass. It starts true, so the first assertion holds
    // only once a pass without a mapping has run.
    let mapped = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true));
    let seen = mapped.clone();
    host.borrow_mut().open(HostedParamDialog::new(fixture.ctx(), "custom-tint", initial, move |fields| {
        let seen = seen.clone();
        let custom = Param::custom("chips", "Chips", move |ui, fields, cx| {
            seen.store(cx.drawn_colors().is_some(), std::sync::atomic::Ordering::Relaxed);
            for key in ["tint", "green"] {
                let color = Srgba::from_array(fields.rgba(key).expect("the chip has a stored color"));
                let (rect, _) = ui.allocate_exact_size(vec2(20.0, 20.0), egui::Sense::hover());
                ui.painter().rect_filled(rect, 0.0, egui::Color32::from(cx.drawn_color(color)));
            }
            // A chip painted without `drawn_color` keeps the stored color.
            let (rect, _) = ui.allocate_exact_size(vec2(20.0, 20.0), egui::Sense::hover());
            ui.painter().rect_filled(rect, 0.0, egui::Color32::from(blue));
            let params = [Param::new("tint", "Tint", ParamKind::color(None))];
            let mut rows = ParamRows::new("Nested", &params, Bind::given(fields.clone()));
            if let Some(drawn) = cx.drawn_colors() {
                rows = rows.drawn_colors(drawn);
            }
            let shown = rows.show(ui);
            assert!(shown.values.is_none(), "rendering the nested row leaves its input values unchanged");
            assert!(!shown.changed && shown.events.is_empty(), "rendering the nested row records no edits");
            shown.response
        })
        .companions(["tint", "green"])
        .full_width();
        ParamDialog::new("custom-tint", "Custom tint", vec![custom]).values(Bind::bound(fields))
    }));
    fixture.idle(10);
    let before = on_dialog(&host, |dialog| dialog.fields().clone()).expect("the dialog is open");
    let id = dialog_id("custom-tint");

    assert!(!mapped.load(std::sync::atomic::Ordering::Relaxed), "the context holds no mapping before the host gives one");

    host.borrow_mut().drawn_colors(id, Some(inverted()));
    fixture.idle(4);
    let shapes = fixture.frame_shapes();
    assert!(mapped.load(std::sync::atomic::Ordering::Relaxed), "the context holds the host's mapping");
    assert_eq!(paint_count(&shapes, yellow.into()), 2, "the chip and nested row both draw yellow");
    assert_eq!(paint_count(&shapes, blue.into()), 1, "only the chip painted without drawn_color draws the stored blue");
    assert!(paints(&shapes, magenta.into()), "the translucent chip keeps its opacity");
    assert_eq!(on_dialog(&host, |dialog| dialog.fields().clone()), Some(before.clone()));

    host.borrow_mut().drawn_colors(id, None);
    fixture.idle(4);
    let shapes = fixture.frame_shapes();
    assert!(!mapped.load(std::sync::atomic::Ordering::Relaxed), "the context holds no mapping once the host clears it");
    assert_eq!(paint_count(&shapes, blue.into()), 3, "both chips and the nested row draw blue again");
    assert!(paints(&shapes, green.into()), "the translucent chip draws green again");
    assert_eq!(on_dialog(&host, |dialog| dialog.fields().clone()), Some(before));
}

/// The drawn color of a test host: each color's inverse, so a drawn color differs from the color it stands for.
fn inverted() -> craft_ui::dialog::DrawnColors {
    std::sync::Arc::new(|c: craft_theme::Srgba| craft_theme::Srgba::new(1.0 - c.r, 1.0 - c.g, 1.0 - c.b, 1.0))
}

// A drawn color the dialog's own build gives shows until the host gives one; the host's `None` then draws the stored
// color, over the build's.
#[trial]
fn the_hosts_drawn_color_replaces_the_builds_own() {
    let (host, twice) = (Rc::new(RefCell::new(DialogHost::new())), Rc::new(Cell::new(false)));
    let mut fixture = host_fixture(&host, &twice);
    let (blue, yellow) = (craft_theme::Srgba::new(0.0, 0.0, 1.0, 1.0), craft_theme::Srgba::new(1.0, 1.0, 0.0, 1.0));
    host.borrow_mut().open(HostedParamDialog::new(
        fixture.ctx(),
        "tint",
        DialogFields::from_pairs([("tint", FieldValue::Color([0.0, 0.0, 1.0]))]),
        |fields| tint(fields).drawn_colors(Some(inverted())),
    ));
    fixture.idle(10);
    assert!(paints(&fixture.frame_shapes(), yellow.into()), "the build's drawn color shows before the host gives one");

    host.borrow_mut().drawn_colors(dialog_id("tint"), None);
    fixture.idle(4);
    let shapes = fixture.frame_shapes();
    assert!(paints(&shapes, blue.into()) && !paints(&shapes, yellow.into()), "the host's None draws the stored blue");
}

// A field the host sets before the dialog's first pass is a change from the values the dialog opened with: Reset
// restores the opening value.
#[trial]
fn a_field_set_before_the_first_show_resets_to_the_opening_value() {
    let (host, twice) = (Rc::new(RefCell::new(DialogHost::new())), Rc::new(Cell::new(false)));
    let mut fixture = host_fixture(&host, &twice);
    host.borrow_mut().open(HostedParamDialog::new(fixture.ctx(), "blur", DialogFields::new(), blur));
    let ctx = fixture.ctx().clone();
    host.borrow_mut().set_json_field(&ctx, dialog_id("blur"), "radius", json!(60.0)).expect("the radius row takes a number");
    fixture.idle(10);
    assert_eq!(on_dialog(&host, |dialog| dialog.fields().number("radius")).flatten(), Some(60.0), "the set value shows");

    fixture.hold(Modifiers::ALT).idle(2);
    let reset = fixture.by_label("Reset").expect("Alt turns Cancel into Reset, enabled while the values differ");
    fixture.click(&reset).idle(2);
    fixture.hold(Modifiers::NONE).settle();
    assert_eq!(on_dialog(&host, |dialog| dialog.fields().number("radius")).flatten(), Some(10.0), "Reset restores the opening value");
}

/// A Sharpen dialog over the host's values.
fn sharpen(fields: &mut DialogFields) -> ParamDialog<'_> {
    ParamDialog::new("sharpen", "Sharpen", Param::parse_list(SPEC)).values(Bind::bound(fields))
}

// Hosted dialogs of two commands stay open together and each answers by its key; the same command opened again
// replaces only its own dialog.
#[trial]
fn hosted_dialogs_of_two_commands_stay_open_together() {
    let (host, twice) = (Rc::new(RefCell::new(DialogHost::new())), Rc::new(Cell::new(false)));
    let mut fixture = host_fixture(&host, &twice);
    let ctx = fixture.ctx().clone();
    host.borrow_mut().open(HostedParamDialog::new(&ctx, "blur", DialogFields::new(), blur));
    host.borrow_mut().open(HostedParamDialog::new(&ctx, "sharpen", DialogFields::new(), sharpen));
    fixture.idle(4);
    assert_eq!(host.borrow().stack().ids().count(), 2, "the second command's dialog leaves the first open");

    host.borrow_mut().open(HostedParamDialog::new(&ctx, "blur", DialogFields::new(), blur));
    fixture.idle(4);
    let replaced = host.borrow_mut().take_keyed::<HostedParamDialog>();
    assert!(matches!(replaced, Some((DialogResult::Cancel, Some(ref key))) if key == "blur"), "the same command replaces its own dialog");
    assert!(host.borrow().get_by_id::<HostedParamDialog>(dialog_id("sharpen")).is_some(), "the other command's dialog stays open");

    for key in ["blur", "sharpen"] {
        assert!(host.borrow_mut().confirm_by_id(&ctx, dialog_id(key)), "{key}: OK answers");
        let answered = host.borrow_mut().take_keyed::<HostedParamDialog>();
        assert!(
            matches!(answered, Some((DialogResult::Ok(ref result), Some(ref named))) if named == key && result.key == key),
            "{key}: its OK comes back by its key"
        );
    }
}

/// Global Light (#14980): an angle row over -360 to 360 in whole degrees and a range row 0 to 90.
fn light(fields: &mut DialogFields) -> ParamDialog<'_> {
    let params = vec![
        Param::new("angle", "Angle", ParamKind::angle_in(-360.0, 360.0, 120.0, 0)),
        Param::new("altitude", "Altitude", ParamKind::range(0.0, 90.0, 30.0, craft_ui::value_drag::SliderScale::Linear)).decimals(0),
        Param::new("size", "Size", ParamKind::int(Some(1), Some(300_000), 100)),
    ];
    ParamDialog::new("light", "Global Light", params).values(Bind::bound(fields)).alert_title("PhotoCraft")
}

// A value typed past a row's range is clamped and the hosted dialog keeps one range alert until the host takes it; a
// value in range, a step key and text that is no number raise none. 180 stays 180, and a typed fraction rounds to the
// row's whole degrees.
#[trial]
fn a_typed_value_past_a_rows_range_is_clamped_and_the_host_takes_one_range_alert() {
    let (host, twice) = (Rc::new(RefCell::new(DialogHost::new())), Rc::new(Cell::new(false)));
    let mut fixture = host_fixture(&host, &twice);
    host.borrow_mut().open(HostedParamDialog::new(fixture.ctx(), "light", DialogFields::new(), light));
    fixture.idle(6);
    // The number field named `label`: a range row's slider, before it on the line, carries the same name.
    let enter = |fixture: &mut Fixture, label: &str, text: &str| {
        let field = fixture
            .by_role(Role::SPIN_BUTTON)
            .into_iter()
            .find(|target| fixture.tree().name_of(target.node) == Some(label))
            .unwrap_or_else(|| panic!("the {label} field"));
        fixture.click(&field).settle();
        fixture.key(Key::A, Modifiers::COMMAND).type_text(text);
        fixture.key(Key::Tab, Modifiers::NONE).settle();
    };
    let number = |key: &str| on_dialog(&host, |dialog| dialog.fields().number(key)).flatten();
    let alert = || on_dialog(&host, |dialog| dialog.take_range_alert().is_some()).unwrap_or(false);

    enter(&mut fixture, "Angle in degrees", "400");
    assert_eq!(number("angle"), Some(360.0), "400 is clamped to 360");
    assert!(alert(), "the clamp raises the range alert");
    assert!(!alert(), "the alert is taken once");
    enter(&mut fixture, "Angle in degrees", "180");
    assert_eq!(number("angle"), Some(180.0), "180 stays 180");
    enter(&mut fixture, "Angle in degrees", "12.6");
    assert_eq!(number("angle"), Some(13.0), "a fraction rounds to whole degrees");
    assert!(!alert(), "values in range raise no alert");

    let field = fixture.by_label("Angle in degrees").expect("the angle field");
    fixture.click(&field).settle();
    fixture.key(Key::ArrowUp, Modifiers::NONE).settle();
    assert_eq!(number("angle"), Some(14.0), "Up steps one degree");
    fixture.key(Key::ArrowUp, Modifiers::SHIFT).settle();
    assert_eq!(number("angle"), Some(20.0), "Shift+Up steps to the next ten");
    enter(&mut fixture, "Angle in degrees", "355");
    fixture.click(&field).settle();
    fixture.key(Key::ArrowUp, Modifiers::SHIFT).settle();
    assert_eq!(number("angle"), Some(360.0), "a step stops at the end");
    assert!(!alert(), "a step raises no alert");

    enter(&mut fixture, "Altitude", "95");
    assert_eq!(number("altitude"), Some(90.0), "the range row clamps 95 to 90");
    assert!(alert(), "the range row raises the alert too");

    enter(&mut fixture, "Size", "0");
    assert_eq!(on_dialog(&host, |dialog| dialog.fields().int("size")).flatten(), Some(1), "an int row clamps 0 to 1");
    assert!(alert(), "the int row raises the alert");
    enter(&mut fixture, "Size", "abc");
    assert_eq!(on_dialog(&host, |dialog| dialog.fields().int("size")).flatten(), Some(1), "text that is no number leaves the value");
    assert!(!alert(), "and raises no alert");
}

// Enter on a value typed past a row's range clamps it and raises the range alert in the same pass. The dialog does not
// also answer OK with the clamped value: it stays open with the alert, as the reference's Batch does with Starting
// Serial # 12345 (photocraft#13893). A second Enter answers OK with the closest value.
#[trial]
fn enter_on_a_value_past_a_rows_range_alerts_and_keeps_the_dialog_open() {
    let (host, twice) = (Rc::new(RefCell::new(DialogHost::new())), Rc::new(Cell::new(false)));
    let mut fixture = host_fixture(&host, &twice);
    host.borrow_mut().open(HostedParamDialog::new(fixture.ctx(), "light", DialogFields::new(), light));
    fixture.idle(6);
    let field = fixture.by_label("Size").expect("the size field");
    fixture.click(&field).settle();
    fixture.key(Key::A, Modifiers::COMMAND).type_text("0");
    fixture.key(Key::Enter, Modifiers::NONE).settle();
    assert!(host.borrow_mut().take_keyed::<HostedParamDialog>().is_none(), "the Enter that clamps answers nothing");
    assert_eq!(on_dialog(&host, |dialog| dialog.fields().int("size")).flatten(), Some(1), "the dialog stays open with 0 clamped to 1");
    assert_eq!(on_dialog(&host, |dialog| dialog.take_range_alert().is_some()), Some(true), "the open dialog holds the range alert");

    fixture.key(Key::Enter, Modifiers::NONE).settle();
    let answered = host.borrow_mut().take_keyed::<HostedParamDialog>();
    assert!(
        matches!(answered, Some((DialogResult::Ok(ref result), _)) if result.fields.int("size") == Some(1)),
        "a second Enter answers OK with the closest value"
    );
}

/// A whole-pixel width that reports invalid entries beside a whole-only one that rounds (photocraft#26903).
fn stroke(fields: &mut DialogFields) -> ParamDialog<'_> {
    use craft_ui::runtime::env::LengthUnits;
    let pixels = LengthUnits::new(UnitKind::Pixels, UnitKind::Pixels, 72.0);
    let params = vec![
        Param::new("width", "Width", ParamKind::number(Some(1.0), Some(250.0), 5.0, 1.0, 0)).length(pixels).strict_whole(),
        Param::new("rounded", "Rounded", ParamKind::number(Some(1.0), Some(250.0), 5.0, 1.0, 0)).length(pixels).whole_only(),
        // A strict row whose bare numbers are millimetres and whose alerts leave the unit out.
        Param::new("spread", "Spread", ParamKind::number(Some(1.0), Some(250.0), 5.0, 1.0, 0))
            .length(pixels.bare_in(UnitKind::Millimetres))
            .strict_whole()
            .alert_without_unit(),
    ];
    ParamDialog::new("stroke", "Stroke", params).values(Bind::bound(fields))
}

// A strict whole row cuts a typed fraction and puts the old value back for letters, each with the invalid-entry alert
// over the whole-number range, and the committing Enter leaves the dialog open. A typed unit converts to whole pixels
// with no alert, and a number past the range still gets the range alert. A whole-only row beside it keeps rounding
// with the range alert.
#[trial]
fn a_strict_whole_row_reports_fractions_and_letters_as_invalid_entries() {
    use craft_ui::dialog::{HostedAlert, StackDialog as _};
    let (host, twice) = (Rc::new(RefCell::new(DialogHost::new())), Rc::new(Cell::new(false)));
    let mut fixture = host_fixture(&host, &twice);
    host.borrow_mut().open(HostedParamDialog::new(fixture.ctx(), "stroke", DialogFields::new(), stroke));
    fixture.idle(6);
    let enter = |fixture: &mut Fixture, label: &str, text: &str, key: Key| {
        let field = fixture.by_label(label).unwrap_or_else(|| panic!("the {label} field"));
        fixture.click(&field).settle();
        fixture.key(Key::A, Modifiers::COMMAND).type_text(text);
        fixture.key(key, Modifiers::NONE).settle();
    };
    let number = |key: &str| on_dialog(&host, |dialog| dialog.fields().number(key)).flatten();
    // The message of the alert the dialog holds; `None` when it holds none.
    let alert = || {
        let alert = on_dialog(&host, HostedParamDialog::take_range_alert).flatten()?;
        let fields = HostedAlert::new(alert).json_fields()?;
        fields["message"].as_str().map(str::to_owned)
    };
    let is_invalid = |message: &Option<String>| message.as_deref().is_some_and(|text| text.starts_with("Invalid numeric entry"));
    let answered = || host.borrow_mut().take_keyed::<HostedParamDialog>().is_some();

    enter(&mut fixture, "Width", "12.5", Key::Tab);
    assert_eq!(number("width"), Some(12.0), "the fraction is cut, not rounded");
    let cut = alert();
    assert!(is_invalid(&cut), "the cut fraction is an invalid entry: {cut:?}");
    let packed: String = cut.iter().flat_map(|text| text.split_whitespace()).collect();
    assert!(packed.contains("integerbetween1") && packed.contains("and250"), "the alert names the whole-number range: {cut:?}");
    assert_eq!(alert(), None, "the alert is taken once");

    enter(&mut fixture, "Width", "abc", Key::Tab);
    assert_eq!(number("width"), Some(12.0), "letters put the value back");
    let letters = alert();
    assert!(is_invalid(&letters), "letters are an invalid entry: {letters:?}");
    let says = |message: &Option<String>, word: &str| message.as_deref().is_some_and(|text| text.contains(word));
    assert!(says(&cut, "Closest") && says(&letters, "Previous"), "each alert says which value the field has: {cut:?}, {letters:?}");

    for (typed, pixels) in [("1 cm", 28.0), ("4 cm", 113.0), ("3 in", 216.0), ("20 pt", 20.0)] {
        enter(&mut fixture, "Width", typed, Key::Tab);
        assert_eq!((number("width"), alert()), (Some(pixels), None), "{typed} converts to whole pixels with no alert");
    }

    enter(&mut fixture, "Width", "300", Key::Tab);
    assert_eq!(number("width"), Some(250.0), "a number past the range is clamped");
    let range = alert();
    assert!(range.is_some() && !is_invalid(&range), "with the range alert: {range:?}");

    enter(&mut fixture, "Rounded", "12.5", Key::Tab);
    assert_eq!(number("rounded"), Some(13.0), "a whole-only row still rounds");
    let rounded = alert();
    assert!(rounded.is_some() && !is_invalid(&rounded), "with the range alert: {rounded:?}");
    enter(&mut fixture, "Rounded", "abc", Key::Tab);
    assert_eq!((number("rounded"), alert()), (Some(13.0), None), "and stays silent over letters");

    for (typed, kept) in [("7.9", 7.0), ("abc", 7.0)] {
        enter(&mut fixture, "Width", typed, Key::Enter);
        assert!(!answered(), "Enter on {typed} answers nothing");
        assert_eq!(number("width"), Some(kept), "the dialog stays open with {kept} for {typed}");
        assert!(is_invalid(&alert()), "the open dialog holds the invalid-entry alert for {typed}");
    }
    // A number the row applied while it was typed does not outlive the letters typed after it.
    for key in [Key::Enter, Key::Tab] {
        let field = fixture.by_label("Width").expect("the Width field");
        fixture.click(&field).settle();
        fixture.key(Key::A, Modifiers::COMMAND).type_text("31").settle();
        fixture.type_text("abc").key(key, Modifiers::NONE).settle();
        assert_eq!(number("width"), Some(7.0), "the value from before the edit is back, not the 31 typed on the way ({key:?})");
        assert!(is_invalid(&alert()), "with the invalid-entry alert ({key:?})");
    }

    // A bare number in a row whose bare numbers are another unit is converted like one typed with that unit, and the
    // row's alert options word the invalid entry as they word its range.
    enter(&mut fixture, "Spread", "10 mm", Key::Tab);
    let named = (number("spread"), alert());
    enter(&mut fixture, "Spread", "5 px", Key::Tab);
    enter(&mut fixture, "Spread", "10", Key::Tab);
    assert_eq!((number("spread"), alert()), named, "a bare 10 converts as 10 mm does");
    assert_eq!(named.1, None, "with no alert");
    enter(&mut fixture, "Spread", "12.5 px", Key::Tab);
    let unitless = alert();
    assert!(is_invalid(&unitless) && !says(&unitless, "px") && says(&cut, "px"), "the alert leaves the unit out: {unitless:?}, {cut:?}");

    fixture.key(Key::Enter, Modifiers::NONE).settle();
    assert!(answered(), "the next Enter answers OK");
}

/// Warp Text (photocraft#32429): a range row that alerts when empty beside one that does not.
fn bend(fields: &mut DialogFields) -> ParamDialog<'_> {
    let range = || ParamKind::range(-100.0, 100.0, 50.0, craft_ui::value_drag::SliderScale::Linear);
    let params = vec![
        Param::new("bend", "Bend", range()).alert_when_empty(),
        Param::new("pop", "Pop", range()).popup_slider().alert_when_empty(),
        Param::new("plain", "Plain", range()),
    ];
    ParamDialog::new("bend", "Warp Text", params).values(Bind::bound(fields))
}

// OK over the emptied text of a row that alerts when empty, clicked or by Enter, puts the value back, raises the alert
// and keeps the dialog open; the next OK answers. Tab, Cancel and a row without the option raise none.
#[trial]
fn ok_over_an_emptied_row_alerts_and_keeps_the_dialog_open() {
    let (host, twice) = (Rc::new(RefCell::new(DialogHost::new())), Rc::new(Cell::new(false)));
    let mut fixture = host_fixture(&host, &twice);
    let open = |fixture: &mut Fixture| {
        host.borrow_mut().open(HostedParamDialog::new(fixture.ctx(), "bend", DialogFields::new(), bend));
        fixture.idle(6);
    };
    // A digit is typed first: what comes back is the value from before the edit, not the typed one.
    let empty = |fixture: &mut Fixture, label: &str| {
        let field = fixture
            .by_role(Role::SPIN_BUTTON)
            .into_iter()
            .find(|target| fixture.tree().name_of(target.node) == Some(label))
            .unwrap_or_else(|| panic!("the {label} field"));
        fixture.click(&field).settle();
        fixture.key(Key::A, Modifiers::COMMAND).type_text("7").idle(2);
        fixture.key(Key::Backspace, Modifiers::NONE).idle(2);
    };
    let click = |fixture: &mut Fixture, label: &str| {
        let button = fixture.by_label(label).unwrap_or_else(|| panic!("the {label} button"));
        fixture.click(&button).settle();
    };
    let ok = |fixture: &mut Fixture, by_enter: bool| {
        if by_enter {
            fixture.key(Key::Enter, Modifiers::NONE).settle();
        } else {
            click(fixture, "OK");
        }
    };
    let alert = || on_dialog(&host, |dialog| dialog.take_range_alert().is_some());
    let answer = || host.borrow_mut().take_keyed::<HostedParamDialog>();

    for (way, by_enter) in [("a click", false), ("Enter", true)] {
        open(&mut fixture);
        empty(&mut fixture, "Bend");
        ok(&mut fixture, by_enter);
        assert!(answer().is_none(), "OK by {way} answers nothing");
        assert_eq!(on_dialog(&host, |dialog| dialog.fields().number("bend")).flatten(), Some(50.0), "{way}: the old value is back");
        assert_eq!((alert(), alert()), (Some(true), Some(false)), "{way}: one alert on the open dialog");
        ok(&mut fixture, by_enter);
        assert!(matches!(answer(), Some((DialogResult::Ok(_), _))), "the next OK by {way} answers");

        open(&mut fixture);
        empty(&mut fixture, "Pop");
        ok(&mut fixture, by_enter);
        assert!(answer().is_none(), "OK by {way} over a popup slider row answers nothing");
        assert_eq!(on_dialog(&host, |dialog| dialog.fields().number("pop")).flatten(), Some(50.0), "{way}: the popup row's old value is back");
        assert_eq!((alert(), alert()), (Some(true), Some(false)), "{way}: one alert for the popup row");
        ok(&mut fixture, by_enter);
        assert!(matches!(answer(), Some((DialogResult::Ok(_), _))), "the next OK by {way} answers over the popup row");

        open(&mut fixture);
        empty(&mut fixture, "Plain");
        ok(&mut fixture, by_enter);
        assert!(matches!(answer(), Some((DialogResult::Ok(_), _))), "OK by {way} over a row without the option answers");
    }

    open(&mut fixture);
    empty(&mut fixture, "Bend");
    fixture.key(Key::Tab, Modifiers::NONE).settle();
    assert_eq!(alert(), Some(false), "Tab raises none");
    empty(&mut fixture, "Bend");
    click(&mut fixture, "Cancel");
    assert!(matches!(answer(), Some((DialogResult::Cancel, _))), "Cancel closes the dialog");
}

/// `bend` with a close guard of the caller's that lets every pick close the dialog.
fn bend_guarded(fields: &mut DialogFields) -> ParamDialog<'_> {
    bend(fields).shaped(|dialog| dialog.close_guard(|_, _| true))
}

// A close guard set through `shaped` replaces the refusal: the OK it lets close answers with the restored value, and
// no alert is raised for the closed dialog.
#[trial]
fn a_replacement_close_guard_lets_ok_over_an_emptied_row_answer() {
    let (host, twice) = (Rc::new(RefCell::new(DialogHost::new())), Rc::new(Cell::new(false)));
    let mut fixture = host_fixture(&host, &twice);
    host.borrow_mut().open(HostedParamDialog::new(fixture.ctx(), "bend", DialogFields::new(), bend_guarded));
    fixture.idle(6);
    let field =
        fixture.by_role(Role::SPIN_BUTTON).into_iter().find(|target| fixture.tree().name_of(target.node) == Some("Bend")).expect("the Bend field");
    fixture.click(&field).settle();
    fixture.key(Key::A, Modifiers::COMMAND).type_text("7").idle(2);
    fixture.key(Key::Backspace, Modifiers::NONE).idle(2);
    let button = fixture.by_label("OK").expect("the OK button");
    fixture.click(&button).settle();
    let answer = host.borrow_mut().take_keyed::<HostedParamDialog>();
    let Some((DialogResult::Ok(result), _)) = answer else { panic!("the guard let OK close the dialog with its answer") };
    assert_eq!(result.fields.number("bend"), Some(50.0), "the answer holds the old value");
    assert_eq!(on_dialog(&host, |dialog| dialog.take_range_alert().is_some()), None, "the closed dialog holds no alert");
}

/// An empty value past 2^53, which an f64 would round.
const BIG: i64 = 9_007_199_254_740_993;

/// Batch's Starting Serial # (photocraft#13893): an int row whose emptied text is 0, beside one without an empty value,
/// one whose empty value lies past its range, and one whose empty value an f64 cannot hold.
fn serial(fields: &mut DialogFields) -> ParamDialog<'_> {
    let params = vec![
        Param::new("serial", "Serial", ParamKind::int(Some(0), Some(9999), 1)).empty_value(0),
        Param::new("count", "Count", ParamKind::int(Some(0), Some(9999), 5)),
        Param::new("start", "Start", ParamKind::int(Some(10), Some(9999), 20)).empty_value(0),
        Param::new("big", "Big", ParamKind::int(None, None, 1)).empty_value(BIG),
    ];
    ParamDialog::new("serial", "Batch", params).values(Bind::bound(fields))
}

// An int row with an empty value takes it when its text is emptied and the field is left, with no range alert; a row
// without one keeps its value.
#[trial]
fn an_emptied_int_row_takes_its_empty_value() {
    let (host, twice) = (Rc::new(RefCell::new(DialogHost::new())), Rc::new(Cell::new(false)));
    let mut fixture = host_fixture(&host, &twice);
    host.borrow_mut().open(HostedParamDialog::new(fixture.ctx(), "serial", DialogFields::new(), serial));
    fixture.idle(6);
    let empty = |fixture: &mut Fixture, label: &str| {
        let field = fixture.by_label(label).unwrap_or_else(|| panic!("the {label} field"));
        fixture.click(&field).settle();
        fixture.key(Key::A, Modifiers::COMMAND).key(Key::Backspace, Modifiers::NONE);
        fixture.key(Key::Tab, Modifiers::NONE).settle();
    };
    let int = |key: &str| on_dialog(&host, |dialog| dialog.fields().int(key)).flatten();
    assert_eq!((int("serial"), int("count")), (Some(1), Some(5)), "the rows open with their defaults");
    empty(&mut fixture, "Serial");
    assert_eq!(int("serial"), Some(0), "an emptied Serial is its empty value, 0");
    empty(&mut fixture, "Count");
    assert_eq!(int("count"), Some(5), "an emptied row without an empty value keeps its value");
    empty(&mut fixture, "Start");
    assert_eq!(int("start"), Some(10), "an empty value below the row's range is held to its minimum");
    empty(&mut fixture, "Big");
    assert_eq!(int("big"), Some(BIG), "an empty value is kept whole, not rounded through an f64");
    assert_eq!(on_dialog(&host, |dialog| dialog.take_range_alert().is_some()), Some(false), "emptying raises no range alert");
}

/// Runs a one-row dialog for `row`; the values of its answer are filed in the returned cell.
fn single_row(row: Param) -> (Fixture, Rc<RefCell<Option<DialogFields>>>) {
    let answered = Rc::new(RefCell::new(None::<DialogFields>));
    let out = Rc::clone(&answered);
    let fixture = Fixture::new(move |ui| {
        if let Some(result) = ParamDialog::new("row", "Row", vec![row.clone()]).show(ui).result {
            *out.borrow_mut() = Some(result.fields);
        }
    });
    (fixture, answered)
}

// Text that does not parse in a number row holds OK: it is disabled and Enter answers nothing; text that parses
// answers OK with the new value.
#[trial]
fn a_row_whose_text_does_not_parse_holds_ok() {
    let (mut fixture, answered) = single_row(Param::new("size", "Size", ParamKind::int(Some(1), Some(100), 10)));
    fixture.settle();
    let field = fixture.by_label("Size").expect("the size row has a field");
    fixture.click(&field).settle();
    fixture.key(Key::A, Modifiers::COMMAND).type_text("abc");
    fixture.idle(2);
    let ok = fixture.by_label("OK").expect("the footer has OK");
    assert!(fixture.tree().is_disabled_key(ok.node), "OK waits while the text does not parse");
    fixture.key(Key::Enter, Modifiers::NONE).settle();
    assert!(answered.borrow().is_none(), "Enter answers nothing while the text does not parse");

    fixture.key(Key::A, Modifiers::COMMAND).type_text("42");
    fixture.idle(2);
    let ok = fixture.by_label("OK").expect("the footer has OK");
    assert!(!fixture.tree().is_disabled_key(ok.node), "text that parses frees OK");
    fixture.key(Key::Enter, Modifiers::NONE).settle();
    assert_eq!(answered.borrow().as_ref().and_then(|fields| fields.int("size")), Some(42), "OK answers the typed value");
}

// With `enter_confirms` off, Enter in a number row applies the typed value and the dialog stays open: only OK answers.
#[trial]
fn enter_in_a_number_row_of_a_form_without_enter_confirms_applies_the_value_and_keeps_the_dialog() {
    let fields = Rc::new(RefCell::new(DialogFields::new()));
    let answered = Rc::new(Cell::new(false));
    let (held, done) = (Rc::clone(&fields), Rc::clone(&answered));
    let row = Param::new("size", "Size", ParamKind::int(Some(1), Some(100), 10));
    let mut fixture = Fixture::new(move |ui| {
        let mut fields = held.borrow_mut();
        let dialog = ParamDialog::new("row", "Row", vec![row.clone()]).values(Bind::bound(&mut *fields)).enter_confirms(false);
        if dialog.show(ui).result.is_some() {
            done.set(true);
        }
    });
    fixture.settle();
    let opened = fields.borrow().int("size");
    let field = fixture.by_label("Size").expect("the size row has a field");
    fixture.click(&field).settle();
    fixture.key(Key::A, Modifiers::COMMAND).type_text("42");
    fixture.key(Key::Enter, Modifiers::NONE).settle();
    assert!(!answered.get(), "Enter answers nothing");
    assert!(fixture.by_label("OK").is_some(), "the dialog stays open");
    assert_ne!(fields.borrow().int("size"), opened, "Enter applied the typed value");
}

/// Where a test dialog files the values of its answer.
type Answered = Rc<RefCell<Option<DialogFields>>>;

/// An Opacity row of whole percents from 1 to 100.
fn opacity() -> Param {
    Param::new("opacity", "Opacity", ParamKind::number(Some(1.0), Some(100.0), 100.0, 1.0, 0))
}

/// Runs a one-row dialog over `row`, labelled Opacity; the values of its answer and the number of range alerts it
/// raised are filed in the returned cells.
fn opacity_row(row: Param, format_tag: &str) -> (Fixture, Answered, Rc<Cell<usize>>) {
    let (answered, alerts) = (Rc::new(RefCell::new(None::<DialogFields>)), Rc::new(Cell::new(0)));
    let (out, seen) = (Rc::clone(&answered), Rc::clone(&alerts));
    let mut fixture = Fixture::new(move |ui| {
        let shown = ParamDialog::new("row", "Row", vec![row.clone()]).show(ui);
        if shown.rows.is_some_and(|rows| rows.out_of_range.is_some()) {
            seen.set(seen.get() + 1);
        }
        if let Some(result) = shown.result {
            *out.borrow_mut() = Some(result.fields);
        }
    });
    // The format is explicit so these keyboard tests never depend on the machine's region.
    let (i18n, problems) = craft_i18n::I18n::from_owned(
        [(
            "de".to_owned(),
            String::new(),
            "@id	trial.save	Speichern
"
            .to_owned(),
        )],
        &["de"],
    );
    assert!(problems.is_empty(), "{problems:?}");
    i18n.set_format(craft_i18n::Format::from_tag(format_tag));
    fixture.host(std::sync::Arc::new(
        craft_host::Host::builder(craft_host::AppInfo { id: "trial", name: "Trial", version: "0" }).i18n(std::sync::Arc::new(i18n)).build(),
    ));
    (fixture, answered, alerts)
}

// In a whole-only row, the Enter that commits a typed fraction raises the range alert and leaves the dialog open with
// the rounded value, which the next Enter answers; a whole number answers at once. A row shown in a shared unit does
// the same. A row that is not whole-only keeps the fraction and answers it.
#[trial]
fn enter_over_a_fraction_in_a_whole_only_row_raises_the_alert_and_holds_ok() {
    let typed_enter = |fixture: &mut Fixture, text: &str| {
        let field = fixture.by_label("Opacity").expect("the opacity row has a field");
        fixture.click(&field).settle();
        fixture.key(Key::A, Modifiers::COMMAND).type_text(text);
        fixture.key(Key::Enter, Modifiers::NONE).settle();
    };
    let opacity_of = |answered: &Answered| answered.borrow().as_ref().and_then(|fields| fields.number("opacity"));

    let percent = vec![NumberUnit::new("percent", UnitKind::Percent, "Percent", 1.0)];
    let rows = [
        ("a plain row", opacity().whole_only()),
        (
            "a popup slider row",
            Param::new("opacity", "Opacity", ParamKind::range(1.0, 100.0, 100.0, Default::default()))
                .decimals(0)
                .step(1.0)
                .popup_slider()
                .whole_only(),
        ),
        ("a row in a shared unit", Param::number_in_units("opacity", "Opacity", 100.0, 1.0, 0, "units", percent).whole_only()),
    ];
    for (kind, row) in rows {
        let (mut fixture, answered, alerts) = opacity_row(row, "en");
        fixture.settle();
        typed_enter(&mut fixture, "20.5");
        assert_eq!(alerts.get(), 1, "{kind}: the fraction raises the range alert");
        assert!(answered.borrow().is_none(), "{kind}: the Enter that raised it answers nothing");
        fixture.key(Key::Enter, Modifiers::NONE).settle();
        assert_eq!(opacity_of(&answered), Some(21.0), "{kind}: the next Enter answers the rounded value");
        assert_eq!(alerts.get(), 1, "{kind}: and raises no second alert");
    }

    let popup =
        Param::new("opacity", "Opacity", ParamKind::range(1.0, 100.0, 100.0, Default::default())).decimals(0).step(1.0).popup_slider().whole_only();
    let (mut fixture, answered, alerts) = opacity_row(popup, "de");
    fixture.settle();
    typed_enter(&mut fixture, "33,6");
    assert_eq!(alerts.get(), 1, "a localized fraction raises the alert");
    assert!(answered.borrow().is_none(), "the invalid draft does not answer the dialog");
    fixture.key(Key::Enter, Modifiers::NONE).settle();
    assert_eq!(opacity_of(&answered), Some(34.0), "the next Enter answers the rounded value");

    let (mut fixture, answered, alerts) = opacity_row(opacity().whole_only(), "en");
    fixture.settle();
    typed_enter(&mut fixture, "50.0");
    assert_eq!((opacity_of(&answered), alerts.get()), (Some(50.0), 0), "a whole number answers at once");

    let (mut fixture, answered, alerts) = opacity_row(opacity(), "en");
    fixture.settle();
    typed_enter(&mut fixture, "20.5");
    assert_eq!((opacity_of(&answered), alerts.get()), (Some(20.5), 0), "a row that is not whole-only answers the fraction");
}

// A row that clamps quietly and gives unreadable text a value never holds the dialog back (photocraft#27906): Enter over
// a number past the range answers its bound with no alert, and Enter over text that is no number, a decimal with the
// other mark or empty text answers the set value, with the field marked invalid while it is typed.
#[trial]
fn a_quiet_row_answers_out_of_range_and_unreadable_text_at_once() {
    let row = || Param::new("opacity", "Opacity", ParamKind::number(Some(1.0), Some(100.0), 50.0, 1.0, 1)).refuse_letters();
    for (text, expected, invalid) in
        [("0", 1.0, false), ("400", 100.0, false), ("a7", 7.0, false), ("1.235", 3.0, true), ("-", 3.0, true), ("", 3.0, true)]
    {
        let (mut fixture, answered, alerts) = opacity_row(row().clamp_quietly().unreadable_as(3.0), "de");
        fixture.settle();
        let field = fixture.by_label("Opacity").expect("the opacity row has a field");
        fixture.click(&field).settle();
        fixture.key(Key::A, Modifiers::COMMAND).key(Key::Backspace, Modifiers::NONE).type_text(text);
        fixture.idle(2);
        let marked = fixture.tree().update().nodes.iter().any(|(_, node)| node.invalid().is_some());
        assert_eq!(marked, invalid, "{text:?} shows the field invalid");
        let ok = fixture.by_label("OK").expect("the footer has OK");
        assert!(!fixture.tree().is_disabled_key(ok.node), "{text:?} leaves OK available");
        fixture.key(Key::Enter, Modifiers::NONE).settle();
        let answer = answered.borrow().as_ref().and_then(|fields| fields.number("opacity"));
        assert_eq!((answer, alerts.get()), (Some(expected), 0), "Enter over {text:?} answers at once");
    }
}

// The value that stands in for unreadable text is committed as set, outside the bounds too, with no alert; a quiet
// whole-only row answers a number past its bounds at once, but still reports a fraction it rounds.
#[trial]
fn an_unreadable_value_outside_the_bounds_and_a_quiet_whole_only_row_do_not_hold_the_dialog() {
    let answer = |row: Param, text: &str| {
        let (mut fixture, answered, alerts) = opacity_row(row, "en");
        fixture.settle();
        let field = fixture.by_label("Opacity").expect("the opacity row has a field");
        fixture.click(&field).settle();
        fixture.key(Key::A, Modifiers::COMMAND).key(Key::Backspace, Modifiers::NONE).type_text(text);
        fixture.key(Key::Enter, Modifiers::NONE).settle();
        (answered.borrow().as_ref().and_then(|fields| fields.number("opacity")), alerts.get())
    };
    let row = || Param::new("opacity", "Opacity", ParamKind::number(Some(1.0), Some(100.0), 50.0, 1.0, 1)).refuse_letters();
    assert_eq!(answer(row().unreadable_as(0.0), ""), (Some(0.0), 0), "the set value is not held to the bounds");
    assert_eq!(answer(row().unreadable_as(0.0), "-"), (Some(0.0), 0), "a lone minus is the set value too");
    assert_eq!(answer(row().whole_only().clamp_quietly(), "400"), (Some(100.0), 0), "a number past the bounds answers at once");
    assert_eq!(answer(row().whole_only().clamp_quietly(), "20.5"), (None, 1), "a fraction is still reported and held");
}

// An inline range row (a slider and its field) takes `whole_only_inline_range` and `explicit_plus`: a positive value
// shows its plus sign (in a popup slider row's field too) and zero or a negative value none; a typed fraction raises
// the range alert and the next Enter answers it rounded. Without the options the row shows no sign and raises no alert
// for a fraction.
#[trial]
fn an_inline_range_row_rounds_a_typed_fraction_with_the_alert_and_signs_a_positive_value() {
    let row = |value: f64, whole: bool, plus: bool| {
        let row = Param::new("hue", "Hue", ParamKind::range(-180.0, 180.0, value, Default::default())).decimals(0).step(1.0);
        let row = if whole { row.whole_only_inline_range() } else { row };
        if plus { row.explicit_plus() } else { row }
    };
    let field_of = |fixture: &Fixture| {
        fixture.by_role(Role::SPIN_BUTTON).into_iter().find(|target| fixture.tree().name_of(target.node) == Some("Hue")).expect("the Hue field")
    };
    let shown = |value: f64, plus: bool| {
        let (mut fixture, _, _) = opacity_row(row(value, false, plus), "en");
        fixture.settle();
        let field = field_of(&fixture);
        fixture.tree().value_of(field.node).unwrap_or_default().to_owned()
    };
    assert!(shown(12.0, true).starts_with('+'), "a positive value shows its plus sign: {}", shown(12.0, true));
    assert!(!shown(12.0, false).starts_with('+'), "a row without the option shows none: {}", shown(12.0, false));
    for value in [0.0, -5.0] {
        assert!(!shown(value, true).starts_with('+'), "{value} shows no plus sign: {}", shown(value, true));
    }
    let popup_shown = |plus: bool| {
        let (mut fixture, _, _) = opacity_row(row(12.0, false, plus).popup_slider(), "en");
        fixture.settle();
        let field = field_of(&fixture);
        fixture.tree().value_of(field.node).unwrap_or_default().to_owned()
    };
    assert!(popup_shown(true).starts_with('+'), "a popup slider row's field shows the plus sign too: {}", popup_shown(true));
    assert!(!popup_shown(false).starts_with('+'), "and none without the option: {}", popup_shown(false));

    let typed_enter = |fixture: &mut Fixture, text: &str| {
        let field = field_of(&*fixture);
        fixture.click(&field).settle();
        fixture.key(Key::A, Modifiers::COMMAND).type_text(text);
        fixture.key(Key::Enter, Modifiers::NONE).settle();
    };
    let hue_of = |answered: &Answered| answered.borrow().as_ref().and_then(|fields| fields.number("hue"));
    let (mut fixture, answered, alerts) = opacity_row(row(0.0, true, true), "en");
    fixture.settle();
    typed_enter(&mut fixture, "12.5");
    assert_eq!(alerts.get(), 1, "the fraction raises the range alert");
    assert!(answered.borrow().is_none(), "the Enter that raised it answers nothing");
    fixture.key(Key::Enter, Modifiers::NONE).settle();
    assert_eq!(hue_of(&answered), Some(13.0), "the next Enter answers the value rounded half away from zero");
    assert_eq!(alerts.get(), 1, "and raises no second alert");

    let (mut fixture, _, alerts) = opacity_row(row(0.0, false, false), "en");
    fixture.settle();
    typed_enter(&mut fixture, "12.5");
    assert_eq!(alerts.get(), 0, "a row that is not whole-only raises no alert for a fraction");

    // A fractional step does not round the typed fraction a first time (12.4 to 12.5, then to 13).
    let quarters = Param::new("hue", "Hue", ParamKind::range(-180.0, 180.0, 0.0, Default::default())).step(0.25);
    let (mut fixture, answered, _) = opacity_row(quarters.whole_only_inline_range(), "en");
    fixture.settle();
    typed_enter(&mut fixture, "12.4");
    fixture.key(Key::Enter, Modifiers::NONE).settle();
    assert_eq!(hue_of(&answered), Some(12.0), "the typed fraction goes to its nearest whole number");
}

// A whole-only popup slider row with no step of its own (a short range would default to a hundredth) still moves by
// whole units from the arrow keys; a popup row that is not whole-only keeps its fine default step.
#[trial]
fn arrow_keys_in_a_whole_only_popup_row_without_a_step_move_by_whole_units() {
    let row = |whole: bool| {
        let row = Param::new("opacity", "Opacity", ParamKind::range(0.0, 5.0, 2.0, Default::default())).popup_slider();
        if whole { row.whole_only() } else { row }
    };
    let answer = |whole: bool| {
        let (mut fixture, answered, _) = opacity_row(row(whole), "en");
        fixture.settle();
        let field = fixture.by_label("Opacity").expect("the opacity row has a field");
        fixture.click(&field).settle();
        fixture.key(Key::ArrowUp, Modifiers::NONE).settle();
        fixture.key(Key::Enter, Modifiers::NONE).settle();
        answered.take().and_then(|fields| fields.number("opacity"))
    };
    assert_eq!(answer(true), Some(3.0), "a whole-only row steps a whole unit");
    assert!(answer(false).is_some_and(|value| value.fract() != 0.0), "an ordinary short popup keeps its fine step");
}

// A row with its own unit menu forwards the refusal to its number field: "2.5" typed is 25; without the option the
// field keeps the point.
#[trial]
fn a_row_with_its_own_unit_menu_refuses_a_typed_decimal() {
    let opacity_of = |answered: &Answered| answered.borrow().as_ref().and_then(|fields| fields.number("opacity"));
    let row = |refuse: bool| {
        let units = vec![NumberUnit::new("percent", UnitKind::Percent, "Percent", 1.0)];
        let row = Param::number_with_units("opacity", "Opacity", 100.0, 1.0, 1, units);
        if refuse { row.refuse_typed_decimal() } else { row }
    };
    for (refuse, expected) in [(true, 25.0), (false, 2.5)] {
        let (mut fixture, answered, _alerts) = opacity_row(row(refuse), "en");
        fixture.settle();
        let field = fixture.by_label("Opacity").expect("the opacity row has a field");
        fixture.click(&field).settle();
        fixture.key(Key::A, Modifiers::COMMAND).type_text("2.5");
        fixture.key(Key::Enter, Modifiers::NONE).settle();
        assert_eq!(opacity_of(&answered), Some(expected), "refuse {refuse}");
    }
}

// A whole-only row that also refuses a typed decimal drops the "." as typed ("2.5" is 25, no alert); a pasted fraction
// still reaches the commit, rounds and raises the alert.
#[trial]
fn a_whole_only_row_that_refuses_a_typed_decimal_ignores_it_and_rounds_a_paste() {
    let opacity_of = |answered: &Answered| answered.borrow().as_ref().and_then(|fields| fields.number("opacity"));
    let enter_with = |fixture: &mut Fixture, entry: &dyn Fn(&mut Fixture)| {
        let field = fixture.by_label("Opacity").expect("the opacity row has a field");
        fixture.click(&field).settle();
        fixture.key(Key::A, Modifiers::COMMAND);
        entry(fixture);
        fixture.key(Key::Enter, Modifiers::NONE).settle();
    };
    let (mut fixture, answered, alerts) = opacity_row(opacity().whole_only().refuse_typed_decimal(), "en");
    fixture.settle();
    enter_with(&mut fixture, &|fixture| {
        fixture.type_text("2.5");
    });
    assert_eq!((opacity_of(&answered), alerts.get()), (Some(25.0), 0), "a typed point is ignored");

    let (mut fixture, answered, alerts) = opacity_row(opacity().whole_only().refuse_typed_decimal(), "en");
    fixture.settle();
    enter_with(&mut fixture, &|fixture| {
        fixture.frame(vec![egui::Event::Paste("20.5".into())]);
    });
    assert_eq!((alerts.get(), answered.borrow().is_none()), (1, true), "a pasted fraction raises the alert");
    fixture.key(Key::Enter, Modifiers::NONE).settle();
    assert_eq!(opacity_of(&answered), Some(21.0), "and the next Enter answers it rounded");
}

// An inline range row takes no typed "." when it refuses one: 1.5 is 15. Without the option it rounds to 2.
#[trial]
fn an_inline_range_row_refuses_a_typed_decimal() {
    let row = || Param::new("bend", "Bend", ParamKind::range(-100.0, 100.0, 50.0, Default::default())).decimals(0).step(1.0);
    for (row, expected) in [(row().refuse_typed_decimal(), 15.0), (row(), 2.0)] {
        let (mut fixture, answered, _) = opacity_row(row, "en");
        fixture.settle();
        let field = fixture.by_role(Role::SPIN_BUTTON).into_iter().next().expect("the row's number field");
        fixture.click(&field).settle();
        fixture.key(Key::A, Modifiers::COMMAND).type_text("1.5");
        fixture.key(Key::Enter, Modifiers::NONE).settle();
        assert_eq!(answered.borrow().as_ref().and_then(|fields| fields.number("bend")), Some(expected));
    }
}

// Shift+Enter in a row's field confirms the dialog with the typed value.
#[trial]
fn shift_enter_in_a_row_answers_ok() {
    let (mut fixture, answered) = single_row(Param::new("notes", "Notes", ParamKind::text("")));
    fixture.settle();
    let field = fixture.by_label("Notes").expect("the notes row has a field");
    fixture.click(&field).settle();
    fixture.type_text("a");
    fixture.key(Key::Enter, Modifiers::SHIFT).settle();
    assert_eq!(answered.borrow().as_ref().and_then(|fields| fields.text("notes").map(str::to_owned)).as_deref(), Some("a"));
}

// Enter in an open select picks the highlighted option; it does not answer OK, and the dialog stays open with the pick.
#[trial]
fn an_open_select_takes_enter_and_the_dialog_stays_open() {
    let options = vec![("spin".to_owned(), Label::from("Spin")), ("zoom".to_owned(), Label::from("Zoom"))];
    let (mut fixture, answered) = single_row(Param::new("method", "Method", ParamKind::choice(options, None)));
    fixture.settle();
    let select = fixture.by_label("Method").expect("the method row has a select");
    fixture.click(&select).settle();
    fixture.key(Key::ArrowDown, Modifiers::NONE).settle();
    fixture.key(Key::Enter, Modifiers::NONE).settle();
    assert!(answered.borrow().is_none(), "Enter in the open select does not answer OK");
    assert!(fixture.by_label("Row").is_some(), "the dialog stays open");
    let ok = fixture.by_label("OK").expect("the footer has OK");
    fixture.click(&ok).settle();
    assert_eq!(answered.borrow().as_ref().and_then(|fields| fields.text("method").map(str::to_owned)).as_deref(), Some("zoom"), "the pick stood");
}

// A dialog that previews lists its Preview box as the `preview` field, and the field sets it; one that does not
// preview refuses the field as unknown.
#[trial]
fn a_previewing_dialog_takes_preview_as_a_field() {
    let (host, twice) = (Rc::new(RefCell::new(DialogHost::new())), Rc::new(Cell::new(false)));
    let mut fixture = host_fixture(&host, &twice);
    let ctx = fixture.ctx().clone();
    let id = host.borrow_mut().open(HostedParamDialog::new(&ctx, "blur", DialogFields::new(), |fields| blur(fields).previews(true)));
    fixture.idle(4);
    let preview = |host: &Rc<RefCell<DialogHost>>| {
        host.borrow()
            .open_dialogs()
            .into_iter()
            .find(|dialog| dialog.id == id)
            .and_then(|dialog| dialog.fields)
            .map(|fields| fields["preview"].clone())
    };
    assert_eq!(preview(&host), Some(json!(true)), "the box lists as on");
    assert_eq!(host.borrow_mut().set_json_field(&ctx, id, "preview", json!(false)), Ok(()));
    assert_eq!(on_dialog(&host, |dialog| dialog.is_previewing()), Some(false), "the field turned the preview off");
    assert_eq!(preview(&host), Some(json!(false)));

    let plain = host.borrow_mut().open(HostedParamDialog::new(&ctx, "sharpen", DialogFields::new(), sharpen));
    fixture.idle(4);
    let refused = host.borrow_mut().set_json_field(&ctx, plain, "preview", json!(true));
    assert!(refused.is_err(), "a dialog that does not preview has no preview field: {refused:?}");
}

// A refusal the host keeps turns OK off with its reason and survives a changed value until the host withdraws it.
#[trial]
fn a_host_refusal_keeps_ok_off_until_a_value_changes() {
    let (host, twice) = (Rc::new(RefCell::new(DialogHost::new())), Rc::new(Cell::new(false)));
    let mut fixture = host_fixture(&host, &twice);
    host.borrow_mut().open(HostedParamDialog::new(fixture.ctx(), "blur", DialogFields::new(), blur));
    fixture.idle(6);
    let ok_off = |fixture: &Fixture| {
        let ok = fixture.by_label("OK").expect("the OK button");
        fixture.tree().is_disabled_key(ok.node)
    };
    on_dialog(&host, |dialog| dialog.refuse(Some(Label::from(REFUSED))));
    fixture.idle(4);
    assert!(ok_off(&fixture), "the refusal turns OK off");
    assert!(fixture.by_label(REFUSED).is_some(), "the reason shows under the rows");
    assert_eq!(host.borrow().held_state(dialog_id("blur")), Some(HeldOk::Refused(Label::from(REFUSED))));

    let smooth = fixture.by_label("Smooth").expect("the smooth row has a check box");
    fixture.click(&smooth).idle(4);
    assert!(ok_off(&fixture), "a changed value does not lift the refusal the host keeps");
    assert!(fixture.by_label(REFUSED).is_some(), "and the reason stays");

    on_dialog(&host, |dialog| dialog.refuse(None));
    fixture.idle(4);
    assert!(!ok_off(&fixture), "the host withdrew the refusal");
    assert!(fixture.by_label(REFUSED).is_none());
}

/// [`blur`] with each slider under its number field.
fn stacked_blur(fields: &mut DialogFields) -> ParamDialog<'_> {
    blur(fields).layout(ParamLayout::Stacked)
}

// A refusal of one field shows its reason under that field, before the next row, and holds OK off until the host
// withdraws it.
#[trial]
fn a_field_refusal_shows_under_its_field_and_keeps_ok_off() {
    field_refusal(blur);
}

// The same in a dialog whose sliders stand under their number fields: the reason is under the slider.
#[trial]
fn a_field_refusal_shows_under_a_stacked_slider() {
    field_refusal(stacked_blur);
}

fn field_refusal(build: fn(&mut DialogFields) -> ParamDialog<'_>) {
    let (host, twice) = (Rc::new(RefCell::new(DialogHost::new())), Rc::new(Cell::new(false)));
    let mut fixture = host_fixture(&host, &twice);
    host.borrow_mut().open(HostedParamDialog::new(fixture.ctx(), "blur", DialogFields::new(), build));
    fixture.idle(6);
    let ok_off = |fixture: &Fixture| {
        let ok = fixture.by_label("OK").expect("the OK button");
        fixture.tree().is_disabled_key(ok.node)
    };
    on_dialog(&host, |dialog| dialog.refuse_field("radius", Some(Label::from(REFUSED))));
    fixture.idle(4);
    assert!(ok_off(&fixture), "the field's refusal turns OK off");
    let reason = fixture.by_label(REFUSED).expect("the reason shows");
    let radius = fixture.by_label("Radius").expect("the radius row");
    let smooth = fixture.by_label("Smooth").expect("the smooth row");
    let slider = *fixture.by_role(Role::SLIDER).first().expect("the radius row's slider");
    for control in [&radius, &slider] {
        let (reason, control) = (reason.rect, control.rect);
        assert!(reason.top() >= control.bottom() - 0.5, "the reason stands under the refused field: {reason:?} {control:?}");
    }
    assert!(reason.rect.bottom() <= smooth.rect.top() + 0.5, "before the next row: {:?} {:?}", reason.rect, smooth.rect);

    on_dialog(&host, |dialog| dialog.refuse_field("radius", None));
    fixture.idle(4);
    assert!(!ok_off(&fixture), "the host withdrew the refusal");
    assert!(fixture.by_label(REFUSED).is_none());
}

/// A dialog whose Show Grid row stands in the footer.
fn gridded(fields: &mut DialogFields) -> ParamDialog<'_> {
    ParamDialog::new("grid", "Grid", footer_params()).values(Bind::bound(fields))
}

/// The rows of [`gridded`].
fn footer_params() -> Vec<Param> {
    vec![
        Param::new("radius", "Radius", ParamKind::range(0.0, 100.0, 10.0, Default::default())),
        Param::new("grid", "Show Grid", ParamKind::bool(false)).in_footer("Hide Grid"),
    ]
}

// A footer row is a footer button: a press flips its value and the dialog stays open, its label follows, automation
// sets the value, the remembered values leave it out, and the rows draw no body row for it.
#[trial]
fn a_footer_row_flips_its_value_and_automation_sets_it() {
    let (host, twice) = (Rc::new(RefCell::new(DialogHost::new())), Rc::new(Cell::new(false)));
    let mut fixture = host_fixture(&host, &twice);
    let ctx = fixture.ctx().clone();
    let id = host.borrow_mut().open(HostedParamDialog::new(&ctx, "grid", DialogFields::new(), gridded));
    fixture.idle(6);
    let grid = || on_dialog(&host, |dialog| dialog.fields().bool("grid")).flatten();
    assert_eq!(grid(), Some(false));
    assert!(!fixture.by_role(Role::CHECK_BOX).iter().any(|target| fixture.tree().name_of(target.node) == Some("Show Grid")), "no body row");

    let button = fixture.by_label("Show Grid").expect("the footer has the row's button");
    fixture.click(&button).idle(6);
    assert_eq!(grid(), Some(true), "the press flips the value");
    assert!(host.borrow().is_open::<HostedParamDialog>(), "the dialog stays open");
    assert!(fixture.by_label("Hide Grid").is_some(), "the label follows the value");

    assert_eq!(host.borrow_mut().set_json_field(&ctx, id, "grid", json!(false)), Ok(()));
    assert_eq!(grid(), Some(false), "automation sets it");
    let fields = on_dialog(&host, |dialog| dialog.fields().clone()).expect("open");
    assert!(!ParamDialog::remembered(&footer_params(), &fields).contains("grid"), "the footer key is not remembered");
}

#[trial]
fn a_footer_toggle_takes_input_only_while_all_its_conditions_hold() {
    let (host, twice) = (Rc::new(RefCell::new(DialogHost::new())), Rc::new(Cell::new(false)));
    let mut fixture = host_fixture(&host, &twice);
    let ctx = fixture.ctx().clone();
    fn build(fields: &mut DialogFields) -> ParamDialog<'_> {
        let rows = vec![
            Param::new("custom", "Custom", ParamKind::bool(false)),
            Param::new("advanced", "Advanced", ParamKind::bool(false)),
            Param::new("show-grid-control", "Show Grid Control", ParamKind::bool(true)),
            Param::new("hidden-toggle", "Hidden Toggle", ParamKind::bool(false)).shown(false).in_footer("Still Hidden"),
            Param::new("grid", "Show Grid", ParamKind::bool(false))
                .enabled_when("custom", true)
                .and_enabled_when_in("advanced", [true])
                .visible_when("show-grid-control", true)
                .on_change(|fields| fields.set("grid-changed", true))
                .in_footer("Hide Grid"),
        ];
        ParamDialog::new("conditional-grid", "Grid", rows).values(Bind::bound(fields))
    }
    let id = host.borrow_mut().open(HostedParamDialog::new(&ctx, "conditional-grid", DialogFields::new(), build));
    let grid = || on_dialog(&host, |dialog| dialog.fields().bool("grid")).flatten();
    fixture.idle(6);
    assert!(fixture.by_label("Hidden Toggle").is_none());
    assert_eq!(host.borrow_mut().set_json_field(&ctx, id, "custom", json!(true)), Ok(()));
    fixture.idle(6);
    let button = fixture.by_label("Show Grid").expect("the footer button stays visible");
    assert!(fixture.tree().is_disabled_key(button.node));
    fixture.click(&button).idle(6);
    assert_ne!(grid(), Some(true), "a disabled footer button does not flip the value");
    assert!(host.borrow_mut().set_json_field(&ctx, id, "grid", json!(true)).is_err());

    assert_eq!(host.borrow_mut().set_json_field(&ctx, id, "advanced", json!(true)), Ok(()));
    fixture.idle(6);
    let button = fixture.by_label("Show Grid").expect("the footer button");
    assert!(!fixture.tree().is_disabled_key(button.node));
    fixture.press(&button).release(&button);
    assert_ne!(grid(), Some(true), "the flip waits for the next pass");
    assert_eq!(host.borrow_mut().set_json_field(&ctx, id, "advanced", json!(false)), Ok(()));
    fixture.idle(6);
    assert_ne!(grid(), Some(true), "a queued flip is dropped once its condition no longer holds");

    assert_eq!(host.borrow_mut().set_json_field(&ctx, id, "advanced", json!(true)), Ok(()));
    fixture.settle();
    let button = fixture.by_label("Show Grid").expect("the footer button is visible");
    fixture.press(&button).release(&button);
    assert_ne!(grid(), Some(true), "the flip waits for the next pass");
    assert_eq!(host.borrow_mut().set_json_field(&ctx, id, "show-grid-control", json!(false)), Ok(()));
    fixture.settle();
    assert_ne!(grid(), Some(true), "a queued flip is dropped when its footer button becomes hidden");
    assert!(fixture.by_label("Show Grid").is_none());
    assert_eq!(host.borrow_mut().set_json_field(&ctx, id, "show-grid-control", json!(true)), Ok(()));
    fixture.idle(6);
    let button = fixture.by_label("Show Grid").expect("the footer button is enabled again");
    fixture.click(&button).idle(6);
    assert_eq!(grid(), Some(true));
    assert_eq!(on_dialog(&host, |dialog| dialog.fields().bool("grid-changed")).flatten(), Some(true));
    assert!(fixture.by_label("Hide Grid").is_some());
}

#[trial]
fn a_queued_footer_press_follows_its_dialog_when_the_stack_changes() {
    let (host, twice) = (Rc::new(RefCell::new(DialogHost::new())), Rc::new(Cell::new(false)));
    let mut fixture = host_fixture(&host, &twice);
    let ctx = fixture.ctx().clone();
    let lower = host.borrow_mut().open(HostedParamDialog::new(&ctx, "grid", DialogFields::new(), gridded).instance("lower"));
    let top = host.borrow_mut().open(HostedParamDialog::new(&ctx, "grid", DialogFields::new(), gridded).instance("top"));
    fixture.idle(6);
    let top_button = fixture.by_label("Show Grid").expect("the top dialog's toggle");
    fixture.press(&top_button).release(&top_button);
    assert!(host.borrow_mut().cancel_by_id(&ctx, lower));
    let new = host.borrow_mut().open(HostedParamDialog::new(&ctx, "grid", DialogFields::new(), gridded).instance("new"));
    fixture.idle(6);
    let grid = |id| host.borrow().get_by_id::<HostedParamDialog>(id).and_then(|dialog| dialog.fields().bool("grid"));
    assert_eq!(grid(top), Some(true), "the press follows the original dialog");
    assert_eq!(grid(new), Some(false), "the new dialog does not inherit the press");
}

#[trial]
fn a_replacement_footer_button_keeps_its_own_enablement() {
    let mut fixture = Fixture::new(|ui| {
        ParamDialog::new("custom-footer", "Custom Footer", footer_params())
            .shaped(|dialog| {
                dialog.buttons([
                    FooterButton::new("OK", DialogRole::Accept),
                    FooterButton::new("Cancel", DialogRole::Cancel),
                    FooterButton::new("Unavailable", DialogRole::Other).enabled(false),
                ])
            })
            .show(ui);
    });
    fixture.settle();
    let replacement = fixture.by_label("Unavailable").expect("the caller's replacement button");
    assert!(fixture.tree().is_disabled_key(replacement.node));
    assert!(fixture.by_label("Show Grid").is_none());

    let mut fixture = Fixture::new(|ui| {
        ParamDialog::new("custom-footer", "Custom Footer", footer_params())
            .ok_enabled(false)
            .shaped(|dialog| {
                dialog.buttons([
                    FooterButton::new("OK", DialogRole::Accept),
                    FooterButton::new("Cancel", DialogRole::Cancel),
                    FooterButton::new("Replacement", DialogRole::Accept),
                ])
            })
            .show(ui);
    });
    fixture.settle();
    let ok = fixture.by_label("OK").expect("the OK button");
    assert!(fixture.tree().is_disabled_key(ok.node));
    let replacement = fixture.by_label("Replacement").expect("the caller's replacement button");
    assert!(!fixture.tree().is_disabled_key(replacement.node));

    let mut fixture = Fixture::new(|ui| {
        ParamDialog::new("custom-footer", "Custom Footer", footer_params())
            .ok_enabled(false)
            .extra_buttons(vec![("copy".to_owned(), FooterButton::new("Copy", DialogRole::Accept))])
            .shaped(|dialog| {
                dialog.buttons([
                    FooterButton::new("OK", DialogRole::Accept),
                    FooterButton::new("Cancel", DialogRole::Cancel),
                    FooterButton::new("Replacement", DialogRole::Accept).stays_open(true),
                ])
            })
            .show(ui);
    });
    fixture.settle();
    let replacement = fixture.by_label("Replacement").expect("the replacement of the Accept extra");
    assert!(!fixture.tree().is_disabled_key(replacement.node), "a replaced Accept extra keeps the replacement's enablement");
}

// The presets row lists the presets; a pick writes the preset's values as one edit, and a value edited after it
// leaves the values matching no preset.
#[trial]
fn a_preset_row_fills_the_values_and_names_new_presets() {
    let (host, twice) = (Rc::new(RefCell::new(DialogHost::new())), Rc::new(Cell::new(false)));
    let mut fixture = host_fixture(&host, &twice);
    let ctx = fixture.ctx().clone();
    let id = host.borrow_mut().open(HostedParamDialog::new(&ctx, "blur", DialogFields::new(), blur));
    let rows = vec![PresetRow::item("soft".to_owned(), "Soft", 0), PresetRow::item("hard".to_owned(), "Hard", 0)];
    let values =
        vec![("soft".to_owned(), DialogFields::from_pairs([("radius", 2.0)])), ("hard".to_owned(), DialogFields::from_pairs([("radius", 60.0)]))];
    on_dialog(&host, |dialog| dialog.set_presets(rows, values, vec!["soft".to_owned()]));
    fixture.idle(6);
    let preset = |host: &Rc<RefCell<DialogHost>>| {
        host.borrow()
            .open_dialogs()
            .into_iter()
            .find(|dialog| dialog.id == id)
            .and_then(|dialog| dialog.fields)
            .map(|fields| fields["preset"].clone())
    };
    let picker = fixture.by_label("Preset").expect("the dialog has a presets row");
    fixture.click(&picker).idle(4);
    let hard = fixture.by_label("Hard").expect("the picker lists the preset");
    fixture.click(&hard).idle(6);
    assert_eq!(on_dialog(&host, |dialog| dialog.fields().number("radius")).flatten(), Some(60.0), "the pick wrote the preset's values");
    assert_eq!(preset(&host), Some(json!("hard")), "the values are the preset's");

    assert_eq!(host.borrow_mut().set_json_field(&ctx, id, "radius", json!(5)), Ok(()));
    fixture.idle(4);
    assert_eq!(preset(&host), Some(json!(null)), "after an edit the values are no preset's");
    assert!(on_dialog(&host, HostedParamDialog::take_preset_events).is_some_and(|events| events.is_empty()), "a pick reports no edit of the presets");
}

// Rename… and Delete in the menu of a row of the open preset list report that preset by its key, and a listed name is
// refused. Both are grayed for a group.
#[trial]
fn the_open_preset_list_renames_and_deletes_a_saved_preset() {
    let run = |act: fn(&mut Fixture)| {
        let (host, twice) = (Rc::new(RefCell::new(DialogHost::new())), Rc::new(Cell::new(false)));
        let mut fixture = host_fixture(&host, &twice);
        let ctx = fixture.ctx().clone();
        host.borrow_mut().open(HostedParamDialog::new(&ctx, "blur", DialogFields::new(), blur));
        let rows = vec![
            PresetRow::item("soft".to_owned(), "Soft", 0),
            PresetRow::item("hard".to_owned(), "Hard", 0),
            PresetRow::group("group-1".to_owned(), "Nature", 0),
        ];
        on_dialog(&host, |dialog| dialog.set_presets(rows, Vec::new(), vec!["soft".to_owned()]));
        fixture.idle(6);
        open_list(&mut fixture, "Preset");
        act(&mut fixture);
        on_dialog(&host, HostedParamDialog::take_preset_events).expect("the dialog is open")
    };
    let renamed = run(|fixture| rename(fixture, "Hard", "Rough"));
    assert!(matches!(renamed.as_slice(), [NamedPresetEvent::Rename { key, text, .. }] if key == "hard" && text == "Rough"), "{renamed:?}");
    let taken = run(|fixture| rename(fixture, "Hard", "SOFT"));
    assert!(taken.is_empty(), "{taken:?}");
    let deleted = run(|fixture| delete(fixture, "Hard"));
    assert!(matches!(deleted.as_slice(), [NamedPresetEvent::Delete(key)] if key == "hard"), "{deleted:?}");
    let of_group = run(|fixture| {
        open_row_menu(fixture, "Nature");
        for name in ["Rename Group…", "Delete Group"] {
            let item = fixture.by_label(name).expect("the item of the group's menu");
            assert!(fixture.tree().is_disabled_key(item.node), "{name}");
        }
    });
    assert!(of_group.is_empty(), "{of_group:?}");
}

// The heading of a group in the preset list is no preset's name: a preset takes it from the open list, from the Rename
// prompt and from New…. The name of another preset is refused in all three.
#[trial]
fn a_preset_can_take_the_name_of_a_group_in_the_list() {
    let taken_reason = PresetWords::default().name_taken;
    for way in ["open list", "rename prompt", "new prompt"] {
        for (preset, typed, filed) in [("Proof", "PROOF", true), ("Hard", "Nature", true), ("Hard", "Proof", false)] {
            // A new preset named PROOF has the name of the preset Proof, not only that of the group.
            let filed = filed && (way, typed) != ("new prompt", "PROOF");
            let case = format!("{way}: {preset} to {typed}");
            let (host, twice) = (Rc::new(RefCell::new(DialogHost::new())), Rc::new(Cell::new(false)));
            let mut fixture = host_fixture(&host, &twice);
            let ctx = fixture.ctx().clone();
            let of = |name: &str| DialogFields::from_pairs([("radius", if name == "Proof" { 2.0 } else { 60.0 })]);
            host.borrow_mut().open(HostedParamDialog::new(&ctx, "blur", of(preset), blur));
            let rows = vec![
                PresetRow::item("Proof".to_owned(), "Proof", 0),
                PresetRow::item("Hard".to_owned(), "Hard", 0),
                PresetRow::group("group-1".to_owned(), "PROOF", 0),
                PresetRow::group("group-2".to_owned(), "Nature", 0),
            ];
            let values = ["Proof", "Hard"].map(|name| (name.to_owned(), of(name))).to_vec();
            on_dialog(&host, |dialog| dialog.set_presets(rows, values, Vec::new()));
            fixture.idle(6);
            if way == "open list" {
                open_list(&mut fixture, "Preset");
                rename(&mut fixture, preset, typed);
            } else {
                if way == "rename prompt" {
                    let picker = fixture.by_label("Preset").expect("the preset field");
                    fixture.access(AccessActionKind::Focus, &picker).settle();
                    fixture.key(Key::F2, Modifiers::NONE).settle();
                } else {
                    let new = fixture.by_label("New…").expect("the button after the preset list");
                    fixture.click(&new).settle();
                }
                fixture.type_text(typed).settle();
                fixture.key(Key::Enter, Modifiers::NONE).settle();
            }

            let refused = fixture.texts().iter().any(|run| run.text == taken_reason.as_str());
            assert_eq!(refused, !filed, "{case}");
            let events = on_dialog(&host, HostedParamDialog::take_preset_events).expect("the dialog is open");
            let name = match events.as_slice() {
                [NamedPresetEvent::Rename { key, text, .. }] if way != "new prompt" && key == preset => Some(text.as_str()),
                [NamedPresetEvent::Create { name, .. }] if way == "new prompt" => Some(name.as_str()),
                [] => None,
                other => panic!("{case}: {other:?}"),
            };
            assert_eq!(name, filed.then_some(typed), "{case}");
        }
    }
}

// A preset saved before its rows took fewer decimals applies as the rows show it, from the picker or by automation,
// and the values still count as that preset's.
#[trial]
fn a_preset_number_applies_at_its_rows_decimals() {
    for picked in [true, false] {
        let (host, twice) = (Rc::new(RefCell::new(DialogHost::new())), Rc::new(Cell::new(false)));
        let mut fixture = host_fixture(&host, &twice);
        let ctx = fixture.ctx().clone();
        let id = host.borrow_mut().open(HostedParamDialog::new(&ctx, "radius", DialogFields::new(), |fields| radius_dialog(fields, true)));
        let older = DialogFields::from_pairs([("radius", 6.687), ("amount", 12.3456), ("detail", 7.68)]);
        let rows = vec![PresetRow::item("older".to_owned(), "Older", 0)];
        on_dialog(&host, |dialog| dialog.set_presets(rows, vec![("older".to_owned(), older)], Vec::new()));
        fixture.idle(6);
        if picked {
            let picker = fixture.by_label("Preset").expect("the dialog has a presets row");
            fixture.click(&picker).idle(4);
            let older = fixture.by_label("Older").expect("the picker lists the preset");
            fixture.click(&older).idle(6);
        } else {
            assert_eq!(host.borrow_mut().set_json_field(&ctx, id, "preset", json!("older")), Ok(()));
            fixture.idle(4);
        }
        let fields = on_dialog(&host, |dialog| dialog.fields().clone()).expect("the dialog is open");
        assert_eq!(fields.number("radius"), Some(7.0), "picked: {picked}");
        assert_eq!(fields.number("amount"), Some(12.35), "picked: {picked}");
        assert_eq!(fields.number("detail"), Some(7.68), "picked: {picked}: a truncated readout keeps the preset's value");
        let preset =
            host.borrow().open_dialogs().into_iter().find(|dialog| dialog.id == id).and_then(|dialog| dialog.fields).map(|f| f["preset"].clone());
        assert_eq!(preset, Some(json!("older")), "picked: {picked}: the values are the preset's");
    }
}

// The current preset is the one whose saved values the dialog holds, else one it holds once applied at the rows'
// decimals. A value the app binds is held as bound, so it is no preset's that only rounds to it.
#[trial]
fn the_current_preset_follows_the_rows_decimals() {
    let current = |host: &Rc<RefCell<DialogHost>>, id| {
        host.borrow().open_dialogs().into_iter().find(|dialog| dialog.id == id).and_then(|dialog| dialog.fields).map(|f| f["preset"].clone())
    };
    let presets = |radii: &[(&str, f64)]| {
        let rows = radii.iter().map(|(name, _)| PresetRow::item((*name).to_owned(), *name, 0)).collect::<Vec<_>>();
        let values = radii.iter().map(|(name, radius)| ((*name).to_owned(), DialogFields::from_pairs([("radius", *radius)]))).collect();
        (rows, values)
    };
    let (host, twice) = (Rc::new(RefCell::new(DialogHost::new())), Rc::new(Cell::new(false)));
    let mut fixture = host_fixture(&host, &twice);
    let ctx = fixture.ctx().clone();
    let bound = DialogFields::from_pairs([("radius", 7.0)]);
    let id = host.borrow_mut().open(HostedParamDialog::new(&ctx, "radius", bound, |fields| radius_dialog(fields, true)));
    let (rows, values) = presets(&[("near", 6.6), ("seven", 7.0)]);
    on_dialog(&host, |dialog| dialog.set_presets(rows, values, Vec::new()));
    fixture.idle(6);
    assert_eq!(current(&host, id), Some(json!("seven")), "the bound 7 is the saved values of seven");
    assert_eq!(host.borrow_mut().set_json_field(&ctx, id, "preset", json!("near")), Ok(()));
    fixture.idle(4);
    assert_eq!(on_dialog(&host, |dialog| dialog.fields().number("radius")).flatten(), Some(7.0), "near applies as the row shows it");
    assert_eq!(current(&host, id), Some(json!("near")), "the applied preset is current, though seven saved the 7 now held");
    assert_eq!(host.borrow_mut().set_json_field(&ctx, id, "preset", json!("seven")), Ok(()));
    fixture.idle(4);
    assert_eq!(current(&host, id), Some(json!("seven")));

    host.borrow_mut().close_by_id(id);
    fixture.idle(2);
    let bound = DialogFields::from_pairs([("radius", 6.6)]);
    let id = host.borrow_mut().open(HostedParamDialog::new(&ctx, "radius", bound, |fields| radius_dialog(fields, true)));
    let (rows, values) = presets(&[("near", 6.8)]);
    on_dialog(&host, |dialog| dialog.set_presets(rows, values, Vec::new()));
    fixture.idle(6);
    assert_eq!(current(&host, id), Some(json!(null)), "a bound 6.6 is not a 6.8 preset, though both show as 7");
}

// Presets that differ only in digits their rows drop hold the same values once applied: the one applied, by a pick or by
// automation, is current, also under a new name, and no other one takes its place once it is deleted. Values that
// only round to several of them, and that no apply wrote, are no preset's.
#[trial]
fn presets_that_round_alike_are_told_apart_by_the_one_applied() {
    let library = |presets: &[(&str, f64)]| {
        let rows = presets.iter().map(|(name, _)| PresetRow::item((*name).to_owned(), *name, 0)).collect::<Vec<_>>();
        let values = presets.iter().map(|(name, radius)| ((*name).to_owned(), DialogFields::from_pairs([("radius", *radius)]))).collect();
        (rows, values)
    };
    for picked in [true, false] {
        let (host, twice) = (Rc::new(RefCell::new(DialogHost::new())), Rc::new(Cell::new(false)));
        let mut fixture = host_fixture(&host, &twice);
        let ctx = fixture.ctx().clone();
        let bound = DialogFields::from_pairs([("radius", 7.0)]);
        let id = host.borrow_mut().open(HostedParamDialog::new(&ctx, "radius", bound, |fields| radius_dialog(fields, true)));
        let current = |host: &Rc<RefCell<DialogHost>>| {
            host.borrow().open_dialogs().into_iter().find(|dialog| dialog.id == id).and_then(|dialog| dialog.fields).map(|f| f["preset"].clone())
        };
        let set = |presets: &[(&str, f64)]| {
            let (rows, values) = library(presets);
            on_dialog(&host, |dialog| dialog.set_presets(rows, values, Vec::new()));
        };
        set(&[("First", 6.687), ("Second", 7.2)]);
        fixture.idle(6);
        assert_eq!(current(&host), Some(json!(null)), "picked: {picked}: both presets round to the 7 held");
        if picked {
            let picker = fixture.by_label("Preset").expect("the dialog has a presets row");
            fixture.click(&picker).idle(4);
            let second = fixture.by_label("Second").expect("the picker lists the preset");
            fixture.click(&second).idle(6);
        } else {
            assert_eq!(host.borrow_mut().set_json_field(&ctx, id, "preset", json!("Second")), Ok(()));
            fixture.idle(4);
        }
        assert_eq!(current(&host), Some(json!("Second")), "picked: {picked}");
        set(&[("First", 6.687), ("Renamed", 7.2)]);
        fixture.idle(4);
        assert_eq!(current(&host), Some(json!("Renamed")), "picked: {picked}: the applied preset keeps its place");
        set(&[("First", 6.687)]);
        fixture.idle(4);
        assert_eq!(current(&host), Some(json!(null)), "picked: {picked}: the applied preset is deleted");
    }
}

// A Save as New the host does not store leaves the preset applied last current, though other presets round to the
// values held; once the host stores the new preset it is made of the held values and takes its place.
#[trial]
fn a_refused_save_as_new_keeps_the_applied_preset_current() {
    let (host, twice) = (Rc::new(RefCell::new(DialogHost::new())), Rc::new(Cell::new(false)));
    let mut fixture = host_fixture(&host, &twice);
    let ctx = fixture.ctx().clone();
    let bound = DialogFields::from_pairs([("radius", 7.0)]);
    let id = host.borrow_mut().open(HostedParamDialog::new(&ctx, "radius", bound, |fields| radius_dialog(fields, true)));
    let current = |host: &Rc<RefCell<DialogHost>>| {
        host.borrow().open_dialogs().into_iter().find(|dialog| dialog.id == id).and_then(|dialog| dialog.fields).map(|f| f["preset"].clone())
    };
    let set = |presets: &[(&str, f64)]| {
        let rows = presets.iter().map(|(name, _)| PresetRow::item((*name).to_owned(), *name, 0)).collect::<Vec<_>>();
        let values = presets.iter().map(|(name, radius)| ((*name).to_owned(), DialogFields::from_pairs([("radius", *radius)]))).collect();
        on_dialog(&host, |dialog| dialog.set_presets(rows, values, Vec::new()));
    };
    set(&[("First", 6.8), ("Second", 7.2)]);
    fixture.idle(6);
    assert_eq!(host.borrow_mut().set_json_field(&ctx, id, "preset", json!("First")), Ok(()));
    fixture.idle(4);
    assert_eq!(current(&host), Some(json!("First")));

    let new = fixture.by_label("New…").expect("the presets row's New…");
    fixture.click(&new).idle(4);
    fixture.type_text("Mine").idle(2);
    fixture.key(Key::Enter, Modifiers::NONE).idle(6);
    let events = on_dialog(&host, |dialog| dialog.take_preset_events()).expect("the dialog is open");
    assert!(matches!(events.as_slice(), [NamedPresetEvent::Create { name, .. }] if name == "Mine"), "{events:?}");
    fixture.idle(4);
    assert_eq!(current(&host), Some(json!("First")), "the host stored nothing, so the applied preset is still current");

    set(&[("First", 6.8), ("Second", 7.2), ("Mine", 7.0)]);
    fixture.idle(4);
    assert_eq!(current(&host), Some(json!("Mine")), "the stored preset is made of the held values");
    set(&[("First", 6.8), ("Second", 7.2)]);
    fixture.idle(4);
    assert_eq!(current(&host), Some(json!(null)), "the applied preset is not current again once the new one is gone");
}

// A remembered number stored at its row's decimals is read as a preset's before the dialog's first pass.
#[trial]
fn a_remembered_number_matches_its_preset_before_the_first_pass() {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let shown = Rc::clone(&host);
    let mut fixture = Fixture::new(move |ui| {
        let mut host = shown.borrow_mut();
        host.run(ui);
        if let Some(DialogResult::Ok(result)) = host.take_keyed::<HostedParamDialog>().map(|(result, _)| result) {
            result.remember(ui.ctx());
        }
    });
    let ctx = fixture.ctx().clone();
    host.borrow_mut().open(HostedParamDialog::new(&ctx, "radius", DialogFields::new(), |fields| radius_dialog(fields, false)));
    fixture.idle(4);
    host.borrow_mut().set_json_field(&ctx, dialog_id("radius"), "radius", json!(6.687)).expect("the older row takes a fraction");
    assert!(host.borrow_mut().confirm::<HostedParamDialog>(&ctx), "OK answers");
    fixture.idle(2);

    let id = host.borrow_mut().open(HostedParamDialog::new(&ctx, "radius", DialogFields::new(), |fields| radius_dialog(fields, true)));
    let rows = vec![PresetRow::item("older".to_owned(), "Older", 0)];
    on_dialog(&host, |dialog| dialog.set_presets(rows, vec![("older".to_owned(), DialogFields::from_pairs([("radius", 6.687)]))], Vec::new()));
    let read = host.borrow().open_dialogs().into_iter().find(|dialog| dialog.id == id).and_then(|dialog| dialog.fields);
    assert_eq!(read.map(|fields| fields["preset"].clone()), Some(json!("older")));
}

/// A Blur dialog that keeps its values for the run.
fn run_only(fields: &mut DialogFields) -> ParamDialog<'_> {
    blur(fields).remember(SaveKey::new("trial.run-only")).remember_for(Lifetime::Run)
}

// A dialog that remembers for the run reopens with the values the app stored after its command, and nothing reaches
// the saved tier.
#[trial]
fn a_run_only_remember_reopens_with_its_values_and_stores_nothing() {
    let (host, twice) = (Rc::new(RefCell::new(DialogHost::new())), Rc::new(Cell::new(false)));
    let mut fixture = host_fixture(&host, &twice);
    let ctx = fixture.ctx().clone();
    let id = host.borrow_mut().open(HostedParamDialog::new(&ctx, "blur", DialogFields::new(), run_only));
    fixture.idle(4);
    host.borrow_mut().set_json_field(&ctx, id, "radius", json!(33.0)).expect("the radius row takes a number");
    assert!(host.borrow_mut().confirm::<HostedParamDialog>(&ctx), "OK answers");
    let result = host.borrow_mut().take_keyed::<HostedParamDialog>().map(|(result, _)| result).and_then(DialogResult::ok).expect("the answer");
    result.remember(&ctx);
    fixture.idle(2);

    host.borrow_mut().open(HostedParamDialog::new(&ctx, "blur", DialogFields::new(), run_only));
    fixture.idle(4);
    assert_eq!(on_dialog(&host, |dialog| dialog.fields().number("radius")).flatten(), Some(33.0), "the run's values come back");
    assert_eq!(saved_value::<Option<DialogFields>>(&ctx, &SaveKey::new("trial.run-only")), None, "a run-only value never reaches the saved tier");
}

// A host's reset restores the opening values with `reset_to` over them, keeps the dialog open and answers false for an
// unknown id. Whether it can reset compares with that target: values that opened off it can be reset, and none at it. A
// reset of values that are at the target answers true and changes nothing.
#[trial]
fn a_hosted_dialogs_reset_through_the_host_restores_the_opening_values() {
    let (host, twice) = (Rc::new(RefCell::new(DialogHost::new())), Rc::new(Cell::new(false)));
    let mut fixture = host_fixture(&host, &twice);
    let ctx = fixture.ctx().clone();
    let id = host.borrow_mut().open(HostedParamDialog::new(&ctx, "blur", DialogFields::new(), |fields| {
        blur(fields).reset_to(DialogFields::from_pairs([("smooth", true)]))
    }));
    fixture.idle(6);
    assert!(host.borrow().can_reset_by_id(id), "Smooth opened off its reset target");
    host.borrow_mut().set_json_field(&ctx, id, "radius", json!(60.0)).expect("the radius row takes a number");
    assert!(host.borrow().can_reset_by_id(id), "an edit can be reset");
    assert!(host.borrow_mut().reset_by_id(&ctx, id), "the reset happened");
    fixture.idle(4);
    let fields = on_dialog(&host, |dialog| dialog.fields().clone()).expect("the dialog stays open");
    assert_eq!((fields.number("radius"), fields.bool("smooth")), (Some(10.0), Some(true)), "the opening values with reset_to over them");
    assert!(!host.borrow().can_reset_by_id(id), "at the reset target there is nothing to reset");
    assert!(host.borrow_mut().reset_by_id(&ctx, id), "the dialog has a Reset there too");
    fixture.idle(4);
    assert_eq!(on_dialog(&host, |dialog| dialog.fields().clone()), Some(fields), "which changes no value");
    assert!(!host.borrow_mut().reset_by_id(&ctx, dialog_id("unknown")), "an unknown id answers false");
}

// A host's reset of a dialog whose footer never shows Reset answers false and changes no value: a read-only dialog, and
// one whose Cancel stays Cancel while Alt is held. With a Reset button, such a dialog has a Reset.
#[trial]
fn a_dialog_without_a_reset_keeps_its_values_when_the_host_resets_it() {
    for (read_only, alt_resets, button, resets) in
        [(true, true, true, false), (false, false, false, false), (false, false, true, true), (false, true, false, true)]
    {
        let case = format!("read-only: {read_only}, Alt: {alt_resets}, button: {button}");
        let (host, twice) = (Rc::new(RefCell::new(DialogHost::new())), Rc::new(Cell::new(false)));
        let mut fixture = host_fixture(&host, &twice);
        let ctx = fixture.ctx().clone();
        let id = host.borrow_mut().open(HostedParamDialog::new(&ctx, "blur", DialogFields::new(), move |fields| {
            let dialog = blur(fields).reset_to(DialogFields::from_pairs([("smooth", true)]));
            dialog.read_only(read_only).alt_resets(alt_resets).reset_button(button)
        }));
        fixture.idle(6);
        assert_eq!(host.borrow().can_reset_by_id(id), resets, "{case}: Smooth opened off its reset target");
        assert_eq!(host.borrow_mut().reset_by_id(&ctx, id), resets, "{case}");
        fixture.idle(4);
        let smooth = on_dialog(&host, |dialog| dialog.fields().bool("smooth")).expect("the dialog stays open");
        assert_eq!(smooth, Some(resets), "{case}: Smooth opens off");
    }
}

/// Escape with the focus in a form's text field, plain or masked (a password), cancels the dialog at once, typed text or
/// not, as Escape does from any other control of the dialog: the dialog's Cancel discards the field's draft with the
/// rest, so the draft does not hold Escape (production closed its Protect dialog on one Escape after typing).
#[trial]
fn escape_in_a_text_field_closes_the_form_dialog_typed_or_not() {
    for masked in [false, true] {
        for typed in ["", "secret"] {
            let open = Rc::new(Cell::new(true));
            let closed = Rc::new(Cell::new(false));
            let (shown, seen, value) = (Rc::clone(&open), Rc::clone(&closed), Rc::new(RefCell::new(String::new())));
            let mut fixture = Fixture::new(move |ui| {
                let mut is_open = shown.get();
                let mut text = value.borrow_mut();
                let out = craft_ui::patterns::form_dialogs::FormDialog::new("Protect", Bind::bound(&mut *text))
                    .opened(Bind::bound(&mut is_open))
                    .show(ui, |ui, _, text| {
                        let field = craft_ui::text::TextField::new("Type Password", Bind::bound(text));
                        let _ = if masked { field.masked() } else { field }.show(ui);
                        true
                    });
                shown.set(is_open);
                seen.set(seen.get() || out.closed.is_some());
            });
            fixture.idle(10);
            let field = fixture.by_label("Type Password").expect("the field is shown");
            fixture.click(&field).idle(2);
            fixture.type_text(typed).idle(2);
            fixture.key(Key::Escape, Modifiers::NONE).idle(6);
            assert!(closed.get() && !open.get(), "Escape in the field closes the dialog (masked {masked}, typed {typed:?})");
        }
    }
}

/// A modeless form keeps its other edits when Escape cancels an active text edit. The field keeps the focus through
/// that Escape, also where Escape otherwise takes a field's focus (`escape_leaves_fields`), so the next Escape closes
/// the window.
#[trial]
fn escape_in_a_modeless_form_restores_the_field_before_closing() {
    for leaves in [false, true] {
        let open = Rc::new(Cell::new(true));
        let value = Rc::new(RefCell::new(String::from("Original")));
        let (shown, text) = (Rc::clone(&open), Rc::clone(&value));
        let mut fixture = Fixture::new(move |ui| {
            let mut is_open = shown.get();
            let mut text = text.borrow_mut();
            craft_ui::patterns::form_dialogs::FormDialog::new("Tool", Bind::bound(&mut *text))
                .opened(Bind::bound(&mut is_open))
                .shaped(|dialog| dialog.modeless())
                .show(ui, |ui, _, text| {
                    craft_ui::text::TextField::new("Name", Bind::bound(text)).show(ui);
                    true
                });
            shown.set(is_open);
        });
        let mut root = craft_ui::runtime::env::RootEnv::new();
        root.escape_leaves_fields = leaves;
        fixture.root(root).idle(10);
        let field = fixture.by_label("Name").expect("the field is shown");
        fixture.click(&field).idle(2);
        fixture.type_text("x").idle(2);
        assert_ne!(&*value.borrow(), "Original", "leaves {leaves}: typing changed the value");
        fixture.key(Key::Escape, Modifiers::NONE).idle(2);
        assert!(open.get(), "leaves {leaves}: the first Escape leaves the window open");
        assert_eq!(&*value.borrow(), "Original", "leaves {leaves}: the field's edit is restored");
        assert!(fixture.focused().is_some(), "leaves {leaves}: the field keeps the focus");
        fixture.key(Key::Escape, Modifiers::NONE).idle(6);
        assert!(!open.get(), "leaves {leaves}: the second Escape closes the window");
    }
}

/// An empty list's message counts in the size a form measures from its content: the footer stays below what follows
/// the list, for a message on one line and for one long enough to wrap at the form's width.
#[trial]
fn an_empty_list_s_message_keeps_the_footer_below_the_body() {
    use craft_behavior::keyed;
    use craft_ui::contract::ShowCollection as _;
    use craft_ui::list::{List, ListRow};
    for message in [
        "This document has no custom properties.",
        "This document has no custom properties yet. Add one with a name and a value below, and it is saved with the document the next time you save it.",
    ] {
        let mut fixture = Fixture::new(move |ui| {
            let _ = FormDialog::own("Custom Properties").show(ui, |ui, _cx, _value: &mut String| {
                let keys: Vec<usize> = Vec::new();
                let _ = List::new("Properties").max_rows(6).empty(message).show_items(ui, &keyed(&keys, |at| *at), &mut |_, _| ListRow::new("x"));
                let _ = Button::new("After the list").show(ui);
                true
            });
        });
        fixture.idle(10);
        let text = fixture.by_label(message).expect("the empty list shows its message").rect;
        let after = fixture.by_label("After the list").expect("the button after the list").rect;
        let ok = fixture.by_label("OK").expect("the footer's OK").rect;
        assert!(above(text, after), "{message:?}: the button follows the message");
        assert!(above(after, ok), "{message:?}: the footer is below the body, not over its last control");
    }
}

/// An empty table's message adds to the width its header asks for in a form measured from its content: the table
/// stays as wide as its columns, with a short message and with none.
#[trial]
fn an_empty_table_in_a_form_keeps_its_header_s_width() {
    use craft_behavior::{ColumnKey, ColumnWidth, keyed};
    use craft_ui::contract::{ColumnSpec, ShowCollection as _};
    use craft_ui::list::ListRow;
    use craft_ui::table::Table;
    const WIDE: f32 = 520.0;
    for message in [Some("None"), None] {
        let mut fixture = Fixture::new(move |ui| {
            let _ = FormDialog::own("Fields").show(ui, |ui, _cx, _value: &mut String| {
                let keys: Vec<usize> = Vec::new();
                let columns = vec![ColumnSpec::new(ColumnKey::new("name"), "Name", ColumnWidth::Fixed(WIDE))];
                let table = Table::new("Fields", columns).max_rows(6);
                let table = match message {
                    Some(message) => table.empty(message),
                    None => table,
                };
                let _ = table.show_items(ui, &keyed(&keys, |at| *at), &mut |_, _| ListRow::new("x"));
                true
            });
        });
        fixture.idle(10);
        let table = fixture.by_label("Fields").expect("the table").rect;
        assert!(table.width() >= WIDE, "{message:?}: the empty table is {} wide, narrower than its column", table.width());
    }
}

/// The distance between the tops of a form dialog's Name and Path fields, with the dialog's row gap `gap` when given.
fn row_pitch(gap: Option<craft_ui::contract::Gap>) -> f32 {
    let fields = Rc::new(RefCell::new(DialogFields::from_pairs([("name", "Main Edit"), ("path", "/home")])));
    let mut fixture = Fixture::new(move |ui| {
        let rows = vec![Param::new("name", "Name", ParamKind::text("")), Param::new("path", "Path", ParamKind::text(""))];
        let mut held = fields.borrow_mut();
        let dialog = ParamDialog::new("frame", "Export Frame", rows).values(Bind::bound(&mut *held));
        let dialog = match gap {
            Some(gap) => dialog.row_gap(gap),
            None => dialog,
        };
        dialog.show(ui);
    });
    fixture.room(Vec2::new(1440.0, 900.0));
    fixture.settle();
    let (name, path) = (fixture.by_label("Name").expect("the name field").rect, fixture.by_label("Path").expect("the path field").rect);
    path.top() - name.top()
}

/// A dialog that asks for a looser row gap stands its rows that much further apart; without it the form's gap holds.
#[trial]
fn a_param_dialogs_row_gap_spaces_its_rows() {
    let (standard, item) = (row_pitch(None), row_pitch(Some(craft_ui::contract::Gap::Item)));
    assert!(item >= standard + 3.0, "the item gap stands the rows further apart: {item} against {standard}");
}

/// How far a form dialog's Name caption stands in from the dialog's edge, with the roomy frame margin when `roomy`.
fn caption_inset(roomy: bool) -> f32 {
    let fields = Rc::new(RefCell::new(DialogFields::from_pairs([("name", "Main Edit")])));
    let mut fixture = Fixture::new(move |ui| {
        let rows = vec![Param::new("name", "Name", ParamKind::text(""))];
        let mut held = fields.borrow_mut();
        let dialog = ParamDialog::new("frame", "Export Frame", rows).values(Bind::bound(&mut *held));
        let dialog = if roomy { dialog.shaped(|dialog| dialog.roomy(true)) } else { dialog };
        dialog.show(ui);
    });
    fixture.room(Vec2::new(1440.0, 900.0));
    fixture.settle();
    let dialog = fixture.by_role(Role::DIALOG).first().map(|d| d.rect).expect("the dialog is shown");
    let field = fixture.by_label("Name").expect("the name field").rect;
    let caption = fixture.texts().iter().find(|run| run.text == "Name").map(|run| run.rect).expect("the caption is painted");
    let _ = field;
    caption.left() - dialog.left()
}

/// A param dialog shaped roomy (`Dialog::roomy`) stands its rows the roomy margin in from its edges.
#[trial]
fn a_roomy_param_dialog_stands_its_rows_further_in() {
    let (standard, roomy) = (caption_inset(false), caption_inset(true));
    assert!(roomy >= standard + 4.0, "the roomy margin reaches the rows: {roomy} against {standard}");
}

/// The left edges of a form dialog's "Name" and "Audio File Format" captions, with `CaptionAlign::Start` set for the
/// dialog's rows when `start`.
fn caption_lefts(start: bool) -> (f32, f32) {
    let fields = Rc::new(RefCell::new(DialogFields::from_pairs([("name", "Main Edit"), ("format", "wav")])));
    let mut fixture = Fixture::new(move |ui| {
        let rows = vec![Param::new("name", "Name", ParamKind::text("")), Param::new("format", "Audio File Format", ParamKind::text(""))];
        let mut held = fields.borrow_mut();
        let dialog = ParamDialog::new("aaf", "AAF Export Settings", rows).values(Bind::bound(&mut *held));
        let dialog = if start {
            dialog.env(|values| {
                values.set(craft_ui::contract::CaptionAlign::Start);
            })
        } else {
            dialog
        };
        dialog.show(ui);
    });
    fixture.room(Vec2::new(1440.0, 900.0));
    fixture.settle();
    let left = |text: &str| fixture.texts().iter().find(|run| run.text == text).map(|run| run.rect.left()).expect("the caption is painted");
    (left("Name"), left("Audio File Format"))
}

/// A param dialog's own app values reach its rows: `CaptionAlign::Start` starts every caption at the row start, where
/// the app's default stands the shorter one against its control.
#[trial]
fn a_param_dialogs_own_values_reach_its_rows() {
    let (name, format) = caption_lefts(false);
    assert!(name > format + 1.0, "by default the shorter caption stands against its control: {name} {format}");
    let (name, format) = caption_lefts(true);
    assert!((name - format).abs() <= 0.5, "under the dialog's Start the captions start together: {name} {format}");
}

/// A dialog of degree rows over -180 to 180: Rotation and Popup keep three decimals (Popup in a popup slider), Turn
/// keeps two, Snapped keeps two with a set step of a quarter, Coarse keeps two with a set step of a tenth and Fine
/// keeps twelve.
fn angle_rows(fields: Rc<RefCell<DialogFields>>) -> Fixture {
    use craft_ui::value_drag::SliderScale;
    let row = |key: &'static str, name: &'static str, value: f64, places: u32| {
        Param::new(key, name, ParamKind::range(-180.0, 180.0, value, SliderScale::Linear)).decimals(places).unit(UnitKind::Degrees)
    };
    let mut fixture = Fixture::new(move |ui| {
        let rows = vec![
            row("rotation", "Rotation", 35.264, 3),
            row("turn", "Turn", 45.0, 2),
            row("popup", "Popup", 35.264, 3).popup_slider(),
            row("snapped", "Snapped", 10.0, 2).step(0.25),
            row("coarse", "Coarse", 10.04, 2).step(0.1),
            row("fine", "Fine", 0.000000000001, 12),
        ];
        let mut held = fields.borrow_mut();
        ParamDialog::new("angles", "Angles", rows).values(Bind::bound(&mut *held)).show(ui);
    });
    fixture.room(Vec2::new(1440.0, 900.0));
    fixture.settle();
    fixture
}

/// The text of the number field named `label`; a range row's slider carries the same name.
fn spin_text(fixture: &Fixture, label: &str) -> String {
    let field = fixture
        .by_role(Role::SPIN_BUTTON)
        .into_iter()
        .find(|target| fixture.tree().name_of(target.node) == Some(label))
        .unwrap_or_else(|| panic!("the {label} field"));
    fixture.tree().value_of(field.node).unwrap_or_default().to_owned()
}

/// Types `text` into the number field named `label` and moves on with Tab.
fn type_into(fixture: &mut Fixture, label: &str, text: &str) {
    let field = fixture
        .by_role(Role::SPIN_BUTTON)
        .into_iter()
        .find(|target| fixture.tree().name_of(target.node) == Some(label))
        .unwrap_or_else(|| panic!("the {label} field"));
    fixture.click(&field).settle();
    fixture.key(Key::A, Modifiers::COMMAND).type_text(text);
    fixture.key(Key::Tab, Modifiers::NONE).settle();
}

/// A range row shows the decimals it keeps where its unit shows fewer (vectorcraft#12264): 35.264 degrees shows all
/// three, in a slider row and in a popup slider row, and a whole 45 shows no decimals. A typed angle keeps the row's
/// decimals, and a row with a set step still snaps a typed angle to it and shows the step's decimals.
#[trial]
fn a_range_row_shows_the_decimals_it_keeps_where_its_unit_shows_fewer() {
    let fields = Rc::new(RefCell::new(DialogFields::new()));
    let mut fixture = angle_rows(fields.clone());
    let number = |key: &str| fields.borrow().number(key);

    let rotation = spin_text(&fixture, "Rotation");
    assert!(rotation.starts_with("35.264"), "Rotation shows its three decimals: {rotation:?}");
    let popup = spin_text(&fixture, "Popup");
    assert!(popup.starts_with("35.264"), "the popup slider row shows its three decimals: {popup:?}");
    let turn = spin_text(&fixture, "Turn");
    assert!(turn.starts_with("45") && !turn.contains(['.', ',']), "a whole angle shows no decimals: {turn:?}");
    let fine = spin_text(&fixture, "Fine");
    assert!(fine.starts_with("0.000000000001"), "Fine shows its twelfth decimal: {fine:?}");
    let coarse = spin_text(&fixture, "Coarse");
    assert!(coarse.starts_with("10.04"), "Coarse shows the hundredths it stores: {coarse:?}");

    type_into(&mut fixture, "Rotation", "12.3456");
    assert_eq!(number("rotation"), Some(12.346), "a typed angle rounds to the row's three decimals");
    let rotation = spin_text(&fixture, "Rotation");
    assert!(rotation.starts_with("12.346"), "and shows them: {rotation:?}");
    type_into(&mut fixture, "Turn", "35.26");
    assert_eq!(number("turn"), Some(35.26), "Turn keeps two decimals");
    let turn = spin_text(&fixture, "Turn");
    assert!(turn.starts_with("35.26"), "and shows them: {turn:?}");
    type_into(&mut fixture, "Snapped", "12.34");
    assert_eq!(number("snapped"), Some(12.25), "a row with a set step snaps a typed angle to it");
    let snapped = spin_text(&fixture, "Snapped");
    assert!(snapped.starts_with("12.25"), "and shows both decimals: {snapped:?}");

    type_into(&mut fixture, "Coarse", "10");
    assert_eq!(number("coarse"), Some(10.0), "Coarse takes a typed 10");
    for (label, key, expected) in [("Coarse", "coarse", 10.1), ("Fine", "fine", 2e-12)] {
        let field = fixture
            .by_role(Role::SPIN_BUTTON)
            .into_iter()
            .find(|target| fixture.tree().name_of(target.node) == Some(label))
            .unwrap_or_else(|| panic!("the {label} field"));
        fixture.click(&field).settle();
        fixture.key(egui::Key::ArrowUp, Modifiers::ALT).settle();
        assert_eq!(number(key), Some(expected), "Alt+Up moves {label} by a full step");
    }
}

/// A range row without a unit kind shows the decimals it keeps too, in a slider row and in a popup slider row, where a
/// plain number field shows three: 0.12345 shows all five, at each number precision of the app. A typed number shows
/// the decimals it is stored with, and a whole one shows none at the standard precision. Brief and Brief popup take two
/// typed decimals and still show the five of their value. Edge and Edge popup take eight, so they show an endpoint of
/// their number range past the five they keep.
#[trial]
fn a_unitless_range_row_shows_the_decimals_it_keeps() {
    use craft_ui::text::NumberPrecision;
    use craft_ui::value_drag::SliderScale;
    for precision in [NumberPrecision::Standard, NumberPrecision::Measured, NumberPrecision::Hundredths, NumberPrecision::Stepped] {
        let fields = Rc::new(RefCell::new(DialogFields::new()));
        let shared = Rc::clone(&fields);
        let mut fixture = Fixture::new(move |ui| {
            let row = |key: &'static str, name: &'static str, value: f64| {
                Param::new(key, name, ParamKind::range(0.0, 1.0, value, SliderScale::Linear)).decimals(5)
            };
            let rows = vec![
                row("noise", "Noise", 0.12345),
                row("popup", "Popup", 0.12345).popup_slider(),
                row("whole", "Whole", 1.0),
                row("brief", "Brief", 0.12345).typed_decimals(2),
                row("brief_popup", "Brief popup", 0.12345).typed_decimals(2).popup_slider(),
                Param::new("arrow", "Arrow", ParamKind::range(0.0, 1.0, 0.123, SliderScale::Linear))
                    .arrow_step(0.001)
                    .typed_decimals(2)
                    .popup_slider(),
                row("edge", "Edge", 1.12345678).typed_decimals(8).numeric_range(0.0..=1.12345678),
                row("edge_popup", "Edge popup", 1.12345678).typed_decimals(8).numeric_range(0.0..=1.12345678).arrow_step(0.00001).popup_slider(),
            ];
            let mut held = shared.borrow_mut();
            ParamDialog::new("amounts", "Amounts", rows).values(Bind::bound(&mut *held)).show(ui);
        });
        fixture.root_value(precision);
        fixture.room(Vec2::new(1440.0, 900.0));
        fixture.settle();
        for (label, key) in [("Noise", "noise"), ("Popup", "popup")] {
            assert_eq!(spin_text(&fixture, label), "0.12345", "{label} shows its five decimals at {precision:?}");
            type_into(&mut fixture, label, "0.54321");
            assert_eq!(fields.borrow().number(key), Some(0.54321), "{label} keeps the typed number at {precision:?}");
            assert_eq!(spin_text(&fixture, label), "0.54321", "{label} shows the typed number at {precision:?}");
        }
        let whole = if precision == NumberPrecision::Stepped { "1.00000" } else { "1" };
        assert_eq!(spin_text(&fixture, "Whole"), whole, "a whole number at {precision:?}");
        for label in ["Brief", "Brief popup"] {
            assert_eq!(spin_text(&fixture, label), "0.12345", "{label} shows more than the two decimals it takes at {precision:?}");
        }
        assert_eq!(spin_text(&fixture, "Arrow"), "0.123", "Arrow shows the decimals of its arrow step at {precision:?}");
        for label in ["Edge", "Edge popup"] {
            assert_eq!(spin_text(&fixture, label), "1.12345678", "{label} shows its endpoint whole at {precision:?}");
        }
    }
}

/// Degree rows over -180 to 180 that keep three decimals: Rotation and Popup (in a popup slider) with an arrow step of a
/// tenth, Stepped with a set step of a tenth and Plain with neither; Coarse, which keeps one decimal with an arrow step
/// of a hundredth; and unitless rows over 0 to 100 that keep five decimals with an arrow step of a tenth: Exact and
/// Exact popup (in a popup slider).
fn arrow_step_rows(fields: Rc<RefCell<DialogFields>>) -> Fixture {
    use craft_ui::value_drag::SliderScale;
    let row = |key: &'static str, name: &'static str| {
        Param::new(key, name, ParamKind::range(-180.0, 180.0, 35.264, SliderScale::Linear)).decimals(3).unit(UnitKind::Degrees)
    };
    let exact = |key: &'static str, name: &'static str| {
        Param::new(key, name, ParamKind::range(0.0, 100.0, 1.0, SliderScale::Linear)).decimals(5).arrow_step(0.1)
    };
    let mut fixture = Fixture::new(move |ui| {
        let rows = vec![
            row("rotation", "Rotation").arrow_step(0.1),
            row("popup", "Popup").arrow_step(0.1).popup_slider(),
            row("stepped", "Stepped").step(0.1),
            row("plain", "Plain"),
            row("coarse", "Coarse").decimals(1).arrow_step(0.01),
            exact("exact", "Exact"),
            exact("exact_popup", "Exact popup").popup_slider(),
        ];
        let mut held = fields.borrow_mut();
        ParamDialog::new("arrow-steps", "Arrow steps", rows).values(Bind::bound(&mut *held)).show(ui);
    });
    fixture.room(Vec2::new(1440.0, 900.0));
    fixture.settle();
    fixture
}

/// Presses `key` with `modifiers` in the number field named `label`.
fn press_in(fixture: &mut Fixture, label: &str, key: Key, modifiers: Modifiers) {
    let field = fixture
        .by_role(Role::SPIN_BUTTON)
        .into_iter()
        .find(|target| fixture.tree().name_of(target.node) == Some(label))
        .unwrap_or_else(|| panic!("the {label} field"));
    fixture.click(&field).settle();
    fixture.key(key, modifiers).settle();
}

/// A range row with an arrow step keeps a typed value at its decimals and moves by the arrow step on the arrow keys,
/// in a slider row and in a popup slider row, and Alt with an arrow key moves the slider row by a tenth of it
/// (vectorcraft#12264). A row with a set step still snaps a typed value to it, and a row with neither still moves by
/// its last decimal. Coarse moves by its last decimal when its arrow step is smaller.
#[trial]
fn a_range_rows_arrow_step_leaves_typed_values_at_its_decimals() {
    let fields = Rc::new(RefCell::new(DialogFields::new()));
    let mut fixture = arrow_step_rows(fields.clone());
    let number = |key: &str| fields.borrow().number(key).unwrap_or(f64::NAN);
    let near = |a: f64, b: f64| (a - b).abs() < 1e-9;

    for (label, key) in [("Rotation", "rotation"), ("Popup", "popup")] {
        type_into(&mut fixture, label, "12.345");
        assert!(near(number(key), 12.345), "{label} keeps a typed 12.345: {}", number(key));
        let shown = spin_text(&fixture, label);
        assert!(shown.starts_with("12.345"), "{label} shows it: {shown:?}");
        type_into(&mut fixture, label, "10");
        press_in(&mut fixture, label, Key::ArrowUp, Modifiers::NONE);
        assert!(near(number(key), 10.1), "Up moves {label} by the arrow step: {}", number(key));
        type_into(&mut fixture, label, "35.264");
        press_in(&mut fixture, label, Key::ArrowUp, Modifiers::NONE);
        assert!(near(number(key), 35.3), "Up moves {label} from 35.264 to the next tenth: {}", number(key));
    }
    for (label, key) in [("Exact", "exact"), ("Exact popup", "exact_popup")] {
        type_into(&mut fixture, label, "12.34567");
        assert!(near(number(key), 12.34567), "{label} keeps five typed decimals: {}", number(key));
        let shown = spin_text(&fixture, label);
        assert!(shown.starts_with("12.34567"), "{label} shows them: {shown:?}");
    }

    let field = fixture
        .by_role(Role::SPIN_BUTTON)
        .into_iter()
        .find(|target| fixture.tree().name_of(target.node) == Some("Exact popup"))
        .expect("the Exact popup field");
    let distance = |y: f32| (y - field.center().y).abs();
    let chevron = fixture
        .by_role(Role::BUTTON)
        .into_iter()
        .filter(|target| fixture.tree().name_of(target.node) == Some("Slider"))
        .min_by(|a, b| distance(a.center().y).total_cmp(&distance(b.center().y)))
        .expect("the Exact popup slider arrow");
    fixture.click(&chevron).settle();
    let slider = fixture
        .by_role(Role::SLIDER)
        .into_iter()
        .find(|target| fixture.tree().name_of(target.node) == Some("Exact popup"))
        .expect("the Exact popup slider");
    assert_eq!(fixture.tree().value_of(slider.node), Some("12.34567"), "the popup slider reports what its field shows");
    fixture.key(Key::Escape, Modifiers::NONE).settle();

    type_into(&mut fixture, "Rotation", "10.1");
    press_in(&mut fixture, "Rotation", Key::ArrowUp, Modifiers::ALT);
    assert!(near(number("rotation"), 10.11), "Alt+Up moves Rotation by a tenth of the step: {}", number("rotation"));

    type_into(&mut fixture, "Stepped", "12.345");
    assert!(near(number("stepped"), 12.3), "a row with a set step snaps a typed value to it: {}", number("stepped"));
    type_into(&mut fixture, "Plain", "10");
    press_in(&mut fixture, "Plain", Key::ArrowUp, Modifiers::NONE);
    assert!(near(number("plain"), 10.001), "a row with neither moves by its last decimal: {}", number("plain"));

    type_into(&mut fixture, "Coarse", "10");
    press_in(&mut fixture, "Coarse", Key::ArrowUp, Modifiers::NONE);
    assert!(near(number("coarse"), 10.1), "Up moves Coarse by its last decimal: {}", number("coarse"));
}

/// An arrow step that needs more decimals than the row stores is rounded to them, so no step rounds back to where it
/// began, and Alt with the wheel moves by the whole step when the row cannot store a tenth of it, in both Range layouts.
#[trial]
fn a_range_rows_steps_move_a_value_the_row_can_store() {
    use craft_ui::value_drag::SliderScale;
    let fields = Rc::new(RefCell::new(DialogFields::new()));
    let held = fields.clone();
    let mut fixture = Fixture::new(move |ui| {
        let row = |key: &'static str, name: &'static str, step: f64| {
            Param::new(key, name, ParamKind::range(0.0, 1.0, 0.5, SliderScale::Linear)).decimals(1).arrow_step(step)
        };
        let rows = vec![
            row("uneven", "Uneven", 0.15),
            row("uneven_popup", "Uneven popup", 0.15).popup_slider(),
            row("tenth", "Tenth", 0.1),
            row("tenth_popup", "Tenth popup", 0.1).popup_slider(),
        ];
        let mut held = held.borrow_mut();
        ParamDialog::new("stored-steps", "Arrow steps", rows).values(Bind::bound(&mut *held)).show(ui);
    });
    fixture.room(Vec2::new(1440.0, 900.0));
    fixture.settle();
    let near = |key: &str, expected: f64| {
        let value = fields.borrow().number(key).expect("a number");
        assert!((value - expected).abs() < 1e-9, "{key}: {value}, expected {expected}");
    };

    for (label, key) in [("Uneven", "uneven"), ("Uneven popup", "uneven_popup")] {
        for expected in [0.4, 0.2, 0.0] {
            press_in(&mut fixture, label, Key::ArrowDown, Modifiers::NONE);
            near(key, expected);
        }
    }
    for (label, key) in [("Tenth", "tenth"), ("Tenth popup", "tenth_popup")] {
        wheel_in(&mut fixture, label, Modifiers::ALT);
        near(key, 0.6);
    }
}

/// A range row with an arrow step and 13 decimals keeps all 13 typed digits in both Range layouts, while the field
/// shows at most twelve.
#[trial]
fn a_range_rows_arrow_step_keeps_typed_decimals_beyond_the_display_limit() {
    use craft_ui::value_drag::SliderScale;
    let fields = Rc::new(RefCell::new(DialogFields::new()));
    let held = fields.clone();
    let mut fixture = Fixture::new(move |ui| {
        let row = |key: &'static str, name: &'static str| {
            Param::new(key, name, ParamKind::range(0.0, 1.0, 0.5, SliderScale::Linear)).decimals(13).arrow_step(1e-13)
        };
        let rows = vec![row("inline", "Inline"), row("popup", "Popup").popup_slider()];
        let mut held = held.borrow_mut();
        ParamDialog::new("precise-arrow-steps", "Arrow steps", rows).values(Bind::bound(&mut *held)).show(ui);
    });
    fixture.room(Vec2::new(1440.0, 900.0));
    fixture.settle();

    for (label, key) in [("Inline", "inline"), ("Popup", "popup")] {
        type_into(&mut fixture, label, "0.1234567890123");
        let value = fields.borrow().number(key).expect("committed value");
        assert!((value - 0.1234567890123).abs() < 1e-15, "{label} keeps the 13 typed digits: {value}");
        assert_eq!(spin_text(&fixture, label), "0.123456789012", "{label} displays at most twelve decimal places");
    }
}

/// A range row with an arrow step keeps an end typed exactly, or past it, at that exact end in both Range layouts, and
/// still rounds an interior value to its decimals.
#[trial]
fn a_range_rows_arrow_step_keeps_the_exact_typed_endpoint() {
    use craft_ui::value_drag::SliderScale;
    let fields = Rc::new(RefCell::new(DialogFields::new()));
    let held = fields.clone();
    let mut fixture = Fixture::new(move |ui| {
        let row = |key: &'static str, name: &'static str| {
            Param::new(key, name, ParamKind::range(0.0, 1.234, 0.5, SliderScale::Linear)).decimals(2).arrow_step(0.01)
        };
        let rows = vec![row("inline", "Inline"), row("popup", "Popup").popup_slider()];
        let mut held = held.borrow_mut();
        ParamDialog::new("typed-endpoints", "Endpoints", rows).values(Bind::bound(&mut *held)).show(ui);
    });
    fixture.room(Vec2::new(1440.0, 900.0));
    fixture.settle();

    for (label, key) in [("Inline", "inline"), ("Popup", "popup")] {
        for (text, expected) in [("1.234", 1.234), ("1.233", 1.23), ("1.2341", 1.234)] {
            type_into(&mut fixture, label, text);
            assert_eq!(fields.borrow().number(key), Some(expected), "{label} after typing {text}");
        }
    }
}

/// A wheel notch offsets a typed value at the row's precision, in both Range layouts.
#[trial]
fn a_range_rows_wheel_keeps_arrow_step_decimals() {
    let fields = Rc::new(RefCell::new(DialogFields::new()));
    let mut fixture = arrow_step_rows(fields.clone());
    for (label, key, text, mods, expected) in [
        ("Exact", "exact", "12.34567", Modifiers::NONE, 12.44567),
        ("Exact popup", "exact_popup", "12.34567", Modifiers::NONE, 12.44567),
        ("Exact popup", "exact_popup", "12.34567", Modifiers::ALT, 12.35567),
        ("Stepped", "stepped", "12.345", Modifiers::NONE, 12.4),
        ("Coarse", "coarse", "180", Modifiers::NONE, 180.0),
    ] {
        type_into(&mut fixture, label, text);
        wheel_in(&mut fixture, label, mods);
        let value = fields.borrow().number(key).expect("committed value");
        assert!((value - expected).abs() < 1e-9, "{label} after one wheel notch: {value}, expected {expected}");
    }
}

#[trial]
fn a_range_rows_offsets_keep_bound_precision_without_decimals() {
    use craft_ui::value_drag::SliderScale;

    for popup in [false, true] {
        let start = 12.34567;
        let row = Param::new("amount", "Amount", ParamKind::range(0.0, 100.0, start, SliderScale::Linear)).arrow_step(0.1);
        let row = if popup { row.popup_slider() } else { row };
        let fields = Rc::new(RefCell::new(DialogFields::new()));
        let held = fields.clone();
        let mut fixture = Fixture::new(move |ui| {
            ParamDialog::new("bound-arrow-step", "Amount", vec![row.clone()]).values(Bind::bound(&mut *held.borrow_mut())).show(ui);
        });
        fixture.room(vec2(1440.0, 900.0)).settle();
        wheel_in(&mut fixture, "Amount", Modifiers::NONE);
        let wheeled = fields.borrow().number("amount").expect("wheeled amount");
        assert!((wheeled - start - 0.1).abs() < 1e-10, "one notch preserves the bound fraction with popup={popup}: {wheeled}");
        wheel_in(&mut fixture, "Amount", Modifiers::ALT);
        let fine = fields.borrow().number("amount").expect("fine wheel amount");
        assert!((fine - wheeled - 0.01).abs() < 1e-10, "a fine notch preserves the bound fraction with popup={popup}: {fine}");

        // Leave the text editor before dragging, as after committing a typed value.
        fixture.key(Key::Tab, Modifiers::NONE).settle();
        let field = fixture.by_role(Role::SPIN_BUTTON).into_iter().next().expect("the amount field");
        fixture.drag(&field, vec2(30.0, 0.0)).settle();
        let scrubbed = fields.borrow().number("amount").expect("scrubbed amount");
        let steps = (scrubbed - fine) / 0.1;
        assert!(steps > 0.0 && (steps - steps.round()).abs() < 1e-9, "scrub preserves the bound fraction with popup={popup}: {scrubbed}");
    }
}

#[trial]
fn a_range_row_stores_an_off_grid_endpoint_reached_by_the_wheel() {
    use craft_ui::value_drag::SliderScale;

    let end = 1.234;
    for popup in [false, true] {
        for (start, step, places) in [(1.22, 0.02, 2), (0.0, 2.0, 0), (end, 0.02, 2)] {
            let row = Param::new("amount", "Amount", ParamKind::range(0.0, end, start, SliderScale::Linear)).arrow_step(step).decimals(places);
            let row = if popup { row.popup_slider() } else { row };
            let fields = Rc::new(RefCell::new(DialogFields::new()));
            let held = fields.clone();
            let mut fixture = Fixture::new(move |ui| {
                ParamDialog::new("bounded-arrow-step", "Amount", vec![row.clone()]).values(Bind::bound(&mut *held.borrow_mut())).show(ui);
            });
            fixture.room(vec2(1440.0, 900.0)).settle();
            assert_eq!(fields.borrow().number("amount"), Some(start), "the opening value is exact with popup={popup}");
            for _ in 0..2 {
                wheel_in(&mut fixture, "Amount", Modifiers::NONE);
                assert_eq!(fields.borrow().number("amount"), Some(end), "the wheel holds the exact end with popup={popup}, places={places}");
            }
        }
    }
}

#[trial]
fn a_converted_range_row_keeps_its_endpoint_when_typed_or_rounded_to_it() {
    use craft_ui::runtime::env::LengthUnits;
    use craft_ui::value_drag::SliderScale;

    let end = 1.077;
    for popup in [false, true] {
        let row = Param::new("width", "Width", ParamKind::range(0.0, end, 1.0, SliderScale::Linear))
            .arrow_step(0.01)
            .decimals(2)
            .length(LengthUnits::new(UnitKind::Inches, UnitKind::Pixels, 30.0));
        let row = if popup { row.popup_slider() } else { row };
        let fields = Rc::new(RefCell::new(DialogFields::new()));
        let held = fields.clone();
        let mut fixture = Fixture::new(move |ui| {
            ParamDialog::new("converted-arrow-step", "Size", vec![row.clone()]).values(Bind::bound(&mut *held.borrow_mut())).show(ui);
        });
        fixture.room(vec2(1440.0, 900.0)).settle();
        for typed in ["40", "32.28"] {
            type_into(&mut fixture, "Width", "30");
            type_into(&mut fixture, "Width", typed);
            assert_eq!(fields.borrow().number("width"), Some(end), "{typed} lands on the exact bound with popup={popup}");
        }
    }
}

#[trial]
fn a_converted_popup_slider_keeps_its_stored_endpoint() {
    use craft_ui::runtime::env::LengthUnits;
    use craft_ui::value_drag::SliderScale;

    let end = 1.077;
    let row = Param::new("width", "Width", ParamKind::range(0.0, end, 0.5, SliderScale::Linear))
        .arrow_step(0.01)
        .decimals(2)
        .length(LengthUnits::new(UnitKind::Inches, UnitKind::Pixels, 30.0))
        .popup_slider();
    let fields = Rc::new(RefCell::new(DialogFields::new()));
    let held = fields.clone();
    let mut fixture = Fixture::new(move |ui| {
        ParamDialog::new("converted-popup", "Size", vec![row.clone()]).values(Bind::bound(&mut *held.borrow_mut())).show(ui);
    });
    fixture.room(vec2(1440.0, 900.0)).settle();
    let chevron = fixture
        .by_role(Role::BUTTON)
        .into_iter()
        .find(|target| fixture.tree().name_of(target.node) == Some("Slider"))
        .expect("the popup slider arrow");
    fixture.click(&chevron).settle();
    let track = fixture.by_role(Role::SLIDER).first().expect("the popup slider").rect;
    fixture.drag_at(track.center(), vec2(track.width(), 0.0)).settle();
    assert_eq!(fields.borrow().number("width"), Some(end), "the popup track lands on the exact stored bound");
}

fn wheel_in(fixture: &mut Fixture, label: &str, modifiers: Modifiers) {
    let field = fixture
        .by_role(Role::SPIN_BUTTON)
        .into_iter()
        .find(|target| fixture.tree().name_of(target.node) == Some(label))
        .unwrap_or_else(|| panic!("the {label} field"));
    fixture.click(&field).settle();
    fixture
        .frame(vec![egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Line,
            delta: vec2(0.0, 1.0),
            phase: egui::TouchPhase::Move,
            modifiers,
            source: egui::MouseWheelSource::Wheel,
        }])
        .advance(craft_behavior::GESTURE_GAP * 2.0)
        .idle(3);
}

#[trial]
fn a_length_range_uses_stored_units_for_unrepresentable_scales() {
    use craft_ui::runtime::env::LengthUnits;
    use craft_ui::value_drag::SliderScale;

    for (stored, shown) in [(UnitKind::Pixels, UnitKind::Points), (UnitKind::Points, UnitKind::Pixels)] {
        for popup in [false, true] {
            let row = Param::new("depth", "Depth", ParamKind::range(10.0, 100.0, 20.0, SliderScale::Linear))
                .length(LengthUnits::new(stored, shown, f64::from_bits(1)))
                .decimals(2)
                .arrow_step(1.0);
            let row = if popup {
                let reader = craft_behavior::Reader::new().unit("pt", 1.0).unit("px", 1.0);
                row.popup_slider().unit_label("Requested unit").codec(craft_behavior::NumberCodec::new(reader, 2))
            } else {
                row
            };
            let fields = Rc::new(RefCell::new(DialogFields::new()));
            let held = fields.clone();
            let mut fixture = Fixture::new(move |ui| {
                ParamDialog::new("invalid-length-scale", "Length", vec![row.clone()]).values(Bind::bound(&mut *held.borrow_mut())).show(ui);
            });
            fixture.room(vec2(1440.0, 900.0)).settle();
            let (stored_label, shown_label) = if stored == UnitKind::Pixels { ("px", "pt") } else { ("pt", "px") };
            type_into(&mut fixture, "Depth", &format!("30 {shown_label}"));
            assert_eq!(fields.borrow().number("depth"), Some(20.0), "an unavailable unit must not commit with popup={popup}");
            assert!(fixture.texts().iter().any(|run| run.text == stored_label), "the field labels its stored unit with popup={popup}");
            assert!(
                !fixture.texts().iter().any(|run| run.text == shown_label || run.text == "Requested unit"),
                "the unavailable unit is not painted with popup={popup}"
            );
            type_into(&mut fixture, "Depth", &format!("40 {stored_label}"));
            assert_eq!(fields.borrow().number("depth"), Some(40.0), "an explicit stored unit commits with popup={popup}");
            type_into(&mut fixture, "Depth", "50");
            assert_eq!(fields.borrow().number("depth"), Some(50.0), "bare input uses the stored unit with popup={popup}");
            wheel_in(&mut fixture, "Depth", Modifiers::NONE);
            let value = fields.borrow().number("depth").expect("wheeled length");
            assert_eq!(value, 51.0, "the configured wheel step uses the stored unit with {stored:?}, {shown:?}, popup={popup}");
        }
    }
}

/// A shown pixel step can use fewer decimals than the value it writes in inches.
#[trial]
fn a_length_range_keeps_offsets_beyond_twelve_stored_decimals() {
    use craft_ui::runtime::env::LengthUnits;
    use craft_ui::value_drag::SliderScale;

    for popup in [false, true] {
        let step = 1e-13;
        let row = Param::new("depth", "Depth", ParamKind::range(0.0, 1.0, 0.0, SliderScale::Linear))
            .length(LengthUnits::new(UnitKind::Inches, UnitKind::Pixels, 1000.0))
            .decimals(13)
            .arrow_step(step);
        let row = if popup { row.popup_slider() } else { row };
        let fields = Rc::new(RefCell::new(DialogFields::new()));
        let held = fields.clone();
        let mut fixture = Fixture::new(move |ui| {
            ParamDialog::new("fine-length-offset", "Length", vec![row.clone()]).values(Bind::bound(&mut *held.borrow_mut())).show(ui);
        });
        fixture.room(vec2(1440.0, 900.0)).settle();
        for notches in 1..=2 {
            wheel_in(&mut fixture, "Depth", Modifiers::NONE);
            let value = fields.borrow().number("depth").expect("wheeled length");
            assert!((value / step - f64::from(notches)).abs() < 1e-9, "notch {notches} keeps its stored precision with popup={popup}: {value}");
        }

        fixture.key(Key::Tab, Modifiers::NONE).settle();
        let field = fixture.by_role(Role::SPIN_BUTTON).into_iter().next().expect("the depth field");
        fixture.drag(&field, vec2(30.0, 0.0)).settle();
        let value = fields.borrow().number("depth").expect("scrubbed length");
        let steps = value / step;
        assert!(steps > 2.0 && (steps - steps.round()).abs() < 1e-9, "scrub keeps its stored precision with popup={popup}: {value}");
    }
}

/// A length field can show fewer decimals in inches than the row stores in points.
#[trial]
fn a_length_range_rows_arrow_step_offsets_keep_stored_decimals() {
    use craft_ui::runtime::env::LengthUnits;
    use craft_ui::value_drag::SliderScale;

    for (popup, decimals) in [(false, true), (true, true), (false, false), (true, false)] {
        let row = Param::new("depth", "Depth", ParamKind::range(0.0, 7200.0, 72.0, SliderScale::Linear))
            .length(LengthUnits::new(UnitKind::Points, UnitKind::Inches, 72.0))
            .arrow_step(72.0);
        let row = if decimals { row.decimals(5) } else { row };
        let row = if popup { row.popup_slider() } else { row };
        let fields = Rc::new(RefCell::new(DialogFields::new()));
        let held = fields.clone();
        let mut fixture = Fixture::new(move |ui| {
            ParamDialog::new("length-arrow-step", "Length", vec![row.clone()]).values(Bind::bound(&mut *held.borrow_mut())).show(ui);
        });
        fixture.room(vec2(1440.0, 900.0)).settle();
        type_into(&mut fixture, "Depth", "1.23456");
        let typed = fields.borrow().number("depth").expect("typed length");
        assert!((typed - 88.88832).abs() < 1e-9, "typed inches in points: {typed}");
        let field = fixture.by_role(Role::SPIN_BUTTON).into_iter().next().expect("the depth field");
        fixture.drag(&field, vec2(30.0, 0.0)).settle();
        let scrubbed = fields.borrow().number("depth").expect("scrubbed length");
        let steps = (scrubbed - typed) / 72.0;
        assert!(steps > 0.0 && (steps - steps.round()).abs() < 1e-9, "scrub keeps the typed fraction of a step: {scrubbed}");

        type_into(&mut fixture, "Depth", "1.23456");
        wheel_in(&mut fixture, "Depth", Modifiers::NONE);
        let wheeled = fields.borrow().number("depth").expect("wheeled length");
        assert!((wheeled - typed - 72.0).abs() < 1e-9, "one wheel notch adds 72 points: {wheeled}");
    }
}

// Original synthetic range rows. The opt-in changes typing only; the ordinary native row is the pointer control.
fn independent_precision_row(fields: Rc<RefCell<DialogFields>>, typed: bool, popup: bool, max: f64) -> Fixture {
    use craft_ui::value_drag::SliderScale;
    let mut fixture = Fixture::new(move |ui| {
        let mut row = Param::new("amount", "Amount", ParamKind::range(0.0, max, max / 2.0, SliderScale::Linear));
        if typed {
            row = row.typed_decimals(12);
        }
        if popup {
            row = row.popup_slider_under_thumb();
        }
        let mut held = fields.borrow_mut();
        ParamDialog::new("independent-precision", "Precision", vec![row]).values(Bind::bound(&mut *held)).show(ui);
    });
    fixture.room(Vec2::new(1200.0, 800.0));
    fixture.settle();
    fixture
}

#[trial]
fn range_typed_precision_keeps_fractions_and_bounds_without_a_step() {
    for popup in [false, true] {
        for (max, fraction) in [(100.0, 12.345), (1.0, 0.125)] {
            let fields = Rc::new(RefCell::new(DialogFields::new()));
            let mut fixture = independent_precision_row(fields.clone(), true, popup, max);
            type_into(&mut fixture, "Amount", &fraction.to_string());
            assert_eq!(fields.borrow().number("amount"), Some(fraction), "popup={popup}, max={max}: typed fraction");
            type_into(&mut fixture, "Amount", "-1");
            assert_eq!(fields.borrow().number("amount"), Some(0.0), "the lower bound still applies");
            type_into(&mut fixture, "Amount", &(max + 1.0).to_string());
            assert_eq!(fields.borrow().number("amount"), Some(max), "the upper bound still applies");
        }
    }
}

#[trial]
fn range_typed_precision_keeps_the_native_field_arrow_steps() {
    for popup in [false, true] {
        for (max, expected) in [(100.0, 51.0), (1.0, 0.51)] {
            let fields = Rc::new(RefCell::new(DialogFields::new()));
            let mut fixture = independent_precision_row(fields.clone(), true, popup, max);
            press_in(&mut fixture, "Amount", Key::ArrowUp, Modifiers::NONE);
            assert_eq!(fields.borrow().number("amount"), Some(expected), "popup={popup}, max={max}: native field step");
        }
    }
}

#[trial]
fn range_typed_precision_does_not_add_pointer_track_stops() {
    let pick = |typed| {
        let fields = Rc::new(RefCell::new(DialogFields::new()));
        let mut fixture = independent_precision_row(fields.clone(), typed, false, 100.0);
        let slider = fixture.by_role(Role::SLIDER).into_iter().next().expect("the ordinary range slider");
        fixture.click_at(egui::pos2(slider.rect.left() + slider.rect.width() * 0.373, slider.center().y)).settle();
        fields.borrow().number("amount").expect("the clicked value")
    };
    let ordinary = pick(false);
    assert!(ordinary.fract().abs() > 1e-6, "positive control: the native track has no whole-number grid: {ordinary}");
    let configured = pick(true);
    assert!((ordinary - configured).abs() < 1e-9, "the opt-in leaves pointer placement unchanged: {ordinary} vs {configured}");
}

#[trial]
fn range_typed_precision_applies_to_length_fields() {
    use craft_ui::runtime::env::LengthUnits;
    use craft_ui::value_drag::SliderScale;
    for popup in [false, true] {
        for shown in [UnitKind::Points, UnitKind::Inches] {
            let fields = Rc::new(RefCell::new(DialogFields::new()));
            let held = fields.clone();
            let row = Param::new("length", "Length", ParamKind::range(0.0, 7200.0, 72.0, SliderScale::Linear))
                .length(LengthUnits::new(UnitKind::Points, shown, 72.0))
                .typed_decimals(2);
            let row = if popup { row.popup_slider() } else { row };
            let mut fixture = Fixture::new(move |ui| {
                ParamDialog::new("typed-length-precision", "Length", vec![row.clone()]).values(Bind::bound(&mut *held.borrow_mut())).show(ui);
            });
            fixture.room(vec2(1200.0, 800.0)).settle();
            type_into(&mut fixture, "Length", "1.2345");
            let actual = fields.borrow().number("length").expect("typed length");
            let expected = 1.23 * if shown == UnitKind::Inches { 72.0 } else { 1.0 };
            assert!(
                (actual - expected).abs() < 1e-9,
                "explicit typed precision applies in the shown unit: popup={popup}, unit={shown:?}, actual={actual}, expected={expected}"
            );
        }
    }
}

#[trial]
fn range_typed_precision_keeps_native_length_arrow_steps() {
    use craft_ui::runtime::env::LengthUnits;
    use craft_ui::value_drag::SliderScale;
    for popup in [false, true] {
        for shown in [UnitKind::Points, UnitKind::Inches] {
            let fields = Rc::new(RefCell::new(DialogFields::new()));
            let held = fields.clone();
            let row = |key: &'static str, label: &'static str| {
                Param::new(key, label, ParamKind::range(0.0, 7200.0, 72.0, SliderScale::Linear)).length(LengthUnits::new(
                    UnitKind::Points,
                    shown,
                    72.0,
                ))
            };
            let native = row("native", "Native");
            let configured = row("configured", "Configured").typed_decimals(2);
            let rows = if popup { vec![native.popup_slider(), configured.popup_slider()] } else { vec![native, configured] };
            let mut fixture = Fixture::new(move |ui| {
                ParamDialog::new("typed-length-steps", "Length steps", rows.clone()).values(Bind::bound(&mut *held.borrow_mut())).show(ui);
            });
            fixture.room(vec2(1200.0, 800.0)).settle();
            press_in(&mut fixture, "Native", Key::ArrowUp, Modifiers::NONE);
            press_in(&mut fixture, "Configured", Key::ArrowUp, Modifiers::NONE);
            let values = fields.borrow();
            assert_ne!(values.number("native"), Some(72.0), "positive control: the native arrow steps");
            assert_eq!(
                values.number("configured"),
                values.number("native"),
                "popup={popup}, unit={shown:?}: explicit precision preserves the native step"
            );
        }
    }
}

#[trial]
fn range_typed_precision_preserves_native_alt_arrow_steps() {
    use craft_ui::value_drag::SliderScale;
    for unit in [None, Some(UnitKind::Percent), Some(UnitKind::Pixels)] {
        for modifiers in [Modifiers::ALT, Modifiers { shift: true, alt: true, ..Modifiers::NONE }] {
            let fields = Rc::new(RefCell::new(DialogFields::new()));
            let held = fields.clone();
            let row = |key: &'static str, label: &'static str| {
                let row = Param::new(key, label, ParamKind::range(0.0, 100.0, 50.0, SliderScale::Linear));
                match unit {
                    Some(unit) => row.unit(unit),
                    None => row,
                }
            };
            let rows = vec![row("native", "Native"), row("configured", "Configured").typed_decimals(12)];
            let mut fixture = Fixture::new(move |ui| {
                ParamDialog::new("typed-modifier-steps", "Modifier steps", rows.clone()).values(Bind::bound(&mut *held.borrow_mut())).show(ui);
            });
            fixture.room(vec2(1200.0, 800.0)).settle();
            press_in(&mut fixture, "Native", Key::ArrowUp, modifiers);
            press_in(&mut fixture, "Configured", Key::ArrowUp, modifiers);
            let values = fields.borrow();
            assert_ne!(values.number("native"), Some(50.0), "positive control: the native modifier steps");
            assert_eq!(
                values.number("configured"),
                values.number("native"),
                "unit={unit:?}, modifiers={modifiers:?}: typing precision preserves native modifier steps"
            );
        }
    }
}

fn typing_input_comparison(unit: Option<UnitKind>) -> (Fixture, Rc<RefCell<DialogFields>>) {
    use craft_ui::value_drag::SliderScale;
    let fields = Rc::new(RefCell::new(DialogFields::new()));
    let held = fields.clone();
    let row = |key: &'static str, label: &'static str| {
        let row = Param::new(key, label, ParamKind::range(0.0, 100.0, 50.0, SliderScale::Linear));
        match unit {
            Some(unit) => row.unit(unit),
            None => row,
        }
    };
    let rows = vec![row("native", "Native"), row("configured", "Configured").typed_decimals(12)];
    let mut fixture = Fixture::new(move |ui| {
        ParamDialog::new("typing-input-comparison", "Typing comparison", rows.clone()).values(Bind::bound(&mut *held.borrow_mut())).show(ui);
    });
    fixture.room(vec2(1200.0, 800.0)).settle();
    (fixture, fields)
}

#[trial]
fn range_typed_precision_preserves_native_wheel_steps() {
    for unit in [None, Some(UnitKind::Percent), Some(UnitKind::Pixels)] {
        let (mut fixture, fields) = typing_input_comparison(unit);
        wheel_in(&mut fixture, "Native", Modifiers::ALT);
        wheel_in(&mut fixture, "Configured", Modifiers::ALT);
        let values = fields.borrow();
        assert_ne!(values.number("native"), Some(50.0), "positive control: the native wheel steps");
        assert_eq!(values.number("configured"), values.number("native"), "unit={unit:?}: typing precision preserves the wheel step");
    }
}

#[trial]
fn range_typed_precision_preserves_native_label_scrubs() {
    for unit in [None, Some(UnitKind::Percent)] {
        let (mut fixture, fields) = typing_input_comparison(unit);
        for label in ["Native", "Configured"] {
            let caption = fixture
                .by_role(Role::LABEL)
                .into_iter()
                .find(|target| fixture.tree().name_of(target.node).is_some_and(|name| name.trim_end_matches(':') == label))
                .expect("the visible scrub label");
            fixture.drag(&caption, vec2(34.5, 0.0)).settle();
        }
        let values = fields.borrow();
        assert_ne!(values.number("native"), Some(50.0), "positive control: the native label scrub changes the value");
        assert_eq!(values.number("configured"), values.number("native"), "unit={unit:?}: typing precision preserves the label scrub");
    }
}

#[trial]
fn a_number_rows_label_scrubs_in_whole_steps_up_to_its_bound_when_the_row_asks_for_it() {
    let fields = Rc::new(RefCell::new(DialogFields::new()));
    let held = fields.clone();
    let row = |key: &str, label: &'static str| Param::number(key, label, 5.0, 1.0, 0).bounds(Some(2.0), Some(25.0)).whole_only();
    let params = vec![row("still", "Still"), row("scrubbed", "Scrubbed").scrub_by_label()];
    let mut fixture = Fixture::new(move |ui| {
        ParamDialog::new("label-scrub", "Label scrub", params.clone()).values(Bind::bound(&mut *held.borrow_mut())).show(ui);
    });
    fixture.room(Vec2::new(1200.0, 800.0)).settle();
    let mut drag = |label: &str, by: f32| {
        let caption = fixture
            .by_role(Role::LABEL)
            .into_iter()
            .find(|target| fixture.tree().name_of(target.node).is_some_and(|name| name.trim_end_matches(':') == label))
            .expect("the row's label");
        fixture.drag(&caption, vec2(by, 0.0)).settle();
    };
    drag("Still", 8.0);
    drag("Scrubbed", 8.0);
    let value = fields.borrow().number("scrubbed").expect("the scrubbed value");
    assert!(value > 5.0 && value < 25.0 && value.fract() == 0.0, "a short drag moves by whole steps: {value}");
    assert_eq!(fields.borrow().number("still"), Some(5.0));
    drag("Scrubbed", 300.0);
    assert_eq!(fields.borrow().number("scrubbed"), Some(25.0), "a long drag stops at the bound");
}

// Whole-only applies to popup ranges; the native inline range deliberately does not take that row option.
fn typing_precision_endpoint_value(typed: bool, popup: bool, negative: bool, arrow_step: bool) -> f64 {
    use craft_ui::value_drag::SliderScale;
    let fields = Rc::new(RefCell::new(DialogFields::new()));
    let held = fields.clone();
    let (low, high, opening, endpoint) = if negative { (-100.4, 0.0, -50.0, -100.4) } else { (0.0, 100.4, 50.0, 100.4) };
    let mut row = Param::new("amount", "Amount", ParamKind::range(low, high, opening, SliderScale::Linear)).whole_only();
    if typed {
        row = row.typed_decimals(2);
    }
    if arrow_step {
        row = row.arrow_step(1.0);
    }
    if popup {
        row = row.popup_slider();
    }
    let mut fixture = Fixture::new(move |ui| {
        ParamDialog::new("whole-typed-endpoint", "Whole endpoint", vec![row.clone()]).values(Bind::bound(&mut *held.borrow_mut())).show(ui);
    });
    fixture.room(Vec2::new(1200.0, 800.0)).settle();
    type_into(&mut fixture, "Amount", &endpoint.to_string());
    fields.borrow().number("amount").expect("the committed endpoint")
}

#[trial]
fn typing_precision_whole_popup_endpoint_still_rounds_to_whole() {
    for negative in [false, true] {
        let native = typing_precision_endpoint_value(false, true, negative, false);
        let expected = if negative { -100.0 } else { 100.0 };
        assert_eq!(native, expected, "positive control: the native whole-only popup rounds its endpoint");
        let configured = typing_precision_endpoint_value(true, true, negative, false);
        assert_eq!(configured, native, "typing precision must preserve whole-only popup rounding");
    }
}

#[trial]
fn typing_precision_inline_range_preserves_its_documented_fractional_endpoint() {
    for negative in [false, true] {
        let expected = if negative { -100.4 } else { 100.4 };
        assert_eq!(
            typing_precision_endpoint_value(true, false, negative, false),
            expected,
            "whole-only deliberately does not apply to an inline range"
        );
    }
}

#[trial]
fn typing_precision_whole_popup_with_arrow_offsets_keeps_its_endpoint_whole() {
    for negative in [false, true] {
        let expected = if negative { -100.0 } else { 100.0 };
        let actual = typing_precision_endpoint_value(true, true, negative, true);
        assert_eq!(actual, expected, "typed precision preserves whole-only policy with arrow-step offsets too");
    }
}

#[trial]
fn typing_precision_inline_slider_value_text_matches_its_number_field() {
    use craft_ui::value_drag::SliderScale;
    let fields = Rc::new(RefCell::new(DialogFields::new()));
    let held = fields.clone();
    let mut fixture = Fixture::new(move |ui| {
        let row = Param::new("amount", "Amount", ParamKind::range(0.0, 100.0, 12.345, SliderScale::Linear)).typed_decimals(3);
        ParamDialog::new("typed-inline-value", "Inline value", vec![row]).values(Bind::bound(&mut *held.borrow_mut())).show(ui);
    });
    fixture.room(Vec2::new(1200.0, 800.0)).settle();
    let field = *fixture.by_role(Role::SPIN_BUTTON).first().expect("the native field");
    let slider = *fixture.by_role(Role::SLIDER).first().expect("the inline slider");
    assert_eq!(fixture.tree().value_of(field.node), Some("12.345"), "the field exposes its configured precision");
    assert_eq!(fixture.tree().value_of(slider.node), fixture.tree().value_of(field.node), "the inline slider already forwards typing precision");
    assert_eq!(fields.borrow().number("amount"), Some(12.345), "readout precision does not change the value");
}
