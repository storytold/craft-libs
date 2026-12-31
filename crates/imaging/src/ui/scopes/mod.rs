//! The scope panel: Photoshop's Histogram panel and Camera Raw's scope with tone zones,
//! clipping warnings and the vectorscope, plus the clipping overlay for a preview.
//!
//! The app counts (colour management, the histogram, cache levels and jobs stay its own); the
//! library draws, samples the pointer and reports:
//!
//! ```ignore
//! let frame = ScopeFrame::histogram(HistogramSet::new(&channels).original(adjusted_over.as_deref()).stale(stale))
//!     .vectorscope(VectorscopeFrame::new(&scope.counts, HUES, SATURATIONS, pointer_sample))
//!     .clipping(ClippingFrame { shadows, highlights });
//! let out = ScopePanel::new(&mut state.scope).frame(&frame).sources(&sources).markers(&marks).show(ui);
//! if out.refresh { uncached_refresh(app); }
//! if out.settings_changed { persist(&state.scope.settings); }
//! if let Some(edit) = out.zone { app.edit_tone_zone(edit); }
//! ClippingOverlay::new("Clipping", &mask, revision, state.scope.settings.clipping_mode(diagnostic)).show_at(ui, canvas_rect);
//! ```
//!
//! | Part | Names |
//! |---|---|
//! | The panel | [`ScopePanel`], [`ScopePanelOutput`], [`ScopePanelState`], [`ScopeSettings`], [`ScopeView`], [`ScopeWords`] |
//! | The data | [`ScopeFrame`], [`HistogramSet`], [`ScopeChannel`], [`ChannelOverlay`], [`ScopeSource`], [`ScopeReadout`], [`VectorscopeFrame`], [`ClippingFrame`] |
//! | Tone zones | [`ToneZones`], [`ToneZone`], [`ZoneScale`], [`ZoneValues`] |
//! | Commands | [`ScopeCommand`], [`ScopePanel::panel_rows`], [`ScopePanel::run_command`], [`ScopeMenuAction`] |
//! | Clipping | [`ClipWarning`], [`ClippingOverlay`], [`ClippingMode`], [`ClippingWarnings`], [`ClippingDiagnostic`] |
//! | Vectorscope alone | [`VectorscopePlot`], [`scope_point`] |
//! | Video scopes | [`VideoScopes`], [`VideoScopeFrame`], [`VideoScope`] |

pub(crate) mod clipping;
pub(crate) mod levels;
mod menu;
pub(crate) mod panel;
mod plot;
#[cfg(feature = "suite")]
pub(crate) mod stories;
pub(crate) mod vectorscope;
pub(crate) mod video;
mod words;
pub(crate) mod zones;

pub use clipping::{
    ChannelInks, ClipWarning, ClipWarningStyle, ClippingDiagnostic, ClippingFrame, ClippingMode, ClippingOverlay, ClippingOverlayStyle,
    ClippingWarnings,
};
pub use levels::{ChannelLayout, LevelCodes, LevelFrame, LevelPlot, LevelPlotStyle, LevelScale};
pub use menu::{ScopeCommand, ScopeMenuAction};
pub use panel::{
    COLORS_CHANNEL, ChannelOverlay, HistogramSet, ScopeChannel, ScopeFrame, ScopePanel, ScopePanelOutput, ScopePanelState, ScopeReadout,
    ScopeSettings, ScopeSource, ScopeView,
};
pub use vectorscope::{ScopeTarget, VectorscopeFrame, VectorscopeGraticule, VectorscopePlot, VectorscopeStyle, scope_point};
pub use video::{ScopeCells, ScopeNameStyle, ScopeWellStyle, ScopesOutlineStyle, VideoScope, VideoScopeFrame, VideoScopes, video_scope_cells};
pub use words::ScopeWords;
pub use zones::{ToneZone, ToneZones, ToneZonesStyle, ZoneScale, ZoneValues};
