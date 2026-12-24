//! The looks every container draws with beside its own style.

use super::BodyHooks;
use crate::contract::ContainerStyle;
use crate::style::{ComponentStyle, ScrollStyle, StyleCx};
use std::sync::Arc;

/// The scroll bars and edge marks, and the rules, bands and spacing of the regions.
#[derive(Clone)]
pub(super) struct SharedLooks {
    scroll: Arc<ScrollStyle>,
    container: Arc<ContainerStyle>,
}

impl SharedLooks {
    /// The looks in `scx`, the style context of a container whose own style is `S`.
    pub(super) fn of<S: ComponentStyle>(scx: &StyleCx<'_>) -> Self {
        SharedLooks { scroll: scx.scroll_style(), container: scx.container_style::<S>() }
    }
}

impl BodyHooks<'_> {
    /// Takes `looks`, and has the props say what the container's look changes of its regions, so every step that
    /// measures, places or draws them reads the same.
    pub(super) fn take_looks(&mut self, looks: SharedLooks) {
        if let Some(props) = looks.container.fitted(&self.props) {
            self.props = Arc::new(props);
        }
        self.looks = Some(looks);
    }

    /// The scroll bars and edge marks.
    pub(super) fn scroll_look(&self) -> &ScrollStyle {
        &self.shared_looks().scroll
    }

    /// The rules, bands and spacing of the regions.
    pub(super) fn container_look(&self) -> &ContainerStyle {
        &self.shared_looks().container
    }

    #[expect(clippy::expect_used, reason = "step 2 takes the looks before any step that measures or draws")]
    fn shared_looks(&self) -> &SharedLooks {
        self.looks.as_ref().expect("step 2 ran")
    }
}
