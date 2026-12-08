//! The WinTab reader's rules that need no driver, so they build and are tested on every platform: the airbrush wheel,
//! when a pen counts as gone, when a failed driver step is tried again, and the driver's notices about the context.
//!
//! The airbrush detection, the wheel's range, the notices and the retry follow VectorCraft's
//! `apps/vectorcraft/src/windows_wintab.rs` (storytold/vectorcraft, commits ea78ee5022, 29fa62b46c and 7bf46c2101,
//! MIT OR Apache-2.0).

use std::time::{Duration, Instant};

use crate::Sample;

/// A failed open or overlap call is tried again this long after it failed.
pub(crate) const RETRY: Duration = Duration::from_secs(2);

/// A pen that sent nothing for this long is taken as gone, unless the driver has shown that it reports the pen
/// leaving (`WT_PROXIMITY`).
const SILENT_LEAVE: Duration = Duration::from_secs(60);

/// `WT_CTXCLOSE` and `WT_INFOCHANGE` past the context's message base (`wintab.h`).
const CTXCLOSE: u32 = 2;
const INFOCHANGE: u32 = 6;

/// Whether a cursor of this `CSR_TYPE` is an airbrush (Wintab basics: `(CSR_TYPE & 0x0F06) == 0x0902`).
pub(crate) fn is_airbrush(csr_type: u32) -> bool {
    csr_type & 0x0F06 == 0x0902
}

/// The finger wheel, 0..=1, for the absolute tangential pressure `raw` on a device whose `DVC_TPRESSURE` range is
/// `min..=max`. `pktdef.h` types the value unsigned; with a range below 0 it is read as signed. A value outside the
/// range, or an empty range, reads as no wheel.
pub(crate) fn wheel(min: i32, max: i32, raw: u32) -> Option<f32> {
    let (min, max) = (i64::from(min), i64::from(max));
    if min >= max {
        return None;
    }
    let value = if min < 0 { i64::from(raw as i32) } else { i64::from(raw) };
    (min..=max).contains(&value).then(|| ((value - min) as f64 / (max - min) as f64) as f32)
}

/// Whether a driver step that last failed at `failed` is tried at `now`: at once when it has not failed.
pub(crate) fn due(failed: Option<Instant>, now: Instant) -> bool {
    failed.is_none_or(|at| now.saturating_duration_since(at) >= RETRY)
}

/// What the driver says about the open context, from a message sent or posted to its window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Notice {
    /// The driver closed the context (`WT_CTXCLOSE` naming it): its handle is no longer valid.
    Closed,
    /// The driver's information changed (`WT_INFOCHANGE`), for example a tablet was plugged in.
    InfoChanged,
}

/// The notice in `message`, for the context `handle` whose messages start at `base`.
pub(crate) fn notice(message: u32, wparam: usize, base: u32, handle: usize) -> Option<Notice> {
    match message.checked_sub(base)? {
        CTXCLOSE if wparam == handle => Some(Notice::Closed),
        INFOCHANGE => Some(Notice::InfoChanged),
        _ => None,
    }
}

/// Turns the context's packets and proximity messages into what the reader reports: `Some(sample)` per packet in the
/// context, and `None` once when the pen has gone.
#[derive(Debug, Default)]
pub(crate) struct Feed {
    /// A sample was reported and no `None` since.
    pen: bool,
    last_packet: Option<Instant>,
    /// The driver's last hardware proximity message said the pen left the tablet.
    away: bool,
    /// The driver has reported a pen leaving the tablet, so it is trusted to report the next one.
    reports_leave: bool,
}

impl Feed {
    /// A packet: its sample, or `None` for a packet out of the context. Returns what to report.
    pub fn packet(&mut self, sample: Option<Sample>, now: Instant) -> Option<Option<Sample>> {
        let Some(sample) = sample else { return self.leave() };
        self.pen = true;
        self.last_packet = Some(now);
        Some(Some(sample))
    }

    /// A hardware proximity message (`WT_PROXIMITY` with the high word set).
    pub fn proximity(&mut self, entering: bool) {
        self.away = !entering;
        self.reports_leave |= !entering;
    }

    /// After the packets of a poll: the pen has gone when the driver said it left the tablet or, for a driver that has
    /// never said so, it has sent nothing for a long time. A pen held still sends no packets, so a quiet spell alone is
    /// not a leave.
    pub fn settle(&mut self, now: Instant) -> Option<Option<Sample>> {
        let silent = self.last_packet.is_some_and(|at| now.saturating_duration_since(at) >= SILENT_LEAVE);
        if self.away || (silent && !self.reports_leave) { self.leave() } else { None }
    }

    /// The pen has gone, or the context closed: `None` once, if a sample was reported.
    pub fn leave(&mut self) -> Option<Option<Sample>> {
        std::mem::take(&mut self.pen).then_some(None)
    }

    /// Whether the last report was a sample.
    pub fn has_pen(&self) -> bool {
        self.pen
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const AIRBRUSH: u32 = 0x0902;
    const AIRBRUSH_ERASER: u32 = 0x090A;
    const PEN: u32 = 0x0802;
    const ERASER: u32 = 0x080A;
    const PUCK: u32 = 0x0006;

    #[test]
    fn only_an_airbrush_reads_a_wheel() {
        assert!(is_airbrush(AIRBRUSH) && is_airbrush(AIRBRUSH_ERASER));
        assert!(!is_airbrush(PEN) && !is_airbrush(ERASER) && !is_airbrush(PUCK));
    }

    #[test]
    fn the_wheel_spans_the_device_range() {
        let low = wheel(0, 1023, 0).unwrap_or(f32::NAN);
        let high = wheel(0, 1023, 1023).unwrap_or(f32::NAN);
        let middle = wheel(0, 1023, 512).unwrap_or(f32::NAN);
        assert!(low < middle && middle < high, "{low} {middle} {high}");
        assert_eq!((low, high), (0.0, 1.0));
    }

    #[test]
    fn a_range_below_zero_reads_the_value_as_signed() {
        let below = wheel(-1023, 1023, (-512i32) as u32);
        let zero = wheel(-1023, 1023, 0);
        assert!(below.zip(zero).is_some_and(|(b, z)| b < z), "{below:?} {zero:?}");
    }

    #[test]
    fn a_value_outside_the_range_or_an_empty_range_is_no_wheel() {
        assert_eq!(wheel(0, 1023, 1024), None);
        assert_eq!(wheel(0, 1023, u32::MAX), None, "an unsigned range does not wrap -1 into it");
        assert_eq!(wheel(-1023, 1023, (-1024i32) as u32), None);
        assert_eq!(wheel(5, 5, 5), None);
    }

    #[test]
    fn a_failed_step_waits_before_it_is_tried_again() {
        let failed = Instant::now();
        assert!(due(None, failed));
        assert!(!due(Some(failed), failed + RETRY / 2));
        assert!(due(Some(failed), failed + RETRY));
    }

    #[test]
    fn only_a_close_of_this_context_closes_it() {
        let (base, ours, theirs) = (0x7FF0, 0x1234, 0x5678);
        assert_eq!(notice(base + CTXCLOSE, ours, base, ours), Some(Notice::Closed));
        assert_eq!(notice(base + CTXCLOSE, theirs, base, ours), None);
        assert_eq!(notice(base + INFOCHANGE, 0, base, ours), Some(Notice::InfoChanged));
        assert_eq!(notice(base, ours, base, ours), None, "a packet is no notice");
        assert_eq!(notice(0x0010, ours, base, ours), None);
    }

    fn sample() -> Option<Sample> {
        Some(Sample { pressure: 0.5, ..Default::default() })
    }

    #[test]
    fn a_pen_held_still_stays_when_the_driver_reports_leaving() {
        let start = Instant::now();
        let mut feed = Feed::default();
        // The driver showed that it reports the pen leaving the tablet.
        feed.proximity(false);
        feed.proximity(true);
        assert_eq!(feed.packet(sample(), start), Some(sample()));
        assert_eq!(feed.settle(start + SILENT_LEAVE * 2), None, "a held pen sends no packets");
        assert!(feed.has_pen());
        feed.proximity(false);
        assert_eq!(feed.settle(start + SILENT_LEAVE * 2), Some(None));
        assert_eq!(feed.settle(start + SILENT_LEAVE * 2), None, "the leave is reported once");
    }

    #[test]
    fn a_driver_that_never_reports_leaving_times_the_pen_out() {
        let start = Instant::now();
        let mut feed = Feed::default();
        feed.packet(sample(), start);
        assert_eq!(feed.settle(start + SILENT_LEAVE / 2), None);
        assert_eq!(feed.settle(start + SILENT_LEAVE), Some(None));
        assert!(!feed.has_pen());
    }

    #[test]
    fn a_packet_out_of_the_context_is_a_leave_once() {
        let now = Instant::now();
        let mut feed = Feed::default();
        assert_eq!(feed.packet(None, now), None, "nothing to clear before a sample");
        feed.packet(sample(), now);
        assert_eq!(feed.packet(None, now), Some(None));
        assert_eq!(feed.packet(None, now), None);
    }
}
