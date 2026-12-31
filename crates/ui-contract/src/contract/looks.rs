//! `Looks`: the app-wide changes an app makes to component styles (4.4).

use super::Component;
use crate::style::{AnyAdjust, OwnIcons, StyleCx, StyleReplacements};

/// Only apps write `Looks`: adjustments of component styles, and replacements of a type's style function, keyed by its
/// `StyleKey`. An adjustment starts from the shared style; a replacement does not follow later changes to it.
/// Variants and token groups describe themselves and are not registered. `InstallSpec::looks` freezes it.
#[derive(Default)]
pub struct Looks {
    replacements: StyleReplacements,
}

impl Looks {
    /// No replacements.
    pub const fn new() -> Self {
        Looks { replacements: StyleReplacements::new() }
    }

    /// Replaces the style function of `C` app-wide. Two replacements for one style key are an install error.
    pub fn style<C: Component>(&mut self, f: for<'a> fn(&StyleCx<'a>, C::StyleKey) -> C::Style) -> &mut Self {
        self.replacements.push::<C::StyleKey, C::Style>(f);
        self
    }

    /// Changes every style of the adjustment's type app-wide, starting from the shared look. Several for one style run
    /// in the order added.
    pub fn adjust(&mut self, adjust: &'static dyn AnyAdjust) -> &mut Self {
        self.replacements.adjust(adjust);
        self
    }

    /// Draws the app's own icons of `list` app-wide, in place of shared icons and marks. A scope's list
    /// (`Overrides::own_icons`) goes over it, and so does a shared icon that the theme's pack, or its built-in set other
    /// than the default one, draws itself.
    pub fn own_icons(&mut self, list: &'static OwnIcons) -> &mut Self {
        self.replacements.own_icons(list);
        self
    }
}

impl From<Looks> for StyleReplacements {
    fn from(looks: Looks) -> Self {
        looks.replacements
    }
}
