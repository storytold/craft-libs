//! `Change`: an app's options for the components a shared one builds inside.

use super::{Component, Internal, Meta};
use crate::runtime::env::changes::{AnyChange, Changes, ScopedChange, sealed};
use crate::runtime::env::{Env, Label};
use std::any::{Any, TypeId};
use std::hash::{Hash, Hasher};

/// A component whose options an app can change from outside. The derive implements it for every component.
pub trait Changeable: Meta {
    /// The function that changes one: it takes the component as its owner built it, and returns it.
    type Change: Copy + Eq + Hash + Send + Sync + 'static;
}

/// What a change reads besides the component.
#[non_exhaustive]
pub struct ChangeCx<'a> {
    /// The scope the component shows in, for the app's own values.
    pub env: &'a Env,
    /// The component's label, which tells apart several of one type in a dialog: as its owner gave it, or as a change
    /// that ran before this one left it. One made from a word is in the language of the scope's words, so compare it with
    /// that word, never with English text: `cx.label.as_str() == cx.env.words::<RailWords>().drawer_close.as_str()`.
    pub label: &'a Label,
}

/// Changes the options of every `C` shown in a scope, those a dialog, a panel or another composite builds inside
/// included. It runs once on the component as its owner built it, before it is measured and shown, so it calls the
/// setters an app calls on a component of its own; one that two scopes around the component name runs for each. What its
/// owner sets after measuring it wins over the change.
///
/// It is for one type, its parameters included: a `Change<Select<String>>` leaves a `Select<UnitKind>` as it is. The
/// compiler can't tell when it no longer matches, as when a composite comes to build another control in its place, so test
/// its effect in the app.
///
/// ```ignore
/// const EVERY_MODE: Change<Select<String>> = Select::change("myapp.every-mode", |select, _| select.lists_every_option());
/// with_env(ui, |o| { o.change(&EVERY_MODE); }, |ui| BlendPair::new(modes, mode, opacity).show(ui));
/// ```
pub struct Change<C: Changeable> {
    id: &'static str,
    apply: C::Change,
}

impl<C: Changeable> Change<C> {
    /// The change `apply`, named `id`: `"app.name"`, unique in the app. An app calls the component's own `change`,
    /// which takes a closure without types.
    #[doc(hidden)]
    pub const fn new(id: &'static str, apply: C::Change) -> Self {
        Change { id, apply }
    }
}

impl<C: Changeable> std::fmt::Debug for Change<C> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Change({})", self.id)
    }
}

impl<C: Changeable> sealed::Sealed for Change<C> {}

impl<C: Changeable + 'static> AnyChange for Change<C> {
    fn key(&self) -> u64 {
        key_of(self.id, TypeId::of::<C::Change>(), self.apply)
    }

    fn function(&self) -> &dyn Any {
        &self.apply
    }
}

/// The key of a change: its name, the type it changes and its function, so two that share a name by mistake stay apart.
fn key_of(id: &'static str, of: TypeId, function: impl Hash) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    (id, of, function).hash(&mut hasher);
    hasher.finish()
}

/// A change that alters nothing and counts for every component: in its scope a debug build stops at any component
/// measured before its changes ran, whichever types an app changes. The suite shows each story in one.
#[cfg(feature = "testing")]
#[derive(Debug)]
pub(crate) struct Probe;

/// The [`Probe`] the suite shows stories under.
#[cfg(feature = "testing")]
pub(crate) const PROBE: Probe = Probe;

#[cfg(feature = "testing")]
impl sealed::Sealed for Probe {}

#[cfg(feature = "testing")]
impl AnyChange for Probe {
    fn key(&self) -> u64 {
        key_of("craft.probe", TypeId::of::<Probe>(), ())
    }

    fn function(&self) -> &dyn Any {
        self
    }

    fn probes(&self) -> bool {
        true
    }
}

/// What a component has taken of the changes around it, in its `Common`.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Taken {
    /// How many of the scope's changes ran on it. Every component run keeps its `Common` on the stack while its children
    /// run, so this takes no more room there than it needs.
    ran: u16,
    /// Which they were ([`Changes::mark`]): the count tells what is left only in the same scope or one inside it. Kept in
    /// debug builds.
    #[cfg(debug_assertions)]
    which: u32,
    /// It was measured, so a change that runs on it now would show it at a size it was not measured at. Kept in debug
    /// builds.
    measured: bool,
}

impl Taken {
    pub(crate) const NONE: Taken = Taken {
        ran: 0,
        #[cfg(debug_assertions)]
        which: 0,
        measured: false,
    };
}

/// `comp` with the changes of `env`, each run on it once: a component that was measured with them is shown as it is.
/// A component that a show takes from a slot gets them through [`change_kept`]. A scope with no change costs one read of a
/// flag.
#[inline]
pub(crate) fn changed<C: Component>(comp: C, env: &Env) -> C {
    if env.has_changes { run(comp, env) } else { comp }
}

/// [`changed`] for a component in a slot: one a show takes it from, or one its owner keeps to measure it and show it
/// later.
#[inline]
pub(crate) fn change_kept<C: Component>(slot: &mut Option<C>, env: &Env) {
    if env.has_changes {
        run_kept(slot, env);
    }
}

// Kept out of the show's frame, which nested components hold once per level: the component moves through this one.
#[inline(never)]
fn run_kept<C: Component>(slot: &mut Option<C>, env: &Env) {
    *slot = slot.take().map(|comp| run(comp, env));
}

#[inline(never)]
fn run<C: Component>(mut comp: C, env: &Env) -> C {
    let changes = env.get::<Changes>();
    let taken = comp.common(Internal::new()).taken;
    #[cfg(debug_assertions)]
    assert!(
        taken.ran == 0 || taken.which == changes.mark(usize::from(taken.ran)),
        "{} took the changes of a scope it is not shown in. Give it those of the scope that shows it, or of one around that",
        std::any::type_name::<C>()
    );
    let left = changes.after(usize::from(taken.ran));
    if left.is_empty() {
        return comp;
    }
    debug_assert!(!taken.measured || !left.iter().any(|scoped| concerns::<C>(scoped)), "{}", unchanged::<C>());
    let own = super::hooks::lift_own(&mut comp);
    for change in left.iter().map(|scoped| scoped.change.function()).filter(|change| C::takes_change(*change)) {
        let label = comp.common(Internal::new()).label.resolved(&env.words);
        comp = comp.changed(change, &ChangeCx { env, label: &label });
    }
    super::hooks::set_down(&mut comp, own);
    comp.common_mut(Internal::new()).taken = Taken {
        ran: u16::try_from(changes.len()).unwrap_or(u16::MAX),
        #[cfg(debug_assertions)]
        which: changes.mark(changes.len()),
        ..taken
    };
    comp
}

fn concerns<C: Component>(scoped: &ScopedChange) -> bool {
    scoped.change.probes() || C::takes_change(scoped.change.function())
}

fn unchanged<C>() -> String {
    format!(
        "{} is measured without a `Change` it is shown with. Measure one built for the measure with `MeasureCx::built_child`, `built_labelled`, `built_container` or `measure_built_item`; give one that is measured and then shown its changes first, with `MeasureCx::with_changes` or `Props::with_changes`",
        std::any::type_name::<C>()
    )
}

/// Notes that `comp` is measured in `env`, and stops a debug build when a change of `env` for its type has not run on
/// it: it would be measured without what it is shown with.
pub(crate) fn note_measured<C: Component>(comp: &mut C, env: &Env) {
    if !cfg!(debug_assertions) {
        return;
    }
    let taken = &mut comp.common_mut(Internal::new()).taken;
    taken.measured = true;
    let ran = usize::from(taken.ran);
    debug_assert!(!env.has_changes || !env.get::<Changes>().after(ran).iter().any(concerns::<C>), "{}", unchanged::<C>());
}
