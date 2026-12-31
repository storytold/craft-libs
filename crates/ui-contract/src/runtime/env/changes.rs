//! The component changes the scopes around a `Ui` make, as the environment holds them. `contract::Change` is what an
//! app writes, and the contract runs them.

use super::EnvValue;
use std::any::Any;
use std::hash::{Hash, Hasher};
use std::sync::Arc;

pub(crate) mod sealed {
    pub trait Sealed {}
}

/// A `Change` of any component, which the scopes hold. Only `Change` implements it.
pub trait AnyChange: sealed::Sealed + std::fmt::Debug + Send + Sync + 'static {
    /// Its id, the component type and its function in one number: two changes that share an id by mistake stay apart.
    #[doc(hidden)]
    fn key(&self) -> u64;
    #[doc(hidden)]
    fn function(&self) -> &dyn Any;
    /// Whether the change counts for every component, whatever its type: the suite's probe.
    #[doc(hidden)]
    fn probes(&self) -> bool {
        false
    }
}

/// A change a scope makes, with its key.
#[derive(Clone, Copy, crate::contract::MemoProps)]
pub(crate) struct ScopedChange {
    key: u64,
    #[memo_props(covered_by = "key", reason = "the key is the change's name, type and function")]
    pub(crate) change: &'static dyn AnyChange,
}

impl PartialEq for ScopedChange {
    fn eq(&self, other: &Self) -> bool {
        self.key == other.key
    }
}

impl Eq for ScopedChange {}

impl Hash for ScopedChange {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.key.hash(state);
    }
}

/// The changes the scopes around a component make, outermost first. Its hash is part of the style key, so what was
/// measured without a change is not reused with it.
#[derive(Clone, Default, PartialEq, Eq, Hash, EnvValue, crate::contract::MemoProps)]
#[env(style)]
pub(crate) struct Changes(Arc<Vec<ScopedChange>>);

impl Changes {
    /// These changes with `added` after them.
    pub(crate) fn with(&self, added: &[&'static dyn AnyChange]) -> Self {
        let added = added.iter().map(|&change| ScopedChange { key: change.key(), change });
        Changes(Arc::new(self.0.iter().copied().chain(added).collect()))
    }

    pub(crate) fn len(&self) -> usize {
        self.0.len()
    }

    /// Those past the first `ran`: the scopes nest, so a component that took the changes of an outer scope has those
    /// of the scopes inside it left.
    pub(crate) fn after(&self, ran: usize) -> &[ScopedChange] {
        self.0.get(ran..).unwrap_or_default()
    }

    /// Tells the first `ran` of these changes from those of another scope.
    #[cfg(debug_assertions)]
    pub(crate) fn mark(&self, ran: usize) -> u32 {
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        self.0.get(..ran).hash(&mut hasher);
        hasher.finish() as u32
    }
}
