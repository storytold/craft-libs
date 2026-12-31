//! The reset dot of a text control: a number field with a reset value shows the dot in its field's label while its
//! value differs, and the dot's tooltip names the default as the field words it. A stacked slider field shows the dot
//! after its own caption.

use craft_behavior::{PartKey, Proposal};
use craft_i18n::Direction;
use craft_ui::contract::tooltip::DELAY;
use craft_ui::contract::{Bind, Props as _, Role, Show as _, ShowContainer as _, SideLabel, Sizing};
use craft_ui::form::{Field, SliderField};
use craft_ui::runtime::memory::sub;
use craft_ui::testing::pointer::moved;
use craft_ui::testing::{Fixture, trial};
use craft_ui::text::NumberField;
use egui::{Id, Pos2, Rect};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// The label leaf's reset dot.
const DOT: PartKey = PartKey::new("reset");

fn texts(fixture: &Fixture) -> Vec<String> {
    fixture.texts().iter().map(|run| run.text.clone()).collect()
}

#[trial]
fn a_text_field_with_a_reset_value_shows_the_dot_and_its_tooltip_names_the_default() {
    let value = Rc::new(RefCell::new(Some(40.0_f64)));
    let field = Rc::new(Cell::new(Id::NULL));
    let (bound, seen) = (Rc::clone(&value), Rc::clone(&field));
    let mut fixture = Fixture::new(move |ui| {
        let mut value = bound.borrow_mut();
        let shown = Field::new("Opacity").side(SideLabel::new().reset_dot(true)).id_salt("reset").show(ui, |ui, _| {
            NumberField::new("Opacity", Bind::bound(&mut *value).reset(Some(25.0))).show(ui);
        });
        seen.set(shown.id);
    });
    fixture.settle();
    let label = sub(field.get(), "label");
    let dot = fixture.part_rect(label, DOT).unwrap_or_else(|| panic!("a value away from its reset value shows the dot"));
    let before = texts(&fixture);
    fixture.frame(vec![moved(dot.center())]);
    fixture.advance(DELAY);
    fixture.settle();
    let tips: Vec<String> = texts(&fixture).into_iter().filter(|text| !before.contains(text)).collect();
    fixture.frame(vec![moved(Pos2::ZERO)]);
    fixture.settle();
    fixture.click_at(dot.center());
    fixture.settle();
    assert_eq!(*value.borrow(), Some(25.0), "a click on the dot resets the value");
    // The field's own text for the reset value: what it shows now that it did not show at 40.
    let shown: Vec<String> = texts(&fixture).into_iter().filter(|text| !before.contains(text) && !tips.contains(text)).collect();
    let default = shown.first().unwrap_or_else(|| panic!("the field shows its reset value"));
    assert!(
        tips.iter().any(|tip| tip != default && tip.contains(default.as_str())),
        "the dot's tooltip names the default as the field shows it ({default:?}): {tips:?}"
    );
}

/// The mark, a ring at the reset value and a dot away from it, stands at least `space.gap.inline` past the colon.
#[trial]
fn the_mark_stands_off_the_colon_in_both_directions() {
    for direction in [Direction::Ltr, Direction::Rtl] {
        for value in [25.0, 40.0] {
            let field = Rc::new(Cell::new(Id::NULL));
            let seen = Rc::clone(&field);
            let mut fixture = Fixture::new(move |ui| {
                let shown = Field::new("Opacity").side(SideLabel::new().reset_dot(true)).id_salt("reset").show(ui, |ui, _| {
                    NumberField::new("Opacity", Bind::given(Some(value)).reset(Some(25.0))).show(ui);
                });
                seen.set(shown.id);
            });
            fixture.direction(direction).settle();
            let case = format!("{direction:?} at {value}");
            let label = fixture.node_of(sub(field.get(), "label")).unwrap_or_else(|| panic!("{case}: the label's node")).rect;
            let gap = craft_ui::style::StyleCx::with_root(fixture.ctx(), |cx| cx.tokens.space.gap.inline);
            let mark = fixture.frame_shapes().into_iter().find_map(|shape| match shape {
                egui::Shape::Circle(circle) if label.contains(circle.center) => Some(circle),
                _ => None,
            });
            let mark = mark.unwrap_or_else(|| panic!("{case}: the label paints its mark"));
            let colon = fixture.texts().iter().find(|run| run.text.trim() == ":").unwrap_or_else(|| panic!("{case}: the label ends in a colon"));
            let apart =
                if direction.is_rtl() { colon.rect.left() - (mark.center.x + mark.radius) } else { mark.center.x - mark.radius - colon.rect.right() };
            assert!(apart >= gap, "{case}: the mark is {apart} past the colon, less than {gap}");
        }
    }
}

/// A stacked slider field that asks for the reset dot shows its mark between its caption and its number field, and a
/// click on the dot resets the value. One that does not ask shows no mark.
#[trial]
fn a_stacked_slider_fields_dot_stands_after_its_caption_and_resets_the_value() {
    for direction in [Direction::Ltr, Direction::Rtl] {
        for asked in [false, true] {
            let case = format!("{direction:?}, asked {asked}");
            let value = Rc::new(Cell::new(40.0_f64));
            let bound = Rc::clone(&value);
            let mut fixture = Fixture::new(move |ui| {
                let mut value = bound.get();
                SliderField::new("Opacity", Bind::bound(&mut value).reset(25.0), 0.0..=100.0).reset_dot(asked).show(ui);
                bound.set(value);
            });
            fixture.direction(direction).settle();
            let caption = fixture.texts().iter().find(|run| run.text == "Opacity").map(|run| run.rect);
            let caption = caption.unwrap_or_else(|| panic!("{case}: the caption"));
            let field = fixture.by_role(Role::SPIN_BUTTON).into_iter().next().unwrap_or_else(|| panic!("{case}: the number field")).rect;
            // The slider's round thumb is on the line below.
            let mark = fixture.frame_shapes().into_iter().find_map(|shape| match shape {
                egui::Shape::Circle(circle) if caption.y_range().contains(circle.center.y) => Some(circle),
                _ => None,
            });
            assert_eq!(mark.is_some(), asked, "{case}: the caption line paints the mark only when asked");
            let Some(mark) = mark else { continue };
            let (after, before) = if direction.is_rtl() {
                (caption.left() - (mark.center.x + mark.radius), mark.center.x - mark.radius - field.right())
            } else {
                (mark.center.x - mark.radius - caption.right(), field.left() - (mark.center.x + mark.radius))
            };
            let gap = craft_ui::style::StyleCx::with_root(fixture.ctx(), |cx| cx.tokens.space.gap.inline);
            assert!(after >= gap && before > 0.0, "{case}: the mark is {after} past the caption and {before} before the number field");
            fixture.click_at(mark.center);
            fixture.settle();
            assert_eq!(value.get(), 25.0, "{case}: a click on the dot resets the value");
        }
    }
}

/// A stacked slider field that is read-only, or blank while disabled, shows no reset dot and keeps no room for one; a
/// disabled one that shows its value keeps the mark.
#[trial]
fn a_stacked_slider_field_without_a_value_to_reset_has_no_dot() {
    let field = |asked: bool| {
        let bind = Bind::given(40.0).reset(25.0);
        SliderField::new("Opacity of the shadow under the selected objects", bind, 0.0..=100.0).reset_dot(asked)
    };
    for (case, state, marked) in
        [("read-only", (true, true, false), false), ("blank", (false, false, true), false), ("disabled", (false, false, false), true)]
    {
        let (enabled, read_only, blank) = state;
        let widths = Rc::new(Cell::new((0.0_f32, 0.0_f32)));
        let seen = Rc::clone(&widths);
        let mut fixture = Fixture::new(move |ui| {
            let shown = |asked: bool| {
                let field = field(asked).enabled(enabled).read_only(read_only);
                if blank { field.blank_when_disabled() } else { field }
            };
            seen.set((shown(false).measure_in(ui, Proposal::Min).x, shown(true).measure_in(ui, Proposal::Min).x));
            shown(true).show(ui);
        });
        fixture.settle();
        let caption = fixture.texts().iter().find(|run| run.text.starts_with("Opacity")).map(|run| run.rect);
        let caption = caption.unwrap_or_else(|| panic!("{case}: the caption"));
        let mark = fixture.frame_shapes().into_iter().any(|shape| match shape {
            egui::Shape::Circle(circle) => caption.y_range().contains(circle.center.y),
            _ => false,
        });
        assert_eq!(mark, marked, "{case}: the caption line's mark");
        let (plain, dotted) = widths.get();
        assert_eq!(dotted > plain, marked, "{case}: the least width is {plain} without the dot and {dotted} with it");
    }
}

/// The least width of a stacked slider field holds its caption, its reset dot and its number cell, so the caption is not
/// cut at that width, also where the number field is sized to its content.
#[trial]
fn a_stacked_slider_fields_least_width_holds_its_caption_and_dot() {
    // The caption, not the slider under it, sets the least width.
    const NAME: &str = "Opacity of the shadow under the selected objects";
    for sizing in [None, Some(Sizing::Content)] {
        let mut fixture = Fixture::new(move |ui| {
            let field = || {
                let field = SliderField::new(NAME, Bind::given(40.0).reset(25.0), 0.0..=100.0).reset_dot(true);
                match sizing {
                    Some(sizing) => field.field_sizing(sizing),
                    None => field,
                }
            };
            let least = field().measure_in(ui, Proposal::Min);
            field().show_at(ui, Rect::from_min_size(ui.max_rect().min, least));
        });
        fixture.settle();
        let elided = fixture.texts().iter().find(|run| run.text == NAME).map(|run| run.elided);
        assert_eq!(elided, Some(false), "the caption stands whole at the least width, with a number field sized {sizing:?}");
    }
}
