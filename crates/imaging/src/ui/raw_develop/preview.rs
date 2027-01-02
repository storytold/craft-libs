//! The preview's develops and its controls on the workspace canvas: which develops run while the settings change, the
//! colour samplers' readouts and the clipping overlay. The workspace owns the sampler tool, the points and the cache;
//! these functions read the source for them.

use std::sync::Arc;

use craft_color_ui::ui::{ColorSamplers, SamplerCache, SamplerReadout, SamplerReadouts};
use craft_theme::Srgba;
use craft_ui::primitives::Revision;
use craft_ui::runtime::env::Label;

use super::source::{RawDevelopSource, RawPreviewRequest};
use crate::scopes::ClippingMask;
use crate::ui::scopes::{ClippingMode, ClippingOverlay, ScopeReadout};

/// A develop's pending key: the source revision, the settings' hash, the visible part and the zoom's bits.
pub(super) type PreviewKey = (u64, u64, String, u64);

/// Coalesces the develops of a slider drag. A develop still running for older settings of the same source is kept
/// (asked for beside the newest, so it is not cancelled) and its frame shows, so the preview follows the drag. The
/// newest settings are submitted at once, and a step that is replaced before the kept develop lands is dropped, which
/// cancels its job. So besides the kept develop at most one job is live, and it carries the newest settings. The queue
/// may start that job beside the kept one: the source's develop decides whether it waits for the running one (a source
/// that runs one develop at a time holds it until then). It is submitted at once, not after the kept develop lands, so
/// that finishing the queued jobs (an automation request that waits for the preview) also develops the newest
/// settings. A new source revision keeps nothing: the older develop is cancelled.
#[derive(Default)]
pub(super) struct Coalesce {
    running: Option<(PreviewKey, RawPreviewRequest)>,
}

impl Coalesce {
    /// The older develop to ask for beside `wanted` in this pass: the one still running for the same source revision.
    pub(super) fn kept(&self, wanted: &PreviewKey) -> Option<(PreviewKey, RawPreviewRequest)> {
        self.running.as_ref().filter(|(key, _)| key != wanted && key.0 == wanted.0).cloned()
    }

    /// Notes the end of a pass that asked for `wanted` (still loading: `wanted_loading`) and for the [`kept`](Self::kept)
    /// develop (still loading: `kept_loading`). The kept develop stays until it lands; then the wanted one, while it
    /// runs, is the develop kept beside the next steps.
    pub(super) fn settle(&mut self, wanted: &PreviewKey, request: &RawPreviewRequest, wanted_loading: bool, kept_loading: bool) {
        if kept_loading {
            return;
        }
        self.running = wanted_loading.then(|| (wanted.clone(), request.clone()));
    }
}

/// The readouts of `samplers` over the picture `before` or after, from `cache` while `revision`, the picture shown and the
/// points are unchanged. The samplers ask in RGB; with `lab` (Show Lab Color Readouts) each readout also carries its Lab value,
/// asked of the source again for the few points.
pub(super) fn sampler_readouts(
    samplers: &ColorSamplers,
    source: &dyn RawDevelopSource,
    before: bool,
    revision: u64,
    lab: bool,
    cache: &mut SamplerCache,
) -> Arc<Vec<SamplerReadout>> {
    let read = |at: [f64; 2]| match source.sample(at, before, false) {
        Some(ScopeReadout::Rgb([r, g, b])) => Srgba { r, g, b, a: 1.0 },
        _ => Srgba { r: 0.0, g: 0.0, b: 0.0, a: 0.0 },
    };
    let readouts = SamplerReadouts::new(samplers, read).revision(revision).document(before).get(cache);
    if !lab {
        return readouts;
    }
    let mut with_lab = (*readouts).clone();
    for readout in &mut with_lab {
        // The pixel's centre, where the RGB read above and the automation surface sample.
        let at = readout.position.map(|v| v as f64 + 0.5);
        readout.lab = match source.sample(at, before, true) {
            Some(ScopeReadout::Lab([l, a, b])) => {
                Some([l.round().clamp(0.0, 100.0) as i16, a.round().clamp(-128.0, 127.0) as i16, b.round().clamp(-128.0, 127.0) as i16])
            }
            _ => None,
        };
    }
    Arc::new(with_lab)
}

/// The readout under `at` as the automation surface lists it: its `position`, `space` (`rgb` in 0..=255, or `lab`
/// when `lab` asks for the Lab value) and `values`; `null` where the source reads no pixel.
pub(super) fn readout_json(source: &dyn RawDevelopSource, at: [f64; 2], before: bool, lab: bool) -> serde_json::Value {
    let (space, values) = match source.sample(at, before, lab) {
        Some(ScopeReadout::Rgb(rgb)) => ("rgb", rgb.map(|v| v * 255.0)),
        Some(ScopeReadout::Lab(lab)) => ("lab", lab),
        _ => return serde_json::Value::Null,
    };
    serde_json::json!({ "position": at, "space": space, "values": values })
}

/// The source's clipping mask and its revision while a warning is on; nothing when `mode` shows none.
pub(super) fn clipping_state(source: &dyn RawDevelopSource, mode: ClippingMode) -> Option<(Arc<ClippingMask>, Revision)> {
    if matches!(mode, ClippingMode::None) { None } else { source.clipping() }
}

/// The overlay of `held` (from [`clipping_state`]) in `mode`. The overlay rebuilds its texture only when the revision,
/// the mode or the theme's inks change.
pub(super) fn clipping_overlay<'a>(label: impl Into<Label>, held: &'a (Arc<ClippingMask>, Revision), mode: ClippingMode) -> ClippingOverlay<'a> {
    ClippingOverlay::new(label, &held.0, held.1, mode)
}
