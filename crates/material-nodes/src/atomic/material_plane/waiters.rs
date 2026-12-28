use std::sync::Mutex;

type Wake = Box<dyn FnOnce() + Send>;

/// The first waiting view starts the worker. Other views share its result.
#[derive(Default)]
pub(super) struct Waiters(Mutex<Vec<Wake>>);

impl Waiters {
    pub(super) fn request(&self, ready: impl FnOnce() -> bool, wake: Wake) -> bool {
        let mut waiting = self.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if ready() {
            return false;
        }

        waiting.push(wake);
        waiting.len() == 1
    }

    pub(super) fn finish(&self) {
        let waiting = std::mem::take(&mut *self.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner));
        for wake in waiting {
            wake();
        }
    }
}
