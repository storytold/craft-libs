//! `JumpTabs`: a strip of tabs, one per section of a panel, that lights the section in view and scrolls a clicked
//! one into view.

use crate::contract::{BodyCx, Common, Component, NoValue, Outcome, Role};
use crate::primitives::IconSpec;
use crate::runtime::env::Label;
use crate::style::{ComponentStyle, StyleCx};
use craft_behavior::{Metrics, Sense};
use egui::{Response, Ui};
use std::fmt::Debug;
use std::hash::Hash;

/// One section a [`JumpTabs`] strip names: the key the host knows it by, its tab's title and icon.
#[derive(Clone, Debug)]
pub struct JumpSection<K> {
    /// The key of the section.
    pub key: K,
    /// The title of the section's tab.
    pub title: Label,
    /// The icon of the section's tab.
    pub icon: IconSpec<'static>,
}

/// The style of a jump-tab strip.
#[derive(Clone, Debug, Default, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct JumpTabsStyle {
    #[style(metrics)]
    metrics: Metrics,
}

/// A `TabStrip` of the sections of a panel, for the panel's strip (`Panel::strip`). The lit tab is the pinned section
/// while the scroll offset is where the pin left it, else the section in view; a tab click pins its section and
/// reveals it in the same pass.
#[derive(crate::contract::Component, crate::contract::Props)]
#[component(probe(JumpTabs<'static, u8>))]
pub struct JumpTabs<'a, K: Clone + Eq + Hash + Debug + Send + Sync + 'static> {
    #[common]
    common: Common,
    #[allow(dead_code)] // P3(controls-w5): ct.C32
    sections: &'a [JumpSection<K>],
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

impl<'a, K: Clone + Eq + Hash + Debug + Send + Sync + 'static> JumpTabs<'a, K> {
    /// A strip with a tab for each of `sections`, in order.
    pub fn new(sections: &'a [JumpSection<K>]) -> Self {
        JumpTabs { common: Common::new(), sections }
    }

    /// Shows the strip in the panel's strip (`Panel::strip`), reading the scroll of the panel body from `cx`.
    pub fn show(self, ui: &mut Ui, cx: &BodyCx<'_>) -> JumpTabsOutput<K> {
        let _ = (ui, cx);
        todo!("ct.C32")
    }

    /// Shows the body of the section `key` in the panel's body, marked so the strip can find it; `estimate` is the
    /// height to use while the section is out of view. `jumped` is the section the strip's tab click asked for in this
    /// pass ([`JumpTabsOutput::jumped`]), which the host forwards so no state is carried. `None` when the section is
    /// not shown this pass.
    pub fn section<R>(ui: &mut Ui, key: &K, jumped: Option<&K>, estimate: f32, body: impl FnOnce(&mut Ui) -> R) -> Option<R> {
        let _ = (ui, key, jumped, estimate, body);
        todo!("ct.C32")
    }
}

impl<K: Clone + Eq + Hash + Debug + Send + Sync + 'static> Component for JumpTabs<'_, K> {
    const ROLE: Role = Role::TAB_LIST;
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

    fn finish(self, _: crate::contract::Cx<'_, Self>) -> JumpTabsOutput<K> {
        todo!("ct.C32")
    }
}
