//! The full text of each elided run painted in the current pass, for the test fixture's paint reads: builds without
//! the `testing` feature record nothing.

#[cfg(feature = "testing")]
use crate::runtime::pass_state;
use egui::{Context, Galley};
#[cfg(feature = "testing")]
use std::collections::HashMap;
use std::sync::Arc;

/// The full text of each elided run painted in the current pass, by galley identity and paint order. Runs cut to the
/// same text share egui's cached galley (the narrow cards of a grid cut to the same few characters), so one galley can
/// stand for several runs with different full texts; they are kept in the order they were painted. A cut galley holds
/// only its cut text (`TextRun::layout_cut`), so neither its job's text nor its own flag tells a painted cut run from a
/// whole one that shares its text (a tooltip under the elided title). The log holds the galley, so its address names
/// it for the whole pass.
#[cfg(feature = "testing")]
#[derive(Default)]
pub(crate) struct Elisions {
    pass: u64,
    full: HashMap<usize, (Arc<Galley>, Vec<String>)>,
}

#[cfg(feature = "testing")]
fn address(galley: &Arc<Galley>) -> usize {
    Arc::as_ptr(galley) as usize
}

/// A cut run that a memoized view's run painted. A replay of that run notes it again (`replay::journal`), so the
/// fixture reads a replayed cut run's full text as it reads the run's. It holds no position, so a replay at another
/// place notes it unchanged.
#[cfg(feature = "testing")]
#[derive(Clone)]
struct Elided {
    galley: Arc<Galley>,
    full: String,
}

/// Equal when the cut runs read the same: the same galley, or an equal one laid out again after the text caches dropped
/// it, cut from the same full text. The fixture lookup still keys a run by its galley's address (`address`).
#[cfg(feature = "testing")]
impl PartialEq for Elided {
    fn eq(&self, other: &Self) -> bool {
        (Arc::ptr_eq(&self.galley, &other.galley) || *self.galley == *other.galley) && self.full == other.full
    }
}

#[cfg(feature = "testing")]
impl std::fmt::Debug for Elided {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Elided").field("galley", &address(&self.galley)).field("full", &self.full).finish()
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

/// Records that the painted `galley` is a run cut from `full`, and notes it in the records open around the running
/// code, so a replay of the view that painted it records it again.
#[cfg(feature = "testing")]
pub(crate) fn note_elided(ctx: &Context, galley: &Arc<Galley>, full: &str) {
    record(ctx, galley, full);
    let elided = || Elided { galley: Arc::clone(galley), full: full.to_owned() };
    crate::runtime::replay::journal(ctx, elided, |ctx, note| record(ctx, &note.galley, &note.full));
}

/// Adds `full` to this pass's log as the full text of the next painted run of `galley`.
#[cfg(feature = "testing")]
fn record(ctx: &Context, galley: &Arc<Galley>, full: &str) {
    let pass = ctx.cumulative_pass_nr();
    pass_state::with::<Elisions, _>(ctx, |log| {
        if log.pass != pass {
            log.pass = pass;
            log.full.clear();
        }
        log.full.entry(address(galley)).or_insert_with(|| (galley.clone(), Vec::new())).1.push(full.to_owned());
    });
}

#[cfg(not(feature = "testing"))]
pub(crate) fn note_elided(_: &Context, _: &Arc<Galley>, _: &str) {}

/// The uncut text of the painted `galley`, when its layout cut text. `nth` counts the earlier painted runs of the same
/// galley in this pass.
#[cfg(feature = "testing")]
pub(crate) fn full_text_of_painted(ctx: &Context, galley: &Arc<Galley>, nth: usize) -> Option<String> {
    pass_state::with::<Elisions, _>(ctx, |log| log.full.get(&address(galley)).and_then(|(_, full)| full.get(nth).cloned()))
}

#[cfg(all(feature = "testing", any(test, feature = "suite")))]
pub(crate) mod elision_tests {
    use super::Elided;
    use crate::testing::trial;
    use std::sync::Arc;

    /// A cut run laid out again into a new galley after the caches dropped the first one journals as the same note.
    #[trial]
    fn a_relaid_galley_with_the_same_contents_is_the_same_cut_run() {
        let ctx = egui::Context::default();
        ctx.set_fonts(crate::fonts::deflated_default_definitions());
        let mut laid = None;
        let mut output = ctx.run_pass(Default::default(), |ctx| {
            laid =
                Some(ctx.fonts_mut(|fonts| fonts.layout_no_wrap("Tra\u{2026}".to_owned(), egui::FontId::proportional(12.0), egui::Color32::WHITE)));
        });
        output.textures_delta.clear();
        assert!(laid.is_some(), "the pass lays out the run");
        let Some(galley) = laid else { return };
        let relaid = Arc::new((*galley).clone());
        assert!(!Arc::ptr_eq(&galley, &relaid));
        let first = Elided { galley, full: "Transform".to_owned() };
        assert_eq!(first, Elided { galley: relaid.clone(), full: "Transform".to_owned() });
        assert_ne!(first, Elided { galley: relaid, full: "Transparency".to_owned() });
    }
}
