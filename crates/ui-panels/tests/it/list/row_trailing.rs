//! Trailing items: required items stay and optional text drops first.

use craft_behavior::IconId;
use craft_ui::list::{ListRow, TrailingFace, TrailingPart};
use craft_ui::testing::internals::place_row;
use craft_ui::testing::trial;

const PART: TrailingPart = TrailingPart::new(7);

fn shortcuts() -> [(String, String); 2] {
    ["Ctrl+1", "Ctrl+2"].map(|text| (text.to_owned(), text.to_owned()))
}

/// Required items stay in a narrow row while an optional text drops, and the label keeps its least width.
#[trial]
fn required_trailing_items_stay_and_optional_text_drops_first() {
    let row = || {
        ListRow::new("Layer")
            .trailing_icon(IconId::new("lock"), "Locked")
            .trailing_part(PART, TrailingFace::disclosure(true), "Effects")
            .optional("Multiply")
    };
    let wide = place_row(&row(), 400.0, false);
    assert!(wide.items.iter().all(Option::is_some), "everything fits in a wide row");
    let narrow = place_row(&row(), 130.0, false);
    assert!(narrow.items[0].is_some() && narrow.items[1].is_some(), "the icon and the part stay");
    assert!(narrow.items[2].is_none(), "the optional text dropped");
    assert!(narrow.label.width() >= narrow.min_label);
}

/// The first shortcut of a row always shows. A further one gives way to the whole label, so a long label drops it in a
/// row where an optional text of the same width still shows.
#[trial]
fn a_further_shortcut_drops_out_before_the_label_is_cut() {
    let shows_second = |label: &'static str, width: f32| {
        let chords = place_row(&ListRow::new(label).trailing_chords(shortcuts()), width, false);
        let optional = place_row(&ListRow::new(label).trailing("Ctrl+1").optional("Ctrl+2"), width, false);
        assert!(chords.items[0].is_some(), "{label}, {width}: the first shortcut shows");
        (chords.items[1].is_some(), optional.items[1].is_some())
    };
    let widths = || (6..100).map(|step| step as f32 * 10.0);
    assert!(widths().all(|width| matches!(shows_second("A", width), (chord, optional) if chord == optional)), "a short label fits either way");
    let long = "Rotate the selected objects around their centers";
    assert_eq!(shows_second(long, 990.0), (true, true), "a wide row shows both");
    assert!(widths().any(|width| shows_second(long, width) == (false, true)), "the shortcut drops out before the label is cut");
    assert!(widths().all(|width| shows_second(long, width) != (true, false)), "no shortcut shows where an optional text has no room");
}

/// A menu path leaves room for the whole label when a further shortcut shows.
#[trial]
fn a_menu_path_leaves_the_label_whole_beside_a_further_shortcut() {
    let label = "Rotate the selected objects around their centers";
    let row = ListRow::new(label).trailing_chords(shortcuts()).optional("Object > Transform");
    let whole = label.chars().count() as f32 * 10.0; // The fixed placement fixture measures each character at 10 points.
    let mut both_show = false;
    for width in (60..1000).step_by(10) {
        let placed = place_row(&row, width as f32, false);
        if placed.items[1].is_some() && placed.items[2].is_some() {
            both_show = true;
            assert!(placed.label.width() >= whole, "both items show at width {width}, where the label needs {whole} points");
        }
    }
    assert!(both_show, "both items fit at a wide width");
}

/// With `trailing_after_label`, the trailing items stand right after the label's text, not at the row's end edge, in
/// either direction; without it they keep the end edge.
#[trial]
fn trailing_items_can_follow_the_label() {
    let row = |after: bool| ListRow::new("Sunset").trailing_named("Edit", "Edit").trailing_named("Remove", "Remove").trailing_after_label(after);
    for rtl in [false, true] {
        let at_end = place_row(&row(false), 400.0, rtl);
        let after = place_row(&row(true), 400.0, rtl);
        let (Some(end_edit), Some(after_edit)) = (at_end.items[1], after.items[1]) else { panic!("both rows show Edit") };
        let gap = if rtl { after.label.left() - after_edit.right() } else { after_edit.left() - after.label.right() };
        assert!((0.0..=8.0).contains(&gap), "Edit follows the label (rtl {rtl}): {gap}");
        if rtl {
            assert!(after_edit.left() > end_edit.left() + 100.0, "moved off the end edge");
        } else {
            assert!(after_edit.left() < end_edit.left() - 100.0, "moved off the end edge");
        }
    }
}

/// Two trailing fields that trade places, in a list in a section inside a panel (a shape's operation pills after the
/// operations are reordered), settle in the frames after the swap: the row measures again, then the frames stop asking
/// for passes and repaints.
#[trial]
fn trailing_fields_that_trade_places_in_a_panel_section_settle() {
    use craft_behavior::keyed;
    use craft_ui::buttons::Button;
    use craft_ui::contract::{ShowCollection as _, ShowContainer as _};
    use craft_ui::list::List;
    use craft_ui::sections::{Panel, Section};
    use craft_ui::testing::Fixture;
    use std::cell::Cell;
    use std::rc::Rc;

    let swapped = Rc::new(Cell::new(false));
    let flag = swapped.clone();
    let mut fixture = Fixture::new(move |ui| {
        let names = if flag.get() { ["Cut 2", "Profile Cut"] } else { ["Profile Cut", "Cut 2"] };
        Panel::new("Geometry").show(ui, |ui, _| {
            let _ = Section::fixed("Geometry").show(ui, |ui, _| {
                let keys = [0_usize, 1];
                let source = keyed(&keys, |key: &usize| *key).with_text(|key| std::borrow::Cow::Owned(format!("Shape {key}")));
                List::new("Geometry").show_items(ui, &source, &mut |key, _| {
                    names.iter().fold(ListRow::new(format!("Shape {key}")), |row, name| row.trailing_field(Button::new(*name), |_| {}))
                });
            });
        });
    });
    fixture.room(egui::Vec2::new(320.0, 300.0));
    fixture.settle();
    swapped.set(true);
    let settled = (0..8).any(|_| {
        fixture.frame(Vec::new());
        fixture.passes() == 1 && !fixture.repaint_requested()
    });
    assert!(settled, "the frames keep asking for passes after the trailing fields traded places");
    let (first, second) = (fixture.by_label("Cut 2").expect("Cut 2 shows").rect, fixture.by_label("Profile Cut").expect("Profile Cut shows").rect);
    assert!(first.width() < second.width(), "each field takes its own width after the swap: {first:?} and {second:?}");
}
