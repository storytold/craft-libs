//! The clock that a transfer's retry window is measured on.

use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::time::{Duration, Instant};

#[cfg(test)]
pub(crate) use manual::{ManualClock, Wait};

/// Tells the time of the retry window and makes its waits. It is the system's clock, except in a test that moves a
/// clock of its own, so that no result depends on how fast the test runs.
#[derive(Clone, Debug, Default)]
pub(super) struct Clock {
    #[cfg(test)]
    manual: Option<std::sync::Arc<ManualClock>>,
}

impl Clock {
    pub(super) fn now(&self) -> Instant {
        #[cfg(test)]
        if let Some(manual) = &self.manual {
            return manual.now();
        }
        Instant::now()
    }

    /// Waits for `time`.
    pub(super) fn wait(&self, time: Duration) {
        #[cfg(test)]
        if let Some(manual) = &self.manual {
            return manual.advance(time);
        }
        std::thread::sleep(time);
    }

    /// Waits until `edge`, or until `finished` closes: whether the edge came first.
    pub(super) fn reaches(&self, edge: Instant, finished: &Receiver<()>) -> bool {
        #[cfg(test)]
        if let Some(manual) = &self.manual {
            return manual.reaches(edge, finished);
        }
        finished.recv_timeout(edge.saturating_duration_since(self.now())) == Err(RecvTimeoutError::Timeout)
    }

    /// `edge` as an instant of the system's clock, for code that reads only that one.
    pub(super) fn on_system(&self, edge: Instant) -> Instant {
        #[cfg(test)]
        if let Some(manual) = &self.manual {
            return Instant::now() + edge.saturating_duration_since(manual.now());
        }
        edge
    }
}

#[cfg(test)]
mod manual {
    use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};

    use ureq::unversioned::transport::{Buffers, NextTimeout, Transport};

    use super::*;

    /// How long one look at a socket or a channel lasts before the clock is read again. It delays a test, never
    /// decides one.
    const LOOK: Duration = Duration::from_millis(2);

    /// Something that waits on the clock until it is moved.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub(crate) enum Wait {
        /// The watchdog, for the retry window's edge.
        Edge,
        /// A request, for its reply or the reply's body, with the timeout that would end it.
        Reply(ureq::Timeout),
    }

    /// A clock that stands still until a test, or a wait of the transfer itself, moves it.
    #[derive(Debug)]
    pub(crate) struct ManualClock {
        start: Instant,
        state: Mutex<State>,
        changed: Condvar,
    }

    #[derive(Debug, Default)]
    struct State {
        moved: Duration,
        waits: Vec<(Wait, Instant)>,
        /// The watchdog's edge was reached, so it, not the request's own timeout, ends the request in progress.
        stopped_at_edge: bool,
    }

    impl ManualClock {
        pub(crate) fn new() -> Arc<Self> {
            Arc::new(Self { start: Instant::now(), state: Mutex::default(), changed: Condvar::new() })
        }

        fn state(&self) -> MutexGuard<'_, State> {
            self.state.lock().unwrap_or_else(PoisonError::into_inner)
        }

        pub(super) fn now(&self) -> Instant {
            self.start + self.moved()
        }

        /// How far the clock was moved since it was made.
        pub(crate) fn moved(&self) -> Duration {
            self.state().moved
        }

        pub(crate) fn advance(&self, time: Duration) {
            self.state().moved += time;
        }

        /// Returns once the transfer makes `wait`, with the instant that wait ends at.
        pub(crate) fn wait_started(&self, wait: Wait) -> Instant {
            let find = |state: &State| state.waits.iter().find(|(made, _)| *made == wait).map(|(_, until)| *until);
            let (state, _) = self
                .changed
                .wait_timeout_while(self.state(), Duration::from_secs(10), |state| find(state).is_none())
                .unwrap_or_else(PoisonError::into_inner);
            find(&state).unwrap_or_else(|| panic!("the transfer never made the wait {wait:?}"))
        }

        /// Moves the clock to the end of `wait` once the transfer makes it.
        pub(crate) fn expire(&self, wait: Wait) {
            let until = self.wait_started(wait);
            let mut state = self.state();
            state.moved = state.moved.max(until.saturating_duration_since(self.start));
            state.stopped_at_edge = wait == Wait::Edge;
        }

        fn waiting(&self, wait: Wait, until: Instant) -> Waiting<'_> {
            self.state().waits.push((wait, until));
            self.changed.notify_all();
            Waiting { clock: self, wait: (wait, until) }
        }

        pub(super) fn reaches(&self, edge: Instant, finished: &Receiver<()>) -> bool {
            let _waiting = self.waiting(Wait::Edge, edge);
            loop {
                if finished.recv_timeout(LOOK) != Err(RecvTimeoutError::Timeout) {
                    return false;
                }
                if self.now() >= edge {
                    return true;
                }
            }
        }
    }

    /// Ends a [`Wait`] when it drops.
    struct Waiting<'a> {
        clock: &'a ManualClock,
        wait: (Wait, Instant),
    }

    impl Drop for Waiting<'_> {
        fn drop(&mut self) {
            let mut state = self.clock.state();
            if let Some(at) = state.waits.iter().position(|wait| *wait == self.wait) {
                state.waits.swap_remove(at);
            }
        }
    }

    impl Clock {
        pub(in crate::client) fn manual(clock: &Arc<ManualClock>) -> Self {
            Self { manual: Some(clock.clone()) }
        }

        /// `transport`, opened now for a request with `config`, with its waits for a reply made on this clock.
        pub(in crate::client) fn timed(&self, transport: Box<dyn Transport>, config: &ureq::config::Config) -> Box<dyn Transport> {
            let Some(clock) = &self.manual else { return transport };
            let timeouts = config.timeouts();
            Box::new(Timed {
                inner: transport,
                clock: clock.clone(),
                opened: clock.now(),
                body_from: None,
                request: timeouts.global,
                headers: timeouts.recv_response,
                body: timeouts.recv_body,
            })
        }
    }

    /// A connection that measures its request's time limits on the clock alone. What is left of a limit in ureq's own
    /// count is less by the time the test took, so it is not used.
    #[derive(Debug)]
    struct Timed {
        inner: Box<dyn Transport>,
        clock: Arc<ManualClock>,
        opened: Instant,
        body_from: Option<Instant>,
        request: Option<Duration>,
        headers: Option<Duration>,
        body: Option<Duration>,
    }

    impl Timed {
        /// When the wait that ureq gives `timeout` ends.
        fn until(&mut self, timeout: NextTimeout) -> Instant {
            let now = self.clock.now();
            let (from, limit) = match timeout.reason {
                ureq::Timeout::Global => (self.opened, self.request),
                ureq::Timeout::RecvResponse => (now, self.headers),
                ureq::Timeout::RecvBody => (*self.body_from.get_or_insert(now), self.body),
                _ => (now, None),
            };
            from + limit.unwrap_or(*timeout.after)
        }
    }

    fn for_the_time_of(look: Duration, timeout: NextTimeout) -> NextTimeout {
        NextTimeout { after: ureq::unversioned::transport::time::Duration::Exact(look), ..timeout }
    }

    impl Transport for Timed {
        fn buffers(&mut self) -> &mut dyn Buffers {
            self.inner.buffers()
        }

        fn transmit_output(&mut self, amount: usize, timeout: NextTimeout) -> Result<(), ureq::Error> {
            self.inner.transmit_output(amount, for_the_time_of(Duration::from_secs(30), timeout))
        }

        fn await_input(&mut self, timeout: NextTimeout) -> Result<bool, ureq::Error> {
            let until = self.until(timeout);
            let clock = self.clock.clone();
            let _waiting = clock.waiting(Wait::Reply(timeout.reason), until);
            // Only a document request's wait for its headers has the watchdog.
            let watched = timeout.reason == ureq::Timeout::RecvResponse;
            // A request that nothing answers and no one ends must fail its test, not hang it.
            for _ in 0..10_000 {
                let result = self.inner.await_input(for_the_time_of(LOOK, timeout));
                let mut state = clock.state();
                let stopped = watched && state.stopped_at_edge;
                if !stopped && clock.start + state.moved >= until {
                    // What arrives after the deadline is late, however soon this look found it.
                    return Err(ureq::Error::Timeout(timeout.reason));
                }
                if !matches!(result, Err(ureq::Error::Timeout(_))) {
                    if stopped {
                        state.stopped_at_edge = false;
                    }
                    return result;
                }
            }
            panic!("a request got no reply, and neither the clock nor the watchdog ended it ({:?})", timeout.reason);
        }

        fn is_open(&mut self) -> bool {
            self.inner.is_open()
        }

        fn is_tls(&self) -> bool {
            self.inner.is_tls()
        }
    }
}
