//! The Components sampler and the States scene: the roles the traced controls name, and the forced states.

use craft_theme::ColorToken;
use craft_ui::runtime::inspect::{self, Recorded};
use craft_ui::testing::{Fixture, trial};
use craft_ui_gallery::chrome::{show_components, show_states};
use egui::{Id, Ui, vec2};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

/// Findings: roles no traced slot of the sampler or the States grid names, because no shared control the sampler can
/// show reads them in its style. A role leaves this list when a control of the sampler names it.
const NOT_IN_THE_SAMPLER: &[ColorToken] = &[
    // The canvas surround's pattern: drawn only around a canvas document's pasteboard.
    ColorToken::SurfaceCanvasPattern,
    // The shell's start screen only.
    ColorToken::SurfacePage,
    // The timeline's lanes, which the sampler does not show.
    ColorToken::SurfaceLane,
    // No reader: shadows take the elevation's own colour.
    ColorToken::SurfaceShadow,
    // The outline of a view ganged to another: a timeline's linked views only.
    ColorToken::LineFocusWeak,
    // The canvas handle look only, which the draw crate's transform box uses.
    ColorToken::AccentHover,
    // Status text on neutral rows: a list row in a status tone and a tile's failure mark, which the sampler does not show.
    ColorToken::StatusGoodOnNeutral,
    ColorToken::StatusWarnOnNeutral,
    ColorToken::StatusBadOnNeutral,
    ColorToken::StatusInfoOnNeutral,
    // A direct token read, not traced (FW-381): the page find marks read the current match as a plain token.
    ColorToken::StateMatchCurrent,
    // Overlays of canvas tools the sampler's canvas does not run: review cursors, the pen and crop lines, the
    // drafts of drawn or moved shapes, the canvas text caret, the gradient and transform handles, the brush trail.
    ColorToken::OverlayCursor,
    ColorToken::OverlayLine,
    ColorToken::OverlayGhost,
    ColorToken::OverlayCaret,
    ColorToken::OverlayHandleStroke,
    ColorToken::OverlayTrail,
    // The categorical series fill the node graph's kinds and one range slider each, which the sampler does not show.
    ColorToken::DataSeries0,
    ColorToken::DataSeries1,
    ColorToken::DataSeries2,
    ColorToken::DataSeries3,
    ColorToken::DataSeries4,
    ColorToken::DataSeries5,
    ColorToken::DataSeries6,
    ColorToken::DataSeries7,
    // Timeline clips and panes, which the sampler does not show.
    ColorToken::DataClipCaption,
    ColorToken::DataClipCaptionSelected,
    ColorToken::DataClipNeutral,
    ColorToken::DataPaneGap,
    // Bevels: only a bevel theme (`craft.classic`) draws them, and the sampler runs the default theme.
    ColorToken::EdgeLight,
    ColorToken::EdgeDark,
];

/// The record of `scene` run in a traced region.
fn traced(scene: fn(&mut Ui)) -> Arc<Recorded> {
    let kept: Rc<RefCell<Option<Arc<Recorded>>>> = Rc::default();
    let into = Rc::clone(&kept);
    let mut fixture = Fixture::new(move |ui| {
        let (_, recorded) = inspect::record_traced(ui, Id::NULL.with("sampler"), scene);
        *into.borrow_mut() = recorded;
    });
    fixture.room(vec2(1100.0, 800.0)).settle();
    let recorded = kept.borrow_mut().take();
    recorded.expect("the traced region ran")
}

/// Every colour role of the editor is named by a style slot of some control of the sampler or the States grid, but the
/// listed ones.
#[trial]
fn the_sampler_and_the_states_grid_name_every_colour_role() {
    let (sampler, states) = (traced(show_components), traced(show_states));
    let unused: Vec<&ColorToken> = ColorToken::ALL
        .iter()
        .filter(|token| {
            ![&sampler, &states].iter().any(|recorded| recorded.elements.iter().any(|e| e.trace.as_ref().is_some_and(|trace| trace.names(**token))))
        })
        .collect();
    let listed: Vec<&ColorToken> = NOT_IN_THE_SAMPLER.iter().collect();
    assert_eq!(unused, listed, "the roles no sampled control names");
}

/// Every specimen sits on a card with its component's name, and every surface band names the role it fills with.
#[trial]
fn the_components_sampler_names_its_cards_and_surface_roles() {
    let mut fixture = Fixture::new(show_components);
    fixture.room(vec2(700.0, 3000.0)).settle();
    for label in ["Surfaces", "Button", "Checkbox", "Slider", "Notice", "surface.panel", "surface.raised", "state.pressed"] {
        assert!(fixture.by_label(label).is_some(), "the sampler shows {label:?}");
    }
}

/// The sampler scrolls: a specimen below the fold comes into view under the wheel.
#[trial]
fn the_components_sampler_scrolls() {
    let mut fixture = Fixture::new(show_components);
    fixture.room(vec2(700.0, 300.0)).settle().idle(3);
    let last = |fixture: &Fixture| fixture.by_label("Histogram").map(|row| row.rect);
    let before = last(&fixture).expect("the plot is known");
    assert!(!fixture.shown().contains_rect(before), "the plot starts below the fold: {before:?}");
    let at = fixture.by_label("Apply").expect("a button").center();
    fixture.frame(vec![egui::Event::PointerMoved(at)]).frame(vec![craft_ui::testing::pointer::wheel(-20_000.0)]).settle();
    let after = last(&fixture).expect("the plot is known");
    assert!(fixture.shown().contains_rect(after), "the wheel brings the plot into view: {after:?}");
}

/// A click on the Bold toggle starts the toggle's motion, which ends; the settled sampler runs no view.
#[trial]
fn a_click_in_the_sampler_settles_and_the_sampler_then_runs_nothing() {
    let mut fixture = Fixture::new(show_components);
    fixture.room(vec2(700.0, 900.0)).settle().idle(3);
    let ran = |fixture: &Fixture| -> Vec<String> {
        craft_ui::testing::last_frame_memo_runs(fixture.ctx())
            .into_iter()
            .filter(|(_, _, run)| *run == craft_ui::testing::MemoRun::Ran)
            .map(|(name, _, _)| name.to_owned())
            .collect()
    };
    assert!(ran(&fixture).is_empty(), "settled: {:?}", ran(&fixture));
    let bold = fixture.by_label("Bold").expect("the Bold toggle");
    fixture.click(&bold);
    for _ in 0..30 {
        fixture.idle(1);
        if !fixture.repaint_requested() {
            break;
        }
    }
    assert!(!fixture.repaint_requested(), "the click's motion ends");
    fixture.idle(2);
    assert!(ran(&fixture).is_empty(), "the settled sampler runs nothing: {:?}", ran(&fixture));
}

/// The sampler's colour wells (hosted alone) follow `shape.wells`: a click in the corner of the back well's square activates it under a
/// square-wells theme and misses it under a round-wells theme.
#[cfg(feature = "color-ui")]
#[trial]
fn the_sampler_wells_take_the_themes_well_shape() {
    use craft_behavior::Mixed;
    use craft_theme::ThemeId;
    use craft_ui::runtime::access::Role;
    let active_after_corner_click = |theme: &str| {
        let mut active = craft_color_ui::ui::Well::Primary;
        let mut fixture = Fixture::new(move |ui| craft_ui_gallery::chrome::colour_wells(ui, &mut active));
        fixture.theme_id(ThemeId::parse(theme).expect("a theme id")).room(vec2(200.0, 200.0)).settle();
        let tree = fixture.tree();
        let back = fixture
            .by_role(Role::RADIO_BUTTON)
            .into_iter()
            .find(|well| tree.name_of(well.node) == Some("Background colour"))
            .expect("the back well of the sampler's pair");
        fixture.click_at(back.rect.max - vec2(1.5, 1.5)).settle();
        let tree = fixture.tree();
        tree.toggled_of(back.node) == Some(Mixed::Same(true))
    };
    assert!(active_after_corner_click("craft.pro"), "a square well takes a click in its corner");
    assert!(!active_after_corner_click("craft.adwaita"), "a round well does not");
}
