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

/// `WT_CTXCLOSE`, `WT_CTXUPDATE`, `WT_PROXIMITY`, `WT_INFOCHANGE` and `WT_MAXOFFSET` past the context's message base
/// (`wintab.h`).
const CTXCLOSE: u32 = 2;
const CTXUPDATE: u32 = 3;
const PROXIMITY: u32 = 5;
const INFOCHANGE: u32 = 6;
const MAXOFFSET: u32 = 0xF;

/// Whether a cursor of this `CSR_TYPE` is an airbrush (Wintab basics: `(CSR_TYPE & 0x0F06) == 0x0902`).
pub(crate) fn is_airbrush(csr_type: u32) -> bool {
    csr_type & 0x0F06 == 0x0902
}

/// Whether a cursor of this `CSR_TYPE` is a tablet mouse or a puck (`0x0004`, `0x0006` and the five-button mouse's
/// `0x0806`), under the mask of [`is_airbrush`]. Any other type, with the 0 of a driver that reports none, is taken
/// for a pen.
pub(crate) fn is_puck(csr_type: u32) -> bool {
    matches!(csr_type & 0x0F06, 0x0004 | 0x0006 | 0x0806)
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
    /// The driver changed the context's settings (`WT_CTXUPDATE` naming it), its mapping to the screen among them.
    Updated,
    /// The pen came into or left the tablet's range (`WT_PROXIMITY` for the hardware, not just the context).
    Proximity { entering: bool },
}

/// The notice in `message`, for the context `handle` whose messages start at `base`.
pub(crate) fn notice(message: u32, wparam: usize, lparam: isize, base: u32, handle: usize) -> Option<Notice> {
    let (low, high) = (lparam as u32 & 0xFFFF, lparam as u32 >> 16);
    match message.checked_sub(base)? {
        CTXCLOSE if wparam == handle => Some(Notice::Closed),
        CTXUPDATE if wparam == handle => Some(Notice::Updated),
        PROXIMITY if wparam == handle && high != 0 => Some(Notice::Proximity { entering: low != 0 }),
        INFOCHANGE => Some(Notice::InfoChanged),
        _ => None,
    }
}

/// Whether `message` is one of the WinTab messages of a context whose messages start at `base`.
pub(crate) fn is_wintab(message: u32, base: u32) -> bool {
    message.checked_sub(base).is_some_and(|offset| offset <= MAXOFFSET)
}

/// The driver's notices since the last poll. The hooks note them without touching the reader's state, which a driver
/// call of the poll may be holding when the driver pumps this thread's messages.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Notices {
    pub closed: bool,
    pub info_changed: bool,
    pub updated: bool,
    /// The pen left the tablet at least once.
    pub left: bool,
    /// The last proximity notice was the pen coming into range.
    entered_last: bool,
}

impl Default for Notices {
    fn default() -> Self {
        Self::NONE
    }
}

impl Notices {
    pub const NONE: Self = Self { closed: false, info_changed: false, updated: false, left: false, entered_last: false };

    pub fn add(&mut self, notice: Notice) {
        match notice {
            Notice::Closed => self.closed = true,
            Notice::InfoChanged => self.info_changed = true,
            Notice::Updated => self.updated = true,
            Notice::Proximity { entering } => {
                self.left |= !entering;
                self.entered_last = entering;
            }
        }
    }
}

/// Turns the context's packets and proximity messages into what the reader reports: `Some(sample)` per packet in the
/// context, and `None` once when the pen has gone.
#[derive(Debug, Default)]
pub(crate) struct Feed {
    /// A sample was reported and no `None` since.
    pen: bool,
    /// The last sample reported had a pressure above 0.
    pressing: bool,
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
        self.pressing = sample.pressure > 0.0;
        self.last_packet = Some(now);
        Some(Some(sample))
    }

    /// A packet of a tablet mouse or puck: it takes over from the pen, unless the pen is pressing the tablet, when a
    /// puck beside it does not interrupt its stroke.
    pub fn puck(&mut self) -> Option<Option<Sample>> {
        if self.pressing { None } else { self.leave() }
    }

    /// A hardware proximity message (`WT_PROXIMITY` with the high word set).
    pub fn proximity(&mut self, entering: bool) {
        self.away = !entering;
        self.reports_leave |= !entering;
        // The next packet of a pen still on the tablet says again that it presses.
        self.pressing &= entering;
    }

    /// The proximity notices since the last poll, in their order: a leave and a return both count.
    pub fn notices(&mut self, notices: Notices) {
        if notices.left {
            self.proximity(false);
        }
        if notices.entered_last {
            self.proximity(true);
        }
    }

    /// After the packets of a poll: the pen has gone when the driver said it left the tablet or, for a driver that has
    /// never said so, it has sent nothing for a long time. A pen held still sends no packets, so a quiet spell alone is
    /// not a leave.
    pub fn settle(&mut self, now: Instant) -> Option<Option<Sample>> {
        let silent = self.last_packet.is_some_and(|at| now.saturating_duration_since(at) >= SILENT_LEAVE);
        if self.away || (silent && !self.reports_leave) { self.leave() } else { None }
    }

    /// The context closed: the pen leaves, and the next context starts with no word of it having left the tablet,
    /// since a return while no context was open sends nothing.
    pub fn closed(&mut self) -> Option<Option<Sample>> {
        self.away = false;
        self.leave()
    }

    /// The pen has gone, or the context closed: `None` once, if a sample was reported.
    pub fn leave(&mut self) -> Option<Option<Sample>> {
        self.pressing = false;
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
    const ART_PEN: u32 = 0x0804;
    const TABLET_MOUSE: u32 = 0x0004;
    const PUCK: u32 = 0x0006;
    const FIVE_BUTTON_MOUSE: u32 = 0x0806;
    /// A driver that reports no `CSR_TYPE`.
    const NO_TYPE: u32 = 0;

    #[test]
    fn only_an_airbrush_reads_a_wheel() {
        assert!(is_airbrush(AIRBRUSH) && is_airbrush(AIRBRUSH_ERASER));
        assert!(!is_airbrush(PEN) && !is_airbrush(ERASER) && !is_airbrush(PUCK));
    }

    #[test]
    fn a_tablet_mouse_is_no_pen_and_an_unknown_cursor_is_one() {
        assert!(is_puck(PUCK) && is_puck(TABLET_MOUSE) && is_puck(FIVE_BUTTON_MOUSE));
        for pen in [PEN, ERASER, AIRBRUSH, AIRBRUSH_ERASER, ART_PEN, NO_TYPE] {
            assert!(!is_puck(pen), "{pen:#x}");
        }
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
        assert_eq!(notice(base + CTXCLOSE, ours, 0, base, ours), Some(Notice::Closed));
        assert_eq!(notice(base + CTXCLOSE, theirs, 0, base, ours), None);
        assert_eq!(notice(base + INFOCHANGE, 0, 0, base, ours), Some(Notice::InfoChanged));
        assert_eq!(notice(base + CTXUPDATE, ours, 0, base, ours), Some(Notice::Updated));
        assert_eq!(notice(base + CTXUPDATE, theirs, 0, base, ours), None);
        assert_eq!(notice(base, ours, ours as isize, base, ours), None, "a packet is no notice");
        assert_eq!(notice(0x0010, ours, 0, base, ours), None);
    }

    #[test]
    fn only_the_hardware_proximity_of_this_context_is_a_notice() {
        let (base, ours, theirs) = (0x7FF0, 0x1234, 0x5678);
        let (hardware_enter, hardware_leave, context_enter) = (0x0001_0001, 0x0001_0000, 0x0000_0001);
        assert_eq!(notice(base + PROXIMITY, ours, hardware_enter, base, ours), Some(Notice::Proximity { entering: true }));
        assert_eq!(notice(base + PROXIMITY, ours, hardware_leave, base, ours), Some(Notice::Proximity { entering: false }));
        assert_eq!(notice(base + PROXIMITY, ours, context_enter, base, ours), None, "the cursor entering the context only");
        assert_eq!(notice(base + PROXIMITY, theirs, hardware_leave, base, ours), None);
        assert!(is_wintab(base, base) && is_wintab(base + MAXOFFSET, base));
        assert!(!is_wintab(base - 1, base) && !is_wintab(base + MAXOFFSET + 1, base));
    }

    #[test]
    fn a_leave_noted_while_the_poll_ran_still_ends_the_pen() {
        let now = Instant::now();
        let mut feed = Feed::default();
        feed.packet(sample(), now);
        let mut notices = Notices::default();
        notices.add(Notice::Proximity { entering: false });
        feed.notices(notices);
        assert_eq!(feed.settle(now), Some(None));
    }

    #[test]
    fn a_leave_and_a_return_between_polls_keep_the_pen_and_trust_the_driver() {
        let now = Instant::now();
        let mut feed = Feed::default();
        feed.packet(sample(), now);
        let mut notices = Notices::default();
        notices.add(Notice::Proximity { entering: false });
        notices.add(Notice::Proximity { entering: true });
        feed.notices(notices);
        assert_eq!(feed.settle(now + SILENT_LEAVE * 2), None, "back in range, and the driver reports leaving");
        assert!(feed.has_pen());
    }

    #[test]
    fn a_puck_takes_over_from_a_hovering_pen_and_not_from_one_that_presses() {
        let now = Instant::now();
        let mut feed = Feed::default();
        assert_eq!(feed.puck(), None, "nothing to clear before a pen");
        feed.packet(sample(), now);
        assert_eq!(feed.puck(), None);
        assert!(feed.has_pen(), "a puck moving beside a stroke");
        feed.packet(Some(Sample { pressure: 0.0, ..Default::default() }), now);
        assert_eq!(feed.puck(), Some(None), "the pen has lifted");
        assert_eq!(feed.puck(), None, "the leave is reported once");
        assert!(!feed.has_pen());
        assert_eq!(feed.packet(sample(), now), Some(sample()), "the pen is back");
        let mut notices = Notices::default();
        notices.add(Notice::Proximity { entering: false });
        notices.add(Notice::Proximity { entering: true });
        feed.notices(notices);
        assert_eq!(feed.puck(), Some(None), "the pressing pen left and the puck came between two polls");
    }

    #[test]
    fn a_new_context_forgets_that_the_pen_had_left() {
        let now = Instant::now();
        let mut feed = Feed::default();
        feed.packet(sample(), now);
        feed.proximity(false);
        assert_eq!(feed.closed(), Some(None));
        // The pen came back while no context was open, so its return was never reported.
        assert_eq!(feed.packet(sample(), now), Some(sample()));
        assert_eq!(feed.settle(now), None, "a pen sending packets in the new context is in use");
        assert!(feed.has_pen());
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
