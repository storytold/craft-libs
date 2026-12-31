//! Without an `Adjust` a component has the size and the corners its tokens give, also where an app's `sizes.json` makes
//! one part larger than the control around it: a style field an app can enlarge is a term of the measure only once an
//! adjustment enlarges it. The numbers are the sizes the tokens alone give. Larger menu icons ([`MenuIconScale`]) make a
//! `MenuItem` higher, and not the rows that take its metrics.

use craft_behavior::{Axis, IconId, Mixed};
use craft_theme::{AppSizes, Contrast, ControlSize, Mode, Size, ThemeId};
use craft_ui::bars::BreadcrumbBar;
use craft_ui::choice::{Radio, RadioGroup, Rating, Switch, SwitchLook};
use craft_ui::contract::{Bind, Entry, Props as _, Show as _, ShowContainer as _};
use craft_ui::display::Progress;
use craft_ui::layout_components::Stack;
use craft_ui::menu::{Menu, MenuFieldRow, MenuIconScale, MenuItem};
use craft_ui::runtime::env::{Overrides, RootEnv, with_env};
use craft_ui::tabs::Tab;
use craft_ui::testing::{Fixture, trial};
use craft_ui::text::TextField;
use craft_ui::value_drag::{RangeSlider, RangeSliderForm, Slider, Thumb, ThumbRow, TrackFace};
use egui::epaint::{Mesh, TessellationOptions, Tessellator};
use egui::{Pos2, Rect, Shape, Ui, Vec2, vec2};
use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

/// Whole pixels, and two display scales at which a token's length is a fraction of one.
const SCALES: [f32; 3] = [1.0, 1.25, 1.75];

fn face() -> TrackFace<'static> {
    TrackFace::new(Progress::new(1.0).label("Face"))
}

fn row() -> ThumbRow<'static, 2> {
    ThumbRow::new(Bind::given(Mixed::each([10.0, 90.0])), 0.0..=100.0).thumbs([Thumb::new("Low"), Thumb::new("High")]).label("Row")
}

fn slider() -> Slider<'static> {
    Slider::new(Bind::given(40.0), 0.0..=100.0).label("Slider")
}

fn range() -> RangeSlider<'static> {
    RangeSlider::new(Bind::given((Mixed::Same(10.0), Mixed::Same(90.0))), 0.0..=100.0).label("Range")
}

fn rating(ui: &mut Ui, size: ControlSize) -> Vec2 {
    Rating::new(Bind::given(2u8), 5).label("Rating").size(size).show(ui).response.rect.size()
}

fn path(ui: &mut Ui) -> Vec2 {
    let crumbs = [Entry::new(0u8, "Home"), Entry::new(1u8, "Photos")];
    BreadcrumbBar::new("Path", &crumbs).show(ui).response.rect.size()
}

/// The height `row` has in a menu whose icons are at `percent` of the control's. The rows are as wide as the menu.
fn menu_row(ui: &mut Ui, percent: u16, row: fn(&mut Ui) -> Vec2) -> Vec2 {
    let mut size = Vec2::ZERO;
    let scale = |scope: &mut Overrides| _ = scope.values.set(MenuIconScale::new(percent));
    with_env(ui, scale, |ui| {
        Menu::inline("Menu").show(ui, |ui, _| size = row(ui));
    });
    vec2(0.0, size.y)
}

fn field_row(ui: &mut Ui) -> Vec2 {
    let field = TextField::new("File suffix", Bind::given(String::new()));
    MenuFieldRow::new("Suffix", field, |_| {}).show(ui).response.rect.size()
}

fn item(ui: &mut Ui) -> Vec2 {
    MenuItem::new("Copy").icon(IconId::new("eye")).show(ui).response.rect.size()
}

fn detailed_item(ui: &mut Ui) -> Vec2 {
    MenuItem::new("Copy").icon(IconId::new("eye")).detail("To the clipboard").show(ui).response.rect.size()
}

/// A fixture with the app's `sizes`.
fn sized(density: Size, sizes: &str, show: impl FnMut(&mut Ui) + 'static) -> Fixture {
    let mut root = RootEnv::new();
    root.sizes = Arc::new(AppSizes::parse(format!("{{ \"all\": {{ {sizes} }} }}").as_bytes()).expect("valid app sizes"));
    let mut fixture = Fixture::new(show);
    fixture.root(root).density(density).room(vec2(300.0, 300.0));
    fixture
}

type Shown = fn(&mut Ui) -> Vec2;

/// The same size at each of `SCALES`.
const fn every(x: f32, y: f32) -> [Vec2; 3] {
    [vec2(x, y); 3]
}

#[trial]
fn an_apps_sizes_alone_leave_every_measure_to_the_tokens() {
    const NARROW: &str = r#""size.icon.glyph_sm": 10, "size.icon.glyph_md": 12, "size.icon.sm": 12, "size.icon.md": 12, "size.groove": 16"#;
    let rows: [(&str, &str, Shown, [Vec2; 3]); 20] = [
        ("faced row, high thumbs", r#""size.handle.md": 20"#, |ui| row().track_face(face()).show(ui).edit.response.rect.size(), every(128.0, 26.0)),
        ("faced row, thick spans", r#""size.ramp.groove": 20"#, |ui| row().track_face(face()).show(ui).edit.response.rect.size(), every(128.0, 26.0)),
        ("row, high thumbs", r#""size.handle.md": 28"#, |ui| row().show(ui).edit.response.rect.size(), every(128.0, 24.0)),
        ("faced slider", r#""size.ramp.groove": 30"#, |ui| slider().track_face(face()).show(ui).response.rect.size(), every(128.0, 24.0)),
        (
            "faced vertical slider",
            r#""size.ramp.groove": 30"#,
            |ui| slider().axis(Axis::Y).track_face(face()).show(ui).response.rect.size(),
            every(24.0, 128.0),
        ),
        (
            "vertical slider with captions",
            NARROW,
            |ui| slider().axis(Axis::Y).marks_labelled([(0.0, "0.00"), (100.0, "1.00")]).show(ui).response.rect.size(),
            every(38.4, 128.0),
        ),
        (
            "span with a thick bar",
            r#""size.handle.sm": 28"#,
            |ui| range().form(RangeSliderForm::Span).show(ui).response.rect.size(),
            every(128.0, 24.0),
        ),
        ("faced range", r#""size.ramp.groove": 30"#, |ui| range().track_face(face()).show(ui).response.rect.size(), every(128.0, 24.0)),
        ("large stars", r#""size.icon.md": 28, "size.icon.lg": 28"#, |ui| rating(ui, ControlSize::Md), every(120.0, 24.0)),
        ("large small stars", r#""size.icon.sm": 22, "size.icon.md": 22, "size.icon.lg": 22"#, |ui| rating(ui, ControlSize::Sm), every(100.0, 20.0)),
        (
            "large chevrons",
            r#""size.icon.sm": 30, "size.icon.md": 30, "size.icon.lg": 30"#,
            path,
            [vec2(106.9, 15.0), vec2(106.9, 15.2), vec2(106.9, 14.8)],
        ),
        (
            "lamp with a large face",
            r#""size.icon.sm": 28, "size.icon.md": 28, "size.icon.lg": 28"#,
            |ui| Switch::new(Bind::given(true)).look(SwitchLook::Lamp).label("Mute").show(ui).response.rect.size(),
            every(20.0, 24.0),
        ),
        (
            "tab with a large icon",
            r#""size.icon.sm": 32, "size.icon.md": 32, "size.icon.lg": 32"#,
            |ui| vec2(0.0, Tab::new("Map").icon(IconId::new("eye")).show(ui).response.rect.height()),
            every(0.0, 26.0),
        ),
        (
            "field with a large glyph",
            r#""size.icon.sm": 32, "size.icon.md": 32, "size.icon.lg": 32"#,
            |ui| vec2(0.0, TextField::new("Name", Bind::given(String::new())).leading(IconId::new("eye")).show(ui).response.rect.height()),
            every(0.0, 24.0),
        ),
        ("menu field row", "", |ui| menu_row(ui, 100, field_row), every(0.0, 24.0)),
        ("menu field row, larger menu icons", "", |ui| menu_row(ui, 200, field_row), every(0.0, 24.0)),
        ("menu row", "", |ui| menu_row(ui, 100, item), every(0.0, 24.0)),
        ("menu row, larger menu icons", "", |ui| menu_row(ui, 200, item), every(0.0, 40.0)),
        ("menu row with a detail", "", |ui| menu_row(ui, 100, detailed_item), [vec2(0.0, 29.0), vec2(0.0, 28.8), vec2(0.0, 29.2)]),
        ("menu row with a detail, larger menu icons", "", |ui| menu_row(ui, 200, detailed_item), [vec2(0.0, 45.0), vec2(0.0, 44.8), vec2(0.0, 45.2)]),
    ];
    let mut wrong = Vec::new();
    for (name, sizes, show, expected) in rows {
        let seen = Rc::new(Cell::new(Vec2::ZERO));
        let out = seen.clone();
        let mut fixture = sized(Size::Compact, sizes, move |ui| {
            Stack::new().show(ui, |ui, _| seen.set(show(ui)));
        });
        for (scale, expected) in SCALES.into_iter().zip(expected) {
            fixture.pixels_per_point(scale).settle();
            if (out.get() - expected).abs().max_elem() > 0.06 {
                wrong.push(format!("{name} at {scale}: {:?}, not {expected:?}", out.get()));
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// The corner radius drawn at the top left of what `shapes` draw in `at`: how far from the left edge the top edge starts.
fn corner(shapes: &[Shape], at: Rect, scale: f32) -> f32 {
    let mut mesh = Mesh::default();
    let mut tessellator = Tessellator::new(scale, TessellationOptions { feathering: false, ..Default::default() }, [1, 1], Vec::new());
    for shape in shapes {
        let bounds = match shape {
            Shape::Rect(rect) => rect.rect,
            Shape::Mesh(mesh) => mesh.calc_bounds(),
            _ => continue,
        };
        if at.expand(1.0).contains_rect(bounds) {
            tessellator.tessellate_shape(shape.clone(), &mut mesh);
        }
    }
    let bounds = mesh.calc_bounds();
    let top = mesh.vertices.iter().filter(|vertex| vertex.pos.y - bounds.top() < 0.01).map(|vertex| vertex.pos.x);
    top.fold(f32::INFINITY, f32::min) - bounds.left()
}

/// The corners at each of `SCALES`.
type Corners = [f32; 3];

#[trial]
fn a_radio_and_a_switch_are_rounded_as_half_their_token_in_whole_points() {
    let flat = ThemeId::parse("craft.graphite").expect("a theme id");
    let bevelled = ThemeId::parse("craft.classic").expect("a theme id");
    // The side of the mark, and the corners at `SCALES` under the flat and the bevelled theme.
    let rows: [(Size, ControlSize, &str, f32, [Corners; 2]); 6] = [
        (Size::Compact, ControlSize::Md, "", 16.0, [[8.0; 3]; 2]),
        (Size::Compact, ControlSize::Sm, "", 12.0, [[6.0; 3]; 2]),
        (Size::Comfortable, ControlSize::Md, "", 18.0, [[9.0, 9.2, 9.14], [9.0; 3]]),
        (Size::Comfortable, ControlSize::Sm, "", 14.0, [[7.0, 7.2, 7.14], [7.0; 3]]),
        (Size::Compact, ControlSize::Md, r#""size.icon.md": 14.5"#, 14.5, [[7.4, 7.2, 7.14], [7.0; 3]]),
        (Size::Compact, ControlSize::Md, r#""size.icon.md": 14.9"#, 14.9, [[7.4; 3], [7.0; 3]]),
    ];
    let mut wrong = Vec::new();
    for (density, size, sizes, side, expected) in rows {
        // Both start on a whole pixel at every scale.
        let radio = Rect::from_min_size(Pos2::new(20.0, 20.0), Vec2::splat(side));
        let switch = Rect::from_min_size(Pos2::new(20.0, 100.0), vec2(2.0 * side, side));
        let mut fixture = sized(density, sizes, move |ui| {
            RadioGroup::new("Group", Bind::given(1u8)).show(ui, |ui, _| Radio::new(0u8).label("One").size(size).show_at(ui, radio));
            Switch::new(Bind::given(false)).label("On").size(size).show_at(ui, switch);
        });
        for (theme, expected) in [&flat, &bevelled].into_iter().zip(expected) {
            for (scale, expected) in SCALES.into_iter().zip(expected) {
                fixture.theme_id(theme.clone()).theme(Mode::Light, Contrast::Standard).pixels_per_point(scale).settle();
                let shapes = fixture.frame_shapes();
                for (name, at) in [("radio", radio), ("switch", switch)] {
                    let drawn = corner(&shapes, at, scale);
                    // Nothing drawn there has no corner: `drawn` is then not a number, and no comparison would report it.
                    if !drawn.is_finite() || (drawn - expected).abs() > 0.01 {
                        wrong.push(format!("{name} {side} high at {scale} under {theme:?}: {drawn}, not {expected}"));
                    }
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}
