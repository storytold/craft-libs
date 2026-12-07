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
    // The canvas surround's pattern: drawn only around a canvas.
    ColorToken::SurfaceCanvasPattern,
    // The shell's start screen only.
    ColorToken::SurfacePage,
    // No reader: shadows take the elevation's own colour.
    ColorToken::SurfaceShadow,
    // The dock group's grip marks: a dock only (the Panels scene).
    ColorToken::LineGrip,
    // The canvas handle look only, which the draw crate's transform box uses.
    ColorToken::AccentHover,
    // Search marks: no shared control; the layers filter, the shortcut list and pages.
    ColorToken::StateMatch,
    ColorToken::StateMatchCurrent,
    // Canvas controls and tools, shown only on a canvas, and the developer inspect overlay.
    ColorToken::OverlayStroke,
    ColorToken::OverlayCursor,
    ColorToken::OverlayLine,
    ColorToken::OverlayHalo,
    ColorToken::OverlayHandleFill,
    ColorToken::OverlayHandleStroke,
    ColorToken::OverlayMarquee,
    ColorToken::OverlayGuide,
    ColorToken::OverlayGuideDrag,
    ColorToken::OverlayGuideSelected,
    ColorToken::OverlayGrid,
    ColorToken::OverlayTrail,
    // Plots and scopes of the domain crates (histograms, scopes, curves, timelines); canvas controls for the rest.
    ColorToken::DataSeries0,
    ColorToken::DataSeries1,
    ColorToken::DataSeries2,
    ColorToken::DataSeries3,
    ColorToken::DataSeries4,
    ColorToken::DataSeries5,
    ColorToken::DataSeries6,
    ColorToken::DataSeries7,
    ColorToken::DataRed,
    ColorToken::DataGreen,
    ColorToken::DataBlue,
    ColorToken::DataLuma,
    ColorToken::DataCyan,
    ColorToken::DataMagenta,
    ColorToken::DataYellow,
    ColorToken::DataScope,
    ColorToken::DataBackdrop,
    ColorToken::DataSelection,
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
