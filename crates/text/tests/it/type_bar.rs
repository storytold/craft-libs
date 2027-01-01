//! #12081: the type bar's colour well of a host whose target has no colour to change. The host names a glyph for the
//! well, which then shows that glyph and reports no colour; a host that names nothing keeps the colour it always
//! showed. Either well still files its colour request when it is clicked: what the host makes of that answer is its own.
//!
//! #12061: the type bar's orientation toggle. The host says whether it has a text layer to convert, and a greyed
//! toggle takes no click; a host that says nothing keeps the toggle it always had.
//!
//! #21480 (PhotoCraft): a host can name the mark the colour well shows while the characters in hand differ in colour;
//! with `MixedMark::QuestionOnWhite` the mixed well is a black question mark on white and still reads "Mixed", and a
//! single colour keeps its colour well.
//!
//! The type bar's font style select keeps the wheel out once it has focus; the anti-aliasing select beside it still
//! steps on the wheel with focus.

use std::cell::RefCell;
use std::rc::Rc;

use craft_behavior::{EditEvent, GESTURE_GAP, IconId};
use craft_text::ui::character::{CharacterChange, CharacterValues, ParagraphValues};
use craft_text::ui::type_bar::{TypeBar, TypeBarChange};
use craft_text::ui::type_options::{TextAntiAlias, TextOrientation};
use craft_theme::{Contrast, Mode, Rgba, Srgba};
use craft_ui::contract::Role;
use craft_ui::primitives::MixedMark;
use craft_ui::runtime::requests::ColorRequest;
use craft_ui::testing::pointer::{moved, wheel_lines};
use craft_ui::testing::{Fixture, trial};

/// The changes the bar reported after a click on the control named `label` and a notch down and up over it.
fn wheel_after_click(label: &str) -> Vec<TypeBarChange> {
    let changes = Rc::new(RefCell::new(Vec::new()));
    let sink = changes.clone();
    let character =
        CharacterValues { family: Some("Ubuntu".to_owned()), style: Some("Regular".to_owned()), size: Some(24.0), ..CharacterValues::default() };
    let paragraph = ParagraphValues::default();
    let families = vec!["Ubuntu".to_owned()];
    let styles: Vec<String> = ["Light Italic", "Regular", "Italic", "Bold"].map(str::to_owned).to_vec();
    let mut fixture = Fixture::new(move |ui| {
        let out = TypeBar::new(&character, &paragraph, &families, &styles).anti_alias(TextAntiAlias::Smooth).show(ui);
        sink.borrow_mut().extend(out.edits.iter().filter_map(|event| event.value().cloned()));
    });
    fixture.room(egui::vec2(1600.0, 400.0)).settle();
    let control = fixture.by_label(label).unwrap_or_else(|| panic!("the {label} control"));
    fixture.click(&control).settle();
    changes.borrow_mut().clear();
    fixture.frame(vec![moved(control.rect.center())]);
    for lines in [-1.0, 1.0] {
        fixture.frame(vec![wheel_lines(lines)]);
        fixture.advance(GESTURE_GAP * 2.0).idle(3);
    }
    changes.take()
}

#[trial]
fn the_wheel_over_the_clicked_style_select_leaves_the_style_alone() {
    let changes = wheel_after_click("Set font style");
    assert!(!changes.iter().any(|change| matches!(change, TypeBarChange::Character(CharacterChange::Style(_)))), "no style change: {changes:?}");
}

#[trial]
fn the_wheel_over_the_clicked_anti_aliasing_select_still_steps_it() {
    let changes = wheel_after_click("Anti-aliasing method");
    assert!(changes.iter().any(|change| matches!(change, TypeBarChange::AntiAlias(_))), "the method steps: {changes:?}");
}

/// The colour the values hold, the same in every trial so only the well's state differs.
const INK: Rgba = Rgba([51, 102, 153, 255]);

/// The bar over `color`, naming `glyph` for its well when the host has no colour to show, collecting the colour
/// requests that well files.
fn well_bar(color: Option<Rgba>, glyph: Option<IconId>) -> (Fixture, Rc<RefCell<Vec<ColorRequest>>>) {
    let asked = Rc::new(RefCell::new(Vec::new()));
    let sink = asked.clone();
    let fixture = Fixture::new(move |ui| {
        let character = CharacterValues { color, ..CharacterValues::default() };
        let (paragraph, families, styles) = (ParagraphValues::default(), Vec::<String>::new(), Vec::<String>::new());
        let bar = TypeBar::new(&character, &paragraph, &families, &styles);
        let bar = match glyph.clone() {
            Some(glyph) => bar.color_placeholder(glyph),
            None => bar,
        };
        if let Some(request) = bar.show(ui).requests.take_color() {
            sink.borrow_mut().push(request);
        }
    });
    (fixture, asked)
}

/// The bar's colour well, named as the bar names it. The bar is a long row, so the trial gives it a wide room: the
/// well sits after the alignment buttons and the direction buttons.
fn well(fixture: &mut Fixture) -> craft_ui::testing::Target {
    fixture.room(egui::vec2(1600.0, 200.0)).idle(4);
    fixture.by_label("Text color").expect("the bar shows the colour well")
}

/// A host that names no glyph keeps today's well: a colour well whose value is the colour it shows, and its click
/// opens at that colour.
#[trial]
fn the_well_of_a_host_that_names_no_glyph_shows_the_colour() {
    let (mut fixture, asked) = well_bar(Some(INK), None);
    let target = well(&mut fixture);
    assert_eq!(fixture.tree().role_of(target.node), Some(Role::COLOR_WELL), "the well is a colour well");
    let shown = fixture.tree().value_of(target.node).unwrap_or_default().to_string();
    assert_eq!(shown.len(), 7, "the well names its colour: {shown}");
    fixture.click(&target).idle(4);
    let asked = asked.borrow();
    assert_eq!(asked.len(), 1, "its click files one request");
    assert_eq!(asked[0].color.map(|color| color.to_hex()).as_deref(), Some(shown.as_str()), "opened at the colour the well shows");
}

/// A host that names a glyph for a target with no colour: the well shows that glyph, so it reports no colour value.
/// The glyph here is a stand-in borrowed from the catalogue (`text_cursor`); what this trial pins is the well's state,
/// not the shape of any drawing.
#[trial]
fn a_well_named_a_glyph_shows_no_colour() {
    let (mut fixture, _) = well_bar(Some(INK), None);
    let plain = well(&mut fixture);
    assert!(fixture.tree().value_of(plain.node).is_some(), "a well that names no glyph has a colour to read");
    let (mut fixture, _) = well_bar(Some(INK), Some(IconId::new("text_cursor")));
    let target = well(&mut fixture);
    assert_eq!(fixture.tree().value_of(target.node), None, "a placeholder well has no colour value");
    assert_eq!(fixture.tree().role_of(target.node), Some(Role::LIST_BOX_OPTION), "the framework's glyph cell, named as before");
    assert_eq!(fixture.tree().name_of(target.node), Some("Text color"), "the placeholder well keeps the well's name");
}

/// The placeholder well is still the bar's own well: its click files its request, which carries no colour, and the
/// host decides what a pick does. Again the glyph is the borrowed stand-in, not a claim about the mark's shape.
#[trial]
fn a_well_named_a_glyph_still_files_its_request() {
    let (mut fixture, asked) = well_bar(Some(INK), Some(IconId::new("text_cursor")));
    let target = well(&mut fixture);
    fixture.click(&target).idle(4);
    let asked = asked.borrow();
    assert_eq!(asked.len(), 1, "the click of a placeholder well files one request");
    assert_eq!(asked[0].color, None, "and it carries no colour, because the well shows none");
}

/// The suite's own placeholder mark is in the catalogue - an id outside it paints nothing and only logs - and a well
/// named with it reaches the same state: this pins that a catalogued name resolves and reaches the well, not what the
/// drawing looks like.
#[trial]
fn the_suites_own_placeholder_mark_reaches_the_well() {
    assert!(craft_ui::primitives::has_icon(&IconId::new("question_mark")), "the catalogue holds `question_mark`");
    let (mut fixture, asked) = well_bar(Some(INK), Some(IconId::new("question_mark")));
    let target = well(&mut fixture);
    assert_eq!(fixture.tree().value_of(target.node), None, "the well named with the suite's mark shows no colour value");
    fixture.click(&target).idle(4);
    assert_eq!(asked.borrow().len(), 1, "and its click still files its request");
}

/// A mixed selection keeps its mixed well and its request when the host names no glyph, as before.
#[trial]
fn a_mixed_selection_without_a_named_glyph_keeps_the_mixed_well() {
    let (mut fixture, asked) = well_bar(None, None);
    let target = well(&mut fixture);
    assert_eq!(fixture.tree().value_of(target.node), Some("Mixed"), "the mixed well reads Mixed as it did");
    fixture.click(&target).idle(4);
    assert_eq!(asked.borrow().len(), 1, "and its click still files its request");
}

/// The changes the edits carry, in order.
fn changes(edits: &RefCell<Vec<EditEvent<TypeBarChange>>>) -> Vec<TypeBarChange> {
    edits.borrow().iter().filter_map(|edit| edit.value().cloned()).collect()
}

/// The orientation changes of this pass.
fn orientations(edits: &RefCell<Vec<EditEvent<TypeBarChange>>>) -> Vec<TypeBarChange> {
    changes(edits).into_iter().filter(|change| matches!(change, TypeBarChange::Orientation(_))).collect()
}

/// A bar over empty values with a `target` orientation, saying whether it has a text target, collecting its edits.
fn bar(target: TextOrientation, has_text_target: bool) -> (Fixture, Rc<RefCell<Vec<EditEvent<TypeBarChange>>>>) {
    let edits = Rc::new(RefCell::new(Vec::new()));
    let sink = edits.clone();
    let fixture = Fixture::new(move |ui| {
        let (character, paragraph, families, styles) =
            (CharacterValues::default(), ParagraphValues::default(), Vec::<String>::new(), Vec::<String>::new());
        sink.borrow_mut().extend(bar_of(&character, &paragraph, &families, &styles, target, has_text_target).show(ui).edits);
    });
    (fixture, edits)
}

fn bar_of<'a>(
    character: &'a CharacterValues,
    paragraph: &'a ParagraphValues,
    families: &'a [String],
    styles: &'a [String],
    target: TextOrientation,
    has_text_target: bool,
) -> TypeBar<'a> {
    let bar = TypeBar::new(character, paragraph, families, styles).orientation(target);
    if has_text_target { bar } else { bar.can_orient(false) }
}

/// The toggle's access node: the bar names it, so the greyed node is the greyed state a reader hears.
fn toggle(fixture: &mut Fixture) -> craft_ui::testing::Target {
    fixture.idle(4);
    fixture.by_label("Toggle text orientation").expect("the bar shows the orientation toggle")
}

/// A host without a text layer greys the toggle, and its click changes nothing.
#[trial]
fn a_bar_without_a_text_target_greys_the_toggle_and_its_click_changes_nothing() {
    let (mut fixture, edits) = bar(TextOrientation::Horizontal, false);
    let target = toggle(&mut fixture);
    assert!(fixture.tree().is_disabled_key(target.node), "the toggle is greyed when the host has no text target");
    fixture.click(&target).idle(4);
    assert!(orientations(&edits).is_empty(), "a click on the greyed toggle asks for no orientation: {:?}", changes(&edits));
}

/// A host that says nothing keeps the clickable toggle it always had, and its click still converts.
#[trial]
fn the_bar_of_a_host_that_says_nothing_keeps_the_toggle_clickable() {
    let (mut fixture, edits) = bar(TextOrientation::Horizontal, true);
    let target = toggle(&mut fixture);
    assert!(!fixture.tree().is_disabled_key(target.node), "a host that says nothing keeps the toggle live");
    fixture.click(&target).idle(4);
    assert_eq!(orientations(&edits), vec![TypeBarChange::Orientation(TextOrientation::Vertical)], "its click asks for the other orientation");
}

/// The toggle of a vertical target is greyed by the same word and takes no click.
#[trial]
fn a_vertical_target_is_greyed_by_the_same_word() {
    let (mut fixture, edits) = bar(TextOrientation::Vertical, false);
    let target = toggle(&mut fixture);
    assert!(fixture.tree().is_disabled_key(target.node), "the vertical bar is greyed by the same word");
    fixture.click(&target).idle(4);
    assert!(orientations(&edits).is_empty(), "the greyed vertical toggle asks for nothing: {:?}", changes(&edits));
}

/// What the next frame paints in `well`: the colours of the question marks centred inside it, and whether a white fill
/// covers its middle while staying inside it (to a point of slack). The Character panel's trials read their well with it.
pub(crate) fn well_face(fixture: &mut Fixture, well: egui::Rect) -> (Vec<egui::Color32>, bool) {
    let white = egui::Color32::from(Srgba::WHITE);
    let shapes = fixture.frame_shapes();
    let marks = shapes
        .iter()
        .filter_map(|shape| match shape {
            egui::Shape::Text(text)
                if text.galley.text() == "?" && well.contains(egui::Rect::from_min_size(text.pos, text.galley.size()).center()) =>
            {
                text.galley.job.sections.first().map(|section| section.format.color)
            }
            _ => None,
        })
        .collect();
    let on_white = shapes.iter().any(|shape| {
        matches!(shape, egui::Shape::Rect(rect)
            if rect.fill == white && rect.rect.contains(well.center()) && well.expand(1.0).contains_rect(rect.rect))
    });
    (marks, on_white)
}

/// The bar over `color` whose well shows `mark` for a mixed colour (`None`: the bar's default), collecting the colour
/// requests the well files. In a dark theme, whose sunken well is not white, so a white face can only come from the mark.
fn marked_bar(color: Option<Rgba>, mark: Option<MixedMark>) -> (Fixture, Rc<RefCell<Vec<ColorRequest>>>) {
    let asked = Rc::new(RefCell::new(Vec::new()));
    let sink = asked.clone();
    let mut fixture = Fixture::new(move |ui| {
        let character = CharacterValues { color, ..CharacterValues::default() };
        let (paragraph, families, styles) = (ParagraphValues::default(), Vec::<String>::new(), Vec::<String>::new());
        let bar = TypeBar::new(&character, &paragraph, &families, &styles);
        let bar = match mark {
            Some(mark) => bar.mixed_mark(mark),
            None => bar,
        };
        if let Some(request) = bar.show(ui).requests.take_color() {
            sink.borrow_mut().push(request);
        }
    });
    fixture.theme(Mode::Dark, Contrast::Standard);
    (fixture, asked)
}

/// A mixed colour with the host's `QuestionOnWhite` shows a black question mark on a white well, with at least 3:1,
/// while the well still reads "Mixed" and its click still files one request with no colour. A bar that names no mark
/// keeps the shared mixed well, which shows no question mark.
#[trial]
fn a_mixed_well_named_the_question_on_white_is_a_black_mark_on_white() {
    let (mut fixture, _) = marked_bar(None, None);
    let plain = well(&mut fixture);
    let (marks, on_white) = well_face(&mut fixture, plain.rect);
    assert!(marks.is_empty() && !on_white, "a bar that names no mark keeps the shared mixed well: {marks:?}");

    let (mut fixture, asked) = marked_bar(None, Some(MixedMark::QuestionOnWhite));
    let target = well(&mut fixture);
    assert_eq!(fixture.tree().value_of(target.node), Some("Mixed"), "the marked well still reads Mixed");
    let (marks, on_white) = well_face(&mut fixture, target.rect);
    assert_eq!(marks, vec![egui::Color32::from(Srgba::BLACK)], "one question mark, in black, inside the well");
    assert!(on_white, "the well under the mark is white");
    let ratio = craft_theme::contrast_ratio(Rgba::from(marks[0]), Rgba::from(egui::Color32::from(Srgba::WHITE)));
    assert!(ratio >= 3.0, "the mark has 3:1 on its well: {ratio}");
    fixture.click(&target).idle(4);
    let asked = asked.borrow();
    assert_eq!(asked.len(), 1, "its click files one request");
    assert_eq!(asked[0].color, None, "and the request carries no colour, as a mixed well's does");
}

/// A single colour keeps its colour well whatever mark the host names for a mixed one: it names its colour and shows no
/// question mark and no white face.
#[trial]
fn a_single_colour_keeps_its_well_under_the_question_on_white() {
    let (mut fixture, _) = marked_bar(Some(INK), Some(MixedMark::QuestionOnWhite));
    let target = well(&mut fixture);
    let shown = fixture.tree().value_of(target.node).unwrap_or_default().to_string();
    assert!(shown.starts_with('#') && shown.len() == 7, "the well names its colour: {shown}");
    let (marks, on_white) = well_face(&mut fixture, target.rect);
    assert!(marks.is_empty(), "a single colour shows no question mark: {marks:?}");
    assert!(!on_white, "and no white face");
}
