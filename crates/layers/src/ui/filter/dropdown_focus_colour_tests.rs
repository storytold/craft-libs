//! photocraft#18650: after a mouse pick in the filter-type dropdown, its 1 px focus edge in PhotoCraft's grey themes
//! starts from the reference application's measured blue and keeps the 3:1 focus contrast on every surface it marks.

use craft_host::{AppInfo, Host};
use craft_layers::ui::filter::{FilterBy, LayerFilter, LayerFilterBar};
use craft_theme::{Contrast, Mode, Rgba, ThemeId, contrast_ratio};
use craft_ui::contract::Bind;
use craft_ui::runtime::env::Env;
use craft_ui::testing::{Fixture, trial};
use egui::{Rect, Shape, Vec2};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

/// The type select, named after the type its face shows: Kind before the pick, Smart Object after it.
const FILTER_TYPE: &str = "Kind filter type";
const PICKED_FILTER_TYPE: &str = "Smart Object filter type";
const SMART_OBJECT: &str = "Smart Object";

/// How close the Light theme's edge comes to its measured blue, in levels per channel.
const FEW_LEVELS: u8 = 3;

/// PhotoCraft's grey themes: the built-in, its mode, and the focus blue measured in the reference application.
const THEMES: [(&str, &str, Mode, &str); 4] = [
    ("Dark", "craft.pro", Mode::Dark, "#0f64d2"),
    ("Medium Dark", "craft.pro-medium-gray", Mode::Dark, "#0f64d2"),
    ("Medium Light", "craft.pro-light-gray", Mode::Light, "#1473e6"),
    ("Light", "craft.pro", Mode::Light, "#1e76e3"),
];

/// The filter bar alone in `theme` and `mode`, under a host for `app` when one is given.
fn rig(theme: &str, mode: Mode, app: Option<&'static str>) -> (Fixture, Rc<RefCell<LayerFilter>>) {
    let filter = Rc::new(RefCell::new(LayerFilter::default()));
    let shown = Rc::clone(&filter);
    let mut fixture = Fixture::new(move |ui| {
        let _ = LayerFilterBar::new(Bind::bound(&mut *shown.borrow_mut())).show(ui);
    });
    // Room for the open list below the bar, so every entry can be clicked.
    fixture.theme(mode, Contrast::Standard).theme_id(ThemeId::parse(theme).expect("a built-in theme id")).room(Vec2::new(420.0, 560.0));
    if let Some(id) = app {
        fixture.host(Arc::new(Host::builder(AppInfo { id, name: "App", version: "0" }).build()));
    }
    fixture.settle();
    (fixture, filter)
}

/// The colours of every outline painted around `field`: its edge, and a ring when one is drawn.
fn outlines(shapes: &[Shape], field: Rect, out: &mut Vec<Rgba>) {
    for shape in shapes {
        match shape {
            Shape::Vec(inner) => outlines(inner, field, out),
            Shape::Rect(rect)
                if field.expand(4.0).contains_rect(rect.rect)
                    && rect.rect.width() >= field.width() * 0.5
                    && rect.stroke.width > 0.0
                    && rect.stroke.color.a() > 0 =>
            {
                out.push(Rgba::from(rect.stroke.color));
            }
            _ => {}
        }
    }
}

/// The summed per-channel distance between two opaque colours.
fn distance(a: Rgba, b: Rgba) -> u32 {
    a.0.iter().zip(b.0.iter()).take(3).map(|(x, y)| u32::from(x.abs_diff(*y))).sum()
}

#[trial]
fn a_mouse_pick_shows_the_focus_edge_from_the_measured_blue_at_three_to_one() {
    for (name, theme, mode, measured) in THEMES {
        let measured = Rgba::from_hex(measured).expect("a measured colour");
        let (mut fixture, filter) = rig(theme, mode, Some("photocraft"));

        let field = fixture.by_label(FILTER_TYPE).expect("the filter-type dropdown");
        fixture.click(&field).settle();
        let entry = fixture.by_label(SMART_OBJECT).expect("the Smart Object entry of the open list");
        fixture.click(&entry).settle();
        assert_eq!(filter.borrow().by, FilterBy::SmartObject, "{name}: the mouse picked Smart Object");

        let colors = Env::of_root(fixture.ctx()).tokens.color;
        let focus = colors.line.focus;
        let field = fixture.by_label(PICKED_FILTER_TYPE).expect("the filter-type dropdown after the pick").rect;
        let mut painted = Vec::new();
        outlines(&fixture.frame_shapes(), field, &mut painted);
        assert!(painted.contains(&focus), "{name}: the dropdown's edge after the pick is line.focus {focus:?}; painted {painted:?}");

        let surfaces = [colors.surface.background, colors.surface.panel, colors.surface.chrome, colors.surface.raised, colors.surface.sunken];
        for surface in surfaces {
            let ratio = contrast_ratio(focus, surface);
            assert!(ratio >= 3.0, "{name}: the focus edge {focus:?} reaches 3:1 on {surface:?}, not {ratio:.2}");
        }

        // The suite's own focus colour in the same theme, which apps without PhotoCraft's measurements keep.
        let (plain, _) = rig(theme, mode, None);
        let suite = Env::of_root(plain.ctx()).tokens.color.line.focus;
        let (ours, theirs) = (distance(focus, measured), distance(suite, measured));
        assert!(ours <= theirs, "{name}: the focus edge {focus:?} lies no farther from the measured {measured:?} than the suite's {suite:?}");
        match name {
            "Light" => {
                let off = focus.0.iter().zip(measured.0.iter()).take(3).map(|(x, y)| x.abs_diff(*y)).max().unwrap_or(0);
                assert!(off <= FEW_LEVELS, "{name}: the measured blue already reaches 3:1, so the edge is {measured:?}, not {focus:?}");
            }
            "Dark" | "Medium Light" => {
                assert!(ours < theirs, "{name}: the focus edge {focus:?} moves toward the measured {measured:?} from the suite's {suite:?}");
            }
            // Every blue of the measured hue that reaches 3:1 on this mid-grey panel is as light as the suite's.
            _ => {}
        }
    }
}
