//! A panel whose body is the app's own egui code (`PanelSpec::host_body`) lays out with the style of the `Ui` the dock
//! was shown in, on that style's panel fill and without the group's body padding; any other body keeps the group's
//! spacing, padding and surface.

use craft_behavior::Axis;
use craft_behavior::dock::{Layout, Node, SplitSize, Workspace};
use craft_ui::contract::{Bind, BodyCx, PlainData, Tracked};
use craft_ui::docking::{DockConfig, DockPanels, PanelSpec, PanelSpecs};
use craft_ui::patterns::dock::DockArea;
use craft_ui::runtime::egui::style::EguiStyle;
use craft_ui::runtime::env::RootEnv;
use craft_ui::testing::{Fixture, trial};
use egui::{Color32, Rect, Shape, Ui, Vec2};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

/// The app's own egui panel; the other is a plain panel.
const HOSTED: usize = 0;

#[derive(PlainData)]
struct Specs;

impl PanelSpecs<usize> for Specs {
    fn spec(&self, panel: &usize) -> PanelSpec {
        let spec = PanelSpec::new(format!("Panel {panel}"));
        if *panel == HOSTED { spec.host_body() } else { spec }
    }
}

/// The app's panel fill, which no theme surface has.
const APP_FILL: Color32 = Color32::from_rgb(3, 140, 7);

/// What a body's `Ui` had: its item spacing and its room.
type Seen = Option<(Vec2, Rect)>;

/// Records what each body's `Ui` had, by panel.
struct Panels {
    seen: Rc<RefCell<[Seen; 2]>>,
}

impl DockPanels<usize> for Panels {
    fn body(&mut self, panel: &usize, ui: &mut Ui, _: &mut BodyCx<'_>) {
        self.seen.borrow_mut()[*panel] = Some((ui.spacing().item_spacing, ui.max_rect()));
    }
}

#[trial]
fn a_host_body_lays_out_with_the_style_outside_the_dock_and_other_bodies_keep_the_groups() {
    let seen = Rc::new(RefCell::new([None; 2]));
    let outside = Rc::new(RefCell::new(None));
    let root = Node::split(Axis::X, SplitSize::Ratio(0.5), Node::tabs(vec![0], 0), Node::tabs(vec![1], 0));
    let mut workspace = Arc::new(Workspace::new(Layout::new(Some(root), Vec::new())));
    let (mut panels, specs) = (Panels { seen: seen.clone() }, Tracked::new(Specs));
    let outer = outside.clone();
    let mut fixture = Fixture::new(move |ui| {
        ui.visuals_mut().panel_fill = APP_FILL;
        *outer.borrow_mut() = Some(ui.spacing().item_spacing);
        DockArea::new("Dock", Bind::bound(&mut workspace), &specs, &mut panels, DockConfig::default()).show(ui);
    });
    fixture.room(Vec2::new(1200.0, 600.0)).settle();
    fixture.record_paint().frame(Vec::new());
    let outside = outside.borrow().expect("the dock was shown");
    let [hosted, plain] = *seen.borrow();
    let (hosted, hosted_room) = hosted.expect("the hosted body was shown");
    let (plain, plain_room) = plain.expect("the plain body was shown");
    assert_eq!(hosted, outside, "the app's own egui body lays out as it does outside the dock");
    assert_ne!(plain, outside, "a framework body keeps the group's spacing");
    assert!(hosted_room.width() > plain_room.width(), "the app's body has the group's whole width, a framework body its padding less");

    let mut paint = fixture.take_paint().expect("the frame recorded its paint");
    paint.textures_delta.clear();
    let filled = |room: Rect| {
        paint.shapes.iter().any(|clipped| matches!(&clipped.shape, Shape::Rect(rect) if rect.fill == APP_FILL && rect.rect.contains(room.center())))
    };
    assert!(filled(hosted_room), "the app's body shows on the app's panel fill");
    assert!(!filled(plain_room), "a framework body keeps the theme's surface");
}

/// The fill an app's own egui body shows on under `mode`, the app's style left as egui's own and `egui_style` at the
/// root, and egui's theme preference after the frames.
fn host_fill_with(mode: craft_theme::Mode, egui_style: EguiStyle) -> (Color32, egui::ThemePreference) {
    let seen = Rc::new(RefCell::new([None; 2]));
    let root = Node::split(Axis::X, SplitSize::Ratio(0.5), Node::tabs(vec![0], 0), Node::tabs(vec![1], 0));
    let mut workspace = Arc::new(Workspace::new(Layout::new(Some(root), Vec::new())));
    let (mut panels, specs) = (Panels { seen: seen.clone() }, Tracked::new(Specs));
    let mut fixture = Fixture::new(move |ui| {
        DockArea::new("Dock", Bind::bound(&mut workspace), &specs, &mut panels, DockConfig::default()).show(ui);
    });
    let mut root = RootEnv::default();
    root.values.set(egui_style);
    fixture.root(root).theme(mode, craft_theme::Contrast::Standard).room(Vec2::new(1200.0, 600.0)).settle();
    let preference = fixture.ctx().options(|options| options.theme_preference);
    fixture.record_paint().frame(Vec::new());
    let (_, room) = seen.borrow()[HOSTED].expect("the hosted body was shown");
    let mut paint = fixture.take_paint().expect("the frame recorded its paint");
    paint.textures_delta.clear();
    let fill = paint
        .shapes
        .iter()
        .rev()
        .find_map(|clipped| match &clipped.shape {
            Shape::Rect(rect) if rect.rect.contains(room.center()) && rect.fill.a() == 255 => Some(rect.fill),
            _ => None,
        })
        .expect("the hosted body is filled");
    (fill, preference)
}

/// The fill an app's own egui body shows on under `mode` in an app whose egui style follows the theme.
fn host_fill(mode: craft_theme::Mode) -> Color32 {
    host_fill_with(mode, EguiStyle::Theme).0
}

/// The sum of an opaque fill's channels: higher is lighter.
fn lightness(fill: Color32) -> u32 {
    u32::from(fill.r()) + u32::from(fill.g()) + u32::from(fill.b())
}

#[trial]
fn a_host_body_takes_the_themes_mode_not_eguis_dark_default() {
    let light = host_fill(craft_theme::Mode::Light);
    let dark = host_fill(craft_theme::Mode::Dark);
    assert!(lightness(light) > lightness(dark), "a light theme gives the app's egui body a lighter fill than a dark one ({light:?}, {dark:?})");
    assert!(lightness(light) > 3 * 128, "a light theme gives the app's egui body a light fill, not egui's dark panel fill ({light:?})");
}

/// An app that does not ask for it keeps egui's style as it set it: the theme's mode reaches neither egui's theme
/// preference nor the fill an app's own egui body shows on.
#[trial]
fn without_the_opt_in_a_host_body_keeps_eguis_own_style() {
    let (light, light_preference) = host_fill_with(craft_theme::Mode::Light, EguiStyle::App);
    let (dark, dark_preference) = host_fill_with(craft_theme::Mode::Dark, EguiStyle::App);
    assert_eq!(light, dark, "the theme's mode leaves the app's egui fill alone");
    assert_eq!(light_preference, egui::ThemePreference::default(), "the framework leaves egui's theme preference alone");
    assert_eq!(dark_preference, egui::ThemePreference::default());
}
