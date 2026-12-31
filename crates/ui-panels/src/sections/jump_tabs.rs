//! `JumpTabs`: a strip of tabs, one per section of a panel, that lights the section in view and scrolls a clicked
//! one into view.

use crate::contract::{
    BodyCx, CollectionEvent, Common, Component, Container, ContainerProps, Lazy, NoValue, Outcome, Props as _, Remember as _, Role,
    ShowCollection as _, ShowContainer, Sizing, WordSetCx as _,
};
use crate::primitives::IconSpec;
use crate::runtime::env::Label;
use crate::style::{ComponentStyle, StyleCx};
use crate::tabs::{Tab, TabKind, TabShows, TabStrip};
use craft_behavior::{Metrics, ScrollPos, SelectionChange, Sense, keyed};
use egui::{Response, Ui};
use std::fmt::Debug;
use std::hash::Hash;

#[cfg(feature = "suite")]
pub(crate) mod stories;

/// One section a [`JumpTabs`] strip names: the key the host knows it by, its tab's title and icon.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct JumpSection<K> {
    /// The key of the section.
    pub key: K,
    /// The title of the section's tab.
    pub title: Label,
    /// The icon of the section's tab.
    pub icon: IconSpec<'static>,
}

impl<K> JumpSection<K> {
    /// The section `key`, whose tab shows `title` after `icon`.
    pub fn new(key: K, title: impl Into<Label>, icon: IconSpec<'static>) -> Self {
        JumpSection { key, title: title.into(), icon }
    }
}

/// The style of a jump-tab strip.
#[derive(Clone, Debug, Default, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct JumpTabsStyle {
    /// Padding, on top of the container's own, and the least size.
    #[style(metrics)]
    pub metrics: Metrics,
}

/// A `TabStrip` of the sections of a panel, for the panel's strip (`Panel::strip`). The lit tab is the pinned section
/// while the view glides to it or rests where the glide left it, else the section in view; a tab click pins its
/// section and reveals it in the same pass. The host shows each section's body through [`JumpTabs::section`], keyed as here.
#[derive(crate::contract::Component, crate::contract::Props)]
#[component(container, probe(JumpTabs<'static, u8>))]
pub struct JumpTabs<'a, K: Clone + Eq + Hash + Debug + Send + Sync + 'static> {
    #[common]
    common: Common,
    #[container]
    props: ContainerProps,
    sections: &'a [JumpSection<K>],
    /// What each tab shows: its section's title after the icon, or the icon alone with the title as its name and
    /// tooltip ([`TabShows::Icon`]), so a narrow strip keeps a tab for every section.
    #[prop]
    shows: TabShows,
}

/// What a jump-tab strip reports.
#[derive(Debug)]
#[non_exhaustive]
pub struct JumpTabsOutput<K> {
    /// The strip's response.
    pub response: Response,
    /// The section whose tab is lit.
    pub lit: Option<K>,
    /// The section a tab click revealed this pass.
    pub jumped: Option<K>,
}

impl<K> Outcome for JumpTabsOutput<K> {
    type Value = NoValue;

    fn response(&self) -> &Response {
        &self.response
    }
}

/// The section a tab click pinned, kept in the strip's memory: a user choice, as a selection is. `at` is the panel
/// body's offset once the glide the click started has ended (`BodyCx::gliding`); while the view glides or the offset
/// stays there the pinned tab stays lit, and any other offset (the user scrolled) drops the pin.
#[derive(Clone, Debug)]
struct Pinned<K> {
    key: K,
    at: Option<ScrollPos>,
}

/// What one run of the strip's body saw: the lit section and the section a tab click picked in this run.
#[derive(Clone)]
struct StripRun<K> {
    lit: Option<K>,
    jumped: Option<K>,
}

impl<'a, K: Clone + Eq + Hash + Debug + Send + Sync + 'static> JumpTabs<'a, K> {
    /// A strip with a tab for each of `sections`, in order.
    pub fn new(sections: &'a [JumpSection<K>]) -> Self {
        JumpTabs { common: Common::new(), props: ContainerProps::new().sizing(Sizing::FillWidth), sections, shows: TabShows::Title }
    }

    /// Shows the strip in the panel's strip (`Panel::strip`), reading the scroll of the panel body from `cx`, the strip
    /// closure's context. The click arrives as the tab strip's selection event, which egui's input gives the first pass
    /// of a frame only: a second pass in the same frame reports no jump, keeps the pin and lights it, as the next frame
    /// does.
    pub fn show_in_strip(mut self, ui: &mut Ui, cx: &BodyCx<'_>) -> JumpTabsOutput<K> {
        self = self.with_changes(ui);
        let sections = self.sections;
        let shows = self.shows;
        let keys: Vec<K> = sections.iter().map(|section| section.key.clone()).collect();
        let offset = cx.scroll_position();
        let gliding = cx.gliding();
        let in_view = cx.child_at_view_start(&keys).and_then(|at| keys.get(at).cloned());
        let mut shown = ShowContainer::show(self, ui, |ui, body| {
            let pinned = body.memory::<Option<Pinned<K>>>().clone();
            let lit = match pinned {
                Some(pin) if gliding || pin.at.is_none_or(|at| at == offset) => Some(pin.key),
                _ => in_view.clone(),
            };
            let source = keyed(sections, |section: &JumpSection<K>| section.key.clone());
            // Panel tabs: a section cannot be closed. Titled tabs shrink to their first letters, then leave the row for
            // the overflow menu, the lit tab keeping its width; icon-only tabs keep a tab for every section in any room
            // their squares fit.
            let strip = TabStrip::new(body.label()).kind(TabKind::Panel);
            let strip = match lit.clone() {
                Some(key) => strip.shown(key),
                None => strip,
            };
            let out = strip.show_items(ui, &source, &mut |key, _| {
                let section = sections.iter().find(|section| section.key == *key);
                let tab = Tab::new(section.map_or_else(Label::default, |section| section.title.clone())).shows(shows);
                match section {
                    Some(section) => tab.icon(section.icon.clone()),
                    None => tab,
                }
            });
            let mut jumped = None;
            for event in &out.response.events {
                if let CollectionEvent::Selection { change: SelectionChange::Set(picked), .. } = event
                    && let Some(key) = picked.last()
                {
                    jumped = Some(key.clone());
                }
            }
            StripRun { lit: jumped.clone().or(lit), jumped }
        });
        // The pin changes once per pass, after the real run: a click pins its section with no offset yet; while the view
        // glides to the section the pin keeps no offset; the first pass at rest takes the offset the glide left; a later
        // offset that differs drops the pin. A move of the user's ends the glide, so it drops the pin too.
        shown.settle(|memory, run| {
            let pin = memory.memory::<Option<Pinned<K>>>();
            if let Some(key) = &run.jumped {
                *pin = Some(Pinned { key: key.clone(), at: None });
            } else if let Some(at) = pin.as_ref().map(|held| held.at) {
                match at {
                    _ if gliding => {
                        if let Some(held) = pin.as_mut() {
                            held.at = None;
                        }
                    }
                    None => {
                        if let Some(held) = pin.as_mut() {
                            held.at = Some(offset);
                        }
                    }
                    Some(at) if at != offset => *pin = None,
                    Some(_) => {}
                }
            }
        });
        let run = shown.inner.take();
        let mut output = shown.output;
        if let Some(run) = run {
            output.lit = run.lit;
            output.jumped = run.jumped;
        }
        output
    }

    /// Shows the body of the section `key` in the panel's body, marked so the strip can find it. Out of view the section
    /// takes the height it last measured; `estimate` is the height it takes before its first run, and with `None` the
    /// framework's default, one panel header's height ([`Lazy::measured`]). `jumped` is the section the strip's tab click asked for in this
    /// pass ([`JumpTabsOutput::jumped`]), which the host forwards so no state is carried: the section it names asks its
    /// scroll area to bring it to the view's start. `None` when the section is not shown this pass.
    pub fn section<R>(ui: &mut Ui, key: &K, jumped: Option<&K>, estimate: Option<f32>, body: impl FnOnce(&mut Ui) -> R) -> Option<R> {
        let lazy = estimate.map_or_else(|| Lazy::measured(key), |estimate| Lazy::new(key, estimate));
        lazy.reveal(jumped == Some(key)).show(ui, body)
    }
}

impl<K: Clone + Eq + Hash + Debug + Send + Sync + 'static> Component for JumpTabs<'_, K> {
    // The tab strip inside is the tab list; the strip around it groups it.
    const ROLE: Role = Role::GROUP;
    const PARTS: bool = false;
    const STOPS: bool = false;
    type Style = JumpTabsStyle;
    type Output = JumpTabsOutput<K>;

    fn style(_: &StyleCx<'_>, _: JumpTabsStyleKey<K>) -> JumpTabsStyle {
        JumpTabsStyle::default()
    }

    fn sense(&self) -> Sense {
        Sense::empty()
    }

    /// The lit and jumped sections come from the body's run; `show` fills them in.
    fn finish(self, cx: crate::contract::Cx<'_, Self>) -> JumpTabsOutput<K> {
        JumpTabsOutput { response: cx.response.clone(), lit: None, jumped: None }
    }
}

impl<K: Clone + Eq + Hash + Debug + Send + Sync + 'static> Container for JumpTabs<'_, K> {}
