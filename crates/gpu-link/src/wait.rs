//! Bound a missing reply, not the age of an already delivered picture.
use std::sync::mpsc::{Receiver, RecvTimeoutError, TryRecvError};
use std::time::{Duration, Instant};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

// A worker may take seconds per frame. The pipe serves each admitted lane
// once before seeing this request. A dead worker closes the pipe immediately.
pub(super) const FRAME: Duration = Duration::from_secs(120);
const SLICE: Duration = Duration::from_millis(50);

pub(super) fn check_pending(elapsed: Duration, budget: Duration) -> Result<bool> {
    if elapsed >= budget {
        return Err("linked frame watchdog expired without completion".into());
    }
    Ok(false)
}

pub(super) fn poll<T>(rx: &Receiver<T>, elapsed: Duration, budget: Duration) -> Result<Option<T>> {
    match rx.try_recv() {
        Ok(value) => Ok(Some(value)),
        Err(TryRecvError::Empty) => {
            check_pending(elapsed, budget)?;
            Ok(None)
        }
        Err(e) => Err(e.into()),
    }
}

pub(super) fn until<T>(
    start: Instant,
    budget: Duration,
    cancelled: &impl Fn() -> bool,
    mut step: impl FnMut(Duration) -> Result<Option<T>>,
) -> Result<T> {
    loop {
        if cancelled() {
            return Err("linked frame cancelled".into());
        }
        // A final zero-time probe accepts work that finished while the
        // caller was descheduled, even if its watchdog has since expired.
        let left = budget.saturating_sub(start.elapsed());
        if let Some(value) = step(left.min(SLICE))? {
            return Ok(value);
        }
        if left.is_zero() {
            return Err("linked frame watchdog expired without completion".into());
        }
    }
}

pub(super) fn receive<T>(rx: &Receiver<T>, start: Instant, budget: Duration, cancelled: &impl Fn() -> bool) -> Result<T> {
    until(start, budget, cancelled, |wait| match rx.recv_timeout(wait) {
        Ok(value) => Ok(Some(value)),
        Err(RecvTimeoutError::Timeout) => Ok(None),
        Err(e) => Err(e.into()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::channel;

    #[test]
    fn held_prediction_and_delayed_export_pickup_keep_their_replies() {
        let (send, rx) = channel();
        let elapsed = FRAME + Duration::from_secs(1);
        assert!(poll(&rx, elapsed, FRAME).is_err());
        send.send(17).unwrap();
        assert_eq!(poll(&rx, elapsed, FRAME).unwrap(), Some(17));
        send.send(18).unwrap();
        assert_eq!(receive(&rx, Instant::now(), Duration::ZERO, &|| false).unwrap(), 18);
    }

    #[test]
    fn slow_work_remains_pending_but_disconnect_and_cancellation_stop_waiting() {
        let (send, rx) = channel::<u64>();
        assert!(poll(&rx, Duration::from_secs(9), FRAME).unwrap().is_none());
        drop(send);
        assert!(poll(&rx, Duration::ZERO, FRAME).is_err());
        let attempts = std::cell::Cell::new(0);
        let result = until(Instant::now(), FRAME, &|| attempts.get() > 0, |_| {
            attempts.set(attempts.get() + 1);
            Ok(None::<u64>)
        });
        assert!(result.unwrap_err().to_string().contains("cancelled"));
        assert_eq!(attempts.get(), 1);
    }
}
