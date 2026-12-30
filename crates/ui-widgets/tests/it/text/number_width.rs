//! A number field is sized by the shaped width of the widest value it shows, not by the longest text.

use craft_ui::contract::{Bind, Props as _, Show as _, Sizing};
use craft_ui::testing::{Fixture, trial};
use craft_ui::text::{NumberFace, NumberField, NumberLook, StepArrows};
use egui::{Event, Rect};
use std::cell::Cell;
use std::rc::Rc;

/// Rounding room for comparing laid-out edges.
const SLACK: f32 = 0.5;

/// The ends of a range whose two texts are the same length and different widths: the inline look sets the number in
/// the proportional face, where "1" is narrower than "0", so "100" is wider than "111".
const LOW: f64 = 100.0;
const HIGH: f64 = 111.0;

/// The widths of three content-sized fields in the inline look: one over the range showing its low end, and one over
/// no range for each end, which is sized by that value alone.
fn widths() -> [f32; 3] {
    let shown = Rc::new(Cell::new([0.0; 3]));
    let seen = shown.clone();
    let mut fixture = Fixture::new(move |ui| {
        let width = |ui: &mut egui::Ui, value: Option<f64>, ranged: bool, salt: &'static str| {
            let mut field = NumberField::new("N", Bind::given(value)).fixed_decimals(0).sizing(Sizing::Content).id_salt(salt);
            if ranged {
                field = field.range(LOW..=HIGH);
            }
            field.show(ui).response.rect.width()
        };
        seen.set([width(ui, Some(LOW), true, "range"), width(ui, Some(LOW), false, "low"), width(ui, Some(HIGH), false, "high")]);
    });
    fixture.root_value(NumberLook::Inline);
    fixture.settle();
    shown.get()
}

/// A field over a range is as wide as the widest value the range can show, measured in the face it paints. Both ends
/// of this range are three characters long, so a field sized by the longest text is sized by only one of them: "100"
/// and "111" set at different widths in the proportional label face, and the field over the range keeps the narrower
/// one's room, so its text is clipped whenever it shows the wider value. The fields over no range are sized by their
/// own value alone, which gives the room each end needs; the field over the range must find at least that much.
///
/// Without the fix `Ruled::sample` keeps whichever candidate `NumberCodec::widest` counts longest, which for two ends
/// of three characters is the last of them, "111": the first assertion passes and the second fails.
#[trial]
fn a_range_is_sized_by_the_shaped_width_of_every_value_it_shows() {
    let [ranged, low, high] = widths();
    assert!(low > high + 1.0, "the label face sets 100 wider than 111: {low} against {high}");
    assert!(ranged + 0.5 >= low, "the range is as wide as its wider end: {ranged} against {low}");
    assert!(ranged + 0.5 >= high, "the range is as wide as its other end: {ranged} against {high}");
}

/// What a split-fraction field over a tempo range shows under `look`: each field's rect, the room its step arrows
/// take in the field showing the widest value, and the runs the frame painted.
struct SplitSeen {
    widest: Rect,
    narrowest: Rect,
    arrows: Rect,
    /// Each painted run's text, rect and whether it was cut.
    texts: Vec<(String, Rect, bool)>,
}

fn split_fields(look: NumberLook) -> SplitSeen {
    let shown = Rc::new(Cell::new((Rect::NOTHING, Rect::NOTHING, egui::Id::NULL)));
    let seen = shown.clone();
    let mut fixture = Fixture::new(move |ui| {
        let field = |ui: &mut egui::Ui, value: f64, salt: &'static str| {
            NumberField::new("Tempo", Bind::given(Some(value)))
                .face(NumberFace::SplitFraction)
                .range(20.0..=999.999)
                .fixed_decimals(3)
                .step_arrows(StepArrows::Trailing)
                .sizing(Sizing::Content)
                .id_salt(salt)
                .show(ui)
                .response
                .clone()
        };
        let widest = field(ui, 999.999, "widest");
        let narrowest = field(ui, 20.0, "narrowest");
        seen.set((widest.rect, narrowest.rect, widest.id));
    });
    fixture.root_value(look);
    fixture.settle();
    let (widest, narrowest, id) = shown.get();
    let up = fixture.part_rect(id, NumberField::STEP_UP).expect("the up step arrow");
    let down = fixture.part_rect(id, NumberField::STEP_DOWN).expect("the down step arrow");
    let texts = fixture.texts().iter().map(|run| (run.text.clone(), run.rect, run.elided)).collect();
    SplitSeen { widest, narrowest, arrows: up.union(down), texts }
}

/// The split face sets the whole part large and the fraction small, so the plain text's width is not the room it
/// needs: a field measured from one run in one face clips the fraction or runs it under the step arrows. Both runs of
/// the range's widest value stand inside the field and clear of its arrows, uncut, and a field showing the narrow end
/// keeps the same room, under every number look.
#[trial]
fn a_split_fraction_field_holds_the_widest_value_clear_of_its_arrows() {
    for look in [NumberLook::Centred, NumberLook::Inline, NumberLook::Plain] {
        let seen = split_fields(look);
        let run = |text: &str| seen.texts.iter().find(|run| run.0 == text).unwrap_or_else(|| panic!("{look:?}: no run {text:?}"));
        let (whole, fraction) = (run("999"), run(".999"));
        assert!(fraction.1.left() + SLACK >= whole.1.right(), "{look:?}: the fraction follows the whole part");
        for (text, rect, elided) in [whole, fraction] {
            assert!(!elided, "{look:?}: {text:?} was cut");
            assert!(rect.left() + SLACK >= seen.widest.left(), "{look:?}: {text:?} starts outside its field");
            assert!(rect.right() <= seen.arrows.left() + SLACK, "{look:?}: {text:?} runs under the step arrows");
        }
        assert!(seen.narrowest.width() + SLACK >= seen.widest.width(), "{look:?}: the narrow end's field is narrower than the range's widest value");
    }
}

/// The widths of content-sized fields over a range: one with a format that writes a long text for the high end only,
/// one with no format, and one with no range sized by the long text alone.
fn formatted_widths() -> [f32; 3] {
    let shown = Rc::new(Cell::new([0.0; 3]));
    let seen = shown.clone();
    let mut fixture = Fixture::new(move |ui| {
        let width = |ui: &mut egui::Ui, value: f64, ranged: bool, formatted: bool, salt: &'static str| {
            let mut field = NumberField::new("Rate", Bind::given(Some(value))).fixed_decimals(0).sizing(Sizing::Content).id_salt(salt);
            if ranged {
                field = field.range(1.0..=4.0);
            }
            if formatted {
                field = field.format(|value| if value >= 4.0 { "Every incoming sample".to_owned() } else { format!("{value}") });
            }
            field.show(ui).response.rect.width()
        };
        seen.set([width(ui, 1.0, true, true, "formatted"), width(ui, 1.0, true, false, "plain"), width(ui, 4.0, false, true, "alone")]);
    });
    fixture.settle();
    shown.get()
}

/// A format writes the whole shown text, so a range is sized by the format's text at both ends, not the digits: the
/// field showing its low end makes room for the long text of its high end, as wide as a field sized by that text
/// alone, and wider than the same range with no format.
#[trial]
fn a_formatted_range_is_sized_by_the_text_of_both_ends() {
    let [formatted, plain, alone] = formatted_widths();
    assert!(formatted + SLACK >= alone, "the range holds the format's text of its high end: {formatted} against {alone}");
    assert!(formatted > plain + SLACK, "the format's text sizes the range, not its digits: {formatted} against {plain}");
}

/// A field that takes two typed decimals and shows up to twelve is sized for the twelve: over a range it is as wide as a
/// field sized by such a value alone.
#[trial]
fn a_range_is_sized_for_the_decimals_shown_past_the_typed_ones() {
    let seen = Rc::new(Cell::new([0.0; 2]));
    let shown = seen.clone();
    let mut fixture = Fixture::new(move |ui| {
        let width = |ui: &mut egui::Ui, ranged: bool, salt: &'static str| {
            let field = NumberField::new("N", Bind::given(Some(0.999999999999)))
                .typing_decimals(2)
                .display_max_decimals(12)
                .sizing(Sizing::Content)
                .id_salt(salt);
            let field = if ranged { field.range(0.0..=1.0) } else { field };
            field.show(ui).response.rect.width()
        };
        shown.set([width(ui, true, "range"), width(ui, false, "alone")]);
    });
    fixture.settle();
    let [ranged, alone] = seen.get();
    assert!(ranged + SLACK >= alone, "the range holds twelve decimals: {ranged} against {alone}");
}

/// Widening a readout must leave the larger digits at the reading end in either direction.
#[trial]
fn a_readout_can_hold_a_wider_target_with_a_larger_value_at_the_reading_end() {
    use craft_i18n::Direction;
    use craft_ui::contract::LeastWidth;
    use craft_ui::primitives::HAlign;
    use craft_ui::style::TypeRole;
    for direction in [Direction::Ltr, Direction::Rtl] {
        let mut fixture = Fixture::new(|ui| {
            let field = |name: &'static str| {
                NumberField::new(name, Bind::given(Some(17.0)))
                    .id_salt(name)
                    .face(NumberFace::Readout)
                    .fixed_decimals(0)
                    .range(0.0..=99.0)
                    .sizing(Sizing::Content)
            };
            field("Default").show(ui);
            field("Route").readout_role(TypeRole::Title).readout_align(HAlign::End).least_width(LeastWidth::Points(64)).show(ui);
        });
        fixture.direction(direction).settle();
        let plain = fixture.by_label("Default").expect("the ordinary readout").rect;
        let wide = fixture.by_label("Route").expect("the wider readout").rect;
        let value = |area: Rect| fixture.texts().iter().find(|run| run.text == "17" && area.contains_rect(run.rect)).expect("the whole value").rect;
        assert!(wide.width() > plain.width() && value(wide).height() > value(plain).height());
        let digits = value(wide);
        let (left, right) = (digits.left() - wide.left(), wide.right() - digits.right());
        assert!(if direction == Direction::Ltr { left > right } else { right > left });
    }
}

/// Extra digits fit inside the cell at rest and stay available when editing.
#[trial]
fn extra_display_places_keep_the_padding_and_the_edit_value() {
    use craft_theme::{Contrast, Mode};
    use craft_ui::testing::style::tokens;
    let padding = tokens(Mode::Light, Contrast::Standard).space.pad.control;
    for (value, extra) in [(12.345678912_f64, true), (0.00025, false)] {
        let field = Rc::new(Cell::new((egui::Id::NULL, Rect::NOTHING)));
        let seen = field.clone();
        let stored = Rc::new(Cell::new(Some(value)));
        let saved = stored.clone();
        let mut fixture = Fixture::new(move |ui| {
            let mut scale = saved.get();
            let out = NumberField::new("Scale", Bind::bound(&mut scale)).display_max_decimals(9).fit_display_decimals(true).id_salt("scale").show(ui);
            seen.set((out.response.id, out.response.rect));
            saved.set(scale);
        });
        fixture.theme(Mode::Light, Contrast::Standard).root_value(NumberLook::Plain);
        fixture.settle();
        let (id, rect) = field.get();
        let visible = fixture.texts().iter().find(|run| run.text.contains('.')).expect("the scale");
        let full = value.to_string();
        assert_eq!(fixture.tree().value(id), Some(visible.text.as_str()), "the text matches the visible reading");
        assert_eq!(fixture.tree().numeric(id).and_then(|n| n.value), Some(value), "the numeric value keeps every place");
        if extra {
            assert!(visible.text.starts_with("12.34") && visible.text != full, "the fitted reading: {}", visible.text);
        } else {
            assert_eq!(visible.text, full, "keep significant places on a small scale");
        }
        assert!(rect.shrink2(egui::vec2(padding - SLACK, 0.0)).contains_rect(visible.rect), "the reading {:?} in {rect:?}", visible.rect);
        fixture.key(egui::Key::Tab, egui::Modifiers::NONE);
        fixture.settle();
        assert_eq!(fixture.tree().value(id), Some(full.as_str()), "editing reveals the full draft");
        assert!(fixture.texts().iter().any(|r| r.text == full), "editing reveals {full}");
        fixture.key(egui::Key::Enter, egui::Modifiers::NONE);
        fixture.settle();
        assert_eq!(stored.get(), Some(value), "accepting the edit keeps the number");
    }
}

/// A binary value at the decimal half step may format to zero even when the scaled product is exactly 0.5.
#[trial]
fn fitting_extra_places_does_not_turn_a_tiny_reading_into_zero() {
    for value in [5e-8_f64, -5e-8] {
        let mut fixture = Fixture::new(move |ui| {
            NumberField::new("Scale", Bind::given(Some(value))).display_max_decimals(9).fit_display_decimals(true).show(ui);
        });
        fixture.root_value(NumberLook::Plain);
        fixture.settle();
        let full = value.to_string();
        assert!(fixture.texts().iter().any(|run| run.text == full), "keep {full} visible even in a narrow cell");
    }
}

/// A value too long for the cell even at the regular precision rests at that precision, the option's lower limit, not
/// at every extra place.
#[trial]
fn fitting_extra_places_stops_at_the_regular_precision_when_nothing_fits() {
    let mut fixture = Fixture::new(move |ui| {
        NumberField::new("Scale", Bind::given(Some(1234567.123456789_f64))).display_max_decimals(9).fit_display_decimals(true).show(ui);
    });
    fixture.root_value(NumberLook::Plain);
    fixture.settle();
    assert!(fixture.texts().iter().any(|run| run.text == "1234567.123"), "the regular-precision reading at rest: {:?}", fixture.texts());
}

/// A reading that formats as `0.00000001` at eight places fits a cell that has no room for the full `0.000000005`: the
/// half step is only a zero for the codec when it rounds the stored binary value down, and this one rounds up.
#[trial]
fn fitting_extra_places_keeps_a_nonzero_reading_that_fits() {
    use craft_ui::contract::LeastWidth;
    let mut fixture = Fixture::new(move |ui| {
        NumberField::new("Scale", Bind::given(Some(5e-9_f64)))
            .display_max_decimals(9)
            .fit_display_decimals(true)
            .least_width(LeastWidth::Points(80))
            .show(ui);
    });
    fixture.root_value(NumberLook::Plain);
    fixture.settle();
    assert!(fixture.texts().iter().any(|run| run.text == "0.00000001"), "the eight-place reading fits: {:?}", fixture.texts());
}

/// A reading that fits once the gap beside the step arrows is gone keeps all its places: the arrows' gap is no reason to
/// round it, as the field's own layout drops it before it takes any padding.
#[trial]
fn fitting_extra_places_waits_for_the_gap_beside_the_step_arrows_to_go() {
    use craft_ui::contract::LeastWidth;
    let value = 1.23456789_f64;
    let mut fixture = Fixture::new(move |ui| {
        NumberField::new("Scale", Bind::given(Some(value)))
            .display_max_decimals(8)
            .fit_display_decimals(true)
            .step_arrows(StepArrows::Trailing)
            .least_width(LeastWidth::Points(90))
            .show(ui);
    });
    fixture.root_value(NumberLook::Plain);
    fixture.settle();
    let full = value.to_string();
    assert!(fixture.texts().iter().any(|run| run.text == full), "the whole reading shows beside the arrows: {:?}", fixture.texts());
}

/// A focused field keeps the width calculation of an unfitted one: its full text is painted whole inside the field, where
/// the layout takes the padding the text needs, though its reading at rest was rounded to fit.
#[trial]
fn a_focused_field_is_not_narrowed_to_the_fitted_reading() {
    let value = 1.23456789_f64;
    let mut fixture = Fixture::new(move |ui| {
        NumberField::new("Scale", Bind::given(Some(value))).display_max_decimals(8).fit_display_decimals(true).id_salt("scale").show(ui);
    });
    fixture.root_value(NumberLook::Plain);
    fixture.settle();
    let full = value.to_string();
    assert!(fixture.texts().iter().all(|run| run.text != full), "the reading at rest is rounded to fit");
    fixture.key(egui::Key::Tab, egui::Modifiers::NONE);
    fixture.settle();
    let run = fixture.texts().iter().find(|run| run.text == full).expect("the full text while editing");
    assert!(!run.elided, "the full text is not cut");
    assert!(run.clip.expand(SLACK).contains_rect(run.rect), "the full text {:?} is painted whole inside its clip {:?}", run.rect, run.clip);
}

/// Selecting the whole fitted reading through AccessKit selects the whole number, in either direction, so replacing it
/// leaves none of the digits the reading left out ("7", not "7123").
#[trial]
fn replacing_the_whole_fitted_reading_replaces_the_whole_number() {
    use egui::accesskit::{Action, ActionData, ActionRequest, NodeId, Role, TextPosition, TextSelection, TreeId};
    let value = 12.345678123_f64;
    for backwards in [false, true] {
        let stored = Rc::new(Cell::new(Some(value)));
        let saved = stored.clone();
        let mut fixture = Fixture::new(move |ui| {
            let mut scale = saved.get();
            NumberField::new("Scale", Bind::bound(&mut scale)).display_max_decimals(9).fit_display_decimals(true).id_salt("scale").show(ui);
            saved.set(scale);
        });
        fixture.root_value(NumberLook::Plain);
        fixture.settle();
        let field = fixture.by_label("Scale").expect("the field");
        let reading = fixture.tree().value_of(field.node).expect("the reading").to_owned();
        let full = value.to_string();
        assert!(reading != full && full.starts_with(&reading), "the reading {reading:?} leaves out digits of {full:?}");
        let target = NodeId(field.node.raw());
        let run = {
            let tree = fixture.tree();
            let nodes = &tree.update().nodes;
            let node = |id: NodeId| nodes.iter().find(|(at, _)| *at == id).map(|(_, node)| node);
            let children = node(target).expect("the field's node").children();
            children.iter().copied().find(|id| node(*id).is_some_and(|node| node.role() == Role::TextRun)).expect("a text run")
        };
        let end = reading.chars().count();
        let (anchor, focus) = if backwards { (end, 0) } else { (0, end) };
        let position = |character_index| TextPosition { node: run, character_index };
        let selection = TextSelection { anchor: position(anchor), focus: position(focus) };
        let request =
            |action, data| Event::AccessKitActionRequest(ActionRequest { action, target_tree: TreeId::ROOT, target_node: target, data: Some(data) });
        fixture
            .frame(vec![
                request(Action::SetTextSelection, ActionData::SetTextSelection(selection)),
                request(Action::ReplaceSelectedText, ActionData::Value("7".into())),
            ])
            .settle();
        assert_eq!(stored.get(), Some(7.0), "the whole reading was replaced (backwards: {backwards})");
    }
}

/// The edit menu holds the field as focus does, though the menu has the focus: the full number it shows is painted whole
/// inside the field, and the reading is rounded to fit again once the menu has closed.
#[trial]
fn an_open_edit_menu_does_not_narrow_the_field_to_the_fitted_reading() {
    use craft_ui::testing::pointer;
    let value = 1.23456789_f64;
    let field = Rc::new(Cell::new(Rect::NOTHING));
    let seen = field.clone();
    let mut fixture = Fixture::new(move |ui| {
        let out = NumberField::new("Scale", Bind::given(Some(value))).display_max_decimals(8).fit_display_decimals(true).id_salt("scale").show(ui);
        seen.set(out.response.rect);
        NumberField::new("Next", Bind::given(Some(1.0_f64))).id_salt("next").show(ui);
    });
    fixture.root_value(NumberLook::Plain);
    fixture.settle();
    let full = value.to_string();
    let at = field.get().center();
    fixture.frame(vec![pointer::moved(at)]);
    fixture.frame(vec![pointer::secondary(at, true)]);
    fixture.frame(vec![pointer::secondary(at, false)]);
    fixture.settle();
    assert!(fixture.by_label("Select All").is_some(), "the edit menu is open");
    let run = fixture.texts().iter().find(|run| run.text == full).expect("the full text under the menu");
    assert!(!run.elided, "the full text is not cut");
    assert!(run.clip.expand(SLACK).contains_rect(run.rect), "the full text {:?} is painted whole inside its clip {:?}", run.rect, run.clip);
    // Escape closes the menu and gives the focus back to the field; Tab then leaves it for the next one.
    fixture.key(egui::Key::Escape, egui::Modifiers::NONE);
    fixture.settle();
    fixture.key(egui::Key::Tab, egui::Modifiers::NONE);
    fixture.settle();
    assert!(fixture.texts().iter().all(|run| run.text != full), "the reading is rounded to fit again: {:?}", fixture.texts());
}

/// A digit in the unit is no digit of the number: a nonzero value beside "m2" never shrinks to "0 m2".
#[trial]
fn fitting_extra_places_does_not_count_the_digits_of_the_unit() {
    use craft_ui::contract::LeastWidth;
    for value in [1e-8_f64, -1e-8] {
        let mut fixture = Fixture::new(move |ui| {
            NumberField::new("Area", Bind::given(Some(value)))
                .unit("m2")
                .display_max_decimals(9)
                .fit_display_decimals(true)
                .least_width(LeastWidth::Points(60))
                .show(ui);
        });
        fixture.root_value(NumberLook::Plain);
        fixture.settle();
        let reading = format!("{value} m2");
        assert!(fixture.texts().iter().any(|run| run.text == reading), "keep {reading}: {:?}", fixture.texts());
    }
}

/// A caret that AccessKit puts in an empty reading selects nothing: text inserted there goes after the number, as after
/// any caret at the end of the reading, and does not replace it.
#[trial]
fn a_caret_in_an_empty_reading_does_not_select_the_number() {
    use egui::accesskit::{Action, ActionData, ActionRequest, NodeId, Role, TextPosition, TextSelection, TreeId};
    let stored = Rc::new(Cell::new(Some(12.0_f64)));
    let saved = stored.clone();
    let mut fixture = Fixture::new(move |ui| {
        let mut count = saved.get();
        NumberField::new("Count", Bind::bound(&mut count)).format(|_| String::new()).id_salt("count").show(ui);
        saved.set(count);
    });
    fixture.settle();
    let field = fixture.by_label("Count").expect("the field");
    let target = NodeId(field.node.raw());
    let run = {
        let tree = fixture.tree();
        let nodes = &tree.update().nodes;
        let node = |id: NodeId| nodes.iter().find(|(at, _)| *at == id).map(|(_, node)| node);
        let children = node(target).expect("the field's node").children();
        children.iter().copied().find(|id| node(*id).is_some_and(|node| node.role() == Role::TextRun)).expect("a text run")
    };
    let caret = TextPosition { node: run, character_index: 0 };
    let selection = TextSelection { anchor: caret, focus: caret };
    let request =
        |action, data| Event::AccessKitActionRequest(ActionRequest { action, target_tree: TreeId::ROOT, target_node: target, data: Some(data) });
    fixture
        .frame(vec![
            request(Action::SetTextSelection, ActionData::SetTextSelection(selection)),
            request(Action::ReplaceSelectedText, ActionData::Value("7".into())),
        ])
        .settle();
    assert_eq!(stored.get(), Some(127.0), "the text went in after the number");
}
