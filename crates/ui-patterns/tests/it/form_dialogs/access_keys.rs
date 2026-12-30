//! A hosted parameter form's access keys (`Param::access_key`): Alt with a row's letter moves the focus to the row's
//! control and toggles a check box, rows that share a letter take it in turn, and the label underlines the letter
//! while Alt is held (storytold/photocraft#18168).

use craft_host::target::Os;
use craft_i18n::Direction;
use craft_ui::buttons::Button;
use craft_ui::contract::{Bind, Show as _, ShowContainer as _, SideLabel};
use craft_ui::dialog::DialogHost;
use craft_ui::form::Field;
use craft_ui::patterns::form_dialogs::{DialogFields, HostedParamDialog, Param, ParamDialog, ParamKind, ParamLayout, ParamTab, SharedRows};
use craft_ui::testing::{Fixture, trial};
use craft_ui::value_drag::SliderScale;
use egui::emath::TSTransform;
use egui::{Key, Modifiers, Rangef, Rect, Vec2};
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
    open_laid(fields, params, os, read_only, ParamLayout::default())
}

fn open_laid(fields: DialogFields, params: Vec<Param>, os: Os, read_only: bool, layout: ParamLayout) -> (Rc<RefCell<DialogHost>>, Fixture) {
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
        ParamDialog::new("keyed", "Keyed", params.clone()).layout(layout).values(Bind::bound(fields))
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
    use craft_ui::testing::input::{key_press, text};
    fixture.frame(vec![key_press(key, Modifiers::ALT), text(typed)]).settle();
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

/// Keep the modal's real row access keys while a separate tool sits later in the same host, but
/// shield the covered row on the first pass of a newly opened modal child.
#[trial]
fn row_access_keys_route_to_the_live_modal_not_the_last_host_entry() {
    let (host, mut fixture) = open(DialogFields::new());
    let parent = host.borrow().open_dialogs().first().expect("the modal").id;
    let tool = HostedParamDialog::new(fixture.ctx(), "tool", DialogFields::new(), |fields| {
        ParamDialog::new("tool", "Tool window", vec![Param::new("tool", "Tool option", ParamKind::bool(false))]).values(Bind::bound(fields))
    })
    .instance("tool")
    .modeless();
    let tool = host.borrow_mut().open(tool);
    fixture.settle();
    assert_eq!(host.borrow().open_dialogs().len(), 2);
    alt(&mut fixture, Key::P, "p");
    assert_eq!(field(&host, "clip"), Some(json!(true)), "the modeless tool cannot veto the modal's key");
    assert!(focused(&fixture, CLIP));

    let child = HostedParamDialog::new(fixture.ctx(), "child", DialogFields::new(), |fields| {
        ParamDialog::new("child", "Child modal", vec![Param::new("child", "Child option", ParamKind::bool(false))]).values(Bind::bound(fields))
    })
    .instance("child");
    // Open without a Context, so the previous overlay's captured row chord remains for this pass.
    let child = host.borrow_mut().open_child(child, parent);
    alt(&mut fixture, Key::P, "p");
    assert_eq!(field(&host, "clip"), Some(json!(true)), "the new child shields the lower row from the first handoff key");
    alt(&mut fixture, Key::P, "p");
    assert_eq!(field(&host, "clip"), Some(json!(true)), "the settled child still owns modal input");
    assert!(host.borrow_mut().cancel_by_id(fixture.ctx(), child));
    fixture.settle();
    assert!(host.borrow().open_dialogs().iter().any(|dialog| dialog.id == tool), "the modeless tool is still open");
    alt(&mut fixture, Key::P, "p");
    assert_eq!(field(&host, "clip"), Some(json!(false)), "the modal regains its key with the tool still present");
    assert!(focused(&fixture, CLIP));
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

/// In a dialog with stacked sliders, a range row's caption underlines its letter while Alt is held, on the character
/// the row names.
#[trial]
fn a_stacked_range_rows_caption_underlines_its_letter() {
    let range = |key: &'static str, label: &'static str| Param::new(key, label, ParamKind::range(0.0, 100.0, 10.0, SliderScale::Linear));
    let params = vec![range("radius", "Radius").access_key('R'), range("level", "Glow Level").access_key_at('L', 5)];
    let mut fixture = Fixture::new(move |ui| {
        ParamDialog::new("stacked", "Stacked", params.clone()).layout(ParamLayout::Stacked).show(ui);
    });
    fixture.os(Os::Windows);
    fixture.room(Vec2::new(900.0, 700.0)).settle();
    assert!(underlined(&fixture.frame_shapes()).is_empty(), "no underline without Alt");
    fixture.hold(Modifiers::ALT);
    let shown = underlined(&fixture.frame_shapes());
    assert!(shown.contains(&("R".to_owned(), "Radius".to_owned())), "the Radius caption underlines its R: {shown:?}");
    assert!(shown.contains(&("L".to_owned(), "Glow Level".to_owned())), "the level's caption underlines the L, not the l of Glow: {shown:?}");
}

/// The underline a caption paints in place of its text's own lies under the letter it is for, also on a zoomed layer
/// and in a right-to-left window.
#[trial]
fn a_captions_underline_lies_under_its_letter_at_a_zoom() {
    const LABEL: &str = "Fill all little tiles till illuminated till full X";
    let last = LABEL.chars().count() - 1;
    for (direction, zoom) in [Direction::Ltr, Direction::Rtl].into_iter().flat_map(|direction| [1.0, 1.3, 1.7].map(|zoom| (direction, zoom))) {
        let mut fixture = Fixture::new(move |ui| {
            ui.ctx().set_transform_layer(ui.layer_id(), TSTransform::from_scaling(zoom));
            let field = Field::new(LABEL).side(SideLabel::new().access_key('X', Some(last)));
            field.show(ui, |ui, _| _ = Button::new("Pick").show(ui));
        });
        fixture.os(Os::Windows);
        fixture.direction(direction);
        fixture.room(Vec2::new(900.0, 700.0)).settle();
        fixture.hold(Modifiers::ALT);
        let shapes = fixture.frame_shapes();
        let caption = shapes.iter().find_map(|shape| match shape {
            egui::Shape::Text(text) if text.galley.text() == LABEL => Some(text),
            _ => None,
        });
        let caption = caption.expect("the caption shows");
        let row = &caption.galley.rows[0];
        // Four corners for each letter; a space paints none.
        let corners = &row.row.visuals.mesh.vertices[row.row.visuals.glyph_vertex_range.clone()];
        let letters = LABEL.chars().filter(|letter| *letter != ' ').count();
        assert_eq!(corners.len(), 4 * letters, "{direction:?} at {zoom}: every letter has its corners");
        let letter = corners[4 * (letters - 1)..].iter().fold(Rect::NOTHING, |rect, corner| rect.union(Rect::from_pos(corner.pos)));
        let letter = letter.translate(caption.pos.to_vec2() + row.pos.to_vec2());
        let lines: Vec<Rangef> = shapes
            .iter()
            .filter(|shape| !matches!(shape, egui::Shape::Text(_)))
            .map(egui::Shape::visual_bounding_rect)
            .filter(|rect| rect.is_finite() && rect.height() <= 2.0 * zoom && (rect.center().y - letter.bottom()).abs() < 8.0 * zoom)
            .map(|rect| rect.x_range())
            .filter(|line| line.span() > 2.0 && line.span() < 2.0 * letter.width() && line.intersects(letter.x_range()))
            .collect();
        let [line] = lines[..] else { panic!("{direction:?} at {zoom}: one line under {letter:?}: {lines:?}") };
        // A letter's corners lie on whole pixels around its ink.
        assert!((line.center() - letter.center().x).abs() < 1.5, "{direction:?} at {zoom}: {line:?} is under {letter:?}");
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

#[trial]
fn alt_with_a_radio_rows_letter_focuses_the_selected_option() {
    let radio = ParamKind::radio(vec![("first".into(), "First choice".into()), ("second".into(), "Second choice".into())], Some("first".into()));
    let params = vec![Param::new("name", "Name", ParamKind::text("Layer")), Param::new("choice", "Choice", radio).access_key('C')];
    let (host, mut fixture) = open_rows(DialogFields::from_pairs([("choice", "second")]), params, Os::Windows, false);
    alt(&mut fixture, Key::C, "c");
    assert!(focused(&fixture, "Second choice"), "the key lands on the selected option, as Tab does");
    assert_eq!(field(&host, "choice"), Some(json!("second")), "the key only focuses the group");
}

#[trial]
fn a_keyed_row_with_no_focus_stop_does_not_swallow_its_letter() {
    let params = vec![
        Param::new("name", "Name", ParamKind::text("Layer")).access_key('N'),
        Param::read_only_text("note", "Note", "Fixed").access_key('N'),
        Param::new("other", "Number", ParamKind::text("1")).access_key('N'),
    ];
    let (_host, mut fixture) = open_rows(DialogFields::new(), params, Os::Windows, false);
    assert!(focused(&fixture, "Name"), "the form opens with Name focused");
    alt(&mut fixture, Key::N, "n");
    assert!(focused(&fixture, "Number"), "the read-only note takes no press: Alt+N goes on to the next row");
    alt(&mut fixture, Key::N, "n");
    assert!(focused(&fixture, "Name"), "and wraps back to the first");
}

#[trial]
fn alt_with_a_mixed_check_rows_letter_checks_it_whatever_its_default() {
    let params = vec![Param::new("m", "Mixed", ParamKind::bool(true)).access_key('M')];
    let mut fields = DialogFields::new();
    fields.set_mixed("m");
    let (host, mut fixture) = open_rows(fields, params, Os::Windows, false);
    alt(&mut fixture, Key::M, "m");
    assert_eq!(field(&host, "m"), Some(json!(true)), "a mixed box becomes checked, as a click makes it");
}

#[trial]
fn a_row_locked_by_an_earlier_press_of_the_frame_takes_no_press() {
    use craft_ui::testing::input::key_press;
    let params =
        vec![Param::section_check("head", "Head", true).access_key('H'), Param::new("child", "Child", ParamKind::bool(false)).access_key('C')];
    let (host, mut fixture) = open_rows(DialogFields::new(), params, Os::Windows, false);
    fixture.frame(vec![key_press(Key::H, Modifiers::ALT), key_press(Key::C, Modifiers::ALT)]).settle();
    assert_eq!(field(&host, "head"), Some(json!(false)), "Alt+H unticks the head");
    assert_ne!(field(&host, "child"), Some(json!(true)), "the row the head locked is not ticked by the next press");
}

#[trial]
fn letters_whose_keys_do_nothing_are_not_underlined() {
    // A read-only form and a disabled row have no live key; neither has a letter no key types.
    let (_host, mut fixture) = open_rows(DialogFields::new(), rows(), Os::Windows, true);
    fixture.hold(Modifiers::ALT);
    assert!(underlined(&fixture.frame_shapes()).is_empty(), "a read-only form underlines nothing");

    let (_host, mut fixture) = open(DialogFields::new());
    fixture.hold(Modifiers::ALT);
    let shown = underlined(&fixture.frame_shapes());
    assert!(!shown.iter().any(|(_, text)| text.as_str() == NEUTRAL), "the disabled neutral row underlines nothing: {shown:?}");

    let params = vec![Param::new("etude", "Étude", ParamKind::text("")).access_key('é')];
    let (_host, mut fixture) = open_rows(DialogFields::new(), params, Os::Windows, false);
    fixture.hold(Modifiers::ALT);
    assert!(underlined(&fixture.frame_shapes()).is_empty(), "a letter no key types is not underlined");
}

#[trial]
fn rows_report_their_access_key_only_where_it_works() {
    for (os, expected) in [(Os::Windows, Some('N')), (Os::Mac, None)] {
        let (_host, fixture) = open_rows(DialogFields::new(), rows(), os, false);
        for label in ["Name", CLIP] {
            let target = fixture.by_label(label).unwrap_or_else(|| panic!("the {label} control"));
            let letter = fixture.tree().access_key_of(target.node);
            let want = if label == "Name" { expected } else { expected.map(|_| 'P') };
            assert_eq!(letter, want, "{os:?}: the {label} control's access key");
        }
    }
}

#[trial]
fn a_radio_rows_heading_caption_underlines_its_letter_while_alt_is_held() {
    let options = || ParamKind::radio(vec![("first".into(), "First choice".into()), ("second".into(), "Second choice".into())], Some("first".into()));
    for under_caption in [false, true] {
        let radio = Param::new("choice", "Choice", options()).access_key('C');
        let radio = if under_caption { radio.options_under_caption() } else { radio };
        let params = vec![Param::new("name", "Name", ParamKind::text("Layer")), radio];
        let (_host, mut fixture) = open_rows(DialogFields::new(), params, Os::Windows, false);
        assert!(underlined(&fixture.frame_shapes()).is_empty(), "no underline without Alt");
        fixture.hold(Modifiers::ALT);
        let shown = underlined(&fixture.frame_shapes());
        let caption = shown.iter().find(|(_, text)| text.trim_end_matches(':') == "Choice");
        assert!(
            caption.is_some_and(|(letter, _)| letter == "C"),
            "the radio row's caption underlines its C (under caption {under_caption}): {shown:?}"
        );
    }
}

#[trial]
fn a_custom_rows_radio_under_an_option_takes_its_own_letter() {
    use craft_ui::choice::Radio;
    use craft_ui::contract::{Outcome as _, Props as _, Show as _};
    let radio = ParamKind::radio(vec![("first".into(), "First choice".into()), ("second".into(), "Second choice".into())], Some("first".into()));
    // The custom row's radio joins the group of the option it stands under.
    let inner = Param::custom("inner", "Inner", |ui, _, _| Radio::new("inner".to_owned()).label("Inner option").show(ui).response().clone())
        .under_option("first")
        .access_key('I');
    let params = vec![Param::new("name", "Name", ParamKind::text("Layer")), Param::new("choice", "Choice", radio), inner];
    let (_host, mut fixture) = open_rows(DialogFields::new(), params, Os::Windows, false);
    alt(&mut fixture, Key::I, "i");
    assert!(focused(&fixture, "Inner option"), "Alt+I reaches the custom row's own control, not an option of the row around it");
}

#[trial]
fn a_row_enabled_by_an_earlier_press_of_the_frame_takes_its_letter() {
    use craft_ui::testing::input::key_press;
    let params = vec![
        Param::new("a", "A", ParamKind::bool(true)).access_key('A'),
        Param::new("b", "B", ParamKind::bool(false)).enabled_when("a", false).access_key('B'),
        Param::new("c", "C", ParamKind::bool(false)).access_key('B'),
    ];
    let (host, mut fixture) = open_rows(DialogFields::new(), params, Os::Windows, false);
    fixture.frame(vec![key_press(Key::A, Modifiers::ALT), key_press(Key::B, Modifiers::ALT)]).settle();
    assert_eq!(field(&host, "a"), Some(json!(false)), "Alt+A unticks A, which enables B");
    assert_eq!(field(&host, "b"), Some(json!(true)), "Alt+B reaches B, enabled by the earlier press");
    assert_ne!(field(&host, "c"), Some(json!(true)), "the later row with the letter is left alone");
    assert!(focused(&fixture, "B"), "B takes the focus once its box can");
}

#[trial]
fn a_row_hidden_by_an_earlier_press_of_the_frame_takes_no_press() {
    use craft_ui::testing::input::key_press;
    let params = vec![
        Param::new("a", "A", ParamKind::bool(true)).access_key('A'),
        Param::section_check("head", "Head", true).visible_when("a", true),
        Param::new("child", "Child", ParamKind::bool(false)).access_key('C'),
    ];
    let (host, mut fixture) = open_rows(DialogFields::new(), params, Os::Windows, false);
    fixture.frame(vec![key_press(Key::A, Modifiers::ALT), key_press(Key::C, Modifiers::ALT)]).settle();
    assert_eq!(field(&host, "a"), Some(json!(false)), "Alt+A hides the section");
    assert_ne!(field(&host, "child"), Some(json!(true)), "the hidden section's row is not ticked by the next press");
}

#[trial]
fn a_press_on_a_row_that_shows_with_no_focus_stop_goes_on_to_the_next_row() {
    use craft_ui::testing::input::key_press;
    // B, enabled once A is unticked, is a line of text: it has no control the focus can reach.
    let note = Param::custom("b", "B", |ui, _, _| ui.label("Plain text")).enabled_when("a", false).access_key('B');
    let params =
        vec![Param::new("a", "A", ParamKind::bool(true)).access_key('A'), note, Param::new("c", "C", ParamKind::bool(false)).access_key('B')];
    let (host, mut fixture) = open_rows(DialogFields::new(), params, Os::Windows, false);
    fixture.frame(vec![key_press(Key::A, Modifiers::ALT), key_press(Key::B, Modifiers::ALT)]).settle();
    assert_eq!(field(&host, "a"), Some(json!(false)), "Alt+A unticks A, which enables B");
    assert_eq!(field(&host, "c"), Some(json!(true)), "B has no stop, so Alt+B goes on to C and ticks it");
    assert!(focused(&fixture, "C"), "and C takes the focus");
}

#[trial]
fn a_deferred_focus_lapses_in_a_pass_that_takes_no_keys() {
    use craft_ui::testing::input::key_press;
    use std::cell::Cell;
    let params = vec![
        Param::new("a", "A", ParamKind::bool(true)).access_key('A'),
        Param::new("b", "B", ParamKind::bool(false)).enabled_when("a", false).access_key('B'),
        Param::new("name", "Name", ParamKind::text("Layer")),
    ];
    // While `lock` is set, every pass after the current one is read-only.
    let (read_only, lock) = (Rc::new(Cell::new(false)), Rc::new(Cell::new(false)));
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let (shown, locked, locks) = (Rc::clone(&host), Rc::clone(&read_only), Rc::clone(&lock));
    let mut fixture = Fixture::new(move |ui| {
        let now = locked.get();
        craft_ui::runtime::env::with_env(ui, |scope| scope.read_only = Some(now), |ui| shown.borrow_mut().run(ui));
        if locks.get() {
            locked.set(true);
        }
    });
    fixture.os(Os::Windows);
    fixture.room(Vec2::new(900.0, 700.0));
    host.borrow_mut().open(HostedParamDialog::new(fixture.ctx(), "keyed", DialogFields::new(), move |fields| {
        ParamDialog::new("keyed", "Keyed", params.clone()).values(Bind::bound(fields))
    }));
    fixture.settle();
    // The presses defer B's focus to the next pass, which is read-only.
    lock.set(true);
    fixture.frame(vec![key_press(Key::A, Modifiers::ALT), key_press(Key::B, Modifiers::ALT)]);
    lock.set(false);
    fixture.settle();
    assert_eq!(field(&host, "a"), Some(json!(false)), "Alt+A unticked A, which enables B");
    read_only.set(false);
    fixture.settle();
    assert!(!focused(&fixture, "B"), "the request lapsed in the read-only pass: B takes no focus once the form is editable again");
}

#[trial]
fn a_disabled_rows_digit_leaves_alt_codes_to_the_focused_field() {
    use craft_ui::runtime::env::{AltCodePages, RootEnv};
    use egui::Event;
    // X is disabled and no press enables it: Alt with its digit is the start of a character code, as in a form without
    // it.
    let params = vec![
        Param::new("name", "Name", ParamKind::text("")),
        Param::new("flag", "Flag", ParamKind::bool(false)),
        Param::new("x", "X", ParamKind::bool(false)).enabled_when("flag", true).access_key('6'),
    ];
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let shown = Rc::clone(&host);
    let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
    fixture.os(Os::Windows);
    fixture.root(RootEnv::default().alt_code_pages(AltCodePages::new(1252, 437)));
    fixture.room(Vec2::new(900.0, 700.0));
    host.borrow_mut().open(HostedParamDialog::new(fixture.ctx(), "keyed", DialogFields::new(), move |fields| {
        ParamDialog::new("keyed", "Keyed", params.clone()).values(Bind::bound(fields))
    }));
    fixture.settle();
    assert!(focused(&fixture, "Name"), "the form opens with Name focused");
    let digit = |key: Key, typed: &str| {
        let event = |pressed| Event::Key { key, physical_key: Some(key), pressed, repeat: false, modifiers: Modifiers::ALT };
        vec![event(true), Event::Text(typed.to_owned()), event(false)]
    };
    fixture.frame(vec![Event::ModifiersChanged(Modifiers::ALT)]);
    fixture.frame(digit(Key::Num6, "6"));
    fixture.frame(digit(Key::Num5, "5"));
    fixture.frame(vec![Event::ModifiersChanged(Modifiers::NONE)]).settle();
    assert_eq!(field(&host, "name"), Some(json!("A")), "Alt with 6 and 5 types A into Name");
    assert_eq!(field(&host, "x"), Some(json!(false)), "the disabled row is left alone");
}

#[trial]
fn a_press_on_a_radio_row_whose_selection_an_earlier_press_moved_lands_on_the_new_one() {
    use craft_ui::testing::input::key_press;
    let radio = ParamKind::radio(vec![("first".into(), "First choice".into()), ("second".into(), "Second choice".into())], Some("first".into()));
    let params = vec![
        Param::new("a", "A", ParamKind::bool(false)).access_key('A').on_change(|fields| fields.set("choice", "first")),
        Param::new("choice", "Choice", radio).access_key('C'),
    ];
    let (host, mut fixture) = open_rows(DialogFields::from_pairs([("choice", "second")]), params, Os::Windows, false);
    fixture.frame(vec![key_press(Key::A, Modifiers::ALT), key_press(Key::C, Modifiers::ALT)]).settle();
    assert_eq!(field(&host, "choice"), Some(json!("first")), "Alt+A selects the first option");
    assert!(focused(&fixture, "First choice"), "Alt+C lands on the option selected now, as Tab would");
}

#[trial]
fn a_press_passed_on_from_a_row_with_no_stop_survives_a_later_press() {
    use craft_ui::testing::input::key_press;
    // B, enabled once A is unticked, is a line of text: its press goes on to C. D's later press keeps the focus.
    let note = Param::custom("b", "B", |ui, _, _| ui.label("Plain text")).enabled_when("a", false).access_key('B');
    let params = vec![
        Param::new("a", "A", ParamKind::bool(true)).access_key('A'),
        note,
        Param::new("c", "C", ParamKind::bool(false)).access_key('B'),
        Param::new("d", "D", ParamKind::bool(false)).access_key('D'),
    ];
    let (host, mut fixture) = open_rows(DialogFields::new(), params, Os::Windows, false);
    fixture.frame(vec![key_press(Key::A, Modifiers::ALT), key_press(Key::B, Modifiers::ALT), key_press(Key::D, Modifiers::ALT)]).settle();
    assert_eq!(field(&host, "c"), Some(json!(true)), "Alt+B went on to C and ticked it");
    assert_eq!(field(&host, "d"), Some(json!(true)), "Alt+D ticked D");
    assert!(focused(&fixture, "D"), "the last press keeps the focus");
}

/// A tabbed dialog: `shared` is its own rows, `tab` the rows of its one tab.
fn open_tabbed(shared: Vec<Param>, tab: ParamTab, place: SharedRows) -> (Rc<RefCell<DialogHost>>, Fixture) {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let shown = Rc::clone(&host);
    let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
    fixture.os(Os::Windows);
    fixture.room(Vec2::new(900.0, 700.0));
    host.borrow_mut().open(HostedParamDialog::new(fixture.ctx(), "keyed", DialogFields::new(), move |fields| {
        ParamDialog::new("keyed", "Keyed", shared.clone()).tabs(vec![tab.clone()]).shared_rows(place).values(Bind::bound(fields))
    }));
    fixture.settle();
    (host, fixture)
}

#[trial]
fn rows_of_the_shared_group_and_the_shown_tab_take_a_letter_in_turn() {
    for place in [SharedRows::Above, SharedRows::Below] {
        let shared = vec![Param::new("name", "Name", ParamKind::text("Layer")).access_key('N')];
        let tab = ParamTab::new("General", vec![Param::new("neutral", NEUTRAL, ParamKind::bool(false)).access_key('N')]);
        let (_host, mut fixture) = open_tabbed(shared, tab, place);
        alt(&mut fixture, Key::N, "n");
        assert!(focused(&fixture, "Name") || focused(&fixture, NEUTRAL), "{place:?}: Alt+N reaches a row");
        let from = if focused(&fixture, "Name") { "Name" } else { NEUTRAL };
        alt(&mut fixture, Key::N, "n");
        let to = if from == "Name" { NEUTRAL } else { "Name" };
        assert!(focused(&fixture, to), "{place:?}: Alt+N goes on from {from} to {to}, a row of the other group");
        alt(&mut fixture, Key::N, "n");
        assert!(focused(&fixture, from), "{place:?}: and back to {from}");
    }
}

#[trial]
fn a_disabled_row_of_one_group_does_not_hold_the_letter_from_the_other() {
    let shared = vec![Param::new("neutral", NEUTRAL, ParamKind::bool(false)).enabled_when("mode", "multiply").access_key('N')];
    let modes = ParamKind::choice(vec![("normal".into(), "Normal".into()), ("multiply".into(), "Multiply".into())], None);
    let tab = ParamTab::new(
        "General",
        vec![Param::new("mode", "Mode", modes).access_key('M'), Param::new("name", "Name", ParamKind::text("Layer")).access_key('N')],
    );
    let (host, mut fixture) = open_tabbed(shared, tab, SharedRows::Above);
    alt(&mut fixture, Key::M, "m");
    assert!(focused(&fixture, "Mode"), "Alt+M moves the focus off Name");
    alt(&mut fixture, Key::N, "n");
    assert!(focused(&fixture, "Name"), "Alt+N reaches the tab's Name while the shared box is disabled");
    assert_eq!(field(&host, "neutral"), Some(json!(false)), "the disabled box stays unticked");
}

#[trial]
fn a_check_box_of_the_shared_group_toggles_from_a_press_the_tab_takes() {
    let shared = vec![Param::new("flag", "Flag", ParamKind::bool(false)).access_key('F')];
    let tab = ParamTab::new("General", vec![Param::new("name", "Name", ParamKind::text("Layer")).access_key('N')]);
    let (host, mut fixture) = open_tabbed(shared, tab, SharedRows::Above);
    alt(&mut fixture, Key::F, "f");
    assert_eq!(field(&host, "flag"), Some(json!(true)), "Alt+F ticks the shared box");
    assert!(focused(&fixture, "Flag"), "and focuses it");
    alt(&mut fixture, Key::N, "n");
    assert!(focused(&fixture, "Name"), "Alt+N reaches the tab's row");
    assert_eq!(field(&host, "flag"), Some(json!(true)), "and leaves the box as it was");
}

#[trial]
fn a_read_only_tab_leaves_the_letter_to_the_shared_rows() {
    let shared = vec![Param::new("name", "Name", ParamKind::text("Layer")).access_key('N')];
    let tab = ParamTab::new("General", vec![Param::new("note", "Note", ParamKind::text("Fixed")).access_key('N')]).read_only(None);
    let (_host, mut fixture) = open_tabbed(shared, tab, SharedRows::Above);
    alt(&mut fixture, Key::N, "n");
    assert!(focused(&fixture, "Name"), "Alt+N reaches the shared Name row, and no row of the read-only tab");
}
