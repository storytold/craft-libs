//! `PenSource`: the tablet's readings, which the runtime's one pointer feed pairs with each pointer move.

use crate::runtime::pass_state;
use craft_behavior::{PointerKind, PointerSample};
use egui::Context;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

/// The most readings kept between two passes: a stalled app drops the oldest rather than grow without bound.
const MOST_QUEUED: usize = 4096;

/// What the tablet hooks have written and the pass has not yet read.
#[derive(Default)]
struct Readings {
    queued: Vec<PointerSample>,
    current: Option<PointerSample>,
    // Outer None: no producer event yet; inner None: unknown or conflicting events in this batch.
    verified_kind: Option<Option<PointerKind>>,
    /// The last reading of the last batch drained: the first move of the next batch starts from it.
    before: Option<PointerSample>,
    barrel: bool,
    /// The pen tip went down with the barrel button held: the pointer feed reports the contact as the secondary
    /// button until the tip lifts, also when the barrel button comes up first.
    barrel_press: bool,
}

/// A shared tablet queue drained on a physical pointer move or button event unless the pass uses an injected pen sample.
/// In that case the physical readings stay queued for the next eligible pass. Clones share one queue.
#[derive(Clone, Default)]
pub struct PenSource {
    readings: Arc<Mutex<Readings>>,
}

impl PenSource {
    /// The readings; a hook that panicked while it held them leaves values that are still readings.
    fn lock(&self) -> MutexGuard<'_, Readings> {
        self.readings.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Queues one tablet reading in order; `None` says the pen left the tablet. A lift preserves
    /// the origin of a queued pen tap, but establishes no origin on its own.
    pub fn set(&self, sample: Option<PointerSample>) {
        if sample.is_some() {
            self.set_with_verified_kind(sample, Some(PointerKind::Pen));
            return;
        }
        let mut readings = self.lock();
        readings.current = None;
        if readings.queued.is_empty() || readings.verified_kind != Some(Some(PointerKind::Pen)) {
            readings.verified_kind = Some(None);
        }
    }

    /// Atomically records a reading and its origin, using `PointerKind::Pen` for any supplied sample and `kind` otherwise.
    ///
    /// A missing reading never establishes Mouse. Use `Some(Mouse)` only for a positively
    /// identified mouse event; unknown and mixed origins make the batch unknown. A supplied
    /// pen reading establishes Pen independently of its pressure or orientation values.
    pub fn set_with_verified_kind(&self, sample: Option<PointerSample>, kind: Option<PointerKind>) {
        let mut readings = self.lock();
        let sample = sample.map(PointerSample::sanitized);
        let kind = if sample.is_some() { Some(PointerKind::Pen) } else { kind };
        if let Some(sample) = sample {
            if readings.queued.len() >= MOST_QUEUED {
                readings.queued.remove(0);
            }
            readings.queued.push(sample);
        }
        readings.current = sample;
        readings.verified_kind = Some(match readings.verified_kind {
            None => kind,
            Some(previous) if previous == kind => previous,
            _ => None,
        });
    }

    /// Sets whether the barrel button is down.
    pub fn set_barrel(&self, down: bool) {
        self.lock().barrel = down;
    }

    /// Reads one locked batch. Physical pointer events take readings and origin; a synthetic window repair
    /// retires only its numeric contact. Pure legacy injected input keeps its numeric view without taking
    /// readings or verified origin from the physical pass they describe. A pen
    /// reports pressure 0 while it hovers and as it lifts (X11, macOS), which is no contact: a batch that also holds a
    /// contact reading drops its pressure-0 readings, so a stroke's last moves keep the pressure the pen left with and
    /// a tap its own (#1798).
    fn snapshot(&self, consume: bool, consume_origin: bool) -> PenPass {
        let mut readings = self.lock();
        // Pure legacy injection peeks; physical input and window repairs retire their numeric contact.
        // Only a physical delivery takes verified origin. The queue is bounded by MOST_QUEUED.
        let mut samples = if consume { std::mem::take(&mut readings.queued) } else { readings.queued.clone() };
        if samples.iter().any(|sample| sample.pressure > 0.0) {
            samples.retain(|sample| sample.pressure > 0.0);
        }
        let before = readings.before;
        if consume && let Some(&last) = samples.last() {
            readings.before = Some(last);
        }
        // Samples, live state and origin describe one producer batch. Taking them under separate
        // locks can consume the next producer event's origin without its samples.
        let latest = readings.current;
        let contact = samples.last().copied().filter(|sample| sample.pressure > 0.0);
        // A repair or mixed pass can retire the lifted tap without reporting an origin. Its
        // pen origin belongs to those samples, never to a later physical move.
        if consume && !consume_origin && latest.is_none() && !samples.is_empty() && readings.verified_kind == Some(Some(PointerKind::Pen)) {
            readings.verified_kind = None;
        }
        let current = match contact {
            Some(contact) if latest.is_none_or(|latest| latest.pressure <= 0.0) => Some(contact),
            _ => latest,
        };
        PenPass {
            before,
            samples,
            current,
            verified_kind: if consume_origin { readings.verified_kind.take().flatten() } else { None },
            barrel: readings.barrel,
            barrel_press: readings.barrel_press,
        }
    }

    /// The latest reading, if the pen is on the tablet.
    pub fn current(&self) -> Option<PointerSample> {
        self.lock().current
    }

    /// Whether the barrel button is down.
    pub(crate) fn barrel(&self) -> bool {
        self.lock().barrel
    }

    /// Whether the contact under way went down with the barrel button held.
    pub(crate) fn barrel_press(&self) -> bool {
        self.lock().barrel_press
    }

    /// Records whether the contact under way reports as the secondary button.
    pub(crate) fn set_barrel_press(&self, down: bool) {
        self.lock().barrel_press = down;
    }
}

/// The pen source `install` was given, in the context's pass state.
#[derive(Default)]
pub(crate) struct InstalledPen(Option<PenSource>);

/// Keeps `source` as the context's pen feed; `None` reports no pen.
pub(crate) fn install(ctx: &Context, source: Option<PenSource>) {
    pass_state::with::<InstalledPen, _>(ctx, |pen| pen.0 = source);
}

/// The context's pen feed, when the app gave one.
pub(crate) fn source(ctx: &Context) -> Option<PenSource> {
    pass_state::with::<InstalledPen, _>(ctx, |pen| pen.0.clone())
}

/// One atomic pen snapshot: queued and current readings, the batch's verified origin and the barrel state.
pub(crate) struct PenPass {
    /// Agreed physical origin of the consumed batch; unknown for idle and legacy injected snapshots.
    pub verified_kind: Option<PointerKind>,
    /// The last reading before the pass's own.
    before: Option<PointerSample>,
    samples: Vec<PointerSample>,
    /// The pen's reading for the pass as a whole (its press and release): the latest reading, or the pass's last
    /// contact reading when the pen lifted (or reads pressure 0) by the time the pass runs, as after a tap shorter than
    /// a pass; `None` once the pen left the tablet with no contact in the pass.
    pub current: Option<PointerSample>,
    /// The barrel button is down.
    pub barrel: bool,
    /// The contact under way went down with the barrel button held.
    pub barrel_press: bool,
}

impl PenPass {
    /// Drains `source` for a physical pointer-event pass: its moves take the readings.
    pub(crate) fn read(source: &PenSource) -> Self {
        source.snapshot(true, true)
    }

    /// The same numeric snapshot as a read, without consuming the physical batch: pure legacy injected pointer input
    /// keeps its pressure pairing but cannot take the readings or verified origin of the next physical pass.
    pub(crate) fn peek(source: &PenSource) -> Self {
        source.snapshot(false, false)
    }

    /// Retires the numeric contact used by a synthetic window-release repair, without claiming
    /// or consuming the origin of a later physical pointer event.
    pub(crate) fn repair(source: &PenSource) -> Self {
        source.snapshot(true, false)
    }

    /// The live state of `source` with no readings, for a pass with no pointer event: the queue stays for the pass
    /// that carries the moves.
    pub(crate) fn live(source: &PenSource) -> Self {
        PenPass {
            before: None,
            samples: Vec::new(),
            current: source.current(),
            verified_kind: None,
            barrel: source.barrel(),
            barrel_press: source.barrel_press(),
        }
    }

    /// The pass of an injected step that carries the pen's reading `sample`: the one reading of the pass, on the
    /// tablet, with the barrel button up.
    pub(crate) fn injected(sample: PointerSample) -> Self {
        let sample = sample.sanitized();
        PenPass {
            before: None,
            samples: vec![sample],
            current: Some(sample),
            verified_kind: Some(PointerKind::Pen),
            barrel: false,
            barrel_press: false,
        }
    }

    /// Whether the pen reported in the pass or is on the tablet: the pointer is the pen.
    pub(crate) fn active(&self) -> bool {
        self.current.is_some() || !self.samples.is_empty()
    }

    /// Whether the pass's own readings hold a contact: the pen pressed the tablet since the last drain.
    pub(crate) fn pressed(&self) -> bool {
        self.samples.iter().any(|sample| sample.pressure > 0.0)
    }

    /// The reading of move `nr` of the pass's `moves` pointer moves. The pen reports at its own rate: the pass's
    /// readings, after the last reading before them, spread evenly over its moves, so as many moves as readings take
    /// one reading each and the last move takes the latest. A move between two readings takes the pressure and tilt
    /// between them, the rotation between them the short way round, and the nearer one's end. A pass with no new
    /// reading repeats the current one.
    /// Rotation availability belongs to the target reading, not to the interpolated angle. The
    /// legacy interpolation also blends an absent or unknown endpoint's numeric placeholder;
    /// only a move paired exactly to a reading has that reading's measured angle.
    pub(crate) fn paired(&self, nr: usize, moves: usize) -> Option<PointerSample> {
        let Some(&first) = self.samples.first() else { return self.current };
        let start = self.before.unwrap_or(first);
        let count = self.samples.len();
        // Point 0 is the reading before the pass, point i the pass's reading i - 1.
        let point = |i: usize| if i == 0 { start } else { self.samples[i.min(count) - 1] };
        let moves = moves.max(1);
        let at = ((nr + 1).min(moves) * count) as f32 / moves as f32;
        let below = at.floor() as usize;
        let (a, b, t) = (point(below), point(below + 1), at - below as f32);
        let lerp = |from: f32, to: f32| from + (to - from) * t;
        let turn = std::f32::consts::TAU;
        let rotation = (b.rotation - a.rotation + turn * 1.5).rem_euclid(turn) - turn / 2.0;
        let mut sample = if t < 0.5 { a } else { b };
        sample.pressure = lerp(a.pressure, b.pressure);
        sample.tilt = [lerp(a.tilt[0], b.tilt[0]), lerp(a.tilt[1], b.tilt[1])];
        sample.rotation = a.rotation + rotation * t;
        // The target reading owns availability. A previous measured angle must not make a
        // current missing/unknown axis look present; keep the existing numeric interpolation.
        sample.rotation_available = if t == 0.0 { a.rotation_available } else { b.rotation_available };
        Some(sample.sanitized())
    }
}
