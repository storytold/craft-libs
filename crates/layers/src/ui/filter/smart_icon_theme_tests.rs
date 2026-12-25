//! photocraft#18649: the filter's Smart Object and library buttons and the thumbnail badge choose their glyph by the
//! scope's light or dark mode, never by pointer state.

use craft_layers::testing;
use craft_layers::ui::filter::{FilterBy, LayerFilter, LayerFilterBar, SmartKind};
use craft_layers::ui::mock::FakeLayers;
use craft_layers::ui::options::LayersSettings;
use craft_layers::ui::panel::LayersPanel;
use craft_layers::ui::tree::{LayerInfo, LayerKind, LayerPart, ThumbBadge};
use craft_theme::{Contrast, Mode};
use craft_ui::contract::{Bind, ShowContainer as _, ThemeScope, Tracked};
use craft_ui::layout_components::Stack;
use craft_ui::list::ThumbSize;
use craft_ui::runtime::env::Env;
use craft_ui::testing::pointer::{moved, press, release};
use craft_ui::testing::{Fixture, trial};
use egui::{Pos2, Rect, Shape, TextureId, Vec2};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

const SMART: &str = "Filter for smart objects";
const EMBEDDED: &str = "Filter for embedded smart objects";
const LIBRARY: &str = "Filter for smart objects linked in library";
const OUT_OF_DATE: &str = "Filter for linked smart objects that are out of date";
const PLACED: &str = "Placed";

type Glyph = (TextureId, [u32; 4]);

struct Rig {
    fixture: Fixture,
    filter: Rc<RefCell<LayerFilter>>,
    mode: Rc<Cell<Mode>>,
    enabled: Rc<Cell<bool>>,
    info: LayerInfo,
}

fn rig(by: FilterBy, local: Mode, root: Mode) -> Rig {
    let mut initial = LayerFilter::default();
    initial.by = by;
    let filter = Rc::new(RefCell::new(initial));
    let mode = Rc::new(Cell::new(local));
    let enabled = Rc::new(Cell::new(true));
    let (shown, scope, accepts) = (Rc::clone(&filter), Rc::clone(&mode), Rc::clone(&enabled));
    let mut info = LayerInfo::new(PLACED, LayerKind::SmartObject);
    info.thumb_badge = Some(ThumbBadge::SmartObject);
    let mut tree = FakeLayers::default();
    tree.add(None, info.clone(), false);
    let tree = Tracked::new(tree);
    let mut settings = LayersSettings::default();
    settings.options.thumbnail_size = ThumbSize::Large;
    let mut fixture = Fixture::new(move |ui| {
        let _ = Stack::new().theme(ThemeScope::new().mode(scope.get())).show(ui, |ui, _| {
            let _ = LayerFilterBar::new(Bind::bound(&mut *shown.borrow_mut())).enabled(accepts.get()).show(ui);
            let _ = LayersPanel::new(&tree).settings(&settings).filter_bar(false).show(ui);
        });
    });
    fixture.theme(root, Contrast::Standard).room(Vec2::new(420.0, 560.0)).settle();
    Rig { fixture, filter, mode, enabled, info }
}

/// Icon texture/UV identity ignores ink, screen position and the control's surrounding plate.
fn glyphs(shapes: &[Shape], cell: Rect) -> Vec<Glyph> {
    shapes
        .iter()
        .filter_map(|shape| match shape {
            Shape::Mesh(mesh) if mesh.texture_id != TextureId::default() && cell.contains_rect(mesh.calc_bounds()) => {
                let uv = mesh.vertices.iter().fold(Rect::NOTHING, |r, v| r.union(Rect::from_min_max(v.uv, v.uv)));
                Some((mesh.texture_id, [uv.min.x, uv.min.y, uv.max.x, uv.max.y].map(f32::to_bits)))
            }
            Shape::Rect(rect) if cell.contains_rect(rect.rect) => {
                let brush = rect.brush.as_ref().filter(|brush| brush.fill_texture_id != TextureId::default())?;
                let uv = brush.uv;
                Some((brush.fill_texture_id, [uv.min.x, uv.min.y, uv.max.x, uv.max.y].map(f32::to_bits)))
            }
            _ => None,
        })
        .collect()
}

fn button(fixture: &mut Fixture, name: &str) -> Vec<Glyph> {
    let rect = fixture.by_label(name).expect("the named filter button").rect;
    let glyph = glyphs(&fixture.frame_shapes(), rect);
    assert!(!glyph.is_empty(), "{name} draws an icon");
    glyph
}

fn badge(rig: &mut Rig) -> Glyph {
    let row = rig.fixture.by_label(PLACED).expect("the smart layer row");
    let rect = testing::thumb_rect(rig.fixture.ctx(), row.node.into(), &rig.info, LayerPart::Pixels).expect("the smart layer thumbnail");
    // The corner badge is painted after the tile's central placeholder glyph.
    *glyphs(&rig.fixture.frame_shapes(), rect).last().expect("the thumbnail paints its badge")
}

#[trial]
fn smart_icons_and_thumbnail_badge_follow_the_scope_and_repaint_when_it_changes() {
    for root in [Mode::Dark, Mode::Light] {
        let mut rig = rig(FilterBy::Kind, Mode::Light, root);
        assert_eq!(Env::of_root(rig.fixture.ctx()).view().mode(), root);
        let light = button(&mut rig.fixture, SMART);
        let light_badge = badge(&mut rig);
        let others = ["Filter for pixel layers", "Filter for adjustment layers", "Filter for type layers", "Filter for shape layers"];
        let unchanged: Vec<_> = others.iter().map(|name| button(&mut rig.fixture, name)).collect();
        rig.mode.set(Mode::Dark);
        rig.fixture.settle();
        assert_ne!(button(&mut rig.fixture, SMART), light, "the scoped mode changes the Smart Object silhouette");
        assert_ne!(badge(&mut rig), light_badge, "the content painter reads its local scope, even with a different root mode");
        for (name, expected) in others.iter().zip(&unchanged) {
            assert_eq!(&button(&mut rig.fixture, name), expected, "{name} keeps its shape");
        }
        rig.mode.set(Mode::Light);
        rig.fixture.settle();
        assert_eq!(button(&mut rig.fixture, SMART), light);
        assert_eq!(badge(&mut rig), light_badge);
        assert_eq!(rig.filter.borrow().by, FilterBy::Kind);
        assert!(rig.filter.borrow().kinds.is_empty(), "theme changes do not select a kind");
    }
}

#[trial]
fn embedded_smart_icon_keeps_its_variant_on_hover_press_selection_and_disable() {
    for (local, root) in [(Mode::Light, Mode::Dark), (Mode::Dark, Mode::Light)] {
        let mut rig = rig(FilterBy::SmartObject, local, root);
        let base = button(&mut rig.fixture, EMBEDDED);
        let linked = button(&mut rig.fixture, "Filter for smart objects linked locally");
        let missing = button(&mut rig.fixture, "Filter for linked smart objects that are missing");
        let library = button(&mut rig.fixture, LIBRARY);
        let out_of_date = button(&mut rig.fixture, OUT_OF_DATE);
        let rect = rig.fixture.by_label(EMBEDDED).expect("the embedded toggle").rect;
        rig.fixture.frame(vec![moved(rect.center())]).advance(1.0).settle();
        assert_eq!(button(&mut rig.fixture, EMBEDDED), base, "hover keeps the theme variant");
        let down = rig.fixture.frame_shapes_with(vec![press(rect.center())]);
        assert_eq!(glyphs(&down, rect), base, "the down frame keeps the theme variant");
        rig.fixture.frame(vec![release(rect.center())]).settle();
        assert_eq!(rig.filter.borrow().smart, [SmartKind::Embedded]);
        assert_eq!(button(&mut rig.fixture, EMBEDDED), base, "selection keeps the theme variant");
        rig.fixture.frame(vec![moved(Pos2::new(700.0, 500.0))]).settle();
        rig.enabled.set(false);
        rig.fixture.settle();
        assert_eq!(button(&mut rig.fixture, EMBEDDED), base, "dimmed keeps the theme variant");
        rig.mode.set(root);
        rig.fixture.settle();
        assert_ne!(button(&mut rig.fixture, EMBEDDED), base, "the disabled icon still follows a theme change");
        assert_eq!(button(&mut rig.fixture, "Filter for smart objects linked locally"), linked);
        assert_eq!(button(&mut rig.fixture, "Filter for linked smart objects that are missing"), missing);
        assert_eq!(button(&mut rig.fixture, OUT_OF_DATE), out_of_date, "the out-of-date icon keeps its shape");
        assert_ne!(button(&mut rig.fixture, LIBRARY), library, "the library button's glyph follows the theme too");
        assert_eq!(rig.filter.borrow().by, FilterBy::SmartObject);
        assert_eq!(rig.filter.borrow().smart, [SmartKind::Embedded], "the theme change keeps the selection");
        assert!(rig.filter.borrow().kinds.is_empty());
    }
}
