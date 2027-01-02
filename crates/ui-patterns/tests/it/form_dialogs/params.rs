//! The parameter model: the spec-string parser, kinds, defaults and fit rules, and the rows' predicates, read-only
//! text and tooltips.

use craft_behavior::{EditEvent, GesturePhase, IconId};
use craft_ui::contract::tooltip::{DELAY, hovered_hint};
use craft_ui::contract::{Bind, LabelScheme, Role, TooltipSpec};
use craft_ui::dialog::{Alert, DialogHost, HostedAlert, StackDialog as _};
use craft_ui::form::{AfterSlider, SliderFieldLayout};
use craft_ui::list::ThumbAspect;
use craft_ui::patterns::blend_keys::{BlendKeyEntry, BlendShortcut};
use craft_ui::patterns::form_dialogs::{
    DialogFields, FieldValue, FormLook, HostedParamDialog, NumberUnit, Param, ParamDialog, ParamKind, ParamRows, RadioLayout, open_fields,
    set_color_field, set_param_field,
};
use craft_ui::patterns::presets::{PresetFns, PresetRow, PresetSource};
use craft_ui::primitives::IconSpec;
use craft_ui::runtime::env::{Env, Label, Scale, UnitKind};
use craft_ui::runtime::memory::SaveKey;
use craft_ui::runtime::requests::PathKind;
use craft_ui::testing::focus::{AccessActionKind, access_request_on};
use craft_ui::testing::input::key_press;
use craft_ui::testing::relations::{above, left_of};
use craft_ui::testing::{Fixture, pointer, trial};
use craft_ui::text::NumberLook;
use craft_ui::value_drag::{Slider, SliderScale};
use egui::{Color32, Event, Key, Modifiers, Rect, Shape, Vec2};
use serde_json::json;
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Arc, Mutex};

const SPEC: &str = r#"{"radius":0.1..1000=1,"method":"spin|zoom"="zoom","monochromatic":bool,"seed":u32=0,"cellSize":px=4,"tint":color=#ff8000,"kernel":int[25],"layer":layer id,"curve":json,"note":text} -> {"x":1}"#;
const KERNEL_CELLS: usize = 25;

/// Every enable predicate participates in both pointer edits and automation writes.
#[trial]
fn a_row_with_two_enable_conditions_takes_input_only_while_both_hold() {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let shown = host.clone();
    let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
    let id = host.borrow_mut().open(HostedParamDialog::new(fixture.ctx(), "conditions", DialogFields::new(), |fields| {
        let params = vec![
            Param::new("a", "First condition", ParamKind::bool(false)),
            Param::new("b", "Second condition", ParamKind::bool(false)),
            Param::new("value", "Conditional value", ParamKind::bool(false)).enabled_when("a", true).enabled_when_in("b", [true]),
        ];
        ParamDialog::new("conditions", "Conditions", params).values(Bind::bound(fields))
    }));
    for (a, b) in [(false, true), (true, false), (true, true), (false, false)] {
        let ctx = fixture.ctx().clone();
        host.borrow_mut().set_json_field(&ctx, id, "a", json!(a)).expect("the first predicate is editable");
        host.borrow_mut().set_json_field(&ctx, id, "b", json!(b)).expect("the second predicate is editable");
        fixture.idle(30);
        let before = host.borrow().get_by_id::<HostedParamDialog>(id).expect("open").fields().bool("value");
        let target = fixture.by_label("Conditional value").expect("the conditional row");
        assert_eq!(fixture.tree().is_disabled_key(target.node), !(a && b));
        fixture.click(&target).settle();
        let after = host.borrow().get_by_id::<HostedParamDialog>(id).expect("open").fields().bool("value");
        assert_eq!(after != before, a && b, "pointer input requires both predicates");
        let set = host.borrow_mut().set_json_field(&ctx, id, "value", json!(!after.unwrap_or(false)));
        assert_eq!(set.is_ok(), a && b, "automation follows the same enable list");
    }
}

fn record_param_change(fields: &mut DialogFields) {
    assert!(fields.get("reset").is_none(), "reset keys are removed before the rule runs");
    let calls = fields.int("calls").unwrap_or_default();
    fields.set("calls", FieldValue::Int(calls + 1));
    fields.set("derived", FieldValue::Text(if fields.bool("toggle").unwrap_or(false) { "On" } else { "Off" }.to_owned()));
}

/// Edits, automation and host answers share the after-write rule, including reset ordering and unchanged writes.
#[trial]
fn a_rows_change_rule_writes_other_rows_from_an_edit_and_from_automation() {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let shown = host.clone();
    let mut fixture = Fixture::new(move |ui| {
        shown.borrow_mut().run(ui);
        if ui.ctx().current_pass_index() == 0 {
            ui.ctx().request_discard("change rules see each pass's input");
        }
    });
    let id = host.borrow_mut().open(HostedParamDialog::new(fixture.ctx(), "change", DialogFields::new(), |fields| {
        let params = vec![
            Param::new("toggle", "Toggle", ParamKind::bool(false)).resets(["reset"]).on_change(record_param_change),
            Param::new("derived", "Derived", ParamKind::text("Off")),
            Param::new("colour", "Colour", ParamKind::color(Some([0.0, 0.0, 0.0]))).resets(["reset"]).on_change(record_param_change),
        ];
        ParamDialog::new("change", "Change", params).values(Bind::bound(fields))
    }));
    fixture.settle();
    host.borrow_mut().get_mut_by_id::<HostedParamDialog>(id).expect("open").set_field("reset", FieldValue::Bool(true));
    let toggle = fixture.by_label("Toggle").expect("the source row");
    fixture.click(&toggle);
    let fields = host.borrow().get_by_id::<HostedParamDialog>(id).expect("open").fields().clone();
    let calls = fields.int("calls").expect("the edit ran its rule");
    let derived = fixture.by_label("Derived").expect("the dependent row");
    assert_eq!(fixture.tree().value_of(derived.node), fields.text("derived"), "later rows see the rule in the editing pass");
    let ctx = fixture.ctx().clone();
    host.borrow_mut().set_json_field(&ctx, id, "toggle", json!(true)).expect("setting the held value");
    assert_eq!(host.borrow().get_by_id::<HostedParamDialog>(id).expect("open").fields().int("calls"), Some(calls));
    host.borrow_mut().set_json_field(&ctx, id, "toggle", json!(false)).expect("setting a different value");
    let automated = host.borrow().get_by_id::<HostedParamDialog>(id).expect("open").fields().clone();
    assert_eq!(automated.int("calls"), Some(calls + 1));
    assert_ne!(automated.text("derived"), fields.text("derived"));
    {
        let mut host = host.borrow_mut();
        let dialog = host.get_mut_by_id::<HostedParamDialog>(id).expect("open");
        dialog.set_field("reset", FieldValue::Bool(true));
        dialog.answer_eyedropper("colour", craft_theme::Srgba::rgb(1.0, 0.5, 0.0));
    }
    fixture.settle();
    let answered = host.borrow().get_by_id::<HostedParamDialog>(id).expect("open").fields().clone();
    assert_eq!(answered.int("calls"), Some(calls + 2), "the answer is applied once even in a two-pass frame");
    assert_ne!(answered.color("colour"), fields.color("colour"));
}

fn custom_hex_form(fields: &mut DialogFields) -> ParamDialog<'_> {
    use craft_ui::contract::Show as _;
    let params = vec![
        Param::custom("hex", "Hex", |ui, fields, context| {
            let fallback = craft_theme::Rgba::rgb(0x33, 0x66, 0x99);
            let mut value = match fields.get("hex") {
                Some(FieldValue::Json(value)) => serde_json::from_value::<[u8; 4]>(value.clone()).map(craft_theme::Rgba).unwrap_or(fallback),
                _ => fallback,
            };
            let before = value;
            let shown = craft_ui::text::HexField::hex("Hex", Bind::bound(&mut value)).show(ui);
            context.unparsed(shown.unparsed);
            context.gesture(&shown.events);
            if value != before {
                fields.set("hex", FieldValue::Json(json!(value.0)));
            }
            shown.response
        })
        .opens_with(FieldValue::Json(json!([0x33, 0x66, 0x99, 0xff]))),
        Param::new("other", "Other value", ParamKind::text("Other")),
    ];
    ParamDialog::new("hex", "Hex colour", params).values(Bind::bound(fields))
}

/// Confirmation reads the text service immediately, without requiring a subsequent drawing pass.
#[trial]
fn a_custom_row_with_text_that_does_not_parse_holds_ok_until_it_parses() {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let shown = host.clone();
    let mut fixture = Fixture::new(move |ui| {
        shown.borrow_mut().run(ui);
        if ui.ctx().current_pass_index() == 0 {
            ui.ctx().request_discard("draft acceptance in a second pass");
        }
    });
    let sibling =
        host.borrow_mut().open(HostedParamDialog::new(fixture.ctx(), "hex", DialogFields::new(), custom_hex_form).instance("sibling").modeless());
    let id = host.borrow_mut().open(HostedParamDialog::new(fixture.ctx(), "hex", DialogFields::new(), custom_hex_form));
    let ctx = fixture.ctx().clone();
    host.borrow_mut().set_json_field(&ctx, id, "hex", json!([0x44, 0x55, 0x66, 0xff])).expect("set before showing");
    fixture.settle();
    fixture.type_text("12");
    assert!(!host.borrow_mut().confirm_by_id(&ctx, id), "an invalid current draft holds automation immediately");
    host.borrow_mut().set_json_field(&ctx, id, "other", json!("Written")).expect("another row accepts an external value");
    assert!(!host.borrow_mut().confirm_by_id(&ctx, id), "writing another row preserves the invalid draft");
    host.borrow_mut().get_mut_by_id::<HostedParamDialog>(id).expect("open").set_param_shown("other", false);
    assert!(!host.borrow_mut().confirm_by_id(&ctx, id), "hiding another row preserves the invalid draft");
    host.borrow_mut().reset_by_id(&ctx, sibling);
    assert!(!host.borrow_mut().confirm_by_id(&ctx, id), "resetting a sibling preserves the invalid draft");
    assert!(host.borrow_mut().confirm_by_id(&ctx, sibling), "the invalid draft does not belong to its sibling's scope");
    assert!(!host.borrow_mut().confirm_by_id(&ctx, id), "closing a sibling preserves the invalid draft");
    let ok = fixture.by_label("OK").expect("OK");
    assert!(fixture.tree().is_disabled_key(ok.node));
    fixture.key(Key::Enter, Modifiers::NONE).settle();
    assert!(host.borrow().is_open::<HostedParamDialog>(), "Enter cannot accept an invalid custom draft");
    fixture.click(&ok).settle();
    assert!(host.borrow().is_open::<HostedParamDialog>(), "a disabled OK cannot accept the draft");
    let hex = fixture.by_label("Hex").expect("the hex field");
    fixture.click(&hex).key(Key::A, Modifiers::COMMAND).type_text("ABCDEF");
    assert!(host.borrow_mut().confirm_by_id(&ctx, id), "a corrected draft accepts without an extra draw");
    let accepted = host.borrow_mut().take_by_id::<HostedParamDialog>(id).and_then(craft_ui::dialog::DialogResult::ok).expect("accepted");
    assert_ne!(accepted.fields.get("hex"), Some(&FieldValue::Json(json!([0x44, 0x55, 0x66, 0xff]))));

    let reopened = host.borrow_mut().open(HostedParamDialog::new(&ctx, "hex", DialogFields::new(), custom_hex_form));
    assert!(host.borrow_mut().confirm_by_id(&ctx, reopened), "a same-key reopen has no typed drafts before showing");

    for retirement in ["hide", "reset", "external", "same value", "cancel"] {
        let id = host.borrow_mut().open(HostedParamDialog::new(&ctx, "hex", DialogFields::new(), custom_hex_form));
        fixture.settle();
        fixture.type_text("12");
        assert!(!host.borrow_mut().confirm_by_id(&ctx, id), "the premise is an invalid draft");
        match retirement {
            "hide" => host.borrow_mut().get_mut_by_id::<HostedParamDialog>(id).expect("open").set_param_shown("hex", false),
            "reset" => {
                host.borrow_mut().reset_by_id(&ctx, id);
            }
            "external" => host.borrow_mut().set_json_field(&ctx, id, "hex", json!([0xaa, 0xbb, 0xcc, 0xff])).expect("an external value write"),
            "same value" => {
                let held = host.borrow().get_by_id::<HostedParamDialog>(id).expect("open").fields().get("hex").cloned();
                let Some(FieldValue::Json(value)) = held else { panic!("the hex row holds a JSON colour") };
                host.borrow_mut().set_json_field(&ctx, id, "hex", value).expect("an explicit write of the held value");
            }
            _ => {
                assert!(host.borrow_mut().cancel_by_id(&ctx, id));
                host.borrow_mut().open(HostedParamDialog::new(&ctx, "hex", DialogFields::new(), custom_hex_form));
            }
        }
        assert!(host.borrow_mut().confirm_by_id(&ctx, id), "{retirement} retires or reconciles the draft before another draw");
    }
}

/// Indentation does not inherit the head's checked state or replace a nested row's own enable predicates.
#[trial]
fn a_row_under_a_check_row_stands_one_step_in_and_keeps_its_own_enable_state() {
    let values = Rc::new(RefCell::new(DialogFields::new()));
    let answer = Rc::new(RefCell::new(None));
    let params = vec![
        Param::new("date", "Date and time", ParamKind::bool(false)),
        Param::new("fixed", "Fixed date", ParamKind::text("")).under_row("date"),
        Param::new("format", "Date format", ParamKind::text("Long")).under_row("date").enabled_when("date", true),
        Param::new("number", "Slide number", ParamKind::bool(false)),
    ];
    let shown = values.clone();
    let accepted = answer.clone();
    let mut fixture = Fixture::new(move |ui| {
        let output = ParamDialog::new("nest", "Nested", params.clone()).values(Bind::bound(&mut *shown.borrow_mut())).show(ui);
        if let Some(result) = output.result {
            *accepted.borrow_mut() = Some(result);
        }
    });
    fixture.settle();
    let text_left = |fixture: &Fixture, name: &str| {
        fixture.texts().iter().find(|text| text.text.trim_end_matches(':') == name).map(|text| text.rect.left()).expect("a painted label")
    };
    let date = fixture.by_label("Date and time").expect("the check row");
    let outer = fixture.tree().parent_of_key(date.node).expect("the form holding the check row");
    let row_start = fixture.tree().bounds_of(outer).expect("the form's bounds").left();
    assert!(text_left(&fixture, "Fixed date") > row_start, "the nested label stands inside the outer row");
    let fixed = fixture.by_label("Fixed date").expect("the nested editable row");
    let format = fixture.by_label("Date format").expect("the conditional nested row");
    assert!(!fixture.tree().is_disabled_key(fixed.node), "the unchecked head does not lock its nested text");
    assert!(fixture.tree().is_disabled_key(format.node));
    fixture.click(&fixed).type_text("A fixed date").settle();
    let typed = values.borrow().text("fixed").map(str::to_owned);
    let date = fixture.by_label("Date and time").expect("the check row");
    fixture.click(&date).settle();
    let format = fixture.by_label("Date format").expect("the conditional row");
    assert!(!fixture.tree().is_disabled_key(format.node));
    fixture.idle(30);
    let date = fixture.by_label("Date and time").expect("the check row");
    fixture.click(&date).settle();
    let fixed = fixture.by_label("Fixed date").expect("the editable row");
    let format = fixture.by_label("Date format").expect("the conditional row");
    assert!(!fixture.tree().is_disabled_key(fixed.node));
    assert!(fixture.tree().is_disabled_key(format.node));
    let before_accept = values.borrow().clone();
    fixture.key(Key::Enter, Modifiers::NONE).settle();
    assert_eq!(values.borrow().text("fixed"), typed.as_deref(), "nesting keeps the row's field key and value");
    assert_eq!(answer.borrow().as_ref().expect("the form accepts").fields, before_accept);
}

/// The registry notation gives the kinds, bounds, defaults and labels the rows show; entries the rows do not edit are
/// left out.
#[trial]
fn the_registry_notation_parses_into_params() {
    let params = Param::parse_list(SPEC);
    let keys: Vec<_> = params.iter().map(|p| p.key.as_str()).collect();
    assert_eq!(keys, ["radius", "method", "monochromatic", "seed", "cellSize", "tint", "kernel", "note"]);
    assert_eq!(params[0].label.as_str(), "Radius");
    assert_eq!(params[4].label.as_str(), "Cell Size");

    assert_eq!(params[0].kind, ParamKind::range(0.1, 1000.0, 1.0, SliderScale::Log));
    let ParamKind::Choice { options, default, .. } = &params[1].kind else { panic!("a choice") };
    assert_eq!(options.iter().map(|(id, label)| (id.as_str(), label.as_str())).collect::<Vec<_>>(), [("spin", "Spin"), ("zoom", "Zoom")]);
    assert_eq!(default.as_deref(), Some("zoom"));
    assert_eq!(params[3].kind, ParamKind::int(None, None, 0));
    assert_eq!(params[5].kind.default_value(), Some(FieldValue::Color([1.0, 128.0 / 255.0, 0.0])));

    let kernel = params[6].kind.default_value().expect("a grid has a default");
    assert_eq!(kernel, FieldValue::Grid((0..KERNEL_CELLS).map(|i| i64::from(i == KERNEL_CELLS / 2)).collect()));
    assert!(params[6].kind.fits(&kernel));
    assert!(!params[0].kind.fits(&FieldValue::Number(5000.0)));
    assert!(!params[1].kind.fits(&FieldValue::Text("wobble".into())));

    // Bounds with a unit after them, keys with a space, fixed labels, colours with and without a default, the log
    // slider's threshold and a fractional default.
    let spec = r#"{"amount":0..100 %=50,"width":1..4096 px=100,"ratio":1..500,"wide":1..501,"zero":0..5000,"Black Point":bool,"bpc":bool,"plain":color,"tint":color=#ff0000,"centerX":0..1=0.5} (a note about the result)"#;
    let params = Param::parse_list(spec);
    let by = |key: &str| params.iter().find(|p| p.key == key).unwrap_or_else(|| panic!("a row {key}"));
    assert_eq!(params.len(), 10, "the note after the object adds no row");
    assert_eq!(by("amount").kind, ParamKind::range(0.0, 100.0, 50.0, SliderScale::Linear));
    assert_eq!(by("width").kind, ParamKind::range(1.0, 4096.0, 100.0, SliderScale::Log));
    assert_eq!(by("ratio").kind, ParamKind::range(1.0, 500.0, 1.0, SliderScale::Linear), "a ratio of exactly 500 stays linear");
    assert_eq!(by("wide").kind, ParamKind::range(1.0, 501.0, 1.0, SliderScale::Log));
    assert_eq!(by("zero").kind, ParamKind::range(0.0, 5000.0, 0.0, SliderScale::Linear), "a minimum of 0 stays linear");
    assert_eq!(by("Black Point").label.as_str(), "Black Point", "a key with a space is kept");
    assert_eq!(by("bpc").label.as_str(), "Black Point Compensation");
    assert_eq!(by("plain").kind.default_value(), None, "a colour without a default is unset");
    assert_eq!(by("tint").kind.default_value(), Some(FieldValue::Color([1.0, 0.0, 0.0])));
    let centre = by("centerX");
    assert_eq!(centre.kind, ParamKind::range(0.0, 1.0, 0.5, SliderScale::Linear), "a 0..1 range keeps its fractional default");
    assert_eq!(centre.kind.default_value(), Some(FieldValue::Number(0.5)));
}

/// A fixture showing `params` as rows over `values`.
fn rows(params: Vec<Param>, values: &Rc<RefCell<DialogFields>>) -> Fixture {
    let shown = values.clone();
    let mut fixture = Fixture::new(move |ui| {
        let _ = ParamRows::new("Form", &params, Bind::bound(&mut *shown.borrow_mut())).show(ui);
    });
    fixture.settle();
    fixture
}

#[trial]
fn a_hidden_caption_keeps_the_controls_name() {
    let lengths = craft_ui::runtime::env::LengthUnits::new(UnitKind::Points, UnitKind::Points, 72.0);
    let fixture = rows(
        vec![
            Param::number("width", "Width", 100.0, 1.0, 2).length(lengths).hide_caption(),
            Param::new("range", "Range", ParamKind::text("1-3")).hide_caption(),
            Param::new("height", "Height", ParamKind::int(None, None, 100)),
            Param::new("amount", "Amount", ParamKind::range(0.0, 10.0, 5.0, SliderScale::Linear)).hide_caption().resettable(),
        ],
        &Rc::new(RefCell::new(DialogFields::new())),
    );
    let tree = fixture.tree();
    assert!(fixture.by_role(Role::SPIN_BUTTON).iter().any(|target| tree.name_of(target.node) == Some("Width")));
    assert!(fixture.by_role(Role::TEXT_INPUT).iter().any(|target| tree.name_of(target.node) == Some("Range")));
    let texts = fixture.texts();
    let paints = |caption: &str| texts.iter().any(|run| run.text.trim_end_matches(':') == caption);
    assert!(paints("Height"), "ordinary rows still paint their caption");
    assert!(paints("Amount"), "resettable rows keep the caption with the reset dot");
    assert!(!paints("Width") && !paints("Range"), "hidden captions use no paint");
}

/// A range row under stacked sliders shows its caption icon and its help button, as an inline one does. The button
/// stands past the slider and the number field, reports the row's link and does nothing while the row is disabled.
#[trial]
fn a_stacked_range_row_shows_its_caption_icon_and_help_button() {
    let row = || Param::new("radius", "Radius", ParamKind::range(0.0, 100.0, 10.0, SliderScale::Linear)).enabled_when("on", true);
    let shown = |param: Param| {
        let values = Rc::new(RefCell::new(DialogFields::from_pairs([("on", true)])));
        let links: Rc<RefCell<Vec<String>>> = Rc::default();
        let (held, out) = (values.clone(), links.clone());
        let mut fixture = Fixture::new(move |ui| {
            let layout = craft_ui::form::SliderFieldLayout::Stacked;
            let mut fields = held.borrow_mut();
            let rows = ParamRows::new("Form", std::slice::from_ref(&param), Bind::bound(&mut *fields)).sliders(layout);
            out.borrow_mut().extend(rows.show(ui).help_link);
        });
        fixture.settle();
        (fixture, values, links)
    };
    let caption_left = |fixture: &Fixture| fixture.texts().iter().find(|text| text.text == "Radius").expect("the visible caption").rect.left();
    let (plain, ..) = shown(row());
    assert!(plain.by_label("Help").is_none(), "a row without a link has no help button");
    let (decorated, ..) = shown(row().caption_icon(IconId::new("text_warp")));
    assert!(caption_left(&decorated) > caption_left(&plain), "the icon occupies space before the caption");

    let (mut fixture, values, links) = shown(row().help_link("help/radius"));
    let help = fixture.by_label("Help").expect("the row's help button");
    for role in [Role::SPIN_BUTTON, Role::SLIDER] {
        let control = fixture.by_role(role);
        assert_eq!(control.len(), 1, "one {role:?}");
        assert!(control[0].rect.right() <= help.rect.left(), "the button stands past the {role:?}: {:?}, {:?}", control[0].rect, help.rect);
    }
    fixture.click(&help).settle();
    assert_eq!(*links.borrow(), ["help/radius"], "a press reports the link");
    values.borrow_mut().set("on", false);
    fixture.settle();
    fixture.click(&help).settle();
    assert_eq!(links.borrow().len(), 1, "a disabled row's button reports nothing");
}

/// A stacked range row beside a radio option is its control alone, as an inline one is: it adds no help button.
#[trial]
fn a_stacked_range_row_beside_an_option_has_no_help_button() {
    let params = vec![
        Param::new("mode", "", ParamKind::radio(vec![("set".to_owned(), "Set:".into())], Some("set".to_owned()))).stacked_options(),
        Param::new("radius", "Radius", ParamKind::range(0.0, 100.0, 10.0, SliderScale::Linear))
            .help_link("help/radius")
            .under_option("set")
            .beside_previous(),
    ];
    let values = Rc::new(RefCell::new(DialogFields::new()));
    let mut fixture = Fixture::new(move |ui| {
        let layout = craft_ui::form::SliderFieldLayout::Stacked;
        let _ = ParamRows::new("Form", &params, Bind::bound(&mut *values.borrow_mut())).sliders(layout).show(ui);
    });
    fixture.settle();
    assert_eq!(fixture.by_role(Role::SLIDER).len(), 1, "the range stands beside its option");
    assert!(fixture.by_label("Help").is_none(), "the range beside an option adds no help button");
}

#[trial]
fn a_choice_caption_icon_leaves_room_before_its_named_control() {
    let presets = vec![("arc".into(), "Arc".into()), ("flag".into(), "Flag".into())];
    let style = Param::new("style", "Style", ParamKind::choice(presets, None));
    let values = Rc::new(RefCell::new(DialogFields::new()));
    let plain = rows(vec![style.clone()], &values);
    let decorated = rows(vec![style.caption_icon(IconId::new("text_warp"))], &values);

    let caption_left =
        |fixture: &Fixture| fixture.texts().iter().find(|text| text.text.trim_end_matches(':') == "Style").expect("the visible caption").rect.left();
    assert!(caption_left(&decorated) > caption_left(&plain), "the icon occupies space before the caption");
    let choices = decorated.by_role(Role::COMBO_BOX);
    assert_eq!(choices.len(), 1);
    assert_eq!(decorated.tree().name_of(choices[0].node), Some("Style"));
}

/// A caption hidden while a field holds a value (`hide_caption_when`) shows again when the field changes, the field
/// keeping its name both ways: production's Find, a bare criterion for the project and "Find:" for the timeline.
#[trial]
fn a_caption_hidden_in_one_mode_shows_in_another() {
    let painted = |scope: &str| {
        let values = Rc::new(RefCell::new(DialogFields::new()));
        values.borrow_mut().set("scope", scope);
        let fixture = rows(
            vec![
                Param::new("scope", "Scope", ParamKind::text("")),
                Param::new("text", "Find", ParamKind::text("")).hide_caption_when("scope", "project"),
            ],
            &values,
        );
        let named = fixture.by_role(Role::TEXT_INPUT).iter().any(|target| fixture.tree().name_of(target.node) == Some("Find"));
        assert!(named, "the field keeps its name with the {scope} scope");
        fixture.texts().iter().any(|run| run.text.trim_end_matches(':') == "Find")
    };
    assert!(!painted("project"), "the project's criterion has no caption");
    assert!(painted("timeline"), "the timeline's field is captioned");
}

/// A row placed beside the one before it joins that row's line only while a row of its own line shows: with its
/// line-mate hidden it leads a line of its own under the full-width row above, instead of squeezing in beside it
/// (production's timeline Find, whose field stands under the scope's rule).
#[trial]
fn a_row_beside_a_hidden_row_leads_its_own_line() {
    let placed = |scope: &str| {
        let values = Rc::new(RefCell::new(DialogFields::new()));
        values.borrow_mut().set("scope", scope);
        let params = vec![
            Param::read_only_text("rule", "", "Rule across the form").full_width(),
            Param::new("column", "Column", ParamKind::text("")).hide_caption().visible_when("scope", "project"),
            Param::new("text", "Find", ParamKind::text("")).beside_previous(),
        ];
        let mut fixture = Fixture::new(move |ui| {
            let _ = ParamRows::new("Form", &params, Bind::bound(&mut *values.borrow_mut())).show(ui);
        });
        // Room enough for the line to hold together.
        fixture.room(Vec2::new(900.0, 400.0)).settle();
        let rule = fixture.texts().iter().find(|run| run.text.contains("Rule across the form")).expect("the full-width row").rect;
        let fields: Vec<Rect> = fixture.by_role(Role::TEXT_INPUT).iter().map(|target| target.rect).collect();
        let find = fixture
            .by_role(Role::TEXT_INPUT)
            .into_iter()
            .find(|target| fixture.tree().name_of(target.node) == Some("Find"))
            .expect("the Find field")
            .rect;
        (rule, find, fields)
    };
    let (rule, find, fields) = placed("timeline");
    assert!(find.top() >= rule.bottom(), "with its line-mate hidden the field stands under the full-width row: {find:?} vs {rule:?}");
    assert_eq!(fields.len(), 1, "the hidden row shows no field");
    let (_, find, fields) = placed("project");
    let column = fields.iter().find(|rect| **rect != find).expect("the shown line-mate");
    assert!(find.left() > column.right() && find.top() < column.bottom(), "with its line-mate shown the field stands beside it");
}

/// Under the plain form look an uncaptioned read-only row is a note, smaller than body text; a content line
/// (`Param::content_line`, a question or a report's line) is the dialog's own text and keeps the body size.
#[trial]
fn a_content_line_keeps_body_text_where_a_note_is_small() {
    let height = |param: Param| {
        let params = vec![param];
        let mut values = DialogFields::new();
        let mut fixture = Fixture::new(move |ui| {
            let _ = ParamRows::new("Form", &params, Bind::bound(&mut values)).show(ui);
        });
        fixture.root_value(FormLook::Plain).settle();
        fixture
            .by_label("Write the metadata?")
            .map(|target| target.rect.height())
            .or_else(|| fixture.texts().iter().find(|run| run.text.contains("Write the metadata?")).map(|run| run.rect.height()))
    };
    let note = height(Param::read_only_text("note", "", "Write the metadata?")).expect("the note shows");
    let line = height(Param::content_line("note", "Write the metadata?")).expect("the content line shows");
    assert!(line > note, "the content line is set larger than a note ({line} vs {note})");
}

/// A content line (`Param::content_line`) stands across the form from the row's start, as a note does, not in the
/// control column beside the captions: Automate To Sequence's 'To Main Edit' starts where the captions do.
#[trial]
fn a_content_line_starts_at_the_forms_start_not_in_the_control_column() {
    let params = vec![
        Param::content_line("to", "To Main Edit"),
        Param::read_only_text("ordering", "Ordering", "Sort Order"),
        Param::read_only_text("still", "Frames per Still", "150 frames"),
    ];
    let mut values = DialogFields::new();
    let mut fixture = Fixture::new(move |ui| {
        let _ = ParamRows::new("Form", &params, Bind::bound(&mut values)).show(ui);
    });
    fixture.settle();
    let left = |text: &str| fixture.texts().iter().find(|run| run.text.contains(text)).map(|run| run.rect.left());
    let line = left("To Main Edit").expect("the content line shows");
    let caption = left("Frames per Still").expect("the long caption shows");
    let control = left("150 frames").expect("the long caption's value shows");
    assert!(line < control, "the content line starts before the control column ({line} vs {control})");
    assert!(line <= caption + 0.5, "the content line starts where the captions do, or before ({line} vs {caption})");
}

/// A long radio list that scrolls after a few options (`options_scroll_after`) keeps the form short: its options stand
/// in a view a few options high, where the same list without it runs the form down past every option.
#[trial]
fn a_long_radio_list_scrolls_in_a_short_view() {
    let options: Vec<(String, Label)> = (0..30).map(|n| (format!("o{n}"), Label::from(format!("Option {n}")))).collect();
    let tall = |scroll: bool| {
        let row = Param::new("space", "Space", ParamKind::radio(options.clone(), Some("o0".to_owned())));
        let fixture = rows(vec![if scroll { row.options_scroll_after(5) } else { row }], &Rc::new(RefCell::new(DialogFields::new())));
        let first = fixture.by_label("Option 0").expect("the first option shows").rect;
        // Only what shows counts: an option scrolled out of the view lies outside the clip it was painted under.
        let shown = fixture
            .texts()
            .iter()
            .filter(|run| run.text.starts_with("Option ") && run.clip.intersects(run.rect))
            .map(|run| run.rect.bottom().min(run.clip.bottom()))
            .fold(first.bottom(), f32::max);
        shown - first.top()
    };
    let (capped, full) = (tall(true), tall(false));
    assert!(capped * 3.0 < full, "the scrolling list is a few options high ({capped}), not the whole list ({full})");
}

/// The opt-in range keeps its numeric value and only opens its slider from the field's arrow.
#[trial]
fn a_popup_slider_opens_from_a_typed_range_row() {
    let params = Param::parse_list(r#"{"scale":1..1000=100}"#);
    let popup = vec![params[0].clone().popup_slider().unit(UnitKind::Percent)];
    let values = Rc::new(RefCell::new(DialogFields::new()));
    let mut fixture = rows(popup.clone(), &values);
    assert!(fixture.by_role(Role::SLIDER).is_empty(), "no permanent slider");
    let chevron = fixture.by_label("Slider").expect("the slider arrow");
    let unit = fixture.texts().iter().find(|run| run.text == "%").expect("the percent unit");
    assert!(unit.rect.left() >= chevron.rect.right(), "the unit follows the arrow");
    fixture.click(&chevron).settle();
    let slider = fixture.by_role(Role::SLIDER).into_iter().next().expect("the popup slider");
    fixture.click_at(slider.center()).settle();
    let value = values.borrow().number("scale").unwrap();
    assert!((value - 500.5).abs() <= 4.0, "linear midpoint: {value}");

    assert!(set_param_field(&popup, &mut values.borrow_mut(), "scale", json!("125")).is_err());
    assert!(set_param_field(&popup, &mut values.borrow_mut(), "scale", json!(1001)).is_err());
    set_param_field(&popup, &mut values.borrow_mut(), "scale", json!(125.5)).unwrap();
    assert_eq!(ParamDialog::remembered(&popup, &values.borrow()).number("scale"), Some(125.5));

    let standard = rows(params, &Rc::new(RefCell::new(DialogFields::new())));
    assert_eq!(standard.by_role(Role::SLIDER).len(), 1, "standard range uses its visible slider");
}

/// A popup slider row's slider reports the decimals its field shows where its unit shows fewer (vectorcraft#12264).
#[trial]
fn a_popup_slider_reports_the_decimals_its_field_shows() {
    let angle = Param::new("angle", "Angle", ParamKind::range(-180.0, 180.0, 10.04, SliderScale::Linear))
        .unit(UnitKind::Degrees)
        .decimals(2)
        .step(0.1)
        .popup_slider();
    let mut fixture = rows(vec![angle], &Rc::new(RefCell::new(DialogFields::new())));
    let field = fixture.by_role(Role::SPIN_BUTTON).into_iter().next().expect("the angle field");
    assert!(fixture.tree().value_of(field.node).is_some_and(|text| text.starts_with("10.04")), "the field shows 10.04");

    let chevron = fixture.by_label("Slider").expect("the slider arrow");
    fixture.click(&chevron).settle();
    let slider = fixture.by_role(Role::SLIDER).into_iter().next().expect("the popup slider");
    assert_eq!(fixture.tree().value_of(slider.node), Some("10.04"), "the popup slider reports what its field shows");
}

// A popup-slider row's tooltip shows while the pointer rests on its field or on the popup's thumb, not only over
// the gaps the row's controls leave (photocraft#19643).
#[trial]
fn a_popup_slider_rows_tooltip_shows_over_its_field_and_the_popups_thumb() {
    const TIP: &str = "Minimum: 0%, Maximum: 100%";
    let row = Param::new("opacity", "Opacity", ParamKind::range(0.0, 100.0, 100.0, SliderScale::Linear)).popup_slider().tooltip(TIP);
    let mut fixture = rows(vec![row], &Rc::new(RefCell::new(DialogFields::new())));
    let shows_tip = |fixture: &Fixture| {
        let texts = fixture.texts();
        fixture.by_role(Role::TOOLTIP).iter().any(|tip| texts.iter().any(|run| tip.rect.contains(run.rect.center()) && run.text == TIP))
    };

    let field = fixture.by_role(Role::SPIN_BUTTON).into_iter().next().expect("the Opacity field");
    fixture.frame(vec![pointer::moved(field.center())]);
    fixture.advance(DELAY).settle();
    assert!(shows_tip(&fixture), "the resting pointer on the field shows the row's tooltip");
    fixture.frame(vec![pointer::gone()]).settle();

    let chevron = fixture.by_label("Slider").expect("the slider arrow");
    fixture.click(&chevron).settle();
    let slider = fixture.by_role(Role::SLIDER).into_iter().next().expect("the popup slider");
    let thumb = pointer::part_rect_of_node(fixture.ctx(), slider.node.into(), Slider::THUMB).expect("the popup's thumb");
    fixture.frame(vec![pointer::moved(thumb.center())]);
    fixture.advance(DELAY).settle();
    assert!(shows_tip(&fixture), "the resting pointer on the popup's thumb shows the row's tooltip");
}

/// A dimmed row says why it is dimmed wherever the pointer rests on it: on each control of its field and on its caption.
#[trial]
fn a_dimmed_rows_reason_shows_over_its_controls_and_its_caption() {
    const TIP: &str = "The size of the first copy";
    const REASON: &str = "Turn on Scale to use this option";
    let range = || ParamKind::range(0.0, 100.0, 50.0, SliderScale::Linear);
    let options = || vec![("up".into(), "Up".into()), ("down".into(), "Down".into())];
    let (inline, stacked) = (SliderFieldLayout::Inline, SliderFieldLayout::Stacked);
    let kinds = [
        ("a slider", range(), inline, vec![Role::SLIDER, Role::SPIN_BUTTON]),
        ("a stacked slider", range(), stacked, vec![Role::SLIDER, Role::SPIN_BUTTON]),
        ("a popup slider", range(), inline, vec![Role::SPIN_BUTTON]),
        ("a number", ParamKind::number(Some(0.0), Some(9.0), 1.0, 1.0, 0), inline, vec![Role::SPIN_BUTTON]),
        ("a text", ParamKind::text("Words"), inline, vec![Role::TEXT_INPUT]),
        ("a choice", ParamKind::choice(options(), Some("up".into())), inline, vec![Role::COMBO_BOX]),
        ("an angle", ParamKind::angle(30.0), inline, vec![Role::SLIDER, Role::SPIN_BUTTON]),
        ("a color", ParamKind::color(Some([0.0, 0.0, 0.0])), inline, vec![Role::COLOR_WELL]),
        ("a check box", ParamKind::bool(false), inline, vec![Role::CHECK_BOX]),
        ("a radio", ParamKind::radio(options(), Some("up".into())), inline, vec![Role::RADIO_BUTTON]),
        ("a document radio", ParamKind::radio(options(), Some("up".into())), inline, vec![Role::RADIO_BUTTON]),
    ];
    let mut wrong = Vec::new();
    for (kind, values, layout, controls) in kinds {
        let row = match kind {
            "a popup slider" => Param::new("row", "Size", values).popup_slider(),
            "a check box" => Param::new("row", "Scale it", values).check_caption("Size"),
            "a radio" => Param::new("row", "Size", values).options_after_caption(),
            _ => Param::new("row", "Size", values),
        };
        let params = [row.tooltip(TooltipSpec::new(TIP).disabled_text(REASON)).disabled()];
        let mut fields = DialogFields::new();
        let mut fixture = Fixture::new(move |ui| {
            let rows = ParamRows::new("Form", &params, Bind::bound(&mut fields)).sliders(layout);
            // A document form sets a radio row's caption and options on one line, with no field around them.
            let rows = if kind == "a document radio" { rows.labels(LabelScheme::Inline) } else { rows };
            let _ = rows.show(ui);
        });
        fixture.settle();
        let caption = fixture.texts().iter().find(|run| run.text.starts_with("Size")).map(|run| run.rect.center()).expect("the caption");
        let mut places = vec![("the caption".to_owned(), caption)];
        for role in controls {
            let found = fixture.by_role(role);
            assert!(!found.is_empty(), "{kind} row reports its {role:?}");
            places.extend(found.iter().map(|target| (format!("{role:?}"), target.center())));
        }
        for (place, at) in places {
            fixture.frame(vec![pointer::moved(at)]);
            fixture.advance(DELAY).settle();
            let shown = tooltip_texts(&fixture);
            let hint = hovered_hint(fixture.ctx());
            if shown != [REASON] || hint.as_deref() != Some(REASON) {
                wrong.push(format!("{kind} row, {place}: shown {shown:?}, hint {hint:?}"));
            }
            fixture.frame(vec![pointer::gone()]).settle();
        }
    }
    assert!(wrong.is_empty(), "the reason does not show alone and once over {wrong:#?}");
}

/// The texts in the tooltips that show, in order.
fn tooltip_texts(fixture: &Fixture) -> Vec<String> {
    let texts = |tip: Rect| fixture.texts().iter().filter(move |run| tip.contains(run.rect.center())).map(|run| run.text.clone());
    fixture.by_role(Role::TOOLTIP).iter().flat_map(|tip| texts(tip.rect)).collect()
}

/// The slider of a row that can be edited shows the row's tooltip, not the caption that stands beside it, and so does
/// the caption.
#[trial]
fn a_slider_rows_tooltip_shows_over_its_slider_and_its_caption() {
    const TIP: &str = "The size of the first copy";
    let row = Param::new("row", "Size", ParamKind::range(0.0, 100.0, 50.0, SliderScale::Linear)).tooltip(TIP);
    let mut fixture = rows(vec![row], &Rc::new(RefCell::new(DialogFields::new())));
    let slider = fixture.by_role(Role::SLIDER).into_iter().next().expect("the slider").center();
    let caption = fixture.texts().iter().find(|run| run.text.starts_with("Size")).map(|run| run.rect.center()).expect("the caption");
    for (place, at) in [("the slider", slider), ("the caption", caption)] {
        fixture.frame(vec![pointer::moved(at)]);
        fixture.advance(DELAY).settle();
        assert_eq!(tooltip_texts(&fixture), [TIP], "a rest on {place} shows the row's tooltip once");
        fixture.frame(vec![pointer::gone()]).settle();
    }
}

#[trial]
fn a_short_popup_slider_can_select_its_midpoint_without_explicit_precision() {
    let param = Param::new("scale", "Scale", ParamKind::range(0.0, 0.001, 0.0, SliderScale::Linear)).popup_slider();
    let values = Rc::new(RefCell::new(DialogFields::new()));
    let mut fixture = rows(vec![param], &values);
    let chevron = fixture.by_label("Slider").expect("the slider arrow");
    fixture.click(&chevron).settle();
    let slider = fixture.by_role(Role::SLIDER).into_iter().next().expect("the popup slider");

    fixture.click_at(slider.center()).settle();

    let value = values.borrow().number("scale").expect("the selected value");
    assert!((value - 0.0005).abs() <= 0.00002, "linear midpoint: {value}");
}

/// The shorter display never becomes an edit just because a user visits the field.
#[trial]
fn truncated_range_readouts_keep_seeded_values_and_typed_rounding() {
    for popup in [false, true] {
        let radius = Param::new("radius", "Radius", ParamKind::range(1.0, 500.0, 7.68, SliderScale::Linear)).decimals(0).truncated_range_display(0);
        let strength =
            Param::new("strength", "Strength", ParamKind::range(0.1, 4.0, 0.5296, SliderScale::Linear)).decimals(2).truncated_range_display(2);
        let control = Param::new("control", "Rounded control", ParamKind::range(0.1, 4.0, 0.5296, SliderScale::Linear)).decimals(2);
        let params = vec![if popup { radius.popup_slider() } else { radius }, strength, control];
        // HDR Toning seeds its exact values before opening the form. Generic range defaults still round.
        let mut fields = DialogFields::new();
        fields.set("radius", FieldValue::Number(7.68));
        fields.set("strength", FieldValue::Number(0.5296));
        fields.set("control", FieldValue::Number(0.5296));
        let values = Rc::new(RefCell::new(fields));
        let mut fixture = rows(params.clone(), &values);
        let painted = fixture.texts();
        assert!(painted.iter().any(|run| run.text == "7"), "the displayed radius is cut off");
        assert!(painted.iter().any(|run| run.text == "0.52"), "the displayed strength is cut off");
        assert!(painted.iter().any(|run| run.text == "0.53"), "an ordinary neighbouring range still rounds");

        let field = fixture.by_role(Role::SPIN_BUTTON).into_iter().next().expect("the radius field");
        fixture.click(&field).key(Key::Tab, Modifiers::NONE).settle();
        let remembered = ParamDialog::remembered(&params, &values.borrow());
        assert_eq!(remembered.number("radius"), Some(7.68));
        assert_eq!(remembered.number("strength"), Some(0.5296));

        fixture.click(&field).key(Key::A, Modifiers::COMMAND).type_text("12.6");
        fixture.key(Key::Tab, Modifiers::NONE).settle();
        assert_eq!(values.borrow().number("radius"), Some(13.0), "typed values still round");
    }
}

/// A percent range row with a truncated readout keeps its trailing zero, in a slider row and in a popup slider row.
#[trial]
fn a_truncated_percent_range_keeps_its_trailing_zero() {
    for popup in [false, true] {
        let percent = Param::new("opacity", "Opacity", ParamKind::range(0.0, 100.0, 66.7, SliderScale::Linear))
            .unit(UnitKind::Percent)
            .decimals(2)
            .step(0.1)
            .truncated_range_display(2);
        let percent = if popup { percent.popup_slider() } else { percent };
        let fixture = rows(vec![percent], &Rc::new(RefCell::new(DialogFields::new())));
        let field = fixture.by_role(Role::SPIN_BUTTON).into_iter().next().expect("the opacity field");
        let shown = fixture.tree().value_of(field.node).expect("the opacity field's value");
        assert_eq!(shown.trim_end_matches('%').trim_end(), "66.70", "popup slider: {popup}");
    }
}

/// A popup's shortened readout keeps the same fine wheel step as an ordinary readout.
#[trial]
fn a_truncated_popup_range_keeps_its_fine_wheel_step() {
    use craft_ui::testing::pointer::moved;

    for truncate in [false, true] {
        let param = Param::new("gain", "Gain", ParamKind::range(0.0, 4.0, 1.26, SliderScale::Linear)).decimals(2).step(0.1).popup_slider();
        let param = if truncate { param.truncated_range_display(0) } else { param };
        let values = Rc::new(RefCell::new(DialogFields::new()));
        let mut fixture = rows(vec![param], &values);
        let field = fixture.by_role(Role::SPIN_BUTTON).into_iter().next().expect("the popup number field");
        fixture.click(&field).settle();
        assert!(fixture.by_role(Role::SLIDER).is_empty(), "the popup stays closed while the field has focus");
        assert_eq!(values.borrow().number("gain"), Some(1.26), "focusing the field keeps its starting value");

        // Alt+arrows open or close the popup. A focused field takes its fine step from Alt+wheel.
        fixture.frame(vec![moved(field.center())]);
        fixture.frame(vec![egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Line,
            delta: Vec2::new(0.0, 1.0),
            phase: egui::TouchPhase::Move,
            modifiers: Modifiers::ALT,
            source: egui::MouseWheelSource::Wheel,
        }]);
        fixture.advance(craft_behavior::GESTURE_GAP * 2.0).idle(3);
        assert_eq!(values.borrow().number("gain"), Some(1.27), "one fine notch with truncation {truncate}");
    }
}

/// A range row with a step moves by it on the slider's arrow keys, snaps a typed value to it, and keeps it when its
/// slider is a popup; a step that is not positive leaves the row as it was.
#[trial]
fn a_range_row_moves_and_snaps_by_its_step() {
    let gain = || Param::new("gain", "Gain", ParamKind::range(-30.0, 30.0, 0.0, SliderScale::Linear));
    let values = Rc::new(RefCell::new(DialogFields::new()));
    let mut fixture = rows(vec![gain().step(0.5)], &values);
    let slider = fixture.by_role(Role::SLIDER).into_iter().next().expect("the slider");
    fixture.click_at(slider.center()).settle();
    assert_eq!(values.borrow().number("gain"), Some(0.0), "the middle of the track is on a step");
    fixture.key(Key::ArrowRight, Modifiers::NONE).settle();
    assert_eq!(values.borrow().number("gain"), Some(0.5), "Right moves one step");

    let field = fixture.by_role(Role::SPIN_BUTTON).into_iter().next().expect("the number field");
    fixture.click(&field).settle();
    fixture.key(Key::A, Modifiers::COMMAND).type_text("3.3");
    fixture.key(Key::Tab, Modifiers::NONE).settle();
    assert_eq!(values.borrow().number("gain"), Some(3.5), "a typed value snaps to the step");

    let popup = Rc::new(RefCell::new(DialogFields::new()));
    let mut fixture = rows(vec![gain().popup_slider().step(0.5)], &popup);
    let field = fixture.by_role(Role::SPIN_BUTTON).into_iter().next().expect("the popup row's field");
    fixture.click(&field).settle();
    fixture.key(Key::ArrowUp, Modifiers::NONE).settle();
    assert_eq!(popup.borrow().number("gain"), Some(0.5), "Up on the popup row's field moves one step");

    assert_eq!(gain().step(0.0), gain(), "a zero step is ignored");
    assert_eq!(gain().step(f64::NAN), gain(), "a step that is no number is ignored");
    assert_eq!(Param::new("on", "On", ParamKind::bool(false)).step(0.5), Param::new("on", "On", ParamKind::bool(false)), "other kinds are unchanged");
}

/// A range row's slider keeps focus after a click unless the rows opt in with `after_slider`, which hands it to the row's
/// number field.
#[trial]
fn a_range_row_hands_focus_to_its_number_field_only_when_the_rows_opt_in() {
    for opt_in in [false, true] {
        let params = vec![Param::new("gain", "Gain", ParamKind::range(-30.0, 30.0, 0.0, SliderScale::Linear))];
        let values = Rc::new(RefCell::new(DialogFields::new()));
        let shown = values.clone();
        let mut fixture = Fixture::new(move |ui| {
            let mut fields = shown.borrow_mut();
            let rows = ParamRows::new("Form", &params, Bind::bound(&mut *fields));
            let rows = if opt_in { rows.after_slider(AfterSlider::FocusNumber) } else { rows };
            let _ = rows.show(ui);
        });
        fixture.settle();
        let slider = fixture.by_role(Role::SLIDER).into_iter().next().expect("the slider");
        fixture.click_at(slider.center()).settle();
        let tree = fixture.tree();
        let focused = tree.role_of(tree.focused_key());
        let expected = if opt_in { Role::SPIN_BUTTON } else { Role::SLIDER };
        assert_eq!(focused, Some(expected), "focus after a click on the track (opted in: {opt_in})");
    }
}

/// A whole-percent popup-slider row that steps from typed text (`step_from_typed`, photocraft#19641): Up over a typed,
/// uncommitted number steps from it rather than from the value committed before, over an empty field from blank, and
/// over text that is no number from the committed value; after each step the whole text is selected, so the next
/// typed number replaces it.
#[trial]
fn a_popup_slider_row_that_steps_from_typed_text_steps_the_typed_number() {
    let opacity = Param::new("opacity", "Opacity", ParamKind::range(0.0, 100.0, 100.0, SliderScale::Linear))
        .decimals(0)
        .unit(UnitKind::Percent)
        .popup_slider()
        .step_from_typed();
    let values = Rc::new(RefCell::new(DialogFields::new()));
    let mut fixture = rows(vec![opacity], &values);
    let number = |values: &Rc<RefCell<DialogFields>>| values.borrow().number("opacity").expect("a number");
    let field = fixture.by_role(Role::SPIN_BUTTON).into_iter().next().expect("the popup row's field");
    fixture.click(&field).settle();
    fixture.key(Key::A, Modifiers::COMMAND).type_text("51").key(Key::Enter, Modifiers::NONE).settle();
    let committed = number(&values);

    fixture.click(&field).settle();
    fixture.key(Key::A, Modifiers::COMMAND).type_text("33.6").settle();
    fixture.key(Key::ArrowUp, Modifiers::NONE).settle();
    let up = number(&values);
    assert!(up > 33.6 && up < committed, "Up steps from the typed 33.6, not from the committed {committed}: {up}");
    fixture.type_text("4").key(Key::Enter, Modifiers::NONE).settle();
    assert_eq!(number(&values), 4.0, "the step selected the whole text, so the typed 4 replaced it");

    fixture.click(&field).settle();
    fixture.key(Key::A, Modifiers::COMMAND).key(Key::Backspace, Modifiers::NONE).settle();
    fixture.key(Key::ArrowUp, Modifiers::NONE).settle();
    let from_blank = number(&values);
    assert!(from_blank > 0.0 && from_blank < 4.0, "Up over an empty field steps from blank: {from_blank}");

    fixture.key(Key::A, Modifiers::COMMAND).type_text("abc").settle();
    fixture.key(Key::ArrowUp, Modifiers::NONE).settle();
    let past_text = number(&values);
    assert!(past_text > from_blank, "Up over text that is no number steps the committed value: {from_blank} to {past_text}");
    fixture.type_text("7").key(Key::Enter, Modifiers::NONE).settle();
    assert_eq!(number(&values), 7.0, "the stepped number replaced the text and is selected, so the typed 7 replaced it");
}

/// `step_from_typed` is for Up and Down alone: Page Up over a typed number on the same row still steps the committed
/// value, as on a popup-slider row without it.
#[trial]
fn a_popup_slider_row_that_steps_from_typed_text_pages_from_the_committed_value() {
    let opacity = Param::new("opacity", "Opacity", ParamKind::range(0.0, 100.0, 100.0, SliderScale::Linear))
        .decimals(0)
        .unit(UnitKind::Percent)
        .popup_slider()
        .step_from_typed();
    let values = Rc::new(RefCell::new(DialogFields::new()));
    let mut fixture = rows(vec![opacity], &values);
    let number = |values: &Rc<RefCell<DialogFields>>| values.borrow().number("opacity").expect("a number");
    let field = fixture.by_role(Role::SPIN_BUTTON).into_iter().next().expect("the popup row's field");
    fixture.click(&field).settle();
    fixture.key(Key::A, Modifiers::COMMAND).type_text("51").key(Key::Enter, Modifiers::NONE).settle();
    let committed = number(&values);

    fixture.click(&field).settle();
    fixture.key(Key::A, Modifiers::COMMAND).type_text("33.6").settle();
    fixture.key(Key::PageUp, Modifiers::NONE).settle();
    let paged = number(&values);
    assert!(paged > committed, "Page Up steps the committed {committed}, not the typed 33.6: {paged}");
}

const CHOICE_TINT: craft_theme::Srgba = craft_theme::Srgba::rgb(0.7, 0.2, 0.4);

fn choice_icons_form(fields: &mut DialogFields) -> ParamDialog<'_> {
    let kind = ParamKind::choice(
        [("plain", "Plain"), ("tinted", "Tinted"), ("none", "None"), ("mixed", "Mixed"), ("locked", "Unavailable")]
            .map(|(id, label)| (id.into(), label.into()))
            .into(),
        Some("plain".into()),
    );
    let row = Param::new("tone", "Tone", kind)
        .option_icon("tinted", IconSpec::swatch(CHOICE_TINT))
        .option_icon("none", IconSpec::no_color_swatch())
        .option_icon("mixed", IconSpec::empty_swatch())
        .option_icon("locked", IconSpec::swatch(CHOICE_TINT))
        .disabled_option("locked", "This tone is unavailable");
    ParamDialog::new("choice-icons", "Choice icons", vec![row]).values(Bind::bound(fields)).remember(SaveKey::new("trial.choice-icons"))
}

/// Choice icons describe options without changing what the hosted form accepts or remembers.
#[trial]
fn choice_icons_paint_their_options_and_keep_the_selected_choice() {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let shown = host.clone();
    let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
    let ctx = fixture.ctx().clone();
    let id = host.borrow_mut().open(HostedParamDialog::new(&ctx, "choice-icons", DialogFields::new(), choice_icons_form));
    assert!(host.borrow_mut().set_json_field(&ctx, id, "tone", json!("locked")).is_err());
    fixture.settle();
    let choice = fixture.by_label("Tone").expect("the choice");
    fixture.click(&choice).settle();
    let tinted = fixture.by_label("Tinted").expect("the tinted option");
    let none = fixture.by_label("None").expect("the no-colour option");
    let mixed = fixture.by_label("Mixed").expect("the mixed-colour option");
    let unavailable = fixture.by_label("Unavailable").expect("the disabled option");
    assert!(fixture.tree().is_disabled_key(unavailable.node));
    assert_eq!(fixture.tree().description_of(unavailable.node), Some("This tone is unavailable"));

    let shapes = fixture.frame_shapes();
    assert!(
        shapes
            .iter()
            .any(|shape| matches!(shape, Shape::Rect(chip) if tinted.rect.contains(chip.rect.center()) && chip.fill == Color32::from(CHOICE_TINT)))
    );
    assert!(swatch_mark(&shapes, none.rect, true), "the no-colour option has a diagonal");
    assert!(swatch_mark(&shapes, mixed.rect, false), "the mixed option keeps its dash");
    assert!(!swatch_mark(&shapes, mixed.rect, true));

    fixture.click(&tinted).settle();
    let ok = fixture.by_label("OK").expect("OK");
    fixture.click(&ok).settle();
    let result = host.borrow_mut().take_by_id::<HostedParamDialog>(id).and_then(craft_ui::dialog::DialogResult::ok).expect("accepted");
    assert_eq!(result.fields.text("tone"), Some("tinted"));
    result.remember(&ctx);
    let reopened = host.borrow_mut().open(HostedParamDialog::new(&ctx, "choice-icons", DialogFields::new(), choice_icons_form));
    assert_eq!(host.borrow().get_by_id::<HostedParamDialog>(reopened).expect("reopened").fields().text("tone"), Some("tinted"));
}

/// A choice row's pictures are painted on the closed field for the chosen option and in each option's row, inside it
/// and before its label, and a pick still stores the option's id.
#[trial]
fn choice_pictures_paint_on_the_field_and_in_the_list() {
    let painted: Arc<Mutex<Vec<(String, Rect)>>> = Arc::default();
    let seen = painted.clone();
    let kind = ParamKind::choice([("dots", "Dots"), ("lines", "Lines")].map(|(id, label)| (id.into(), label.into())).into(), Some("dots".into()));
    let row = Param::new("pattern", "Pattern", kind)
        .option_icon("dots", IconSpec::swatch(CHOICE_TINT))
        .option_pictures(ThumbAspect::new(3, 1), move |id, _, rect| seen.lock().expect("the log").push((id.to_owned(), rect)));
    let values = Rc::new(RefCell::new(DialogFields::new()));
    let mut fixture = rows(vec![row], &values);
    let choice = fixture.by_label("Pattern").expect("the choice");
    let on_field = |painted: &[(String, Rect)], id: &str| painted.iter().any(|(at, rect)| at == id && choice.rect.contains_rect(*rect));
    let closed = std::mem::take(&mut *painted.lock().expect("the log"));
    assert!(on_field(&closed, "dots"), "the field shows the chosen option's picture: {closed:?}");
    assert!(closed.iter().all(|(id, rect)| id == "dots" && rect.width() > rect.height()), "the closed row draws one wide picture: {closed:?}");

    let swatched = |shapes: &[Shape]| shapes.iter().any(|shape| matches!(shape, Shape::Rect(chip) if chip.fill == Color32::from(CHOICE_TINT)));
    assert!(!swatched(&fixture.frame_shapes()), "the picture takes the place of the option's icon on the field");

    fixture.click(&choice).settle();
    painted.lock().expect("the log").clear();
    assert!(!swatched(&fixture.frame_shapes()), "the pictures take the place of the icons in the list");
    fixture.settle();
    let open = std::mem::take(&mut *painted.lock().expect("the log"));
    for (id, label) in [("dots", "Dots"), ("lines", "Lines")] {
        let option = fixture.by_label(label).expect("the option keeps its label as its name");
        assert!(open.iter().any(|(at, rect)| at == id && option.rect.contains_rect(*rect)), "{label} has its own picture in its row: {open:?}");
    }

    let lines = fixture.by_label("Lines").expect("the option");
    fixture.click(&lines).settle();
    assert_eq!(values.borrow().text("pattern"), Some("lines"));
    painted.lock().expect("the log").clear();
    fixture.frame_shapes();
    fixture.settle();
    assert!(on_field(&painted.lock().expect("the log"), "lines"), "the field shows the new pick's picture");
}

fn swatch_mark(shapes: &[Shape], within: Rect, diagonal: bool) -> bool {
    shapes.iter().any(|shape| {
        let points = match shape {
            Shape::LineSegment { points, .. } => points.as_slice(),
            Shape::Path(path) => path.points.as_slice(),
            _ => return false,
        };
        let [a, b] = points else { return false };
        within.contains(*a) && within.contains(*b) && (a.x - b.x).abs() > 1.0 && ((a.y - b.y).abs() > 1.0) == diagonal
    })
}

// A row with `visible_when` is there only while its condition holds, and one with `enabled_when` takes input only
// while its condition holds; a tooltip is the description of its row.
#[trial]
fn rows_follow_their_predicates_and_carry_their_tooltip() {
    let source = ParamKind::choice(vec![("file".into(), "File".into()), ("folder".into(), "Folder".into()), ("url".into(), "Link".into())], None);
    let params = vec![
        Param::new("source", "Source", source),
        Param::new("detail", "Detail", ParamKind::int(Some(0), Some(9), 1)).enabled_when_in("source", ["file", "folder"]),
        Param::new("input", "Input Folder", ParamKind::text("")).visible_when("source", "folder"),
        Param::new("custom", "Custom", ParamKind::bool(false)).tooltip("Use your own quality"),
        Param::new("quality", "Quality", ParamKind::int(Some(0), Some(12), 8)).enabled_when("custom", true),
    ];
    let values = Rc::new(RefCell::new(DialogFields::new()));
    let mut fixture = rows(params, &values);
    assert!(fixture.by_label("Input Folder").is_none(), "hidden while the source is a file");
    let quality = fixture.by_label("Quality").expect("the quality row");
    assert!(fixture.tree().is_disabled_key(quality.node), "disabled until Custom is on");
    let custom = fixture.by_label("Custom").expect("the custom row");
    assert_eq!(fixture.tree().description_of(custom.node), Some("Use your own quality"));

    fixture.click(&custom).settle();
    let quality = fixture.by_label("Quality").expect("the quality row");
    assert!(!fixture.tree().is_disabled_key(quality.node), "enabled with Custom on");
    values.borrow_mut().set("source", FieldValue::Text("folder".into()));
    fixture.settle();
    assert!(fixture.by_label("Input Folder").is_some(), "shown once the source is a folder");

    // A second condition on the same row (`visible_when_in`) narrows it: it shows only while both hold.
    let params = vec![
        Param::new("source", "Source", ParamKind::choice(vec![("file".into(), "File".into()), ("folder".into(), "Folder".into())], None)),
        Param::new("both", "Both", ParamKind::bool(false)),
        Param::new("extra", "Extra", ParamKind::text("")).visible_when_in("source", ["file", "folder"]).visible_when("both", true),
    ];
    let narrow = Rc::new(RefCell::new(DialogFields::new()));
    let mut narrowed = rows(params, &narrow);
    assert!(narrowed.by_label("Extra").is_none(), "hidden while one of its conditions fails");
    narrow.borrow_mut().set("both", FieldValue::Bool(true));
    narrowed.settle();
    assert!(narrowed.by_label("Extra").is_some(), "shown once every condition holds");

    // A row enabled for two of three values takes input for both and greys out for the third.
    let detail = fixture.by_label("Detail").expect("the detail row");
    assert!(!fixture.tree().is_disabled_key(detail.node), "enabled for the folder source");
    values.borrow_mut().set("source", FieldValue::Text("url".into()));
    fixture.settle();
    let detail = fixture.by_label("Detail").expect("the detail row");
    assert!(fixture.tree().is_disabled_key(detail.node), "disabled for the third value");
}

#[trial]
fn a_row_checks_all_its_enable_conditions_on_screen_and_in_automation() {
    let params = vec![
        Param::new("hyphenate", "Hyphenation", ParamKind::bool(false)),
        Param::new("zone", "Hyphenation Zone", ParamKind::int(Some(0), None, 0))
            .enabled_when("hyphenate", true)
            .and_enabled_when_in("composer", ["singleLine", "standardSingleLine"]),
    ];
    let values = Rc::new(RefCell::new(DialogFields::new()));
    let mut fixture = rows(params.clone(), &values);
    for (hyphenate, composer, enabled) in [
        (true, None, false),
        (false, Some("singleLine"), false),
        (true, Some("everyLine"), false),
        (true, Some("singleLine"), true),
        (true, Some("standardSingleLine"), true),
    ] {
        {
            let mut fields = values.borrow_mut();
            fields.set("hyphenate", hyphenate);
            if let Some(composer) = composer {
                fields.set("composer", composer);
            }
        }
        fixture.settle();
        let zone = fixture.by_label("Hyphenation Zone").expect("the row stays visible");
        assert_eq!(!fixture.tree().is_disabled_key(zone.node), enabled, "{hyphenate}, {composer:?}");
        let mut fields = values.borrow().clone();
        assert_eq!(set_param_field(&params, &mut fields, "zone", json!(8)).is_ok(), enabled, "{hyphenate}, {composer:?}");
    }
}

// A row with two `visible_when` conditions is there only while both hold: the second call adds a condition, not
// replaces the first. A `disabled` row takes no input whatever the fields hold, from a click or from automation.
#[trial]
fn a_row_with_two_visible_conditions_needs_both_and_a_disabled_row_takes_no_input() {
    let params = vec![
        Param::new("custom", "Custom", ParamKind::bool(false)),
        Param::new("advanced", "Advanced", ParamKind::bool(false)),
        Param::new("quality", "Quality", ParamKind::int(Some(0), Some(12), 8)).visible_when("custom", true).visible_when("advanced", true),
        Param::new("locked", "Locked", ParamKind::bool(false)).disabled(),
    ];
    let values = Rc::new(RefCell::new(DialogFields::new()));
    let mut fixture = rows(params.clone(), &values);
    let click = |fixture: &mut Fixture, label: &str| {
        let target = fixture.by_label(label).unwrap_or_else(|| panic!("the {label} row"));
        fixture.click(&target).settle();
    };
    assert!(fixture.by_label("Quality").is_none(), "hidden while neither condition holds");
    click(&mut fixture, "Custom");
    assert!(fixture.by_label("Quality").is_none(), "the first condition alone keeps the row hidden");
    click(&mut fixture, "Advanced");
    assert!(fixture.by_label("Quality").is_some(), "shown once both hold");
    click(&mut fixture, "Custom");
    assert!(fixture.by_label("Quality").is_none(), "the second condition alone keeps the row hidden");

    let locked = fixture.by_label("Locked").expect("a disabled row shows");
    assert!(fixture.tree().is_disabled_key(locked.node), "a disabled row is a disabled node");
    fixture.click(&locked).settle();
    assert_ne!(values.borrow().bool("locked"), Some(true), "a click on a disabled row changes nothing");
    let mut fields = values.borrow().clone();
    assert!(set_param_field(&params, &mut fields, "locked", json!(true)).is_err(), "automation is refused a disabled row");
    assert_ne!(fields.bool("locked"), Some(true), "the refused value is not set");
}

/// Automation can write a whole number with a zero fraction. A refused number row says which numbers it takes.
#[trial]
fn whole_number_rows_take_a_zero_fraction_and_a_refusal_names_the_range() {
    let params = vec![
        Param::new("rays", "Rays", ParamKind::int(Some(0), Some(50), 15)),
        Param::new("copies", "Copies", ParamKind::int(Some(1), None, 1)),
        Param::new("kernel", "Kernel", ParamKind::grid(4, 0)),
        Param::new("opacity", "Opacity", ParamKind::range(0.0, 100.0, 50.0, SliderScale::Linear)).numeric_range(0.0..=400.0),
        Param::new("blur", "Blur", ParamKind::range(0.5, 9.5, 1.0, SliderScale::Linear)),
        Param::new("below", "Below", ParamKind::int(None, Some(-1), -1)),
        Param::new("any", "Any", ParamKind::int(None, None, 0)),
        Param::new("size", "Size", ParamKind::number(Some(0.25), None, 1.0, 1.0, 2)),
        Param::new("angle", "Angle", ParamKind::angle(0.0)),
        Param::new("gutter", "Gutter", ParamKind::optional_number(0.0, 72.0, None, 12.0, 0)),
        Param::new("channel", "Channel", ParamKind::channel(vec!["Red".to_owned(), "Green".to_owned()], 0)),
    ];
    let mut fields = DialogFields::new();
    let mut set = |field: &str, value: serde_json::Value| set_param_field(&params, &mut fields, field, value);
    assert_eq!(set("channel", json!(1.0)), Ok(()));
    assert_eq!(set("copies", json!(9_007_199_254_740_991.0)), Ok(()), "the largest whole number with no float beside it");
    assert!(set("copies", json!(9_007_199_254_740_992.0)).is_err());
    assert_eq!(set("rays", json!(4.0)), Ok(()));
    assert_eq!(set("kernel", json!([1.0, 2, -3.0, 0])), Ok(()));
    for (field, value, range) in [
        ("rays", json!(4.5), "a whole number from 0 to 50"),
        ("rays", json!(51.0), "a whole number from 0 to 50"),
        ("rays", json!(1e300), "a whole number from 0 to 50"),
        ("copies", json!(0), "a whole number of at least 1"),
        ("opacity", json!(401), "a number from 0 to 400"),
        ("blur", json!(10), "a number from 0.5 to 9.5"),
        ("below", json!(0), "a whole number of at most -1"),
        ("any", json!("two"), "it takes a whole number"),
        ("size", json!(0), "a number of at least 0.25"),
        ("angle", json!(181), "a number from -180 to 180"),
        ("gutter", json!(73), "a number from 0 to 72"),
        ("channel", json!(2.0), "a whole number from 0 to 1"),
    ] {
        let refused = set(field, value.clone()).expect_err("the row refuses it");
        assert!(refused.contains(field) && refused.ends_with(range), "{field} with {value}: {refused}");
    }
    assert!(set("kernel", json!([1.5, 0, 0, 0])).is_err(), "a cell with a fraction is refused");
    assert_eq!(fields.get("rays"), Some(&FieldValue::Int(4)), "the row keeps an integer");
    assert_eq!(fields.get("kernel"), Some(&FieldValue::Grid(vec![1, 2, -3, 0])));
}

// A row that resets its dependents removes them when its value changes, from the row or from automation before any
// pass; the value it already holds keeps them.
#[trial]
fn a_row_that_resets_drops_its_dependents_when_its_value_changes() {
    let documents = ParamKind::radio(vec![("0".into(), "First".into()), ("1".into(), "Second".into())], Some("0".into()));
    let params = vec![Param::new("source", "Source", documents).resets(["layer"]), Param::new("layer", "Layer", ParamKind::int(Some(0), None, 0))];
    let mut fields = DialogFields::new();
    set_param_field(&params, &mut fields, "source", json!("0")).expect("the source row takes an option");
    set_param_field(&params, &mut fields, "layer", json!(7)).expect("the layer row takes a number");
    set_param_field(&params, &mut fields, "source", json!("0")).expect("the same option");
    assert_eq!(fields.int("layer"), Some(7), "setting the held value keeps the dependent");
    set_param_field(&params, &mut fields, "source", json!("1")).expect("another option");
    assert!(!fields.contains("layer"), "another value removes the dependent before any pass");

    let values = Rc::new(RefCell::new(DialogFields::from_pairs([("source", FieldValue::Text("0".into())), ("layer", FieldValue::Int(7))])));
    let mut fixture = rows(params, &values);
    let first = fixture.by_label("First").expect("the first option");
    fixture.click(&first).settle();
    assert_eq!(values.borrow().int("layer"), Some(7), "a click on the chosen option keeps the dependent");
    let second = fixture.by_label("Second").expect("the second option");
    fixture.click(&second).settle();
    assert_eq!(values.borrow().text("source"), Some("1"));
    assert_ne!(values.borrow().int("layer"), Some(7), "a click on another option resets the dependent");
}

// A radio row is captioned by its label with its options in a column; with `options_in_row` its options stand side by
// side with no caption, and still pick the value.
#[trial]
fn a_radio_row_in_a_row_stands_its_options_side_by_side_without_a_caption() {
    let layouts =
        || ParamKind::radio(vec![("diagonal".into(), "Diagonal".into()), ("horizontal".into(), "Horizontal".into())], Some("diagonal".into()));
    let painted = |fixture: &Fixture, text: &str| fixture.texts().iter().any(|painted| painted.text == text);

    let values = Rc::new(RefCell::new(DialogFields::new()));
    let fixture = rows(vec![Param::new("layout", "Layout", layouts())], &values);
    let (first, second) = (fixture.by_label("Diagonal").expect("the first option"), fixture.by_label("Horizontal").expect("the second option"));
    assert!(painted(&fixture, "Layout"), "a radio row is captioned by its label");
    assert!(second.rect.top() >= first.rect.bottom(), "the options stand in a column");

    let values = Rc::new(RefCell::new(DialogFields::new()));
    let mut fixture = rows(vec![Param::new("layout", "Layout", layouts()).options_in_row()], &values);
    let (first, second) = (fixture.by_label("Diagonal").expect("the first option"), fixture.by_label("Horizontal").expect("the second option"));
    assert!(!painted(&fixture, "Layout"), "no caption over the options");
    assert!(second.rect.left() >= first.rect.right(), "the second option stands after the first");
    assert!((second.rect.center().y - first.rect.center().y).abs() < 1.0, "the options share one line");
    fixture.click(&second).settle();
    assert_eq!(values.borrow().text("layout"), Some("horizontal"));
}

// With `options_under_caption` a radio row keeps its caption, over the options, and stands the options side by side on
// one line under it, as a group title stands over its options.
#[trial]
fn a_radio_row_under_its_caption_stands_its_options_on_one_line_under_the_caption() {
    let layouts =
        || ParamKind::radio(vec![("diagonal".into(), "Diagonal".into()), ("horizontal".into(), "Horizontal".into())], Some("diagonal".into()));
    let values = Rc::new(RefCell::new(DialogFields::new()));
    let mut fixture = rows(vec![Param::new("layout", "Layout", layouts()).options_under_caption()], &values);
    let caption = fixture.texts().iter().find(|painted| painted.text == "Layout").map(|painted| painted.rect).expect("the caption is painted");
    let (first, second) = (fixture.by_label("Diagonal").expect("the first option"), fixture.by_label("Horizontal").expect("the second option"));
    assert!(first.rect.top() >= caption.bottom() - 0.5, "the options stand under the caption");
    assert!(second.rect.left() >= first.rect.right(), "the second option stands after the first");
    assert!((second.rect.center().y - first.rect.center().y).abs() < 1.0, "the options share one line");
    fixture.click(&second).settle();
    assert_eq!(values.borrow().text("layout"), Some("horizontal"));
}

// In an app whose captions over options take a colon, a title over options that stand under it is a group's title
// and keeps none, while a radio row's caption over its stacked options takes it.
#[trial]
fn a_title_over_options_under_it_takes_no_caption_colon() {
    use craft_ui::contract::HeadCaptionColon;
    use craft_ui::runtime::env::with_env;
    let radio = |key: &'static str, name: &'static str| {
        Param::new(key, name, ParamKind::radio(vec![("a".into(), "First".into()), ("b".into(), "Second".into())], Some("a".into())))
    };
    let params = vec![radio("audio", "Audio").options_under_caption(), radio("names", "Names")];
    let values = Rc::new(RefCell::new(DialogFields::new()));
    let mut fixture = Fixture::new(move |ui| {
        with_env(
            ui,
            |overrides| {
                overrides.values.set(HeadCaptionColon::Colon);
            },
            |ui| {
                let _ = ParamRows::new("Form", &params, Bind::bound(&mut *values.borrow_mut())).show(ui);
            },
        );
    });
    fixture.settle();
    let texts: Vec<String> = fixture.texts().iter().map(|painted| painted.text.to_string()).collect();
    assert!(texts.iter().any(|text| text == "Audio"), "the title over the options in a row reads bare: {texts:?}");
    assert!(!texts.iter().any(|text| text.starts_with("Audio") && text.len() > "Audio".len()), "the title took a colon: {texts:?}");
    assert!(texts.iter().any(|text| text.starts_with("Names") && text.len() > "Names".len()), "the stacked row's caption took no colon: {texts:?}");
}

// In a form whose rows share a label column, the options of a radio row start where the label of a check box row
// starts, past the label column, in each of the row's layouts.
#[trial]
fn a_radio_rows_options_start_in_the_control_column() {
    let pages = || ParamKind::radio(vec![("all".into(), "All".into()), ("range".into(), "Range".into())], Some("all".into()));
    let layouts = [
        ("captioned", Param::new("pages", "Pages", pages())),
        ("stacked", Param::new("pages", "Pages", pages()).stacked_options()),
        ("in a row", Param::new("pages", "Pages", pages()).options_in_row()),
    ];
    for (layout, radio) in layouts {
        let values = Rc::new(RefCell::new(DialogFields::new()));
        let params = vec![Param::new("title", "A long caption", ParamKind::text("")), Param::new("keep", "Keep", ParamKind::bool(false)), radio];
        let fixture = rows(params, &values);
        let left = |text: &str| {
            let painted = fixture.texts().iter().find(|painted| painted.text == text).unwrap_or_else(|| panic!("{layout}: the text {text}"));
            painted.rect.left()
        };
        let (caption, check, option) = (left("A long caption"), left("Keep"), left("All"));
        assert!(check > caption + 1.0, "{layout}: the check box row starts past the label column: {check} against {caption}");
        assert!((option - check).abs() < 0.5, "{layout}: the first option starts where the check box row starts: {option} against {check}");
    }
}

// A text row with `field_chars` asks for that many characters instead of the field length: a wide row's field is wider
// than a plain row's, and `0` keeps the field length.
#[trial]
fn a_text_row_takes_the_width_in_characters_it_asks_for() {
    let params = vec![
        Param::new("name", "Name", ParamKind::text("")),
        Param::new("text", "Text", ParamKind::text("CONFIDENTIAL")).field_chars(48),
        Param::new("plain", "Plain", ParamKind::text("")).field_chars(0),
    ];
    let values = Rc::new(RefCell::new(DialogFields::new()));
    let fixture = rows(params, &values);
    let width = |label: &str| fixture.by_label(label).unwrap_or_else(|| panic!("the {label} field")).rect.width();
    let (name, text, plain) = (width("Name"), width("Text"), width("Plain"));
    assert!(text > name, "the wide row's field is wider than the field length: {text} against {name}");
    assert!((plain - name).abs() < 0.5, "0 characters keep the field length: {plain} against {name}");
}

// A read-only row shows its text, selectable, and keeps no value.
#[trial]
fn a_read_only_row_shows_its_text_and_keeps_no_value() {
    let params = vec![Param::section("Camera Data"), Param::read_only_text("make", "Make", "Canon")];
    let values = Rc::new(RefCell::new(DialogFields::new()));
    let fixture = rows(params, &values);
    let tree = fixture.tree();
    let shown = tree.keys().into_iter().any(|key| tree.value_of(key) == Some("Canon"));
    assert!(shown, "the text is the value of a node");
    assert!(!values.borrow().contains("make"), "the row keeps no value");
}

/// An unlisted mode keeps its stored value until a listed mode is actually chosen, even when
/// the readable fallback already shows that listed mode's label.
#[trial]
fn a_blend_row_can_label_an_unlisted_mode_without_picking_it() {
    let values = Rc::new(RefCell::new(DialogFields::new()));
    let shown = values.clone();
    let mut fixture = Fixture::new(move |ui| {
        let modes = vec![
            (BlendKeyEntry::new("normal".to_owned(), BlendShortcut::Normal), "Normal".into()),
            (BlendKeyEntry::new("multiply".to_owned(), BlendShortcut::Multiply), "Multiply".into()),
        ];
        let kind = ParamKind::blend_with_unlisted_label(modes, Some("historical-mode".into()), "Normal");
        let params = vec![Param::new("mode", "Mode", kind)];
        let _ = ParamRows::new("Effect", &params, Bind::bound(&mut *shown.borrow_mut())).show(ui);
    });
    fixture.room(Vec2::new(800.0, 600.0)).settle();
    assert_eq!(values.borrow().text("mode"), Some("historical-mode"), "idle preserves the unlisted stored mode");
    assert!(fixture.texts().iter().any(|run| run.text == "Normal"), "the readable fallback is shown");
    let field = fixture.by_role(Role::COMBO_BOX).first().copied().expect("the blend field");
    fixture.click(&field).settle();
    let options = fixture.by_role(Role::LIST_BOX_OPTION);
    assert_eq!(options.len(), 2, "the stored value adds no popup option");
    fixture.key(Key::Escape, Modifiers::NONE).settle();
    assert_eq!(values.borrow().text("mode"), Some("historical-mode"), "cancel preserves the stored mode");
    let field = fixture.by_role(Role::COMBO_BOX).first().copied().expect("the blend field");
    fixture.click(&field).settle();
    let normal = fixture.by_label("Normal").expect("the actual Normal option");
    fixture.click(&normal).settle();
    assert_eq!(values.borrow().text("mode"), Some("normal"), "an explicit same-label pick repairs the stored mode");
}

/// The blend keys work inside the dialog's modal layer, on the first Blend row only: Shift+= steps to the next mode,
/// Shift+Alt+M picks Multiply, and a second Blend row does not move.
#[trial]
fn a_blend_row_steps_and_picks_by_its_keys_inside_the_dialog() {
    let modes = || -> Vec<(BlendKeyEntry<String>, Label)> {
        vec![
            (BlendKeyEntry::new("normal".to_owned(), BlendShortcut::Normal), "Normal".into()),
            (BlendKeyEntry::new("dissolve".to_owned(), BlendShortcut::Dissolve), "Dissolve".into()),
            (BlendKeyEntry::new("multiply".to_owned(), BlendShortcut::Multiply), "Multiply".into()),
        ]
    };
    let values = Rc::new(RefCell::new(DialogFields::new()));
    let shown = values.clone();
    let mut fixture = Fixture::new(move |ui| {
        // Every frame runs a second pass: a key press steps the mode once, because the pass that takes the press is
        // the only one that applies it.
        if ui.ctx().current_pass_index() == 0 {
            ui.ctx().request_discard("a second pass in the frame");
        }
        let params =
            vec![Param::new("mode", "Mode", ParamKind::blend(modes(), None)), Param::new("other", "Other Mode", ParamKind::blend(modes(), None))];
        let _ = ParamDialog::new("blend", "Blend", params).values(Bind::bound(&mut *shown.borrow_mut())).show(ui);
    });
    fixture.settle();
    let held = |key: &str| values.borrow().text(key).map(str::to_owned);
    assert_eq!(held("mode").as_deref(), Some("normal"), "a Blend row opens on its first mode");

    fixture.key(Key::Equals, Modifiers::SHIFT).settle();
    assert_eq!(held("mode").as_deref(), Some("dissolve"), "Shift+= steps to the next mode");
    fixture.key(Key::M, Modifiers::SHIFT | Modifiers::ALT).settle();
    assert_eq!(held("mode").as_deref(), Some("multiply"), "Shift+Alt+M picks Multiply");
    assert_eq!(held("other").as_deref(), Some("normal"), "a second Blend row does not move");

    // A greyed mode (#13852): the keys step past it and its letter picks nothing; the closed list's Down skips it too.
    let values = Rc::new(RefCell::new(DialogFields::new()));
    let shown = values.clone();
    let mut fixture = Fixture::new(move |ui| {
        let params = vec![Param::new("mode", "Mode", ParamKind::blend(modes(), None)).disabled_options(["dissolve"])];
        let _ = ParamDialog::new("blend", "Blend", params).values(Bind::bound(&mut *shown.borrow_mut())).show(ui);
    });
    fixture.settle();
    let held = || values.borrow().text("mode").map(str::to_owned);
    fixture.key(Key::Equals, Modifiers::SHIFT).settle();
    assert_eq!(held().as_deref(), Some("multiply"), "Shift+= steps past the greyed Dissolve");
    fixture.key(Key::Minus, Modifiers::SHIFT).settle();
    assert_eq!(held().as_deref(), Some("normal"), "Shift+- steps back past it");
    fixture.key(Key::I, Modifiers::SHIFT | Modifiers::ALT).settle();
    assert_eq!(held().as_deref(), Some("normal"), "the greyed mode's letter picks nothing");
    // Tab to the Mode list: the closed list's role types ahead and moves with the arrows.
    for _ in 0..4 {
        if fixture.focused_role().is_some_and(|role| role.type_ahead && role.moves) {
            break;
        }
        fixture.key(Key::Tab, Modifiers::NONE).settle();
    }
    fixture.key(Key::ArrowDown, Modifiers::NONE).settle();
    assert_eq!(held().as_deref(), Some("multiply"), "Down on the closed list skips the greyed mode");
}

/// A captionless preview and a text field still share a row when the dialog has room for both.
#[trial]
fn a_full_width_preview_fits_beside_its_name_field() {
    use craft_ui::contract::Show as _;
    use craft_ui::display::{Picture, PictureSize};
    use craft_ui::list::ThumbSize;

    let choices = vec![
        Param::custom("preview", Label::Empty, |ui, _, _| {
            let render = || egui::ColorImage::filled([64, 64], Color32::BLACK);
            Picture::new("Shape preview", 0, render).extent(PictureSize::Sample(ThumbSize::Large)).checker(false).show(ui)
        })
        .full_width()
        .beside_next(),
        Param::new("name", "Name", ParamKind::text("Shape 1")),
    ];
    let mut fixture = Fixture::new(move |ui| {
        let _ = ParamDialog::new("shapeName", "Shape Name", choices.clone()).show(ui);
    });
    fixture.room(Vec2::new(1400.0, 900.0)).settle();

    let preview = fixture.by_label("Shape preview").expect("the named preview").rect;
    let name = fixture
        .by_role(Role::TEXT_INPUT)
        .into_iter()
        .find(|target| fixture.tree().name_of(target.node) == Some("Name"))
        .expect("the Name field")
        .rect;
    assert!(preview.is_positive() && name.is_positive(), "both controls are visible: {preview:?}, {name:?}");
    assert!(preview.right() <= name.left(), "the preview is to the left of Name: {preview:?}, {name:?}");
    assert!(preview.top() < name.bottom() && name.top() < preview.bottom(), "the pair shares a line: {preview:?}, {name:?}");
}

#[trial]
fn paired_parameter_fields_15539_keep_their_controls_and_values() {
    let values = Rc::new(RefCell::new(DialogFields::new()));
    let shown = values.clone();
    let mut fixture = Fixture::new(move |ui| {
        let modes = vec![
            (BlendKeyEntry::new("normal".to_owned(), BlendShortcut::Normal), "Normal".into()),
            (BlendKeyEntry::new("multiply".to_owned(), BlendShortcut::Multiply), "Multiply".into()),
        ];
        let params = vec![
            Param::new("name", "Name", ParamKind::text("Layer 1")),
            Param::new("mode", "Mode", ParamKind::blend(modes, Some("normal".into()))).beside_next(),
            Param::new("opacity", "Opacity", ParamKind::number(Some(0.0), Some(100.0), 100.0, 1.0, 0)).enabled_when("mode", "multiply"),
            Param::new("neutral", "Fill with neutral color", ParamKind::bool(false)).enabled_when_in("mode", ["multiply".to_owned()]),
        ];
        let _ = ParamDialog::new("newLayer", "New Layer", params).values(Bind::bound(&mut *shown.borrow_mut())).show(ui);
    });
    fixture.scale(Scale::new(1.25)).room(Vec2::new(1280.0, 800.0)).settle();

    let mode = fixture.by_role(Role::COMBO_BOX).into_iter().find(|target| fixture.tree().name_of(target.node) == Some("Mode")).expect("mode");
    let opacity =
        fixture.by_role(Role::SPIN_BUTTON).into_iter().find(|target| fixture.tree().name_of(target.node) == Some("Opacity")).expect("opacity");
    assert!((mode.center().y - opacity.center().y).abs() < 1.0, "Mode and Opacity share a row");
    assert!(mode.rect.right() <= opacity.rect.left(), "Mode and Opacity have separate hit areas");

    assert!(fixture.tree().is_disabled_key(opacity.node), "Normal has a disabled paired Opacity field");
    fixture.click_at(opacity.center()).settle();
    fixture.type_text("42").settle();
    assert_eq!(values.borrow().number("opacity"), Some(100.0), "a disabled neighbor ignores input");

    fixture.click(&mode).settle();
    let multiply = fixture.by_label("Multiply").expect("the mode option");
    fixture.click(&multiply).settle();
    let opacity = fixture.by_label("Opacity").expect("the paired field remains present");
    assert!(!fixture.tree().is_disabled_key(opacity.node), "the original predicate enables Opacity");
    assert_eq!(values.borrow().text("mode"), Some("multiply"));
    fixture.click(&opacity).settle();
    fixture.key(Key::A, Modifiers::COMMAND).type_text("42").key(Key::Tab, Modifiers::NONE).settle();
    assert_eq!(values.borrow().number("opacity"), Some(42.0));
    assert_eq!(values.borrow().text("mode"), Some("multiply"));
}

#[trial]
fn paired_parameter_fields_15539_leave_no_gap_when_both_are_hidden() {
    let before = Param::new("before", "Before", ParamKind::text("one"));
    let after = Param::new("after", "After", ParamKind::text("two"));
    let values = Rc::new(RefCell::new(DialogFields::new()));
    let hidden = rows(
        vec![
            before.clone(),
            Param::new("mode", "Mode", ParamKind::text("Normal")).visible_when("show", true).beside_next(),
            Param::new("opacity", "Opacity", ParamKind::int(Some(0), Some(100), 100)).visible_when("show", true),
            after.clone(),
        ],
        &values,
    );
    let center_y = |fixture: &Fixture, name: &str| fixture.by_label(name).expect(name).center().y;
    let gap = |fixture: &Fixture| center_y(fixture, "After") - center_y(fixture, "Before");
    assert!(hidden.by_label("Mode").is_none() && hidden.by_label("Opacity").is_none());
    let absent = rows(vec![before, after], &Rc::new(RefCell::new(DialogFields::new())));
    assert_eq!(gap(&hidden), gap(&absent), "a hidden pair uses no space");
}

/// `separated_at(index)` draws the framework's list separator before that option of a choice row's open list and
/// between no other two: a separator placed by the wrong index, or one drawn on every option, would split the standard
/// paper sizes from the wrong neighbour.
#[trial]
fn a_choice_row_draws_its_separator_before_the_named_option() {
    let sizes: Vec<(String, Label)> = [("letter", "Letter"), ("legal", "Legal"), ("a4", "A4"), ("custom", "Custom")]
        .into_iter()
        .map(|(id, label)| (id.to_owned(), label.into()))
        .collect();
    let params = vec![Param::new("paper", "Paper Size", ParamKind::choice(sizes, Some("letter".to_owned()))).separated_at(3)];
    let values = Rc::new(RefCell::new(DialogFields::new()));
    let shown = values.clone();
    let mut fixture = Fixture::new(move |ui| {
        let _ = ParamRows::new("Page Setup", &params, Bind::bound(&mut *shown.borrow_mut())).show(ui);
    });
    fixture.room(Vec2::new(1200.0, 800.0));
    fixture.settle();
    let field = fixture.by_role(Role::COMBO_BOX).first().copied().expect("the choice field shows");
    fixture.click(&field);
    fixture.idle(3);

    let line_of = |fixture: &Fixture, text: &str| {
        let run = fixture.texts().iter().rev().find(|run| run.text == text).unwrap_or_else(|| panic!("the list shows {text}"));
        run.rect
    };
    let (letter, legal, a4, custom) = (line_of(&fixture, "Letter"), line_of(&fixture, "Legal"), line_of(&fixture, "A4"), line_of(&fixture, "Custom"));
    // The separator is a row of its own in the open list: the step from A4 to Custom is wider than the step between two
    // options with none between them, and those two steps are equal.
    let plain = legal.top() - letter.top();
    assert!((a4.top() - legal.top() - plain).abs() < 0.5, "no separator between Legal and A4: {letter:?} {legal:?} {a4:?}");
    assert!(custom.top() - a4.top() > plain + 1.0, "a separator between A4 and Custom: A4 {a4:?}, Custom {custom:?}, plain step {plain}");
}

/// A pattern row shows the first pattern for a stored id the rows lack without writing it, a pick writes the pattern's
/// id, and a group header takes no pick.
#[trial]
fn a_pattern_row_picks_its_pattern() {
    let rows = PresetSource::new(
        (),
        PresetFns::new(|_, _| {
            vec![
                PresetRow::group("nature".to_owned(), "Nature", 0),
                PresetRow::item("grass".to_owned(), "Grass", 1),
                PresetRow::item("sand".to_owned(), "Sand", 1),
            ]
        }),
    );
    let values = Rc::new(RefCell::new(DialogFields::from_pairs([("fill", "ghost")])));
    let shown = values.clone();
    let params = vec![Param::new("fill", "Fill", ParamKind::pattern(None))];
    let mut fixture = Fixture::new(move |ui| {
        let _ = ParamRows::new("Form", &params, Bind::bound(&mut *shown.borrow_mut())).patterns(&rows).show(ui);
    });
    fixture.room(Vec2::new(1200.0, 800.0));
    fixture.settle();
    let held = || values.borrow().text("fill").map(str::to_owned);
    assert_eq!(held().as_deref(), Some("ghost"), "showing the first pattern writes nothing");

    let field = fixture.by_role(Role::COMBO_BOX).first().copied().expect("the pattern field shows");
    assert_eq!(fixture.tree().value_of(field.node), Some("Grass"), "a stored id the rows lack shows the first pattern");
    fixture.click(&field);
    fixture.idle(3);
    let sand = fixture.by_label("Sand").expect("the popover lists the patterns");
    fixture.click(&sand);
    fixture.idle(3);
    assert_eq!(held().as_deref(), Some("sand"), "a pick writes the pattern's id");

    fixture.click(&field);
    fixture.idle(3);
    let group = fixture.by_label("Nature").expect("the popover lists the group");
    fixture.click(&group);
    fixture.idle(3);
    assert_eq!(held().as_deref(), Some("sand"), "a group header writes nothing");
}

/// A color row with opacity holds four components: its default, an automation set and a picked color carry the
/// opacity, a row without opacity keeps three, and stored values read back in their own shapes.
#[trial]
fn a_color_row_with_opacity_holds_four_components() {
    let params = vec![
        Param::new("fill", "Fill", ParamKind::color_with_alpha(Some([1.0, 0.0, 0.0, 0.5]))),
        Param::new("stroke", "Stroke", ParamKind::color_with_alpha(None)),
        Param::new("tint", "Tint", ParamKind::color(Some([0.0, 0.0, 1.0]))),
    ];
    let mut fields = DialogFields::new();
    open_fields(&params, &mut fields);
    assert_eq!(fields.get("fill"), Some(&FieldValue::Rgba([1.0, 0.0, 0.0, 0.5])), "the default opens with its opacity");
    assert_eq!(fields.get("stroke"), None, "a row without a default stays unset");
    assert_eq!(fields.get("tint"), Some(&FieldValue::Color([0.0, 0.0, 1.0])), "a row without opacity keeps three components");
    assert!(!params[0].accepts("fill", &FieldValue::Color([1.0, 0.0, 0.0])), "a row with opacity refuses three components");
    assert!(!params[2].accepts("tint", &FieldValue::Rgba([0.0, 0.0, 1.0, 0.5])), "a row without opacity refuses four");

    set_param_field(&params, &mut fields, "fill", json!([0.0, 1.0, 0.0, 0.25])).expect("the row takes four components");
    assert_eq!(fields.rgba("fill"), Some([0.0, 1.0, 0.0, 0.25]));
    assert!(set_param_field(&params, &mut fields, "fill", json!([0.0, 1.0, 0.0])).is_err(), "three components are refused");
    assert!(set_param_field(&params, &mut fields, "fill", json!([0.0, 1.0, 0.0, 1.5])).is_err(), "an opacity over 1 is refused");
    assert!(set_param_field(&params, &mut fields, "fill", json!([0.0, 1.0, 0.0, -0.5])).is_err(), "a negative opacity is refused");

    set_color_field(&params, &mut fields, "fill", craft_theme::Srgba::rgb(0.0, 0.0, 1.0));
    assert_eq!(fields.rgba("fill"), Some([0.0, 0.0, 1.0, 0.25]), "a picked color keeps the row's opacity");
    set_color_field(&params, &mut fields, "stroke", craft_theme::Srgba::new(1.0, 1.0, 1.0, 0.1));
    assert_eq!(fields.rgba("stroke"), Some([1.0, 1.0, 1.0, 1.0]), "an unset row takes its starting opacity, not the picker's");

    fields.set("kernel", FieldValue::Grid(vec![1, 0, 0, 1]));
    let stored = serde_json::to_string(&fields).expect("the fields serialize");
    let read: DialogFields = serde_json::from_str(&stored).expect("the fields read back");
    assert_eq!(read, fields, "four components read back as a color with opacity, four integers as a grid");

    let written: DialogFields = serde_json::from_str(r#"{"fill": [1, 0, 0, 1], "stroke": [0, 0, 1, 2]}"#).expect("the map reads");
    assert_eq!(written.rgba("fill"), Some([1.0, 0.0, 0.0, 1.0]), "four integers read as a color with opacity");
    let kept = ParamDialog::remembered(&params, &written);
    assert_eq!(kept.get("fill"), Some(&FieldValue::Rgba([1.0, 0.0, 0.0, 1.0])), "a stored opaque color written as integers is kept");
    assert_eq!(kept.get("stroke"), None, "a stored opacity over 1 is dropped");
}

/// The value a number row commits for unreadable text is remembered as it is, outside the row's bounds too; any other
/// value past the bounds is still dropped.
#[trial]
fn a_number_row_remembers_its_unreadable_value_outside_its_bounds() {
    let row = || Param::new("factor", "Factor", ParamKind::number(Some(1.0), Some(100.0), 50.0, 1.0, 1));
    let mut fields = DialogFields::default();
    fields.set("factor", FieldValue::Number(0.0));
    assert_eq!(ParamDialog::remembered(&[row().unreadable_as(0.0)], &fields).number("factor"), Some(0.0), "the fallback is kept");
    assert_eq!(ParamDialog::remembered(&[row().unreadable_as(3.0)], &fields).number("factor"), None, "another value past the bounds is dropped");
    assert_eq!(ParamDialog::remembered(&[row()], &fields).number("factor"), None, "a row without the fallback drops it");
}

/// The opacity field beside a color row with opacity sets the alpha and keeps the color, held to 0 to 100 percent;
/// it takes no input while the row has no color, and a row without opacity has no such field.
#[trial]
fn the_opacity_field_of_a_color_row_sets_its_alpha() {
    let params = vec![
        Param::new("fill", "Fill", ParamKind::color_with_alpha(Some([1.0, 0.0, 0.0, 0.5]))),
        Param::new("stroke", "Stroke", ParamKind::color_with_alpha(None)),
        Param::new("tint", "Tint", ParamKind::color(Some([0.0, 0.0, 1.0]))),
    ];
    let values = Rc::new(RefCell::new(DialogFields::new()));
    let mut fixture = rows(params, &values);
    let enter = |fixture: &mut Fixture, label: &str, text: &str| {
        let field = fixture.by_label(label).expect("the opacity field");
        fixture.click(&field).settle();
        fixture.key(Key::A, Modifiers::COMMAND).type_text(text).key(Key::Tab, Modifiers::NONE).settle();
    };
    enter(&mut fixture, "Fill opacity", "25");
    assert_eq!(values.borrow().rgba("fill"), Some([1.0, 0.0, 0.0, 0.25]), "the typed opacity sets the alpha");
    enter(&mut fixture, "Fill opacity", "150");
    assert_eq!(values.borrow().rgba("fill"), Some([1.0, 0.0, 0.0, 1.0]), "an opacity over 100 percent is held to opaque");
    enter(&mut fixture, "Stroke opacity", "40");
    assert_eq!(values.borrow().get("stroke"), None, "an unset row takes no opacity");
    assert!(fixture.by_label("Tint opacity").is_none(), "a row without opacity has no opacity field");
}

/// Rows that follow one unit choice show the same base value in the chosen unit and store the base value; a typed
/// zero on a row with no lower bound reaches the value.
#[trial]
fn rows_in_a_shared_unit_follow_the_units_row() {
    let units =
        || vec![NumberUnit::new("cm", UnitKind::Centimetres, "Centimeters", 72.0 / 2.54), NumberUnit::new("in", UnitKind::Inches, "Inches", 72.0)];
    let choice = ParamKind::choice(vec![("cm".into(), "Centimeters".into()), ("in".into(), "Inches".into())], Some("cm".into()));
    let params = vec![
        Param::new("units", "Units", choice),
        Param::number_in_units("width", "Width", 72.0, 1.0, 2, "units", units()),
        Param::number_in_units("height", "Height", 144.0, 1.0, 2, "units", units()),
    ];
    let values = Rc::new(RefCell::new(DialogFields::new()));
    let mut fixture = rows(params, &values);
    let enter = |fixture: &mut Fixture, label: &str, text: &str| {
        let field = fixture.by_label(label).expect("the number row");
        fixture.click(&field).settle();
        fixture.key(Key::A, Modifiers::COMMAND).type_text(text).key(Key::Enter, Modifiers::NONE).settle();
    };
    enter(&mut fixture, "Width", "2.54");
    assert!((values.borrow().number("width").unwrap() - 72.0).abs() < 1e-6, "2.54 cm is 72 points");
    values.borrow_mut().set("units", FieldValue::Text("in".into()));
    fixture.settle();
    assert_eq!(values.borrow().number("height"), Some(144.0), "the unit change keeps the stored value");
    enter(&mut fixture, "Height", "3");
    assert!((values.borrow().number("height").unwrap() - 216.0).abs() < 1e-6, "3 in is 216 points");
    enter(&mut fixture, "Width", "0");
    assert_eq!(values.borrow().number("width"), Some(0.0), "a typed zero reaches the value");
}

/// An optional number row has no value until its Custom box is on; a typed value is held to the bounds, and the value
/// typed before the box went off comes back when it goes on again.
#[trial]
fn an_optional_number_is_held_to_its_bounds_and_remembered_while_off() {
    let params = vec![Param::new("quality", "Quality", ParamKind::optional_number(0.0, 12.0, None, 5.0, 0))];
    let values = Rc::new(RefCell::new(DialogFields::new()));
    let mut fixture = rows(params, &values);
    assert_eq!(values.borrow().number("quality"), None, "the default is no value");
    let toggle = |fixture: &mut Fixture| {
        let custom = fixture.by_label("Custom").expect("the Custom check box");
        fixture.click(&custom).settle();
    };
    let enter = |fixture: &mut Fixture, text: &str| {
        let field = fixture.by_label("Quality").expect("the number field");
        fixture.click(&field).settle();
        fixture.key(Key::A, Modifiers::COMMAND).type_text(text).key(Key::Tab, Modifiers::NONE).settle();
    };
    toggle(&mut fixture);
    assert_eq!(values.borrow().number("quality"), Some(5.0), "the box on starts from the initial value");
    enter(&mut fixture, "-5");
    assert_eq!(values.borrow().number("quality"), Some(0.0), "a value below the bounds is held to the least");
    enter(&mut fixture, "99");
    assert_eq!(values.borrow().number("quality"), Some(12.0), "a value above the bounds is held to the greatest");
    enter(&mut fixture, "7");
    toggle(&mut fixture);
    assert_eq!(values.borrow().number("quality"), None, "the box off leaves no value");
    toggle(&mut fixture);
    assert_eq!(values.borrow().number("quality"), Some(7.0), "the box on again brings back the value typed before");
}

/// A cleared Number row keeps its value, unless its codec reads empty text as a number (`NumberCodec::empty_as`): then
/// the cleared field commits that number.
#[trial]
fn a_cleared_number_row_commits_its_codecs_empty_value() {
    let percent = |text: &str| text.strip_suffix('%').and_then(|digits| digits.trim().parse::<f64>().ok());
    let opacity = craft_behavior::NumberCodec::new(craft_behavior::Reader::new(), 0).or_parse(percent).empty_as(0.0);
    let params = vec![
        Param::number("plain", "Plain", 100.0, 1.0, 0).bounds(Some(0.0), Some(100.0)),
        Param::number("opacity", "Opacity", 100.0, 1.0, 0).bounds(Some(0.0), Some(100.0)).codec(opacity),
    ];
    let values = Rc::new(RefCell::new(DialogFields::new()));
    let mut fixture = rows(params, &values);
    let enter = |fixture: &mut Fixture, label: &str, text: &str| {
        let field = fixture.by_label(label).expect("the number field");
        fixture.click(&field).settle();
        fixture.key(Key::A, Modifiers::COMMAND).key(Key::Backspace, Modifiers::NONE).type_text(text).key(Key::Tab, Modifiers::NONE).settle();
    };
    for label in ["Plain", "Opacity"] {
        enter(&mut fixture, label, "60");
    }
    assert_eq!((values.borrow().number("plain"), values.borrow().number("opacity")), (Some(60.0), Some(60.0)));
    enter(&mut fixture, "Plain", "");
    let field = fixture.by_label("Opacity").expect("the number field");
    fixture.click(&field).settle();
    fixture.key(Key::A, Modifiers::COMMAND).key(Key::Backspace, Modifiers::NONE).settle();
    assert_eq!(values.borrow().number("opacity"), Some(60.0), "the empty value is not applied before the commit");
    fixture.key(Key::Tab, Modifiers::NONE).settle();
    assert_eq!(values.borrow().number("plain"), Some(60.0), "a cleared row without an empty value keeps its value");
    assert_eq!(values.borrow().number("opacity"), Some(0.0), "a cleared row with an empty value commits it");
    enter(&mut fixture, "Opacity", "50%");
    assert_eq!(values.borrow().number("opacity"), Some(50.0), "the codec's second reader still runs");
}

// A text row with `max_chars` stops typing at its limit, and the host's `set` refuses longer text; the limit counts
// characters, not bytes.
#[trial]
fn a_text_row_with_a_limit_refuses_longer_text() {
    let params = vec![Param::new("code", "Code", ParamKind::text("")).max_chars(4).mono()];
    let values = Rc::new(RefCell::new(DialogFields::new()));
    let mut fixture = rows(params.clone(), &values);
    let field = fixture.by_label("Code").expect("the code row has a field");
    fixture.click(&field).settle();
    fixture.type_text("abcdefgh").settle();
    assert_eq!(values.borrow().text("code"), Some("abcd"), "the field stops at the limit");

    assert!(params[0].accepts("code", &FieldValue::Text("abcd".into())), "text at the limit fits");
    assert!(params[0].accepts("code", &FieldValue::Text("éééé".into())), "four characters of two bytes each fit");
    assert!(!params[0].accepts("code", &FieldValue::Text("abcde".into())), "text past the limit is refused");

    let mut fields = DialogFields::new();
    set_param_field(&params, &mut fields, "code", json!("wxyz")).expect("text at the limit is set");
    let refused = set_param_field(&params, &mut fields, "code", json!("wxyz1"));
    assert!(refused.is_err(), "longer text is refused: {refused:?}");
    assert_eq!(fields.text("code"), Some("wxyz"), "the refused text is not set");
}

/// photocraft#15540: a parameter dialog opens with its first field's whole text selected, so typing right away replaces
/// the value: a text row (New Layer's Name) and a slider row's number (Gaussian Blur's Radius).
#[trial]
fn typing_in_a_freshly_opened_parameter_dialog_replaces_its_first_field() {
    let values = Rc::new(RefCell::new(DialogFields::new()));
    let shown = values.clone();
    let mut fixture = Fixture::new(move |ui| {
        let params = vec![
            Param::new("name", "Name", ParamKind::text("Layer 1")),
            Param::new("radius", "Radius", ParamKind::range(0.1, 1000.0, 1.0, SliderScale::Log)),
        ];
        let _ = ParamDialog::new("newLayer", "New Layer", params).values(Bind::bound(&mut *shown.borrow_mut())).show(ui);
    });
    fixture.settle();
    fixture.type_text("Sky").settle();
    assert_eq!(values.borrow().text("name"), Some("Sky"), "typing replaced the name");

    let values = Rc::new(RefCell::new(DialogFields::new()));
    let shown = values.clone();
    let mut fixture = Fixture::new(move |ui| {
        let params = vec![Param::new("radius", "Radius", ParamKind::range(0.1, 1000.0, 1.0, SliderScale::Log))];
        let _ = ParamDialog::new("gaussianBlur", "Gaussian Blur", params).values(Bind::bound(&mut *shown.borrow_mut())).show(ui);
    });
    fixture.settle();
    fixture.type_text("7").key(Key::Tab, Modifiers::NONE).settle();
    assert_eq!(values.borrow().number("radius"), Some(7.0), "typing replaced the radius");
}

/// DeckCraft's comment box: a dialog that opens on a multi-line field leaves its text unselected with the caret at the
/// start, so typing adds before the text instead of replacing it; a full-width multi-line row's field spans the form,
/// wider than a captioned row's field.
#[trial]
fn a_dialog_opening_on_a_multi_line_field_starts_at_its_first_line_across_the_form() {
    let values = Rc::new(RefCell::new(DialogFields::new()));
    let shown = values.clone();
    let mut fixture = Fixture::new(move |ui| {
        let params = vec![
            Param::new("text", "Comment", ParamKind::text("first line\nsecond line")).multiline(4).full_width(),
            Param::new("name", "A long caption for a name", ParamKind::text("")),
        ];
        let _ = ParamDialog::new("comment", "New Comment", params).values(Bind::bound(&mut *shown.borrow_mut())).show(ui);
    });
    fixture.settle();
    let width = |label: &str| fixture.by_label(label).unwrap_or_else(|| panic!("the {label} field")).rect.width();
    let (text, name) = (width("Comment"), width("A long caption for a name"));
    assert!(text > name, "the full-width multi-line field spans the form: {text} against {name}");
    fixture.type_text("New ").settle();
    assert_eq!(values.borrow().text("text"), Some("New first line\nsecond line"), "typing went in at the start, the text kept");
}

/// A fixture showing `params` as rows over `values`, logging the edit events of every pass as `(phase, gesture)`. While
/// `twice` is on, every frame runs a second pass.
fn logged_rows(params: Vec<Param>, values: &Rc<RefCell<DialogFields>>, twice: bool) -> (Fixture, Rc<RefCell<Vec<EditEvent<DialogFields>>>>) {
    let (shown, log) = (values.clone(), Rc::new(RefCell::new(Vec::new())));
    let out = log.clone();
    let mut fixture = Fixture::new(move |ui| {
        if twice && ui.ctx().current_pass_index() == 0 {
            ui.ctx().request_discard("a second pass in the frame");
        }
        let shown = ParamRows::new("Form", &params, Bind::bound(&mut *shown.borrow_mut())).show(ui);
        out.borrow_mut().extend(shown.events);
    });
    fixture.settle();
    (fixture, log)
}

// A resettable row's label has a reset dot while the value differs from the default; a double press on the label (the
// dot's gesture) restores the default as one edit, and one on an unchanged row changes nothing.
#[trial]
fn a_resettable_row_shows_its_dot_only_while_changed_and_its_press_restores_the_default() {
    let params = vec![Param::new("radius", "Radius", ParamKind::range(0.0, 100.0, 10.0, SliderScale::Linear)).resettable()];
    let values = Rc::new(RefCell::new(DialogFields::new()));
    let (mut fixture, log) = logged_rows(params, &values, false);
    let label_at =
        |fixture: &Fixture| fixture.texts().iter().find(|text| text.text == "Radius").map(|text| text.rect.center()).expect("the row's label");
    let reset = |fixture: &mut Fixture| {
        let at = label_at(fixture);
        fixture.click_at(at);
        fixture.click_at(at).settle();
    };
    reset(&mut fixture);
    assert_eq!(values.borrow().number("radius"), Some(10.0), "a reset of an unchanged row changes nothing");
    assert!(log.borrow().is_empty(), "and files no edit");

    values.borrow_mut().set("radius", FieldValue::Number(40.0));
    fixture.settle();
    reset(&mut fixture);
    assert_eq!(values.borrow().number("radius"), Some(10.0), "the press restores the default");
    assert_eq!(log.borrow().len(), 1, "as one edit: {:?}", log.borrow());
}

// A resettable range row with stacked sliders has its reset dot after its caption, as an inline one does: a click on it
// restores the default as one edit. A row that is not resettable has no dot.
#[trial]
fn a_stacked_resettable_range_row_restores_its_default_from_its_dot() {
    for resettable in [false, true] {
        let row = Param::new("radius", "Radius", ParamKind::range(0.0, 100.0, 10.0, SliderScale::Linear));
        let params = vec![if resettable { row.resettable() } else { row }];
        let values = Rc::new(RefCell::new(DialogFields::from_pairs([("radius", 40.0)])));
        let log: Rc<RefCell<Vec<EditEvent<DialogFields>>>> = Rc::default();
        let (shown, out) = (values.clone(), log.clone());
        let mut fixture = Fixture::new(move |ui| {
            let layout = craft_ui::form::SliderFieldLayout::Stacked;
            let shown = ParamRows::new("Form", &params, Bind::bound(&mut *shown.borrow_mut())).sliders(layout).show(ui);
            out.borrow_mut().extend(shown.events);
        });
        fixture.settle();
        let caption = fixture.texts().iter().find(|text| text.text == "Radius").map(|text| text.rect).expect("the row's caption");
        // The slider's round thumb is on the line below.
        let dot = fixture.frame_shapes().into_iter().find_map(|shape| match shape {
            Shape::Circle(circle) if caption.y_range().contains(circle.center.y) => Some(circle.center),
            _ => None,
        });
        assert_eq!(dot.is_some(), resettable, "a stacked row shows the dot only when it is resettable");
        let Some(dot) = dot else { continue };
        fixture.click_at(dot).settle();
        assert_eq!(values.borrow().number("radius"), Some(10.0), "the dot restores the default");
        assert_eq!(log.borrow().len(), 1, "as one edit: {:?}", log.borrow());
    }
}

/// What a probe row saw: nothing yet, its key unmarked or its key marked mixed.
const UNSEEN: u8 = 0;
const SEEN_PLAIN: u8 = 1;
const SEEN_MIXED: u8 = 2;

/// A custom row that records whether its key was marked mixed when it drew.
fn mixed_probe(seen: &Arc<AtomicU8>) -> Param {
    let seen = Arc::clone(seen);
    Param::custom("probe", "Probe", move |ui, fields, _| {
        seen.store(if fields.is_mixed("probe") { SEEN_MIXED } else { SEEN_PLAIN }, Ordering::Relaxed);
        ui.label("probe")
    })
}

// A key marked mixed shows blank, stays out of the answer and the opening fill; an edit makes it concrete; Reset marks
// it again; a custom row reads the mark from its fields until an edit.
#[trial]
fn a_mixed_key_shows_mixed_stays_out_of_the_answer_and_a_custom_row_sees_it_until_an_edit() {
    let seen = Arc::new(AtomicU8::new(UNSEEN));
    let params = vec![
        Param::number("width", "Width", 640.0, 1.0, 0),
        Param::new("method", "Method", ParamKind::choice(vec![("spin".into(), "Spin".into()), ("zoom".into(), "Zoom".into())], None)),
        mixed_probe(&seen),
    ];
    let values = Rc::new(RefCell::new(DialogFields::new()));
    for key in ["width", "method", "probe"] {
        values.borrow_mut().set_mixed(key);
    }
    values.borrow_mut().snapshot();
    let (mut fixture, _) = logged_rows(params, &values, false);
    assert!(["width", "method"].iter().all(|key| !values.borrow().contains(key)), "the opening fill skips a marked key");
    assert!(
        serde_json::to_value(&*values.borrow()).is_ok_and(|answer| answer.as_object().is_some_and(|map| !map.contains_key("width"))),
        "a marked key is absent from the answer"
    );
    assert_eq!(seen.load(Ordering::Relaxed), SEEN_MIXED, "a custom row reads the mark from its fields");

    let field = fixture.by_label("Width").expect("the width row");
    fixture.click(&field).settle();
    fixture.key(Key::A, Modifiers::COMMAND).type_text("5").key(Key::Tab, Modifiers::NONE).settle();
    assert_eq!(values.borrow().number("width"), Some(5.0), "an edit makes the key concrete");
    assert!(!values.borrow().is_mixed("width"), "and clears its mark");

    values.borrow_mut().set("probe", FieldValue::Int(1));
    fixture.settle();
    assert_eq!(seen.load(Ordering::Relaxed), SEEN_PLAIN, "the custom row sees the mark gone after an edit");

    assert!(values.borrow_mut().reset(), "Reset changes the values");
    assert!(values.borrow().is_mixed("width") && !values.borrow().contains("width"), "Reset marks the key again");
}

// A drag of a slider is one gesture: one begin, updates and one commit with one gesture id, a second pass of every
// frame lifts nothing new, Escape cancels with the whole values from before, and a typed value, which applies as it is
// typed, lifts as the field's one gesture.
#[trial]
fn a_row_drag_lifts_to_one_gesture_and_a_typed_value_to_the_fields_one() {
    let params =
        vec![Param::new("radius", "Radius", ParamKind::range(0.0, 100.0, 10.0, SliderScale::Linear)), Param::number("width", "Width", 640.0, 1.0, 0)];
    let values = Rc::new(RefCell::new(DialogFields::new()));
    let (mut fixture, log) = logged_rows(params, &values, true);
    let slider = fixture.by_role(Role::SLIDER).into_iter().next().expect("the radius row has a slider");
    fixture.drag(&slider, Vec2::new(60.0, 0.0)).settle();
    let phases = |log: &Vec<EditEvent<DialogFields>>| log.iter().filter_map(EditEvent::phase).collect::<Vec<_>>();
    let ids: std::collections::BTreeSet<_> = log.borrow().iter().filter_map(|event| event.id().map(|id| id.0)).collect();
    let events = log.borrow();
    let phases_seen = phases(&events);
    let count = |wanted: GesturePhase| phases_seen.iter().filter(|phase| **phase == wanted).count();
    assert_eq!((count(GesturePhase::Begin), count(GesturePhase::Commit)), (1, 1), "one begin and one commit: {phases_seen:?}");
    assert_eq!(ids.len(), 1, "one gesture id");
    assert_ne!(values.borrow().number("radius"), Some(10.0), "the drag moved the radius");
    drop(events);

    log.borrow_mut().clear();
    let before = values.borrow().number("radius");
    fixture.drag_hold_at(slider.rect.center(), Vec2::new(-30.0, 0.0));
    fixture.key(Key::Escape, Modifiers::NONE).settle();
    let cancelled = log.borrow().iter().find(|event| event.phase() == Some(GesturePhase::Cancel)).cloned().expect("Escape cancels the gesture");
    assert_eq!(cancelled.landed().and_then(|fields| fields.number("radius")), before, "the cancel carries the whole values from before");

    log.borrow_mut().clear();
    let field = fixture.by_label("Width").expect("the width row");
    fixture.click(&field).settle();
    fixture.key(Key::A, Modifiers::COMMAND).type_text("7").key(Key::Enter, Modifiers::NONE).settle();
    let typed = phases(&log.borrow());
    let count = |wanted: GesturePhase| typed.iter().filter(|phase| **phase == wanted).count();
    assert_eq!((count(GesturePhase::Begin), count(GesturePhase::Commit)), (1, 1), "a typed value is one gesture: {:?}", log.borrow());
    assert_eq!(values.borrow().number("width"), Some(7.0), "that lands the typed value");
}

/// The number that each row of [`number_rows`] starts with.
const START: f64 = 72.0;

/// A row of each kind that edits one number, with the key `row`, and the number that it holds once 7 is typed: 7 inches
/// are 504 points.
fn number_rows() -> [(&'static str, Param, f64); 9] {
    let row = |kind: ParamKind| Param::new("row", "Row", kind);
    let number = || row(ParamKind::number(Some(0.0), Some(100.0), START, 1.0, 0));
    let range = || row(ParamKind::range(0.0, 100.0, START, SliderScale::Linear));
    let inches = || vec![NumberUnit::new("in", UnitKind::Inches, "Inches", 72.0)];
    [
        ("a number", number(), 7.0),
        ("a number shown in its range", number().clamp_display(), 7.0),
        ("a strict whole number", number().strict_whole(), 7.0),
        ("a whole number", row(ParamKind::int(Some(0), Some(100), 72)), 7.0),
        ("a slider", range(), 7.0),
        ("a popup slider", range().popup_slider(), 7.0),
        ("an angle", row(ParamKind::angle(START)), 7.0),
        ("a number with a unit menu", Param::number_with_units("row", "Row", START, 1.0, 0, inches()), 504.0),
        ("a number in a shared unit", Param::number_in_units("row", "Row", START, 1.0, 0, "units", inches()), 504.0),
    ]
}

/// Escape after a typed number gives a number row its number from before the typing, in the values and in the cancel.
#[trial]
fn escape_in_a_number_row_gives_its_number_back() {
    for (kind, param, typed) in number_rows() {
        let values = Rc::new(RefCell::new(DialogFields::new()));
        let (mut fixture, log) = logged_rows(vec![param], &values, false);
        let field = fixture.by_role(Role::SPIN_BUTTON).into_iter().next().expect("the row's field");
        fixture.click(&field).settle();
        fixture.key(Key::A, Modifiers::COMMAND).type_text("7").idle(2);
        assert_eq!(values.borrow().number("row"), Some(typed), "{kind}: the typed number applies");
        fixture.key(Key::Escape, Modifiers::NONE).settle();
        assert_eq!(values.borrow().number("row"), Some(START), "{kind}: the row has its number from before the typing");
        let given = log.borrow().last().and_then(EditEvent::landed).and_then(|fields| fields.number("row"));
        assert_eq!(given, Some(START), "{kind}: the cancel gives that number");
    }
}

/// Escape, or leaving the field empty, gives a row exactly the value from before the typing where the number in the field
/// cannot hold it: an integer too large for an `f64`, and a length that changes when it is converted to inches and back.
#[trial]
fn a_canceled_edit_gives_back_a_value_that_the_field_rounds() {
    const LARGE: i64 = (1 << 53) + 1;
    assert_ne!(LARGE as f64 as i64, LARGE, "an f64 rounds the integer");
    let length = FieldValue::Number(10.08);
    assert_ne!(10.08 / 72.0 * 72.0, 10.08, "the conversion changes the length");
    let inches = || vec![NumberUnit::new("in", UnitKind::Inches, "Inches", 72.0)];
    let row = |kind: ParamKind| Param::new("row", "Row", kind);
    let range = || row(ParamKind::range(0.0, 1e16, 50.0, SliderScale::Linear));
    let press = |key| key_press(key, Modifiers::NONE);
    let endings = [("the deletion and Tab in one frame", vec![press(Key::Backspace), press(Key::Tab)]), ("Escape", vec![press(Key::Escape)])];
    for (kind, param, start, has_events) in [
        ("a whole number", row(ParamKind::int(None, None, 0)), FieldValue::Int(LARGE), true),
        ("a slider", range(), FieldValue::Int(LARGE), true),
        ("a popup slider", range().popup_slider(), FieldValue::Int(LARGE), true),
        ("a cell of a grid", row(ParamKind::grid(9, 0)), FieldValue::Grid(vec![LARGE; 9]), false),
        ("a number with a unit menu", Param::number_with_units("row", "Row", 72.0, 1.0, 0, inches()), length.clone(), true),
        ("a number in a shared unit", Param::number_in_units("row", "Row", 72.0, 1.0, 0, "units", inches()), length.clone(), true),
    ] {
        for (ending, events) in &endings {
            let case = format!("{kind}, {ending}");
            let values = Rc::new(RefCell::new(DialogFields::new()));
            values.borrow_mut().set("row", start.clone());
            let (mut fixture, log) = logged_rows(vec![param.clone()], &values, false);
            let held = || values.borrow().get("row").cloned();
            let field = fixture.by_role(Role::SPIN_BUTTON).into_iter().next().expect("the row's field");
            fixture.click(&field).settle();
            fixture.key(Key::A, Modifiers::COMMAND).type_text("7").idle(2);
            assert_ne!(held(), Some(start.clone()), "{case}: the typed number applies");
            fixture.frame(events.clone()).settle();
            assert_eq!(held(), Some(start.clone()), "{case}: the row has its value");
            if has_events {
                let given = log.borrow().last().and_then(EditEvent::landed).and_then(|fields| fields.get("row").cloned());
                assert_eq!(given, Some(start.clone()), "{case}: the cancel gives that value");
            }
        }
    }
}

/// Escape, or leaving the field empty, makes a mixed number row mixed again. The cancel gives no number.
#[trial]
fn a_canceled_edit_of_a_mixed_row_leaves_it_mixed() {
    let press = |key| key_press(key, Modifiers::NONE);
    let endings = [("the deletion and Tab in one frame", vec![press(Key::Backspace), press(Key::Tab)]), ("Escape", vec![press(Key::Escape)])];
    for (kind, param, typed) in number_rows() {
        for (ending, events) in &endings {
            let case = format!("{kind}, {ending}");
            let values = Rc::new(RefCell::new(DialogFields::new()));
            values.borrow_mut().set_mixed("row");
            let (mut fixture, log) = logged_rows(vec![param.clone()], &values, false);
            let field = fixture.by_role(Role::SPIN_BUTTON).into_iter().next().expect("the row's field");
            fixture.click(&field).settle();
            fixture.key(Key::A, Modifiers::COMMAND).type_text("7").idle(2);
            assert_eq!(values.borrow().number("row"), Some(typed), "{case}: the typed number applies");
            fixture.frame(events.clone()).settle();
            assert!(values.borrow().is_mixed("row") && !values.borrow().contains("row"), "{case}: the row is mixed again");
            let log = log.borrow();
            let last = log.last();
            assert!(matches!(last, Some(EditEvent::Cancel { before: Some(craft_behavior::Mixed::Mixed), .. })), "{case}: {last:?}");
        }
    }
}

/// An angle that assistive technology sets in the dial stays when the typing in the field of the same row ends without a
/// number in the same frame. The row's last event gives that angle too.
#[trial]
fn an_angle_from_the_dial_stays_when_the_typing_in_its_field_is_canceled() {
    let press = |key| key_press(key, Modifiers::NONE);
    let endings = [("the deletion and Tab", vec![press(Key::Backspace), press(Key::Tab)]), ("Escape", vec![press(Key::Escape)])];
    for (ending, keys) in endings {
        let values = Rc::new(RefCell::new(DialogFields::new()));
        let (mut fixture, log) = logged_rows(vec![Param::new("row", "Row", ParamKind::angle(START))], &values, false);
        let first = |role| fixture.by_role(role).into_iter().next();
        let (field, dial) = (first(Role::SPIN_BUTTON).expect("the row's field"), first(Role::SLIDER).expect("the row's dial"));
        fixture.click(&field).settle();
        fixture.key(Key::A, Modifiers::COMMAND).type_text("7").idle(2);
        assert_eq!(values.borrow().number("row"), Some(7.0), "{ending}: the typed angle applies");

        // Setting the dial moves the focus to it. The focus returns in the same frame, so the keys reach the field.
        let set = access_request_on(AccessActionKind::SetValue(30.0), &dial);
        let mut events = vec![set, access_request_on(AccessActionKind::Focus, &field)];
        events.extend(keys);
        fixture.frame(events).settle();
        assert_eq!(values.borrow().number("row"), Some(30.0), "{ending}: the dial's angle stays");
        let given = log.borrow().iter().rev().find_map(|event| event.landed()?.number("row"));
        assert_eq!(given, Some(30.0), "{ending}: the last event gives the dial's angle");
    }
}

/// A number row whose typed text is deleted has its number from before the typing. The key that leaves the field ends
/// the edit as a cancel that gives this number, also when it arrives in the same frame as the deletion.
#[trial]
fn a_number_row_left_empty_keeps_its_number_and_cancels_its_edit() {
    for (kind, param, typed) in number_rows() {
        for (leave, one_frame) in [(Key::Enter, false), (Key::Enter, true), (Key::Tab, false), (Key::Tab, true)] {
            let case = format!("{kind}, {leave:?}, the deletion in the same frame: {one_frame}");
            let values = Rc::new(RefCell::new(DialogFields::new()));
            // Tab goes on to the second row.
            let params = vec![param.clone(), Param::number("other", "Other", 1.0, 1.0, 0)];
            let (mut fixture, log) = logged_rows(params, &values, false);
            let held = || values.borrow().number("row");
            let field = fixture.by_role(Role::SPIN_BUTTON).into_iter().next().expect("the row's field");
            fixture.click(&field).settle();
            fixture.key(Key::A, Modifiers::COMMAND).type_text("7").idle(2);
            assert_eq!(held(), Some(typed), "{case}: the typed number applies");

            let (deletion, leave) = (key_press(Key::Backspace, Modifiers::NONE), key_press(leave, Modifiers::NONE));
            if one_frame {
                fixture.frame(vec![deletion, leave]);
            } else {
                fixture.frame(vec![deletion]).frame(vec![leave]);
            }
            fixture.settle();
            assert_eq!(held(), Some(START), "{case}: the row has its number from before the typing");
            let events = log.borrow();
            let mut phases: Vec<_> = events.iter().filter_map(EditEvent::phase).collect();
            phases.dedup();
            assert_eq!(phases, [GesturePhase::Begin, GesturePhase::Update, GesturePhase::Cancel], "{case}: the edit ends as a cancel");
            let given = events.last().and_then(EditEvent::landed).and_then(|fields| fields.number("row"));
            assert_eq!(given, Some(START), "{case}: the cancel gives that number");
        }
    }
}

/// A range row with a number of decimals applies a typed number when the edit ends. An edit that ends without a number
/// leaves the row its own one with every digit, including digits that the row does not show.
#[trial]
fn a_range_row_keeps_every_digit_of_its_number_without_a_typed_one() {
    let range = || Param::new("row", "Row", ParamKind::range(0.0, 100.0, 50.0, SliderScale::Linear));
    let press = |key| key_press(key, Modifiers::NONE);
    let endings = [
        ("the deletion, then Enter", vec![vec![press(Key::Backspace)], vec![press(Key::Enter)]]),
        ("the deletion and Enter in one frame", vec![vec![press(Key::Backspace), press(Key::Enter)]]),
        ("Escape", vec![vec![press(Key::Escape)]]),
    ];
    for (places, start) in [(2, FieldValue::Number(72.345)), (0, FieldValue::Number(72.345)), (0, FieldValue::Int(72))] {
        for (kind, param) in [("a slider", range()), ("a popup slider", range().popup_slider())] {
            for (ending, frames) in &endings {
                let case = format!("{kind} of {places} decimals at {start:?}, {ending}");
                let values = Rc::new(RefCell::new(DialogFields::new()));
                values.borrow_mut().set("row", start.clone());
                let (mut fixture, log) = logged_rows(vec![param.clone().decimals(places)], &values, false);
                let held = || values.borrow().get("row").cloned();
                let field = fixture.by_role(Role::SPIN_BUTTON).into_iter().next().expect("the row's field");
                fixture.click(&field).settle();
                fixture.key(Key::A, Modifiers::COMMAND).type_text("7").idle(2);
                let texts: Vec<_> = fixture.texts().iter().map(|run| run.text.clone()).collect();
                assert!(texts.iter().any(|text| text == "7"), "{case}: the field shows the typed text, not {texts:?}");
                assert_eq!(held(), Some(start.clone()), "{case}: the typed number does not apply yet");

                for events in frames {
                    fixture.frame(events.clone());
                }
                fixture.settle();
                assert_eq!(held(), Some(start.clone()), "{case}: the row has its number");
                let log = log.borrow();
                let other = log.iter().filter_map(EditEvent::landed).find(|fields| fields.get("row") != Some(&start));
                assert!(other.is_none(), "{case}: an event gives another number: {other:?}");
            }
        }
    }
}

/// The opacity field of a color row shows whole percent. An edit that is canceled or left empty puts back the alpha with
/// every digit and keeps a color that the row takes while the field is typed in.
#[trial]
fn an_opacity_left_without_a_number_keeps_every_digit_of_the_alpha() {
    const ALPHA: f32 = 0.12345;
    let press = |key| key_press(key, Modifiers::NONE);
    let endings = [("the deletion and Tab in one frame", vec![press(Key::Backspace), press(Key::Tab)]), ("Escape", vec![press(Key::Escape)])];
    for (case, events) in endings {
        let values = Rc::new(RefCell::new(DialogFields::new()));
        values.borrow_mut().set("fill", FieldValue::Rgba([1.0, 0.0, 0.0, ALPHA]));
        let mut fixture = rows(vec![Param::new("fill", "Fill", ParamKind::color_with_alpha(None))], &values);
        let field = fixture.by_role(Role::SPIN_BUTTON).into_iter().next().expect("the opacity field");
        fixture.click(&field).settle();
        fixture.key(Key::A, Modifiers::COMMAND).type_text("7").idle(2);
        assert_eq!(values.borrow().rgba("fill"), Some([1.0, 0.0, 0.0, 0.07]), "{case}: the typed opacity applies");
        values.borrow_mut().set("fill", FieldValue::Rgba([0.0, 1.0, 0.0, 0.07]));
        fixture.idle(2);
        fixture.frame(events).settle();
        assert_eq!(values.borrow().rgba("fill"), Some([0.0, 1.0, 0.0, ALPHA]), "{case}: the alpha is back under the new color");
    }
}

/// Escape during a drag of a range row's slider restores every digit of the number from before the drag, including
/// digits that the row does not show. The cancel event gives back that number.
#[trial]
fn a_canceled_drag_of_a_range_row_gives_every_digit_of_its_number_back() {
    let start = FieldValue::Number(72.345);
    for places in [0, 2] {
        let values = Rc::new(RefCell::new(DialogFields::new()));
        values.borrow_mut().set("row", start.clone());
        let param = Param::new("row", "Row", ParamKind::range(0.0, 100.0, 50.0, SliderScale::Linear)).decimals(places);
        let (mut fixture, log) = logged_rows(vec![param], &values, false);
        let held = || values.borrow().get("row").cloned();
        let slider = fixture.by_role(Role::SLIDER).into_iter().next().expect("the row's slider").center();
        let by = Vec2::new(40.0, 0.0);
        fixture.drag_hold_at(slider, by);
        assert!(held().is_some_and(|number| number != start), "{places} decimals: the drag changes the number: {:?}", held());

        fixture.key(Key::Escape, Modifiers::NONE).settle();
        assert_eq!(held(), Some(start.clone()), "{places} decimals: the row has its number again");
        let given = log.borrow().last().and_then(EditEvent::landed).and_then(|fields| fields.get("row").cloned());
        assert_eq!(given, Some(start.clone()), "{places} decimals: the cancel gives that number");
        fixture.release_at(slider + by);
        assert_eq!(held(), Some(start.clone()), "{places} decimals: the release keeps that number");
    }
}

/// Escape during a drag of an angle row's dial gives the row the angle from before the drag, in the values and in the
/// cancel.
#[trial]
fn a_canceled_drag_of_a_dial_gives_its_angle_back() {
    let values = Rc::new(RefCell::new(DialogFields::new()));
    let (mut fixture, log) = logged_rows(vec![Param::new("row", "Row", ParamKind::angle(START))], &values, false);
    let held = || values.borrow().number("row");
    let dial = fixture.by_role(Role::SLIDER).into_iter().next().expect("the row's dial");
    // From above the center of the dial to the right of it and below.
    let (from, by) = (dial.center() + Vec2::new(0.0, -10.0), Vec2::new(15.0, 18.0));
    fixture.drag_hold_at(from, by);
    assert!(held().is_some_and(|angle| angle != START), "the drag changes the angle: {:?}", held());

    fixture.key(Key::Escape, Modifiers::NONE).settle();
    assert_eq!(held(), Some(START), "the row has its angle again");
    let given = log.borrow().last().and_then(EditEvent::landed).and_then(|fields| fields.number("row"));
    assert_eq!(given, Some(START), "the cancel gives that angle");
    fixture.release_at(from + by);
    assert_eq!(held(), Some(START), "the release keeps that angle");
}

/// An angle that assistive technology sets in the field stays when Escape ends a drag of the dial in the same frame.
#[trial]
fn an_angle_from_the_field_stays_when_a_drag_of_the_dial_is_canceled() {
    let values = Rc::new(RefCell::new(DialogFields::new()));
    let (mut fixture, log) = logged_rows(vec![Param::new("row", "Row", ParamKind::angle(START))], &values, false);
    let first = |role| fixture.by_role(role).into_iter().next();
    let (field, dial) = (first(Role::SPIN_BUTTON).expect("the row's field"), first(Role::SLIDER).expect("the row's dial"));
    let (from, by) = (dial.center() + Vec2::new(0.0, -10.0), Vec2::new(15.0, 18.0));
    fixture.drag_hold_at(from, by);
    assert!(values.borrow().number("row").is_some_and(|angle| angle != START && angle != 30.0), "the drag changes the angle");

    let set = access_request_on(AccessActionKind::SetValue(30.0), &field);
    fixture.frame(vec![set, key_press(Key::Escape, Modifiers::NONE)]).settle();
    fixture.release_at(from + by).settle();
    assert_eq!(values.borrow().number("row"), Some(30.0), "the field's angle stays");
    let given = log.borrow().iter().rev().find_map(|event| event.landed()?.number("row"));
    assert_eq!(given, Some(30.0), "the last event gives the field's angle");
}

/// Leaving a number field empty restores its number from before the edit in a color, grid, point or optional number
/// row, including when the deletion and Enter arrive in the same frame.
#[trial]
fn a_field_of_a_row_left_empty_keeps_its_number() {
    let kinds = [
        ("the opacity of a color", ParamKind::color_with_alpha(None), FieldValue::Rgba([1.0, 0.0, 0.0, 0.5])),
        ("a cell of a grid", ParamKind::grid(9, 0), FieldValue::Grid(vec![72; 9])),
        ("a coordinate of a point", ParamKind::point([50.0, 50.0]), FieldValue::Point([72.0, 72.0])),
        ("an optional number", ParamKind::optional_number(0.0, 100.0, None, 50.0, 0), FieldValue::Number(72.0)),
    ];
    for (kind, control, start) in kinds {
        for one_frame in [false, true] {
            let case = format!("{kind}, the deletion in the same frame: {one_frame}");
            let values = Rc::new(RefCell::new(DialogFields::new()));
            values.borrow_mut().set("row", start.clone());
            let (mut fixture, _) = logged_rows(vec![Param::new("row", "Row", control.clone())], &values, false);
            let field = fixture.by_role(Role::SPIN_BUTTON).into_iter().next().expect("the row's field");
            fixture.click(&field).settle();
            fixture.key(Key::A, Modifiers::COMMAND).type_text("7").idle(2);
            assert_ne!(values.borrow().get("row"), Some(&start), "{case}: the typed number applies");

            let (deletion, enter) = (key_press(Key::Backspace, Modifiers::NONE), key_press(Key::Enter, Modifiers::NONE));
            if one_frame {
                fixture.frame(vec![deletion, enter]);
            } else {
                fixture.frame(vec![deletion]).frame(vec![enter]);
            }
            fixture.settle();
            assert_eq!(values.borrow().get("row"), Some(&start), "{case}: the row has its number again");
        }
    }
}

/// The check box of an optional number row removes the number also while the field is typed in, and the end of the typing
/// does not write it back. After a deletion, checking the box again gives the number from before the typing.
#[trial]
fn an_optional_number_switched_off_during_an_edit_stays_off() {
    for is_deleted in [false, true] {
        let case = format!("text deleted: {is_deleted}");
        let values = Rc::new(RefCell::new(DialogFields::new()));
        values.borrow_mut().set("row", FieldValue::Number(72.0));
        let control = ParamKind::optional_number(0.0, 100.0, None, 50.0, 0);
        let mut fixture = rows(vec![Param::new("row", "Row", control)], &values);
        let held = || values.borrow().get("row").cloned();
        let field = fixture.by_role(Role::SPIN_BUTTON).into_iter().next().expect("the row's field");
        let check = fixture.by_role(Role::CHECK_BOX).into_iter().next().expect("the row's check box");
        fixture.click(&field).settle();
        fixture.key(Key::A, Modifiers::COMMAND).type_text("7").idle(2);
        assert_eq!(held(), Some(FieldValue::Number(7.0)), "{case}: the typed number applies");
        if is_deleted {
            fixture.key(Key::A, Modifiers::COMMAND).key(Key::Backspace, Modifiers::NONE).idle(2);
            assert_eq!(held(), Some(FieldValue::Number(72.0)), "{case}: the deletion gives the number back");
        }

        fixture.access(AccessActionKind::Click, &check).settle();
        assert_eq!(held(), None, "{case}: the row has no number");
        if is_deleted {
            fixture.access(AccessActionKind::Click, &check).settle();
            assert_eq!(held(), Some(FieldValue::Number(72.0)), "{case}: the number from before the typing is back");
        }
    }
}

/// A number that assistive technology sets in the picker of a point row stays when Escape ends the typing in the field of
/// the same coordinate in the same frame.
#[trial]
fn a_picked_coordinate_stays_when_the_typing_in_its_field_is_canceled() {
    let values = Rc::new(RefCell::new(DialogFields::new()));
    values.borrow_mut().set("row", FieldValue::Point([72.0, 72.0]));
    let mut fixture = rows(vec![Param::new("row", "Row", ParamKind::point([50.0, 50.0]))], &values);
    let held = || values.borrow().get("row").cloned();
    let named = |role| fixture.by_role(role).into_iter().find(|part| fixture.tree().name_of(part.node) == Some("Row X"));
    let (field, axis) = (named(Role::SPIN_BUTTON).expect("the field of X"), named(Role::SLIDER).expect("the picker's X"));
    fixture.click(&field).settle();
    fixture.key(Key::A, Modifiers::COMMAND).type_text("7").idle(2);
    assert_eq!(held(), Some(FieldValue::Point([7.0, 72.0])), "the typed coordinate applies");

    let set = access_request_on(AccessActionKind::SetValue(30.0), &axis);
    // Setting the picker moves the focus to it. The focus returns in the same frame, so Escape ends the typing.
    let focus = access_request_on(AccessActionKind::Focus, &field);
    fixture.frame(vec![set, focus, key_press(Key::Escape, Modifiers::NONE)]).settle();
    assert_eq!(held(), Some(FieldValue::Point([30.0, 72.0])), "the picked coordinate stays");
}

/// The rects of two rows' fields in a form of `params` shown in a room of `room`.
fn placed(params: Vec<Param>, room: Vec2, first: &str, second: &str) -> [egui::Rect; 2] {
    let values = Rc::new(RefCell::new(DialogFields::new()));
    let mut fixture = rows(params, &values);
    fixture.room(room).settle();
    let first = fixture.by_label(first).expect("the first row").rect;
    let second = fixture.by_label(second).expect("the second row").rect;
    [first, second]
}

// A section beside the one before it, and a full-width custom row beside its section's rows, stand side by side with
// room and fall under in a room that ends before the pair does.
#[trial]
fn a_beside_row_sits_beside_its_section_with_room_and_under_it_without() {
    let sections = || {
        vec![
            Param::section("First"),
            Param::number("a", "Alpha", 1.0, 1.0, 0),
            Param::section("Second").beside(),
            Param::number("b", "Beta", 2.0, 1.0, 0),
        ]
    };
    let [alpha, beta] = placed(sections(), Vec2::new(1400.0, 600.0), "Alpha", "Beta");
    assert!(left_of(alpha, beta), "with room the second section stands beside the first");
    let [alpha, beta] = placed(sections(), Vec2::new(beta.max.x - 1.0, 900.0), "Alpha", "Beta");
    assert!(above(alpha, beta), "without room it falls under");

    let picture = || {
        vec![Param::section("Size"), Param::number("a", "Alpha", 1.0, 1.0, 0), Param::custom("pic", "Pic", |ui, _, _| ui.button("Picture")).beside()]
    };
    let [alpha, pic] = placed(picture(), Vec2::new(1400.0, 600.0), "Alpha", "Picture");
    assert!(left_of(alpha, pic), "with room the picture stands beside the rows");
    let [alpha, pic] = placed(picture(), Vec2::new(pic.max.x - 1.0, 900.0), "Alpha", "Picture");
    assert!(above(alpha, pic), "without room it falls under");
}

// A framed group insets its rows inside its frame; the rows after its end stand back at the form's edge.
#[trial]
fn a_framed_groups_rows_stand_inside_its_frame_and_the_rows_after_its_end_do_not() {
    let form = || {
        vec![
            // Check boxes start at their row's edge: no caption column moves them.
            Param::new("before", "Before", ParamKind::bool(false)),
            Param::framed("Point"),
            Param::new("inside", "Inside", ParamKind::bool(false)),
            Param::section_end("end"),
            Param::new("after", "After", ParamKind::bool(false)),
        ]
    };
    let room = Vec2::new(900.0, 600.0);
    let [before, inside] = placed(form(), room, "Before", "Inside");
    let [_, after] = placed(form(), room, "Inside", "After");
    assert!(inside.left() > before.left(), "the frame insets its rows from the form's edge");
    assert!(above(before, inside) && above(inside, after), "the rows keep their order");
    assert!(after.left() < inside.left(), "a row after the group's end stands outside the frame");
}

// A framed group lays its rows out as a group box: its captions share a column of their own, so a short caption in the
// frame starts at the frame's edge with the frame's other rows, not at the column of a longer caption outside it.
#[trial]
fn a_framed_groups_captions_start_at_its_edge_not_at_the_forms_label_column() {
    let params = vec![
        Param::framed("Point"),
        Param::new("inside", "Inside", ParamKind::bool(false)),
        Param::new("offset", "Offset", ParamKind::int(Some(-10), Some(10), 0)),
        Param::section_end("end"),
        Param::new("track", "A much longer reference caption", ParamKind::text("")),
    ];
    let values = Rc::new(RefCell::new(DialogFields::new()));
    let mut fixture = rows(params, &values);
    fixture.room(Vec2::new(900.0, 600.0)).settle();
    let text = |name: &str| fixture.texts().iter().find(|text| text.text.starts_with(name)).map(|text| text.rect).expect(name);
    let (inside, offset, track) = (text("Inside"), text("Offset"), text("A much longer"));
    assert!(offset.left() <= inside.left() + 1.0, "the caption starts at the frame's edge with the check box row: {offset:?}, {inside:?}");
    assert!(offset.left() < track.right() - offset.width(), "the caption does not stand in the form's wider column: {offset:?}, {track:?}");
}

// Stacked options with a field beside each (production's Audio Gain amounts) stand their fields in one column, past the
// widest option's label, whatever each option's own label length.
#[trial]
fn fields_beside_stacked_options_share_one_column() {
    let options = vec![("set".to_string(), "Set:".into()), ("adjust".to_string(), "Adjust gain by a long way:".into())];
    let params = vec![
        Param::new("mode", "", ParamKind::radio(options, Some("set".into()))).stacked_options(),
        Param::number("set.value", "Set amount", 0.0, 0.1, 1).under_option("set").beside_previous(),
        Param::number("adjust.value", "Adjust amount", 0.0, 0.1, 1).under_option("adjust").beside_previous(),
    ];
    let values = Rc::new(RefCell::new(DialogFields::new()));
    let mut fixture = rows(params, &values);
    fixture.room(Vec2::new(900.0, 600.0)).settle();
    let field = |name: &str| fixture.by_label(name).unwrap_or_else(|| panic!("{name} is shown")).rect;
    let (set, adjust) = (field("Set amount"), field("Adjust amount"));
    assert!((set.left() - adjust.left()).abs() < 1.0, "the fields share one column: {set:?}, {adjust:?}");
}

// Two untitled frames share one section key: before, their two stages opened under one id and the pass ended in a
// crash ("an id is the base of two open stages in one pass"). Each now stands apart with its own rows.
#[trial]
fn two_untitled_frames_sharing_a_key_both_show_their_rows() {
    let params = vec![
        Param::framed(""),
        Param::new("first", "First", ParamKind::bool(false)),
        Param::framed(""),
        Param::new("second", "Second", ParamKind::bool(false)),
        Param::section_end("end"),
    ];
    let values = Rc::new(RefCell::new(DialogFields::new()));
    let mut fixture = rows(params, &values);
    fixture.room(Vec2::new(900.0, 600.0)).settle();
    let text = |name: &str| fixture.texts().iter().find(|text| text.text.starts_with(name)).map(|text| text.rect).expect(name);
    let (first, second) = (text("First"), text("Second"));
    assert!(above(first, second), "both frames show their rows in order: {first:?}, {second:?}");
}

/// A dialog with one colour row.
fn tinted(fields: &mut DialogFields) -> ParamDialog<'_> {
    ParamDialog::new("tint", "Tint", vec![Param::new("tint", "Tint", ParamKind::color(None))]).values(Bind::bound(fields))
}

// A colour row's press goes to the host's one routing: the host names the top dialog and the request, and its answer is
// written into the row's key in the next pass.
#[trial]
fn a_hosted_dialogs_colour_request_goes_through_the_host_and_its_answer_comes_back() {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let shown = Rc::clone(&host);
    let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
    fixture.room(Vec2::new(1200.0, 900.0));
    let id = host.borrow_mut().open(HostedParamDialog::new(fixture.ctx(), "tint", DialogFields::new(), tinted));
    fixture.idle(6);
    let swatch = fixture.by_label("Tint").expect("the colour row has a swatch");
    fixture.click(&swatch).idle(4);
    let (named, request) = host.borrow_mut().take_color_request().expect("the press filed a request");
    assert_eq!((named, request.key.as_str()), (id, "tint"), "the host names the dialog and the row");
    assert!(host.borrow_mut().take_color_request().is_none(), "the request comes once");

    host.borrow_mut().answer_color(id, "tint", craft_theme::Srgba::new(1.0, 0.0, 0.0, 1.0));
    fixture.idle(4);
    assert_eq!(on_fields(&host, |fields| fields.color("tint")), Some([1.0, 0.0, 0.0]), "the answer is written into the row's key");
}

/// `read` of the open hosted dialog's values.
fn on_fields<T>(host: &Rc<RefCell<DialogHost>>, read: impl FnOnce(&DialogFields) -> Option<T>) -> Option<T> {
    host.borrow().get::<HostedParamDialog>().and_then(|dialog| read(dialog.fields()))
}

#[trial]
fn parameter_dialogs_15539_show_declared_units_and_keep_parsing() {
    let opacity = || Param::new("opacity", "Opacity", ParamKind::number(Some(0.0), Some(100.0), 100.0, 1.0, 0)).unit(UnitKind::Percent);
    let new_layer = vec![Param::new("name", "Name", ParamKind::text("Layer 1")), opacity()];
    let stroke = vec![
        Param::new("copies", "Copies", ParamKind::int(Some(1), Some(5), 1)),
        Param::new("width", "Width", ParamKind::number(Some(1.0), Some(250.0), 1.0, 1.0, 0)).unit(UnitKind::Pixels),
        opacity(),
        Param::new("angle", "Angle", ParamKind::int(Some(0), Some(90), 4)).unit(UnitKind::Degrees),
        Param::new("offset", "Offset", ParamKind::optional_number(0.0, 10.0, Some(2.5), 2.5, 2)).unit(UnitKind::Points),
    ];
    for (title, params, units) in [
        ("New Layer", new_layer, vec![("Opacity", "%", "42%")]),
        ("Stroke", stroke, vec![("Width", "px", "12 px"), ("Opacity", "%", "42%"), ("Angle", "°", "15°"), ("Offset", "pt", "3.25 pt")]),
    ] {
        let values = Rc::new(RefCell::new(DialogFields::new()));
        let shown = values.clone();
        let mut fixture = Fixture::new(move |ui| {
            let _ = ParamDialog::new(title, title, params.clone()).values(Bind::bound(&mut *shown.borrow_mut())).show(ui);
        });
        fixture.room(Vec2::new(1280.0, 800.0)).settle();
        for (label, suffix, _) in &units {
            let field = fixture.by_label(label).expect("the number field");
            let painted = fixture
                .texts()
                .iter()
                .filter(|text| text.text == *suffix && !text.elided && text.clip.contains_rect(text.rect) && field.rect.contains_rect(text.rect))
                .count();
            assert_eq!(painted, 1, "{title}: one visible {suffix} on {label}");
        }
        for (label, _, text) in units {
            let field = fixture.by_label(label).expect("the number field");
            fixture.click(&field).settle();
            fixture.key(Key::A, Modifiers::COMMAND).type_text(text).key(Key::Tab, Modifiers::NONE).settle();
        }
        let held = values.borrow();
        assert_eq!(held.number("opacity"), Some(42.0));
        if title == "Stroke" {
            assert_eq!(held.number("width"), Some(12.0));
            assert_eq!(held.int("angle"), Some(15));
            assert_eq!(held.number("offset"), Some(3.25));
            assert_eq!(held.int("copies"), Some(1));
        }
    }
}

/// Unit text shows after the number of number, int, range and popup range rows, in place of the symbol of a row's unit
/// kind when it has one, and the kind still reads typed text; a row in milliseconds shows `ms` and reads `250 ms`.
#[trial]
fn rows_show_unit_text_and_milliseconds() {
    let params = vec![
        Param::number("bitrate", "Bitrate", 6000.0, 50.0, 0).unit_label("kbps"),
        Param::new("keyframes", "Keyframe interval", ParamKind::int(Some(1), Some(20), 2)).unit_label("s"),
        Param::new("offset", "Sync offset", ParamKind::number(Some(0.0), Some(20_000.0), 0.0, 1.0, 0)).unit(UnitKind::Milliseconds),
        Param::new("delay", "Delay", ParamKind::number(Some(0.0), Some(1000.0), 0.0, 1.0, 0)).unit(UnitKind::Milliseconds).unit_label("msec"),
        Param::new("buffer", "Buffer", ParamKind::range(1.0, 512.0, 64.0, SliderScale::Linear)).unit_label("MiB"),
        Param::new("size", "Size", ParamKind::range(1.0, 100.0, 10.0, SliderScale::Linear)).popup_slider().unit_label("GiB"),
    ];
    let values = Rc::new(RefCell::new(DialogFields::new()));
    let shown = values.clone();
    let mut fixture = Fixture::new(move |ui| {
        let _ = ParamRows::new("Form", &params, Bind::bound(&mut *shown.borrow_mut())).show(ui);
    });
    fixture.room(Vec2::new(1280.0, 800.0)).settle();
    for unit in ["kbps", "s", "ms", "msec", "MiB", "GiB"] {
        let painted = fixture.texts().iter().filter(|text| text.text == unit && !text.elided && text.clip.contains_rect(text.rect)).count();
        assert_eq!(painted, 1, "one visible {unit}");
    }
    for (label, typed) in [("Bitrate", "8000"), ("Sync offset", "250 ms"), ("Delay", "120ms")] {
        let field = fixture.by_label(label).expect("the number field");
        fixture.click(&field).settle();
        fixture.key(Key::A, Modifiers::COMMAND).type_text(typed).key(Key::Tab, Modifiers::NONE).settle();
    }
    let held = values.borrow();
    assert_eq!(held.number("bitrate"), Some(8000.0));
    assert_eq!(held.number("offset"), Some(250.0), "the milliseconds row reads its spelling");
    assert_eq!(held.number("delay"), Some(120.0), "a row with unit text still reads its kind's spelling");
}

#[trial]
fn length_rows_show_custom_unit_text_without_changing_their_readers() {
    let lengths = craft_ui::runtime::env::LengthUnits::new(UnitKind::Points, UnitKind::Points, 72.0);
    let doubled = craft_behavior::NumberCodec::new(craft_behavior::Reader::new().bare(2.0), 2);
    let params = vec![
        Param::number("plain", "Plain", 0.0, 1.0, 2).length(lengths).unit_label("length label"),
        Param::number("coded", "Coded", 0.0, 1.0, 2).length(lengths).codec(doubled).unit_label("codec label"),
        Param::number("hidden", "Hidden unit", 0.0, 1.0, 2).length(lengths).unit_label(""),
    ];
    let values = Rc::new(RefCell::new(DialogFields::new()));
    let mut fixture = rows(params, &values);
    fixture.room(Vec2::new(1280.0, 800.0)).settle();
    for unit in ["length label", "codec label"] {
        assert!(fixture.texts().iter().any(|text| text.text == unit && !text.elided && text.clip.contains_rect(text.rect)), "{unit}");
    }
    assert!(!fixture.texts().iter().any(|text| text.text == "pt" && !text.elided));
    for (label, typed) in [("Plain", "3pt"), ("Coded", "3"), ("Hidden unit", "3pt")] {
        let field = fixture.by_label(label).expect("the length row");
        fixture.click(&field).settle();
        fixture.key(Key::A, Modifiers::COMMAND).type_text(typed).key(Key::Enter, Modifiers::NONE).settle();
    }
    let (plain, coded) = (values.borrow().number("plain"), values.borrow().number("coded"));
    assert_eq!(plain, Some(3.0));
    assert_eq!(values.borrow().number("hidden"), plain);
    assert!(plain.zip(coded).is_some_and(|(plain, coded)| coded == 2.0 * plain), "{plain:?}, {coded:?}");
}

/// A count per inch shows `/in` after its number, apart in the field or in the number's own run in the inline look, and
/// a typed number or an edit of that run is read back as the count.
#[trial]
fn a_count_per_inch_row_shows_per_inch_and_reads_the_count() {
    let detail = vec![Param::new("detail", "Detail", ParamKind::number(Some(0.0), Some(100.0), 10.0, 1.0, 0)).unit(UnitKind::PerInch)];
    for inline in [false, true] {
        let values = Rc::new(RefCell::new(DialogFields::new()));
        let shown = values.clone();
        let params = detail.clone();
        let mut fixture = Fixture::new(move |ui| {
            let _ = ParamDialog::new("Distort", "Distort", params.clone()).values(Bind::bound(&mut *shown.borrow_mut())).show(ui);
        });
        if inline {
            fixture.root_value(NumberLook::Inline);
        }
        fixture.room(Vec2::new(1280.0, 800.0)).settle();
        let field = fixture.by_label("Detail").expect("the number field");
        let runs: Vec<String> = fixture
            .texts()
            .iter()
            .filter(|text| !text.elided && text.clip.contains_rect(text.rect) && field.rect.contains_rect(text.rect))
            .map(|text| text.text.clone())
            .collect();
        let unit = runs.iter().filter(|run| run.ends_with("/in")).count();
        assert_eq!(unit, 1, "inline {inline}: one visible /in on Detail: {runs:?}");
        assert!(runs.iter().any(|run| run.starts_with("10")), "inline {inline}: the count shows: {runs:?}");

        fixture.click(&field).settle();
        if inline {
            // The run holds "10/in": an edit at its start keeps the unit's text, which is read back with the number.
            fixture.key(Key::Home, Modifiers::NONE).key(Key::Delete, Modifiers::NONE).type_text("4");
        } else {
            fixture.key(Key::A, Modifiers::COMMAND).type_text("40");
        }
        fixture.key(Key::Tab, Modifiers::NONE).settle();
        assert_eq!(values.borrow().number("detail"), Some(40.0), "inline {inline}: the edited count commits");
    }
}

/// In the default look, where the field draws `/in` apart, a typed `/in` after the count is read as the unit, and a `/`
/// before a number still divides.
#[trial]
fn a_count_per_inch_row_reads_a_typed_per_inch() {
    let detail = vec![Param::new("detail", "Detail", ParamKind::number(Some(0.0), Some(100.0), 10.0, 1.0, 0)).unit(UnitKind::PerInch)];
    for typed in ["40/in", "40 /IN", "80/2"] {
        let values = Rc::new(RefCell::new(DialogFields::new()));
        let shown = values.clone();
        let params = detail.clone();
        let mut fixture = Fixture::new(move |ui| {
            let _ = ParamDialog::new("Distort", "Distort", params.clone()).values(Bind::bound(&mut *shown.borrow_mut())).show(ui);
        });
        fixture.room(Vec2::new(1280.0, 800.0)).settle();
        let field = fixture.by_label("Detail").expect("the number field");
        fixture.click(&field).settle();
        fixture.key(Key::A, Modifiers::COMMAND).type_text(typed).key(Key::Tab, Modifiers::NONE).settle();
        assert_eq!(values.borrow().number("detail"), Some(40.0), "{typed:?} commits the count");
    }
}

/// Scale's merge: a `{w, h}` object keeps what it leaves out from the held value; anything else is refused.
fn merge_scale(fields: &mut DialogFields, key: &str, value: serde_json::Value) -> Result<(), String> {
    let serde_json::Value::Object(incoming) = value else { return Err(format!("{key} takes an object")) };
    let mut merged = match fields.get(key) {
        Some(FieldValue::Json(serde_json::Value::Object(held))) => held.clone(),
        _ => serde_json::Map::new(),
    };
    merged.extend(incoming.into_iter().filter(|(_, v)| !v.is_null()));
    fields.set(key, FieldValue::Json(merged.into()));
    Ok(())
}

// A custom row's set-time rule writes a value set from outside in place of the default write, from the held values,
// for its key and its companions; its refusal is the answer and leaves the values as they were.
#[trial]
fn a_custom_rows_set_rule_merges_a_set_value_with_the_held_one() {
    let params = vec![
        Param::custom("scale", "Scale", |ui, _, _| ui.label("scale")).companions(["link"]).on_set(merge_scale),
        Param::custom("plain", "Plain", |ui, _, _| ui.label("plain")),
    ];
    let mut fields = DialogFields::new();
    set_param_field(&params, &mut fields, "scale", json!({"w": 50, "h": 50})).expect("an object is taken");
    set_param_field(&params, &mut fields, "scale", json!({"w": 80, "h": null})).expect("a partial object is taken");
    assert_eq!(fields.get("scale"), Some(&FieldValue::Json(json!({"w": 80, "h": 50}))), "the rule kept the held height");
    set_param_field(&params, &mut fields, "link", json!({"on": true})).expect("a companion goes through the rule");
    assert_eq!(fields.get("link"), Some(&FieldValue::Json(json!({"on": true}))));
    let refused = set_param_field(&params, &mut fields, "scale", json!(3));
    assert!(refused.is_err_and(|why| why.contains("takes an object")), "the rule's refusal is the answer");
    assert_eq!(fields.get("scale"), Some(&FieldValue::Json(json!({"w": 80, "h": 50}))), "a refusal changes nothing");
    set_param_field(&params, &mut fields, "plain", json!({"w": 1})).expect("a row without a rule takes the value");
    set_param_field(&params, &mut fields, "plain", json!({"h": 2})).expect("and replaces it");
    assert_eq!(fields.get("plain"), Some(&FieldValue::Json(json!({"h": 2}))), "without a rule the value replaces the held one");
}

// `enabled_above` and `enabled_when_differs` disable a row from the values, for the rows and for automation; turning
// the second switch on disables the constrained row.
#[trial]
fn rows_enabled_above_a_bound_or_while_two_keys_differ_follow_their_keys() {
    let params = vec![
        Param::new("width_on", "Width", ParamKind::bool(false)),
        Param::new("height_on", "Height", ParamKind::bool(false)),
        Param::new("constrain", "Constrain", ParamKind::bool(false)).enabled_when_differs("width_on", "height_on"),
        Param::new("dashes", "Dashes", ParamKind::int(Some(0), None, 0)),
        Param::new("gap", "Gap", ParamKind::number(Some(0.0), None, 1.0, 1.0, 1)).enabled_above("dashes", 0.0),
    ];
    let mut fields = DialogFields::from_pairs([("width_on", FieldValue::Bool(false)), ("height_on", FieldValue::Bool(false))]);
    assert!(set_param_field(&params, &mut fields, "constrain", json!(true)).is_err(), "both off: refused");
    assert!(set_param_field(&params, &mut fields, "gap", json!(2.0)).is_err(), "no dashes: refused");
    set_param_field(&params, &mut fields, "dashes", json!(2)).expect("dashes");
    set_param_field(&params, &mut fields, "gap", json!(2.0)).expect("an int above the bound enables the row");

    let values = Rc::new(RefCell::new(fields));
    let mut fixture = rows(params, &values);
    let disabled = |fixture: &Fixture| fixture.tree().is_disabled_key(fixture.by_label("Constrain").expect("the row").node);
    assert!(disabled(&fixture), "both switches off");
    let width = fixture.by_label("Width").expect("the width switch");
    fixture.click(&width).settle();
    assert!(!disabled(&fixture), "exactly one switch on");
    let height = fixture.by_label("Height").expect("the height switch");
    fixture.click(&height).settle();
    assert!(disabled(&fixture), "turning the second switch on disables the row");
}

// A disabled row shows its `disabled_value` and keeps its own value, which it shows again once enabled.
#[trial]
fn a_disabled_row_shows_its_disabled_value_and_keeps_its_own() {
    let params = vec![
        Param::new("paper", "Paper", ParamKind::bool(true)),
        Param::new("ink", "Ink", ParamKind::bool(false)).enabled_when("paper", false).disabled_value(true),
    ];
    let values = Rc::new(RefCell::new(DialogFields::from_pairs([("paper", FieldValue::Bool(true)), ("ink", FieldValue::Bool(false))])));
    let mut fixture = rows(params, &values);
    let ink = |fixture: &Fixture| {
        let tree = fixture.tree();
        let check = tree.with_role(Role::CHECK_BOX).into_iter().find(|key| tree.name_of(*key) == Some("Ink")).expect("the ink check box");
        tree.toggled_of(check)
    };
    assert_eq!(ink(&fixture), Some(craft_behavior::Mixed::Same(true)), "shown with the derived value while disabled");
    assert_eq!(values.borrow().bool("ink"), Some(false), "its own value stays");
    let paper = fixture.by_label("Paper").expect("the paper switch");
    fixture.click(&paper).settle();
    assert_eq!(ink(&fixture), Some(craft_behavior::Mixed::Same(false)), "enabled, it shows its own value again");
}

// A `blank_when_disabled` range row shows an empty field while it is disabled, and its kept value once enabled.
#[trial]
fn a_blank_when_disabled_range_row_is_empty_until_it_is_enabled() {
    let params = vec![
        Param::new("on", "On", ParamKind::bool(false)),
        Param::new("bend", "Bend", ParamKind::range(-100.0, 100.0, 50.0, SliderScale::Linear)).enabled_when("on", true).blank_when_disabled(),
    ];
    let values = Rc::new(RefCell::new(DialogFields::from_pairs([("on", FieldValue::Bool(false)), ("bend", FieldValue::Number(50.0))])));
    let mut fixture = rows(params, &values);
    let shown = |fixture: &Fixture| {
        let field = fixture.by_role(Role::SPIN_BUTTON).into_iter().next().expect("the row's field");
        fixture.tree().numeric_of(field.node).expect("a number field").value
    };
    assert_eq!(shown(&fixture), None, "disabled, the field is empty");
    assert_eq!(values.borrow().number("bend"), Some(50.0), "the row keeps its value");
    let on = fixture.by_label("On").expect("the switch");
    fixture.click(&on).settle();
    assert_eq!(shown(&fixture), Some(50.0), "enabled, it shows its value");
}

#[trial]
fn whole_popup_arrow_steps_stay_inside_whole_bounds_and_recover_from_fractional_values() {
    for (whole, start, key, expected) in
        [(true, 4.0, Key::ArrowUp, 4.0), (true, 4.8, Key::ArrowDown, 4.0), (true, 1.0, Key::ArrowDown, 1.0), (false, 4.79, Key::ArrowUp, 4.8)]
    {
        let row = Param::new("depth", "Depth", ParamKind::range(0.2, 4.8, start, SliderScale::Linear)).popup_slider();
        let row = if whole { row.whole_only() } else { row };
        let values = Rc::new(RefCell::new(DialogFields::from_pairs([("depth", FieldValue::Number(start))])));
        let mut fixture = rows(vec![row], &values);
        fixture.settle();
        let field = fixture.by_role(Role::SPIN_BUTTON).into_iter().next().expect("the popup row's field");
        fixture.click(&field).settle();
        fixture.key(key, Modifiers::NONE).settle();
        assert_eq!(values.borrow().number("depth"), Some(expected), "{key:?} from {start}, whole={whole}");
    }
}

/// A number row steps from the value as it is only when it opts in, and still stops at its bounds (photocraft#29457).
#[trial]
fn a_number_row_steps_from_the_value_as_it_is_when_it_opts_in() {
    for (opted_in, start, key, expected) in [
        (true, 101.0, Key::ArrowUp, 201.0),
        (true, 12.5, Key::ArrowUp, 112.5),
        (true, 50.0, Key::ArrowDown, 0.0),
        (false, 101.0, Key::ArrowUp, 200.0),
    ] {
        let row = Param::number("width", "Width", start, 100.0, 1).bounds(Some(0.0), None);
        let row = if opted_in { row.step_keeps_decimals() } else { row };
        let values = Rc::new(RefCell::new(DialogFields::new()));
        let mut fixture = rows(vec![row], &values);
        let field = fixture.by_label("Width").expect("the number row");
        fixture.click(&field).key(key, Modifiers::NONE).settle();
        assert_eq!(values.borrow().number("width"), Some(expected), "{key:?} from {start}, opted in: {opted_in}");
    }
}

// A length row reads typed text with the row's codec when it has one, as a plain number row does.
#[trial]
fn a_length_row_reads_with_its_codec() {
    let lengths = craft_ui::runtime::env::LengthUnits::new(UnitKind::Points, UnitKind::Points, 72.0);
    // A codec that reads a bare number as twice itself.
    let doubled = craft_behavior::NumberCodec::new(craft_behavior::Reader::new().bare(2.0), 2);
    let params = vec![
        Param::number("plain", "Plain", 0.0, 1.0, 2).length(lengths),
        Param::number("coded", "Coded", 0.0, 1.0, 2).length(lengths).codec(doubled),
    ];
    let values = Rc::new(RefCell::new(DialogFields::new()));
    let mut fixture = rows(params, &values);
    for label in ["Plain", "Coded"] {
        let field = fixture.by_label(label).expect("the length row");
        fixture.click(&field).settle();
        fixture.key(Key::A, Modifiers::COMMAND).type_text("3").key(Key::Enter, Modifiers::NONE).settle();
    }
    let (plain, coded) = (values.borrow().number("plain"), values.borrow().number("coded"));
    assert!(plain.zip(coded).is_some_and(|(plain, coded)| coded > plain), "the codec read the typed text: {plain:?} against {coded:?}");
}

/// A length row that keeps the typed unit shows its value in that unit once the entry is committed and reads the next
/// bare number in it, while the stored value stays in the stored unit (photocraft#29451).
#[trial]
fn a_length_row_keeps_the_typed_unit() {
    let lengths = craft_ui::runtime::env::LengthUnits::new(UnitKind::Pixels, UnitKind::Pixels, 72.0);
    let params = vec![Param::number("width", "Width", 50.5, 1.0, 2).length(lengths).length_decimals(2).keep_typed_unit()];
    let values = Rc::new(RefCell::new(DialogFields::new()));
    let mut fixture = rows(params.clone(), &values);
    let shows = |fixture: &Fixture, text: &str| fixture.texts().iter().any(|run| run.text == text);
    assert!((shows(&fixture, "50.5") || shows(&fixture, "50,5")) && shows(&fixture, "px"), "the row opens in its own unit, with its decimals");
    let mut enter = |text: &str| {
        let field = fixture.by_label("Width").expect("the length row");
        fixture.click(&field).settle();
        fixture.key(Key::A, Modifiers::COMMAND).type_text(text).key(Key::Enter, Modifiers::NONE).settle();
        (values.borrow().number("width").expect("a value"), shows(&fixture, "in"))
    };
    let (typed, kept) = enter("2in");
    assert!((typed - 144.0).abs() < 1e-6 && kept, "2in is 144 px and stays in inches: {typed}");
    let (bare, kept) = enter("3");
    assert!((bare - 216.0).abs() < 1e-6 && kept, "a bare 3 is 3 in: {bare}");
    // The unit is a field of the row: a length unit is taken, another kind is refused.
    let mut fields = values.borrow().clone();
    set_param_field(&params, &mut fields, "width.unit", json!("centimetres")).expect("a length unit");
    assert!(set_param_field(&params, &mut fields, "width.unit", json!("degrees")).is_err(), "an angle is no length");
    assert_eq!(fields.number("width"), Some(bare), "the unit leaves the stored value");
}

/// The change rule of a length row reads the unit that is typed with the number, when Enter follows in the same frame and
/// when it follows later.
#[trial]
fn the_change_rule_of_a_length_row_sees_the_typed_unit() {
    fn note_unit(fields: &mut DialogFields) {
        let unit = fields.text("width.unit").unwrap_or("none").to_owned();
        fields.set("seen", FieldValue::Text(unit));
    }
    let lengths = craft_ui::runtime::env::LengthUnits::new(UnitKind::Pixels, UnitKind::Pixels, 72.0);
    let (paste, enter) = (|| egui::Event::Paste("2in".to_owned()), || key_press(Key::Enter, Modifiers::NONE));
    for frames in [vec![vec![paste(), enter()]], vec![vec![paste()], vec![enter()]]] {
        let case = format!("{} frames", frames.len());
        let params = vec![Param::number("width", "Width", 50.0, 1.0, 2).length(lengths).keep_typed_unit().on_change(note_unit)];
        let values = Rc::new(RefCell::new(DialogFields::new()));
        let mut fixture = rows(params, &values);
        let field = fixture.by_label("Width").expect("the length row");
        fixture.click(&field).settle();
        fixture.key(Key::A, Modifiers::COMMAND);
        for events in frames {
            fixture.frame(events).settle();
        }
        let held = values.borrow();
        assert!(held.number("width").is_some_and(|width| (width - 144.0).abs() < 1e-6), "{case}: 2in is 144 px: {:?}", held.number("width"));
        assert!(held.text("width.unit").is_some(), "{case}: the row keeps the unit");
        assert_eq!(held.text("seen"), held.text("width.unit"), "{case}: the rule saw it");
    }
}

/// A row keeps a typed unit only with a length and no codec: otherwise it has no unit key, automation refuses the
/// unit, and the edits of a row that keeps one carry the unit it held before.
#[trial]
fn a_kept_typed_unit_needs_a_length_and_no_codec() {
    let lengths = craft_ui::runtime::env::LengthUnits::new(UnitKind::Pixels, UnitKind::Pixels, 72.0);
    let coded = craft_behavior::NumberCodec::new(craft_behavior::Reader::new().bare(2.0), 2);
    let plain = Param::number("plain", "Plain", 1.0, 0.0, 2).keep_typed_unit();
    let with_codec = Param::number("coded", "Coded", 1.0, 0.0, 2).length(lengths).codec(coded).keep_typed_unit();
    let late = Param::number("late", "Late", 1.0, 0.0, 2).keep_typed_unit().length(lengths);
    assert_eq!((plain.unit_key(), with_codec.unit_key(), late.unit_key()), (None, None, Some("late.unit")));
    let params = vec![plain, with_codec, late];
    let mut fields = DialogFields::new();
    for field in ["plain.unit", "coded.unit"] {
        assert!(set_param_field(&params, &mut fields, field, json!("inches")).is_err(), "{field} is no unit field");
    }
    set_param_field(&params, &mut fields, "late.unit", json!("inches")).expect("a length row takes its unit");
    // Units of the row's own come first.
    let units = || vec![NumberUnit::new("cm", UnitKind::Centimetres, "Centimeters", 72.0 / 2.54)];
    let menu = Param::number_with_units("menu", "Menu", 1.0, 1.0, 2, units()).length(lengths).keep_typed_unit();
    let shared = Param::number_in_units("shared", "Shared", 1.0, 1.0, 2, "units", units()).length(lengths).keep_typed_unit();
    assert_eq!((menu.unit_key(), shared.unit_key()), (Some("menu.unit"), None));
    let params = vec![menu, shared];
    for field in ["menu.unit", "shared.unit"] {
        assert!(set_param_field(&params, &mut fields, field, json!("inches")).is_err(), "inches is no unit of {field}");
    }

    let row = Param::number("width", "Width", 50.5, 1.0, 2).length(lengths).keep_typed_unit();
    let values = Rc::new(RefCell::new(DialogFields::new()));
    let (mut fixture, log) = logged_rows(vec![row], &values, false);
    let field = fixture.by_label("Width").expect("the length row");
    fixture.click(&field).settle();
    fixture.key(Key::A, Modifiers::COMMAND).type_text("2in").key(Key::Enter, Modifiers::NONE).settle();
    assert_eq!(values.borrow().text("width.unit"), Some("inches"));
    let ended = log.borrow().iter().find_map(|event| match event {
        EditEvent::Commit { before: craft_behavior::Mixed::Same(before), after, .. }
        | EditEvent::Set { before: craft_behavior::Mixed::Same(before), after, .. } => Some((before.clone(), after.clone())),
        _ => None,
    });
    let (before, after) = ended.expect("the entry is an edit");
    assert_eq!(before.text("width.unit"), None, "the unit before the edit is the one the row held");
    assert_eq!(after.text("width.unit"), Some("inches"));
    assert_eq!(before.number("width"), Some(50.5));

    // A mixed unit is still marked mixed before the edit.
    let row = Param::number("width", "Width", 50.5, 1.0, 2).length(lengths).keep_typed_unit();
    let values = Rc::new(RefCell::new(DialogFields::new()));
    values.borrow_mut().set_mixed("width.unit");
    let (mut fixture, log) = logged_rows(vec![row], &values, false);
    let field = fixture.by_label("Width").expect("the length row");
    fixture.click(&field).settle();
    fixture.key(Key::A, Modifiers::COMMAND).type_text("2in").key(Key::Enter, Modifiers::NONE).settle();
    assert!(!values.borrow().is_mixed("width.unit"), "the typed unit answers the mark");
    let marked = log.borrow().iter().find_map(|event| match event {
        EditEvent::Commit { before: craft_behavior::Mixed::Same(before), .. }
        | EditEvent::Set { before: craft_behavior::Mixed::Same(before), .. } => Some(before.is_mixed("width.unit")),
        _ => None,
    });
    assert_eq!(marked, Some(true));
}

/// Automation takes only a kept unit the row can convert to: inches on a pixel row without a usable resolution is
/// refused, the row's own unit and a convertible one are taken.
#[trial]
fn a_kept_typed_unit_must_convert_to_the_stored_unit() {
    use craft_ui::runtime::env::LengthUnits;
    let row = |pixels_per_inch: f64, stored: UnitKind| {
        Param::number("width", "Width", 1.0, 0.0, 2).length(LengthUnits::new(stored, stored, pixels_per_inch)).keep_typed_unit()
    };
    let mut fields = DialogFields::new();
    for ppi in [0.0, -72.0, f64::NAN, f64::INFINITY] {
        let params = vec![row(ppi, UnitKind::Pixels)];
        assert!(set_param_field(&params, &mut fields, "width.unit", json!("inches")).is_err(), "inches need pixels per inch, not {ppi}");
        set_param_field(&params, &mut fields, "width.unit", json!("pixels")).expect("the stored unit always converts");
        assert!(set_param_field(&params, &mut fields, "width.unit", json!("degrees")).is_err(), "an angle is no length");
    }
    let params = vec![row(0.0, UnitKind::Inches)];
    set_param_field(&params, &mut fields, "width.unit", json!("centimetres")).expect("lengths convert without pixels");
    assert!(set_param_field(&params, &mut fields, "width.unit", json!("pixels")).is_err(), "pixels need a resolution");
    let params = vec![row(96.0, UnitKind::Pixels)];
    set_param_field(&params, &mut fields, "width.unit", json!("inches")).expect("a usable resolution converts");
    // The unit goes with the row's key: a key changed after the opt-in leaves neither name writable.
    let mut renamed = row(96.0, UnitKind::Pixels);
    renamed.key = "height".into();
    assert_eq!(renamed.unit_key(), None);
    let params = vec![renamed];
    for field in ["width.unit", "height.unit"] {
        assert!(set_param_field(&params, &mut fields, field, json!("inches")).is_err(), "{field} is no unit field of the renamed row");
    }
}

/// The row's step and unit label go with its own unit: a kept typed unit steps by its own step, by one on a whole-only
/// row, after its symbol.
#[trial]
fn a_kept_typed_unit_steps_by_its_own_step() {
    let lengths = craft_ui::runtime::env::LengthUnits::new(UnitKind::Pixels, UnitKind::Pixels, 72.0);
    for (whole, inches) in [(false, 2.1), (true, 3.0)] {
        let row = Param::number("width", "Width", 10.0, 5.0, 2).length(lengths).unit_label("dots").keep_typed_unit();
        let row = if whole { row.whole_only() } else { row };
        let values = Rc::new(RefCell::new(DialogFields::new()));
        let mut fixture = rows(vec![row], &values);
        let field = fixture.by_label("Width").expect("the length row");
        fixture.click(&field).settle();
        let width = || values.borrow().number("width").expect("a value");
        fixture.key(Key::ArrowUp, Modifiers::NONE).settle();
        assert!((width() - 15.0).abs() < 1e-6, "the row's own step in its own unit, whole {whole}: {}", width());
        fixture.key(Key::A, Modifiers::COMMAND).type_text("2in").key(Key::Enter, Modifiers::NONE).settle();
        let field = fixture.by_label("Width").expect("the length row");
        fixture.click(&field).settle();
        fixture.key(Key::ArrowUp, Modifiers::NONE).settle();
        assert!((width() - inches * 72.0).abs() < 1e-6, "the inch's step, whole {whole}: {}", width());
        assert!(!fixture.texts().iter().any(|run| run.text == "dots"), "inches are not labelled with the row's own unit");
    }
}

// A popup-slider range row reads typed text with the row's codec when it has one (photocraft#19646).
#[trial]
fn a_popup_range_row_reads_with_its_codec() {
    // A codec that reads a bare number as twice itself.
    let doubled = craft_behavior::NumberCodec::new(craft_behavior::Reader::new().bare(2.0), 0);
    let row = |key: &'static str, label: &'static str| Param::new(key, label, ParamKind::range(0.0, 100.0, 50.0, SliderScale::Linear)).popup_slider();
    let params = vec![row("plain", "Plain"), row("coded", "Coded").codec(doubled)];
    let values = Rc::new(RefCell::new(DialogFields::new()));
    let mut fixture = rows(params, &values);
    for label in ["Plain", "Coded"] {
        let field = fixture.by_label(label).expect("the popup range row");
        fixture.click(&field).settle();
        fixture.key(Key::A, Modifiers::COMMAND).type_text("3").key(Key::Enter, Modifiers::NONE).settle();
    }
    let (plain, coded) = (values.borrow().number("plain"), values.borrow().number("coded"));
    // Equality, not ordering: a coded row that rejected the text keeps its default, which is above the plain row too.
    assert_eq!(plain, Some(3.0), "the plain row read the typed number");
    assert_eq!(coded, plain.map(|plain| plain * 2.0), "the codec read the typed text");
}

/// A range row with lengths shows its value in the shown unit and keeps the stored one, with a permanent slider and
/// with a popup one; a bare typed number is in the shown unit.
#[trial]
fn a_range_row_shows_a_length_in_the_shown_unit() {
    let lengths = craft_ui::runtime::env::LengthUnits::new(UnitKind::Points, UnitKind::Inches, 72.0);
    let depth = Param::new("depth", "Depth", ParamKind::range(0.0, 720.0, 72.0, SliderScale::Linear)).length(lengths);
    for popup in [false, true] {
        let row = if popup { depth.clone().popup_slider() } else { depth.clone() };
        let values = Rc::new(RefCell::new(DialogFields::new()));
        values.borrow_mut().set("depth", FieldValue::Number(72.0));
        let mut fixture = rows(vec![row], &values);
        fixture.room(Vec2::new(1280.0, 800.0)).settle();
        let texts = fixture.texts();
        assert!(texts.iter().any(|run| run.text == "in"), "the shown unit's symbol, popup {popup}");
        assert!(!texts.iter().any(|run| run.text == "pt" || run.text.starts_with("72")), "no stored-unit text, popup {popup}");
        let tree = fixture.tree();
        let field = fixture.by_role(Role::SPIN_BUTTON).into_iter().find(|target| tree.name_of(target.node) == Some("Depth")).expect("the field");
        fixture.click(&field).settle();
        fixture.key(Key::A, Modifiers::COMMAND).type_text("2").key(Key::Enter, Modifiers::NONE).settle();
        let stored = values.borrow().number("depth");
        assert!(stored.is_some_and(|points| (points - 144.0).abs() < 1e-6), "2 in is 144 pt, popup {popup}: {stored:?}");
    }
    // A set step is in the stored unit: Up on a popup row's field moves 72 pt, one inch.
    let values = Rc::new(RefCell::new(DialogFields::new()));
    values.borrow_mut().set("depth", FieldValue::Number(72.0));
    let mut fixture = rows(vec![depth.popup_slider().step(72.0)], &values);
    let field = fixture.by_role(Role::SPIN_BUTTON).into_iter().next().expect("the popup row's field");
    fixture.click(&field).settle();
    fixture.key(Key::ArrowUp, Modifiers::NONE).settle();
    let stepped = values.borrow().number("depth");
    assert!(stepped.is_some_and(|points| (points - 144.0).abs() < 1e-6), "one step of 72 pt: {stepped:?}");
}

/// A range row with lengths and a set step, with a permanent slider and with a popup one: the step is in the stored
/// unit, so Up on the field moves by it, and a typed value goes to its nearest multiple.
#[trial]
fn a_length_range_row_steps_and_snaps_its_field_by_the_set_step() {
    let lengths = craft_ui::runtime::env::LengthUnits::new(UnitKind::Points, UnitKind::Inches, 72.0);
    let depth = Param::new("depth", "Depth", ParamKind::range(0.0, 720.0, 144.0, SliderScale::Linear)).length(lengths).step(144.0);
    for popup in [false, true] {
        let row = if popup { depth.clone().popup_slider() } else { depth.clone() };
        let values = Rc::new(RefCell::new(DialogFields::new()));
        values.borrow_mut().set("depth", FieldValue::Number(144.0));
        let mut fixture = rows(vec![row], &values);
        fixture.room(Vec2::new(1280.0, 800.0)).settle();
        let tree = fixture.tree();
        let field = fixture.by_role(Role::SPIN_BUTTON).into_iter().find(|target| tree.name_of(target.node) == Some("Depth")).expect("the field");
        fixture.click(&field).settle();
        fixture.key(Key::ArrowUp, Modifiers::NONE).settle();
        let stepped = values.borrow().number("depth");
        assert!(stepped.is_some_and(|points| (points - 288.0).abs() < 1e-6), "one step of 144 pt, popup {popup}: {stepped:?}");
        fixture.key(Key::A, Modifiers::COMMAND).type_text("1.4").key(Key::Enter, Modifiers::NONE).settle();
        let typed = values.borrow().number("depth");
        assert!(typed.is_some_and(|points| (points - 144.0).abs() < 1e-6), "1.4 in snaps to 2 in, 144 pt, popup {popup}: {typed:?}");
    }
}

/// A whole-only popup row with lengths and no step of its own steps its field by one shown unit, not the length's
/// fine step; a row that is not whole-only keeps the fine step.
#[trial]
fn a_whole_only_length_popup_row_steps_by_whole_shown_units() {
    let lengths = craft_ui::runtime::env::LengthUnits::new(UnitKind::Points, UnitKind::Inches, 72.0);
    let up_from_two_inches = |whole: bool| {
        let depth = Param::new("depth", "Depth", ParamKind::range(0.0, 720.0, 144.0, SliderScale::Linear)).length(lengths).popup_slider();
        let values = Rc::new(RefCell::new(DialogFields::new()));
        values.borrow_mut().set("depth", FieldValue::Number(144.0));
        let mut fixture = rows(vec![if whole { depth.whole_only() } else { depth }], &values);
        fixture.room(Vec2::new(1280.0, 800.0)).settle();
        let field = fixture.by_role(Role::SPIN_BUTTON).into_iter().next().expect("the popup row's field");
        fixture.click(&field).settle();
        fixture.key(Key::ArrowUp, Modifiers::NONE).settle();
        values.borrow().number("depth")
    };
    let whole = up_from_two_inches(true);
    assert!(whole.is_some_and(|points| (points - 216.0).abs() < 1e-6), "2 in steps to 3 in, 216 pt: {whole:?}");
    let fine = up_from_two_inches(false);
    assert!(
        fine.is_some_and(|points| (points - 144.0).abs() > 1e-6 && (points - 216.0).abs() > 1e-6),
        "a row that is not whole-only steps finely: {fine:?}"
    );
}

/// A whole-only popup length row keeps a set step only when it is whole in the shown unit: 36 pt is half an inch, so
/// the field steps by one inch, while 144 pt is two inches and is kept.
#[trial]
fn a_whole_only_length_popup_row_ignores_a_step_that_is_a_fraction_of_the_shown_unit() {
    let lengths = craft_ui::runtime::env::LengthUnits::new(UnitKind::Points, UnitKind::Inches, 72.0);
    let up_from_two_inches = |step: f64| {
        let depth = Param::new("depth", "Depth", ParamKind::range(0.0, 720.0, 144.0, SliderScale::Linear))
            .length(lengths)
            .popup_slider()
            .step(step)
            .whole_only();
        let values = Rc::new(RefCell::new(DialogFields::new()));
        values.borrow_mut().set("depth", FieldValue::Number(144.0));
        let mut fixture = rows(vec![depth], &values);
        fixture.room(Vec2::new(1280.0, 800.0)).settle();
        let field = fixture.by_role(Role::SPIN_BUTTON).into_iter().next().expect("the popup row's field");
        fixture.click(&field).settle();
        fixture.key(Key::ArrowUp, Modifiers::NONE).settle();
        values.borrow().number("depth")
    };
    let half = up_from_two_inches(36.0);
    assert!(half.is_some_and(|points| (points - 216.0).abs() < 1e-6), "a half-inch step is ignored, 2 in to 3 in: {half:?}");
    let two = up_from_two_inches(144.0);
    assert!(two.is_some_and(|points| (points - 288.0).abs() < 1e-6), "a two-inch step is kept, 2 in to 4 in: {two:?}");
}

/// A whole-only length popup row judges its set step in the shown unit: half an inch stored is 36 pt shown, a whole
/// step, so ArrowUp moves by it and not by one point.
#[trial]
fn a_whole_only_length_popup_row_keeps_a_step_that_is_whole_in_the_shown_unit() {
    let lengths = craft_ui::runtime::env::LengthUnits::new(UnitKind::Inches, UnitKind::Points, 72.0);
    let depth =
        Param::new("depth", "Depth", ParamKind::range(0.0, 10.0, 2.0, SliderScale::Linear)).length(lengths).popup_slider().step(0.5).whole_only();
    let values = Rc::new(RefCell::new(DialogFields::new()));
    values.borrow_mut().set("depth", FieldValue::Number(2.0));
    let mut fixture = rows(vec![depth], &values);
    fixture.room(Vec2::new(1280.0, 800.0)).settle();
    let field = fixture.by_role(Role::SPIN_BUTTON).into_iter().next().expect("the popup row's field");
    fixture.click(&field).settle();
    fixture.key(Key::ArrowUp, Modifiers::NONE).settle();
    let after = values.borrow().number("depth");
    assert!(after.is_some_and(|inches| (inches - 2.5).abs() <= 1e-6), "the step is 0.5 in (36 pt), not 1 pt: {after:?}");
}

/// A converted step that is whole only up to rounding error still counts: 25.4 cm is 9.999999999999998 in.
#[trial]
fn a_whole_only_length_popup_step_survives_coarse_stored_decimals() {
    let lengths = craft_ui::runtime::env::LengthUnits::new(UnitKind::Inches, UnitKind::Points, 72.0);
    let depth =
        Param::new("depth", "Depth", ParamKind::range(0.0, 10.0, 0.0, SliderScale::Linear)).length(lengths).popup_slider().decimals(1).whole_only();
    let values = Rc::new(RefCell::new(DialogFields::new()));
    values.borrow_mut().set("depth", FieldValue::Number(0.0));
    let mut fixture = rows(vec![depth], &values);
    fixture.room(Vec2::new(1280.0, 800.0)).settle();
    let field = fixture.by_role(Role::SPIN_BUTTON).into_iter().next().expect("the popup row's field");
    fixture.click(&field).settle();
    fixture.key(Key::ArrowUp, Modifiers::NONE).settle();
    let shown = values.borrow().number("depth").expect("the stepped length") * 72.0;
    assert!((shown - 1.0).abs() < 1e-9, "the step stored one point: {shown}");
}

/// Remembering a whole-only length popup row, or setting it by automation, keeps the digits its edit stored: a
/// whole number of points in an inch row reopens as that many points.
#[trial]
fn a_whole_only_length_popup_keeps_its_edits_digits_when_remembered_or_set() {
    let lengths = craft_ui::runtime::env::LengthUnits::new(UnitKind::Inches, UnitKind::Points, 72.0);
    for (decimals, step, presses) in [(1, None, 1), (0, Some(1.0 / 72.0), 36)] {
        let depth =
            Param::new("depth", "Depth", ParamKind::range(0.0, 10.0, 0.0, SliderScale::Linear)).length(lengths).popup_slider().decimals(decimals);
        let depth = step.map_or(depth.clone(), |step| depth.step(step)).whole_only();
        let params = vec![depth];
        let values = Rc::new(RefCell::new(DialogFields::new()));
        values.borrow_mut().set("depth", FieldValue::Number(0.0));
        let mut fixture = rows(params.clone(), &values);
        fixture.room(Vec2::new(1280.0, 800.0)).settle();
        let field = fixture.by_role(Role::SPIN_BUTTON).into_iter().next().expect("the popup row's field");
        fixture.click(&field).settle();
        for _ in 0..presses {
            fixture.key(Key::ArrowUp, Modifiers::NONE).settle();
        }
        let edited = values.borrow().number("depth").expect("the stepped length");
        assert!((edited * 72.0 - f64::from(presses)).abs() < 1e-9, "decimals({decimals}): the edit stored {presses} pt: {edited}");
        assert_eq!(ParamDialog::remembered(&params, &values.borrow()).number("depth"), Some(edited), "decimals({decimals}): remembered");
        let mut set = DialogFields::new();
        set_param_field(&params, &mut set, "depth", json!(edited)).expect("automation takes the edited length");
        assert_eq!(set.number("depth"), Some(edited), "decimals({decimals}): automation");
    }
}

#[trial]
fn a_whole_only_length_popup_row_keeps_a_step_that_is_whole_up_to_rounding() {
    let lengths = craft_ui::runtime::env::LengthUnits::new(UnitKind::Centimetres, UnitKind::Inches, 72.0);
    let depth =
        Param::new("depth", "Depth", ParamKind::range(0.0, 1000.0, 0.0, SliderScale::Linear)).length(lengths).popup_slider().step(25.4).whole_only();
    let values = Rc::new(RefCell::new(DialogFields::new()));
    values.borrow_mut().set("depth", FieldValue::Number(0.0));
    let mut fixture = rows(vec![depth], &values);
    fixture.room(Vec2::new(1280.0, 800.0)).settle();
    let field = fixture.by_role(Role::SPIN_BUTTON).into_iter().next().expect("the popup row's field");
    fixture.click(&field).settle();
    fixture.key(Key::ArrowUp, Modifiers::NONE).settle();
    let after = values.borrow().number("depth");
    assert!(after.is_some_and(|cm| (cm - 25.4).abs() <= 1e-6), "the step is 25.4 cm (10 in), not 1 in: {after:?}");
}

/// A row marked `beside_previous` stands on the line of the row before it, where an unmarked one stands below.
#[trial]
fn a_row_beside_the_previous_one_shares_its_line() {
    let top = |beside: bool| {
        let second = Param::number("second", "Second", 1.0, 1.0, 0);
        let params = vec![Param::number("first", "First", 1.0, 1.0, 0), if beside { second.beside_previous() } else { second }];
        let values = Rc::new(RefCell::new(DialogFields::new()));
        let shown = values.clone();
        let mut fixture = Fixture::new(move |ui| {
            let _ = ParamRows::new("Form", &params, Bind::bound(&mut *shown.borrow_mut())).labels(LabelScheme::Inline).show(ui);
        });
        fixture.settle();
        let at = |name: &str| fixture.texts().iter().find(|text| text.text.contains(name)).map(|text| text.rect.center().y);
        at("First").zip(at("Second")).map(|(first, second)| second - first)
    };
    let (stacked, beside) = (top(false), top(true));
    assert!(stacked.is_some_and(|gap| gap > 10.0), "unmarked rows stack: {stacked:?}");
    assert!(beside.is_some_and(|gap| gap.abs() < 3.0), "a beside row shares the line: {beside:?}");
}

/// A line of rows beside each other (two selects and an uncaptioned field, a search's criterion) in a dialog with
/// room to spare stands on one line: the line asks the dialog for its one-line width, as a paragraph asks for its
/// width up to the dialog's wrap width, instead of wrapping at the width the dialog's other rows settle on.
#[trial]
fn a_line_of_rows_beside_each_other_keeps_one_line_in_a_dialog_with_room() {
    let options = |names: &[&str]| -> Vec<(String, Label)> { names.iter().map(|name| ((*name).to_owned(), (*name).to_owned().into())).collect() };
    let rows = vec![
        Param::new("scope", "Find in", ParamKind::radio(options(&["Project", "Timeline"]), None)).options_after_caption(),
        Param::new("column", "", ParamKind::choice(options(&["Name", "Media Type"]), None)),
        Param::new("operator", "", ParamKind::choice(options(&["Contains", "Does Not Contain"]), None)).beside_previous(),
        Param::new("text", "Find", ParamKind::text("")).hide_caption().beside_previous(),
        Param::new("match", "Match", ParamKind::radio(options(&["All", "Any"]), None)).options_after_caption(),
        Param::new("case", "Case Sensitive", ParamKind::bool(false)).beside_previous(),
    ];
    let mut fixture = Fixture::new(move |ui| {
        let mut fields = DialogFields::new();
        ParamDialog::new("find", "Find", rows.clone()).values(Bind::bound(&mut fields)).show(ui);
    });
    fixture.room(Vec2::new(1400.0, 900.0)).settle();
    let field = fixture.by_label("Find").expect("the criterion field").rect;
    let operator = fixture.texts().iter().find(|text| text.text == "Contains").map(|text| text.rect).expect("the operator");
    assert!(
        operator.center().y > field.top() && operator.center().y < field.bottom(),
        "the field stands on the selects' line: {field:?} beside {operator:?}"
    );
}

/// FilmCraft's Project Settings scratch disks: a folder field with its Browse part and a button beside it share
/// one line, as production's, though a full-width path note under them is what widens the dialog (under FilmCraft's
/// `ParagraphSpan::Column`, where the row spreads across the dialog's width).
#[trial]
fn a_browse_field_and_the_button_beside_it_keep_one_line_over_a_wide_note() {
    use craft_ui::layout::ParagraphSpan;
    use craft_ui::patterns::form_dialogs::ParamTab;
    use craft_ui::runtime::requests::PathKind;
    let mut rows = Vec::new();
    for disk in ["captured", "previews"] {
        rows.push(Param::new(disk, "Captured and Generated", ParamKind::text("")).browse(PathKind::Folder));
        rows.push(Param::custom(format!("{disk}.same"), "", |ui, _, _| ui.button("Same as Project")).beside_previous());
        rows.push(
            Param::read_only_text(format!("{disk}.path"), "", "Path: /srv/media/Videos/Wedding Edit/Previews/Long Folder Name For The Path Row")
                .full_width(),
        );
    }
    let mut fixture = Fixture::new(move |ui| {
        let mut fields = DialogFields::new();
        ParamDialog::new("settings", "Project Settings", vec![Param::read_only_text("project", "Project", "saved")])
            .tabs(vec![ParamTab::new("Scratch Disks", rows.clone()), ParamTab::new("General", vec![Param::new("g", "G", ParamKind::bool(false))])])
            .values(Bind::bound(&mut fields))
            .show(ui);
    });
    fixture.root_value(ParagraphSpan::Column).room(Vec2::new(1400.0, 900.0)).settle();
    let field = fixture.by_label("Captured and Generated").expect("the folder field").rect;
    let button = fixture.texts().iter().find(|text| text.text == "Same as Project").map(|text| text.rect).expect("the button");
    assert!(
        button.center().y > field.top() && button.center().y < field.bottom(),
        "the button stands on the field's line: {field:?} beside {button:?}"
    );
}

/// The texts of a document form (`LabelScheme::Inline`) over `params`, with their rects.
fn inline_texts(params: Vec<Param>) -> Vec<(String, egui::Rect)> {
    let values = Rc::new(RefCell::new(DialogFields::new()));
    let shown = values.clone();
    let mut fixture = Fixture::new(move |ui| {
        let _ = ParamRows::new("Form", &params, Bind::bound(&mut *shown.borrow_mut())).labels(LabelScheme::Inline).show(ui);
    });
    fixture.settle();
    fixture.texts().iter().map(|text| (text.text.clone(), text.rect)).collect()
}

/// DeckCraft's Paste Special: under `RadioLayout::Column` a document form's radio row puts its caption over its
/// options, one per line, where the default line arrangement sets the caption and options on one line.
#[trial]
fn a_document_forms_radio_column_heads_its_options_one_per_line() {
    let texts = |layout: RadioLayout| {
        let ways = vec![("theme".to_owned(), Label::from("Use Destination Theme")), ("text".to_owned(), Label::from("Keep Text Only"))];
        let params = vec![Param::new("as", "As", ParamKind::radio(ways, Some("theme".to_owned())))];
        let values = Rc::new(RefCell::new(DialogFields::new()));
        let mut fixture = Fixture::new(move |ui| {
            let _ = ParamRows::new("Form", &params, Bind::bound(&mut *values.borrow_mut())).labels(LabelScheme::Inline).radios(layout).show(ui);
        });
        fixture.settle();
        let texts: Vec<(String, egui::Rect)> = fixture.texts().iter().map(|text| (text.text.clone(), text.rect)).collect();
        let at =
            |name: &str| texts.iter().find(|(text, _)| text.trim() == name).map(|(_, rect)| *rect).unwrap_or_else(|| panic!("{name}: {texts:?}"));
        (at("As"), at("Use Destination Theme"), at("Keep Text Only"))
    };
    let (caption, first, second) = texts(RadioLayout::Line);
    assert!((caption.center().y - first.center().y).abs() < 3.0, "the line arrangement sets the caption beside the options");
    assert!(second.left() > first.right(), "the line arrangement sets the options side by side");
    let (caption, first, second) = texts(RadioLayout::Column);
    assert!(caption.bottom() <= first.top() + 1.0, "the caption heads the options");
    assert!(second.top() >= first.bottom(), "the options stand one per line");
}

/// The rect of the first text that contains `name`.
fn text_at(texts: &[(String, egui::Rect)], name: &str) -> Option<egui::Rect> {
    texts.iter().find(|(text, _)| text.contains(name)).map(|(_, rect)| *rect)
}

/// Production's Split: a radio row with `stacked_options` stands its options in a column with no caption, also in a
/// document form, and a row marked `under_option` stands under its option, before the next option.
#[trial]
fn stacked_options_nest_each_rows_under_its_option() {
    let ways = vec![("pages".to_owned(), Label::from("Number of pages")), ("size".to_owned(), Label::from("File size"))];
    let params = vec![
        Param::new("mode", "Split by", ParamKind::radio(ways, Some("pages".to_owned()))).stacked_options(),
        Param::number("pages", "Pages per file", 1.0, 1.0, 0).under_option("pages"),
        Param::number("size", "At most", 2.0, 0.1, 1).under_option("size"),
    ];
    let texts = inline_texts(params);
    assert!(text_at(&texts, "Split by").is_none(), "no caption over or beside stacked options: {texts:?}");
    let (pages, per_file, size, at_most) = (
        text_at(&texts, "Number of pages").expect("the first option"),
        text_at(&texts, "Pages per file").expect("the first option's row"),
        text_at(&texts, "File size").expect("the second option"),
        text_at(&texts, "At most").expect("the second option's row"),
    );
    assert!(
        pages.bottom() <= per_file.top() + 1.0 && per_file.bottom() <= size.top() + 1.0,
        "the row stands between its option and the next: {texts:?}"
    );
    assert!(size.bottom() <= at_most.top() + 1.0, "the second row stands under the second option: {texts:?}");
}

/// A full-width custom row beneath a stacked option keeps the room of the form behind its indent.
#[trial]
fn a_full_width_custom_row_under_a_stacked_option_keeps_form_width() {
    let widths = Arc::new(std::sync::Mutex::new([0.0_f32; 2]));
    let measure = |at: usize, key: &str| {
        let widths = widths.clone();
        Param::custom(key, "", move |ui, _, _| {
            widths.lock().unwrap()[at] = ui.available_width();
            ui.label("Detail")
        })
        .full_width()
    };
    let options = vec![("one".to_owned(), Label::from("First option")), ("two".to_owned(), Label::from("Second option"))];
    let rows = vec![
        measure(0, "standalone"),
        Param::new("kind", "Kind", ParamKind::radio(options, Some("one".to_owned()))).stacked_options(),
        measure(1, "nested").under_option("one"),
    ];
    inline_texts(rows);
    let [standalone, nested] = *widths.lock().unwrap();
    assert!(standalone > 0.0 && nested > standalone / 2.0, "the nested row takes the form width behind its indent: {nested}/{standalone}");
}

/// Production's Background: a row under an option of a row of options stands right after that option on its line,
/// its control alone (no caption), before the next option.
#[trial]
fn a_row_under_an_option_in_a_row_follows_it_with_no_caption() {
    let sources = vec![("colour".to_owned(), Label::from("From colour")), ("file".to_owned(), Label::from("File"))];
    let params = vec![
        Param::new("source", "Source", ParamKind::radio(sources, Some("colour".to_owned()))).options_in_row(),
        Param::number("strength", "Strength", 3.0, 1.0, 0).under_option("colour"),
    ];
    let texts = inline_texts(params);
    assert!(text_at(&texts, "Strength").is_none(), "the nested control shows no caption: {texts:?}");
    let (colour, file) = (text_at(&texts, "From colour").expect("the first option"), text_at(&texts, "File").expect("the second option"));
    let value = texts.iter().find(|(text, _)| text.trim() == "3").map(|(_, rect)| *rect).expect("the nested field shows its value");
    assert!((value.center().y - colour.center().y).abs() < 6.0, "on the options' line: {texts:?}");
    assert!(value.left() > colour.right() && value.right() < file.left(), "between its option and the next: {texts:?}");
}

/// In a document form a group row under a heading of its own name shows the name once (production's Enhance: Pages
/// over the page range options), as a radio row does.
#[trial]
fn a_group_row_under_a_heading_of_its_name_shows_the_name_once() {
    let params = vec![Param::section("Pages"), Param::custom("pages", "Pages", |ui, _, _| ui.label("The options"))];
    let texts = inline_texts(params);
    let names = texts.iter().filter(|(text, _)| text.trim() == "Pages").count();
    assert_eq!(names, 1, "the heading alone names the group: {texts:?}");
    assert!(text_at(&texts, "The options").is_some(), "the group shows: {texts:?}");
}

#[trial]
fn hiding_side_captions_keeps_the_heading_above_a_custom_row() {
    let params = vec![Param::custom("pages", "Pages", |ui, _, _| ui.label("The options")).hide_caption()];
    let texts = inline_texts(params);
    assert!(text_at(&texts, "Pages").unwrap().bottom() <= text_at(&texts, "The options").unwrap().top());
}

#[trial]
fn a_hidden_caption_does_not_indent_an_inline_field_without_a_shared_column() {
    let params = [
        Param::new("first", "A long visible caption", ParamKind::text("first")),
        Param::new("second", "Second", ParamKind::text("second")).hide_caption(),
    ];
    let mut values = DialogFields::new();
    let mut fixture = Fixture::new(move |ui| {
        ParamRows::new("Form", &params, Bind::bound(&mut values)).labels(LabelScheme::Inline).show(ui);
    });
    fixture.settle();
    let name = fixture.texts().iter().find(|text| text.text.contains("A long visible caption")).unwrap();
    let hidden = fixture.by_role(Role::TEXT_INPUT).into_iter().find(|target| fixture.tree().name_of(target.node) == Some("Second")).unwrap();
    assert!((name.rect.left() - hidden.rect.left()).abs() <= 1.0, "the hidden row starts at the leading edge: {hidden:?}");
}

/// A text row with `select_on_focus` selects its whole text when it takes the focus, so typing replaces it (PdfCraft's
/// Rename opens on the name selected); a row without it keeps the text and types at the caret.
#[trial]
fn a_text_row_that_selects_on_focus_is_replaced_by_typing() {
    for (select, expected) in [(true, "Draft"), (false, "")] {
        let param = Param::new("name", "Name", ParamKind::text("Report"));
        let params = vec![if select { param.select_on_focus() } else { param }];
        let values = Rc::new(RefCell::new(DialogFields::new()));
        values.borrow_mut().set("name", FieldValue::Text("Report".into()));
        let mut fixture = rows(params, &values);
        let field = fixture.by_label("Name").expect("the name row has a field");
        fixture.click(&field).settle();
        fixture.type_text("Draft").settle();
        let typed = values.borrow().text("name").map(str::to_owned);
        if select {
            assert_eq!(typed.as_deref(), Some(expected), "typing replaced the selected name");
        } else {
            assert!(typed.as_deref().is_some_and(|text| text.contains("Report") && text.contains("Draft")), "typing kept the name: {typed:?}");
        }
    }
}

/// Production's Opacity row: a short slider and a number field as wide as its value, the row as wide as its content.
/// An unmarked range row's slider takes the room the form offers.
#[trial]
fn a_short_slider_row_is_as_wide_as_its_content() {
    let widths = |short: bool| {
        let row = Param::new("opacity", "Opacity", ParamKind::range(0.0, 100.0, 100.0, Default::default())).decimals(1);
        let params = vec![if short { row.short_slider() } else { row }];
        let values = Rc::new(RefCell::new(DialogFields::new()));
        let shown = values.clone();
        let mut fixture = Fixture::new(move |ui| {
            let _ = ParamRows::new("Form", &params, Bind::bound(&mut *shown.borrow_mut())).labels(LabelScheme::Inline).show(ui);
        });
        fixture.room(egui::vec2(800.0, 400.0));
        fixture.settle();
        let slider = fixture.by_role(Role::SLIDER).first().map(|slider| slider.rect.width());
        let field = fixture.by_role(Role::SPIN_BUTTON).first().map(|field| field.rect.width());
        (slider.unwrap_or(f32::NAN), field.unwrap_or(f32::NAN))
    };
    let ((long, wide), (short, narrow)) = (widths(false), widths(true));
    assert!(long > 300.0, "an unmarked slider fills the row: {long}");
    assert!(short < 120.0 && short > 40.0, "a short slider is about a short field long: {short}");
    assert!(narrow <= wide, "the short row's number field ({narrow}) is no wider than the unmarked one's ({wide})");
}

/// A host's current choice that the list no longer offers (a saved device that is gone) stays the value and shows
/// marked missing until the user picks an offered option.
#[trial]
fn a_missing_choice_stays_visible_until_an_available_option_is_picked() {
    let params = vec![Param::new("device", "Device", ParamKind::choice(vec![("live".into(), "Available".into())], None))];
    let values = Rc::new(RefCell::new(DialogFields::new()));
    values.borrow_mut().set("device", FieldValue::Text("Disconnected".into()));
    let mut fixture = rows(params, &values);
    fixture.settle();
    assert_eq!(values.borrow().text("device"), Some("Disconnected"));
    assert!(fixture.texts().iter().any(|text| text.text.contains("Disconnected") && text.text.contains("missing")));
    let field = fixture.by_label("Device").expect("choice");
    fixture.click(&field).settle();
    let available = fixture.by_label("Available").expect("available option");
    fixture.click(&available).settle();
    assert_eq!(values.borrow().text("device"), Some("live"));
}

/// Free text is left out of the remembered values unless its row opts in.
#[trial]
fn a_text_row_is_remembered_only_when_it_opts_in() {
    let params = vec![Param::new("pattern", "Pattern", ParamKind::text("")).remembered_text(), Param::new("note", "Note", ParamKind::text(""))];
    let mut fields = DialogFields::new();
    fields.set("pattern", "Shot {n}");
    fields.set("note", "draft");
    let kept = ParamDialog::remembered(&params, &fields);
    assert_eq!(kept.text("pattern"), Some("Shot {n}"), "the opted-in row is remembered");
    assert_eq!(kept.text("note"), None, "a plain text row is not");
}

/// A Browse button the host turns off shows disabled; the field before it still takes text.
#[trial]
fn a_browse_turned_off_is_disabled_and_its_field_still_edits() {
    use craft_ui::runtime::requests::PathKind;
    let values = Rc::new(RefCell::new(DialogFields::new()));
    let params = vec![
        Param::new("on", "Source", ParamKind::text("")).browse(PathKind::Folder),
        Param::new("off", "Target", ParamKind::text("")).browse(PathKind::Folder).browse_enabled(false),
    ];
    let fixture = rows(params, &values);
    let buttons: Vec<_> = fixture
        .by_role(Role::BUTTON)
        .into_iter()
        .map(|target| target.node)
        .filter(|node| fixture.tree().name_of(*node).is_some_and(|name| name.starts_with("Browse")))
        .collect();
    assert_eq!(buttons.len(), 2, "each row shows its Browse button");
    assert!(!fixture.tree().is_disabled_key(buttons[0]), "the first row's Browse takes input");
    assert!(fixture.tree().is_disabled_key(buttons[1]), "the turned-off Browse is disabled");
    let target = fixture.by_label("Target").expect("the turned-off row's field");
    assert!(!fixture.tree().is_disabled_key(target.node), "its field still edits");
}

/// The Contents rows of a dialog whose choice has a colour option, as a fill dialog's "Color…".
fn filling_params() -> Vec<Param> {
    let options = vec![("plain".to_owned(), Label::from("Plain")), ("color".to_owned(), Label::from("Color…"))];
    vec![Param::new("contents", "Contents", ParamKind::choice(options, Some("plain".into()))).option_picks_color("color", "color", "Fill Color")]
}

fn filling(fields: &mut DialogFields) -> ParamDialog<'_> {
    ParamDialog::new("fill", "Fill", filling_params()).values(Bind::bound(fields))
}

/// Opens the Contents list and picks `option` in it.
fn pick_contents(fixture: &mut Fixture, option: &str) {
    let contents = fixture.by_label("Contents").expect("the Contents select");
    fixture.click(&contents).idle(4);
    let row = fixture
        .by_role(Role::LIST_BOX_OPTION)
        .into_iter()
        .find(|row| fixture.tree().name_of(row.node) == Some(option))
        .expect("the option in the open list");
    fixture.click(&row).idle(4);
}

// A colour option asks for the picker on every pick, also while it is the chosen one, and the answer lands under its
// key with no row of its own; picking another option asks nothing.
#[trial]
fn a_choice_rows_colour_option_asks_for_the_picker_on_every_pick() {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let shown = Rc::clone(&host);
    let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
    fixture.room(Vec2::new(1200.0, 900.0));
    let mut opening = DialogFields::new();
    opening.set("color", FieldValue::Color([0.2, 0.8, 0.4]));
    let id = host.borrow_mut().open(HostedParamDialog::new(fixture.ctx(), "fill", opening, filling));
    fixture.idle(6);
    assert!(fixture.by_label("Fill Color").is_none(), "the colour has no row of its own");

    pick_contents(&mut fixture, "Color…");
    let (named, request) = host.borrow_mut().take_color_request().expect("picking the colour option asks for the picker");
    assert_eq!((named, request.key.as_str()), (id, "color"), "the request names the dialog and the option's key");
    assert_eq!(request.title.map(|title| title.as_str().to_owned()).as_deref(), Some("Fill Color"));
    assert_eq!(request.color.map(|color| color.to_rgb_array()), Some([0.2, 0.8, 0.4]), "the picker opens at the held colour");
    assert_eq!(on_fields(&host, |fields| fields.text("contents").map(str::to_owned)).as_deref(), Some("color"), "the pick chooses the option");

    host.borrow_mut().answer_color(id, "color", craft_theme::Srgba::new(1.0, 0.0, 0.0, 1.0));
    fixture.idle(4);
    assert_eq!(on_fields(&host, |fields| fields.color("color")), Some([1.0, 0.0, 0.0]), "the answer is written under the option's key");

    pick_contents(&mut fixture, "Color…");
    let (_, again) = host.borrow_mut().take_color_request().expect("picking the chosen colour option asks again");
    assert_eq!(again.color.map(|color| color.to_rgb_array()), Some([1.0, 0.0, 0.0]), "it opens at the answered colour");

    pick_contents(&mut fixture, "Plain");
    assert!(host.borrow_mut().take_color_request().is_none(), "another option asks for no picker");
}

// Automation chooses the colour option without a picker and sets its colour as `[r, g, b]`, and a remembering dialog
// keeps the colour with the choice.
#[trial]
fn automation_sets_a_colour_options_colour_and_the_dialog_remembers_it() {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let shown = Rc::clone(&host);
    let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
    let id = host.borrow_mut().open(HostedParamDialog::new(fixture.ctx(), "fill", DialogFields::new(), filling));
    fixture.idle(6);
    let ctx = fixture.ctx().clone();
    host.borrow_mut().set_json_field(&ctx, id, "contents", json!("color")).expect("automation chooses the option");
    fixture.idle(4);
    assert!(host.borrow_mut().take_color_request().is_none(), "choosing it through automation asks for no picker");
    host.borrow_mut().set_json_field(&ctx, id, "color", json!([0.0, 0.0, 1.0])).expect("automation sets the colour");
    assert!(host.borrow_mut().set_json_field(&ctx, id, "color", json!("blue")).is_err(), "a value that is no colour is refused");
    assert_eq!(on_fields(&host, |fields| fields.color("color")), Some([0.0, 0.0, 1.0]));

    let mut fields = DialogFields::new();
    fields.set("contents", "color");
    fields.set("color", FieldValue::Color([0.0, 0.0, 1.0]));
    assert_eq!(ParamDialog::remembered(&filling_params(), &fields).color("color"), Some([0.0, 0.0, 1.0]), "the colour is kept with the choice");
}

// The picker opens at the colour the row's reset rules leave: a choice that resets the colour key asks at black once it
// moves onto the colour option, and a repeat pick (no change, no reset) asks at the colour held.
#[trial]
fn a_colour_options_picker_opens_at_the_colour_the_resets_leave() {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let shown = Rc::clone(&host);
    let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
    fixture.room(Vec2::new(1200.0, 900.0));
    let mut opening = DialogFields::new();
    opening.set("color", FieldValue::Color([0.2, 0.8, 0.4]));
    let id = host.borrow_mut().open(HostedParamDialog::new(fixture.ctx(), "fill", opening, |fields| {
        let params = filling_params().into_iter().map(|param| param.resets(["color"])).collect::<Vec<_>>();
        ParamDialog::new("fill", "Fill", params).values(Bind::bound(fields))
    }));
    fixture.idle(6);
    pick_contents(&mut fixture, "Color…");
    let (_, request) = host.borrow_mut().take_color_request().expect("picking the colour option asks for the picker");
    assert_eq!(request.color.map(|color| color.to_rgb_array()), Some([0.0, 0.0, 0.0]), "the reset colour is gone, so the picker opens at black");

    host.borrow_mut().answer_color(id, "color", craft_theme::Srgba::new(1.0, 0.0, 0.0, 1.0));
    fixture.idle(4);
    pick_contents(&mut fixture, "Color…");
    let (_, again) = host.borrow_mut().take_color_request().expect("a repeat pick asks again");
    assert_eq!(again.color.map(|color| color.to_rgb_array()), Some([1.0, 0.0, 0.0]), "a repeat pick resets nothing");
}

/// Both text-row branches forward the insertion budget; a path answer is never cut into another filename.
#[trial]
fn text_row_utf16_budget_limits_ui_and_automation() {
    for browse in [false, true] {
        let host = Rc::new(RefCell::new(DialogHost::new()));
        let shown = host.clone();
        let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
        let id = host.borrow_mut().open(HostedParamDialog::new(fixture.ctx(), "utf16", DialogFields::new(), move |fields| {
            let mut row = Param::new("name", "Name", ParamKind::text("")).max_utf16_units(6);
            if browse {
                row = row.browse(craft_ui::runtime::requests::PathKind::SaveFile);
            }
            ParamDialog::new("utf16", "UTF-16 name", vec![row]).values(Bind::bound(fields))
        }));
        fixture.settle();
        let field = fixture.by_label("Name").expect("name field");
        fixture.click(&field).type_text("😀😀😀Z").settle();
        let fields = host.borrow().get_by_id::<HostedParamDialog>(id).expect("open").fields().clone();
        assert_eq!(fields.text("name"), Some("😀😀😀"), "Browse: {browse}");
        let ctx = fixture.ctx().clone();
        assert!(host.borrow_mut().set_json_field(&ctx, id, "name", json!("😀😀😀Z")).is_err());
        host.borrow_mut().set_json_field(&ctx, id, "name", json!("abcdef")).expect("six UTF-16 units");
        if browse {
            let picked = "folder/complete-file-name.pdf";
            host.borrow_mut().get_mut_by_id::<HostedParamDialog>(id).expect("open").answer_path("name", picked.into());
            fixture.settle();
            let fields = host.borrow().get_by_id::<HostedParamDialog>(id).expect("open").fields().clone();
            assert_eq!(fields.text("name"), Some(picked), "a host path must never be silently renamed by truncation");
        }
    }
}

/// A full Browse answer remains a path when the remembering form is reopened.
#[trial]
fn remembered_browse_text_preserves_full_paths_without_relaxing_automation() {
    let row = Param::new("path", "Path", ParamKind::text("default"))
        .browse(craft_ui::runtime::requests::PathKind::SaveFile)
        .remember_text()
        .max_chars(4)
        .max_utf16_units(4);
    let picked = "folder/😀-complete.pdf";
    let mut values = DialogFields::new();
    values.set("path", picked);
    assert!(!row.accepts("path", &FieldValue::Text(picked.into())), "automation still rejects over-budget input");
    let mut reopened = ParamDialog::remembered(std::slice::from_ref(&row), &values);
    open_fields(std::slice::from_ref(&row), &mut reopened);
    assert_eq!(reopened.text("path"), Some(picked));
    values.set("path", true);
    let mut reopened = ParamDialog::remembered(std::slice::from_ref(&row), &values);
    open_fields(std::slice::from_ref(&row), &mut reopened);
    assert_eq!(reopened.text("path"), Some("default"), "wrong types still use the default");
    values.set("path", picked);
    assert!(ParamDialog::remembered(&[row.not_remembered()], &values).get("path").is_none());
    let plain = Param::new("path", "Path", ParamKind::text("default")).remember_text().max_utf16_units(4);
    assert!(ParamDialog::remembered(&[plain], &values).get("path").is_none(), "ordinary limited text keeps its validation");
}

/// Scalar-only Browse rows keep their pre-existing character validation when remembering text.
#[trial]
fn scalar_only_remembered_browse_rows_keep_their_character_limit() {
    let row =
        Param::new("path", "Path", ParamKind::text("base")).browse(craft_ui::runtime::requests::PathKind::SaveFile).remember_text().max_chars(4);
    for (text, accepted) in [("abcd", true), ("abcde", false), ("😀😀😀😀", true), ("😀😀😀😀😀", false)] {
        let mut values = DialogFields::new();
        values.set("path", text);
        assert_eq!(row.accepts("path", &FieldValue::Text(text.into())), accepted);
        let mut reopened = ParamDialog::remembered(std::slice::from_ref(&row), &values);
        assert_eq!(reopened.text("path"), accepted.then_some(text), "remembered input: {text}");
        open_fields(std::slice::from_ref(&row), &mut reopened);
        assert_eq!(reopened.text("path"), Some(if accepted { text } else { "base" }));
    }
}

/// The display-only limit must not rewrite legacy values, even if focus visits the field without an edit.
#[trial]
fn number_row_display_clamp_and_numeric_filter_are_opt_in() {
    for opt_in in [false, true] {
        let mut fields = DialogFields::new();
        fields.set("pixels", 1000.0);
        let values = Rc::new(RefCell::new(fields));
        let mut row = Param::new("pixels", "Pixels", ParamKind::number(Some(1.0), Some(500.0), 1.0, 1.0, 0));
        if opt_in {
            row = row.clamp_display().numeric_only();
        }
        let mut fixture = rows(vec![row], &values);
        let field = fixture.by_label("Pixels").expect("number field");
        assert_eq!(fixture.tree().value_of(field.node), Some(if opt_in { "500" } else { "1000" }));
        assert_eq!(values.borrow().number("pixels"), Some(1000.0));
        fixture.click(&field).key(Key::Tab, Modifiers::NONE).settle();
        assert_eq!(values.borrow().number("pixels"), Some(1000.0), "focus alone does not commit the clamped display");
        let field = fixture.by_label("Pixels").expect("number field");
        fixture.click(&field).key(Key::A, Modifiers::COMMAND).type_text("1e3").key(Key::Tab, Modifiers::NONE).settle();
        if opt_in {
            assert_eq!(values.borrow().number("pixels"), Some(13.0));
        } else {
            assert_ne!(values.borrow().number("pixels"), Some(13.0), "ordinary number fields retain expression typing");
        }
    }
}

/// A letter-refusing number row keeps typed arithmetic and drops letters; a plain row keeps every character.
#[trial]
fn number_row_refuse_letters_keeps_arithmetic_operators() {
    for opt_in in [false, true] {
        for (typed, draft, expected) in [("100/2", "100/2", 50.0), ("10+5", "10+5", 15.0), ("3*4", "3*4", 12.0), ("1q0a0/2", "100/2", 50.0)] {
            let values = Rc::new(RefCell::new(DialogFields::new()));
            values.borrow_mut().set("opacity", 7.0);
            let mut row = Param::new("opacity", "Opacity", ParamKind::number(Some(0.0), Some(1000.0), 1.0, 1.0, 0));
            if opt_in {
                row = row.refuse_letters();
            }
            let mut fixture = rows(vec![row, Param::new("next", "Next", ParamKind::bool(false))], &values);
            let field = fixture.by_label("Opacity").expect("number field");
            fixture.click(&field).key(Key::A, Modifiers::COMMAND).type_text(typed).settle();
            let shown = fixture.tree().value_of(field.node).map(str::to_owned);
            fixture.key(Key::Tab, Modifiers::NONE).settle();
            if opt_in {
                assert_eq!(shown.as_deref(), Some(draft), "letters are refused, operators kept: {typed:?}");
                assert_eq!(values.borrow().number("opacity"), Some(expected), "{typed:?}");
            } else {
                assert_eq!(shown.as_deref(), Some(typed), "a plain row keeps every character: {typed:?}");
            }
        }
    }
}

#[trial]
fn fixed_alert_decimals_do_not_change_field_values_or_ordinary_alerts() {
    for opt_in in [false, true] {
        let values = Rc::new(RefCell::new(DialogFields::new()));
        let alert = Rc::new(RefCell::new(None));
        let shown = Rc::clone(&values);
        let noted = Rc::clone(&alert);
        let mut row = Param::new("length", "Length", ParamKind::number(Some(0.0001), Some(10000.0), 1.0, 1.0, 4));
        if opt_in {
            row = row.alert_decimals(4);
        }
        let mut fixture = Fixture::new(move |ui| {
            let params = [row.clone(), Param::new("next", "Next", ParamKind::bool(false))];
            let out = ParamRows::new("Form", &params, Bind::bound(&mut *shown.borrow_mut())).show(ui);
            if let Some(out) = out.out_of_range {
                *noted.borrow_mut() = Some(out);
            }
        });
        fixture.settle();
        let field = fixture.by_label("Length").expect("number field");
        fixture.click(&field).key(Key::A, Modifiers::COMMAND).type_text("10001").key(Key::Tab, Modifiers::NONE).settle();
        assert_eq!(values.borrow().number("length"), Some(10000.0));
        let noted = alert.borrow();
        let alert = noted.as_ref().expect("range alert");
        assert_eq!(alert.decimals, if opt_in { 4..=4 } else { 0..=4 });
    }
}

/// The opt-in drops the unit from the alert's bounds only: the field still shows it.
#[trial]
fn an_alert_without_unit_names_bare_bounds_and_keeps_the_unit_beside_the_field() {
    let labelled: fn(Param) -> Param = |row| row.unit_label("%");
    let kind: fn(Param) -> Param = |row| row.unit(UnitKind::Percent);
    for unit in [labelled, kind] {
        let mut shown_texts = Vec::new();
        for opt_in in [false, true] {
            let values = Rc::new(RefCell::new(DialogFields::new()));
            let alert = Rc::new(RefCell::new(None));
            let (shown, noted) = (Rc::clone(&values), Rc::clone(&alert));
            let mut row = unit(Param::new("opacity", "Opacity", ParamKind::number(Some(1.0), Some(100.0), 50.0, 1.0, 0)));
            if opt_in {
                row = row.alert_without_unit();
            }
            let mut fixture = Fixture::new(move |ui| {
                let params = [row.clone(), Param::new("next", "Next", ParamKind::bool(false))];
                let out = ParamRows::new("Form", &params, Bind::bound(&mut *shown.borrow_mut())).show(ui);
                if let Some(out) = out.out_of_range {
                    *noted.borrow_mut() = Some(out);
                }
            });
            fixture.settle();
            let field = fixture.by_label("Opacity").expect("number field");
            shown_texts.push(fixture.tree().value_of(field.node).map(str::to_owned));
            fixture.click(&field).key(Key::A, Modifiers::COMMAND).type_text("150").key(Key::Tab, Modifiers::NONE).settle();
            assert_eq!(values.borrow().number("opacity"), Some(100.0));
            let noted = alert.borrow();
            let alert = noted.as_ref().expect("range alert");
            let hosted = HostedAlert::new(Alert::range("Form", alert, &Env::of_root(fixture.ctx())));
            let fields = hosted.json_fields().expect("the alert's message");
            let message = fields["message"].as_str().expect("a text");
            if opt_in {
                assert_eq!(message, "An integer between 1 and 100 is required. Closest value inserted.");
            } else {
                // A unit label is written after a space, a unit kind without one.
                let packed: String = message.split_whitespace().collect();
                assert!(packed.contains("between1%and100%"), "an ordinary alert keeps the unit on both ends: {message}");
            }
        }
        assert!(shown_texts[0].as_deref().is_some_and(|text| text.contains('%')), "the field shows its unit: {shown_texts:?}");
        assert_eq!(shown_texts[0], shown_texts[1], "the field shows the same text either way");
    }
}

/// Display-only clamping must keep the real model value in every lifted gesture and the dialog's undo history.
#[trial]
fn a_clamped_number_captures_restores_and_undoes_the_stored_value() {
    use craft_behavior::Mixed;
    use craft_behavior::edit_history::{EditHistory, Step};
    for twice in [false, true] {
        let values = Rc::new(RefCell::new(DialogFields::new()));
        values.borrow_mut().set("pixels", 1000.0);
        let row = Param::new("pixels", "Pixels", ParamKind::number(Some(1.0), Some(500.0), 1.0, 1.0, 0)).clamp_display();
        let (mut fixture, log) = logged_rows(vec![row, Param::new("next", "Next", ParamKind::bool(false))], &values, twice);
        let field = fixture.by_label("Pixels").unwrap();
        assert_eq!(fixture.tree().value_of(field.node), Some("500"));
        fixture.click(&field).settle();
        assert_eq!(values.borrow().number("pixels"), Some(1000.0));
        assert!(log.borrow().is_empty(), "display/focus is not an edit");
        fixture.key(Key::A, Modifiers::COMMAND).type_text("13").settle();
        assert_eq!(values.borrow().number("pixels"), Some(13.0));
        let began = log.borrow().iter().find_map(|event| match event {
            EditEvent::Begin { before: Mixed::Same(before), .. } => before.number("pixels"),
            _ => None,
        });
        assert_eq!(began, Some(1000.0), "the captured start is the stored value, not the shown bound");
        fixture.key(Key::Escape, Modifiers::NONE).settle();
        assert_eq!(values.borrow().number("pixels"), Some(1000.0));
        let cancelled = log.borrow().iter().find(|event| event.phase() == Some(GesturePhase::Cancel)).cloned().unwrap();
        assert_eq!(cancelled.landed().and_then(|fields| fields.number("pixels")), Some(1000.0));
        let mut history = EditHistory::new(&*values.borrow());
        for event in log.borrow().iter() {
            history.record(event);
        }
        assert!(!history.can_undo(), "a cancelled edit adds no undo step");
        log.borrow_mut().clear();
        let field = fixture.by_label("Pixels").unwrap();
        fixture.click(&field).key(Key::A, Modifiers::COMMAND).type_text("17").settle();
        fixture.key(Key::Tab, Modifiers::NONE).settle();
        let committed = log.borrow().iter().find_map(|event| match event {
            EditEvent::Commit { before: Mixed::Same(before), after, .. } => Some((before.number("pixels"), after.number("pixels"))),
            _ => None,
        });
        assert_eq!(committed, Some((Some(1000.0), Some(17.0))));
        for event in log.borrow().iter() {
            history.record(event);
        }
        let mut current = values.borrow().clone();
        assert!(history.step(&mut current, Step::Undo));
        assert_eq!(current.number("pixels"), Some(1000.0));
        assert!(history.step(&mut current, Step::Redo));
        assert_eq!(current.number("pixels"), Some(17.0));
    }
}

/// PhotoCraft #13716: text persistence is opt-in and uses the same typed filter as other values.
#[trial]
fn remembered_text_is_opt_in_and_explicit_exclusion_wins() {
    let params = vec![
        Param::new("path", "Path", ParamKind::text("default")).remember_text(),
        Param::new("ordinary", "Ordinary", ParamKind::text("default")),
        Param::new("excluded", "Excluded", ParamKind::text("default")).remember_text().not_remembered(),
    ];
    let mut values = DialogFields::new();
    for key in ["path", "ordinary", "excluded"] {
        values.set(key, "saved");
    }
    let kept = ParamDialog::remembered(&params, &values);
    assert_eq!(kept.text("path"), Some("saved"));
    assert!(kept.get("ordinary").is_none() && kept.get("excluded").is_none());
}

#[trial]
fn remembered_text_ignores_wrong_types_and_preserves_empty_and_unicode_text() {
    let params = vec![Param::new("path", "Path", ParamKind::text("default")).remember_text()];
    for value in [FieldValue::Bool(true), FieldValue::Number(2.0)] {
        let mut values = DialogFields::new();
        values.set("path", value);
        assert!(ParamDialog::remembered(&params, &values).get("path").is_none());
    }
    for text in ["", "folder/subfolder", "folder/δ.pcdroplet"] {
        let mut values = DialogFields::new();
        values.set("path", text);
        assert_eq!(ParamDialog::remembered(&params, &values).text("path"), Some(text));
    }
}

#[trial]
fn wrong_typed_remembered_text_and_choices_open_at_defaults() {
    let params = vec![
        Param::new("path", "Path", ParamKind::text("default-path")).remember_text(),
        Param::new("format", "Format", ParamKind::choice(vec![("same".into(), "Same".into())], Some("same".into()))),
        Param::new("flag", "Flag", ParamKind::bool(false)),
    ];
    let mut corrupt = DialogFields::new();
    corrupt.set("path", true);
    corrupt.set("format", "missing");
    corrupt.set("flag", "true");
    let mut opened = ParamDialog::remembered(&params, &corrupt);
    open_fields(&params, &mut opened);
    assert_eq!(opened.text("path"), Some("default-path"));
    assert_eq!(opened.text("format"), Some("same"));
    assert_eq!(opened.bool("flag"), Some(false));
}

fn choice_enter_policy_dialog(submit: bool) -> (Fixture, Rc<RefCell<DialogHost>>, craft_ui::dialog::DialogId) {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let shown = host.clone();
    let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
    let id = host.borrow_mut().open(HostedParamDialog::new(fixture.ctx(), "choice-enter-policy", DialogFields::new(), move |fields| {
        let choices = [("zero", "Unavailable"), ("one", "One"), ("two", "Two"), ("three", "Three")]
            .into_iter()
            .map(|(key, label)| (key.to_owned(), label.into()))
            .collect();
        let rows = vec![
            Param::new("preset", "Preset", ParamKind::choice(choices, Some("one".into()))).disabled_options(["zero"]).choice_submits_on_enter(submit),
        ];
        ParamDialog::new("choice-enter-policy", "Choose a preset", rows)
            .values(Bind::bound(fields))
            .shaped(|dialog| dialog.initial_focus(craft_ui::runtime::focus::Initial::First))
    }));
    fixture.settle();
    let field = fixture.by_role(Role::COMBO_BOX).first().expect("the Preset field").node;
    assert_eq!(fixture.tree().focused_key(), field, "the choice owns real focus");
    (fixture, host, id)
}

#[trial]
fn choice_enter_policy_default_keeps_enter_on_the_list() {
    let (mut fixture, host, id) = choice_enter_policy_dialog(false);
    fixture.key(Key::Enter, Modifiers::NONE).settle();
    assert!(!fixture.by_role(Role::LIST_BOX).is_empty(), "a default choice still opens its list on Enter");
    assert!(host.borrow().is_open::<HostedParamDialog>());
    assert!(host.borrow_mut().take_by_id::<HostedParamDialog>(id).is_none(), "the dialog has not submitted");
}

#[trial]
fn choice_enter_policy_closed_enter_submits_once_after_a_popup_pick() {
    let (mut fixture, host, id) = choice_enter_policy_dialog(true);
    fixture.key(Key::ArrowDown, Modifiers::NONE).settle();
    assert_eq!(host.borrow().get_by_id::<HostedParamDialog>(id).expect("open").fields().text("preset"), Some("two"));
    fixture.key(Key::End, Modifiers::NONE).settle();
    assert_eq!(host.borrow().get_by_id::<HostedParamDialog>(id).expect("open").fields().text("preset"), Some("three"));
    fixture.key(Key::Space, Modifiers::NONE).settle();
    assert!(!fixture.by_role(Role::LIST_BOX).is_empty());
    fixture.key(Key::ArrowUp, Modifiers::NONE).settle();
    fixture.key(Key::Enter, Modifiers::NONE).settle();
    assert!(fixture.by_role(Role::LIST_BOX).is_empty(), "popup Enter picks its row");
    assert!(host.borrow().is_open::<HostedParamDialog>(), "popup Enter does not submit the dialog");
    assert_eq!(host.borrow().get_by_id::<HostedParamDialog>(id).expect("open").fields().text("preset"), Some("two"));
    fixture.key(Key::Enter, Modifiers::NONE).settle();
    assert!(!host.borrow().is_open::<HostedParamDialog>(), "closed-field Enter submits its enclosing dialog");
    let accepted = host.borrow_mut().take_by_id::<HostedParamDialog>(id).and_then(craft_ui::dialog::DialogResult::ok).expect("accepted once");
    assert_eq!(accepted.fields.text("preset"), Some("two"));
    assert!(host.borrow_mut().take_by_id::<HostedParamDialog>(id).is_none(), "the same Enter has only one completion");
}

#[trial]
fn choice_enter_policy_preserves_popup_escape_and_defers_closed_enter() {
    let mut cancelled = Vec::new();
    for submit in [false, true] {
        let (mut fixture, host, id) = choice_enter_policy_dialog(submit);
        let held = || host.borrow().get_by_id::<HostedParamDialog>(id).expect("open").fields().clone();
        let start = held();
        fixture.key(Key::ArrowDown, Modifiers::ALT).settle();
        assert!(!fixture.by_role(Role::LIST_BOX).is_empty());
        fixture.key(Key::ArrowDown, Modifiers::NONE).settle();
        assert_eq!(held().text("preset"), Some("two"), "the arrow key applies the next choice");
        fixture.key(Key::Escape, Modifiers::NONE).settle();
        assert_eq!(held(), start, "Escape puts back the values from before the list opened");
        assert!(fixture.by_role(Role::LIST_BOX).is_empty());
        assert!(host.borrow().is_open::<HostedParamDialog>(), "popup Escape does not submit the form");
        let fields = host.borrow().get_by_id::<HostedParamDialog>(id).expect("open").fields().clone();
        cancelled.push(fields.clone());
        if submit {
            fixture.key(Key::Enter, Modifiers::NONE).settle();
            let accepted = host
                .borrow_mut()
                .take_by_id::<HostedParamDialog>(id)
                .and_then(craft_ui::dialog::DialogResult::ok)
                .expect("closed Enter accepts after the popup has cancelled");
            assert_eq!(accepted.fields, fields, "the submit changes no fields");
            assert!(host.borrow_mut().take_by_id::<HostedParamDialog>(id).is_none(), "there is one completion");
        }
    }
    // Escape in the open list does the same with either Enter policy.
    assert_eq!(cancelled[0], cancelled[1]);
}

/// A change rule that sets `linked` from the value of `row`.
fn link_from_row(fields: &mut DialogFields) {
    let linked = format!("for {}", fields.text("row").unwrap_or_default());
    fields.set("linked", FieldValue::Text(linked));
}

/// Every kind of row reports a canceled edit as one gesture that ends as a cancel, which gives the values from before.
#[trial]
fn each_kind_of_row_reports_its_cancel() {
    let text = |text: &str| FieldValue::Text(text.to_owned());
    let kinds = [
        ("a text", ParamKind::text("a"), text("b"), Role::TEXT_INPUT),
        ("a path", ParamKind::text("a"), text("b"), Role::TEXT_INPUT),
        ("a channel", ParamKind::channel(["Red", "Green", "Blue"].map(str::to_owned).to_vec(), 0), FieldValue::Int(1), Role::COMBO_BOX),
        ("the opacity of a color", ParamKind::color_with_alpha(None), FieldValue::Rgba([1.0, 0.0, 0.0, 0.5]), Role::SPIN_BUTTON),
        ("a cell of a grid", ParamKind::grid(9, 0), FieldValue::Grid(vec![72; 9]), Role::SPIN_BUTTON),
        ("a coordinate of a point", ParamKind::point([50.0, 50.0]), FieldValue::Point([72.0, 72.0]), Role::SPIN_BUTTON),
        ("an optional number", ParamKind::optional_number(0.0, 100.0, None, 50.0, 0), FieldValue::Number(72.0), Role::SPIN_BUTTON),
    ];
    for (kind, control, held, role) in kinds {
        let start = DialogFields::from_pairs([("row", held)]);
        let values = Rc::new(RefCell::new(start.clone()));
        let row = Param::new("row", "Row", control);
        let row = if kind == "a path" { row.browse(PathKind::Folder) } else { row };
        let (mut fixture, log) = logged_rows(vec![row], &values, false);
        assert_eq!(*values.borrow(), start, "{kind}: showing the row changes nothing");
        let field = fixture.by_role(role).into_iter().next().unwrap_or_else(|| panic!("{kind}: the row's field"));
        fixture.click(&field).settle();
        if role == Role::COMBO_BOX {
            fixture.key(Key::ArrowDown, Modifiers::NONE).settle();
        } else {
            fixture.key(Key::A, Modifiers::COMMAND).type_text("7").settle();
        }
        assert_ne!(*values.borrow(), start, "{kind}: the edit applies");
        fixture.key(Key::Escape, Modifiers::NONE).settle();
        assert_eq!(*values.borrow(), start, "{kind}: Escape puts the value back");
        let events = log.borrow();
        let mut phases: Vec<_> = events.iter().filter_map(EditEvent::phase).collect();
        phases.dedup();
        assert_eq!(phases, [GesturePhase::Begin, GesturePhase::Update, GesturePhase::Cancel], "{kind}: one gesture that ends as a cancel");
        assert_eq!(events.last().and_then(EditEvent::landed), Some(&start), "{kind}: the cancel gives the values from before");
    }
}

/// Escape in one field of a point takes back its coordinate alone: the other one, which the app set during the typing,
/// stays.
#[trial]
fn escape_in_a_coordinate_keeps_the_other_one_that_the_app_set() {
    let values = Rc::new(RefCell::new(DialogFields::from_pairs([("row", FieldValue::Point([72.0, 72.0]))])));
    let mut fixture = rows(vec![Param::new("row", "Row", ParamKind::point([50.0, 50.0]))], &values);
    let held = || values.borrow().get("row").cloned();
    let fields = fixture.by_role(Role::SPIN_BUTTON).into_iter();
    let field = fields.clone().find(|part| fixture.tree().name_of(part.node) == Some("Row X")).expect("the field of X");
    fixture.click(&field).settle();
    fixture.key(Key::A, Modifiers::COMMAND).type_text("7").settle();
    assert_eq!(held(), Some(FieldValue::Point([7.0, 72.0])), "the typed coordinate applies");
    values.borrow_mut().set("row", FieldValue::Point([7.0, 30.0]));
    fixture.settle();
    fixture.key(Key::Escape, Modifiers::NONE).settle();
    assert_eq!(held(), Some(FieldValue::Point([72.0, 30.0])));
}

/// An optional number whose check box is turned off in the frame in which Escape ends the typing in its field stays off, and
/// the edit ends as a cancel.
#[trial]
fn an_optional_number_switched_off_as_its_edit_is_canceled_stays_off() {
    let values = Rc::new(RefCell::new(DialogFields::from_pairs([("row", FieldValue::Number(72.0))])));
    let control = ParamKind::optional_number(0.0, 100.0, None, 50.0, 0);
    let (mut fixture, log) = logged_rows(vec![Param::new("row", "Row", control)], &values, false);
    let field = fixture.by_role(Role::SPIN_BUTTON).into_iter().next().expect("the row's field");
    let check = fixture.by_role(Role::CHECK_BOX).into_iter().next().expect("the row's check box");
    fixture.click(&field).settle();
    fixture.key(Key::A, Modifiers::COMMAND).type_text("7").settle();
    assert_eq!(values.borrow().number("row"), Some(7.0), "the typed number applies");
    fixture.frame(vec![access_request_on(AccessActionKind::Click, &check), key_press(Key::Escape, Modifiers::NONE)]).settle();
    assert_eq!(values.borrow().get("row"), None, "the row has no number");
    let log = log.borrow();
    let count = |phase| log.iter().filter(|event| event.phase() == Some(phase)).count();
    assert_eq!((count(GesturePhase::Begin), count(GesturePhase::Cancel)), (1, 1), "the edit ends: {log:?}");
}

/// The change rule of a row with a unit menu reads the unit that is picked in the frame in which the number changes.
#[trial]
fn the_change_rule_of_a_row_with_units_sees_the_unit_picked_with_the_number() {
    fn note_unit(fields: &mut DialogFields) {
        let unit = fields.text("row.unit").unwrap_or("none").to_owned();
        fields.set("seen", FieldValue::Text(unit));
    }
    let units = vec![NumberUnit::new("px", UnitKind::Pixels, "Pixels", 1.0), NumberUnit::new("in", UnitKind::Inches, "Inches", 72.0)];
    let values = Rc::new(RefCell::new(DialogFields::new()));
    let mut fixture = rows(vec![Param::number_with_units("row", "Row", 50.0, 1.0, 0, units).on_change(note_unit)], &values);
    let field = fixture.by_role(Role::SPIN_BUTTON).into_iter().next().expect("the row's field");
    let menu = fixture.by_role(Role::COMBO_BOX)[0];
    fixture.click(&menu).key(Key::Escape, Modifiers::NONE).settle();
    assert_ne!(values.borrow().text("row.unit"), Some("in"), "the row starts in pixels");
    fixture.frame(vec![access_request_on(AccessActionKind::Increment, &field), key_press(Key::ArrowDown, Modifiers::NONE)]).settle();
    let held = values.borrow();
    assert_eq!(held.number("row"), Some(51.0), "the step counts in the unit from before the pick");
    assert_eq!((held.text("row.unit"), held.text("seen")), (Some("in"), Some("in")));
}

/// A change rule that takes the value of `linked` away, so its row goes back to the default.
fn clear_linked(fields: &mut DialogFields) {
    fields.remove("linked");
}

/// Escape puts back the value of another row that the change rule took away, although that row has written its default
/// since.
#[trial]
fn escape_in_a_row_puts_back_a_value_that_its_change_rule_took_away() {
    let start = DialogFields::from_pairs([("row", FieldValue::Number(3.0)), ("linked", FieldValue::Number(8.0))]);
    let values = Rc::new(RefCell::new(start.clone()));
    let params = vec![Param::number("row", "Row", 1.0, 1.0, 0).on_change(clear_linked), Param::number("linked", "Linked", 2.0, 1.0, 0)];
    let (mut fixture, _) = logged_rows(params, &values, false);
    let field = fixture.by_role(Role::SPIN_BUTTON).into_iter().next().expect("the row's field");
    fixture.click(&field).settle();
    fixture.key(Key::A, Modifiers::COMMAND).type_text("7").settle();
    let held = |key: &str| values.borrow().number(key);
    assert_eq!((held("row"), held("linked")), (Some(7.0), Some(2.0)), "the other row has its default");
    fixture.key(Key::Escape, Modifiers::NONE).settle();
    assert_eq!(*values.borrow(), start);
}

/// Escape leaves the value that the app gives a row after the change rule took the older one away.
#[trial]
fn escape_in_a_choice_row_keeps_a_newer_value_that_its_change_rule_would_take_away() {
    let choices = ["a", "b"].map(|key| (key.to_owned(), key.to_uppercase().into())).to_vec();
    let start = DialogFields::from_pairs([("row", FieldValue::Text("a".to_owned())), ("linked", FieldValue::Number(8.0))]);
    let values = Rc::new(RefCell::new(start));
    let params = vec![
        Param::new("row", "Row", ParamKind::choice(choices, Some("a".into()))).on_change(clear_linked),
        Param::number("linked", "Linked", 2.0, 1.0, 0),
    ];
    let (mut fixture, _) = logged_rows(params, &values, false);
    let list = fixture.by_role(Role::COMBO_BOX)[0];
    fixture.click(&list).settle();
    fixture.key(Key::ArrowDown, Modifiers::NONE).settle();
    assert_eq!(values.borrow().number("linked"), Some(2.0), "the rule took the value away");
    values.borrow_mut().set("linked", FieldValue::Number(5.0));
    fixture.idle(2);
    fixture.key(Key::Escape, Modifiers::NONE).settle();
    let held = values.borrow();
    assert_eq!((held.text("row"), held.number("linked")), (Some("a"), Some(5.0)));
}

/// Escape in a choice row, a blend row and a text row puts back the row's value, the default of a row without a value or
/// the mixed mark, and the value that the row's change rule set. The last event carries the same values.
#[trial]
fn escape_in_a_row_puts_back_its_value_and_what_its_change_rule_set() {
    let choices = || ParamKind::choice(["a", "b", "c"].map(|key| (key.to_owned(), key.to_uppercase().into())).to_vec(), Some("a".into()));
    let modes = || {
        let modes = vec![
            (BlendKeyEntry::new("a".to_owned(), BlendShortcut::Normal), "Normal".into()),
            (BlendKeyEntry::new("b".to_owned(), BlendShortcut::Multiply), "Multiply".into()),
        ];
        ParamKind::blend(modes, Some("a".into()))
    };
    for held in ["a value", "no value", "mixed"] {
        for (kind, typed) in [(choices(), None), (modes(), None), (ParamKind::text("a"), Some("typed"))] {
            let case = format!("{held} in {kind:?}");
            let mut start = DialogFields::new();
            start.set("linked", FieldValue::Text("the user's own".to_owned()));
            match held {
                "a value" => start.set("row", FieldValue::Text("a".to_owned())),
                "mixed" => start.set_mixed("row"),
                _ => {}
            }
            let values = Rc::new(RefCell::new(start.clone()));
            let (mut fixture, log) = logged_rows(vec![Param::new("row", "Row", kind).on_change(link_from_row)], &values, false);
            if held == "no value" {
                // The row writes its default when it shows.
                start.set("row", FieldValue::Text("a".to_owned()));
            }
            assert_eq!(*values.borrow(), start, "{case}: showing the row changes nothing else");
            match typed {
                Some(text) => {
                    let field = fixture.by_label("Row").expect("the text row");
                    fixture.click(&field).settle();
                    fixture.key(Key::A, Modifiers::COMMAND).type_text(text).settle();
                }
                None => {
                    let list = fixture.by_role(Role::COMBO_BOX)[0];
                    fixture.click(&list).settle();
                    fixture.key(Key::ArrowDown, Modifiers::NONE).settle();
                }
            }
            let linked = values.borrow().text("row").map(|row| format!("for {row}"));
            assert!(linked.is_some(), "{case}: the edit applies");
            assert_eq!(values.borrow().text("linked"), linked.as_deref(), "{case}: the rule runs");
            fixture.key(Key::Escape, Modifiers::NONE).settle();
            assert_eq!(*values.borrow(), start, "{case}: Escape puts everything back");
            let log = log.borrow();
            let last = log.last().expect("the edit reports events");
            assert_eq!(last.phase(), Some(GesturePhase::Cancel), "{case}");
            assert_eq!(last.landed(), Some(&start), "{case}: the cancel carries the values from before the edit");
        }
    }
}

/// Escape in a row leaves a value that the app changed after the row's change rule wrote it, also when the rule wrote it
/// again since.
#[trial]
fn escape_in_a_row_keeps_a_newer_value_of_a_linked_key() {
    for types_on in [false, true] {
        newer_linked_value_stays(types_on);
    }
}

/// The app changes the value that a row's change rule wrote and then sets it back to what the rule wrote. Escape keeps that
/// value, which is the one that the app set last.
#[trial]
fn escape_in_a_row_keeps_a_linked_value_that_the_app_set_back() {
    let start = DialogFields::from_pairs([("row", FieldValue::Text("a".to_owned())), ("linked", FieldValue::Text("old".to_owned()))]);
    let values = Rc::new(RefCell::new(start));
    let (mut fixture, _) = logged_rows(vec![Param::new("row", "Row", ParamKind::text("a")).on_change(link_from_row)], &values, false);
    let field = fixture.by_label("Row").expect("the text row");
    fixture.click(&field).settle();
    fixture.key(Key::A, Modifiers::COMMAND).type_text("typed").settle();
    for linked in ["from the app", "for typed"] {
        values.borrow_mut().set("linked", FieldValue::Text(linked.to_owned()));
        fixture.settle();
        assert_eq!(values.borrow().text("linked"), Some(linked), "the value of the app shows");
    }
    fixture.key(Key::Escape, Modifiers::NONE).settle();
    let held = (values.borrow().text("row").map(str::to_owned), values.borrow().text("linked").map(str::to_owned));
    assert_eq!(held, (Some("a".to_owned()), Some("for typed".to_owned())));
}

/// A change rule that sets `linked` as [`link_from_row`] does while `row` has five letters or fewer.
fn link_from_short_row(fields: &mut DialogFields) {
    if fields.text("row").is_some_and(|row| row.len() <= 5) {
        link_from_row(fields);
    }
}

/// The app changes the value that a row's change rule wrote, in a pass whose own edit does not run the rule on it, and
/// sets it back before the next pass. Escape keeps the value that the app set last.
#[trial]
fn escape_in_a_row_keeps_a_linked_value_that_the_app_set_back_after_a_pass_with_an_edit() {
    let start = DialogFields::from_pairs([("row", FieldValue::Text("a".to_owned())), ("linked", FieldValue::Text("old".to_owned()))]);
    let values = Rc::new(RefCell::new(start));
    let (mut fixture, _) = logged_rows(vec![Param::new("row", "Row", ParamKind::text("a")).on_change(link_from_short_row)], &values, false);
    let held = || (values.borrow().text("row").map(str::to_owned), values.borrow().text("linked").map(str::to_owned));
    let is = |row: &str, linked: &str| (Some(row.to_owned()), Some(linked.to_owned()));
    let field = fixture.by_label("Row").expect("the text row");
    fixture.click(&field).settle();
    fixture.key(Key::A, Modifiers::COMMAND).type_text("typed").settle();
    assert_eq!(held(), is("typed", "for typed"), "the rule runs");
    values.borrow_mut().set("linked", FieldValue::Text("from the app".to_owned()));
    fixture.frame(vec![Event::Text("!".to_owned())]);
    assert_eq!(held(), is("typed!", "from the app"), "the rule leaves the value of the app");
    values.borrow_mut().set("linked", FieldValue::Text("for typed".to_owned()));
    fixture.settle();
    fixture.key(Key::Escape, Modifiers::NONE).settle();
    assert_eq!(held(), is("a", "for typed"));
}

fn newer_linked_value_stays(types_on: bool) {
    let start = DialogFields::from_pairs([("row", FieldValue::Text("a".to_owned())), ("linked", FieldValue::Text("old".to_owned()))]);
    let values = Rc::new(RefCell::new(start));
    let (mut fixture, _) = logged_rows(vec![Param::new("row", "Row", ParamKind::text("a")).on_change(link_from_row)], &values, false);
    let field = fixture.by_label("Row").expect("the text row");
    fixture.click(&field).settle();
    fixture.key(Key::A, Modifiers::COMMAND).type_text("typed").settle();
    assert_eq!(values.borrow().text("linked"), Some("for typed"), "the rule runs");
    values.borrow_mut().set("linked", FieldValue::Text("from the app".to_owned()));
    if types_on {
        fixture.type_text("!").settle();
        assert_eq!(values.borrow().text("linked"), Some("for typed!"), "the rule runs again");
    }
    fixture.key(Key::Escape, Modifiers::NONE).settle();
    let held = (values.borrow().text("row").map(str::to_owned), values.borrow().text("linked").map(str::to_owned));
    assert_eq!(held, (Some("a".to_owned()), Some("from the app".to_owned())));
}

/// When the field and the dial of an angle row report in one pass, the last event carries the angle that the row holds.
#[trial]
fn the_last_event_of_an_angle_row_carries_the_angle_it_holds() {
    let values = Rc::new(RefCell::new(DialogFields::from_pairs([("turn", FieldValue::Number(10.0))])));
    let (mut fixture, log) = logged_rows(vec![Param::new("turn", "Turn", ParamKind::angle(0.0))], &values, false);
    let (dial, field) = (fixture.by_role(Role::SLIDER).remove(0), fixture.by_role(Role::SPIN_BUTTON).remove(0));
    let set = |to, target| access_request_on(AccessActionKind::SetValue(to), target);
    fixture.frame(vec![set(90.0, &dial), set(45.0, &field)]).settle();
    assert_eq!(values.borrow().number("turn"), Some(90.0), "the dial is the later control");
    let log = log.borrow();
    let last = log.last().and_then(|event| event.landed()).expect("the last event carries values");
    assert_eq!(last.number("turn"), Some(90.0));
}

/// A change rule that only clears the mixed mark of another key, or only sets it, applies, and Escape undoes it.
#[trial]
fn a_change_rule_that_only_changes_a_mixed_mark_applies_and_escape_undoes_it() {
    let clear: fn(&mut DialogFields) = |fields| {
        fields.remove("linked");
    };
    let mark: fn(&mut DialogFields) = |fields| fields.set_mixed("linked");
    for (rule, was_mixed) in [(clear, true), (mark, false)] {
        let mut start = DialogFields::from_pairs([("row", FieldValue::Text("a".to_owned()))]);
        if was_mixed {
            start.set_mixed("linked");
        }
        let values = Rc::new(RefCell::new(start));
        let (mut fixture, _) = logged_rows(vec![Param::new("row", "Row", ParamKind::text("a")).on_change(rule)], &values, false);
        let field = fixture.by_label("Row").expect("the text row");
        fixture.click(&field).settle();
        fixture.key(Key::A, Modifiers::COMMAND).type_text("typed").settle();
        assert_eq!(values.borrow().is_mixed("linked"), !was_mixed, "the rule applies to a key that was mixed: {was_mixed}");
        fixture.key(Key::Escape, Modifiers::NONE).settle();
        assert_eq!(values.borrow().is_mixed("linked"), was_mixed, "Escape puts the mark back");
    }
}

/// A blend row takes the same opt-in: Enter on the closed list answers the form, Enter in the open list picks.
#[trial]
fn choice_enter_policy_covers_the_blend_row() {
    for submit in [false, true] {
        let host = Rc::new(RefCell::new(DialogHost::new()));
        let shown = host.clone();
        let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
        let id = host.borrow_mut().open(HostedParamDialog::new(fixture.ctx(), "blend-enter-policy", DialogFields::new(), move |fields| {
            let modes = vec![
                (BlendKeyEntry::new("normal".to_owned(), BlendShortcut::Normal), "Normal".into()),
                (BlendKeyEntry::new("multiply".to_owned(), BlendShortcut::Multiply), "Multiply".into()),
            ];
            let rows = vec![Param::new("mode", "Mode", ParamKind::blend(modes, Some("normal".into()))).choice_submits_on_enter(submit)];
            ParamDialog::new("blend-enter-policy", "Blend", rows)
                .values(Bind::bound(fields))
                .shaped(|dialog| dialog.initial_focus(craft_ui::runtime::focus::Initial::First))
        }));
        fixture.settle();
        let field = fixture.by_role(Role::COMBO_BOX).first().expect("the Mode field").node;
        assert_eq!(fixture.tree().focused_key(), field, "the blend row has the focus");
        fixture.key(Key::Space, Modifiers::NONE).settle();
        fixture.key(Key::ArrowDown, Modifiers::NONE).settle();
        fixture.key(Key::Enter, Modifiers::NONE).settle();
        assert!(fixture.by_role(Role::LIST_BOX).is_empty(), "Enter in the open list picks and closes it");
        assert_eq!(host.borrow().get_by_id::<HostedParamDialog>(id).expect("the pick does not submit").fields().text("mode"), Some("multiply"));
        fixture.key(Key::Enter, Modifiers::NONE).settle();
        let accepted = host.borrow_mut().take_by_id::<HostedParamDialog>(id).and_then(craft_ui::dialog::DialogResult::ok);
        assert_eq!(accepted.as_ref().and_then(|result| result.fields.text("mode")), submit.then_some("multiply"));
        assert_eq!(fixture.by_role(Role::LIST_BOX).is_empty(), submit, "without the opt-in Enter opens the list");
    }
}

/// The actual hosted range row forwards the dialog-only keyboard choice without changing sibling rows.
#[trial]
fn a_hosted_popup_range_forwards_dialog_step_keys() {
    for opted_in in [false, true] {
        let opacity = Param::new("opacity", "Opacity", ParamKind::range(0.0, 100.0, 51.0, SliderScale::Linear)).step(1.0).decimals(0).popup_slider();
        let opacity = if opted_in { opacity.dialog_step_keys() } else { opacity };
        let host = Rc::new(RefCell::new(DialogHost::new()));
        let shown = host.clone();
        let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
        let ctx = fixture.ctx().clone();
        let id = host.borrow_mut().open(HostedParamDialog::new(&ctx, "dialog-step-keys", DialogFields::new(), move |fields| {
            ParamDialog::new("dialog-step-keys", "Layer", vec![opacity.clone()]).values(Bind::bound(fields))
        }));
        fixture.settle();
        let field = fixture.by_role(Role::SPIN_BUTTON).into_iter().next().expect("the actual hosted field");
        fixture.click(&field).key(Key::ArrowUp, Modifiers::SHIFT).settle();
        let number = || host.borrow().get_by_id::<HostedParamDialog>(id).expect("the form remains open").fields().number("opacity");
        assert_eq!(number(), Some(if opted_in { 61.0 } else { 60.0 }));
        fixture.key(Key::PageUp, Modifiers::NONE).settle();
        assert_eq!(number(), Some(if opted_in { 61.0 } else { 70.0 }));
    }
}

/// Raw Page presses must not finalize snap-typed text before the opted-in field ignores the move.
#[trial]
fn dialog_step_pages_leave_the_hosted_snap_typed_draft_pending() {
    for opted_in in [false, true] {
        let opacity = Param::new("opacity", "Opacity", ParamKind::range(0.0, 100.0, 51.0, SliderScale::Linear)).step(1.0).decimals(0).popup_slider();
        let opacity = if opted_in { opacity.dialog_step_keys() } else { opacity };
        let host = Rc::new(RefCell::new(DialogHost::new()));
        let shown = host.clone();
        let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
        let ctx = fixture.ctx().clone();
        let id = host.borrow_mut().open(HostedParamDialog::new(&ctx, "pending-dialog-steps", DialogFields::new(), move |fields| {
            ParamDialog::new("pending-dialog-steps", "Layer", vec![opacity.clone()])
                .values(Bind::bound(fields))
                .shaped(|dialog| dialog.close_on_enter(false))
        }));
        fixture.settle();
        let field = fixture.by_role(Role::SPIN_BUTTON).into_iter().next().expect("the hosted snap-typed field");
        fixture.click(&field).key(Key::A, Modifiers::COMMAND).type_text("63.4").settle();
        let number = || host.borrow().get_by_id::<HostedParamDialog>(id).expect("the form remains open").fields().number("opacity");
        assert_eq!(number(), Some(51.0), "the initial draft is pending");
        fixture.key(Key::PageUp, Modifiers::NONE).settle();
        assert_eq!(number(), Some(if opted_in { 51.0 } else { 60.0 }));
        if opted_in {
            assert!(fixture.texts().iter().any(|text| text.text == "63.4"), "Page Up keeps the actual pending draft");
        }
        fixture.key(Key::PageDown, Modifiers::NONE).settle();
        assert_eq!(number(), Some(if opted_in { 51.0 } else { 50.0 }));
        if opted_in {
            assert!(fixture.texts().iter().any(|text| text.text == "63.4"), "Page Down keeps the actual pending draft");
            fixture.key(Key::ArrowUp, Modifiers::NONE).settle();
            assert_eq!(number(), Some(64.0), "the intended arrow commits the rounded draft then steps");
            fixture.key(Key::A, Modifiers::COMMAND).type_text("63.4").key(Key::Enter, Modifiers::NONE).settle();
            assert_eq!(number(), Some(63.0), "Enter still commits the snap-typed draft");
        }
    }
}
#[trial]
fn whole_popup_length_fallback_keeps_integer_storage() {
    let lengths = craft_ui::runtime::env::LengthUnits::new(UnitKind::Inches, UnitKind::Pixels, 0.0);
    let depth = Param::new("depth", "Depth", ParamKind::range(0.0, 10.0, 2.0, SliderScale::Linear))
        .length(lengths)
        .popup_slider()
        .decimals(0)
        .step(1.0)
        .whole_only();
    let values = Rc::new(RefCell::new(DialogFields::new()));
    let mut fixture = rows(vec![depth], &values);
    fixture.settle();
    let field = fixture.by_label("Depth").expect("the length field");
    fixture.click(&field).settle();
    fixture.key(Key::A, Modifiers::COMMAND).type_text("3").key(Key::Enter, Modifiers::NONE).settle();
    assert_eq!(values.borrow().get("depth"), Some(&FieldValue::Int(3)));
}

// These fixtures use only our own synthetic rows and geometry.
fn exercise_independent_range_numbers(layout: craft_ui::form::SliderFieldLayout, popup: bool) {
    let basic = Param::new("offset", "Offset", ParamKind::range(-10.0, 10.0, 0.0, SliderScale::Linear)).step(0.25);
    let mut ordinary = DialogFields::new();
    assert!(set_param_field(std::slice::from_ref(&basic), &mut ordinary, "offset", json!(25.5)).is_err(), "default automation keeps track bounds");

    let param = basic.numeric_range(-100.0..=100.0);
    let param = if popup { param.popup_slider() } else { param };
    let params = vec![param];
    let values = Rc::new(RefCell::new(DialogFields::new()));
    values.borrow_mut().set("offset", FieldValue::Number(25.12345));
    let shown = values.clone();
    let shown_params = params.clone();
    let mut fixture = Fixture::new(move |ui| {
        let _ = ParamRows::new("Independent range", &shown_params, Bind::bound(&mut *shown.borrow_mut())).sliders(layout).show(ui);
    });
    fixture.settle();
    assert_eq!(values.borrow().number("offset"), Some(25.12345), "opening does not rewrite stored precision outside the track");
    let field = fixture.by_role(Role::SPIN_BUTTON).into_iter().next().expect("the numeric editor");
    fixture.click(&field).settle();
    fixture.key(Key::A, Modifiers::COMMAND).type_text("25.5").key(Key::Enter, Modifiers::NONE).settle();
    assert_eq!(values.borrow().number("offset"), Some(25.5), "the actual field accepts a value outside the physical track");
    let field = fixture.by_role(Role::SPIN_BUTTON).into_iter().next().expect("the numeric editor after typing");
    fixture.click(&field).settle();
    fixture.key(Key::ArrowUp, Modifiers::NONE).settle();
    assert_eq!(values.borrow().number("offset"), Some(25.75), "number-field arrows continue beyond the track");

    set_param_field(&params, &mut values.borrow_mut(), "offset", json!(-45.5)).expect("automation shares numeric bounds");
    assert_eq!(
        ParamDialog::remembered(&params, &values.borrow()).number("offset"),
        Some(-45.5),
        "remembering keeps an accepted value outside the track"
    );
    assert!(set_param_field(&params, &mut values.borrow_mut(), "offset", json!(101.0)).is_err(), "automation still rejects outside numeric bounds");
    assert_eq!(values.borrow().number("offset"), Some(-45.5), "a rejected write leaves the value intact");
    fixture.settle();
    if popup {
        let arrow = fixture.by_label("Slider").expect("popup arrow");
        fixture.click(&arrow).settle();
    }
    let slider = fixture.by_role(Role::SLIDER).into_iter().next().expect("physical slider");
    fixture.click_at(slider.center()).settle();
    let landed = values.borrow().number("offset").expect("track click lands");
    assert!((-10.0..=10.0).contains(&landed), "physical track keeps its own bounds: {landed}");
}

#[trial]
fn an_inline_range_accepts_numeric_values_outside_its_track() {
    exercise_independent_range_numbers(craft_ui::form::SliderFieldLayout::Inline, false);
}

#[trial]
fn a_stacked_range_accepts_numeric_values_outside_its_track() {
    exercise_independent_range_numbers(craft_ui::form::SliderFieldLayout::Stacked, false);
}

#[trial]
fn a_popup_range_accepts_numeric_values_outside_its_track() {
    exercise_independent_range_numbers(craft_ui::form::SliderFieldLayout::Inline, true);
}

// Arrow-only steps retain typed precision; their storage bounds must agree with the numeric editor too.
#[trial]
fn arrow_step_ranges_keep_extended_numeric_edits_in_both_slider_forms() {
    for popup in [false, true] {
        for extended in [false, true] {
            let param = Param::new("offset", "Offset", ParamKind::range(-10.0, 10.0, 0.0, SliderScale::Linear)).arrow_step(0.25).decimals(2);
            let param = if extended { param.numeric_range(-100.0..=100.0) } else { param };
            let param = if popup { param.popup_slider() } else { param };
            let values = Rc::new(RefCell::new(DialogFields::new()));
            let mut fixture = rows(vec![param], &values);
            let field = fixture.by_role(Role::SPIN_BUTTON).into_iter().next().expect("the numeric editor");
            fixture.click(&field).settle();
            fixture.key(Key::A, Modifiers::COMMAND).type_text("25.57").key(Key::Enter, Modifiers::NONE).settle();
            let landed = values.borrow().number("offset").expect("the edit commits");
            if extended {
                assert_eq!(landed, 25.57, "arrow-step storage preserves the accepted typed value, popup={popup}");
            } else {
                assert!((-10.0..=10.0).contains(&landed), "ordinary arrow-step storage keeps its old bounds");
            }
        }
    }
}

#[trial]
fn an_extended_range_keeps_fractional_physical_slider_endpoints() {
    for popup in [false, true] {
        let row = Param::new("offset", "Offset", ParamKind::range(0.25, 1.75, 1.0, SliderScale::Linear))
            .arrow_step(1.0)
            .decimals(0)
            .numeric_range(-10.0..=10.0);
        let row = if popup { row.popup_slider() } else { row };
        let values = Rc::new(RefCell::new(DialogFields::new()));
        let mut fixture = rows(vec![row], &values);
        if popup {
            let arrow = fixture.by_label("Slider").expect("the popup arrow");
            fixture.click(&arrow).settle();
        }
        let slider = fixture.by_role(Role::SLIDER).into_iter().next().expect("the slider");
        fixture.drag(&slider, Vec2::new(slider.rect.width() * 2.0, 0.0)).settle();
        assert_eq!(values.borrow().number("offset"), Some(1.75), "the actual slider reaches its exact fractional endpoint, popup={popup}");
    }
}

/// Rounding a slider stop to the row's decimals never leaves the track, though the number field takes a wider range: the
/// stop at 1.6 would round to 2. A typed 1.6 rounds to 2, which the field's own range holds.
#[trial]
fn an_extended_range_rounds_a_slider_stop_within_its_track() {
    for popup in [false, true] {
        let row = Param::new("offset", "Offset", ParamKind::range(0.6, 1.9, 1.0, SliderScale::Linear))
            .arrow_step(1.0)
            .decimals(0)
            .typed_decimals(2)
            .numeric_range(-10.0..=10.0);
        let row = if popup { row.popup_slider() } else { row };
        let values = Rc::new(RefCell::new(DialogFields::new()));
        let mut fixture = rows(vec![row], &values);
        let field = fixture.by_role(Role::SPIN_BUTTON).into_iter().next().expect("the numeric editor");
        fixture.click(&field).settle();
        fixture.key(Key::A, Modifiers::COMMAND).type_text("1.6").key(Key::Enter, Modifiers::NONE).settle();
        assert_eq!(values.borrow().number("offset"), Some(2.0), "a typed number rounds in the field's own range, popup={popup}");
        if popup {
            let arrow = fixture.by_label("Slider").expect("the popup arrow");
            fixture.click(&arrow).settle();
        }
        let slider = fixture.by_role(Role::SLIDER).into_iter().next().expect("the slider");
        fixture.click_at(slider.rect.left_center() + Vec2::new(slider.rect.width() * 0.75, 0.0)).settle();
        let landed = values.borrow().number("offset").expect("the track click lands");
        assert!((1.0..=1.9).contains(&landed), "a slider edit stays on its track, popup={popup}: {landed}");
    }
}

/// A drag on the arrow of a popup slider ends on the track too: 1.9 would round to 2, which the row's wider range holds.
#[trial]
fn a_drag_on_a_popup_sliders_arrow_ends_within_its_track() {
    let row = Param::new("offset", "Offset", ParamKind::range(0.6, 1.9, 1.0, SliderScale::Linear))
        .arrow_step(1.0)
        .decimals(0)
        .typed_decimals(2)
        .numeric_range(-10.0..=10.0)
        .popup_slider();
    let values = Rc::new(RefCell::new(DialogFields::new()));
    let mut fixture = rows(vec![row], &values);
    let arrow = fixture.by_label("Slider").expect("the popup arrow").center();
    let landed = |values: &Rc<RefCell<DialogFields>>| values.borrow().number("offset");
    fixture.drag_hold_at(arrow, Vec2::new(400.0, 0.0));
    assert_eq!(landed(&values), Some(1.9), "the drag stops at the track's end");
    fixture.release_at(arrow + Vec2::new(400.0, 0.0)).settle();
    assert_eq!(landed(&values), Some(1.9), "and its release stores that end");
}

/// A whole row stores an `Int` only where an `i64` holds the value: typing past that keeps the number, as automation does.
#[trial]
fn a_whole_extended_range_keeps_numbers_past_the_integer_storage() {
    for popup in [false, true] {
        for (limit, typed, stored) in [
            (1e21, "100000000000000000000", FieldValue::Number(1e20)),
            (1e21, "-100000000000000000000", FieldValue::Number(-1e20)),
            (9_223_372_036_854_775_808.0, "9223372036854775808", FieldValue::Number(9_223_372_036_854_775_808.0)),
            (9_223_372_036_854_775_808.0, "-9223372036854775808", FieldValue::Int(i64::MIN)),
            (1e21, "1000000", FieldValue::Int(1_000_000)),
        ] {
            let row = Param::new("count", "Count", ParamKind::range(0.0, 10.0, 0.0, SliderScale::Linear))
                .arrow_step(1.0)
                .decimals(0)
                .numeric_range(-limit..=limit);
            let row = if popup { row.popup_slider() } else { row };
            let values = Rc::new(RefCell::new(DialogFields::new()));
            let mut fixture = rows(vec![row], &values);
            let field = fixture.by_role(Role::SPIN_BUTTON).into_iter().next().expect("the numeric editor");
            fixture.click(&field).settle();
            fixture.key(Key::A, Modifiers::COMMAND).type_text(typed).key(Key::Enter, Modifiers::NONE).settle();
            assert_eq!(values.borrow().get("count"), Some(&stored), "typed {typed}, limit={limit}, popup={popup}");
        }
    }
}

/// Scaling a number by its decimals can pass the largest `f64`: the number is kept, not moved to the numeric bound.
#[trial]
fn an_extended_range_keeps_numbers_too_large_to_round() {
    for (default, places, stored) in
        [(1e307, 2, 1e307), (-1e307, 2, -1e307), (0.5, 400, 0.5), (2.345_6, 1 << 31, 2.345_6), (2.345_6, u32::MAX, 2.345_6), (2.345_6, 2, 2.35)]
    {
        let row =
            Param::new("offset", "Offset", ParamKind::range(0.0, 10.0, default, SliderScale::Linear)).decimals(places).numeric_range(-1e308..=1e308);
        let mut fields = DialogFields::new();
        open_fields(std::slice::from_ref(&row), &mut fields);
        assert_eq!(fields.number("offset"), Some(stored), "default {default:e} at {places} decimals");
    }
}

/// A decimal count too high to give a step leaves the row the step its track implies, so typing keeps hundredths.
#[trial]
fn a_range_with_a_huge_decimal_count_takes_typed_fractions() {
    for popup in [false, true] {
        for places in [400, 1 << 31, u32::MAX] {
            let row = Param::new("offset", "Offset", ParamKind::range(-1.0, 1.0, 0.0, SliderScale::Linear)).decimals(places);
            let row = if popup { row.popup_slider() } else { row };
            let values = Rc::new(RefCell::new(DialogFields::new()));
            let mut fixture = rows(vec![row], &values);
            let field = fixture.by_role(Role::SPIN_BUTTON).into_iter().next().expect("the numeric editor");
            fixture.click(&field).settle();
            fixture.key(Key::A, Modifiers::COMMAND).type_text("0.25").key(Key::Enter, Modifiers::NONE).settle();
            assert_eq!(values.borrow().number("offset"), Some(0.25), "{places} decimals, popup={popup}");
        }
    }
}

/// Wider numeric bounds leave a short track's own hundredth step: typing, arrow keys and the slider keep fractions.
#[trial]
fn an_extended_range_keeps_its_tracks_default_step() {
    for popup in [false, true] {
        let row = Param::new("offset", "Offset", ParamKind::range(-1.0, 1.0, 0.0, SliderScale::Linear)).numeric_range(-100.0..=100.0);
        let row = if popup { row.popup_slider() } else { row };
        let values = Rc::new(RefCell::new(DialogFields::new()));
        let mut fixture = rows(vec![row], &values);
        let field = fixture.by_role(Role::SPIN_BUTTON).into_iter().next().expect("the numeric editor");
        fixture.click(&field).settle();
        fixture.key(Key::A, Modifiers::COMMAND).type_text("0.25").key(Key::Enter, Modifiers::NONE).settle();
        assert_eq!(values.borrow().number("offset"), Some(0.25), "typing keeps hundredths, popup={popup}");
        let field = fixture.by_role(Role::SPIN_BUTTON).into_iter().next().expect("the numeric editor after typing");
        fixture.click(&field).settle();
        fixture.key(Key::ArrowUp, Modifiers::NONE).settle();
        assert_eq!(values.borrow().number("offset"), Some(0.26), "an arrow key moves by a hundredth, popup={popup}");
        if popup {
            let arrow = fixture.by_label("Slider").expect("the popup arrow");
            fixture.click(&arrow).settle();
        }
        let slider = fixture.by_role(Role::SLIDER).into_iter().next().expect("the slider");
        fixture.click_at(slider.rect.left_center() + Vec2::new(slider.rect.width() * 0.75, 0.0)).settle();
        let landed = values.borrow().number("offset").expect("the track click lands");
        assert!(landed > 0.3 && landed < 0.7, "the slider lands between whole numbers, popup={popup}: {landed}");
    }
}

/// A track that runs high to low is as long as one that runs low to high, so a long one steps by whole numbers.
#[trial]
fn an_extended_range_over_a_long_descending_track_steps_by_one() {
    for popup in [false, true] {
        let row = Param::new("offset", "Offset", ParamKind::range(50.0, -50.0, 0.0, SliderScale::Linear)).numeric_range(-100.0..=100.0);
        let row = if popup { row.popup_slider() } else { row };
        let values = Rc::new(RefCell::new(DialogFields::new()));
        let mut fixture = rows(vec![row], &values);
        let field = fixture.by_role(Role::SPIN_BUTTON).into_iter().next().expect("the numeric editor");
        fixture.click(&field).settle();
        fixture.key(Key::A, Modifiers::COMMAND).type_text("60").key(Key::Enter, Modifiers::NONE).settle();
        let field = fixture.by_role(Role::SPIN_BUTTON).into_iter().next().expect("the numeric editor after typing");
        fixture.click(&field).settle();
        fixture.key(Key::ArrowUp, Modifiers::NONE).settle();
        assert_eq!(values.borrow().number("offset"), Some(61.0), "popup={popup}");
    }
}

#[trial]
fn an_extended_range_does_not_round_a_clamped_number_past_its_numeric_bound() {
    for popup in [false, true] {
        let limits = -100.0..=123.005;
        let row = Param::new("offset", "Offset", ParamKind::range(-10.0, 10.0, 0.0, SliderScale::Linear)).decimals(2).numeric_range(limits.clone());
        let row = if popup { row.popup_slider() } else { row };
        let params = vec![row];
        let values = Rc::new(RefCell::new(DialogFields::new()));
        let mut fixture = rows(params.clone(), &values);
        let field = fixture.by_role(Role::SPIN_BUTTON).into_iter().next().expect("the numeric editor");
        fixture.click(&field).settle();
        fixture.key(Key::A, Modifiers::COMMAND).type_text("1000").key(Key::Enter, Modifiers::NONE).settle();
        let landed = values.borrow().number("offset").expect("the out-of-range edit commits within its limits");
        assert!(landed > 10.0 && limits.contains(&landed), "the number is capped by its own bounds, not the physical track, popup={popup}: {landed}");
        assert_eq!(
            ParamDialog::remembered(&params, &values.borrow()).number("offset"),
            Some(landed),
            "the editor's accepted boundary survives remembering"
        );
    }
}
