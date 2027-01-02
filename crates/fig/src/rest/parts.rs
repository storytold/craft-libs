//! Layers handed over as they are mapped, in parts, so a large file's layers are never all held
//! as JSON at once.

use super::{Mapper, Value};

/// Takes finished layers out of the tree [`super::to_rest_in_parts`] builds.
pub trait LayerSink {
    /// How many layers a part holds, about: siblings are handed over once they hold this many
    /// together, their own layers included.
    fn part_layers(&self) -> usize;

    /// Take `layers`, siblings in their order, each with its whole subtree and no part inside it.
    /// `library`: they are in a library context ([`super::FIG_LIBRARY_CONTEXTS_FIELD`]), not on a page.
    /// What it returns stands for them among their parent's `children`.
    fn take(&self, layers: Vec<Value>, library: bool) -> Value;
}

/// Where the mapping was before a layer: the layers made, and the parts handed over.
#[derive(Clone, Copy)]
pub(super) struct Mark {
    count: usize,
    parts: usize,
}

/// The children of a layer as they are mapped. Those from `from` on are not handed over yet and
/// hold `layers` layers.
pub(super) struct Siblings {
    list: Vec<Value>,
    from: usize,
    layers: usize,
    whole: bool,
}

impl Siblings {
    /// The children mapped after `first` (which stay). `whole`: hand none of them over by
    /// themselves, as the layer is read together with them.
    pub(super) fn after(first: Vec<Value>, whole: bool) -> Self {
        Self { from: first.len(), list: first, layers: 0, whole }
    }

    /// Add `kid`, mapped since `before`.
    pub(super) fn push(&mut self, m: &mut Mapper, kid: Option<Value>, before: Mark) {
        let Some(kid) = kid else { return };
        let Some(sink) = m.sink.filter(|_| !self.whole) else {
            self.list.push(kid);
            return;
        };
        if m.parts != before.parts {
            // Parts were taken out of it: it stays in the tree to hold them.
            self.hand_over(m, sink.part_layers() / 8);
            self.list.push(kid);
            self.from = self.list.len();
            self.layers = 0;
        } else {
            self.list.push(kid);
            self.layers += m.count.saturating_sub(before.count);
            self.hand_over(m, sink.part_layers());
        }
    }

    /// The children, in a layer that may still be handed over whole.
    pub(super) fn end(mut self, m: &mut Mapper, before: Mark) -> Vec<Value> {
        if let Some(sink) = m.sink.filter(|_| m.parts != before.parts) {
            self.hand_over(m, sink.part_layers() / 8);
        }
        self.list
    }

    /// The children of a page, which stays in the tree.
    pub(super) fn end_page(mut self, m: &mut Mapper) -> Vec<Value> {
        self.hand_over(m, 0);
        self.list
    }

    /// Hand over the children not handed over yet when they hold `least` layers.
    fn hand_over(&mut self, m: &mut Mapper, least: usize) {
        let Some(sink) = m.sink.filter(|_| !self.whole && self.from < self.list.len() && self.layers >= least) else { return };
        let part = sink.take(self.list.split_off(self.from), m.in_library);
        m.parts += 1;
        self.list.push(part);
        self.from = self.list.len();
        self.layers = 0;
    }
}

impl Mapper<'_> {
    pub(super) fn mark(&self) -> Mark {
        Mark { count: self.count, parts: self.parts }
    }
}
