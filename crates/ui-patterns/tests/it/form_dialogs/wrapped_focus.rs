//! Original synthetic forms: a paired row wraps after a real viewport resize, and focus must reveal its last field.

use craft_ui::contract::{Bind, Role};
use craft_ui::patterns::form_dialogs::{DialogFields, FieldValue, Param, ParamDialog, ParamKind, ParamTab};
use craft_ui::testing::focus::AccessActionKind;
use craft_ui::testing::{Fixture, Target, trial};
use egui::vec2;
use std::cell::RefCell;
use std::rc::Rc;

fn field(fixture: &Fixture, label: &str) -> Target {
    fixture.by_role(Role::SPIN_BUTTON).into_iter().find(|target| fixture.tree().name_of(target.node) == Some(label)).expect("the named number field")
}

fn check(tabbed: bool, previews: bool) -> Fixture {
    let values = Rc::new(RefCell::new(DialogFields::new()));
    let held = values.clone();
    let mut fixture = Fixture::new(move |ui| {
        let shared = vec![Param::new("show", "Enable Y", ParamKind::bool(true))];
        let rows = vec![
            Param::new("x", "Horizontal offset", ParamKind::int(Some(0), Some(100), 10)).beside_next(),
            Param::new("y", "Vertical offset", ParamKind::int(Some(0), Some(100), 20)).visible_when("show", true),
            Param::new("count", "Copies", ParamKind::int(Some(1), Some(100), 3)),
        ];
        let dialog = if tabbed {
            ParamDialog::new("wrapped-focus", "Wrapped fields", shared).tabs(vec![ParamTab::new("Position", rows)])
        } else {
            ParamDialog::new("wrapped-focus", "Wrapped fields", shared.into_iter().chain(rows).collect::<Vec<_>>())
        };
        dialog.previews(previews).collection_body(false).values(Bind::bound(&mut *held.borrow_mut())).show(ui);
    });
    fixture.window(vec2(900.0, 800.0)).settle();
    let x = field(&fixture, "Horizontal offset");
    let y = field(&fixture, "Vertical offset");
    assert!(x.rect.right() <= y.rect.left() && x.rect.top() < y.rect.bottom(), "positive control: the pair fits the wide window");
    let copies = field(&fixture, "Copies");
    let visible = fixture.platform_tree().bounds_of(copies.node).expect("wide platform bounds");
    assert!(visible.is_positive(), "positive control: the last field starts visible");
    fixture.access(AccessActionKind::Focus, &copies).settle();
    assert_eq!(fixture.platform_tree().focused_key(), copies.node, "positive control: the focus action works");
    fixture.access(AccessActionKind::Focus, &x).settle();
    values.borrow_mut().set("show", FieldValue::Bool(false));
    fixture.settle();
    assert!(!fixture.by_role(Role::SPIN_BUTTON).iter().any(|target| fixture.tree().name_of(target.node) == Some("Vertical offset")));
    values.borrow_mut().set("show", FieldValue::Bool(true));
    fixture.settle();
    fixture.window(vec2(300.0, 800.0)).settle();
    let x = field(&fixture, "Horizontal offset");
    let y = field(&fixture, "Vertical offset");
    assert!(x.rect.bottom() <= y.rect.top(), "positive control: the pair wraps in the narrow window");
    let copies = field(&fixture, "Copies");
    fixture.access(AccessActionKind::Focus, &copies).settle();
    assert_eq!(fixture.platform_tree().focused_key(), copies.node, "the last field receives focus");
    let full = fixture.target(copies.node).expect("the focused field remains in the tree").rect;
    let visible = fixture.platform_tree().bounds_of(copies.node).expect("focused platform bounds");
    assert!(
        visible.is_positive() && visible.contains_rect(full),
        "the focused field is fully visible after wrapping: tabbed={tabbed}, visible={visible:?}, full={full:?}"
    );
    fixture
}

#[trial]
fn a_plain_wrapped_form_reveals_its_focused_last_field() {
    check(false, false);
}

#[trial]
fn a_tabbed_wrapped_form_reveals_its_focused_last_field() {
    check(true, false);
}

#[trial]
fn a_plain_preview_form_reveals_its_focused_last_field_after_wrapping() {
    check(false, true);
}

#[trial]
fn a_tabbed_preview_form_reveals_its_focused_last_field_after_wrapping() {
    check(true, true);
}

fn visible_field(fixture: &Fixture, label: &str) -> Target {
    let target = field(fixture, label);
    let visible = fixture.platform_tree().bounds_of(target.node).expect("the field has platform bounds");
    assert!(visible.is_positive() && visible.contains_rect(target.rect), "{label} is fully visible: {visible:?} contains {:?}", target.rect);
    target
}

fn long_form(tabbed: bool, previews: bool, layout: craft_ui::patterns::form_dialogs::ParamLayout) -> Fixture {
    Fixture::new(move |ui| {
        let mut rows = vec![Param::new("keep", "Keep values", ParamKind::bool(true))];
        rows.extend((0..32).map(|index| Param::new(format!("field{index}"), format!("Field {index}"), ParamKind::int(Some(0), Some(100), index))));
        let dialog = if tabbed {
            ParamDialog::new("long-wrap", "Long form", Vec::<Param>::new()).tabs(vec![ParamTab::new("Values", rows)])
        } else {
            ParamDialog::new("long-wrap", "Long form", rows)
        };
        dialog.previews(previews).layout(layout).collection_body(false).show(ui);
    })
}

fn check_long(tabbed: bool, previews: bool, layout: craft_ui::patterns::form_dialogs::ParamLayout) {
    use craft_ui::testing::pointer;
    let mut fixture = long_form(tabbed, previews, layout);
    fixture.window(vec2(420.0, 420.0)).settle();
    let first = visible_field(&fixture, "Field 0");
    let footer = fixture.by_label("OK").expect("the stationary footer button");
    let footer_visible = fixture.platform_tree().bounds_of(footer.node).expect("footer platform bounds");
    assert!(footer_visible.is_positive() && footer_visible.contains_rect(footer.rect));
    let before = first.rect.top();
    let wheel_target = fixture.by_label("Keep values").expect("a checkbox lets the body receive the wheel");
    fixture.frame(vec![pointer::moved(wheel_target.center()), pointer::wheel(-120.0)]).settle();
    assert!(field(&fixture, "Field 0").rect.top() < before, "the wheel moves the body toward its later rows");
    assert_eq!(fixture.by_label("OK").expect("footer after wheel").rect, footer.rect, "the wheel never scrolls the footer");
    let last = field(&fixture, "Field 31");
    fixture.access(AccessActionKind::Focus, &last).settle();
    assert_eq!(fixture.platform_tree().focused_key(), last.node);
    visible_field(&fixture, "Field 31");
    assert_eq!(fixture.by_label("OK").expect("footer after reveal").rect, footer.rect, "focus reveal never scrolls the footer");
    let start = fixture.by_label("Keep values").expect("the first control remains in the tree");
    fixture.access(AccessActionKind::Focus, &start).settle();
    visible_field(&fixture, "Field 0");
    let dialog = fixture.by_role(Role::DIALOG).into_iter().next().expect("the dialog");
    let track = pointer::part_rect_of_node(fixture.ctx(), dialog.node.into(), craft_behavior::PartKey::new("body_scroll_y"))
        .expect("the native vertical scroll track");
    fixture.drag_at(egui::pos2(track.center().x, track.top() + 2.0), vec2(0.0, track.height())).settle();
    visible_field(&fixture, "Field 31");
    assert_eq!(fixture.by_label("OK").expect("footer after bar drag").rect, footer.rect);
    fixture.window(vec2(900.0, 800.0)).settle();
    assert!(
        fixture.by_role(Role::SPIN_BUTTON).into_iter().any(|target| fixture
            .platform_tree()
            .bounds_of(target.node)
            .is_some_and(|visible| visible.is_positive() && visible.contains_rect(target.rect))),
        "the wider view contains complete rows immediately after resize"
    );
    let last = field(&fixture, "Field 31");
    fixture.access(AccessActionKind::Focus, &last).settle();
    visible_field(&fixture, "Field 31");
    let first = field(&fixture, "Field 0");
    fixture.access(AccessActionKind::Focus, &first).settle();
    visible_field(&fixture, "Field 0");
}

#[trial]
fn a_long_side_footer_form_reveals_and_scrolls_all_rows_without_moving_its_buttons() {
    check_long(false, true, craft_ui::patterns::form_dialogs::ParamLayout::Beside);
}

#[trial]
fn a_long_across_footer_form_reveals_and_scrolls_all_rows_without_moving_its_buttons() {
    check_long(false, true, craft_ui::patterns::form_dialogs::ParamLayout::Stacked);
}

#[trial]
fn a_long_plain_form_reveals_and_scrolls_all_rows_in_both_window_sizes() {
    check_long(false, false, craft_ui::patterns::form_dialogs::ParamLayout::Beside);
}

#[trial]
fn a_long_tabbed_form_reveals_and_scrolls_all_rows_in_both_window_sizes() {
    check_long(true, false, craft_ui::patterns::form_dialogs::ParamLayout::Beside);
}

fn short_roundtrip(previews: bool) {
    use craft_ui::testing::pointer;
    let mut fixture = check(false, previews);
    let copies = visible_field(&fixture, "Copies");
    let footer = fixture.by_label("OK").expect("the footer remains usable");
    let visible = fixture.platform_tree().bounds_of(footer.node).expect("footer platform bounds");
    assert!(visible.is_positive() && visible.contains_rect(footer.rect));
    assert!(!copies.rect.intersects(footer.rect), "the final field never overlaps a footer action");
    fixture.window(vec2(900.0, 800.0)).settle();
    let x = visible_field(&fixture, "Horizontal offset");
    let y = visible_field(&fixture, "Vertical offset");
    assert!(x.rect.right() <= y.rect.left(), "the fields return to one line when their room grows");
    let after = visible_field(&fixture, "Copies");
    assert_eq!(after.node, copies.node, "reflow preserves the field identity");
    let wheel_target = fixture.by_label("Enable Y").expect("the checkbox is inside the short body");
    fixture.frame(vec![pointer::moved(wheel_target.center()), pointer::wheel(-120.0)]).settle();
    assert_eq!(visible_field(&fixture, "Copies").rect, after.rect, "a short body has no excess wheel range");
}

#[trial]
fn a_short_side_footer_form_keeps_its_actions_clear_and_returns_to_its_wide_layout() {
    short_roundtrip(true);
}

#[trial]
fn a_short_across_footer_form_keeps_its_actions_clear_and_returns_to_its_wide_layout() {
    short_roundtrip(false);
}
