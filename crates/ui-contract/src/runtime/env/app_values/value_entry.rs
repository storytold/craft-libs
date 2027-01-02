use super::EnvValue;
use crate::contract::MemoKey;
use std::any::Any;
use std::sync::Arc;

/// Feeds the value behind an entry into a key.
type Keyer = fn(&(dyn Any + Send + Sync), &mut MemoKey);

pub(super) fn keyer<T: EnvValue>(value: &(dyn Any + Send + Sync), key: &mut MemoKey) {
    if let Some(value) = value.downcast_ref::<T>() {
        value.key(key);
    }
}

/// Store the keyer with its value so deriving a scope copies one entry per type and feeding a key needs no second lookup.
#[derive(Clone)]
pub(super) struct ValueEntry {
    pub(super) value: Arc<dyn Any + Send + Sync>,
    pub(super) keyer: Keyer,
    /// The contribution of this type and its value to the style key, zero for values outside style.
    pub(super) style: u64,
}
