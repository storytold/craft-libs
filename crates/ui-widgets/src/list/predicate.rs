//! The tests a `List` asks its owner: which rows rename or drag, where a drag may come from and where it may land.
//! Each is a named type over a boxed closure; the setter's `func` attribute spells the closure's signature, so the
//! caller's closure parameters are inferred.

use crate::contract::{ListDrag, RenameTab, ReorderMove};

/// Whether the row of a key passes: `List::can_rename` and `List::can_drag`.
pub struct RowTest<'a, K>(Box<dyn Fn(&K) -> bool + 'a>);

impl<'a, K> RowTest<'a, K> {
    /// The test that runs `test`.
    pub fn new(test: impl Fn(&K) -> bool + 'a) -> Self {
        RowTest(Box::new(test))
    }
}

impl<K> RowTest<'_, K> {
    #[doc(hidden)]
    pub fn passes(&self, key: &K) -> bool {
        (self.0)(key)
    }
}

/// A text for the row of a key, or none: `List::rename_draft`.
pub struct RowText<'a, K>(RowTextFn<'a, K>);

type RowTextFn<'a, K> = Box<dyn Fn(&K) -> Option<String> + 'a>;

impl<'a, K> RowText<'a, K> {
    /// The text `text` gives.
    pub fn new(text: impl Fn(&K) -> Option<String> + 'a) -> Self {
        RowText(Box::new(text))
    }
}

impl<K> RowText<'_, K> {
    #[doc(hidden)]
    pub fn text(&self, key: &K) -> Option<String> {
        (self.0)(key)
    }
}

/// What Tab in an open rename does at the row of a key: `List::rename_tab`.
pub struct RowTab<'a, K>(Box<dyn Fn(&K) -> RenameTab + 'a>);

impl<'a, K> RowTab<'a, K> {
    /// The answer `tab` gives.
    pub fn new(tab: impl Fn(&K) -> RenameTab + 'a) -> Self {
        RowTab(Box::new(tab))
    }
}

impl<K> RowTab<'_, K> {
    pub(crate) fn at(&self, key: &K) -> RenameTab {
        (self.0)(key)
    }
}

/// Whether a collection's own drag may land at a spot, given the drag, the row under the pointer and the insert position:
/// `List::accepts`.
pub struct DropTest<'a, K>(Box<DropFn<'a, K>>);

type DropFn<'a, K> = dyn Fn(&ListDrag<K>, Option<&K>, usize) -> bool + 'a;

impl<'a, K> DropTest<'a, K> {
    /// The test that runs `test`.
    pub fn new(test: impl Fn(&ListDrag<K>, Option<&K>, usize) -> bool + 'a) -> Self {
        DropTest(Box::new(test))
    }
}

impl<K> DropTest<'_, K> {
    #[doc(hidden)]
    pub fn passes(&self, drag: &ListDrag<K>, over: Option<&K>, insert: usize) -> bool {
        (self.0)(drag, over, insert)
    }
}

/// Whether a collection takes the move a drop or a stacking key would report: `List::accepts_move`.
pub struct MoveTest<'a, K>(Box<MoveFn<'a, K>>);

type MoveFn<'a, K> = dyn Fn(&ReorderMove<K>) -> bool + 'a;

impl<'a, K> MoveTest<'a, K> {
    /// The test that runs `test`.
    pub fn new(test: impl Fn(&ReorderMove<K>) -> bool + 'a) -> Self {
        MoveTest(Box::new(test))
    }
}

impl<K> MoveTest<'_, K> {
    #[doc(hidden)]
    pub fn passes(&self, mv: &ReorderMove<K>) -> bool {
        (self.0)(mv)
    }
}

/// Whether the items of a collection's own drag pass: `List::top_level_takes` and `List::top_level_only`.
pub struct DragTest<'a, K>(Box<DragFn<'a, K>>);

type DragFn<'a, K> = dyn Fn(&ListDrag<K>) -> bool + 'a;

impl<'a, K> DragTest<'a, K> {
    /// The test that runs `test`.
    pub fn new(test: impl Fn(&ListDrag<K>) -> bool + 'a) -> Self {
        DragTest(Box::new(test))
    }
}

impl<K> DragTest<'_, K> {
    #[doc(hidden)]
    pub fn passes(&self, drag: &ListDrag<K>) -> bool {
        (self.0)(drag)
    }
}

/// Whether two rows pass together: `List::siblings`, `List::drags_with`.
pub struct PairTest<'a, K>(Box<PairFn<'a, K>>);

type PairFn<'a, K> = dyn Fn(&K, &K) -> bool + 'a;

impl<'a, K> PairTest<'a, K> {
    /// The test that runs `test`.
    pub fn new(test: impl Fn(&K, &K) -> bool + 'a) -> Self {
        PairTest(Box::new(test))
    }
}

impl<K> PairTest<'_, K> {
    pub(crate) fn passes(&self, a: &K, b: &K) -> bool {
        (self.0)(a, b)
    }
}

/// A validation message for a proposed row name.
pub struct RowNameCheck<'a, K>(Box<RowNameCheckFn<'a, K>>);

type RowNameCheckFn<'a, K> = dyn Fn(&K, &str) -> Option<crate::runtime::env::Label> + 'a;

impl<'a, K> RowNameCheck<'a, K> {
    /// Checks the proposed name of the item at `key`.
    pub fn new(check: impl Fn(&K, &str) -> Option<crate::runtime::env::Label> + 'a) -> Self {
        Self(Box::new(check))
    }

    pub(crate) fn problem(&self, key: &K, name: &str) -> Option<crate::runtime::env::Label> {
        (self.0)(key, name)
    }
}
