//! The Components sampler and the States scene: the roles the traced controls name, and the forced states.

use craft_theme::ColorToken;
use craft_ui::runtime::inspect::{self, Recorded};
use craft_ui::testing::{Fixture, trial};
use craft_ui_gallery::chrome::{show_components, show_states};
use egui::{Id, Ui, vec2};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

/// Findings: roles no traced slot of the sampler or the States grid names directly. Most are read through computed
/// colours (fills mixed from a role), or by chrome and tools the sampler leaves out (title bars, canvases, overlays,
/// data plots, selection and search marks); they show in the other scenes. A role leaves this list when a control of
/// the sampler names it.
const NOT_IN_THE_SAMPLER: &[ColorToken] = &[
    ColorToken::SurfaceBackground,
    ColorToken::SurfaceCanvas,
    ColorToken::SurfaceCanvasPattern,
    ColorToken::SurfacePage,
    ColorToken::SurfacePanel,
    ColorToken::SurfaceChrome,
    ColorToken::SurfaceRaised,
    ColorToken::SurfaceControl,
    ColorToken::SurfaceScrim,
    ColorToken::SurfaceInverse,
    ColorToken::SurfaceShadow,
    ColorToken::TextOnSelected,
    ColorToken::TextOnInverse,
    ColorToken::LineBorder,
    ColorToken::LineFrame,
    ColorToken::LineGrip,
    ColorToken::AccentHover,
    ColorToken::AccentText,
    ColorToken::StatusGoodBg,
    ColorToken::StatusGoodBorder,
    ColorToken::StatusGoodSolid,
    ColorToken::StatusGoodSolidHover,
    ColorToken::StatusGoodSolidPressed,
    ColorToken::StatusWarnBg,
    ColorToken::StatusWarnBorder,
    ColorToken::StatusWarnSolid,
    ColorToken::StatusWarnSolidHover,
    ColorToken::StatusWarnSolidPressed,
    ColorToken::StatusBadBg,
    ColorToken::StatusBadBorder,
    ColorToken::StatusInfoBg,
    ColorToken::StatusInfoBorder,
    ColorToken::StatusInfoSolid,
    ColorToken::StatusInfoSolidHover,
    ColorToken::StatusInfoSolidPressed,
    ColorToken::StateSelected,
    ColorToken::StateSelectedHover,
    ColorToken::StateTextSelection,
    ColorToken::StateMatch,
    ColorToken::StateMatchCurrent,
    ColorToken::StateStripe,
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
    ColorToken::OverlayCheckerLight,
    ColorToken::OverlayCheckerDark,
    ColorToken::OverlayTrail,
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
    ColorToken::CaptionCloseHover,
    ColorToken::CaptionClosePressed,
    ColorToken::CaptionCloseText,
    ColorToken::CaptionDisc,
    ColorToken::CaptionInactive,
    ColorToken::CaptionPressed,
    ColorToken::EdgeLight,
    ColorToken::EdgeDark,
];

/// The record of `scene` run in a traced region.
fn traced(scene: fn(&mut Ui)) -> Arc<Recorded> {
    let kept: Rc<RefCell<Option<Arc<Recorded>>>> = Rc::default();
    let into = Rc::clone(&kept);
    let mut fixture = Fixture::new(move |ui| {
        let (_, recorded) = inspect::record_traced(ui, Id::new("sampler"), scene);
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
