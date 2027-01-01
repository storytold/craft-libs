//! `PropertiesDialog` and `HostedPropertiesDialog`: Reset Panel next to the form's own Reset, and the shown tab and the
//! values as the fields automation reads and sets.

use craft_host::target::Os;
use craft_theme::Srgba;
use craft_ui::buttons::Button;
use craft_ui::contract::{Bind, CanvasGesture, Outcome as _, Show as _, clicked};
use craft_ui::dialog::{DialogHost, DialogId, DialogResult, StackDialog as _};
use craft_ui::patterns::form_dialogs::{
    DialogFields, FieldValue, HostedPropertiesDialog, Param, ParamKind, PropertiesDialog, PropertiesTab, PropertyRow, SharedRows, TabLayout,
};
use craft_ui::runtime::env::Label;
use craft_ui::runtime::sampler;
use craft_ui::testing::{Fixture, check_host_reset, trial};
use egui::{Modifiers, Vec2};
use serde_json::{Value, json};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

/// Two tabs: Character resets and holds a row without a default (`extra`), a check box and the row it enables;
/// Paragraph does not reset.
fn tabs() -> Vec<PropertiesTab> {
    vec![
        PropertiesTab::new(
            "Character",
            vec![
                PropertyRow::field(Param::number("size", "Size", 12.0, 1.0, 0)),
                PropertyRow::field(Param::new("extra", "Extra", ParamKind::optional_number(0.0, 100.0, None, 0.0, 0))),
                PropertyRow::field(Param::new("title", "Title", ParamKind::text(""))),
                PropertyRow::field(Param::new("locked", "Locked", ParamKind::bool(false))),
                PropertyRow::field(Param::new("detail", "Detail", ParamKind::text("")).enabled_when("locked", true)),
            ],
        )
        .key("character")
        .resettable(),
        PropertiesTab::new("Paragraph", vec![PropertyRow::field(Param::number("indent", "Indent", 0.0, 1.0, 0))]).key("paragraph"),
    ]
}

#[trial]
fn reset_panel_puts_the_shown_tabs_keys_back_to_their_defaults() {
    let values = Rc::new(RefCell::new(DialogFields::new()));
    let (shown, pressed) = (Rc::clone(&values), Rc::new(Cell::new(false)));
    let seen = Rc::clone(&pressed);
    let mut fixture = Fixture::new(move |ui| {
        let out = PropertiesDialog::new("properties", "Properties", tabs(), Bind::bound(&mut *shown.borrow_mut())).show(ui);
        if out.tab_reset {
            seen.set(true);
        }
    });
    fixture.room(Vec2::new(900.0, 700.0));
    // The first pass opens the dialog with every row's default; `extra` has none.
    fixture.settle();
    assert!(!values.borrow().contains("extra"), "a row without a default opens without the key");
    {
        let mut edited = values.borrow_mut();
        edited.set("size", 20.0);
        edited.set("extra", 5.0);
        edited.set("title", "hello");
        edited.set("indent", 7.0);
    }
    fixture.settle();

    let reset_panel = fixture.by_label("Reset Panel").expect("a resettable tab shows the Reset Panel button");
    fixture.click(&reset_panel).settle();
    assert!(pressed.get(), "the press is reported in the output");
    {
        let after = values.borrow();
        assert_eq!(after.number("size"), Some(12.0), "a keyed row goes back to its default");
        assert_eq!(after.text("title"), Some(""), "a text row goes back to its default");
        assert!(!after.contains("extra"), "a row without a default loses its key");
        assert_eq!(after.number("indent"), Some(7.0), "the other tab's keys keep their values");
        assert!(after.was_reset("character"), "the reset tab is marked by its key");
    }

    // The form's own Reset still restores everything from when the dialog opened, the other tab included.
    fixture.hold(Modifiers::ALT).idle(2);
    let reset = fixture.by_label("Reset").expect("Alt turns Cancel into Reset");
    fixture.click(&reset).idle(2);
    fixture.hold(Modifiers::NONE).settle();
    assert_eq!(values.borrow().number("indent"), Some(0.0), "Alt-Reset puts the other tab's keys back to the opening values");
}

#[trial]
fn properties_form_shows_shared_rows_and_reports_extra_button_actions() {
    // The footer's button order is the platform's.
    for (os, shared_rows) in
        [Os::Linux, Os::Mac, Os::Windows].into_iter().flat_map(|os| [SharedRows::Above, SharedRows::Below].map(|shared_rows| (os, shared_rows)))
    {
        let fields = Rc::new(RefCell::new(DialogFields::new()));
        let action = Rc::new(RefCell::new(None));
        let invalid = Arc::new(AtomicBool::new(true));
        let accepted = Rc::new(Cell::new(false));
        let shown = Rc::clone(&fields);
        let received = Rc::clone(&action);
        let unparsed = Arc::clone(&invalid);
        let confirmed = Rc::clone(&accepted);
        let mut fixture = Fixture::new(move |ui| {
            let unparsed = Arc::clone(&unparsed);
            let shared_text = Param::custom("shared-text", "Shared Text", move |ui, _, cx| {
                cx.unparsed(unparsed.load(Ordering::Relaxed));
                ui.label("Shared value")
            });
            let shared_toggle = Param::new("shared-toggle", "Show Shared Options", ParamKind::bool(false))
                .visible_when("allow-toggle", true)
                .on_change(|values| values.set("shared-size", 8.0))
                .in_footer("Hide Shared Options");
            let out = PropertiesDialog::new("properties", "Properties", tabs(), Bind::bound(&mut *shown.borrow_mut()))
                .tab_layout(TabLayout::List)
                .shared(vec![
                    PropertyRow::field(Param::number("shared-size", "Shared Size", 6.0, 1.0, 0)),
                    PropertyRow::field(shared_text),
                    PropertyRow::field(Param::new("allow-toggle", "Allow Toggle", ParamKind::bool(false))),
                    PropertyRow::field(Param::new("hidden-toggle", "Hidden Toggle", ParamKind::bool(false)).shown(false).in_footer("Still Hidden")),
                    PropertyRow::field(shared_toggle),
                ])
                .shared_rows(shared_rows)
                .extra_buttons(vec![("ok".into(), "Refresh Items".into())])
                .show(ui);
            if let Some(action) = out.action {
                received.replace(Some(action));
            }
            if out.result.is_some() {
                confirmed.set(true);
            }
        });
        fixture.os(os);
        fixture.room(Vec2::new(900.0, 700.0));
        fixture.settle();
        assert_eq!(fields.borrow().number("shared-size"), Some(6.0));
        assert!(fixture.by_label("Shared Size").is_some());
        assert!(fixture.by_label("Hidden Toggle").is_none());
        assert!(fixture.by_label("Show Shared Options").is_none());
        fields.borrow_mut().set("allow-toggle", true);
        fixture.settle();
        assert!(fixture.by_label("Show Shared Options").is_some());
        fields.borrow_mut().set("allow-toggle", false);
        fixture.settle();
        assert!(fixture.by_label("Show Shared Options").is_none());
        fields.borrow_mut().set("allow-toggle", true);
        fixture.settle();
        let toggle = fixture.by_label("Show Shared Options").expect("the shared toggle is available in the footer");
        fixture.click(&toggle).settle();
        assert_eq!(fields.borrow().bool("shared-toggle"), Some(true));
        assert_eq!(fields.borrow().number("shared-size"), Some(8.0));
        assert!(fixture.by_label("Hide Shared Options").is_some());
        let refresh = fixture.by_label("Refresh Items").expect("the form shows the extra button");
        fixture.click(&refresh).settle();
        assert_eq!(action.borrow().as_deref(), Some("ok"));
        assert!(fixture.by_label("Shared Size").is_some(), "the extra button keeps the form open");
        fixture.key(egui::Key::Enter, Modifiers::NONE).settle();
        assert!(!accepted.get(), "Enter waits while a shared row contains invalid text");
        invalid.store(false, Ordering::Relaxed);
        fixture.settle();
        fixture.key(egui::Key::Enter, Modifiers::NONE).settle();
        assert!(accepted.get(), "Enter confirms after shared text parses");
    }
}

#[trial]
fn enter_closes_a_read_only_properties_form_with_extra_buttons() {
    for ok_enabled in [true, false] {
        let closed = Rc::new(Cell::new(false));
        let seen = Rc::clone(&closed);
        let mut fixture = Fixture::new(move |ui| {
            if !seen.get() {
                let out = PropertiesDialog::new("properties", "Properties", tabs(), Bind::given(DialogFields::new()))
                    .tab_layout(TabLayout::List)
                    .read_only(true)
                    .ok_enabled(ok_enabled)
                    .extra_buttons(vec![("details".into(), "Details".into())])
                    .show(ui);
                seen.set(out.closed.is_some());
            }
        });
        fixture.room(Vec2::new(900.0, 700.0));
        fixture.settle();
        assert!(fixture.by_label("Details").is_some());
        fixture.key(egui::Key::Enter, Modifiers::NONE).settle();
        assert_eq!(closed.get(), ok_enabled, "Enter follows the form's confirmation setting");
    }
}

#[trial]
fn a_hosted_properties_form_reports_footer_actions_and_accepts_shared_fields() {
    for (layout, hold_answer) in [(TabLayout::List, true), (TabLayout::Strip, false)] {
        let host = Rc::new(RefCell::new(DialogHost::new()));
        let shown = Rc::clone(&host);
        let request_on_release = Arc::new(AtomicBool::new(false));
        let request = Arc::clone(&request_on_release);
        let invalid = Arc::new(AtomicBool::new(false));
        let unparsed = Arc::clone(&invalid);
        let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
        fixture.room(Vec2::new(900.0, 700.0));
        let dialog = HostedPropertiesDialog::new("properties", DialogFields::new(), move |fields| {
            let row_action = Param::read_only_text("row-action", "Row Action", "Ready").action("run-row", "Run Row Action");
            let request = Arc::clone(&request);
            let unparsed = Arc::clone(&unparsed);
            let shared_action = Param::custom("shared-action", "Shared Action", move |ui, _, cx| {
                cx.unparsed(unparsed.load(Ordering::Relaxed));
                if ui.input(|input| input.pointer.any_released()) && request.load(Ordering::Relaxed) {
                    cx.request_action("refresh");
                }
                ui.label("Shared action")
            });
            let tabs = vec![
                PropertiesTab::new("Character", Vec::new()),
                PropertiesTab::new("Details", vec![PropertyRow::field(Param::number("fixed-size", "Fixed Size", 4.0, 1.0, 0))]).read_only(None),
            ];
            PropertiesDialog::new("properties", "Properties", tabs, fields)
                .tab_layout(layout)
                .shared(vec![
                    PropertyRow::field(Param::number("shared-size", "Shared Size", 6.0, 1.0, 0)),
                    PropertyRow::field(row_action),
                    PropertyRow::field(shared_action),
                ])
                .extra_buttons(vec![("refresh".into(), "Refresh Items".into())])
        });
        let id = host.borrow_mut().open(if hold_answer { dialog.held_ok() } else { dialog });
        fixture.settle();
        host.borrow_mut().set_json_field(fixture.ctx(), id, "shared-size", json!(9.0)).unwrap();
        assert_eq!(listed(&host, id)["shared-size"], json!(9.0));
        assert!(host.borrow_mut().set_json_field(fixture.ctx(), id, "fixed-size", json!(14.0)).is_err());
        assert_eq!(listed(&host, id)["fixed-size"], json!(4.0));
        let refresh = fixture.by_label("Refresh Items").expect("the hosted dialog shows the extra button");
        fixture.click(&refresh).settle();
        assert_eq!(host.borrow_mut().take_actions(id), [json!("refresh")]);
        assert!(host.borrow_mut().take_actions(id).is_empty());
        let row_action = fixture.by_label("Run Row Action").expect("the hosted dialog shows the shared row action");
        fixture.click(&row_action).settle();
        assert_eq!(host.borrow_mut().take_actions(id), [json!("run-row")]);
        request_on_release.store(true, Ordering::Relaxed);
        fixture.click(&refresh).settle();
        assert_eq!(host.borrow_mut().take_actions(id), [json!("refresh"), json!("refresh")]);
        invalid.store(true, Ordering::Relaxed);
        fixture.settle();
        assert!(!host.borrow_mut().confirm_by_id(fixture.ctx(), id), "automation waits for valid shared text");
        invalid.store(false, Ordering::Relaxed);
        fixture.settle();
        assert_eq!(host.borrow_mut().confirm_by_id(fixture.ctx(), id), !hold_answer);
        if hold_answer {
            let mut host = host.borrow_mut();
            let dialog = host.get_mut_by_id::<HostedPropertiesDialog>(id).unwrap();
            assert_eq!(dialog.take_ok().unwrap().number("shared-size"), Some(9.0));
            host.set_json_field(fixture.ctx(), id, "shared-size", json!(12.0)).unwrap();
            invalid.store(true, Ordering::Relaxed);
            host.get_mut_by_id::<HostedPropertiesDialog>(id).unwrap().answer_ok(Ok(()));
        }
        fixture.settle();
        let result = host.borrow_mut().take::<HostedPropertiesDialog>().and_then(|result| result.ok()).unwrap();
        assert_eq!(result.number("shared-size"), Some(9.0));

        let read_only = HostedPropertiesDialog::new("read-only", DialogFields::new(), move |fields| {
            let tabs = vec![PropertiesTab::new("Character", Vec::new())];
            PropertiesDialog::new("read-only", "Properties", tabs, fields)
                .tab_layout(layout)
                .read_only(true)
                .shared(vec![PropertyRow::field(Param::number("shared-size", "Shared Size", 6.0, 1.0, 0))])
        });
        let id = host.borrow_mut().open(read_only);
        fixture.settle();
        assert!(host.borrow_mut().set_json_field(fixture.ctx(), id, "shared-size", json!(9.0)).is_err());
        assert_eq!(listed(&host, id)["shared-size"], json!(6.0));
    }
}

/// The fields of the open dialog `id`, as automation lists them.
fn listed(host: &Rc<RefCell<DialogHost>>, id: DialogId) -> Value {
    host.borrow().open_dialogs().into_iter().find(|open| open.id == id).and_then(|open| open.fields).unwrap_or(Value::Null)
}

#[trial]
fn the_shown_tab_and_the_values_are_json_fields() {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let shown = Rc::clone(&host);
    let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
    fixture.room(Vec2::new(900.0, 700.0));
    let ctx = fixture.ctx().clone();
    let dialog =
        HostedPropertiesDialog::new("properties", DialogFields::new(), |values| PropertiesDialog::new("properties", "Properties", tabs(), values));
    let id = host.borrow_mut().open(dialog.previews());
    fixture.idle(10);
    let set = |field: &str, value: Value| host.borrow_mut().set_json_field(&ctx, id, field, value);

    let before = listed(&host, id);
    assert_eq!(before.get("tab"), Some(&json!("character")), "the shown tab is listed by its key: {before}");
    assert_eq!(before.get("preview"), Some(&json!(true)), "the Preview check box starts on: {before}");

    assert_eq!(set("tab", json!("paragraph")), Ok(()), "a tab key switches the tab");
    fixture.idle(4);
    assert_eq!(listed(&host, id).get("tab"), Some(&json!("paragraph")));
    assert!(fixture.by_label("Indent").is_some(), "the dialog shows the tab the field named");
    assert!(set("tab", json!("nope")).is_err(), "an unknown tab key is refused");
    for refused in [json!(0.5), json!(-1), json!(99)] {
        assert!(set("tab", refused).is_err(), "no tab has that index");
    }
    assert_eq!(listed(&host, id).get("tab"), Some(&json!("paragraph")), "a refused tab changes nothing");
    assert_eq!(set("tab", json!(0.0)), Ok(()), "an index with a zero fraction switches the tab");
    assert_eq!(listed(&host, id).get("tab"), Some(&json!("character")));
    assert_eq!(set("tab", json!(1)), Ok(()));

    assert_eq!(set("size", json!(30.0)), Ok(()), "a field of another tab is set");
    assert_eq!(listed(&host, id).get("size"), Some(&json!(30.0)));
    assert!(set("detail", json!("x")).is_err(), "a row its check box disables is refused");
    assert!(set("noSuchField", json!(1)).is_err(), "an unknown field is refused");

    assert_eq!(set("preview", json!(false)), Ok(()), "preview takes a bool");
    fixture.idle(4);
    let preview = fixture.by_label("Preview").expect("the dialog has the Preview check box");
    fixture.click(&preview).idle(4);
    assert_eq!(listed(&host, id).get("preview"), Some(&json!(true)), "the check box writes the field the host lists");
}

/// A batch whose last field is refused leaves a key without a value absent, a mixed key mixed, and a disabled row, the
/// shown tab and the Preview check box as they were; the same batch without the refused field applies.
#[trial]
fn a_refused_batch_leaves_the_hosted_dialog_as_it_was() {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let shown = Rc::clone(&host);
    let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
    fixture.room(Vec2::new(900.0, 700.0));
    let ctx = fixture.ctx().clone();
    let mut fields = DialogFields::new();
    fields.set("note", "kept");
    fields.set_mixed("title");
    let dialog = HostedPropertiesDialog::new("properties", fields, |values| {
        let mut tabs = tabs();
        tabs[0].rows.push(PropertyRow::field(Param::new("note", "Note", ParamKind::text("")).enabled_when("locked", true)));
        PropertiesDialog::new("properties", "Properties", tabs, values)
    });
    let id = host.borrow_mut().open(dialog.previews());
    fixture.idle(10);
    let marks = || {
        let host = host.borrow();
        let fields = host.get_by_id::<HostedPropertiesDialog>(id).expect("the dialog is open").fields();
        (fields.contains("extra"), fields.is_mixed("title"))
    };

    let before = listed(&host, id);
    assert_eq!(marks(), (false, true), "extra opens without a value and title opens mixed");
    // `note` takes a value only while `locked` is checked, so it can't be set back once `locked` is off again.
    let mut batch: Vec<(String, Value)> = [
        ("extra", json!(5.0)),
        ("title", json!("typed")),
        ("locked", json!(true)),
        ("note", json!("written")),
        ("tab", json!("paragraph")),
        ("preview", json!(false)),
        ("noSuchField", json!(1)),
    ]
    .into_iter()
    .map(|(field, value)| (field.to_owned(), value))
    .collect();
    assert!(host.borrow_mut().set_json_fields(&ctx, id, &batch).is_err(), "the unknown field refuses the batch");
    assert_eq!(listed(&host, id), before, "the refused batch changes no listed field");
    assert_eq!(marks(), (false, true), "extra has no value and title is mixed again");

    batch.pop();
    assert_eq!(host.borrow_mut().set_json_fields(&ctx, id, &batch), Ok(()), "every other field is taken");
    let after = listed(&host, id);
    for (field, value) in &batch {
        assert_eq!(after.get(field), Some(value), "{field} takes the batch's value: {after}");
    }
    assert_eq!(marks(), (true, false), "extra has a value and title is no longer mixed");
}

#[trial]
fn a_reset_drops_a_waiting_properties_footer_flip() {
    for layout in [TabLayout::Strip, TabLayout::List] {
        let host = Rc::new(RefCell::new(DialogHost::new()));
        let mut fixture = super::hosted::measured_fixture(&host);
        let ctx = fixture.ctx().clone();
        let id = host.borrow_mut().open(HostedPropertiesDialog::new("properties", DialogFields::new(), move |values| {
            let grid = Param::new("grid", "Show Grid", ParamKind::bool(false)).in_footer("Hide Grid");
            let tabs = vec![PropertiesTab::new("Appearance", Vec::new())];
            PropertiesDialog::new("properties", "Properties", tabs, values).tab_layout(layout).shared(vec![PropertyRow::field(grid)])
        }));
        fixture.idle(6);
        let grid = || listed(&host, id)["grid"].clone();
        let button = fixture.by_label("Show Grid").expect("the shared footer button");
        fixture.press(&button).release(&button);
        assert_eq!(grid(), json!(false), "{layout:?}: the flip waits for the next pass");

        assert!(host.borrow_mut().reset_by_id(&ctx, id), "{layout:?}: the properties dialog has a Reset");
        fixture.idle(4);
        assert_eq!(grid(), json!(false), "{layout:?}: Reset keeps the opening value");
        assert!(!host.borrow().can_reset_by_id(id), "{layout:?}: nothing is left to reset");

        let button = fixture.by_label("Show Grid").expect("the shared footer button");
        fixture.click(&button).idle(4);
        assert_eq!(grid(), json!(true), "{layout:?}: a press after Reset flips the value");
    }
}

#[trial]
fn resetting_one_tab_drops_its_answer_and_applies_the_shared_answer() {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let mut fixture = super::hosted::fixture(&host);
    let ctx = fixture.ctx().clone();
    let id = host.borrow_mut().open(HostedPropertiesDialog::new("properties", DialogFields::new(), |values| {
        let tab = PropertyRow::field(Param::new("fill", "Fill", ParamKind::color(Some([1.0; 3]))));
        let shared = PropertyRow::field(Param::new("outline", "Outline", ParamKind::color(Some([0.0; 3]))));
        let tabs = vec![PropertiesTab::new("Appearance", vec![tab]).resettable()];
        PropertiesDialog::new("properties", "Properties", tabs, values).shared(vec![shared])
    }));
    fixture.idle(6);
    let opening = listed(&host, id);
    assert_eq!(host.borrow_mut().set_json_field(&ctx, id, "fill", json!([0.0, 0.0, 0.0])), Ok(()));
    {
        let mut host = host.borrow_mut();
        let dialog = host.get_mut::<HostedPropertiesDialog>().expect("the dialog is open");
        let picked = Srgba::rgb(1.0, 0.0, 1.0);
        dialog.answer_color("fill", picked);
        dialog.answer_color("outline", picked);
        assert!(dialog.reset_tab(), "Reset Panel restores the edited fill");
    }
    fixture.idle(4);
    let after = listed(&host, id);
    assert_eq!(after["fill"], opening["fill"], "Reset Panel keeps the tab row at its opening default");
    assert_eq!(after["outline"], json!([1.0, 0.0, 1.0]), "the shared row applies its answer");
}

/// The host's Reset covers the rows of every tab, with the row that opened without a value and the one that opened mixed. A
/// form whose rows are read-only has no Reset.
#[trial]
fn a_reset_of_the_host_restores_every_tab_and_the_mixed_marks() {
    check_host_reset(
        |_| {
            HostedPropertiesDialog::new("properties", DialogFields::new(), |values| PropertiesDialog::new("properties", "Properties", tabs(), values))
        },
        &[("size", json!(20.0)), ("title", json!("hello")), ("extra", json!(5.0)), ("indent", json!(7.0))],
    );

    let mut fields = DialogFields::new();
    fields.set_mixed("title");
    let locked = Arc::new(AtomicBool::new(false));
    let read_only = Arc::clone(&locked);
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let mut fixture = super::hosted::fixture(&host);
    let ctx = fixture.ctx().clone();
    let id = host.borrow_mut().open(HostedPropertiesDialog::new("properties", fields, move |values| {
        PropertiesDialog::new("properties", "Properties", tabs(), values).read_only(read_only.load(Ordering::Relaxed))
    }));
    fixture.settle();
    let mixed = || host.borrow().get_by_id::<HostedPropertiesDialog>(id).map(|dialog| dialog.fields().is_mixed("title"));
    assert_eq!(mixed(), Some(true), "Title opens mixed");
    assert_eq!(host.borrow_mut().set_json_field(&ctx, id, "title", json!("hello")), Ok(()));
    assert_eq!(mixed(), Some(false), "a text is no mixed value");

    locked.store(true, Ordering::Relaxed);
    assert!(!host.borrow().can_reset_by_id(id), "a read-only form has nothing to reset");
    assert!(!host.borrow_mut().reset_by_id(&ctx, id), "and its Reset restores nothing");
    assert_eq!(listed(&host, id).get("title"), Some(&json!("hello")), "the text stays");
    locked.store(false, Ordering::Relaxed);
    assert!(host.borrow_mut().reset_by_id(&ctx, id), "the edit is still there to reset");
    assert_eq!(mixed(), Some(true), "Title is mixed again");
    fixture.settle();
    assert_eq!(mixed(), Some(true), "the next passes keep the mark");
}

/// Reset Panel takes the mixed mark from a row without a default, which then has no value. The dialog has a Reset for that,
/// and both the host's and the footer's mark the row again.
#[trial]
fn reset_restores_the_mixed_mark_that_reset_panel_took() {
    for from_footer in [false, true] {
        let mut fields = DialogFields::new();
        fields.set_mixed("extra");
        let host = Rc::new(RefCell::new(DialogHost::new()));
        let mut fixture = super::hosted::fixture(&host);
        let ctx = fixture.ctx().clone();
        let id = host
            .borrow_mut()
            .open(HostedPropertiesDialog::new("properties", fields, |values| PropertiesDialog::new("properties", "Properties", tabs(), values)));
        fixture.idle(6);
        let state = || {
            let host = host.borrow();
            let fields = host.get_by_id::<HostedPropertiesDialog>(id).expect("the dialog is open").fields();
            (fields.is_mixed("extra"), fields.contains("extra"), host.can_reset_by_id(id))
        };
        assert_eq!(state(), (true, false, false), "from_footer {from_footer}: Extra opens mixed, with nothing to reset");

        let reset_panel = fixture.by_label("Reset Panel").expect("a resettable tab shows the Reset Panel button");
        fixture.click(&reset_panel).idle(4);
        assert_eq!(state(), (false, false, true), "from_footer {from_footer}: Reset Panel takes the mark and leaves no value");

        if from_footer {
            fixture.hold(Modifiers::ALT).idle(2);
            let reset = fixture.by_label("Reset").expect("Alt turns Cancel into Reset");
            fixture.click(&reset).idle(4);
            fixture.hold(Modifiers::NONE);
        } else {
            assert!(host.borrow_mut().reset_by_id(&ctx, id), "the dialog has a Reset");
        }
        fixture.idle(4);
        assert_eq!(state(), (true, false, false), "from_footer {from_footer}: Extra is mixed again");
    }
}

/// The reason a host gives in the two tests below.
const TOO_LARGE: &str = "Too large";

/// Whether the dialog's OK is drawn disabled, and whether the reason of the host's refusal shows.
fn refusal_drawn(fixture: &Fixture) -> (bool, bool) {
    let ok = fixture.by_label("OK").expect("the OK button");
    (fixture.tree().is_disabled_key(ok.node), fixture.by_label(TOO_LARGE).is_some())
}

/// A refusal of the host ends when a Reset or a set between two passes changes the values: OK answers with them before the
/// next pass, and the next pass draws it enabled.
#[trial]
fn a_change_between_two_passes_ends_the_refusal_of_the_host() {
    for (case, reset, size) in [("a Reset", true, 12.0), ("a set", false, 30.0)] {
        for confirmed in [true, false] {
            let host = Rc::new(RefCell::new(DialogHost::new()));
            let mut fixture = super::hosted::fixture(&host);
            let ctx = fixture.ctx().clone();
            let id = host.borrow_mut().open(HostedPropertiesDialog::new("properties", DialogFields::new(), |values| {
                PropertiesDialog::new("properties", "Properties", tabs(), values)
            }));
            fixture.idle(6);
            assert_eq!(host.borrow_mut().set_json_field(&ctx, id, "size", json!(20.0)), Ok(()));
            host.borrow_mut().get_mut_by_id::<HostedPropertiesDialog>(id).expect("the dialog is open").refuse(Some(Label::from(TOO_LARGE)));
            fixture.idle(4);
            assert_eq!(refusal_drawn(&fixture), (true, true), "{case}: the refusal shows and keeps OK off");
            assert!(!host.borrow_mut().confirm_by_id(&ctx, id), "{case}: OK does not answer with the refused values");

            if reset {
                assert!(host.borrow_mut().reset_by_id(&ctx, id), "{case}: the dialog has a Reset");
            } else {
                assert_eq!(host.borrow_mut().set_json_field(&ctx, id, "size", json!(size)), Ok(()), "{case}");
            }
            if confirmed {
                assert!(host.borrow_mut().confirm_by_id(&ctx, id), "{case}: OK answers before the next pass");
                let answer = host.borrow_mut().take::<HostedPropertiesDialog>().and_then(DialogResult::ok).expect("OK answers the values");
                assert_eq!(answer.number("size"), Some(size), "{case}: the answer has the changed value");
            } else {
                fixture.frame(Vec::new());
                assert_eq!(refusal_drawn(&fixture), (false, false), "{case}: the next pass draws OK enabled and no reason");
            }
        }
    }
}

/// Refused values stay refused when a Reset and a set between two passes restore them, because a host that compares the
/// values of each pass finds no change. The dialog opened with the refused values, or a set gave them.
#[trial]
fn a_reset_to_the_refused_values_keeps_the_refusal_of_the_host() {
    for opened_with in [true, false] {
        let host = Rc::new(RefCell::new(DialogHost::new()));
        let mut fixture = super::hosted::fixture(&host);
        let ctx = fixture.ctx().clone();
        let id = host.borrow_mut().open(HostedPropertiesDialog::new("properties", DialogFields::new(), |values| {
            PropertiesDialog::new("properties", "Properties", tabs(), values)
        }));
        fixture.idle(6);
        let set = || assert_eq!(host.borrow_mut().set_json_field(&ctx, id, "size", json!(20.0)), Ok(()));
        let reset = || assert!(host.borrow_mut().reset_by_id(&ctx, id), "the size is reset");
        if !opened_with {
            set();
        }
        host.borrow_mut().get_mut_by_id::<HostedPropertiesDialog>(id).expect("the dialog is open").refuse(Some(Label::from(TOO_LARGE)));
        if opened_with {
            set();
            reset();
        } else {
            reset();
            set();
        }
        for passes in [0, 1] {
            fixture.idle(passes);
            let confirmed = host.borrow_mut().confirm_by_id(&ctx, id);
            assert!(!confirmed, "opened with {opened_with}, after {passes} passes: OK does not answer with the refused values");
        }
        assert_eq!(refusal_drawn(&fixture), (true, true), "opened with {opened_with}: the reason shows and OK stays off");
    }
}

#[trial]
fn a_measuring_run_keeps_the_hosted_dialogs_tab() {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let mut fixture = super::hosted::measured_fixture(&host);
    let ctx = fixture.ctx().clone();
    let dialog =
        HostedPropertiesDialog::new("properties", DialogFields::new(), |values| PropertiesDialog::new("properties", "Properties", tabs(), values));
    let id = host.borrow_mut().open(dialog);
    assert_eq!(host.borrow_mut().set_json_field(&ctx, id, "tab", json!("paragraph")), Ok(()), "the dialog opens on its second tab");
    fixture.frame(Vec::new());
    assert_eq!(listed(&host, id).get("tab"), Some(&json!("paragraph")), "the first frame keeps the opening tab");
    fixture.idle(4);
    assert_eq!(listed(&host, id).get("tab"), Some(&json!("paragraph")), "later frames keep it too");
    assert!(fixture.by_label("Indent").is_some(), "the dialog shows the second tab's rows");
}

#[trial]
fn a_closed_dialog_leaves_its_bound_tab_alone() {
    let tab = Rc::new(Cell::new(1_usize));
    let (held, values) = (Rc::clone(&tab), Rc::new(RefCell::new(DialogFields::new())));
    let mut fixture = Fixture::new(move |ui| {
        let mut at = held.get();
        let mut open = false;
        let _ = PropertiesDialog::new("properties", "Properties", tabs(), Bind::bound(&mut *values.borrow_mut()))
            .opened(Bind::bound(&mut open))
            .tab(Bind::bound(&mut at))
            .show(ui);
        held.set(at);
    });
    fixture.room(Vec2::new(900.0, 700.0));
    fixture.idle(4);
    assert_eq!(tab.get(), 1, "a dialog that shows no body writes no tab");
}

/// The presses that reach a canvas under the hosted dialog `dialog` makes over that canvas's id. The canvas's host
/// passes its running tool's primary press in every pass, as `ToolHost::run` does; it passes the modal layer only
/// while the dialog keeps the canvas.
fn presses_under(dialog: impl FnOnce(egui::Id) -> HostedPropertiesDialog) -> u32 {
    let (host, canvas, presses) = (Rc::new(RefCell::new(DialogHost::new())), Rc::new(Cell::new(None)), Rc::new(Cell::new(0)));
    let (shown, seen, counted) = (Rc::clone(&host), Rc::clone(&canvas), Rc::clone(&presses));
    let mut fixture = Fixture::new(move |ui| {
        let surface = Button::new("Canvas").show(ui);
        let id = surface.response().id;
        seen.set(Some((id, surface.response().rect.center())));
        sampler::pass_tool_gesture(ui.ctx(), id, CanvasGesture::PRIMARY);
        if clicked(&surface) {
            counted.set(counted.get() + 1);
        }
        shown.borrow_mut().run(ui);
    });
    fixture.room(Vec2::new(1200.0, 900.0));
    fixture.settle();
    let (id, at) = canvas.get().expect("the canvas showed");
    host.borrow_mut().open(dialog(id));
    fixture.idle(4);
    assert!(fixture.by_label("Size").is_some(), "the dialog shows");
    fixture.click_at(at).settle();
    presses.get()
}

/// The two-tab dialog over `canvas`.
fn over(canvas: egui::Id) -> HostedPropertiesDialog {
    HostedPropertiesDialog::new("properties", DialogFields::new(), move |values| {
        PropertiesDialog::new("properties", "Properties", tabs(), values).canvas(canvas)
    })
}

/// A dialog over `canvas` with one tab that does not reset, which shows as a tabbed parameter dialog.
fn plain_over(canvas: egui::Id) -> HostedPropertiesDialog {
    let tabs = vec![PropertiesTab::new("Character", vec![PropertyRow::field(Param::number("size", "Size", 12.0, 1.0, 0))])];
    HostedPropertiesDialog::new("properties", DialogFields::new(), move |values| {
        PropertiesDialog::new("properties", "Properties", tabs.clone(), values).canvas(canvas)
    })
}

// A dialog over a document canvas keeps that canvas's view usable under its modal layer, both as a form (Preview
// check box, Reset Panel) and as a tabbed parameter dialog. Without a canvas the press stays blocked.
#[trial]
fn a_dialog_over_a_canvas_keeps_it_open_as_a_form_and_as_a_parameter_dialog() {
    assert_eq!(presses_under(|canvas| over(canvas).previews()), 1, "the press reaches the canvas under the previewing dialog");
    assert_eq!(presses_under(over), 1, "the press reaches the canvas under the dialog with Reset Panel");
    assert_eq!(presses_under(plain_over), 1, "the press reaches the canvas under the tabbed parameter dialog");
    let covering = |_| {
        HostedPropertiesDialog::new("properties", DialogFields::new(), |values| PropertiesDialog::new("properties", "Properties", tabs(), values))
            .previews()
    };
    assert_eq!(presses_under(covering), 0, "a dialog without a canvas leaves the canvas blocked");
}

/// Whether any rectangle of `shapes` is filled with `color`.
fn paints(shapes: &[egui::Shape], color: egui::Color32) -> bool {
    shapes.iter().any(|shape| match shape {
        egui::Shape::Rect(rect) => rect.fill == color,
        egui::Shape::Vec(inner) => paints(inner, color),
        _ => false,
    })
}

// The host's drawn color reaches a properties dialog's color rows, both as a form (Preview check box) and as a
// tabbed parameter dialog, and leaves the values alone.
#[trial]
fn a_properties_color_row_draws_the_hosts_drawn_color() {
    let (blue, yellow) = (craft_theme::Srgba::new(0.0, 0.0, 1.0, 1.0), craft_theme::Srgba::new(1.0, 1.0, 0.0, 1.0));
    let inverted: craft_ui::dialog::DrawnColors =
        std::sync::Arc::new(|c: craft_theme::Srgba| craft_theme::Srgba::new(1.0 - c.r, 1.0 - c.g, 1.0 - c.b, 1.0));
    for previews in [true, false] {
        let host = Rc::new(RefCell::new(DialogHost::new()));
        let shown = Rc::clone(&host);
        let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
        fixture.room(Vec2::new(900.0, 700.0));
        let tabs = vec![PropertiesTab::new("Character", vec![PropertyRow::field(Param::new("tint", "Tint", ParamKind::color(None)))])];
        let opened = DialogFields::from_pairs([("tint", FieldValue::Color([0.0, 0.0, 1.0]))]);
        let dialog =
            HostedPropertiesDialog::new("properties", opened, move |values| PropertiesDialog::new("properties", "Properties", tabs.clone(), values));
        let id = host.borrow_mut().open(if previews { dialog.previews() } else { dialog });
        fixture.idle(10);
        assert!(paints(&fixture.frame_shapes(), blue.into()), "the row draws its own blue first (previews: {previews})");
        let before = listed(&host, id).get("tint").cloned();

        host.borrow_mut().drawn_colors(id, Some(std::sync::Arc::clone(&inverted)));
        fixture.idle(4);
        let shapes = fixture.frame_shapes();
        assert!(paints(&shapes, yellow.into()) && !paints(&shapes, blue.into()), "the row draws the host's color (previews: {previews})");
        assert_eq!(listed(&host, id).get("tint").cloned(), before, "the drawn color leaves the values (previews: {previews})");
    }
}

#[trial]
fn properties_forms_can_scroll_the_last_field_above_the_footer() {
    for hold_ok in [false, true] {
        let mut fields = DialogFields::new();
        let mut fixture = Fixture::new(move |ui| {
            let rows = (0..24).map(|n| PropertyRow::field(Param::new(n.to_string(), format!("Option {n}"), ParamKind::bool(false)))).collect();
            let tabs = vec![PropertiesTab::new("Settings", rows), PropertiesTab::new("Details", Vec::new())];
            PropertiesDialog::new("options", "Options", tabs, Bind::bound(&mut fields)).collection_body(false).hold_ok(hold_ok).show(ui);
        });
        fixture.window(Vec2::new(800.0, 500.0)).idle(6);
        let viewport = fixture.ctx().viewport_rect();
        let initial_ok = fixture.by_label("OK").expect("footer button before scrolling");
        let visible = fixture.platform_tree().bounds_of(initial_ok.node).expect("initial footer bounds");
        assert!(
            viewport.contains_rect(initial_ok.rect) && visible.is_positive() && visible.contains_rect(initial_ok.rect),
            "held={hold_ok}: the footer starts fully visible inside {viewport:?}"
        );
        assert!(
            fixture.by_label("Option 23").is_none_or(|last| {
                fixture.platform_tree().bounds_of(last.node).is_none_or(|visible| !visible.is_positive() || !visible.contains_rect(last.rect))
            }),
            "held={hold_ok}: the last option must start outside the visible body"
        );
        let first = fixture.by_label("Option 0").expect("first option").rect;
        fixture.frame(vec![craft_ui::testing::pointer::moved(first.center())]);
        for _ in 0..12 {
            fixture.frame(vec![craft_ui::testing::pointer::wheel(-120.0)]);
        }
        fixture.settle();
        let last = fixture.by_label("Option 23").expect("last option");
        let ok = fixture.by_label("OK").expect("footer button");
        for target in [&last, &ok] {
            let visible = fixture.platform_tree().bounds_of(target.node).expect("platform bounds");
            assert!(visible.is_positive() && visible.contains_rect(target.rect), "held={hold_ok}: {target:?} must be fully visible: {visible:?}");
        }
        assert!(viewport.contains_rect(ok.rect), "held={hold_ok}: footer must stay inside {viewport:?}");
        assert!(viewport.contains_rect(last.rect) && last.rect.bottom() <= ok.rect.top(), "held={hold_ok}: last option must be above the footer");
    }
}

/// A properties dialog with its tabs in a list, a Preview box and a Reset Panel button, in a window `width` wide. The
/// tab it opens on has a field captioned `position`, two text fields that share a line longer than a dialog's paragraph
/// line, and two check boxes that share one.
fn listed_tabs(width: f32, position: &'static str) -> Fixture {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let shown = Rc::clone(&host);
    let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
    fixture.window(Vec2::new(width, 900.0));
    let check = |key: &str, label: &'static str| Param::new(key, label, ParamKind::bool(false));
    let formats = vec![
        PropertyRow::field(Param::number("position", position, 0.0, 1.0, 0)),
        PropertyRow::field(Param::new("least", "Word Spacing Minimum:", ParamKind::text("")).beside_next()),
        PropertyRow::field(Param::new("desired", "Word Spacing Desired:", ParamKind::text(""))),
        PropertyRow::field(check("ligatures", "Standard Ligatures").beside_next()),
        PropertyRow::field(check("alternates", "Contextual Alternates")),
    ];
    let mut tabs = vec![PropertiesTab::new("Advanced Character Formats", formats).resettable()];
    tabs.extend(["Basic Paragraph Formats", "East Asian Composition Settings"].map(|title| PropertiesTab::new(title, Vec::new())));
    let dialog = HostedPropertiesDialog::new("properties", DialogFields::new(), move |values| {
        PropertiesDialog::new("properties", "Paragraph Style Options", tabs.clone(), values).tab_layout(TabLayout::List)
    });
    host.borrow_mut().open(dialog.previews());
    fixture.settle();
    fixture
}

/// The place of the painted text `text`, which must be whole: not shortened and not cut by a clip.
fn whole_text(fixture: &Fixture, text: &str) -> egui::Rect {
    let run = fixture.texts().iter().find(|run| run.text == text).unwrap_or_else(|| {
        let shown: Vec<_> = fixture.texts().iter().map(|run| (&run.text, run.rect, run.clip, run.elided)).collect();
        panic!("{text:?} is painted: {shown:#?}")
    });
    assert!(!run.elided && run.clip.expand(0.5).contains_rect(run.rect), "{text:?} is cut: {run:?}");
    run.rect
}

#[trial]
fn listed_tabs_keep_paired_rows_on_one_line() {
    let fixture = listed_tabs(1200.0, "Position:");
    for (first, second) in [("Word Spacing Minimum", "Word Spacing Desired"), ("Standard Ligatures", "Contextual Alternates")] {
        let (first, second) = (whole_text(&fixture, first), whole_text(&fixture, second));
        assert!((first.center().y - second.center().y).abs() < 1.0 && first.right() < second.left(), "one line: {first:?}, {second:?}");
    }
    assert!(fixture.by_label("Basic Paragraph Formats").is_some(), "the list of tabs stands beside the rows");
}

#[trial]
fn listed_tabs_keep_their_captions_and_footer_whole_in_a_narrow_window() {
    let fixture = listed_tabs(420.0, "Adjust Horizontal Diacritic Position:");
    let captions = ["Adjust Horizontal Diacritic Position", "Word Spacing Minimum", "Word Spacing Desired", "Standard Ligatures"];
    for text in captions.into_iter().chain(["Contextual Alternates", "Preview", "Reset Panel", "Cancel", "OK"]) {
        whole_text(&fixture, text);
    }
    for label in ["Cancel", "OK"] {
        let button = fixture.by_label(label).expect(label);
        let visible = fixture.platform_tree().bounds_of(button.node).expect("platform bounds");
        assert!(visible.expand(0.5).contains_rect(button.rect), "{label} is cut: {button:?} shows {visible:?}");
    }
}
