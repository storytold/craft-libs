//! A hosted parameter form's access keys (`Param::access_key`): Alt with a row's letter moves the focus to the row's
//! control and toggles a check box, rows that share a letter take it in turn, and the label underlines the letter
//! while Alt is held (storytold/photocraft#18168).

use craft_host::target::Os;
use craft_ui::contract::Bind;
use craft_ui::dialog::DialogHost;
use craft_ui::patterns::form_dialogs::{DialogFields, HostedParamDialog, Param, ParamDialog, ParamKind};
use craft_ui::testing::{Fixture, trial};
use egui::{Key, Modifiers, Vec2};
use serde_json::{Value, json};
use std::cell::RefCell;
use std::rc::Rc;

/// The label of the clipping row; its access key sits on the "p" of "clipping", not the "P" of "Previous".
const CLIP: &str = "Use Previous Layer to Create Clipping Mask";
/// The neutral fill row's label, which shares N with Name.
const NEUTRAL: &str = "Fill with neutral color";

/// A form like a new-layer dialog: a Name field and a neutral fill check box that share N, the neutral row enabled only
/// with mode Multiply.
fn rows() -> Vec<Param> {
    let clipping = CLIP.find("Clipping").map(|at| CLIP[..at].chars().count() + 3).expect("the clipping word");
    vec![
        Param::new("name", "Name", ParamKind::text("Layer 1")).access_key('N'),
        Param::new("clip", CLIP, ParamKind::bool(false)).access_key_at('P', clipping),
        Param::new("mode", "Mode", ParamKind::choice(vec![("normal".into(), "Normal".into()), ("multiply".into(), "Multiply".into())], None))
            .access_key('M'),
        Param::new("neutral", NEUTRAL, ParamKind::bool(false)).enabled_when("mode", "multiply").access_key('N'),
    ]
}

/// A host showing the form, opened with `fields`.
fn open(fields: DialogFields) -> (Rc<RefCell<DialogHost>>, Fixture) {
    open_rows(fields, rows(), Os::Windows, false)
}

fn open_rows(fields: DialogFields, params: Vec<Param>, os: Os, read_only: bool) -> (Rc<RefCell<DialogHost>>, Fixture) {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let shown = Rc::clone(&host);
    let mut fixture = Fixture::new(move |ui| {
        if read_only {
            craft_ui::runtime::env::with_env(ui, |scope| scope.read_only = Some(true), |ui| shown.borrow_mut().run(ui));
        } else {
            shown.borrow_mut().run(ui);
        }
    });
    fixture.os(os);
    fixture.room(Vec2::new(900.0, 700.0));
    host.borrow_mut().open(HostedParamDialog::new(fixture.ctx(), "keyed", fields, move |fields| {
        ParamDialog::new("keyed", "Keyed", params.clone()).values(Bind::bound(fields))
    }));
    fixture.settle();
    (host, fixture)
}

fn field(host: &Rc<RefCell<DialogHost>>, key: &str) -> Option<Value> {
    host.borrow().open_dialogs().into_iter().next().and_then(|open| open.fields).and_then(|fields| fields.get(key).cloned())
}

/// Whether the control named `label` holds the focus.
fn focused(fixture: &Fixture, label: &str) -> bool {
    let target = fixture.by_label(label).unwrap_or_else(|| panic!("the {label} control"));
    fixture.tree().focused_key() == target.node
}

/// Alt with a letter, as a keyboard sends it: the press carries the text the chord would type.
fn alt(fixture: &mut Fixture, key: Key, typed: &str) {
    use craft_ui::testing::focus::key_release;
    use craft_ui::testing::input::{key_press, text};
    fixture.frame(vec![key_press(key, Modifiers::ALT), text(typed), key_release(key, Modifiers::ALT)]).settle();
}

#[trial]
fn alt_with_a_check_rows_letter_toggles_and_focuses_its_box() {
    let (host, mut fixture) = open(DialogFields::new());
    alt(&mut fixture, Key::P, "p");
    assert_eq!(field(&host, "clip"), Some(json!(true)), "Alt+P ticks the clipping box");
    assert!(focused(&fixture, CLIP), "Alt+P moves the focus to the clipping box");
    alt(&mut fixture, Key::P, "p");
    assert_eq!(field(&host, "clip"), Some(json!(false)), "a second Alt+P unticks it");
    assert!(focused(&fixture, CLIP), "the box keeps the focus");
}

#[trial]
fn alt_with_a_field_rows_letter_focuses_it_and_types_nothing() {
    let (host, mut fixture) = open(DialogFields::new());
    alt(&mut fixture, Key::M, "m");
    assert!(focused(&fixture, "Mode"), "Alt+M moves the focus to the Mode dropdown");
    assert_eq!(field(&host, "mode"), Some(json!("normal")), "Alt+M only focuses the dropdown");
    alt(&mut fixture, Key::N, "n");
    assert!(focused(&fixture, "Name"), "Alt+N reaches Name while the neutral row is disabled");
    assert_eq!(field(&host, "neutral"), Some(json!(false)), "the disabled neutral box stays unticked");
    fixture.key(Key::A, Modifiers::COMMAND).type_text("Shade");
    assert_eq!(field(&host, "name"), Some(json!("Shade")), "plain letters still type into the focused Name field");
    alt(&mut fixture, Key::P, "p");
    assert_eq!(field(&host, "name"), Some(json!("Shade")), "Alt+P types nothing into the field it leaves");
}

#[trial]
fn rows_that_share_a_letter_take_it_in_turn_from_the_focused_one() {
    let (host, mut fixture) = open(DialogFields::from_pairs([("mode", "multiply")]));
    assert!(focused(&fixture, "Name"), "the form opens with Name focused");
    alt(&mut fixture, Key::N, "n");
    assert_eq!(field(&host, "neutral"), Some(json!(true)), "from Name, Alt+N goes on to the enabled neutral box and ticks it");
    assert!(focused(&fixture, NEUTRAL), "and focuses it");
    alt(&mut fixture, Key::N, "n");
    assert!(focused(&fixture, "Name"), "from the neutral box, Alt+N wraps back to Name");
    assert_eq!(field(&host, "neutral"), Some(json!(true)), "leaving the box does not toggle it");
    alt(&mut fixture, Key::M, "m");
    alt(&mut fixture, Key::N, "n");
    assert!(focused(&fixture, NEUTRAL), "from Mode, after Name, Alt+N reaches the neutral box");
    assert_eq!(field(&host, "neutral"), Some(json!(false)), "and unticks it");
}

/// The underlined text of a frame's shapes, each with the text it is part of.
fn underlined(shapes: &[egui::Shape]) -> Vec<(String, String)> {
    let mut found = Vec::new();
    for shape in shapes {
        if let egui::Shape::Text(text) = shape {
            let job = &text.galley.job;
            for section in job.sections.iter().filter(|section| !section.format.underline.is_empty()) {
                found.push((job.text[section.byte_range.start.0..section.byte_range.end.0].to_owned(), job.text.clone()));
            }
        }
    }
    found
}

#[trial]
fn labels_underline_their_letters_only_while_alt_is_held() {
    let (_host, mut fixture) = open(DialogFields::new());
    assert!(underlined(&fixture.frame_shapes()).is_empty(), "no underline without Alt");
    fixture.hold(Modifiers::ALT);
    let shown = underlined(&fixture.frame_shapes());
    let clip = shown.iter().find(|(_, text)| text.as_str() == CLIP).expect("the clipping label underlines a letter");
    assert_eq!(clip.0, "p", "the clipping label underlines a lower-case p, the one in clipping");
    assert!(shown.iter().any(|(letter, text)| text.as_str() == "Name" && letter.as_str() == "N"), "the Name caption underlines its N: {shown:?}");
    assert!(shown.iter().any(|(letter, text)| text.as_str() == "Mode" && letter.as_str() == "M"), "the Mode caption underlines its M: {shown:?}");
    fixture.hold(Modifiers::NONE);
    assert!(underlined(&fixture.frame_shapes()).is_empty(), "releasing Alt drops the underlines");
}

#[trial]
fn holding_an_access_key_toggles_its_box_once() {
    let params = vec![Param::new("a", "A", ParamKind::bool(false)).access_key('A')];
    let press = |repeat| egui::Event::Key { key: Key::A, physical_key: Some(Key::A), pressed: true, repeat, modifiers: Modifiers::ALT };
    let (host, mut fixture) = open_rows(DialogFields::new(), params.clone(), Os::Windows, false);
    fixture.frame(vec![press(false)]).settle();
    assert_eq!(field(&host, "a"), Some(json!(true)), "fresh Alt+A ticks the box");
    assert!(focused(&fixture, "A"));
    for _ in 0..2 {
        fixture.frame(vec![press(true)]).settle();
        assert_eq!(field(&host, "a"), Some(json!(true)), "each held Alt+A repeat leaves the box ticked");
        assert!(focused(&fixture, "A"), "each repeat leaves the focus where it is");
    }
    let release = egui::Event::Key { key: Key::A, physical_key: Some(Key::A), pressed: false, repeat: false, modifiers: Modifiers::ALT };
    fixture.frame(vec![release]).settle();
    fixture.frame(vec![press(false)]).settle();
    assert_eq!(field(&host, "a"), Some(json!(false)), "a later fresh Alt+A unticks it");
    let (host, mut fixture) = open_rows(DialogFields::new(), params, Os::Windows, false);
    fixture.frame(vec![press(false), press(true)]).settle();
    assert_eq!(field(&host, "a"), Some(json!(true)), "a fresh press and one repeat in one frame dispatch once");
    fixture.frame(vec![press(true)]).settle();
    assert_eq!(field(&host, "a"), Some(json!(true)), "the next repeat still does not re-toggle");

    // Rows sharing the letter: a repeat neither toggles the next row nor cycles the focus to it.
    let shared = vec![Param::new("a", "A", ParamKind::bool(false)).access_key('A'), Param::new("b", "B", ParamKind::bool(false)).access_key('A')];
    let (host, mut fixture) = open_rows(DialogFields::new(), shared, Os::Windows, false);
    fixture.frame(vec![press(false)]).settle();
    assert_eq!(field(&host, "a"), Some(json!(true)), "fresh Alt+A ticks the first row");
    assert!(focused(&fixture, "A"));
    for _ in 0..2 {
        fixture.frame(vec![press(true)]).settle();
        assert_eq!(field(&host, "a"), Some(json!(true)), "each repeat leaves the first row ticked");
        assert_eq!(field(&host, "b"), Some(json!(false)), "each repeat leaves the second row unticked");
        assert!(focused(&fixture, "A"), "each repeat does not cycle the focus");
    }
}

#[trial]
fn access_keys_do_not_edit_inherited_read_only_or_macos_forms() {
    for (os, read_only) in [(Os::Windows, true), (Os::Mac, false)] {
        let (host, mut fixture) = open_rows(DialogFields::new(), rows(), os, read_only);
        alt(&mut fixture, Key::P, "p");
        assert_eq!(field(&host, "clip"), Some(json!(false)), "{os:?}, read_only={read_only}");
    }
}

#[trial]
fn access_keys_follow_input_order_recheck_rows_and_run_change_rules() {
    use craft_ui::testing::input::key_press;
    let params = vec![
        Param::new("a", "A", ParamKind::bool(true)).access_key('A').on_change(|fields| fields.set("dependent", false)),
        Param::new("b", "B", ParamKind::bool(false)).enabled_when("a", true).access_key('B'),
        Param::new("dependent", "Dependent", ParamKind::bool(true)),
    ];
    let (host, mut fixture) = open_rows(DialogFields::new(), params.clone(), Os::Windows, false);
    fixture.frame(vec![key_press(Key::A, Modifiers::ALT), key_press(Key::B, Modifiers::ALT)]).settle();
    assert_eq!(field(&host, "a"), Some(json!(false)));
    assert_eq!(field(&host, "b"), Some(json!(false)), "A disabled B before its press");
    assert_eq!(field(&host, "dependent"), Some(json!(false)), "the A change rule ran");

    let (host, mut fixture) = open_rows(DialogFields::new(), params, Os::Windows, false);
    fixture.frame(vec![key_press(Key::B, Modifiers::ALT), key_press(Key::A, Modifiers::ALT)]).settle();
    assert_eq!(field(&host, "a"), Some(json!(false)));
    assert_eq!(field(&host, "b"), Some(json!(true)), "B was still enabled at its earlier press");
    assert!(focused(&fixture, "A"), "the last eligible press chooses focus");
}

#[trial]
fn a_nested_checkbox_sharing_an_access_key_wraps_to_its_radio_row() {
    let radio = ParamKind::radio(vec![("first".into(), "First choice".into()), ("second".into(), "Second choice".into())], Some("first".into()));
    let params = vec![
        Param::new("name", "Name", ParamKind::text("Layer")),
        Param::new("choice", "Choice", radio).access_key('C'),
        Param::new("child", "Child", ParamKind::bool(false)).under_option("first").access_key('C'),
    ];
    let (host, mut fixture) = open_rows(DialogFields::new(), params, Os::Windows, false);
    alt(&mut fixture, Key::C, "c");
    assert!(focused(&fixture, "First choice"), "the outer row precedes its nested controls");
    alt(&mut fixture, Key::C, "c");
    assert!(focused(&fixture, "Child"));
    assert_eq!(field(&host, "child"), Some(json!(true)));
    alt(&mut fixture, Key::C, "c");
    assert!(focused(&fixture, "First choice"), "a nested child wraps to the outer row");
    assert_eq!(field(&host, "child"), Some(json!(true)), "wrapping does not toggle the child a second time");
}
