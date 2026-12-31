//! An app's change to the thumbs or the fields inside an editor makes the editor's rows larger with it.

use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

use craft_imaging::ui::adjust::AdjustmentsPanel;
use craft_imaging::ui::curve::{Curve, CurveGraph, CurveGraphStyle};
use craft_imaging::ui::{Levels, LevelsEditor, LevelsFields};
use craft_theme::AppSizes;
use craft_ui::buttons::IconButtonStyle;
use craft_ui::contract::{Bind, Role, Show as _, ShowContainer as _};
use craft_ui::layout_components::Stack;
use craft_ui::runtime::env::{Overrides, RootEnv, with_env};
use craft_ui::style::Adjust;
use craft_ui::testing::{Fixture, Target, trial};
use craft_ui::text::{FieldStyle, NumberStyle};
use craft_ui::value_drag::ThumbRowStyle;
use egui::{Key, Modifiers, Rect, Vec2, vec2};

type Change = fn(&mut Overrides);

static THUMB: Adjust<ThumbRowStyle> = Adjust::new("test.thumb", |style, _| style.thumb.y = 24.0);
static BAR: Adjust<ThumbRowStyle> = Adjust::new("test.bar", |style, _| style.track.thickness = 30.0);
static ROW_PAD: Adjust<ThumbRowStyle> = Adjust::new("test.row-pad", |style, _| style.metrics.padding.top = 12.0);
static ROW: Adjust<ThumbRowStyle> = Adjust::new("test.row", |style, _| style.metrics.min_size.y = 40.0);
static FIELD: Adjust<FieldStyle> = Adjust::new("test.field", |style, _| style.metrics.min_size.y = 40.0);
static NUMBER: Adjust<NumberStyle> = Adjust::new("test.number", |style, _| style.metrics.min_size.y = 40.0);

/// The levels editor 300 points wide with `sizes` for the app's sizes and `change` around it, and its rect.
fn levels(sizes: &str, fields: LevelsFields, change: Change) -> (Fixture, Rc<Cell<Rect>>) {
    let rect = Rc::new(Cell::new(Rect::NOTHING));
    let seen = rect.clone();
    let mut root = RootEnv::new();
    root.sizes = Arc::new(AppSizes::parse(format!("{{ \"all\": {{ {sizes} }} }}").as_bytes()).expect("valid app sizes"));
    let mut fixture = Fixture::new(move |ui| {
        Stack::new().show(ui, |ui, _| {
            let out = with_env(ui, change, |ui| {
                let editor = LevelsEditor::new("Levels", Bind::given(Levels::identity(0.0..=255.0)));
                editor.fields(fields).show(ui)
            });
            seen.set(out.edit.response.rect);
        });
    });
    fixture.root(root).room(vec2(300.0, 900.0)).settle();
    (fixture, rect)
}

#[trial]
fn the_rows_of_a_levels_editor_hold_the_thumbs_and_the_fields_an_app_enlarged() {
    let rows: [(&str, Change, f32, f32); 6] = [
        ("thumb", |scope| _ = scope.adjust(&THUMB), 24.0, 0.0),
        ("bar", |scope| _ = scope.adjust(&BAR), 0.0, 0.0),
        ("padding of the thumb row", |scope| _ = scope.adjust(&ROW_PAD), 0.0, 0.0),
        ("least height of the thumb row", |scope| _ = scope.adjust(&ROW), 0.0, 0.0),
        ("field", |scope| _ = scope.adjust(&FIELD), 0.0, 40.0),
        ("number field", |scope| _ = scope.adjust(&NUMBER), 0.0, 40.0),
    ];
    let shared = levels("", LevelsFields::Always, |_| {}).1.get().height();
    for (name, change, thumb, field) in rows {
        let (fixture, rect) = levels("", LevelsFields::Always, change);
        let rect = rect.get();
        assert!(rect.height() > shared + 4.0, "{name}: the editor is {} high, {shared} without the change", rect.height());
        let rects = |role: Role| fixture.by_role(role).iter().map(|part: &Target| part.rect).collect::<Vec<_>>();
        let (thumbs, fields) = (rects(Role::SLIDER), rects(Role::SPIN_BUTTON));
        assert_eq!((thumbs.len(), fields.len()), (5, 5), "{name}: the thumbs and the fields show");
        for part in &thumbs {
            assert!(part.height() >= thumb - 0.5, "{name}: the thumb {part:?}");
            assert!(rect.expand(0.5).contains_rect(*part), "{name}: the thumb {part:?} is outside {rect:?}");
            assert!(!fields.iter().any(|field| field.shrink(0.5).intersects(*part)), "{name}: the thumb {part:?} is over a field of {fields:?}");
        }
        for part in &fields {
            assert!(part.height() >= field - 0.5, "{name}: the field {part:?}");
        }
    }
}

/// Thumbs larger than the icon beside them by the app's own sizes alone leave the rows a control's icon high.
#[trial]
fn an_apps_sizes_alone_leave_the_rows_of_a_levels_editor_to_the_control() {
    for fields in [LevelsFields::Always, LevelsFields::OnDemand, LevelsFields::Never] {
        let (mut plain, shared) = levels("", fields, |_| {});
        let (mut sized, large) = levels(r#""size.handle.md": 28"#, fields, |_| {});
        for scale in [1.0, 1.25, 1.75] {
            plain.pixels_per_point(scale).settle();
            sized.pixels_per_point(scale).settle();
            assert_eq!(large.get().size(), shared.get().size(), "{fields:?} at {scale}");
        }
    }
}

static LEAST: Adjust<CurveGraphStyle> = Adjust::new("test.graph-least", |style, _| style.least = 700.0);

/// A tone curve stays square when an app's least side is over the shared cap of a curve as wide as its panel.
#[trial]
fn a_curve_with_a_larger_least_side_stays_square() {
    let size = Rc::new(Cell::new(Vec2::ZERO));
    let seen = size.clone();
    let mut fixture = Fixture::new(move |ui| {
        Stack::new().show(ui, |ui, _| {
            let mut value = Curve::smooth(vec![[0.0, 0.0], [255.0, 255.0]]);
            let graph = CurveGraph::new("Curve", Bind::bound(&mut value)).fill_width();
            seen.set(with_env(ui, |scope| _ = scope.adjust(&LEAST), |ui| graph.show(ui)).edit.response.rect.size());
        });
    });
    fixture.room(vec2(800.0, 900.0)).settle();
    let size = size.get();
    assert!(size.x >= 700.0 && (size.x - size.y).abs() < 1.0, "{size:?}");
}

static SQUARE: Adjust<IconButtonStyle> = Adjust::new("test.square", |style, _| style.metrics.min_size = Vec2::splat(44.0));
static HIGH: Adjust<IconButtonStyle> = Adjust::new("test.high", |style, _| style.metrics.min_size.y = 44.0);
static GLYPH: Adjust<IconButtonStyle> = Adjust::new("test.glyph", |style, _| style.glyph.side *= 3.0);
static SMALL: Adjust<IconButtonStyle> = Adjust::new("test.small", |style, _| style.metrics.min_size = Vec2::splat(20.0));

/// Down moves to the button drawn below, whatever size an app gives the buttons.
#[trial]
fn down_moves_to_the_adjustment_below_at_every_button_size() {
    let rows: [(&str, Change); 5] = [
        ("own", |_| {}),
        ("square", |scope| _ = scope.adjust(&SQUARE)),
        ("high", |scope| _ = scope.adjust(&HIGH)),
        ("glyph", |scope| _ = scope.adjust(&GLYPH)),
        ("small", |scope| _ = scope.adjust(&SMALL)),
    ];
    for (name, change) in rows {
        let mut fixture = Fixture::new(move |ui| _ = with_env(ui, change, |ui| AdjustmentsPanel::new("Adjustments").show(ui)));
        fixture.room(vec2(200.0, 600.0)).settle();
        let buttons: Vec<Rect> = fixture.by_role(Role::BUTTON).iter().map(|button| button.rect).collect();
        let first = buttons[0];
        let below = buttons.iter().find(|at| at.top() > first.bottom()).copied().unwrap_or_else(|| panic!("{name}: a second row in {buttons:?}"));
        fixture.key(Key::Tab, Modifiers::NONE).settle();
        fixture.key(Key::ArrowDown, Modifiers::NONE).settle();
        let focused = fixture.focused().and_then(|id| fixture.node_of(id)).map(|target| target.rect);
        assert_eq!(focused, Some(below), "{name}: Down from {first:?} in {buttons:?}");
    }
}
