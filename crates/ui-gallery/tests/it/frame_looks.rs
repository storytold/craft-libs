//! The parts of a component that are neither text nor icon take an app's values (`Adjust`): each row sets one value on
//! a component that draws the part, whose paint then changes and stays inside the component. A value that shows only
//! beside another is compared with the other alone.

use craft_behavior::PartKey;
use craft_color_ui::ui::ColorSamplerMarksStyle;
use craft_draw::ui::PerspectiveCropStyle;
use craft_draw::ui::adjust_handles::AdjustHandlesStyle;
use craft_draw::ui::artboard::ArtboardOverlayStyle;
use craft_draw::ui::pen::BezierStyle;
use craft_draw::ui::slice::SliceOverlayStyle;
use craft_draw::ui::symmetry::SymmetryOverlayStyle;
use craft_draw::ui::transform::TransformBoxStyle;
use craft_imaging::ui::blur_pins::BlurPinsStyle;
use craft_imaging::ui::curve::CurveGraphStyle;
use craft_imaging::ui::histogram::HistogramStyle;
use craft_imaging::ui::vanishing_point::VanishingPointStyle;
use craft_imaging::ui::warp::perspective::PerspectiveWarpStyle;
use craft_imaging::ui::warp::{CylinderWarpStyle, WarpBendStyle, WarpGridStyle};
use craft_menu::ribbon::RibbonRowStyle;
use craft_review::ui::AnnotationOverlayStyle;
use craft_text::ui::path_text::PathTextMarkersStyle;
use craft_timeline::ui::ClipLook;
use craft_ui::buttons::Button;
use craft_ui::canvas_controls::{HoverRectLine, OutlineStyle};
use craft_ui::choice::{Checkbox, SwatchRoom, SwatchTable, SwatchTableStyle};
use craft_ui::contract::{
    Bind, Change, ContainerStyle, FieldLayout, Pad, PanelRules, Props as _, Role, Scroll, SectionRhythm, Show as _, ShowContainer as _, Sizing,
    pad_of,
};
use craft_ui::dialog::{Dialog, DialogFrame, DialogFrameStyle, Prompt};
use craft_ui::display::Text;
use craft_ui::docking::{DockGroupStyle, FloatingGroupLook, FloatingGroupStyle};
use craft_ui::form::{Field, FieldRowStyle};
use craft_ui::layout_components::Stack;
use craft_ui::list::{ListRowStyle, ListStyle, StripeLook, UndoListStyle};
use craft_ui::runtime::env::{Label, Overrides, with_env};
use craft_ui::sections::{DialogRole, FooterButton, Panel, PanelStyle, Section, SectionStyle, TitleActionLook, TitleRow};
use craft_ui::shell::{GreetingInset, RecentSort, RecentView, StartLayout, StartLink, StartScreen, StartScreenStyle};
use craft_ui::style::{
    Adjust, HandleShape, RuleLook, RuleWidth, ScrollBarLook, ScrollFades, ScrollStyle, StyleColor, StyleCx, SurfaceKind, SurfaceLook, ZoomEnds,
    panel_rule_look,
};
use craft_ui::table::TableStyle;
use craft_ui::tabs::TabStripStyle;
use craft_ui::testing::pointer::moved;
use craft_ui::testing::{Fixture, trial};
use craft_ui::text::TextField;
use craft_ui::tile_grid::TileGridStyle;
use craft_ui_gallery::viewer::display_name;
use egui::{Rect, Shape, Ui, Vec2, pos2};
use std::cell::Cell;
use std::collections::HashMap;
use std::rc::Rc;

type Scope = fn(&mut Overrides);

/// Makes a fixture, plain or in a scope.
type Make = Box<dyn Fn(Option<Scope>) -> Fixture>;

/// A story and, once a row has asked for it, what it paints before a value is set.
struct Plain {
    name: String,
    make: Make,
    paint: Option<(String, Rect)>,
}

/// What draws a part: the stories of a component, or a scene where no story shows it.
#[derive(Clone, Copy)]
enum Drawn {
    By(&'static str),
    /// One story of a component: the only one that shows the part, or one of many.
    Story(&'static str, &'static str),
    /// One story with the pointer on the first of the named parts.
    Hovered(&'static str, &'static str, &'static str),
    Scene(fn(&mut Ui)),
}

impl Drawn {
    fn name(self) -> String {
        match self {
            Drawn::By(component) => component.to_owned(),
            Drawn::Story(component, story) => format!("{component}, {story}"),
            Drawn::Hovered(component, story, part) => format!("{component}, {story}, with the pointer on a {part}"),
            Drawn::Scene(scene) => format!("scene {:p}", scene as *const ()),
        }
    }
}

/// A value, the scope that sets it, the scope it is compared with (`None` for a plain one), and what draws the part.
struct Row {
    value: &'static str,
    set: Scope,
    base: Option<(&'static str, Scope)>,
    drawn: Drawn,
}

/// `adjusts!(NAME: Style, |style, cx| ..)`: a scope that runs the change.
macro_rules! adjusts {
    ($(#[$doc:meta])* $name:ident: $style:ty, $apply:expr) => {
        $(#[$doc])*
        const $name: Scope = |scope| {
            static CHANGE: Adjust<$style> = Adjust::new(concat!("test.frame.", stringify!($name)), $apply);
            scope.adjust(&CHANGE);
        };
    };
}

/// Both bars, which most changes set alike.
fn bars(style: &mut ScrollStyle) -> [&mut ScrollBarLook; 2] {
    [&mut style.floating, &mut style.docked]
}

fn ink(cx: &StyleCx<'_>) -> StyleColor {
    cx.color(cx.tokens.color.text.normal)
}

/// The scroll bars of a canvas, at a zoom at which both show.
const CANVAS_BARS: Drawn = Drawn::Story("CanvasScrollbars", "bars_overflowing_zoomed");

/// A list with more rows than it shows.
const LONG_LIST: Drawn = Drawn::Story("List", "list_many");

/// How thick the wide bars are.
const WIDE: f32 = 26.0;

adjusts!(WIDE_BARS: ScrollStyle, |style, _| bars(style).into_iter().for_each(|bar| bar.thickness = WIDE));
adjusts!(THUMB_WIDTH: ScrollStyle, |style, _| {
    bars(style).into_iter().for_each(|bar| bar.thumb_width = craft_ui::style::Stateful::new(5.0));
});
adjusts!(THUMB_INK: ScrollStyle, |style, cx| bars(style).into_iter().for_each(|bar| bar.thumb.off.rest = ink(cx)));
adjusts!(TRACK_INK: ScrollStyle, |style, cx| bars(style).into_iter().for_each(|bar| bar.track.off.rest = ink(cx)));
adjusts!(
    /// Nothing of a bar shows until the pointer is on it.
    HIDDEN_BARS: ScrollStyle, |style, cx| {
        let clear = cx.color(craft_theme::Rgba::TRANSPARENT);
        for bar in bars(style) {
            bar.track.off.rest = clear;
            bar.thumb.off.rest = clear;
        }
    }
);
adjusts!(LONG_THUMBS: ScrollStyle, |style, _| bars(style).into_iter().for_each(|bar| bar.min_thumb = 120.0));
adjusts!(EDGE_INK: ScrollStyle, |style, cx| [&mut style.fade, &mut style.rows_fade].into_iter().for_each(|fade| fade.line = Some(ink(cx))));
adjusts!(EDGE_WIDTH: ScrollStyle, |style, _| [&mut style.fade, &mut style.rows_fade].into_iter().for_each(|fade| fade.line_width = 3.0));
adjusts!(GRIPS: ScrollStyle, |style, cx| style.zoom_grips = Some((cx.color(cx.tokens.color.accent.fill), ink(cx), 1.0)));
adjusts!(ROOM_BEFORE_RULE: ContainerStyle, |style, _| style.rule_lead = 30.0);
adjusts!(ROOM_AFTER_RULE: ContainerStyle, |style, _| style.rule_trail = 14.0);
adjusts!(GROUP_SURFACE: FloatingGroupStyle, |style, _| style.surface = SurfaceKind::Raised);
adjusts!(PAGE_PAD: StartScreenStyle, |style, _| style.page_pad = Vec2::new(60.0, 44.0));
adjusts!(RAIL_PAD: StartScreenStyle, |style, _| style.rail_pad = Vec2::new(30.0, 4.0));

/// A rule no component draws: wide, in the text's ink.
fn wide_rule(cx: &StyleCx<'_>) -> RuleLook {
    RuleLook { color: ink(cx).egui(), width: RuleWidth::Points(3.0) }
}

/// A framed surface round a whole component.
fn frame(cx: &StyleCx<'_>) -> Option<SurfaceLook> {
    let clear = craft_ui::style::Stateful::new(cx.color(craft_theme::Rgba::TRANSPARENT));
    Some(SurfaceLook::new(clear).kind(SurfaceKind::Frame))
}

macro_rules! framed {
    ($($name:ident: $style:ty),+) => { $(adjusts!($name: $style, |style, cx| style.surface = frame(cx));)+ };
}
framed!(LIST_FRAME: ListStyle, UNDO_FRAME: UndoListStyle, TABLE_FRAME: TableStyle, GRID_FRAME: TileGridStyle, SWATCH_FRAME: SwatchTableStyle);

/// `diamonds!(NAME: Style.field)`: a scope that makes the handles of that look diamonds.
macro_rules! diamonds {
    ($($name:ident: $style:ident.$field:ident),+) => {
        $(adjusts!($name: $style, |style, _| style.$field.shape = Some(HandleShape::Diamond));)+
    };
}
diamonds!(
    BOX_HANDLES: TransformBoxStyle.handle,
    DOCUMENT_HANDLES: TransformBoxStyle.document_handle,
    BOARD_HANDLES: ArtboardOverlayStyle.handle,
    SLICE_HANDLES: SliceOverlayStyle.handle,
    SYMMETRY_HANDLES: SymmetryOverlayStyle.handle,
    PATH_ANCHORS: BezierStyle.anchor,
    PATH_CONTROLS: BezierStyle.control,
    PATH_CLOSE: BezierStyle.close,
    PATH_TEXT_HANDLES: PathTextMarkersStyle.handle,
    BEND_HANDLES: WarpBendStyle.handle,
    CYLINDER_HANDLES: CylinderWarpStyle.handle,
    GRID_ANCHORS: WarpGridStyle.anchor,
    GRID_ENDS: WarpGridStyle.end,
    CROP_HANDLES: PerspectiveCropStyle.handle,
    VANISHING_HANDLES: VanishingPointStyle.handle,
    ADJUST_HANDLES: AdjustHandlesStyle.handle,
    ANNOTATION_HANDLES: AnnotationOverlayStyle.handle,
    PIN_HANDLES: BlurPinsStyle.handle
);
adjusts!(PLANE_CORNERS: PerspectiveWarpStyle, |style, _| style.corner_shape = HandleShape::Diamond);
adjusts!(CURVE_POINTS: CurveGraphStyle, |style, _| style.point_shape = Some(HandleShape::Diamond));

adjusts!(REGION_RULES: ContainerStyle, |style, cx| style.rule = Some(wide_rule(cx)));
adjusts!(RULE_ABOVE: ContainerStyle, |style, cx| {
    let mut look = panel_rule_look(cx.tokens, PanelRules::Theme);
    look.line = wide_rule(cx);
    style.rule_above_look = Some(look);
});
adjusts!(NO_RULE_ABOVE: ContainerStyle, |style, _| style.rule_above = false);
adjusts!(NO_TITLE_RULE: ContainerStyle, |style, _| {
    if style.is_of::<DialogFrameStyle>() || style.is_of::<PanelStyle>() {
        style.header_rule = false;
    }
});
adjusts!(TITLE_OFF_RULE: ContainerStyle, |style, _| style.header_lead = Some(11.0));
adjusts!(BODY_OFF_HEADER: ContainerStyle, |style, _| style.header_gap = Some(23.0));
adjusts!(FOOTER_OFF_BODY: ContainerStyle, |style, _| style.footer_gap = Some(23.0));
/// `sections!(NAME: |style, cx| ..)`: a change to sections alone.
macro_rules! sections {
    ($($name:ident: |$style:ident, $cx:ident| $change:expr;)+) => {
        $(adjusts!($name: ContainerStyle, |$style, $cx| {
            if $style.is_of::<SectionStyle>() {
                $change;
            }
        });)+
    };
}
sections! {
    BAND_FILL: |style, cx| style.header_fill = Some(cx.color(cx.tokens.color.accent.soft));
    BAND_RADIUS: |style, _cx| style.header_radius = Some(egui::CornerRadius::same(9));
    BAND_INSET: |style, _cx| style.header_inset = Some(Pad::Control);
}
const SECTION_BANDS: Scope = |scope| {
    BAND_FILL(scope);
    BAND_RADIUS(scope);
    BAND_INSET(scope);
};
/// The room over the rule under a floating window's title, and under it.
const TITLE_ROOM: [f32; 2] = [4.0, 9.0];
adjusts!(WINDOW_TITLE: ContainerStyle, |style, _| {
    if style.is_of::<FloatingGroupStyle>() {
        (style.header_lead, style.header_gap) = (Some(TITLE_ROOM[0]), Some(TITLE_ROOM[1]));
    }
});
adjusts!(STRIP_CORNERS: ContainerStyle, |style, _| style.header_radius = Some(egui::CornerRadius::same(9)));
adjusts!(TAB_BAND: TabStripStyle, |style, cx| style.surface = frame(cx));
adjusts!(TAB_RULE: TabStripStyle, |style, cx| style.rule = Some(wide_rule(cx)));
adjusts!(DOCK_TAB_RULE: DockGroupStyle, |style, cx| style.rule = Some(wide_rule(cx)));
adjusts!(STRIPE_BAR: ListRowStyle, |style, _| style.sizes.stripe = Some(StripeLook::Bar));
adjusts!(CELL_GAP: SwatchTableStyle, |style, _| style.gap = 13.0);
adjusts!(ROW_GAP: SwatchTableStyle, |style, _| style.row_gap = 11.0);
const CELL_GAPS: Scope = |scope| {
    CELL_GAP(scope);
    ROW_GAP(scope);
};
adjusts!(RIBBON_FILL: RibbonRowStyle, |style, cx| style.fill = Some(cx.color(cx.tokens.color.accent.soft)));
adjusts!(RIBBON_RADIUS: RibbonRowStyle, |style, _| style.radius = 11.0);
adjusts!(RIBBON_RULE: RibbonRowStyle, |style, cx| style.rule = Some(wide_rule(cx)));
adjusts!(QUARTERS: HistogramStyle, |style, cx| style.quarter_rule = Some(wide_rule(cx)));
adjusts!(CURVE_GRID: CurveGraphStyle, |style, _| style.look.grid = None);
adjusts!(RETICLE_DOT: ColorSamplerMarksStyle, |style, _| style.dot = 3.0);
adjusts!(TICK_GAP: ColorSamplerMarksStyle, |style, _| style.tick_gap = 4.0);
adjusts!(HOVER_EDGE: OutlineStyle, |style, _| style.rect_line = Some(HoverRectLine::EdgePixels));
adjusts!(CLIP_EDGES: ClipLook, |style, cx| style.edge = Some(wide_rule(cx)));
adjusts!(CLIP_NAMES: ClipLook, |style, _| style.name_at_top = !style.name_at_top);
adjusts!(LOCK_STRIPES: ClipLook, |style, _| style.lock_covers_lane = !style.lock_covers_lane);
adjusts!(CLIP_OUTLINES: ClipLook, |style, _| style.outline_width = 4.0);

const ROOM: Vec2 = Vec2::new(260.0, 180.0);

/// A scroll area scrolled to its start, with more rows than it shows.
fn scroll_area(ui: &mut Ui) {
    let rect = Rect::from_min_size(pos2(10.0, 10.0), ROOM);
    Stack::new().fill().scroll(Scroll::vertical()).show_at(ui, rect, |ui, _| {
        for at in 0..30 {
            Button::new(format!("Row {at}")).sizing(Sizing::FillWidth).show(ui);
        }
    });
}

fn ruled_sections(ui: &mut Ui) {
    Stack::new().show(ui, |ui, _| {
        Text::new("Fill").show(ui);
        for title in ["Stroke", "Effects"] {
            Section::fixed(title).show(ui, |ui, _| {
                Text::new("Width").show(ui);
            });
        }
    });
}

/// A start screen with room for its rail beside the page.
fn rail(ui: &mut Ui) {
    let (mut view, mut sort) = (RecentView::List, RecentSort::Opened);
    let links = [StartLink::url("Learn", None, "https://example.com/learn")];
    let wide = Rect::from_min_size(ui.max_rect().min, Vec2::new(1200.0, 500.0));
    ui.scope_builder(egui::UiBuilder::new().max_rect(wide), |ui| {
        let _ = StartScreen::new(Bind::bound(&mut view), Bind::bound(&mut sort), &[]).links(&links).show(ui);
    });
}

/// `rows! { VALUE: drawn, ..; OTHER over VALUE: drawn; }`: a row for each thing drawn. `over` compares the scope of both
/// with the scope of the second alone.
macro_rules! rows {
    (@row [$set:ident], $drawn:expr) => {
        Row { value: stringify!($set), set: $set, base: None, drawn: $drawn }
    };
    (@row [$set:ident over $base:ident], $drawn:expr) => {
        Row {
            value: stringify!($set),
            set: |scope| {
                $base(scope);
                $set(scope);
            },
            base: Some((stringify!($base), $base)),
            drawn: $drawn,
        }
    };
    (@each $value:tt $($drawn:expr),+) => {
        [$(rows!(@row $value, $drawn)),+]
    };
    ($($set:ident $(over $base:ident)?: $($drawn:expr),+;)+) => {{
        let mut rows = Vec::new();
        $(rows.extend(rows!(@each [$set $(over $base)?] $($drawn),+));)+
        rows
    }};
}

fn bar_width_rows() -> Vec<Row> {
    use Drawn::{By, Scene};
    rows! {
        WIDE_BARS: Scene(scroll_area), CANVAS_BARS, By("TimelineView"), By("LinedScript"), LONG_LIST;
    }
}

fn thumb_size_rows() -> Vec<Row> {
    use Drawn::{By, Scene};
    rows! {
        THUMB_WIDTH: Scene(scroll_area), CANVAS_BARS, By("TimelineView"), By("LinedScript"), LONG_LIST;
    }
}

fn shortest_thumb_rows() -> Vec<Row> {
    rows! {
        LONG_THUMBS: Drawn::Scene(scroll_area), CANVAS_BARS;
    }
}

fn thumb_color_rows() -> Vec<Row> {
    use Drawn::{By, Scene};
    rows! {
        THUMB_INK: Scene(scroll_area), CANVAS_BARS, By("TimelineView"), By("LinedScript"), LONG_LIST;
    }
}

fn track_color_rows() -> Vec<Row> {
    use Drawn::{By, Scene};
    rows! {
        TRACK_INK: Scene(scroll_area), CANVAS_BARS, By("TimelineView"), By("LinedScript"), LONG_LIST;
        GRIPS: By("TimelineView");
    }
}

fn scrolled_edge_rows() -> Vec<Row> {
    use Drawn::Scene;
    rows! {
        EDGE_INK over EDGE_WIDTH: Scene(scroll_area), LONG_LIST;
        EDGE_WIDTH over EDGE_INK: Scene(scroll_area), LONG_LIST;
    }
}

fn surface_rows() -> Vec<Row> {
    use Drawn::By;
    rows! {
        GROUP_SURFACE: By("FloatingGroup");
        LIST_FRAME: By("List");
        UNDO_FRAME: By("UndoList");
        TABLE_FRAME: By("Table");
        GRID_FRAME: By("TileGrid");
        STRIPE_BAR: Drawn::Story("ListRow", "list_row_stripe_and_corner_mark");
    }
}

fn swatch_rows() -> Vec<Row> {
    use Drawn::By;
    rows! {
        SWATCH_FRAME: By("SwatchTable");
        CELL_GAP: By("SwatchTable");
        ROW_GAP: By("SwatchTable");
    }
}

fn ribbon_rows() -> Vec<Row> {
    use Drawn::By;
    rows! {
        RIBBON_FILL: By("Ribbon");
        RIBBON_RADIUS over RIBBON_FILL: By("Ribbon");
        RIBBON_RULE: By("Ribbon");
    }
}

fn start_page_rows() -> Vec<Row> {
    use Drawn::{By, Scene};
    rows! {
        PAGE_PAD: By("StartScreen");
        RAIL_PAD: Scene(rail);
    }
}

fn rule_rows() -> Vec<Row> {
    use Drawn::{By, Scene};
    rows! {
        ROOM_BEFORE_RULE: Scene(ruled_sections);
        ROOM_AFTER_RULE: Scene(ruled_sections);
        RULE_ABOVE: By("Section"), Scene(ruled_sections);
        REGION_RULES: By("Panel"), By("DialogFrame");
        NO_RULE_ABOVE: By("Section"), Scene(ruled_sections);
        NO_TITLE_RULE: By("Panel"), By("DialogFrame");
    }
}

fn header_rows() -> Vec<Row> {
    use Drawn::{By, Scene};
    rows! {
        TITLE_OFF_RULE: By("Panel"), By("DialogFrame");
        BODY_OFF_HEADER: By("Section"), By("DialogFrame");
        FOOTER_OFF_BODY: By("DialogFrame");
        BAND_FILL: By("Section"), Scene(ruled_sections);
        BAND_RADIUS over BAND_FILL: By("Section"), Scene(ruled_sections);
        BAND_INSET over BAND_FILL: By("Section"), Scene(ruled_sections);
    }
}

fn tab_rows() -> Vec<Row> {
    use Drawn::By;
    rows! {
        STRIP_CORNERS: By("DockGroup");
        TAB_BAND: By("TabStrip"), By("DockGroup");
        TAB_RULE: By("TabStrip");
        DOCK_TAB_RULE: By("DockGroup");
    }
}

fn box_handle_rows() -> Vec<Row> {
    use Drawn::By;
    rows! {
        BOX_HANDLES: By("TransformBox");
        DOCUMENT_HANDLES: Drawn::Story("TransformBox", "document_look");
        BOARD_HANDLES: By("ArtboardOverlay");
        SLICE_HANDLES: By("SliceOverlay");
        SYMMETRY_HANDLES: By("SymmetryOverlay");
        ADJUST_HANDLES: By("AdjustHandles");
    }
}

fn path_handle_rows() -> Vec<Row> {
    use Drawn::{By, Hovered};
    rows! {
        PATH_ANCHORS: By("BezierOverlay");
        PATH_CONTROLS: By("BezierOverlay");
        PATH_CLOSE: Hovered("BezierOverlay", "curvature_tool", "anchor");
        PATH_TEXT_HANDLES: By("PathTextMarkers");
    }
}

fn warp_handle_rows() -> Vec<Row> {
    use Drawn::By;
    rows! {
        BEND_HANDLES: By("WarpBend");
        CYLINDER_HANDLES: By("CylinderWarp");
        PLANE_CORNERS: By("PerspectiveWarp");
    }
}

fn warp_grid_rows() -> Vec<Row> {
    use Drawn::{By, Hovered};
    rows! {
        GRID_ANCHORS: By("WarpGrid");
        GRID_ENDS: Hovered("WarpGrid", "one_patch_with_thirds", "point");
    }
}

fn plane_handle_rows() -> Vec<Row> {
    rows! {
        VANISHING_HANDLES: Drawn::Story("VanishingPlanes", "planes_alone_on_a_canvas");
    }
}

fn picture_handle_rows() -> Vec<Row> {
    use Drawn::By;
    rows! {
        CROP_HANDLES: By("PerspectiveCropQuad");
        ANNOTATION_HANDLES: By("AnnotationOverlay");
        PIN_HANDLES: Drawn::Story("BlurPinsOverlay", "iris");
    }
}

fn point_rows() -> Vec<Row> {
    use Drawn::By;
    rows! {
        CURVE_POINTS: By("CurveGraph"), By("CurveEditor");
        CURVE_GRID: By("CurveGraph");
        QUARTERS: By("Histogram");
    }
}

fn mark_rows() -> Vec<Row> {
    use Drawn::By;
    rows! {
        RETICLE_DOT: By("ColorSamplerMarks");
        TICK_GAP: By("ColorSamplerMarks");
        HOVER_EDGE: By("HoverOutline");
    }
}

fn clip_rows() -> Vec<Row> {
    use Drawn::By;
    rows! {
        CLIP_EDGES: By("ClipLane"), By("Timeline");
        CLIP_NAMES: By("ClipLane");
        CLIP_OUTLINES: By("Timeline");
        LOCK_STRIPES: Drawn::Story("Timeline", "timeline_locked_track");
    }
}

/// What a settled fixture paints, and the bounds of what shows of it.
fn paint(fixture: &mut Fixture) -> (String, Rect) {
    fixture.settle();
    let shapes = fixture.frame_clipped_shapes();
    let bounds = shapes.iter().fold(Rect::NOTHING, |all, (clip, shape)| all.union(shape.visual_bounding_rect().intersect(*clip)));
    (shapes.iter().map(|(_, shape)| format!("{shape:?}\n")).collect(), bounds)
}

/// The fixtures `drawn` names, each made plain or in a scope.
fn fixtures(drawn: Drawn) -> Vec<(String, Make)> {
    let stories = |component: &str, only: Option<&str>, hover: Option<&'static str>| -> Vec<(String, Make)> {
        let registry = craft_ui_gallery::registry();
        let stories = registry.stories().iter().filter(|found| display_name((found.type_name)()) == component);
        stories
            .filter(|found| only.is_none_or(|only| found.story.name == only))
            .map(|found| {
                let story = found.story;
                let make = move |scope: Option<Scope>| {
                    let mut fixture = match scope {
                        Some(scope) => Fixture::story_scoped(&story, scope),
                        None => Fixture::story(&story),
                    };
                    if let Some(part) = hover {
                        fixture.settle();
                        let at = fixture.root_id().and_then(|root| fixture.part_rect(root, PartKey::new(part).at(0)));
                        fixture.frame(vec![moved(at.expect("the part to hover").center())]);
                    }
                    fixture
                };
                (story.name.to_owned(), Box::new(make) as Make)
            })
            .collect()
    };
    match drawn {
        Drawn::By(component) => stories(component, None, None),
        Drawn::Story(component, story) => stories(component, Some(story), None),
        Drawn::Hovered(component, story, part) => stories(component, Some(story), Some(part)),
        Drawn::Scene(scene) => {
            let make = move |scope: Option<Scope>| {
                Fixture::new(move |ui| match scope {
                    Some(scope) => {
                        with_env(ui, scope, scene);
                    }
                    None => scene(ui),
                })
            };
            vec![("a scene".to_owned(), Box::new(make))]
        }
    }
}

/// Fails for each row whose value changes nothing of what it names, or draws outside its component in the first story
/// that shows the value.
fn check(rows: Vec<Row>) {
    let mut wrong = String::new();
    // What a story paints before a value is set, painted once for all the rows that compare with it.
    let mut plain: HashMap<(String, &str), Vec<Plain>> = HashMap::new();
    for row in rows {
        let (base_name, base) = row.base.map_or(("", None), |(name, base)| (name, Some(base)));
        let value = if base.is_some() { format!("{} over {base_name}", row.value) } else { row.value.to_owned() };
        let stories = plain.entry((row.drawn.name(), base_name)).or_insert_with(|| {
            let stories = fixtures(row.drawn).into_iter();
            stories.map(|(name, make)| Plain { name, make, paint: None }).collect()
        });
        let changed = stories.iter_mut().any(|story| {
            let (before, inside) = story.paint.get_or_insert_with(|| paint(&mut (story.make)(base)));
            let mut set = (story.make)(Some(row.set));
            let (after, bounds) = paint(&mut set);
            let changed = *before != after;
            if changed && !inside.union(set.shown()).expand(1.0).contains_rect(bounds) {
                wrong += &format!("{value} on {}: {bounds} leaves {inside} and {}\n", story.name, set.shown());
            }
            changed
        });
        if !changed {
            wrong += &format!("{value} changes nothing of {}\n", row.drawn.name());
        }
    }
    assert!(wrong.is_empty(), "{wrong}");
}

#[trial]
fn a_bar_width_takes_an_apps_value() {
    check(bar_width_rows());
}

#[trial]
fn a_thumb_size_takes_an_apps_value() {
    check(thumb_size_rows());
}

#[trial]
fn a_shortest_thumb_takes_an_apps_value() {
    check(shortest_thumb_rows());
}

#[trial]
fn a_thumb_color_takes_an_apps_value() {
    check(thumb_color_rows());
}

#[trial]
fn a_track_color_takes_an_apps_value() {
    check(track_color_rows());
}

#[trial]
fn a_scrolled_edge_takes_an_apps_value() {
    check(scrolled_edge_rows());
}

#[trial]
fn a_surface_takes_an_apps_value() {
    check(surface_rows());
}

#[trial]
fn a_table_of_colors_takes_an_apps_value() {
    check(swatch_rows());
}

#[trial]
fn a_ribbon_takes_an_apps_value() {
    check(ribbon_rows());
}

#[trial]
fn a_start_page_takes_an_apps_value() {
    check(start_page_rows());
}

#[trial]
fn a_rule_takes_an_apps_value() {
    check(rule_rows());
}

#[trial]
fn a_header_takes_an_apps_value() {
    check(header_rows());
}

#[trial]
fn a_tab_strip_takes_an_apps_value() {
    check(tab_rows());
}

#[trial]
fn a_box_handle_takes_an_apps_value() {
    check(box_handle_rows());
}

#[trial]
fn a_path_handle_takes_an_apps_value() {
    check(path_handle_rows());
}

#[trial]
fn a_warp_handle_takes_an_apps_value() {
    check(warp_handle_rows());
}

#[trial]
fn a_warp_grid_handle_takes_an_apps_value() {
    check(warp_grid_rows());
}

#[trial]
fn a_plane_handle_takes_an_apps_value() {
    check(plane_handle_rows());
}

#[trial]
fn a_picture_handle_takes_an_apps_value() {
    check(picture_handle_rows());
}

#[trial]
fn a_point_takes_an_apps_value() {
    check(point_rows());
}

#[trial]
fn a_mark_takes_an_apps_value() {
    check(mark_rows());
}

#[trial]
fn a_clip_takes_an_apps_value() {
    check(clip_rows());
}

/// The content of a scroll area ends where a bar of any thickness starts.
#[trial]
fn content_leaves_the_room_of_a_wide_bar() {
    let right = |scope: Option<Scope>| {
        let seen = Rc::new(Cell::new(0.0));
        let out = Rc::clone(&seen);
        let mut fixture = Fixture::new(move |ui| {
            let show = |ui: &mut Ui| {
                let rect = Rect::from_min_size(pos2(10.0, 10.0), ROOM);
                Stack::new().fill().scroll(Scroll::vertical()).show_at(ui, rect, |ui, _| {
                    for at in 0..30 {
                        out.set(Button::new(format!("Row {at}")).sizing(Sizing::FillWidth).show(ui).rect.right());
                    }
                });
            };
            match scope {
                Some(scope) => {
                    with_env(ui, scope, show);
                }
                None => show(ui),
            }
        });
        fixture.settle();
        10.0 + ROOM.x - seen.get()
    };
    let (plain, wide) = (right(None), right(Some(WIDE_BARS)));
    assert!(wide >= WIDE - 0.5 && plain < WIDE, "the rows leave {wide} points at their end, from {plain}, for a bar {WIDE} thick");
}

/// A change made for sections leaves the header of a panel as it is.
#[trial]
fn a_change_for_one_kind_of_container_leaves_the_others() {
    let panel = |scope: Option<Scope>| {
        let show = |ui: &mut Ui| {
            Panel::new("Layers").titled().show(ui, |ui, _| Text::new("Width").show(ui));
        };
        let mut fixture = Fixture::new(move |ui| match scope {
            Some(scope) => {
                with_env(ui, scope, show);
            }
            None => show(ui),
        });
        paint(&mut fixture).0
    };
    assert!(panel(None) == panel(Some(SECTION_BANDS)), "the bands of the sections change a panel");
    assert!(panel(None) != panel(Some(NO_TITLE_RULE)), "the panel draws no title rule to leave out");
}

/// A band behind the ruled header of a padded container reaches from the container's top edge to the rule, and the title
/// stands inside it, where it stands without the band.
#[trial]
fn a_header_band_reaches_from_the_top_edge_to_the_rule_with_the_title_inside() {
    const INK: craft_theme::Rgba = craft_theme::Rgba::rgb(255, 0, 255);
    const AT: Rect = Rect::from_min_max(pos2(20.0, 20.0), pos2(260.0, 200.0));
    adjusts!(BAND: ContainerStyle, |style, cx| style.header_fill = Some(cx.color(INK)));
    let panel: fn(&mut Ui) = |ui| {
        Panel::new("Heading").titled().show_at(ui, AT, |ui, _| Text::new("Width").show(ui));
    };
    let dialog: fn(&mut Ui) = |ui| {
        let mut open = true;
        craft_ui::dialog::Dialog::new("Heading").opened(Bind::bound(&mut open)).show(ui, |ui, _| Text::new("Width").show(ui));
    };
    for (name, scene) in [("panel", panel), ("dialog", dialog)] {
        let shown = |scope: Scope| {
            let mut fixture = Fixture::new(move |ui| {
                with_env(ui, scope, scene);
            });
            fixture.idle(30);
            fixture.settle();
            let title = fixture.texts().iter().find(|text| text.text == "Heading").map(|text| text.rect).expect("the title shows");
            (title, fixture)
        };
        let ((plain, _), (title, mut fixture)) = (shown(|_| ()), shown(BAND));
        let shapes = fixture.frame_clipped_shapes();
        let ink = egui::Color32::from_rgb(255, 0, 255);
        let band = shapes.iter().find_map(|(_, shape)| match shape {
            Shape::Rect(rect) if rect.fill == ink => Some(rect.rect),
            _ => None,
        });
        let band = band.expect("the band shows");
        let outer = if name == "panel" { AT } else { fixture.by_role(Role::DIALOG)[0].rect };
        assert!((band.top() - outer.top()).abs() <= 1.0 && (band.width() - outer.width()).abs() <= 2.0, "{name}: {band} in {outer}");
        let rules = shapes.iter().filter_map(|(_, shape)| match shape {
            Shape::LineSegment { points: [from, to], stroke } if from.y == to.y => Some((from.y - stroke.width / 2.0, to.x - from.x)),
            _ => None,
        });
        let joins = rules.clone().any(|(top, width)| (top - band.bottom()).abs() <= 1.0 && (width - band.width()).abs() <= 1.0);
        assert!(joins, "{name}: no rule at the foot of {band}: {:?}", rules.collect::<Vec<_>>());
        assert!(title.top() > band.top() + 1.0 && title.bottom() < band.bottom() - 1.0, "{name}: the title {title} touches {band}");
        assert!((title.min - plain.min).length() <= 0.5, "{name}: the band moves the title from {plain} to {title}");
    }
}

/// A window sized to its body grows by the room an app sets round its title, so none of the body is cut.
#[trial]
fn a_floating_window_grows_with_the_room_round_its_title() {
    let (_, make) = fixtures(Drawn::By("FloatingGroup")).into_iter().find(|(name, _)| name == "floating_group").expect("the story of a window");
    let height = |scope: Option<Scope>| paint(&mut make(scope)).1.height();
    let (plain, roomy) = (height(None), height(Some(WINDOW_TITLE)));
    assert!((roomy - plain - TITLE_ROOM[0] - TITLE_ROOM[1]).abs() < 0.5, "the window is {roomy} high, from {plain}");
}

/// The room kept for a table of colours is as high as the table, whatever the space between its rows.
#[trial]
fn the_room_of_a_swatch_table_follows_its_gaps() {
    let heights = |scope: Scope| {
        let seen = Rc::new(Cell::new((0.0, 0.0)));
        let out = Rc::clone(&seen);
        let colors: Vec<_> = (0..40).map(|at| (Label::from(format!("Color {at}")), craft_theme::Srgba::rgb(at as f32 / 40.0, 0.4, 0.5))).collect();
        let mut fixture = Fixture::new(move |ui| {
            ui.set_max_width(120.0);
            with_env(ui, scope, |ui| {
                let table = SwatchTable::new("Colors", &colors).show_all(ui).response.rect.height();
                out.set((table, SwatchRoom::new(colors.len()).show(ui).rect.height()));
            });
        });
        fixture.settle();
        seen.get()
    };
    let (plain, spread) = (heights(|_| ()), heights(CELL_GAPS));
    assert!((plain.0 - plain.1).abs() < 0.5 && (spread.0 - spread.1).abs() < 0.5, "table and room: {plain:?}, spread {spread:?}");
    assert!(spread.0 > plain.0, "the rows stay as close: {spread:?}, from {plain:?}");
}

/// A press on any part of the painted thumb takes the thumb; beside it, it pages.
#[trial]
fn a_press_takes_the_thumb_at_the_length_it_is_painted() {
    // How far the rows moved after a press well below a short thumb, and a drag by a point.
    let moved = |scope: Scope| {
        let mut fixture = Fixture::new(move |ui| with_env(ui, scope, scroll_area));
        fixture.settle();
        let top = |fixture: &Fixture| {
            let first = fixture.texts().iter().find(|text| text.text.starts_with("Row"));
            first.map(|text| (text.text.clone(), text.rect.top())).expect("a row shows")
        };
        let before = top(&fixture);
        fixture.drag_hold_at(pos2(10.0 + ROOM.x - 3.0, 100.0), Vec2::new(0.0, 1.0)).settle();
        (before, top(&fixture))
    };
    let (before, after) = moved(LONG_THUMBS);
    assert!(before.0 == after.0 && (before.1 - after.1).abs() < 30.0, "the press paged: {after:?}, from {before:?}");
    let (before, after) = moved(|_| ());
    assert!(before.0 != after.0 || (before.1 - after.1).abs() >= 30.0, "a press beside the short thumb did not page: {after:?}");
}

/// The opaque shapes in the last points of the scroll area's width.
fn in_the_bar(shapes: &[(Rect, Shape)]) -> usize {
    let lane = Rect::from_min_max(pos2(10.0 + ROOM.x - 4.0, 10.0), pos2(10.0 + ROOM.x, 10.0 + ROOM.y));
    let shown = |shape: &Shape| matches!(shape, Shape::Rect(rect) if rect.fill.a() > 0 && lane.expand(12.0).contains_rect(rect.rect));
    shapes.iter().filter(|(_, shape)| shown(shape)).count()
}

/// A bar with no colour at rest is not there until the pointer is on it.
#[trial]
fn a_bar_hidden_at_rest_shows_under_the_pointer() {
    let mut fixture = Fixture::new(|ui| {
        with_env(ui, HIDDEN_BARS, scroll_area);
    });
    fixture.settle();
    assert_eq!(in_the_bar(&fixture.frame_clipped_shapes()), 0, "the bar shows at rest");
    fixture.frame(vec![egui::Event::PointerMoved(pos2(10.0 + ROOM.x - 3.0, 90.0))]).settle();
    assert!(in_the_bar(&fixture.frame_clipped_shapes()) > 0, "no bar shows under the pointer");
}

fn greeting(ui: &mut Ui) {
    let (mut view, mut sort) = (RecentView::List, RecentSort::Opened);
    let _ = StartScreen::new(Bind::bound(&mut view), Bind::bound(&mut sort), &[]).layout(StartLayout::Greeting).title("Import").show(ui);
}

/// An app can write the look of an app-wide switch itself: `same` paints on each of `drawn` what `switch` does.
fn check_switch(switch: Scope, same: Scope, drawn: &[Drawn]) {
    for part in drawn {
        for (story, make) in fixtures(*part) {
            let (plain, switched, set) = (paint(&mut make(None)).0, paint(&mut make(Some(switch))).0, paint(&mut make(Some(same))).0);
            assert!(switched == set, "{story}: the adjustment paints another look than the switch");
            assert!(plain != switched, "{story}: the switch changes nothing");
        }
    }
}

#[trial]
fn an_adjustment_sets_the_look_of_zoom_ends() {
    adjusts!(ZOOM_ENDS: ScrollStyle, |style, cx| {
        let color = &cx.tokens.color;
        style.zoom_grips = Some((cx.color(color.surface.chrome), cx.color(color.text.normal), cx.tokens.stroke.thick));
    });
    let grips: Scope = |scope| {
        scope.values.set(ZoomEnds::Grips);
    };
    check_switch(grips, ZOOM_ENDS, &["timeline_view", "strip_with_bar"].map(|story| Drawn::Story("TimelineView", story)));
}

#[trial]
fn an_adjustment_sets_the_look_of_slight_scroll_fades() {
    adjusts!(SLIGHT_EDGES: ScrollStyle, |style, cx| {
        let fade = &mut style.rows_fade;
        (fade.opacity, fade.length) = (0.3, 6.0);
        (fade.line, fade.line_width) = (Some(cx.color(cx.tokens.color.line.divider)), cx.tokens.stroke.thin);
    });
    let slight: Scope = |scope| {
        scope.values.set(ScrollFades::Slight);
    };
    check_switch(slight, SLIGHT_EDGES, &[LONG_LIST]);
}

#[trial]
fn an_adjustment_sets_the_look_of_a_floating_palette() {
    adjusts!(PALETTE: FloatingGroupStyle, |style, _| style.surface = SurfaceKind::ToolPalette);
    let palette: Scope = |scope| {
        scope.values.set(FloatingGroupLook::Palette);
    };
    check_switch(palette, PALETTE, &[Drawn::By("FloatingGroup")]);
}

#[trial]
fn an_adjustment_sets_the_inset_of_a_greeting() {
    adjusts!(PAGE_MARGIN: StartScreenStyle, |style, cx| style.page_pad = Vec2::splat(pad_of(cx.tokens, Pad::PageMargin)));
    let margin: Scope = |scope| {
        scope.values.set(GreetingInset::PageMargin);
    };
    check_switch(margin, PAGE_MARGIN, &[Drawn::Scene(greeting)]);
}

/// An adjustment sets the room round section rules as the switch does, and what it writes wins over the switch.
#[trial]
fn an_adjustment_sets_the_rhythm_of_sections_and_wins_over_the_switch() {
    adjusts!(SPACED_RULES: ContainerStyle, |style, cx| {
        (style.rule_lead, style.rule_trail) = (cx.tokens.space.gap.section, cx.tokens.space.gap.row);
    });
    let spaced: Scope = |scope| {
        scope.values.set(SectionRhythm::Spaced);
    };
    check_switch(spaced, SPACED_RULES, &[Drawn::Scene(ruled_sections)]);
    let shown = |scope: Scope| paint(&mut Fixture::new(move |ui| with_env(ui, scope, ruled_sections))).0;
    let both: Scope = |scope| {
        ROOM_BEFORE_RULE(scope);
        ROOM_AFTER_RULE(scope);
    };
    let over: Scope = |scope| {
        scope.values.set(SectionRhythm::Spaced);
        ROOM_BEFORE_RULE(scope);
        ROOM_AFTER_RULE(scope);
    };
    assert!(shown(over) == shown(both), "the switch changes what the adjustment set");
}

/// Title rows whose actions stand in outlined squares.
const FRAMED_ACTIONS: Scope = |scope| {
    static CHANGE: Change<TitleRow<'static>> = TitleRow::change("test.frame.framed-actions", |row, _| row.action_look(TitleActionLook::Framed));
    scope.change(&CHANGE);
};

fn titled_dialog(ui: &mut Ui) {
    let mut open = true;
    Dialog::new("Grid").opened(Bind::bound(&mut open)).buttons([FooterButton::new("OK", DialogRole::Accept)]).show(ui, |ui, _| {
        ruled_sections(ui);
    });
}

fn titled_prompt(ui: &mut Ui) {
    let mut open = true;
    let _ = Prompt::new("Grid", "Snap to grid?").answers([FooterButton::new("OK", DialogRole::Accept)]).opened(Bind::bound(&mut open)).show(ui);
}

fn framed_dialog(ui: &mut Ui) {
    DialogFrame::new("Grid").closable(true).show(ui, |ui, _| ruled_sections(ui));
}

/// A change of the title rows round the dialogs frames their close x as the switch does.
#[trial]
#[allow(deprecated, reason = "checks what replaces the deprecated switch")]
fn a_change_frames_the_close_of_dialogs() {
    let framed: Scope = |scope| {
        scope.values.set(craft_ui::dialog::DialogCloseLook::Framed);
    };
    check_switch(framed, FRAMED_ACTIONS, &[titled_dialog, titled_prompt, framed_dialog].map(Drawn::Scene));
}

fn mixed_form(ui: &mut Ui) {
    let (mut name, mut on) = (String::from("Main Edit"), true);
    Stack::new().show(ui, |ui, _| {
        Field::new("Name").show(ui, |ui, _| TextField::new("Name", Bind::bound(&mut name)).show(ui));
        Field::new("Snap").show(ui, |ui, _| Checkbox::new(Bind::bound(&mut on)).show(ui));
        for profile in ["Main", "High"] {
            Field::new("Profile").value(profile).show(ui, |ui, _| Text::new(profile).show(ui));
        }
        Field::new("Level").layout(FieldLayout::Above).value("4.1").show(ui, |ui, _| Text::new("4.1").show(ui));
    });
}

/// An adjustment gives readouts the height of a control as the switch does.
#[trial]
#[allow(deprecated, reason = "checks what replaces the deprecated switch")]
fn an_adjustment_sets_the_height_of_readouts() {
    adjusts!(CONTROL_HIGH: FieldRowStyle, |style, cx| style.metrics.min_size.y = cx.control().height);
    let control: Scope = |scope| {
        scope.values.set(craft_ui::form::ReadoutHeight::Control);
    };
    check_switch(control, CONTROL_HIGH, &[Drawn::Scene(mixed_form)]);
}
