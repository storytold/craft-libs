//! A scrolling dropdown list keeps the selected row clear of its floating scroll bar, in both directions.

use craft_behavior::PartKey;
use craft_i18n::Direction;
use craft_ui::contract::{Bind, Entry, Role, Show as _};
use craft_ui::pickers::ComboBox;
use craft_ui::testing::pointer::part_rect_of_node;
use craft_ui::testing::{Fixture, trial};
use egui::{Color32, Key, Modifiers, Rect, Shape, Vec2};

/// Half a pixel, for edges that land on a pixel boundary.
const SLACK: f32 = 0.5;

/// The option the field holds, long enough that its label runs toward the row's end.
const CHOSEN: &str = "Extra condensed caption";

/// The scroll track the collection registers beside its rows.
const BAR: PartKey = PartKey::new("items_scroll");

/// Whether `a` and `b` share any x, past `SLACK`.
fn overlaps_x(a: Rect, b: Rect) -> bool {
    a.min.x < b.max.x - SLACK && b.min.x < a.max.x - SLACK
}

/// A combo whose list scrolls, opened, in `direction`.
fn open_list(direction: Direction) -> Fixture {
    let mut fixture = Fixture::new(|ui| {
        let mut labels = vec![CHOSEN.to_owned()];
        for n in 1..48 {
            labels.push(format!("Size {n}"));
        }
        let options: Vec<Entry<String>> = labels.iter().map(|label| Entry::new(label.clone(), label.clone())).collect();
        let _ = ComboBox::new("Font Size", Bind::given(CHOSEN.to_owned()), &options).show(ui);
    });
    fixture.direction(direction).room(Vec2::new(520.0, 280.0)).settle();
    fixture.key(Key::Tab, Modifiers::NONE);
    fixture.key(Key::ArrowDown, Modifiers::ALT);
    fixture.settle();
    fixture
}

/// The filled rect of the selected row: the highlight painted on the row, not the list behind it.
fn highlight(shapes: &[Shape], row: Rect) -> Option<Rect> {
    shapes
        .iter()
        .filter_map(|shape| {
            let Shape::Rect(painted) = shape else { return None };
            let bounds = painted.rect;
            if painted.fill == Color32::TRANSPARENT || !bounds.contains(row.center()) || bounds.height() > row.height() + 1.0 {
                return None;
            }
            Some(bounds)
        })
        .max_by(|a, b| a.width().total_cmp(&b.width()))
}

/// The check mark painted in `row`: the three-point stroke of a chosen option.
fn check_mark(shapes: &[Shape], row: Rect) -> Option<Rect> {
    shapes.iter().find_map(|shape| {
        let Shape::Path(path) = shape else { return None };
        if path.points.len() != 3 || path.closed {
            return None;
        }
        let bounds = path.visual_bounding_rect();
        row.contains(bounds.center()).then_some(bounds)
    })
}

/// In a dropdown that scrolls, the floating bar keeps the list's end edge and stays off the selected row's fill,
/// check mark and label. Left to right the bar is on the right; right to left it is on the left.
#[trial]
fn a_dropdown_scroll_bar_stays_clear_of_the_selected_row() {
    for direction in [Direction::Ltr, Direction::Rtl] {
        let mut fixture = open_list(direction);
        let shapes = fixture.frame_shapes();
        let list = fixture.by_role(Role::LIST_BOX).first().copied().expect("the open list");
        let bar = part_rect_of_node(fixture.ctx(), list.node.into(), BAR).expect("the list's scroll bar");
        let row = fixture
            .by_role(Role::LIST_BOX_OPTION)
            .into_iter()
            .find(|option| fixture.tree().name_of(option.node) == Some(CHOSEN))
            .expect("the chosen option");
        let row = row.rect;
        let fill = highlight(&shapes, row).expect("the selected row's fill");
        let label = fixture
            .texts()
            .iter()
            .find(|run| run.text == CHOSEN && row.intersects(run.rect))
            .map(|run| run.rect.intersect(run.clip))
            .expect("the chosen option's label");
        let check = check_mark(&shapes, row).expect("the chosen option's check mark");

        assert!(bar.width() > 0.0 && bar.height() > row.height(), "{direction:?}: the bar is a column beside the rows, {bar:?}");
        match direction {
            Direction::Rtl => {
                assert!(bar.center().x < list.rect.center().x, "{direction:?}: the bar sits on the list's end, {bar:?} in {:?}", list.rect);
                assert!((bar.min.x - list.rect.min.x).abs() <= SLACK, "{direction:?}: the bar keeps the list's end edge, {bar:?} in {:?}", list.rect);
                assert!(
                    (row.max.x - list.rect.max.x).abs() <= SLACK,
                    "{direction:?}: the row keeps the list's start edge, {row:?} in {:?}",
                    list.rect
                );
            }
            _ => {
                assert!(bar.center().x > list.rect.center().x, "{direction:?}: the bar sits on the list's end, {bar:?} in {:?}", list.rect);
                assert!((bar.max.x - list.rect.max.x).abs() <= SLACK, "{direction:?}: the bar keeps the list's end edge, {bar:?} in {:?}", list.rect);
                assert!(
                    (row.min.x - list.rect.min.x).abs() <= SLACK,
                    "{direction:?}: the row keeps the list's start edge, {row:?} in {:?}",
                    list.rect
                );
            }
        }
        for (what, piece) in [("highlight", fill), ("label", label), ("check", check)] {
            assert!(!overlaps_x(piece, bar), "{direction:?}: the {what} overlaps the scroll bar, {piece:?} and {bar:?}");
        }
        assert!((fill.width() - row.width()).abs() <= 1.0, "{direction:?}: the highlight is the row, {fill:?} against {row:?}");
        assert!(
            row.contains(label.center()) && row.contains(check.center()),
            "{direction:?}: the label and check sit in the row, {label:?} {check:?} in {row:?}"
        );
    }
}
