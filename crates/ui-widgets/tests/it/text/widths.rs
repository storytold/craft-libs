//! A field takes the width of its control size: a small field, as an options bar shows it, is narrower than the same
//! field at the standard size, as a dialog shows it.

use craft_theme::ControlSize;
use craft_ui::contract::{Bind, Entry, Props as _, Show as _, ShowContainer as _};
use craft_ui::pickers::Select;
use craft_ui::testing::{Frames, trial};
use craft_ui::text::{NumberField, TextField};
use std::cell::Cell;

#[trial]
fn a_growing_text_takes_the_largest_role_that_fits() {
    use craft_ui::display::Text;
    use craft_ui::style::TypeRole;
    use craft_ui::testing::Fixture;
    use egui::{Rect, pos2, vec2};

    let mut fixture = Fixture::new(|ui| {
        let show = |ui: &mut egui::Ui, label, rect, grow| {
            let text = Text::new(label).role(TypeRole::Body).id_salt(label);
            let text = if grow { text.grow_to(TypeRole::Heading) } else { text };
            text.show_at(ui, rect);
        };
        show(ui, "base", Rect::from_min_size(pos2(0.0, 0.0), vec2(300.0, 100.0)), false);
        show(ui, "large", Rect::from_min_size(pos2(0.0, 110.0), vec2(300.0, 100.0)), true);
        show(ui, "short", Rect::from_min_size(pos2(0.0, 220.0), vec2(300.0, 1.0)), true);
        Text::new("cap").role(TypeRole::Heading).show_at(ui, Rect::from_min_size(pos2(0.0, 230.0), vec2(300.0, 100.0)));
    });
    fixture.settle();
    let height = |name| fixture.texts().iter().find(|text| text.text == name).expect("painted text").rect.height();
    assert!(height("large") > height("base"), "a larger room permits a larger role");
    assert!((height("short") - height("base")).abs() < 0.1, "a short room falls back to the original role");
    assert!(height("large") <= height("cap") + 0.1, "growth stops at the largest role");
}

/// The widths of a text field, a select and a number field shown at `size` in a wide row.
fn widths(size: ControlSize) -> [f32; 3] {
    let mut frames = Frames::new();
    let shown = Cell::new([0.0; 3]);
    let (mut text, mut number, mut picked) = (String::new(), Some(1.0), 1u8);
    let entries = [Entry::new(1u8, "One"), Entry::new(2u8, "Two")];
    frames.idle(3, |ui| {
        let text_width = TextField::new("Name", Bind::bound(&mut text)).size(size).id_salt("text").show(ui).response.rect.width();
        let select_width = Select::new("Pick", Bind::bound(&mut picked), &entries).size(size).id_salt("select").show(ui).response.rect.width();
        let number_width = NumberField::new("Size", Bind::bound(&mut number)).size(size).id_salt("number").show(ui).response.rect.width();
        shown.set([text_width, select_width, number_width]);
    });
    shown.get()
}

#[trial]
fn a_small_field_is_narrower_than_a_standard_one() {
    let (small, standard) = (widths(ControlSize::Sm), widths(ControlSize::Md));
    for (name, (small, standard)) in ["text field", "select", "number field"].into_iter().zip(small.into_iter().zip(standard)) {
        assert!(small > 0.0 && small < standard, "a small {name} is narrower than a standard one: {small} against {standard}");
    }
}

/// A field asked for a width in characters takes it over the field length: 48 characters are wider than the field
/// length, the width grows with the count, and `0` keeps the field length.
#[trial]
fn a_field_takes_the_width_of_the_characters_it_asks_for() {
    let mut frames = Frames::new();
    let shown = Cell::new([0.0; 4]);
    let mut text = String::from("CONFIDENTIAL");
    frames.idle(3, |ui| {
        let width = |ui: &mut egui::Ui, text: &mut String, salt: &str, chars: Option<u16>| {
            let field = TextField::new("Text", Bind::bound(text)).id_salt(salt);
            let field = match chars {
                Some(chars) => field.width_chars(chars),
                None => field,
            };
            field.show(ui).response.rect.width()
        };
        let plain = width(ui, &mut text, "plain", None);
        let zero = width(ui, &mut text, "zero", Some(0));
        let wide = width(ui, &mut text, "wide", Some(48));
        let wider = width(ui, &mut text, "wider", Some(64));
        shown.set([plain, zero, wide, wider]);
    });
    let [plain, zero, wide, wider] = shown.get();
    assert!((zero - plain).abs() < 0.01, "0 characters keep the field length: {zero} against {plain}");
    assert!(wide > plain, "48 characters are wider than the field length: {wide} against {plain}");
    assert!(wider > wide, "the width grows with the count: {wider} against {wide}");
}

/// A small number field with a pop-up slider shows "100%" whole before its chevron, and is no wider than its content
/// needs: under a number cell, the chevron and a quarter cell. A field over a long range keeps one cell.
#[trial]
fn a_small_percent_field_shows_its_value_whole_beside_the_chevron() {
    use craft_ui::contract::Role;
    use craft_ui::runtime::env::UnitKind;
    use std::rc::Rc;
    let widths = Rc::new(Cell::new([0.0; 3]));
    let seen = widths.clone();
    let mut fixture = craft_ui::testing::Fixture::new(move |ui| {
        let percent = NumberField::new("Opacity", Bind::given(Some(100.0)))
            .range(0.0..=100.0)
            .unit_kind(UnitKind::Percent)
            .popup_slider(0.0..=100.0)
            .size(ControlSize::Sm)
            .id_salt("percent")
            .show(ui);
        // A field whose value is narrower than a cell is one cell wide.
        let cell = NumberField::new("Count", Bind::given(Some(1.0))).size(ControlSize::Sm).id_salt("cell").show(ui);
        // A range whose widest value is wider than a cell keeps the cell; long values scroll inside it.
        let long = NumberField::new("Side", Bind::given(Some(240.0)))
            .range(1.0..=300_000.0)
            .unit_kind(UnitKind::Pixels)
            .size(ControlSize::Sm)
            .id_salt("long")
            .show(ui);
        seen.set([percent.response.rect.width(), cell.response.rect.width(), long.response.rect.width()]);
    });
    fixture.settle();
    let chevron = fixture.by_role(Role::BUTTON).first().unwrap_or_else(|| panic!("the field shows its chevron")).rect;
    let painted = |text: &str| fixture.texts().iter().find(|run| run.text == text).map(|run| run.rect);
    let value = painted("100.0").unwrap_or_else(|| panic!("the field shows its value"));
    let unit = painted("%").unwrap_or_else(|| panic!("the field shows its unit"));
    assert!(value.max.x <= unit.min.x, "the value ends before its unit: {value:?} {unit:?}");
    assert!(unit.max.x <= chevron.min.x, "the unit ends before the chevron: {unit:?} {chevron:?}");
    let [percent, cell, long] = widths.get();
    assert!(
        percent < cell + chevron.width() + cell / 4.0,
        "the field is as wide as its content: {percent} against a {cell} cell and a {} chevron",
        chevron.width()
    );
    assert!((long - cell).abs() < 0.01, "a field over a long range is one cell wide: {long} against {cell}");
}

/// A painted text run: where it is and what clips it.
#[derive(Debug, Clone, Copy)]
struct Run {
    rect: egui::Rect,
    clip: egui::Rect,
}

/// What `build` shows: the painted text run `text` and the field's rect, in a field shown at its own width.
fn shown(text: &str, build: impl Fn(&mut egui::Ui, &mut String) -> egui::Rect + 'static) -> (Run, egui::Rect) {
    shown_run(text, text, build)
}

/// As [`shown`], for the run of `find` in a field that shows `text`.
fn shown_run(text: &str, find: &str, build: impl Fn(&mut egui::Ui, &mut String) -> egui::Rect + 'static) -> (Run, egui::Rect) {
    let rect = Cell::new(egui::Rect::NOTHING);
    let rect = std::rc::Rc::new(rect);
    let inside = rect.clone();
    let mut value = text.to_owned();
    let mut fixture = craft_ui::testing::Fixture::new(move |ui| inside.set(build(ui, &mut value)));
    fixture.settle();
    fixture.idle(3);
    let run = fixture.texts().iter().find(|run| run.text == find).map(|run| Run { rect: run.rect, clip: run.clip }).expect("the text is painted");
    (run, rect.get())
}

/// A field in the caption role with tight padding that a slot can be sized from: the width of `word` in a compact field
/// that has room, which a standard field's padding does not leave in the slot of that width plus a little.
fn slot_for(word: &str) -> egui::Vec2 {
    let (run, _) = shown(word, |ui, text| {
        TextField::new("Compact", Bind::bound(text))
            .compact()
            .id_salt("measure")
            .show_at(ui, egui::Rect::from_min_size(egui::pos2(10.0, 10.0), egui::vec2(300.0, 28.0)))
            .response
            .rect
    });
    egui::vec2(run.rect.width() + 4.0, 28.0)
}

/// A compact field keeps a short word whole in a narrow slot: in a box a few pixels wider than the word the standard
/// field clips it, the compact one paints it inside its clip, in a smaller face.
#[trial]
fn a_compact_field_shows_a_short_word_whole_in_a_narrow_box() {
    let slot = slot_for("Cover");
    let build = |compact: bool| {
        move |ui: &mut egui::Ui, text: &mut String| {
            let at = egui::Rect::from_min_size(egui::pos2(10.0, 10.0), slot);
            let field = TextField::new("Cover", Bind::bound(text)).id_salt("word");
            (if compact { field.compact() } else { field }).show_at(ui, at).response.rect
        }
    };
    let ((standard, _), (compact, _)) = (shown("Cover", build(false)), shown("Cover", build(true)));
    assert!(!standard.clip.contains_rect(standard.rect), "the standard field cuts the word: {standard:?}");
    assert!(compact.clip.contains_rect(compact.rect), "the compact field shows it whole: {compact:?}");
    assert!(compact.rect.width() < standard.rect.width(), "the compact word is set smaller: {compact:?} against {standard:?}");
}

/// A compact monospace field sets its text in the caption size too, not the monospace role's.
#[trial]
fn a_compact_monospace_field_is_set_smaller_than_a_standard_one() {
    let build = |compact: bool| {
        move |ui: &mut egui::Ui, text: &mut String| {
            let field = TextField::new("Code", Bind::bound(text)).mono().id_salt("mono");
            (if compact { field.compact() } else { field }).show(ui).response.rect
        }
    };
    let ((standard, _), (compact, _)) = (shown("Cover", build(false)), shown("Cover", build(true)));
    assert!(compact.rect.width() < standard.rect.width(), "the compact text is smaller: {compact:?} against {standard:?}");
}

/// A compact `width_chars(n)` field shows `n` (24) zeros whole, and is narrower than the standard one; in the monospace face
/// as in the body face.
#[trial]
fn a_compact_width_chars_field_holds_its_characters_whole_and_is_narrower() {
    let zeros = "0".repeat(24);
    for mono in [false, true] {
        let build = |compact: bool| {
            move |ui: &mut egui::Ui, text: &mut String| {
                let field = TextField::new("Digits", Bind::bound(text)).width_chars(24).id_salt("digits");
                let field = if mono { field.mono() } else { field };
                (if compact { field.compact() } else { field }).show(ui).response.rect
            }
        };
        let ((_, standard), (run, compact)) = (shown(&zeros, build(false)), shown(&zeros, build(true)));
        assert!(run.clip.contains_rect(run.rect), "mono {mono}: the digits are whole: {run:?} in {compact:?}");
        assert!(compact.width() < standard.width(), "mono {mono}: the compact field is narrower: {compact:?} against {standard:?}");
    }
}

/// `role` after `compact` sets the text in another role and keeps the tight padding.
#[trial]
fn a_compact_field_keeps_its_tight_padding_with_another_role() {
    let zeros = "0".repeat(24);
    let build = |compact: bool| {
        move |ui: &mut egui::Ui, text: &mut String| {
            let field = TextField::new("Digits", Bind::bound(text)).width_chars(24).id_salt("role");
            (if compact { field.compact() } else { field }).role(craft_ui::style::TypeRole::Body).show(ui).response.rect
        }
    };
    let ((_, standard), (run, compact)) = (shown(&zeros, build(false)), shown(&zeros, build(true)));
    assert!(compact.width() < standard.width(), "the padding stays tight: {compact:?} against {standard:?}");
    // The text is in the Body role, not the caption: a caption compact field of the same characters draws smaller.
    let (caption_run, _) = shown(&zeros, |ui: &mut egui::Ui, text: &mut String| {
        TextField::new("Digits", Bind::bound(text)).width_chars(24).id_salt("role").compact().show(ui).response.rect
    });
    assert!(run.rect.height() > caption_run.rect.height() + 0.5, "role after compact sets the role: {run:?} against {caption_run:?}");
    assert!(run.clip.contains_rect(run.rect), "the digits are whole: {run:?}");
}

/// A `#` prefix of a compact field is set in the caption size whichever call came first.
#[trial]
fn a_compact_field_sets_its_prefix_in_its_role_in_either_order() {
    let build = |compact_first: bool| {
        move |ui: &mut egui::Ui, text: &mut String| {
            let field = TextField::new("Hex", Bind::bound(text)).id_salt("prefix");
            let field = if compact_first { field.compact().prefix("#") } else { field.prefix("#").compact() };
            field.show(ui).response.rect
        }
    };
    let ((first, _), (second, _)) = (shown_run("ff", "#", build(true)), shown_run("ff", "#", build(false)));
    assert!((first.rect.width() - second.rect.width()).abs() < 0.01, "the prefix is the same either way: {first:?} against {second:?}");
    let body = shown_run("ff", "#", |ui, text| TextField::new("Hex", Bind::bound(text)).prefix("#").id_salt("prefix").show(ui).response.rect).0;
    assert!(first.rect.width() < body.rect.width(), "the compact prefix is smaller than a body one: {first:?} against {body:?}");
}

/// A `#` prefix of a compact monospace field is set at the caption size, not the monospace role's.
#[trial]
fn a_compact_monospace_prefix_is_set_smaller_than_a_standard_one() {
    let build = |compact: bool| {
        move |ui: &mut egui::Ui, text: &mut String| {
            let field = TextField::new("Hex", Bind::bound(text)).mono().id_salt("monoprefix");
            (if compact { field.compact().prefix("#") } else { field.prefix("#") }).show(ui).response.rect
        }
    };
    let ((standard, _), (compact, _)) = (shown_run("ff", "#", build(false)), shown_run("ff", "#", build(true)));
    assert!(compact.rect.width() < standard.rect.width(), "the compact prefix is smaller: {compact:?} against {standard:?}");
}

#[trial]
fn a_compact_monospace_prefix_sits_on_the_same_row_as_the_text() {
    use craft_ui::style::TypeRole;
    for role in [TypeRole::Caption, TypeRole::Body, TypeRole::Title] {
        let build = move |ui: &mut egui::Ui, text: &mut String| {
            TextField::new("Hex", Bind::bound(text)).mono().compact().role(role).prefix("#").show(ui).response.rect
        };
        let (prefix, _) = shown_run("ff00", "#", build);
        let (digits, _) = shown("ff00", build);
        assert_eq!(prefix.rect.y_range(), digits.rect.y_range(), "{role:?}: {prefix:?} against {digits:?}");
    }
}

/// A compact field is as narrow as `width_chars` asks, under the field's shortest width in flow layout, and narrower
/// than a standard one.
#[trial]
fn a_compact_field_is_not_held_at_the_shortest_field_width() {
    let build = |compact: bool| {
        move |ui: &mut egui::Ui, text: &mut String| {
            let field = TextField::new("Few", Bind::bound(text)).width_chars(3).id_salt("few");
            (if compact { field.compact() } else { field }).show(ui).response.rect
        }
    };
    let ((_, standard), (run, compact)) = (shown("000", build(false)), shown("000", build(true)));
    assert!(compact.width() < standard.width(), "the compact field is narrower: {compact:?} against {standard:?}");
    assert!(run.clip.contains_rect(run.rect), "the characters are whole: {run:?}");
}

/// A compact `width_chars` field leaves room for its prefix on top of its characters.
#[trial]
fn a_compact_width_chars_field_with_a_prefix_holds_its_characters_whole() {
    for mono in [false, true] {
        let build = move |ui: &mut egui::Ui, text: &mut String| {
            let field = TextField::new("Hex", Bind::bound(text)).width_chars(6).id_salt("hexwidth");
            (if mono { field.mono() } else { field }).compact().prefix("#").show(ui).response.rect
        };
        let (run, _) = shown("ff00aa", build);
        assert!(run.clip.contains_rect(run.rect), "the digits are whole (mono {mono}): {run:?}");
    }
}

/// Beside a sibling that fills a narrow row, a compact `width_chars` field gives way below its held width: its least
/// width is not its characters'.
#[trial]
fn a_compact_width_chars_field_narrows_in_a_short_row() {
    let width = |room: f32| {
        let seen = std::rc::Rc::new(Cell::new(egui::Rect::NOTHING));
        let out = seen.clone();
        let mut value = "0".repeat(24);
        let mut fixture = craft_ui::testing::Fixture::new(move |ui| {
            let _ = craft_ui::layout_components::Row::new().fill().show(ui, |ui, _| {
                out.set(TextField::new("Digits", Bind::bound(&mut value)).width_chars(24).compact().show(ui).response.rect);
                let _ = craft_ui::buttons::Button::new("Apply").sizing(craft_ui::contract::Sizing::FillWidth).show(ui);
            });
        });
        fixture.room(egui::vec2(room, 100.0)).settle();
        seen.get().width()
    };
    let (roomy, tight) = (width(1000.0), width(120.0));
    assert!(tight < roomy, "the field narrows in a short row: {tight} against {roomy}");
}

/// A compact `width_chars` field with a prefix in a room narrower than its characters stays inside the room.
#[trial]
fn a_compact_width_chars_field_stays_inside_a_narrow_room() {
    const ROOM: f32 = 90.0;
    let seen = std::rc::Rc::new(Cell::new(egui::Rect::NOTHING));
    let out = seen.clone();
    let mut value = String::from("ff");
    let mut fixture = craft_ui::testing::Fixture::new(move |ui| {
        out.set(TextField::new("Hex", Bind::bound(&mut value)).width_chars(24).compact().prefix("#").show(ui).response.rect);
    });
    fixture.room(egui::vec2(ROOM, 100.0)).settle();
    let rect = seen.get();
    assert!(rect.width() <= ROOM + 0.5, "the field stays inside its room: {rect:?} in {ROOM}");
}
