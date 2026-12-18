//! #18188: the filter type select's face shows a magnifier before its label, Kind's tooltip, a name that starts with
//! the visible type, and the line under the panel's filter row.

use craft_layers::ui::filter::{FilterBy, LayerFilter, LayerFilterBar};
use craft_layers::ui::mock::FakeLayers;
use craft_layers::ui::options::LayersSettings;
use craft_layers::ui::panel::LayersPanel;
use craft_theme::{Contrast, Mode, Rgba, contrast_ratio, relative_luminance};
use craft_ui::contract::tooltip::DELAY;
use craft_ui::contract::{Bind, Role, Tracked};
use craft_ui::runtime::env::Env;
use craft_ui::testing::focus::AccessActionKind;
use craft_ui::testing::pointer::moved;
use craft_ui::testing::{Fixture, Target, trial};
use egui::{Color32, Event, Key, Modifiers, Rect, Shape, Stroke, TextureId, Vec2, pos2};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

const KIND_SELECT: &str = "Kind filter type";
const KIND_TOOLTIP: &str = "Filter layers by type";
/// One panel's room, as the other panel trials use.
const ONE_PANEL: Vec2 = Vec2::new(400.0, 560.0);

/// The filter bar alone, filtering by `by`, and the switch of its `enabled`.
fn bar(by: FilterBy) -> (Fixture, Rc<Cell<bool>>) {
    let mut initial = LayerFilter::default();
    initial.by = by;
    let filter = RefCell::new(initial);
    let enabled = Rc::new(Cell::new(true));
    let accepts = Rc::clone(&enabled);
    let mut fixture = Fixture::new(move |ui| {
        let _ = LayerFilterBar::new(Bind::bound(&mut *filter.borrow_mut())).enabled(accepts.get()).show(ui);
    });
    fixture.settle();
    (fixture, enabled)
}

/// The type select: the first combo box of the bar.
fn type_select(fixture: &Fixture) -> Target {
    fixture.by_role(Role::COMBO_BOX).first().copied().expect("the type select shows")
}

/// The ink of each icon painted inside `area`: an icon is a textured mesh or a textured rect, tinted by its ink.
fn icon_inks(shapes: &[Shape], area: Rect) -> Vec<Color32> {
    shapes
        .iter()
        .filter_map(|shape| match shape {
            Shape::Mesh(mesh) if mesh.texture_id != TextureId::default() && area.contains_rect(mesh.calc_bounds()) => {
                mesh.vertices.first().map(|vertex| vertex.color)
            }
            Shape::Rect(rect)
                if area.contains_rect(rect.rect) && rect.brush.as_ref().is_some_and(|brush| brush.fill_texture_id != TextureId::default()) =>
            {
                Some(rect.fill)
            }
            _ => None,
        })
        .collect()
}

/// The inks of the icons the type select's face paints before its text, and whether the text was cut.
fn face_icons(fixture: &mut Fixture) -> (Vec<Color32>, bool) {
    let select = type_select(fixture).rect;
    let shapes = fixture.frame_shapes();
    let text = fixture.texts().iter().find(|run| select.contains_rect(run.rect)).cloned().expect("the face paints its type");
    let before = Rect::from_min_max(select.min, pos2(text.rect.left(), select.max.y));
    (icon_inks(&shapes, before), text.elided)
}

/// Done when: the dropdown draws a magnifier before the label, in the theme's icon colour, dimmed when disabled. The
/// select makes room for it, so the label is not cut, and only the face shows it: the open list's rows do not.
#[trial]
fn the_type_select_shows_a_magnifier_before_its_label_dimmed_while_disabled() {
    for mode in [Mode::Dark, Mode::Light] {
        let (mut fixture, enabled) = bar(FilterBy::Kind);
        fixture.theme(mode, Contrast::Standard).settle();
        let panel = Env::of_root(fixture.ctx()).tokens.color.surface.panel;
        let (on, cut) = face_icons(&mut fixture);
        assert_eq!(on.len(), 1, "one icon stands before the type's label: {on:?}");
        assert!(!cut, "the select is wide enough for the magnifier and its label");

        enabled.set(false);
        fixture.settle();
        let (off, _) = face_icons(&mut fixture);
        assert_eq!(off.len(), 1, "the disabled select keeps its magnifier: {off:?}");
        let (on, off) = (Rgba::from(on[0]), Rgba::from(off[0]));
        assert!(contrast_ratio(off, panel) < contrast_ratio(on, panel), "the disabled magnifier is dimmed: {off:?} against {on:?}");

        enabled.set(true);
        fixture.settle();
        let select = type_select(&fixture);
        fixture.click(&select);
        fixture.idle(3);
        let row = fixture.by_label("Name").expect("the open list offers Name");
        assert!(icon_inks(&fixture.frame_shapes(), row.rect).is_empty(), "a list row shows no magnifier");
    }
}

/// Done when: hovering the dropdown with the Kind type shows the translated tooltip "Filter layers by type"; the
/// accessible name starts with the visible label. The other types keep showing no tooltip of their own.
#[trial]
fn kind_shows_its_tooltip_and_each_type_is_named_after_its_face() {
    for by in [FilterBy::Kind, FilterBy::Name, FilterBy::Effect] {
        let (mut fixture, _) = bar(by);
        let select = type_select(&fixture);
        let face = fixture.texts().iter().find(|run| select.rect.contains_rect(run.rect)).map(|run| run.text.clone()).expect("the face shows a type");
        let name = fixture.tree().name_of(select.node).map(str::to_owned).expect("the type select is named");
        assert!(!face.is_empty() && name.starts_with(&face) && name.len() > face.len(), "{name:?} starts with the visible {face:?}");

        fixture.frame(vec![moved(select.center())]);
        fixture.advance(DELAY);
        fixture.settle();
        let tooltip = fixture.texts().iter().any(|run| run.text == KIND_TOOLTIP);
        assert_eq!(tooltip, by == FilterBy::Kind, "{by:?}: only Kind shows the type tooltip");
    }
}

/// Done when: the accessible name starts with the visible label in every frame, and Kind's tooltip describes the select
/// only while the face shows Kind. A Down press on the focused, closed select steps it from Kind to Name, and an Up
/// press from Name to Kind; the frame of each step already reads the new type in the tree as on the face.
#[trial]
fn a_key_step_renames_the_type_select_in_the_frame_it_changes_the_face() {
    for (from, key, to) in [(FilterBy::Kind, Key::ArrowDown, "Name"), (FilterBy::Name, Key::ArrowUp, "Kind")] {
        let (mut fixture, _) = bar(from);
        let select = type_select(&fixture);
        fixture.access(AccessActionKind::Focus, &select).idle(2);
        let press = |pressed| Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: Modifiers::NONE };
        fixture.frame(vec![press(true)]);
        let select = type_select(&fixture);
        let face = fixture.texts().iter().find(|run| select.rect.contains_rect(run.rect)).map(|run| run.text.clone()).expect("the face shows a type");
        let name = fixture.tree().name_of(select.node).map(str::to_owned).expect("the type select is named");
        let description = fixture.tree().description_of(select.node).map(str::to_owned);
        assert_eq!(face, to, "{key:?} steps the closed select from {from:?} to {to}");
        assert!(name.starts_with(&face), "in the step's frame, {name:?} starts with the visible {face:?}");
        assert_eq!(
            description.as_deref() == Some(KIND_TOOLTIP),
            to == "Kind",
            "in the step's frame to {to}, the description {description:?} is Kind's tooltip only while the face shows Kind"
        );
        fixture.frame(vec![press(false)]);
    }
}

/// The level lines at least `width` long, less one point for rounding, strictly between `top` and `bottom`, with their strokes.
fn rules(shapes: &[Shape], top: f32, bottom: f32, width: f32) -> Vec<Stroke> {
    shapes
        .iter()
        .filter_map(|shape| match shape {
            Shape::LineSegment { points: [from, to], stroke }
                if (from.y - to.y).abs() < 0.01 && from.y > top && from.y < bottom && (to.x - from.x).abs() >= width - 1.0 =>
            {
                Some(*stroke)
            }
            _ => None,
        })
        .collect()
}

/// The top of the highest combo box at or below `y`: the blend mode select under the filter row.
fn select_below(fixture: &Fixture, y: f32) -> f32 {
    let top = fixture.by_role(Role::COMBO_BOX).iter().map(|select| select.rect.top()).filter(|top| *top >= y).fold(f32::INFINITY, f32::min);
    assert!(top.is_finite(), "the blend mode select shows");
    top
}

/// Done when: a one pixel line in a theme colour darker than the panel runs under the filter row across the panel;
/// hiding the row (Show Filters off) hides the line too.
#[trial]
fn a_line_darker_than_the_panel_runs_under_the_filter_row_and_hides_with_it() {
    for mode in [Mode::Dark, Mode::Light] {
        let settings = Rc::new(RefCell::new(LayersSettings::default()));
        let panel = Rc::new(Cell::new(Rect::NOTHING));
        let (shown, bounds) = (Rc::clone(&settings), Rc::clone(&panel));
        let tree = Tracked::new(FakeLayers::sample());
        let mut fixture = Fixture::new(move |ui| {
            let settings = shown.borrow();
            bounds.set(LayersPanel::new(&tree).settings(&settings).show(ui).response.rect);
        });
        fixture.theme(mode, Contrast::Standard).room(ONE_PANEL).settle();
        let surface = Env::of_root(fixture.ctx()).tokens.color.surface.panel;

        let row = fixture.by_label(KIND_SELECT).expect("the filter row shows").rect;
        let blend = select_below(&fixture, row.bottom());
        let shapes = fixture.frame_shapes();
        let width = panel.get().width();
        assert!(width > row.width(), "the panel is laid out");
        let lines = rules(&shapes, row.bottom(), blend, width);
        assert_eq!(lines.len(), 1, "{mode:?}: one line across the panel between the filter row and the blend row: {lines:?}");
        let line = lines[0];
        assert!((line.width * fixture.ctx().pixels_per_point() - 1.0).abs() < 0.01, "the line is one physical pixel: {line:?}");
        assert!(relative_luminance(Rgba::from(line.color)) < relative_luminance(surface), "{mode:?}: the line is darker than the panel");

        settings.borrow_mut().show_filters = false;
        fixture.settle();
        assert!(fixture.by_label(KIND_SELECT).is_none(), "Show Filters off hides the filter row");
        let blend = select_below(&fixture, f32::NEG_INFINITY);
        let shapes = fixture.frame_shapes();
        let top = panel.get().top() - 1.0;
        let left: Vec<Stroke> = rules(&shapes, top, blend, width).into_iter().filter(|stroke| stroke.color == line.color).collect();
        assert!(left.is_empty(), "{mode:?}: the line hides with the filter row: {left:?}");
    }
}
