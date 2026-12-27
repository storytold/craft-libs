//! `contract::explain`: a longer explanation of a control, shown in its tooltip box after a longer rest.
//!
//! An app hands a context an [`Explainer`]: a lookup from a control's facts to a text, and the seconds the pointer or
//! the keyboard rests on the control before the text joins the box. The control's tooltip, where it has one, still
//! shows after its own delay; the same box then grows, the explanation on the lines under the name. A wait shorter
//! than that delay does not bring the name early: the box then opens after the delay with both. A control with no tooltip
//! shows the explanation alone. A box with rich content keeps its content and takes no explanation, and the explanation
//! is then no part of the accessible description either. A press hides the box until the pointer leaves the control.
//! Where only the keyboard is on the control, each key starts the wait again: typing in a field is not a rest.
//!
//! What is explained is a component. While the pointer or the keyboard is on a part of it with an action of its own (a
//! tab, a segment, a split button's arrow), or the pointer on a list's row that can be picked, nothing is explained. A
//! list that has the keyboard is explained as the list, also with the keyboard on one of its rows. Menu rows and a
//! collection's item rows are not explained as controls of their own.
//!
//! With no explainer no explanation is looked up or shown. For the box, the lookup runs once when the pointer or the
//! keyboard comes to a control and once when the control's enabled state or the explainer changes: an app whose texts
//! change hands over a new explainer. The focused control is also looked up in each pass that reports its accessibility
//! node, for its accessible description, so a lookup is quick and gives the same answer every time.

use crate::runtime::egui::memory::Service;
use crate::runtime::egui::{pass, repaint};
use crate::runtime::inputs::Input;
use egui::Context;
use std::sync::Arc;

/// What a lookup is told about the control under the pointer or the keyboard.
#[derive(Clone, Copy, Debug)]
#[non_exhaustive]
pub struct Explained<'a> {
    /// The control's automation key.
    pub key: Option<&'a str>,
    /// The id of the command the control is bound to.
    pub command: Option<&'a str>,
    /// Whether the control can be used now: a lookup can say what a disabled one needs.
    pub enabled: bool,
}

impl<'a> Explained<'a> {
    /// The facts of an enabled control keyed `key`.
    pub fn key(key: &'a str) -> Self {
        Explained { key: Some(key), command: None, enabled: true }
    }

    /// Sets the bound command's id.
    #[must_use]
    pub fn command(mut self, command: Option<&'a str>) -> Self {
        self.command = command;
        self
    }

    /// Sets whether the control can be used.
    #[must_use]
    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }
}

type Lookup = dyn Fn(&Explained<'_>) -> Option<String> + Send + Sync;

/// An app's explanations and the rest before they show.
#[derive(Clone)]
pub struct Explainer {
    wait: f64,
    lookup: Arc<Lookup>,
}

/// The longest rest before an explanation, in seconds: an hour.
const LONGEST_WAIT: f64 = 3600.0;

impl Explainer {
    /// Explanations from `lookup`, shown after `wait` seconds of rest. A wait below 0 counts as 0, one above an hour
    /// (infinity too) as an hour, and one that is not a number as an hour, so a broken setting shows no box early. A
    /// control with a tooltip is explained no sooner than that tooltip shows, whatever the wait.
    pub fn new(wait: f64, lookup: impl Fn(&Explained<'_>) -> Option<String> + Send + Sync + 'static) -> Self {
        let wait = if wait.is_nan() { LONGEST_WAIT } else { wait.clamp(0.0, LONGEST_WAIT) };
        Explainer { wait, lookup: Arc::new(lookup) }
    }

    /// The seconds of rest before an explanation shows.
    pub fn wait(&self) -> f64 {
        self.wait
    }

    /// Whether `other` is this explainer or a clone of it.
    pub(crate) fn same(&self, other: &Explainer) -> bool {
        Arc::ptr_eq(&self.lookup, &other.lookup)
    }

    /// The explanation of `control`, if the app has one.
    pub fn explain(&self, control: &Explained<'_>) -> Option<String> {
        (self.lookup)(control).filter(|text| !text.is_empty())
    }
}

#[derive(Default)]
struct Current(Option<Explainer>);

/// Hands `ctx` the explanations its tooltips show, or takes them away with `None`. Another explainer than the one held
/// asks for a pass of every window, so a box at rest follows; handing over the same one, or a clone of it, asks for
/// nothing. An app that builds a new one in each pass never comes to rest.
pub fn set_explainer(ctx: &Context, explainer: Option<Explainer>) {
    let (kept, _old) = Service::<Current>::run(ctx, |current| {
        let kept = match (&current.0, &explainer) {
            (Some(held), Some(new)) => held.same(new),
            (held, new) => held.is_none() && new.is_none(),
        };
        // The old lookup is the app's: it is dropped after the service's lock is let go.
        (kept, std::mem::replace(&mut current.0, explainer))
    });
    if !kept {
        crate::runtime::inputs::explainer_changed(ctx);
        for viewport in pass::live_viewports(ctx) {
            repaint::request_of(ctx, viewport);
        }
    }
}

/// The explainer `ctx` was handed. A tracked input (`Input::Explainer`).
pub fn explainer(ctx: &Context) -> Option<Explainer> {
    crate::runtime::replay::note_input(ctx, Input::Explainer);
    Service::<Current>::run(ctx, |current| current.0.clone())
}
