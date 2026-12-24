//! A headless check box: the app paints its own box and label, and the check box lends its behaviour over
//! `Checkbox::hit_area` (clicks on the box and the label, keys, drag sweeps, the accessible node).

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use craft_behavior::Mixed;
use craft_ui::choice::Checkbox;
use craft_ui::contract::{Bind, Props as _, Role, Show as _};
use craft_ui::testing::access::NodeKey;
use craft_ui::testing::{Fixture, pointer, trial};
use egui::{Area, Color32, FontId, Id, Key, LayerId, Modifiers, Order, Pos2, Rect, Ui, Vec2, emath::TSTransform, pos2, vec2};

/// Where an app paints row `index`'s box and its label, from the origin of its `Ui`.
fn row(origin: Pos2, index: usize) -> (Rect, Rect) {
    let top = origin.y + 10.0 + 30.0 * index as f32;
    let mark = Rect::from_min_size(pos2(origin.x + 10.0, top), Vec2::splat(16.0));
    let label = Rect::from_min_size(pos2(origin.x + 32.0, top - 2.0), vec2(200.0, 20.0));
    (mark, label)
}

/// The end of the column the labels show in: past it a label is cut, and a click there is not on the check box.
fn limit(origin: Pos2) -> f32 {
    origin.x + 140.0
}

/// Paints rows of check boxes as an app that draws its own does, each one's behaviour borrowed from a headless
/// `Checkbox` over its box and label. Row `clipped` is shown under an empty clip.
struct Rows {
    names: &'static [&'static str],
    disabled: Option<usize>,
    clipped: Option<usize>,
}

impl Rows {
    fn show(&self, ui: &mut Ui, values: &mut [bool], origin: &Cell<Pos2>) {
        let at = ui.max_rect().min;
        origin.set(at);
        let clip = ui.clip_rect();
        for (index, (value, name)) in values.iter_mut().zip(self.names).enumerate() {
            let (mark, label) = row(at, index);
            if self.clipped == Some(index) {
                ui.set_clip_rect(Rect::from_min_max(clip.min, clip.min));
            }
            ui.painter().rect_stroke(mark, 2.0, (1.0, Color32::GRAY), egui::StrokeKind::Inside);
            ui.painter().text(label.left_center(), egui::Align2::LEFT_CENTER, *name, FontId::proportional(13.0), Color32::GRAY);
            Checkbox::new(Bind::bound(value))
                .headless(true)
                .label(*name)
                .enabled(self.disabled != Some(index))
                .show_at(ui, Checkbox::hit_area(mark, Some(label), limit(at)));
            ui.set_clip_rect(clip);
        }
    }
}

fn fixture(rows: Rows, values: Rc<RefCell<Vec<bool>>>, origin: Rc<Cell<Pos2>>) -> Fixture {
    let mut fixture = Fixture::new(move |ui| rows.show(ui, &mut values.borrow_mut(), &origin));
    fixture.settle();
    fixture
}

#[trial]
fn a_headless_check_box_toggles_on_its_box_and_its_label_but_not_past_the_column_end() {
    let values = Rc::new(RefCell::new(vec![false]));
    let origin = Rc::new(Cell::new(Pos2::ZERO));
    let mut fixture = fixture(Rows { names: &["Visible"], disabled: None, clipped: None }, values.clone(), origin.clone());
    let (mark, label) = row(origin.get(), 0);
    let end = limit(origin.get());
    fixture.click_at(mark.center()).settle();
    assert_eq!(*values.borrow(), [true], "a click on the app's box toggles it");
    fixture.click_at(pos2((label.left() + end) / 2.0, label.center().y)).settle();
    assert_eq!(*values.borrow(), [false], "a click on the app's label toggles it");
    fixture.click_at(pos2((mark.right() + label.left()) / 2.0, label.center().y)).settle();
    assert_eq!(*values.borrow(), [true], "a click in the gap between box and label toggles it");
    fixture.click_at(pos2((end + label.right()) / 2.0, label.center().y)).settle();
    assert_eq!(*values.borrow(), [true], "a click on the label past the column end leaves it");
    fixture.click_at(pos2(end + 1.0, label.center().y)).settle();
    assert_eq!(*values.borrow(), [true], "a click just past the column end leaves it: the target does not grow by egui's interact radius");
}

#[trial]
fn a_headless_check_box_toggles_by_key_while_it_holds_focus() {
    let values = Rc::new(RefCell::new(vec![false]));
    let origin = Rc::new(Cell::new(Pos2::ZERO));
    let mut fixture = fixture(Rows { names: &["Visible"], disabled: None, clipped: None }, values.clone(), origin);
    fixture.key(Key::Tab, Modifiers::NONE).settle();
    fixture.key(Key::Space, Modifiers::NONE).settle();
    assert_eq!(*values.borrow(), [true], "Space toggles the focused check box");
    fixture.key(Key::Enter, Modifiers::NONE).settle();
    assert_eq!(*values.borrow(), [false], "Enter toggles it too");
}

#[trial]
fn a_headless_check_box_is_a_named_check_box_with_its_state_and_paints_nothing() {
    let areas = Rc::new(RefCell::new(Vec::new()));
    let painted = areas.clone();
    let ids = Rc::new(RefCell::new(Vec::new()));
    let seen = ids.clone();
    let mut fixture = Fixture::new(move |ui| {
        let at = ui.max_rect().min;
        let mut shown = Vec::new();
        let mut hits = Vec::new();
        for (index, (name, value, enabled)) in
            [("Visible", Mixed::Same(true), true), ("Locked", Mixed::Same(false), false), ("Solo", Mixed::Mixed, true)].into_iter().enumerate()
        {
            let (mark, label) = row(at, index);
            let hit = Checkbox::hit_area(mark, Some(label), limit(at));
            let response = Checkbox::new(Bind::given(value)).headless(true).label(name).enabled(enabled).show_at(ui, hit).response;
            shown.push(response.id);
            hits.push(hit);
        }
        *seen.borrow_mut() = shown;
        *painted.borrow_mut() = hits;
    });
    fixture.settle();
    let ids = ids.borrow().clone();
    let tree = fixture.tree();
    for (id, name, state, disabled) in
        [(ids[0], "Visible", Mixed::Same(true), false), (ids[1], "Locked", Mixed::Same(false), true), (ids[2], "Solo", Mixed::Mixed, false)]
    {
        let key = NodeKey::of(id);
        assert_eq!(tree.role_of(key), Some(Role::CHECK_BOX), "{name} is a check box");
        assert_eq!(tree.name_of(key), Some(name), "{name} is named by its label");
        assert_eq!(tree.toggled_of(key), Some(state), "{name} carries its state");
        assert_eq!(tree.is_disabled_key(key), disabled, "{name} says whether it is disabled");
    }
    let shapes = fixture.frame_shapes();
    let areas = areas.borrow();
    assert!(
        shapes.iter().all(|shape| !areas.iter().any(|area| area.intersects(shape.visual_bounding_rect()))),
        "a headless check box leaves its box and label to the app: {shapes:?}"
    );
}

#[trial]
fn a_headless_check_box_sweep_crosses_labels_and_skips_disabled_covered_and_clipped_ones() {
    let names: &[&str] = &["Start", "Label", "Disabled", "Covered", "Clipped", "End"];
    let values = Rc::new(RefCell::new(vec![false; names.len()]));
    let origin = Rc::new(Cell::new(Pos2::ZERO));
    let cover = Rc::new(Cell::new(Rect::NOTHING));
    let (shown, at, overlay) = (values.clone(), origin.clone(), cover.clone());
    let rows = Rows { names, disabled: Some(2), clipped: Some(4) };
    let mut fixture = Fixture::new(move |ui| {
        rows.show(ui, &mut shown.borrow_mut(), &at);
        let rect = overlay.get();
        if rect.is_positive() {
            let id = Id::unique("headless-check-cover");
            let pos = pos2(rect.min.x.floor(), rect.min.y.floor());
            ui.ctx().set_transform_layer(LayerId::new(Order::Foreground, id), TSTransform::from_translation(rect.min - pos));
            Area::new(id).order(Order::Foreground).fixed_pos(pos).default_size(rect.size()).show(ui.ctx(), |ui| {
                ui.set_min_size(rect.size());
            });
        }
    });
    fixture.settle();
    let at = origin.get();
    // The sweep runs down the labels, left of the column end: it crosses no box.
    let x = (row(at, 0).1.left() + limit(at)) / 2.0;
    let (_, covered) = row(at, 3);
    cover.set(Rect::from_min_max(pos2(x - 20.0, covered.top() - 6.0), pos2(x + 20.0, covered.bottom() + 6.0)));
    fixture.settle();
    let y = |index: usize| row(at, index).1.center().y;
    fixture.frame(vec![pointer::moved(pos2(x, y(0)))]);
    fixture.frame(vec![pointer::press(pos2(x, y(0)))]);
    for index in 1..names.len() {
        fixture.frame(vec![pointer::moved(pos2(x, y(index)))]);
    }
    fixture.frame(vec![pointer::release(pos2(x, y(names.len() - 1)))]);
    fixture.settle();
    assert_eq!(
        *values.borrow(),
        [true, true, false, false, false, true],
        "the sweep sets the labels it crosses and skips the disabled, covered and clipped rows"
    );
}
