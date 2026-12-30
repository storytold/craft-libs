//! The full text of each elided run painted in the current pass, for the test fixture's paint reads: builds without
//! the `testing` feature record nothing.

#[cfg(feature = "testing")]
use crate::runtime::pass_state;
#[cfg(feature = "testing")]
use egui::text::LayoutJob;
use egui::{Context, Galley};
#[cfg(feature = "testing")]
use std::collections::HashMap;
use std::sync::Arc;

/// The full text of each elided run painted in the current pass, by the address of its galley's layout job. Runs cut to
/// the same text share egui's cached galley (the narrow cards of a grid cut to the same few characters), and a cut
/// galley holds only its cut text (`TextRun::layout_cut`), so each cut run is painted with a job of its own
/// ([`own_run`]). egui copies a galley to fade or scale it and the copy keeps the job, so a painted shape names its run
/// whatever its layer and opacity, whichever other runs egui drops, and whether a replay painted it. The log holds the
/// job, so its address names it for the whole pass.
#[cfg(feature = "testing")]
#[derive(Default)]
pub(crate) struct Elisions {
    pass: u64,
    full: HashMap<usize, Elided>,
}

#[cfg(feature = "testing")]
fn address(job: &Arc<LayoutJob>) -> usize {
    Arc::as_ptr(job) as usize
}

/// A painted cut run: its own job, and the text it was cut from. A replay of a memoized view notes the cut runs of the
/// view's run again (`replay::journal`), so the fixture reads a replayed cut run's full text as it reads the run's. It
/// holds no position, so a replay at another place notes it unchanged.
#[cfg(feature = "testing")]
#[derive(Clone)]
struct Elided {
    job: Arc<LayoutJob>,
    full: String,
}

/// Equal when the cut runs read the same: equal jobs cut from the same full text. The fixture lookup still keys a run by
/// its job's address (`address`).
#[cfg(feature = "testing")]
impl PartialEq for Elided {
    fn eq(&self, other: &Self) -> bool {
        (Arc::ptr_eq(&self.job, &other.job) || *self.job == *other.job) && self.full == other.full
    }
}

#[cfg(feature = "testing")]
impl std::fmt::Debug for Elided {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Elided").field("job", &address(&self.job)).field("full", &self.full).finish()
    }
}

#[cfg(feature = "testing")]
impl crate::runtime::shift::Shift for Elided {
    fn shifted(&self, _: &egui::RecordShift) -> Self {
        self.clone()
    }

    fn snapped(&self, _: &Self, _: f32) -> Self {
        self.clone()
    }
}

/// The galley to paint the cut run `galley` with: one whose job no other run holds, so that [`note_elided`] names this
/// run alone. Builds without the `testing` feature paint the shared galley.
#[cfg(feature = "testing")]
pub(crate) fn own_run(galley: &Arc<Galley>) -> Arc<Galley> {
    let mut own = (**galley).clone();
    own.job = Arc::new((*galley.job).clone());
    Arc::new(own)
}

#[cfg(not(feature = "testing"))]
pub(crate) fn own_run(galley: &Arc<Galley>) -> Arc<Galley> {
    Arc::clone(galley)
}

/// Records that `galley`, its run's own ([`own_run`]), is cut from `full`, and notes it in the records open around the
/// running code, so a replay of the view that painted it records it again.
#[cfg(feature = "testing")]
pub(crate) fn note_elided(ctx: &Context, galley: &Arc<Galley>, full: &str) {
    let elided = Elided { job: Arc::clone(&galley.job), full: full.to_owned() };
    record(ctx, &elided);
    crate::runtime::replay::journal(ctx, || elided, record);
}

/// Adds `elided` to this pass's log.
#[cfg(feature = "testing")]
fn record(ctx: &Context, elided: &Elided) {
    let pass = ctx.cumulative_pass_nr();
    pass_state::with::<Elisions, _>(ctx, |log| {
        if log.pass != pass {
            log.pass = pass;
            log.full.clear();
        }
        log.full.insert(address(&elided.job), elided.clone());
    });
}

#[cfg(not(feature = "testing"))]
pub(crate) fn note_elided(_: &Context, _: &Arc<Galley>, _: &str) {}

/// The uncut text of the run painted with `galley`, when its layout cut text.
#[cfg(feature = "testing")]
pub(crate) fn full_text_of_painted(ctx: &Context, galley: &Galley) -> Option<String> {
    pass_state::with::<Elisions, _>(ctx, |log| log.full.get(&address(&galley.job)).map(|elided| elided.full.clone()))
}

#[cfg(all(feature = "testing", any(test, feature = "suite")))]
pub(crate) mod elision_tests {
    use super::Elided;
    use crate::testing::trial;
    use egui::text::LayoutJob;
    use std::sync::Arc;

    /// A cut run laid out again after the caches dropped the first layout journals as the same note.
    #[trial]
    fn a_relaid_run_with_the_same_contents_is_the_same_cut_run() {
        let lay = || Arc::new(LayoutJob::simple_singleline("Tra\u{2026}".to_owned(), egui::FontId::default(), egui::Color32::PLACEHOLDER));
        let (job, relaid) = (lay(), lay());
        assert!(!Arc::ptr_eq(&job, &relaid));
        let first = Elided { job, full: "Transform".to_owned() };
        assert_eq!(first, Elided { job: relaid.clone(), full: "Transform".to_owned() });
        assert_ne!(first, Elided { job: relaid, full: "Transparency".to_owned() });
    }
}
