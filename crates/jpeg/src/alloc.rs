//! The allocations that grow with the picture, made fallibly.

use super::Error;

/// `len` default elements. An allocation the system refuses is [`Error::LimitExceeded`], where
/// `vec!` ends the process.
pub(super) fn zeroed<T: Copy + Default>(len: usize) -> Result<Vec<T>, Error> {
    filled(len, T::default())
}

/// `len` copies of `value`, allocated as [`zeroed`] does.
pub(super) fn filled<T: Copy>(len: usize, value: T) -> Result<Vec<T>, Error> {
    let mut v = Vec::new();
    if len > 0 && (!may_allocate() || v.try_reserve_exact(len).is_err()) {
        return Err(Error::LimitExceeded(format!("cannot allocate {len} elements for the image")));
    }
    v.resize(len, value);
    Ok(v)
}

/// Asked before each allocation of [`filled`] (none for no elements); tests answer no to reach the error paths.
#[cfg(not(test))]
fn may_allocate() -> bool {
    true
}

#[cfg(test)]
thread_local! {
    /// How many more allocations this thread may make; `None` refuses none.
    pub(super) static ALLOWED: std::cell::Cell<Option<usize>> = const { std::cell::Cell::new(None) };
}

#[cfg(test)]
fn may_allocate() -> bool {
    let left = ALLOWED.get();
    ALLOWED.set(left.map(|n| n.saturating_sub(1)));
    left != Some(0)
}
