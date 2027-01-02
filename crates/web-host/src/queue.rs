//! Command intake shared by the connections to one host.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// A callback that wakes the frame loop when a command is queued.
pub(crate) type Repaint = Rc<dyn Fn()>;

/// One command's place in the intake queue. `params: None` is a provisional reservation: it holds
/// arrival order while its identifiers and `params` are read, and [`CommandQueue::drain`] never
/// delivers it. `token` identifies this reservation even if nested commands shift the queue.
pub(crate) struct Reserved {
    token: u64,
    id: String,
    request_id: Option<String>,
    id_bytes: usize,
    params: Option<String>,
}

/// Command intake shared by every connection to one host: one owner reads `<app>:cmd` messages,
/// and reservations stay out of the drain until their `params` are validated.
#[derive(Default)]
pub(crate) struct CommandQueue {
    /// Whether a listener has taken responsibility for command intake on this host.
    pub(crate) intake: Cell<bool>,
    /// In-flight and ready commands, in arrival order.
    pending: RefCell<Vec<Reserved>>,
    /// `params` bytes of ready commands.
    bytes: Cell<usize>,
    /// Identifier bytes of all reservations, provisional included.
    id_bytes: Cell<usize>,
    /// Monotonic identity for reservations.
    next_token: Cell<u64>,
    /// The callback `Host::set_repaint` installs, if any.
    #[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
    pub(crate) repaint: RefCell<Option<Repaint>>,
}

impl CommandQueue {
    /// Reserve the next arrival position before any getter on the message is read, so a getter
    /// that reentrantly dispatches another command cannot jump ahead of this one.
    pub(crate) fn reserve(&self) -> Option<u64> {
        let mut pending = self.pending.borrow_mut();
        if pending.len() >= crate::MAX_PENDING_COMMANDS {
            return None;
        }
        let token = self.next_token.get().wrapping_add(1);
        self.next_token.set(token);
        pending.push(Reserved { token, id: String::new(), request_id: None, id_bytes: 0, params: None });
        Some(token)
    }

    /// Fill validated identifiers for `token`, checking the identifier byte budget. Returns
    /// `false` (without changing the queue) when the reservation is gone or the budget is full.
    pub(crate) fn set_ids(&self, token: u64, id: String, request_id: Option<String>) -> bool {
        let id_bytes = id.len() + request_id.as_ref().map_or(0, |r| r.len());
        let mut pending = self.pending.borrow_mut();
        // This reservation already holds its slot, so it is not counted as an additional command.
        if !crate::has_room(pending.len().saturating_sub(1), self.bytes.get(), self.id_bytes.get(), 0, id_bytes) {
            return false;
        }
        let Some(entry) = pending.iter_mut().find(|r| r.token == token) else { return false };
        entry.id = id;
        entry.request_id = request_id;
        entry.id_bytes = id_bytes;
        self.id_bytes.set(self.id_bytes.get() + id_bytes);
        true
    }

    /// Make `token` drainable with validated `params`, or refuse it without changing the queue.
    pub(crate) fn complete(&self, token: u64, params: String) -> bool {
        let mut pending = self.pending.borrow_mut();
        if self.bytes.get().saturating_add(params.len()) > crate::MAX_PENDING_PARAMS_BYTES {
            return false;
        }
        let Some(entry) = pending.iter_mut().find(|r| r.token == token) else { return false };
        self.bytes.set(self.bytes.get() + params.len());
        entry.params = Some(params);
        true
    }

    /// Drop a refused reservation and release its accounting, without touching any other command.
    pub(crate) fn abort(&self, token: u64) {
        let mut pending = self.pending.borrow_mut();
        if let Some(pos) = pending.iter().position(|r| r.token == token) {
            let removed = pending.remove(pos);
            self.id_bytes.set(self.id_bytes.get().saturating_sub(removed.id_bytes));
            if let Some(params) = removed.params {
                self.bytes.set(self.bytes.get().saturating_sub(params.len()));
            }
        }
    }

    /// Drain the ready commands in arrival order, leaving provisional reservations in place.
    pub(crate) fn drain(&self) -> Vec<(String, String, Option<String>)> {
        let mut pending = self.pending.borrow_mut();
        let mut out = Vec::new();
        let mut i = 0;
        while i < pending.len() {
            if let Some(params) = pending[i].params.clone() {
                let ready = pending.remove(i);
                out.push((ready.id, params, ready.request_id));
            } else {
                i += 1;
            }
        }
        self.bytes.set(0);
        self.id_bytes.set(pending.iter().map(|r| r.id_bytes).sum());
        out
    }

    /// Discard every reservation, ready or provisional, and return their identifiers so the host
    /// can send a refusal for each. Used when an integration closes or switches documents.
    pub(crate) fn clear(&self) -> Vec<(String, Option<String>)> {
        let removed = std::mem::take(&mut *self.pending.borrow_mut());
        self.bytes.set(0);
        self.id_bytes.set(0);
        removed.into_iter().map(|r| (r.id, r.request_id)).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn provisional_reservation_is_never_drained_and_keeps_arrival_order() {
        let q = CommandQueue::default();
        // Command A reserves before its getters run.
        let a = q.reserve().unwrap_or_default();
        assert!(q.set_ids(a, "a".into(), Some("r1".into())));
        // A reentrant drain happens while A's `params` getter is still running.
        assert!(q.drain().is_empty(), "provisional commands must not reach the app");
        // B arrives during the getter and completes first.
        let b = q.reserve().unwrap_or_default();
        assert!(q.set_ids(b, "b".into(), None));
        assert!(q.complete(b, "{\"n\":2}".into()));
        // A finally completes; it must still precede B in the drain.
        assert!(q.complete(a, "{\"n\":1}".into()));
        assert_eq!(q.drain(), [("a".into(), "{\"n\":1}".into(), Some("r1".into())), ("b".into(), "{\"n\":2}".into(), None)]);
        assert_eq!(q.bytes.get(), 0);
        assert_eq!(q.id_bytes.get(), 0);
    }

    #[test]
    fn abort_removes_only_its_own_reservation() {
        let q = CommandQueue::default();
        let a = q.reserve().unwrap_or_default();
        assert!(q.set_ids(a, "a".into(), None));
        let b = q.reserve().unwrap_or_default();
        assert!(q.set_ids(b, "b".into(), Some("r2".into())));
        assert!(q.complete(b, "{}".into()));
        q.abort(a);
        assert_eq!(q.drain(), [("b".into(), "{}".into(), Some("r2".into()))]);
        assert_eq!(q.id_bytes.get(), 0);
        assert_eq!(q.bytes.get(), 0);
    }

    #[test]
    fn intake_and_budgets_are_enforced() {
        let q = CommandQueue::default();
        assert!(!q.intake.get());
        q.intake.set(true);
        let mut tokens = Vec::new();
        for _ in 0..crate::MAX_PENDING_COMMANDS {
            let token = q.reserve().unwrap_or_default();
            assert!(q.set_ids(token, "x".into(), None));
            tokens.push(token);
        }
        assert!(q.reserve().is_none(), "count budget includes provisional reservations");
        q.abort(tokens[0]);
        let token = q.reserve().unwrap_or_default();
        assert!(q.set_ids(token, "x".into(), None));
        q.abort(token);
        assert!(q.complete(tokens[1], "{}".into()));
        assert_eq!(q.drain().len(), 1);
    }

    #[test]
    fn clear_discards_ready_and_provisional_reservations() {
        let q = CommandQueue::default();
        let _a = q.reserve().unwrap_or_default();
        let b = q.reserve().unwrap_or_default();
        assert!(q.set_ids(b, "b".into(), Some("r2".into())));
        assert!(q.complete(b, "{}".into()));
        assert_eq!(q.clear(), [("".into(), None), ("b".into(), Some("r2".into()))]);
        assert!(q.drain().is_empty());
        assert_eq!(q.bytes.get(), 0);
        assert_eq!(q.id_bytes.get(), 0);
    }
}
