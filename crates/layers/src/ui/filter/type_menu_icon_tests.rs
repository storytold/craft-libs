//! The filter type's leading icon, Kind-only tooltip, accessible name and the panel's conditional separator.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use craft_layers::ui::filter::{FilterBy, LayerFilter, LayerFilterBar};
use craft_layers::ui::mock::FakeLayers;
use craft_layers::ui::options::LayersSettings;
use craft_layers::ui::panel::LayersPanel;
use craft_theme::{ColorToken, Contrast, Mode, Rgba, ThemeId, relative_luminance};
use craft_ui::contract::{Bind, ShowContainer as _, Tracked};
use craft_ui::layout_components::Stack;
use craft_ui::runtime::env::{Env, ThemeScope, with_env};
use craft_ui::testing::pointer::moved;
use craft_ui::testing::{Fixture, trial};
use egui::{Color32, Rect, Shape, vec2};

fn color(value: Rgba) -> Color32 {
    let [r, g, b, a] = value.0;
    Color32::from_rgba_unmultiplied(r, g, b, a)
}

#[trial]
fn the_type_magnifier_precedes_the_label_and_uses_disabled_ink_when_disabled() {
    for mode in [Mode::Light, Mode::Dark] {
        let enabled = Rc::new(Cell::new(true));
        let showing = Rc::clone(&enabled);
        let normal_ink = Rc::new(Cell::new(Color32::TRANSPARENT));
        let normal = Rc::clone(&normal_ink);
        let mut filter = LayerFilter::default();
        let mut fixture = Fixture::new(move |ui| {
            normal.set(color(Env::of(ui).tokens.tokens().color.text.normal));
            with_env(
                ui,
                |scope| scope.enabled = Some(showing.get()),
                |ui| {
                    let _ = LayerFilterBar::new(Bind::bound(&mut filter)).show(ui);
                },
            );
        });
        fixture.theme_id(ThemeId::suite_default()).theme(mode, Contrast::Standard).settle();
        let select = fixture.by_label("Kind filter type").expect("the named type select");
        assert!(fixture.tree().name_of(select.node).is_some_and(|name| name.starts_with("Kind")));
        let text = fixture.texts().iter().find(|run| run.text == "Kind").expect("the visible type").rect;
        let leading = Rect::from_min_max(select.rect.min, egui::pos2(text.left(), select.rect.bottom()));
        let colors = |fixture: &mut Fixture| -> Vec<Color32> {
            fixture
                .frame_shapes()
                .into_iter()
                .filter_map(|shape| match shape {
                    Shape::Mesh(mesh) if leading.contains_rect(mesh.calc_bounds()) => Some(mesh.vertices.iter().map(|v| v.color).collect::<Vec<_>>()),
                    _ => None,
                })
                .flatten()
                .filter(|ink| ink.a() > 0)
                .collect()
        };
        let painted = colors(&mut fixture);
        assert!(!painted.is_empty() && painted.iter().all(|ink| *ink == normal_ink.get()), "the leading magnifier uses theme ink: {painted:?}");
        enabled.set(false);
        fixture.settle();
        let node = fixture.by_label("Kind filter type").expect("the disabled type select");
        assert!(fixture.tree().is_disabled_key(node.node));
        let dimmed = colors(&mut fixture);
        assert_eq!(dimmed.len(), painted.len(), "disabling keeps the leading magnifier geometry");
        assert!(
            dimmed.iter().zip(&painted).all(|(off, on)| off.a() > 0 && off.a() < on.a()),
            "the disabled magnifier stays visible with less ink than the enabled one: {dimmed:?} vs {painted:?}"
        );
    }
}

#[trial]
fn only_kind_has_the_translated_filter_type_tooltip() {
    for by in [FilterBy::Kind, FilterBy::Name, FilterBy::Mode] {
        let mut filter = LayerFilter::default();
        filter.by = by;
        let mut fixture = Fixture::new(move |ui| {
            let _ = LayerFilterBar::new(Bind::bound(&mut filter)).show(ui);
        });
        fixture.settle();
        let name = match by {
            FilterBy::Kind => "Kind filter type",
            FilterBy::Name => "Name filter type",
            _ => "Mode filter type",
        };
        let select = fixture.by_label(name).expect("the type select");
        fixture.frame(vec![moved(select.center())]).advance(craft_ui::contract::tooltip::DELAY).settle();
        let tooltip = fixture.texts().iter().any(|run| run.text == "Filter layers by type");
        assert_eq!(tooltip, by == FilterBy::Kind, "other types retain no tooltip");
    }
}

#[trial]
fn the_filter_separator_spans_the_panel_is_one_pixel_and_hides_with_the_row() {
    for mode in [Mode::Light, Mode::Dark] {
        let settings = Rc::new(RefCell::new(LayersSettings::default()));
        let shown = Rc::clone(&settings);
        let panel = Rc::new(Cell::new(Rect::NOTHING));
        let bounds = Rc::clone(&panel);
        let palette = Rc::new(Cell::new((Color32::TRANSPARENT, 0.0)));
        let colors = Rc::clone(&palette);
        let tree = Tracked::new(FakeLayers::sample());
        let mut fixture = Fixture::new(move |ui| {
            let env = Env::of(ui);
            let c = &env.tokens.tokens().color;
            colors.set((color(c.surface.panel), relative_luminance(c.surface.panel)));
            bounds.set(LayersPanel::new(&tree).settings(&shown.borrow()).show(ui).response.rect);
        });
        fixture.room(vec2(400.0, 560.0)).theme_id(ThemeId::suite_default()).theme(mode, Contrast::Standard).settle();
        let select = fixture.by_label("Kind filter type").expect("the filter row").rect;
        let opacity = fixture.by_label("Opacity").expect("the blend row").rect;
        let rules: Vec<_> = fixture
            .frame_shapes()
            .into_iter()
            .filter_map(|shape| match shape {
                Shape::LineSegment { points, stroke }
                    if (points[0].y - points[1].y).abs() < 0.01
                        && points[0].y > select.bottom()
                        && points[0].y < opacity.top()
                        && (points[1].x - points[0].x).abs() >= panel.get().width() - 1.0 =>
                {
                    Some((points, stroke))
                }
                _ => None,
            })
            .collect();
        assert_eq!(rules.len(), 1, "one full-width separator below the filter row");
        let (_, stroke) = rules[0];
        assert!((stroke.width * fixture.ctx().pixels_per_point() - 1.0).abs() < 0.01, "one physical pixel");
        let [r, g, b, a] = stroke.color.to_srgba_unmultiplied();
        assert!(relative_luminance(Rgba([r, g, b, a])) < palette.get().1, "the themed line is darker than the panel");
        // Other panel rows also paint full-width rules in this color; only the filter rule disappears.
        let full_rule_count = |fixture: &mut Fixture| {
            fixture.frame_shapes().iter().filter(|shape| matches!(shape, Shape::LineSegment { points, stroke: line }
                if (points[0].y - points[1].y).abs() < 0.01 && (points[1].x - points[0].x).abs() >= panel.get().width() - 1.0 && line.color == stroke.color)).count()
        };
        let before = full_rule_count(&mut fixture);
        settings.borrow_mut().show_filters = false;
        fixture.settle();
        assert!(fixture.by_label("Kind filter type").is_none(), "Show Filters off hides the row");
        assert_eq!(full_rule_count(&mut fixture) + 1, before, "Show Filters off removes only its separator");
    }
}

#[trial]
fn the_filter_separator_keeps_visible_ink_when_the_surfaces_match() {
    let mut def = craft_theme::builtins()[0].clone();
    let surface = Rgba::rgb(0x53, 0x53, 0x53);
    let divider = Rgba::rgb(0xee, 0xee, 0xee);
    def.pins.dark = [
        (ColorToken::SurfacePanel, surface),
        (ColorToken::SurfaceSunken, surface),
        (ColorToken::SurfaceBackground, surface),
        (ColorToken::LineDivider, divider),
    ]
    .into_iter()
    .collect();
    let scope = ThemeScope::new().theme(std::sync::Arc::new(def)).mode(Mode::Dark).contrast(Contrast::Standard);
    let tree = Tracked::new(FakeLayers::sample());
    let mut fixture = Fixture::new(move |ui| {
        Stack::new().fill().theme(scope.clone()).show(ui, |ui, _| {
            let env = Env::of(ui);
            let colors = &env.tokens.tokens().color;
            assert_eq!(colors.surface.panel, surface);
            assert_eq!(colors.surface.sunken, surface);
            assert_eq!(colors.surface.background, surface);
            assert_eq!(colors.line.divider, divider);
            let _ = LayersPanel::new(&tree).show(ui);
        });
    });
    fixture.room(vec2(400.0, 560.0)).settle();
    let filter = fixture.by_label("Kind filter type").expect("the filter row").rect;
    let opacity = fixture.by_label("Opacity").expect("the blend row").rect;
    assert!(fixture.frame_shapes().iter().any(|shape| matches!(shape, Shape::LineSegment { points, stroke }
        if points[0].y == points[1].y && points[0].y > filter.bottom() && points[0].y < opacity.top()
            && (points[1].x - points[0].x).abs() >= filter.width() && stroke.color == color(divider))));
}
